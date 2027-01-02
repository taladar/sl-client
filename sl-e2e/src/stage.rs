//! [`StageBuilder`] and [`Stage`]: a fake grid, N viewers each logged in as
//! its own account, and the grid-control handle — set up, handed to a test
//! body, and taken down again whatever the body did.

use core::time::Duration;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Instant;

use bevy::math::UVec2;
use serde_json::json;
use sl_automation_proto::Probe;
use sl_client_bevy::{LoginParams, LoginRequest, StartLocation};
use sl_client_bevy_viewer::assembly::{
    Automation, LoginOutcome, MediaRuntime, SecondFactor, SkinSelection, Storage, ViewerApp,
    ViewerAppBuilder, ViewerAppOptions, ViewerLogin, ViewerPaths, WindowMode,
};
use sl_fake_grid::fixtures::scenarios;
use sl_fake_grid::{AccountConfig, FakeAgent, FakeGrid, FakeGridBuilder, RegionConfig};
use sl_proto::{AgentKey, Maturity, RegionCoordinates};
use sl_repl::{ADITI_ACCOUNT_POOL, LoginCooldown, RationGrant};
use sl_secret_store::{MemoryStore, SecretStore};
use sl_viewer_automation::{BuildError, InProcessHost, ViewerHandle};
use sl_viewer_driver::{Viewer, ViewerOptions};
use sl_viewer_launch::{Ending, LOGOUT_GRACE, Launch, RunningViewer, ViewerDir};
use sl_viewer_world_avatar::avatar_overrides::AvatarOverrides;
use sl_viewer_world_scene::render_overrides::RenderOverrides;
use sl_viewer_world_view::session::TerminationFlag;

use crate::backend::Backend;
use crate::error::{BodyError, StageError};
use crate::grid::Grid;
use crate::live::{LiveAccount, LiveAccounts};
use crate::logs::RouteGuard;
use crate::need::{Need, unmet};

/// Every stage account's first name; a viewer's label is its last name.
pub const FIRST_NAME: &str = "Stage";

/// The password every stage account shares on the fake grid.
pub const PASSWORD: &str = "password";

/// The `[avatars.<key>]` the credentials file a process viewer on the fake
/// grid is handed names.
const AVATAR_KEY: &str = "stage";

/// The off-screen window every stage viewer renders into, on both backends.
const WINDOW: UVec2 = UVec2::new(1280, 720);

/// How long a viewer may take to log in and settle: a cold shader cache in a
/// debug build, beside other viewers, or a live region's content arriving.
const LOGIN: Duration = Duration::from_secs(240);

/// How long a viewer on a live grid may take to settle once it has arrived:
/// a live asset service answers some fetches 503 for minutes, and each such
/// texture walks its whole retry chain — six attempts, each retried inside the
/// store — before the scene is quiet (seen on aditi, 2026-09-30).
const LIVE_SETTLE: Duration = Duration::from_secs(600);

/// How long a viewer process may take to open its automation socket.
const CONNECT: Duration = Duration::from_secs(120);

/// How long an in-process viewer may take to log out and exit once asked.
const LOGOUT: Duration = Duration::from_secs(60);

/// How often a starting viewer process is looked at.
const POLL: Duration = Duration::from_millis(100);

/// How long a test body may run before the stage cancels it and takes the
/// stage down, failing it: as long as the default test profile gives a
/// whole test, and the only limit a body has in the `live` profile, which
/// kills no test.
const BODY: Duration = Duration::from_secs(30 * 60);

/// How long the end of a backend's run waits for blocking tasks still
/// running on its runtime.
const RUNTIME_SHUTDOWN: Duration = Duration::from_secs(10);

/// Numbers the process backend's socket directories within this process.
static NEXT_SOCKET_DIR: AtomicU64 = AtomicU64::new(0);

/// Reconfigures the grid a stage starts, beyond its regions and accounts.
type GridHook = Arc<dyn Fn(FakeGridBuilder) -> FakeGridBuilder + Send + Sync>;

/// What a stage is made of, and the entry point that runs a test body on it.
///
/// ```no_run
/// # fn main() -> Result<(), sl_e2e::StageError> {
/// sl_e2e::StageBuilder::new("two_viewers")
///     .viewer_binary("target/release/sl-client-bevy-viewer")
///     .viewer("Alpha")
///     .viewer("Beta")
///     .run(async |stage: &sl_e2e::Stage| {
///         let alpha = stage.viewer("Alpha")?;
///         alpha.open_floater("inventory").await?;
///         Ok(())
///     })
/// # }
/// ```
#[derive(Clone)]
pub struct StageBuilder {
    /// The test's name: the artifact directory's.
    name: String,
    /// The viewer binary, for the process backend.
    binary: Option<PathBuf>,
    /// The viewers' labels, in order.
    labels: Vec<String>,
    /// The regions, when not the stock scene's one.
    regions: Vec<RegionConfig>,
    /// Where each viewer starts in the first region.
    start: RegionCoordinates,
    /// Further grid configuration.
    grid: Option<GridHook>,
    /// The backends, when not `SL_E2E_BACKEND`'s.
    backends: Option<Vec<Backend>>,
    /// The artifact root, when not the target directory's `e2e/`.
    artifacts: Option<PathBuf>,
    /// What the test needs of the grid.
    needs: Vec<Need>,
    /// The grid, when not `SL_E2E_GRID`'s.
    on: Option<Grid>,
    /// The labels whose accounts hold estate powers on the fake grid.
    estate_managers: Vec<String>,
    /// The labels whose accounts must pass a second factor on the fake grid,
    /// each with the one-time token that satisfies it.
    mfa_tokens: Vec<(String, String)>,
    /// The labels whose accounts may not see every maturity rating on the
    /// fake grid, each with the highest it may.
    maturity_ceilings: Vec<(String, Maturity)>,
    /// The labels whose viewers start on their login screen.
    login_screens: Vec<String>,
    /// The labels whose credentials login the grid holds for the body to
    /// answer.
    held_logins: Vec<String>,
    /// How every viewer is set up beyond its login.
    setup: ViewerSetup,
}

/// How a stage viewer is set up beyond its login, on either backend — the
/// command-line switches a test may turn, and nothing it may not.
#[derive(Debug, Clone, Default)]
struct ViewerSetup {
    /// Which media engines may start.
    media: StageMedia,
    /// The skin to wear for the run, overriding the stored choice as
    /// `--skin` does.
    skin: Option<String>,
    /// Whether each viewer runs on a copy of the asset tree of its own and
    /// watches its skin sheets for edits, as `--watch-skins` does.
    watch_skins: bool,
    /// Whether each viewer process opens a window a person can follow the
    /// run in, as `--watch` does (`SL_E2E_WATCH`).
    watch: bool,
    /// How long each viewer's session waits for a prim's contents listing
    /// before giving it up, as `--task-inventory-reply-grace` says; `None`
    /// for the session's default minute. Set only on the fake grid.
    task_inventory_reply_grace: Option<Duration>,
    /// How long each viewer's session waits for the grid's `LogoutReply`, as
    /// `--logout-timeout` says; `None` for the session's default. Set to
    /// [`FAKE_LOGOUT_TIMEOUT`] on the fake grid, never on a live one.
    logout_timeout: Option<Duration>,
    /// How long each viewer's search waits for the grid's first reply before
    /// saying the grid did not answer, as `--search-answer-timeout` says;
    /// `None` for the viewer's default. Set to [`FAKE_SEARCH_ANSWER_TIMEOUT`]
    /// on the fake grid, never on a live one.
    search_answer_timeout: Option<Duration>,
    /// The Second Life URL each viewer is started to open, as the desktop
    /// starts one for a clicked link ([`StageBuilder::slurl`]).
    slurl: Option<String>,
    /// Whether each viewer process runs under the Vulkan validation layer,
    /// its findings failing the run ([`StageBuilder::vulkan_validation`]).
    vulkan_validation: bool,
}

/// How long a viewer's session waits for its `LogoutReply` on the fake grid.
///
/// The fake grid answers over loopback at once, but its OpenSim flavour
/// withholds the reply as OpenSim does, so with the session's default five
/// seconds every viewer teardown and relog there waited them out: about seven
/// minutes of the serial e2e tier per hook run. Two seconds still leaves a
/// loaded machine room to deliver the fake Second Life flavour's reply.
const FAKE_LOGOUT_TIMEOUT: Duration = Duration::from_secs(2);

/// How long a viewer's search waits for the grid's first reply on the fake
/// grid before saying the grid did not answer.
///
/// The fake grid answers a search over loopback at once, or — imitating
/// OpenSim, which answers no places, land, events or classifieds search — not
/// at all, so the viewer's default twenty seconds only made a test of the
/// unanswered line wait them out. Three seconds still leaves a loaded machine
/// room to deliver an answer that does come.
const FAKE_SEARCH_ANSWER_TIMEOUT: Duration = Duration::from_secs(3);

/// Which media engines a stage viewer may start — each off unless a test asks.
#[derive(Debug, Clone, Copy, Default)]
struct StageMedia {
    /// The web (CEF) engine: Chromium is a second process tree per viewer.
    web: bool,
    /// The video (GStreamer) engine, so a stage plays no stream it did not
    /// mean to.
    video: bool,
}

impl core::fmt::Debug for StageBuilder {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("StageBuilder")
            .field("name", &self.name)
            .field("binary", &self.binary)
            .field("labels", &self.labels)
            .field("regions", &self.regions.len())
            .field("backends", &self.backends)
            .field("artifacts", &self.artifacts)
            .field("needs", &self.needs)
            .field("on", &self.on)
            .field("estate_managers", &self.estate_managers)
            .field("maturity_ceilings", &self.maturity_ceilings)
            .field("login_screens", &self.login_screens)
            .field("held_logins", &self.held_logins)
            .field("setup", &self.setup)
            .finish_non_exhaustive()
    }
}

