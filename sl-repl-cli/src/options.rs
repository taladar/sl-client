//! The command line both REPL binaries take, and what it resolves to.
//!
//! The options are one derive shared by both binaries; [`Binary`] names the
//! one being run, so the help text, man page, completion script, default
//! channel and default log file all carry that binary's own name.

use std::fmt::Display;
use std::path::{Path, PathBuf};

use clap::{CommandFactory as _, FromArgMatches as _};
use sl_proto::{LoginRequest, StartLocation};
use sl_repl::{Avatar, ScriptLine, check_script_file};

use crate::error::Error;

/// The local OpenSim grid login URI used when none is otherwise resolved.
pub const DEFAULT_LOGIN_URI: &str = "http://127.0.0.1:9000/";

/// The parameters of an interactive REPL session (the default, sub-command-less
/// invocation).
#[derive(clap::Args, Debug, Clone)]
pub struct RunArgs {
    /// The TOML credentials file.
    #[clap(long, default_value = "credentials.toml", env = "SL_REPL_CREDENTIALS")]
    pub credentials: PathBuf,
    /// Which avatar in the credentials file to log in as (defaults to the file's
    /// `default_avatar`, or its sole avatar).
    #[clap(long)]
    pub avatar: Option<String>,
    /// A grid nickname (`agni`/`aditi`/`localhost`) to log in to.
    #[clap(long)]
    pub grid: Option<String>,
    /// An explicit XML-RPC login URI, overriding `--grid` and the avatar's own.
    #[clap(long)]
    pub login_uri: Option<String>,
    /// The login start location (`last`, `home`, or `uri:Region&x&y&z`).
    #[clap(long, default_value = "last")]
    pub start: StartLocation,
    /// The viewer channel reported to the grid (defaults to the binary's name).
    #[clap(long)]
    pub channel: Option<String>,
    /// The viewer version reported to the grid.
    #[clap(long, default_value = clap::crate_version!())]
    pub version: String,
    /// Replay a `.repl` script instead of reading interactively.
    #[clap(long)]
    pub script: Option<PathBuf>,
    /// Fire the read-only smoke battery once the region handshake lands.
    #[clap(long)]
    pub smoke: bool,
    /// The always-on trace log file (defaults to `<binary>.log`).
    #[clap(long)]
    pub log_file: Option<PathBuf>,
    /// Record the interactive session to a replayable `.repl` transcript.
    #[clap(long)]
    pub script_out: Option<PathBuf>,
    /// The optional local chat-log toggles (all off by default).
    #[clap(flatten)]
    pub chat_log: sl_repl::ChatLogArgs,
    /// An HTTP proxy (`host:port`) for all HTTP traffic (login, caps,
    /// asset fetches). The UDP circuit is never proxied.
    #[clap(long, env = "SL_REPL_HTTP_PROXY")]
    pub http_proxy: Option<String>,
    /// Disable the automatic server-side group / conference chat-backlog fetch
    /// (`ChatSessionRequest` "fetch history"; on by default, Second-Life only —
    /// grids without the capability never fetch either way). The explicit
    /// `fetch_session_history` command works regardless.
    #[clap(long)]
    pub no_group_chat_history: bool,
}

impl RunArgs {
    /// Install the `--http-proxy`, if one was given, through the runtime's own
    /// `set_proxy`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::HttpProxy`] if the runtime refuses the value.
    pub fn apply_http_proxy<E: Display>(
        &self,
        set_proxy: impl FnOnce(&str) -> Result<(), E>,
    ) -> Result<(), Error> {
        match self.http_proxy.as_deref() {
            Some(proxy) => {
                set_proxy(proxy).map_err(|error| Error::HttpProxy(format!("{proxy}: {error}")))
            }
            None => Ok(()),
        }
    }

    /// The login request for `avatar`, reporting `channel` to the grid.
    #[must_use]
    pub fn login_request(&self, avatar: &Avatar, channel: &str) -> LoginRequest {
        LoginRequest::new(
            avatar.first().to_owned(),
            avatar.last().to_owned(),
            avatar.password().expose().to_owned(),
            self.start.clone(),
            channel.to_owned(),
            self.version.clone(),
        )
    }
}

