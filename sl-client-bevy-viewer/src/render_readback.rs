//! The **pixel** half of the render test harness (`viewer-render-readback-tier`):
//! render a registered scene headlessly, read the frame back off the GPU, and
//! decide things about it that geometry cannot answer.
//!
//! # Why this exists, and what it already caught
//!
//! [`crate::render_test`] answers "is this geometry valid" and cannot answer
//! **"did the right pixels light up"**. That gap is not academic — it is where
//! the whole reflection / lighting half of the registry lives, and the bugs found
//! there so far were all found by a human squinting at a mirror:
//!
//! - **R22i** — every local reflection probe reflected the world rotated 90°
//!   about X. No invariant broken, no log line, no crash: the probe captured, the
//!   volume bound, the mirror was shiny, and the reflection was plausible from any
//!   angle you had not thought about. It was found by a person asking "is the
//!   yellow one where the yellow one should be".
//! - **A probe volume that did not contain its own mirror**, so the sphere sat in
//!   the falloff band and blended a second, parallax-wrong reflection over the
//!   first. Found the same way: by looking.
//!
//! Both are decidable by *sampling a pixel*, which is what this module does. "Is
//! the yellow one where the yellow one should be" is a question a machine can
//! answer, and it should, because a human answering it needs a login-free gallery,
//! a mirror, four distinctly coloured neighbours, and the patience to notice.
//!
//! # What is asserted, and what deliberately is not
//!
//! **Not golden images.** Pixel-exact comparison across drivers turns the suite
//! into a driver-version detector, and a suite that fails on a Mesa upgrade is one
//! that gets disabled. Nothing here compares against a reference frame.
//!
//! What is asserted is *decidable*: **where a known colour lands**. The scene puts
//! a strongly and distinctly coloured prim on each side of a mirror, and the check
//! asks which side of the mirror each colour's reflection came back on — a
//! question with a right answer that no driver difference changes, and one that a
//! 90° rotation fails loudly.
//!
//! # Cost, and why it is a separate tier
//!
//! This needs a real GPU adapter. [`crate::render_test`] must never depend on one
//! — it is the tier that has to run everywhere, and it holds most of the value —
//! so the two are kept strictly apart and this one **skips** (loudly) when no
//! adapter is available rather than failing.

use core::time::Duration;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use bevy::app::ScheduleRunnerPlugin;
use bevy::camera::RenderTarget;
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::light::DirectionalLightShadowMap;
use bevy::log::LogPlugin;
use bevy::prelude::*;
use bevy::render::gpu_readback::{Readback, ReadbackComplete};
use bevy::render::pipelined_rendering::PipelinedRenderingPlugin;
use bevy::render::render_resource::{TextureFormat, TextureUsages};
use bevy::time::TimeUpdateStrategy;
use bevy::winit::WinitPlugin;
// How many pipelines are still compiling is the automation state probes'
// render-settle cell; this tier waits on the same one.
pub(crate) use sl_viewer_automation::{PipelineStatus, PipelineStatusPlugin};

use crate::pixel_oracle::Frame;
use crate::probes::{ProbeCaptureStats, live_mirrors, recapture_probes};
use crate::render_test::{LogCapture, capture_logs};
use crate::viewer_camera::viewer_camera_bundle;
use crate::viewer_plugins::ViewerRenderPlugins;
use crate::world_api::ViewerCamera;

use crate::render_scene::{
    CAP_PAIR_OPAQUE_X, CAP_PAIR_TOP, CAP_PAIR_TRANSLUCENT_X, RenderScene, SCENE_WATER_LEVEL,
    STRADDLING_EMERGENT, SceneAssets, SceneCamera, SceneCx, SceneRuntimePlugin, scene_root,
    scene_root_transform,
};

/// Half the straddling prim's emergent height — the middle of the band the water
/// scene's check samples. A constant rather than a division at the call site: the
/// workspace's `arithmetic_side_effects` lint bans the operator there.
const HALF_EMERGENT: f32 = STRADDLING_EMERGENT / 2.0;

/// A frame row index as a float, to compare against a projected screen `y`.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "the frame is FRAME (256) rows, so a row index converts to f32 exactly"
)]
const fn row_to_f32(row: u32) -> f32 {
    row as f32
}

/// The rendered frame's size, in pixels.
///
/// Small, deliberately. Every assertion here is about *where a colour landed*,
/// which a 256² frame answers as well as a 4K one — and the frame is rendered by
/// a probe rig that re-renders the scene six times per capture, so the cost is
/// paid over and over.
pub(crate) const FRAME: u32 = 256;

/// The same frame side as a `u16`, which is the width a pixel coordinate
/// converts from **losslessly** — the form [`crate::render_test::framing_pixel`]
/// projects into. `u32::from` is not a `const` call yet, so this is a second
/// literal rather than a conversion, and
/// `tests::the_two_spellings_of_the_frame_size_agree` holds the two together.
pub(crate) const FRAME_SIDE: u16 = 256;

/// The manual per-frame timestep while the clock runs: `globals.time` — what the
/// water, flipbook and particle shaders read — advances by exactly this per
/// `update`, never by the wall clock, so what a frame shows depends on how many
/// frames were stepped and not on how fast the machine stepped them.
const STEP: f32 = 1.0 / 30.0;

/// The one-frame timestep as a `Duration`, for `TimeUpdateStrategy`.
pub(crate) const STEP_DURATION: Duration = Duration::from_nanos(33_333_333);

/// How many consecutive **quiet** frames — a frame has come back, no pipeline is
/// queued or compiling, and every live reflection probe has captured at least
/// once — [`warm_up`] waits for, and [`settle`] before it asks the probes for new
/// captures.
///
/// This does not say that the probes' captures are current or complete: the first
/// is taken while pipelines still compile, and what a compiling pipeline draws is
/// missing from it. [`settle`] replaces them. Its own frames must be quiet too,
/// so a pipeline that starts compiling later starts the wait again.
const WARM_FRAMES: u32 = 4;

/// How many times [`settle`] has every live probe capture the scene again.
///
/// A capture is lit by the default probe's map from before it, so light that
/// bounces between surfaces takes another round to arrive.
///
/// Measured (2026-12-01, RADV) over the 229 frames the matrix and readback tests
/// read, against eight rounds: with one round 16 frames differ by more than
/// 2/255, the worst by 135; with two, 4 and 14; with three, 1 and 4; with four no
/// channel of any frame differs by more than 1.
const RECAPTURE_ROUNDS: u32 = 4;

/// Quiet frames stepped after a capture, for it to reach the surfaces: its last
/// face is copied into the cube at the end of its frame, and the next frame
/// filters the cube. Bevy runs the whole filter again every frame, so it is never
/// half done. The rest is margin.
const FILTER_FRAMES: u32 = 3;

/// The most frames [`settle`] steps before it gives up. Generous: a settle that
/// runs out is a real failure with a report, not a flake.
const MAX_SETTLE_FRAMES: u32 = 1500;

/// How many frames the rig steps without any frame coming back before it
/// concludes there is no GPU adapter. A working adapter returns its first frame
/// within a handful of updates even while every pipeline is still compiling.
const NO_ADAPTER_FRAMES: u32 = 90;

/// Frames stepped with the clock **held** before a frame is read. A readback
/// completes a frame or more after its render, so the slot must be given time to
/// hold a frame that was rendered under the held clock rather than the one before.
pub(crate) const HOLD_FRAMES: u32 = 4;

/// The scene time a static scene is captured at, in seconds. One second rather
/// than zero, so a driver that needs time to have passed — a fountain that has
/// emitted, a flexi that has come to rest — is captured doing what it does.
pub(crate) const CAPTURE_AT_SECS: f32 = 1.0;

/// A scene time in seconds as a whole number of [`STEP`] frames.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a small positive frame count computed from a scene time in seconds"
)]
pub(crate) fn frames_for(seconds: f32) -> u32 {
    (seconds / STEP).round().max(0.0) as u32
}

/// Serialise the GPU tests within one process.
///
/// `cargo nextest` runs each test in its own process, and there the `gpu`
/// test-group in `.config/nextest.toml` is what runs the readback tests one at a
/// time. Plain `cargo test` runs them as threads of one process, and two headless
/// render apps racing for the adapter under a concurrent build is exactly the
/// load pattern the tier used to flake under. Poisoning is ignored: a test that
/// failed must not fail the ones after it.
///
/// Process-wide by design, and held for a whole test: a test that runs several
/// viewer Apps side by side (each with its own wgpu device) takes it once for
/// all of them, never once per App.
pub(crate) fn gpu_lock() -> MutexGuard<'static, ()> {
    static GPU: Mutex<()> = Mutex::new(());
    GPU.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Why [`settle`] did not settle.
#[derive(Debug, Clone, Copy)]
pub(crate) enum SettleError {
    /// No frame ever came back: this machine has no usable GPU adapter, and the
    /// tier skips rather than fails.
    NoAdapter,
    /// Frames came back but the quiet streak never held.
    NeverSettled {
        /// Frames stepped before giving up.
        frames: u32,
        /// Pipelines still queued or compiling on the last frame.
        waiting_pipelines: u32,
        /// Whether every live probe had captured by the last frame.
        probes_captured: bool,
    },
}

impl core::fmt::Display for SettleError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::NoAdapter => {
                f.write_str("no frame came back, so this machine has no usable GPU adapter")
            }
            Self::NeverSettled {
                frames,
                waiting_pipelines,
                probes_captured,
            } => write!(
                f,
                "after {frames} frames {waiting_pipelines} pipeline(s) were still queued or \
                 compiling and every live reflection probe had{} captured",
                if *probes_captured { "" } else { " not" }
            ),
        }
    }
}

impl core::error::Error for SettleError {}

/// The frames one [`settle`] or [`warm_up`] has stepped, and what the last one
/// showed.
#[derive(Default)]
struct Settling {
    /// Frames stepped so far.
    frames: u32,
    /// Pipelines still queued or compiling on the last frame.
    waiting: u32,
    /// Whether every live probe had captured by the last frame.
    probes: bool,
}

impl Settling {
    /// Step one frame and say whether it was quiet.
    fn step(&mut self, app: &mut App, captured: &Captured) -> Result<bool, SettleError> {
        if self.frames >= MAX_SETTLE_FRAMES {
            return Err(SettleError::NeverSettled {
                frames: self.frames,
                waiting_pipelines: self.waiting,
                probes_captured: self.probes,
            });
        }
        app.update();
        self.frames = self.frames.saturating_add(1);
        // Detected by **outcome**, not by inspecting the app: a frame either came
        // back off the GPU or it did not. `get_sub_app(RenderApp)` looks like the
        // obvious test and used to report `false` on a machine that rendered
        // perfectly well, which would have skipped this tier everywhere, silently.
        let frame_back = captured.0.lock().is_ok_and(|slot| slot.is_some());
        if !frame_back {
            if self.frames >= NO_ADAPTER_FRAMES {
                return Err(SettleError::NoAdapter);
            }
            return Ok(false);
        }
        self.waiting = app.world().resource::<PipelineStatus>().waiting();
        // A rig without the probe plugin has no probes to wait for.
        self.probes = app
            .world()
            .get_resource::<ProbeCaptureStats>()
            .is_none_or(ProbeCaptureStats::every_live_rig_captured);
        Ok(self.waiting == 0 && self.probes)
    }