impl StageBuilder {
    /// A stage for the test called `name`, with no viewers yet, on the stock
    /// scene's region.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            binary: None,
            labels: Vec::new(),
            regions: Vec::new(),
            start: RegionCoordinates::new(
                128.0,
                128.0,
                f32::from(sl_fake_grid::scenario::STOCK_TERRAIN_HEIGHT_M)
                    + sl_fake_grid::AVATAR_CENTRE_ABOVE_GROUND_M,
            ),
            grid: None,
            backends: None,
            artifacts: None,
            needs: Vec::new(),
            on: None,
            estate_managers: Vec::new(),
            mfa_tokens: Vec::new(),
            maturity_ceilings: Vec::new(),
            login_screens: Vec::new(),
            held_logins: Vec::new(),
            setup: ViewerSetup::default(),
        }
    }

    /// The viewer binary the process backend launches — in a test of the
    /// viewer crate, `env!("CARGO_BIN_EXE_sl-client-bevy-viewer")`.
    #[must_use]
    pub fn viewer_binary(mut self, binary: impl Into<PathBuf>) -> Self {
        self.binary = Some(binary.into());
        self
    }

    /// One more viewer, logged in as the account `Stage <label>` and
    /// addressed by `label`: ASCII letters and digits.
    #[must_use]
    pub fn viewer(mut self, label: impl Into<String>) -> Self {
        self.labels.push(label.into());
        self
    }

    /// One more region; the first one named replaces the stock scene's. The
    /// viewers start in the first region. Only a fake grid can be told its
    /// regions, so the stage skips a live one.
    #[must_use]
    pub fn region(mut self, region: RegionConfig) -> Self {
        self.regions.push(region);
        self.dictates("it names its regions")
    }

    /// Where in the first region the viewers start. The stage skips a live
    /// grid.
    #[must_use]
    pub fn start_position(mut self, position: RegionCoordinates) -> Self {
        self.start = position;
        self.dictates("it sets where its viewers start")
    }

    /// Configure the grid further — a scenario, a timeline, a deterministic
    /// seed, login gates. Called on each backend's fresh grid; the stage skips
    /// a live one.
    #[must_use]
    pub fn configure_grid(
        mut self,
        hook: impl Fn(FakeGridBuilder) -> FakeGridBuilder + Send + Sync + 'static,
    ) -> Self {
        self.grid = Some(Arc::new(hook));
        self.dictates("it configures the grid")
    }

    /// Viewer `label`'s account holds estate powers over the grid's regions —
    /// what the Region / Estate window's write controls ask for. The stage
    /// skips a live grid.
    #[must_use]
    pub fn estate_manager(mut self, label: impl Into<String>) -> Self {
        self.estate_managers.push(label.into());
        self.dictates("it makes an account an estate manager")
    }

    /// Viewer `label`'s account may see no region rated above `ceiling`, as
    /// one whose owner's age is not verified. The stage skips a live grid.
    #[must_use]
    pub fn maturity_ceiling(mut self, label: impl Into<String>, ceiling: Maturity) -> Self {
        self.maturity_ceilings.push((label.into(), ceiling));
        self.dictates("it limits the maturity ratings of an account")
    }

    /// Viewer `label`'s account must pass a second factor on the fake grid:
    /// its first login is answered with an MFA challenge, and `token` is the
    /// one-time token that satisfies it — what a resident would read off an
    /// authenticator. The viewer answers it the way it answers a live grid's
    /// (the process backend's credentials name a command printing `token`).
    /// The stage skips a live grid.
    #[must_use]
    pub fn mfa(mut self, label: impl Into<String>, token: impl Into<String>) -> Self {
        self.mfa_tokens.push((label.into(), token.into()));
        self.dictates("it makes an account pass a second factor")
    }

    /// Viewer `label` starts on its login screen, as a viewer started without
    /// credentials does, rather than logging in: the stage connects the
    /// driver and waits for nothing more. The body logs it in through the
    /// panel, with what [`Stage::login_details`] answers, and waits for it
    /// with [`Stage::arrive`]; a relog starts it on the screen again.
    #[must_use]
    pub fn login_screen(mut self, label: impl Into<String>) -> Self {
        self.login_screens.push(label.into());
        self
    }

    /// Viewer `label` logs in with its credentials as usual, but the grid
    /// holds that login for something the body answers in the viewer — its
    /// terms, a critical message — so the stage connects the driver and waits
    /// for nothing more. The body answers the hold and waits for the viewer
    /// with [`Stage::arrive`].
    #[must_use]
    pub fn held_login(mut self, label: impl Into<String>) -> Self {
        self.held_logins.push(label.into());
        self
    }

    /// Start every viewer to open the Second Life URL `url`, as the desktop
    /// does for a clicked link. One that logs in with credentials starts there
    /// rather than at the stage's start position. The stage skips a live grid,
    /// whose regions it does not know.
    #[must_use]
    pub fn slurl(mut self, url: impl Into<String>) -> Self {
        self.setup.slurl = Some(url.into());
        self.dictates("it names a place to start at")
    }

    /// Let every viewer start the web (CEF) engine, which a stage viewer
    /// otherwise runs without: the search window's web tab, the web browser
    /// window and media on a prim load nothing until a test asks for it.
    #[must_use]
    pub const fn web_media(mut self) -> Self {
        self.setup.media.web = true;
        self
    }

    /// Let every viewer start the video (GStreamer) engine, which a stage
    /// viewer otherwise runs without: media on a prim with a direct video URL
    /// and the parcel's media play nothing until a test asks for it.
    #[must_use]
    pub const fn video_media(mut self) -> Self {
        self.setup.media.video = true;
        self
    }

    /// Start every viewer wearing the skin `skin` (`graphite`, `azure`,
    /// `vintage`) for the run, as `--skin` does — over whatever the viewer has
    /// stored, and without storing it.
    #[must_use]
    pub fn skin(mut self, skin: impl Into<String>) -> Self {
        self.setup.skin = Some(skin.into());
        self
    }

    /// Run every viewer on a copy of the viewer's asset tree of its own
    /// ([`Stage::assets`]) and watch its skin sheets, as `--watch-skins`
    /// does: a sheet the body edits in the copy re-dresses that viewer
    /// without a restart, and the workspace's own tree is never touched.
    #[must_use]
    pub const fn watch_skins(mut self) -> Self {
        self.setup.watch_skins = true;
        self
    }

    /// On the fake grid, have each viewer's session give a prim's contents
    /// listing up after `grace` instead of its default minute. The fake grid
    /// answers at once, so a body that withholds a listing on purpose and
    /// waits for the viewer to give up need not wait the minute out. A live
    /// grid keeps the default: a listing that is merely slow there must not be
    /// given up.
    #[must_use]
    pub const fn fake_task_inventory_reply_grace(mut self, grace: Duration) -> Self {
        self.setup.task_inventory_reply_grace = Some(grace);
        self
    }

    /// Record that the stage dictates the grid, `how` — once.
    fn dictates(self, how: &'static str) -> Self {
        if self
            .needs
            .iter()
            .any(|need| matches!(need, Need::DictatedGrid(_)))
        {
            self
        } else {
            self.needs(Need::DictatedGrid(how))
        }
    }

    /// The test needs `need`; on a grid that cannot provide it, the stage
    /// skips, saying why.
    #[must_use]
    pub fn needs(mut self, need: Need) -> Self {
        if !self.needs.contains(&need) {
            self.needs.push(need);
        }
        self
    }

    /// Run on `grid`, whatever `SL_E2E_GRID` says.
    #[must_use]
    pub const fn on_grid(mut self, grid: Grid) -> Self {
        self.on = Some(grid);
        self
    }

    /// The grid the stage runs on: the one given, else `SL_E2E_GRID`'s.
    fn chosen_grid(&self) -> Result<Grid, StageError> {
        self.on.map_or_else(Grid::from_env, Ok)
    }

    /// Why the stage would skip on its grid, or `None` when it would run: a
    /// need the grid cannot provide, or — on a live grid — fewer accounts
    /// than viewers. A need is judged before the credentials file is read,
    /// so a test the grid cannot serve skips without one.
    ///
    /// # Errors
    ///
    /// [`StageError::GridVariable`] for a bad `SL_E2E_GRID`, and on a live
    /// grid whose needs it meets, as reading its accounts
    /// ([`StageError::Credentials`]).
    pub fn skip_reason(&self) -> Result<Option<String>, StageError> {
        let grid = self.chosen_grid()?;
        Ok(self.plan(grid)?.err())
    }

    /// The accounts of `grid` (none on the fake grid), or why the stage
    /// skips there.
    fn plan(&self, grid: Grid) -> Result<Result<Option<LiveAccounts>, String>, StageError> {
        let viewers = self.labels.len();
        if let Some(reason) = unmet(&self.needs, viewers, grid, None) {
            return Ok(Err(reason));
        }
        if !grid.is_live() {
            return Ok(Ok(None));
        }
        let live = LiveAccounts::from_env(grid)?;
        if let Some(problem) = live.too_few_assigned(viewers) {
            return Err(StageError::Credentials(problem));
        }
        Ok(
            match unmet(&self.needs, viewers, grid, Some(live.accounts.len())) {
                Some(reason) => Err(reason),
                None => Ok(Some(live)),
            },
        )
    }

    /// Run on these backends, whatever `SL_E2E_BACKEND` says.
    #[must_use]
    pub fn backends(mut self, backends: impl Into<Vec<Backend>>) -> Self {
        self.backends = Some(backends.into());
        self
    }

    /// Run every viewer under the Khronos Vulkan validation layer
    /// (`WGPU_VALIDATION=1`) and fail the run on any finding of it.
    ///
    /// Test runs leave the layer off (`.cargo/config.toml`'s
    /// `WGPU_VALIDATION=0`): it made each stage frame six times slower, while
    /// wgpu's own validation, which panics on a misuse, stays on regardless.
    /// So a test meant to show the shaders and pipelines to the layer asks for
    /// it here. The process backend only: a viewer of its own reads the
    /// variable at start, where an in-process one would share the test
    /// process's environment. `WGPU_DEBUG=1` comes with it, so that a viewer
    /// built without debug assertions still routes the layer's reports into
    /// its log. A finding is a `VALIDATION [...]` line of
    /// `wgpu_hal::vulkan::instance` in a viewer's log, or a `Validation Error`
    /// the layer printed itself; the layer's `PERFORMANCE` advice is logged by
    /// the stage, and fails nothing.
    #[must_use]
    pub fn vulkan_validation(mut self) -> Self {
        self.setup.vulkan_validation = true;
        self.backends = Some(vec![Backend::Process]);
        self
    }

    /// Keep artifacts under `root/<test>/<backend>/` instead of the target
    /// directory's `e2e/`.
    #[must_use]
    pub fn artifacts(mut self, root: impl Into<PathBuf>) -> Self {
        self.artifacts = Some(root.into());
        self
    }

    /// Run `body` on a fresh stage once per backend, one after the other, and
    /// take each stage down afterwards — also when the body fails or panics.
    /// In a `#[stage_test]` test, which pins one backend
    /// ([`pinned`](crate::backend::pinned)), that is the pinned backend
    /// alone, and nothing — a skip — where the backends otherwise selected
    /// leave it out.
    ///
    /// The grid is `SL_E2E_GRID`'s (unset: a fresh fake grid per backend).
    /// A grid that cannot meet the test's needs ([`skip_reason`](Self::skip_reason))
    /// and a machine with no GPU adapter skip: the stage logs a warning, which
    /// the stage's subscriber also prints on standard error, and returns
    /// `Ok`.
    ///
    /// # Errors
    ///
    /// The first stage that failed to start, the first body that failed
    /// ([`StageError::Body`]), or a teardown that found a viewer that would
    /// not log out or a session left on the grid.
    ///
    /// # Panics
    ///
    /// Resumes the body's panic once the stage is down; if the teardown
    /// failed too, panics with both.
    pub fn run<F>(&self, body: F) -> Result<(), StageError>
    where
        F: AsyncFn(&Stage) -> Result<(), BodyError>,
    {
        self.check_labels()?;
        let selected = match &self.backends {
            Some(backends) => backends.clone(),
            None => Backend::from_env()?,
        };
        let backends = match crate::backend::under_pin(selected, Backend::pin()) {
            Ok(backends) => backends,
            Err(reason) => {
                crate::logs::install();
                tracing::warn!("skipping {}: {reason}", self.name);
                return Ok(());
            }
        };
        let watch = crate::watch::from_env(&backends)?;
        crate::logs::install();
        let grid = self.chosen_grid()?;
        let live = match self.plan(grid)? {
            Ok(live) => live,
            Err(reason) => {
                tracing::warn!("skipping {} on the {grid} grid: {reason}", self.name);
                return Ok(());
            }
        };
        if !crate::gpu::adapter_available() {
            tracing::warn!("skipping {}: this machine has no GPU adapter", self.name);
            return Ok(());
        }
        let root = self.artifact_root()?.join(&self.name).join(grid.name());
        for backend in backends {
            self.run_on(
                grid,
                live.as_ref(),
                backend,
                watch,
                &root.join(backend.name()),
                &body,
            )?;
        }
        Ok(())
    }

    /// One backend's run: start, body, teardown.
    #[expect(
        clippy::panic,
        reason = "a test body that panicked is resumed as a panic; when the teardown failed too, \
                  the panic has to carry both"
    )]
    fn run_on<F>(
        &self,
        grid: Grid,
        live: Option<&LiveAccounts>,
        backend: Backend,
        watch: bool,
        dir: &Path,
        body: &F,
    ) -> Result<(), StageError>
    where
        F: AsyncFn(&Stage) -> Result<(), BodyError>,
    {
        fresh_dir(dir)?;
        if self.setup.vulkan_validation && !validation_layer_installed() {
            return Err(StageError::NoValidationLayer {
                searched: validation_layer_dirs(),
            });
        }
        let in_process_logs: Vec<(String, PathBuf)> = match backend {
            Backend::InProcess => self
                .labels
                .iter()
                .map(|label| (self.log_label(backend, label), viewer_dir(dir, label).log()))
                .collect(),
            Backend::Process => Vec::new(),
        };
        for label in &self.labels {
            viewer_dir(dir, label)
                .create()
                .map_err(|source| StageError::Artifacts {
                    path: dir.join(label),
                    source,
                })?;
        }
        let _route =
            RouteGuard::register(&dir.join("grid.log"), &in_process_logs).map_err(|source| {
                StageError::Artifacts {
                    path: dir.join("grid.log"),
                    source,
                }
            })?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(StageError::Runtime)?;
        tracing::info!(
            "stage {} on the {grid} grid, {backend} backend, in {}",
            self.name,
            dir.display()
        );
        let started = Instant::now();
        let stage = runtime.block_on(Stage::start(self, grid, live, backend, watch, dir))?;
        let start_took = started.elapsed();
        let body_started = Instant::now();
        let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| {
            runtime.block_on(async {
                tokio::time::timeout(BODY, body(&stage))
                    .await
                    .unwrap_or_else(|_elapsed| {
                        Err(format!(
                            "it had not finished {} min after it started, and was cancelled",
                            BODY.as_secs() / 60
                        )
                        .into())
                    })
            })
        }));
        let body_took = body_started.elapsed();
        let teardown_started = Instant::now();
        let teardown = runtime.block_on(stage.shutdown());
        // The split of a run's wall clock, so that a slow stage says whether
        // its body or the cold start around it costs the time.
        tracing::info!(
            "stage {} on the {grid} grid, {backend} backend: start {:.1} s, body {:.1} s, \
             teardown {:.1} s",
            self.name,
            start_took.as_secs_f64(),
            body_took.as_secs_f64(),
            teardown_started.elapsed().as_secs_f64(),
        );
        // A blocking task the body left running — a wait on a viewer's
        // thread, say — would hold a plain drop of the runtime for good.
        runtime.shutdown_timeout(RUNTIME_SHUTDOWN);
        match outcome {
            Err(panic) => {
                if let Err(error) = teardown {
                    panic!(
                        "the test body panicked on the {backend} backend ({}), and the teardown \
                         failed too: {error}",
                        panic_message(panic.as_ref())
                    );
                }
                std::panic::resume_unwind(panic)
            }
            Ok(Err(source)) => {
                if let Err(error) = teardown {
                    tracing::error!("the teardown after the failed body failed too: {error}");
                }
                Err(StageError::Body { backend, source })
            }
            Ok(Ok(())) => {
                teardown?;
                if self.setup.vulkan_validation {
                    self.check_vulkan_validation(dir)?;
                }
                // Only now may the next run replace this one ([`fresh_dir`]).
                let passed = dir.join(PASSED);
                fs_err::write(&passed, b"").map_err(artifacts(&passed))?;
                Ok(())
            }
        }
    }

    /// Fail on what the Vulkan validation layer found in any viewer's logs
    /// under `dir`, and log its performance advice.
    fn check_vulkan_validation(&self, dir: &Path) -> Result<(), StageError> {
        let mut findings = Vec::new();
        for label in &self.labels {
            let viewer = dir.join(label);
            let entries = fs_err::read_dir(&viewer).map_err(artifacts(&viewer))?;
            for entry in entries {
                let path = entry.map_err(artifacts(&viewer))?.path();
                if path.extension().is_none_or(|extension| extension != "log") {
                    continue;
                }
                let log = fs_err::read_to_string(&path).map_err(artifacts(&path))?;
                for (kind, message) in vulkan_layer_messages(&strip_ansi(&log)) {
                    match kind {
                        LayerMessage::Validation => findings.push(format!("{label}: {message}")),
                        LayerMessage::Performance => tracing::warn!(
                            "stage {}: the Vulkan validation layer advises, for viewer {label}: \
                             {message}",
                            self.name
                        ),
                    }
                }
            }
        }
        if findings.is_empty() {
            Ok(())
        } else {
            Err(StageError::VulkanValidation { findings })
        }
    }

    /// Refuse a label an account cannot have, or one used twice.
    fn check_labels(&self) -> Result<(), StageError> {
        for (index, label) in self.labels.iter().enumerate() {
            let usable = label
                .chars()
                .next()
                .is_some_and(|first| first.is_ascii_alphabetic())
                && label.chars().all(|c| c.is_ascii_alphanumeric())
                && !self.labels.iter().take(index).any(|other| other == label);
            if !usable {
                return Err(StageError::Label(label.clone()));
            }
        }
        Ok(())
    }

    /// The artifact root: the one given, `SL_E2E_ARTIFACTS`, or the target
    /// directory's `e2e/` — found from this test binary's own path,
    /// `<target>/<profile>/deps/<binary>`.
    fn artifact_root(&self) -> Result<PathBuf, StageError> {
        if let Some(root) = &self.artifacts {
            return Ok(root.clone());
        }
        if let Some(root) = std::env::var_os("SL_E2E_ARTIFACTS") {
            return Ok(PathBuf::from(root));
        }
        let exe = std::env::current_exe().map_err(|source| StageError::Artifacts {
            path: PathBuf::from("<current exe>"),
            source,
        })?;
        exe.ancestors()
            .nth(3)
            .map(|target| target.join("e2e"))
            .ok_or_else(|| StageError::Artifacts {
                path: exe.clone(),
                source: std::io::Error::other(
                    "the test binary is not under <target>/<profile>/deps",
                ),
            })
    }

    /// The name an in-process viewer's log span carries: unique to this test,
    /// backend and viewer, so two stages in one process never share a file.
    fn log_label(&self, backend: Backend, label: &str) -> String {
        format!("{}/{backend}/{label}", self.name)
    }

    /// The regions the grid serves: the ones named, else the stock scene's.
    fn regions(&self) -> Vec<RegionConfig> {
        if self.regions.is_empty() {
            scenarios::scenario(scenarios::DEFAULT).map_or_else(
                || vec![RegionConfig::default()],
                |scene| vec![scene.dress(RegionConfig::default())],
            )
        } else {
            self.regions.clone()
        }
    }
}

