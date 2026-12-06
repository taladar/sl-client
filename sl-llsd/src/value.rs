//! The [`Llsd`] value model, its accessors, and the LLSD-XML codec.

use std::collections::HashMap;

use base64::Engine as _;
use uuid::Uuid;

use crate::error::LlsdError;

/// A parsed LLSD value.
///
/// With the `serde` feature its serde form is serde's default externally
/// tagged enum: `"Undef"`, and a one-key object naming the variant for every
/// other (`{"Uuid":"…"}`, `{"Binary":[0,1]}`), so a string, a UUID, a date and
/// a URI stay apart. JSON has no non-finite number, so a NaN or infinite
/// [`Real`](Self::Real) does not read back from it.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Llsd {
    /// The undefined / null value.
    Undef,
    /// A boolean.
    Boolean(bool),
    /// A 32-bit signed integer.
    Integer(i32),
    /// A double-precision real.
    Real(f64),
    /// A string.
    String(String),
    /// A UUID.
    Uuid(Uuid),
    /// An ISO-8601 date string (kept verbatim).
    Date(String),
    /// A URI string.
    Uri(String),
    /// Raw bytes (base64-encoded on the wire).
    Binary(Vec<u8>),
    /// An ordered array of values.
    Array(Vec<Self>),
    /// A string-keyed map of values.
    Map(HashMap<String, Self>),
}

