#![doc = include_str!("../../README.md")]

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::IsTerminal as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bevy::app::ScheduleRunnerPlugin;
use bevy::prelude::*;
use crossbeam_channel::{Receiver, Sender, TryRecvError, unbounded};
use rustyline::error::ReadlineError;
use rustyline::{DefaultEditor, ExternalPrinter};
use sl_client_bevy::{
    AccountDirsConfig, AgentKey, ChatLogConfig, ClientDirectories, Command, InventoryCacheConfig,
    LoginFailure, LoginParams, LoginRequest, MfaChallenge, SlCapabilities, SlClientPlugin,
    SlCommand, SlDiagnostic, SlEvent, SlIdentity, SlLoginRejected, SlMfaChallenge, SlSessionEvent,
    StartLocation, Uuid,
};
use sl_repl::{
    Avatar, Credentials, MetaCommand, ReplAction, ScriptDriver, ScriptLine, ScriptOutput,
    ScriptRecorder, SessionContext, check_script_file, format_command, format_diagnostic,
    format_event, help_lines, parse_line, smoke_battery,
};
use tracing::{error, info, warn};
use tracing_subscriber::{
    EnvFilter, Layer as _, Registry, filter::LevelFilter, layer::SubscriberExt as _,
    util::SubscriberInitExt as _,
};

/// The local OpenSim grid login URI used when none is otherwise resolved.
const DEFAULT_LOGIN_URI: &str = "http://127.0.0.1:9000/";

/// How often the headless Bevy schedule runner ticks the session.
const TICK_INTERVAL: Duration = Duration::from_millis(10);

/// An error from the REPL binary.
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
    /// The interactive line editor could not be initialized.
    #[error("could not initialize the interactive line editor")]
    LineEditor,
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

/// The parameters of an interactive REPL session (the default, sub-command-less
/// invocation).
#[derive(clap::Args, Debug, Clone)]
pub struct RunArgs {
    /// The TOML credentials file.
    #[clap(long, default_value = "credentials.toml", env = "SL_REPL_CREDENTIALS")]
    credentials: PathBuf,
    /// Which avatar in the credentials file to log in as (defaults to the file's
    /// `default_avatar`, or its sole avatar).
    #[clap(long)]
    avatar: Option<String>,
    /// A grid nickname (`agni`/`aditi`/`localhost`) to log in to.
    #[clap(long)]
    grid: Option<String>,
    /// An explicit XML-RPC login URI, overriding `--grid` and the avatar's own.
    #[clap(long)]
    login_uri: Option<String>,
    /// The login start location (`last`, `home`, or `uri:Region&x&y&z`).
    #[clap(long, default_value = "last")]
    start: StartLocation,
    /// The viewer channel reported to the grid.
    #[clap(long, default_value = "sl-repl-bevy")]
    channel: String,
    /// The viewer version reported to the grid.
    #[clap(long, default_value = clap::crate_version!())]
    version: String,
    /// Replay a `.repl` script instead of reading interactively.
    #[clap(long)]
    script: Option<PathBuf>,
    /// Fire the read-only smoke battery once the region handshake lands.
    #[clap(long)]
    smoke: bool,
    /// The always-on trace log file.
    #[clap(long, default_value = "sl-repl-bevy.log")]
    log_file: PathBuf,
    /// Record the interactive session to a replayable `.repl` transcript.
    #[clap(long)]
    script_out: Option<PathBuf>,
    /// The optional local chat-log toggles (all off by default).
    #[clap(flatten)]
    chat_log: sl_repl::ChatLogArgs,
    /// Disable the automatic server-side group / conference chat-backlog fetch
    /// (`ChatSessionRequest` "fetch history"; on by default, Second-Life only —
    /// grids without the capability never fetch either way). The explicit
    /// `fetch_session_history` command works regardless.
    #[clap(long)]
    no_group_chat_history: bool,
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
    name = "sl-repl-bevy",
    about = clap::crate_description!(),
    author = clap::crate_authors!(),
    version = clap::crate_version!(),
    disable_version_flag = true,
)]
struct Options {
    /// The session parameters (used when no sub-command is given).
    #[clap(flatten)]
    run: RunArgs,
    /// The packaging sub-command, if any.
    #[clap(subcommand)]
    command: Option<Subcommand>,
}

