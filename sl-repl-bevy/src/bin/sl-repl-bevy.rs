#![doc = include_str!("../../README.md")]

use std::time::{Duration, Instant};

use bevy::app::ScheduleRunnerPlugin;
use bevy::prelude::*;
use crossbeam_channel::{Receiver, TryRecvError, unbounded};
use sl_client_bevy::{
    AccountDirsConfig, ChatLogConfig, ClientDirectories, Command, InventoryCacheConfig,
    LoginFailure, LoginParams, MfaChallenge, SlCapabilities, SlClientPlugin, SlCommand,
    SlDiagnostic, SlEvent, SlIdentity, SlLoginAgreement, SlLoginRejected, SlMfaChallenge,
};
use sl_repl::{Credentials, ScriptRecorder};
use sl_repl_cli::{
    ALREADY_LOGGED_IN_PROMPT, Binary, Error, Flow, InputMode, ReplDriver, RunArgs, is_affirmative,
    open_recorder, record_line, resolve_login_uri, start_input, terms_prompt,
};
use tracing::{info, warn};

/// This binary, as the shared command line names it.
const BINARY: Binary = Binary {
    name: "sl-repl-bevy",
    about: clap::crate_description!(),
};

/// How often the headless Bevy schedule runner ticks the session.
const TICK_INTERVAL: Duration = Duration::from_millis(10);

/// The REPL driver, kept as a Bevy resource.
#[derive(Resource, Debug)]
struct ReplState {
    /// The loop body shared with the tokio REPL.
    driver: ReplDriver,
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
    /// The terms of service or critical message the login was held for, if
    /// it stopped on one.
    held: Option<LoginFailure>,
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
    /// The terms of service or critical message the login was held for, if
    /// it stopped on one.
    held: Option<LoginFailure>,
    /// The recorder, returned for reuse on the next run.
    recorder: Option<ScriptRecorder>,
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
    /// A login the grid held for its terms or a critical message.
    held: MessageReader<'w, 's, SlLoginAgreement>,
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
/// events, and diagnostics into the shared driver, drains input lines into
/// dispatched commands, captures an MFA challenge, and exits the app when the
/// session ends.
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
        mut held,
    } = streams;
    let ReplOut {
        mut commands,
        mut exit,
    } = out;
    let driver = &mut state.driver;
    let mut send = |command: Command| {
        commands.write(SlCommand(command));
    };
    // The identity facts now live in a resource the plugin updates in place, so
    // fold them into the REPL context only when they change (login, region
    // change) rather than draining a one-shot event.
    if identity.is_changed() {
        driver.set_identity(
            identity.agent_id,
            identity.session_id,
            identity.circuit_code,
            identity.seed_capability.as_ref().map(url::Url::as_str),
        );
    }
    for caps in capabilities.read() {
        driver.set_caps(caps.0.clone());
    }
    for event in events.read() {
        if driver.on_event(&event.0, Instant::now(), &mut send) == Flow::SessionEnded {
            exit.write(AppExit::Success);
        }
    }
    for diagnostic in diagnostics.read() {
        driver.on_diagnostic(&diagnostic.0);
    }
    for challenge in mfa.read() {
        outcome.challenge = Some(challenge.0.clone());
        exit.write(AppExit::Success);
    }
    for rejection in rejected.read() {
        outcome.rejected = Some(rejection.0.clone());
        exit.write(AppExit::Success);
    }
    for hold in held.read() {
        outcome.held = Some(hold.0.clone());
        exit.write(AppExit::Success);
    }
    loop {
        match line_input.rx.try_recv() {
            Ok(raw) => {
                record_line(recorder.inner.as_mut(), &raw);
                driver.push_line(raw);
            }
            Err(TryRecvError::Empty) => break,
            Err(TryRecvError::Disconnected) => {
                driver.end_input();
                break;
            }
        }
    }
    driver.tick(Instant::now(), &mut send);
    driver.pump(&mut send);
}