    /// Step `count` frames, stopping at the first that is not quiet. Whether all
    /// of them were.
    fn quiet_frames(
        &mut self,
        app: &mut App,
        captured: &Captured,
        count: u32,
    ) -> Result<bool, SettleError> {
        for _frame in 0..count {
            if !self.step(app, captured)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Step until [`WARM_FRAMES`] frames in a row were quiet.
    fn warm_up(&mut self, app: &mut App, captured: &Captured) -> Result<(), SettleError> {
        while !self.quiet_frames(app, captured, WARM_FRAMES)? {}
        Ok(())
    }

    /// Have every live probe capture the scene again and let the captures reach
    /// the surfaces. `false` when a frame was not quiet or the live probes
    /// changed, after which the caller has to start again.
    fn recapture_probes(
        &mut self,
        app: &mut App,
        captured: &Captured,
    ) -> Result<bool, SettleError> {
        let Some(before) = app.world().get_resource::<ProbeCaptureStats>().cloned() else {
            return Ok(true);
        };
        recapture_probes(app.world_mut());
        loop {
            if !self.step(app, captured)? {
                return Ok(false);
            }
            let now = app.world().resource::<ProbeCaptureStats>();
            if now.live != before.live {
                return Ok(false);
            }
            let count =
                |stats: &ProbeCaptureStats, rig: usize| stats.bursts.get(rig).copied().unwrap_or(0);
            if now
                .live
                .iter()
                .all(|rig| count(now, *rig) > count(&before, *rig))
            {
                break;
            }
        }
        self.quiet_frames(app, captured, FILTER_FRAMES)
    }

    /// As [`recapture_probes`](Self::recapture_probes), for the mirrors. They
    /// capture by themselves, so this only waits for each to do so once more.
    fn wait_for_mirrors(
        &mut self,
        app: &mut App,
        captured: &Captured,
    ) -> Result<bool, SettleError> {
        let mirrors = |app: &App| live_mirrors(app.world()).unwrap_or_default().bound;
        let before = mirrors(app);
        if before.is_empty() {
            return Ok(true);
        }
        loop {
            if !self.step(app, captured)? {
                return Ok(false);
            }
            let now = mirrors(app);
            if !now
                .iter()
                .map(|(mirror, _captures)| mirror)
                .eq(before.iter().map(|(mirror, _captures)| mirror))
            {
                return Ok(false);
            }
            if now
                .iter()
                .zip(&before)
                .all(|((_, now), (_, before))| now > before)
            {
                break;
            }
        }
        self.quiet_frames(app, captured, FILTER_FRAMES)
    }

    /// Everything [`settle`] does once the rig is warm. `false` to start again.
    fn refresh(&mut self, app: &mut App, captured: &Captured) -> Result<bool, SettleError> {
        for _round in 0..RECAPTURE_ROUNDS {
            if !self.recapture_probes(app, captured)? {
                return Ok(false);
            }
        }
        // Last, because the mirrors' captures are lit by the default probe.
        self.wait_for_mirrors(app, captured)
    }
}

/// Step the rig until [`WARM_FRAMES`] frames in a row were quiet: it renders, and
/// its pipelines are compiled.
///
/// Enough before [`frame_at`], which settles before it reads. **Not** enough
/// before reading a frame, because the probes may still hold captures from before
/// the pipelines were ready, or from before the scene changed; that is
/// [`settle`]'s job.
pub(crate) fn warm_up(app: &mut App, captured: &Captured) -> Result<(), SettleError> {
    Settling::default().warm_up(app, captured)
}

/// Step the rig until a frame read from it shows the scene as it is **now**.
///
/// [`warm_up`], then every live reflection probe captures the scene again
/// ([`RECAPTURE_ROUNDS`] times), then every mirror does, and after each the
/// captures get the frames to be filtered. A frame that is not quiet on the way,
/// or a probe or mirror that comes or goes, starts all of it again.
///
/// The new captures are asked for, not waited for: the default probe is due only
/// after a period of scene time, which a held clock never reaches. Before this
/// asked, such a probe kept its first capture, with whatever was still compiling
/// missing from it and whatever was hidden since still in it
/// (`a_hidden_object_leaves_the_default_probes_reflection`).
///
/// The clock is whatever the caller left it at (held at zero on a fresh rig, so a
/// scene settles at a known time), and nothing is read: the caller decides what
/// time to capture at and calls [`frame_at`].
pub(crate) fn settle(app: &mut App, captured: &Captured) -> Result<(), SettleError> {
    let mut settling = Settling::default();
    loop {
        settling.warm_up(app, captured)?;
        if settling.refresh(app, captured)? {
            return Ok(());
        }
    }
}

/// Advance the scene clock by `seconds` (one [`STEP`] per frame), hold it, settle
/// again — something that first appears once time has passed, a particle burst or
/// a flexi at rest, may queue a pipeline of its own — and read the frame rendered
/// under the held clock.
///
/// Every frame this returns was rendered at a scene time that is a function of
/// the calls made, never of how long the machine took to compile or capture.
/// Returns `None` only when no frame came back; a rig that stops settling
/// panics with the report, because that is a failure and not a skip.
pub(crate) fn frame_at(app: &mut App, captured: &Captured, seconds: f32) -> Option<Vec<u8>> {
    app.insert_resource(TimeUpdateStrategy::ManualDuration(STEP_DURATION));
    for _frame in 0..frames_for(seconds) {
        app.update();
    }
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
    if let Err(error) = settle(app, captured) {
        assert!(
            matches!(error, SettleError::NoAdapter),
            "the rig stopped settling after the clock advanced: {error}"
        );
        return None;
    }
    for _frame in 0..HOLD_FRAMES {
        app.update();
    }
    captured.0.lock().ok()?.take()
}

/// Fail loudly on anything the rig logged at `WARN` or above while it rendered.
///
/// This is where the harness's log universal finally bites for the render world:
/// R26 was logged by Bevy's mesh allocator, which lives in the render app, and
/// with pipelined rendering off that app runs on this thread, under this
/// capture.
pub(crate) fn check_logs(logs: &LogCapture, scene: &str) {
    let events = logs.events();
    assert!(
        events.is_empty(),
        "rendering `{scene}` logged a warning or an error:\n  {}",
        events.join("\n  ")
    );
}

/// Where a readback lands: filled by the `ReadbackComplete` observer, drained by
/// [`capture`].
///
/// A shared cell rather than a `Message`, because the readback completes in the
/// render world a frame or more after it is asked for, and the test needs to poll
/// for it rather than be handed it inside a system.
#[derive(Resource, Clone, Default)]
pub(crate) struct Captured(Arc<Mutex<Option<Vec<u8>>>>);

impl Captured {
    /// Take whatever frame is in the slot, leaving it empty.
    ///
    /// A method rather than a field read because the cell is also drained from
    /// [`crate::full_stack_test`], which is a sibling module and cannot see the
    /// private field. A poisoned lock reads as "no frame", which is what a
    /// caller does with a failure here anyway.
    pub(crate) fn take(&self) -> Option<Vec<u8>> {
        self.0.lock().ok()?.take()
    }

    /// Put `frame` in the slot, replacing whatever was there.
    ///
    /// The newest frame is the only interesting one — an older one is a picture
    /// of a scene that has since moved on.
    pub(crate) fn set(&self, frame: Vec<u8>) {
        if let Ok(mut slot) = self.0.lock() {
            *slot = Some(frame);
        }
    }
}

/// Where a set of world points landed on the frame, in pixels.
///
/// Returned alongside the frame because a pixel check almost always needs to
/// restrict itself to **one object's** pixels, and the only honest way to know
/// which those are is to ask the same camera that drew them. Guessing a disc from
/// the field of view by hand is how a check ends up measuring the background.
#[derive(Clone, Debug, Default)]
pub(crate) struct Projected(pub(crate) Vec<Option<Vec2>>);

/// A world point projected to the frame, by index into the `points` given to
/// [`capture`].
impl Projected {
    /// The `index`th point's pixel position, if it is in front of the camera.
    pub(crate) fn get(&self, index: usize) -> Option<Vec2> {
        self.0.get(index).copied().flatten()
    }
}

/// Build the headless readback app for `scene`: the viewer's real material
/// pipelines and scene runtime, a render-to-texture camera at the scene's declared
/// pose, and a `Readback` that drains each rendered frame into the returned
/// [`Captured`] cell. The caller drives the `update`s and reads the cell —
/// [`settle`] until the rig is quiet, then [`frame_at`] a chosen scene time.
///
/// The clock starts **held at zero** and only moves when a caller advances it,
/// so a scene settles at a known time and is captured at a known time.
pub(crate) fn build_readback_app(scene: &RenderScene, cx: SceneCx) -> (App, Captured) {
    build_posed_app(scene, cx, scene.camera, Vec3::ZERO)
}

/// The scene root a readback app spawns its scene under — the **subject**, which
/// the context matrix hides to capture the same cell without it
/// (`crate::render_stage`). Staged content hangs from a root of its own.
#[derive(Component, Debug)]
pub(crate) struct SubjectRoot;

/// [`build_readback_app`] with the camera at `pose` rather than the scene's
/// declared one, and the scene root moved by `offset` (Second Life metres) — how
/// the context matrix stands a subject on the waterline and frames it among
/// whatever it staged beside it.
pub(crate) fn build_posed_app(
    scene: &RenderScene,
    cx: SceneCx,
    pose: SceneCamera,
    offset: Vec3,
) -> (App, Captured) {
    let (mut app, captured) = build_rig(pose);
    let spawn = scene.spawn;
    app.add_systems(
        Startup,
        move |mut commands: Commands, mut assets: SceneAssets| {
            spawn_subject(spawn, cx, offset, &mut commands, &mut assets);
        },
    );
    (app, captured)
}

/// Spawn a registered scene's `spawn` under a [`SubjectRoot`] moved by `offset`
/// (Second Life metres), and return the root.
pub(crate) fn spawn_subject(
    spawn: fn(SceneCx, Entity, &mut Commands, &mut SceneAssets<'_>),
    cx: SceneCx,
    offset: Vec3,
    commands: &mut Commands,
    assets: &mut SceneAssets<'_>,
) -> Entity {
    // The basis change, then the subject's offset expressed in Bevy's frame: the
    // root's translation is applied after its rotation.
    let basis = scene_root_transform().rotation;
    // Inserted over the bundle's own transform rather than beside it: one bundle
    // may not carry a component twice.
    let root = commands
        .spawn((scene_root(), SubjectRoot))
        .insert(Transform::from_rotation(basis).with_translation(basis.mul_vec3(offset)))
        .id();
    spawn(cx, root, commands, assets);
    root
}

/// The camera transform of `pose`, converted from Second Life region-local
/// metres exactly as `crate::render_gallery` converts it.
pub(crate) fn camera_transform(pose: SceneCamera) -> Transform {
    let basis = scene_root_transform().rotation;
    let position = basis.mul_vec3(pose.position);
    let look_at = basis.mul_vec3(pose.look_at);
    Transform::from_translation(position).looking_at(look_at, Vec3::Y)
}

/// The headless readback rig with no scene in it: the viewer's bare render
/// stack, a render-to-texture camera at `pose`, and a `Readback` that drains each
/// rendered frame into the returned [`Captured`] cell. [`build_posed_app`] adds
/// a scene to it at start-up; the context matrix spawns and despawns one scene
/// after another in a single rig (`crate::render_stage::CellRigs`).
pub(crate) fn build_rig(pose: SceneCamera) -> (App, Captured) {
    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                // Headless: no window at all, and the app must not exit for the
                // lack of one.
                primary_window: None,
                exit_condition: bevy::window::ExitCondition::DontExit,
                ..default()
            })
            .set(ImagePlugin::default_nearest())
            // No event loop: the test drives `update` itself, so the frames are
            // counted rather than raced.
            .disable::<WinitPlugin>()
            // No render thread either: with the render app run inline, one
            // `update` is exactly one rendered frame, and everything the render
            // world logs lands on this thread's log capture.
            .disable::<PipelinedRenderingPlugin>()
            // The test harness owns the subscriber (`crate::render_test`'s
            // `capture_logs` may be installed); two would clash.
            .disable::<LogPlugin>(),
    )
    .add_plugins(ScheduleRunnerPlugin::run_loop(Duration::ZERO))
    .add_plugins(PipelineStatusPlugin)
    .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));

    // The viewer's own render stack, in its bare form: the material pipelines
    // every registered scene is drawn with, the reflection probes (without which a
    // mirror reflects nothing and the check is vacuous), the water-relative
    // transparency ordering (without which a water scene renders a *different
    // picture* — the sea writes depth, so which translucent content is drawn before
    // it is decided there), the waterline split and the probe render-layer
    // propagation `scene_root()` relies on. Not the sky, the sea or the lights:
    // the registered scenes stage their own, and two skies would be no scene at
    // all. `SceneRuntimePlugin` then fills in the drivers the viewer registers
    // elsewhere, so a scene renders here what it renders in the viewer.
    app.add_plugins(ViewerRenderPlugins::bare())
        .add_plugins(SceneRuntimePlugin)
        .insert_resource(DirectionalLightShadowMap::default())
        // No flat ambient, stated rather than inherited from Bevy's default. Every
        // assertion here is about a *reflection*, and the probes supplying the
        // ambient is precisely the viewer's lighting model (the sky scales the
        // ambient it asks for by `probes::probe_ambient_scale`, `0.0` by default).
        // Bevy's default 80 nits of fill would wash the very contrast between a
        // mirror's four coloured neighbours that decides which side each landed on.
        .insert_resource(GlobalAmbientLight {
            brightness: 0.0,
            ..default()
        })
        // Realtime mirrors on, which the viewer ships off as the reference does:
        // the mirror scene exists to check the hero path, and with mirrors off its
        // probe would be an ordinary local one.
        .insert_resource(sl_viewer_world_scene::probes::MirrorSettings::new(true))
        .init_resource::<Captured>();

    let captured = app.world().resource::<Captured>().clone();

    // The render target: an ordinary image, plus `COPY_SRC` so the readback can
    // lift it back off the GPU.
    // `new_target_texture` sets TEXTURE_BINDING | COPY_DST | RENDER_ATTACHMENT, as
    // `crate::probes` relies on for its capture faces; the readback additionally
    // reads the frame as a copy source.
    let mut target = Image::new_target_texture(FRAME, FRAME, TextureFormat::Rgba8UnormSrgb, None);
    target.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    let target = app.world_mut().resource_mut::<Assets<Image>>().add(target);

    let readback_target = target.clone();
    app.add_systems(Startup, move |mut commands: Commands| {
        // The viewer's own camera bundle (its exposure, HDR target and the
        // `ViewerCamera` marker `install_global_probe` binds the default probe
        // to), aimed into the readback target — in Bevy 0.19 the render target
        // is its own component, the same way `crate::probes` targets its capture
        // faces.
        commands
            .spawn((
                viewer_camera_bundle(camera_transform(pose)),
                RenderTarget::Image(readback_target.clone().into()),
                Name::new("readback-camera"),
            ))
            // The bundle switches Bevy's tone mapper off because the viewer
            // tone-maps in its own pass — which the bare stack does not run.
            // Without any tone mapper the HDR frame lands in the 8-bit target raw
            // and clipped, and a half-transparent face blended over a bright plate
            // reads as opaque. Keep Bevy's, as the rig always had.
            .insert(Tonemapping::default());
        commands.spawn(Readback::texture(readback_target.clone()));
    });
    app.add_observer(
        move |readback: On<ReadbackComplete>, captured: Res<Captured>| {
            if let Ok(mut slot) = captured.0.lock() {
                *slot = Some(readback.data.clone());
            }
        },
    );

    (app, captured)
}

