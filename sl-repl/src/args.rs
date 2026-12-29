//! The tokenizer and typed argument accessors shared by every registry build
//! function.
//!
//! A command's arguments are parsed from the rest of the line into [`Args`]: a
//! list of *positional* tokens plus a map of `key=value` *keyword* tokens.
//! Tokens are whitespace-separated, with double quotes protecting embedded
//! spaces (`im $self "hello there"`); a `key=value` token whose key is a bare
//! identifier becomes a keyword argument, so optional struct fields can be set
//! by name in any order.
//!
//! Each typed accessor (`req_uuid`, `opt_i32`, `vector`, …) looks a field up by
//! its keyword name first, then by positional index, resolves any leading
//! `$placeholder` through the [`ReplContext`], and finally parses the literal.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;

use sl_proto::{
    AgentKey, ExperienceKey, GroupKey, ObjectKey, OwnerKey, RegionHandle, Rotation, TextureKey,
    Uuid, Vector,
};

use crate::context::ReplContext;
use crate::error::ReplError;

/// The parsed arguments of a single command line: positional tokens plus
/// `key=value` keyword tokens.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Args {
    /// The command name these arguments belong to (for error messages); empty
    /// until the registry assigns it at dispatch.
    command: String,
    /// The positional argument tokens, in order.
    positional: Vec<String>,
    /// The `key=value` keyword arguments.
    keyword: BTreeMap<String, String>,
    /// Which arguments a build function has read, so whatever it did not read
    /// — a misspelled key, a surplus positional — can be refused instead of
    /// silently ignored ([`Args::unread`]). Interior-mutable because the typed
    /// accessors take `&self`.
    read: RefCell<ReadArgs>,
}

/// The arguments of one [`Args`] that a build function has looked up.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct ReadArgs {
    /// The keyword keys read.
    keys: BTreeSet<String>,
    /// The positional indices read.
    positions: BTreeSet<usize>,
}

/// One accumulator state while tokenizing a line.
#[derive(Debug, Default)]
struct TokenAcc {
    /// The keyword key, set once an unquoted `=` has split the token.
    key: Option<String>,
    /// The characters accumulated so far (the value, or the whole token before
    /// a split).
    buf: String,
    /// Whether any character (including an empty quoted span) has been seen.
    started: bool,
}

impl TokenAcc {
    /// Flush the accumulated token into `positional`/`keyword`, resetting state.
    fn flush(&mut self, positional: &mut Vec<String>, keyword: &mut BTreeMap<String, String>) {
        if !self.started {
            return;
        }
        match self.key.take() {
            Some(key) => {
                drop(keyword.insert(key, std::mem::take(&mut self.buf)));
            }
            None => positional.push(std::mem::take(&mut self.buf)),
        }
        self.started = false;
    }
}

