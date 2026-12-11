//! The per-avatar login cooldown for a rate-limited grid (Second Life Beta,
//! aditi).
//!
//! A grid that flags an account for logging in too often must not see one
//! avatar log in more than once per [`ADITI_LOGIN_COOLDOWN`]. Every harness
//! that logs in unattended — the conformance runner, the end-to-end stage —
//! asks the same [`LoginCooldown`] before a login, so a run of one right
//! after a run of the other still waits: one guard, one set of stamps.
//!
//! The stamps live in the user's state directory
//! ([`LoginCooldown::shared`]), not in a checkout, so two worktrees of the
//! workspace share them too. Each is one file per avatar holding the RFC 3339
//! time of its last login.
//!
//! # Under a rationd grant
//!
//! rationd, the machine's resource broker, hands aditi's avatars out of the
//! `account:aditi` pool ([`ADITI_ACCOUNT_POOL`]) and admits at most one grant
//! per avatar in any two minutes, each grant being taken as one login. So the
//! first login of an avatar a grant holds has been spaced already, and
//! waiting out the stamps as well would delay it twice. A guard given the
//! grant ([`LoginCooldown::with_grant`], [`RationGrant::from_env`]) lets that
//! login go at once, and holds to the window only what rationd did not space:
//!
//! - a further login of the same avatar under the same grant (a relogin, a
//!   second backend of one end-to-end test, a session claim that runs several
//!   commands);
//! - a first login under a grant whose avatar last logged in some other way:
//!   without a grant, or as a further login of an earlier grant, which may
//!   have been moments before that grant ended;
//! - every login of an avatar the grant does not hold, and every login when
//!   there is no grant (no rationd, a run not under one).
//!
//! What the last login was is kept beside its stamp, in a `.grant` file
//! naming the stamp it belongs to, the grant and whether it was the grant's
//! first login. A stamp written by a build that does not know grants leaves
//! that file stale, so it is read as a login rationd did not space, and the
//! window applies.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::auth::Credentials;

/// How long one avatar must wait between two logins to aditi.
pub const ADITI_LOGIN_COOLDOWN: Duration = Duration::from_secs(120);

/// rationd's pool of aditi's avatars, its units named by the keys of the
/// credentials file (`primary`, `secondary`, …).
pub const ADITI_ACCOUNT_POOL: &str = "account:aditi";

/// The variable naming the grant rationd made the process.
pub const CONTEXT_VARIABLE: &str = "RATION_CONTEXT";

/// The variable carrying the units of that grant, as JSON:
/// `{"account:aditi": [{"name": "primary"}, …], …}`.
pub const UNITS_VARIABLE: &str = "RATION_UNITS";

/// The grant rationd made this process, as far as it holds avatars of one
/// account pool: rationd's admission spaced the first login of each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RationGrant {
    /// The grant's identity, [`CONTEXT_VARIABLE`].
    context: String,
    /// The `First Last` names of the avatars it holds.
    avatars: BTreeSet<String>,
}

impl RationGrant {
    /// The grant of the environment, holding the avatars of `pool` (or of a
    /// pool of a type of its avatars, `<pool>-<type>`) that `name_of` knows:
    /// it maps a unit's name, a credentials key, to the avatar's `First Last`
    /// name. `None` when there is no grant, it holds no such avatar, or it
    /// does not say which grant it is.
    ///
    /// # Errors
    ///
    /// [`CooldownError::RationUnits`] when [`UNITS_VARIABLE`] is not the JSON
    /// rationd writes.
    pub fn from_env(
        pool: &str,
        name_of: impl Fn(&str) -> Option<String>,
    ) -> Result<Option<Self>, CooldownError> {
        Self::parse(
            std::env::var(CONTEXT_VARIABLE).ok().as_deref(),
            std::env::var(UNITS_VARIABLE).ok().as_deref(),
            pool,
            name_of,
        )
    }

    /// As [`from_env`](Self::from_env), naming the units by `credentials`.
    ///
    /// # Errors
    ///
    /// As [`from_env`](Self::from_env).
    pub fn from_env_for(
        pool: &str,
        credentials: &Credentials,
    ) -> Result<Option<Self>, CooldownError> {
        Self::from_env(pool, |key| {
            credentials
                .select(Some(key))
                .ok()
                .map(|avatar| format!("{} {}", avatar.first(), avatar.last()))
        })
    }