/// Render one registered scene, read the frame back, and project `points` (in
/// **Bevy world space**) onto it.
///
/// Returns `None` when no frame came back — see [the module docs](self): a
/// machine with no GPU adapter cannot answer these questions and should say so
/// rather than fail.
pub(crate) fn capture(
    scene: &RenderScene,
    cx: SceneCx,
    points: &[Vec3],
) -> Option<(Frame, Projected)> {
    capture_with(scene, cx, points, |_app| {})
}

/// [`capture`], with a `prepare` hook that may add systems or resources to the
/// built app before it runs — how a test stages something *around* a scene (an
/// occluder, a marker subject, a sea) without registering a scene for it.
pub(crate) fn capture_with(
    scene: &RenderScene,
    cx: SceneCx,
    points: &[Vec3],
    prepare: impl FnOnce(&mut App),
) -> Option<(Frame, Projected)> {
    let _gpu = gpu_lock();
    let (logs, _guard) = capture_logs();
    let (mut app, captured) = build_readback_app(scene, cx);
    prepare(&mut app);

    // `App::finish`/`cleanup` build the render app; if there is no adapter this is
    // where it gives up, and a machine without a GPU should skip rather than fail.
    app.finish();
    app.cleanup();
    if let Err(error) = warm_up(&mut app, &captured) {
        assert!(
            matches!(error, SettleError::NoAdapter),
            "the `{}` scene never settled: {error}",
            scene.id
        );
        return None;
    }

    // A scene with a timeline is captured at its last sample — the moment its
    // own declaration says it has done what it does — and a static one at
    // `CAPTURE_AT_SECS`.
    let at = scene
        .timeline
        .samples
        .last()
        .copied()
        .unwrap_or(0.0)
        .max(CAPTURE_AT_SECS);
    let frame = Frame::from_rgba8(frame_at(&mut app, &captured, at)?, FRAME, FRAME)?;
    check_logs(&logs, scene.id);

    // Project through the very camera that drew the frame, rather than
    // re-deriving its projection by hand.
    let mut cameras = app
        .world_mut()
        .query_filtered::<(&Camera, &GlobalTransform), With<ViewerCamera>>();
    let projected = cameras
        .single(app.world())
        .map(|(camera, transform)| {
            Projected(
                points
                    .iter()
                    .map(|point| camera.world_to_viewport(transform, *point).ok())
                    .collect(),
            )
        })
        .unwrap_or_default();
    Some((frame, projected))
}

/// Render `scene` at two different `globals.time` values and read both frames back,
/// for verifying **GPU-time-driven** animation. A texture animation now runs
/// entirely in the shader (`face_material.wesl`'s `sl_animated_uv` from
/// `globals.time`), so it is invisible to any CPU-state digest — the only honest
/// check is that the rendered **pixels** actually differ over time. Both samples
/// land at fixed scene times, so identical times render identical bytes and any
/// difference is the animation.
///
/// Returns `None` on a machine with no GPU adapter (like [`capture`]).
pub(crate) fn capture_over_time(scene: &RenderScene, cx: SceneCx) -> Option<(Frame, Frame)> {
    /// The first sample's scene time: past the start, a few flipbook cells in.
    const EARLY_SECS: f32 = 0.5;
    /// Scene time between the two samples: many flipbook cells later.
    const BETWEEN_SECS: f32 = 1.8;

    let _gpu = gpu_lock();
    let (logs, _guard) = capture_logs();
    let (mut app, captured) = build_readback_app(scene, cx);
    app.finish();
    app.cleanup();
    if let Err(error) = warm_up(&mut app, &captured) {
        assert!(
            matches!(error, SettleError::NoAdapter),
            "the `{}` scene never settled: {error}",
            scene.id
        );
        return None;
    }
    let early = Frame::from_rgba8(frame_at(&mut app, &captured, EARLY_SECS)?, FRAME, FRAME)?;
    let later = Frame::from_rgba8(frame_at(&mut app, &captured, BETWEEN_SECS)?, FRAME, FRAME)?;
    check_logs(&logs, scene.id);
    Some((early, later))
}

#[cfg(test)]
mod tests {
    use super::{
        CAP_PAIR_OPAQUE_X, CAP_PAIR_TOP, CAP_PAIR_TRANSLUCENT_X, CAPTURE_AT_SECS, FRAME,
        HALF_EMERGENT, SCENE_WATER_LEVEL, SettleError, build_readback_app, capture,
        capture_over_time, capture_with, check_logs, frame_at, gpu_lock, row_to_f32, warm_up,
    };
    use crate::environment::EnvironmentState;
    use crate::pixel_oracle::{
        CellVerdict, Frame, Marker, Patch, Silhouette, centroid, differing_pixels, dominant,
        read_cell,
    };
    use crate::render_scene::{
        RenderScene, SCENES, SceneAssets, SceneCamera, SceneCx, SceneLighting,
        TEXTURE_FILTER_BLEND_X, TEXTURE_FILTER_FLAT_X, TEXTURE_FILTER_STAGE, Timeline, scene_root,
    };
    use crate::render_test::{TestError, capture_logs};
    use crate::underwater_fog::UnderwaterFogPlugin;
    use crate::viewer_camera::viewer_projection;
    use crate::world_api::ViewerCamera;
    use bevy::core_pipeline::tonemapping::Tonemapping;
    use bevy::prelude::*;
    use pretty_assertions::assert_eq;

    /// The frame's two spellings are the same number.
    #[test]
    fn the_two_spellings_of_the_frame_size_agree() {
        assert_eq!(
            u32::from(super::FRAME_SIDE),
            FRAME,
            "the CPU projection would map onto a different frame from the one the rig renders"
        );
    }

    /// **The CPU framing projection is the camera that actually drew the frame.**
    ///
    /// [`crate::render_test::framing_pixel`] reproduces this rig's camera without
    /// a renderer, so the render tier can *record* where a subject's centre lands
    /// in the picture — a baseline fact that costs no GPU. That is only worth
    /// anything while the reproduction is faithful, and it is a reproduction:
    /// a changed basis, pose or projection here would leave the recorded pixels
    /// looking perfectly stable while the picture moved.
    ///
    /// So the two are held to each other on any machine that can render, at points
    /// spread across the frame rather than at the centre alone — a centre-only
    /// check passes under a wrong field of view.
    ///
    /// Skips when no frame came back (no GPU adapter).
    #[test]
    fn the_cpu_framing_projection_agrees_with_the_rendered_camera() -> Result<(), TestError> {
        let scene = SCENES
            .iter()
            .find(|scene| scene.id == "prim-box")
            .ok_or("the `prim-box` scene is not registered")?;
        // Bevy world space, spread over the frame: the origin the camera aims at,
        // and four points off it on each axis.
        let points = [
            Vec3::ZERO,
            Vec3::new(0.4, 0.0, 0.0),
            Vec3::new(-0.4, 0.0, 0.0),
            Vec3::new(0.0, 0.4, 0.0),
            Vec3::new(0.0, 0.0, 0.4),
        ];
        let Some((_frame, projected)) = capture(scene, SceneCx::new(), &points) else {
            return Ok(());
        };
        for (index, point) in points.iter().enumerate() {
            let rendered = projected
                .get(index)
                .ok_or("the rig's own camera put a test point off the frame")?;
            let cpu = crate::render_test::framing_pixel(scene.camera, *point)
                .ok_or("the CPU projection put a test point off the frame")?;
            let dx = (rendered.x - cpu.x).abs();
            let dy = (rendered.y - cpu.y).abs();
            assert!(
                dx < 0.5 && dy < 0.5,
                "the CPU projection of {point:?} lands at {cpu} where the camera that drew the \
                 frame puts it at {rendered} — the reproduction has drifted from the rig, so \
                 every recorded framing pixel is measuring something else"
            );
        }
        Ok(())
    }

    /// **Each neighbour's reflection lands on the mirror's own side of it.**
    ///
    /// The check the mirror scene exists for, and the one that would have caught
    /// **R22i** — every local reflection probe reflecting the world rotated 90°
    /// about X — without a human noticing that a yellow reflection faced the
    /// camera instead of pointing down.
    ///
    /// The claim is deliberately geometric rather than photometric: the red prim is
    /// at `-X` and the green at `+X`, so on a mirror ball between them the red
    /// reflection must come back on the **opposite side of the ball** from the
    /// green — and the pair on the other axis (blue behind, yellow below) likewise.
    /// No golden image, no exact pixel, nothing a driver version moves. An axis
    /// swap fails it.
    ///
    /// Skips when no frame came back (no GPU adapter — see the module docs),
    /// because a machine that cannot render cannot answer.
    #[test]
    fn the_mirror_reflects_each_neighbour_on_its_own_side() -> Result<(), TestError> {
        let scene = SCENES
            .iter()
            .find(|scene| scene.id == "metallic-sphere-among-prims")
            .ok_or("the `metallic-sphere-among-prims` scene is not registered")?;
        // The mirror's centre, and a point on its silhouette — projected by the
        // camera that draws the frame, so the disc is measured rather than
        // guessed. The sphere is a 1 m ball at the scene origin; `Vec3::Y * 0.5`
        // is on its surface, and any perpendicular offset would do.
        let Some((frame, projected)) = capture(
            scene,
            SceneCx::new(),
            &[Vec3::ZERO, Vec3::new(0.0, 0.5, 0.0)],
        ) else {
            warn!("skipping: no frame came back, so this machine has no usable GPU adapter");
            return Ok(());
        };
        let (centre, edge) = projected
            .get(0)
            .zip(projected.get(1))
            .ok_or("the mirror did not project onto the frame — the camera is not looking at it")?;
        // Inside the silhouette, not on it: the rim is a grazing-angle smear of
        // everything at once and says nothing about direction.
        let radius = Vec2::new(edge.x - centre.x, edge.y - centre.y).length() * 0.85;
        assert!(
            radius > 8.0,
            "the mirror covers only {radius} px of the frame — too few to tell a reflection's \
             side from rounding"
        );

        // Blue is deliberately not required. It sits *behind* the ball, and on a
        // mirror sphere the world behind reflects into the **limb** — a
        // grazing-angle sliver a few pixels wide, which is a flake waiting to
        // happen rather than a check.
        let disc = Silhouette { centre, radius };
        let found: Vec<(Marker, Vec2)> = [Marker::Red, Marker::Green, Marker::Yellow]
            .into_iter()
            .filter_map(|marker| centroid(&frame, disc, marker).map(|at| (marker, at)))
            .collect();
        assert_eq!(
            found.len(),
            3_usize,
            "the red, green and yellow neighbours must each appear *in the mirror*; found {:?} \
             — if one is missing the mirror is not reflecting it at all, and every comparison \
             below would pass by looking at nothing",
            found
                .iter()
                .map(|(marker, _)| marker.name())
                .collect::<Vec<_>>()
        );
        let at = |marker: Marker| -> Vec2 {
            found
                .iter()
                .find(|(name, _)| *name == marker)
                .map_or(Vec2::ZERO, |(_, at)| *at)
        };
        let (red, green, yellow) = (at(Marker::Red), at(Marker::Green), at(Marker::Yellow));

        // Red (`-X`) and green (`+X`) must come back on opposite sides of the ball.
        let horizontal = (red.x - green.x).abs();
        assert!(
            horizontal > radius * 0.5,
            "the red (-X) and green (+X) neighbours must reflect on opposite sides of the \
             mirror, but landed only {horizontal} px apart across a {radius} px disc (red at \
             {red}, green at {green})"
        );

        // **The R22i check.** Yellow is *below* the mirror, so it must reflect off
        // the ball's underside — screen-down, which is `+y` (the projected `edge`
        // above sits at a smaller `y` than the centre, so world up is screen up).
        //
        // This pair is the whole point and the horizontal one above cannot replace
        // it: R22i rotates the sampled direction about **X**, and a rotation about
        // X does not move the X axis — red and green stay exactly where they
        // belong while the world turns underneath them. Under the bug the
        // downward neighbour is read as pointing at the viewer and its reflection
        // walks to the middle of the ball, which is precisely how a human
        // described it: "the yellow reflection faces the camera instead of facing
        // downwards".
        let below = yellow.y - centre.y;
        assert!(
            below > radius * 0.3,
            "the yellow neighbour is below the mirror, so its reflection must come back off the \
             underside — but it landed {below} px below the centre of a {radius} px disc \
             (yellow at {yellow}, centre {centre}). A reflection of the world-below arriving at \
             the middle of the ball is R22i: the probe is sampling its cube through the Second \
             Life -> Bevy basis change instead of in the world space it was captured in"
        );
        Ok(())
    }

    /// **A texture animation actually moves on screen.**
    ///
    /// The flipbook's animation runs entirely in the shader
    /// (`face_material.wesl`'s `sl_animated_uv`, evaluated from `globals.time`), so
    /// its material's CPU state does not change frame to frame — a CPU-state digest
    /// (`crate::render_test`) cannot see it, and a CPU re-evaluation would only test
    /// the Rust reference against itself. The one honest check is that the **rendered
    /// pixels** differ at two different times: render the 4×4 flipbook near the start
    /// and ~1.8 s later (many cells on, at 8 fps) and require the frame to have
    /// changed. This is what fails if the WGSL animation is wrong or never runs.
    #[test]
    fn a_texture_animation_actually_moves_on_screen() -> Result<(), TestError> {
        let scene = SCENES
            .iter()
            .find(|scene| scene.id == "texture-anim-flipbook")
            .ok_or("the texture-anim-flipbook scene is not registered")?;
        let Some((early, later)) = capture_over_time(scene, SceneCx::new()) else {
            // No GPU adapter: skip, like the rest of this pixel tier.
            return Ok(());
        };
        // Deterministic rendering: identical times render identical bytes, so any
        // difference is the animation. Require a substantial change (hundreds of
        // pixels) so a stray texel could never pass it — a real cell change repaints a
        // large part of the face.
        let differing = differing_pixels(&early, &later, None);
        assert!(
            differing > 250,
            "the flipbook rendered near-identically at two different times ({differing} of {} \
             pixels differ) — its GPU texture animation did not change the frame, so the shader \
             is not animating what is on screen (or the prim did not render at all)",
            early.size().element_product(),
        );
        Ok(())
    }