/// Where the interactive REPL gets its input lines.
#[derive(Debug)]
enum InputMode {
    /// Read interactively from a terminal via the line editor.
    Interactive,
    /// Replay a `.repl` script file (honouring its `sleep` directives).
    Script(PathBuf),
    /// Replay lines piped on standard input (a non-terminal stdin).
    Stdin,
}

/// A [`tracing_subscriber`] writer that routes formatted log lines through
/// rustyline's [`ExternalPrinter`] so they never corrupt the interactive prompt.
#[derive(Clone)]
struct PrinterWriter {
    /// The shared, locked external printer the log lines are written to.
    printer: Arc<Mutex<Box<dyn ExternalPrinter + Send>>>,
}

impl PrinterWriter {
    /// Wrap an external printer as a cloneable, thread-safe log writer.
    fn new(printer: Box<dyn ExternalPrinter + Send>) -> Self {
        Self {
            printer: Arc::new(Mutex::new(printer)),
        }
    }
}

/// The per-event writer handed out by [`PrinterWriter`]: it buffers a single
/// formatted log record and emits it through the external printer on flush.
struct PrinterGuard {
    /// The shared external printer.
    printer: Arc<Mutex<Box<dyn ExternalPrinter + Send>>>,
    /// The bytes of the in-progress log record.
    buffer: Vec<u8>,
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
enum TerminalSink {
    /// The interactive prompt-safe external printer.
    Printer(PrinterWriter),
    /// Plain standard error (replay modes, with no prompt to protect).
    Stderr,
}

/// The REPL driver's per-run state, kept as a Bevy resource.
#[derive(Resource, Debug)]
struct ReplState {
    /// The placeholder context, seeded from login facts and updated from events.
    ctx: SessionContext,
    /// Whether to fire the read-only smoke battery on the region handshake.
    smoke: bool,
    /// Whether the smoke battery has already been fired this run.
    smoke_fired: bool,
    /// The logged-in avatar's agent id, once known.
    self_agent: Option<Uuid>,
    /// Where the input is: open, or ended and the logout sent or still held
    /// back by a `script` verb.
    input: InputState,
    /// The `script` verbs.
    scripts: ScriptDriver,
    /// The lines held back while a `script` verb is in progress.
    held: VecDeque<String>,
}

/// Where the REPL's input is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InputState {
    /// Lines may still arrive.
    Open,
    /// The input ended; the logout waits for the held lines and verbs.
    Ended,
    /// The logout has been sent.
    LoggedOut,
}

/// The line-input channel, kept as a Bevy resource.
#[derive(Resource, Debug)]
struct LineInput {
    /// Receives interactive or replayed input lines.
    rx: Receiver<String>,
}

/// The optional session transcript recorder (`!Sync`, so a non-send resource).
#[derive(Debug)]
struct Recorder {
    /// The recorder, present only in interactive mode with `--script-out`.
    inner: Option<ScriptRecorder>,
}

/// The login outcome of a single Bevy run, kept as a Bevy resource so the binary
/// can read it back after the app exits.
#[derive(Resource, Debug)]
struct MfaOutcome {
    /// The challenge the grid issued, if login stopped on one.
    challenge: Option<MfaChallenge>,
    /// The retryable "already logged in" rejection, if login stopped on one.
    rejected: Option<LoginFailure>,
}

/// The result of running one Bevy session: the recoverable login outcome (an MFA
/// challenge or a retryable rejection, if any) plus the recorder handed back so
/// it survives a restart.
#[derive(Debug)]
struct SessionOutcome {
    /// The MFA challenge the grid issued, if login stopped on one.
    challenge: Option<MfaChallenge>,
    /// The retryable "already logged in" rejection, if login stopped on one.
    rejected: Option<LoginFailure>,
    /// The recorder, returned for reuse on the next run.
    recorder: Option<ScriptRecorder>,
}

