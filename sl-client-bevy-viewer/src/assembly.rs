//! **The one assembly of the viewer App.** [`ViewerAppBuilder`] turns a
//! [`ViewerAppOptions`] into the Bevy [`App`] the user runs: the protocol
//! plugin, the six plugin groups of `viewer_plugins`, the settings
//! store, the session driver, the camera, and the run-scoped overrides the
//! command line sets.
//!
//! # Why one function
//!
//! The binary, the full-stack harness and the end-to-end tier each need the
//! whole viewer. Before this module the binary assembled it in a private
//! function and the full-stack harness re-assembled a subset by hand, stubbing
//! the resources and messages of the groups it left out — so that tier never
//! ran the app the user runs, and every new plugin was one more stub to
//! remember. Now each of them asks for the viewer through
//! [`ViewerAppBuilder::build`], and what differs between them is an option with
//! a name:
//!
//! - [`WindowMode`]: an OS window and its event loop; an off-screen window
//!   that renders and picks with no display (`--headless`, optionally watched
//!   through a view-only window); or no window at all — a harness that steps
//!   `update` itself and renders into images.
//! - [`Storage`]: where the settings, chat logs and caches live — the user's
//!   directories, a tree of the caller's ([`ViewerPaths::under`]), or nothing
//!   on disk at all.
//! - `audio_device`: whether the machine's speakers are opened.
//! - `render_overrides` / `avatar_overrides`: the render and avatar debug
//!   knobs read from the environment, or stated — a test must not change its
//!   answer because a developer exported `SL_VIEWER_DISABLE_GLOW` or
//!   `SL_VIEWER_TPOSE` in their shell.
//! - [`Automation`]: whether the automation executor runs, fed by the caller
//!   through its queue or by a private Unix socket (`--automation-socket`).
//!
//! - `log_label`: the name every line the viewer logs carries.
//!
//! # Several viewers in one process
//!
//! Everything that can differ between two viewers is **per App** and set here:
//! the paths every store reads ([`ViewerPaths`], inserted before any plugin),
//! the settings store, the render and avatar overrides (and every other debug
//! knob, read from the environment once while the App is built), the
//! clipboard, the termination
//! flag (`TerminationFlag`: the process's signal flag unless the App is given
//! its own), and the log span. Two viewers built here with two roots and two
//! labels log in, store, render and quit independently (`per_app_test`).
//!
//! What stays **process-wide**, deliberately, each documented where it lives:
//!
//! - the tracing subscriber — `LogPlugin` is off in every App, and a
//!   labelled App's lines are told apart by its `viewer{name}` span, which
//!   the fork's `bevy_tasks` and `sl_client_bevy::log_context` carry onto
//!   every pool task and session thread;
//! - Bevy's task pools and the shared tokio runtime and HTTP connection pool
//!   (`sl_client_bevy::shared_runtime`), with the one HTTP proxy;
//! - the static-asset library (`sl_asset::static_assets`), installed once by
//!   the binary before any App is built;
//! - the web-media profile (`claim_media_engine_profile`): Chromium starts
//!   once per process;
//! - the signal handler (`install_termination_handler`), which raises the
//!   one process flag.
//!
//! Each App opens a **wgpu device of its own**. Measured windowless on the
//! stock fake-grid region (2026-09-29): the first App adds about 195 MiB of
//! resident memory at build, most of it one-time process cost; the second
//! adds about 53 MiB; both logged in, the process holds about 1.3 GiB.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use bevy::app::ScheduleRunnerPlugin;
use bevy::ecs::schedule::SingleThreadedExecutor;
use bevy::log::LogPlugin;
use bevy::prelude::*;
use bevy::render::pipelined_rendering::PipelinedRenderingPlugin;
use bevy::window::{CursorGrabMode, CursorOptions, ExitCondition};
use bevy::winit::WinitPlugin;
use sl_client_bevy::{
    AnimationKey, ChatLogConfig, ClientDirectories, InventoryCacheConfig, LoggedChatType,
    LoginFailure, LoginParams, SlClientPlugin, SlLoginRejected, Uuid,
};
use sl_secret_store::{KeychainStore, SecretStore};
use tracing::warn;

pub use sl_viewer_platform::paths::{StartupOverrides, ViewerPaths};
/// The skin and theme a viewer starts in ([`SkinRuntime::selection`]).
pub use sl_viewer_ui_core::skin::SkinSelection;

use crate::Error;
use crate::animations::AnimationManager;
use crate::avatar_assets::AvatarAssetLibrary;
use crate::avatar_overrides::AvatarOverrides;
use crate::camera::{CameraSpin, CameraStart};
use crate::input_context::CursorGrabAllowed;
pub use crate::login_flow::{SecondFactor, ViewerLogin};
use crate::render_overrides::RenderOverrides;
use crate::session::PlayOnLogin;
use crate::settings::{SettingsAgent, ViewerSettings, load_account_settings};
use crate::viewer_camera::viewer_camera_bundle;
use crate::viewer_plugins::{
    ViewerEditPlugins, ViewerInputPlugins, ViewerRenderPlugins, ViewerShellPlugins,
    ViewerUiPlugins, ViewerWorldPlugins,
};
use crate::world_api::{CameraMode, CameraRig};

/// Whether the viewer has an OS window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum WindowMode {
    /// A winit window with its event loop and pipelined rendering: the viewer
    /// the user runs. [`ViewerApp::run`] returns when the window closes.
    #[default]
    Windowed,
    /// No window and no event loop: the caller steps [`App::update`] itself, so
    /// one update is one frame and the render runs inline on the caller's
    /// thread. Nothing reads the machine's input devices, the cursor is never
    /// grabbed, and only cameras aimed at an image render anything — a camera
    /// aimed at the (absent) window draws nothing. The full-stack harness is
    /// harness's image-readback tier is this mode.
    Windowless,
    /// A **headless** viewer (`--headless`): the primary window is an
    /// off-screen one (Bevy's `OffscreenWindow`) of `size` physical pixels at
    /// a scale factor of 1, so every camera — world, HUD, UI, gizmos — renders
    /// into it through its unchanged window target, `bevy_picking` hits the UI
    /// the window's pointer is over, and every `Window::cursor_position()`
    /// reader sees the synthetic cursor. No display is needed.
    ///
    /// Nothing but the synthetic input injector
    /// (`sl_viewer_ui_core::synthetic_input`, installed here) moves the viewer:
    /// no device plugins, no gamepads, and a private in-process clipboard. The
    /// frames run at a fixed 60 Hz that never throttles for focus or
    /// occlusion; a caller stepping [`App::update`] itself counts frames
    /// instead.
    ///
    /// With `watch`, a second, winit-backed window that is **not** primary
    /// shows the off-screen window's frames for a person to follow; it takes no
    /// input (Bevy's `ViewOnlyWindow`), and closing it quits the run.
    Headless {
        /// The off-screen window's size in physical (= logical) pixels.
        size: UVec2,
        /// Whether a view-only window shows the run (`--watch`).
        watch: bool,
        /// Whether the render world runs on Bevy's render thread, overlapping
        /// the main world as a windowed viewer's does
        /// (`--headless-render-thread`), so a frame takes the longer of the two
        /// rather than both. Off, one update is exactly one rendered frame, and
        /// the frame read back is the update's own: what a caller stepping
        /// [`App::update`] and capturing frames by count needs, the full-stack
        /// harness and the screenshot runs. The e2e stage's viewers wait on
        /// observations, not frames, and run with it on.
        render_thread: bool,
    },
}