/// Whether `s` is a non-empty bare identifier (ASCII alphanumeric or `_`),
/// eligible to be a `key=value` keyword key.
fn is_identifier(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Resolve a single raw token, expanding a leading `$placeholder` through `ctx`.
fn resolve(ctx: &dyn ReplContext, raw: &str) -> Result<String, ReplError> {
    match raw.strip_prefix('$') {
        Some(name) => ctx
            .resolve_placeholder(name)
            .ok_or_else(|| ReplError::Unresolved(format!("${name}"))),
        None => Ok(raw.to_owned()),
    }
}

/// The lowest positional index a registry build function uses to mean
/// **keyword-only**: a field addressable as `field=value` but with no
/// positional spelling at all.
///
/// The typed accessors take one index for both the keyword and the positional
/// lookup, so a field that should not be positional is given an index at or
/// above this, and [`Args::raw`] then skips the positional lookup entirely.
/// Families of such fields number upward from `KEYWORD_ONLY`,
/// `KEYWORD_ONLY + 100`, … so the sub-fields of two different structs built for
/// the same command do not collide — the numbering documents which struct a
/// field belongs to and nothing more.
pub(crate) const KEYWORD_ONLY: usize = 100;

/// Parse `value` into `T` via [`FromStr`], mapping a failure to
/// [`ReplError::InvalidArg`] describing `field` and `expected`.
fn parse_scalar<T>(field: &str, value: &str, expected: &str) -> Result<T, ReplError>
where
    T: FromStr,
{
    value
        .parse::<T>()
        .ok()
        .ok_or_else(|| ReplError::InvalidArg {
            field: field.to_owned(),
            value: value.to_owned(),
            expected: expected.to_owned(),
        })
}

/// Parse an already-resolved literal into `T` via [`FromStr`] (a public helper
/// for parsing the colon-separated fields returned by [`Args::vec_records`]).
pub(crate) fn literal<T>(field: &str, value: &str, expected: &str) -> Result<T, ReplError>
where
    T: FromStr,
{
    parse_scalar::<T>(field, value, expected)
}

/// Parse an already-resolved literal into a [`Uuid`].
pub(crate) fn literal_uuid(field: &str, value: &str) -> Result<Uuid, ReplError> {
    Uuid::parse_str(value)
        .ok()
        .ok_or_else(|| ReplError::InvalidArg {
            field: field.to_owned(),
            value: value.to_owned(),
            expected: "UUID".to_owned(),
        })
}

/// Parse an already-resolved literal into a `bool`.
pub(crate) fn literal_bool(field: &str, value: &str) -> Result<bool, ReplError> {
    parse_bool(field, value)
}

/// Parse an LSL-style bracketed tuple: `<a,b,…>` with **exactly** `N`
/// comma-separated components, each trimmed and parsed via [`FromStr`] into
/// `T`.
///
/// The REPL accepts three bracketed grammars — an `<x,y,z>` [`Vector`] of
/// `f32`, an `<x,y,z,s>` [`Rotation`] of `f32`, and an `<x,y,z>` global
/// position of `f64` — which are the same shape at two widths and two scalar
/// types. They all go through this one parser so a fix to whitespace handling,
/// a missing bracket or a trailing component cannot land on one grammar and
/// miss the other two.
pub(crate) fn parse_components<T, const N: usize>(
    field: &str,
    value: &str,
    expected: &str,
) -> Result<[T; N], ReplError>
where
    T: FromStr,
{
    let invalid = || ReplError::InvalidArg {
        field: field.to_owned(),
        value: value.to_owned(),
        expected: expected.to_owned(),
    };
    let inner = value
        .strip_prefix('<')
        .and_then(|s| s.strip_suffix('>'))
        .ok_or_else(invalid)?;
    let mut parts = Vec::with_capacity(N);
    for part in inner.split(',') {
        parts.push(part.trim().parse::<T>().ok().ok_or_else(invalid)?);
    }
    <[T; N]>::try_from(parts).ok().ok_or_else(invalid)
}

/// Parse an LSL-style `<x,y,z>` vector.
fn parse_vector(field: &str, value: &str) -> Result<Vector, ReplError> {
    let [x, y, z] = parse_components::<f32, 3>(field, value, "vector <x,y,z>")?;
    Ok(Vector { x, y, z })
}

/// Parse an LSL-style `<x,y,z,s>` rotation (quaternion).
fn parse_rotation(field: &str, value: &str) -> Result<Rotation, ReplError> {
    let [x, y, z, s] = parse_components::<f32, 4>(field, value, "rotation <x,y,z,s>")?;
    Ok(Rotation { x, y, z, s })
}

/// Parse a hex string (an even number of `[0-9a-fA-F]` digits) into bytes.
pub(crate) fn parse_hex(field: &str, value: &str) -> Result<Vec<u8>, ReplError> {
    let invalid = || ReplError::InvalidArg {
        field: field.to_owned(),
        value: value.to_owned(),
        expected: "hex bytes".to_owned(),
    };
    let digits: Vec<char> = value.chars().collect();
    if digits.len().checked_rem(2) != Some(0) {
        return Err(invalid());
    }
    let mut out = Vec::new();
    for pair in digits.chunks(2) {
        let text: String = pair.iter().collect();
        out.push(u8::from_str_radix(&text, 16).ok().ok_or_else(invalid)?);
    }
    Ok(out)
}

/// Parse a boolean from `true`/`false`/`1`/`0`/`yes`/`no` (case-insensitive).
pub(crate) fn parse_bool(field: &str, value: &str) -> Result<bool, ReplError> {
    match value.to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Ok(true),
        "false" | "0" | "no" | "off" => Ok(false),
        _ => Err(ReplError::InvalidArg {
            field: field.to_owned(),
            value: value.to_owned(),
            expected: "boolean".to_owned(),
        }),
    }
}