/// The file a run leaves in its directory once its body and teardown both
/// passed: the next run of the same stage may then replace the directory.
const PASSED: &str = "passed";

/// How many runs that did not pass are kept per stage, grid and backend.
const KEPT_FAILURES: usize = 5;

/// The infix of a kept run's directory name, between the backend and the
/// time the run last wrote its log.
const FAILED_INFIX: &str = ".failed-";

/// `dir`, empty, for a new run.
///
/// The run that was there before is removed only if it passed. One that
/// failed, panicked, timed out or was killed is the only evidence of what
/// went wrong, and the next run (often the one run to look into it) would
/// otherwise delete it: its directory is renamed to
/// `<backend>.failed-<when>` beside `dir` instead ([`keep_failed_run`]).
fn fresh_dir(dir: &Path) -> Result<(), StageError> {
    if fs_err::metadata(dir).is_ok() {
        if dir.join(PASSED).is_file() {
            fs_err::remove_dir_all(dir).map_err(artifacts(dir))?;
        } else {
            keep_failed_run(dir)?;
        }
    }
    fs_err::create_dir_all(dir).map_err(artifacts(dir))
}

/// Set aside the run in `dir`, which did not pass, as
/// `<backend>.failed-<when>` beside it, and keep only the newest
/// [`KEPT_FAILURES`] such runs of this stage, grid and backend.
///
/// `<when>` is the UTC time the run last wrote its `grid.log` (the
/// directory's own time when it has none), so the names sort by age. The
/// viewers' own caches (`<label>/state/cache`) and asset copies are dropped
/// from it: they are most of a run's size and none of its evidence, which is
/// the logs, the driver's failure artifacts and the viewers' settings.
fn keep_failed_run(dir: &Path) -> Result<(), StageError> {
    let (Some(parent), Some(name)) = (dir.parent(), dir.file_name()) else {
        return Err(artifacts(dir)(std::io::Error::other(
            "a run directory has a parent and a name",
        )));
    };
    let name = name.to_string_lossy();
    let written = fs_err::metadata(dir.join("grid.log"))
        .or_else(|_missing| fs_err::metadata(dir))
        .and_then(|meta| meta.modified())
        .map_err(artifacts(dir))?;
    let base = format!("{name}{FAILED_INFIX}{}", utc_stamp(written));
    let kept = parent.join(kept_name(parent, &base)?);
    fs_err::rename(dir, &kept).map_err(artifacts(dir))?;
    drop_bulk(&kept)?;
    tracing::info!(
        "the last run in {} did not pass; it is kept as {}",
        dir.display(),
        kept.display()
    );
    prune_failed_runs(parent, &name)
}

/// A name for a kept run whose stamped name is `base`, unused in `parent`
/// and sorting after every kept run of the same stamp: `base` itself, or
/// `base-NNN` one past the highest such suffix there.
///
/// Not the first free suffix: pruning frees the oldest names, and a run
/// given one of those would sort as the oldest and be pruned at once.
fn kept_name(parent: &Path, base: &str) -> Result<String, StageError> {
    let mut highest: Option<u32> = None;
    for entry in fs_err::read_dir(parent).map_err(artifacts(parent))? {
        let file = entry.map_err(artifacts(parent))?.file_name();
        let file = file.to_string_lossy();
        let Some(rest) = file.strip_prefix(base) else {
            continue;
        };
        let suffix = if rest.is_empty() {
            Some(0)
        } else {
            rest.strip_prefix('-')
                .and_then(|digits| digits.parse().ok())
        };
        if let Some(suffix) = suffix {
            highest = Some(highest.map_or(suffix, |seen: u32| seen.max(suffix)));
        }
    }
    Ok(match highest {
        None => base.to_owned(),
        Some(seen) => format!("{base}-{:03}", seen.saturating_add(1)),
    })
}

/// Remove the viewers' caches and asset copies from the kept run `kept`.
fn drop_bulk(kept: &Path) -> Result<(), StageError> {
    for entry in fs_err::read_dir(kept).map_err(artifacts(kept))? {
        let viewer = entry.map_err(artifacts(kept))?.path();
        if !viewer.is_dir() {
            continue;
        }
        for bulk in [viewer.join("state").join("cache"), asset_base(&viewer)] {
            if fs_err::symlink_metadata(&bulk).is_ok() {
                fs_err::remove_dir_all(&bulk).map_err(artifacts(&bulk))?;
            }
        }
    }
    Ok(())
}

/// Remove all but the newest [`KEPT_FAILURES`] kept runs of `name` in
/// `parent`.
fn prune_failed_runs(parent: &Path, name: &str) -> Result<(), StageError> {
    let prefix = format!("{name}{FAILED_INFIX}");
    let mut kept: Vec<PathBuf> = Vec::new();
    for entry in fs_err::read_dir(parent).map_err(artifacts(parent))? {
        let path = entry.map_err(artifacts(parent))?.path();
        let is_kept_run = path
            .file_name()
            .is_some_and(|file| file.to_string_lossy().starts_with(&prefix));
        if is_kept_run && path.is_dir() {
            kept.push(path);
        }
    }
    // The stamps sort by age, and runs of one stamp by their suffix
    // ([`kept_name`]).
    kept.sort();
    let surplus = kept.len().saturating_sub(KEPT_FAILURES);
    for old in kept.iter().take(surplus) {
        fs_err::remove_dir_all(old).map_err(artifacts(old))?;
    }
    Ok(())
}

/// `when` as a UTC stamp that sorts by time, to the microsecond:
/// `20261215T164109.123456Z`.
fn utc_stamp(when: std::time::SystemTime) -> String {
    let at = time::OffsetDateTime::from(when);
    format!(
        "{:04}{:02}{:02}T{:02}{:02}{:02}.{:06}Z",
        at.year(),
        u8::from(at.month()),
        at.day(),
        at.hour(),
        at.minute(),
        at.second(),
        at.microsecond()
    )
}

/// The directory a viewer's own copy of the asset tree sits in — what
/// `BEVY_ASSET_ROOT` names — within its directory.
fn asset_base(viewer: &Path) -> PathBuf {
    viewer.join("asset-base")
}

/// Copy the directory tree `from` to `to`, which must not exist yet.
fn copy_tree(from: &Path, to: &Path) -> Result<(), std::io::Error> {
    fs_err::create_dir(to)?;
    for entry in fs_err::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            let _bytes = fs_err::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// Give the viewer whose directory is `viewer` a copy of the asset tree the
/// viewer would otherwise read, under [`asset_base`].
fn copy_assets(viewer: &Path) -> Result<(), StageError> {
    let base = asset_base(viewer);
    let fail = |source| StageError::Artifacts {
        path: base.clone(),
        source,
    };
    fs_err::create_dir_all(&base).map_err(fail)?;
    copy_tree(
        &sl_client_bevy_viewer::asset_root::resolved_assets_dir(),
        &base.join("assets"),
    )
    .map_err(fail)
}

/// A viewer's directory within a stage's.
fn viewer_dir(stage: &Path, label: &str) -> ViewerDir {
    ViewerDir {
        root: stage.join(label),
    }
}

/// A panic's message, when it carried one.
fn panic_message(panic: &(dyn core::any::Any + Send)) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|message| (*message).to_owned())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "no message".to_owned())
}

/// Start a fresh fake grid for `builder`: its regions, an account per
/// viewer, and its further configuration. Answers the grid and the region
/// the viewers start in.
async fn start_fake_grid(builder: &StageBuilder) -> Result<(FakeGrid, String), StageError> {
    let regions = builder.regions();
    let home = regions
        .first()
        .map(|region| region.name.clone())
        .unwrap_or_default();
    let mut grid = FakeGridBuilder::new()
        // A long hold, so the CAPS long-poll does not compete with the
        // renders for the cores.
        .event_queue_hold(Duration::from_secs(2));
    for region in regions {
        grid = grid.region(region);
    }
    for label in &builder.labels {
        let mut account = AccountConfig::new(FIRST_NAME, label, PASSWORD);
        if let Some((_owner, token)) = builder.mfa_tokens.iter().find(|(owner, _)| owner == label) {
            account = account.second_factor(token.clone());
        }
        if let Some((_owner, ceiling)) = builder
            .maturity_ceilings
            .iter()
            .find(|(owner, _)| owner == label)
        {
            account = account.maturity_ceiling(*ceiling);
        }
        grid = grid.account(if builder.estate_managers.contains(label) {
            account.estate_manager()
        } else {
            account
        });
    }
    // A stage that needs what only OpenSim does is shown it by a grid that
    // imitates OpenSim; its own configuration may say more.
    if builder
        .needs
        .iter()
        .any(|need| matches!(need, Need::OpenSim(_)))
    {
        grid = grid.imitates(sl_fake_grid::ImitatedGrid::OpenSim);
    }
    if builder
        .needs
        .iter()
        .any(|need| matches!(need, Need::SecondLifeLike(_)))
    {
        grid = grid.imitates(sl_fake_grid::ImitatedGrid::SecondLife);
    }
    if let Some(hook) = &builder.grid {
        grid = hook(grid);
    }
    let grid = grid.start().await?;
    tracing::info!("stage grid at {}", grid.login_uri());
    Ok((grid, home))
}

/// Write the credentials file a process viewer on the fake grid logs in
/// with, into its directory, and answer its path.
fn write_stage_credentials(
    dir: &ViewerDir,
    label: &str,
    login_uri: &str,
    mfa_token: Option<&str>,
) -> Result<PathBuf, StageError> {
    let credentials = dir.root.join("credentials.toml");
    // A second factor is answered the way a live account's is: by a command
    // whose output is the token. The token is fixed, not a TOTP code, so no
    // window has to be waited out.
    let mfa = mfa_token.map_or_else(String::new, |token| {
        format!("mfa_command = \"echo {token}\"\nmfa_window_guard_secs = 0\n")
    });
    fs_err::write(
        &credentials,
        format!(
            "# Written by sl-e2e for one stage against a fake grid.\n\
             default_avatar = \"{AVATAR_KEY}\"\n\n[avatars.{AVATAR_KEY}]\nfirst = \
             \"{FIRST_NAME}\"\nlast = \"{label}\"\npassword = \"{PASSWORD}\"\nlogin_uri = \
             \"{login_uri}\"\n{mfa}"
        ),
    )
    .map_err(|source| StageError::Artifacts {
        path: credentials.clone(),
        source,
    })?;
    Ok(credentials)
}

/// Who a stage viewer logs in as.
#[derive(Debug, Clone)]
enum Login {
    /// The fake grid's account `Stage <label>`.
    Stage {
        /// Its agent.
        agent: AgentKey,
        /// The grid's login URI.
        login_uri: String,
        /// The token that passes its second factor, when it has one.
        mfa_token: Option<String>,
    },
    /// A live grid's account.
    Live(LiveAccount),
}

impl Login {
    /// The account's `First Last` name, for the viewer `label`.
    fn account_name(&self, label: &str) -> String {
        match self {
            Self::Stage { .. } => format!("{FIRST_NAME} {label}"),
            Self::Live(account) => account.name(),
        }
    }

    /// The account's agent, when it is known before the login.
    const fn agent(&self) -> Option<AgentKey> {
        match self {
            Self::Stage { agent, .. } => Some(*agent),
            Self::Live(_) => None,
        }
    }
}

/// How one stage viewer runs.
#[derive(Debug)]
enum ViewerRun {
    /// An App on the stage's in-process host; `None` before it is hosted and
    /// once it has exited.
    InProcess(Option<ViewerHandle>),
    /// A process; `None` before it is spawned and once it has been stopped.
    Process(Option<RunningViewer>),
}