/// Map a grid nickname to its XML-RPC login URI, or `None` if unknown.
fn grid_login_uri(grid: &str) -> Option<&'static str> {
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
/// Returns [`Error::UnknownGrid`] if a grid nickname has no known login URI.
fn resolve_login_uri(args: &RunArgs, avatar: &Avatar) -> Result<String, Error> {
    if let Some(uri) = &args.login_uri {
        return Ok(uri.clone());
    }
    if let Some(grid) = &args.grid {
        return grid_login_uri(grid)
            .map(str::to_owned)
            .ok_or_else(|| Error::UnknownGrid(grid.clone()));
    }
    if let Some(uri) = avatar.login_uri() {
        return Ok(uri.to_owned());
    }
    if let Some(grid) = avatar.grid() {
        return grid_login_uri(grid)
            .map(str::to_owned)
            .ok_or_else(|| Error::UnknownGrid(grid.to_owned()));
    }
    Ok(DEFAULT_LOGIN_URI.to_owned())
}

/// Decide where the REPL reads its input lines from.
fn input_mode(args: &RunArgs) -> InputMode {
    if let Some(path) = &args.script {
        return InputMode::Script(path.clone());
    }
    if std::io::stdin().is_terminal() {
        InputMode::Interactive
    } else {
        InputMode::Stdin
    }
}

/// Read the replay lines for a non-interactive mode, or `None` when interactive.
///
/// # Errors
///
/// Returns [`Error::Io`] if the script file or standard input cannot be read.
fn replay_lines(mode: &InputMode) -> Result<Option<Vec<String>>, Error> {
    let text = match mode {
        InputMode::Interactive => return Ok(None),
        InputMode::Script(path) => fs_err::read_to_string(path)?,
        InputMode::Stdin => std::io::read_to_string(std::io::stdin())?,
    };
    Ok(Some(text.lines().map(str::to_owned).collect()))
}

/// Spawn the blocking line-editor thread: it creates the editor, hands its
/// external printer back over `printer_tx`, then forwards each entered line over
/// `line_tx` until end-of-file.
fn spawn_line_editor(
    line_tx: Sender<String>,
    printer_tx: Sender<Box<dyn ExternalPrinter + Send>>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut editor = match DefaultEditor::new() {
            Ok(editor) => editor,
            Err(error) => {
                error!("could not create the line editor: {error}");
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
                error!("could not create the external printer: {error}");
                return;
            }
        }
        loop {
            match editor.readline("> ") {
                Ok(line) => {
                    let _added = editor.add_history_entry(line.as_str());
                    if line_tx.send(line).is_err() {
                        break;
                    }
                }
                Err(ReadlineError::Interrupted) => {}
                Err(ReadlineError::Eof) => break,
                Err(error) => {
                    warn!("line editor error: {error}");
                    break;
                }
            }
        }
    })
}