impl Args {
    /// Tokenize the argument portion of a line into positional and keyword
    /// arguments. The command name must already be stripped.
    pub(crate) fn parse(input: &str) -> Result<Self, ReplError> {
        let mut positional = Vec::new();
        let mut keyword = BTreeMap::new();
        let mut acc = TokenAcc::default();
        let mut in_quotes = false;
        for c in input.chars() {
            if in_quotes {
                if c == '"' {
                    in_quotes = false;
                } else {
                    acc.buf.push(c);
                }
                continue;
            }
            match c {
                '"' => {
                    in_quotes = true;
                    acc.started = true;
                }
                c if c.is_whitespace() => acc.flush(&mut positional, &mut keyword),
                '=' if acc.key.is_none() && is_identifier(&acc.buf) => {
                    acc.key = Some(std::mem::take(&mut acc.buf));
                    acc.started = true;
                }
                other => {
                    acc.buf.push(other);
                    acc.started = true;
                }
            }
        }
        if in_quotes {
            return Err(ReplError::UnterminatedQuote);
        }
        acc.flush(&mut positional, &mut keyword);
        Ok(Self {
            command: String::new(),
            positional,
            keyword,
            read: RefCell::default(),
        })
    }

    /// Set the command name used in error messages (called at dispatch).
    #[must_use]
    pub(crate) fn with_command(mut self, command: &str) -> Self {
        command.clone_into(&mut self.command);
        self
    }

    /// The keyword arguments, for the tokenizer tests.
    #[cfg(test)]
    #[must_use]
    pub(crate) const fn keyword(&self) -> &BTreeMap<String, String> {
        &self.keyword
    }

    /// Whether any keyword argument other than those named in `keys` was given.
    ///
    /// For a build function that picks a shape by which keys are present; it
    /// does not count as reading any of them.
    #[must_use]
    pub(crate) fn has_keyword_other_than(&self, keys: &[&str]) -> bool {
        self.keyword.keys().any(|key| !keys.contains(&key.as_str()))
    }

    /// The raw (unresolved) value for `field`, preferring the keyword argument
    /// then the positional slot `pos`, and noting whichever one it used as
    /// read.
    ///
    /// A `pos` at or above [`KEYWORD_ONLY`] marks a field with no positional
    /// spelling at all, so the positional lookup is skipped outright rather
    /// than merely being out of practical reach.
    fn raw(&self, field: &str, pos: usize) -> Option<&str> {
        if let Some(value) = self.keyword.get(field) {
            let _new = self.read.borrow_mut().keys.insert(field.to_owned());
            return Some(value.as_str());
        }
        if pos >= KEYWORD_ONLY {
            return None;
        }
        let value = self.positional.get(pos)?;
        let _new = self.read.borrow_mut().positions.insert(pos);
        Some(value.as_str())
    }

    /// The arguments no accessor has read, rendered as typed (`key=value`, or
    /// the bare positional token): what a build function ignored. A command
    /// that built without reading them would have done something other than
    /// what the line asked for — a misspelled `kind=` sending the default kind
    /// — so [`Registry::build`](crate::registry::Registry::build) refuses them.
    #[must_use]
    pub(crate) fn unread(&self) -> Vec<String> {
        let read = self.read.borrow();
        let keys = self
            .keyword
            .iter()
            .filter(|(key, _value)| !read.keys.contains(key.as_str()))
            .map(|(key, value)| format!("{key}={value}"));
        let positions = self
            .positional
            .iter()
            .enumerate()
            .filter(|(index, _value)| !read.positions.contains(index))
            .map(|(_index, value)| value.clone());
        positions.chain(keys).collect()
    }