    /// **A legacy Blinn-Phong material with a specular map renders without crashing.**
    ///
    /// The `legacy-material-face` scene sets a normal *and* a specular map (the full
    /// legacy workflow), so rendering it exercises the shader's `MAP_FLAG_SPEC`
    /// re-sample path and the analytic Blinn-Phong lobe on the GPU — the path that
    /// only runs once a specular map is actually assigned (the build tool's Material
    /// tab, or a sim material that carries one). A shader / bind-group fault there
    /// aborts the render, so simply getting a frame back is the check.
    #[test]
    fn a_legacy_specular_material_renders() -> Result<(), TestError> {
        let scene = SCENES
            .iter()
            .find(|scene| scene.id == "legacy-material-face")
            .ok_or("the legacy-material-face scene is not registered")?;
        let Some((frame, _projected)) = capture(scene, SceneCx::new(), &[]) else {
            // No GPU adapter: skip, like the rest of this pixel tier.
            return Ok(());
        };
        assert!(
            !frame.bytes().is_empty(),
            "the legacy specular scene produced an empty frame — the specular-map render path faulted"
        );
        Ok(())
    }

    /// **Adding a specular map to a live legacy material does not fault the render.**
    ///
    /// The build tool's Material tab previews a legacy edit by mutating an
    /// **already-prepared** face material in place — the case the static
    /// [`a_legacy_specular_material_renders`] scene does not cover. Bevy frees and
    /// **fully recreates** an `ExtendedMaterial`'s (bindless) bind group on any
    /// change, so turning the specular map from the fallback to a real texture at
    /// runtime re-prepares the material against the live GPU resources. This drives
    /// exactly that transition (clear the specular map, render, re-add it, render) on
    /// the legacy scene's materials — which carry a normal map too, so it is the real
    /// "add a specular map to a bumped face" edit. A bind-group / bindless fault
    /// aborts the render; getting frames back after the mutation is the check.
    #[test]
    fn adding_a_specular_map_at_runtime_does_not_crash() -> Result<(), TestError> {
        use crate::face_material::{FaceMaterial, MAP_FLAG_SPEC};

        let scene = SCENES
            .iter()
            .find(|scene| scene.id == "legacy-material-face")
            .ok_or("the legacy-material-face scene is not registered")?;
        let _gpu = gpu_lock();
        let (logs, _guard) = capture_logs();
        let (mut app, captured) = build_readback_app(scene, SceneCx::new());
        app.finish();
        app.cleanup();
        match warm_up(&mut app, &captured) {
            Ok(()) => {}
            // No GPU adapter (no frame came back): skip, like the rest of this tier.
            Err(SettleError::NoAdapter) => return Ok(()),
            Err(error) => return Err(format!("the legacy scene never settled: {error}").into()),
        }
        if frame_at(&mut app, &captured, CAPTURE_AT_SECS).is_none() {
            return Ok(());
        }

        // The legacy face materials and their (real) specular map handles.
        let spec_faces: Vec<(AssetId<FaceMaterial>, Handle<Image>)> = app
            .world()
            .resource::<Assets<FaceMaterial>>()
            .iter()
            .filter(|(_id, material)| material.extension.params.map_flags & MAP_FLAG_SPEC != 0)
            .map(|(id, material)| (id, material.extension.specular_map.clone()))
            .collect();
        assert!(
            !spec_faces.is_empty(),
            "the legacy scene has no specular-mapped face to mutate — the fixture changed"
        );

        // Real -> fallback: drop the specular map (the live preview clearing it).
        {
            let mut materials = app.world_mut().resource_mut::<Assets<FaceMaterial>>();
            for (id, _handle) in &spec_faces {
                if let Some(mut material) = materials.get_mut(*id) {
                    material.extension.specular_map = Handle::default();
                    material.extension.params.map_flags &= !MAP_FLAG_SPEC;
                }
            }
        }
        app.update();

        // Fallback -> real: re-add the specular map at runtime (the faulting edit).
        {
            let mut materials = app.world_mut().resource_mut::<Assets<FaceMaterial>>();
            for (id, handle) in &spec_faces {
                if let Some(mut material) = materials.get_mut(*id) {
                    material.extension.specular_map = handle.clone();
                    material.extension.params.map_flags |= MAP_FLAG_SPEC;
                }
            }
        }
        // A frame after the re-prepare, rendered settled: reaching here without an
        // abort means the runtime re-prepare survived, and the log check catches a
        // fault that was reported rather than fatal.
        if frame_at(&mut app, &captured, 0.0).is_none() {
            return Err("no frame came back after the specular map was re-added".into());
        }
        check_logs(&logs, "legacy-material-face (runtime specular map)");
        Ok(())
    }

    /// How high the haze stage's eye stands over the default sea, in metres —
    /// under the four-metre tolerance the far clip used to hand an empty pixel,
    /// and off a whole metre so no row's top edge lands on the surface itself.
    const HAZE_EYE_HEIGHT: f32 = 0.3;

    /// The haze stage's vertical field of view, in radians: one row of the frame
    /// spans one metre of height at the far clip (`256 / 4096`), so the rows the
    /// old tolerance fogged are four whole rows and not a fraction of one.
    const HAZE_FOV: f32 = 0.0625;

    /// An empty stage with the eye just over the sea, looking level at the
    /// horizon, so the horizon falls on the frame's middle row boundary.
    const HAZE_STAGE: RenderScene = RenderScene {
        id: "test-haze-horizon-stage",
        what: "nothing but the water-haze pass, from an eye just over the sea looking level",
        timeline: Timeline { samples: &[0.0] },
        lighting: SceneLighting::Own,
        camera: SceneCamera {
            position: Vec3::new(0.0, 0.0, SCENE_WATER_LEVEL + HAZE_EYE_HEIGHT),
            look_at: Vec3::new(0.0, 100.0, SCENE_WATER_LEVEL + HAZE_EYE_HEIGHT),
        },
        spawn: haze_stage_spawn,
        subject: None,
        applies: &[],
    };

    /// The haze stage stages nothing: the pass fogs empty depth by itself.
    fn haze_stage_spawn(
        _cx: SceneCx,
        _root: Entity,
        _commands: &mut Commands,
        _assets: &mut SceneAssets,
    ) {
    }

    /// Narrow the readback camera to [`HAZE_FOV`] and take the linear output, so
    /// a fogged row reads as the fog colour and an unfogged one as the clear.
    fn pin_haze_camera(
        mut cameras: Query<(&mut Projection, &mut Tonemapping), With<ViewerCamera>>,
    ) {
        for (mut projection, mut tonemapping) in &mut cameras {
            if let Projection::Perspective(perspective) = projection.as_mut()
                && perspective.fov.to_bits() != HAZE_FOV.to_bits()
            {
                perspective.fov = HAZE_FOV;
            }
            if *tonemapping != Tonemapping::None {
                *tonemapping = Tonemapping::None;
            }
        }
    }

    /// The height, over the sea level's datum, at which the view ray through the
    /// **top edge** of frame row `row` (centre column) reaches the far clip.
    fn row_top_height_at_far_clip(row: u32) -> f64 {
        let far = f64::from(viewer_projection().far);
        let tan_half = (f64::from(HAZE_FOV) / 2.0).tan();
        let ndc = 1.0 - 2.0 * f64::from(row) / f64::from(FRAME);
        let slope = ndc * tan_half;
        let up = slope / (1.0 + slope * slope).sqrt();
        f64::from(SCENE_WATER_LEVEL + HAZE_EYE_HEIGHT) + far * up
    }

    /// **The water haze fogs no sky above the sea** (`viewer-horizon-thin-line-flashes`).
    ///
    /// The haze pass fogs a pixel whose depth is empty by the point its ray reaches
    /// at the far clip. Two things once put that fog on sky that is *not* under the
    /// water, and together they drew a dark line along the top of the sea whose
    /// height followed the eye's, so an idling avatar's bob made it flash:
    ///
    /// - the distance tolerance meant for positions rebuilt from the depth buffer —
    ///   four metres at the far clip, more than an eye's height over the sea — fogged
    ///   rays that pass *above* the surface;
    /// - the pass decides once per pixel but blends onto every multisample, so a
    ///   pixel fogged from its centre went dark in the part the sea's far edge does
    ///   not cover.
    ///
    /// So a pixel of empty depth is fogged only when all of it is under the surface.
    /// This renders the pass alone over an empty stage, the eye 0.3 m over the sea
    /// and a field of view narrow enough that a row is a metre at the far clip, and
    /// holds every row to it: a row whose top edge reaches the far clip above the
    /// surface keeps the clear colour, and one whose top edge is well under it is
    /// fogged. The old tolerance fogged four rows above the horizon here, and the
    /// old centre test the row straddling it.
    #[test]
    fn the_water_haze_fogs_no_sky_above_the_sea() -> Result<(), TestError> {
        let Some((frame, _projected)) = capture_with(&HAZE_STAGE, SceneCx::new(), &[], |app| {
            app.init_resource::<EnvironmentState>()
                .add_plugins(UnderwaterFogPlugin)
                .add_systems(PreUpdate, pin_haze_camera);
        }) else {
            warn!("skipping: no frame came back, so this machine has no usable GPU adapter");
            return Ok(());
        };

        let column = FRAME / 2;
        let clear = frame.pixel(column, 0).ok_or("the frame has no top row")?;
        let level = f64::from(SCENE_WATER_LEVEL);
        let mut fogged_sky = Vec::new();
        let mut unfogged_sea = Vec::new();
        for row in 0..FRAME {
            let pixel = frame.pixel(column, row).ok_or("the frame is short")?;
            let difference = (pixel.x - clear.x)
                .abs()
                .max((pixel.y - clear.y).abs())
                .max((pixel.z - clear.z).abs());
            let top = row_top_height_at_far_clip(row);
            if top > level + 0.05 && difference > 1.5 / 255.0 {
                fogged_sky.push((row, top, pixel));
            }
            if top < level - 0.5 && difference < 8.0 / 255.0 {
                unfogged_sea.push((row, top, pixel));
            }
        }
        assert!(
            unfogged_sea.is_empty(),
            "rows whose view rays are under the sea came out the clear colour \
             {clear:?}, so the haze pass did not run at all and the other half of this \
             test proves nothing: {unfogged_sea:?}"
        );
        assert!(
            fogged_sky.is_empty(),
            "rows whose top edge reaches the far clip above the sea were fogged \
             (row, height at the far clip, pixel; clear is {clear:?}): {fogged_sky:?}"
        );
        Ok(())
    }

    /// **The sea shows what is behind it.**
    ///
    /// The water surface is opaque, as the reference's is, and everything you see
    /// through it is a sample of a copy of the screen taken before the surface was
    /// drawn (`WaterMaterial::reads_view_transmission_texture`, the reference's
    /// `screenTex`). So the `water-surface` scene puts a strongly red slab on the sea
    /// bed, under the water and in front of the camera: with the refraction sample
    /// working, its colour reaches the frame *through* the sea; with the sample gone
    /// — an unbound copy, a wrong uv, a surface that went back to being a flat tint —
    /// an opaque sea hides it completely and no pixel is red.
    ///
    /// Nothing else in that scene is red, so this needs no golden image and no
    /// driver-stable exact value: it asks whether any pixel of the sea is dominated by
    /// the one channel only the submerged slab can supply.
    #[test]
    fn the_sea_shows_what_is_behind_it() -> Result<(), TestError> {
        let scene = SCENES
            .iter()
            .find(|scene| scene.id == "water-surface")
            .ok_or("the `water-surface` scene is not registered")?;
        let Some((frame, _projected)) = capture(scene, SceneCx::new(), &[]) else {
            // No GPU adapter: skip, like the rest of this pixel tier.
            warn!("skipping: no frame came back, so this machine has no usable GPU adapter");
            return Ok(());
        };

        // Count the pixels the slab's red could have reached. A whole-frame sweep
        // rather than a projected point: the refraction *displaces* the sample, so
        // where exactly the slab lands is precisely what this must not assume.
        let mut red = 0_u32;
        for y in 0..FRAME {
            for x in 0..FRAME {
                let Some(pixel) = frame.pixel(x, y) else {
                    continue;
                };
                if dominant(pixel) == Some(Marker::Red) {
                    red = red.saturating_add(1);
                }
            }
        }
        assert!(
            red > 100,
            "no part of the sea shows the red slab lying on the sea bed ({red} pixels \
             are red), so the water surface is not sampling the screen copy behind it \
             — an opaque sea with no refraction hides whatever is under it",
        );
        Ok(())
    }

