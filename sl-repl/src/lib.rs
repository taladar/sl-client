//! Shared library for an interactive Second Life / OpenSim REPL test client.
//!
//! `sl-repl` is the sans-I/O core of the `sl-repl-tokio` and `sl-repl-bevy`
//! binaries: it parses a line of text into a [`ReplAction`] — either a
//! [`MetaCommand`] that drives the REPL itself, or a [`PendingCommand`] naming a
//! grid [`Command`](sl_proto::Command) — and the [`Registry`] turns the latter
//! into a real `Command` against a [`ReplContext`] at dispatch time.
//!
//! The pieces:
//!
//! - [`auth`] — TOML credentials, the redacting [`Secret`] newtype, and
//!   wall-clock-aligned MFA-token acquisition ([`Credentials`],
//!   [`acquire_mfa_token`]).
//! - [`login_grids`] — the grids known by nickname and the login-URI ladder
//!   every binary resolves through ([`resolve_login_uri`]).
//! - [`cooldown`] — the per-avatar login cooldown every unattended harness
//!   shares on a rate-limited grid ([`LoginCooldown`]).
//! - [`parse`] — the line classifier ([`parse_line`]).
//! - [`args`] — the tokenizer and typed argument accessors ([`Args`]).
//! - [`meta`] — REPL control lines ([`MetaCommand`]).
//! - [`registry`] — one build entry per `Command` variant ([`Registry`]), plus
//!   the [`help_lines`] a `help` / `?` line prints.
//! - [`context`] — the [`ReplContext`] placeholder-resolution interface.
//! - [`format`](mod@format) — symbolized renderers for events, commands, and
//!   diagnostics ([`format_event`], [`format_command`], [`format_diagnostic`],
//!   [`hexdump`]).
//! - [`smoke`] — the read-only [`smoke_battery`] fired by `--smoke` mode.
//! - [`record`] — the [`ScriptRecorder`] that writes a replayable `.repl`
//!   transcript of an interactive session.
//! - [`script_verbs`] — the `script` verbs ([`ScriptRequest`]) and the
//!   sans-I/O [`ScriptDriver`] that carries them out against a session, plus
//!   the gridless [`check_script`].

pub mod args;
pub mod auth;
pub mod chat_log_args;
pub mod context;
pub mod cooldown;
pub mod error;
pub mod format;
pub mod login_grids;
pub mod meta;
pub mod parse;
pub mod record;
pub mod registry;
pub mod script_verbs;
pub mod smoke;

pub use args::Args;
pub use auth::{AuthError, Avatar, Credentials, Secret, acquire_mfa_token};
pub use chat_log_args::ChatLogArgs;
pub use context::{NoContext, ReplContext, SessionContext};
pub use cooldown::{
    ADITI_ACCOUNT_POOL, ADITI_LOGIN_COOLDOWN, CooldownError, LoginCooldown, RationGrant,
};
pub use error::ReplError;
pub use format::{format_command, format_diagnostic, format_event, hexdump};
pub use login_grids::{
    BUILTIN_GRIDS, BuiltinGrid, DEFAULT_LOGIN_URI, UnknownGrid, builtin_login_uri,
    resolve_login_uri,
};
pub use meta::MetaCommand;
pub use parse::{PendingCommand, ReplAction, parse_line};
pub use record::ScriptRecorder;
pub use registry::{CommandSpec, Registry, help_lines};
pub use script_verbs::{
    ScriptCheck, ScriptDriver, ScriptLine, ScriptOutput, ScriptRequest, ScriptVerb, check_script,
    check_script_file,
};
pub use smoke::smoke_battery;