/// Whether the viewer takes automation requests, and from where.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Automation {
    /// No executor: the interactive viewer.
    #[default]
    Off,
    /// The executor (`sl_viewer_automation::AutomationPlugin`), fed by the
    /// caller through its `AutomationQueue` resource: a test in the same
    /// process.
    InProcess,
    /// The executor, fed by a client of a private Unix socket at this path
    /// (`--automation-socket`), opened before the App is built so that a path
    /// in use fails the start.
    Socket(PathBuf),
}

/// Run the main world's `PreUpdate`, `Update` and `PostUpdate`, and the render
/// world's `Render`, on Bevy's single-threaded executor instead of the
/// multi-threaded one.
///
/// Between them they run well over a thousand systems a frame, nearly all of
/// them a few microseconds of work, and the multi-threaded executor spent more
/// on handing those out to threads than the systems took: in a Tracy capture of
/// an idle headless viewer, `Update` was 7.3 ms of wall clock with a system
/// running on some thread for only 3.5 ms of it. The parallel work that matters
/// is inside systems (`par_iter` over transforms, visibility, styles, batches),
/// which uses the compute task pool whichever executor runs the system.
///
/// Measured on the local region's recording with `scripts/replay-ab.py`, two
/// ABBA rounds each, every single-threaded run faster than every multi-threaded
/// one where the change is beyond the noise:
///
/// - the main schedules, with the render world inline after the main world
///   (headless, and a profile): p50 36.6 to 31.8 ms, p99 52.5 to 48.2 ms; on
///   the render thread, as a window runs, within the noise, since the render
///   world set that frame;
/// - `Render` on top, on the render thread: p50 23.1 to 19.4 ms, p95 35.5 to
///   26.7 ms; inline, p95 41.9 to 37.1 ms with p50 within the noise.
///
/// A render app that is not there (a windowless test app without the render
/// plugin) is left alone.
fn run_frame_schedules_on_one_thread(app: &mut App) {
    app.edit_schedule(PreUpdate, |schedule| {
        let _same = schedule.set_executor(SingleThreadedExecutor::new());
    })
    .edit_schedule(Update, |schedule| {
        let _same = schedule.set_executor(SingleThreadedExecutor::new());
    })
    .edit_schedule(PostUpdate, |schedule| {
        let _same = schedule.set_executor(SingleThreadedExecutor::new());
    });
    if let Some(render) = app.get_sub_app_mut(bevy::render::RenderApp) {
        render.edit_schedule(bevy::render::Render, |schedule| {
            let _same = schedule.set_executor(SingleThreadedExecutor::new());
        });
    }
}

/// The fixed frame rate of a headless viewer that runs itself: the rate the
/// interactive viewer is usually presented at, and never throttled.
const HEADLESS_FRAME_RATE: f64 = 60.0;

/// Where the viewer keeps what it stores between sessions.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum Storage {
    /// These directories: the global and per-avatar settings files, the
    /// per-avatar chat logs, the inventory cache and every asset cache. The
    /// user's own ([`ViewerPaths::platform`], the default) for the
    /// interactive viewer; a tree of its own ([`ViewerPaths::under`]) for a
    /// test viewer that must keep its state — and its settings — apart from
    /// the developer's and from any other viewer in the process.
    Directories(ViewerPaths),
    /// Nothing: every setting starts at its declared default and is never
    /// written, no chat is logged, no inventory is cached and every asset
    /// store runs in memory. A test viewer's storage — it must neither read
    /// the developer's preferences nor leave its own behind.
    Ephemeral,
}

impl Default for Storage {
    /// The user's directories.
    fn default() -> Self {
        Self::Directories(ViewerPaths::platform())
    }
}

impl Storage {
    /// The paths this storage keeps everything under ([`ViewerPaths::none`]
    /// when ephemeral).
    #[must_use]
    pub fn paths(&self) -> ViewerPaths {
        match self {
            Self::Directories(paths) => paths.clone(),
            Self::Ephemeral => ViewerPaths::none(),
        }
    }
}

/// What a viewer session is fed at startup, beside the login parameters:
/// where its art comes from, which animations it plays on the own avatar,
/// whether it backfills group chat history from the server, and whether the
/// whole run is an offline replay rather than a login.
#[derive(Debug, Default)]
pub struct SessionContent {
    /// The Linden `character/` directory the avatar bodies are built from, or
    /// `None` to leave every avatar a placeholder sphere.
    pub viewer_assets: Option<PathBuf>,
    /// The animations to start on the own avatar once logged in
    /// (`--play-animation`).
    pub play_animation: Vec<Uuid>,
    /// Whether those animations are re-issued on a short cadence rather than
    /// played once (`--repeat-animation`).
    pub repeat_animation: bool,
    /// Whether to ask the server for group chat history at login; cleared by
    /// `--no-group-chat-history`.
    pub fetch_server_chat_history: bool,
    /// How long a prim's contents listing is waited for before the session
    /// gives it up (`--task-inventory-reply-grace`), or `None` for the
    /// session's default minute. Only for a loopback test grid, which answers
    /// at once, where a stage that withholds a listing on purpose would
    /// otherwise wait the whole minute out.
    pub task_inventory_reply_grace: Option<core::time::Duration>,
    /// How long a logout waits for the grid's `LogoutReply` before the
    /// session closes on its own (`--logout-timeout`), or `None` for the
    /// session's default. Only for a loopback test grid, which answers at
    /// once, where the fake OpenSim flavour withholds the reply as OpenSim
    /// does and every quit would otherwise wait the whole timeout out.
    pub logout_timeout: Option<core::time::Duration>,
    /// How long a search waits for the grid's first reply before its status
    /// line says the grid did not answer (`--search-answer-timeout`), or
    /// `None` for the viewer's default twenty seconds. Only for a loopback
    /// test grid, which answers at once or, imitating OpenSim, never.
    pub search_answer_timeout: Option<core::time::Duration>,
    /// The avatar-state replay bundle (`--replay`), or `None` for a live login.
    /// Its presence is what puts the session in offline mode.
    pub replay: Option<crate::avatar_replay::ReplayConfig>,
    /// The frame-time benchmark to run over that replay
    /// (`--replay-benchmark`), or `None` for an ordinary replay.
    pub benchmark: Option<sl_viewer_world_view::replay_benchmark::ReplayBenchmark>,
}

/// The unattended capture harness's configuration: where the PNG sequence
/// goes, and what its frames hold. Capture settings without a directory are
/// meaningless, which reads better as one value than as several fields that
/// have to agree.
#[derive(Debug, Clone)]
pub struct CaptureStartup {
    /// The screenshot directory (`--screenshot-dir`), or `None` for an ordinary
    /// session.
    pub dir: Option<PathBuf>,
    /// The pixel grid the frames are rendered at and which layers of the
    /// composited frame they hold (`--capture-size`, `--capture-ui`,
    /// `--capture-hud`, `--capture-gizmos`).
    pub content: crate::screenshot::CaptureContent,
    /// Where the structured scene dump goes (`--scene-dump`), or `None` for
    /// `<screenshot-dir>/scene.json`.
    pub scene_dump: Option<PathBuf>,
    /// Whether the run may make sound (`--capture-audio`).
    pub audio: bool,
    /// The interface scale pinned for this run (`--capture-ui-scale`), or
    /// `None` to use the preference. Honoured with or without a screenshot
    /// directory, as the pinned lens is.
    pub ui_scale: Option<f32>,
}