impl Llsd {
    /// Returns the map member for `key`, if this is a map containing it.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Map(map) => map.get(key),
            _ => None,
        }
    }

    /// Returns the array element at `index`, if this is an array containing it.
    #[must_use]
    pub fn index(&self, index: usize) -> Option<&Self> {
        match self {
            Self::Array(array) => array.get(index),
            _ => None,
        }
    }

    /// Returns the array elements, if this is an array.
    #[must_use]
    pub fn as_array(&self) -> Option<&[Self]> {
        match self {
            Self::Array(array) => Some(array),
            _ => None,
        }
    }

    /// Returns the map entries, if this is a map. Useful for iterating the
    /// uuid-keyed `_embedded` maps of an AIS3 inventory response.
    #[must_use]
    pub const fn as_map(&self) -> Option<&HashMap<String, Self>> {
        match self {
            Self::Map(map) => Some(map),
            _ => None,
        }
    }

    /// Returns the string, if this is a string (or URI/date).
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(value) | Self::Uri(value) | Self::Date(value) => Some(value),
            _ => None,
        }
    }

    /// Returns the integer value, if this is an integer (or boolean).
    #[must_use]
    pub fn as_i32(&self) -> Option<i32> {
        match self {
            Self::Integer(value) => Some(*value),
            Self::Boolean(value) => Some(i32::from(*value)),
            _ => None,
        }
    }

    /// Returns the value as an `f64`, accepting reals and integers.
    #[must_use]
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Real(value) => Some(*value),
            Self::Integer(value) => Some(f64::from(*value)),
            _ => None,
        }
    }

    /// Returns the value narrowed to an `f32` (LLSD reals are `f64`).
    #[must_use]
    pub fn as_f32(&self) -> Option<f32> {
        self.as_f64().map(narrow_to_f32)
    }

    /// Returns the boolean value, if this is a boolean (or integer).
    #[must_use]
    pub const fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Boolean(value) => Some(*value),
            Self::Integer(value) => Some(*value != 0),
            _ => None,
        }
    }

    /// Returns the UUID, if this is a UUID.
    #[must_use]
    pub const fn as_uuid(&self) -> Option<Uuid> {
        match self {
            Self::Uuid(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the bytes, if this is a binary value.
    #[must_use]
    pub fn as_binary(&self) -> Option<&[u8]> {
        match self {
            Self::Binary(value) => Some(value),
            _ => None,
        }
    }

    /// The short LLSD kind name (`"integer"`, `"string"`, …) of this value, used
    /// to label a wrong-type field in a [`LlsdError::MalformedField`] diagnostic.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Undef => "undef",
            Self::Boolean(_) => "boolean",
            Self::Integer(_) => "integer",
            Self::Real(_) => "real",
            Self::String(_) => "string",
            Self::Uuid(_) => "uuid",
            Self::Binary(_) => "binary",
            Self::Date(_) => "date",
            Self::Uri(_) => "uri",
            Self::Array(_) => "array",
            Self::Map(_) => "map",
        }
    }

    /// Looks up an optional map member `key`, distinguishing *absent* from
    /// *present but wrong type*. Returns `Ok(None)` when the key is absent or
    /// explicitly `Undef` (a lenient optional field), `Ok(Some(value))` when the
    /// member is present and `accessor` accepts its LLSD kind, and
    /// `Err(LlsdError::MalformedField)` when the member is present but of the
    /// wrong kind — so a malformed body is rejected rather than silently coerced
    /// to a default.
    ///
    /// `field` is a short static label naming the field for the diagnostic.
    fn field_with<T>(
        &self,
        key: &str,
        field: &'static str,
        accessor: impl Fn(&Self) -> Option<T>,
    ) -> Result<Option<T>, LlsdError> {
        match self.get(key) {
            None | Some(Self::Undef) => Ok(None),
            Some(value) => accessor(value)
                .map(Some)
                .ok_or_else(|| LlsdError::MalformedField {
                    field: field.into(),
                    value: value.kind().to_owned(),
                }),
        }
    }

    /// Reads an optional integer (or boolean) map field; see `field_with`.
    ///
    /// # Errors
    /// Returns [`LlsdError::MalformedField`] if `key` is present but of the wrong LLSD kind.
    pub fn field_i32(&self, key: &str, field: &'static str) -> Result<Option<i32>, LlsdError> {
        self.field_with(key, field, Self::as_i32)
    }

    /// Reads an optional real (or integer) map field as `f64`; see `field_with`.
    ///
    /// # Errors
    /// Returns [`LlsdError::MalformedField`] if `key` is present but of the wrong LLSD kind.
    pub fn field_f64(&self, key: &str, field: &'static str) -> Result<Option<f64>, LlsdError> {
        self.field_with(key, field, Self::as_f64)
    }

    /// Reads an optional real (or integer) map field narrowed to `f32`; see
    /// `field_with`.
    ///
    /// # Errors
    /// Returns [`LlsdError::MalformedField`] if `key` is present but of the wrong LLSD kind.
    pub fn field_f32(&self, key: &str, field: &'static str) -> Result<Option<f32>, LlsdError> {
        self.field_with(key, field, Self::as_f32)
    }

    /// Reads an optional boolean (or integer) map field; see `field_with`.
    ///
    /// # Errors
    /// Returns [`LlsdError::MalformedField`] if `key` is present but of the wrong LLSD kind.
    pub fn field_bool(&self, key: &str, field: &'static str) -> Result<Option<bool>, LlsdError> {
        self.field_with(key, field, Self::as_bool)
    }

    /// Reads an optional UUID map field; see `field_with`.
    ///
    /// # Errors
    /// Returns [`LlsdError::MalformedField`] if `key` is present but of the wrong LLSD kind.
    pub fn field_uuid(&self, key: &str, field: &'static str) -> Result<Option<Uuid>, LlsdError> {
        self.field_with(key, field, Self::as_uuid)
    }

    /// Reads an optional string (or URI/date) map field; see `field_with`.
    ///
    /// # Errors
    /// Returns [`LlsdError::MalformedField`] if `key` is present but of the wrong LLSD kind.
    pub fn field_str(&self, key: &str, field: &'static str) -> Result<Option<&str>, LlsdError> {
        match self.get(key) {
            None | Some(Self::Undef) => Ok(None),
            Some(value) => value
                .as_str()
                .map(Some)
                .ok_or_else(|| LlsdError::MalformedField {
                    field: field.into(),
                    value: value.kind().to_owned(),
                }),
        }
    }

    /// Reads an optional binary map field; see `field_with`.
    ///
    /// # Errors
    /// Returns [`LlsdError::MalformedField`] if `key` is present but of the wrong LLSD kind.
    pub fn field_binary(&self, key: &str, field: &'static str) -> Result<Option<&[u8]>, LlsdError> {
        match self.get(key) {
            None | Some(Self::Undef) => Ok(None),
            Some(value) => value
                .as_binary()
                .map(Some)
                .ok_or_else(|| LlsdError::MalformedField {
                    field: field.into(),
                    value: value.kind().to_owned(),
                }),
        }
    }

    /// Reads an optional array map field; see `field_with`.
    ///
    /// # Errors
    /// Returns [`LlsdError::MalformedField`] if `key` is present but of the wrong LLSD kind.
    pub fn field_array(
        &self,
        key: &str,
        field: &'static str,
    ) -> Result<Option<&[Self]>, LlsdError> {
        match self.get(key) {
            None | Some(Self::Undef) => Ok(None),
            Some(value) => value
                .as_array()
                .map(Some)
                .ok_or_else(|| LlsdError::MalformedField {
                    field: field.into(),
                    value: value.kind().to_owned(),
                }),
        }
    }

    /// Reads an optional map map field; see `field_with`.
    ///
    /// # Errors
    /// Returns [`LlsdError::MalformedField`] if `key` is present but of the wrong LLSD kind.
    pub fn field_map(
        &self,
        key: &str,
        field: &'static str,
    ) -> Result<Option<&HashMap<String, Self>>, LlsdError> {
        match self.get(key) {
            None | Some(Self::Undef) => Ok(None),
            Some(value) => value
                .as_map()
                .map(Some)
                .ok_or_else(|| LlsdError::MalformedField {
                    field: field.into(),
                    value: value.kind().to_owned(),
                }),
        }
    }

    /// Reads a *required* integer (or boolean) map field: like
    /// [`field_i32`](Self::field_i32) but a [`LlsdError::MissingField`] when the
    /// key is absent.
    ///
    /// # Errors
    /// Returns [`LlsdError::MissingField`] if `key` is absent, or
    /// [`LlsdError::MalformedField`] if present but of the wrong LLSD kind.
    pub fn require_i32(&self, key: &str, field: &'static str) -> Result<i32, LlsdError> {
        self.field_i32(key, field)?
            .ok_or_else(|| LlsdError::MissingField {
                field: field.into(),
            })
    }

    /// Reads a *required* real (or integer) map field as `f64`; absent is a
    /// [`LlsdError::MissingField`]. See [`field_f64`](Self::field_f64).
    ///
    /// # Errors
    /// Returns [`LlsdError::MissingField`] if `key` is absent, or
    /// [`LlsdError::MalformedField`] if present but of the wrong LLSD kind.
    pub fn require_f64(&self, key: &str, field: &'static str) -> Result<f64, LlsdError> {
        self.field_f64(key, field)?
            .ok_or_else(|| LlsdError::MissingField {
                field: field.into(),
            })
    }

    /// Reads a *required* real (or integer) map field narrowed to `f32`; absent
    /// is a [`LlsdError::MissingField`]. See [`field_f32`](Self::field_f32).
    ///
    /// # Errors
    /// Returns [`LlsdError::MissingField`] if `key` is absent, or
    /// [`LlsdError::MalformedField`] if present but of the wrong LLSD kind.
    pub fn require_f32(&self, key: &str, field: &'static str) -> Result<f32, LlsdError> {
        self.field_f32(key, field)?
            .ok_or_else(|| LlsdError::MissingField {
                field: field.into(),
            })
    }

    /// Reads a *required* boolean (or integer) map field; absent is a
    /// [`LlsdError::MissingField`]. See [`field_bool`](Self::field_bool).
    ///
    /// # Errors
    /// Returns [`LlsdError::MissingField`] if `key` is absent, or
    /// [`LlsdError::MalformedField`] if present but of the wrong LLSD kind.
    pub fn require_bool(&self, key: &str, field: &'static str) -> Result<bool, LlsdError> {
        self.field_bool(key, field)?
            .ok_or_else(|| LlsdError::MissingField {
                field: field.into(),
            })
    }

    /// Reads a *required* UUID map field; absent is a
    /// [`LlsdError::MissingField`]. See [`field_uuid`](Self::field_uuid).
    ///
    /// # Errors
    /// Returns [`LlsdError::MissingField`] if `key` is absent, or
    /// [`LlsdError::MalformedField`] if present but of the wrong LLSD kind.
    pub fn require_uuid(&self, key: &str, field: &'static str) -> Result<Uuid, LlsdError> {
        self.field_uuid(key, field)?
            .ok_or_else(|| LlsdError::MissingField {
                field: field.into(),
            })
    }

    /// Reads a *required* string (or URI/date) map field; absent is a
    /// [`LlsdError::MissingField`]. See [`field_str`](Self::field_str).
    ///
    /// # Errors
    /// Returns [`LlsdError::MissingField`] if `key` is absent, or
    /// [`LlsdError::MalformedField`] if present but of the wrong LLSD kind.
    pub fn require_str(&self, key: &str, field: &'static str) -> Result<&str, LlsdError> {
        self.field_str(key, field)?
            .ok_or_else(|| LlsdError::MissingField {
                field: field.into(),
            })
    }

    /// Reads a *required* binary map field; absent is a
    /// [`LlsdError::MissingField`]. See [`field_binary`](Self::field_binary).
    ///
    /// # Errors
    /// Returns [`LlsdError::MissingField`] if `key` is absent, or
    /// [`LlsdError::MalformedField`] if present but of the wrong LLSD kind.
    pub fn require_binary(&self, key: &str, field: &'static str) -> Result<&[u8], LlsdError> {
        self.field_binary(key, field)?
            .ok_or_else(|| LlsdError::MissingField {
                field: field.into(),
            })
    }

    /// Reads a *required* array map field; absent is a
    /// [`LlsdError::MissingField`]. See [`field_array`](Self::field_array).
    ///
    /// # Errors
    /// Returns [`LlsdError::MissingField`] if `key` is absent, or
    /// [`LlsdError::MalformedField`] if present but of the wrong LLSD kind.
    pub fn require_array(&self, key: &str, field: &'static str) -> Result<&[Self], LlsdError> {
        self.field_array(key, field)?
            .ok_or_else(|| LlsdError::MissingField {
                field: field.into(),
            })
    }

    /// Reads a *required* map map field; absent is a
    /// [`LlsdError::MissingField`]. See [`field_map`](Self::field_map).
    ///
    /// # Errors
    /// Returns [`LlsdError::MissingField`] if `key` is absent, or
    /// [`LlsdError::MalformedField`] if present but of the wrong LLSD kind.
    pub fn require_map(
        &self,
        key: &str,
        field: &'static str,
    ) -> Result<&HashMap<String, Self>, LlsdError> {
        self.field_map(key, field)?
            .ok_or_else(|| LlsdError::MissingField {
                field: field.into(),
            })
    }

    /// Serializes this value as a complete LLSD-XML document
    /// (`<llsd>…</llsd>`) — the inverse of [`parse_llsd_xml`].
    ///
    /// Map keys are emitted in sorted order so two equal [`Llsd`] trees always
    /// serialize byte-for-byte identically (LLSD maps are unordered, so the
    /// order is a free choice; sorting makes it deterministic). Re-parsing the
    /// output with [`parse_llsd_xml`] yields an equal tree for every value kind:
    /// booleans round-trip via `true`/`false`, binary via standard base64, and
    /// `Date`/`Uri` as their verbatim strings. This is the foundation every
    /// CAPS- and login-side LLSD producer builds on rather than concatenating
    /// XML by hand.
    #[must_use]
    pub fn to_llsd_xml(&self) -> String {
        let mut out = String::from("<llsd>");
        self.push_llsd_xml(&mut out);
        out.push_str("</llsd>");
        out
    }

    /// Serializes this value as binary LLSD — the byte-compatible encoding
    /// Second Life viewers use for the on-disk inventory cache, and the inverse
    /// of [`parse_llsd_binary`](crate::parse_llsd_binary).
    ///
    /// Map keys are emitted in sorted order so two equal [`Llsd`] trees always
    /// serialize byte-for-byte identically (LLSD maps are unordered, so the
    /// order is a free choice; sorting makes it deterministic — matching
    /// [`to_llsd_xml`](Self::to_llsd_xml)). The output is the body the inventory
    /// cache envelope gzips after its 4-byte version header.
    #[must_use]
    pub fn to_llsd_binary(&self) -> Vec<u8> {
        crate::binary::to_binary(self)
    }

    /// Serializes this value as notation LLSD — the inverse of
    /// [`parse_llsd_notation`](crate::parse_llsd_notation), and the encoding
    /// the reference viewer writes an EEP settings asset and a GLTF
    /// material-override document in.
    ///
    /// Bytes rather than a `String` because the notation *binary* kind carries
    /// bytes; everything this emits is ASCII (non-ASCII bytes are escaped
    /// `\xHH`, as the reference escapes them). Map keys are emitted in sorted
    /// order, matching [`to_llsd_xml`](Self::to_llsd_xml) and
    /// [`to_llsd_binary`](Self::to_llsd_binary).
    #[must_use]
    pub fn to_llsd_notation(&self) -> Vec<u8> {
        crate::notation::to_notation(self)
    }

    /// Appends this value's LLSD-XML element(s) to `out` without the `<llsd>`
    /// document wrapper, recursing into arrays and maps. The element-by-element
    /// inverse of [`node_to_llsd`].
    fn push_llsd_xml(&self, out: &mut String) {
        match self {
            Self::Undef => out.push_str("<undef />"),
            Self::Boolean(value) => out.push_str(if *value {
                "<boolean>true</boolean>"
            } else {
                "<boolean>false</boolean>"
            }),
            Self::Integer(value) => {
                out.push_str("<integer>");
                out.push_str(&value.to_string());
                out.push_str("</integer>");
            }
            Self::Real(value) => {
                out.push_str("<real>");
                // Rust's shortest float formatting round-trips for finite reals.
                // A binary body can carry NaN or an infinity, which XML cannot:
                // see [`textual_real`].
                out.push_str(&textual_real(*value).to_string());
                out.push_str("</real>");
            }
            Self::String(value) => {
                out.push_str("<string>");
                push_escaped(out, value);
                out.push_str("</string>");
            }
            Self::Uuid(value) => {
                out.push_str("<uuid>");
                out.push_str(&value.to_string());
                out.push_str("</uuid>");
            }
            Self::Date(value) => {
                out.push_str("<date>");
                push_escaped(out, value);
                out.push_str("</date>");
            }
            Self::Uri(value) => {
                out.push_str("<uri>");
                push_escaped(out, value);
                out.push_str("</uri>");
            }
            Self::Binary(value) => {
                out.push_str("<binary>");
                out.push_str(&base64::engine::general_purpose::STANDARD.encode(value));
                out.push_str("</binary>");
            }
            Self::Array(values) => {
                out.push_str("<array>");
                for value in values {
                    value.push_llsd_xml(out);
                }
                out.push_str("</array>");
            }
            Self::Map(map) => {
                out.push_str("<map>");
                let mut entries: Vec<(&String, &Self)> = map.iter().collect();
                entries.sort_by(|left, right| left.0.cmp(right.0));
                for (key, value) in entries {
                    out.push_str("<key>");
                    push_escaped(out, key);
                    out.push_str("</key>");
                    value.push_llsd_xml(out);
                }
                out.push_str("</map>");
            }
        }
    }
}