/// The sub-commands: a gridless script check and the packaging ones (the
/// absence of a sub-command runs a session).
#[derive(clap::Subcommand, Debug)]
pub enum Subcommand {
    /// Check an LSL source file with no grid — lex, parse and analyse it and
    /// print each finding with a caret under its source line, as the REPL's
    /// `script check` does. Exits with an error when the script has errors.
    CheckScript {
        /// The LSL source file.
        file: PathBuf,
        /// An `LSLSyntax` document (LLSD XML, e.g. OpenSim's
        /// `bin/ScriptSyntax.xml`) to check library calls and constants
        /// against; without one they are not checked.
        #[clap(long)]
        syntax: Option<PathBuf>,
    },
    /// Generate the man page.
    GenerateManpage {
        /// The target directory for man-page generation.
        #[clap(long)]
        output_dir: PathBuf,
    },
    /// Generate shell completion.
    GenerateShellCompletion {
        /// The output file for the completion script.
        #[clap(long)]
        output_file: PathBuf,
        /// Which shell to generate completion for.
        #[clap(long)]
        shell: clap_complete::aot::Shell,
    },
}

/// The top-level command-line options.
#[derive(clap::Parser, Debug)]
#[clap(
    author = clap::crate_authors!(),
    version = clap::crate_version!(),
    disable_version_flag = true,
)]
pub struct Options {
    /// The session parameters (used when no sub-command is given).
    #[clap(flatten)]
    pub run: RunArgs,
    /// The packaging sub-command, if any.
    #[clap(subcommand)]
    pub command: Option<Subcommand>,
}

/// Which REPL binary is running: the name and description its command line,
/// man page and defaults carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Binary {
    /// The binary's name (`sl-repl-tokio`, `sl-repl-bevy`).
    pub name: &'static str,
    /// The binary's one-line description, for `--help` and the man page.
    pub about: &'static str,
}

impl Binary {
    /// The clap command, under this binary's name.
    #[must_use]
    pub fn command(&self) -> clap::Command {
        Options::command()
            .name(self.name)
            .bin_name(self.name)
            .about(self.about)
    }

    /// Parse the process's command line, exiting with clap's usage message on
    /// a malformed one.
    #[must_use]
    pub fn parse(&self) -> Options {
        self.parse_from(std::env::args_os())
    }

    /// Parse `args` (the first being the program name), exiting with clap's
    /// usage message on a malformed one.
    #[must_use]
    pub fn parse_from<I, T>(&self, args: I) -> Options
    where
        I: IntoIterator<Item = T>,
        T: Into<std::ffi::OsString> + Clone,
    {
        let matches = self.command().get_matches_from(args);
        Options::from_arg_matches(&matches).unwrap_or_else(|error| error.exit())
    }

    /// The channel reported to the grid: `--channel`, or the binary's name.
    #[must_use]
    pub fn channel(&self, args: &RunArgs) -> String {
        args.channel.clone().unwrap_or_else(|| self.name.to_owned())
    }

    /// The trace log file: `--log-file`, or `<binary>.log`.
    #[must_use]
    pub fn log_file(&self, args: &RunArgs) -> PathBuf {
        args.log_file
            .clone()
            .unwrap_or_else(|| PathBuf::from(format!("{}.log", self.name)))
    }

    /// Run a sub-command: the gridless script check or a packaging one.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Repl`] when a script cannot be read,
    /// [`Error::ScriptErrors`] when it has errors, and
    /// [`Error::GenerateManpage`] / [`Error::GenerateShellCompletion`] when an
    /// artifact cannot be written.
    pub fn run_subcommand(&self, command: Subcommand) -> Result<(), Error> {
        match command {
            Subcommand::CheckScript { file, syntax } => check_script(&file, syntax.as_deref()),
            Subcommand::GenerateManpage { output_dir } => {
                clap_mangen::generate_to(self.command(), output_dir).map_err(Error::GenerateManpage)
            }
            Subcommand::GenerateShellCompletion { output_file, shell } => {
                let mut file =
                    fs_err::File::create(output_file).map_err(Error::GenerateShellCompletion)?;
                let mut command = self.command();
                clap_complete::generate(shell, &mut command, self.name, &mut file);
                Ok(())
            }
        }
    }
}