impl Default for CaptureStartup {
    fn default() -> Self {
        Self {
            dir: None,
            content: crate::screenshot::CaptureContent::WORLD_ONLY,
            scene_dump: None,
            audio: false,
            ui_scale: None,
        }
    }
}

/// The camera's start-up configuration: the fixed pose (if any), the optional
/// auto-spin and a pinned lens.
#[derive(Debug, Default)]
pub struct CameraStartup {
    /// The fixed start pose, or the login-snapped default.
    pub start: CameraStart,
    /// The optional auto-spin survey pan.
    pub spin: CameraSpin,
    /// A vertical field of view in radians overriding the persisted
    /// `CameraAngle` for this run (`--camera-fov`, in degrees on the command
    /// line), or `None` to use the preference.
    pub field_of_view: Option<f32>,
}

/// The skin configuration: which skin / theme to wear and whether to
/// hot-watch the `.css` files.
#[derive(Debug, Default)]
pub struct SkinRuntime {
    /// The initial skin + theme selection.
    pub selection: crate::skin::SkinSelection,
    /// Whether to watch the skin `.css` files for live edits (`--watch-skins`).
    pub watch: bool,
}

/// Which media engines a viewer session may start: the web (CEF) and video
/// (GStreamer) switches from `--disable-web-media` / `--disable-video-media`.
#[derive(Debug, Clone, Copy)]
pub struct MediaRuntime {
    /// Whether the web (CEF) engine may initialise.
    pub web: bool,
    /// Whether the video (GStreamer) engine may initialise.
    pub video: bool,
}

impl MediaRuntime {
    /// Every engine off, and no website login: an offline run, or a test
    /// that has no use for a Chromium process tree and a media pipeline per
    /// viewer.
    pub const OFF: Self = Self {
        web: false,
        video: false,
    };
}

impl Default for MediaRuntime {
    /// Everything on: the interactive viewer.
    fn default() -> Self {
        Self {
            web: true,
            video: true,
        }
    }
}

/// Everything a viewer App is built from. [`ViewerAppOptions::new`] is the
/// interactive viewer; a harness changes the fields it has a reason to.
#[derive(Debug)]
pub struct ViewerAppOptions {
    /// Who logs in, where, and as which viewer — at startup, or from the
    /// login screen. A replay run carries a placeholder the offline plugin
    /// never uses.
    pub login: ViewerLogin,
    /// A Second Life URL to open: where to log in, if it is a location on the
    /// login's grid, else opened on arrival (`crate::incoming_slurls`).
    pub slurl: Option<String>,
    /// The Second Life URLs other processes hand this viewer while it runs, or
    /// `None` for a viewer that takes none.
    pub slurl_inbox: Option<sl_viewer_platform::slurl_handoff::SlurlInbox>,
    /// What the session is fed beside the login.
    pub content: SessionContent,
    /// The unattended capture harness, if this is a capture run.
    pub capture: CaptureStartup,
    /// Where the camera starts, and a pinned lens.
    pub camera: CameraStartup,
    /// The skin the interface wears.
    pub skin: SkinRuntime,
    /// The directory the viewer's `assets/` tree (icons, locales, skins)
    /// sits in — what `BEVY_ASSET_ROOT` names — or `None` to resolve it as
    /// the binary does ([`crate::asset_root`]). A test states it to run a
    /// viewer on a copy it may edit.
    pub assets: Option<PathBuf>,
    /// Which media engines may start.
    pub media: MediaRuntime,
    /// Whether there is an OS window.
    pub window: WindowMode,
    /// Where settings, chat logs and the inventory cache live, if anywhere.
    pub storage: Storage,
    /// Whether the audio device is opened.
    pub audio_device: bool,
    /// Where secrets (a saved login password) are kept: the OS keychain for a
    /// resident, an in-memory store a test stage hands each of its viewers so
    /// nothing it does reaches the developer's own keychain
    /// (`crate::secrets`).
    pub secrets: Arc<dyn SecretStore>,
    /// The render debug knobs, or `None` to read them from the environment
    /// (`SL_VIEWER_DISABLE_GLOW`, `SL_VIEWER_SKY_DAY_POSITION`, …) — which is
    /// how the interactive viewer and a capture run take them.
    pub render_overrides: Option<RenderOverrides>,
    /// The avatar debug knobs, or `None` to read them from the environment
    /// (`SL_VIEWER_TPOSE`, `SL_VIEWER_JOINT_OVERRIDES`, …), as
    /// `render_overrides` are.
    pub avatar_overrides: Option<AvatarOverrides>,
    /// Whether the automation executor is installed
    /// (`sl_viewer_automation::AutomationPlugin`), and what feeds it: requests
    /// are carried out, and the state probes' recorders (the event log, the
    /// screenshot store, the render-settle cell) run. Off for the interactive
    /// viewer; a runtime switch, never a Cargo feature.
    pub automation: Automation,
    /// The name this viewer's log lines carry, or `None` for none: the App is
    /// built and every [`ViewerApp::update`] runs inside a `viewer` span with
    /// this `name` field, which Bevy's task pools and the session's threads
    /// carry to everything the App does. How several viewers in one process
    /// tell their lines apart — the tracing subscriber is process-wide.
    pub log_label: Option<String>,
    /// Whether the disconnect screen offers Log In Again: only where whoever
    /// runs the App starts the viewer again when [`LoginOutcome::log_in_again`]
    /// asks it to, as the binary does. Off by default, so a host that steps the
    /// App itself never offers a button that could only end the run.
    pub log_in_again: bool,
}

impl ViewerAppOptions {
    /// The interactive viewer logging in with `params` at startup: a window,
    /// the user's directories, sound, every media engine, the vendored avatar
    /// bodies and the render knobs from the environment.
    #[must_use]
    pub fn new(params: LoginParams) -> Self {
        Self::with_login(ViewerLogin::Now {
            params: Box::new(params),
            second_factor: None,
        })
    }

    /// The interactive viewer, logging in as `login` says.
    #[must_use]
    pub fn with_login(login: ViewerLogin) -> Self {
        Self {
            login,
            slurl: None,
            slurl_inbox: None,
            content: SessionContent {
                viewer_assets: default_viewer_assets(),
                fetch_server_chat_history: true,
                ..SessionContent::default()
            },
            capture: CaptureStartup::default(),
            camera: CameraStartup::default(),
            skin: SkinRuntime::default(),
            assets: None,
            media: MediaRuntime::default(),
            window: WindowMode::Windowed,
            storage: Storage::default(),
            audio_device: true,
            secrets: Arc::new(KeychainStore),
            render_overrides: None,
            avatar_overrides: None,
            automation: Automation::Off,
            log_label: None,
            log_in_again: false,
        }
    }
}

/// Builds the viewer App from a [`ViewerAppOptions`] — see the [module
/// documentation](self).
#[derive(Debug)]
pub struct ViewerAppBuilder {
    /// What to build.
    options: ViewerAppOptions,
}

/// The recoverable outcome of a viewer started with credentials: a retryable
/// login rejection, which stops the app — nobody is there to decide whether
/// to try again. (A second-factor challenge is answered inside the app,
/// [`crate::login_flow`]; a viewer on its login screen reports a rejection
/// there.) And, for any viewer, the user's Log In Again on the disconnect
/// screen.
#[derive(Resource, Debug, Default, Clone)]
pub struct LoginOutcome {
    /// The retryable "already logged in" rejection, if any.
    pub rejected: Option<LoginFailure>,
    /// The disconnect screen's Log In Again, if the user pressed it: the run
    /// ended so that the viewer is started again, the one way to a fresh world
    /// (`crate::disconnect_screen`).
    pub log_in_again: Option<crate::disconnect_screen::LogInAgain>,
}