/// Narrows an LLSD real (`f64`) to the `f32` used for vector components.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "LLSD reals are f64; vector components are stored as f32"
)]
const fn narrow_to_f32(value: f64) -> f32 {
    value as f32
}

/// Parses an LLSD-XML document into an [`Llsd`] value.
///
/// Malformed scalar contents are parsed leniently (defaulting to zero/empty);
/// only a structurally invalid XML document is reported as an error.
///
/// # Errors
///
/// Returns a [`roxmltree::Error`] if the body is not well-formed XML.
pub fn parse_llsd_xml(xml: &str) -> Result<Llsd, roxmltree::Error> {
    // Nesting is bounded *before* roxmltree, not after — see
    // [`crate::xml::parse_guarded_xml`]. The limit is the one binary and
    // notation apply to *containers*, plus the two elements an LLSD-XML
    // document nests that are not containers: the `<llsd>` root and the scalar
    // leaf inside the deepest container. At the plain limit, a value nested as
    // deep as the other forms accept was written as XML that could not be read
    // back (found while doing `protocol-llsd-cross-codec-unwritable-values`).
    let document =
        crate::xml::parse_xml_nested_within(xml, crate::MAX_NESTING_DEPTH.saturating_add(2))?;
    let root = document.root_element();
    // The <llsd> root wraps a single value element.
    let value = root
        .children()
        .find(roxmltree::Node::is_element)
        .map_or(Llsd::Undef, |node| node_to_llsd(node, 0));
    Ok(value)
}