    /// **A translucent prim that stands out of the water is still drawn.**
    ///
    /// `crate::transparency` sorts each translucent item into the pre-water bucket
    /// or the post-water one by **its centre height**, and the sea is drawn between
    /// them, opaque and writing depth. A prim centred *on* the waterline has
    /// fragments on both sides but only one centre, so all of it goes in one bucket
    /// — and when that is the pre-water one, the half standing above the surface is
    /// drawn before the sea, writes no depth of its own (it is alpha-blended), and
    /// the sea behind it then paints straight over it. It does not merely sort
    /// wrong: it vanishes.
    ///
    /// The reference has no such case, because it draws the same faces in **both**
    /// alpha pools, each clipped per fragment against the water plane
    /// (`lldrawpoolalpha.cpp`'s `waterSign` / `WATER_WATERPLANE`).
    ///
    /// The scene's prim is the only green thing in it, so this asks whether any
    /// pixel *above the waterline* is dominated by green — a question with a right
    /// answer that no driver difference changes. The band is located by projecting
    /// the prim's emergent half through the very camera that drew the frame, rather
    /// than by assuming where it landed.
    #[test]
    fn a_translucent_prim_standing_out_of_the_water_is_drawn() -> Result<(), TestError> {
        let scene = SCENES
            .iter()
            .find(|scene| scene.id == "water-straddling-translucent-prim")
            .ok_or("the `water-straddling-translucent-prim` scene is not registered")?;
        // The waterline at the prim, and the middle of its emergent half — in Bevy's
        // frame (Y up), which is what `capture` projects.
        let Some((frame, projected)) = capture(
            scene,
            SceneCx::new(),
            &[
                Vec3::new(0.0, SCENE_WATER_LEVEL, 0.0),
                Vec3::new(0.0, SCENE_WATER_LEVEL + HALF_EMERGENT, 0.0),
            ],
        ) else {
            warn!("skipping: no frame came back, so this machine has no usable GPU adapter");
            return Ok(());
        };
        let (waterline, emergent) = projected
            .get(0)
            .zip(projected.get(1))
            .ok_or("the prim did not project onto the frame — the camera is not looking at it")?;
        // Screen `y` grows downward, so the emergent half is *above* the waterline
        // on screen: everything between the two rows is the band under test.
        assert!(
            emergent.y < waterline.y,
            "the emergent half projected below the waterline ({emergent:?} vs {waterline:?}) — \
             the scene's camera is not above the surface",
        );
        let top = emergent.y.max(0.0);
        let bottom = waterline.y.min(row_to_f32(FRAME));
        let mut green = 0_u32;
        for y in 0..FRAME {
            let row = row_to_f32(y);
            if row < top || row > bottom {
                continue;
            }
            for x in 0..FRAME {
                let Some(pixel) = frame.pixel(x, y) else {
                    continue;
                };
                if dominant(pixel) == Some(Marker::Green) {
                    green = green.saturating_add(1);
                }
            }
        }
        assert!(
            green > 100,
            "the half of the translucent prim that stands above the water is not on screen \
             ({green} green pixels between rows {top} and {bottom}), so the depth-writing sea \
             painted over it — a prim straddling the surface is bucketed whole by its centre, \
             and the reference instead clips the same faces per fragment into both alpha pools",
        );
        Ok(())
    }

    /// **A half-transparent top cap is not drawn as an opaque one.**
    ///
    /// Seen from above, a translucent prim's top cap reads as solid on the grid
    /// ([[viewer-translucent-top-face-reads-opaque]]), and a photograph cannot say
    /// whether it is drawing opaque or blending: alpha blends **linear radiance**
    /// and the tone mapper compresses afterwards, so a face much brighter than what
    /// is behind it keeps most of its opaque *appearance* at half coverage.
    ///
    /// The scene supplies the control the grid cannot — two boxes identical but for
    /// their alpha, each with a red plate sealed inside just under its cap. The
    /// plate is the only red in the scene and it does not move, so the question is
    /// the same three-way one the matrix asks and not a distance against the
    /// animated sea: red through the half-transparent cap, none through the opaque
    /// one.
    #[test]
    fn a_half_transparent_cap_shows_what_is_sealed_under_it() -> Result<(), TestError> {
        let scene = SCENES
            .iter()
            .find(|scene| scene.id == "water-translucent-cap-pair")
            .ok_or("the `water-translucent-cap-pair` scene is not registered")?;
        let basis = crate::render_scene::scene_root_transform().rotation;
        let caps = [CAP_PAIR_TRANSLUCENT_X, CAP_PAIR_OPAQUE_X]
            .map(|x| basis.mul_vec3(Vec3::new(x, 0.0, CAP_PAIR_TOP)));
        let Some((frame, projected)) = capture(scene, SceneCx::new(), &caps) else {
            warn!("skipping: no frame came back, so this machine has no usable GPU adapter");
            return Ok(());
        };
        let (translucent, opaque) = projected
            .get(0)
            .zip(projected.get(1))
            .ok_or("a cap did not project onto the frame — the camera is not looking at them")?;
        // The same patch read the matrix uses, so one stray pixel decides nothing.
        let through = |at| {
            read_cell(&frame, Some(at), Marker::Green, Marker::Red)
                .is_some_and(|verdict| verdict == CellVerdict::Translucent)
        };
        assert!(
            through(translucent),
            "the plate sealed under the half-transparent cap did not reach the frame, so that \
             cap is drawing solid rather than compositing what is behind it",
        );
        assert!(
            !through(opaque),
            "the plate reached the frame through the **opaque** cap — the scene is not framing \
             what this test thinks it is, so its other half proves nothing",
        );
        Ok(())
    }