    /// The grant `context` names, holding the avatars of `pool` among
    /// `units`, as [`from_env`](Self::from_env) reads them.
    ///
    /// # Errors
    ///
    /// As [`from_env`](Self::from_env).
    fn parse(
        context: Option<&str>,
        units: Option<&str>,
        pool: &str,
        name_of: impl Fn(&str) -> Option<String>,
    ) -> Result<Option<Self>, CooldownError> {
        let Some(units) = units.map(str::trim).filter(|units| !units.is_empty()) else {
            return Ok(None);
        };
        let units: serde_json::Map<String, serde_json::Value> = serde_json::from_str(units)
            .map_err(|error| CooldownError::RationUnits(error.to_string()))?;
        let mut avatars = BTreeSet::new();
        for (resource, pool_units) in &units {
            let of_pool = resource
                .strip_prefix(pool)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'));
            if !of_pool {
                continue;
            }
            for unit in pool_units.as_array().into_iter().flatten() {
                let key = unit
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .ok_or_else(|| {
                        CooldownError::RationUnits(format!(
                            "a unit of {resource} without a name: {unit}"
                        ))
                    })?;
                // A unit the credentials do not name is no avatar this run
                // logs in as.
                avatars.extend(name_of(key));
            }
        }
        let Some(context) = context.map(str::trim).filter(|context| !context.is_empty()) else {
            return Ok(None);
        };
        Ok((!avatars.is_empty()).then(|| Self {
            context: context.to_owned(),
            avatars,
        }))
    }

    /// Whether the grant holds `avatar` (its `First Last` name).
    #[must_use]
    pub fn holds(&self, avatar: &str) -> bool {
        self.avatars.contains(avatar)
    }
}

/// What the `.grant` file beside a stamp says of the login it stamped.
#[derive(Debug, PartialEq, Eq)]
struct GrantNote {
    /// The grant it was made under.
    context: String,
    /// Whether it was that grant's first login of the avatar, which
    /// rationd's admission spaced.
    first: bool,
}

/// The word a `.grant` file gives a grant's first login.
const FIRST: &str = "first";

/// The word a `.grant` file gives a further login under a grant.
const AGAIN: &str = "again";

/// How far past the window a waited-out login lands, so its stamp is
/// unambiguously outside the previous one's window.
const MARGIN: Duration = Duration::from_secs(1);

/// The per-avatar login stamps, and the window they are held to.
#[expect(
    clippy::module_name_repetitions,
    reason = "`LoginCooldown` is the name every harness imports it by"
)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginCooldown {
    /// Where the stamps are.
    dir: PathBuf,
    /// How long after a login the next one must wait.
    window: Duration,
    /// The rationd grant the logins are made under, if any.
    grant: Option<RationGrant>,
}

impl LoginCooldown {
    /// The guard every harness shares: stamps under the user's state
    /// directory (`$XDG_STATE_HOME/sl-client/login-cooldown` on Linux), held
    /// to [`ADITI_LOGIN_COOLDOWN`].
    ///
    /// # Errors
    ///
    /// [`CooldownError::NoStateDir`] when the platform names no home
    /// directory to find it under.
    pub fn shared() -> Result<Self, CooldownError> {
        let dirs = directories::ProjectDirs::from("net", "taladar", "sl-client")
            .ok_or(CooldownError::NoStateDir)?;
        let state = dirs.state_dir().unwrap_or_else(|| dirs.data_local_dir());
        Ok(Self::under(state.join("login-cooldown")))
    }