impl ViewerRun {
    /// Nothing running yet, on `backend`.
    const fn idle(backend: Backend) -> Self {
        match backend {
            Backend::InProcess => Self::InProcess(None),
            Backend::Process => Self::Process(None),
        }
    }
}

/// One stage viewer.
///
/// What a relog replaces — the driver's handle and what runs — sits behind a
/// lock, since a relog happens while the body holds the stage shared.
#[derive(Debug)]
struct StageViewer {
    /// Its label.
    label: String,
    /// Its place among the stage's viewers: which live account it takes, and
    /// its socket's number.
    index: usize,
    /// Its account's `First Last` name.
    account: String,
    /// Its account's agent: on the fake grid from the start, on a live grid
    /// once it has logged in.
    agent: Option<AgentKey>,
    /// Its artifact directory.
    dir: PathBuf,
    /// The driver's handle on its current session, once connected.
    driver: Mutex<Option<Viewer>>,
    /// How its current session runs.
    run: Mutex<ViewerRun>,
    /// How many sessions it has started: the first is 0, each relog the
    /// next.
    sessions: AtomicU32,
    /// Whether the body made it quit by itself ([`Stage::expect_quit`]), so
    /// the teardown takes its own exit as its logout rather than asking for
    /// one.
    quits: AtomicBool,
    /// Where an in-process viewer keeps its secrets (a remembered password),
    /// the same store every session of it reads back, and never the
    /// developer's own keychain. A process viewer keeps them in its own
    /// memory, for one session (`--secret-store memory`).
    secrets: Arc<MemoryStore>,
}

impl StageViewer {
    /// The driver's handle on its current session.
    fn driver(&self) -> Result<Viewer, StageError> {
        lock(&self.driver)
            .clone()
            .ok_or_else(|| StageError::UnknownViewer(self.label.clone()))
    }

    /// Make `driver` the handle on its current session.
    fn connected(&self, driver: Viewer) {
        *lock(&self.driver) = Some(driver);
    }

    /// Make `run` its current session.
    fn running(&self, run: ViewerRun) {
        *lock(&self.run) = run;
    }
}

/// `mutex`'s contents, also after a panic while it was held: what it guards
/// is replaced whole, never left half-written.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The directory under the artifact root that holds the system caches every
/// process viewer shares.
const SYSTEM_CACHE: &str = "system-cache";

/// Points the system caches of the viewer confined to `dir` at `shared`, the
/// run's one copy, and returns the Mesa shader cache directory to hand it in
/// `MESA_SHADER_CACHE_DIR`.
///
/// A confined viewer's `XDG_CACHE_HOME` is its own, and with it the GPU
/// driver's shader cache and fontconfig's font cache: every viewer process of
/// every stage compiled each pipeline from nothing, scanned the system's fonts
/// and then wrote both out, about a gigabyte per hook run. Neither is the
/// viewer's state: the driver's cache is keyed by the shader and driver
/// build, and fontconfig's by the font directories, and both are written to
/// be shared by processes running at once. The viewer's own caches (objects,
/// textures, land, inventory) stay in its directory, empty at every start, as
/// the tests that read them expect.
fn share_system_caches(dir: &ViewerDir, shared: &Path) -> Result<PathBuf, StageError> {
    let mesa = shared.join("mesa");
    let fonts = shared.join("fontconfig");
    for made in [&mesa, &fonts] {
        fs_err::create_dir_all(made).map_err(artifacts(made))?;
    }
    let cache = dir.state().join("cache");
    fs_err::create_dir_all(&cache).map_err(artifacts(&cache))?;
    let link = cache.join("fontconfig");
    match fs_err::symlink_metadata(&link) {
        Ok(meta) if meta.is_dir() => fs_err::remove_dir_all(&link).map_err(artifacts(&link))?,
        Ok(_) => fs_err::remove_file(&link).map_err(artifacts(&link))?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(artifacts(&link)(error)),
    }
    fs_err::os::unix::fs::symlink(&fonts, &link).map_err(artifacts(&link))?;
    Ok(mesa)
}

/// The error an I/O failure on the artifact `path` maps to.
fn artifacts(path: &Path) -> impl FnOnce(std::io::Error) -> StageError + use<> {
    let path = path.to_path_buf();
    move |source| StageError::Artifacts { path, source }
}

/// The file the Khronos validation layer is announced to the Vulkan loader
/// by.
const VALIDATION_LAYER_MANIFEST: &str = "VkLayer_khronos_validation.json";

/// Where the Vulkan loader looks for explicit layers: `VK_LAYER_PATH` and
/// `VK_ADD_LAYER_PATH`, then `explicit_layer.d` under each of
/// `XDG_DATA_DIRS` (or its default) and `/etc`.
fn validation_layer_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = ["VK_LAYER_PATH", "VK_ADD_LAYER_PATH"]
        .into_iter()
        .filter_map(std::env::var_os)
        .flat_map(|paths| std::env::split_paths(&paths).collect::<Vec<_>>())
        .collect();
    let data = std::env::var_os("XDG_DATA_DIRS")
        .filter(|paths| !paths.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    dirs.extend(std::env::split_paths(&data).map(|dir| dir.join("vulkan/explicit_layer.d")));
    dirs.push(PathBuf::from("/etc/vulkan/explicit_layer.d"));
    dirs
}

/// Whether the Khronos validation layer is installed where the loader finds
/// it: without it, `WGPU_VALIDATION=1` validates nothing and says so only at
/// debug level.
fn validation_layer_installed() -> bool {
    validation_layer_dirs()
        .iter()
        .any(|dir| dir.join(VALIDATION_LAYER_MANIFEST).is_file())
}

/// What kind of report of the validation layer a log line is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LayerMessage {
    /// A breach of the Vulkan specification.
    Validation,
    /// Advice on something legal that costs.
    Performance,
}

/// The validation layer's reports in a viewer's log (its escape codes
/// stripped), each with the indented lines that follow its header. wgpu-hal
/// logs one as `<type> [<message id> (<number>)]` under
/// `wgpu_hal::vulkan::instance`, with the message on the lines after it.
///
/// Without wgpu's debug-utils messenger the layer prints its reports to
/// stdout itself, as `Validation Error: [ <message id> ] …` up to a blank
/// line. Those are read too, so a viewer that came up without the messenger
/// cannot pass the check by having its findings in the other form.
fn vulkan_layer_messages(log: &str) -> Vec<(LayerMessage, String)> {
    const TARGET: &str = "wgpu_hal::vulkan::instance: ";
    let mut messages: Vec<(LayerMessage, String)> = Vec::new();
    let mut open = false;
    // Inside one of the layer's own stdout reports, which run to a blank line.
    let mut native = false;
    for line in log.lines() {
        if native {
            if line.trim().is_empty() {
                native = false;
            } else if let Some((_kind, message)) = messages.last_mut() {
                message.push(' ');
                message.push_str(line.trim());
            }
            continue;
        }
        if let Some(kind) = native_layer_report(line) {
            messages.push((kind, line.trim().to_owned()));
            open = false;
            native = true;
            continue;
        }
        if line.starts_with('\t') {
            if open && let Some((_kind, message)) = messages.last_mut() {
                message.push(' ');
                message.push_str(line.trim());
            }
            continue;
        }
        let Some((_before, report)) = line.split_once(TARGET) else {
            open = false;
            continue;
        };
        // The objects, queues and command buffers a report names are records
        // of their own, each a tab in.
        if report.starts_with('\t') {
            if open && let Some((_kind, message)) = messages.last_mut() {
                message.push(' ');
                message.push_str(report.trim());
            }
            continue;
        }
        open = false;
        let kind = if report.starts_with("VALIDATION [") {
            LayerMessage::Validation
        } else if report.starts_with("PERFORMANCE [") {
            LayerMessage::Performance
        } else {
            continue;
        };
        messages.push((kind, report.trim().to_owned()));
        open = true;
    }
    messages
}

/// What kind of report `line` opens when it is the header of one the
/// validation layer printed to stdout itself: `Validation Error: [ … ]` or a
/// `Validation Warning` breaches the specification, a `Validation Performance
/// Warning` advises.
fn native_layer_report(line: &str) -> Option<LayerMessage> {
    let (severity, _rest) = line.split_once(": [")?;
    match severity {
        "Validation Error" | "Validation Warning" => Some(LayerMessage::Validation),
        "Validation Performance Warning" => Some(LayerMessage::Performance),
        _ => None,
    }
}

/// `text` without its ANSI escape sequences (`ESC [ … letter`), as a log
/// written with colours reads.
fn strip_ansi(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            for inner in chars.by_ref() {
                if inner.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            plain.push(c);
        }
    }
    plain
}

/// A running stage: the grid and its viewers, each logged in.
#[derive(Debug)]
pub struct Stage {
    /// The test's name.
    name: String,
    /// The backend.
    backend: Backend,
    /// The grid the viewers are on.
    on: Grid,
    /// The stage's artifact directory.
    dir: PathBuf,
    /// The system caches every process viewer of every stage shares
    /// ([`share_system_caches`]).
    system_cache: PathBuf,
    /// The fake grid, when the stage started one.
    grid: Option<FakeGrid>,
    /// A live grid's accounts, in the order the viewers take them.
    live: Option<LiveAccounts>,
    /// The region the viewers start in.
    home: String,
    /// Where every viewer logs in to, a relog included.
    start: StartLocation,
    /// The viewer binary, for the process backend.
    binary: Option<PathBuf>,
    /// How every viewer is set up beyond its login.
    setup: ViewerSetup,
    /// The viewers, in the order they were named.
    viewers: Vec<StageViewer>,
    /// The in-process host, on that backend.
    host: Option<InProcessHost<ViewerApp>>,
    /// Where the process backend's automation sockets are, once one is.
    sockets: OnceLock<PathBuf>,
    /// The fake-grid accounts that pass a second factor, and their tokens
    /// ([`StageBuilder::mfa`]).
    mfa_tokens: Vec<(String, String)>,
    /// The labels whose viewers start on their login screen
    /// ([`StageBuilder::login_screen`]).
    login_screens: Vec<String>,
    /// The labels whose credentials login is held for the body to answer
    /// ([`StageBuilder::held_login`]).
    held_logins: Vec<String>,
}

/// What a resident types into the login screen to log a stage viewer in
/// ([`Stage::login_details`]).
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct LoginDetails {
    /// The avatar's `First Last` name.
    pub name: String,
    /// Its password.
    pub password: String,
    /// The grid's login URI.
    pub login_uri: String,
}

impl Stage {
    /// Start the grid (unless it is live) and every viewer, and wait until
    /// each has logged in and settled. What was started is taken down again
    /// when a step fails.
    async fn start(
        builder: &StageBuilder,
        on: Grid,
        live: Option<&LiveAccounts>,
        backend: Backend,
        watch: bool,
        dir: &Path,
    ) -> Result<Self, StageError> {
        let (grid, home) = match live {
            Some(_) => (None, String::new()),
            None => {
                let (grid, home) = start_fake_grid(builder).await?;
                (Some(grid), home)
            }
        };
        let start = match live {
            Some(live) => live.start.clone(),
            None => StartLocation::region(home.clone(), builder.start),
        };
        let mut stage = Self {
            name: builder.name.clone(),
            backend,
            on,
            dir: dir.to_path_buf(),
            system_cache: builder.artifact_root()?.join(SYSTEM_CACHE),
            grid,
            live: live.cloned(),
            home,
            start,
            binary: builder.binary.clone(),
            setup: ViewerSetup {
                watch,
                task_inventory_reply_grace: builder
                    .setup
                    .task_inventory_reply_grace
                    .filter(|_grace| on == Grid::Fake),
                logout_timeout: (on == Grid::Fake).then_some(FAKE_LOGOUT_TIMEOUT),
                search_answer_timeout: (on == Grid::Fake).then_some(FAKE_SEARCH_ANSWER_TIMEOUT),
                ..builder.setup.clone()
            },
            viewers: Vec::new(),
            host: None,
            sockets: OnceLock::new(),
            mfa_tokens: builder.mfa_tokens.clone(),
            login_screens: builder.login_screens.clone(),
            held_logins: builder.held_logins.clone(),
        };
        match stage.launch(builder).await {
            Ok(()) => Ok(stage),
            Err(error) => {
                if let Err(teardown) = stage.shutdown().await {
                    tracing::error!("taking down the stage that failed to start: {teardown}");
                }
                Err(error)
            }
        }
    }

    /// Launch every viewer on the stage's backend, connect the driver to
    /// each, and wait until all have logged in and settled — on the fake
    /// grid in its home region, on a live grid wherever the grid put them.
    async fn launch(&mut self, builder: &StageBuilder) -> Result<(), StageError> {
        if self.backend == Backend::InProcess {
            self.host = Some(InProcessHost::<ViewerApp>::new());
        }
        let sessions_started = Instant::now();
        for (index, label) in builder.labels.iter().enumerate() {
            let login = self.login_of(index, label)?;
            self.viewers.push(StageViewer {
                label: label.clone(),
                index,
                account: login.account_name(label),
                agent: login.agent(),
                dir: self.dir.join(label),
                driver: Mutex::new(None),
                run: Mutex::new(ViewerRun::idle(self.backend)),
                sessions: AtomicU32::new(0),
                quits: AtomicBool::new(false),
                secrets: Arc::default(),
            });
            if let Some(viewer) = self.viewers.last() {
                if self.setup.watch_skins {
                    copy_assets(&viewer.dir)?;
                }
                self.start_session(viewer).await?;
            }
        }
        tracing::info!(
            "stage {}: {} viewer session(s) started in {:.1} s",
            self.name,
            self.viewers.len(),
            sessions_started.elapsed().as_secs_f64()
        );
        let mut arrivals = tokio::task::JoinSet::new();
        for viewer in &self.viewers {
            if !self.waits_for_login(&viewer.label) {
                continue;
            }
            let _task = arrivals.spawn(arrive(viewer.driver()?, self.arrival(), self.settle()));
        }
        while let Some(joined) = arrivals.join_next().await {
            match joined {
                Ok(arrived) => arrived?,
                Err(join) => std::panic::resume_unwind(join.into_panic()),
            }
        }
        // A live grid's agents and region are known only now.
        for viewer in &mut self.viewers {
            let unwaited = self.login_screens.contains(&viewer.label)
                || self.held_logins.contains(&viewer.label);
            if unwaited || (viewer.agent.is_some() && !self.home.is_empty()) {
                continue;
            }
            let driver = viewer.driver()?;
            let readout = driver.agent().await.map_err(|source| StageError::Driver {
                viewer: viewer.label.clone(),
                source,
            })?;
            if viewer.agent.is_none() {
                viewer.agent = readout.agent_id.map(AgentKey::from);
            }
            if self.home.is_empty()
                && let Some(region) = readout.region.and_then(|region| region.name)
            {
                self.home = region;
            }
        }
        Ok(())
    }

