//! Where the REPL's lines come from: the interactive line editor, or a
//! replayed script or standard input.
//!
//! Lines are handed to the runtime through a closure that returns `false`
//! once the receiving end has gone, so the same threads feed a tokio channel
//! and a crossbeam one.

use std::io::IsTerminal as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

use rustyline::error::ReadlineError;
use rustyline::{DefaultEditor, ExternalPrinter};
use sl_proto::LoginRejectKind;
use sl_repl::{Avatar, MetaCommand, ReplAction, ScriptRecorder, parse_line};

use crate::error::Error;
use crate::log::{PrinterWriter, TerminalSink, init_logging};

/// The question asked when the grid refuses a login as "already logged in".
pub const ALREADY_LOGGED_IN_PROMPT: &str = "You appear to be already logged in (a prior session \
                                            may not have closed cleanly). Retry the login? [y/N]";

/// The question asked under the terms of service a grid holds the login for.
pub const TERMS_PROMPT: &str = "The grid holds the login until you accept its terms of service \
                                (above). Do you accept them? [y/N]";

/// The question asked under the critical message a grid holds the login for.
pub const CRITICAL_PROMPT: &str = "The grid holds the login until you have read its message \
                                   (above). Continue logging in? [y/N]";

/// The question to ask under what a grid held the login for, the refusal
/// classified as `kind`: [`TERMS_PROMPT`] or [`CRITICAL_PROMPT`], or `None` for
/// a refusal of any other kind.
#[must_use]
pub const fn terms_prompt(kind: LoginRejectKind) -> Option<&'static str> {
    if matches!(kind, LoginRejectKind::Tos) {
        Some(TERMS_PROMPT)
    } else if matches!(kind, LoginRejectKind::CriticalMessage) {
        Some(CRITICAL_PROMPT)
    } else {
        None
    }
}

/// Where the interactive REPL gets its input lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputMode {
    /// Read interactively from a terminal via the line editor.
    Interactive,
    /// Replay a `.repl` script file (honouring its `sleep` directives).
    Script(PathBuf),
    /// Replay lines piped on standard input (a non-terminal stdin).
    Stdin,
}

impl InputMode {
    /// Decide where the REPL reads its input lines from: the `--script` file,
    /// else the terminal, else piped standard input.
    #[must_use]
    pub fn detect(script: Option<&Path>) -> Self {
        if let Some(path) = script {
            return Self::Script(path.to_path_buf());
        }
        if std::io::stdin().is_terminal() {
            Self::Interactive
        } else {
            Self::Stdin
        }
    }

    /// Whether lines are typed at a prompt (and a question can be answered).
    #[must_use]
    pub const fn is_interactive(&self) -> bool {
        matches!(self, Self::Interactive)
    }
}

/// Read the replay lines for a non-interactive mode, or `None` when interactive.
///
/// # Errors
///
/// Returns [`Error::Io`] if the script file or standard input cannot be read.
pub fn read_replay(mode: &InputMode) -> Result<Option<Vec<String>>, Error> {
    let text = match mode {
        InputMode::Interactive => return Ok(None),
        InputMode::Script(path) => fs_err::read_to_string(path)?,
        InputMode::Stdin => std::io::read_to_string(std::io::stdin())?,
    };
    Ok(Some(text.lines().map(str::to_owned).collect()))
}

/// Spawn the blocking line-editor thread and return its external printer once
/// the editor is up. The thread forwards each entered line through
/// `send_line` until end-of-file or until `send_line` reports the receiver
/// gone.
///
/// # Errors
///
/// Returns [`Error::LineEditor`] if the editor or its printer cannot be
/// created (the thread logs which).
pub fn spawn_line_editor(
    mut send_line: impl FnMut(String) -> bool + Send + 'static,
) -> Result<Box<dyn ExternalPrinter + Send>, Error> {
    let (printer_tx, printer_rx) = std::sync::mpsc::channel();
    let _editor = std::thread::spawn(move || {
        let mut editor = match DefaultEditor::new() {
            Ok(editor) => editor,
            Err(error) => {
                tracing::error!("could not create the line editor: {error}");
                return;
            }
        };
        match editor.create_external_printer() {
            Ok(printer) => {
                let boxed: Box<dyn ExternalPrinter + Send> = Box::new(printer);
                if printer_tx.send(boxed).is_err() {
                    return;
                }
            }
            Err(error) => {
                tracing::error!("could not create the external printer: {error}");
                return;
            }
        }
        loop {
            match editor.readline("> ") {
                Ok(line) => {
                    let _added = editor.add_history_entry(line.as_str());
                    if !send_line(line) {
                        break;
                    }
                }
                Err(ReadlineError::Interrupted) => {}
                Err(ReadlineError::Eof) => break,
                Err(error) => {
                    tracing::warn!("line editor error: {error}");
                    break;
                }
            }
        }
    });
    printer_rx.recv().map_err(|_closed| Error::LineEditor)
}

