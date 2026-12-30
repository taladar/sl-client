//! The **full-stack tier** ([[viewer-fake-grid-render-harness]]): the real
//! viewer against the real [`sl_fake_grid`] loopback grid, read back as pixels.
//!
//! # What this tier is for
//!
//! Every other tier cuts the pipeline somewhere. [`crate::world_test`] starts
//! at [`SlEvent`] and has no renderer; [`crate::render_readback`] starts at a
//! registered scene and has no grid; `sl-client-bevy`'s `fake_grid_login_smoke`
//! has both ends of the network but stops at the ECS state. Between an object
//! arriving on the wire and a lit pixel of it there is a whole chain nobody
//! else runs end to end: the capability announcement, the asset fetch, the
//! decode, the mesh build, the material, the camera. **This tier is the one
//! that renders what a grid actually said.**
//!
//! # Why it lives inside the crate
//!
//! An integration test (`tests/`) can only see the crate's public surface, and
//! everything this needs is deliberately private: the readback cell, the
//! settle loop, the pixel oracles, the plugin groups, the world queries. So it
//! is a `#[cfg(test)]` module of the library, exactly as
//! [`crate::render_readback`] is, and `sl-fake-grid` + `tokio` are
//! dev-dependencies.
//!
//! # What is asserted
//!
//! The same rule as the rest of the pixel tiers, for the same reason: **no
//! golden images**. What is decided here is decidable — that the sky is above
//! the sea is above the ground, that a subject's own disc is not the
//! background, that a killed object's disc *is* the background again. A driver
//! change moves none of those answers.
//!
//! # Skipping, not failing
//!
//! A machine with no GPU adapter cannot answer a question about pixels. Every
//! test here takes [`gpu_lock`] and returns `Ok` with a log line when
//! [`ViewerHarness::capture`] finds no adapter — the tier skips loudly rather
//! than failing, as the readback tier does.
//!
//! # Waiting, not sleeping
//!
//! Two clocks run here that a test cannot step: the grid's tokio runtime and
//! the client's network thread. So this tier steps frames against a **wall
//! clock deadline** and waits on observations — an event, a marker, a quiet
//! render — never on a duration. The one thing a duration decides is when to
//! give up, and giving up dumps the recorded event tail so a timeout says what
//! the session was doing rather than only that it stopped.
//!
//! [[viewer-fake-grid-render-harness]]: the roadmap task this implements.

use core::time::Duration;
use std::sync::MutexGuard;
use std::time::Instant;

use bevy::camera::RenderTarget;
use bevy::prelude::*;
use bevy::render::gpu_readback::{Readback, ReadbackComplete};
use bevy::render::render_resource::{TextureFormat, TextureUsages};
use tracing::subscriber::DefaultGuard;

use sl_client_bevy::{
    Command, LoginParams, LoginRequest, SlCapabilities, SlCommand, SlEvent, SlSessionEvent,
    StartLocation,
};
use sl_fake_grid::{
    AccountConfig, FakeAgent, FakeGrid, FakeGridBuilder, RegionConfig, RegionFixture,
};

use crate::assembly::{MediaRuntime, Storage, ViewerAppBuilder, ViewerAppOptions, WindowMode};
use crate::pixel_oracle::Frame;
use crate::render_readback::{
    Captured, FRAME, HOLD_FRAMES, PipelineStatus, Projected, STEP_DURATION, SettleError,
    frames_for, gpu_lock, settle,
};
use crate::render_test::{LogCapture, TestError, capture_logs};
use crate::world_api::{CameraMode, ViewerCamera};

/// The account every harness logs in as.
///
/// One name for the whole tier: the grid mints a fresh agent id per grid, so
/// two harnesses in one process are still two different avatars, and a fixed
/// name keeps a failure message readable. No real avatar name appears here.
const FIRST_NAME: &str = "Full";
/// The account's surname — see [`FIRST_NAME`].
const LAST_NAME: &str = "Stack";
/// The account's password on the loopback grid.
const PASSWORD: &str = "password";

/// The longest any single wait may run before the harness gives up and dumps
/// the recorded event tail.
///
/// Generous: a cold shader cache compiles pipelines the first time this tier
/// runs on a machine, and the whole point of a deadline here is to turn a hang
/// into a report, not to police how fast the machine is.
const WAIT: Duration = Duration::from_secs(60);

/// How long to sleep between frames while waiting on the network.
///
/// Nonzero because the frames this steps are not the work being waited for: a
/// login, an asset fetch and a CAPS long-poll all progress on other threads,
/// and spinning `update` as fast as possible starves them of the very core
/// they need.
const FRAME_PAUSE: Duration = Duration::from_millis(2);

/// The number of land patches a 256 m region streams — the whole ground.
///
/// A capture taken before they have all arrived shows holes, so
/// [`ViewerHarness::login`] waits for the set rather than for the first one.
const REGION_PATCHES: usize = 256;

/// Where the day is pinned for every capture, as a fraction of the day cycle.
///
/// The sky is a function of the clock, and the grid's clock runs; two captures
/// minutes apart would light the scene differently and a band classification
/// would be comparing times of day.
///
/// `0.5` is **midday** on the synthesised preset track
/// ([`install_preset_day_cycle`]: `0.0` midnight, `0.25` sunrise, `0.5` noon,
/// `0.75` sunset). It was `0.25` — described as "the middle of the day track",
/// which sunrise is not: the scene came out in dawn light, dim enough that a
/// blue-baked avatar classified as no marker colour at all and the ground under
/// a grazing camera read as black.
///
/// [`install_preset_day_cycle`]: sl_viewer_kit::sky_presets::install_preset_day_cycle
const DAY_POSITION: f32 = 0.5;

/// Every [`SlSessionEvent`] the plugin emitted, in order, plus the capability
/// maps it published.
///
/// Recorded rather than read live because a test asks its questions between
/// frames and an unread `MessageReader` would drop what it missed; a timeout
/// also dumps the tail from here.
#[derive(Resource, Default)]
struct Recorded {
    /// The session events, oldest first.
    events: Vec<SlSessionEvent>,
}

/// What the scene still owes, mirrored out of
/// [`SceneQuiescence`](sl_viewer_world_view::quiescence::SceneQuiescence) once a frame.
///
/// Mirrored rather than read directly because a `SystemParam` can only be read
/// inside a system, and the harness asks its questions from outside one.
#[derive(Resource, Default)]
struct SceneWork {
    /// Whether a region is up and nothing is outstanding.
    quiet: bool,
    /// Everything still in flight or queued across every asset store.
    outstanding: usize,
}

/// Mirrors the scene's outstanding work into [`SceneWork`].
fn note_scene_work(
    scene: sl_viewer_world_view::quiescence::SceneQuiescence,
    mut work: ResMut<SceneWork>,
) {
    work.quiet = scene.is_quiet();
    work.outstanding = scene.outstanding();
}

/// Appends this frame's events to [`Recorded`].
fn record(mut events: MessageReader<SlEvent>, mut recorded: ResMut<Recorded>) {
    for event in events.read() {
        recorded.events.push(event.0.clone());
    }
}

/// Drains the capability announcements so the channel does not grow unread.
///
/// The world group's `update_*_caps` systems are the real consumers; this only
/// exists so a `MessageReader`-less channel is not the reason a test's frame
/// budget goes on message bookkeeping.
fn drain_capabilities(mut capabilities: MessageReader<SlCapabilities>) {
    for _caps in capabilities.read() {}
}

/// The fixture that stands the **stock** region up as a [`RegionFixture`].
///
/// [`sl_fake_grid::Scenario::default`] is the stock region and it is not a
/// fixture, so a harness that only takes fixtures could not ask for it. This
/// carries the two halves that matter to a picture — the stock world (the
/// region-wide parcel and the scripted box) and the stock asset store — and
/// leaves the rest (the greeting chat, the UDP asset fixtures) behind, because
/// none of it is visible.
pub(crate) fn stock_fixture() -> RegionFixture {
    RegionFixture {
        world: sl_fake_grid::scenario::default_world(),
        assets: sl_fake_grid::scenario::default_assets(),
        ..RegionFixture::new()
    }
}

/// What a harness may be built differently for.
///
/// Each field earns its place by being right for every test *except* the one
/// whose subject is that very thing: pinning the day is wrong only for the
/// environment test, and imitating Second Life is wrong only for a test of what
/// the other flavour does. A bare parameter on `start_in` would say nothing
/// about which was which at the call site.
#[derive(Debug, Clone)]
pub(crate) struct HarnessOptions {
    /// The live grid the fake one imitates where the two disagree.
    ///
    /// Second Life is the default because it is what this workspace targets and
    /// what the fake grid itself defaults to; a test whose subject is a
    /// divergence names the other one.
    imitates: sl_fake_grid::ImitatedGrid,
    /// Where the day is pinned, as a fraction of the day cycle, or `None` to
    /// render the region's **own** environment as the grid serves it.
    ///
    /// Pinning is the default because the sky is a function of a clock nothing
    /// in a test controls. Against **this grid** it is also a *replacement*:
    /// the fake region's stock environment schedules a single sky, which no
    /// position can choose between, so the viewer installs a synthesised cycle
    /// of legacy presets over it ([`EnvironmentState::apply`]) — exactly what an
    /// environment test must not have, because the grid's own sky would never
    /// reach the picture. (A region serving a cycle with more than one sky keeps
    /// it, pin or no pin; none of these fixtures does.)
    ///
    /// [`EnvironmentState::apply`]: sl_viewer_world_scene::environment::EnvironmentState
    day_position: Option<f32>,
    /// Render into an **off-screen primary window** of this physical size —
    /// the headless viewer's ([`WindowMode::Headless`]), synthetic input
    /// injector and all — rather than into a readback image, or `None` for the
    /// image.
    ///
    /// The image is the default because it is what every pixel test here was
    /// written against: one camera, one square frame. The window is the
    /// automation tier's rig ([[viewer-automation-offscreen-window-spike]]):
    /// every camera the viewer spawns keeps its `WindowRef::Primary` target, so
    /// the UI renders over the world, `bevy_picking` hits the UI the window's
    /// pointer is over, and every `Window::cursor_position()` reader (the GPU
    /// pick, the pie menus) sees the synthetic cursor.
    offscreen_window: Option<UVec2>,
    /// Where the automation executor also takes requests over a socket, as
    /// `--automation-socket` does; without one only the queue feeds it.
    automation_socket: Option<std::path::PathBuf>,
}

impl Default for HarnessOptions {
    fn default() -> Self {
        Self {
            imitates: sl_fake_grid::ImitatedGrid::default(),
            day_position: Some(DAY_POSITION),
            offscreen_window: None,
            automation_socket: None,
        }
    }
}

impl HarnessOptions {
    /// Render whatever environment the region serves, rather than a pinned day.
    fn following_the_region_environment() -> Self {
        Self {
            day_position: None,
            ..Self::default()
        }
    }

    /// Render into an off-screen primary window of `size` physical pixels,
    /// with synthetic input installed, rather than into the readback image.
    pub(crate) fn in_offscreen_window(size: UVec2) -> Self {
        Self {
            offscreen_window: Some(size),
            ..Self::default()
        }
    }

    /// Serve the automation protocol on a socket at `path` too.
    pub(crate) fn with_automation_socket(self, path: std::path::PathBuf) -> Self {
        Self {
            automation_socket: Some(path),
            ..self
        }
    }

    /// Run against a grid imitating `grid` rather than the default Second Life.
    fn imitating(grid: sl_fake_grid::ImitatedGrid) -> Self {
        Self {
            imitates: grid,
            ..Self::default()
        }
    }
}

/// The real viewer, logged into a real (loopback) grid, rendering to a texture
/// this reads back.
///
/// Owns everything with a lifetime: the tokio runtime the grid's tasks run on
/// must outlive the grid, the grid must outlive the app that is talking to it,
/// and the GPU lock must outlive the app that holds an adapter.
pub(crate) struct ViewerHarness {
    /// The tokio runtime hosting the grid's tasks (must outlive the grid).
    runtime: tokio::runtime::Runtime,
    /// The grid; dropping it shuts every session and socket down.
    grid: FakeGrid,
    /// The viewer app.
    app: App,
    /// The cell each rendered frame is read back into.
    captured: Captured,
    /// The size of the frames read back into [`captured`](Self::captured).
    frame_size: UVec2,
    /// The grid-side handle onto this agent's session, once logged in.
    agent: Option<FakeAgent>,
    /// Login notices, subscribed before the app starts.
    logins: tokio::sync::broadcast::Receiver<sl_fake_grid::LoginNotice>,
    /// Completed inter-region teleports, subscribed before the app starts.
    ///
    /// A teleport is **not** a login: the grid retires the source session and
    /// opens a destination one without any login of its own, so the login
    /// broadcast stays silent and only this names the session the agent now
    /// lives in.
    teleports: tokio::sync::broadcast::Receiver<sl_fake_grid::TeleportNotice>,
    /// Everything the rig logged at `WARN` or above, for a timeout report.
    ///
    /// Not asserted empty, unlike the readback tier's: a real session against a
    /// real grid legitimately warns (a retried fetch, an unimplemented cap),
    /// and a tier that failed on any of those would be a tier nobody runs.
    logs: LogCapture,
    /// Keeps the log capture installed for this harness's lifetime.
    _log_guard: DefaultGuard,
    /// Serialises this tier against the other GPU tiers in the same process.
    _gpu: MutexGuard<'static, ()>,
}

/// The most frames a dropped harness steps while it waits for its pipelines to
/// finish compiling — a cold shader cache takes a few hundred.
const DRAIN_FRAMES: u32 = 2000;

/// Let every pipeline the viewer queued finish compiling before anything is
/// dropped.
///
/// Bevy compiles pipelines as tasks on the **process-wide** task pool, and
/// those threads outlive the app. A test that ends while one is still inside
/// the Vulkan driver (a login it never waited to settle does exactly that)
/// returns, the process exits, and `exit` tears the driver's and the
/// validation layer's global state down under the compiling thread: a
/// `SIGSEGV` in `spvValidate` or an abort in `vvl::GetDeviceFromKey`, *after*
/// the test itself passed. Stepping until nothing is queued or compiling makes
/// the end of a test the end of its GPU work.
impl Drop for ViewerHarness {
    fn drop(&mut self) {
        let status = self.app.world().get_resource::<PipelineStatus>().cloned();
        let Some(status) = status else {
            return;
        };
        for _frame in 0..DRAIN_FRAMES {
            // Read after a frame, since the render world publishes the count
            // at the end of one.
            self.app.update();
            if status.waiting() == 0 {
                return;
            }
        }
        tracing::error!(
            "a dropped viewer harness still had {} pipeline(s) compiling after {DRAIN_FRAMES} \
             frames; the process may crash on exit",
            status.waiting()
        );
    }
}

impl ViewerHarness {
    /// Start a grid serving `fixture` on the stock region, and build (but do
    /// not step) a viewer logging into it.
    pub(crate) fn start(fixture: RegionFixture) -> Result<Self, TestError> {
        Self::start_in(vec![fixture.into_region(RegionConfig::default())])
    }

    /// [`start`](Self::start) against a grid imitating `grid` where the two
    /// live ones disagree, rather than the default Second Life.
    pub(crate) fn start_imitating(
        fixture: RegionFixture,
        grid: sl_fake_grid::ImitatedGrid,
    ) -> Result<Self, TestError> {
        Self::start_in_with(
            vec![fixture.into_region(RegionConfig::default())],
            HarnessOptions::imitating(grid),
        )
    }

    /// [`start`](Self::start) against a grid serving `regions`, the first of
    /// which the account starts in.
    ///
    /// The general form: a teleport needs a second region, and a region needs
    /// more than a fixture to describe (its name, its place on the grid, its
    /// water height).
    pub(crate) fn start_in(regions: Vec<RegionConfig>) -> Result<Self, TestError> {
        Self::start_in_with(regions, HarnessOptions::default())
    }

    /// [`start_in`](Self::start_in) with the render overrides `options` names.
    pub(crate) fn start_in_with(
        regions: Vec<RegionConfig>,
        options: HarnessOptions,
    ) -> Result<Self, TestError> {
        let _gpu = gpu_lock();
        let (logs, _log_guard) = capture_logs();
        let start_region = regions.first().ok_or("a grid needs at least one region")?;
        let start = StartLocation::region(
            start_region.name.clone(),
            sl_proto::RegionCoordinates::new(128.0, 128.0, 26.0),
        );
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;
        let mut builder = FakeGridBuilder::new()
            .account(AccountConfig::new(FIRST_NAME, LAST_NAME, PASSWORD))
            .imitates(options.imitates)
            // A long hold, so the CAPS long-poll is not a busy loop competing
            // with the render for this machine's cores.
            .event_queue_hold(Duration::from_secs(2));
        for region in regions {
            builder = builder.region(region);
        }
        let grid = runtime.block_on(builder.start())?;
        let logins = grid.logins();
        let teleports = grid.teleports();
        let params = LoginParams {
            login_uri: grid.login_uri(),
            request: LoginRequest::new(
                FIRST_NAME,
                LAST_NAME,
                PASSWORD,
                start,
                "sl-fake-grid-full-stack",
                "0.0",
            ),
        };
        let frame_size = options.offscreen_window.unwrap_or(UVec2::new(FRAME, FRAME));
        let (mut app, captured) = build_viewer_app(params, options)?;
        // `App::finish` / `cleanup` are what build the render app and publish
        // its `RenderDevice` into the main world; the plain `update` loop this
        // harness drives never calls them on its own, and without them Bevy's
        // own batching systems fail parameter validation on the very first
        // frame. If there is no adapter this is where it gives up, and the
        // no-adapter skip is decided later, by outcome, in `wait_quiet`.
        app.finish();
        app.cleanup();
        // Locators in this app (`click`, `hover`, `expect`) wait by the wall
        // clock, as every wait here does: a rendered frame costs real time,
        // and a frame count would expire early on a fast machine and late on
        // a loaded one.
        app.insert_resource(sl_viewer_automation::in_app::Options {
            label: "harness".to_owned(),
            deadline: sl_automation_proto::Deadline {
                frames: Some(u32::MAX),
                millis: Some(u64::try_from(WAIT.as_millis()).unwrap_or(u64::MAX)),
            },
        });
        Ok(Self {
            runtime,
            grid,
            app,
            captured,
            frame_size,
            agent: None,
            logins,
            teleports,
            logs,
            _log_guard,
            _gpu,
        })
    }

    /// Step frames until the session is in world: the circuit is up, the
    /// handshake is done, and the whole ground has arrived.
    ///
    /// Also picks up the grid-side [`FakeAgent`], which is what a test drives
    /// the other end of the conversation with.
    pub(crate) fn login(&mut self) -> Result<(), TestError> {
        let notice = self.run_until("the grid's login notice", |harness| {
            harness.logins.try_recv().ok()
        })?;
        self.agent = self.runtime.block_on(self.grid.agent(&notice));
        self.wait_event("RegionHandshakeComplete", |event| {
            matches!(event, SlSessionEvent::RegionHandshakeComplete).then_some(())
        })?;
        // The ground, all of it: a capture taken while patches are still
        // arriving shows holes where the terrain has not been built, and a
        // band classification would read one as sky.
        self.run_until("the region's whole ground", |harness| {
            let patches = harness
                .app
                .world()
                .resource::<Recorded>()
                .events
                .iter()
                .filter(|event| {
                    matches!(
                        event,
                        SlSessionEvent::TerrainPatch(patch)
                            if patch.layer == sl_proto::TerrainLayerType::Land
                    )
                })
                .count();
            (patches >= REGION_PATCHES).then_some(())
        })?;
        Ok(())
    }

    /// Step frames until `done` answers `Some`, or fail after [`WAIT`] with the
    /// recorded event tail and the logged warnings.
    ///
    /// The one waiting primitive: [`wait_event`](Self::wait_event) and
    /// [`wait_marker`](Self::wait_marker) are both written in terms of it.
    pub(crate) fn run_until<T>(
        &mut self,
        what: &str,
        mut done: impl FnMut(&mut Self) -> Option<T>,
    ) -> Result<T, TestError> {
        let deadline = Instant::now().checked_add(WAIT).ok_or("clock overflow")?;
        loop {
            self.app.update();
            if let Some(value) = done(self) {
                return Ok(value);
            }
            if Instant::now() >= deadline {
                return Err(self.timeout_report(what).into());
            }
            std::thread::sleep(FRAME_PAUSE);
        }
    }

    /// What a timeout has to say for itself: how much the scene still owes, the
    /// last events the session saw, and the last warnings it logged.
    ///
    /// All three, because they answer different questions — the outstanding
    /// count says whether the session is working or stuck, the events say how
    /// far it got, and the warnings often say why it got no further.
    fn timeout_report(&self, what: &str) -> String {
        timeout_report(&self.app, &self.logs, what)
    }

    /// Step frames until an event matching `pick` has been recorded.
    ///
    /// Over the whole recorded history, not just this frame's: an event a test
    /// is about to wait for may already have arrived while it was waiting for
    /// something else.
    pub(crate) fn wait_event<T>(
        &mut self,
        what: &str,
        mut pick: impl FnMut(&SlSessionEvent) -> Option<T>,
    ) -> Result<T, TestError> {
        self.run_until(what, |harness| {
            harness
                .app
                .world()
                .resource::<Recorded>()
                .events
                .iter()
                .find_map(&mut pick)
        })
    }

    /// Step frames until the grid's marker called `name` has reached the
    /// client.
    ///
    /// The way a test synchronises with grid-side work without sleeping: UDP
    /// delivery is ordered per circuit, so a marker sent after a `KillObject`
    /// arrives after it, and the client having seen the marker means it has
    /// seen the kill. See [`sl_fake_grid::marker`].
    pub(crate) fn wait_marker(&mut self, name: &str) -> Result<(), TestError> {
        let wanted = name.to_owned();
        self.wait_event(&format!("the `{name}` marker"), move |event| match event {
            SlSessionEvent::GenericMessage(generic) => {
                (sl_fake_grid::marker_name(generic).as_ref() == Some(&wanted)).then_some(())
            }
            _ => None,
        })
    }

    /// Step frames until the whole viewer is **quiet** — both halves of it.
    ///
    /// The *scene* is quiet when a region is up and every asset store has
    /// nothing in flight: the textures, meshes, wearables, animations and
    /// environment settings the arrival asked for have arrived and been built.
    /// The *render* is quiet when a frame has come back, no pipeline is queued
    /// or compiling, and every live reflection probe has captured.
    ///
    /// Both, and in that order, because they gate different things. A frame
    /// taken while a texture is still decoding shows an untextured face; a
    /// frame taken while a pipeline is still compiling shows nothing at all.
    ///
    /// Returns `false` when no frame ever came back, which means this machine
    /// has no usable GPU adapter and the caller should skip.
    pub(crate) fn wait_quiet(&mut self) -> Result<bool, TestError> {
        self.run_until("the scene's assets to arrive", |harness| {
            harness
                .app
                .world()
                .resource::<SceneWork>()
                .quiet
                .then_some(())
        })?;
        match settle(&mut self.app, &self.captured) {
            Ok(()) => Ok(true),
            Err(SettleError::NoAdapter) => Ok(false),
            Err(error) => Err(format!("the viewer never settled: {error}").into()),
        }
    }

    /// Settle the render and read the frame back.
    ///
    /// `None` on a machine with no GPU adapter — the caller logs and returns
    /// `Ok`, as every test in this tier does.
    pub(crate) fn capture(&mut self) -> Result<Option<Frame>, TestError> {
        if !self.wait_quiet()? {
            return Ok(None);
        }
        // A readback completes a frame or more after the render it belongs to,
        // so step past the settle before draining the slot: otherwise the frame
        // taken is the one rendered while the last pipeline was still compiling.
        for _frame in 0..HOLD_FRAMES {
            self.app.update();
        }
        let bytes = self
            .captured
            .take()
            .ok_or("the readback slot was empty after a settled render")?;
        Ok(Some(
            Frame::from_rgba8(bytes, self.frame_size.x, self.frame_size.y)
                .ok_or("the readback and the render target disagree about the frame size")?,
        ))
    }