    /// **A world texture is filtered before it is decoded, as the reference's is**
    /// (`viewer-texture-filtering-in-linear-space`).
    ///
    /// The reference keeps fetched textures as plain `GL_RGBA8` and decodes sRGB in
    /// the shader, so the hardware blends the encoded bytes: halfway between a black
    /// and a white texel is byte 128. This viewer used `Rgba8UnormSrgb`, which
    /// decodes each texel first and blends in linear light, so the same point came
    /// out as byte 188, and every magnified or minified high-contrast texture was
    /// lighter than the reference's.
    ///
    /// The stage draws that blend beside a flat texel of byte 128, both unlit. With
    /// the decode after the filter the two match whatever happens to the colour
    /// afterwards; with it before, the blend is far brighter than the flat plate.
    #[test]
    fn a_world_texture_is_filtered_before_it_is_decoded() -> Result<(), TestError> {
        let basis = crate::render_scene::scene_root_transform().rotation;
        let points = [TEXTURE_FILTER_BLEND_X, TEXTURE_FILTER_FLAT_X]
            .map(|x| basis.mul_vec3(Vec3::new(x, 0.0, 0.0)));
        let Some((frame, projected)) =
            capture_with(&TEXTURE_FILTER_STAGE, SceneCx::new(), &points, |app| {
                app.add_systems(PreUpdate, linear_output);
            })
        else {
            warn!("skipping: no frame came back, so this machine has no usable GPU adapter");
            return Ok(());
        };
        let (blend_at, flat_at) = projected
            .get(0)
            .zip(projected.get(1))
            .ok_or("a plate did not project onto the frame")?;
        let pixel_at = |at: Vec2| {
            #[expect(
                clippy::as_conversions,
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a projected point inside the 256-pixel frame, rounded to its pixel"
            )]
            let (x, y) = (at.x.round().max(0.0) as u32, at.y.round().max(0.0) as u32);
            frame.pixel(x, y)
        };
        let blend = pixel_at(blend_at).ok_or("the blend plate's centre is off the frame")?;
        let flat = pixel_at(flat_at).ok_or("the flat plate's centre is off the frame")?;
        assert!(
            flat.x > 0.1 && flat.x < 0.9,
            "the flat byte-128 plate rendered {flat:?}, so the stage is not showing the plates \
             and the comparison below proves nothing"
        );
        let difference = (blend.x - flat.x)
            .abs()
            .max((blend.y - flat.y).abs())
            .max((blend.z - flat.z).abs());
        assert!(
            difference < 6.0 / 255.0,
            "halfway between a black and a white texel rendered {blend:?}, where a flat texel of \
             byte 128 rendered {flat:?}: the texture was filtered after its sRGB decode (in \
             linear light) rather than before it, as the reference filters"
        );
        Ok(())
    }

    /// How far the [`STAR_BLEND_STAGE`] camera stands from its two star quads.
    const STAR_BLEND_DISTANCE: f32 = 12.0;

    /// The side of each [`STAR_BLEND_STAGE`] star quad, in metres. Large on
    /// purpose: the star shader seeds its twinkle from the model-space vertex
    /// position, so a big quad runs through several twinkle cycles and holds
    /// fragments at every star alpha, where a unit quad near the origin would sit
    /// at a twinkle near zero and show nothing either way.
    const STAR_QUAD_SIDE: f32 = 6.0;

    /// The SL x of each [`STAR_BLEND_STAGE`] star quad's centre: the black-texel
    /// one left, the white-texel one right, a gap between them.
    const STAR_QUAD_X: [f32; 2] = [-3.3, 3.3];

    /// The flat colour the star quads are drawn over: the camera's clear colour,
    /// since the field is pinned to the far plane and any prim behind it would
    /// occlude it.
    const STAR_BACKGROUND: Color = Color::srgb(0.5, 0.5, 0.5);

    /// An empty stage looking at the two star quads [`spawn_star_quads`] adds.
    const STAR_BLEND_STAGE: RenderScene = RenderScene {
        id: "test-star-blend",
        what: "two star-field quads over a flat clear colour",
        timeline: Timeline { samples: &[0.0] },
        lighting: SceneLighting::Own,
        camera: SceneCamera {
            position: Vec3::new(0.0, -STAR_BLEND_DISTANCE, 0.0),
            look_at: Vec3::ZERO,
        },
        spawn: |_cx, _root, _commands, _assets| {},
        subject: None,
        applies: &[],
    };

    /// **A star adds light to the sky and never takes it away**
    /// (`viewer-stars-render-black-in-daylight`).
    ///
    /// The reference draws the field with `SRC_ALPHA, ONE` into an 8-bit target,
    /// so each star adds `rgb * min(alpha, 1)`. Bevy's `AlphaMode::Add` is the
    /// premultiplied pipeline, and the star shader used to hand it the amplified
    /// star alpha (up to 32) unpremultiplied, so the sky behind a star was scaled
    /// by `1 - alpha`: black specks over the blue daytime sky.
    ///
    /// The stage draws one star quad textured with a black bloom texel, which
    /// must leave the background exactly as it was, and one with a white texel,
    /// which must brighten it somewhere and darken it nowhere.
    #[test]
    fn a_star_adds_light_and_never_darkens_the_sky() -> Result<(), TestError> {
        let basis = crate::render_scene::scene_root_transform().rotation;
        let points = STAR_QUAD_X.map(|x| basis.mul_vec3(Vec3::new(x, 0.0, 0.0)));
        let Some((frame, projected)) =
            capture_with(&STAR_BLEND_STAGE, SceneCx::new(), &points, |app| {
                app.add_systems(Startup, spawn_star_quads)
                    .add_systems(PreUpdate, (linear_output, star_background));
            })
        else {
            warn!("skipping: no frame came back, so this machine has no usable GPU adapter");
            return Ok(());
        };
        let (black_at, white_at) = projected
            .get(0)
            .zip(projected.get(1))
            .ok_or("a star quad did not project onto the frame")?;
        let background = crate::pixel_oracle::corner_background(&frame);
        assert!(
            background.x > 0.3 && background.x < 0.7,
            "the background rendered {background:?}, so the stage is not showing its clear \
             colour and the comparison below proves nothing"
        );
        // A box well inside each quad's (about 110-pixel) footprint.
        let patch = |at: Vec2| -> Vec<Vec4> {
            #[expect(
                clippy::as_conversions,
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a projected point inside the 256-pixel frame, rounded to its pixel"
            )]
            let (cx, cy) = (at.x.round().max(0.0) as u32, at.y.round().max(0.0) as u32);
            let mut pixels = Vec::new();
            for y in cy.saturating_sub(35)..cy.saturating_add(35) {
                for x in cx.saturating_sub(35)..cx.saturating_add(35) {
                    pixels.extend(frame.pixel(x, y));
                }
            }
            pixels
        };
        let darkest = |pixels: &[Vec4]| {
            pixels
                .iter()
                .map(|pixel| pixel.x.min(pixel.y).min(pixel.z))
                .fold(f32::INFINITY, f32::min)
        };
        let black = patch(black_at);
        let white = patch(white_at);
        assert!(
            !black.is_empty() && !white.is_empty(),
            "a star quad's patch is off the frame"
        );
        let floor = background.x - 3.0 / 255.0;
        assert!(
            darkest(&black) >= floor,
            "a star whose bloom texel is black darkened the background {background:?} to {}: \
             the star pass is subtracting the sky behind it instead of adding to it",
            darkest(&black)
        );
        assert!(
            darkest(&white) >= floor,
            "a white star darkened the background {background:?} to {} somewhere: the star \
             pass is subtracting the sky behind it instead of adding to it",
            darkest(&white)
        );
        let brightest = white
            .iter()
            .map(|pixel| pixel.x)
            .fold(f32::NEG_INFINITY, f32::max);
        assert!(
            brightest > background.x + 0.2,
            "a white star at full brightness never rose above the background {background:?} \
             (brightest {brightest}), so the star pass drew nothing and the darkening checks \
             above prove nothing"
        );
        Ok(())
    }

    /// How far the [`PARTICLE_FOG_STAGE`]'s two billboards stand from the
    /// waterline, one under it and one over it, in metres.
    const PARTICLE_FOG_OFFSET: f32 = 2.5;

    /// The side of each [`PARTICLE_FOG_STAGE`] billboard, in metres: small enough
    /// that the submerged one is wholly under the surface and the other wholly
    /// over it, large enough to cover a patch of pixels.
    const PARTICLE_FOG_SIDE: f32 = 3.0;

    /// The water fog density the [`PARTICLE_FOG_STAGE`] runs with — well above a
    /// region's usual 4, so a few metres of water take most of the billboard's
    /// light and the fogged and unfogged readings are far apart.
    const PARTICLE_FOG_DENSITY: f32 = 16.0;

    /// Where the [`PARTICLE_FOG_STAGE`]'s billboards stand, in Second Life metres:
    /// the submerged one first, then the one over the surface.
    const PARTICLE_FOG_POINTS: [Vec3; 2] = [
        Vec3::new(
            -PARTICLE_FOG_OFFSET,
            0.0,
            SCENE_WATER_LEVEL - PARTICLE_FOG_OFFSET,
        ),
        Vec3::new(
            PARTICLE_FOG_OFFSET,
            0.0,
            SCENE_WATER_LEVEL + PARTICLE_FOG_OFFSET,
        ),
    ];

    /// An eye just over the sea, looking at the waterline where
    /// [`spawn_fog_particles`] stands one billboard under the surface and one
    /// over it.
    const PARTICLE_FOG_STAGE: RenderScene = RenderScene {
        id: "test-particle-water-fog",
        what: "one white particle billboard under the water surface and one above it",
        timeline: Timeline { samples: &[0.0] },
        lighting: SceneLighting::Own,
        camera: SceneCamera {
            position: Vec3::new(0.0, -12.0, SCENE_WATER_LEVEL + 1.5),
            look_at: Vec3::new(0.0, 0.0, SCENE_WATER_LEVEL),
        },
        spawn: |_cx, _root, _commands, _assets| {},
        subject: None,
        applies: &[],
    };

    /// **A particle under the water surface is fogged, as the reference fogs it**
    /// (`viewer-underwater-alpha-fog-remaining-materials`).
    ///
    /// A particle is alpha content and writes no depth, so the fullscreen haze pass
    /// cannot fog it; the reference fogs it per fragment in its alpha pool
    /// (`applySkyAndWaterFog`), and so must `particle.wesl`. The stage draws two
    /// identical unlit white billboards, one a few metres under the surface and one
    /// over it, in a thick fog. The one over the surface is the control: it must come
    /// out white, which proves the billboards drew at all. The submerged one must come
    /// out dark, most of its light taken by the water between it and the eye; drawn
    /// unfogged it reads exactly as white as the control.
    #[test]
    fn a_particle_under_the_water_is_fogged() -> Result<(), TestError> {
        let basis = crate::render_scene::scene_root_transform().rotation;
        let points = PARTICLE_FOG_POINTS.map(|point| basis.mul_vec3(point));
        let Some((frame, projected)) =
            capture_with(&PARTICLE_FOG_STAGE, SceneCx::new(), &points, |app| {
                app.init_resource::<EnvironmentState>();
                if let Some(mut environment) =
                    app.world_mut().get_resource_mut::<EnvironmentState>()
                {
                    for water in environment.settings.day_cycle.water_frames.values_mut() {
                        water.water_fog_density = PARTICLE_FOG_DENSITY;
                    }
                }
                app.add_plugins((
                    UnderwaterFogPlugin,
                    crate::particle_render::ParticleRenderPlugin,
                ))
                .add_systems(
                    Startup,
                    (
                        crate::particle_render::setup_particle_quad,
                        spawn_fog_particles,
                    )
                        .chain(),
                )
                .add_systems(PreUpdate, linear_output);
            })
        else {
            warn!("skipping: no frame came back, so this machine has no usable GPU adapter");
            return Ok(());
        };
        let (under_at, over_at) = projected
            .get(0)
            .zip(projected.get(1))
            .ok_or("a particle did not project onto the frame")?;
        // The brightest channel, averaged over a box well inside each billboard's
        // (about 50-pixel) footprint.
        let patch_brightness = |at: Vec2| -> Option<f32> {
            #[expect(
                clippy::as_conversions,
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a projected point inside the 256-pixel frame, rounded to its pixel"
            )]
            let (cx, cy) = (at.x.round().max(0.0) as u32, at.y.round().max(0.0) as u32);
            let mut sum = 0.0_f32;
            let mut count = 0.0_f32;
            for y in cy.saturating_sub(12)..cy.saturating_add(12) {
                for x in cx.saturating_sub(12)..cx.saturating_add(12) {
                    if let Some(pixel) = frame.pixel(x, y) {
                        sum += pixel.x.max(pixel.y).max(pixel.z);
                        count += 1.0;
                    }
                }
            }
            (count > 0.0).then_some(sum / count)
        };
        let under = patch_brightness(under_at).ok_or("the submerged particle is off the frame")?;
        let over =
            patch_brightness(over_at).ok_or("the particle over the water is off the frame")?;
        assert!(
            over > 0.9,
            "the white particle over the water came out at {over}, so the billboards did not \
             draw and the fog check proves nothing"
        );
        assert!(
            under < 0.5,
            "the white particle {PARTICLE_FOG_OFFSET} m under the water came out at {under} \
             (the one over it at {over}): the particle shader is not applying the water fog"
        );
        Ok(())
    }

    /// Spawn the [`PARTICLE_FOG_STAGE`]'s cloud — the two billboards of
    /// [`PARTICLE_FOG_POINTS`], unlit white, through the viewer's own instanced
    /// particle renderer — and the directional light the particle shader takes its
    /// fog `KS` term from (a view without one is the HUD, which it never fogs).
    fn spawn_fog_particles(
        mut commands: Commands,
        quad: Res<crate::particle_render::ParticleQuad>,
        mut images: ResMut<Assets<Image>>,
    ) {
        use crate::particle_render::{
            ParticleBlend, ParticleDrawParams, ParticleInstance, ParticleInstances,
        };
        use bevy::camera::visibility::NoFrustumCulling;
        use bevy::render::batching::NoAutomaticBatching;

        let basis = crate::render_scene::scene_root_transform().rotation;
        let instances = PARTICLE_FOG_POINTS
            .iter()
            .map(|point| ParticleInstance {
                position: basis.mul_vec3(*point).to_array(),
                scale: [PARTICLE_FOG_SIDE, PARTICLE_FOG_SIDE],
                color: [1.0; 4],
                velocity: [0.0; 3],
                flags: 0,
                glow: 0.0,
            })
            .collect();
        commands.spawn((
            Mesh3d(quad.mesh.clone()),
            Transform::IDENTITY,
            NoFrustumCulling,
            NoAutomaticBatching,
            ParticleInstances { instances },
            ParticleDrawParams {
                texture: images.add(one_texel([255; 4])),
                blend: ParticleBlend::ALPHA,
                unlit: true,
                sort_center: basis.mul_vec3(Vec3::new(0.0, 0.0, SCENE_WATER_LEVEL)),
            },
            Name::new("particle-water-fog/cloud"),
        ));
        // Straight down, so the fog's `KS` is the reference's for a sun overhead.
        commands.spawn((
            DirectionalLight::default(),
            Transform::from_xyz(0.0, 100.0, 0.0).looking_at(Vec3::ZERO, Vec3::Z),
        ));
    }

    /// How far in front of the camera the [`PARTICLE_BLEND_STAGE`]'s billboards
    /// stand, in metres.
    const PARTICLE_BLEND_DISTANCE: f32 = 12.0;

    /// The side of each [`PARTICLE_BLEND_STAGE`] billboard, in metres.
    const PARTICLE_BLEND_SIDE: f32 = 3.0;

    /// The [`PARTICLE_BLEND_STAGE`]'s two billboards, side by side in Second Life
    /// metres: the half-transparent one left, the opaque control right.
    const PARTICLE_BLEND_POINTS: [Vec3; 2] = [Vec3::new(-2.5, 0.0, 0.0), Vec3::new(2.5, 0.0, 0.0)];

    /// The alpha byte of the [`PARTICLE_BLEND_STAGE`]'s half-transparent texel.
    const PARTICLE_BLEND_HALF_ALPHA: u8 = 128;

    /// An empty stage, cleared to black, looking at the two additive billboards
    /// [`spawn_additive_particles`] adds.
    const PARTICLE_BLEND_STAGE: RenderScene = RenderScene {
        id: "test-particle-additive-blend",
        what: "two additive white particle billboards over black, one half transparent",
        timeline: Timeline { samples: &[0.0] },
        lighting: SceneLighting::Own,
        camera: SceneCamera {
            position: Vec3::new(0.0, -PARTICLE_BLEND_DISTANCE, 0.0),
            look_at: Vec3::ZERO,
        },
        spawn: |_cx, _root, _commands, _assets| {},
        subject: None,
        applies: &[],
    };

    /// **An additive particle adds its colour weighted by its alpha, as the
    /// reference adds it** (`viewer-particle-additive-ignores-source-factor`).
    ///
    /// The usual additive system is `(SOURCE_ALPHA, ONE)`, and the reference draws
    /// it with exactly that blend function, so a texel adds `rgb * alpha`. The stage
    /// draws two such clouds over black, each one white billboard: one texel half
    /// transparent, one opaque. The opaque one is the control — it must come out
    /// white. The half-transparent one must add half as much light; drawn `(ONE,
    /// ONE)`, as the blend used to be, it reads exactly as white as the control.
    #[test]
    fn an_additive_particle_adds_its_colour_weighted_by_alpha() -> Result<(), TestError> {
        let basis = crate::render_scene::scene_root_transform().rotation;
        let points = PARTICLE_BLEND_POINTS.map(|point| basis.mul_vec3(point));
        let Some((frame, projected)) =
            capture_with(&PARTICLE_BLEND_STAGE, SceneCx::new(), &points, |app| {
                app.add_plugins(crate::particle_render::ParticleRenderPlugin)
                    .add_systems(
                        Startup,
                        (
                            crate::particle_render::setup_particle_quad,
                            spawn_additive_particles,
                        )
                            .chain(),
                    )
                    .add_systems(PreUpdate, (linear_output, black_background));
            })
        else {
            warn!("skipping: no frame came back, so this machine has no usable GPU adapter");
            return Ok(());
        };
        let (half_at, opaque_at) = projected
            .get(0)
            .zip(projected.get(1))
            .ok_or("a particle did not project onto the frame")?;
        // The brightest channel, decoded to linear light and averaged over a box well
        // inside each billboard's footprint.
        let patch_linear = |at: Vec2| -> Option<f32> {
            #[expect(
                clippy::as_conversions,
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a projected point inside the 256-pixel frame, rounded to its pixel"
            )]
            let (cx, cy) = (at.x.round().max(0.0) as u32, at.y.round().max(0.0) as u32);
            let mut sum = 0.0_f32;
            let mut count = 0.0_f32;
            for y in cy.saturating_sub(10)..cy.saturating_add(10) {
                for x in cx.saturating_sub(10)..cx.saturating_add(10) {
                    if let Some(pixel) = frame.pixel(x, y) {
                        let encoded = pixel.x.max(pixel.y).max(pixel.z);
                        sum += Color::srgb(encoded, encoded, encoded).to_linear().red;
                        count += 1.0;
                    }
                }
            }
            (count > 0.0).then_some(sum / count)
        };
        let half = patch_linear(half_at).ok_or("the half-transparent particle is off the frame")?;
        let opaque = patch_linear(opaque_at).ok_or("the opaque particle is off the frame")?;
        assert!(
            opaque > 0.9,
            "the opaque additive particle came out at {opaque}, so the billboards did not \
             draw and the blend check proves nothing"
        );
        let expected = f32::from(PARTICLE_BLEND_HALF_ALPHA) / 255.0;
        let ratio = half / opaque;
        assert!(
            (ratio - expected).abs() < 0.1,
            "the half-transparent additive particle added {half} against the opaque one's \
             {opaque} (a ratio of {ratio}, want {expected}): the blend is not weighting the \
             colour by the source alpha"
        );
        Ok(())
    }

    /// One cloud of a two-cloud particle stage: its texel's alpha byte, its blend
    /// function and its particle's glow.
    type StageCloud = (u8, crate::particle_render::ParticleBlend, f32);

    /// The usual additive blend, `(SOURCE_ALPHA, ONE)`.
    const ADDITIVE: crate::particle_render::ParticleBlend = crate::particle_render::ParticleBlend {
        source: crate::particle_render::ParticleBlendFactor::SourceAlpha,
        destination: crate::particle_render::ParticleBlendFactor::One,
    };

    /// Spawn the [`PARTICLE_BLEND_STAGE`]'s two clouds, each one unlit white
    /// billboard drawn `(SOURCE_ALPHA, ONE)` through the viewer's own instanced
    /// particle renderer: the left with a half-transparent texel, the right with an
    /// opaque one.
    fn spawn_additive_particles(
        commands: Commands,
        quad: Res<crate::particle_render::ParticleQuad>,
        images: ResMut<Assets<Image>>,
    ) {
        spawn_particle_pair(
            commands,
            &quad,
            images,
            [
                (PARTICLE_BLEND_HALF_ALPHA, ADDITIVE, 0.0),
                (255, ADDITIVE, 0.0),
            ],
        );
    }

    /// Spawn the [`PARTICLE_BLEND_STAGE`] clouds of
    /// [`a_particle_glows_by_its_texel_alpha_whatever_its_blend`]: on the left an
    /// opaque source-over billboard at half glow, on the right a half-transparent
    /// additive one at full glow.
    fn spawn_glowing_particles(
        commands: Commands,
        quad: Res<crate::particle_render::ParticleQuad>,
        images: ResMut<Assets<Image>>,
    ) {
        spawn_particle_pair(
            commands,
            &quad,
            images,
            [
                (255, crate::particle_render::ParticleBlend::ALPHA, 0.5),
                (PARTICLE_BLEND_HALF_ALPHA, ADDITIVE, 1.0),
            ],
        );
    }

    /// Spawn one cloud per entry of `clouds` at the matching
    /// [`PARTICLE_BLEND_POINTS`], each one unlit white billboard.
    fn spawn_particle_pair(
        mut commands: Commands,
        quad: &crate::particle_render::ParticleQuad,
        mut images: ResMut<Assets<Image>>,
        clouds: [StageCloud; 2],
    ) {
        use crate::particle_render::{ParticleDrawParams, ParticleInstance, ParticleInstances};
        use bevy::camera::visibility::NoFrustumCulling;
        use bevy::render::batching::NoAutomaticBatching;

        let basis = crate::render_scene::scene_root_transform().rotation;
        for (point, (alpha, blend, glow)) in PARTICLE_BLEND_POINTS.iter().zip(clouds) {
            let position = basis.mul_vec3(*point);
            commands.spawn((
                Mesh3d(quad.mesh.clone()),
                Transform::IDENTITY,
                NoFrustumCulling,
                NoAutomaticBatching,
                ParticleInstances {
                    instances: vec![ParticleInstance {
                        position: position.to_array(),
                        scale: [PARTICLE_BLEND_SIDE, PARTICLE_BLEND_SIDE],
                        color: [1.0; 4],
                        velocity: [0.0; 3],
                        flags: 0,
                        glow,
                    }],
                },
                ParticleDrawParams {
                    texture: images.add(one_texel([255, 255, 255, alpha])),
                    blend,
                    unlit: true,
                    sort_center: position,
                },
                Name::new("particle-blend-stage/cloud"),
            ));
        }
    }

    /// **A particle's glow reaches the glow mask weighted by its texel's alpha,
    /// whatever its blend function** (`viewer-particle-additive-ignores-source-factor`).
    ///
    /// The reference draws a glowing particle a second time, adding the texel's
    /// alpha times the glow to the frame's alpha (`emissiveF.glsl`), for every blend
    /// function. The frame is cleared to transparent black, so its alpha over each
    /// billboard is exactly the glow it took. On the left an opaque source-over
    /// billboard at half glow must leave half; it used to leave none, since only an
    /// additive cloud wrote glow. On the right a half-transparent additive billboard
    /// at full glow must also leave half; it used to leave all of it, its glow
    /// written whatever the texel's alpha.
    #[test]
    fn a_particle_glows_by_its_texel_alpha_whatever_its_blend() -> Result<(), TestError> {
        let basis = crate::render_scene::scene_root_transform().rotation;
        let points = PARTICLE_BLEND_POINTS.map(|point| basis.mul_vec3(point));
        let Some((frame, projected)) =
            capture_with(&PARTICLE_BLEND_STAGE, SceneCx::new(), &points, |app| {
                app.add_plugins(crate::particle_render::ParticleRenderPlugin)
                    .add_systems(
                        Startup,
                        (
                            crate::particle_render::setup_particle_quad,
                            spawn_glowing_particles,
                        )
                            .chain(),
                    )
                    .add_systems(PreUpdate, (linear_output, transparent_background));
            })
        else {
            warn!("skipping: no frame came back, so this machine has no usable GPU adapter");
            return Ok(());
        };
        let (alpha_at, additive_at) = projected
            .get(0)
            .zip(projected.get(1))
            .ok_or("a particle did not project onto the frame")?;
        // The frame's alpha, averaged over a box well inside each billboard.
        let patch_alpha = |at: Vec2| -> Option<f32> {
            #[expect(
                clippy::as_conversions,
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a projected point inside the 256-pixel frame, rounded to its pixel"
            )]
            let (cx, cy) = (at.x.round().max(0.0) as u32, at.y.round().max(0.0) as u32);
            let mut sum = 0.0_f32;
            let mut count = 0.0_f32;
            for y in cy.saturating_sub(10)..cy.saturating_add(10) {
                for x in cx.saturating_sub(10)..cx.saturating_add(10) {
                    if let Some(pixel) = frame.pixel(x, y) {
                        sum += pixel.w;
                        count += 1.0;
                    }
                }
            }
            (count > 0.0).then_some(sum / count)
        };
        let source_over =
            patch_alpha(alpha_at).ok_or("the source-over particle is off the frame")?;
        let additive = patch_alpha(additive_at).ok_or("the additive particle is off the frame")?;
        assert!(
            (source_over - 0.5).abs() < 0.08,
            "the opaque source-over particle at half glow left {source_over} in the glow \
             mask, want 0.5: its glow draw did not run"
        );
        let expected = f32::from(PARTICLE_BLEND_HALF_ALPHA) / 255.0;
        assert!(
            (additive - expected).abs() < 0.08,
            "the half-transparent additive particle at full glow left {additive} in the \
             glow mask, want {expected}: its glow is not weighted by the texel's alpha"
        );
        Ok(())
    }

    /// Clear the readback camera to transparent black, so the frame's alpha (the
    /// glow mask) over a billboard is the glow it drew and nothing else.
    fn transparent_background(mut cameras: Query<&mut Camera, With<ViewerCamera>>) {
        for mut camera in &mut cameras {
            let already = matches!(
                camera.clear_color,
                ClearColorConfig::Custom(colour) if colour == Color::NONE
            );
            if !already {
                camera.clear_color = ClearColorConfig::Custom(Color::NONE);
            }
        }
    }

    /// Clear the readback camera to black, so an additive draw's contribution is
    /// the whole of what the frame holds there.
    fn black_background(mut cameras: Query<&mut Camera, With<ViewerCamera>>) {
        for mut camera in &mut cameras {
            let already = matches!(
                camera.clear_color,
                ClearColorConfig::Custom(colour) if colour == Color::BLACK
            );
            if !already {
                camera.clear_color = ClearColorConfig::Custom(Color::BLACK);
            }
        }
    }

    /// Clear the readback camera to [`STAR_BACKGROUND`] rather than to black, so a
    /// star that darkens what is behind it has something to darken.
    fn star_background(mut cameras: Query<&mut Camera, With<ViewerCamera>>) {
        for mut camera in &mut cameras {
            let already = matches!(
                camera.clear_color,
                ClearColorConfig::Custom(colour) if colour == STAR_BACKGROUND
            );
            if !already {
                camera.clear_color = ClearColorConfig::Custom(STAR_BACKGROUND);
            }
        }
    }

    /// Spawn the [`STAR_BLEND_STAGE`]'s two star quads, drawn by the viewer's own
    /// [`sl_client_bevy::StarMaterial`] at full star brightness: one textured
    /// with a black bloom texel, one with a white one.
    fn spawn_star_quads(
        mut commands: Commands,
        mut meshes: ResMut<Assets<Mesh>>,
        mut images: ResMut<Assets<Image>>,
        mut materials: ResMut<Assets<sl_client_bevy::StarMaterial>>,
    ) {
        let basis = crate::render_scene::scene_root_transform().rotation;
        // A quad in Bevy's XY plane faces +Z; a quarter turn about X turns it to
        // face -Y, the camera, in the Second Life frame the basis maps from.
        let facing_camera = Quat::from_rotation_x(core::f32::consts::FRAC_PI_2);
        let quad = Mesh::from(Rectangle::new(STAR_QUAD_SIDE, STAR_QUAD_SIDE));
        let vertices = quad.count_vertices();
        let quad = meshes
            .add(quad.with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0_f32; 4]; vertices]));
        for (x, texel) in STAR_QUAD_X.into_iter().zip([[0, 0, 0, 255], [255; 4]]) {
            let bloom = images.add(one_texel(texel));
            let material = materials.add(full_brightness_star(bloom, &mut images));
            commands.spawn((
                Mesh3d(quad.clone()),
                MeshMaterial3d(material),
                Transform::from_translation(basis.mul_vec3(Vec3::new(x, 0.0, 0.0)))
                    .with_rotation(basis.mul_quat(facing_camera)),
                Name::new("star-blend/quad"),
            ));
        }
    }

    /// A [`sl_client_bevy::StarMaterial`] at full star brightness with the bloom
    /// texture `bloom`, over the viewer's legacy default sky (the inputs
    /// [`spawn_star_over_sky`] draws its dome with).
    fn full_brightness_star(
        bloom: Handle<Image>,
        images: &mut Assets<Image>,
    ) -> sl_client_bevy::StarMaterial {
        let placeholder = images.add(sl_viewer_world_scene::sky::placeholder_image());
        sl_client_bevy::StarMaterial {
            params: sl_client_bevy::StarParams {
                custom_alpha: 1.0,
                reserved: Vec3::ZERO,
            },
            diffuse: bloom,
            sky: star_test_sky(),
            rainbow: placeholder.clone(),
            halo: placeholder,
        }
    }

    /// The sky the star stages assume behind their stars: the viewer's built-in
    /// legacy default, resolved as `drive_sky` resolves it.
    fn star_test_sky() -> sl_client_bevy::SkyParams {
        let sky = sl_client_bevy::SkySettings::legacy_windlight_default("Default");
        sl_viewer_world_scene::sky::resolve_sky(&sky).params
    }

    /// A 1×1 world colour texture holding `texel`, uploaded as the viewer uploads
    /// a fetched one.
    fn one_texel(texel: [u8; 4]) -> Image {
        use bevy::asset::RenderAssetUsages;
        use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

        Image::new_fill(
            Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            &texel,
            TextureFormat::Rgba8Unorm,
            RenderAssetUsages::default(),
        )
    }

    /// The grey of the [`STAR_OVER_SKY_STAGE`] star's bloom texel. A quarter of
    /// full scale: enough to tell the two ways of adding it apart by a factor of
    /// several, small enough that the encoded sum stays below white.
    const STAR_OVER_SKY_TEXEL: u8 = 64;

    /// Where the [`STAR_OVER_SKY_STAGE`] camera stands: below and in front of the
    /// star quad, so it looks up at it about 45 degrees into the sky rather than at
    /// the bright horizon haze.
    const STAR_OVER_SKY_CAMERA: Vec3 = Vec3::new(0.0, -10.0, -10.0);

    /// An empty stage looking up at the one star quad [`spawn_star_over_sky`] adds
    /// in front of a sky dome.
    const STAR_OVER_SKY_STAGE: RenderScene = RenderScene {
        id: "test-star-over-sky",
        what: "one grey star-field quad over the viewer's default daytime sky",
        timeline: Timeline { samples: &[0.0] },
        lighting: SceneLighting::Own,
        camera: SceneCamera {
            position: STAR_OVER_SKY_CAMERA,
            look_at: Vec3::ZERO,
        },
        spawn: |_cx, _root, _commands, _assets| {},
        subject: None,
        applies: &[],
    };

    /// **A star is added to the encoded sky, as the reference adds it**
    /// (`viewer-stars-add-in-encoded-space`).
    ///
    /// The reference writes the WindLight sky into an 8-bit G-buffer encoded, adds
    /// each star's raw texel to it, and decodes the sum. With the frame read back
    /// encoded and nothing between the sky and the frame (unit exposure, no tone
    /// mapper), a star pixel therefore reads as the sky beside it plus the star's
    /// texel, channel by channel. Adding the decoded texel to the decoded sky in
    /// linear light, as the star pass did, lifts a mid-blue sky by a fraction of
    /// that, which is why daytime stars were far fainter than Firestorm's.
    #[test]
    fn a_star_is_added_to_the_encoded_sky() -> Result<(), TestError> {
        let Some((frame, projected)) =
            capture_with(&STAR_OVER_SKY_STAGE, SceneCx::new(), &[Vec3::ZERO], |app| {
                app.add_systems(Startup, spawn_star_over_sky)
                    .add_systems(PreUpdate, (linear_output, unit_exposure));
            })
        else {
            warn!("skipping: no frame came back, so this machine has no usable GPU adapter");
            return Ok(());
        };
        let centre = projected
            .get(0)
            .ok_or("the star quad did not project onto the frame")?;
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a projected point inside the 256-pixel frame, rounded to its pixel"
        )]
        let (cx, cy) = (
            centre.x.round().max(0.0) as u32,
            centre.y.round().max(0.0) as u32,
        );
        let texel = f32::from(STAR_OVER_SKY_TEXEL) / 255.0;
        // Per row of a box inside the quad, the sky is read beside the quad on
        // both sides of it, at the same height, so the sky's vertical gradient
        // cancels; per channel, the lift is the star pixel less that sky.
        let mut lifts = Vec::new();
        let mut skies = Vec::new();
        for y in cy.saturating_sub(15)..cy.saturating_add(15) {
            let (Some(left), Some(right)) = (
                frame.pixel(cx.saturating_sub(80), y),
                frame.pixel(cx.saturating_add(80), y),
            ) else {
                continue;
            };
            let sky = left.lerp(right, 0.5);
            for x in cx.saturating_sub(15)..cx.saturating_add(15) {
                let Some(star) = frame.pixel(x, y) else {
                    continue;
                };
                for (star, sky) in star
                    .truncate()
                    .to_array()
                    .into_iter()
                    .zip(sky.truncate().to_array())
                {
                    // Only a channel whose sky is mid-range, so neither the clamp
                    // at white nor the linear toe hides the difference.
                    if sky > 0.15 && sky + texel < 0.95 {
                        lifts.push(star - sky);
                        skies.push(sky);
                    }
                }
            }
        }
        assert!(
            lifts.len() > 100,
            "only {} channel samples had a mid-range sky behind them (skies seen: {:?}), so the \
             stage is not showing a daytime sky behind its star and the check below proves \
             nothing",
            lifts.len(),
            skies.iter().take(6).collect::<Vec<_>>()
        );
        // The twinkle leaves a few per cent of the quad's fragments below full
        // coverage, so judge the median.
        lifts.sort_by(f32::total_cmp);
        let median = lifts.get(lifts.len() / 2).copied().unwrap_or_default();
        assert!(
            (median - texel).abs() < 0.04,
            "a star whose bloom texel is {texel:.3} lifted the encoded sky behind it by {median:.3} \
             (median over {} samples): the reference adds the texel to the encoded sky, so the \
             lift should be the texel itself; a lift far below it is the star added in linear \
             light",
            lifts.len()
        );
        Ok(())
    }

    /// Spawn the [`STAR_OVER_SKY_STAGE`]'s sky dome, centred on the camera as the
    /// viewer centres it, and one star quad textured with a grey bloom texel.
    fn spawn_star_over_sky(
        mut commands: Commands,
        mut meshes: ResMut<Assets<Mesh>>,
        mut images: ResMut<Assets<Image>>,
        mut stars: ResMut<Assets<sl_client_bevy::StarMaterial>>,
        mut skies: ResMut<Assets<sl_client_bevy::SkyMaterial>>,
    ) {
        let basis = crate::render_scene::scene_root_transform().rotation;
        let placeholder = images.add(sl_viewer_world_scene::sky::placeholder_image());
        let dome = skies.add(sl_client_bevy::SkyMaterial {
            params: star_test_sky(),
            rainbow: placeholder.clone(),
            halo: placeholder,
        });
        commands.spawn((
            Mesh3d(meshes.add(Sphere::new(sl_viewer_world_scene::sky::SKY_DOME_RADIUS))),
            MeshMaterial3d(dome),
            Transform::from_translation(basis.mul_vec3(STAR_OVER_SKY_CAMERA)),
            bevy::light::NotShadowCaster,
            Name::new("star-over-sky/dome"),
        ));

        // A quad in Bevy's XY plane faces +Z; a quarter turn about X turns it to
        // face -Y, toward the camera, in the Second Life frame the basis maps from.
        let facing_camera = Quat::from_rotation_x(core::f32::consts::FRAC_PI_2);
        let quad = Mesh::from(Rectangle::new(STAR_QUAD_SIDE, STAR_QUAD_SIDE));
        let vertices = quad.count_vertices();
        let quad = meshes
            .add(quad.with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0_f32; 4]; vertices]));
        let grey = STAR_OVER_SKY_TEXEL;
        let bloom = images.add(one_texel([grey, grey, grey, 255]));
        let material = stars.add(full_brightness_star(bloom, &mut images));
        commands.spawn((
            Mesh3d(quad),
            MeshMaterial3d(material),
            Transform::from_rotation(basis.mul_quat(facing_camera)),
            Name::new("star-over-sky/quad"),
        ));
    }

    /// Pin the readback camera's exposure to a gain of exactly 1, so the frame
    /// holds the colour the sky and star passes wrote.
    fn unit_exposure(mut cameras: Query<&mut bevy::camera::Exposure, With<ViewerCamera>>) {
        // `Exposure::exposure` is `1 / (1.2 * 2^ev100)`.
        let ev100 = -(1.2_f32.log2());
        for mut exposure in &mut cameras {
            if exposure.ev100.to_bits() != ev100.to_bits() {
                exposure.ev100 = ev100;
            }
        }
    }

    /// Take the readback camera's untonemapped output, so a byte the stage drew is
    /// as close to the byte the frame holds as the pipeline allows.
    fn linear_output(mut cameras: Query<&mut Tonemapping, With<ViewerCamera>>) {
        for mut tonemapping in &mut cameras {
            if *tonemapping != Tonemapping::None {
                *tonemapping = Tonemapping::None;
            }
        }
    }

    /// The colour the placed probe of [`capture_box_in_sky_ambient`] captured:
    /// pure red, which nothing else in that frame is.
    const PLACED_PROBE_COLOUR: Color = Color::srgb(1.0, 0.0, 0.0);

    /// Light the readback with an EEP sky whose whole ambient comes from the
    /// reflection probes (`probe_ambiance` 1) and which has no sun and no `amblit`,
    /// so a face's colour is its albedo times the probe irradiance and nothing else.
    /// The directional light is only there because a face takes the sky's lighting
    /// path only when the view has one; the sky's `sunlit` of zero is what lights.
    fn light_with_probe_ambient_only(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
        sl_client_bevy::write_sky_lighting(
            &mut images,
            &sl_client_bevy::SkyLighting {
                sunlit: Vec3::ZERO,
                amblit: Vec3::ZERO,
                probe_ambiance: 1.0,
                mode: sl_client_bevy::SkyLightingMode::Eep,
            },
        );
        commands.spawn((
            DirectionalLight {
                illuminance: 0.0,
                shadow_maps_enabled: false,
                ..default()
            },
            Transform::default().looking_to(Vec3::NEG_Y, Vec3::Z),
            Name::new("test-probe-ambient/sun"),
        ));
    }

    /// A placed reflection probe of [`PLACED_PROBE_COLOUR`] whose volume — a 4 m
    /// cube about the origin — holds the whole of the `prim-box` scene's unit box.
    fn spawn_placed_red_probe(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
        commands.spawn((
            bevy::light::LightProbe::default(),
            bevy::light::EnvironmentMapLight::solid_color(&mut images, PLACED_PROBE_COLOUR),
            Transform::from_scale(Vec3::splat(4.0)),
            Name::new("test-probe-ambient/placed-probe"),
        ));
    }

    /// Give the placed probe the gain of 1 the viewer calibrates its own probes to
    /// (`intensity * exposure == gain`), so it lights at the colour it holds.
    fn calibrate_placed_probe(
        cameras: Query<&bevy::camera::Exposure, With<ViewerCamera>>,
        mut probes: Query<&mut bevy::light::EnvironmentMapLight, With<bevy::light::LightProbe>>,
    ) {
        let Ok(exposure) = cameras.single() else {
            return;
        };
        let intensity = 1.0 / exposure.exposure();
        for mut probe in &mut probes {
            if (probe.intensity - intensity).abs() > f32::EPSILON {
                probe.intensity = intensity;
            }
        }
    }

    /// Render the `prim-box` scene lit only by the reflection probes' ambient
    /// ([`light_with_probe_ambient_only`]), with or without the placed red probe
    /// about it, and return the mean colour of a patch at the box's centre — on
    /// the face toward the camera. `None` when no frame came back.
    fn capture_box_in_sky_ambient(placed_probe: bool) -> Result<Option<Vec4>, TestError> {
        let scene = SCENES
            .iter()
            .find(|scene| scene.id == "prim-box")
            .ok_or("the `prim-box` scene is not registered")?;
        let Some((frame, projected)) = capture_with(scene, SceneCx::new(), &[Vec3::ZERO], |app| {
            app.add_systems(Startup, light_with_probe_ambient_only);
            if placed_probe {
                app.add_systems(Startup, spawn_placed_red_probe)
                    .add_systems(Update, calibrate_placed_probe);
            }
        }) else {
            return Ok(None);
        };
        let centre = projected
            .get(0)
            .ok_or("the box did not project onto the frame — the camera is not looking at it")?;
        // The same patch the cell reads use, so no single pixel decides.
        let mean = Patch { at: centre }
            .mean(&frame)
            .ok_or("the patch at the box's centre lies outside the frame")?;
        Ok(Some(mean))
    }

    /// **A face inside a placed reflection probe takes its ambient from that
    /// probe** (`viewer-sky-irradiance-ignores-local-probes`).
    ///
    /// The sky-lit faces' diffuse ambient — the reference's `ambenv`, which its
    /// `sampleReflectionProbes` takes from the probes holding the fragment — used
    /// to sample only the view's own default probe, so a room inside its own probe
    /// stayed lit like the open sky. Here the ambient is the only light, so the box
    /// inside a pure red probe must come out red, and the same box with no placed
    /// probe (lit by the default probe's capture of an empty, uncoloured scene)
    /// must not.
    ///
    /// Skips when no frame came back (no GPU adapter).
    #[test]
    fn a_face_inside_a_placed_probe_takes_its_ambient_from_it() -> Result<(), TestError> {
        let (Some(inside), Some(outside)) = (
            capture_box_in_sky_ambient(true)?,
            capture_box_in_sky_ambient(false)?,
        ) else {
            warn!("skipping: no frame came back, so this machine has no usable GPU adapter");
            return Ok(());
        };
        assert!(
            inside.x > 0.2 && inside.x > inside.y * 3.0 && inside.x > inside.z * 3.0,
            "the box inside the red probe came out {inside:?}: it is not lit red by the probe \
             that holds it, so its ambient still comes from somewhere else (outside it the box \
             is {outside:?})"
        );
        assert!(
            inside.x > outside.x + 0.1,
            "the box is no redder inside the red probe ({inside:?}) than with no placed probe \
             ({outside:?}), so the placed probe is not what lights it"
        );
        assert!(
            outside.x < outside.y * 2.0 + 0.05,
            "with no placed probe the box still came out red ({outside:?}) — the comparison \
             is not isolating the placed probe"
        );
        Ok(())
    }

    /// The stage of [`a_hidden_object_leaves_the_default_probes_reflection`]:
    /// the eye 4 m in front of the origin, looking at it. The test spawns its
    /// content itself.
    const STALE_REFLECTION_STAGE: RenderScene = RenderScene {
        id: "test-stale-reflection-stage",
        what: "a metallic sphere before the eye and a red box behind it",
        timeline: Timeline { samples: &[0.0] },
        lighting: SceneLighting::Own,
        camera: SceneCamera {
            position: Vec3::new(0.0, -4.0, 0.0),
            look_at: Vec3::ZERO,
        },
        spawn: haze_stage_spawn,
        subject: None,
        applies: &[],
    };

    /// The red box behind the eye, which the test hides.
    #[derive(Component)]
    struct BoxBehindTheEye;

    /// Spawn the metallic sphere at the origin and the red box behind the eye,
    /// each under a scene root of its own so that the probes see both.
    fn spawn_stale_reflection_stage(
        mut commands: Commands,
        mut meshes: ResMut<Assets<Mesh>>,
        mut materials: ResMut<Assets<StandardMaterial>>,
    ) {
        let sphere = meshes.add(Sphere::new(1.0));
        let metal = materials.add(StandardMaterial {
            base_color: Color::WHITE,
            metallic: 1.0,
            perceptual_roughness: 0.0,
            ..default()
        });
        commands.spawn(scene_root()).with_children(|root| {
            root.spawn((Mesh3d(sphere), MeshMaterial3d(metal)));
        });
        let cube = meshes.add(Cuboid::from_length(4.0));
        let red = materials.add(StandardMaterial {
            base_color: Color::srgb(1.0, 0.0, 0.0),
            unlit: true,
            ..default()
        });
        commands
            .spawn((scene_root(), BoxBehindTheEye))
            .with_children(|root| {
                root.spawn((
                    Mesh3d(cube),
                    MeshMaterial3d(red),
                    Transform::from_xyz(0.0, -9.0, 0.0),
                ));
            });
    }

    /// **A frame read after something is hidden does not still reflect it.**
    ///
    /// The context matrix reads a subject by the difference between a frame with
    /// it and one without, from one app. The default probe is due only every two
    /// seconds of scene time and a settle holds the clock, so unless the settle
    /// asks for a new capture, the second frame is lit by the first one's world.
    ///
    /// The red box is behind the eye, so the only way for red to be at the middle
    /// of the sphere is its reflection.
    ///
    /// Skips when no frame came back (no GPU adapter).
    #[test]
    fn a_hidden_object_leaves_the_default_probes_reflection() -> Result<(), TestError> {
        let _gpu = gpu_lock();
        let (logs, _guard) = capture_logs();
        let (mut app, captured) = build_readback_app(&STALE_REFLECTION_STAGE, SceneCx::new());
        app.add_systems(Startup, spawn_stale_reflection_stage);
        app.finish();
        app.cleanup();
        match warm_up(&mut app, &captured) {
            Ok(()) => {}
            Err(SettleError::NoAdapter) => {
                warn!("skipping: no frame came back, so this machine has no usable GPU adapter");
                return Ok(());
            }
            Err(error) => return Err(format!("the stage never settled: {error}").into()),
        }
        let middle = Patch {
            at: Vec2::splat(row_to_f32(FRAME) / 2.0),
        };
        let read = |app: &mut App, seconds: f32| -> Result<Vec4, TestError> {
            let bytes = frame_at(app, &captured, seconds).ok_or("no frame came back")?;
            let frame = Frame::from_rgba8(bytes, FRAME, FRAME).ok_or("a frame of a wrong size")?;
            Ok(middle
                .mean(&frame)
                .ok_or("the middle of the frame lies outside it")?)
        };
        let with = read(&mut app, CAPTURE_AT_SECS)?;
        let mut boxes = app
            .world_mut()
            .query_filtered::<Entity, With<BoxBehindTheEye>>();
        let roots: Vec<Entity> = boxes.iter(app.world()).collect();
        for root in roots {
            app.world_mut().entity_mut(root).insert(Visibility::Hidden);
        }
        let without = read(&mut app, 0.0)?;
        check_logs(&logs, STALE_REFLECTION_STAGE.id);

        assert!(
            dominant(with) == Some(Marker::Red),
            "the sphere does not reflect the red box behind the eye ({with:?}), so the frame \
             without the box would prove nothing"
        );
        assert!(
            dominant(without) != Some(Marker::Red),
            "the sphere still reflects the red box after it was hidden ({without:?}, {with:?} \
             before): the frame was read before the default probe captured the scene again"
        );
        Ok(())
    }
}