    /// Build a [`ReplError::MissingArg`] for `field`.
    fn missing(&self, field: &str) -> ReplError {
        ReplError::MissingArg {
            command: self.command.clone(),
            field: field.to_owned(),
        }
    }

    /// The resolved string value for a required `field` (keyword or positional
    /// `pos`).
    pub(crate) fn req_str(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        pos: usize,
    ) -> Result<String, ReplError> {
        let raw = self.raw(field, pos).ok_or_else(|| self.missing(field))?;
        resolve(ctx, raw)
    }

    /// The resolved string value for an optional `field`, or `None` if absent.
    pub(crate) fn opt_str(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        pos: usize,
    ) -> Result<Option<String>, ReplError> {
        match self.raw(field, pos) {
            Some(raw) => Ok(Some(resolve(ctx, raw)?)),
            None => Ok(None),
        }
    }

    /// The resolved string value for an optional `field`, or `default` if
    /// absent.
    pub(crate) fn str_or(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        pos: usize,
        default: &str,
    ) -> Result<String, ReplError> {
        Ok(self
            .opt_str(ctx, field, pos)?
            .unwrap_or_else(|| default.to_owned()))
    }

    /// A required [`Uuid`] argument.
    pub(crate) fn req_uuid(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        pos: usize,
    ) -> Result<Uuid, ReplError> {
        let value = self.req_str(ctx, field, pos)?;
        Uuid::parse_str(&value)
            .ok()
            .ok_or_else(|| ReplError::InvalidArg {
                field: field.to_owned(),
                value,
                expected: "UUID".to_owned(),
            })
    }

    /// A required [`ObjectKey`] argument (a raw UUID parsed and wrapped).
    pub(crate) fn req_object(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        pos: usize,
    ) -> Result<ObjectKey, ReplError> {
        Ok(ObjectKey::from(self.req_uuid(ctx, field, pos)?))
    }

    /// An optional [`ObjectKey`] argument, defaulting to the nil key if absent.
    pub(crate) fn object_or_nil(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        pos: usize,
    ) -> Result<ObjectKey, ReplError> {
        Ok(ObjectKey::from(self.uuid_or_nil(ctx, field, pos)?))
    }

    /// An optional [`ObjectKey`] argument: an absent or nil id maps to `None`
    /// (the in-band "none" sentinel the wire uses for an unset object id).
    pub(crate) fn opt_object(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        pos: usize,
    ) -> Result<Option<ObjectKey>, ReplError> {
        let raw = self.uuid_or_nil(ctx, field, pos)?;
        Ok((!raw.is_nil()).then(|| ObjectKey::from(raw)))
    }

    /// An optional [`AgentKey`] argument: an absent or nil id maps to `None`
    /// (the in-band "absent" sentinel the wire uses for an unset agent id).
    pub(crate) fn opt_agent(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        pos: usize,
    ) -> Result<Option<AgentKey>, ReplError> {
        let raw = self.uuid_or_nil(ctx, field, pos)?;
        Ok((!raw.is_nil()).then(|| AgentKey::from(raw)))
    }

    /// An optional [`ExperienceKey`] argument: an absent or nil id maps to
    /// `None` (the in-band "none" sentinel the wire uses for an unset
    /// experience id).
    pub(crate) fn opt_experience(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        pos: usize,
    ) -> Result<Option<ExperienceKey>, ReplError> {
        let raw = self.uuid_or_nil(ctx, field, pos)?;
        Ok((!raw.is_nil()).then(|| ExperienceKey::from(raw)))
    }

    /// An optional [`GroupKey`] argument: an absent or nil id maps to `None`
    /// (the in-band "none" sentinel the wire uses for an unset group id).
    pub(crate) fn opt_group(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        pos: usize,
    ) -> Result<Option<GroupKey>, ReplError> {
        let raw = self.uuid_or_nil(ctx, field, pos)?;
        Ok((!raw.is_nil()).then(|| GroupKey::from(raw)))
    }