/// Feed replay `lines` through `send_line`, sleeping on each `sleep`
/// directive so the replay reproduces the original pacing. Blocks; run it on
/// its own thread.
pub fn feed_replay(lines: Vec<String>, mut send_line: impl FnMut(String) -> bool) {
    for raw in lines {
        if let Ok(Some(ReplAction::Meta(MetaCommand::Sleep(duration)))) = parse_line(&raw) {
            std::thread::sleep(duration);
            continue;
        }
        if !send_line(raw) {
            break;
        }
    }
}

/// Start the input for `mode` and the logging that goes with it: the line
/// editor and a prompt-safe terminal log when interactive, otherwise a
/// replay thread and a plain standard-error log. Lines go through
/// `send_line`; the input has ended once it is dropped.
///
/// # Errors
///
/// Returns [`Error::LineEditor`] if the editor cannot start,
/// [`Error::LogFilterParse`] on a malformed log filter and [`Error::Io`] if
/// the replayed lines cannot be read.
pub fn start_input(
    mode: &InputMode,
    log_file: &Path,
    send_line: impl FnMut(String) -> bool + Send + 'static,
) -> Result<(), Error> {
    match read_replay(mode)? {
        None => {
            let printer = spawn_line_editor(send_line)?;
            init_logging(log_file, TerminalSink::Printer(PrinterWriter::new(printer)))
        }
        Some(lines) => {
            init_logging(log_file, TerminalSink::Stderr)?;
            let _feeder = std::thread::spawn(move || feed_replay(lines, send_line));
            Ok(())
        }
    }
}

/// Whether an answer to a yes/no question is affirmative (`y`/`yes`/`retry`,
/// in any case and with surrounding space); anything else is "no".
#[must_use]
pub fn is_affirmative(answer: &str) -> bool {
    matches!(
        answer.trim().to_ascii_lowercase().as_str(),
        "y" | "yes" | "retry"
    )
}

/// Open the `--script-out` transcript recorder — only for an interactive run,
/// since a replay is already a script — headed with the grid and avatar.
///
/// # Errors
///
/// Returns [`Error::Io`] if the transcript cannot be created.
pub fn open_recorder(
    script_out: Option<&Path>,
    mode: &InputMode,
    login_uri: &url::Url,
    avatar: &Avatar,
) -> Result<Option<ScriptRecorder>, Error> {
    let Some(path) = script_out.filter(|_path| mode.is_interactive()) else {
        return Ok(None);
    };
    let mut recorder = ScriptRecorder::create(path)?;
    recorder.comment(&format!("grid {login_uri}"))?;
    recorder.comment(&format!("avatar {} {}", avatar.first(), avatar.last()))?;
    Ok(Some(recorder))
}

/// Record one input line to the transcript, if one is open, logging a write
/// that fails.
pub fn record_line(recorder: Option<&mut ScriptRecorder>, raw: &str) {
    if let Some(recorder) = recorder
        && let Err(error) = recorder.record(raw, Instant::now())
    {
        tracing::warn!("could not record line: {error}");
    }
}

#[cfg(test)]
mod test {
    use super::{InputMode, feed_replay, is_affirmative, read_replay};
    use pretty_assertions::assert_eq;
    use std::path::{Path, PathBuf};

    #[test]
    fn only_yes_retry_and_y_are_affirmative() {
        for answer in ["y", "Y", " yes ", "RETRY"] {
            assert!(is_affirmative(answer), "{answer:?} must be affirmative");
        }
        for answer in ["", "n", "no", "yess", "ok"] {
            assert!(
                !is_affirmative(answer),
                "{answer:?} must not be affirmative"
            );
        }
    }

    #[test]
    fn a_script_path_wins_over_the_terminal() {
        assert_eq!(
            InputMode::detect(Some(Path::new("a.repl"))),
            InputMode::Script(PathBuf::from("a.repl"))
        );
        assert!(
            !InputMode::Script(PathBuf::from("a.repl")).is_interactive(),
            "a replayed script cannot answer a question"
        );
    }

    #[test]
    fn interactive_input_has_no_replay_lines() {
        assert!(
            matches!(read_replay(&InputMode::Interactive), Ok(None)),
            "an interactive run replays nothing"
        );
    }

    #[test]
    fn replay_skips_sleeps_and_stops_when_the_receiver_goes() {
        let lines = ["# start", "sleep 0", "agent_update", "logout", "never"]
            .map(str::to_owned)
            .to_vec();
        let mut sent = Vec::new();
        feed_replay(lines, |line| {
            let more = line != "logout";
            sent.push(line);
            more
        });
        assert_eq!(sent, ["# start", "agent_update", "logout"]);
    }
}
