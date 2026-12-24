#![doc = include_str!("../../README.md")]

use std::time::{Duration, Instant};

use sl_client_tokio::{
    AccountDirsConfig, Client, ClientDirectories, Command, LiveSession, LoginAnswers, LoginFailure,
    LoginParams, LoginRejectKind, MfaChallenge,
};
use sl_repl::{Avatar, Credentials};
use sl_repl_cli::{
    ALREADY_LOGGED_IN_PROMPT, Binary, Flow, InputMode, ReplDriver, RunArgs, is_affirmative,
    open_recorder, record_line, resolve_login_uri, start_input, terms_prompt,
};
use tokio::sync::mpsc;

/// This binary, as the shared command line names it.
const BINARY: Binary = Binary {
    name: "sl-repl-tokio",
    about: clap::crate_description!(),
};

/// An error from the REPL binary.
#[derive(thiserror::Error)]
pub enum Error {
    /// An error from the runtime-independent half of the REPL.
    #[error(transparent)]
    Cli(#[from] sl_repl_cli::Error),
    /// An error from the underlying tokio client.
    #[error("client error: {0}")]
    Client(
        #[source]
        #[from]
        sl_client_tokio::Error,
    ),
    /// The client's run loop did not end cleanly.
    #[error("client error: {0}")]
    End(
        #[source]
        #[from]
        sl_client_tokio::EndError,
    ),
}

/// `main` prints its error with `Debug`, so each variant shows the error it
/// wraps — the same text the Bevy REPL prints for a shared failure.
impl std::fmt::Debug for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cli(error) => std::fmt::Debug::fmt(error, f),
            Self::Client(error) => std::fmt::Debug::fmt(error, f),
            Self::End(error) => std::fmt::Debug::fmt(error, f),
        }
    }
}

/// How the REPL answers what the grid asks at login: a challenge with a code
/// from the avatar's `mfa_command`, and an "already logged in" refusal (a
/// stale presence from a prior session) by consulting the user — in
/// interactive mode only — and retrying with the same request if they confirm,
/// and a login held for the terms of service or a critical message by showing
/// its text and asking, in interactive mode only, whether to accept it.
/// This deliberately does *not* retry automatically: the user decides, both
/// because the duplicate may be a real other session and because a grid may
/// flag rapid repeated attempts.
struct ReplLoginAnswers<'a> {
    /// The account logged in as, whose `mfa_command` answers a challenge.
    avatar: &'a Avatar,
    /// Whether there is a user to ask.
    interactive: bool,
    /// The user's lines.
    line_rx: &'a mut mpsc::Receiver<String>,
}

impl LoginAnswers for ReplLoginAnswers<'_> {
    type Error = Error;

    /// # Errors
    ///
    /// Returns [`Error::Cli`] if acquiring the token fails or the avatar has
    /// no `mfa_command`.
    async fn mfa_token(&mut self, _challenge: &MfaChallenge) -> Result<String, Error> {
        let token = self
            .avatar
            .acquire_mfa()
            .map_err(sl_repl_cli::Error::from)?
            .ok_or(sl_repl_cli::Error::MfaRequired)?;
        Ok(token.expose().to_owned())
    }

    async fn retry_refusal(&mut self, kind: LoginRejectKind, failure: &LoginFailure) -> bool {
        if !matches!(kind, LoginRejectKind::AlreadyLoggedIn) {
            return false;
        }
        tracing::warn!("login rejected: {} ({})", failure.reason, failure.message);
        self.interactive && prompt_yes_no(self.line_rx, ALREADY_LOGGED_IN_PROMPT).await
    }

    /// Show the terms or the critical message and ask, in interactive mode
    /// only: a replayed run has nobody to accept them for.
    async fn accept_terms(&mut self, kind: LoginRejectKind, failure: &LoginFailure) -> bool {
        let Some(question) = terms_prompt(kind) else {
            return false;
        };
        tracing::warn!("{}", failure.message);
        self.interactive && prompt_yes_no(self.line_rx, question).await
    }
}

/// Prompt the user with `question` and read a yes/no answer from the line
/// editor. Returns `true` only on an affirmative answer (`y`/`yes`/`retry`); a
/// closed input channel or any other line is treated as "no".
async fn prompt_yes_no(line_rx: &mut mpsc::Receiver<String>, question: &str) -> bool {
    tracing::warn!("{question}");
    line_rx
        .recv()
        .await
        .is_some_and(|answer| is_affirmative(&answer))
}

/// Send the commands the driver produced, in order.
async fn send_all(command_tx: &mpsc::Sender<Command>, commands: Vec<Command>) {
    for command in commands {
        command_tx.send(command).await.ok();
    }
}