/// A built viewer: [`run`](Self::run) it, or step it with
/// [`update`](Self::update).
#[derive(Debug)]
pub struct ViewerApp {
    /// The assembled App.
    app: App,
    /// The span it runs in: `viewer{name=…}` for a labelled viewer
    /// ([`ViewerAppOptions::log_label`]), none otherwise.
    span: tracing::Span,
}

impl ViewerAppBuilder {
    /// A builder for the viewer `options` describe.
    #[must_use]
    pub const fn from_options(options: ViewerAppOptions) -> Self {
        Self { options }
    }

    /// Assemble the App. Nothing runs yet: no frame has been stepped and no
    /// login has started.
    ///
    /// # Errors
    ///
    /// Returns [`Error::ScreenshotDir`] if the capture directory cannot be
    /// created — the run was started to take frames, and one that cannot write
    /// them has already failed — and [`Error::AutomationSocket`] if the
    /// automation socket cannot be opened.
    pub fn build(self) -> Result<ViewerApp, Error> {
        // Created under the subscriber current now, and entered for the build
        // too: a plugin's build logs, and the tasks it spawns carry the span on.
        let span = self
            .options
            .log_label
            .as_deref()
            .map_or_else(tracing::Span::none, |name| {
                tracing::info_span!("viewer", name)
            });
        let app = span.in_scope(|| Self::assemble(self.options))?;
        Ok(ViewerApp { app, span })
    }

