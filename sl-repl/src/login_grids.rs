//! The grids every binary knows by nickname, and the one order in which a login
//! URI is chosen.
//!
//! A credentials entry may name its grid (`grid = "aditi"`) instead of spelling
//! out a login URI, and so may a command line (`--grid aditi`); the viewer, both
//! REPLs and the end-to-end harness all resolve those nicknames here, so a grid
//! added once answers everywhere. The viewer's login screen lists the same
//! table as its built-in grids.

use crate::auth::Avatar;

/// A grid every binary knows without being told.
#[derive(Debug, Clone, Copy)]
pub struct BuiltinGrid {
    /// The names `--grid` and a credentials file's `grid` accept for it, the
    /// first of them its own.
    pub nicks: &'static [&'static str],
    /// What a login screen calls it.
    pub name: &'static str,
    /// Its login URI.
    pub login_uri: &'static str,
}

impl BuiltinGrid {
    /// Whether `nick` names this grid, in any case.
    #[must_use]
    pub fn answers_to(&self, nick: &str) -> bool {
        self.nicks
            .iter()
            .any(|known| known.eq_ignore_ascii_case(nick))
    }
}

/// The local OpenSim test grid's login URI: the default grid, and the one a
/// credentials entry naming none logs in to.
pub const DEFAULT_LOGIN_URI: &str = "http://127.0.0.1:9000/";

/// The built-in grids, the default first.
pub const BUILTIN_GRIDS: &[BuiltinGrid] = &[
    BuiltinGrid {
        nicks: &["localhost", "local", "opensim"],
        name: "Local OpenSim",
        login_uri: DEFAULT_LOGIN_URI,
    },
    BuiltinGrid {
        nicks: &["agni", "secondlife", "sl"],
        name: "Second Life",
        login_uri: "https://login.agni.lindenlab.com/cgi-bin/login.cgi",
    },
    BuiltinGrid {
        nicks: &["aditi", "beta"],
        name: "Second Life Beta",
        login_uri: "https://login.aditi.lindenlab.com/cgi-bin/login.cgi",
    },
];

/// The login URI of the built-in grid `nick` names, in any case, or `None`.
#[must_use]
pub fn builtin_login_uri(nick: &str) -> Option<&'static str> {
    BUILTIN_GRIDS
        .iter()
        .find(|grid| grid.answers_to(nick))
        .map(|grid| grid.login_uri)
}

/// A grid nickname no built-in grid answers to.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown grid `{0}`; pass --login-uri explicitly")]
pub struct UnknownGrid(pub String);