    /// Take the **scene clock** over: from here on `Time` advances only by what
    /// [`capture_after`](Self::capture_after) asks for.
    ///
    /// The default is real time, because everything else this tier waits on
    /// runs on other threads and a frozen clock buys nothing. A test whose
    /// subject *is* time — an animation, a scroll, a fade — needs the opposite:
    /// two captures whose gap is a number it chose rather than however long a
    /// settle happened to take. A settle takes tens of frames, so "a second
    /// apart" measured in wall time is somewhere between half a motion and two
    /// of them, and a looping motion sampled a whole period apart is the same
    /// pose twice.
    ///
    /// Everything the network does keeps working: the client's socket and the
    /// grid's runtime are their own threads, and this only changes what Bevy's
    /// `Time` reports.
    pub(crate) fn hold_clock(&mut self) {
        self.app
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                Duration::ZERO,
            ));
    }

    /// Advance the held scene clock by `seconds` and capture the frame rendered
    /// at that time, with the clock held again for the settle.
    ///
    /// The full-stack twin of the readback rig's `frame_at`, and it must be
    /// preceded by [`hold_clock`](Self::hold_clock) — against a running clock
    /// the advance would be an offset on top of however much real time had
    /// already passed, which is the very thing this exists to remove.
    pub(crate) fn capture_after(&mut self, seconds: f32) -> Result<Option<Frame>, TestError> {
        self.app
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                STEP_DURATION,
            ));
        for _frame in 0..frames_for(seconds) {
            self.app.update();
        }
        self.hold_clock();
        self.capture()
    }

    /// Write a viewer setting, as the preferences UI this tier leaves out would.
    ///
    /// The A/B half of a text or overlay check: a subject that is drawn *and*
    /// that stops being drawn when its setting is turned off is a subject the
    /// renderer is really putting there, where "some pixels above the head
    /// differ from the sky" alone is not.
    pub(crate) fn set_setting(&mut self, name: &str, value: sl_settings::SettingValue) {
        self.app
            .world_mut()
            .resource_mut::<crate::settings::ViewerSettings>()
            .set(sl_settings::Scope::Global, name, value);
    }

    /// Where `points` (in **Second Life region-local metres**, the frame the
    /// grid speaks) land on the frame, projected through the very camera that
    /// drew it.
    ///
    /// Region-local rather than Bevy world space because everything a test
    /// knows a position of — a fixture's row slot, the stock box — is stated in
    /// region metres by the grid. The scene origin is the region the session is
    /// rooted in, so the conversion is the plain axis map.
    pub(crate) fn project(&mut self, points: &[sl_proto::Vector]) -> Projected {
        let bevy: Vec<Vec3> = points
            .iter()
            .map(sl_viewer_kit::coords::sl_to_bevy_vec)
            .collect();
        let mut cameras = self
            .app
            .world_mut()
            .query_filtered::<(&Camera, &GlobalTransform), With<ViewerCamera>>();
        cameras
            .single(self.app.world())
            .map(|(camera, transform)| {
                Projected(
                    bevy.iter()
                        .map(|point| camera.world_to_viewport(transform, *point).ok())
                        .collect(),
                )
            })
            .unwrap_or_default()
    }

    /// Where `points` land on the frame, given in **Bevy world space** — for
    /// asking where the viewer actually drew something, rather than where the
    /// grid said it was.
    ///
    /// [`project`](Self::project) is the same question asked in the grid's
    /// frame; this one takes a `GlobalTransform`'s translation straight from
    /// the entity that was rendered, which is the only way to see a body placed
    /// by something other than its own region-space position — a rider on a
    /// seat, most of all.
    pub(crate) fn project_world(&mut self, points: &[Vec3]) -> Projected {
        let mut cameras = self
            .app
            .world_mut()
            .query_filtered::<(&Camera, &GlobalTransform), With<ViewerCamera>>();
        cameras
            .single(self.app.world())
            .map(|(camera, transform)| {
                Projected(
                    points
                        .iter()
                        .map(|point| camera.world_to_viewport(transform, *point).ok())
                        .collect(),
                )
            })
            .unwrap_or_default()
    }

    /// Place the camera at `eye` looking at `target`, both in Second Life
    /// region-local metres.
    ///
    /// A flycam pose, so nothing moves it afterwards: the third-person camera
    /// follows the avatar and would frame whatever the avatar happened to be
    /// doing, which is not a framing a test can state.
    pub(crate) fn look_from(&mut self, eye: sl_proto::Vector, target: sl_proto::Vector) {
        let eye = sl_viewer_kit::coords::sl_to_bevy_vec(&eye);
        let target = sl_viewer_kit::coords::sl_to_bevy_vec(&target);
        *self.app.world_mut().resource_mut::<CameraMode>() = CameraMode::Flycam;
        let mut cameras = self
            .app
            .world_mut()
            .query_filtered::<&mut Transform, With<ViewerCamera>>();
        for mut transform in cameras.iter_mut(self.app.world_mut()) {
            *transform = Transform::from_translation(eye).looking_at(target, Vec3::Y);
        }
    }

    /// Run `future` on the harness's runtime — how a test drives the **grid**
    /// side of the conversation.
    ///
    /// Blocking is safe here and only here: everything a test asks the grid to
    /// do this way is local work on an already-running session, so it resolves
    /// without needing the viewer to step a frame. Anything that waits on the
    /// client (a teleport) goes through the client's own command path instead.
    pub(crate) fn grid<F: Future>(&self, future: F) -> F::Output {
        self.runtime.block_on(future)
    }

    /// Click the one UI node `locator` names once it is actionable, through
    /// the viewer's own executor — the end-to-end tier's click, in this app.
    pub(crate) fn click(
        &mut self,
        locator: &sl_automation_proto::Locator,
    ) -> Result<sl_automation_proto::UiNode, TestError> {
        Ok(sl_viewer_automation::in_app::click(&mut self.app, locator)?)
    }

    /// Rest the pointer on the one UI node `locator` names.
    pub(crate) fn hover(
        &mut self,
        locator: &sl_automation_proto::Locator,
    ) -> Result<sl_automation_proto::UiNode, TestError> {
        Ok(sl_viewer_automation::in_app::hover(&mut self.app, locator)?)
    }

    /// Step frames until the UI nodes `locator` names satisfy `condition`.
    pub(crate) fn expect(
        &mut self,
        locator: &sl_automation_proto::Locator,
        condition: sl_automation_proto::WaitCondition,
    ) -> Result<Vec<sl_automation_proto::UiNode>, TestError> {
        Ok(sl_viewer_automation::in_app::expect(
            &mut self.app,
            locator,
            condition,
        )?)
    }

    /// The viewer's world, mutably, for a query a read-only handle cannot run.
    pub(crate) fn app_world_mut(&mut self) -> &mut World {
        self.app.world_mut()
    }

    /// The viewer's world, for a claim about ECS state rather than pixels.
    ///
    /// Some of what this tier proves is not visible: that a mesh asset decoded,
    /// that a capability was announced. Those are read here, beside the picture
    /// they explain, rather than in a tier that could not also look at it.
    pub(crate) fn world(&self) -> &World {
        self.app.world()
    }

    /// The handle of the grid region called `name`, for an assertion about
    /// which region a streamed object or patch came from.
    pub(crate) fn region_handle(&self, name: &str) -> Option<sl_proto::RegionHandle> {
        self.grid.region_handle(name)
    }

    /// The grid-side handle onto this session, after [`login`](Self::login).
    pub(crate) fn agent(&self) -> Result<FakeAgent, TestError> {
        self.agent
            .clone()
            .ok_or_else(|| "the harness has not logged in yet".into())
    }

    /// Send a marker from the grid, named `name`.
    ///
    /// The send half of [`wait_marker`](Self::wait_marker): a test calls this
    /// after the grid-side work it wants to wait for, then waits for the name.
    pub(crate) fn mark(&self, name: &str) -> Result<(), TestError> {
        let agent = self.agent()?;
        let now = agent.now();
        self.grid(
            agent.with_sim(|sim| sim.send_generic_message(&sl_fake_grid::marker(name), now)),
        )?;
        Ok(())
    }

    /// Write a command into the plugin's outbound stream.
    pub(crate) fn command(&mut self, command: Command) {
        self.app.world_mut().write_message(SlCommand(command));
    }

    /// Say `line` on the public channel.
    ///
    /// A **cue**, more than a chat test: a scripted timeline waits on
    /// [`At::OnEvent`](sl_fake_grid::At::OnEvent), and a line the viewer says is
    /// the one grid-side event a rendering test can raise at the exact moment
    /// it is ready — after its "before" capture, rather than a plausible number
    /// of milliseconds after the arrival.
    pub(crate) fn say(&mut self, line: &str) {
        self.command(Command::Chat {
            message: line.to_owned(),
            chat_type: sl_proto::ChatType::Normal,
            channel: sl_proto::ChatChannel(0),
        });
    }

    /// Teleport the avatar to `region_name` at `position`, and wait until the
    /// destination region's ground has arrived.
    ///
    /// The client's own path (a `Teleport` command), not the grid's lure
    /// helper: what this tier exists to exercise is the viewer, and a teleport
    /// is one of the few things that replaces the whole scene.
    pub(crate) fn teleport_to(
        &mut self,
        region_name: &str,
        position: sl_proto::RegionCoordinates,
    ) -> Result<(), TestError> {
        let handle = self
            .grid
            .region_handle(region_name)
            .ok_or_else(|| format!("the grid serves no region called {region_name:?}"))?;
        let before = self
            .app
            .world()
            .resource::<Recorded>()
            .events
            .len()
            .saturating_sub(1);
        self.command(Command::Teleport {
            region_handle: handle,
            position,
            look_at: sl_proto::Vector {
                x: 1.0,
                y: 0.0,
                z: 0.0,
            },
        });
        // From the command onward only: an earlier `RegionChanged` (the login's
        // own arrival) would answer this instantly.
        self.run_until(&format!("the arrival in {region_name}"), |harness| {
            harness
                .app
                .world()
                .resource::<Recorded>()
                .events
                .iter()
                .skip(before)
                .any(|event| {
                    matches!(
                        event,
                        SlSessionEvent::RegionChanged { region_handle, .. }
                            if *region_handle == handle
                    )
                })
                .then_some(())
        })?;
        // The destination's ground streams after the arrival, patch by patch,
        // exactly as the login's did.
        self.run_until("the destination region's ground", |harness| {
            let patches = harness
                .app
                .world()
                .resource::<Recorded>()
                .events
                .iter()
                .skip(before)
                .filter(|event| {
                    matches!(
                        event,
                        SlSessionEvent::TerrainPatch(patch)
                            if patch.layer == sl_proto::TerrainLayerType::Land
                                && patch.region_handle == handle
                    )
                })
                .count();
            (patches >= REGION_PATCHES).then_some(())
        })?;
        // The grid hands a teleported agent a fresh session and retires the old
        // one, so a test driving the grid afterwards must have the new handle.
        // It comes off the teleport broadcast, not the login one: nothing logs
        // in during a teleport.
        let destination = self.run_until("the destination session", |harness| {
            let notice = harness.teleports.try_recv().ok()?;
            harness
                .runtime
                .block_on(harness.grid.agent_by_seq(notice.to_seq))
        })?;
        self.agent = Some(destination);
        Ok(())
    }

    /// Walk the avatar over the border into `region_name`, landing at
    /// `position`, and wait until the client is rooted there.
    ///
    /// The grid's path, not the client's: a crossing is something a simulator
    /// decides, and the fake grid — which simulates no movement — is told to
    /// decide it ([`sl_fake_grid::FakeGrid::cross_agent`]). Unlike
    /// [`teleport_to`](Self::teleport_to) nothing is waited for afterwards
    /// except the arrival itself: the destination's ground was streamed to the
    /// child circuit long before, which is the property this exists to test.
    ///
    /// The grid future is stepped *between viewer frames* rather than blocked
    /// on. The crossing waits for the client's `CompleteAgentMovement`, and the
    /// client only sends one when the app steps a frame, so
    /// [`grid`](Self::grid) — which blocks the whole thread — would deadlock
    /// the two halves against each other.
    pub(crate) fn cross_to(
        &mut self,
        region_name: &str,
        position: sl_proto::RegionCoordinates,
    ) -> Result<(), TestError> {
        self.cross(region_name, position, None)
    }

    /// [`cross_to`](Self::cross_to) riding a vehicle, which the grid hands
    /// over in its imitated grid's order
    /// ([`sl_fake_grid::FakeGrid::cross_vehicle`]).
    pub(crate) fn ride_to(
        &mut self,
        region_name: &str,
        position: sl_proto::RegionCoordinates,
        ridden: sl_fake_grid::RiddenCrossing,
    ) -> Result<(), TestError> {
        self.cross(region_name, position, Some(ridden))
    }

    /// The body of [`cross_to`](Self::cross_to) and
    /// [`ride_to`](Self::ride_to).
    fn cross(
        &mut self,
        region_name: &str,
        position: sl_proto::RegionCoordinates,
        ridden: Option<sl_fake_grid::RiddenCrossing>,
    ) -> Result<(), TestError> {
        let handle = self
            .grid
            .region_handle(region_name)
            .ok_or_else(|| format!("the grid serves no region called {region_name:?}"))?;
        let before = self
            .app
            .world()
            .resource::<Recorded>()
            .events
            .len()
            .saturating_sub(1);
        let agent = self.agent()?;
        let deadline = Instant::now().checked_add(WAIT).ok_or("clock overflow")?;
        // A block, so the future borrowing `self.grid` is dropped before the
        // wait below borrows `self` whole; destructured inside it, so the
        // borrow checker sees the future, the app and the log capture as the
        // disjoint fields they are.
        let destination = {
            let Self {
                runtime,
                grid,
                app,
                logs,
                ..
            } = self;
            // Placed, not walking: the fake grid runs no physics, so there
            // is no momentum to carry over the border.
            let still = sl_proto::Vector {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            };
            let mut crossing: std::pin::Pin<
                Box<
                    dyn std::future::Future<
                            Output = Result<sl_fake_grid::FakeAgent, sl_fake_grid::Error>,
                        > + '_,
                >,
            > = match ridden {
                Some(ridden) => {
                    Box::pin(grid.cross_vehicle(&agent, region_name, position, still, ridden))
                }
                None => Box::pin(grid.cross_agent(&agent, region_name, position, still)),
            };
            loop {
                app.update();
                // The timeout is built *inside* `block_on`: `tokio::time::timeout`
                // arms a timer against the ambient runtime, and constructing it in
                // the argument position — outside the runtime — panics with "there
                // is no reactor running".
                let slice = runtime
                    .block_on(async { tokio::time::timeout(FRAME_PAUSE, &mut crossing).await });
                match slice {
                    Ok(result) => break result?,
                    Err(_still_going) => {}
                }
                if Instant::now() >= deadline {
                    let what = format!("the grid to hand the agent over to {region_name}");
                    return Err(timeout_report(app, logs, &what).into());
                }
            }
        };
        self.agent = Some(destination);
        // The client's own account of the handover: a `RegionChanged` naming
        // the destination that did **not** reset the world.
        self.run_until(&format!("the arrival in {region_name}"), |harness| {
            harness
                .app
                .world()
                .resource::<Recorded>()
                .events
                .iter()
                .skip(before)
                .any(|event| {
                    matches!(
                        event,
                        SlSessionEvent::RegionChanged { region_handle, world_reset: false, .. }
                            if *region_handle == handle
                    )
                })
                .then_some(())
        })
    }

    /// Step frames until the neighbouring region called `name` has finished
    /// streaming its scene to its child circuit
    /// ([`sl_fake_grid::neighbour_marker`]).
    pub(crate) fn wait_neighbour(&mut self, name: &str) -> Result<(), TestError> {
        let wanted = name.to_owned();
        self.wait_event(&format!("the neighbour {name}"), move |event| match event {
            SlSessionEvent::GenericMessage(generic) => {
                (sl_fake_grid::neighbour_marker_region(generic).as_ref() == Some(&wanted))
                    .then_some(())
            }
            _ => None,
        })
    }

    /// Log out cleanly and wait for the client to say so.
    pub(crate) fn logout(&mut self) -> Result<(), TestError> {
        self.command(Command::Logout);
        self.wait_event("LoggedOut", |event| {
            matches!(event, SlSessionEvent::LoggedOut).then_some(())
        })
    }
}

/// What a timeout has to say for itself, from the two fields that know: how
/// much the scene still owes and how far the session got ([`Recorded`],
/// [`SceneWork`]), and what it warned about on the way ([`LogCapture`]).
///
/// A free function rather than only a method because
/// [`ViewerHarness::cross_to`] holds a future borrowing one field of the
/// harness while it needs a report out of two others.
fn timeout_report(app: &App, logs: &LogCapture, what: &str) -> String {
    let outstanding = app.world().resource::<SceneWork>().outstanding;
    let events: Vec<String> = app
        .world()
        .resource::<Recorded>()
        .events
        .iter()
        .rev()
        .take(12)
        .map(|event| format!("{event:?}").chars().take(160).collect::<String>())
        .collect();
    let warnings: Vec<String> = logs.events().into_iter().rev().take(8).collect();
    format!(
        "timed out waiting for {what}\n  outstanding asset work: {outstanding}\n  last events: \
         {events:#?}\n  last warnings: {warnings:#?}"
    )
}

/// Build the headless viewer: the whole viewer through
/// [`ViewerAppBuilder`], windowless and with nothing on disk, plus the
/// readback base and the viewer's own camera retargeted into the texture this
/// reads back.
///
/// # Errors
///
/// Whatever [`ViewerAppBuilder::build`] refuses; with no capture directory
/// that is nothing today.
fn build_viewer_app(
    params: LoginParams,
    options: HarnessOptions,
) -> Result<(App, Captured), TestError> {
    // The viewer the user runs, through the one assembly the binary uses, with
    // what a test has no business touching turned off: no window (this harness
    // steps `update` itself and renders into its readback target), nothing read
    // from or written to the developer's directories, no speakers, no Chromium
    // or GStreamer (a process tree and a pipeline nothing here looks at) — and
    // the render overrides **stated** rather than read from the
    // environment: a developer with `SL_VIEWER_DISABLE_GLOW` exported in their
    // shell must not get a different answer from CI. The day is pinned so the
    // sky is the same one in every run.
    //
    // The media plugins are still in, engines off: that is enough for the half
    // of the media path this tier is for — the object update's `MediaURL`
    // version triggering a `RequestObjectMedia`, the capability's reply, and
    // the per-face `MediaEntry` set reaching `MediaData`. The other half, a live
    // surface's placeholder and its first paint, needs a browser process.
    let mut app_options = ViewerAppOptions::new(params);
    // Headless, the builder's off-screen window, when the test asked for one;
    // otherwise no window at all, and the camera retargeted into a readback
    // image below.
    app_options.window = options
        .offscreen_window
        .map_or(WindowMode::Windowless, |size| WindowMode::Headless {
            size,
            watch: false,
            render_thread: false,
        });
    app_options.storage = Storage::Ephemeral;
    app_options.audio_device = false;
    app_options.media = MediaRuntime::OFF;
    app_options.render_overrides = Some(crate::render_overrides::RenderOverrides {
        day_position: options.day_position,
        ..crate::render_overrides::RenderOverrides::default()
    });
    app_options.avatar_overrides = Some(crate::avatar_overrides::AvatarOverrides::default());
    // The login-time chat history fetch is not what any test here is about,
    // and the fake grid does not serve the capability.
    app_options.content.fetch_server_chat_history = false;
    // The automation executor, and with it the state probes' recorders — the
    // event log, the screenshot store and the render-settle cell this
    // harness's own settle waits on.
    app_options.automation = options
        .automation_socket
        .clone()
        .map_or(crate::assembly::Automation::InProcess, |path| {
            crate::assembly::Automation::Socket(path)
        });
    let mut app = ViewerAppBuilder::from_options(app_options)
        .build()?
        .into_app();
    app.init_resource::<Recorded>()
        .init_resource::<SceneWork>()
        .init_resource::<Captured>()
        // After the plugin's `(drive, maintain_world)` chain, so a frame's world
        // state and its events are observed together.
        .add_systems(PostUpdate, (record, drain_capabilities, note_scene_work));

    let captured = app.world().resource::<Captured>().clone();

    if options.offscreen_window.is_some() {
        // The builder spawned the off-screen window and installed the input
        // injector; what is this harness's own is reading every frame back.
        // After the automation executor, which takes its own screenshots of
        // the same window: see `screenshot_the_window` for why the two must
        // not both ask in one frame.
        app.add_systems(
            Last,
            screenshot_the_window.after(sl_viewer_automation::AutomationSystems::Execute),
        );
        return Ok((app, captured));
    }

    // The render target: an ordinary image, plus `COPY_SRC` so the readback can
    // lift it back off the GPU.
    let mut target = Image::new_target_texture(FRAME, FRAME, TextureFormat::Rgba8UnormSrgb, None);
    target.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    let target = app.world_mut().resource_mut::<Assets<Image>>().add(target);

    let readback_target = target.clone();
    app.add_systems(
        Startup,
        (move |mut commands: Commands, camera: Single<Entity, With<ViewerCamera>>| {
            // The viewer's own camera — its exposure, its HDR target, the
            // `ViewerCamera` marker every world phase reads — aimed into the
            // readback target instead of at a window that does not exist. Its
            // pose is provisional; each test frames its own subject with
            // `look_from`.
            commands.entity(*camera).insert((
                RenderTarget::Image(readback_target.clone().into()),
                Name::new("full-stack-camera"),
            ));
            // The observer is attached to **this** readback entity rather than
            // registered globally. The full viewer has other readbacks running —
            // the GPU pick lifts its ID buffer back the same way, and the GPU
            // avatar pipeline its palettes — and a global `On<ReadbackComplete>`
            // would drain whichever fired last into the frame slot. The symptom is
            // not subtle but it is misleading: the buffer is the wrong length for
            // a 256² frame and the capture reads as "the readback and the render
            // target disagree about the frame size".
            commands
                .spawn(Readback::texture(readback_target.clone()))
                .observe(
                    move |readback: On<ReadbackComplete>, captured: Res<Captured>| {
                        captured.set(readback.data.clone());
                    },
                );
        })
        // After the builder's `setup_scene` has spawned the camera, and its
        // commands have been applied.
        .after(crate::assembly::setup_scene),
    );

    Ok((app, captured))
}

/// Ask for a screenshot of the primary window, landing in [`Captured`] —
/// unless another screenshot of the window is still waiting for its frame.
///
/// A screenshot per frame rather than a `Readback`: a window's texture is not
/// an `Image` asset a readback could name, and a screenshot of a window is
/// Bevy's own way to read one.
///
/// Bevy captures one screenshot per render target per frame and **despawns**
/// any other asking for the same target that frame, with only a log warning.
/// The automation executor asks for the same window when a test takes a
/// screenshot, so this harness's per-frame request used to race it: which of
/// the two Bevy kept depended on the order the two `Last` systems happened to
/// run in, and when this one won every frame, the executor's screenshot never
/// arrived (any new `Last` system could flip it). Ordered after the executor
/// and standing aside while its request is pending, the harness skips a frame
/// of its own instead.
fn screenshot_the_window(
    mut commands: Commands,
    pending: Query<
        (),
        (
            With<bevy::render::view::screenshot::Screenshot>,
            Without<bevy::render::view::screenshot::Captured>,
        ),
    >,
) {
    if !pending.is_empty() {
        return;
    }
    commands
        .spawn(bevy::render::view::screenshot::Screenshot::primary_window())
        .observe(
            |shot: On<bevy::render::view::screenshot::ScreenshotCaptured>,
             captured: Res<Captured>| {
                if let Some(data) = &shot.image.data {
                    captured.set(data.clone());
                }
            },
        );
}

#[cfg(test)]
mod tests {
    mod crowd;

    use super::{
        Duration, FRAME, HarnessOptions, Recorded, SceneWork, ViewerHarness, stock_fixture,
    };

    use bevy::prelude::*;
    use sl_fake_grid::RegionConfig;
    use sl_fake_grid::fixtures::border::BorderSide;
    use sl_fake_grid::fixtures::catalogue::{CatalogueEntry, MESH_ASSET, ROW_Y, entry};
    use sl_proto::Vector;

    use crate::pixel_oracle::{
        Frame, Marker, Silhouette, band_mean, centroid, coverage, differing_pixels, health,
        luminance, pixels_differ,
    };
    use crate::render_readback::Projected;
    use crate::render_test::TestError;
    use crate::world_api::{CameraMode, ViewerCamera};

    /// How far south of a catalogue subject its camera stands, in metres.
    ///
    /// Close enough that a 1 m prim covers a few hundred pixels of a 256²
    /// frame, far enough that the neighbours 4 m to either side fall outside
    /// the 60° frame.
    const SUBJECT_DISTANCE: f32 = 6.0;

    /// The height a subject's camera stands at: the catalogue's ground.
    ///
    /// At ground level, aiming *up* past the subject, everything behind it is
    /// sky — so a disc taken on the subject is the subject against the sky and
    /// nothing else. The row's prims rest with their bottom faces on this
    /// plane, so the whole of one stands above the horizon.
    const SUBJECT_EYE_Z: f32 = 25.0;

    /// How far above the subject its camera aims, in metres: enough to put the
    /// horizon below the bottom of the subject.
    const SUBJECT_LOOK_UP: f32 = 1.0;