    /// An optional [`TextureKey`] argument: an absent or nil id maps to `None`
    /// (the in-band "none" sentinel the wire uses for an unset texture id).
    pub(crate) fn opt_texture(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        pos: usize,
    ) -> Result<Option<TextureKey>, ReplError> {
        let raw = self.uuid_or_nil(ctx, field, pos)?;
        Ok((!raw.is_nil()).then(|| TextureKey::from(raw)))
    }

    /// An optional URL argument: an absent or empty value maps to `None` (the
    /// in-band "unset" sentinel the wire uses for an empty URL field); a
    /// non-empty but unparsable value is rejected as an invalid argument.
    pub(crate) fn opt_url(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        pos: usize,
    ) -> Result<Option<url::Url>, ReplError> {
        match self.opt_str(ctx, field, pos)? {
            Some(value) if !value.trim().is_empty() => {
                url::Url::parse(&value)
                    .map(Some)
                    .map_err(|_invalid| ReplError::InvalidArg {
                        field: field.to_owned(),
                        value,
                        expected: "URL".to_owned(),
                    })
            }
            _ => Ok(None),
        }
    }

    /// An optional region handle argument: an absent or empty value maps to
    /// `None`, the agent's own region.
    pub(crate) fn opt_region(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        pos: usize,
    ) -> Result<Option<RegionHandle>, ReplError> {
        match self.opt_str(ctx, field, pos)? {
            Some(value) if !value.trim().is_empty() => value
                .trim()
                .parse()
                .map(|handle| Some(RegionHandle(handle)))
                .map_err(|_invalid| ReplError::InvalidArg {
                    field: field.to_owned(),
                    value,
                    expected: "u64".to_owned(),
                }),
            _ => Ok(None),
        }
    }

    /// A list of [`ObjectKey`]s from the keyword/positional UUID list (each raw
    /// UUID wrapped).
    pub(crate) fn vec_object(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        pos: usize,
    ) -> Result<Vec<ObjectKey>, ReplError> {
        Ok(self
            .vec_uuid(ctx, field, pos)?
            .into_iter()
            .map(ObjectKey::from)
            .collect())
    }

    /// A required [`AgentKey`] argument (a raw UUID parsed and wrapped).
    pub(crate) fn req_agent(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        pos: usize,
    ) -> Result<AgentKey, ReplError> {
        Ok(AgentKey::from(self.req_uuid(ctx, field, pos)?))
    }

    /// A required, non-empty list of [`AgentKey`]s (see [`Self::req_uuid_list`]).
    pub(crate) fn req_agent_list(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        from_pos: usize,
    ) -> Result<Vec<AgentKey>, ReplError> {
        Ok(self
            .req_uuid_list(ctx, field, from_pos)?
            .into_iter()
            .map(AgentKey::from)
            .collect())
    }

    /// A required, non-empty list of [`GroupKey`]s (see [`Self::req_uuid_list`]).
    pub(crate) fn req_group_list(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        from_pos: usize,
    ) -> Result<Vec<GroupKey>, ReplError> {
        Ok(self
            .req_uuid_list(ctx, field, from_pos)?
            .into_iter()
            .map(GroupKey::from)
            .collect())
    }

    /// An optional list of [`AgentKey`]s (see [`Self::vec_uuid`]).
    pub(crate) fn vec_agent(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        pos: usize,
    ) -> Result<Vec<AgentKey>, ReplError> {
        Ok(self
            .vec_uuid(ctx, field, pos)?
            .into_iter()
            .map(AgentKey::from)
            .collect())
    }

    /// A required owner argument (an agent or group). A bare UUID is taken as an
    /// agent owner ([`OwnerKey::Agent`]); the REPL has no syntax to mark a group
    /// owner.
    pub(crate) fn req_owner(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        pos: usize,
    ) -> Result<OwnerKey, ReplError> {
        Ok(OwnerKey::Agent(self.req_agent(ctx, field, pos)?))
    }