    /// Whether viewer `label` starts on its login screen.
    fn on_login_screen(&self, label: &str) -> bool {
        self.login_screens.iter().any(|screen| screen == label)
    }

    /// Whether the stage waits for viewer `label` to log in before the body
    /// runs: not when it starts on its login screen, nor when its login is
    /// held for the body to answer.
    fn waits_for_login(&self, label: &str) -> bool {
        !self.on_login_screen(label) && !self.held_logins.iter().any(|held| held == label)
    }

    /// What a resident types into viewer `label`'s login screen to log it in
    /// as its account: on the fake grid the account `Stage <label>`, on a live
    /// grid the account it takes.
    ///
    /// # Errors
    ///
    /// [`StageError::UnknownViewer`], and on a live grid
    /// [`StageError::NoAccount`] when there are fewer accounts than viewers.
    pub fn login_details(&self, label: &str) -> Result<LoginDetails, StageError> {
        let viewer = self.stage_viewer(label)?;
        Ok(match self.login_of(viewer.index, label)? {
            Login::Stage { login_uri, .. } => LoginDetails {
                name: format!("{FIRST_NAME} {label}"),
                password: PASSWORD.to_owned(),
                login_uri,
            },
            Login::Live(account) => LoginDetails {
                name: account.name(),
                password: account.avatar.password().expose().to_owned(),
                login_uri: account.login_uri,
            },
        })
    }

    /// Wait until viewer `label`, logged in from its login screen, has
    /// arrived and settled, as the stage's start waits for every other
    /// viewer.
    ///
    /// # Errors
    ///
    /// [`StageError::UnknownViewer`], and [`StageError::Driver`] when it does
    /// not arrive.
    pub async fn arrive(&self, label: &str) -> Result<(), StageError> {
        arrive(self.viewer(label)?, self.arrival(), self.settle()).await
    }

    /// The region a viewer that logs in waits to arrive in: the fake grid's
    /// home region, and on a live grid whichever the grid puts it in.
    fn arrival(&self) -> Option<String> {
        (!self.on.is_live() && !self.home.is_empty()).then(|| self.home.clone())
    }

    /// How long a viewer that has arrived may take to settle.
    const fn settle(&self) -> Duration {
        if self.on.is_live() {
            LIVE_SETTLE
        } else {
            LOGIN
        }
    }

    /// Start a session of `viewer` on the stage's backend, logged in as its
    /// account, and connect the driver to it. Each step's result is kept on
    /// `viewer` as it is made, so a teardown after a failed step stops what
    /// was started.
    async fn start_session(&self, viewer: &StageViewer) -> Result<(), StageError> {
        let login = self.login_of(viewer.index, &viewer.label)?;
        let session = viewer.sessions.fetch_add(1, Ordering::Relaxed);
        match self.backend {
            Backend::InProcess => self.start_in_process(viewer, &login).await,
            Backend::Process => self.start_process(viewer, &login, session).await,
        }
    }

    /// Who viewer `index` (labelled `label`) logs in as: its account on a
    /// live grid, else the stage account `Stage <label>`.
    fn login_of(&self, index: usize, label: &str) -> Result<Login, StageError> {
        match &self.live {
            Some(live) => {
                let account = live
                    .accounts
                    .get(index)
                    .ok_or_else(|| StageError::NoAccount(label.to_owned()))?;
                Ok(Login::Live(account.clone()))
            }
            None => Ok(Login::Stage {
                agent: self.agent_of(label)?,
                login_uri: self.fake()?.login_uri().to_string(),
                mfa_token: self
                    .mfa_tokens
                    .iter()
                    .find(|(owner, _token)| owner == label)
                    .map(|(_owner, token)| token.clone()),
            }),
        }
    }

    /// Wait out, then take, `login`'s turn under the shared login cooldown,
    /// on a grid that has one.
    async fn take_login_turn(&self, login: &Login) -> Result<(), StageError> {
        let Login::Live(account) = login else {
            return Ok(());
        };
        if !self.on.needs_cooldown() {
            return Ok(());
        }
        // Under the test's rationd grant (the `live-aditi` profile), its
        // first login of each avatar it holds was spaced by rationd; a
        // second backend's login, or a relog, of the same test still waits.
        let grant = RationGrant::from_env(ADITI_ACCOUNT_POOL, |key| {
            self.live
                .iter()
                .flat_map(|live| &live.accounts)
                .find(|candidate| candidate.key == key)
                .map(LiveAccount::name)
        })?;
        let cooldown = LoginCooldown::shared()?.with_grant(grant);
        let name = account.name();
        let wait = cooldown.wait_time(&name);
        if !wait.is_zero() {
            tracing::info!(
                "waiting {} s out the {} login cooldown of avatar {}",
                wait.as_secs(),
                self.on,
                account.key
            );
            tokio::time::sleep(wait).await;
        }
        cooldown.stamp(&name)?;
        Ok(())
    }

    /// The name an in-process viewer's log span carries
    /// ([`StageBuilder::log_label`]).
    fn log_label(&self, label: &str) -> String {
        format!("{}/{}/{label}", self.name, self.backend)
    }

    /// The in-process backend: `viewer` an App on the stage's host, storing
    /// under its directory's `state/` — the same tree every session of it
    /// reads back.
    async fn start_in_process(
        &self,
        viewer: &StageViewer,
        login: &Login,
    ) -> Result<(), StageError> {
        let label = &viewer.label;
        let dir = &viewer.dir;
        self.take_login_turn(login).await?;
        let (first, last, password, login_uri) = match login {
            Login::Live(account) => (
                account.avatar.first().to_owned(),
                account.avatar.last().to_owned(),
                account.avatar.password().expose().to_owned(),
                account.login_uri.clone(),
            ),
            Login::Stage { login_uri, .. } => (
                FIRST_NAME.to_owned(),
                label.clone(),
                PASSWORD.to_owned(),
                login_uri.clone(),
            ),
        };
        let request = LoginRequest::new(first, last, password, self.start.clone(), "sl-e2e", "0.0");
        let params = LoginParams {
            login_uri: login_uri.parse().map_err(|error| StageError::Login {
                viewer: label.clone(),
                reason: format!("the login URI {login_uri}: {error}"),
            })?,
            request,
        };
        // A grid that asks for a second factor is answered inside the App: a
        // live account with its own command, a stage account with the token
        // the test set, as a resident would type it in.
        let second_factor = match login {
            Login::Live(account) => {
                let avatar = account.avatar.clone();
                Some(SecondFactor::new(move || {
                    avatar
                        .acquire_mfa()
                        .map(|token| token.map(|token| token.expose().to_owned()))
                        .map_err(|error| error.to_string())
                }))
            }
            Login::Stage {
                mfa_token: Some(token),
                ..
            } => {
                let token = token.clone();
                Some(SecondFactor::new(move || Ok(Some(token.clone()))))
            }
            Login::Stage {
                mfa_token: None, ..
            } => None,
        };
        let on_screen = self.on_login_screen(label);
        let viewer_login = if on_screen {
            ViewerLogin::Screen {
                channel: "sl-e2e".to_owned(),
                version: "0.0".to_owned(),
            }
        } else {
            ViewerLogin::Now {
                params: Box::new(params),
                second_factor,
            }
        };
        let log_label = self.log_label(label);
        let state = dir.join("state");
        let assets = self.setup.watch_skins.then(|| asset_base(dir));
        let setup = self.setup.clone();
        let secrets: Arc<dyn SecretStore> = Arc::<MemoryStore>::clone(&viewer.secrets);
        let host = self
            .host
            .as_ref()
            .ok_or(sl_viewer_automation::HostError::Stopped)?;
        let (handle, link) = host
            .host(label.clone(), move || {
                in_process_viewer(viewer_login, log_label, &state, assets, secrets, &setup)
            })
            .await?;
        viewer.running(ViewerRun::InProcess(Some(handle)));
        let driver = Viewer::over_link(link.requests, link.messages, driver_options(label, dir))
            .await
            .map_err(|source| StageError::Driver {
                viewer: label.clone(),
                source,
            })?;
        viewer.connected(driver.clone());
        if !self.waits_for_login(label) {
            return Ok(());
        }
        let logged_in = driver
            .expect_state(Probe::Agent)
            .at("/agent_id")
            .timeout(LOGIN)
            .to_be_present();
        tokio::select! {
            logged_in = logged_in => match logged_in {
                Ok(_held) => return Ok(()),
                // The app closed the link on its way out — a refusal stops it —
                // and the probe can see that before the host reports the exit.
                // The exit, awaited here, says why.
                Err(sl_viewer_driver::DriverError::Closed { .. }) => {
                    match tokio::time::timeout(LOGOUT, host.exited(handle)).await {
                        Ok(exited) => exited?,
                        Err(_elapsed) => {
                            return Err(StageError::Login {
                                viewer: label.clone(),
                                reason: format!(
                                    "it closed its link, and had not exited {} s later",
                                    LOGOUT.as_secs()
                                ),
                            });
                        }
                    }
                }
                Err(source) => {
                    return Err(StageError::Driver {
                        viewer: label.clone(),
                        source,
                    });
                }
            },
            exited = host.exited(handle) => exited?,
        }
        viewer.running(ViewerRun::InProcess(None));
        // Taken out of the resource, not the resource out of the world: the
        // app may still be stepped while it winds down, and its
        // `capture_login_outcome` system needs the resource to exist.
        let outcome = host
            .with_app(handle, |viewer| {
                viewer
                    .app_mut()
                    .world_mut()
                    .get_resource_mut::<LoginOutcome>()
                    .map(|mut outcome| core::mem::take(&mut *outcome))
            })
            .await?
            .unwrap_or_default();
        host.release(handle).await?;
        Err(StageError::Login {
            viewer: label.clone(),
            reason: outcome.rejected.map_or_else(
                || "it exited before it logged in".to_owned(),
                |rejected| format!("{} ({})", rejected.reason, rejected.message),
            ),
        })
    }

    /// The process backend: `viewer` the real binary, headless, behind an
    /// automation socket, confined to its directory — the same tree every
    /// session of it reads back. Session `session`'s output goes to
    /// `viewer.log` for the first and `viewer.<session>.log` after a relog.
    async fn start_process(
        &self,
        viewer: &StageViewer,
        login: &Login,
        session: u32,
    ) -> Result<(), StageError> {
        let label = &viewer.label;
        let binary = self.binary.clone().ok_or(StageError::NoBinary)?;
        let sockets = self.socket_dir()?;
        let dir = ViewerDir {
            root: viewer.dir.clone(),
        };
        // A live account's own file and key; a stage account's written
        // here. The viewer answers a second-factor challenge itself.
        let (credentials, avatar_key, login_uri) = match login {
            Login::Live(account) => (
                self.live
                    .as_ref()
                    .map(|live| live.file.clone())
                    .ok_or_else(|| StageError::NoAccount(label.clone()))?,
                account.key.clone(),
                account.login_uri.clone(),
            ),
            Login::Stage {
                login_uri,
                mfa_token,
                ..
            } => (
                write_stage_credentials(&dir, label, login_uri, mfa_token.as_deref())?,
                AVATAR_KEY.to_owned(),
                login_uri.clone(),
            ),
        };
        self.take_login_turn(login).await?;
        let socket = sockets.join(format!("{}.{session}.sock", viewer.index));
        let on_screen = self.on_login_screen(label);
        // A viewer on its login screen is started without credentials, as a
        // resident starts one.
        let credentials_args = if on_screen {
            Vec::new()
        } else {
            vec![
                "--credentials".to_owned(),
                credentials.display().to_string(),
                "--avatar".to_owned(),
                avatar_key,
                "--login-uri".to_owned(),
                login_uri,
            ]
        };
        // Where to start, or the URL that says it instead.
        let start_args = match &self.setup.slurl {
            Some(_url) => Vec::new(),
            None if on_screen => Vec::new(),
            None => vec!["--start".to_owned(), self.start.to_wire_string()],
        };
        let mesa = share_system_caches(&dir, &self.system_cache)?;
        let mut launch = Launch::in_dir(label.clone(), &binary, &dir)
            .env("MESA_SHADER_CACHE_DIR", mesa.display().to_string())
            .args(credentials_args)
            .args(start_args)
            .args([
                "--headless".to_owned(),
                // As the in-process viewers' `render_thread`.
                "--headless-render-thread".to_owned(),
                "--capture-size".to_owned(),
                format!("{}x{}", WINDOW.x, WINDOW.y),
                "--automation-socket".to_owned(),
                socket.display().to_string(),
                // Nothing a stage does reaches the developer's own keychain.
                "--secret-store".to_owned(),
                "memory".to_owned(),
            ]);
        if !self.setup.media.web {
            launch = launch.args(["--disable-web-media".to_owned()]);
        }
        if !self.setup.media.video {
            launch = launch.args(["--disable-video-media".to_owned()]);
        }
        if self.setup.watch {
            launch = launch.args(["--watch".to_owned()]);
        }
        if let Some(grace) = self.setup.task_inventory_reply_grace {
            launch = launch.args([
                "--task-inventory-reply-grace".to_owned(),
                grace.as_secs().max(1).to_string(),
            ]);
        }
        if let Some(timeout) = self.setup.logout_timeout {
            launch = launch.args([
                "--logout-timeout".to_owned(),
                timeout.as_secs().max(1).to_string(),
            ]);
        }
        if let Some(timeout) = self.setup.search_answer_timeout {
            launch = launch.args([
                "--search-answer-timeout".to_owned(),
                timeout.as_secs().max(1).to_string(),
            ]);
        }
        if let Some(skin) = &self.setup.skin {
            launch = launch.args(["--skin".to_owned(), skin.clone()]);
        }
        if self.setup.vulkan_validation {
            // `WGPU_DEBUG` too: only under it does wgpu install the debug-utils
            // messenger that routes the layer's reports into the log as
            // `wgpu_hal::vulkan::instance` records, and name the shader modules
            // and pipelines they mention. A build without debug assertions
            // leaves it off, and the layer then prints its own reports straight
            // to stdout, filtered to errors.
            launch = launch
                .env("WGPU_VALIDATION", "1".to_owned())
                .env("WGPU_DEBUG", "1".to_owned());
        }
        if self.setup.watch_skins {
            launch = launch
                .env(
                    "BEVY_ASSET_ROOT",
                    asset_base(&viewer.dir).display().to_string(),
                )
                .args(["--watch-skins".to_owned()]);
        }
        if let Some(url) = &self.setup.slurl {
            // Last, and as the desktop entry gives it.
            launch = launch.args(["--".to_owned(), url.clone()]);
        }
        if session > 0 {
            launch.log = dir.root.join(format!("viewer.{session}.log"));
        }
        let running = RunningViewer::spawn(&launch).map_err(|source| StageError::Launch {
            viewer: label.clone(),
            source,
        })?;
        viewer.running(ViewerRun::Process(Some(running)));
        let driver = if !self.waits_for_login(label) {
            connect(viewer, &socket, &launch.log).await?
        } else {
            logged_in(viewer, &socket, &launch.log).await?
        };
        viewer.connected(driver);
        Ok(())
    }