/// Converts a single LLSD-XML value element into an [`Llsd`], `depth` levels
/// below the document's outermost value.
///
/// A container nested past [`MAX_NESTING_DEPTH`](crate::MAX_NESTING_DEPTH)
/// containers becomes [`Llsd::Undef`] rather than recursing further — the
/// limit binary and notation apply, which count containers and leave the
/// scalars inside the deepest one alone. This walk's depth is
/// the thread's stack depth, and a stack overflow aborts the process. Truncating
/// matches how the rest of this function treats input it cannot represent — an
/// unrecognised tag is `Undef` too — and keeps the signature free of an error
/// this crate's XML entry point has no channel for.
fn node_to_llsd(node: roxmltree::Node<'_, '_>, depth: usize) -> Llsd {
    let name = node.tag_name().name();
    if depth >= crate::MAX_NESTING_DEPTH && matches!(name, "array" | "map") {
        return Llsd::Undef;
    }
    match name {
        "boolean" => Llsd::Boolean(parse_bool(node.text())),
        "integer" => Llsd::Integer(parse_scalar(node.text(), 0)),
        // Rust's `f64` parser also takes `NaN`, `inf` and an overflowing
        // `1e999`; the reference's does not, and reads `0` for the first two.
        // Reading them as `0` keeps a textual form from ever carrying a real
        // its writers cannot write — see [`textual_real`].
        "real" => Llsd::Real(textual_real(parse_scalar(node.text(), 0.0))),
        "string" => Llsd::String(node.text().unwrap_or("").to_owned()),
        "uuid" => Llsd::Uuid(
            node.text()
                .and_then(|text| Uuid::parse_str(text.trim()).ok())
                .unwrap_or_else(Uuid::nil),
        ),
        // A date the binary encoding could not carry becomes `Undef` rather
        // than a verbatim string: the binary form is `f64` epoch-seconds, so a
        // string that is not a timestamp has no instant to write and would be
        // coerced to the epoch — 1970, indistinguishable from a real one.
        // `Undef` reads as absent instead. See [`representable_date`].
        "date" => representable_date(node.text()).map_or(Llsd::Undef, Llsd::Date),
        "uri" => Llsd::Uri(node.text().unwrap_or("").to_owned()),
        // An undecodable body is `Undef`, not empty bytes: the walk has no
        // error channel, and `Undef` is the shape it already uses for input it
        // cannot represent, so the fault is reported by whichever typed
        // accessor reads the field rather than read as a zero-length payload.
        "binary" => decode_binary(node.text()).map_or(Llsd::Undef, Llsd::Binary),
        "array" => Llsd::Array(
            node.children()
                .filter(roxmltree::Node::is_element)
                .map(|child| node_to_llsd(child, depth.saturating_add(1)))
                .collect(),
        ),
        "map" => Llsd::Map(parse_map(node, depth)),
        // "undef" and anything unrecognised.
        _ => Llsd::Undef,
    }
}