    /// A guard keeping its stamps in `dir`, held to
    /// [`ADITI_LOGIN_COOLDOWN`].
    #[must_use]
    pub fn under(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            window: ADITI_LOGIN_COOLDOWN,
            grant: None,
        }
    }

    /// The same stamps held to another window — for a test that cannot wait
    /// two minutes.
    #[must_use]
    pub const fn with_window(mut self, window: Duration) -> Self {
        self.window = window;
        self
    }

    /// The same stamps, the logins made under `grant`: its first login of an
    /// avatar it holds does not wait (the module's § Under a rationd grant).
    #[must_use]
    pub fn with_grant(mut self, grant: Option<RationGrant>) -> Self {
        self.grant = grant;
        self
    }

    /// The grant's identity, when it holds `avatar`.
    fn grant_of(&self, avatar: &str) -> Option<&str> {
        self.grant
            .as_ref()
            .filter(|grant| grant.holds(avatar))
            .map(|grant| grant.context.as_str())
    }

    /// The `.grant` file beside the stamp of `avatar`.
    fn note_path(&self, avatar: &str) -> PathBuf {
        self.stamp_path(avatar).with_extension("grant")
    }

    /// The stamp of `avatar` as written, and the time it holds.
    fn read_stamp(&self, avatar: &str) -> Option<(String, OffsetDateTime)> {
        let text = fs_err::read_to_string(self.stamp_path(avatar)).ok()?;
        let text = text.trim().to_owned();
        let time = OffsetDateTime::parse(&text, &Rfc3339).ok()?;
        Some((text, time))
    }

    /// What the `.grant` file says of the login stamped `stamp`: nothing when
    /// there is none, or it belongs to another stamp.
    fn read_note(&self, avatar: &str, stamp: &str) -> Option<GrantNote> {
        let text = fs_err::read_to_string(self.note_path(avatar)).ok()?;
        let mut lines = text.lines().map(str::trim);
        if lines.next()? != stamp {
            return None;
        }
        let context = lines.next()?.to_owned();
        let first = match lines.next()? {
            FIRST => true,
            AGAIN => false,
            _ => return None,
        };
        Some(GrantNote { context, first })
    }

    /// Whether rationd spaced a login of `avatar` now from its last one: the
    /// grant holds it, and the last was the first login of another grant.
    fn spaced_by_grant(&self, avatar: &str, stamp: &str) -> bool {
        self.grant_of(avatar).is_some_and(|context| {
            self.read_note(avatar, stamp)
                .is_some_and(|note| note.first && note.context != context)
        })
    }

    /// Where the stamps are.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The stamp file of `avatar` (its `First Last` name).
    #[must_use]
    pub fn stamp_path(&self, avatar: &str) -> PathBuf {
        let stem: String = avatar
            .chars()
            .map(|character| {
                if character.is_ascii_alphanumeric() || character == '-' || character == '_' {
                    character
                } else {
                    '_'
                }
            })
            .collect();
        self.dir.join(format!("{stem}.timestamp"))
    }

    /// How long `avatar` must still wait before its next login: zero when it
    /// has no stamp, an unreadable one, or one older than the window, and
    /// when the guard's grant holds it and rationd spaced this login from the
    /// last (the module's § Under a rationd grant).
    #[must_use]
    pub fn remaining(&self, avatar: &str) -> Duration {
        let Some((stamp, previous)) = self.read_stamp(avatar) else {
            return Duration::ZERO;
        };
        if self.spaced_by_grant(avatar, &stamp) {
            return Duration::ZERO;
        }
        let elapsed = OffsetDateTime::now_utc()
            .unix_timestamp()
            .saturating_sub(previous.unix_timestamp());
        // A stamp from the future (a clock that stepped back) counts as just
        // now, so the whole window is waited rather than none of it.
        let elapsed = Duration::from_secs(u64::try_from(elapsed).unwrap_or(0));
        self.window.saturating_sub(elapsed)
    }

    /// How long to sleep before logging `avatar` in, the margin included —
    /// zero when it may log in now. Sleep that long, then [`stamp`](Self::stamp).
    #[must_use]
    pub fn wait_time(&self, avatar: &str) -> Duration {
        let remaining = self.remaining(avatar);
        if remaining.is_zero() {
            Duration::ZERO
        } else {
            remaining.saturating_add(MARGIN)
        }
    }

    /// Record a login of `avatar` now, and, beside the stamp, whether it is
    /// the first login of the guard's grant, a further one, or one made
    /// without a grant that holds it.
    ///
    /// # Errors
    ///
    /// [`CooldownError::Io`] when the stamp cannot be written,
    /// [`CooldownError::Clock`] when the time cannot be formatted.
    pub fn stamp(&self, avatar: &str) -> Result<(), CooldownError> {
        // Read before the stamp is replaced: whether this grant logged the
        // avatar in already.
        let note = self.grant_of(avatar).map(|context| {
            let again = self.read_stamp(avatar).is_some_and(|(stamp, _time)| {
                self.read_note(avatar, &stamp)
                    .is_some_and(|note| note.context == context)
            });
            (context, if again { AGAIN } else { FIRST })
        });
        let now = OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .map_err(|error| CooldownError::Clock(error.to_string()))?;
        fs_err::create_dir_all(&self.dir).map_err(CooldownError::Io)?;
        fs_err::write(self.stamp_path(avatar), &now).map_err(CooldownError::Io)?;
        let note_path = self.note_path(avatar);
        match note {
            Some((context, which)) => {
                fs_err::write(note_path, format!("{now}\n{context}\n{which}\n"))
                    .map_err(CooldownError::Io)
            }
            // A note left from an earlier login no longer matches the stamp,
            // which already makes it void; removing it keeps that plain.
            None => match fs_err::remove_file(note_path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    Err(CooldownError::Io(error))
                }
                Ok(()) | Err(_) => Ok(()),
            },
        }
    }

    /// Let `avatar` log in now, and stamp it — or refuse while its cooldown
    /// runs.
    ///
    /// # Errors
    ///
    /// [`CooldownError::Active`] while the window of its last login is still
    /// open (nothing is stamped then), or as [`stamp`](Self::stamp).
    pub fn claim(&self, avatar: &str) -> Result<(), CooldownError> {
        let remaining = self.remaining(avatar);
        if !remaining.is_zero() {
            return Err(CooldownError::Active {
                avatar: avatar.to_owned(),
                remaining,
            });
        }
        self.stamp(avatar)
    }
}

