//! The errors the shared half of a REPL binary can end a run with.

/// An error from a REPL binary that does not depend on its runtime.
///
/// A runtime's own failures (a tokio client's connect error, a task that could
/// not be joined) stay in the binary, which wraps this type.
#[derive(thiserror::Error, Debug)]
pub enum Error {
    /// A credentials-file or MFA-acquisition error.
    #[error("authentication error: {0}")]
    Auth(
        #[source]
        #[from]
        sl_repl::AuthError,
    ),
    /// An I/O error (reading a script, opening the log or recorder).
    #[error("I/O error: {0}")]
    Io(
        #[source]
        #[from]
        std::io::Error,
    ),
    /// A log-filter directive could not be parsed.
    #[error("error parsing log filter: {0}")]
    LogFilterParse(
        #[source]
        #[from]
        tracing_subscriber::filter::ParseError,
    ),
    /// A grid nickname could not be mapped to a login URI.
    #[error("unknown grid `{0}`; pass --login-uri explicitly")]
    UnknownGrid(String),
    /// The resolved login URI was not a valid URL.
    #[error("invalid login URI: {0}")]
    LoginUri(
        #[from]
        #[source]
        url::ParseError,
    ),
    /// The grid issued an MFA challenge but the avatar has no `mfa_command`.
    #[error("the grid requires multi-factor authentication but no mfa_command is configured")]
    MfaRequired,
    /// The grid refused the login as "already logged in" and it was not
    /// retried (a replayed run cannot ask, or the user declined).
    #[error("login rejected: {0}")]
    AlreadyLoggedIn(String),
    /// The grid held the login for its terms of service or a critical
    /// message and it was not accepted (a replayed run cannot ask, or the
    /// user declined).
    #[error("login held for acceptance: {0}")]
    TermsNotAccepted(String),
    /// The interactive line editor could not be initialized.
    #[error("could not initialize the interactive line editor")]
    LineEditor,
    /// The `--http-proxy` value could not be turned into a proxy URL.
    #[error("invalid --http-proxy value: {0}")]
    HttpProxy(String),
    /// A `check-script` file could not be read.
    #[error("{0}")]
    Repl(
        #[source]
        #[from]
        sl_repl::ReplError,
    ),
    /// A `check-script` run found errors in the script.
    #[error("the script has {0} error(s)")]
    ScriptErrors(usize),
    /// The man page could not be generated.
    #[error("error generating man page: {0}")]
    GenerateManpage(#[source] std::io::Error),
    /// The shell completion could not be generated.
    #[error("error generating shell completion: {0}")]
    GenerateShellCompletion(#[source] std::io::Error),
}