/// Feed replay `lines` to the session, sleeping on each `sleep` directive so the
/// replay reproduces the original pacing.
fn feed_replay(lines: Vec<String>, line_tx: Sender<String>) {
    for raw in lines {
        if let Ok(Some(ReplAction::Meta(MetaCommand::Sleep(duration)))) = parse_line(&raw) {
            std::thread::sleep(duration);
            continue;
        }
        if line_tx.send(raw).is_err() {
            break;
        }
    }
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

/// Initialize the always-on file log (`trace`) plus the chosen terminal layer.
///
/// # Errors
///
/// Returns [`Error::LogFilterParse`] if a log-filter directive is malformed.
fn init_logging(log_file: &Path, terminal: TerminalSink) -> Result<(), Error> {
    let (terminal_filter, file_filter) = build_filters()?;
    let directory = log_file
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let file_name = log_file
        .file_name()
        .map_or_else(|| OsString::from("sl-repl-bevy.log"), OsString::from);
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

/// Apply a parsed REPL meta command to the placeholder context.
fn apply_meta(meta: MetaCommand, ctx: &mut SessionContext) {
    match meta {
        MetaCommand::Comment(_) | MetaCommand::Sleep(_) => {}
        MetaCommand::Set { name, value } => ctx.set_var(&name, &value),
        MetaCommand::Unset(name) => {
            let _removed = ctx.unset_var(&name);
        }
        MetaCommand::Vars => {
            for (name, value) in ctx.vars() {
                info!("var ${name} = {value}");
            }
        }
        MetaCommand::Help(name) => match help_lines(name.as_deref()) {
            Ok(lines) => {
                for line in lines {
                    info!("{line}");
                }
            }
            Err(error) => warn!("{error}"),
        },
    }
}

/// Log a `script` verb's lines and dispatch its commands.
fn apply_script(out: ScriptOutput, ctx: &SessionContext, commands: &mut MessageWriter<SlCommand>) {
    for line in out.lines {
        match line {
            ScriptLine::Info(text) => info!("{text}"),
            ScriptLine::Warn(text) => warn!("{text}"),
        }
    }
    for command in out.commands {
        info!("{}", format_command(&command, ctx));
        commands.write(SlCommand(command));
    }
}

/// Handle one input line: a meta command updates the context, a grid command is
/// resolved against the context and dispatched as an [`SlCommand`] event, a
/// `script` verb is started on the driver, and anything malformed is logged.
fn handle_input(
    raw: &str,
    ctx: &mut SessionContext,
    scripts: &mut ScriptDriver,
    commands: &mut MessageWriter<SlCommand>,
) {
    match parse_line(raw) {
        Ok(None) => {}
        Ok(Some(ReplAction::Meta(meta))) => apply_meta(meta, ctx),
        Ok(Some(ReplAction::Command(pending))) => match pending.resolve(&*ctx) {
            Ok(command) => {
                info!("{}", format_command(&command, &*ctx));
                commands.write(SlCommand(command));
            }
            Err(error) => warn!("could not build command: {error}"),
        },
        Ok(Some(ReplAction::Script(request))) => match request.resolve(&*ctx) {
            Ok(verb) => {
                let out = scripts.start(verb, Instant::now());
                apply_script(out, ctx, commands);
            }
            Err(error) => warn!("could not start script verb: {error}"),
        },
        Err(error) => warn!("could not parse line: {error}"),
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
/// The plugin's several report streams, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam) — everything the driver fans
/// into the context and the log.
#[derive(bevy::ecs::system::SystemParam)]
struct ReplStreams<'w, 's> {
    /// Session events — everything the grid said.
    events: MessageReader<'w, 's, SlEvent>,
    /// Diagnostics about the link itself.
    diagnostics: MessageReader<'w, 's, SlDiagnostic>,
    /// The capability grants, as they arrive.
    capabilities: MessageReader<'w, 's, SlCapabilities>,
    /// An MFA challenge the login stopped on.
    mfa: MessageReader<'w, 's, SlMfaChallenge>,
    /// A login the grid refused.
    rejected: MessageReader<'w, 's, SlLoginRejected>,
}

/// What the driver writes, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the commands a typed line
/// dispatches into, and the exit the session's end raises.
#[derive(bevy::ecs::system::SystemParam)]
struct ReplOut<'w> {
    /// Where a dispatched command goes.
    commands: MessageWriter<'w, SlCommand>,
    /// The app exit raised when the session ends.
    exit: MessageWriter<'w, AppExit>,
}

/// The Bevy `Update` system driving the REPL: it folds login facts, capabilities,
/// events, and diagnostics into the context/log, fires the smoke battery, drains
/// input lines into dispatched commands, captures an MFA challenge, and exits the
/// app when the session ends.
fn repl_driver(
    mut state: ResMut<ReplState>,
    mut recorder: NonSendMut<Recorder>,
    mut outcome: ResMut<MfaOutcome>,
    line_input: Res<LineInput>,
    streams: ReplStreams,
    identity: Res<SlIdentity>,
    out: ReplOut,
) {
    let ReplStreams {
        mut events,
        mut diagnostics,
        mut capabilities,
        mut mfa,
        mut rejected,
    } = streams;
    let ReplOut {
        mut commands,
        mut exit,
    } = out;
    // The identity facts now live in a resource the plugin updates in place, so
    // fold them into the REPL context only when they change (login, region
    // change) rather than draining a one-shot event.
    if identity.is_changed() {
        if let (Some(agent), Some(session), Some(circuit)) = (
            identity.agent_id,
            identity.session_id,
            identity.circuit_code,
        ) {
            state.ctx.set_identity(agent.uuid(), session, circuit);
        }
        if let Some(seed) = &identity.seed_capability {
            state.ctx.set_cap("Seed", seed.as_str());
        }
        state.self_agent = identity.agent_id.map(|agent| agent.uuid());
    }
    for caps in capabilities.read() {
        state.ctx.set_caps(caps.0.clone().into_iter().collect());
    }
    let state = &mut *state;
    for event in events.read() {
        state.ctx.apply_event(&event.0);
        info!("{}", format_event(&event.0, &state.ctx));
        let out = state.scripts.on_event(&event.0, Instant::now());
        apply_script(out, &state.ctx, &mut commands);
        match &event.0 {
            SlSessionEvent::RegionHandshakeComplete => {
                if state.smoke && !state.smoke_fired {
                    state.smoke_fired = true;
                    if let Some(agent) = state.self_agent {
                        for command in smoke_battery(AgentKey::from(agent)) {
                            commands.write(SlCommand(command));
                        }
                    }
                }
            }
            SlSessionEvent::LoggedOut | SlSessionEvent::Disconnected(_) => {
                exit.write(AppExit::Success);
            }
            _other => {}
        }
    }
    for diagnostic in diagnostics.read() {
        warn!("{}", format_diagnostic(&diagnostic.0));
    }
    for challenge in mfa.read() {
        outcome.challenge = Some(challenge.0.clone());
        exit.write(AppExit::Success);
    }
    for rejection in rejected.read() {
        outcome.rejected = Some(rejection.0.clone());
        exit.write(AppExit::Success);
    }
    loop {
        match line_input.rx.try_recv() {
            Ok(raw) => {
                if let Some(active) = recorder.inner.as_mut()
                    && let Err(error) = active.record(&raw, Instant::now())
                {
                    warn!("could not record line: {error}");
                }
                state.held.push_back(raw);
            }
            Err(TryRecvError::Empty) => break,
            Err(TryRecvError::Disconnected) => {
                if state.input == InputState::Open {
                    state.input = InputState::Ended;
                }
                break;
            }
        }
    }
    let out = state.scripts.tick(Instant::now());
    apply_script(out, &state.ctx, &mut commands);
    // A line waits while a `script` verb is in progress, so the next line of a
    // replayed script sees it finished.
    while !state.scripts.is_busy()
        && let Some(raw) = state.held.pop_front()
    {
        handle_input(&raw, &mut state.ctx, &mut state.scripts, &mut commands);
    }
    if state.input == InputState::Ended && state.held.is_empty() && !state.scripts.is_busy() {
        state.input = InputState::LoggedOut;
        commands.write(SlCommand(Command::Logout));
    }
}

/// Prompt the user with `question` and read a yes/no answer from the line
/// editor. Returns `true` only on an affirmative answer (`y`/`yes`/`retry`); a
/// closed input channel or any other line is treated as "no".
fn prompt_yes_no(line_rx: &Receiver<String>, question: &str) -> bool {
    warn!("{question}");
    match line_rx.recv() {
        Ok(answer) => matches!(
            answer.trim().to_ascii_lowercase().as_str(),
            "y" | "yes" | "retry"
        ),
        Err(_closed) => false,
    }
}

/// Run one Bevy session to completion, returning any recoverable login outcome
/// it stopped on (an MFA challenge or a retryable "already logged in" rejection)
/// and the recorder for reuse on a subsequent restart.
fn run_session(
    params: &LoginParams,
    chat_log_config: &ChatLogConfig,
    directories: &ClientDirectories,
    smoke: bool,
    fetch_server_chat_history: bool,
    line_rx: &Receiver<String>,
    recorder: Option<ScriptRecorder>,
) -> SessionOutcome {
    // Key the chat-log directory by grid + avatar name (with UUID rename
    // discovery) so transcripts from the same avatar name on different grids do
    // not collide — `--chat-log-dir` becomes the chat accounts base, resolved to
    // the avatar's directory inline at login by the plugin.
    let account_dirs =
        directories
            .agent_chat_log_dir
            .clone()
            .map(|chat_log_base| AccountDirsConfig {
                grid: sl_account_dirs::grid_dir_name(&params.login_uri),
                avatar: sl_account_dirs::avatar_dir_name(
                    &params.request.first_name,
                    &params.request.last_name,
                ),
                chat_log_base: Some(chat_log_base),
                inventory_cache_base: None,
            });
    let mut app = App::new();
    app.add_plugins(MinimalPlugins.set(ScheduleRunnerPlugin::run_loop(TICK_INTERVAL)))
        .add_plugins(SlClientPlugin {
            params: Some(params.clone()),
            diagnostics: true,
            circuit_probe: sl_client_bevy::CircuitProbe::Off,
            region_handshake_reply_flags: sl_client_bevy::RegionHandshakeReplyFlags::CLIENT_DEFAULT,
            chat_log_config: chat_log_config.clone(),
            directories: directories.clone(),
            account_dirs,
            inventory_cache_config: InventoryCacheConfig::default(),
            // The REPL exercises the full client, so crawl inventory in the
            // background (the tokio REPL does the same via
            // `set_background_inventory_fetch`).
            background_inventory_fetch: true,
            fetch_server_chat_history,
            offline: false,
            requested_capabilities: None,
            task_inventory_reply_grace: None,
            logout_timeout: None,
        })
        .insert_resource(ReplState {
            ctx: SessionContext::new(),
            smoke,
            smoke_fired: false,
            self_agent: None,
            input: InputState::Open,
            scripts: ScriptDriver::new(),
            held: VecDeque::new(),
        })
        .insert_resource(LineInput {
            rx: line_rx.clone(),
        })
        .insert_resource(MfaOutcome {
            challenge: None,
            rejected: None,
        })
        .insert_non_send(Recorder { inner: recorder })
        .add_systems(Update, repl_driver);
    let _exit = app.run();
    let (challenge, rejected) = app
        .world()
        .get_resource::<MfaOutcome>()
        .map_or((None, None), |outcome| {
            (outcome.challenge.clone(), outcome.rejected.clone())
        });
    let recorder = app
        .world_mut()
        .remove_non_send::<Recorder>()
        .and_then(|recorder| recorder.inner);
    SessionOutcome {
        challenge,
        rejected,
        recorder,
    }
}

/// Run one interactive (or replayed) REPL session end-to-end, restarting the
/// Bevy app once per MFA challenge with the acquired token folded in.
///
/// # Errors
///
/// Returns an [`enum@Error`] if credentials cannot be loaded, the log cannot be
/// initialized, or an MFA challenge cannot be answered.
fn run_repl(args: RunArgs) -> Result<(), Error> {
    let credentials = Credentials::load(&args.credentials)?;
    let avatar = credentials.select(args.avatar.as_deref())?;
    let login_uri = resolve_login_uri(&args, avatar)?;
    let mode = input_mode(&args);
    let interactive = matches!(mode, InputMode::Interactive);

    let (line_tx, line_rx) = unbounded::<String>();
    if interactive {
        let (printer_tx, printer_rx) = unbounded();
        let _editor = spawn_line_editor(line_tx.clone(), printer_tx);
        let printer = printer_rx.recv().map_err(|_ignored| Error::LineEditor)?;
        init_logging(
            &args.log_file,
            TerminalSink::Printer(PrinterWriter::new(printer)),
        )?;
    } else {
        init_logging(&args.log_file, TerminalSink::Stderr)?;
    }
    if let Some(lines) = replay_lines(&mode)? {
        let line_tx = line_tx.clone();
        let _feeder = std::thread::spawn(move || feed_replay(lines, line_tx));
    }
    drop(line_tx);

    let mut recorder = match (&args.script_out, interactive) {
        (Some(path), true) => {
            let mut recorder = ScriptRecorder::create(path)?;
            recorder.comment(&format!("grid {login_uri}")).ok();
            recorder
                .comment(&format!("avatar {} {}", avatar.first(), avatar.last()))
                .ok();
            Some(recorder)
        }
        _other => None,
    };

    let mut request = LoginRequest::new(
        avatar.first().to_owned(),
        avatar.last().to_owned(),
        avatar.password().expose().to_owned(),
        args.start.clone(),
        args.channel.clone(),
        args.version.clone(),
    );
    let chat_log_config = args.chat_log.to_config();
    let directories = ClientDirectories {
        agent_chat_log_dir: args.chat_log.chat_log_dir(),
        ..ClientDirectories::default()
    };
    loop {
        info!(
            "logging in as {} {} to {login_uri}",
            avatar.first(),
            avatar.last()
        );
        let params = LoginParams {
            login_uri: login_uri.parse()?,
            request: request.clone(),
        };
        let outcome = run_session(
            &params,
            &chat_log_config,
            &directories,
            args.smoke,
            !args.no_group_chat_history,
            &line_rx,
            recorder.take(),
        );
        recorder = outcome.recorder;
        if let Some(challenge) = outcome.challenge {
            info!(
                "multi-factor authentication required: {}",
                challenge.message
            );
            let token = avatar.acquire_mfa()?.ok_or(Error::MfaRequired)?;
            request = request.with_mfa(token.expose(), challenge.mfa_hash);
            continue;
        }
        // A retryable "already logged in" rejection: consult the user (in
        // interactive mode only) and retry the same login if they confirm. Not
        // automatic — the duplicate may be a real other session, and a grid may
        // flag rapid repeated attempts.
        if let Some(rejection) = outcome.rejected {
            warn!(
                "login rejected: {} ({})",
                rejection.reason, rejection.message
            );
            if interactive
                && prompt_yes_no(
                    &line_rx,
                    "You appear to be already logged in (a prior session may not have closed \
                     cleanly). Retry the login? [y/N]",
                )
            {
                info!("retrying login");
                continue;
            }
        }
        break;
    }
    info!("session ended");
    Ok(())
}

/// Parse the command line and dispatch to a session run or a packaging
/// sub-command.
///
/// # Errors
///
/// Returns an [`enum@Error`] if the selected action fails.
fn main() -> Result<(), Error> {
    let options = <Options as clap::Parser>::parse();
    match options.command {
        None => run_repl(options.run)?,
        Some(Subcommand::CheckScript { file, syntax }) => check_script(&file, syntax.as_deref())?,
        Some(Subcommand::GenerateManpage { output_dir }) => {
            clap_mangen::generate_to(<Options as clap::CommandFactory>::command(), output_dir)
                .map_err(Error::GenerateManpage)?;
        }
        Some(Subcommand::GenerateShellCompletion { output_file, shell }) => {
            let mut file =
                std::fs::File::create(output_file).map_err(Error::GenerateShellCompletion)?;
            let mut command = <Options as clap::CommandFactory>::command();
            clap_complete::generate(shell, &mut command, "sl-repl-bevy", &mut file);
        }
    }
    Ok(())
}