    /// The whole of [`build`](Self::build) but the span.
    fn assemble(options: ViewerAppOptions) -> Result<App, Error> {
        let ViewerAppOptions {
            login,
            slurl,
            slurl_inbox,
            content,
            capture,
            camera,
            skin,
            assets,
            media,
            window,
            storage,
            audio_device,
            secrets,
            render_overrides,
            avatar_overrides,
            automation,
            log_label: _,
            log_in_again,
        } = options;
        let SessionContent {
            viewer_assets,
            play_animation,
            repeat_animation,
            fetch_server_chat_history,
            task_inventory_reply_grace,
            logout_timeout,
            search_answer_timeout,
            replay,
            benchmark,
        } = content;
        // Offline (avatar-state replay) mode: the plugin registers its event/resource
        // substrate but never logs in; the session is fed synthetic events from the
        // bundle instead (see `crate::avatar_replay`).
        let offline = replay.is_some();
        let CameraStartup {
            start: camera_start,
            spin: camera_spin,
            field_of_view: camera_fov,
        } = camera;
        let spin_without_pose = camera_spin.rate != 0.0 && camera_start.position.is_none();
        let SkinRuntime {
            selection: skin,
            watch: watch_skins,
        } = skin;
        let windowed = window == WindowMode::Windowed;
        // A viewer that must not touch the desktop gets a private clipboard,
        // inserted before `DefaultPlugins` so Bevy's `ClipboardPlugin` never
        // opens the system one: a copy in it is what a paste in this App reads
        // back, and the user's clipboard is never read or written.
        let private_clipboard = !windowed;
        // Every location this viewer reads or writes, inserted (below) before
        // any plugin builds a store from it.
        let paths = storage.paths();
        let stores_anything = paths.stores_anything();
        // Per-avatar on-disk directories, keyed by grid + avatar name (with UUID
        // rename discovery). Each kind lands under the XDG root that fits it: chat
        // transcripts under state, the inventory cache under cache, account settings
        // under config — a separate `accounts/<grid>/<name>/` tree under each.
        // Derived from the login parameters (grid from the login URI, name from the
        // request) and resolved to the avatar's directory at login, once the UUID is
        // known — by the plugin (`account_dirs`, for chat / inventory) and the
        // settings account-scope loader (`AccountContext` + `load_account_settings`).
        // A viewer on its login screen derives all of this when its user logs in
        // (`crate::login_screen`); one started with credentials, now.
        let (mut params, second_factor, form) = match login {
            ViewerLogin::Now {
                params,
                second_factor,
            } => (Some(*params), second_factor, None),
            ViewerLogin::Screen { channel, version } => (
                None,
                None,
                Some(crate::login_screen::LoginForm { channel, version }),
            ),
        };
        let parked_slurl = slurl.and_then(|url| match &mut params {
            Some(params) => crate::incoming_slurls::start_there(params, url),
            // The login screen's, if it is a location.
            None => Some(url),
        });
        let scope = params
            .as_ref()
            .map(|params| crate::login_flow::LoginScope::of(params, &paths));
        let account_dirs = scope.as_ref().and_then(|scope| scope.account_dirs.clone());
        let scene_identity = params
            .as_ref()
            .map(|params| crate::scene_dump::DumpIdentity {
                channel: params.request.channel.clone(),
                version: params.request.version.clone(),
                grid: sl_account_dirs::grid_dir_name(&params.login_uri),
            });

        // Resolve the system time zone now, while the process is still single-threaded:
        // it reads the `TZ` environment variable, and reading the environment is only
        // sound before Bevy's task pools spawn (below, with `DefaultPlugins`). The
        // snapshot floater reuses this cached zone to stamp filenames in local time.
        let local_time_zone = crate::local_time::LocalTimeZone::capture();

        let mut app = App::new();
        app.insert_resource(local_time_zone);
        // Before any plugin: every asset store is built from it
        // (`ViewerPaths::of`), and a store built without it keeps nothing on
        // disk.
        app.insert_resource(paths.clone());
        app.insert_resource(crate::slurl_dispatch::ParkedSlurl(parked_slurl));
        if let Some(inbox) = slurl_inbox {
            app.insert_resource(crate::incoming_slurls::IncomingSlurls(inbox));
        }
        app.insert_resource(crate::secrets::ViewerSecrets(secrets));
        if private_clipboard {
            crate::clipboard::use_private_clipboard(&mut app);
        }
        // The render debug knobs (`SL_VIEWER_DISABLE_GLOW`, `SL_VIEWER_SKY_DAY_POSITION`,
        // …), read from the environment exactly once and only here — while the process
        // is still single-threaded — unless the caller stated them, and the environment
        // state their day-position pin seeds. Every consumer reads the resource.
        let render_overrides = render_overrides.unwrap_or_else(RenderOverrides::from_env);
        app.insert_resource(crate::environment::EnvironmentState::from_overrides(
            &render_overrides,
        ));
        app.insert_resource(render_overrides);
        // Likewise the avatar debug knobs.
        app.insert_resource(avatar_overrides.unwrap_or_else(AvatarOverrides::from_env));
        // What the login decides beside the session — the per-avatar settings'
        // identity, the land cache, the About floater's facts and who an
        // automation hello names — inserted before any plugin initialises its
        // own default of them. A viewer on its login screen holds placeholders
        // until its user logs in.
        let automated = automation != Automation::Off;
        if let Some(scope) = scope {
            scope.insert(app.world_mut(), automated);
        } else {
            let (account_context, identity) = crate::login_flow::LoginScope::before_login();
            app.insert_resource(account_context);
            if automated {
                app.insert_resource(identity);
            }
            app.insert_resource(sl_viewer_world_view::session::LoginScreen);
        }
        if let Some(form) = form {
            app.insert_resource(form);
        }
        if let Some(params) = &params {
            app.insert_resource(crate::login_flow::PendingLogin {
                params: params.clone(),
                account_dirs: account_dirs.clone(),
            });
        }
        if let Some(second_factor) = second_factor {
            app.insert_resource(crate::login_flow::SecondFactorSource(second_factor));
        }
        let default_plugins = DefaultPlugins
            // Resolve the viewer's own `assets/` (icons, locales, skins) rather
            // than inheriting Bevy's executable-relative default, which a binary
            // run out of `target/` finds nothing under — see `asset_root`.
            //
            // Watch the asset directory so an edited skin `.css` re-applies live
            // (`--watch-skins`, the skin-authoring loop). Off unless asked, since
            // watching carries a small background cost.
            .set(crate::asset_root::asset_plugin(
                assets.as_deref(),
                watch_skins.then_some(true),
            ))
            // The binary installs its own `tracing` subscriber (so the
            // pre-window login logs go somewhere), and a harness captures the
            // logs itself; drop Bevy's `LogPlugin` to avoid the "global
            // subscriber already set" clash.
            .disable::<LogPlugin>()
            // Bevy's own audio output: the viewer plays every sound through its
            // `sl-audio` mixer (`AudioPlugin` of `crate::audio`, which honours
            // `audio_device`), and Bevy's plugin opened a second, silent rodio
            // stream on the default device at startup in every mode — a test
            // viewer and a headless one included. Only its `AudioSource` asset
            // is used (a skin's UI sound files), registered below.
            .disable::<bevy::audio::AudioPlugin>();
        // Only a windowed viewer reads the machine's input devices; every other
        // mode is driven by its caller alone, and a gamepad left on the desk
        // must not steer a test.
        let default_plugins = if windowed {
            default_plugins
        } else {
            default_plugins.disable::<GilrsPlugin>()
        };
        match window {
            WindowMode::Windowed => {
                // Start the cursor free (visible, un-grabbed): the viewer opens in
                // third-person, whose pointer is free to click the world / UI.
                // `crate::input_context::drive_cursor_grab` captures it only when the
                // camera enters mouselook. (In screenshot mode it stays free
                // regardless, so an unattended capture run never hijacks the
                // desktop's pointer.)
                let cursor_options = CursorOptions {
                    grab_mode: CursorGrabMode::None,
                    visible: true,
                    ..default()
                };
                app.add_plugins(default_plugins.set(WindowPlugin {
                    primary_window: Some(Window {
                        title: "sl-client-bevy-viewer".to_owned(),
                        // Wayland app-id (also X11 WM_CLASS) so compositors can
                        // match window rules / icons to this application.
                        name: Some("sl-client-bevy-viewer".to_owned()),
                        ..default()
                    }),
                    primary_cursor_options: Some(cursor_options),
                    // Don't let Bevy's default close-to-exit despawn the window on a
                    // close request (X button, or a Wayland compositor close): our
                    // `handle_quit_requests` owns it and logs out gracefully first.
                    close_when_requested: false,
                    ..default()
                }));
                // The screen-reader tree, built from the automation's semantic
                // model while an assistive technology listens. Only a winit
                // window has an AccessKit adapter, so only this mode.
                app.add_plugins(sl_viewer_automation::AccessKitBridgePlugin);
            }
            WindowMode::Windowless => {
                app.add_plugins(
                    default_plugins
                        .set(WindowPlugin {
                            // No window at all, and the app must not exit for the
                            // lack of one.
                            primary_window: None,
                            exit_condition: ExitCondition::DontExit,
                            ..default()
                        })
                        // No event loop: the caller drives `update` itself, so the
                        // frames are counted rather than raced.
                        .disable::<WinitPlugin>()
                        // No render thread either: with the render app run inline,
                        // one `update` is exactly one rendered frame and everything
                        // the render world logs lands on the caller's thread.
                        .disable::<PipelinedRenderingPlugin>(),
                )
                .add_plugins(ScheduleRunnerPlugin::run_loop(core::time::Duration::ZERO));
            }
            WindowMode::Headless {
                size,
                watch,
                render_thread,
            } => {
                let default_plugins = default_plugins.set(WindowPlugin {
                    // The primary window is spawned below, off-screen.
                    primary_window: None,
                    // Nothing closes the off-screen window; the run ends
                    // through the session's logout, like any quit.
                    exit_condition: ExitCondition::DontExit,
                    // A close of the watch window is a quit request that
                    // `handle_quit_requests` turns into a graceful logout.
                    close_when_requested: false,
                    ..default()
                });
                // As `Windowless`, one `update` is exactly one rendered frame,
                // unless the caller asked for the render thread
                // (`render_thread`), or a benchmark asked to time the frame a
                // window would show (`--replay-benchmark-pipelined`).
                let default_plugins =
                    if render_thread || benchmark.as_ref().is_some_and(|run| run.pipelined) {
                        default_plugins
                    } else {
                        default_plugins.disable::<PipelinedRenderingPlugin>()
                    };
                if watch {
                    // winit for the watch window only: it creates no platform
                    // window for the off-screen one, and drops every input event
                    // the view-only watch window receives.
                    app.add_plugins(default_plugins).add_plugins(
                        crate::watch_window::WatchWindowPlugin {
                            frame: crate::screenshot::CaptureSize {
                                width: size.x,
                                height: size.y,
                            },
                        },
                    );
                } else {
                    app.add_plugins(default_plugins.disable::<WinitPlugin>())
                        .add_plugins(ScheduleRunnerPlugin::run_loop(if benchmark.is_some() {
                            // A frame-rate cap would hide every frame faster
                            // than it, which is what a benchmark measures.
                            core::time::Duration::ZERO
                        } else {
                            core::time::Duration::from_secs_f64(1.0 / HEADLESS_FRAME_RATE)
                        }));
                }
                spawn_offscreen_window(&mut app, size);
                app.add_plugins(sl_viewer_ui_core::synthetic_input::SyntheticInputPlugin);
            }
        }
        if !windowed {
            // A viewer with no window of its own puts no chooser on the
            // desktop: nobody could answer it there. Whoever drives the viewer
            // answers it instead (`AnswerFileDialog`).
            app.insert_resource(crate::file_dialog::FileDialogBackend::Answered);
            // Nor does it become the desktop's program for Second Life links.
            app.insert_resource(
                sl_viewer_platform::slurl_registration::SlurlHandlerBackend::Untouched,
            );
        }
        // The one part of Bevy's audio the viewer uses: the `AudioSource` asset
        // and its loader, which a skin's UI sound files load as (the clips are
        // decoded into the viewer's own mixer, never played by Bevy).
        app.init_asset::<bevy::audio::AudioSource>()
            .init_asset_loader::<bevy::audio::AudioLoader>();
        app.insert_resource(skin).add_plugins(SlClientPlugin {
            params: params.clone(),
            diagnostics: true,
            circuit_probe: sl_client_bevy::CircuitProbe::Off,
            region_handshake_reply_flags: sl_client_bevy::RegionHandshakeReplyFlags::CLIENT_DEFAULT,
            // Log every text-chat type to the per-avatar chat directory — the
            // pre-login default; once the account settings load,
            // `preferences_chat` pushes the avatar's stored logging preferences
            // over this via `Command::SetChatLogConfig`. With no directories
            // there is nowhere to log to.
            chat_log_config: if stores_anything {
                ChatLogConfig {
                    enabled: BTreeSet::from([
                        LoggedChatType::Nearby,
                        LoggedChatType::InstantMessage,
                        LoggedChatType::Group,
                        LoggedChatType::Conference,
                    ]),
                    ..ChatLogConfig::default()
                }
            } else {
                ChatLogConfig::default()
            },
            // The grid's `LSLSyntax` document is the grid's, not an avatar's, so
            // it is cached by its id under the cache root itself, beside the
            // asset caches; the per-avatar directories come from `account_dirs`.
            directories: ClientDirectories {
                shared_cache_dir: paths.resolved_cache_root(),
                ..ClientDirectories::default()
            },
            account_dirs,
            // Cache the inventory tree per avatar (agent tree + Library).
            inventory_cache_config: InventoryCacheConfig {
                enabled: stores_anything,
                cache_library: stores_anything,
            },
            // **On**, which the default is not. The flag defaults off so a *library*
            // consumer that ignores inventory pays nothing for it; a viewer is the
            // other case entirely, and leaving it off meant caching a tree we never
            // fetched — the persistence paid for, the completeness not.
            //
            // Everything that asks a question of the whole inventory is wrong
            // without it, and wrong *silently*, because a folder nobody has expanded
            // simply contributes nothing: inventory search matches only what has
            // been browsed to, and the settings surfaces (the quick-preferences
            // combos, the My Environments library, the settings picker) listed only
            // the folders the user happened to have opened — which is how a freshly
            // created sky came to be invisible until its folder was clicked.
            //
            // The cost is bounded and paid once per account: the crawl is
            // breadth-first with a bounded number of folder-contents requests in
            // flight, and the on-disk cache above reconciles against the login
            // skeleton so version-matching folders skip the refetch on every later
            // login.
            background_inventory_fetch: true,
            fetch_server_chat_history,
            offline,
            requested_capabilities: None,
            task_inventory_reply_grace,
            logout_timeout,
        });
        // The six plugin groups (`crate::viewer_plugins`): the interface first
        // (the world group's pie menus need its scaffold), then input, the render
        // stack (whose `SlFaceMaterialPlugin` the editor plugins' `FromWorld`
        // resources build against), the world fold, the build tools, and what
        // the viewer needs of the machine.
        // A capture run is unattended, so like the cursor grab below it leaves
        // the SpaceNavigator alone: the device is read straight off the machine,
        // and a touch on it — or a button event — turned a pinned camera into a
        // flycam mid-run and moved it off its subject.
        app.add_plugins(ViewerUiPlugins)
            .add_plugins(if windowed && capture.dir.is_none() {
                ViewerInputPlugins::default()
            } else {
                ViewerInputPlugins::without_devices()
            })
            .add_plugins(ViewerRenderPlugins::default())
            .add_plugins(ViewerWorldPlugins::default())
            .add_plugins(ViewerEditPlugins)
            .add_plugins(ViewerShellPlugins {
                audio_device,
                media,
                headless: !windowed,
            });
        if let Some(timeout) = search_answer_timeout {
            app.insert_resource(crate::search::SearchAnswerTimeout(timeout));
        }
        run_frame_schedules_on_one_thread(&mut app);
        app
            // Where the state probes read the models of the viewer's heavy crates
            // (`sl_viewer_automation::ProbeSources`). Plain function pointers,
            // run only when a probe asks, so every viewer carries them.
            .insert_resource(crate::automation_sources::probe_sources())
            // The viewer settings store (viewer-ui-settings-store), the reference's
            // `gSavedSettings`: registers each feature's settings and loads any persisted
            // global overrides (e.g. SpaceNavigator sensitivities). `REGISTRARS` is the
            // binary's to hold — a store that named its own users would depend on all of
            // them — so the store is inserted here and only its *persistence* is a plugin.
            // With no storage the store has no file behind it: every setting reads its
            // declared default and nothing is ever written.
            .insert_resource(ViewerSettings::load_or_declared(
                paths.global_settings_file(),
                crate::REGISTRARS,
            ))
            // Hand the settings store the one runtime fact its account-scope loader
            // needs. It reads this mirror rather than `SlIdentity` so that the
            // protocol stack does not sit underneath every crate that reads a
            // setting.
            .add_systems(Update, mirror_agent_id.before(load_account_settings))
            // The debug camera override (`--camera-position` / `--camera-look-at` /
            // `--camera-spin`): `setup_scene` reads the start pose, `drive_flycam` reads
            // the spin, and third-person auto-follows when no pose is fixed. The world
            // context may grab the cursor (only in mouselook) unless this is an
            // unattended screenshot run or has no window, whose whole point is to
            // leave the desktop's pointer alone.
            .insert_resource(CursorGrabAllowed(windowed && capture.dir.is_none()))
            .insert_resource(camera_start)
            .insert_resource(camera_spin)
            .init_resource::<LoginOutcome>()
            .init_resource::<AnimationManager>()
            // The session driver and its shutdown: the `SlEvent` fold, the draw
            // distance and interest-camera reports, the graceful logout every quit
            // path routes through, and the synchronous exit save. `--repeat-animation`
            // is the one part that is a run's choice rather than the session's.
            .add_plugins(crate::session::SessionDriverPlugin { repeat_animation })
            // The debug animations to play on the own avatar once it lands
            // (`--play-animation`), over the plugin's "play nothing" default.
            .insert_resource(PlayOnLogin {
                animations: play_animation
                    .iter()
                    .copied()
                    .map(AnimationKey::from)
                    .collect(),
                repeat: repeat_animation,
            })
            .add_systems(Startup, setup_scene)
            // A challenge is answered in place; a rejection ends a run that has
            // nobody to decide on a retry, and is the login screen's to report.
            .add_systems(Update, crate::login_flow::answer_second_factor)
            // The login screen, for a viewer started on it.
            .add_plugins(crate::login_screen::LoginScreenPlugin)
            // What a grid can hold a login for (its terms, a critical
            // message), on either road in.
            .add_plugins(crate::login_terms::LoginTermsPlugin)
            .add_plugins(crate::secrets::SecretsPlugin)
            .add_systems(
                Update,
                capture_login_outcome.run_if(not(resource_exists::<
                    sl_viewer_world_view::session::LoginScreen,
                >)),
            )
            // What the login brings waits for the strings: an offline offer's
            // card composed before the locale bundles load would show its keys
            // for good.
            .insert_resource(sl_client_bevy::SlEventHold)
            .add_systems(
                Update,
                release_session_hold
                    .run_if(resource_exists::<sl_client_bevy::SlEventHold>)
                    .before(sl_client_bevy::SlClientSystems::SessionDrained),
            );
        // The request executor and what it reads: requests submitted to its
        // queue are carried out through the same synthetic input a headless
        // viewer installs, and answered with responses — to the caller, or
        // over the socket.
        match automation {
            Automation::Off => {}
            Automation::InProcess => {
                app.add_plugins(sl_viewer_automation::AutomationPlugin);
            }
            Automation::Socket(path) => {
                let endpoint = sl_viewer_automation::RemoteEndpoint::open(&path)
                    .map_err(Error::AutomationSocket)?;
                app.add_plugins(sl_viewer_automation::RemoteAutomationPlugin::new(endpoint));
            }
        }
        if automated {
            // The event log's sound stream: the sounds' crate carries the audio
            // backend, which the automation crate must not depend on.
            app.add_systems(
                Update,
                (
                    crate::automation_sources::log_ui_sounds,
                    crate::automation_sources::log_collision_sounds,
                ),
            );
        }
        // (Worn rigid attachments no longer need a hand re-propagation: their
        // attachment-point node is an avatar-root child whose local `Transform` the
        // pose driver's socket writer sets each frame, so ordinary change-gated
        // propagation seats the worn subtree — the former `pose_attachment_nodes`
        // pass, Phase 4 §5.4.)
        // Load the client-side avatar assets (if a directory was given) so rigged
        // bodies replace the placeholder spheres; absent them the viewer keeps spheres.
        if let Some(library) = load_avatar_library(viewer_assets.as_deref()) {
            app.insert_resource(library);
        }
        if spin_without_pose {
            // Only the flycam spins, and only a fixed start pose starts in it;
            // the third-person camera would ignore the spin without a word.
            warn!("--camera-spin has no effect without --camera-position");
        }
        if repeat_animation && play_animation.is_empty() {
            // There is nothing to repeat, and a silent no-op looks exactly like a
            // run that worked — the same reasoning as the `--capture-*` warnings.
            // (The repeat *system* is `SessionDriverPlugin`'s to add or not.)
            warn!("--repeat-animation has no effect without --play-animation");
        }
        // Avatar-state replay (viewer-avatar-state-dump-replay): inject the bundle's
        // captured events once and drive the optional test rig (orbit light /
        // reflection probe). Only present in `--replay` mode.
        if let Some(config) = replay {
            app.insert_resource(config)
                .add_plugins(crate::avatar_replay::AvatarReplayPlugin);
        }
        if let Some(benchmark) = benchmark {
            app.add_plugins(
                sl_viewer_world_view::replay_benchmark::ReplayBenchmarkPlugin { benchmark },
            );
        }
        // A session the grid ends after arrival greys the world and says why,
        // rather than closing the window — except in a capture run, which nobody
        // is there to read and which must fail rather than photograph a dead
        // world, and in a replay, which has no grid.
        if capture.dir.is_none() && !offline {
            app.insert_resource(sl_viewer_world_view::session::DisconnectScreen)
                .add_plugins(crate::disconnect_screen::DisconnectScreenPlugin { log_in_again });
        }
        // In screenshot mode, capture a numbered PNG sequence after a startup delay,
        // then quit (the R11 offline-inspection harness) — from the window, or from
        // an off-screen target of the pinned `--capture-size` when one was asked for.
        if let Some(dir) = capture.dir.as_deref() {
            // Abort here rather than warning and running on. A run given
            // `--screenshot-dir` exists to write frames into it; carrying on gives
            // a `ScreenshotPlugin` that fails on every single capture, which buries
            // the one error that explains why under a run's worth of noise.
            fs_err::create_dir_all(dir).map_err(Error::ScreenshotDir)?;
            if !capture.audio {
                app.insert_resource(crate::volume_panel::SilenceAudioForRun);
            }
            app.add_plugins(crate::screenshot::ScreenshotPlugin {
                dir: dir.to_path_buf(),
                content: capture.content,
                // A replay run has no grid, so it must not wait for a region to come
                // up before it photographs the avatar it rebuilt offline.
                grid_expected: !offline,
                // A headless viewer's window is off-screen at its own fixed size,
                // so it is the frame; a real window's size is the compositor's,
                // so the frame is an image of the pinned size instead.
                target: if matches!(window, WindowMode::Headless { .. }) {
                    crate::screenshot::CaptureTarget::Window
                } else {
                    crate::screenshot::CaptureTarget::PinnedImage
                },
            });
            // The structured description of the scene those frames were taken from,
            // in the same document the patched Firestorm writes — so a frame pair
            // that differs can be asked *why* it differs. `--scene-dump` moves it;
            // by default it lands beside the frames it describes.
            app.add_plugins(crate::scene_dump::SceneDumpPlugin {
                path: capture
                    .scene_dump
                    .clone()
                    .unwrap_or_else(|| dir.join("scene.json")),
                // A capture logs in with credentials; one started on the login
                // screen names whatever grid it is on as nothing.
                identity: scene_identity.unwrap_or_else(|| crate::scene_dump::DumpIdentity {
                    channel: String::new(),
                    version: String::new(),
                    grid: String::new(),
                }),
            });
        } else if capture.scene_dump.is_some() {
            // A dump describes the scene a capture's last frame was taken from, so
            // without a capture there is no moment to describe. Say so rather than
            // writing nothing and leaving the operator to wonder.
            warn!("--scene-dump has no effect without --screenshot-dir");
        } else if capture.content != uncaptured_content(window, capture.content) {
            // Capture knobs with nothing to capture is a mistyped command line, and a
            // silent no-op would look exactly like a run that worked.
            warn!("the --capture-* options have no effect without --screenshot-dir");
        }
        // A lens pinned for this run (`--camera-fov`), which beats the persisted
        // `CameraAngle` without rewriting it.
        if let Some(radians) = camera_fov {
            app.insert_resource(crate::preferences_camera_move::CameraFovOverride { radians });
        }
        // Likewise an interface scale pinned for this run (`--capture-ui-scale`).
        if let Some(factor) = capture.ui_scale {
            app.insert_resource(crate::preferences_general::UiScaleOverride { factor });
        }
        Ok(app)
    }
}