/// Parses an LLSD-XML `<map>` element into a key/value map, `depth` levels below
/// the document's outermost value.
fn parse_map(node: roxmltree::Node<'_, '_>, depth: usize) -> HashMap<String, Llsd> {
    let mut map = HashMap::new();
    let mut pending_key: Option<String> = None;
    for child in node.children().filter(roxmltree::Node::is_element) {
        if child.tag_name().name() == "key" {
            pending_key = Some(child.text().unwrap_or("").to_owned());
        } else if let Some(key) = pending_key.take() {
            map.insert(key, node_to_llsd(child, depth.saturating_add(1)));
        }
    }
    map
}

/// Parses a trimmed scalar from element text, falling back to `default`.
fn parse_scalar<T: std::str::FromStr>(text: Option<&str>, default: T) -> T {
    text.and_then(|text| text.trim().parse().ok())
        .unwrap_or(default)
}

/// Parses an LLSD boolean: `1`/`true` are true, everything else false.
fn parse_bool(text: Option<&str>) -> bool {
    matches!(text.map(str::trim), Some("1" | "true"))
}

/// Base64-decodes binary element text, or `None` when it does not decode.
///
/// An absent body is the empty payload a `<binary/>` element means. ASCII
/// whitespace is stripped from *throughout* the text rather than trimmed from
/// its ends, because a long base64 body is routinely line-wrapped and the
/// decoder refuses an embedded newline — trimming alone turned every wrapped
/// payload into nothing at all.
fn decode_binary(text: Option<&str>) -> Option<Vec<u8>> {
    let Some(text) = text else {
        return Some(Vec::new());
    };
    let packed: String = text.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    base64::engine::general_purpose::STANDARD
        .decode(packed)
        .ok()
}