/// Prompt the user with `question` and read a yes/no answer from the line
/// editor. Returns `true` only on an affirmative answer (`y`/`yes`/`retry`); a
/// closed input channel or any other line is treated as "no".
fn prompt_yes_no(line_rx: &Receiver<String>, question: &str) -> bool {
    warn!("{question}");
    line_rx.recv().is_ok_and(|answer| is_affirmative(&answer))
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
            driver: ReplDriver::new(smoke),
        })
        .insert_resource(LineInput {
            rx: line_rx.clone(),
        })
        .insert_resource(MfaOutcome {
            challenge: None,
            rejected: None,
            held: None,
        })
        .insert_non_send(Recorder { inner: recorder })
        .add_systems(Update, repl_driver);
    let _exit = app.run();
    let (challenge, rejected, held) =
        app.world()
            .get_resource::<MfaOutcome>()
            .map_or((None, None, None), |outcome| {
                (
                    outcome.challenge.clone(),
                    outcome.rejected.clone(),
                    outcome.held.clone(),
                )
            });
    let recorder = app
        .world_mut()
        .remove_non_send::<Recorder>()
        .and_then(|recorder| recorder.inner);
    SessionOutcome {
        challenge,
        rejected,
        held,
        recorder,
    }
}

/// Run one interactive (or replayed) REPL session end-to-end, restarting the
/// Bevy app once per MFA challenge with the acquired token folded in.
///
/// # Errors
///
/// Returns an [`enum@Error`] if credentials cannot be loaded, the log cannot be
/// initialized, an MFA challenge cannot be answered, or the grid refused the
/// login as "already logged in" and it was not retried.
fn run_repl(args: RunArgs) -> Result<(), Error> {
    args.apply_http_proxy(sl_client_bevy::http_proxy::set_proxy)?;
    let credentials = Credentials::load(&args.credentials)?;
    let avatar = credentials.select(args.avatar.as_deref())?;
    let login_uri = resolve_login_uri(&args, avatar)?;
    let mode = InputMode::detect(args.script.as_deref());
    let interactive = mode.is_interactive();

    let (line_tx, line_rx) = unbounded::<String>();
    start_input(&mode, &BINARY.log_file(&args), move |line| {
        line_tx.send(line).is_ok()
    })?;
    let mut recorder = open_recorder(args.script_out.as_deref(), &mode, &login_uri, avatar)?;

    let mut request = args.login_request(avatar, &BINARY.channel(&args));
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
            login_uri: login_uri.clone(),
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
        // flag rapid repeated attempts. Not retried, it fails the run, as it
        // does in the tokio REPL.
        if let Some(rejection) = outcome.rejected {
            let refusal = format!("{} ({})", rejection.reason, rejection.message);
            warn!("login rejected: {refusal}");
            if interactive && prompt_yes_no(&line_rx, ALREADY_LOGGED_IN_PROMPT) {
                info!("retrying login");
                continue;
            }
            return Err(Error::AlreadyLoggedIn(refusal));
        }
        // The terms of service or a critical message: shown, and accepted
        // only by the user, in interactive mode only; a replayed run has
        // nobody to accept them for. Asked once per text: a grid holding the
        // login again for what was accepted ends the run.
        if let Some(hold) = outcome.held {
            let kind = hold.kind();
            let refusal = format!("{} ({})", hold.reason, hold.message);
            let accepted = request.clone().accepting(kind);
            let already = accepted.agree_to_tos == request.agree_to_tos
                && accepted.read_critical == request.read_critical;
            warn!("{}", hold.message);
            if !already
                && interactive
                && let Some(question) = terms_prompt(kind)
                && prompt_yes_no(&line_rx, question)
            {
                info!("accepted; logging in again");
                request = accepted;
                continue;
            }
            return Err(Error::TermsNotAccepted(refusal));
        }
        break;
    }
    info!("session ended");
    Ok(())
}

/// Parse the command line and dispatch to a session run or a sub-command.
///
/// # Errors
///
/// Returns an [`enum@Error`] if the selected action fails.
fn main() -> Result<(), Error> {
    let options = BINARY.parse();
    match options.command {
        None => run_repl(options.run),
        Some(command) => BINARY.run_subcommand(command),
    }
}