impl ViewerApp {
    /// Run the App to completion, returning any recoverable login outcome (an
    /// MFA challenge or a retryable rejection) it stopped on.
    ///
    /// # Errors
    ///
    /// Returns [`Error::AppFailed`] if the Bevy app exited with a failing
    /// status, which is **not** a recoverable outcome: the caller must not retry
    /// it the way it retries an MFA challenge.
    pub fn run(mut self) -> Result<LoginOutcome, Error> {
        // Copied out as it is captured, because it cannot be read back after:
        // `App::run` hands the App to its runner and leaves an empty one
        // behind, so the world the outcome was captured in is gone by the time
        // `run` returns. Reading it from `self.app` afterwards always found
        // nothing, and the binary ended its session on every MFA challenge
        // instead of answering it.
        let slot: Arc<Mutex<LoginOutcome>> = Arc::default();
        let sink = Arc::clone(&slot);
        self.app
            .add_systems(Last, move |outcome: Res<LoginOutcome>| {
                if outcome.is_changed() {
                    *sink.lock().unwrap_or_else(PoisonError::into_inner) = outcome.clone();
                }
            });
        let exit = self.span.in_scope(|| self.app.run());
        // Reported only on a clean exit. An app that failed has not "stopped on
        // an MFA challenge"; it stopped on the failure, and handing the caller
        // a challenge to retry would send it round the login loop again on the
        // strength of a run that never got that far.
        let outcome = core::mem::take(&mut *slot.lock().unwrap_or_else(PoisonError::into_inner));
        match exit {
            AppExit::Success => Ok(outcome),
            AppExit::Error(code) => Err(Error::AppFailed(code)),
        }
    }

