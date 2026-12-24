#![doc = include_str!("../README.md")]

pub mod error;
pub mod lines;
pub mod log;
pub mod options;
pub mod session;

pub use error::Error;
pub use lines::{
    ALREADY_LOGGED_IN_PROMPT, CRITICAL_PROMPT, InputMode, TERMS_PROMPT, feed_replay,
    is_affirmative, open_recorder, read_replay, record_line, spawn_line_editor, start_input,
    terms_prompt,
};
pub use log::{PrinterWriter, TerminalSink, init_logging};
pub use options::{
    Binary, DEFAULT_LOGIN_URI, Options, RunArgs, Subcommand, grid_login_uri, resolve_login_uri,
};
pub use session::{Flow, ReplDriver};