    /// An optional list of owner ids, each a bare UUID taken as an agent owner
    /// (see [`Self::req_owner`]).
    pub(crate) fn vec_owner(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        pos: usize,
    ) -> Result<Vec<OwnerKey>, ReplError> {
        Ok(self
            .vec_agent(ctx, field, pos)?
            .into_iter()
            .map(OwnerKey::Agent)
            .collect())
    }

    /// An optional [`Uuid`] argument: `Some(uuid)` when present, `None` when
    /// absent (vs [`Args::uuid_or_nil`], which collapses "absent" to the nil
    /// UUID). Use this where the command distinguishes "no value" from the nil
    /// id, e.g. clearing the active group.
    pub(crate) fn opt_uuid(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        pos: usize,
    ) -> Result<Option<Uuid>, ReplError> {
        match self.opt_str(ctx, field, pos)? {
            Some(value) => Uuid::parse_str(&value)
                .ok()
                .ok_or_else(|| ReplError::InvalidArg {
                    field: field.to_owned(),
                    value,
                    expected: "UUID".to_owned(),
                })
                .map(Some),
            None => Ok(None),
        }
    }

    /// An optional [`Uuid`] argument, defaulting to [`Uuid::nil`] if absent.
    pub(crate) fn uuid_or_nil(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        pos: usize,
    ) -> Result<Uuid, ReplError> {
        match self.opt_str(ctx, field, pos)? {
            Some(value) => Uuid::parse_str(&value)
                .ok()
                .ok_or_else(|| ReplError::InvalidArg {
                    field: field.to_owned(),
                    value,
                    expected: "UUID".to_owned(),
                }),
            None => Ok(Uuid::nil()),
        }
    }

    /// A required, non-empty list of [`Uuid`]s taken from every *positional*
    /// token at index `from_pos` and beyond (each resolved through `ctx` and
    /// parsed as a UUID). Keyword arguments are ignored. Errors if no positional
    /// token is present at `from_pos` or any token is not a UUID.
    pub(crate) fn req_uuid_list(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        from_pos: usize,
    ) -> Result<Vec<Uuid>, ReplError> {
        let mut ids = Vec::new();
        self.read
            .borrow_mut()
            .positions
            .extend(from_pos..self.positional.len());
        for raw in self.positional.iter().skip(from_pos) {
            let value = resolve(ctx, raw)?;
            let id = Uuid::parse_str(&value)
                .ok()
                .ok_or_else(|| ReplError::InvalidArg {
                    field: field.to_owned(),
                    value,
                    expected: "UUID".to_owned(),
                })?;
            ids.push(id);
        }
        if ids.is_empty() {
            return Err(self.missing(field));
        }
        Ok(ids)
    }

    /// A required argument parsed via [`FromStr`] into `T`, described as
    /// `expected` on failure.
    pub(crate) fn req_parse<T>(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        pos: usize,
        expected: &str,
    ) -> Result<T, ReplError>
    where
        T: FromStr,
    {
        let value = self.req_str(ctx, field, pos)?;
        parse_scalar::<T>(field, &value, expected)
    }

    /// An optional argument parsed via [`FromStr`] into `T`, defaulting to
    /// `default` when absent.
    pub(crate) fn parse_or<T>(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        pos: usize,
        expected: &str,
        default: T,
    ) -> Result<T, ReplError>
    where
        T: FromStr,
    {
        match self.opt_str(ctx, field, pos)? {
            Some(value) => parse_scalar::<T>(field, &value, expected),
            None => Ok(default),
        }
    }

    /// An optional argument parsed via [`FromStr`] into `T`, yielding `None` when
    /// the field is absent.
    pub(crate) fn opt_parse<T>(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        pos: usize,
        expected: &str,
    ) -> Result<Option<T>, ReplError>
    where
        T: FromStr,
    {
        match self.opt_str(ctx, field, pos)? {
            Some(value) => parse_scalar::<T>(field, &value, expected).map(Some),
            None => Ok(None),
        }
    }