/// Run one interactive (or replayed) REPL session end-to-end.
///
/// # Errors
///
/// Returns an [`enum@Error`] if credentials cannot be loaded, login fails, the
/// log cannot be initialized, or the client task errors.
async fn run_repl(args: RunArgs) -> Result<(), Error> {
    args.apply_http_proxy(sl_client_tokio::http_proxy::set_proxy)?;
    let credentials = Credentials::load(&args.credentials).map_err(sl_repl_cli::Error::from)?;
    let avatar = credentials
        .select(args.avatar.as_deref())
        .map_err(sl_repl_cli::Error::from)?;
    let login_uri = resolve_login_uri(&args, avatar)?;
    let mode = InputMode::detect(args.script.as_deref());
    let interactive = mode.is_interactive();

    let (line_tx, mut line_rx) = mpsc::channel::<String>(64);
    // The input threads are plain threads, so a blocking send is safe there.
    start_input(&mode, &BINARY.log_file(&args), move |line| {
        line_tx.blocking_send(line).is_ok()
    })?;

    tracing::info!(
        "logging in as {} {} to {login_uri}",
        avatar.first(),
        avatar.last()
    );
    let request = args.login_request(avatar, &BINARY.channel(&args));
    let mut client = Client::connect_answering(
        LoginParams {
            login_uri: login_uri.clone(),
            request,
        },
        &mut ReplLoginAnswers {
            avatar,
            interactive,
            line_rx: &mut line_rx,
        },
    )
    .await?;
    tracing::info!("login succeeded");
    client.set_diagnostics(true);
    client.set_chat_log_config(args.chat_log.to_config());
    // Key the chat-log directory by grid + avatar name (with UUID rename
    // discovery), so transcripts from the same avatar name on different grids do
    // not collide — `--chat-log-dir` is treated as the accounts base, which the
    // client resolves when the run starts, as the Bevy REPL's plugin does.
    let chat_log_base = args.chat_log.chat_log_dir();
    client.set_account_dirs(account_dirs(chat_log_base.clone(), &login_uri, avatar));
    client.set_directories(ClientDirectories {
        agent_chat_log_dir: chat_log_base,
        ..ClientDirectories::default()
    });
    // The REPL exercises the full client, so crawl inventory in the background.
    client.set_background_inventory_fetch(true);
    client.set_fetch_server_chat_history(!args.no_group_chat_history);

    let mut driver = ReplDriver::new(args.smoke);
    driver.set_identity(
        client.agent_id(),
        client.session_id(),
        client.circuit_code(),
        client.seed_capability().map(url::Url::as_str),
    );
    let mut recorder = open_recorder(args.script_out.as_deref(), &mode, &login_uri, avatar)?;

    let mut session = LiveSession::spawn(client);

    let mut input_open = true;
    let mut caps_open = true;
    let mut script_tick = tokio::time::interval(Duration::from_millis(250));
    loop {
        let mut commands = Vec::new();
        let mut ended = false;
        tokio::select! {
            maybe_event = session.events.recv() => {
                let Some(event) = maybe_event else { break; };
                let flow = driver.on_event(&event, Instant::now(), &mut |command| commands.push(command));
                ended = flow == Flow::SessionEnded;
            }
            maybe_diag = session.diagnostics.recv() => {
                if let Some(diagnostic) = maybe_diag {
                    driver.on_diagnostic(&diagnostic);
                }
            }
            changed = session.capabilities.changed(), if caps_open => {
                if changed.is_ok() {
                    driver.set_caps(session.capabilities.borrow_and_update().clone());
                } else {
                    caps_open = false;
                }
            }
            maybe_line = line_rx.recv(), if input_open => {
                match maybe_line {
                    Some(raw) => {
                        record_line(recorder.as_mut(), &raw);
                        driver.push_line(raw);
                    }
                    None => {
                        input_open = false;
                        driver.end_input();
                    }
                }
            }
            _instant = script_tick.tick() => {
                driver.tick(Instant::now(), &mut |command| commands.push(command));
            }
            else => break,
        }
        if !ended {
            driver.pump(&mut |command| commands.push(command));
        }
        send_all(&session.commands, commands).await;
        if ended {
            break;
        }
    }

    session.end().await?;
    tracing::info!("session ended");
    Ok(())
}

/// The per-account directories, keyed by grid and avatar name, when chat logging
/// has a base directory.
fn account_dirs(
    chat_log_base: Option<std::path::PathBuf>,
    login_uri: &url::Url,
    avatar: &Avatar,
) -> Option<AccountDirsConfig> {
    chat_log_base.map(|chat_log_base| AccountDirsConfig {
        grid: sl_account_dirs::grid_dir_name(login_uri),
        avatar: sl_account_dirs::avatar_dir_name(avatar.first(), avatar.last()),
        chat_log_base: Some(chat_log_base),
        inventory_cache_base: None,
    })
}

/// Parse the command line and dispatch to a session run or a sub-command.
///
/// # Errors
///
/// Returns an [`enum@Error`] if the selected action fails.
#[tokio::main]
async fn main() -> Result<(), Error> {
    let options = BINARY.parse();
    match options.command {
        None => run_repl(options.run).await,
        Some(command) => Ok(BINARY.run_subcommand(command)?),
    }
}