/// Keeps a date's verbatim string when it is one the whole codec can carry, or
/// `None` when it is not.
///
/// The textual encodings carry a date as its string and so accept anything; the
/// binary one carries `f64` epoch-seconds and cannot. Admitting a string only
/// two of the three encodings can represent is what made a re-encoded date
/// silently become the epoch, so the readers do not admit it. An **absent or
/// empty** body is the epoch on purpose — that is what an empty `<date/>` and
/// `LLDate`'s default both mean — and is kept.
pub(crate) fn representable_date(text: Option<&str>) -> Option<String> {
    let text = text.unwrap_or("");
    if text.trim().is_empty() {
        return Some(String::new());
    }
    time::OffsetDateTime::parse(text, &time::format_description::well_known::Rfc3339).ok()?;
    Some(text.to_owned())
}

/// The real a textual LLSD form writes for `value`: `value` itself when it is
/// finite, and `0` when it is NaN or an infinity.
///
/// Binary LLSD carries any `f64`; notation and XML have no spelling for a
/// non-finite one that a reader accepts. The reference writes the C++ stream's
/// `nan` or `inf` into both, which its notation reader refuses — losing the
/// whole document — and its XML reader reads as `0`. Writing `0` keeps the
/// document readable and gives the value the reference's XML path ends up
/// with. Found by the `llsd_cross` fuzz target.
#[must_use]
pub(crate) const fn textual_real(value: f64) -> f64 {
    if value.is_finite() { value } else { 0.0 }
}