/// Run a `check-script` sub-command: print the report, and fail when the
/// script has errors.
///
/// # Errors
///
/// Returns [`Error::Repl`] when a file cannot be read, [`Error::Io`] when the
/// report cannot be written and [`Error::ScriptErrors`] when the script has
/// errors.
fn check_script(file: &Path, syntax: Option<&Path>) -> Result<(), Error> {
    let check = check_script_file(file, syntax)?;
    let mut stdout = std::io::stdout().lock();
    for line in check.lines {
        match line {
            ScriptLine::Info(text) | ScriptLine::Warn(text) => {
                std::io::Write::write_all(&mut stdout, format!("{text}\n").as_bytes())?;
            }
        }
    }
    if check.errors == 0 {
        Ok(())
    } else {
        Err(Error::ScriptErrors(check.errors))
    }
}

/// Map a grid nickname to its XML-RPC login URI, or `None` if unknown.
#[must_use]
pub fn grid_login_uri(grid: &str) -> Option<&'static str> {
    match grid.to_ascii_lowercase().as_str() {
        "agni" | "secondlife" | "sl" => Some("https://login.agni.lindenlab.com/cgi-bin/login.cgi"),
        "aditi" | "beta" => Some("https://login.aditi.lindenlab.com/cgi-bin/login.cgi"),
        "localhost" | "local" | "opensim" => Some(DEFAULT_LOGIN_URI),
        _other => None,
    }
}

/// Resolve the login URI from (in priority order) the explicit `--login-uri`,
/// `--grid`, the avatar's own `login_uri`/`grid`, and finally the local default.
///
/// # Errors
///
/// Returns [`Error::UnknownGrid`] if a grid nickname has no known login URI,
/// and [`Error::LoginUri`] if the URI it settles on is not a URL.
pub fn resolve_login_uri(args: &RunArgs, avatar: &Avatar) -> Result<url::Url, Error> {
    /// A nickname's URI, or the error naming it.
    fn by_grid(grid: &str) -> Result<&'static str, Error> {
        grid_login_uri(grid).ok_or_else(|| Error::UnknownGrid(grid.to_owned()))
    }
    let uri = if let Some(uri) = &args.login_uri {
        uri.as_str()
    } else if let Some(grid) = &args.grid {
        by_grid(grid)?
    } else if let Some(uri) = avatar.login_uri() {
        uri
    } else if let Some(grid) = avatar.grid() {
        by_grid(grid)?
    } else {
        DEFAULT_LOGIN_URI
    };
    Ok(uri.parse()?)
}

#[cfg(test)]
mod test {
    use super::{Binary, DEFAULT_LOGIN_URI, Subcommand, grid_login_uri, resolve_login_uri};
    use pretty_assertions::assert_eq;
    use sl_repl::Credentials;

    /// A binary to parse command lines as.
    const BINARY: Binary = Binary {
        name: "sl-repl-test",
        about: "a test REPL",
    };

    /// Resolve the login URI for `argv` and an avatar with the extra `fields`
    /// written into its table.
    fn resolve(argv: &[&str], fields: &str) -> Result<String, String> {
        let options =
            BINARY.parse_from(std::iter::once("sl-repl-test").chain(argv.iter().copied()));
        let text = format!(
            "[avatars.alice]\nfirst = \"Alice\"\nlast = \"Resident\"\npassword = \"pw\"\n{fields}"
        );
        let credentials =
            Credentials::from_toml_str(&text).map_err(|error| format!("credentials: {error}"))?;
        let avatar = credentials
            .select(None)
            .map_err(|error| format!("select: {error}"))?;
        resolve_login_uri(&options.run, avatar)
            .map(|uri| uri.to_string())
            .map_err(|error| error.to_string())
    }