    /// The process backend's socket directory, made on first use. Short: a
    /// socket path must stay under about a hundred bytes, and the artifact
    /// directory is deep.
    fn socket_dir(&self) -> Result<PathBuf, StageError> {
        let sockets = self.sockets.get_or_init(|| {
            std::env::temp_dir().join(format!(
                "sl-e2e-{}-{}",
                std::process::id(),
                NEXT_SOCKET_DIR.fetch_add(1, Ordering::Relaxed)
            ))
        });
        fs_err::create_dir_all(sockets).map_err(|source| StageError::Artifacts {
            path: sockets.clone(),
            source,
        })?;
        Ok(sockets.clone())
    }

    /// Log viewer `label` out and back in, keeping its directories — its
    /// settings, its per-account files, its caches — as a person quitting
    /// and starting the viewer again would; answers the driver's handle on
    /// the new session, which [`viewer`](Self::viewer) answers from now on.
    ///
    /// The viewer is asked to log out as the teardown asks it (its
    /// termination flag in process, `SIGTERM` to a process) and must exit
    /// having done so; on the fake grid, its session must then be gone from
    /// the grid. The new session logs in where the stage's viewers start —
    /// on a live grid after its turn under the login cooldown — and is waited
    /// for as the stage's start waits: arrived, and quiet.
    ///
    /// # Errors
    ///
    /// [`StageError::UnknownViewer`]; [`StageError::NoLogout`] when it does
    /// not log out, [`StageError::Stranded`] when the grid keeps its session,
    /// and as the stage's start when the new session does not come up.
    pub async fn relog(&self, label: &str) -> Result<Viewer, StageError> {
        tracing::info!("stage {}: relogging viewer {label}", self.name);
        self.log_out_viewer(label).await?;
        self.log_in_again(label).await
    }

    /// The first half of [`relog`](Self::relog): log viewer `label` out and
    /// leave it out, for what has to happen while its account is away (a
    /// line said to a session it is no longer in). Its directories are kept;
    /// [`log_in_again`](Self::log_in_again) brings it back, and the teardown
    /// passes over a viewer left out.
    ///
    /// # Errors
    ///
    /// As [`relog`](Self::relog)'s logout.
    pub async fn log_out_viewer(&self, label: &str) -> Result<(), StageError> {
        let viewer = self.stage_viewer(label)?;
        self.log_out(viewer).await?;
        tracing::info!("stage {}: viewer {label} is logged out", self.name);
        Ok(())
    }

    /// The second half of [`relog`](Self::relog): log viewer `label`, which
    /// [`log_out_viewer`](Self::log_out_viewer) logged out, back in where the
    /// stage's viewers start, and wait for it as the stage's start waits. A
    /// viewer on its login screen ([`StageBuilder::login_screen`]) comes back
    /// to it, and is not waited for: the body logs it in there, and
    /// [`arrive`](Self::arrive) waits for that. Nor is a viewer whose login
    /// is held ([`StageBuilder::held_login`]): the body answers the hold.
    ///
    /// # Errors
    ///
    /// [`StageError::UnknownViewer`], and as the stage's start when the new
    /// session does not come up.
    pub async fn log_in_again(&self, label: &str) -> Result<Viewer, StageError> {
        let viewer = self.stage_viewer(label)?;
        self.start_session(viewer).await?;
        let driver = viewer.driver()?;
        if !self.waits_for_login(label) {
            tracing::info!(
                "stage {}: viewer {label} is back, its login for the body to finish",
                self.name
            );
            return Ok(driver);
        }
        arrive(driver.clone(), self.arrival(), self.settle()).await?;
        tracing::info!("stage {}: viewer {label} is back", self.name);
        Ok(driver)
    }

    /// Ask `viewer` to log out, wait until it has exited, and — on the fake
    /// grid — until the grid no longer holds its session.
    async fn log_out(&self, viewer: &StageViewer) -> Result<(), StageError> {
        let label = &viewer.label;
        drop(lock(&viewer.driver).take());
        let run = core::mem::replace(&mut *lock(&viewer.run), ViewerRun::idle(self.backend));
        match run {
            ViewerRun::InProcess(Some(handle)) => {
                let host = self
                    .host
                    .as_ref()
                    .ok_or(sl_viewer_automation::HostError::Stopped)?;
                tracing::info!(
                    "stage {}: before viewer {label} logs out, the test process holds {}",
                    self.name,
                    process_anon_memory()
                );
                ask_to_log_out(host, label, handle).await?;
                match tokio::time::timeout(LOGOUT, host.exited(handle)).await {
                    Ok(exited) => exited?,
                    Err(_elapsed) => {
                        return Err(StageError::NoLogout {
                            viewer: label.clone(),
                            reason: format!(
                                "it had not exited {} s after being asked",
                                LOGOUT.as_secs()
                            ),
                        });
                    }
                }
                // Nothing is read from a session that logged out, and the
                // next one of this viewer is a new App: this one's world,
                // caches and GPU device go now, not when the stage ends.
                host.release(handle).await?;
                tracing::info!(
                    "stage {}: viewer {label}'s session is released; the test process holds {}",
                    self.name,
                    process_anon_memory()
                );
            }
            ViewerRun::Process(Some(running)) => {
                let ran = tokio::task::spawn_blocking(move || running.stop(LOGOUT_GRACE))
                    .await
                    .unwrap_or_else(|join| std::panic::resume_unwind(join.into_panic()))
                    .map_err(|source| StageError::Launch {
                        viewer: label.clone(),
                        source,
                    })?;
                if ran.ending != Ending::AskedToQuit {
                    return Err(StageError::NoLogout {
                        viewer: label.clone(),
                        reason: format!("it ended without logging out ({:?})", ran.ending),
                    });
                }
            }
            ViewerRun::InProcess(None) | ViewerRun::Process(None) => {
                return Err(StageError::NoLogout {
                    viewer: label.clone(),
                    reason: "it is not running".to_owned(),
                });
            }
        }
        let (Some(grid), Some(agent)) = (&self.grid, viewer.agent) else {
            return Ok(());
        };
        let left = self.sessions_left(grid, Some(agent)).await;
        if left.is_empty() {
            Ok(())
        } else {
            Err(StageError::Stranded(left))
        }
    }

    /// The sessions `grid` still holds open — `agent`'s, or everybody's — as
    /// `<viewer> in <region>`. A session the logout closed is not one of them,
    /// though it stays in the grid's table a moment longer, until its tasks
    /// have wound down; one that is open has had no logout. Looked at once,
    /// never waited on: a killed viewer's session closes by itself when the
    /// grid's inactivity timer runs out, and a wait would let it.
    async fn sessions_left(&self, grid: &FakeGrid, agent: Option<AgentKey>) -> Vec<String> {
        let mut left = Vec::new();
        for region in grid.region_names() {
            for session in grid.sessions_in(&region).await {
                let held = session.agent_id();
                if session.is_closed() || agent.is_some_and(|agent| agent != held) {
                    continue;
                }
                let who = self
                    .viewers
                    .iter()
                    .find(|viewer| viewer.agent == Some(held))
                    .map_or_else(|| format!("{held:?}"), |viewer| viewer.label.clone());
                left.push(format!("{who} in {region}"));
            }
        }
        left
    }

    /// The agent of the fake grid's account `Stage <label>`.
    fn agent_of(&self, label: &str) -> Result<AgentKey, StageError> {
        self.fake()?
            .account_agent_id(FIRST_NAME, label)
            .ok_or_else(|| StageError::NoAccount(label.to_owned()))
    }

    /// The fake grid, or [`StageError::NoGridControl`] on a live one.
    fn fake(&self) -> Result<&FakeGrid, StageError> {
        self.grid.as_ref().ok_or(StageError::NoGridControl(self.on))
    }

    /// The test's name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The backend this stage runs its viewers on.
    #[must_use]
    pub const fn backend(&self) -> Backend {
        self.backend
    }

    /// The grid the viewers are on.
    #[must_use]
    pub const fn on_grid(&self) -> Grid {
        self.on
    }

    /// The grid, to drive from the grid side: teleports, crossings, the
    /// sessions in a region — grid control, which a test that uses it
    /// declares ([`Need::GridControl`]).
    ///
    /// # Errors
    ///
    /// [`StageError::NoGridControl`] on a live grid.
    pub fn grid(&self) -> Result<&FakeGrid, StageError> {
        self.fake()
    }

    /// The region the viewers started in: on a live grid, the one the first
    /// viewer arrived in.
    #[must_use]
    pub fn home_region(&self) -> &str {
        &self.home
    }

    /// The viewers' labels, in the order they were named.
    pub fn labels(&self) -> impl Iterator<Item = &str> {
        self.viewers.iter().map(|viewer| viewer.label.as_str())
    }

    /// The stage viewer `label`.
    fn stage_viewer(&self, label: &str) -> Result<&StageViewer, StageError> {
        self.viewers
            .iter()
            .find(|viewer| viewer.label == label)
            .ok_or_else(|| StageError::UnknownViewer(label.to_owned()))
    }

    /// The driver's handle on viewer `label`'s current session — after a
    /// [`relog`](Self::relog), the new one's.
    ///
    /// # Errors
    ///
    /// [`StageError::UnknownViewer`] for a label the stage was not given.
    pub fn viewer(&self, label: &str) -> Result<Viewer, StageError> {
        self.stage_viewer(label)?.driver()
    }

    /// The agent viewer `label` is logged in as.
    ///
    /// # Errors
    ///
    /// [`StageError::UnknownViewer`] for a label the stage was not given, and
    /// [`StageError::NoAccount`] when its agent is not known.
    pub fn agent_id(&self, label: &str) -> Result<AgentKey, StageError> {
        self.stage_viewer(label)?
            .agent
            .ok_or_else(|| StageError::NoAccount(label.to_owned()))
    }

    /// The `First Last` name of the account viewer `label` is logged in as:
    /// `Stage <label>` on the fake grid, the credentials file's avatar on a
    /// live one — who other viewers hear it as.
    ///
    /// # Errors
    ///
    /// [`StageError::UnknownViewer`] for a label the stage was not given.
    pub fn account_name(&self, label: &str) -> Result<&str, StageError> {
        Ok(&self.stage_viewer(label)?.account)
    }

    /// Viewer `label`'s artifact directory: its log, its failure artifacts,
    /// its state.
    ///
    /// # Errors
    ///
    /// [`StageError::UnknownViewer`] for a label the stage was not given.
    pub fn artifacts(&self, label: &str) -> Result<&Path, StageError> {
        Ok(&self.stage_viewer(label)?.dir)
    }

    /// The `assets/` directory viewer `label` runs on — its own copy, on a
    /// stage that [watches skins](StageBuilder::watch_skins): a sheet edited
    /// under `skins/` there re-dresses that viewer alone.
    ///
    /// # Errors
    ///
    /// [`StageError::UnknownViewer`] for a label the stage was not given, and
    /// [`StageError::NoOwnAssets`] on a stage whose viewers run on the
    /// workspace's tree.
    pub fn assets(&self, label: &str) -> Result<PathBuf, StageError> {
        let viewer = self.stage_viewer(label)?;
        if self.setup.watch_skins {
            Ok(asset_base(&viewer.dir).join("assets"))
        } else {
            Err(StageError::NoOwnAssets(label.to_owned()))
        }
    }