    /// A band mean darker than this in every channel is black, and a black band
    /// is one where nothing was drawn at all.
    const NOT_BLACK: f32 = 1.0 / 255.0;

    /// How much of its own disc a checkered face must paint in each of its two
    /// colours before the checker counts as having arrived.
    ///
    /// A quarter rather than a half: the disc is a circle inscribed in a square
    /// face seen at an angle, the checker's cells fall where they fall, and
    /// shading darkens the faces turned away from the sun.
    const CHECKER_SHARE: f32 = 0.15;

    /// How much of a killed subject's disc may still carry one of its colours.
    ///
    /// Not zero: the disc is the subject's *bounding* circle, so its corners
    /// were never the subject and whatever is behind it is free to be any
    /// colour it likes.
    const KILLED_SHARE: f32 = 0.02;

    /// A sampled pixel with its alpha discarded.
    ///
    /// **The alpha of this viewer's composited frame is the glow mask, not
    /// opacity** — the same channel `screenshot.rs` drops before it writes a
    /// PNG. Two bands that carry the same colour and a different glow are not
    /// two different things to look at, so every comparison here is made on
    /// colour alone.
    fn colour(pixel: Vec4) -> Vec4 {
        Vec4::new(pixel.x, pixel.y, pixel.z, 0.0)
    }

    /// Log the skip a machine with no GPU adapter takes, in the one wording the
    /// whole tier uses.
    fn no_adapter(what: &str) {
        warn!("skipping {what}: no frame came back, so this machine has no usable GPU adapter");
    }

    /// Frame `subject` against the sky and return the disc its 1 m body covers.
    ///
    /// The disc is derived by projecting the subject's centre and a point on
    /// its body through the very camera that drew the frame, rather than
    /// computed from the field of view by hand — a hand-computed disc is how a
    /// pixel check ends up measuring the background.
    fn frame_subject(
        harness: &mut ViewerHarness,
        subject: &CatalogueEntry,
    ) -> Result<Option<(Frame, Silhouette)>, TestError> {
        frame_the_subject(harness, subject);
        let Some(frame) = harness.capture()? else {
            return Ok(None);
        };
        let disc = subject_disc(harness, subject)?;
        Ok(Some((frame, disc)))
    }

    /// The aiming half of [`frame_subject`], for a test that captures its own
    /// frames (a held clock, an A/B toggle) rather than taking the one
    /// [`frame_subject`] hands back.
    fn frame_the_subject(harness: &mut ViewerHarness, subject: &CatalogueEntry) {
        let at = subject.position();
        harness.look_from(
            Vector {
                x: at.x,
                y: at.y - SUBJECT_DISTANCE,
                z: SUBJECT_EYE_Z,
            },
            Vector {
                x: at.x,
                y: at.y,
                z: at.z + SUBJECT_LOOK_UP,
            },
        );
    }

    /// The disc a catalogue subject's own body covers, projected through the
    /// camera that drew the current frame.
    fn subject_disc(
        harness: &mut ViewerHarness,
        subject: &CatalogueEntry,
    ) -> Result<Silhouette, TestError> {
        disc_at(harness, &subject.position(), SUBJECT_DISC)
    }

    /// The radius, in metres, of the disc taken on a one-metre catalogue prim:
    /// inscribed in its body rather than bounding it, so the disc is the prim
    /// and not the sky around its corners.
    const SUBJECT_DISC: f32 = 0.35;

    /// The disc a projected (centre, edge) pair describes.
    fn disc_from(projected: &Projected) -> Result<Silhouette, TestError> {
        let (centre, edge) = projected.get(0).zip(projected.get(1)).ok_or(
            "the subject did not project onto the frame — the camera is not looking at it",
        )?;
        // Component by component: the workspace's `arithmetic_side_effects`
        // lint bans the overloaded `Vec2` operator, as the readback rig's own
        // silhouette maths already works around.
        let radius = Vec2::new(edge.x - centre.x, edge.y - centre.y).length();
        if radius < 4.0 {
            return Err(format!(
                "the subject covers only {radius} px of the frame — too few to decide anything \
                 about"
            )
            .into());
        }
        Ok(Silhouette { centre, radius })
    }

    /// Queue `action` on the viewer's synthetic input and step frames until it
    /// has been applied.
    fn perform(
        harness: &mut ViewerHarness,
        action: sl_viewer_ui_core::synthetic_input::InputAction,
    ) -> Result<(), TestError> {
        use sl_viewer_ui_core::synthetic_input::{ActionStatus, SyntheticInput};
        let id = harness
            .app_world_mut()
            .resource_mut::<SyntheticInput>()
            .enqueue(action);
        harness.run_until("the synthetic input to be applied", |harness| {
            matches!(
                harness.world().resource::<SyntheticInput>().status(id),
                ActionStatus::Done { .. }
            )
            .then_some(())
        })
    }

    /// Whether any pie menu is open.
    fn a_pie_is_open(harness: &mut ViewerHarness) -> bool {
        let world = harness.app_world_mut();
        world
            .query::<&crate::pie_menu::PieMenu>()
            .iter(world)
            .next()
            .is_some()
    }

    /// The singleton floater `id`'s laid-out box, as its (min, max) corners in
    /// physical pixels of the frame.
    fn floater_rect(harness: &mut ViewerHarness, id: &str) -> Result<(Vec2, Vec2), TestError> {
        let world = harness.app_world_mut();
        let (size, centre) = world
            .query::<(
                &crate::floater::Floater,
                &bevy::ui::ComputedNode,
                &bevy::ui::UiGlobalTransform,
            )>()
            .iter(world)
            .find(|(floater, _, _)| floater.id == id)
            .map(|(_, node, transform)| (node.size(), transform.translation))
            .ok_or_else(|| format!("no `{id}` floater"))?;
        let half = Vec2::new(size.x / 2.0, size.y / 2.0);
        Ok((
            Vec2::new(centre.x - half.x, centre.y - half.y),
            Vec2::new(centre.x + half.x, centre.y + half.y),
        ))
    }

    /// How many pixels differ between `a` and `b` inside the rectangle `rect`
    /// (min and max corners, pixels), and how many outside it.
    fn differing_inside_and_outside(a: &Frame, b: &Frame, rect: (Vec2, Vec2)) -> (u32, u32) {
        let (mut inside, mut outside) = (0_u32, 0_u32);
        let size = a.size();
        for y in 0..size.y {
            for x in 0..size.x {
                let (Some(one), Some(other)) = (a.pixel(x, y), b.pixel(x, y)) else {
                    continue;
                };
                if !pixels_differ(one, other) {
                    continue;
                }
                let point = Vec2::new(
                    crate::pixel_oracle::f32_from_u32(x),
                    crate::pixel_oracle::f32_from_u32(y),
                );
                if point.cmpge(rect.0).all() && point.cmplt(rect.1).all() {
                    inside = inside.saturating_add(1);
                } else {
                    outside = outside.saturating_add(1);
                }
            }
        }
        (inside, outside)
    }

    /// **An off-screen window renders the UI over the world, takes a synthetic
    /// click on a UI button, and a synthetic right-click GPU-picks a prim** —
    /// the prototype of [[viewer-automation-offscreen-window-spike]].
    ///
    /// Before the fork's `OffscreenWindow`, a windowless viewer could do one
    /// or the other: render into an image (which the window's pointer never
    /// hits, so nothing could be clicked) or pick against a surfaceless window
    /// (which renders nothing). Here every camera keeps its window target and
    /// the window has no OS window behind it, so all three are one run:
    ///
    /// 1. a right-click over the stock box goes through `Window::cursor_position`
    ///    into the GPU ID-buffer pick, whose readback resolves to the box and
    ///    opens the object pie on it;
    /// 2. the locator engine finds the toolbar's Inventory button, judges it
    ///    actionable (its "receives events" check is a `bevy_picking` hit test
    ///    against the window's UI camera), and a synthetic click opens the
    ///    floater;
    /// 3. the floater is drawn: the frame after differs from the frame before
    ///    over the floater's own laid-out box.
    #[test]
    fn an_offscreen_window_renders_the_ui_and_takes_clicks_and_picks() -> Result<(), TestError> {
        use sl_automation_proto::{Locator, WaitCondition};
        use sl_viewer_ui_core::synthetic_input::InputAction;

        let mut harness = ViewerHarness::start_in_with(
            vec![stock_fixture().into_region(RegionConfig::default())],
            HarnessOptions::in_offscreen_window(UVec2::new(1280, 720)),
        )?;
        harness.login()?;
        let at = sl_fake_grid::scenario::STOCK_SCRIPTED_OBJECT_POSITION;
        // From the east, looking back west: the avatar arrives at the region
        // centre, 4 m west of the box, so from the west it would stand between
        // the camera and the box and take the pick.
        let eye = Vector {
            x: at.x + 4.0,
            y: at.y,
            z: at.z + 1.0,
        };
        harness.look_from(eye.clone(), at.clone());
        let Some(first) = harness.capture()? else {
            no_adapter("the off-screen window check");
            return Ok(());
        };
        let frame_health = health(&first);
        assert!(
            !frame_health.all_black && !frame_health.all_transparent,
            "the off-screen window drew nothing: {frame_health:?}"
        );

        // 1. The GPU pick: a right-click over the box opens its pie.
        let aim = harness
            .project(core::slice::from_ref(&at))
            .get(0)
            .ok_or("the stock box is not in front of the camera")?;
        perform(&mut harness, InputAction::click(aim, MouseButton::Right))?;
        harness.run_until("the object pie on the stock box", |harness| {
            let picked = harness
                .world()
                .resource::<crate::object_menu::ObjectMenuTarget>()
                .hit
                .as_ref()
                .map(|hit| hit.summary.picked_full);
            (picked == Some(sl_fake_grid::scenario::stock_scripted_object())
                && a_pie_is_open(harness))
            .then_some(())
        })?;
        perform(
            &mut harness,
            InputAction::tap(KeyCode::Escape, bevy::input::keyboard::Key::Escape),
        )?;
        harness.run_until("the pie to close", |harness| {
            (!a_pie_is_open(harness)).then_some(())
        })?;

        // 2. The UI click, aimed by the locator engine. The pose again first:
        // the Escape that closed the pie also left flycam, and a frame pair
        // whose camera moved differs everywhere, floater or no floater.
        // Not open before anything asked for it.
        let inventory = Locator::test_id("floater:inventory");
        let _closed = harness.expect(&inventory, WaitCondition::Hidden)?;
        harness.look_from(eye, at);
        let button = Locator::test_id("bottom-toolbar-button:toggle-inventory");
        // The pointer onto the button before the "before" frame, so that frame
        // does not carry the hover tooltip the box raised under the pointer.
        let _hovered = harness.hover(&button)?;
        let Some(before) = harness.capture()? else {
            no_adapter("the off-screen window check");
            return Ok(());
        };
        let _clicked = harness.click(&button)?;
        let _open = harness.expect(&inventory, WaitCondition::Visible)?;

        // 3. …and it is drawn into the window: the frame changed over the
        // floater's own box, and hardly anywhere else.
        let Some(after) = harness.capture()? else {
            no_adapter("the off-screen window check");
            return Ok(());
        };
        let rect = floater_rect(&mut harness, "inventory")?;
        drop(harness);
        let (inside, outside) = differing_inside_and_outside(&before, &after, rect);
        let area = (rect.1.x - rect.0.x) * (rect.1.y - rect.0.y);
        assert!(
            crate::pixel_oracle::f32_from_u32(inside) > area / 2.0,
            "only {inside} of the ~{area} pixels of the inventory floater's box changed \
             when it opened — the UI is not being drawn into the off-screen window"
        );
        assert!(
            outside < inside / 10,
            "{outside} pixels changed outside the inventory floater's box against {inside} \
             inside it — the scene moved between the two frames, so the pair says nothing \
             about the floater"
        );
        Ok(())
    }

    /// **A world aim is verified by the GPU pick**: the aim probes candidate
    /// points on the stock box through the ID-buffer pick an off-screen window
    /// renders, and the right-click it aims opens the box's pie.
    ///
    /// The camera looks from the west, over the own avatar standing between
    /// it and the box, so points of the box's projection land on the avatar;
    /// the aim must find one that does not, or frame the box first. Either
    /// way the pie's target is the box, never the avatar.
    #[test]
    fn a_world_aim_is_verified_by_the_gpu_pick() -> Result<(), TestError> {
        use sl_automation_proto::{Deadline, WorldLocator};
        use sl_viewer_automation::{AimProgress, WorldAim, WorldIntent};

        let mut harness = ViewerHarness::start_in_with(
            vec![stock_fixture().into_region(RegionConfig::default())],
            HarnessOptions::in_offscreen_window(UVec2::new(1280, 720)),
        )?;
        harness.login()?;
        let at = sl_fake_grid::scenario::STOCK_SCRIPTED_OBJECT_POSITION;
        let eye = Vector {
            x: at.x - 8.0,
            y: at.y,
            z: at.z + 0.5,
        };
        harness.look_from(eye, at.clone());
        if harness.capture()?.is_none() {
            no_adapter("the GPU-verified world aim");
            return Ok(());
        }
        let box_id = sl_fake_grid::scenario::stock_scripted_object();
        let mut aim = WorldAim::new(
            WorldLocator::full_id(box_id.uuid()),
            WorldIntent::RightClick,
        )
        .with_deadline(Deadline {
            frames: Some(3000),
            millis: Some(60_000),
        });
        let target = harness
            .run_until("the world aim at the stock box", |harness| {
                match aim.poll(harness.app_world_mut()) {
                    Ok(AimProgress::Ready(target)) => Some(Ok(target)),
                    Ok(AimProgress::Waiting(_)) => None,
                    Err(error) => Some(Err(error.to_string())),
                }
            })?
            .map_err(TestError::from)?;
        perform(&mut harness, target.input())?;
        harness.run_until("the object pie on the stock box", |harness| {
            let picked = harness
                .world()
                .resource::<crate::object_menu::ObjectMenuTarget>()
                .hit
                .as_ref()
                .map(|hit| hit.summary.picked_full);
            (picked == Some(box_id) && a_pie_is_open(harness)).then_some(())
        })?;
        drop(harness);
        Ok(())
    }

    /// **A headless viewer answers nothing but its own injector.**
    ///
    /// The shape `WindowMode::Headless` promises, pinned without a frame: the
    /// primary window is off-screen at the asked size and a scale factor of 1
    /// (so a logical pixel is a pixel of the frame), there is no event loop to
    /// deliver the machine's input, no gamepad backend, and the synthetic
    /// injector is installed. Each missing piece is a way for
    /// the desk the test runs on to move the viewer.
    #[test]
    fn a_headless_viewer_reads_no_device_of_the_machine() -> Result<(), TestError> {
        let mut harness = ViewerHarness::start_in_with(
            vec![stock_fixture().into_region(RegionConfig::default())],
            HarnessOptions::in_offscreen_window(UVec2::new(800, 600)),
        )?;
        let app = &mut harness.app;
        let winit = app.is_plugin_added::<bevy::winit::WinitPlugin>();
        let gilrs = app.is_plugin_added::<bevy::gilrs::GilrsPlugin>();
        let injector = app
            .world()
            .contains_resource::<sl_viewer_ui_core::synthetic_input::SyntheticInput>();
        let world = app.world_mut();
        let windows: Vec<(UVec2, f32, bool)> = world
            .query_filtered::<(&Window, Has<bevy::window::OffscreenWindow>), With<bevy::window::PrimaryWindow>>()
            .iter(world)
            .map(|(window, offscreen)| (window.physical_size(), window.scale_factor(), offscreen))
            .collect();
        drop(harness);
        assert!(!winit, "a headless viewer has no event loop");
        assert!(!gilrs, "a headless viewer reads no gamepad");
        assert!(
            injector,
            "the synthetic injector is what drives a headless viewer"
        );
        pretty_assertions::assert_eq!(
            windows,
            vec![(UVec2::new(800, 600), 1.0, true)],
            "want one primary window, off-screen, 800x600 at a scale factor of 1"
        );
        Ok(())
    }

    /// **The harness runs the interface the user runs, not a world without one.**
    ///
    /// It is built through the same `ViewerAppBuilder` as the binary, so the
    /// windows every feature spawns at start-up are there after a login, and a
    /// test can ask them their state. It used to leave the whole interface out
    /// and stub what the world read of it, so no test at this tier could say
    /// anything about what the interface did on arrival — and each new plugin
    /// was one more stub to discover by a panic.
    #[test]
    fn the_harness_runs_the_interface_too() -> Result<(), TestError> {
        let mut harness = ViewerHarness::start(stock_fixture())?;
        harness.login()?;
        let world = harness.app_world_mut();
        let floaters: Vec<(&'static str, bool)> = world
            .query::<(&crate::floater::Floater, &Node)>()
            .iter(world)
            .map(|(floater, node)| (floater.id, node.display != Display::None))
            .collect();
        drop(harness);
        for id in [
            "about",
            "conversations",
            "inventory",
            "minimap",
            "preferences",
        ] {
            let Some(&(_, shown)) = floaters.iter().find(|(spawned, _)| *spawned == id) else {
                return Err(format!(
                    "no `{id}` floater after login; the spawned ones are {floaters:?}"
                )
                .into());
            };
            // Nothing asked for any of them, so each is spawned closed.
            if shown {
                return Err(format!("the `{id}` floater is open without being asked").into());
            }
        }
        Ok(())
    }

    /// **A login renders the ground, the sea and the sky — each in its place.**
    ///
    /// The first question this tier exists to answer, and the one nothing else
    /// can: a login against a real grid produces a *picture*. From 60 m over the
    /// middle of a flat 25 m region, looking level north, the frame has three
    /// horizontal bands whose boundaries are geometry, not taste — sky above the
    /// horizon, the endless sea from the horizon down to where the region's own
    /// ground ends, and that ground below it.
    ///
    /// What is asserted is that the three are three *different* things and that
    /// none of them is black. No colour is named: the sea's colour is the
    /// region's water settings and the ground's is its detail textures, and both
    /// are content. A sea that failed to render would read as the sky and a
    /// ground that failed would read as the sea — which is the failure this
    /// catches.
    #[test]
    fn a_login_renders_the_ground_the_sea_and_the_sky() -> Result<(), TestError> {
        let mut harness = ViewerHarness::start(stock_fixture())?;
        harness.login()?;
        // Level north over the middle of the region, high enough that the
        // ground's far edge is well inside the frame.
        harness.look_from(
            Vector {
                x: 128.0,
                y: 128.0,
                z: 60.0,
            },
            Vector {
                x: 128.0,
                y: 228.0,
                z: 60.0,
            },
        );
        let Some(frame) = harness.capture()? else {
            no_adapter("the login band classification");
            return Ok(());
        };
        // Only the black half of the health verdict. **This viewer's frames are
        // fully transparent by design**: the alpha channel of its composited
        // output is the glow mask, not opacity (`screenshot.rs` says the same
        // where it drops the channel before writing a PNG), so
        // `all_transparent` is the normal state of a correct frame here and
        // asserting against it would fail every capture in this tier.
        assert!(
            !health(&frame).all_black,
            "the viewer logged in and rendered a black frame"
        );

        // The horizon is the view axis, which a level camera puts on the middle
        // row; the far shore is where the region's own ground stops.
        let horizon = FRAME / 2;
        let shore = harness.project(&[Vector {
            x: 128.0,
            y: 256.0,
            z: 25.0,
        }]);
        let shore_row = shore
            .get(0)
            .ok_or("the region's far edge is off the frame")?
            .y;
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a projected row of a 256-row frame, already known to be on it"
        )]
        let shore_row = shore_row.max(0.0) as u32;
        assert!(
            shore_row > horizon + 16 && shore_row < FRAME - 32,
            "the region's far edge projects to row {shore_row}, which leaves no room for a sea \
             band between it and the horizon at {horizon} — the framing this test reasons about \
             is not the one it rendered"
        );

