//! The REPL's logging: an always-on trace file plus a terminal layer that
//! never corrupts the interactive prompt.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rustyline::ExternalPrinter;
use tracing_subscriber::{
    EnvFilter, Layer as _, Registry, filter::LevelFilter, layer::SubscriberExt as _,
    util::SubscriberInitExt as _,
};

use crate::error::Error;

/// A [`tracing_subscriber`] writer that routes formatted log lines through
/// rustyline's [`ExternalPrinter`] so they never corrupt the interactive prompt.
#[derive(Clone)]
pub struct PrinterWriter {
    /// The shared, locked external printer the log lines are written to.
    printer: Arc<Mutex<Box<dyn ExternalPrinter + Send>>>,
}

impl std::fmt::Debug for PrinterWriter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PrinterWriter").finish_non_exhaustive()
    }
}

impl PrinterWriter {
    /// Wrap an external printer as a cloneable, thread-safe log writer.
    #[must_use]
    pub fn new(printer: Box<dyn ExternalPrinter + Send>) -> Self {
        Self {
            printer: Arc::new(Mutex::new(printer)),
        }
    }
}

/// The per-event writer handed out by [`PrinterWriter`]: it buffers a single
/// formatted log record and emits it through the external printer on flush.
pub struct PrinterGuard {
    /// The shared external printer.
    printer: Arc<Mutex<Box<dyn ExternalPrinter + Send>>>,
    /// The bytes of the in-progress log record.
    buffer: Vec<u8>,
}

impl std::fmt::Debug for PrinterGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PrinterGuard")
            .field("buffered", &self.buffer.len())
            .finish_non_exhaustive()
    }
}

impl std::io::Write for PrinterGuard {
    /// Buffer the bytes of the formatted record.
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.buffer.extend_from_slice(buf);
        Ok(buf.len())
    }

    /// Emit the buffered record (one trailing newline trimmed) through the
    /// external printer, which redraws the prompt cleanly beneath it.
    fn flush(&mut self) -> std::io::Result<()> {
        if self.buffer.is_empty() {
            return Ok(());
        }
        let text = String::from_utf8_lossy(&self.buffer).trim_end().to_owned();
        self.buffer.clear();
        if !text.is_empty()
            && let Ok(mut printer) = self.printer.lock()
        {
            let _printed = printer.print(text);
        }
        Ok(())
    }
}

impl Drop for PrinterGuard {
    /// Flush any buffered record when the writer is dropped.
    fn drop(&mut self) {
        let _flushed = std::io::Write::flush(self);
    }
}

impl<'writer> tracing_subscriber::fmt::MakeWriter<'writer> for PrinterWriter {
    type Writer = PrinterGuard;

    /// Hand out a fresh buffering writer for one log record.
    fn make_writer(&'writer self) -> Self::Writer {
        PrinterGuard {
            printer: Arc::clone(&self.printer),
            buffer: Vec::new(),
        }
    }
}

/// The terminal log destination chosen for a run.
#[derive(Debug)]
pub enum TerminalSink {
    /// The interactive prompt-safe external printer.
    Printer(PrinterWriter),
    /// Plain standard error (replay modes, with no prompt to protect).
    Stderr,
}

/// Build the terminal and file [`EnvFilter`]s (terminal default `info`, file
/// default `trace`; override via `RUST_LOG` / `SL_REPL_LOG`).
///
/// # Errors
///
/// Returns [`Error::LogFilterParse`] if an environment directive is malformed.
fn build_filters() -> Result<(EnvFilter, EnvFilter), Error> {
    let terminal = EnvFilter::builder()
        .with_default_directive(LevelFilter::INFO.into())
        .parse(std::env::var("RUST_LOG").unwrap_or_else(|_ignored| "info".to_owned()))?;
    let file = EnvFilter::builder()
        .with_default_directive(LevelFilter::TRACE.into())
        .parse(std::env::var("SL_REPL_LOG").unwrap_or_else(|_ignored| "trace".to_owned()))?;
    Ok((terminal, file))
}

/// Split a log path into the directory the appender writes in (`.` for a bare
/// file name) and the file name.
fn log_location(log_file: &Path) -> (PathBuf, OsString) {
    let directory = log_file
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let file_name = log_file
        .file_name()
        .map_or_else(|| log_file.as_os_str().to_owned(), OsString::from);
    (directory, file_name)
}

/// Initialize the always-on file log (`trace`) plus the chosen terminal layer.
///
/// # Errors
///
/// Returns [`Error::LogFilterParse`] if a log-filter directive is malformed.
pub fn init_logging(log_file: &Path, terminal: TerminalSink) -> Result<(), Error> {
    let (terminal_filter, file_filter) = build_filters()?;
    let (directory, file_name) = log_location(log_file);
    let appender = tracing_appender::rolling::never(directory, file_name);
    let file_layer = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(appender)
        .with_filter(file_filter);
    let registry = Registry::default().with(file_layer);
    match terminal {
        TerminalSink::Printer(writer) => registry
            .with(
                tracing_subscriber::fmt::layer()
                    .with_ansi(false)
                    .with_writer(writer)
                    .with_filter(terminal_filter),
            )
            .init(),
        TerminalSink::Stderr => registry
            .with(
                tracing_subscriber::fmt::layer()
                    .with_ansi(false)
                    .with_writer(std::io::stderr)
                    .with_filter(terminal_filter),
            )
            .init(),
    }
    Ok(())
}

#[cfg(test)]
mod test {
    use super::log_location;
    use pretty_assertions::assert_eq;
    use std::ffi::OsString;
    use std::path::{Path, PathBuf};

    #[test]
    fn a_bare_log_name_lands_in_the_working_directory() {
        assert_eq!(
            log_location(Path::new("repl.log")),
            (PathBuf::from("."), OsString::from("repl.log"))
        );
        assert_eq!(
            log_location(Path::new("logs/run/repl.log")),
            (PathBuf::from("logs/run"), OsString::from("repl.log"))
        );
    }
}