    /// Finish the App's plugins for a caller that steps it itself rather than
    /// [`run`](Self::run)ning it: Bevy's `App::finish` and `App::cleanup`,
    /// which build the render app and publish its device into the main world
    /// (`run` does both itself). Inside the viewer's span.
    pub fn finish(&mut self) {
        self.span.in_scope(|| {
            self.app.finish();
            self.app.cleanup();
        });
    }

    /// Step one frame, inside the viewer's span.
    pub fn update(&mut self) {
        self.span.in_scope(|| self.app.update());
    }

    /// The span the viewer runs in (none for an unlabelled viewer), for a
    /// caller that steps [`app_mut`](Self::app_mut) itself.
    #[must_use]
    pub const fn span(&self) -> &tracing::Span {
        &self.span
    }

    /// The App, for a caller that steps it frame by frame or adds to it.
    pub const fn app_mut(&mut self) -> &mut App {
        &mut self.app
    }

    /// The App, to read.
    pub const fn app(&self) -> &App {
        &self.app
    }

    /// The App itself, for a caller that owns it from here on.
    pub fn into_app(self) -> App {
        self.app
    }
}

/// A viewer the in-process automation transport hosts steps inside its span,
/// so every line it logs stays attributable.
impl sl_viewer_automation::HostedApp for ViewerApp {
    fn app(&self) -> &App {
        &self.app
    }