        let sky = colour(band_mean(&frame, 8, horizon.saturating_sub(8)).ok_or("the sky band")?);
        let sea = colour(
            band_mean(&frame, horizon + 4, shore_row.saturating_sub(4)).ok_or("the sea band")?,
        );
        let ground = colour(
            band_mean(&frame, shore_row + 8, FRAME.saturating_sub(6)).ok_or("the ground band")?,
        );
        for (name, band) in [("sky", sky), ("sea", sea), ("ground", ground)] {
            assert!(
                band.x.max(band.y).max(band.z) > NOT_BLACK,
                "the {name} band is black ({band}) — nothing was drawn where the {name} should be"
            );
        }
        assert!(
            pixels_differ(sky, sea),
            "the sky band ({sky}) and the sea band ({sea}) are the same colour, so the sea is not \
             being drawn between the horizon and the far shore"
        );
        assert!(
            pixels_differ(sea, ground),
            "the sea band ({sea}) and the ground band ({ground}) are the same colour, so the \
             region's own ground is not being drawn in front of the sea"
        );
        assert!(
            pixels_differ(sky, ground),
            "the sky band ({sky}) and the ground band ({ground}) are the same colour"
        );
        harness.logout()
    }

    /// **A textured prim shows the texture the grid served it.**
    ///
    /// The catalogue's checker is red-and-green marker cells, so the claim is
    /// decidable without naming a shade: the checkered box's own disc carries
    /// *both* colours. Everything between the object update and those pixels is
    /// under test at once — the `TextureEntry`, the `GetTexture` capability, the
    /// JPEG2000 decode, the upload, the face material and the camera.
    #[test]
    fn a_textured_prim_shows_its_checker_over_get_texture() -> Result<(), TestError> {
        let subject = entry("checker-box").ok_or("the catalogue has no checker-box")?;
        let mut harness = ViewerHarness::start(sl_fake_grid::catalogue())?;
        harness.login()?;
        harness.wait_event("the checkered box", |event| match event {
            sl_client_bevy::SlSessionEvent::ObjectAdded(object)
            | sl_client_bevy::SlSessionEvent::ObjectUpdated(object)
                if object.local_id == subject.local_id =>
            {
                Some(())
            }
            _ => None,
        })?;
        let Some((frame, disc)) = frame_subject(&mut harness, &subject)? else {
            no_adapter("the checker check");
            return Ok(());
        };
        for marker in [Marker::Red, Marker::Green] {
            let share = coverage(&frame, disc, marker);
            assert!(
                share > CHECKER_SHARE,
                "the checkered box paints only {share} of its own disc in {} — the texture the \
                 grid served over GetTexture did not reach the face",
                marker.name()
            );
        }
        harness.logout()
    }

    /// **A mesh prim is built from the asset the grid served over `GetMesh2`.**
    ///
    /// Two halves of one claim, because either alone is weak. The mesh store
    /// having decoded the asset says the fetch and the decode ran but not that
    /// anything was drawn; the checker on the disc says a face was drawn but not
    /// that it was the mesh's — a mesh prim whose asset never arrives still has
    /// its base shape. Together they say the mesh arrived *and* the object it
    /// belongs to is on screen.
    #[test]
    fn a_mesh_prim_is_built_from_its_get_mesh2_asset() -> Result<(), TestError> {
        let subject = entry("mesh-cube").ok_or("the catalogue has no mesh-cube")?;
        let mut harness = ViewerHarness::start(sl_fake_grid::catalogue())?;
        harness.login()?;
        harness.run_until("the mesh asset to decode", |harness| {
            harness
                .world()
                .resource::<crate::meshes::MeshManager>()
                .decoded(MESH_ASSET)
                .is_some()
                .then_some(())
        })?;
        let Some((frame, disc)) = frame_subject(&mut harness, &subject)? else {
            no_adapter("the mesh check");
            return Ok(());
        };
        for marker in [Marker::Red, Marker::Green] {
            let share = coverage(&frame, disc, marker);
            assert!(
                share > CHECKER_SHARE,
                "the mesh cube paints only {share} of its own disc in {} — its geometry or its \
                 texture did not reach the frame",
                marker.name()
            );
        }
        harness.logout()
    }

    /// **A `KillObject` takes the object out of the picture.**
    ///
    /// The removal half of the world fold, which only a rendering tier can
    /// check: the ECS forgetting an object and the frame no longer showing it
    /// are different claims, and the second is the one a user makes.
    ///
    /// The synchronisation is the point of the marker. The kill goes out on the
    /// circuit, then a marker; UDP is ordered, so the client seeing the marker
    /// means it has already seen the kill, and the second capture is taken
    /// because something was observed rather than because a sleep expired.
    #[test]
    fn a_killed_object_leaves_its_disc_empty() -> Result<(), TestError> {
        let subject = entry("checker-box").ok_or("the catalogue has no checker-box")?;
        let mut harness = ViewerHarness::start(sl_fake_grid::catalogue())?;
        harness.login()?;
        let Some((before, disc)) = frame_subject(&mut harness, &subject)? else {
            no_adapter("the kill check");
            return Ok(());
        };
        for marker in [Marker::Red, Marker::Green] {
            let share = coverage(&before, disc, marker);
            assert!(
                share > CHECKER_SHARE,
                "the box is not in the picture to begin with ({share} of its disc in {}), so its \
                 disappearing would prove nothing",
                marker.name()
            );
        }

        let agent = harness.agent()?;
        let now = agent.now();
        let local_id = subject.local_id;
        harness.grid(agent.with_sim(|sim| sim.send_kill_object(&[local_id], now)))?;
        harness.mark("killed")?;
        harness.wait_marker("killed")?;

        let after = harness
            .capture()?
            .ok_or("the adapter answered the first capture and not the second")?;
        for marker in [Marker::Red, Marker::Green] {
            let share = coverage(&after, disc, marker);
            assert!(
                share < KILLED_SHARE,
                "the killed box still paints {share} of its disc in {} — the object was removed \
                 from the world state but not from the picture",
                marker.name()
            );
        }
        harness.logout()
    }

    /// How far up a scripted move lifts the checker box, in metres.
    ///
    /// Two body-lengths, so the disc it left and the disc it arrived in do not
    /// overlap, and well inside the frame: the camera stands 6 m away with a
    /// 60° field, so its half-height there is about 3.4 m and the box is aimed
    /// at from a metre below.
    const SCRIPTED_LIFT_M: f32 = 2.0;

    /// The line the viewer says to set the scripted move going.
    const MOVE_CUE: &str = "move it";

    /// **A scenario timeline moves an object, and the picture follows it.**
    ///
    /// The scripted half of [`a_killed_object_leaves_its_disc_empty`]: nothing
    /// here drives the grid by hand. The region's own scenario carries the
    /// script (`sl_fake_grid::Timeline`), and the two ends of it are the
    /// viewer's — a line it says is what the first step waits for
    /// (`At::OnEvent`), and the marker the second step sends is what the test
    /// waits for before it looks again.
    ///
    /// That is what makes the check a check rather than a sleep: the "before"
    /// capture is taken, *then* the cue goes out, so the move cannot have
    /// happened early; and the "after" capture is taken because the marker
    /// arrived, so the move cannot still be in flight. Both discs are asserted
    /// — the one it left is empty and the one the script named is painted —
    /// because an object that merely vanished would pass the first alone.
    #[test]
    fn a_scripted_move_puts_the_object_where_the_script_said() -> Result<(), TestError> {
        let subject = entry("checker-box").ok_or("the catalogue has no checker-box")?;
        let from = subject.position();
        let to = Vector {
            x: from.x,
            y: from.y,
            z: from.z + SCRIPTED_LIFT_M,
        };
        let local_id = subject.local_id;
        let lifted = to.clone();
        let mut fixture = sl_fake_grid::catalogue();
        fixture.timeline = sl_fake_grid::Timeline::new()
            .then(
                sl_fake_grid::At::OnEvent(std::sync::Arc::new(|event| {
                    matches!(event, sl_proto::ServerEvent::Chat { message, .. } if message == MOVE_CUE)
                })),
                sl_fake_grid::Action::MoveObject {
                    local_id,
                    to: lifted,
                },
            )
            .after(
                Duration::ZERO,
                sl_fake_grid::Action::Marker("moved".to_owned()),
            );

        let mut harness = ViewerHarness::start(fixture)?;
        harness.login()?;
        let Some((before, disc)) = frame_subject(&mut harness, &subject)? else {
            no_adapter("the scripted move check");
            return Ok(());
        };
        for marker in [Marker::Red, Marker::Green] {
            let share = coverage(&before, disc, marker);
            assert!(
                share > CHECKER_SHARE,
                "the box is not where it started ({share} of its disc in {}), so moving it would \
                 prove nothing",
                marker.name()
            );
        }

        harness.say(MOVE_CUE);
        harness.wait_marker("moved")?;

        let after = harness
            .capture()?
            .ok_or("the adapter answered the first capture and not the second")?;
        for marker in [Marker::Red, Marker::Green] {
            let share = coverage(&after, disc, marker);
            assert!(
                share < KILLED_SHARE,
                "the moved box still paints {share} of the disc it left in {} — the scripted move \
                 changed the world state but not the picture",
                marker.name()
            );
        }
        let landed = disc_at(&mut harness, &to, SUBJECT_DISC)?;
        for marker in [Marker::Red, Marker::Green] {
            let share = coverage(&after, landed, marker);
            assert!(
                share > CHECKER_SHARE,
                "the box paints only {share} of the disc the script moved it to in {} — it left \
                 where it was without arriving where it was sent",
                marker.name()
            );
        }
        harness.logout()
    }

    /// **A teleport renders the region it landed in.**
    ///
    /// The one motion that replaces the whole scene: every store the world fold
    /// owns purges, the origin moves, and the destination's ground and objects
    /// stream in from nothing. Checking it in pixels is the only way to tell a
    /// scene that was rebuilt from one that was merely emptied — the catalogue's
    /// checker is in the *destination*, so it can only be on screen if the
    /// arrival built it.
    ///
    /// The destination is deliberately **ten regions away** rather than next
    /// door. An adjacent region is announced as a neighbour on login and
    /// streams its scene to a child circuit long before any teleport, so its
    /// checker would be on screen whether the arrival rebuilt anything or not
    /// — which is the claim this test makes, and would then no longer be
    /// making. (What a *neighbour* renders is
    /// [`a_neighbour_region_is_rendered_across_the_border`]'s question.)
    #[test]
    fn a_teleport_renders_the_destination_region() -> Result<(), TestError> {
        let subject = entry("checker-box").ok_or("the catalogue has no checker-box")?;
        let destination = sl_fake_grid::catalogue().into_region(RegionConfig {
            name: "Fake Region East".to_owned(),
            grid_x: RegionConfig::default().grid_x.saturating_add(10),
            ..RegionConfig::default()
        });
        let mut harness = ViewerHarness::start_in(vec![
            stock_fixture().into_region(RegionConfig::default()),
            destination,
        ])?;
        harness.login()?;
        harness.teleport_to(
            "Fake Region East",
            sl_proto::RegionCoordinates::new(128.0, ROW_Y - SUBJECT_DISTANCE, SUBJECT_EYE_Z + 1.0),
        )?;
        let Some((frame, disc)) = frame_subject(&mut harness, &subject)? else {
            no_adapter("the teleport check");
            return Ok(());
        };
        for marker in [Marker::Red, Marker::Green] {
            let share = coverage(&frame, disc, marker);
            assert!(
                share > CHECKER_SHARE,
                "after the teleport the destination's checkered box paints only {share} of its \
                 disc in {} — the arrival did not rebuild the scene",
                marker.name()
            );
        }
        harness.logout()
    }

    /// The two-region grid the border tests run on: a plain western region the
    /// account logs into, and the border scene to its east, whose marker pillar
    /// stands a few metres past the shared edge.
    ///
    /// The east region alone declares the pillar's checker, and the viewer
    /// fetches it over the **west** region's `GetTexture` — which works because
    /// the grid's asset store is grid-wide, as a real one's is. It was not
    /// always: this pair is what found that, with the pillar rendering
    /// untextured and the checker oracle reading it as "the neighbour was never
    /// streamed" when what had not arrived was one JPEG2000 blob.
    fn border_grid() -> Vec<RegionConfig> {
        let west = RegionConfig {
            name: WEST_REGION.to_owned(),
            ..RegionConfig::default()
        };
        let east = RegionConfig {
            name: EAST_REGION.to_owned(),
            grid_x: RegionConfig::default().grid_x.saturating_add(1),
            ..RegionConfig::default()
        };
        vec![
            stock_fixture().into_region(west),
            sl_fake_grid::fixtures::border::border().into_region(east),
        ]
    }

    /// Step frames until the eastern region's marker pillar has reached the
    /// client, streamed on the child circuit and stamped with the east
    /// region's own handle.
    ///
    /// Waited for separately from the picture so a failure says which half
    /// broke: the object never arriving is a grid or child-circuit fault, and
    /// its arriving but not being drawn is a rendering one.
    fn wait_for_the_marker(harness: &mut ViewerHarness) -> Result<(), TestError> {
        let east = harness
            .region_handle(EAST_REGION)
            .ok_or("the grid serves no eastern region")?;
        harness.wait_event("the eastern region's marker pillar", |event| match event {
            sl_client_bevy::SlSessionEvent::ObjectAdded(object)
            | sl_client_bevy::SlSessionEvent::ObjectUpdated(object)
                if object.local_id == sl_fake_grid::fixtures::border::MARKER_LOCAL_ID
                    && object.region_handle == east =>
            {
                Some(())
            }
            _ => None,
        })
    }

    /// The region the border tests log into.
    const WEST_REGION: &str = "Fake Region West";

    /// The region the border tests look into, and then walk into.
    const EAST_REGION: &str = "Fake Region East";

    /// Where in the **western** region the camera stands to frame the eastern
    /// region's marker pillar: this far west of the shared border.
    ///
    /// Twelve metres, so a three metre pillar four metres the other side of the
    /// border covers a disc of a couple of dozen pixels — big enough to
    /// classify, small enough that the framing has room around it.
    const BORDER_CAMERA_WEST: f32 = 12.0;

    /// The eye height the border framing uses: the stock ground, aiming up at
    /// the floating pillar, so the horizon is below its disc.
    const BORDER_EYE_Z: f32 = 25.0;

    /// The offset from the marker's centre used to size its disc, in metres —
    /// half its body, so the disc is inscribed in the pillar rather than
    /// bounding it.
    const BORDER_DISC_EDGE: f32 = sl_fake_grid::fixtures::border::MARKER_SIZE / 2.0;

    /// How far, in pixels, the marker's projected centre may move across the
    /// crossing.
    ///
    /// Two, as the task states it. Not zero: the projection is float maths over
    /// a coordinate frame whose origin moved by 256 metres, and a pixel of
    /// rounding at that magnitude is not a viewer bug.
    const BORDER_DRIFT_PX: f32 = 2.0;

    /// The marker pillar's position in the frame of the region called `region`
    /// — its own region-local position, or that shifted a whole region east
    /// when read from the region to the west.
    fn marker_seen_from(region: &str) -> Vector {
        let at = sl_fake_grid::fixtures::border::marker_position();
        if region == EAST_REGION {
            at
        } else {
            Vector {
                x: at.x + 256.0,
                ..at
            }
        }
    }

    /// The disc the marker pillar covers, projected through the camera that
    /// drew the current frame, with the pillar's position stated in the frame
    /// of `region` — which is the region the session is rooted in, and
    /// therefore the scene origin.
    fn marker_disc(harness: &mut ViewerHarness, region: &str) -> Result<Silhouette, TestError> {
        let at = marker_seen_from(region);
        let edge = Vector {
            z: at.z + BORDER_DISC_EDGE,
            ..at
        };
        disc_from(&harness.project(&[at, edge]))
    }

    /// **The region across the border is drawn before you walk into it.**
    ///
    /// What a neighbour announcement is *for*: on arrival the grid tells the
    /// client about the region next door, the client opens a child circuit, and
    /// that circuit streams the neighbour's scene. Everything downstream of it
    /// is under test at once — the event-queue announcement, the child circuit,
    /// the neighbour's own object update, and the region offset that puts a
    /// neighbour's object on the neighbour's ground rather than on top of the
    /// root region's.
    ///
    /// The subject is the *eastern* region's pillar seen from the *western*
    /// region, so it can only be on screen if all of that ran: a viewer that
    /// ignored the neighbour draws nothing there, and one that placed it
    /// without the offset draws it 256 metres away.
    #[test]
    fn a_neighbour_region_is_rendered_across_the_border() -> Result<(), TestError> {
        let mut harness = ViewerHarness::start_in(border_grid())?;
        harness.login()?;
        harness.wait_neighbour(EAST_REGION)?;
        wait_for_the_marker(&mut harness)?;
        frame_the_border(&mut harness);
        let Some(frame) = harness.capture()? else {
            no_adapter("the neighbour check");
            return Ok(());
        };
        let disc = marker_disc(&mut harness, WEST_REGION)?;
        for marker in [Marker::Red, Marker::Green] {
            let share = coverage(&frame, disc, marker);
            assert!(
                share > CHECKER_SHARE,
                "the neighbour's marker paints only {share} of its own disc in {} — the region \
                 across the border was not streamed, or was not placed on its own ground",
                marker.name()
            );
        }
        harness.logout()
    }

    /// **Walking over a border does not move the world.**
    ///
    /// The claim a crossing exists to keep, and the one a teleport deliberately
    /// breaks: the scene is *kept* and re-based onto the new origin, so
    /// everything a camera was looking at is still where it was. The camera is
    /// framed once, before the crossing, and never touched again — what moves
    /// underneath it is the origin, by a whole region, and the viewer's
    /// recentering has to cancel that out exactly.
    ///
    /// Three things are asserted, because each alone would pass for the wrong
    /// reason: the marker's projected centre has not moved (the re-basing is
    /// right), its disc still carries its checker (it is still *drawn*, not
    /// merely still projected), and the session took no teleport and no
    /// disconnect on the way (it was a crossing, not the scene being rebuilt by
    /// something else).
    ///
    /// Once per flavour, because the two grids hand an agent over differently
    /// (`book/src/gridspec/teleport.md`, *Neighbours and crossings*): Second
    /// Life's destination greets it with a second `RegionHandshake` and states
    /// no region size; OpenSim's says neither more nor less than its
    /// `AgentMovementComplete`.
    #[test]
    fn a_border_crossing_keeps_the_picture_still() -> Result<(), TestError> {
        a_crossing_keeps_the_picture_still(sl_fake_grid::ImitatedGrid::SecondLife)
    }

    /// [`a_border_crossing_keeps_the_picture_still`], handed over as OpenSim
    /// does it.
    #[test]
    fn an_open_sim_border_crossing_keeps_the_picture_still() -> Result<(), TestError> {
        a_crossing_keeps_the_picture_still(sl_fake_grid::ImitatedGrid::OpenSim)
    }

    /// The body of the two tests above, against a grid imitating `grid`.
    fn a_crossing_keeps_the_picture_still(
        grid: sl_fake_grid::ImitatedGrid,
    ) -> Result<(), TestError> {
        let mut harness =
            ViewerHarness::start_in_with(border_grid(), HarnessOptions::imitating(grid))?;
        harness.login()?;
        harness.wait_neighbour(EAST_REGION)?;
        wait_for_the_marker(&mut harness)?;
        frame_the_border(&mut harness);
        let Some(before) = harness.capture()? else {
            no_adapter("the crossing continuity check");
            return Ok(());
        };
        let disc_before = marker_disc(&mut harness, WEST_REGION)?;
        for marker in [Marker::Red, Marker::Green] {
            let share = coverage(&before, disc_before, marker);
            assert!(
                share > CHECKER_SHARE,
                "the neighbour's marker is not in the picture to begin with ({share} of its disc \
                 in {}), so its staying put would prove nothing",
                marker.name()
            );
        }
        let crossed_at = harness
            .world()
            .resource::<Recorded>()
            .events
            .len()
            .saturating_sub(1);

        // Over the border, landing just past it — and the camera is left
        // exactly where it was.
        harness.cross_to(
            EAST_REGION,
            sl_proto::RegionCoordinates::new(
                2.0,
                sl_fake_grid::fixtures::border::MARKER_Y,
                BORDER_EYE_Z + 1.0,
            ),
        )?;
        let after = harness
            .capture()?
            .ok_or("the adapter answered the first capture and not the second")?;
        let disc_after = marker_disc(&mut harness, EAST_REGION)?;

        let drift = Vec2::new(
            disc_after.centre.x - disc_before.centre.x,
            disc_after.centre.y - disc_before.centre.y,
        )
        .length();
        assert!(
            drift <= BORDER_DRIFT_PX,
            "the marker moved {drift} px across the crossing ({:?} -> {:?}) — the scene was not \
             re-based onto the new origin, or the camera was not",
            disc_before.centre,
            disc_after.centre
        );
        for marker in [Marker::Red, Marker::Green] {
            let share = coverage(&after, disc_after, marker);
            assert!(
                share > CHECKER_SHARE,
                "after the crossing the marker paints only {share} of its disc in {} — the object \
                 survived the handover in the world state but not in the picture",
                marker.name()
            );
        }

        // A crossing is not a teleport and not a reconnection: nothing between
        // the framing and here said otherwise.
        let interrupted: Vec<String> = harness
            .world()
            .resource::<Recorded>()
            .events
            .iter()
            .skip(crossed_at)
            .filter(|event| {
                matches!(
                    event,
                    sl_client_bevy::SlSessionEvent::TeleportStarted { .. }
                        | sl_client_bevy::SlSessionEvent::TeleportFinished { .. }
                        | sl_client_bevy::SlSessionEvent::TeleportFailed { .. }
                        | sl_client_bevy::SlSessionEvent::Disconnected { .. }
                        | sl_client_bevy::SlSessionEvent::LoggedOut
                )
            })
            .map(|event| format!("{event:?}").chars().take(120).collect())
            .collect();
        assert!(
            interrupted.is_empty(),
            "a border crossing must raise no teleport and no disconnect, but the session saw \
             {interrupted:#?}"
        );
        harness.logout()
    }

    /// How far west of the border the camera framing the eastern region's
    /// ground stands, and how high: above the ground, looking down over the
    /// border onto the neighbour's land.
    const GROUND_CAMERA_WEST: f32 = 12.0;

    /// The eye height of the ground framing, metres.
    const GROUND_EYE_Z: f32 = 45.0;

    /// The point of the eastern region's ground the ground framing aims at,
    /// in the western region's frame: thirty metres past the border, on the
    /// stock ground, well clear of the marker pillar's disc.
    fn east_ground_seen_from_west() -> Vector {
        Vector {
            x: 256.0 + 30.0,
            y: sl_fake_grid::fixtures::border::MARKER_Y - 20.0,
            z: f32::from(sl_fake_grid::scenario::STOCK_TERRAIN_HEIGHT_M),
        }
    }

    /// Aim the camera down over the border at [`east_ground_seen_from_west`]
    /// and return the disc of ground it is judged on.
    fn frame_the_east_ground(harness: &mut ViewerHarness) -> Result<Silhouette, TestError> {
        let at = east_ground_seen_from_west();
        harness.look_from(
            Vector {
                x: 256.0 - GROUND_CAMERA_WEST,
                y: at.y,
                z: GROUND_EYE_Z,
            },
            east_ground_seen_from_west(),
        );
        // Four metres across the line of sight, so the disc is ground and
        // nothing but ground.
        let edge = Vector {
            y: at.y + 4.0,
            ..east_ground_seen_from_west()
        };
        disc_from(&harness.project(&[at, edge]))
    }

    /// The pixels inside `disc`, so a count of differing ones can be read as a
    /// share of it.
    fn disc_area(disc: Silhouette) -> f32 {
        std::f32::consts::PI * disc.radius * disc.radius
    }

    /// Whether the session still holds anything of the region `handle` the
    /// world fold or the scene keeps per region: its region entity, its live
    /// land patches (data or drawn), its sea level, its splat material.
    fn region_held(
        harness: &mut ViewerHarness,
        handle: sl_proto::RegionHandle,
    ) -> Vec<&'static str> {
        let mut held = Vec::new();
        let world = harness.app_world_mut();
        if world
            .query::<&sl_client_bevy::SlRegion>()
            .iter(world)
            .any(|region| region.handle == handle)
        {
            held.push("its region entity");
        }
        let terrain = world.resource::<sl_viewer_world_api::TerrainState>();
        if terrain.raw_patches.keys().any(|key| key.0 == handle) {
            held.push("its land patches");
        }
        if terrain.patches.keys().any(|key| key.0 == handle) {
            held.push("its drawn ground");
        }
        if terrain.regions.contains_key(&handle) {
            held.push("its terrain composition");
        }
        if world
            .get_resource::<sl_viewer_world_scene::water::WaterState>()
            .is_some_and(|water| water.height_of(handle).is_some())
        {
            held.push("its sea level");
        }
        if world
            .get_resource::<sl_viewer_world_scene::terrain::TerrainTextures>()
            .is_some_and(|textures| {
                textures
                    .materials_by_region()
                    .any(|(region, _)| region == handle)
            })
        {
            held.push("its ground material");
        }
        held
    }

    /// **A neighbour the draw distance stops reaching is taken out of the
    /// picture, and put back when it reaches again.**
    ///
    /// The grid retires a neighbour with a `DisableSimulator` once the agent's
    /// draw distance stops reaching it, and the reference then shows water
    /// where its ground was (`LLWorld::removeRegion`). Before this, only the
    /// region's objects went: its land, its sea level and its material stayed,
    /// frozen, until the next distant teleport. The draw distance is stepped
    /// down to 32 m — which on OpenSim's reckoning (64 m added, at least 96 m
    /// around the avatar, standing mid-region) no longer reaches the east
    /// region — and back up to the default.
    ///
    /// Asserted three ways each time: the stores (nothing of the region left,
    /// then all of it back), the marker pillar (gone, then drawn again) and a
    /// disc of the region's ground (different from before once it is gone,
    /// the same again once it is back).
    #[test]
    fn a_retired_neighbour_leaves_the_picture_and_comes_back() -> Result<(), TestError> {
        use sl_viewer_world_view::session::SETTING_DRAW_DISTANCE;

        let mut harness = ViewerHarness::start_in_with(
            border_grid(),
            HarnessOptions::imitating(sl_fake_grid::ImitatedGrid::OpenSim),
        )?;
        harness.login()?;
        harness.wait_neighbour(EAST_REGION)?;
        wait_for_the_marker(&mut harness)?;
        let east = harness
            .region_handle(EAST_REGION)
            .ok_or("the grid serves no eastern region")?;
        let all_held =
            |harness: &mut ViewerHarness| (region_held(harness, east).len() == 6).then_some(());
        harness.run_until("the eastern region's ground and sea", all_held)?;
        let default_distance = harness
            .world()
            .resource::<crate::settings::ViewerSettings>()
            .store()
            .get_f32(SETTING_DRAW_DISTANCE)?;

        let ground = frame_the_east_ground(&mut harness)?;
        let Some(ground_before) = harness.capture()? else {
            no_adapter("the retired neighbour check");
            return Ok(());
        };
        frame_the_border(&mut harness);
        let marker_before = harness
            .capture()?
            .ok_or("the adapter answered the first capture and not the second")?;
        let disc = marker_disc(&mut harness, WEST_REGION)?;
        for marker in [Marker::Red, Marker::Green] {
            let share = coverage(&marker_before, disc, marker);
            assert!(
                share > CHECKER_SHARE,
                "the neighbour's marker is not in the picture to begin with ({share} of its disc \
                 in {}), so its leaving would prove nothing",
                marker.name()
            );
        }

        // Out of reach: the grid retires the region, and nothing of it stays.
        harness.set_setting(SETTING_DRAW_DISTANCE, sl_settings::SettingValue::F32(32.0));
        harness.run_until(
            "the eastern region to be retired and forgotten",
            |harness| region_held(harness, east).is_empty().then_some(()),
        )?;
        let marker_gone = harness.capture()?.ok_or("the adapter stopped answering")?;
        for marker in [Marker::Red, Marker::Green] {
            let share = coverage(&marker_gone, disc, marker);
            assert!(
                share < KILLED_SHARE,
                "the retired neighbour's marker still paints {share} of its disc in {}",
                marker.name()
            );
        }
        let area = disc_area(ground);
        let _same_pose = frame_the_east_ground(&mut harness)?;
        let ground_gone = harness.capture()?.ok_or("the adapter stopped answering")?;
        let changed = crate::pixel_oracle::f32_from_u32(differing_pixels(
            &ground_before,
            &ground_gone,
            Some(ground),
        ));
        assert!(
            changed > 0.5 * area,
            "only {changed} px of the retired neighbour's {area} px ground disc changed — its \
             land is still drawn"
        );

        // Back in reach: announced again, and all of it streams back.
        let retired_at = harness.world().resource::<Recorded>().events.len();
        harness.set_setting(
            SETTING_DRAW_DISTANCE,
            sl_settings::SettingValue::F32(default_distance),
        );
        harness.run_until("the eastern region's marker to come back", |harness| {
            harness
                .world()
                .resource::<Recorded>()
                .events
                .get(retired_at..)
                .is_some_and(|events| {
                    events.iter().any(|event| {
                        matches!(
                            event,
                            sl_client_bevy::SlSessionEvent::ObjectAdded(object)
                                if object.local_id
                                    == sl_fake_grid::fixtures::border::MARKER_LOCAL_ID
                                    && object.region_handle == east
                        )
                    })
                })
                .then_some(())
        })?;
        harness.run_until("the eastern region's ground and sea to come back", all_held)?;
        frame_the_border(&mut harness);
        let marker_back = harness.capture()?.ok_or("the adapter stopped answering")?;
        for marker in [Marker::Red, Marker::Green] {
            let share = coverage(&marker_back, disc, marker);
            assert!(
                share > CHECKER_SHARE,
                "the neighbour came back but its marker paints only {share} of its disc in {}",
                marker.name()
            );
        }
        let _same_pose = frame_the_east_ground(&mut harness)?;
        let ground_back = harness.capture()?.ok_or("the adapter stopped answering")?;
        let still_changed = crate::pixel_oracle::f32_from_u32(differing_pixels(
            &ground_before,
            &ground_back,
            Some(ground),
        ));
        assert!(
            still_changed < 0.1 * area,
            "{still_changed} px of the neighbour's {area} px ground disc differ from before it \
             was retired — its land did not come back as it was"
        );
        harness.logout()
    }

    /// The border grid with a rideable vehicle in the west. The east region
    /// receives it at the handover, numbered its own way — which is what makes
    /// a ridden crossing a handover rather than two copies of one prim.
    fn ridden_border_grid() -> Vec<RegionConfig> {
        use sl_fake_grid::fixtures::border::{border, border_with_vehicle};
        vec![
            border_with_vehicle(BorderSide::Leaving, false).into_region(RegionConfig {
                name: WEST_REGION.to_owned(),
                ..RegionConfig::default()
            }),
            border().into_region(RegionConfig {
                name: EAST_REGION.to_owned(),
                grid_x: RegionConfig::default().grid_x.saturating_add(1),
                ..RegionConfig::default()
            }),
        ]
    }

    /// **A rider stays on its vehicle across a border.**
    ///
    /// The claim `Session::seat()` cannot make. The seat survives the crossing
    /// as a *value* whatever the viewer does with it; what this asks is whether
    /// the body is still drawn **on the deck** afterwards — which it only is if
    /// the seat was re-found under the destination's own region-local id and
    /// the avatar re-placed against it.
    ///
    /// Measured as the avatar's offset from the vehicle in pixels, before and
    /// after. An absolute position would only restate what
    /// [`a_border_crossing_keeps_the_picture_still`] already proves about the
    /// origin; the *relative* one is the seat.
    ///
    /// Once per flavour: OpenSim streams the vehicle ahead of the crossing,
    /// Second Life with the rider's arrival
    /// ([`sl_fake_grid::imitates::VehicleHandover`]).
    #[test]
    fn a_rider_stays_on_its_vehicle_across_a_border() -> Result<(), TestError> {
        a_rider_stays_on_its_vehicle(sl_fake_grid::ImitatedGrid::SecondLife)
    }

    /// [`a_rider_stays_on_its_vehicle_across_a_border`], handed over as
    /// OpenSim does it.
    #[test]
    fn an_open_sim_rider_stays_on_its_vehicle_across_a_border() -> Result<(), TestError> {
        a_rider_stays_on_its_vehicle(sl_fake_grid::ImitatedGrid::OpenSim)
    }

    /// The body of the two tests above, against a grid imitating `grid`.
    fn a_rider_stays_on_its_vehicle(grid: sl_fake_grid::ImitatedGrid) -> Result<(), TestError> {
        use sl_fake_grid::fixtures::border;
        let mut harness =
            ViewerHarness::start_in_with(ridden_border_grid(), HarnessOptions::imitating(grid))?;
        harness.login()?;
        harness.wait_neighbour(EAST_REGION)?;

        // Aboard the western vehicle.
        harness.command(sl_client_bevy::Command::Sit {
            target: border::VEHICLE_OBJECT,
            offset: Vector {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
        });
        let own = harness
            .world()
            .resource::<sl_client_bevy::SlIdentity>()
            .agent_id
            .ok_or("the session has no agent id")?;
        harness.wait_event("the agent aboard the vehicle", |event| match event {
            sl_client_bevy::SlSessionEvent::ObjectAdded(object)
            | sl_client_bevy::SlSessionEvent::ObjectUpdated(object)
                if object.full_id.uuid() == own.uuid()
                    && object.parent_id == BorderSide::Leaving.vehicle_local_id() =>
            {
                Some(())
            }
            _ => None,
        })?;

        // Frame the vehicle the agent is on, from a fixed pose *relative to
        // it*. Unlike the continuity test the camera is re-aimed after the
        // crossing, and must be: the subject rides over the border, so a fixed
        // world pose would be looking at where it used to be. What is compared
        // is the rider's offset **from its vehicle**, which that re-aiming
        // leaves alone.
        frame_the_vehicle(&mut harness, BorderSide::Leaving);
        let Some(_before) = harness.capture()? else {
            no_adapter("the ridden crossing check");
            return Ok(());
        };
        let ride_before = rider_offset_px(&mut harness, BorderSide::Leaving)?;

        // Over the border, and the vehicle handed over with its rider, in the
        // imitated grid's order.
        let landing = BorderSide::Arriving.vehicle_position();
        harness.ride_to(
            EAST_REGION,
            sl_proto::RegionCoordinates::new(landing.x, landing.y, landing.z),
            sl_fake_grid::RiddenCrossing {
                vehicle: vec![border::vehicle(BorderSide::Arriving).build()],
                riders: Vec::new(),
                leaving: vec![BorderSide::Leaving.vehicle_local_id()],
                seat: BorderSide::Arriving.vehicle_local_id(),
            },
        )?;
        harness.wait_event(
            "the agent aboard the destination's vehicle",
            |event| match event {
                sl_client_bevy::SlSessionEvent::ObjectAdded(object)
                | sl_client_bevy::SlSessionEvent::ObjectUpdated(object)
                    if object.full_id.uuid() == own.uuid()
                        && object.parent_id == BorderSide::Arriving.vehicle_local_id() =>
                {
                    Some(())
                }
                _ => None,
            },
        )?;
        frame_the_vehicle(&mut harness, BorderSide::Arriving);
        let _after = harness
            .capture()?
            .ok_or("the adapter answered the first capture and not the second")?;
        let ride_after = rider_offset_px(&mut harness, BorderSide::Arriving)?;

        let drift = Vec2::new(ride_after.x - ride_before.x, ride_after.y - ride_before.y).length();
        assert!(
            drift <= BORDER_DRIFT_PX,
            "the rider moved {drift} px relative to its vehicle across the crossing ({ride_before:?}              -> {ride_after:?}) — the seat was not re-found under the destination's own local id",
        );
        harness.logout()
    }

    /// How far west of the vehicle its camera stands, in metres — looking east
    /// at it, so the floating deck has sky behind it.
    const VEHICLE_CAMERA_WEST: f32 = 12.0;

    /// Aim the camera at the vehicle the agent is riding, in the current
    /// origin's frame.
    ///
    /// Both regions place their vehicle at the same *region-local* spot, so
    /// this one framing serves either side of the border — which is what makes
    /// the before/after comparison a comparison of the **rider on the deck**
    /// rather than of where the deck is.
    fn frame_the_vehicle(harness: &mut ViewerHarness, side: BorderSide) {
        let deck = side.vehicle_position();
        harness.look_from(
            Vector {
                x: deck.x - VEHICLE_CAMERA_WEST,
                y: deck.y,
                z: BORDER_EYE_Z,
            },
            deck,
        );
    }

    /// Where the own avatar sits on screen **relative to its vehicle**, in
    /// pixels.
    ///
    /// Both are read in the current origin's frame, so the measurement says
    /// nothing about which region either is in — only whether the body is on
    /// the deck. Read from the projection rather than the wire: the question is
    /// where the viewer *drew* the body, which is the only place a lost seat
    /// shows.
    fn rider_offset_px(harness: &mut ViewerHarness, side: BorderSide) -> Result<Vec2, TestError> {
        let deck = side.vehicle_position();
        let vehicle_px = harness
            .project(&[deck])
            .get(0)
            .ok_or("the vehicle is not on the frame — the camera is not looking at it")?;
        let body = own_avatar_px(harness)?;
        Ok(Vec2::new(body.x - vehicle_px.x, body.y - vehicle_px.y))
    }

    /// Where the own avatar's body root projects on the current frame.
    ///
    /// Taken from the entity's transform — where the viewer *put* the body —
    /// and not from any region-space position it was told, because a seated
    /// avatar's position is its offset from a seat and says nothing about
    /// where the seat is.
    ///
    /// Returns the reason rather than `None`: every step here has failed at
    /// least once during this test's development, and "the own avatar has no
    /// world position" says nothing about which.
    fn own_avatar_px(harness: &mut ViewerHarness) -> Result<Vec2, String> {
        let own = harness
            .world()
            .resource::<sl_client_bevy::SlIdentity>()
            .agent_id
            .ok_or_else(|| "the session has no agent id".to_owned())?;
        let anchor = harness
            .world()
            .resource::<crate::world_api::AvatarState>()
            .body_root_of(own)
            .ok_or_else(|| format!("no body root is tracked for {own}"))?;
        let live = harness.world().entities().contains(anchor);
        let anchors = harness
            .app_world_mut()
            .query_filtered::<Entity, With<crate::world_api::AvatarAnchor>>()
            .iter(harness.world())
            .count();
        let at = harness
            .world()
            .get::<Transform>(anchor)
            .map(|transform| transform.translation)
            .ok_or_else(|| {
                format!(
                    "the tracked body root {anchor:?} has no Transform (entity live: {live}, \
                     avatar anchors in the world: {anchors})"
                )
            })?;
        harness
            .project_world(&[at])
            .get(0)
            .ok_or_else(|| format!("the body root at {at:?} does not project onto the frame"))
    }

    // ---------------------------------------------------------------------
    // The catalogue subjects: an NPC, its attachment, its name tag, floating
    // text, a media face, a parcel line and an environment change.
    // ---------------------------------------------------------------------

    /// The disc `radius` metres across, centred on the region point `at`,
    /// projected through the camera that drew the current frame.
    ///
    /// The general form of the framing the subject tests do by hand: a subject
    /// whose own body says how big it is gets its disc from its body, and this
    /// is what a caller uses when it is asking about a patch of *space* — above
    /// a head, over a prim — rather than about an object.
    fn disc_at(
        harness: &mut ViewerHarness,
        at: &Vector,
        radius: f32,
    ) -> Result<Silhouette, TestError> {
        let edge = Vector {
            z: at.z + radius,
            ..at.clone()
        };
        disc_from(&harness.project(&[at.clone(), edge]))
    }

    /// The disc of a fixed **pixel** radius around the region point `at`.
    ///
    /// For a patch of ground, which has no silhouette to derive a radius from
    /// and no size a metre figure would mean anything about: what is wanted is
    /// "a few pixels of the terrain there", and the answer is the same whatever
    /// angle it is seen at.
    fn patch_at(
        harness: &mut ViewerHarness,
        at: &Vector,
        radius_px: f32,
    ) -> Result<Silhouette, TestError> {
        let centre = harness
            .project(std::slice::from_ref(at))
            .get(0)
            .ok_or("the sampled point is not on the frame — the camera is not looking at it")?;
        Ok(Silhouette {
            centre,
            radius: radius_px,
        })
    }

    /// The fraction of `disc` whose pixels changed between the two frames.
    ///
    /// A fraction rather than a count, so a threshold means the same thing for
    /// a disc of any size — the discs here range from a few dozen pixels on an
    /// attachment to a few thousand on an avatar.
    fn changed_share(before: &Frame, after: &Frame, disc: Silhouette) -> f32 {
        let area = core::f32::consts::PI * disc.radius * disc.radius;
        if area <= 0.0 {
            return 0.0;
        }
        crate::pixel_oracle::f32_from_u32(differing_pixels(before, after, Some(disc))) / area
    }

    /// The catalogue NPC's own region position.
    fn npc_position() -> Vector {
        Vector {
            x: sl_fake_grid::fixtures::catalogue::NPC_X,
            y: ROW_Y,
            z: sl_fake_grid::fixtures::catalogue::NPC_Z,
        }
    }

    /// Aim the camera at the catalogue NPC from `distance` metres south of it,
    /// standing on the ground and looking up past it — so everything behind the
    /// body, its attachment and its name tag is sky.
    fn frame_the_npc(harness: &mut ViewerHarness, distance: f32, look_at_z: f32) {
        let at = npc_position();
        harness.look_from(
            Vector {
                x: at.x,
                y: at.y - distance,
                z: SUBJECT_EYE_Z,
            },
            Vector {
                x: at.x,
                y: at.y,
                z: look_at_z,
            },
        );
    }

    /// Aim the camera **down** at the catalogue NPC from close in and above, so
    /// what is behind the body is the *ground*.
    ///
    /// The framing an avatar's own colour has to be read against. The NPC's bake
    /// is [`NPC_BAKE_COLOR`] and a midday sky is blue too, so a body against the
    /// sky is a blue disc whether the bakes arrived or not — where the catalogue's
    /// ground is the brown-and-green Linden detail set, which no marker class
    /// claims.
    ///
    /// [`NPC_BAKE_COLOR`]: sl_fake_grid::fixtures::catalogue::NPC_BAKE_COLOR
    fn frame_the_npc_against_the_ground(harness: &mut ViewerHarness) {
        let at = npc_position();
        harness.look_from(
            Vector {
                x: at.x,
                y: at.y - NPC_GROUND_SOUTH,
                z: NPC_GROUND_EYE_Z,
            },
            Vector {
                x: at.x,
                y: at.y,
                z: at.z + NPC_CHEST_ABOVE_CENTRE,
            },
        );
    }

    /// How far south of the NPC the ground-backed camera stands, in metres.
    const NPC_GROUND_SOUTH: f32 = 3.0;

    /// How high that camera stands, in metres: above the avatar, looking down,
    /// so its whole frame is ground rather than horizon.
    const NPC_GROUND_EYE_Z: f32 = 28.5;

    /// How far the NPC's camera stands from it for a whole-body framing.
    const NPC_DISTANCE: f32 = 6.0;

    /// The radius, in metres, of the disc taken on the NPC's **chest** — small
    /// enough to be inside the torso, so what it measures is the bake and not
    /// the ground beside it.
    const NPC_BAKE_DISC: f32 = 0.15;

    /// How far above the avatar object's centre that chest disc sits, in metres.
    const NPC_CHEST_ABOVE_CENTRE: f32 = 0.4;

    /// The radius, in metres, of the disc the NPC's **motion** is measured in:
    /// most of a 1.9 m avatar, so the arms the twist swings out are inside it.
    const NPC_MOTION_DISC: f32 = 0.9;

    /// How far east of the NPC the ground control patch is sampled, in metres —
    /// clear of the body and of the arms it swings, and of the prim row a
    /// further two metres on.
    const NPC_CONTROL_EAST: f32 = 2.0;

    /// How much of its own chest disc an NPC's bake colour must paint.
    ///
    /// Half: the disc is inscribed in the torso but a torso is not a disc, and
    /// the lighting darkens the side turned away from the sun.
    const BAKE_SHARE: f32 = 0.5;

    /// How much of a disc must change between two captures for the change to be
    /// the subject moving rather than the frame breathing.
    const MOVED_SHARE: f32 = 0.05;

    /// How much of a disc may change between two captures and still count as
    /// **unchanged** — the control every difference check is read against.
    const STILL_SHARE: f32 = 0.01;

    /// Half the catalogue animation's period, in seconds: the gap between the
    /// chest twist's two extremes
    /// ([`sl_test_assets::anim::chest_twist_animation_asset`]).
    const TWIST_HALF_PERIOD: f32 = 1.0;

    /// **An NPC arrives wearing its bakes, and plays its animation.**
    ///
    /// The other-avatar path end to end, which no tier below this one runs: the
    /// `AvatarAppearance` naming five baked textures, the `GetTexture` fetches
    /// behind them, the composited skin on a system body — and, separately, an
    /// `AvatarAnimation` naming a motion the viewer has to fetch over
    /// `ViewerAsset`, decode as a keyframe motion, and drive a skeleton with.
    ///
    /// Two claims, because either alone would pass for the wrong reason. A body
    /// painted [`NPC_BAKE_COLOR`] says the bakes arrived but not that anything
    /// animates; two captures differing says something moved but not that it
    /// was an avatar. The second is measured against a **ground control patch**
    /// of the same size beside it: a frame where everything changed is a frame
    /// where the clock moved, not one where the NPC did.
    ///
    /// The clock is held for exactly this reason. The motion loops every two
    /// seconds with its extremes a second apart, so the gap between the two
    /// captures has to be a number this test chose — measured in wall time it
    /// would be however long a settle took, and a loop sampled a whole period
    /// apart is the same pose twice.
    ///
    /// [`NPC_BAKE_COLOR`]: sl_fake_grid::fixtures::catalogue::NPC_BAKE_COLOR
    #[test]
    fn an_npc_arrives_with_its_bakes_and_plays_its_animation() -> Result<(), TestError> {
        use sl_fake_grid::fixtures::catalogue::NPC_LOCAL_ID;
        let mut harness = ViewerHarness::start(sl_fake_grid::catalogue())?;
        // The tag over the NPC's head would sit in the sky control disc, and it
        // is another test's subject.
        harness.set_setting(
            crate::name_tag_billboard::SETTING_SHOW_NAME_TAGS,
            sl_settings::SettingValue::Bool(false),
        );
        harness.login()?;
        harness.wait_event("the catalogue NPC's body", |event| match event {
            sl_client_bevy::SlSessionEvent::ObjectAdded(object)
            | sl_client_bevy::SlSessionEvent::ObjectUpdated(object)
                if object.local_id == NPC_LOCAL_ID =>
            {
                Some(())
            }
            _ => None,
        })?;
        frame_the_npc_against_the_ground(&mut harness);
        harness.hold_clock();
        let Some(first) = harness.capture_after(0.0)? else {
            no_adapter("the NPC appearance and animation check");
            return Ok(());
        };

        // Read off the **rendered** body rather than the position the grid
        // named: the viewer sets an avatar's feet on the terrain, so a height
        // measured from the object's own centre would be a metre out.
        let root = npc_body_root(&harness)?;
        let bake = world_disc(
            &mut harness,
            Vec3::new(root.x, root.y + NPC_CHEST_ABOVE_ROOT, root.z),
            NPC_BAKE_DISC,
        )?;
        let share = coverage(&first, bake, Marker::Blue);
        assert!(
            share > BAKE_SHARE,
            "the NPC paints only {share} of its own chest in blue — its baked textures never \
             reached the body"
        );

        let body = world_disc(
            &mut harness,
            Vec3::new(root.x, root.y + NPC_CHEST_ABOVE_ROOT, root.z),
            NPC_MOTION_DISC,
        )?;
        let ground = world_disc(
            &mut harness,
            Vec3::new(root.x + NPC_CONTROL_EAST, root.y, root.z),
            NPC_MOTION_DISC,
        )?;
        let second = harness
            .capture_after(TWIST_HALF_PERIOD)?
            .ok_or("the adapter answered the first capture and not the second")?;
        let moved = changed_share(&first, &second, body);
        let still = changed_share(&first, &second, ground);
        assert!(
            moved > MOVED_SHARE,
            "only {moved} of the NPC's own disc changed over half the twist's period — the \
             animation the grid named is not driving the skeleton"
        );
        assert!(
            still < STILL_SHARE,
            "the ground beside the NPC changed by {still} over the same second, so {moved} of \
             the body changing says nothing about the avatar"
        );
        harness.logout()
    }

    /// **An avatar on a grid that does not bake still has a skin.**
    ///
    /// The other half of [`an_npc_arrives_with_its_bakes_and_plays_its_animation`]:
    /// the same NPC on a grid imitating OpenSim, where nobody central-bakes.
    /// The grid names no `agent_appearance_service`, sets no central-bake
    /// protocol bit, grants no `UpdateAvatarAppearance` and stamps no
    /// `AppearanceData` block, so the very same baked ids have to reach the
    /// body by a completely different road — an ordinary `GetTexture` fetch by
    /// asset id, the road a client-baking grid's textures travel.
    ///
    /// This is the test the divergence needed, and it is a *picture* test for a
    /// reason. Withdrawing the appearance service is the half of the change
    /// that is easy to get wrong in the direction nothing reports: a viewer
    /// that has decided an avatar is server-baked and finds no service URL asks
    /// for no bake at all — `LLVOAvatar::getImageURL` returns an empty string
    /// rather than a request that fails — and the avatar stays a cloud with
    /// nothing in the log. There is no event to wait for and no warning to
    /// assert on. Only the pixels say whether the skin arrived.
    ///
    /// The animation half is [`an_npc_arrives_with_its_bakes_and_plays_its_animation`]'s
    /// and is not repeated: nothing about who composites a skin touches what
    /// drives a skeleton.
    ///
    /// [`NPC_BAKE_COLOR`]: sl_fake_grid::fixtures::catalogue::NPC_BAKE_COLOR
    #[test]
    fn an_npc_wears_its_bakes_on_a_grid_that_does_not_bake() -> Result<(), TestError> {
        use sl_fake_grid::fixtures::catalogue::NPC_LOCAL_ID;
        let mut harness = ViewerHarness::start_imitating(
            sl_fake_grid::catalogue(),
            sl_fake_grid::ImitatedGrid::OpenSim,
        )?;
        harness.set_setting(
            crate::name_tag_billboard::SETTING_SHOW_NAME_TAGS,
            sl_settings::SettingValue::Bool(false),
        );
        harness.login()?;
        // The grid this one is imitating runs no bake service, and says so the
        // only way a login can: by naming none.
        let service = harness
            .world()
            .resource::<sl_client_bevy::SlIdentity>()
            .agent_appearance_service
            .clone();
        assert!(
            service.is_none(),
            "a grid imitating OpenSim named an appearance service: {service:?}"
        );
        harness.wait_event("the catalogue NPC's body", |event| match event {
            sl_client_bevy::SlSessionEvent::ObjectAdded(object)
            | sl_client_bevy::SlSessionEvent::ObjectUpdated(object)
                if object.local_id == NPC_LOCAL_ID =>
            {
                Some(())
            }
            _ => None,
        })?;
        frame_the_npc_against_the_ground(&mut harness);
        harness.hold_clock();
        let Some(frame) = harness.capture_after(0.0)? else {
            no_adapter("the client-baked appearance check");
            return Ok(());
        };
        let root = npc_body_root(&harness)?;
        let bake = world_disc(
            &mut harness,
            Vec3::new(root.x, root.y + NPC_CHEST_ABOVE_ROOT, root.z),
            NPC_BAKE_DISC,
        )?;
        let share = coverage(&frame, bake, Marker::Blue);
        assert!(
            share > BAKE_SHARE,
            "the NPC paints only {share} of its own chest in blue on a grid that names no \
             appearance service — the baked ids never reached the body by asset id"
        );
        harness.logout()
    }

    /// **An appearance that says nothing does not undress an avatar.**
    ///
    /// Two messages a simulator does send, neither of which describes a new
    /// look, sent over the wire to the catalogue NPC once it is wearing its blue
    /// bakes:
    ///
    /// 1. an `AvatarAppearance` with **no visual params** and an empty texture
    ///    entry — which the reference discards whole
    ///    (`LLVOAvatar::processAvatarAppearance`), and which Second Life sends
    ///    for the agent's own avatar now and then;
    /// 2. one that does carry the params but has every baked slot at
    ///    `IMG_DEFAULT_AVATAR`, "not baked yet" — where the reference keeps each
    ///    region's last defined bake (`applyParsedAppearanceMessage`).
    ///
    /// After each the chest must still be blue. A viewer that applied either
    /// replaced the bakes with none and drew the untextured body instead, for
    /// as long as no further appearance came — the hair dome that stayed on the
    /// default look for a whole session (viewer-hair-dome-stays-grey).
    #[test]
    fn an_appearance_that_says_nothing_keeps_the_bakes() -> Result<(), TestError> {
        use sl_fake_grid::fixtures::catalogue::NPC_LOCAL_ID;
        let mut harness = ViewerHarness::start(sl_fake_grid::catalogue())?;
        harness.set_setting(
            crate::name_tag_billboard::SETTING_SHOW_NAME_TAGS,
            sl_settings::SettingValue::Bool(false),
        );
        harness.login()?;
        harness.wait_event("the catalogue NPC's body", |event| match event {
            sl_client_bevy::SlSessionEvent::ObjectAdded(object)
            | sl_client_bevy::SlSessionEvent::ObjectUpdated(object)
                if object.local_id == NPC_LOCAL_ID =>
            {
                Some(())
            }
            _ => None,
        })?;
        frame_the_npc_against_the_ground(&mut harness);
        harness.hold_clock();
        let Some(frame) = harness.capture_after(0.0)? else {
            no_adapter("the empty-appearance check");
            return Ok(());
        };
        let root = npc_body_root(&harness)?;
        let chest = world_disc(
            &mut harness,
            Vec3::new(root.x, root.y + NPC_CHEST_ABOVE_ROOT, root.z),
            NPC_BAKE_DISC,
        )?;
        let share = coverage(&frame, chest, Marker::Blue);
        assert!(
            share > BAKE_SHARE,
            "the NPC paints only {share} of its chest in blue before anything was sent — the \
             premise of this test does not hold"
        );

        let worn = sl_fake_grid::fixtures::catalogue::npc().appearance_record();
        let empty = sl_client_bevy::AvatarAppearance {
            texture_entry: sl_client_bevy::TextureEntry { faces: Vec::new() },
            visual_params: Vec::new(),
            ..worn.clone()
        };
        let unbaked = sl_client_bevy::AvatarAppearance {
            texture_entry: sl_client_bevy::TextureEntry {
                faces: vec![
                    sl_client_bevy::TextureFace::new(sl_client_bevy::TextureKey::from(
                        sl_client_bevy::avatar_texture::IMG_DEFAULT_AVATAR,
                    ));
                    sl_client_bevy::avatar_texture::COUNT
                ],
            },
            ..worn
        };
        for (name, appearance) in [
            ("no visual params", empty),
            ("every bake not baked yet", unbaked),
        ] {
            let agent = harness.agent()?;
            let now = agent.now();
            harness.grid(agent.with_sim(|sim| sim.send_avatar_appearance(&appearance, now)))?;
            harness.mark(name)?;
            harness.wait_marker(name)?;
            let frame = harness
                .capture_after(0.0)?
                .ok_or("the adapter answered the first capture and not a later one")?;
            let share = coverage(&frame, chest, Marker::Blue);
            assert!(
                share > BAKE_SHARE,
                "after an appearance with {name}, the NPC paints only {share} of its chest in \
                 blue — the message replaced its bakes with none"
            );
        }
        harness.logout()
    }

    /// **An empty appearance for our own avatar is refreshed.**
    ///
    /// The reference's answer when the grid sends the agent an appearance with
    /// no visual params after a real one ("Empty appearance for self. Forcing a
    /// refresh", `LLAppearanceMgr::syncCofVersionAndRefresh`): bump the Current
    /// Outfit Folder version over `IncrementCOFVersion`, then ask the grid to
    /// bake at the version it answered. Both halves are observed where they
    /// land — the viewer's session hears the increment's reply, and the grid
    /// receives a bake request naming that very version.
    #[test]
    fn an_empty_own_appearance_asks_the_grid_to_rebake() -> Result<(), TestError> {
        let mut harness = ViewerHarness::start(sl_fake_grid::catalogue())?;
        harness.login()?;
        let own = harness
            .world()
            .resource::<sl_client_bevy::SlIdentity>()
            .agent_id
            .ok_or("the viewer has no agent id after login")?;
        // The grid's own appearance for us has to have arrived first: an empty
        // one before any real one is not a lost appearance.
        harness.wait_event("our own appearance", |event| match event {
            sl_client_bevy::SlSessionEvent::AvatarAppearance(appearance)
                if appearance.avatar_id == own && appearance.has_visual_params() =>
            {
                Some(())
            }
            _ => None,
        })?;

        let agent = harness.agent()?;
        let mut grid_events = agent.events();
        let empty = sl_client_bevy::AvatarAppearance {
            avatar_id: own,
            is_trial: false,
            texture_entry: sl_client_bevy::TextureEntry { faces: Vec::new() },
            visual_params: Vec::new(),
            appearance_version: Some(1),
            cof_version: Some(1),
            appearance_flags: Some(0),
            hover_height: None,
            attachments: Vec::new(),
        };
        let now = agent.now();
        harness.grid(agent.with_sim(|sim| sim.send_avatar_appearance(&empty, now)))?;

        let version =
            harness.wait_event("the COF version increment's reply", |event| match event {
                sl_client_bevy::SlSessionEvent::CofVersionIncremented { version } => Some(*version),
                _ => None,
            })?;
        let version = version.ok_or("the grid's IncrementCOFVersion reply named no version")?;
        harness.run_until(
            &format!("the grid to be asked for a bake at COF version {version}"),
            |_harness| loop {
                match grid_events.try_recv() {
                    Ok(sl_proto::ServerEvent::ServerAppearanceRequested { cof_version })
                        if cof_version == version =>
                    {
                        break Some(());
                    }
                    Ok(_other) => {}
                    Err(_empty) => break None,
                }
            },
        )?;
        harness.logout()
    }

    /// How high a hover height lifts the two avatars of the test below, in
    /// metres.
    const HOVER: f32 = 0.5;

    /// How many frames a lifted avatar has to stay up: enough for the
    /// dead-reckoner's easing to have undone a lift it does not know of.
    const HOVER_HELD_FRAMES: usize = 60;

    /// How high `agent`'s body root is drawn, in metres, once it is drawn as a
    /// body.
    fn body_height(harness: &ViewerHarness, agent: sl_client_bevy::AgentKey) -> Option<f32> {
        let state = harness.world().resource::<crate::world_api::AvatarState>();
        // The shape has to have resolved, as it moves the root too.
        let _resolved = state.deformations(agent)?;
        let anchor = state.body_root_of(agent)?;
        harness
            .world()
            .get::<Transform>(anchor)
            .map(|transform| transform.translation.y)
    }

    /// **A hover height lifts an avatar that stands still, and it stays up.**
    ///
    /// Our own avatar takes it from its settings, the NPC from its appearance.
    /// Neither moves, so no object update follows to place it again. What is
    /// asked is that the frames after the lift keep it: the dead-reckoner
    /// writes a body's position every frame, and it used to write back the
    /// position from before a re-plant.
    #[test]
    fn a_hover_height_lifts_a_standing_avatar_and_it_stays_up() -> Result<(), TestError> {
        let mut harness = ViewerHarness::start(sl_fake_grid::catalogue())?;
        harness.login()?;
        let own = harness
            .world()
            .resource::<sl_client_bevy::SlIdentity>()
            .agent_id
            .ok_or("the viewer has no agent id after login")?;
        let npc = sl_client_bevy::AgentKey::from(sl_fake_grid::fixtures::catalogue::NPC_AGENT);
        harness.wait_event("our own appearance", |event| match event {
            sl_client_bevy::SlSessionEvent::AvatarAppearance(appearance)
                if appearance.avatar_id == own && appearance.has_visual_params() =>
            {
                Some(())
            }
            _ => None,
        })?;
        // Both bodies shaped, and neither moving any more.
        let mut last = None;
        let mut still = 0_usize;
        let (own_before, npc_before) =
            harness.run_until("both avatars to stand still", |harness| {
                let now = (body_height(harness, own)?, body_height(harness, npc)?);
                let moved = last.replace(now).is_none_or(|(own, npc): (f32, f32)| {
                    (own - now.0).abs() > 1.0e-4 || (npc - now.1).abs() > 1.0e-4
                });
                still = if moved { 0 } else { still.saturating_add(1) };
                (still >= HOVER_HELD_FRAMES).then_some(now)
            })?;

        harness
            .app
            .world_mut()
            .resource_mut::<crate::settings::ViewerSettings>()
            .set_account(
                sl_viewer_settings::keys::hover_height::SETTING_HOVER_HEIGHT,
                sl_settings::SettingValue::F32(HOVER),
            );
        let hovering = sl_client_bevy::AvatarAppearance {
            hover_height: Some(Vector {
                x: 0.0,
                y: 0.0,
                z: HOVER,
            }),
            ..sl_fake_grid::fixtures::catalogue::npc().appearance_record()
        };
        let agent = harness.agent()?;
        let now = agent.now();
        harness.grid(agent.with_sim(|sim| sim.send_avatar_appearance(&hovering, now)))?;

        harness.run_until("both hover offsets to arrive", |harness| {
            let state = harness.world().resource::<crate::world_api::AvatarState>();
            (state.hover_offset(own) > 0.0 && state.hover_offset(npc) > 0.0).then_some(())
        })?;
        let mut held = 0_usize;
        harness.run_until("the frames after the lift", |_harness| {
            held = held.saturating_add(1);
            (held >= HOVER_HELD_FRAMES).then_some(())
        })?;
        for (name, agent, before) in [
            ("our own avatar", own, own_before),
            ("the NPC", npc, npc_before),
        ] {
            let after = body_height(&harness, agent).ok_or("an avatar lost its body")?;
            let lift = after - before;
            assert!(
                (lift - HOVER).abs() < 0.01,
                "{name} stands {lift} m higher after a hover height of {HOVER} m"
            );
        }
        harness.logout()
    }

    /// How far apart the pick and the old ray cast must be for a point to show
    /// the difference, in metres: more than the thickness of an arm.
    const POSED_MISS: f32 = 0.3;

    /// Where the nearest thing a `MeshRayCast` through `at` finds is, water
    /// aside: what the Alt-click focused on before it asked the shader picker.
    /// It tests a skinned mesh in its unposed shape, if it tests it at all.
    fn ray_cast_point(harness: &mut ViewerHarness, at: Vec2) -> Result<Option<Vec3>, TestError> {
        use bevy::ecs::system::SystemState;
        use sl_viewer_world_scene::water::WaterCell;

        /// What the cast reads, as one named `SystemState` tuple.
        type CastParams<'w, 's> = (
            Query<'w, 's, (&'static Camera, &'static GlobalTransform), With<ViewerCamera>>,
            Query<'w, 's, (), With<WaterCell>>,
            MeshRayCast<'w, 's>,
        );

        let mut params: SystemState<CastParams> = SystemState::new(harness.app_world_mut());
        let (cameras, water, mut ray_cast) = params
            .get_mut(harness.app_world_mut())
            .map_err(|error| format!("system params: {error}"))?;
        let (camera, transform) = cameras.single()?;
        let ray = camera
            .viewport_to_world(transform, at)
            .map_err(|error| format!("no ray through {at}: {error}"))?;
        let filter = |entity: Entity| !water.contains(entity);
        Ok(ray_cast
            .cast_ray(ray, &MeshRayCastSettings::default().with_filter(&filter))
            .first()
            .map(|(_entity, hit)| hit.point))
    }

    /// What the shader picker finds at `at`.
    fn probe(
        harness: &mut ViewerHarness,
        at: Vec2,
    ) -> Result<Option<crate::world_api::ProbeHit>, TestError> {
        use crate::world_api::PickProbes;
        let id = harness
            .app_world_mut()
            .resource_mut::<PickProbes>()
            .request(at);
        harness.run_until("the pick probe's answer", |harness| {
            harness
                .app_world_mut()
                .resource_mut::<PickProbes>()
                .take_answer(id)
        })
    }

    /// **An Alt-click on a posed avatar focuses on the avatar as it is drawn.**
    ///
    /// The focus used to come from a ray cast against the avatar's unposed
    /// shape. So the test first looks for a point where the two differ: the
    /// shader picker finds the twisted NPC, and the ray cast finds something
    /// well away from that. Without such a point the click would prove nothing.
    /// The clock is held, so that the pose that was probed is the one clicked.
    #[test]
    fn an_alt_click_focuses_on_a_posed_avatar_as_drawn() -> Result<(), TestError> {
        use crate::camera::FocusTarget;
        use crate::world_api::{CameraRig, ProbeTarget};
        use bevy::input::keyboard::Key;
        use sl_fake_grid::fixtures::catalogue::{NPC_AGENT, NPC_LOCAL_ID};
        use sl_viewer_ui_core::synthetic_input::InputAction;

        let mut harness = ViewerHarness::start_in_with(
            vec![sl_fake_grid::catalogue().into_region(RegionConfig::default())],
            HarnessOptions::in_offscreen_window(UVec2::new(1280, 720)),
        )?;
        harness.login()?;
        harness.wait_event("the catalogue NPC's body", |event| match event {
            sl_client_bevy::SlSessionEvent::ObjectAdded(object)
            | sl_client_bevy::SlSessionEvent::ObjectUpdated(object)
                if object.local_id == NPC_LOCAL_ID =>
            {
                Some(())
            }
            _ => None,
        })?;
        frame_the_npc_against_the_ground(&mut harness);
        harness.hold_clock();
        // Half a period on, which is a pose other than the first capture's
        // whatever moment of the loop that was.
        if harness.capture_after(TWIST_HALF_PERIOD)?.is_none() {
            no_adapter("the Alt-click on a posed avatar");
            return Ok(());
        }

        // The flycam framed the NPC; the Alt-click is third person's. The same
        // eye, orbiting the NPC's chest.
        let root = npc_body_root(&harness)?;
        let chest = Vec3::new(root.x, root.y + NPC_CHEST_ABOVE_ROOT, root.z);
        {
            let world = harness.app_world_mut();
            let mut cameras =
                world.query_filtered::<(&Transform, &mut CameraRig), With<ViewerCamera>>();
            let (eye, mut rig) = cameras.single_mut(world)?;
            let eye = eye.translation;
            rig.set_point_offset(Vec3::new(eye.x - chest.x, eye.y - chest.y, eye.z - chest.z));
            rig.resnap();
            *world.resource_mut::<FocusTarget>() = FocusTarget::Point(chest);
            *world.resource_mut::<CameraMode>() = CameraMode::ThirdPerson;
        }
        harness
            .capture()?
            .ok_or("the adapter answered the first capture and not the second")?;

        // Every tenth of a metre either side of the body, from the waist to
        // above the shoulders, which is where its arms are drawn.
        let agent = sl_client_bevy::AgentKey::from(NPC_AGENT);
        let points: Vec<Vec3> = [0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8_f32]
            .into_iter()
            .flat_map(|out| [out, -out])
            .flat_map(|across| {
                [0.9, 1.0, 1.1, 1.2, 1.3, 1.4, 1.5_f32]
                    .map(|up| Vec3::new(root.x + across, root.y + up, root.z))
            })
            .collect();
        let projected = harness.project_world(&points);
        let mut found = None;
        for index in 0..points.len() {
            let Some(at) = projected.get(index) else {
                continue;
            };
            let Some(hit) = probe(&mut harness, at)? else {
                continue;
            };
            if hit.target != (ProbeTarget::Avatar { agent, worn: None }) {
                continue;
            }
            let cast = ray_cast_point(&mut harness, at)?;
            if cast.is_none_or(|cast| cast.distance(hit.world_point) > POSED_MISS) {
                found = Some((at, hit.world_point, cast));
                break;
            }
        }
        let (at, drawn, cast) = found.ok_or(
            "no point of the posed NPC is one the old ray cast missed, so a click proves nothing",
        )?;

        perform(
            &mut harness,
            InputAction::key_down(KeyCode::AltLeft, Key::Alt, None)
                .then(InputAction::click(at, MouseButton::Left))
                .then(InputAction::key_up(KeyCode::AltLeft, Key::Alt)),
        )?;
        let focus = harness.run_until("the Alt-click's focus", |harness| {
            match *harness.world().resource::<FocusTarget>() {
                FocusTarget::Point(point) if point != chest => Some(point),
                _ => None,
            }
        })?;
        assert!(
            focus.distance(drawn) < 0.02,
            "the focus is at {focus} and the NPC is drawn at {drawn}; the ray cast would have \
             put it at {cast:?}"
        );
        harness.logout()
    }

    /// How far above the **rendered** body root the NPC's chest sits, in metres:
    /// a little over two thirds of a 1.9 m avatar.
    const NPC_CHEST_ABOVE_ROOT: f32 = 1.35;

    /// Where the viewer has actually put the catalogue NPC's body, in Bevy world
    /// space — the anchor the avatar's parts hang off.
    fn npc_body_root(harness: &ViewerHarness) -> Result<Vec3, TestError> {
        let agent = sl_client_bevy::AgentKey::from(sl_fake_grid::fixtures::catalogue::NPC_AGENT);
        let anchor = harness
            .world()
            .resource::<crate::world_api::AvatarState>()
            .body_root_of(agent)
            .ok_or("no body root is tracked for the catalogue NPC")?;
        harness
            .world()
            .get::<GlobalTransform>(anchor)
            .map(|transform| transform.translation())
            .ok_or_else(|| {
                "the catalogue NPC's body root has no GlobalTransform — it is still a \
                 placeholder sphere, so the avatar assets never loaded"
                    .into()
            })
    }

    /// How far the NPC's camera stands from it while the attachment is watched,
    /// in metres: close, so a quarter-metre box still covers a disc worth
    /// classifying.
    const ATTACHMENT_DISTANCE: f32 = 3.0;

    /// The radius, in metres, of the disc taken on the NPC's worn box — half
    /// its body, so the disc is inscribed in it.
    const ATTACHMENT_DISC: f32 = 0.12;

    /// How far east the NPC is moved, in metres.
    ///
    /// A metre: far enough that the box's old and new discs do not overlap
    /// (they are a quarter of a metre across), near enough that both are on a
    /// frame taken from three metres away.
    const ATTACHMENT_MOVE: f32 = 1.0;

    /// How much a projected world position may disagree with the metre figure
    /// the grid moved the avatar by.
    const MOVE_TOLERANCE_M: f32 = 0.05;

    /// **An attachment follows its avatar when the avatar is moved.**
    ///
    /// The claim an attachment *is*: the grid moves the wearer's body and says
    /// nothing at all about the worn prim, whose own update never comes again —
    /// so the box is over the new head only if the viewer is composing it onto
    /// the skeleton rather than onto the region.
    ///
    /// Both halves are asserted. In the ECS, the entity the viewer drew the box
    /// as moved by the distance the body did; in the picture, the checker is on
    /// the box's new disc and gone from where it used to be. The second is what
    /// catches a viewer that moved the *transform* while the rendered face
    /// stayed behind.
    ///
    /// The clock is held throughout: the NPC is playing a chest twist that
    /// swings its head, and an attachment measured across a running animation
    /// would move for two reasons at once.
    #[test]
    fn an_attachment_follows_its_avatar_across_a_scripted_move() -> Result<(), TestError> {
        use sl_fake_grid::fixtures::catalogue::{NPC_AGENT, NPC_ATTACHMENT_LOCAL_ID};
        let mut harness = ViewerHarness::start(sl_fake_grid::catalogue())?;
        // The tag hangs over the head, which is exactly where the worn box is.
        harness.set_setting(
            crate::name_tag_billboard::SETTING_SHOW_NAME_TAGS,
            sl_settings::SettingValue::Bool(false),
        );
        harness.login()?;
        harness.wait_event("the NPC's attachment", |event| match event {
            sl_client_bevy::SlSessionEvent::ObjectAdded(object)
            | sl_client_bevy::SlSessionEvent::ObjectUpdated(object)
                if object.local_id == NPC_ATTACHMENT_LOCAL_ID =>
            {
                Some(())
            }
            _ => None,
        })?;
        // Aimed at the head rather than the middle of the body, so the worn box
        // is in the centre of the frame both before and after the move.
        let head_z = npc_position().z + 1.2;
        frame_the_npc(&mut harness, ATTACHMENT_DISTANCE, head_z);
        harness.hold_clock();
        let Some(before) = harness.capture_after(0.0)? else {
            no_adapter("the attachment check");
            return Ok(());
        };
        let worn_before = attachment_world_position(&mut harness)?;
        let disc_before = world_disc(&mut harness, worn_before, ATTACHMENT_DISC)?;
        for marker in [Marker::Red, Marker::Green] {
            let share = coverage(&before, disc_before, marker);
            assert!(
                share > CHECKER_SHARE,
                "the NPC's worn box paints only {share} of its own disc in {} to begin with, so \
                 its following anything would prove nothing",
                marker.name()
            );
        }

        // The grid moves the **body**, and only the body: the attachment's own
        // update is never sent again.
        let agent = harness.agent()?;
        let now = agent.now();
        harness.grid(agent.with_world(|world, sim| {
            let Some(npc) = world
                .npcs
                .iter_mut()
                .find(|npc| npc.agent_id().uuid() == NPC_AGENT)
            else {
                return Ok(());
            };
            npc.position.x += ATTACHMENT_MOVE;
            let body = npc.avatar_prim();
            sim.send_object_update(&[body], REAL_TIME_DILATION, now)
        }))?;
        harness.mark("moved")?;
        harness.wait_marker("moved")?;

        // The same framing, carried east with the avatar — so the box is in the
        // middle of the frame again and the place it *used* to be is still on
        // it, a metre to the west.
        let at = npc_position();
        harness.look_from(
            Vector {
                x: at.x + ATTACHMENT_MOVE,
                y: at.y - ATTACHMENT_DISTANCE,
                z: SUBJECT_EYE_Z,
            },
            Vector {
                x: at.x + ATTACHMENT_MOVE,
                y: at.y,
                z: head_z,
            },
        );
        let after = harness
            .capture_after(0.0)?
            .ok_or("the adapter answered the first capture and not the second")?;
        let worn_after = attachment_world_position(&mut harness)?;

        let moved = Vec3::new(
            worn_after.x - worn_before.x,
            worn_after.y - worn_before.y,
            worn_after.z - worn_before.z,
        );
        let expected = sl_viewer_kit::coords::sl_to_bevy_vec(&Vector {
            x: ATTACHMENT_MOVE,
            y: 0.0,
            z: 0.0,
        });
        assert!(
            moved.abs_diff_eq(expected, MOVE_TOLERANCE_M),
            "the worn box moved {moved:?} while its wearer moved {expected:?} — the attachment is \
             not riding the body"
        );

        let disc_after = world_disc(&mut harness, worn_after, ATTACHMENT_DISC)?;
        let stale = world_disc(&mut harness, worn_before, ATTACHMENT_DISC)?;
        for marker in [Marker::Red, Marker::Green] {
            let share = coverage(&after, disc_after, marker);
            assert!(
                share > CHECKER_SHARE,
                "after the move the worn box paints only {share} of its disc in {} — the viewer \
                 moved the attachment's transform but not the face it draws",
                marker.name()
            );
            let left = coverage(&after, stale, marker);
            assert!(
                left < KILLED_SHARE,
                "the worn box still paints {left} of its *old* disc in {} — it was copied rather \
                 than carried",
                marker.name()
            );
        }
        harness.logout()
    }

    /// The physics time dilation a fixture update reports: real time, the same
    /// figure the fake grid's own arrival burst sends.
    const REAL_TIME_DILATION: u16 = 0xFFFF;

    /// Where the viewer has actually **drawn** the catalogue NPC's worn box, in
    /// Bevy world space.
    ///
    /// Read off the rendered entity rather than computed from the wire, because
    /// an attachment has no region position of its own: what the grid sent is
    /// an offset from a joint, and where that lands is the whole question.
    fn attachment_world_position(harness: &mut ViewerHarness) -> Result<Vec3, TestError> {
        use sl_fake_grid::fixtures::catalogue::NPC_ATTACHMENT_LOCAL_ID;
        let mut objects = harness
            .app_world_mut()
            .query::<(&crate::world_api::SceneObject, &GlobalTransform)>();
        objects
            .iter(harness.world())
            .find_map(|(object, transform)| {
                (object.scoped_id.id == NPC_ATTACHMENT_LOCAL_ID).then(|| transform.translation())
            })
            .ok_or_else(|| "the NPC's worn box has no entity in the world".into())
    }

    /// The disc `radius` metres across around a **Bevy world** position — the
    /// [`disc_at`] of something the viewer placed rather than something the grid
    /// named.
    fn world_disc(
        harness: &mut ViewerHarness,
        at: Vec3,
        radius: f32,
    ) -> Result<Silhouette, TestError> {
        disc_from(&harness.project_world(&[at, Vec3::new(at.x, at.y + radius, at.z)]))
    }

    /// How far, in pixels, a subject's centroid may move across a teleport.
    ///
    /// Two, as the task states it — the same tolerance the border crossing
    /// keeps, and for the same reason: the projection is float maths over an
    /// origin that moved by ten regions.
    const TELEPORT_DRIFT_PX: f32 = 2.0;

    /// **A teleport puts the destination's scene exactly where it belongs.**
    ///
    /// A crossing re-bases the scene it already has; a teleport throws it away
    /// and builds the next one from nothing, on a fresh circuit, at a new
    /// origin. Both regions here are the catalogue, so the same framing — stated
    /// in region metres, which is the frame that survives — should photograph
    /// the same picture twice. Its subject's centroid landing within two pixels
    /// of where it was is the arrival origin being right; nothing coarser would
    /// notice a scene built a metre out.
    ///
    /// The purge is asserted alongside, because without it the claim is empty:
    /// a viewer that kept the old region's objects would have the *old*
    /// checker at those pixels and pass a centroid check by never having moved.
    #[test]
    fn a_teleport_keeps_the_subject_where_it_is() -> Result<(), TestError> {
        let subject = entry("checker-box").ok_or("the catalogue has no checker-box")?;
        let mut harness = ViewerHarness::start_in(vec![
            sl_fake_grid::catalogue().into_region(RegionConfig::default()),
            sl_fake_grid::catalogue().into_region(RegionConfig {
                name: "Fake Region East".to_owned(),
                grid_x: RegionConfig::default().grid_x.saturating_add(10),
                ..RegionConfig::default()
            }),
        ])?;
        harness.login()?;
        let Some((before, disc)) = frame_subject(&mut harness, &subject)? else {
            no_adapter("the teleport continuity check");
            return Ok(());
        };
        let was = centroid(&before, disc, Marker::Red)
            .ok_or("the checker is not in the picture to begin with")?;
        let source_circuits = tracked_circuits(&harness);
        assert!(
            !source_circuits.is_empty(),
            "nothing was streamed before the teleport, so nothing could be left behind"
        );

        harness.teleport_to(
            "Fake Region East",
            sl_proto::RegionCoordinates::new(128.0, ROW_Y - SUBJECT_DISTANCE, SUBJECT_EYE_Z + 1.0),
        )?;
        let Some((after, disc_after)) = frame_subject(&mut harness, &subject)? else {
            return Err("the adapter answered the first capture and not the second".into());
        };
        let now = centroid(&after, disc_after, Marker::Red)
            .ok_or("the destination's checker is not in the picture")?;

        wait_for_circuits_to_leave(&mut harness, &source_circuits)?;

        let drift = Vec2::new(now.x - was.x, now.y - was.y).length();
        assert!(
            drift <= TELEPORT_DRIFT_PX,
            "the same subject landed {drift} px away after the teleport ({was:?} -> {now:?}) — the \
             destination's scene was not built on the destination's origin"
        );
        harness.logout()
    }

    /// Step frames until every circuit in `source` has left the object store.
    ///
    /// Two mechanisms empty it and neither is done when the arrival is. The
    /// `world_reset` purge takes the store on the `RegionChanged` frame — but
    /// the source circuit is still **live** at that moment, and goes on
    /// streaming until the grid retires it, which it does only once the
    /// destination has confirmed the arrival. So an update that was already in
    /// flight can land *after* the purge and put the departed region back in the
    /// store, and only retirement closes that window. Both are strictly after
    /// the `RegionChanged` that [`ViewerHarness::teleport_to`] waits for, and
    /// after the quiet [`ViewerHarness::capture`] waits for, since "quiet" means
    /// a region is up and no asset work is outstanding and says nothing about a
    /// circuit that is on its way out.
    ///
    /// So a test that asserts the store is clean the moment it gets a frame is
    /// sampling a value that has not settled, and whether it has is a matter of
    /// how many frames fitted in a wall-clock budget — which is exactly why
    /// these tests failed under parallel load and passed alone
    /// (`viewer-full-stack-teleport-leftover-race`). Waiting for the
    /// postcondition itself makes it deterministic without weakening it: a
    /// removal that never happens still fails, as a timeout carrying the
    /// harness's full report.
    fn wait_for_circuits_to_leave(
        harness: &mut ViewerHarness,
        source: &[sl_proto::CircuitId],
    ) -> Result<(), TestError> {
        harness.run_until(
            "the departed region's objects to leave the store",
            |harness| {
                tracked_circuits(harness)
                    .into_iter()
                    .all(|circuit| !source.contains(&circuit))
                    .then_some(())
            },
        )
    }

    /// Every circuit the viewer currently has tracked objects from.
    ///
    /// A region's identity as the object store keeps it: a teleport opens a
    /// fresh circuit, so "an object from a circuit that was live before the
    /// teleport" is exactly an object the purge should have taken.
    fn tracked_circuits(harness: &ViewerHarness) -> Vec<sl_proto::CircuitId> {
        let mut circuits: Vec<sl_proto::CircuitId> = harness
            .world()
            .resource::<crate::world_api::ObjectState>()
            .objects()
            .keys()
            .map(|scoped| scoped.circuit)
            .collect();
        circuits.sort_unstable();
        circuits.dedup();
        circuits
    }

    /// How much of a solid-textured prim's own disc its colour must paint.
    ///
    /// Higher than the checker's share, because a solid has only one colour to
    /// find where a checker splits its disc between two.
    const SOLID_SHARE: f32 = 0.4;

    /// The radius, in metres, of the disc taken on the arrival scene's prim —
    /// inscribed in its one-metre body, as the catalogue subjects' discs are.
    const ARRIVAL_DISC: f32 = 0.35;

    /// **A teleport leaves nothing of the region it left behind.**
    ///
    /// Three leaks in one check, because they are three ways for the same
    /// mistake to show. The destination is ten regions away — not a neighbour,
    /// so nothing of the source has any business being connected — and the
    /// teleport is taken while the source's assets are *still arriving*, which
    /// is when a purge has the most to get wrong.
    ///
    /// What is asserted: no object from a circuit that was live before the
    /// teleport is still tracked; the scene owes no asset work (a fetch left in
    /// flight against a dead region never completes, so the arrival's own
    /// quiescence would never be reached — reaching this line at all is half the
    /// proof, and the count is stated anyway); and the destination's prim,
    /// standing in the very slot the source's checkered box stood in, is
    /// painted its own colour and neither of the checker's.
    #[test]
    fn a_teleport_leaks_nothing_between_regions() -> Result<(), TestError> {
        use sl_fake_grid::fixtures::arrival::{arrival, arrival_position};
        let subject = entry("checker-box").ok_or("the catalogue has no checker-box")?;
        let mut harness = ViewerHarness::start_in(vec![
            sl_fake_grid::catalogue().into_region(RegionConfig::default()),
            arrival().into_region(RegionConfig {
                name: "Fake Region East".to_owned(),
                grid_x: RegionConfig::default().grid_x.saturating_add(10),
                ..RegionConfig::default()
            }),
        ])?;
        harness.login()?;
        // The source's content has been *built* — an event alone would be one
        // frame early, and the object store is what the purge is asserted
        // against. Its textures have not arrived and are not waited for: a
        // teleport taken mid-fetch is the case under test.
        harness.wait_event("the source's checkered box", |event| match event {
            sl_client_bevy::SlSessionEvent::ObjectAdded(object)
            | sl_client_bevy::SlSessionEvent::ObjectUpdated(object)
                if object.local_id == subject.local_id =>
            {
                Some(())
            }
            _ => None,
        })?;
        let source_circuits =
            harness.run_until("the source's objects to be tracked", |harness| {
                let circuits = tracked_circuits(harness);
                (!circuits.is_empty()).then_some(circuits)
            })?;

        harness.teleport_to(
            "Fake Region East",
            sl_proto::RegionCoordinates::new(128.0, ROW_Y - SUBJECT_DISTANCE, SUBJECT_EYE_Z + 1.0),
        )?;
        let at = arrival_position();
        harness.look_from(
            Vector {
                x: at.x,
                y: at.y - SUBJECT_DISTANCE,
                z: SUBJECT_EYE_Z,
            },
            Vector {
                x: at.x,
                y: at.y,
                z: at.z + SUBJECT_LOOK_UP,
            },
        );
        let Some(frame) = harness.capture()? else {
            no_adapter("the teleport leak check");
            return Ok(());
        };

        wait_for_circuits_to_leave(&mut harness, &source_circuits)?;
        let outstanding = harness.world().resource::<SceneWork>().outstanding;
        assert!(
            outstanding == 0,
            "the arrival settled with {outstanding} pieces of asset work still owed"
        );

        let disc = disc_at(&mut harness, &at, ARRIVAL_DISC)?;
        let own = coverage(&frame, disc, Marker::Blue);
        assert!(
            own > SOLID_SHARE,
            "the destination's prim paints only {own} of its own disc in blue — the arrival did \
             not dress it in the texture its own region serves"
        );
        for marker in [Marker::Red, Marker::Green] {
            let leaked = coverage(&frame, disc, marker);
            assert!(
                leaked < KILLED_SHARE,
                "the destination's prim paints {leaked} of its disc in {} — the region the \
                 teleport left is still on its face",
                marker.name()
            );
        }
        harness.logout()
    }

    /// The border grid with each region's ground painted its own marker colour.
    fn painted_border_grid() -> Vec<RegionConfig> {
        use sl_fake_grid::fixtures::border::border_on_painted_ground;
        vec![
            border_on_painted_ground(BorderSide::Leaving).into_region(RegionConfig {
                name: WEST_REGION.to_owned(),
                ..RegionConfig::default()
            }),
            border_on_painted_ground(BorderSide::Arriving).into_region(RegionConfig {
                name: EAST_REGION.to_owned(),
                grid_x: RegionConfig::default().grid_x.saturating_add(1),
                ..RegionConfig::default()
            }),
        ]
    }

    /// The `x` of the shared border in the **western** region's frame: its east
    /// edge, which is also the eastern region's origin.
    const BORDER_X: f32 = 256.0;

    /// How far either side of that border the two ground patches are sampled, in
    /// metres — clear of the white region-rim property line drawn along it.
    const GROUND_SAMPLE_FROM_BORDER: f32 = 12.0;

    /// The `y` the both-terrains framing looks along.
    const GROUND_SAMPLE_Y: f32 = 148.0;

    /// The radius, in pixels, of a sampled ground patch.
    const GROUND_PATCH_PX: f32 = 5.0;

    /// How much of a ground patch must carry its region's colour.
    ///
    /// Most of it: a patch of flat, evenly-lit, solid-textured ground has
    /// nothing else in it, and a share much below this means the patch is
    /// straddling something.
    const GROUND_SHARE: f32 = 0.8;

    /// **One frame holds the ground of both regions, each its own.**
    ///
    /// The half of a border crossing the crossing tests do not reach: they
    /// assert an *object* across the line, and an object streamed on a child
    /// circuit would be drawn at the right place even if the neighbour's ground
    /// never arrived at all. This looks at the ground itself, either side of the
    /// same line, in one capture — so the neighbour's `LayerData`, its terrain
    /// mesh, its detail textures and the region offset that puts it on its own
    /// side of the border are all under test at once.
    ///
    /// Decidable because the two regions' grounds are *painted*: every detail
    /// slot of each carries one solid, and the two solids are two marker classes
    /// ([`BorderSide::ground_color`]). A viewer that drew the neighbour's ground
    /// on the root region's origin paints the frame one colour; one that drew no
    /// neighbour ground at all leaves sea or sky where the second colour should
    /// be.
    #[test]
    fn a_border_framing_shows_both_regions_ground() -> Result<(), TestError> {
        let mut harness = ViewerHarness::start_in(painted_border_grid())?;
        harness.login()?;
        harness.wait_neighbour(EAST_REGION)?;
        // Standing on the border looking north along it from above, so the
        // frame's left half is the western region and its right half the
        // eastern one.
        harness.look_from(
            Vector {
                x: BORDER_X,
                y: GROUND_SAMPLE_Y - 40.0,
                z: 40.0,
            },
            Vector {
                x: BORDER_X,
                y: GROUND_SAMPLE_Y,
                z: 25.0,
            },
        );
        let Some(frame) = harness.capture()? else {
            no_adapter("the both-terrains check");
            return Ok(());
        };
        for (side, offset) in [
            (BorderSide::Leaving, -GROUND_SAMPLE_FROM_BORDER),
            (BorderSide::Arriving, GROUND_SAMPLE_FROM_BORDER),
        ] {
            let patch = patch_at(
                &mut harness,
                &Vector {
                    x: BORDER_X + offset,
                    y: GROUND_SAMPLE_Y,
                    z: 25.0,
                },
                GROUND_PATCH_PX,
            )?;
            let marker = ground_marker(side)?;
            let share = coverage(&frame, patch, marker);
            assert!(
                share > GROUND_SHARE,
                "the ground {offset} m from the border paints only {share} of its patch in {} — \
                 the {side:?} region's own terrain is not there",
                marker.name()
            );
        }
        harness.logout()
    }

    /// The marker class a border region's painted ground classifies as.
    ///
    /// Derived from the fixture's own colour rather than restated, so a fixture
    /// that repaints its ground cannot leave this test asserting the old shade.
    fn ground_marker(side: BorderSide) -> Result<Marker, TestError> {
        let [red, green, blue, _alpha] = side.ground_color();
        crate::pixel_oracle::dominant(Vec4::new(
            f32::from(red) / 255.0,
            f32::from(green) / 255.0,
            f32::from(blue) / 255.0,
            0.0,
        ))
        .ok_or_else(|| format!("the {side:?} region's ground colour is not a marker").into())
    }

    /// Where the parcel boundary this test draws and removes runs, in region
    /// metres — clear of the arrival point and of the stock scripted box.
    const PARCEL_BOUNDARY_X: f32 = 96.0;

    /// The `y` the parcel-line framing looks at.
    const PARCEL_BOUNDARY_Y: f32 = 160.0;

    /// How far east of the boundary its camera stands, in metres: close, so the
    /// one-metre band is tens of pixels tall rather than a few.
    const PARCEL_CAMERA_EAST: f32 = 8.0;

    /// The radius, in pixels, of the disc taken on the property line.
    const PARCEL_DISC_PX: f32 = 10.0;

    /// How far west of the boundary the control patch is sampled, in metres —
    /// ground that no parcel change touches.
    const PARCEL_CONTROL_WEST: f32 = 24.0;

    /// **Splitting a parcel draws its property line, and joining removes it.**
    ///
    /// The in-world half of the parcel overlay: a region-wide parcel has no
    /// interior boundary, two parcels have one, and the viewer drapes a band
    /// along it. Nothing about the band's colour is asserted — it is the
    /// ownership palette, which is content — only that it *appears* where the
    /// boundary is and *disappears* when the parcels are joined again. Two
    /// directions rather than one: a viewer that drew the band and never
    /// rebuilt would pass the first half alone.
    ///
    /// A patch of ground the boundary does not touch is read alongside every
    /// capture, so "the band appeared" cannot be the whole frame having shifted.
    #[test]
    fn a_parcel_split_draws_its_property_line_and_a_join_removes_it() -> Result<(), TestError> {
        let mut harness = ViewerHarness::start(stock_fixture())?;
        harness.login()?;
        harness.look_from(
            Vector {
                x: PARCEL_BOUNDARY_X + PARCEL_CAMERA_EAST,
                y: PARCEL_BOUNDARY_Y,
                z: 27.0,
            },
            Vector {
                x: PARCEL_BOUNDARY_X,
                y: PARCEL_BOUNDARY_Y,
                z: 25.5,
            },
        );
        // Held, so the only reason two of these captures differ is the parcel
        // change between them: a running clock re-captures reflection probes and
        // drifts the sky, and a tenth of the control patch changed on its own
        // between two live captures.
        harness.hold_clock();
        let Some(whole) = harness.capture_after(0.0)? else {
            no_adapter("the parcel property-line check");
            return Ok(());
        };
        let line = patch_at(
            &mut harness,
            &Vector {
                x: PARCEL_BOUNDARY_X,
                y: PARCEL_BOUNDARY_Y,
                z: 25.5,
            },
            PARCEL_DISC_PX,
        )?;
        let control = patch_at(
            &mut harness,
            &Vector {
                x: PARCEL_BOUNDARY_X - PARCEL_CONTROL_WEST,
                y: PARCEL_BOUNDARY_Y,
                z: 25.5,
            },
            PARCEL_DISC_PX,
        )?;

        // The region split in two down `PARCEL_BOUNDARY_X`, keeping the same
        // owner: what changes is the boundary and nothing else.
        change_parcels(&mut harness, |owner| {
            vec![
                sl_fake_grid::world::rect_parcel(
                    sl_proto::RegionLocalParcelId(1),
                    owner,
                    "West Half",
                    0.0,
                    0.0,
                    PARCEL_BOUNDARY_X,
                    256.0,
                ),
                sl_fake_grid::world::rect_parcel(
                    sl_proto::RegionLocalParcelId(2),
                    owner,
                    "East Half",
                    PARCEL_BOUNDARY_X,
                    0.0,
                    256.0,
                    256.0,
                ),
            ]
        })?;
        let split = harness
            .capture_after(0.0)?
            .ok_or("the adapter answered the first capture and not the second")?;
        let drawn = changed_share(&whole, &split, line);
        let elsewhere = changed_share(&whole, &split, control);
        assert!(
            drawn > MOVED_SHARE,
            "only {drawn} of the boundary's own patch changed when the region was split in two — \
             no property line was drawn along it"
        );
        assert!(
            elsewhere < STILL_SHARE,
            "ground the split does not touch changed by {elsewhere}, so {drawn} at the boundary \
             says nothing about a property line"
        );

        // ... and joined again.
        change_parcels(&mut harness, |owner| {
            vec![sl_fake_grid::world::region_wide_parcel(
                sl_proto::RegionLocalParcelId(1),
                owner,
                "Whole Again",
            )]
        })?;
        let joined = harness
            .capture_after(0.0)?
            .ok_or("the adapter answered the earlier captures and not this one")?;
        let remaining = changed_share(&whole, &joined, line);
        assert!(
            remaining < STILL_SHARE,
            "{remaining} of the boundary's patch still differs from the picture before the split \
             — the property line was drawn once and never taken down"
        );
        harness.logout()
    }

    /// Rewrite the region's parcels grid-side and push the overlay the viewer
    /// draws its property lines from, then wait for the client to have seen it.
    ///
    /// The two halves go together for the reason
    /// [`FakeAgent::with_world`](sl_fake_grid::FakeAgent::with_world) exists: a
    /// change the session's fixtures do not carry is undone by the next refetch,
    /// and one that is never sent is invisible.
    /// `parcels` is handed the region's **current** owner and answers with the
    /// parcels to replace its own with, so a split keeps the land in the same
    /// hands — an owner change would also change the band's colour class, and
    /// this test is about where the band is.
    fn change_parcels(
        harness: &mut ViewerHarness,
        parcels: impl FnOnce(sl_proto::OwnerKey) -> Vec<sl_proto::ParcelInfo>,
    ) -> Result<(), TestError> {
        let agent = harness.agent()?;
        let owner = harness
            .grid(agent.with_world(|world, _sim| world.parcels.first().map(|parcel| parcel.owner)))
            .ok_or("the region has no parcel to change")?;
        let replacement = parcels(owner);
        let now = agent.now();
        let viewer = agent.agent_id();
        harness.grid(agent.with_world(move |world, sim| {
            world.parcels = replacement;
            // The test's agent belongs to no group the region's land is held by.
            let overlay = world.overlay_for(viewer, |_group| false);
            sim.send_parcel_overlay(&overlay, now)
        }))?;
        harness.mark("parcels")?;
        harness.wait_marker("parcels")
    }

    /// How much darker than the day sky the night sky has to come out.
    ///
    /// Half, as the task states it. The two fixture skies are a factor of nine
    /// apart in their authored sunlight, so this is a wide margin over what the
    /// change actually does — deliberately, because what reaches a pixel is that
    /// light through the whole atmosphere model and not the number itself.
    const NIGHT_LUMINANCE_SHARE: f32 = 0.5;

    /// The mean luminance of the frame's sky band — the top eighth of the
    /// picture, which every environment framing here aims at open sky.
    ///
    /// The one thing a capture can honestly say about a sky: how bright it came
    /// out. What reaches these pixels is the authored light through the whole
    /// atmosphere model, not a number the settings carry.
    fn sky_band(frame: &Frame) -> Result<f32, TestError> {
        band_mean(frame, 8, FRAME / 2 - 8)
            .map(luminance)
            .ok_or_else(|| TestError::from("the sky band"))
    }

    /// **Changing the region's environment to night darkens the sky.**
    ///
    /// The EEP path end to end and the one thing a capture can honestly say
    /// about a sky: how bright it came out. The grid publishes a new
    /// single-frame environment over `ExtEnvironment`, the client re-requests
    /// it, and the sky band the login test already reasons about is measured
    /// before and after.
    ///
    /// This is the one harness in the tier that does **not** pin the day. A
    /// pinned day position replaces the region's cycle with a synthesised one
    /// built from the legacy presets, so the grid's own sky would never reach
    /// the picture and the test would compare noon with noon.
    #[test]
    fn an_environment_change_to_night_darkens_the_sky() -> Result<(), TestError> {
        let region = sl_fake_grid::RegionFixture {
            environment: Some(sl_test_assets::environment::noon_environment()),
            ..stock_fixture()
        };
        let mut harness = ViewerHarness::start_in_with(
            vec![region.into_region(RegionConfig::default())],
            HarnessOptions::following_the_region_environment(),
        )?;
        harness.login()?;
        harness.wait_event("the region's environment", |event| {
            matches!(event, sl_client_bevy::SlSessionEvent::Environment(_)).then_some(())
        })?;
        // Level north over the middle of the region, as the login test frames
        // it, so the top of the frame is sky and nothing else.
        harness.look_from(
            Vector {
                x: 128.0,
                y: 128.0,
                z: 60.0,
            },
            Vector {
                x: 128.0,
                y: 228.0,
                z: 60.0,
            },
        );
        let Some(day) = harness.capture()? else {
            no_adapter("the environment check");
            return Ok(());
        };
        let bright = sky_band(&day)?;
        assert!(
            bright > NOT_BLACK,
            "the daylit sky is already black ({bright}), so darkening it would prove nothing"
        );

        let seen = harness.world().resource::<Recorded>().events.len();
        let agent = harness.agent()?;
        harness.grid(agent.with_sim(|sim| {
            sim.set_environment(sl_test_assets::environment::night_environment());
        }));
        harness.command(sl_client_bevy::Command::RequestEnvironment { parcel_id: None });
        harness.run_until("the night environment", |harness| {
            harness
                .app
                .world()
                .resource::<Recorded>()
                .events
                .iter()
                .skip(seen)
                .any(|event| matches!(event, sl_client_bevy::SlSessionEvent::Environment(_)))
                .then_some(())
        })?;

        let night = harness
            .capture()?
            .ok_or("the adapter answered the first capture and not the second")?;
        let dark = sky_band(&night)?;
        assert!(
            dark < bright * NIGHT_LUMINANCE_SHARE,
            "the sky went from {bright} to {dark} when the region's environment changed to night \
             — the grid's own sky is not what is being rendered"
        );
        harness.logout()
    }

    /// The line the viewer says to set the scripted estate save going.
    const ENV_CUE: &str = "change the sky";

    /// **A scenario timeline changes the sky, and the viewer notices by
    /// itself.**
    ///
    /// The scripted sibling of
    /// [`an_environment_change_to_night_darkens_the_sky`], and it drops that
    /// test's one piece of cheating: there is no
    /// `harness.command(RequestEnvironment)` here. The script writes the new
    /// settings and saves the region (`ConfigureRegion`, which is what sends the
    /// `RegionInfo`), and the viewer has to decide on its own that its sky is
    /// stale and re-read it — which is what a resident standing in a region
    /// whose estate changes the environment actually gets, and what this viewer
    /// did not do until the request cycle learned to re-arm on a `RegionInfo`.
    ///
    /// The region edit is deliberately **empty**. A `RegionInfo` carries no
    /// environment fields at all — it is a notice that the region's settings
    /// were written, not a copy of them — so an estate that changed only the
    /// sky saves the Region tab without moving a single limit, and the
    /// reference viewer re-reads on the message regardless of what is in it.
    #[test]
    fn a_scripted_environment_change_darkens_the_sky_unasked() -> Result<(), TestError> {
        let mut region = sl_fake_grid::RegionFixture {
            environment: Some(sl_test_assets::environment::noon_environment()),
            ..stock_fixture()
        };
        region.timeline = sl_fake_grid::Timeline::new()
            .then(
                sl_fake_grid::At::OnEvent(std::sync::Arc::new(|event| {
                    matches!(event, sl_proto::ServerEvent::Chat { message, .. } if message == ENV_CUE)
                })),
                sl_fake_grid::Action::SetEnvironment(Box::new(
                    sl_test_assets::environment::night_environment(),
                )),
            )
            .after(
                Duration::ZERO,
                sl_fake_grid::Action::ConfigureRegion {
                    edit: std::sync::Arc::new(|_limits| {}),
                },
            )
            .after(
                Duration::ZERO,
                sl_fake_grid::Action::Marker("night".to_owned()),
            );

        let mut harness = ViewerHarness::start_in_with(
            vec![region.into_region(RegionConfig::default())],
            HarnessOptions::following_the_region_environment(),
        )?;
        harness.login()?;
        harness.wait_event("the region's environment", |event| {
            matches!(event, sl_client_bevy::SlSessionEvent::Environment(_)).then_some(())
        })?;
        harness.look_from(
            Vector {
                x: 128.0,
                y: 128.0,
                z: 60.0,
            },
            Vector {
                x: 128.0,
                y: 228.0,
                z: 60.0,
            },
        );
        let Some(day) = harness.capture()? else {
            no_adapter("the scripted environment check");
            return Ok(());
        };
        let bright = sky_band(&day)?;
        assert!(
            bright > NOT_BLACK,
            "the daylit sky is already black ({bright}), so darkening it would prove nothing"
        );

        let seen = harness.world().resource::<Recorded>().events.len();
        harness.say(ENV_CUE);
        // The marker only says the *grid* has done its half. What has to happen
        // next is the viewer's own: a second `Environment` reply, which can only
        // follow a request nothing in this test made.
        harness.wait_marker("night")?;
        harness.run_until("the viewer's own re-read of the environment", |harness| {
            harness
                .app
                .world()
                .resource::<Recorded>()
                .events
                .iter()
                .skip(seen)
                .any(|event| matches!(event, sl_client_bevy::SlSessionEvent::Environment(_)))
                .then_some(())
        })?;

        let night = harness
            .capture()?
            .ok_or("the adapter answered the first capture and not the second")?;
        let dark = sky_band(&night)?;
        assert!(
            dark < bright * NIGHT_LUMINANCE_SHARE,
            "the sky went from {bright} to {dark} after the scripted estate save — the viewer did \
             not re-read the region's environment on the `RegionInfo` that announced it"
        );
        harness.logout()
    }

    /// The fewest pixels a world-space text billboard has to be made of.
    ///
    /// A short word at the size these are drawn covers a few hundred; this is
    /// low enough not to be a claim about the font's metrics and high enough
    /// that a stray anti-aliased edge is not "the text is there".
    const TEXT_PIXELS: u32 = 60;

    /// How far above its subject, in pixels, the change a world-space text
    /// billboard makes has to sit.
    ///
    /// Both billboards hang **over** what they label — an object's floating
    /// text off the prim's own centre, an avatar's tag off the top of its head —
    /// and both grow upward from there, so their centre of change is above the
    /// subject's projected centre. Twelve pixels rather than one: a rounding
    /// error is not a lift, and a renderer that drew a tag *through* its subject
    /// would have its change centred on it.
    const TEXT_LIFT_PX: f32 = 12.0;

    /// **A prim's floating text is drawn above it.**
    ///
    /// `llSetText` end to end: the object update's text field, the world-space
    /// billboard the name tags share, the glyph atlas and the camera-facing
    /// mesh. Asserted as a **toggle**, because "some pixels above the prim are
    /// not the sky" is also true of a lens flare: the text's own setting is
    /// turned off and the frame taken again, so what is measured is the
    /// difference the text makes and nothing else.
    ///
    /// *Where* that difference is, rather than how much of some disc it fills,
    /// because a camera-facing billboard whose on-screen size is constant at
    /// every distance is not a thing a metre figure can bound: what is asserted
    /// is that the change is real, that its centre is above the prim, and that
    /// the prim's own disc did not change at all.
    #[test]
    fn a_prims_floating_text_is_drawn_above_it() -> Result<(), TestError> {
        let subject = entry("hover-text-box").ok_or("the catalogue has no hover-text-box")?;
        let mut harness = ViewerHarness::start(sl_fake_grid::catalogue())?;
        harness.login()?;
        frame_the_subject(&mut harness, &subject);
        // Held, so the drifting cloud layer behind the text is not a second
        // reason for the two frames to differ: the space over the prim is
        // against the sky, and the sky is never still.
        harness.hold_clock();
        let Some(shown) = harness.capture_after(0.0)? else {
            no_adapter("the floating-text check");
            return Ok(());
        };
        let prim = subject_disc(&mut harness, &subject)?;

        harness.set_setting(
            crate::hover_text::SETTING_SHOW_HOVER_TEXT,
            sl_settings::SettingValue::Bool(false),
        );
        let hidden = harness
            .capture_after(0.0)?
            .ok_or("the adapter answered the first capture and not the second")?;
        assert_text_over(&shown, &hidden, prim.centre, "the prim's floating text")?;
        let on_the_prim = changed_share(&shown, &hidden, prim);
        assert!(
            on_the_prim < STILL_SHARE,
            "turning the floating text off changed {on_the_prim} of the prim itself, so what \
             changed above it is not the text"
        );
        harness.logout()
    }

    /// Assert that turning a world-space text billboard off changed the picture,
    /// and that what changed sits **above** `subject` on the frame.
    ///
    /// Shared by the two billboard subjects, which are the same renderer read
    /// from either end — an object's floating text and an avatar's name tag.
    fn assert_text_over(
        shown: &Frame,
        hidden: &Frame,
        subject: Vec2,
        what: &str,
    ) -> Result<(), TestError> {
        let pixels = differing_pixels(shown, hidden, None);
        assert!(
            pixels >= TEXT_PIXELS,
            "turning {what} off changed only {pixels} pixels of the whole frame — nothing was \
             being drawn"
        );
        let at = crate::pixel_oracle::changed_centroid(shown, hidden, None)
            .ok_or_else(|| format!("turning {what} off changed nothing to point at"))?;
        assert!(
            at.y < subject.y - TEXT_LIFT_PX,
            "what changed when {what} was turned off is centred at {at:?}, which is not above \
             its subject at {subject:?}"
        );
        Ok(())
    }

    /// **A name tag is drawn over an avatar's head.**
    ///
    /// The same billboard renderer as the floating text, driven from the other
    /// side: an avatar's identity rather than an object's text field, which
    /// means the `GetDisplayNames` reply is under test too — an avatar whose
    /// name never resolved still gets a tag, but it reads `(???) (???)` and this
    /// one does not.
    ///
    /// A toggle again ([`SETTING_SHOW_NAME_TAGS`]) read the same way, and the
    /// NPC's own chest is the control: turning tags off must change the picture
    /// above the head and leave the avatar under it alone.
    ///
    /// [`SETTING_SHOW_NAME_TAGS`]: crate::name_tag_billboard::SETTING_SHOW_NAME_TAGS
    #[test]
    fn a_name_tag_is_drawn_over_an_npcs_head() -> Result<(), TestError> {
        use sl_fake_grid::fixtures::catalogue::NPC_LOCAL_ID;
        let mut harness = ViewerHarness::start(sl_fake_grid::catalogue())?;
        harness.login()?;
        harness.wait_event("the catalogue NPC's body", |event| match event {
            sl_client_bevy::SlSessionEvent::ObjectAdded(object)
            | sl_client_bevy::SlSessionEvent::ObjectUpdated(object)
                if object.local_id == NPC_LOCAL_ID =>
            {
                Some(())
            }
            _ => None,
        })?;
        frame_the_npc(
            &mut harness,
            NPC_DISTANCE,
            npc_position().z + SUBJECT_LOOK_UP,
        );
        // Held, so the twist the NPC is playing is not a second reason for the
        // two frames to differ.
        harness.hold_clock();
        let Some(shown) = harness.capture_after(0.0)? else {
            no_adapter("the name-tag check");
            return Ok(());
        };
        let root = npc_body_root(&harness)?;
        let chest = Vec3::new(root.x, root.y + NPC_CHEST_ABOVE_ROOT, root.z);
        let body = world_disc(&mut harness, chest, NPC_BAKE_DISC)?;

        harness.set_setting(
            crate::name_tag_billboard::SETTING_SHOW_NAME_TAGS,
            sl_settings::SettingValue::Bool(false),
        );
        let hidden = harness
            .capture_after(0.0)?
            .ok_or("the adapter answered the first capture and not the second")?;
        assert_text_over(&shown, &hidden, body.centre, "the NPC's name tag")?;
        let on_the_body = changed_share(&shown, &hidden, body);
        assert!(
            on_the_body < STILL_SHARE,
            "turning name tags off changed {on_the_body} of the NPC's own chest, so what changed \
             above it is not the tag"
        );
        harness.logout()
    }

    /// **A media face fetches its `ObjectMedia`, and still draws the texture
    /// under it.**
    ///
    /// The whole MOAP hand-shake but the browser: the object update carries a
    /// `MediaURL` version, the viewer answers it with a `RequestObjectMedia`,
    /// the capability replies with the per-face entry set, and the entry for
    /// face 0 lands in [`MediaData`] with the URL the region published. Nothing
    /// below this tier runs that chain — the version is on the wire, the reply
    /// is over CAPS, and what ties them together is a command the viewer sends
    /// itself.
    ///
    /// What is **not** here is the surface: this harness gives
    /// `MediaEnginePlugin` `enabled: false`, so no browser starts. So the
    /// placeholder a live surface shows before its first paint is a rig with a
    /// browser process's question, and this asserts the pixel claim that
    /// *does* belong here: a face whose `TextureEntry` carries the media flag
    /// is an ordinary textured face until something claims it. A viewer that
    /// blanked it on the flag alone would leave a hole in the world for every
    /// media prim on a grid — most vendors, most rental boxes, every video
    /// screen.
    ///
    /// [`MediaData`]: crate::media_prim::MediaData
    #[test]
    fn a_media_face_fetches_its_object_media_and_keeps_its_texture() -> Result<(), TestError> {
        let subject = entry("media-face-box").ok_or("the catalogue has no media-face-box")?;
        let mut harness = ViewerHarness::start(sl_fake_grid::catalogue())?;
        harness.login()?;

        // The capability's reply, folded into the store the media driver reads.
        // Waited for rather than read once: the fetch is a round trip the
        // viewer starts on its own when the object's media version arrives.
        let target = crate::world_api::MediaTarget {
            object: subject.full_id,
            face: sl_client_bevy::PrimFaceId::new(0),
        };
        let served = harness.run_until("the ObjectMedia reply", move |harness| {
            harness
                .app
                .world()
                .resource::<crate::media_prim::MediaData>()
                .entry(target)
                .and_then(|media| media.home_url.clone())
        })?;
        assert!(
            served.as_str() == sl_fake_grid::fixtures::catalogue::MEDIA_URL,
            "the face's media entry names {served}, a URL the region never published"
        );
        // And only face 0 carries one, as the region's record says.
        let other = crate::world_api::MediaTarget {
            face: sl_client_bevy::PrimFaceId::new(1),
            ..target
        };
        assert!(
            harness
                .world()
                .resource::<crate::media_prim::MediaData>()
                .entry(other)
                .is_none(),
            "a face the region put no media on came back carrying some"
        );

        let Some((frame, disc)) = frame_subject(&mut harness, &subject)? else {
            no_adapter("the media-face check");
            return Ok(());
        };
        for marker in [Marker::Red, Marker::Green] {
            let share = coverage(&frame, disc, marker);
            assert!(
                share > CHECKER_SHARE,
                "the media-flagged box paints only {share} of its own disc in {} — the media flag \
                 blanked a face nothing is painting yet",
                marker.name()
            );
        }
        harness.logout()
    }

    /// Aim the camera from inside the western region at the eastern region's
    /// marker pillar, across the shared border.
    ///
    /// Stated once and used by both border tests, because the whole point of
    /// the continuity one is that this framing is never repeated.
    fn frame_the_border(harness: &mut ViewerHarness) {
        let at = marker_seen_from(WEST_REGION);
        harness.look_from(
            Vector {
                x: at.x - BORDER_CAMERA_WEST,
                y: at.y,
                z: BORDER_EYE_Z,
            },
            at,
        );
    }

    /// The own avatar's worn wearables, which its shape is made from, are
    /// read on both flavours: from the Current Outfit Folder where the grid
    /// answers `AgentWearablesRequest` with Second Life's placeholders — four
    /// items that are no outfit and name no shape — and from the answer
    /// itself where it is the outfit, as OpenSim's is
    /// (`book/src/gridspec/appearance.md` § Outfits).
    #[test]
    fn the_own_shape_is_read_from_where_the_grid_keeps_the_outfit() -> Result<(), TestError> {
        for grid in [
            sl_fake_grid::ImitatedGrid::SecondLife,
            sl_fake_grid::ImitatedGrid::OpenSim,
        ] {
            let mut harness = ViewerHarness::start_imitating(stock_fixture(), grid)?;
            harness.login()?;
            harness.run_until(&format!("the worn shape on {grid:?}"), |harness| {
                harness
                    .world()
                    .get_resource::<sl_viewer_world_avatar::bake_inputs::OwnBakeInputs>()
                    .and_then(|inputs| inputs.worn_asset(sl_proto::WearableType::Shape))
                    .map(|_shape| ())
            })?;
            harness.logout()?;
        }
        Ok(())
    }

    /// Two layers of one slot are baked in the order of their Current Outfit
    /// Folder links' tokens on OpenSim, whose answer to
    /// `AgentWearablesRequest` holds them in the other order
    /// (`book/src/gridspec/appearance.md` § Layer order), and again once this
    /// viewer swaps the tokens.
    #[test]
    fn opensims_outfit_is_layered_in_the_folders_order() -> Result<(), TestError> {
        let mut harness =
            ViewerHarness::start_imitating(stock_fixture(), sl_fake_grid::ImitatedGrid::OpenSim)?;
        harness.login()?;
        let agent = harness.agent()?;
        let copy_id = |id: u128| sl_proto::InventoryKey::from(sl_proto::Uuid::from_u128(id));
        let (upper, lower) = (copy_id(0x1A7E_0001), copy_id(0x1A7E_0002));
        let slot = harness
            .grid(agent.with_sim(|sim| {
                let tree = sim.agent_inventory();
                let folder = tree
                    .folders()
                    .find(|folder| {
                        folder.folder_type == sl_proto::FolderType::CurrentOutfit.to_code()
                    })?
                    .folder_id;
                let garment = tree.items().find(|item| item.item_type == 5)?.clone();
                let code = u8::try_from(garment.flags & 0xFF).ok()?;
                let slot = sl_proto::WearableType::from_code(code);
                let mut worn = sim.agent_wearables().1.to_vec();
                // The answer names the upper layer first.
                for (item_id, index) in [(upper, 1_u32), (lower, 0)] {
                    let mut item = garment.clone();
                    item.item_id = item_id;
                    sim.agent_inventory_mut().insert_item(item);
                    let mut link = garment.clone();
                    link.item_id = copy_id(0x1A7E_0010_u128.saturating_add(u128::from(index)));
                    link.folder_id = folder;
                    link.asset_id = item_id.uuid();
                    link.item_type = 24;
                    link.description = format!(
                        "@{}",
                        u32::from(code).saturating_mul(100).saturating_add(index)
                    );
                    sim.agent_inventory_mut().insert_item(link);
                    worn.push(sl_proto::Wearable {
                        item_id,
                        asset_id: Some(garment.asset_id),
                        wearable_type: slot,
                    });
                }
                sim.set_agent_wearables(worn);
                Some(slot)
            }))
            .ok_or("the fixture has no outfit folder or no clothing")?;
        harness.command(sl_client_bevy::Command::RequestWearables);
        let layers = |harness: &ViewerHarness| -> Option<Vec<sl_proto::InventoryKey>> {
            Some(
                harness
                    .world()
                    .get_resource::<sl_viewer_world_avatar::bake_inputs::OwnBakeInputs>()?
                    .worn_wearable_assets()
                    .filter(|(_item, asset)| asset.wearable_type == slot)
                    .map(|(item, _asset)| item)
                    .collect(),
            )
        };
        harness.run_until("the layers in the folder's order", |harness| {
            (layers(harness)? == [lower, upper]).then_some(())
        })?;
        // The Appearance window's move: the two links' tokens swapped, which
        // the grid answers nothing to, and the folder read back.
        let mut links = harness.grid(agent.with_sim(|sim| {
            sim.agent_inventory()
                .items()
                .filter(|item| {
                    item.item_type == 24 && [upper.uuid(), lower.uuid()].contains(&item.asset_id)
                })
                .cloned()
                .collect::<Vec<_>>()
        }));
        let folder = links.first().ok_or("the links are gone")?.folder_id;
        if let [first, second] = links.as_mut_slice() {
            std::mem::swap(&mut first.description, &mut second.description);
        }
        for link in links {
            harness.command(sl_client_bevy::Command::UpdateInventoryItem {
                item: Box::new(link),
                transaction_id: sl_proto::TransactionId::from(sl_proto::Uuid::nil()),
            });
        }
        harness.command(sl_client_bevy::Command::QueryInventoryFolder {
            folder,
            before: None,
            limit: 100,
        });
        harness.run_until("the layers in their new order", |harness| {
            (layers(harness)? == [upper, lower]).then_some(())
        })?;
        harness.logout()
    }

    /// Asks for a folder named `name` under `parent` and waits for the grid's
    /// answer: the id it gave the folder, which Second Life's AIS3 mints
    /// itself (`Event::InventoryFolderCreated`).
    fn make_folder(
        harness: &mut ViewerHarness,
        parent: sl_proto::InventoryFolderKey,
        name: &str,
    ) -> Result<sl_proto::InventoryFolderKey, TestError> {
        let requested = sl_proto::InventoryFolderKey::from(sl_proto::Uuid::new_v4());
        harness.command(sl_client_bevy::Command::CreateInventoryFolder {
            folder_id: requested,
            parent_id: parent,
            folder_type: sl_proto::FolderType::None,
            name: name.to_owned(),
        });
        harness.run_until(&format!("the folder {name:?}"), |harness| {
            harness
                .app
                .world()
                .resource::<Recorded>()
                .events
                .iter()
                .find_map(|event| match event {
                    sl_client_bevy::SlSessionEvent::InventoryFolderCreated {
                        requested: answered,
                        folder,
                    } if *answered == requested => Some(folder.folder_id),
                    _other => None,
                })
        })
    }

    /// A delete — the viewer's move into the Trash — moves the folder and the
    /// item on the grid, on both flavours: the moves go over UDP on every
    /// grid, because Second Life's AIS3 refuses one
    /// (`book/src/gridspec/inventory.md` § Fetching). A folder the viewer
    /// makes over UDP is on the grid first.
    #[test]
    fn a_delete_moves_the_folder_and_the_item_into_the_trash_on_the_grid() -> Result<(), TestError>
    {
        for grid in [
            sl_fake_grid::ImitatedGrid::SecondLife,
            sl_fake_grid::ImitatedGrid::OpenSim,
        ] {
            let mut harness = ViewerHarness::start_imitating(stock_fixture(), grid)?;
            harness.login()?;
            let agent = harness.agent()?;
            let (root, trash, item) = harness.grid(agent.with_sim(|sim| {
                let tree = sim.agent_inventory();
                let of_type = |folder_type: sl_proto::FolderType| {
                    tree.folders()
                        .find(|folder| folder.folder_type == folder_type.to_code())
                        .map(|folder| folder.folder_id)
                };
                let trash = of_type(sl_proto::FolderType::Trash);
                let outfit = of_type(sl_proto::FolderType::CurrentOutfit);
                // An item nothing wears: no link, body part or clothing.
                let item = tree
                    .items()
                    .find(|item| {
                        !matches!(item.item_type, 5 | 13 | 24 | 25)
                            && Some(item.folder_id) != trash
                            && Some(item.folder_id) != outfit
                    })
                    .map(|item| item.item_id);
                (of_type(sl_proto::FolderType::RootInventory), trash, item)
            }));
            let root = root.ok_or("the fixture has no inventory root")?;
            let trash = trash.ok_or("the fixture has no Trash")?;
            let item = item.ok_or("the fixture has no item to delete")?;

            let folder = make_folder(&mut harness, root, "Deleted")?;
            harness.run_until(&format!("the made folder on {grid:?}"), |harness| {
                harness.grid(
                    agent.with_sim(|sim| sim.agent_inventory().folder(folder).map(|_folder| ())),
                )
            })?;
            harness.command(sl_client_bevy::Command::MoveInventoryFolder {
                folder_id: folder,
                parent_id: trash,
            });
            harness.command(sl_client_bevy::Command::MoveInventoryItem {
                item_id: item,
                folder_id: trash,
                new_name: String::new(),
            });
            harness.run_until(&format!("both in the Trash on {grid:?}"), |harness| {
                harness.grid(agent.with_sim(|sim| {
                    let tree = sim.agent_inventory();
                    (tree.folder(folder)?.parent_id == Some(trash)
                        && tree.item(item)?.folder_id == trash)
                        .then_some(())
                }))
            })?;
            harness.logout()?;
        }
        Ok(())
    }

    /// A folder rename and an item update reach the grid on both flavours:
    /// through AIS3 on Second Life, as the reference sends them
    /// (`update_inventory_category`, `update_inventory_item`), and over UDP on
    /// OpenSim (`book/src/gridspec/inventory.md` § Changing inventory).
    #[test]
    fn a_rename_and_an_item_update_reach_the_grid() -> Result<(), TestError> {
        for grid in [
            sl_fake_grid::ImitatedGrid::SecondLife,
            sl_fake_grid::ImitatedGrid::OpenSim,
        ] {
            let mut harness = ViewerHarness::start_imitating(stock_fixture(), grid)?;
            harness.login()?;
            let agent = harness.agent()?;
            let (root, item) = harness.grid(agent.with_sim(|sim| {
                let tree = sim.agent_inventory();
                let root = tree
                    .folders()
                    .find(|folder| {
                        folder.folder_type == sl_proto::FolderType::RootInventory.to_code()
                    })
                    .map(|folder| folder.folder_id);
                // An item nothing wears: no link, body part or clothing.
                let item = tree
                    .items()
                    .find(|item| !matches!(item.item_type, 5 | 13 | 24 | 25))
                    .cloned();
                (root, item)
            }));
            let root = root.ok_or("the fixture has no inventory root")?;
            let mut item = item.ok_or("the fixture has no item to update")?;

            let folder = make_folder(&mut harness, root, "Before")?;
            harness.run_until(&format!("the made folder on {grid:?}"), |harness| {
                harness.grid(
                    agent.with_sim(|sim| sim.agent_inventory().folder(folder).map(|_folder| ())),
                )
            })?;
            harness.command(sl_client_bevy::Command::UpdateInventoryFolder {
                folder_id: folder,
                parent_id: root,
                folder_type: sl_proto::FolderType::None,
                name: "After".to_owned(),
            });
            "Renamed item".clone_into(&mut item.name);
            "Renamed description".clone_into(&mut item.description);
            let item_id = item.item_id;
            harness.command(sl_client_bevy::Command::UpdateInventoryItem {
                item: Box::new(item),
                transaction_id: sl_proto::TransactionId::from(sl_proto::Uuid::nil()),
            });
            harness.run_until(&format!("both updated on {grid:?}"), |harness| {
                harness.grid(agent.with_sim(|sim| {
                    let tree = sim.agent_inventory();
                    let item = tree.item(item_id)?;
                    (tree.folder(folder)?.name == "After"
                        && tree.folder(folder)?.parent_id == Some(root)
                        && item.name == "Renamed item"
                        && item.description == "Renamed description")
                        .then_some(())
                }))
            })?;
            harness.logout()?;
        }
        Ok(())
    }

    /// A folder the viewer asks for is answered with the id the grid gave it:
    /// a new one on Second Life, whose AIS3 mints it, and the asked-for one
    /// over OpenSim's UDP create (`book/src/gridspec/inventory.md` § Changing
    /// inventory). Work that waits on the folder — a deep copy's next level, a
    /// New Folder's rename — goes to that id.
    #[test]
    fn a_made_folder_is_answered_with_the_grids_id() -> Result<(), TestError> {
        for grid in [
            sl_fake_grid::ImitatedGrid::SecondLife,
            sl_fake_grid::ImitatedGrid::OpenSim,
        ] {
            let mut harness = ViewerHarness::start_imitating(stock_fixture(), grid)?;
            harness.login()?;
            let agent = harness.agent()?;
            let root = harness
                .grid(agent.with_sim(|sim| {
                    sim.agent_inventory()
                        .folders()
                        .find(|folder| {
                            folder.folder_type == sl_proto::FolderType::RootInventory.to_code()
                        })
                        .map(|folder| folder.folder_id)
                }))
                .ok_or("the fixture has no inventory root")?;
            let requested = sl_proto::InventoryFolderKey::from(sl_proto::Uuid::new_v4());
            harness.command(sl_client_bevy::Command::CreateInventoryFolder {
                folder_id: requested,
                parent_id: root,
                folder_type: sl_proto::FolderType::None,
                name: "Made".to_owned(),
            });
            let created =
                harness.run_until(&format!("the created folder on {grid:?}"), |harness| {
                    harness
                        .app
                        .world()
                        .resource::<Recorded>()
                        .events
                        .iter()
                        .find_map(|event| match event {
                            sl_client_bevy::SlSessionEvent::InventoryFolderCreated {
                                requested: answered,
                                folder,
                            } if *answered == requested => Some(folder.folder_id),
                            _other => None,
                        })
                })?;
            let made = harness.grid(agent.with_sim(|sim| {
                sim.agent_inventory()
                    .folder(created)
                    .map(|folder| (folder.name.clone(), folder.parent_id))
            }));
            pretty_assertions::assert_eq!(made, Some(("Made".to_owned(), Some(root))), "{grid:?}");
            pretty_assertions::assert_eq!(
                created == requested,
                grid == sl_fake_grid::ImitatedGrid::OpenSim,
                "{grid:?}: the UDP create keeps the asked-for id, AIS3 mints one"
            );
            harness.logout()?;
        }
        Ok(())
    }
}