    #[test]
    fn grid_nicknames_map_case_insensitively() {
        assert_eq!(
            grid_login_uri("ADITI"),
            Some("https://login.aditi.lindenlab.com/cgi-bin/login.cgi")
        );
        assert_eq!(grid_login_uri("opensim"), Some(DEFAULT_LOGIN_URI));
        assert_eq!(grid_login_uri("osgrid"), None);
    }

    #[test]
    fn login_uri_ladder_takes_the_first_rung_present() {
        let avatar_uri = "login_uri = \"http://avatar.example/\"\ngrid = \"aditi\"";
        assert_eq!(
            resolve(
                &["--login-uri", "http://flag.example/", "--grid", "agni"],
                avatar_uri
            ),
            Ok("http://flag.example/".to_owned())
        );
        assert_eq!(
            resolve(&["--grid", "agni"], avatar_uri),
            Ok("https://login.agni.lindenlab.com/cgi-bin/login.cgi".to_owned())
        );
        assert_eq!(
            resolve(&[], avatar_uri),
            Ok("http://avatar.example/".to_owned())
        );
        assert_eq!(
            resolve(&[], "grid = \"aditi\""),
            Ok("https://login.aditi.lindenlab.com/cgi-bin/login.cgi".to_owned())
        );
        assert_eq!(resolve(&[], ""), Ok(DEFAULT_LOGIN_URI.to_owned()));
    }

    #[test]
    fn an_unknown_grid_or_a_malformed_uri_is_refused() {
        assert_eq!(
            resolve(&["--grid", "osgrid"], ""),
            Err("unknown grid `osgrid`; pass --login-uri explicitly".to_owned())
        );
        assert_eq!(
            resolve(&[], "grid = \"osgrid\""),
            Err("unknown grid `osgrid`; pass --login-uri explicitly".to_owned())
        );
        assert!(
            resolve(&["--login-uri", "not a url"], "").is_err(),
            "a login URI that is not a URL must be refused"
        );
    }

    #[test]
    fn channel_and_log_file_default_to_the_binary_name() {
        let options = BINARY.parse_from(["sl-repl-test"]);
        assert_eq!(BINARY.channel(&options.run), "sl-repl-test");
        assert_eq!(
            BINARY.log_file(&options.run),
            std::path::PathBuf::from("sl-repl-test.log")
        );
        let options = BINARY.parse_from([
            "sl-repl-test",
            "--channel",
            "other",
            "--log-file",
            "x/y.log",
        ]);
        assert_eq!(BINARY.channel(&options.run), "other");
        assert_eq!(
            BINARY.log_file(&options.run),
            std::path::PathBuf::from("x/y.log")
        );
    }

    #[test]
    fn the_http_proxy_reaches_the_runtime_and_a_refusal_names_it() {
        let options = BINARY.parse_from(["sl-repl-test", "--http-proxy", "proxy:3128"]);
        let mut seen = None;
        let applied = options.run.apply_http_proxy(|proxy| {
            seen = Some(proxy.to_owned());
            Ok::<(), String>(())
        });
        assert!(applied.is_ok(), "an accepted proxy must not fail the run");
        assert_eq!(seen.as_deref(), Some("proxy:3128"));
        let refused = options
            .run
            .apply_http_proxy(|_proxy| Err("bad port".to_owned()))
            .map_err(|error| error.to_string());
        assert_eq!(
            refused,
            Err("invalid --http-proxy value: proxy:3128: bad port".to_owned())
        );
    }

    #[test]
    fn the_command_carries_the_binary_name() {
        assert_eq!(BINARY.command().get_name(), "sl-repl-test");
        let options = BINARY.parse_from(["sl-repl-test", "check-script", "a.lsl"]);
        assert!(
            matches!(options.command, Some(Subcommand::CheckScript { .. })),
            "the sub-command must parse under the binary's name"
        );
    }
}