    fn app_mut(&mut self) -> &mut App {
        &mut self.app
    }

    fn step(&mut self) {
        self.update();
    }
}

/// What the `--capture-*` options hold when none was given for a run in
/// `window` mode, against which a run without a capture directory is checked.
/// Headless, the size is the off-screen window's, which is not a capture knob
/// with nothing to capture.
const fn uncaptured_content(
    window: WindowMode,
    content: crate::screenshot::CaptureContent,
) -> crate::screenshot::CaptureContent {
    crate::screenshot::CaptureContent {
        size: if matches!(window, WindowMode::Headless { .. }) {
            content.size
        } else {
            crate::screenshot::CaptureSize::DEFAULT
        },
        ..crate::screenshot::CaptureContent::WORLD_ONLY
    }
}

/// Spawn a headless viewer's primary window: off-screen (Bevy's
/// `OffscreenWindow` — no platform window, an off-screen texture as its swap
/// chain), `size` physical pixels, with its scale factor pinned to 1 so a
/// logical pixel — what the UI, picking and the input injector speak — is a
/// pixel of the frame.
fn spawn_offscreen_window(app: &mut App, size: UVec2) {
    app.world_mut().spawn((
        Window {
            title: "sl-client-bevy-viewer (headless)".to_owned(),
            resolution: bevy::window::WindowResolution::new(size.x, size.y)
                .with_scale_factor_override(1.0),
            ..default()
        },
        bevy::window::PrimaryWindow,
        bevy::window::OffscreenWindow,
    ));
}

/// The vendored character directory (`viewer-assets/character/` at the
/// workspace root, see its README for provenance), when this build still sits
/// beside its sources — the default for `--viewer-assets` /
/// `SL_VIEWER_ASSETS`, so avatars get the real Linden bodies out of the box
/// while an explicit flag or environment variable still overrides.
#[must_use]
pub fn default_viewer_assets() -> Option<PathBuf> {
    let vendored = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()?
        .join("viewer-assets/character");
    vendored.is_dir().then_some(vendored)
}

/// Load the system-avatar `character/` assets from `dir`, logging (and swallowing)
/// a failure so a bad `--viewer-assets` path leaves avatars as placeholder
/// spheres rather than aborting the session.
fn load_avatar_library(dir: Option<&Path>) -> Option<AvatarAssetLibrary> {
    let dir = dir?;
    match AvatarAssetLibrary::load(dir) {
        Ok(library) => Some(library),
        Err(error) => {
            warn!(
                "failed to load avatar assets from {}: {error}; avatars stay spheres",
                dir.display()
            );
            None
        }
    }
}

/// Startup system: spawn the one [`ViewerCamera`](crate::world_api::ViewerCamera).
/// The scene's directional light (the sun / moon) is spawned by
/// `sky::setup_sky`, which also drives it from the region's environment.
///
/// The camera starts in third-person, which follows the avatar as soon as it
/// arrives (`camera::position_camera`), so no login camera-snap is needed. A fixed
/// `--camera-position` instead starts it in **flycam** at that absolute pose (and
/// aims it), which is what the unattended screenshot harness frames from; the
/// `SL_VIEWER_CAMERA_*` envs seed the third-person orbit so the harness can also
/// frame the avatar from a chosen angle.
pub(crate) fn setup_scene(
    mut commands: Commands,
    camera_start: Res<CameraStart>,
    mut mode: ResMut<CameraMode>,
) {
    let mut rig = CameraRig::default();
    // Seed the third-person orbit from the debug framing (a no-op when empty).
    rig.seed_orbit(camera_start.orbit);
    let camera_transform = if let Some(position) = camera_start.position {
        // A fixed pose is a flycam pose: place and aim it, and leave it alone.
        let mut transform = Transform::from_translation(position);
        if let Some(look) = camera_start.look {
            rig.aim_along(look);
            // `drive_flycam` owns the flycam transform and only integrates input
            // deltas onto it — it never reads the rig's yaw/pitch. So the initial
            // facing has to be baked into the transform rotation here, or the camera
            // keeps its identity (SL-north) orientation and `--camera-look-at` is
            // silently ignored. Reconstruct the rotation from the rig exactly as
            // mouselook does (`aim_quat` → forward along `look`), so the transform
            // and rig agree from the first frame.
            transform.rotation = rig.aim_quat();
        }
        *mode = CameraMode::Flycam;
        transform
    } else {
        // A provisional pose near a region centre; `position_camera` moves it to
        // frame the avatar the moment one arrives.
        Transform::from_translation(Vec3::new(128.0, 30.0, -128.0))
    };
    commands.spawn((viewer_camera_bundle(camera_transform), rig));
}

/// The longest the session's reports wait for the locale bundles; past it they
/// are let through with a warning rather than a viewer that never logs in.
const LOCALE_WAIT_SECS: f32 = 10.0;

/// Let the session's reports through ([`sl_client_bevy::SlEventHold`]) once the
/// strings have settled ([`crate::i18n::LocaleSettled`]), or after
/// [`LOCALE_WAIT_SECS`].
fn release_session_hold(
    mut commands: Commands,
    settled: Option<Res<crate::i18n::LocaleSettled>>,
    time: Res<Time<Real>>,
) {
    if settled.is_none() {
        if time.elapsed_secs() < LOCALE_WAIT_SECS {
            return;
        }
        warn!(
            "the locale bundles had not loaded after {LOCALE_WAIT_SECS} s; letting the \
             session's reports through"
        );
    }
    commands.remove_resource::<sl_client_bevy::SlEventHold>();
}

/// Capture a retryable rejection into the [`LoginOutcome`] resource and exit the
/// app, for its caller to report.
fn capture_login_outcome(
    mut rejected: MessageReader<SlLoginRejected>,
    mut outcome: ResMut<LoginOutcome>,
    mut exit: MessageWriter<AppExit>,
) {
    for rejection in rejected.read() {
        outcome.rejected = Some(rejection.0.clone());
        exit.write(AppExit::Success);
    }
}

/// Mirror the logged-in agent's UUID from the runtime's `SlIdentity` into
/// [`SettingsAgent`], which is all `sl-viewer-settings`' account-scope loader
/// needs to know about login.
///
/// The settings store is a floor nearly every crate in the viewer stands on, so
/// it names no runtime: reading `SlIdentity` there put `sl-proto`, `sl-wire`,
/// `sl-asset`, `reqwest` and `tokio` underneath all of them for one `Uuid`. The
/// composition root is the one place that legitimately knows both sides, so the
/// mirroring lives here.
fn mirror_agent_id(identity: Res<sl_client_bevy::SlIdentity>, mut agent: ResMut<SettingsAgent>) {
    let current = identity.agent_id.map(|id| id.uuid());
    if agent.0 != current {
        agent.0 = current;
    }
}