    /// A required `bool` argument (`true`/`false`/`1`/`0`/`yes`/`no`).
    pub(crate) fn req_bool(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        pos: usize,
    ) -> Result<bool, ReplError> {
        let value = self.req_str(ctx, field, pos)?;
        parse_bool(field, &value)
    }

    /// An optional `bool` argument, defaulting to `default` when absent.
    pub(crate) fn bool_or(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        pos: usize,
        default: bool,
    ) -> Result<bool, ReplError> {
        match self.opt_str(ctx, field, pos)? {
            Some(value) => parse_bool(field, &value),
            None => Ok(default),
        }
    }

    /// A required `<x,y,z>` vector argument.
    pub(crate) fn req_vector(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        pos: usize,
    ) -> Result<Vector, ReplError> {
        let value = self.req_str(ctx, field, pos)?;
        parse_vector(field, &value)
    }

    /// An optional `<x,y,z>` vector argument.
    pub(crate) fn opt_vector(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        pos: usize,
    ) -> Result<Option<Vector>, ReplError> {
        match self.opt_str(ctx, field, pos)? {
            Some(value) => Ok(Some(parse_vector(field, &value)?)),
            None => Ok(None),
        }
    }

    /// A required `<x,y,z,s>` rotation argument.
    pub(crate) fn req_rotation(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        pos: usize,
    ) -> Result<Rotation, ReplError> {
        let value = self.req_str(ctx, field, pos)?;
        parse_rotation(field, &value)
    }

    /// An optional `<x,y,z,s>` rotation argument.
    pub(crate) fn opt_rotation(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        pos: usize,
    ) -> Result<Option<Rotation>, ReplError> {
        match self.opt_str(ctx, field, pos)? {
            Some(value) => Ok(Some(parse_rotation(field, &value)?)),
            None => Ok(None),
        }
    }

    /// An optional hex-encoded byte string argument, defaulting to empty.
    pub(crate) fn bytes_or_empty(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        pos: usize,
    ) -> Result<Vec<u8>, ReplError> {
        match self.opt_str(ctx, field, pos)? {
            Some(value) => parse_hex(field, &value),
            None => Ok(Vec::new()),
        }
    }

    /// An optional hex-encoded byte string argument, `None` when absent.
    pub(crate) fn opt_bytes(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        pos: usize,
    ) -> Result<Option<Vec<u8>>, ReplError> {
        match self.opt_str(ctx, field, pos)? {
            Some(value) => Ok(Some(parse_hex(field, &value)?)),
            None => Ok(None),
        }
    }

    /// A comma-separated list of [`Uuid`]s (empty when the field is absent).
    pub(crate) fn vec_uuid(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        pos: usize,
    ) -> Result<Vec<Uuid>, ReplError> {
        let Some(raw) = self.raw(field, pos) else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for token in raw.split(',') {
            let trimmed = token.trim();
            if trimmed.is_empty() {
                continue;
            }
            let resolved = resolve(ctx, trimmed)?;
            out.push(
                Uuid::parse_str(&resolved)
                    .ok()
                    .ok_or_else(|| ReplError::InvalidArg {
                        field: field.to_owned(),
                        value: resolved,
                        expected: "UUID".to_owned(),
                    })?,
            );
        }
        Ok(out)
    }

    /// A comma-separated list parsed via [`FromStr`] into `T` (empty when the
    /// field is absent).
    pub(crate) fn vec_parse<T>(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        pos: usize,
        expected: &str,
    ) -> Result<Vec<T>, ReplError>
    where
        T: FromStr,
    {
        let Some(raw) = self.raw(field, pos) else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for token in raw.split(',') {
            let trimmed = token.trim();
            if trimmed.is_empty() {
                continue;
            }
            let resolved = resolve(ctx, trimmed)?;
            out.push(parse_scalar::<T>(field, &resolved, expected)?);
        }
        Ok(out)
    }