    /// Viewer `label`'s process id, on the process backend.
    ///
    /// # Errors
    ///
    /// [`StageError::UnknownViewer`] for a label the stage was not given.
    pub fn pid(&self, label: &str) -> Result<Option<u32>, StageError> {
        Ok(match &*lock(&self.stage_viewer(label)?.run) {
            ViewerRun::Process(Some(running)) => Some(running.pid()),
            ViewerRun::Process(None) | ViewerRun::InProcess(_) => None,
        })
    }

    /// The grid's session of viewer `label` in the region it is in now: the
    /// grid side of its conversation.
    ///
    /// # Errors
    ///
    /// [`StageError::NoGridControl`] on a live grid,
    /// [`StageError::UnknownViewer`] for a label the stage was not given,
    /// [`StageError::Driver`] when its region cannot be read, and
    /// [`StageError::NoAccount`] when the grid holds no session of it there.
    pub async fn agent(&self, label: &str) -> Result<FakeAgent, StageError> {
        let grid = self.fake()?;
        let viewer = self.viewer(label)?;
        let agent = self.agent_id(label)?;
        let readout = viewer.agent().await.map_err(|source| StageError::Driver {
            viewer: label.to_owned(),
            source,
        })?;
        let region = readout
            .region
            .and_then(|region| region.name)
            .unwrap_or_else(|| self.home.clone());
        grid.sessions_in(&region)
            .await
            .into_iter()
            .find(|session| session.agent_id() == agent)
            .ok_or_else(|| StageError::NoAccount(label.to_owned()))
    }

    /// Say that the body is about to make viewer `label` quit by itself — a
    /// Quit chord, a menu's Quit — so the teardown takes its exit as its
    /// logout instead of asking for one, and holds it to having exited
    /// cleanly: a process with status 0, and on the fake grid no session left
    /// behind. Call it before the quit, since a viewer that exits unannounced
    /// is a viewer that died.
    ///
    /// # Errors
    ///
    /// [`StageError::UnknownViewer`].
    pub fn expect_quit(&self, label: &str) -> Result<(), StageError> {
        self.viewers
            .iter()
            .find(|viewer| viewer.label == label)
            .map(|viewer| viewer.quits.store(true, Ordering::Relaxed))
            .ok_or_else(|| StageError::UnknownViewer(label.to_owned()))
    }

    /// Send viewer `label` the marker `name` from the grid: it arrives after
    /// everything the grid sent that viewer before it.
    ///
    /// # Errors
    ///
    /// As [`agent`](Self::agent); [`StageError::Mark`] when the send fails.
    pub async fn mark(&self, label: &str, name: &str) -> Result<(), StageError> {
        let agent = self.agent(label).await?;
        let now = agent.now();
        agent
            .with_sim(|sim| sim.send_generic_message(&sl_fake_grid::marker(name), now))
            .await
            .map_err(|error| StageError::Mark {
                viewer: label.to_owned(),
                marker: name.to_owned(),
                reason: error.to_string(),
            })
    }

    /// Wait up to `timeout` until viewer `label` has received the marker
    /// `name` — whether it arrived before this wait began or after.
    ///
    /// # Errors
    ///
    /// [`StageError::NoGridControl`] on a live grid, which sends no markers;
    /// [`StageError::UnknownViewer`], or [`StageError::Driver`] when it does
    /// not arrive.
    pub async fn wait_marker(
        &self,
        label: &str,
        name: &str,
        timeout: Duration,
    ) -> Result<(), StageError> {
        let _grid = self.fake()?;
        let viewer = self.viewer(label)?;
        let part = format!(
            "method: {:?}, params: [{name:?}]",
            sl_fake_grid::marker::MARKER_METHOD
        );
        viewer
            .events_from_start()
            .wait_for_containing("GenericMessage", &part, timeout)
            .await
            .map(drop)
            .map_err(|source| StageError::Driver {
                viewer: label.to_owned(),
                source,
            })
    }

    /// Take the stage down: ask every viewer to log out and wait until each
    /// has exited, then — on the fake grid — check that the grid holds no
    /// session, and stop it. Each step runs even when an earlier one failed; the first
    /// failure is returned and the others logged.
    async fn shutdown(mut self) -> Result<(), StageError> {
        let mut problems = Vec::new();
        for viewer in &self.viewers {
            drop(lock(&viewer.driver).take());
        }
        if let Some(host) = self.host.take() {
            let handles: Vec<(String, ViewerHandle, bool)> = self
                .viewers
                .iter()
                .filter_map(|viewer| match *lock(&viewer.run) {
                    ViewerRun::InProcess(Some(handle)) => Some((
                        viewer.label.clone(),
                        handle,
                        viewer.quits.load(Ordering::Relaxed),
                    )),
                    ViewerRun::InProcess(None) | ViewerRun::Process(_) => None,
                })
                .collect();
            for (label, handle, _quits) in handles.iter().filter(|(_, _, quits)| !quits) {
                if let Err(error) = ask_to_log_out(&host, label, *handle).await {
                    problems.push(error);
                }
            }
            for (label, handle, _quits) in &handles {
                match tokio::time::timeout(LOGOUT, host.exited(*handle)).await {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => problems.push(StageError::Host(error)),
                    Err(_elapsed) => problems.push(StageError::NoLogout {
                        viewer: label.clone(),
                        reason: format!(
                            "it had not exited {} s after being asked",
                            LOGOUT.as_secs()
                        ),
                    }),
                }
            }
            if let Err(error) = tokio::task::spawn_blocking(move || host.stop())
                .await
                .unwrap_or_else(|join| std::panic::resume_unwind(join.into_panic()))
            {
                problems.push(StageError::Host(error));
            }
        }
        let processes: Vec<((String, bool), RunningViewer)> = self
            .viewers
            .iter_mut()
            .filter_map(|viewer| {
                match viewer.run.get_mut().unwrap_or_else(PoisonError::into_inner) {
                    ViewerRun::Process(running) => running.take().map(|running| {
                        (
                            (viewer.label.clone(), viewer.quits.load(Ordering::Relaxed)),
                            running,
                        )
                    }),
                    ViewerRun::InProcess(_) => None,
                }
            })
            .collect();
        if !processes.is_empty() {
            let (labels, running): (Vec<(String, bool)>, Vec<RunningViewer>) =
                processes.into_iter().unzip();
            let stopped = tokio::task::spawn_blocking(move || {
                sl_viewer_launch::stop_all(running, LOGOUT_GRACE)
            })
            .await
            .unwrap_or_else(|join| std::panic::resume_unwind(join.into_panic()));
            for ((label, quits), result) in labels.into_iter().zip(stopped) {
                match result {
                    Ok(ran) if ran.ending == Ending::AskedToQuit => {}
                    // Quit by itself as the body said it would, and cleanly.
                    Ok(ran) if quits && ran.ending == Ending::Exited(0) => {}
                    Ok(ran) => problems.push(StageError::NoLogout {
                        viewer: label,
                        reason: match ran.ending {
                            Ending::Killed => "it was killed after the logout grace".to_owned(),
                            other => format!("it ended without logging out ({other:?})"),
                        },
                    }),
                    Err(source) => problems.push(StageError::Launch {
                        viewer: label,
                        source,
                    }),
                }
            }
        }
        if let Some(grid) = &self.grid {
            let stranded = self.sessions_left(grid, None).await;
            if !stranded.is_empty() {
                problems.push(StageError::Stranded(stranded));
            }
            grid.shutdown();
        }
        if let Some(sockets) = self.sockets.get()
            && let Err(error) = fs_err::remove_dir_all(sockets)
        {
            tracing::warn!("removing the stage's socket directory: {error}");
        }
        let mut problems = problems.into_iter();
        let first = problems.next();
        for other in problems {
            tracing::error!("stage {} teardown: {other}", self.name);
        }
        first.map_or(Ok(()), Err)
    }
}

/// The test process's anonymous resident memory, as `/proc/self/status`
/// states it (`RssAnon`): where an in-process viewer's sessions live.
fn process_anon_memory() -> String {
    fs_err::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status
                .lines()
                .find_map(|line| line.strip_prefix("RssAnon:"))
                .map(|value| format!("{} anonymous", value.trim()))
        })
        .unwrap_or_else(|| "an unknown amount of memory".to_owned())
}

/// Ask the in-process viewer `handle` (labelled `label`) on `host` to log out
/// and exit, by raising its own termination flag.
async fn ask_to_log_out(
    host: &InProcessHost<ViewerApp>,
    label: &str,
    handle: ViewerHandle,
) -> Result<(), StageError> {
    let raised = host
        .with_app(handle, |viewer| {
            viewer
                .app()
                .world()
                .get_resource::<TerminationFlag>()
                .map(TerminationFlag::raise)
                .is_some()
        })
        .await?;
    if raised {
        Ok(())
    } else {
        Err(StageError::NoLogout {
            viewer: label.to_owned(),
            reason: "it has no termination flag".to_owned(),
        })
    }
}

/// Wait until the viewer `driver` drives has arrived — in `region` when
/// given, else anywhere — and its scene is quiet, giving it `settle` for
/// that.
async fn arrive(
    driver: Viewer,
    region: Option<String>,
    settle: Duration,
) -> Result<(), StageError> {
    let arrived = async {
        let started = Instant::now();
        let at = driver
            .expect_state(Probe::Agent)
            .at("/region/name")
            .timeout(LOGIN);
        let _held = match region {
            Some(region) => at.to_equal(json!(region)).await?,
            None => at.to_be_present().await?,
        };
        let arrived_after = started.elapsed();
        driver.wait_until_quiet(settle).await?;
        tracing::info!(
            "{} arrived {:.1} s into the wait and was quiet {:.1} s after that",
            driver.label(),
            arrived_after.as_secs_f64(),
            started
                .elapsed()
                .saturating_sub(arrived_after)
                .as_secs_f64(),
        );
        Ok::<(), sl_viewer_driver::DriverError>(())
    };
    arrived.await.map_err(|source| StageError::Driver {
        viewer: driver.label().to_owned(),
        source,
    })
}

/// Connect the driver to `viewer`'s process and wait until it has logged in.
/// A second factor is answered inside the viewer's one app, so the
/// connection lasts the whole session.
async fn logged_in(viewer: &StageViewer, socket: &Path, log: &Path) -> Result<Viewer, StageError> {
    let driver = connect(viewer, socket, log).await?;
    let arrived = driver
        .expect_state(Probe::Agent)
        .at("/agent_id")
        .timeout(LOGIN)
        .to_be_present()
        .await;
    match arrived {
        Ok(_held) => Ok(driver),
        // A refused viewer closes its socket on its way out, and may do so
        // before the probe has seen anything; its log, once it has exited,
        // says why — as an in-process viewer's `LoginOutcome` does.
        Err(sl_viewer_driver::DriverError::Closed { .. })
            if let Some(refused) = refusal_after_exit(viewer, log).await? =>
        {
            Err(refused)
        }
        Err(source) => Err(StageError::Driver {
            viewer: viewer.label.clone(),
            source,
        }),
    }
}

/// Once `viewer`'s process has exited, the refused login its `log`
/// records, as the [`StageError::Login`] an in-process viewer's refusal
/// makes; `None` when it records none, or the process is still running
/// [`LOGOUT`] later.
async fn refusal_after_exit(
    viewer: &StageViewer,
    log: &Path,
) -> Result<Option<StageError>, StageError> {
    let since = Instant::now();
    loop {
        let ended = match &mut *lock(&viewer.run) {
            ViewerRun::Process(Some(running)) => running
                .try_ending()
                .map_err(|source| StageError::Launch {
                    viewer: viewer.label.clone(),
                    source,
                })?
                .is_some(),
            _other => true,
        };
        if ended {
            return Ok(refusal_in_log(viewer, log));
        }
        if since.elapsed() > LOGOUT {
            return Ok(None);
        }
        tokio::time::sleep(POLL).await;
    }
}

/// The refused login `viewer`'s process `log` records, if any.
fn refusal_in_log(viewer: &StageViewer, log: &Path) -> Option<StageError> {
    let text = fs_err::read_to_string(log).ok()?;
    sl_client_bevy_viewer::login_rejection_in_log(&text).map(|reason| StageError::Login {
        viewer: viewer.label.clone(),
        reason: reason.to_owned(),
    })
}

/// Connect the driver to `viewer`'s process once its `socket` answers —
/// failing early, with its `log`, if the process ends first.
async fn connect(viewer: &StageViewer, socket: &Path, log: &Path) -> Result<Viewer, StageError> {
    let since = Instant::now();
    let mut last = "the socket does not exist yet".to_owned();
    loop {
        if fs_err::metadata(socket).is_ok() {
            match Viewer::connect(socket, driver_options(&viewer.label, &viewer.dir)).await {
                Ok(driver) => return Ok(driver),
                Err(error) => last = error.to_string(),
            }
        }
        if let ViewerRun::Process(Some(running)) = &mut *lock(&viewer.run)
            && let Some(ending) = running.try_ending().map_err(|source| StageError::Launch {
                viewer: viewer.label.clone(),
                source,
            })?
        {
            // A refused login ends the process before it may ever answer.
            if let Some(refused) = refusal_in_log(viewer, log) {
                return Err(refused);
            }
            return Err(StageError::EndedEarly {
                viewer: viewer.label.clone(),
                ending: format!("{ending:?}"),
                log: log.to_path_buf(),
            });
        }
        if since.elapsed() > CONNECT {
            return Err(StageError::NoSocket {
                viewer: viewer.label.clone(),
                seconds: CONNECT.as_secs(),
                last,
            });
        }
        tokio::time::sleep(POLL).await;
    }
}

/// The driver's options for viewer `label`, its failure artifacts in its
/// directory.
fn driver_options(label: &str, dir: &Path) -> ViewerOptions {
    ViewerOptions::new(label).with_artifacts(dir.join("failures"))
}