/// The login URI a session logs in to, from the first of these that is given:
/// an explicit login URI on the command line, a grid nickname on the command
/// line, the avatar's own `login_uri`, the avatar's own `grid`, and finally the
/// local test grid.
///
/// The command line wins over the credentials file, and within each a URI wins
/// over a nickname. A nickname that names no grid is an error rather than a
/// step down the ladder: a typo must not quietly log in somewhere else.
///
/// # Errors
///
/// Returns [`UnknownGrid`] for the first nickname reached that no built-in grid
/// answers to.
pub fn resolve_login_uri<'uri>(
    command_line_uri: Option<&'uri str>,
    command_line_grid: Option<&str>,
    avatar: &'uri Avatar,
) -> Result<&'uri str, UnknownGrid> {
    /// A nickname's URI, or the error naming it.
    fn by_grid(grid: &str) -> Result<&'static str, UnknownGrid> {
        builtin_login_uri(grid).ok_or_else(|| UnknownGrid(grid.to_owned()))
    }
    if let Some(uri) = command_line_uri {
        Ok(uri)
    } else if let Some(grid) = command_line_grid {
        by_grid(grid)
    } else if let Some(uri) = avatar.login_uri() {
        Ok(uri)
    } else if let Some(grid) = avatar.grid() {
        by_grid(grid)
    } else {
        Ok(DEFAULT_LOGIN_URI)
    }
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT_LOGIN_URI, UnknownGrid, builtin_login_uri, resolve_login_uri};
    use crate::auth::Credentials;
    use pretty_assertions::assert_eq;

    /// Second Life's login URI.
    const AGNI: &str = "https://login.agni.lindenlab.com/cgi-bin/login.cgi";

    /// The Second Life beta grid's login URI.
    const ADITI: &str = "https://login.aditi.lindenlab.com/cgi-bin/login.cgi";

    /// Every nick `--grid` has ever taken still answers, in any case, and an
    /// unknown one does not.
    #[test]
    fn the_builtin_nicks_answer_in_any_case() {
        for (nick, expected) in [
            ("agni", AGNI),
            ("SecondLife", AGNI),
            ("sl", AGNI),
            ("aditi", ADITI),
            ("ADITI", ADITI),
            ("beta", ADITI),
            ("localhost", DEFAULT_LOGIN_URI),
            ("local", DEFAULT_LOGIN_URI),
            ("opensim", DEFAULT_LOGIN_URI),
        ] {
            assert_eq!(builtin_login_uri(nick), Some(expected), "{nick}");
        }
        assert_eq!(builtin_login_uri("osgrid"), None);
    }

    /// Resolve with the command-line `uri` and `grid` for an avatar with the
    /// extra `fields` in its credentials table.
    fn resolve(
        uri: Option<&str>,
        grid: Option<&str>,
        fields: &str,
    ) -> Result<Result<String, UnknownGrid>, String> {
        let text = format!(
            "[avatars.alice]\nfirst = \"Alice\"\nlast = \"Resident\"\npassword = \"pw\"\n{fields}"
        );
        let credentials =
            Credentials::from_toml_str(&text).map_err(|error| format!("credentials: {error}"))?;
        let avatar = credentials
            .select(None)
            .map_err(|error| format!("select: {error}"))?;
        Ok(resolve_login_uri(uri, grid, avatar).map(str::to_owned))
    }

    /// Each rung of the ladder wins over every rung below it.
    #[test]
    fn the_first_rung_present_wins() -> Result<(), String> {
        let both = "login_uri = \"http://avatar.example/\"\ngrid = \"aditi\"";
        assert_eq!(
            resolve(Some("http://flag.example/"), Some("agni"), both)?,
            Ok("http://flag.example/".to_owned()),
            "the command line's URI over everything"
        );
        assert_eq!(
            resolve(None, Some("agni"), both)?,
            Ok(AGNI.to_owned()),
            "the command line's grid over the credentials"
        );
        assert_eq!(
            resolve(None, None, both)?,
            Ok("http://avatar.example/".to_owned()),
            "the avatar's URI over its grid"
        );
        assert_eq!(
            resolve(None, None, "grid = \"aditi\"")?,
            Ok(ADITI.to_owned())
        );
        assert_eq!(resolve(None, None, "")?, Ok(DEFAULT_LOGIN_URI.to_owned()));
        Ok(())
    }

    /// An unknown nickname stops the ladder with an error naming it, wherever it
    /// was given — and a rung above it still shadows it.
    #[test]
    fn an_unknown_nickname_is_refused_not_skipped() -> Result<(), String> {
        let unknown = Err(UnknownGrid("osgrid".to_owned()));
        assert_eq!(resolve(None, Some("osgrid"), "")?, unknown);
        assert_eq!(resolve(None, None, "grid = \"osgrid\"")?, unknown);
        assert_eq!(
            resolve(
                None,
                None,
                "grid = \"osgrid\"\nlogin_uri = \"http://avatar.example/\""
            )?,
            Ok("http://avatar.example/".to_owned()),
            "the avatar's own URI shadows its bad nickname"
        );
        assert_eq!(
            unknown.map_err(|error| error.to_string()),
            Err::<String, _>("unknown grid `osgrid`; pass --login-uri explicitly".to_owned())
        );
        Ok(())
    }
}