    /// A comma-separated list of `a:b:c…` records: each comma item is split on
    /// `:` into its colon-separated, individually-resolved fields. Empty when
    /// the argument is absent. Used to build small vectors of multi-field
    /// records (wearables, role-member changes, animation toggles, …).
    pub(crate) fn vec_records(
        &self,
        ctx: &dyn ReplContext,
        field: &str,
        pos: usize,
    ) -> Result<Vec<Vec<String>>, ReplError> {
        let Some(raw) = self.raw(field, pos) else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for token in raw.split(',') {
            let trimmed = token.trim();
            if trimmed.is_empty() {
                continue;
            }
            let mut fields = Vec::new();
            for part in trimmed.split(':') {
                fields.push(resolve(ctx, part.trim())?);
            }
            out.push(fields);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use pretty_assertions::assert_eq;

    use super::Args;
    use crate::context::{NoContext, ReplContext};
    use crate::error::ReplError;

    /// A [`ReplContext`] backed by a fixed placeholder map.
    struct MapContext(BTreeMap<String, String>);

    impl ReplContext for MapContext {
        fn resolve_placeholder(&self, name: &str) -> Option<String> {
            self.0.get(name).cloned()
        }
    }

    /// Parse arguments, failing the assertion on a tokenizer error.
    fn args(input: &str) -> Args {
        Args::parse(input).unwrap_or_default()
    }

    #[test]
    fn separates_positional_and_keyword_tokens() {
        let parsed = args("alpha beta name=Cool gamma");
        assert_eq!(parsed.req_str(&NoContext, "x", 0), Ok("alpha".to_owned()));
        assert_eq!(parsed.req_str(&NoContext, "x", 2), Ok("gamma".to_owned()));
        assert_eq!(parsed.keyword().get("name"), Some(&"Cool".to_owned()));
    }

    #[test]
    fn quotes_protect_spaces_and_equals() {
        let parsed = args(r#"chat "hello = world" channel=5"#);
        assert_eq!(
            parsed.req_str(&NoContext, "x", 1),
            Ok("hello = world".to_owned())
        );
        assert_eq!(parsed.keyword().get("channel"), Some(&"5".to_owned()));
    }

    #[test]
    fn keyword_value_may_be_quoted() {
        let parsed = args(r#"name="Da Boom""#);
        assert_eq!(parsed.keyword().get("name"), Some(&"Da Boom".to_owned()));
    }

    #[test]
    fn unterminated_quote_errors() {
        assert_eq!(Args::parse("\"oops"), Err(ReplError::UnterminatedQuote));
    }

    #[test]
    fn typed_accessors_parse_literals() {
        let parsed = args("11111111-1111-1111-1111-111111111111 <1,2,3> true");
        let ctx = NoContext;
        assert_eq!(
            parsed.req_uuid(&ctx, "id", 0).map(|u| u.to_string()),
            Ok("11111111-1111-1111-1111-111111111111".to_owned())
        );
        let v = parsed.req_vector(&ctx, "v", 1);
        assert_eq!(v.map(|v| (v.x, v.y, v.z)), Ok((1.0, 2.0, 3.0)));
        assert_eq!(parsed.req_bool(&ctx, "flag", 2), Ok(true));
    }

    #[test]
    fn placeholder_resolves_through_context() {
        let mut map = BTreeMap::new();
        drop(map.insert(
            "self".to_owned(),
            "11111111-1111-1111-1111-111111111111".to_owned(),
        ));
        let ctx = MapContext(map);
        let parsed = args("$self");
        assert_eq!(
            parsed.req_uuid(&ctx, "id", 0).map(|u| u.to_string()),
            Ok("11111111-1111-1111-1111-111111111111".to_owned())
        );
    }

    #[test]
    fn unresolved_placeholder_errors() {
        let parsed = args("$missing");
        let err = parsed.req_str(&NoContext, "field", 0);
        assert_eq!(err, Err(ReplError::Unresolved("$missing".to_owned())));
    }

    #[test]
    fn vec_uuid_splits_on_commas() {
        let parsed =
            args("11111111-1111-1111-1111-111111111111,22222222-2222-2222-2222-222222222222");
        let ids = parsed.vec_uuid(&NoContext, "ids", 0);
        assert_eq!(ids.map(|v| v.len()), Ok(2));
    }
}