/// An in-process stage viewer logging in as `login` says: the viewer's own
/// builder's App, headless,
/// storing under `state` and keeping its secrets in `secrets`, reading the
/// asset tree in `assets` when given, set up as `setup` says, reached through
/// the in-process transport and logging inside a span named `log_label`.
fn in_process_viewer(
    login: ViewerLogin,
    log_label: String,
    state: &Path,
    assets: Option<PathBuf>,
    secrets: Arc<dyn SecretStore>,
    setup: &ViewerSetup,
) -> Result<ViewerApp, BuildError> {
    let mut options = ViewerAppOptions::with_login(login);
    options.window = WindowMode::Headless {
        size: WINDOW,
        watch: false,
        // The stage waits on observations, never on a frame count, so its
        // viewers overlap their two worlds as a window does: a frame takes
        // the longer of the two rather than both.
        render_thread: true,
    };
    options.storage = Storage::Directories(ViewerPaths::under(state));
    options.secrets = secrets;
    options.slurl.clone_from(&setup.slurl);
    options.content.task_inventory_reply_grace = setup.task_inventory_reply_grace;
    options.content.logout_timeout = setup.logout_timeout;
    options.content.search_answer_timeout = setup.search_answer_timeout;
    options.audio_device = false;
    options.media = MediaRuntime {
        web: setup.media.web,
        video: setup.media.video,
    };
    if let Some(skin) = &setup.skin {
        options.skin.selection = SkinSelection {
            skin: skin.clone(),
            theme: None,
        };
    }
    options.assets = assets;
    options.skin.watch = setup.watch_skins;
    options.render_overrides = Some(RenderOverrides::default());
    options.avatar_overrides = Some(AvatarOverrides::default());
    // Server chat history stays at the viewer's default (on), as a resident
    // runs it: a stage on Second Life is where its band is checked.
    options.automation = Automation::InProcess;
    options.log_label = Some(log_label);
    let mut viewer = ViewerAppBuilder::from_options(options)
        .build()
        .map_err(|error| error.to_string())?;
    // Its own flag: raising the process's would ask every viewer to quit.
    viewer.app_mut().insert_resource(TerminationFlag::own());
    viewer.finish();
    Ok(viewer)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use sl_fake_grid::RegionConfig;

    use super::StageBuilder;
    use crate::error::{BodyError, StageError};
    use crate::grid::Grid;
    use crate::need::Need;

    /// An empty scratch directory for one artifact test, named for it.
    fn scratch(test: &str) -> Result<std::path::PathBuf, Box<dyn core::error::Error>> {
        let dir = std::env::temp_dir().join(format!("sl-e2e-{test}-{}", std::process::id()));
        if dir.exists() {
            fs_err::remove_dir_all(&dir)?;
        }
        fs_err::create_dir_all(&dir)?;
        Ok(dir)
    }

    /// The names in `dir` that start with `prefix`, sorted.
    fn names_in(
        dir: &std::path::Path,
        prefix: &str,
    ) -> Result<Vec<String>, Box<dyn core::error::Error>> {
        let mut names = Vec::new();
        for entry in fs_err::read_dir(dir)? {
            let name = entry?.file_name().to_string_lossy().into_owned();
            if name.starts_with(prefix) {
                names.push(name);
            }
        }
        names.sort();
        Ok(names)
    }

    /// A run that passed is replaced by the next one, and nothing of it is
    /// kept.
    #[test]
    fn a_passed_run_is_replaced() -> Result<(), Box<dyn core::error::Error>> {
        let root = scratch("passed-run")?;
        let dir = root.join("process");
        fs_err::create_dir_all(&dir)?;
        fs_err::write(dir.join("grid.log"), "the last run")?;
        fs_err::write(dir.join(super::PASSED), "")?;

        super::fresh_dir(&dir)?;

        assert_eq!(
            names_in(&dir, "")?,
            Vec::<String>::new(),
            "the run dir is empty"
        );
        assert_eq!(names_in(&root, "")?, vec!["process".to_owned()]);
        fs_err::remove_dir_all(&root)?;
        Ok(())
    }

    /// A run that did not pass is kept beside the new one, named for when it
    /// last wrote its log, with its logs and the viewer's settings but not
    /// the viewer's caches or asset copy.
    #[test]
    fn a_failed_run_is_kept_without_its_caches() -> Result<(), Box<dyn core::error::Error>> {
        let root = scratch("failed-run")?;
        let dir = root.join("process");
        let alpha = dir.join("Alpha");
        for made in [
            alpha.join("state").join("cache").join("textures"),
            alpha.join("state").join("config"),
            alpha.join("failures"),
            super::asset_base(&alpha).join("assets"),
        ] {
            fs_err::create_dir_all(made)?;
        }
        fs_err::write(dir.join("grid.log"), "what went wrong")?;
        fs_err::write(alpha.join("viewer.log"), "the viewer's side")?;
        fs_err::write(alpha.join("failures").join("tree.json"), "{}")?;
        fs_err::write(alpha.join("state").join("config").join("settings.toml"), "")?;
        fs_err::write(
            alpha.join("state").join("cache").join("textures").join("t"),
            "",
        )?;

        super::fresh_dir(&dir)?;

        assert_eq!(
            names_in(&dir, "")?,
            Vec::<String>::new(),
            "the run dir is empty"
        );
        let kept_names = names_in(&root, "process.failed-")?;
        let [kept_name] = kept_names.as_slice() else {
            return Err(format!("one kept run, not {kept_names:?}").into());
        };
        let kept = root.join(kept_name);
        let kept_alpha = kept.join("Alpha");
        assert_eq!(
            fs_err::read_to_string(kept.join("grid.log"))?,
            "what went wrong"
        );
        assert_eq!(
            fs_err::read_to_string(kept_alpha.join("viewer.log"))?,
            "the viewer's side"
        );
        assert!(kept_alpha.join("failures").join("tree.json").is_file());
        assert!(
            kept_alpha
                .join("state")
                .join("config")
                .join("settings.toml")
                .is_file()
        );
        assert!(!kept_alpha.join("state").join("cache").exists(), "no cache");
        assert!(!super::asset_base(&kept_alpha).exists(), "no asset copy");
        fs_err::remove_dir_all(&root)?;
        Ok(())
    }

    /// Two kept runs of one stamp are told apart by a suffix past the
    /// highest one there, not the first free one: pruning removes the
    /// oldest, and a run named into the gap would sort before the runs it
    /// came after.
    #[test]
    fn a_kept_run_sorts_after_those_of_its_stamp() -> Result<(), Box<dyn core::error::Error>> {
        let root = scratch("kept-name")?;
        let base = "process.failed-20261215T164109.123456Z";
        assert_eq!(super::kept_name(&root, base)?, base);
        fs_err::create_dir_all(root.join(base))?;
        assert_eq!(super::kept_name(&root, base)?, format!("{base}-001"));
        fs_err::create_dir_all(root.join(format!("{base}-003")))?;
        fs_err::remove_dir_all(root.join(base))?;
        assert_eq!(
            super::kept_name(&root, base)?,
            format!("{base}-004"),
            "past -003, though the bare name is free again"
        );
        fs_err::remove_dir_all(&root)?;
        Ok(())
    }

    /// Of the runs that did not pass, only the newest few are kept, so a
    /// test that fails run after run cannot fill the disk.
    #[test]
    fn only_the_newest_failed_runs_are_kept() -> Result<(), Box<dyn core::error::Error>> {
        let root = scratch("failed-runs")?;
        let dir = root.join("in-process");
        let runs = super::KEPT_FAILURES + 2;
        for run in 0..runs {
            super::fresh_dir(&dir)?;
            fs_err::write(dir.join("grid.log"), run.to_string())?;
        }
        super::fresh_dir(&dir)?;

        let mut kept = Vec::new();
        for name in names_in(&root, "in-process.failed-")? {
            kept.push(fs_err::read_to_string(root.join(name).join("grid.log"))?);
        }
        let newest: Vec<String> = (runs - super::KEPT_FAILURES..runs)
            .map(|run| run.to_string())
            .collect();
        assert_eq!(kept, newest, "the newest runs, oldest first");
        fs_err::remove_dir_all(&root)?;
        Ok(())
    }

    /// A test that needs grid control skips on a live grid, saying why,
    /// before it reads a credentials file or logs anything in: its body never
    /// runs. On the fake grid it would run.
    #[test]
    fn a_test_needing_grid_control_skips_on_a_live_grid() -> Result<(), StageError> {
        let builder = StageBuilder::new("needs_grid_control")
            .viewer("Alpha")
            .needs(Need::GridControl);
        for live in [Grid::OpenSim, Grid::Aditi] {
            let on_live = builder.clone().on_grid(live);
            assert_eq!(
                on_live.skip_reason()?.as_deref(),
                Some("it needs grid control (the fake grid's handle)")
            );
            on_live.run(async |_stage: &super::Stage| -> Result<(), BodyError> {
                Err("the body ran on a live grid".into())
            })?;
        }
        assert_eq!(builder.on_grid(Grid::Fake).skip_reason()?, None);
        Ok(())
    }

    /// Naming a region dictates the grid, which only the fake grid obeys; the
    /// skip names it once however many regions are named.
    #[test]
    fn naming_regions_dictates_the_grid() -> Result<(), StageError> {
        let builder = StageBuilder::new("names_regions")
            .viewer("Alpha")
            .region(RegionConfig::default())
            .region(RegionConfig::default())
            .configure_grid(|grid| grid);
        assert_eq!(
            builder
                .clone()
                .on_grid(Grid::OpenSim)
                .skip_reason()?
                .as_deref(),
            Some("it needs a grid it configures itself (it names its regions)")
        );
        assert_eq!(builder.on_grid(Grid::Fake).skip_reason()?, None);
        Ok(())
    }

    /// The validation layer's reports are read from a viewer's coloured log
    /// as wgpu-hal writes them: a header record, the message on the indented
    /// line after it, and the objects it names as records of their own. A
    /// breach and a piece of advice are told apart, and nothing else in the
    /// log is taken for either.
    #[test]
    fn the_validation_layers_reports_are_read_from_a_viewer_log() {
        let prefix = "\u{1b}[2m2026-11-28T23:25:03.471820Z\u{1b}[0m \u{1b}[33m WARN\u{1b}[0m \
                      \u{1b}[2mwgpu_hal::vulkan::instance\u{1b}[0m\u{1b}[2m:\u{1b}[0m ";
        let log = [
            format!("{prefix}PERFORMANCE [WARNING-Shader-OutputNotConsumed (0xc81ad50e)]"),
            "\tVertex attribute at location 2 not consumed by vertex shader.".to_owned(),
            format!("{prefix}\tobjects: (type: SHADER_MODULE, hndl: 0x1d2f, name: ?)"),
            "\u{1b}[2m2026-11-28T23:25:04Z\u{1b}[0m  INFO sl_viewer: \tnot the layer's".to_owned(),
            "\tnor this, after a record of another target".to_owned(),
            format!("{prefix}VALIDATION [VUID-vkCmdDraw-None-08600 (0x4768cf39)]"),
            "\tThe pipeline layout is not compatible.".to_owned(),
            format!("{prefix}GENERAL [Loader Message (0x0)]"),
            "\ta loader remark".to_owned(),
        ]
        .join("\n");
        assert_eq!(
            super::vulkan_layer_messages(&super::strip_ansi(&log)),
            vec![
                (
                    super::LayerMessage::Performance,
                    "PERFORMANCE [WARNING-Shader-OutputNotConsumed (0xc81ad50e)] Vertex \
                     attribute at location 2 not consumed by vertex shader. objects: (type: \
                     SHADER_MODULE, hndl: 0x1d2f, name: ?)"
                        .to_owned()
                ),
                (
                    super::LayerMessage::Validation,
                    "VALIDATION [VUID-vkCmdDraw-None-08600 (0x4768cf39)] The pipeline layout \
                     is not compatible."
                        .to_owned()
                ),
            ]
        );
    }

    /// **A report the layer printed itself is read too.** Without wgpu's
    /// debug-utils messenger the layer writes `Validation Error: [ … ]` to
    /// stdout, up to a blank line, and that error fails the check like a
    /// `VALIDATION` record would; a performance warning in the same form is
    /// advice. A viewer log line around it is neither.
    #[test]
    fn the_validation_layers_own_stdout_reports_are_read_from_a_viewer_log() {
        let log = [
            "\u{1b}[2m2026-12-05T14:13:27Z\u{1b}[0m \u{1b}[32m INFO\u{1b}[0m sl_viewer: before",
            "Validation Error: [ VUID-StandaloneSpirv-None-10684 ] | MessageID = 0xb210f7c2",
            "vkCreateShaderModule(): pCreateInfo->pCode (spirv-val produced an error):",
            "  %413 = OpVariable %_ptr_Function__struct_10 Function %415",
            "",
            "Validation Performance Warning: [ WARNING-Shader-OutputNotConsumed ] | x",
            "Vertex attribute at location 2 not consumed by vertex shader.",
            "",
            "\u{1b}[2m2026-12-05T14:13:28Z\u{1b}[0m \u{1b}[32m INFO\u{1b}[0m sl_viewer: after",
        ]
        .join("\n");
        assert_eq!(
            super::vulkan_layer_messages(&super::strip_ansi(&log)),
            vec![
                (
                    super::LayerMessage::Validation,
                    "Validation Error: [ VUID-StandaloneSpirv-None-10684 ] | MessageID = \
                     0xb210f7c2 vkCreateShaderModule(): pCreateInfo->pCode (spirv-val \
                     produced an error): %413 = OpVariable %_ptr_Function__struct_10 Function \
                     %415"
                        .to_owned()
                ),
                (
                    super::LayerMessage::Performance,
                    "Validation Performance Warning: [ WARNING-Shader-OutputNotConsumed ] | x \
                     Vertex attribute at location 2 not consumed by vertex shader."
                        .to_owned()
                ),
            ]
        );
    }
}