/// Why the cooldown refused a login or could not be kept.
#[expect(
    clippy::module_name_repetitions,
    reason = "`CooldownError` reads best as this module's public error name"
)]
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum CooldownError {
    /// The avatar logged in less than a window ago.
    #[error(
        "avatar {avatar} logged in less than the cooldown ago; wait {} s more",
        remaining.as_secs().saturating_add(1)
    )]
    Active {
        /// The avatar.
        avatar: String,
        /// How much of the window is left.
        remaining: Duration,
    },
    /// The platform names no directory to keep the stamps in.
    #[error("no home directory to keep the login-cooldown stamps under")]
    NoStateDir,
    /// A stamp could not be read or written.
    #[error("the login-cooldown stamp: {0}")]
    Io(#[source] std::io::Error),
    /// The time could not be formatted.
    #[error("formatting the login time: {0}")]
    Clock(String),
    /// rationd's [`UNITS_VARIABLE`] could not be read.
    #[error("{UNITS_VARIABLE}: {0}")]
    RationUnits(String),
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use pretty_assertions::assert_eq;

    use super::{ADITI_ACCOUNT_POOL, CooldownError, LoginCooldown, RationGrant};

    /// The `First Last` name of a credentials key in the grant tests.
    fn name_of(key: &str) -> Option<String> {
        match key {
            "primary" => Some("Test One".to_owned()),
            "secondary" => Some("Test Two".to_owned()),
            _ => None,
        }
    }

    /// A grant `context` holding the avatar `primary` of aditi's pool.
    fn grant(context: &str) -> Result<Option<RationGrant>, CooldownError> {
        RationGrant::parse(
            Some(context),
            Some(r#"{"account:aditi": [{"name": "primary"}]}"#),
            ADITI_ACCOUNT_POOL,
            name_of,
        )
    }

    /// Whether `guard` holds `avatar` to (most of) the window now.
    fn waits(guard: &LoginCooldown, avatar: &str) -> bool {
        guard.remaining(avatar) > Duration::from_secs(110)
    }

    /// A grant holds the avatars of the pool, and of a pool of a type of its
    /// avatars, that the credentials name; other resources, a pool merely
    /// named alike and unknown units are not its avatars. No units, none of
    /// the pool or no context is no grant; units that do not read are an
    /// error.
    #[test]
    fn a_grant_holds_the_named_avatars_of_its_pool() -> Result<(), CooldownError> {
        let units = r#"{
            "account:aditi": [{"name": "primary"}, {"name": "quaternary"}],
            "account:aditi-estate": [{"name": "secondary", "data": {}}],
            "account:aditial": [{"name": "primary"}],
            "worktree:/repo": [{"name": "wt1"}]
        }"#;
        let parsed = RationGrant::parse(Some("ctx"), Some(units), ADITI_ACCOUNT_POOL, name_of)?;
        let Some(parsed) = parsed else {
            return Err(CooldownError::RationUnits("no grant".to_owned()));
        };
        assert!(parsed.holds("Test One") && parsed.holds("Test Two"));
        assert_eq!(parsed.avatars.len(), 2);
        let none = |context: Option<&str>, units: Option<&str>| {
            RationGrant::parse(context, units, ADITI_ACCOUNT_POOL, name_of)
        };
        assert_eq!(none(Some("ctx"), None)?, None);
        assert_eq!(
            none(
                Some("ctx"),
                Some(r#"{"account:opensim": [{"name": "primary"}]}"#)
            )?,
            None
        );
        assert_eq!(none(None, Some(units))?, None);
        assert!(matches!(
            none(Some("ctx"), Some("not json")),
            Err(CooldownError::RationUnits(_))
        ));
        assert!(matches!(
            none(Some("ctx"), Some(r#"{"account:aditi": [{}]}"#)),
            Err(CooldownError::RationUnits(_))
        ));
        Ok(())
    }

    /// Under a grant, an avatar's first login goes at once after the first
    /// login of another grant, and a further login of the same grant waits.
    /// A grant's first login after a further login of another grant, after a
    /// login without a grant, or after a stamp whose note is stale waits; so
    /// does every login without a grant, and one of an avatar the grant does
    /// not hold.
    #[test]
    fn rationd_spaces_only_a_grants_first_login() -> Result<(), CooldownError> {
        let dir = scratch("grant");
        let plain = LoginCooldown::under(&dir);
        let under = |context: &str| -> Result<LoginCooldown, CooldownError> {
            Ok(LoginCooldown::under(&dir).with_grant(grant(context)?))
        };

        let first = under("a")?;
        assert_eq!(first.remaining("Test One"), Duration::ZERO);
        first.stamp("Test One")?;
        assert!(waits(&first, "Test One"), "a relogin under the same grant");
        assert!(
            !waits(&under("b")?, "Test One"),
            "the next grant, spaced by rationd"
        );
        first.stamp("Test One")?;
        assert!(
            waits(&under("b")?, "Test One"),
            "after a further login of a grant"
        );

        under("c")?.stamp("Test One")?;
        assert!(waits(&plain, "Test One"), "without a grant");
        assert!(!waits(&under("d")?, "Test One"));
        plain.stamp("Test One")?;
        assert!(
            !plain.note_path("Test One").exists(),
            "a login without a grant"
        );
        assert!(
            waits(&under("e")?, "Test One"),
            "after a login without a grant"
        );

        under("f")?.stamp("Test Two")?;
        assert!(
            !under("f")?.note_path("Test Two").exists(),
            "not the grant's avatar"
        );
        assert!(
            waits(&under("g")?, "Test Two"),
            "an avatar the grant does not hold"
        );

        // A build that knows no grants writes the stamp alone.
        fs_err::write(
            plain.stamp_path("Test One"),
            time::OffsetDateTime::now_utc()
                .format(&time::format_description::well_known::Rfc3339)
                .map_err(|error| CooldownError::Clock(error.to_string()))?,
        )
        .map_err(CooldownError::Io)?;
        assert!(waits(&under("h")?, "Test One"), "a stale note");
        let _gone = fs_err::remove_dir_all(&dir);
        Ok(())
    }

    /// A fresh stamp directory for one test.
    fn scratch(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("sl-repl-cooldown-{name}-{}", std::process::id()));
        let _gone = fs_err::remove_dir_all(&dir);
        dir
    }

    /// An avatar with no stamp may log in; once claimed, it may not until the
    /// window has passed, and the refusal says how long is left. Another
    /// avatar is not held by the first one's stamp.
    #[test]
    fn a_claim_holds_that_avatar_for_the_window() -> Result<(), CooldownError> {
        let dir = scratch("claim");
        let guard = LoginCooldown::under(&dir);
        assert_eq!(guard.remaining("Test One"), Duration::ZERO);
        assert_eq!(guard.wait_time("Test One"), Duration::ZERO);
        guard.claim("Test One")?;
        let remaining = guard.remaining("Test One");
        assert!(
            remaining > Duration::from_secs(110) && remaining <= Duration::from_secs(120),
            "{remaining:?} left just after a login"
        );
        assert!(guard.wait_time("Test One") > remaining, "the margin");
        assert!(matches!(
            guard.claim("Test One"),
            Err(CooldownError::Active { avatar, .. }) if avatar == "Test One"
        ));
        guard.claim("Test Two")?;
        let _gone = fs_err::remove_dir_all(&dir);
        Ok(())
    }

    /// Once the window has passed, the avatar may log in again.
    #[test]
    fn a_stamp_older_than_the_window_does_not_hold() -> Result<(), CooldownError> {
        let dir = scratch("expired");
        let guard = LoginCooldown::under(&dir).with_window(Duration::ZERO);
        guard.claim("Test One")?;
        guard.claim("Test One")?;
        let _gone = fs_err::remove_dir_all(&dir);
        Ok(())
    }

    /// A name is a file stem with every character a path could misread
    /// replaced.
    #[test]
    fn the_stamp_file_is_named_after_the_avatar() {
        let guard = LoginCooldown::under("/stamps");
        assert_eq!(
            guard.stamp_path("Test One/../x"),
            std::path::PathBuf::from("/stamps/Test_One____x.timestamp")
        );
    }
}