/// Appends `value` to `out`, escaping the XML metacharacters.
///
/// A character XML 1.0 does not allow at all — a C0 control other than tab,
/// newline and carriage return, or U+FFFE / U+FFFF — is written as `?`, which
/// is what the reference viewer's `escapeString` writes. Not even a character
/// reference may name one, so there is no faithful spelling, and writing it
/// raw made a document no XML parser reads: a string that came in as binary
/// or notation LLSD, which carry any UTF-8, could not be written as XML at
/// all. (The reference's test is `< 20` where it means `< 0x20`, so it writes
/// U+0014 to U+001F raw; this substitutes the whole range. Found by the
/// `llsd_cross` fuzz target.)
///
/// The carriage return is escaped too, as a character reference. An XML
/// parser normalises every raw `\r` (and `\r\n`) to `\n` before anything else
/// sees the text, so a string or map key written with one read back as a
/// different string. A reference is exempt from that normalisation. Found by
/// the `llsd_xml` fuzz target; the reference viewer's `escapeString` writes it
/// raw and loses it the same way, and reads the reference back correctly.
pub fn push_escaped(out: &mut String, value: &str) {
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\r' => out.push_str("&#xD;"),
            '\t' | '\n' => out.push(ch),
            '\u{0}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => out.push('?'),
            other => out.push(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    /// Nesting past the limit is refused, and refused *before* roxmltree: its
    /// element parsing recurses and overflows the stack between roughly 1000
    /// and 2000 levels, so a guard on our own walk would never be reached.
    /// Without the pre-scan this test aborts the process.
    #[test]
    fn xml_nesting_past_the_limit_is_refused_before_roxmltree() {
        let depth = 4_000_usize;
        let xml = format!(
            "<llsd>{}<integer>7</integer>{}</llsd>",
            "<array>".repeat(depth),
            "</array>".repeat(depth)
        );
        assert_eq!(
            parse_llsd_xml(&xml),
            Err(roxmltree::Error::NodesLimitReached)
        );
    }

    /// A carriage return in a string or a map key survives a write and a read.
    /// Written raw, the parser's end-of-line normalisation turned it into a
    /// newline, so the value read back was not the value written.
    #[test]
    fn a_carriage_return_survives_the_xml_round_trip() -> Result<(), roxmltree::Error> {
        let value = Llsd::Map(HashMap::from([(
            "key\r\nwith\rreturns".to_owned(),
            Llsd::Array(vec![
                Llsd::String("line\r\nbreak\r".to_owned()),
                Llsd::Uri("http://example.com/\r".to_owned()),
            ]),
        )]));
        assert_eq!(parse_llsd_xml(&value.to_llsd_xml())?, value);
        Ok(())
    }

    /// A control character XML cannot carry is written as `?`, the
    /// reference's substitute, so the document stays one a parser reads; tab,
    /// newline and carriage return are carried. Written raw, the whole
    /// document was refused — so a string that arrived as binary or notation
    /// LLSD could not be written as XML at all.
    #[test]
    fn a_control_character_xml_cannot_carry_becomes_a_question_mark() -> Result<(), roxmltree::Error>
    {
        let value = Llsd::Map(HashMap::from([(
            "key\u{1}".to_owned(),
            Llsd::Array(vec![
                Llsd::String("a\u{0}b\u{16}c\u{1f}d\te\nf\rg".to_owned()),
                Llsd::String("\u{fffe}\u{ffff}\u{7f}".to_owned()),
            ]),
        )]));
        let expected = Llsd::Map(HashMap::from([(
            "key?".to_owned(),
            Llsd::Array(vec![
                Llsd::String("a?b?c?d\te\nf\rg".to_owned()),
                Llsd::String("??\u{7f}".to_owned()),
            ]),
        )]));
        assert_eq!(parse_llsd_xml(&value.to_llsd_xml())?, expected);
        Ok(())
    }

    /// A NaN or infinite real, which only binary LLSD carries, is written as
    /// `0`: XML has no spelling for one a reader accepts. And reading a
    /// non-finite spelling gives `0` too, as the reference reads it, so no
    /// value read from XML is one its writer cannot write.
    #[test]
    fn a_non_finite_real_is_written_and_read_as_zero() -> Result<(), roxmltree::Error> {
        for real in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let xml = Llsd::Real(real).to_llsd_xml();
            assert_eq!(xml, "<llsd><real>0</real></llsd>");
        }
        for spelling in ["NaN", "nan", "inf", "-infinity", "1e999"] {
            let xml = format!("<llsd><real>{spelling}</real></llsd>");
            assert_eq!(parse_llsd_xml(&xml)?, Llsd::Real(0.0), "{spelling}");
        }
        assert_eq!(
            parse_llsd_xml("<llsd><real>-0.5</real></llsd>")?,
            Llsd::Real(-0.5)
        );
        Ok(())
    }

    /// A `<binary>` body is base64, and a long one is routinely wrapped across
    /// lines. The decoder refuses an embedded newline, and trimming only the
    /// ends left every wrapped payload decoding to *nothing* — a value a caller
    /// reads as "the sender sent no bytes".
    #[test]
    fn a_line_wrapped_binary_body_decodes() {
        assert_eq!(
            parse_llsd_xml("<llsd><binary>aGVs\n   bG8=</binary></llsd>"),
            Ok(Llsd::Binary(b"hello".to_vec()))
        );
        // An empty element is still the empty payload it means.
        assert_eq!(
            parse_llsd_xml("<llsd><binary/></llsd>"),
            Ok(Llsd::Binary(Vec::new()))
        );
    }

    /// This walk has no error channel and is lenient by design — every
    /// malformed scalar takes a default. A `<binary>` body that does not decode
    /// now takes `Undef`, the shape the walk already uses for input it cannot
    /// represent, rather than empty bytes: an undecodable payload reads as
    /// *absent* instead of as one the sender deliberately left empty, which is
    /// a distinction the caller can act on.
    #[test]
    fn a_binary_body_that_does_not_decode_reads_as_absent_not_empty() {
        assert_eq!(
            parse_llsd_xml("<llsd><binary>!!!!</binary></llsd>"),
            Ok(Llsd::Undef)
        );
        let undecodable =
            parse_llsd_xml("<llsd><map><key>k</key><binary>!!!!</binary></map></llsd>");
        assert_eq!(
            undecodable.map(|value| value.field_binary("k", "k").map(|bytes| bytes.is_some())),
            Ok(Ok(false))
        );
        // A body that *is* empty stays a present, zero-length payload.
        let empty = parse_llsd_xml("<llsd><map><key>k</key><binary/></map></llsd>");
        assert_eq!(
            empty.map(|value| value.field_binary("k", "k").map(|bytes| bytes.is_some())),
            Ok(Ok(true))
        );
    }

    /// Nesting the protocol actually produces is unaffected.
    #[test]
    fn ordinary_xml_nesting_is_untouched_by_the_limit() {
        let depth = 16_usize;
        let xml = format!(
            "<llsd>{}<integer>7</integer>{}</llsd>",
            "<array>".repeat(depth),
            "</array>".repeat(depth)
        );
        let mut expected = Llsd::Integer(7);
        for _ in 0..depth {
            expected = Llsd::Array(vec![expected]);
        }
        assert_eq!(parse_llsd_xml(&xml), Ok(expected));
    }

    /// A value nested exactly as deep as binary and notation accept — that
    /// many containers, with a scalar in the deepest — is written as XML that
    /// reads back as itself. The `<llsd>` root and the scalar leaf are
    /// elements too, and the scan counted them against the container limit,
    /// so this document was refused.
    #[test]
    fn a_value_nested_to_the_limit_survives_the_xml_round_trip() -> Result<(), roxmltree::Error> {
        let mut value = Llsd::Integer(7);
        for _ in 0..crate::MAX_NESTING_DEPTH {
            value = Llsd::Array(vec![value]);
        }
        assert_eq!(parse_llsd_xml(&value.to_llsd_xml())?, value);
        let deeper = Llsd::Array(vec![value]);
        assert_eq!(
            parse_llsd_xml(&deeper.to_llsd_xml()),
            Err(roxmltree::Error::NodesLimitReached),
            "one container more is refused, as the other forms refuse it"
        );
        Ok(())
    }

    /// The walk keeps its own guard as the backstop for the scan being a scan
    /// rather than a parser: reached at the limit, it yields `Undef` instead of
    /// recursing another level.
    #[test]
    fn the_walk_truncates_past_the_limit() {
        let xml = "<llsd><array><integer>7</integer></array></llsd>";
        let Ok(document) = roxmltree::Document::parse(xml) else {
            unreachable!("the fixture is well-formed")
        };
        let root = document.root_element();
        let mut elements = root.children().filter(roxmltree::Node::is_element);
        let Some(node) = elements.next() else {
            unreachable!("the fixture has an <array>")
        };
        assert_eq!(node_to_llsd(node, crate::MAX_NESTING_DEPTH), Llsd::Undef);
    }

    /// An absent key is lenient (`Ok(None)`), a present value of the right kind
    /// reads, and a present value of the *wrong* kind is a hard
    /// [`LlsdError::MalformedField`] rather than a silently coerced default.
    #[test]
    fn field_accessors_reject_wrong_kind_but_tolerate_absent() -> Result<(), LlsdError> {
        let map = Llsd::Map(HashMap::from([
            ("count".to_owned(), Llsd::Integer(7)),
            ("name".to_owned(), Llsd::String("region".to_owned())),
            ("missing".to_owned(), Llsd::Undef),
        ]));

        // Present, right kind.
        assert_eq!(map.field_i32("count", "count")?, Some(7));
        assert_eq!(map.field_str("name", "name")?, Some("region"));

        // Absent, or an explicit Undef, is lenient.
        assert_eq!(map.field_i32("absent", "absent")?, None);
        assert_eq!(map.field_str("missing", "missing")?, None);

        // Present but the wrong LLSD kind is a hard error carrying the field
        // label and the offending kind.
        assert_eq!(
            map.field_i32("name", "name"),
            Err(LlsdError::MalformedField {
                field: "name".into(),
                value: "string".to_owned(),
            })
        );
        assert_eq!(
            map.field_str("count", "count"),
            Err(LlsdError::MalformedField {
                field: "count".into(),
                value: "integer".to_owned(),
            })
        );
        Ok(())
    }

    /// The serde form of [`Llsd`], pinned: serde's default externally tagged enum,
    /// so every variant but `Undef` is a one-key object naming it, which keeps the
    /// variants that share a JSON shape (a string, a UUID, a date, a URI) apart.
    #[cfg(feature = "serde")]
    mod serde_tests {
        use super::Llsd;
        use pretty_assertions::assert_eq;
        use std::collections::HashMap;
        use uuid::Uuid;

        /// `value` as JSON, and read back.
        fn round_trip(value: &Llsd) -> Result<(String, Llsd), serde_json::Error> {
            let json = serde_json::to_string(value)?;
            let back = serde_json::from_str(&json)?;
            Ok((json, back))
        }

        #[test]
        fn every_variant_has_its_pinned_json_form_and_round_trips() -> Result<(), serde_json::Error>
        {
            let cases = [
                (Llsd::Undef, r#""Undef""#),
                (Llsd::Boolean(true), r#"{"Boolean":true}"#),
                (Llsd::Integer(-7), r#"{"Integer":-7}"#),
                (Llsd::Real(1.5), r#"{"Real":1.5}"#),
                (Llsd::String("text".to_owned()), r#"{"String":"text"}"#),
                (
                    Llsd::Uuid(Uuid::from_u128(0x1234)),
                    r#"{"Uuid":"00000000-0000-0000-0000-000000001234"}"#,
                ),
                (
                    Llsd::Date("2026-12-06T12:00:00Z".to_owned()),
                    r#"{"Date":"2026-12-06T12:00:00Z"}"#,
                ),
                (
                    Llsd::Uri("https://example.com/".to_owned()),
                    r#"{"Uri":"https://example.com/"}"#,
                ),
                (Llsd::Binary(vec![0, 1, 255]), r#"{"Binary":[0,1,255]}"#),
                (
                    Llsd::Array(vec![Llsd::Integer(1), Llsd::Undef]),
                    r#"{"Array":[{"Integer":1},"Undef"]}"#,
                ),
                (
                    Llsd::Map(HashMap::from([("key".to_owned(), Llsd::Boolean(false))])),
                    r#"{"Map":{"key":{"Boolean":false}}}"#,
                ),
            ];
            for (value, expected) in cases {
                let (json, back) = round_trip(&value)?;
                assert_eq!(json, expected);
                assert_eq!(back, value);
            }
            Ok(())
        }

        /// JSON has no non-finite number: `serde_json` writes one as `null`, which
        /// does not read back as a real. LLSD-XML and binary carry them; JSON is
        /// the wrong form for such a value, and reading it back says so.
        #[test]
        fn a_non_finite_real_does_not_survive_json() -> Result<(), serde_json::Error> {
            let json = serde_json::to_string(&Llsd::Real(f64::NAN))?;
            assert_eq!(json, r#"{"Real":null}"#);
            assert_eq!(serde_json::from_str::<Llsd>(&json).ok(), None);
            Ok(())
        }
    }
}
