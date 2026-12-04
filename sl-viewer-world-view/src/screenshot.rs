//! A debug screenshot-capture harness (used to diagnose R11, the base-body skin
//! distortion under animation).
//!
//! When `SL_VIEWER_SCREENSHOT_DIR` is set, the viewer saves a numbered sequence
//! of PNG frames at a fixed interval — after a startup delay long enough for
//! login, asset decode, baking, and the debug animation to settle — then quits.
//! This lets an animated avatar be inspected offline, frame by frame, without an
//! operator sitting at the live window, and (since it leaves the cursor
//! un-grabbed) without hijacking the desktop it runs on. It is also one half of
//! the Firestorm cross-check, which is why the frame's size and content are
//! pinned rather than inherited from the window — see below.
//!
//! The per-frame PNG encode + disk write is done **off the main thread** on Bevy's
//! [`IoTaskPool`] (like the user-facing Snapshot floater), rather than with Bevy's
//! synchronous `save_to_disk` observer. A full-resolution PNG deflate on the frame
//! thread stalls the frame and spikes the next frame's `Time::delta`, which made
//! time-based animations (the water surface, driven by `time.elapsed_secs()`) jump
//! on the catch-up frame — the "water briefly accelerates then normal" artifact
//! seen during capture runs. Off-thread, the capture costs the frame nothing past
//! the (already off-thread) GPU read-back, so the harness better reflects live
//! behaviour.
//!
//! # The pinned capture size, and why it is not the window's
//!
//! A frame captured from the window is whatever size the window happened to be,
//! which is fine while the only consumer is this viewer's own eyes, and fatal the
//! moment a frame is put beside Firestorm's: two images of different dimensions
//! cannot be diffed, tiled into a contact sheet, or compared at a named pixel.
//!
//! So a run never captures the window. Every camera of the capture renders into
//! an off-screen image of exactly [`CaptureSize`] — 1080p unless
//! `--capture-size WxH` (env `SL_VIEWER_CAPTURE_SIZE`, the same variable the
//! Firestorm harness reads, so one env block sizes both viewers) says otherwise
//! — and the frame is read from that. Asking the *window* to be `WxH` would not
//! do: a window size is a *request*, and a tiling compositor answers it with its
//! own size, mid-run and more than once (Firestorm's harness watched a sequence
//! change resolution between `frame_000` and `frame_001` when the window lost
//! focus). A harness whose resolution is chosen by the window manager produces
//! frames that cannot be compared with the other viewer's, or even with each
//! other.
//!
//! # The layers in the frame
//!
//! The composited frame is four passes with four cameras — the world, the edit
//! gizmos, the HUD attachments, and the UI (which shares the HUD's camera, being
//! drawn by `bevy_ui` on the default UI camera). [`CaptureContent`] routes each
//! **independently**: `--capture-ui`, `--capture-hud` and `--capture-gizmos`
//! (envs `SL_VIEWER_CAPTURE_{UI,HUD,GIZMOS}`), each off by default, so the frame
//! holds the world alone unless asked — which is what a renderer comparison
//! wants, and what the Firestorm side captures by default too.
//!
//! They are separate switches, not one "chrome" switch, because the questions
//! are separate: *does the other viewer draw this HUD the same way* is asked
//! with the HUD in and the UI out, and neither answer should require the other
//! layer to be in the picture.
//!
//! The UI is more than its camera. Hover text, name tags, the tracking beacon's
//! beam, the debug beacons and the parcel borders are drawn by the *world*
//! camera, for their depth against the scene, but the reference draws them in
//! its UI pass (`LLHUDObject::renderAll`, `render_hud_elements`), so a frame
//! without the UI holds none of them. They sit on a layer of their own, and a
//! run without `--capture-ui` takes that layer off the world camera for the
//! whole run ([`WorldUiVisibility`]).
//!
//! A layer that is not in the frame keeps the window where it can be watched —
//! with one exception. The HUD layer and the UI are one camera, so a run that
//! asks for exactly one of them **hides** the other rather than leaving it
//! somewhere: `--capture-hud` alone means no UI anywhere for that run.
//!
//! # A headless run: the window *is* the capture
//!
//! All of the above is for a real window, whose size belongs to the
//! compositor. A `--headless` viewer's primary window is an off-screen one
//! (Bevy's `OffscreenWindow`) created at exactly the capture size, which
//! nothing ever resizes — so there the retargeting is unnecessary, and a frame
//! is a screenshot of that window ([`CaptureTarget::Window`]). Every camera
//! keeps drawing into it; a layer the run did not ask for is **hidden** instead
//! of routed elsewhere (the UI roots, the HUD screens, the gizmo camera), and
//! there is no preview, since there is no window to put one in (`--watch`
//! shows the window's own frames instead).
//!
//! # The window preview
//!
//! With every camera of the capture rendering off-screen, the window would show
//! nothing at all, so the harness puts the captured image on a quad in front of a
//! camera of its own: what is on screen is what lands in the frame. It is a
//! textured quad rather than a UI image node for two reasons, both learned the
//! hard way, and it matches the window's other cameras' sample count and
//! HDR-ness for a third — see `spawn_frame_preview`.

use core::str::FromStr;
use std::path::PathBuf;

use bevy::camera::visibility::RenderLayers;
use bevy::camera::{Hdr, RenderTarget, ScalingMode};
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::prelude::*;
use bevy::render::render_resource::TextureFormat;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use bevy::tasks::{IoTaskPool, Task, block_on, poll_once};
use bevy::window::WindowRef;
use sl_client_bevy::SlCommand;

use crate::harness_status::{DayPositionStatus, HarnessStatus};
use crate::quiescence::SceneQuiescence;
use crate::session::{ViewerSession, request_logout};
use sl_viewer_world_api::{OverlayCamera, ViewerCamera, WorldUiHider, WorldUiVisibility};

/// The offline-inspection screenshot harness (R11): capture a numbered PNG
/// sequence into `dir` after a startup delay, then quit.
///
/// Added only in screenshot mode, which is why the schedule resource is carried
/// on the plugin rather than initialised from the world.
#[derive(Debug)]
pub struct ScreenshotPlugin {
    /// Directory the PNG sequence is written to.
    pub dir: PathBuf,
    /// The pixel grid the frames are rendered at, and which layers of the
    /// composited frame they hold. See [the module docs](self).
    pub content: CaptureContent,
    /// Whether this run logs into a grid, and so whether "the region never came
    /// up" means the run failed.
    ///
    /// False in `--replay`, which rebuilds an avatar from a captured bundle with
    /// no grid at all: there, waiting for a region would be waiting for
    /// something that is never coming, and the frames of the replayed avatar are
    /// exactly what the run is for.
    pub grid_expected: bool,
    /// Where the frames are read from. See [the module docs](self).
    pub target: CaptureTarget,
}

/// Where a capture run's frames come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CaptureTarget {
    /// An off-screen image of the pinned size that the capture's cameras are
    /// retargeted into, previewed on the (real) window — for a windowed
    /// viewer, whose window size the compositor decides.
    #[default]
    PinnedImage,
    /// The primary window itself: an off-screen window already created at the
    /// capture size (`--headless`), captured with a window screenshot.
    Window,
}

impl Plugin for ScreenshotPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(ScreenshotSchedule::new(
            self.dir.clone(),
            self.grid_expected,
        ))
        .insert_resource(self.content)
        .insert_resource(CaptureTargetMode(self.target))
        .init_resource::<WorldUiVisibility>();
        if !self.content.ui {
            // Hover text and name tags are part of the UI, not the world: the
            // world camera draws them, so leaving the UI's cameras out of the
            // frame is not enough.
            app.world_mut()
                .resource_mut::<WorldUiVisibility>()
                .hide(WorldUiHider::Capture);
        }
        match self.target {
            CaptureTarget::PinnedImage => {
                app
                    // After `Startup`, which is where the viewer spawns its one
                    // camera.
                    .add_systems(PostStartup, pin_capture_target)
                    .add_systems(
                        Update,
                        (
                            route_overlay_cameras,
                            capture_screenshots,
                            poll_screenshot_saves,
                        )
                            .chain(),
                    );
            }
            CaptureTarget::Window => {
                app.add_systems(PostStartup, announce_window_capture)
                    .add_systems(
                        Update,
                        (
                            hide_uncaptured_layers,
                            capture_screenshots,
                            poll_screenshot_saves,
                        )
                            .chain(),
                    );
            }
        }
    }
}

/// What a captured frame holds: the pixel grid it is rendered at, and which of
/// the composited frame's layers are in it.
///
/// Each layer is an independent choice, and independent of the size, so a run
/// can ask for exactly one comparison — the HUD without the UI over it, the UI
/// without the HUD, the world alone. The world is always in the frame; there
/// would be nothing to compare without it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Resource)]
pub struct CaptureContent {
    /// The pixel grid every frame is rendered at.
    pub size: CaptureSize,
    /// Whether the viewer's `bevy_ui` interface is in the frame.
    pub ui: bool,
    /// Whether the HUD-attachment layer is in the frame.
    pub hud: bool,
    /// Whether the edit-tool gizmo overlay is in the frame.
    pub gizmos: bool,
}

impl CaptureContent {
    /// The world alone at [`CaptureSize::DEFAULT`] — what a cross-viewer render
    /// comparison wants, and what the Firestorm side captures by default.
    pub const WORLD_ONLY: Self = Self {
        size: CaptureSize::DEFAULT,
        ui: false,
        hud: false,
        gizmos: false,
    };

    /// Whether an overlay camera draws anything this capture asked for — and so
    /// whether it is routed into the captured frame or left on the window.
    ///
    /// The HUD camera answers for two layers, being `bevy_ui`'s default camera
    /// as well as the HUD's: it is routed when *either* was asked for, and
    /// [`route_overlay_cameras`] then hides whichever was not.
    #[must_use]
    const fn draws_wanted_layer(self, camera: OverlayCamera) -> bool {
        match camera {
            OverlayCamera::Gizmos => self.gizmos,
            OverlayCamera::HudAndUi => self.ui || self.hud,
        }
    }

    /// Whether one of the two layers sharing the HUD camera was asked for and the
    /// other was not — the only case in which the harness hides content, since
    /// the two cannot be routed apart.
    #[must_use]
    const fn splits_hud_camera(self) -> bool {
        self.ui != self.hud
    }

    /// The layers in the frame, for the run's opening log line: a run that
    /// captured the wrong thing should say so in its first line rather than in
    /// its frames.
    #[must_use]
    fn describe(self) -> String {
        let mut layers = vec!["world"];
        if self.gizmos {
            layers.push("gizmos");
        }
        if self.hud {
            layers.push("HUD");
        }
        if self.ui {
            layers.push("UI");
        }
        layers.join(" + ")
    }
}

/// The pixel grid a harness run's frames are rendered at (`--capture-size`, env
/// `SL_VIEWER_CAPTURE_SIZE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaptureSize {
    /// Frame width, in pixels.
    pub width: u32,
    /// Frame height, in pixels.
    pub height: u32,
}

/// The largest capture dimension accepted. `wgpu`'s downlevel-guaranteed maximum
/// 2D texture size, so a pinned target is one every adapter can allocate — a
/// typo that asks for a 100000-pixel frame is refused at the command line rather
/// than at the first capture, half an hour into a run.
const MAX_CAPTURE_DIMENSION: u32 = 8192;

impl CaptureSize {
    /// 1080p: the grid both viewers capture at unless told otherwise.
    ///
    /// A real default rather than "whatever the window is", for the reason in
    /// [the module docs](self) — and 1080p rather than something smaller because
    /// the fine detail a comparison is looking for (texture banding, a mesh LOD
    /// swap, an alpha-sorting seam) has to survive into the frame.
    pub const DEFAULT: Self = Self {
        width: 1920,
        height: 1080,
    };

    /// The frame's aspect ratio, for the window preview's letterbox.
    ///
    /// Converted through `u16` rather than an `as` cast (the workspace bans
    /// those); every accepted dimension is well inside `u16` by
    /// [`MAX_CAPTURE_DIMENSION`].
    #[must_use]
    fn aspect(self) -> f32 {
        let width = f32::from(u16::try_from(self.width).unwrap_or(u16::MAX));
        let height = f32::from(u16::try_from(self.height).unwrap_or(u16::MAX));
        width / height
    }
}

impl core::fmt::Display for CaptureSize {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}x{}", self.width, self.height)
    }
}

impl FromStr for CaptureSize {
    type Err = String;

    /// Parse `WIDTHxHEIGHT`.
    ///
    /// Every malformed value is an error rather than a fallback to some default:
    /// a silent fallback produces a whole run of unusable frames whose only
    /// symptom is that the diff step later refuses them.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let trimmed = text.trim();
        let (width, height) = trimmed.split_once(['x', 'X']).ok_or_else(|| {
            format!("expected a capture size as `WIDTHxHEIGHT` (e.g. `1920x1080`), got `{text}`")
        })?;
        Ok(Self {
            width: parse_dimension("width", width)?,
            height: parse_dimension("height", height)?,
        })
    }
}

/// One side of a [`CaptureSize`]: a positive pixel count no larger than
/// [`MAX_CAPTURE_DIMENSION`].
fn parse_dimension(field: &str, text: &str) -> Result<u32, String> {
    let value: u32 = text
        .trim()
        .parse()
        .map_err(|error| format!("capture {field} `{text}` is not a pixel count: {error}"))?;
    if value == 0 {
        return Err(format!("capture {field} must not be zero"));
    }
    if value > MAX_CAPTURE_DIMENSION {
        return Err(format!(
            "capture {field} {value} is larger than the {MAX_CAPTURE_DIMENSION} pixels every \
             adapter can allocate"
        ));
    }
    Ok(value)
}

/// The `--capture-size` command-line value parser, so a malformed value is
/// refused by `clap` before the viewer starts rather than a run in.
///
/// # Errors
///
/// Returns the parse failure's message when `text` is not `WIDTHxHEIGHT` with two
/// positive dimensions no larger than the 8192 pixels every adapter can
/// allocate.
pub fn parse_capture_size(text: &str) -> Result<CaptureSize, String> {
    CaptureSize::from_str(text)
}

/// Where this run's frames come from, as a resource for [`capture_screenshots`].
#[derive(Debug, Clone, Copy, Resource)]
pub(crate) struct CaptureTargetMode(CaptureTarget);

/// The screenshot capture schedule, inserted only in screenshot mode.
#[derive(Debug, Resource)]
pub(crate) struct ScreenshotSchedule {
    /// Directory the PNG sequence is written to.
    dir: PathBuf,
    /// The first capture's **timeout**, in seconds from startup: the capture
    /// itself fires when the scene goes quiet (see [`SceneQuiescence`]), and
    /// this is how long a permanently-busy scene is given before a frame is
    /// taken anyway — captured either way, so a run always produces something.
    start_delay: f32,
    /// Seconds between successive captures.
    interval: f32,
    /// How many frames to capture before quitting.
    max_frames: usize,
    /// The next capture time (elapsed seconds); `None` until the scene has
    /// settled (or the timeout fired) and the first capture is armed.
    next_at: Option<f32>,
    /// The index of the next frame to write.
    index: usize,
    /// How many frames actually reached the disk, which is what the status file
    /// reports: a frame captured is not a frame written, and the difference is
    /// the whole reason a harness reads the counts rather than the run's word.
    written: usize,
    /// How many captured frames failed on their way to the disk (an undecodable
    /// readback or a failed write), so that `index - written - failed` is the
    /// number of captures whose outcome is still unknown.
    failed: usize,
    /// When the run stopped capturing and started waiting for its frames'
    /// outcomes (elapsed seconds), once it has — the start of
    /// [`DRAIN_TIMEOUT_SECS`].
    drain_started_at: Option<f32>,
    /// When the region came up (elapsed seconds), once it has.
    region_seen_at: Option<f32>,
    /// Consecutive frames the scene has been quiet.
    quiet_frames: u32,
    /// How long the run waits to get in world before giving up, in seconds from
    /// startup (`SL_VIEWER_LOGIN_TIMEOUT`, default 180) — the same variable and
    /// default the Firestorm harness uses.
    login_timeout: f32,
    /// Set when the run has gone wrong in a way it cannot capture through: no
    /// camera to capture, a frame that failed to reach the disk, a login that
    /// never landed. Carries the `reason` the status file reports.
    failure: Option<String>,
    /// Whether the first capture fired on a settled scene or on the timeout,
    /// which the status file's `reason` distinguishes: a frame taken mid-load is
    /// worth having as long as nobody reads it as a settled one.
    settled: bool,
    /// Whether [`HarnessStatus`] has already been written, so the "everything is
    /// written" branch — reached on every frame of the logout — writes it once.
    status_written: bool,
    /// Whether a region is expected at all — false for a grid-less `--replay`
    /// run, where nothing should wait for a login that was never attempted.
    grid_expected: bool,
    /// The worst thing the run's pinned sun selected while a frame was being
    /// taken, or `None` when it pinned none.
    ///
    /// Two rules, because the window matters. **Before the first frame** each
    /// reading simply replaces the last: a viewer starts on its built-in
    /// single-frame default and only asks the region for an environment once it
    /// is in world, so the first several seconds of every run report a
    /// substituted sky that nothing was photographed under. **From the first
    /// frame onward** an unhonoured reading sticks: a late environment can turn
    /// a substituted sky into the region's own, but it cannot un-take the frames
    /// captured before it did.
    day_position: Option<DayPositionStatus>,
}

/// How many consecutive quiet frames the first capture waits for: long enough
/// that a lull between a decode finishing and the next fetch being issued does
/// not read as settled.
const QUIET_HOLD_FRAMES: u32 = 30;

/// The least seconds after the region comes up before the first capture, so
/// the burst of fetches a handshake sets off has begun (an instant of quiet
/// right after arrival is not a loaded scene).
const MIN_SETTLE_SECS: f32 = 5.0;

/// How long a run waits to reach the world before it gives up, unless
/// `SL_VIEWER_LOGIN_TIMEOUT` says otherwise. Firestorm's harness defaults to
/// the same 180 s.
const DEFAULT_LOGIN_TIMEOUT_SECS: f32 = 180.0;

/// How long a run that has stopped capturing waits for its captured frames to be
/// read back and written before it gives up on the rest and fails. A readback
/// takes a frame or two and a write well under a second, so this only ever runs
/// out on a capture that is never coming back.
const DRAIN_TIMEOUT_SECS: f32 = 30.0;

/// What [`ScreenshotSchedule::step`] reads of the scene each frame: whether the
/// region is up, whether nothing is loading, and how much still is (for the log
/// line of a capture the timeout forced).
#[derive(Clone, Copy, Debug, Default)]
struct SceneReading {
    /// The agent's region has come up.
    region_up: bool,
    /// No fetch or decode is outstanding.
    quiet: bool,
    /// How many fetches are outstanding.
    outstanding: usize,
}

/// What one frame of a screenshot run does, as [`ScreenshotSchedule::step`]
/// decides it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScheduleStep {
    /// Nothing yet: not settled, not past the timeout, or between captures.
    Wait,
    /// Capture the frame of this index.
    Capture(usize),
    /// Every frame is captured (or the run failed), but some are still being
    /// read back or written; keep the viewer up until they land.
    HoldForSaves,
    /// Every frame was captured and has an outcome: write the status and leave.
    Finish,
    /// The run failed (a refused configuration, a login that never landed, a
    /// frame that did not reach the disk) and nothing is outstanding: write the
    /// status and leave.
    Abort,
}

impl ScreenshotSchedule {
    /// A schedule writing `SL_VIEWER_SCREENSHOT_FRAMES` frames (default 30) at
    /// `SL_VIEWER_SCREENSHOT_INTERVAL` s (default 0.5), the first once the
    /// scene has gone **quiet** — with `SL_VIEWER_SCREENSHOT_DELAY` s (default
    /// 25) as the timeout after which a frame is captured anyway. Quiet makes
    /// two runs comparable by construction; the timeout keeps a
    /// permanently-busy scene from hanging the run.
    #[must_use]
    pub(crate) fn new(dir: PathBuf, grid_expected: bool) -> Self {
        Self::from_settings(dir, grid_expected, |key| std::env::var(key).ok())
    }

    /// [`Self::new`] over any source of settings: `lookup` answers a variable's
    /// value, or `None` when it is unset.
    ///
    /// An unset variable takes its default; one that is set but is not a usable
    /// value — not a number, negative or not finite, or a frame count that is not
    /// a whole number — is a refused configuration: the schedule keeps the
    /// default and carries the refusal as its failure, which ends the run before
    /// its first frame with the reason in the status file. Falling back quietly
    /// made a typo look like a run that ignored its settings.
    fn from_settings(
        dir: PathBuf,
        grid_expected: bool,
        lookup: impl Fn(&str) -> Option<String>,
    ) -> Self {
        let mut refusals: Vec<String> = Vec::new();
        let mut seconds = |key: &str, default: f32| match lookup(key) {
            None => default,
            Some(text) => match text.trim().parse::<f32>() {
                Ok(value) if value.is_finite() && value >= 0.0 => value,
                _unusable => {
                    refusals.push(format!("{key}={text:?} is not a number of seconds"));
                    default
                }
            },
        };
        let start_delay = seconds("SL_VIEWER_SCREENSHOT_DELAY", 25.0);
        let interval = seconds("SL_VIEWER_SCREENSHOT_INTERVAL", 0.5);
        let login_timeout = seconds("SL_VIEWER_LOGIN_TIMEOUT", DEFAULT_LOGIN_TIMEOUT_SECS);
        let max_frames = match lookup("SL_VIEWER_SCREENSHOT_FRAMES") {
            None => 30,
            Some(text) => text.trim().parse::<usize>().unwrap_or_else(|_error| {
                refusals.push(format!(
                    "SL_VIEWER_SCREENSHOT_FRAMES={text:?} is not a frame count"
                ));
                30
            }),
        };
        let failure = (!refusals.is_empty()).then(|| refusals.join("; "));
        if let Some(reason) = &failure {
            error!("screenshot: refused configuration: {reason}");
        }
        Self {
            dir,
            start_delay,
            interval,
            max_frames,
            next_at: None,
            index: 0,
            written: 0,
            failed: 0,
            drain_started_at: None,
            region_seen_at: None,
            quiet_frames: 0,
            login_timeout,
            failure,
            settled: false,
            status_written: false,
            grid_expected,
            day_position: None,
        }
    }

    /// Advance the schedule to `now`, given what the scene looks like this frame,
    /// and say what the frame should do. Captures nothing and writes nothing
    /// itself: a [`ScheduleStep::Capture`] is committed with
    /// [`Self::record_capture`] once the frame really has been asked for.
    ///
    /// The first capture waits for the scene to settle — region up at least
    /// [`MIN_SETTLE_SECS`], then [`QUIET_HOLD_FRAMES`] quiet frames in a row —
    /// or for the start delay, whichever comes first. After that one frame is due
    /// every interval until the count is reached, and the run then holds until
    /// every captured frame has an outcome before it finishes.
    fn step(&mut self, now: f32, scene: SceneReading) -> ScheduleStep {
        // A run that cannot capture is over, once its frames have outcomes.
        if self.failure.is_some() {
            return if self.drained(now) {
                ScheduleStep::Abort
            } else {
                ScheduleStep::HoldForSaves
            };
        }
        if self.next_at.is_none() {
            if scene.region_up && self.region_seen_at.is_none() {
                self.region_seen_at = Some(now);
            }
            // Nothing was ever in front of the camera, so there is nothing to
            // photograph: a run that captured here would write a full set of empty
            // frames and report them as a successful comparison. Only for a run
            // that logs in; a `--replay` run has no grid and never will.
            if self.grid_expected && self.region_seen_at.is_none() {
                if now < self.login_timeout {
                    return ScheduleStep::Wait;
                }
                let reason = format!(
                    "login not completed within {:.0} s; nothing was captured",
                    self.login_timeout
                );
                error!("screenshot: {reason}");
                self.failure = Some(reason);
                return ScheduleStep::Abort;
            }
            self.quiet_frames = if scene.quiet {
                self.quiet_frames.saturating_add(1)
            } else {
                0
            };
            let settled = self
                .region_seen_at
                .is_some_and(|at| now - at >= MIN_SETTLE_SECS)
                && self.quiet_frames >= QUIET_HOLD_FRAMES;
            if !settled {
                if now < self.start_delay {
                    return ScheduleStep::Wait;
                }
                info!(
                    "screenshot: the scene did not go quiet within {:.0} s ({} fetch(es) \
                     outstanding); capturing anyway",
                    self.start_delay, scene.outstanding
                );
            }
            self.settled = settled;
            self.next_at = Some(now);
        }
        if self.next_at.is_some_and(|next_at| now < next_at) {
            return ScheduleStep::Wait;
        }
        if self.index >= self.max_frames {
            // Never finish while a frame is still being read back or written:
            // dropping its task at exit would truncate the file, and the status
            // would count one frame fewer than the disk holds.
            return if self.drained(now) {
                ScheduleStep::Finish
            } else {
                ScheduleStep::HoldForSaves
            };
        }
        ScheduleStep::Capture(self.index)
    }

    /// The frame a [`ScheduleStep::Capture`] named has been asked for at `now`:
    /// count it, and put the next one an interval later.
    fn record_capture(&mut self, now: f32) {
        self.index = self.index.saturating_add(1);
        self.next_at = Some(now + self.interval);
    }

    /// Fold what the environment currently makes of the run's pinned sun into
    /// the answer the status file will carry — see [`Self::day_position`] for
    /// which readings are kept.
    fn observe_day_position(&mut self, pin: sl_viewer_world_scene::environment::DayPositionPin) {
        let (Some(requested), Some(detail)) = (pin.position(), pin.describe()) else {
            return;
        };
        // A frame is on disk, and this reading is no better than the one it was
        // taken under.
        if self.written > 0
            && self
                .day_position
                .as_ref()
                .is_some_and(|seen| !seen.honoured)
        {
            return;
        }
        self.day_position = Some(DayPositionStatus {
            requested,
            honoured: pin.is_the_regions_own_sky(),
            detail,
        });
    }

    /// A captured frame reached the disk.
    const fn record_written(&mut self) {
        self.written = self.written.saturating_add(1);
    }

    /// A captured frame will never reach the disk, for `reason`. The run is short
    /// by that frame, and the first such reason is the one the status reports.
    fn record_failed(&mut self, reason: String) {
        self.failed = self.failed.saturating_add(1);
        self.failure.get_or_insert(reason);
    }

    /// How many captured frames have neither been written nor failed yet: a
    /// capture's save task only exists once its readback has arrived, a frame
    /// or more after the capture, so the save tasks in flight undercount this.
    const fn outstanding(&self) -> usize {
        self.index
            .saturating_sub(self.written)
            .saturating_sub(self.failed)
    }

    /// Whether every captured frame has an outcome, so the status can be
    /// written with counts that match the disk.
    ///
    /// The first call that finds frames outstanding starts a
    /// [`DRAIN_TIMEOUT_SECS`] clock; when it runs out the frames still missing
    /// are written off as a failure, so a capture that never reads back fails
    /// the run instead of hanging it.
    fn drained(&mut self, now: f32) -> bool {
        let outstanding = self.outstanding();
        if outstanding == 0 {
            return true;
        }
        let started = *self.drain_started_at.get_or_insert(now);
        if now - started < DRAIN_TIMEOUT_SECS {
            return false;
        }
        let reason =
            format!("{outstanding} captured frame(s) not written within {DRAIN_TIMEOUT_SECS:.0} s");
        error!("screenshot: {reason}");
        self.failed = self.failed.saturating_add(outstanding);
        self.failure.get_or_insert(reason);
        true
    }

    /// Write `harness-status.json` for this run, once.
    ///
    /// Called before the logout rather than after it: a status written on the
    /// way out is a status a killed viewer never writes, and *no file* is how a
    /// driving harness tells "the run did not happen" from "the viewers drew
    /// different things" — see [`crate::harness_status`].
    fn write_status(&mut self) {
        if self.status_written {
            return;
        }
        self.status_written = true;
        if let Err(error) = self.status().write(&self.dir) {
            // The frames are already on disk and the run is over; a harness that
            // finds no status treats this as a run that did not happen, which is
            // the right conclusion from an unwritable directory.
            error!("screenshot: {error}");
        }
    }

    /// The status this run reports, from what it has recorded so far.
    ///
    /// A run is only `complete` with every expected frame written: whatever
    /// lost the others, a short set is not a successful comparison.
    fn status(&self) -> HarnessStatus {
        let status = match &self.failure {
            Some(reason) => HarnessStatus::new(false, reason, self.written, self.max_frames),
            None if self.written < self.max_frames => HarnessStatus::new(
                false,
                format!(
                    "only {} of {} frames were written",
                    self.written, self.max_frames
                ),
                self.written,
                self.max_frames,
            ),
            None if self.settled => {
                HarnessStatus::new(true, "complete", self.written, self.max_frames)
            }
            None => HarnessStatus::new(
                true,
                "complete (captured before the scene settled)",
                self.written,
                self.max_frames,
            ),
        };
        // After the frame counts, so a pin that could not be honoured overrides
        // "complete": the frames are there and they are not of the asked-for
        // scene, which is the more important of the two things to say first.
        match self.day_position.clone() {
            Some(day_position) => status.with_day_position(day_position),
            None => status,
        }
    }
}

/// The pinned off-screen capture, installed once by [`pin_capture_target`].
#[derive(Debug, Resource)]
pub(crate) struct PinnedCapture {
    /// The image every camera of the capture renders into, and every frame is
    /// read from.
    target: Handle<Image>,
    /// The world camera, so the window can be handed back to it when the run's
    /// last frame is written.
    camera: Entity,
    /// The window-side preview camera and its quad, despawned with the retarget.
    /// The quad is **not** a child of the camera: a child at the identity
    /// transform sits exactly *at* the camera, which renders as an empty black
    /// window (and did).
    preview: Option<(Entity, Entity)>,
}

/// The render layer the capture preview lives on: its camera renders this layer
/// and nothing else, and no other camera renders it, so the preview quad is
/// invisible to the world, to the probes and to the capture itself.
///
/// Layer `2` is the one gap in the workspace's assignment — `0` world, `1` HUD,
/// `3` edit gizmos, `4`–`6` reflection probes, `7` water exclusion, `8` the
/// sun's shadow alone, `9` the world-anchored UI.
const CAPTURE_PREVIEW_RENDER_LAYER: usize = 2;

/// Point the world camera at an off-screen image of the pinned size, and put a
/// preview of that image in the window.
///
/// Runs once, in `PostStartup`: the viewer spawns its one [`ViewerCamera`] in
/// `Startup`, and the target image needs `Assets<Image>`, so neither can be done
/// while the app is being built. The overlay cameras are routed separately and
/// per frame by [`route_overlay_cameras`], because the gizmo overlay's camera is
/// spawned lazily, long after this.
fn pin_capture_target(
    mut commands: Commands,
    content: Res<CaptureContent>,
    mut schedule: ResMut<ScreenshotSchedule>,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    camera: Query<Entity, With<ViewerCamera>>,
) {
    let Ok(camera) = camera.single() else {
        error!("screenshot: no single viewer camera to capture; this run will produce nothing");
        // Fail the run rather than letting it photograph nothing on schedule:
        // `capture_screenshots` writes the status and logs out.
        schedule.failure = Some("no single viewer camera to capture".to_owned());
        return;
    };
    // The window's own surface format: an 8-bit sRGB target, so a captured frame
    // is the transfer the window would have shown. The camera carries `Hdr`, so
    // the scene is still composed in float and tone-mapped into this by
    // `SlTonemap`.
    let target = images.add(Image::new_target_texture(
        content.size.width,
        content.size.height,
        TextureFormat::Rgba8UnormSrgb,
        None,
    ));
    commands
        .entity(camera)
        .insert(RenderTarget::Image(target.clone().into()));
    let preview = spawn_frame_preview(
        &mut commands,
        FramePreview {
            frame: &target,
            size: content.size,
            window: WindowRef::Primary,
        },
        &mut meshes,
        &mut materials,
    );
    commands.insert_resource(PinnedCapture {
        target,
        camera,
        preview: Some(preview),
    });

    info!(
        "screenshot: capturing {} at {}; the window shows a preview of the captured frame",
        content.describe(),
        content.size
    );
    if !content.size.width.is_multiple_of(4) {
        // The reference viewer's snapshot path pads its width up to a multiple of
        // four (`image_width += (image_width * 3) % 4`, a BMP row-alignment hack
        // that runs whatever the format), so Firestorm's frame would come out
        // wider than ours and the pair could not be diffed. Ours is exact; say so
        // rather than letting the diff step discover it.
        warn!(
            "screenshot: a capture width of {} is not a multiple of 4; Firestorm's snapshot path \
             rounds its own width up, so its frames will not match this run's",
            content.size.width
        );
    }
}

/// What [`spawn_frame_preview`] shows, and where.
#[derive(Debug, Clone, Copy)]
pub struct FramePreview<'frame> {
    /// The image holding the frame.
    pub frame: &'frame Handle<Image>,
    /// The frame's pixel grid, whose aspect the quad keeps.
    pub size: CaptureSize,
    /// The window the preview is drawn on.
    pub window: WindowRef,
}

/// The window-side preview of a frame: a camera of its own showing the frame
/// image on an unlit quad, letterboxed against black. The capture harness shows
/// its pinned target on the primary window this way; a watched headless run
/// (`--watch`) shows the off-screen window's frames on the watch window.
///
/// Two things make this a textured quad rather than the obvious `bevy_ui`
/// [`ImageNode`]. The frame's **alpha is not opacity** — it carries the glow
/// mask (and the HDR brightness the PNG write drops), so a UI image node, which
/// alpha-blends, showed the world as black with only the glowing prims visible.
/// An unlit [`AlphaMode::Opaque`] material ignores the texture's alpha entirely,
/// which is the same thing the PNG write does. And a UI preview would be drawn
/// by the default UI camera — the very camera a UI capture routes into the
/// captured image, which would put the preview inside the frame it previews.
///
/// The camera sees `CAPTURE_PREVIEW_RENDER_LAYER` alone, so it renders no
/// world geometry and (being on no layer the sun is on) builds no shadow
/// cascades; the quad is invisible to every other camera.
pub fn spawn_frame_preview(
    commands: &mut Commands,
    preview: FramePreview<'_>,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
) -> (Entity, Entity) {
    let FramePreview {
        frame: target,
        size,
        window,
    } = preview;
    let aspect = size.aspect();
    let layers = RenderLayers::layer(CAPTURE_PREVIEW_RENDER_LAYER);
    let camera = commands
        .spawn((
            Name::new("capture-preview-camera"),
            Camera3d::default(),
            Camera {
                // Before every camera of the capture (which draw into the image,
                // not the window); it is the only thing that clears the window.
                order: -1,
                clear_color: ClearColorConfig::Custom(Color::BLACK),
                ..default()
            },
            RenderTarget::Window(window),
            // The captured frame, fitted: a view at least `aspect` wide and one
            // unit high shows the whole quad and letterboxes whatever the
            // window's own aspect leaves over.
            Projection::Orthographic(OrthographicProjection {
                scaling_mode: ScalingMode::AutoMin {
                    min_width: aspect,
                    min_height: 1.0,
                },
                ..OrthographicProjection::default_3d()
            }),
            // Back from the quad, looking at it. Far enough that the quad is
            // never inside the near plane, and pointedly **not** the quad's
            // parent: parenting it and leaving its transform at the identity
            // puts the quad exactly at the camera, which renders as a plain
            // black window and reads as "the viewer draws nothing".
            Transform::from_xyz(0.0, 0.0, PREVIEW_CAMERA_DISTANCE).looking_at(Vec3::ZERO, Vec3::Y),
            // The frame is already tone-mapped sRGB; tone-mapping it again would
            // make the preview disagree with the file on disk.
            Tonemapping::None,
            // **Load-bearing**, and the same rule the HUD camera states: a camera
            // sharing the window must match the others' sample count and
            // HDR-ness. Bevy keys a view's main texture on those, so a camera
            // that differs gets a *separate* one — and the later camera's blit to
            // the swapchain then overwrites the earlier camera's. With the HUD /
            // UI camera (`Msaa::Sample4`, `Hdr`, no clear) drawing after this
            // one, an `Msaa::Off` non-HDR preview showed as a black window with
            // the UI over it, which is exactly what a broken renderer looks like.
            Msaa::Sample4,
            Hdr,
            layers.clone(),
        ))
        .id();
    let quad = commands
        .spawn((
            Name::new("capture-preview-quad"),
            Mesh3d(meshes.add(Rectangle::new(aspect, 1.0))),
            MeshMaterial3d(materials.add(StandardMaterial {
                base_color_texture: Some(target.clone()),
                unlit: true,
                // Load-bearing: the frame's alpha is the glow mask, not opacity.
                alpha_mode: AlphaMode::Opaque,
                ..default()
            })),
            Transform::default(),
            layers,
        ))
        .id();
    (camera, quad)
}

/// How far the preview camera stands back from the quad. Any distance inside the
/// orthographic projection's depth range will do; this one is comfortably clear
/// of the near plane.
const PREVIEW_CAMERA_DISTANCE: f32 = 5.0;

/// Every root `bevy_ui` node: the trees a capture that excludes the UI hides.
///
/// Roots rather than the whole tree because `Visibility` is inherited, and by
/// query rather than by name because the viewer's UI is several roots (the
/// scaffold's, the chat overlay's, a demo panel's) and a floater can add one at
/// any time.
type UiRootQuery<'world, 'state> = Query<
    'world,
    'state,
    (Entity, &'static mut Visibility),
    (With<Node>, Without<ChildOf>, Without<crate::hud::HudScreen>),
>;

/// Route each overlay camera into the captured frame or leave it on the window,
/// and hide whatever an asymmetric request excludes.
///
/// Per frame rather than once, because the gizmo overlay's camera is spawned
/// lazily (when the edit tools first need it), and a UI root can be spawned at
/// any time by a floater opening.
///
/// The rule for a camera is *route it iff anything it draws was asked for*. The
/// HUD camera draws two things — the HUD layer and, as `bevy_ui`'s default
/// camera, the UI — so when only one of them is wanted the other's content is
/// hidden. With neither wanted the camera keeps the window, which is why an
/// ordinary world-only run still shows its UI live over the preview.
fn route_overlay_cameras(
    mut commands: Commands,
    pinned: Option<Res<PinnedCapture>>,
    content: Res<CaptureContent>,
    overlays: Query<(Entity, &OverlayCamera, Option<&RenderTarget>)>,
    mut hud_screens: Query<&mut Visibility, With<crate::hud::HudScreen>>,
    mut ui_roots: UiRootQuery,
) {
    let Some(pinned) = pinned else {
        return;
    };
    for (entity, layer, current) in &overlays {
        // Only ever *add* the routing: handing a camera back to the window is the
        // end-of-run unpin, which drops this resource first.
        if content.draws_wanted_layer(*layer) && !targets_image(current, &pinned.target) {
            commands
                .entity(entity)
                .insert(RenderTarget::Image(pinned.target.clone().into()));
        }
    }
    // The HUD layer and the UI share a camera, so an asymmetric request hides the
    // half it did not ask for. Nothing is hidden when neither was asked for: that
    // camera still has the window, and a run is easier to watch with its UI on.
    if content.splits_hud_camera() {
        if !content.hud {
            for mut visibility in &mut hud_screens {
                set_hidden(&mut visibility);
            }
        }
        if !content.ui {
            for (_entity, mut visibility) in &mut ui_roots {
                set_hidden(&mut visibility);
            }
        }
    }
}

/// Say what a window capture holds, once — the headless counterpart of the
/// line [`pin_capture_target`] logs.
fn announce_window_capture(content: Res<CaptureContent>) {
    info!(
        "screenshot: capturing {} from the off-screen window",
        content.describe()
    );
}

/// In a window capture, hide every layer the run did not ask for — the
/// counterpart of [`route_overlay_cameras`] when there is nowhere else to route
/// a camera to, because the window *is* the frame.
///
/// Per frame, for the same reasons: the gizmo camera is spawned lazily and a UI
/// root can appear at any time.
fn hide_uncaptured_layers(
    content: Res<CaptureContent>,
    mut overlays: Query<(&OverlayCamera, &mut Camera)>,
    mut hud_screens: Query<&mut Visibility, With<crate::hud::HudScreen>>,
    mut ui_roots: UiRootQuery,
) {
    if !content.gizmos {
        for (layer, mut camera) in &mut overlays {
            if *layer == OverlayCamera::Gizmos && camera.is_active {
                camera.is_active = false;
            }
        }
    }
    if !content.hud {
        for mut visibility in &mut hud_screens {
            set_hidden(&mut visibility);
        }
    }
    if !content.ui {
        for (_entity, mut visibility) in &mut ui_roots {
            set_hidden(&mut visibility);
        }
    }
}

/// Hide a subtree without touching an already-hidden one, so the harness does not
/// mark a `Visibility` changed on every frame of a run.
fn set_hidden(visibility: &mut Mut<'_, Visibility>) {
    if **visibility != Visibility::Hidden {
        **visibility = Visibility::Hidden;
    }
}

/// Whether a camera's current render target is already `target`.
fn targets_image(current: Option<&RenderTarget>, target: &Handle<Image>) -> bool {
    matches!(current, Some(RenderTarget::Image(image)) if image.handle == *target)
}

/// Hand the window back to the world camera and drop the preview, once the run's
/// last frame has been captured **and** written.
///
/// So the logout the harness ends with — and its grace period, which is seconds
/// of live window — shows the world rather than a preview of a target nothing is
/// capturing any more. The overlay cameras are handed back with it; the content
/// an asymmetric request hid stays hidden, since the run is over.
///
/// Idempotent: the schedule's "everything is written" branch is reached on every
/// frame of the logout, and re-inserting the render target each time would churn
/// the camera's view resources for no reason.
fn unpin_capture_target(
    commands: &mut Commands,
    pinned: &mut PinnedCapture,
    overlays: &Query<(Entity, &OverlayCamera, Option<&RenderTarget>)>,
) {
    let Some((preview_camera, preview_quad)) = pinned.preview.take() else {
        return;
    };
    commands
        .entity(pinned.camera)
        .insert(RenderTarget::Window(WindowRef::Primary));
    for (entity, _layer, current) in overlays {
        if targets_image(current, &pinned.target) {
            commands
                .entity(entity)
                .insert(RenderTarget::Window(WindowRef::Primary));
        }
    }
    commands.entity(preview_camera).despawn();
    commands.entity(preview_quad).despawn();
}

/// A pending off-thread screenshot write, spawned by [`capture_screenshots`] and
/// drained by [`poll_screenshot_saves`]. The task yields the written path on
/// success, or a formatted error string, so a failed write surfaces in the log
/// rather than being swallowed.
#[derive(Debug, Component)]
pub(crate) struct ScreenshotSaveTask(Task<Result<PathBuf, String>>);

/// The capture rig, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the session and command
/// channel the run logs out through, the pinned
/// render target frames are taken from and the overlay cameras aimed at it, the
/// scene dump the last frame asks for, and the commands that spawn the capture.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct CaptureRig<'w, 's> {
    /// The viewer session, which the run logs out of when it is done.
    session: ResMut<'w, ViewerSession>,
    /// The command channel that logout goes out on.
    sl_commands: MessageWriter<'w, SlCommand>,
    /// The pinned render target the frames are taken from.
    pinned: Option<ResMut<'w, PinnedCapture>>,
    /// The scene dump the last frame asks for, when one was requested.
    scene_dump: Option<ResMut<'w, crate::scene_dump::SceneDumpRequest>>,
    /// The overlay cameras aimed at the pinned target, unpinned with it.
    overlays: Query<
        'w,
        's,
        (
            Entity,
            &'static OverlayCamera,
            Option<&'static RenderTarget>,
        ),
    >,
    /// What spawns the capture and re-aims the cameras.
    commands: Commands<'w, 's>,
}

/// Capture a frame to `frame_NNN.png` on the schedule, then request a clean grid
/// logout once the last frame is taken **and** its write has finished.
///
/// The frame is read from the pinned off-screen target every camera of the
/// capture renders into ([`PinnedCapture`]), never from the window, so its size
/// is the one that was asked for and its content is the layers that were asked
/// for — see [the module docs](self).
///
/// The PNG encode + disk write is offloaded to [`IoTaskPool`]; the logout and the
/// status are held until every captured frame has been written or has failed
/// ([`ScreenshotSchedule::drained`]), so a race between the last frame's
/// readback or write and process exit can neither truncate the final PNG(s) nor
/// leave the status counting fewer frames than the disk holds.
///
/// The logout (rather than an immediate `AppExit`) is what lets the run leave the
/// avatar cleanly logged out: an abrupt process exit strands the grid session, and
/// the next login is then rejected until the grid times the stale presence out. The
/// actual exit is driven by the session systems (on `LoggedOut`, or the quit-deadline
/// fallback), the same as a Menu ▸ Quit / `Ctrl+Q` request.
pub(crate) fn capture_screenshots(
    time: Res<Time>,
    quiescence: SceneQuiescence,
    mut schedule: ResMut<ScreenshotSchedule>,
    mut rig: CaptureRig,
    environment: Option<Res<sl_viewer_world_scene::environment::EnvironmentState>>,
    target: Res<CaptureTargetMode>,
) {
    let now = time.elapsed_secs();
    // Sampled every frame rather than once, because the environment arrives
    // after the schedule is armed and can be replaced again mid-run; the
    // schedule keeps the worst answer it has seen.
    if let Some(environment) = environment.as_deref() {
        schedule.observe_day_position(environment.day_position_pin());
    }
    let scene = SceneReading {
        region_up: quiescence.region_is_up(),
        quiet: quiescence.is_quiet(),
        outstanding: quiescence.outstanding(),
    };
    let index = match schedule.step(now, scene) {
        ScheduleStep::Wait | ScheduleStep::HoldForSaves => return,
        // A run that cannot capture is over: say so in the status file and log
        // out, rather than filling the directory with frames of whatever is on
        // screen.
        ScheduleStep::Abort => {
            schedule.write_status();
            request_logout(&mut rig.session, &mut rig.sl_commands, now);
            return;
        }
        ScheduleStep::Finish => {
            // This branch is reached on every frame of the logout; say it once.
            if !schedule.status_written {
                info!(
                    "screenshot: captured {} frames ({} written); logging out",
                    schedule.index, schedule.written
                );
            }
            // Before the logout, not after it: a harness reads this file to tell
            // a run that happened from one that did not, and a viewer that dies
            // during its logout must leave the run looking like what it was.
            schedule.write_status();
            // And the scene the last frame was taken from, if this run writes
            // one. The dump itself is written at the end of this frame (`Last`),
            // where the transforms it reads back are the ones the frame was
            // rendered with.
            if let Some(dump) = rig.scene_dump.as_mut() {
                dump.request();
            }
            // Every frame is written: give the window back to the world camera,
            // so the logout's grace period is watchable.
            if let Some(pinned) = rig.pinned.as_mut() {
                unpin_capture_target(&mut rig.commands, pinned, &rig.overlays);
            }
            request_logout(&mut rig.session, &mut rig.sl_commands, now);
            return;
        }
        ScheduleStep::Capture(index) => index,
    };
    let path = schedule.dir.join(format!("frame_{index:03}.png"));
    info!("screenshot: capturing {}", path.display());
    let screenshot = match target.0 {
        // The cameras of the capture already point at the pinned target every
        // frame, so capturing that image is capturing this frame at the size and
        // with the layers the run asked for.
        CaptureTarget::PinnedImage => {
            let Some(pinned) = rig.pinned else {
                // `pin_capture_target` said why; do not silently capture
                // something else.
                return;
            };
            Screenshot::image(pinned.target.clone())
        }
        // The off-screen window is the capture size, and holds only the layers
        // asked for (`hide_uncaptured_layers`).
        CaptureTarget::Window => Screenshot::primary_window(),
    };
    rig.commands
        .spawn(screenshot)
        .observe(save_off_thread(path));
    schedule.record_capture(now);
}

/// Build the [`ScreenshotCaptured`] observer that writes one captured frame to
/// `path` off the main thread.
///
/// The frame is decoded to an opaque RGB image on the frame thread (dropping the
/// HDR alpha, which carries brightness — the same as Bevy's `save_to_disk`), then
/// the heavy PNG deflate + disk write is handed to [`IoTaskPool`] via a
/// [`ScreenshotSaveTask`] that [`poll_screenshot_saves`] drains.
fn save_off_thread(
    path: PathBuf,
) -> impl FnMut(On<ScreenshotCaptured>, Commands, ResMut<ScreenshotSchedule>) {
    move |captured, mut commands, mut schedule| {
        let capture_entity = captured.entity;
        let dynamic = match captured.image.clone().try_into_dynamic() {
            // Discard the alpha channel (HDR brightness) so the PNG looks right.
            Ok(dynamic) => image::DynamicImage::ImageRgb8(dynamic.to_rgb8()),
            Err(error) => {
                error!("screenshot: cannot decode capture: {error}");
                schedule.record_failed(format!(
                    "a frame could not be decoded from its capture: {error}"
                ));
                commands.entity(capture_entity).despawn();
                return;
            }
        };
        let path = path.clone();
        let task = IoTaskPool::get().spawn(async move {
            let format = image::ImageFormat::from_path(&path).map_err(|error| error.to_string())?;
            dynamic
                .save_with_format(&path, format)
                .map_err(|error| error.to_string())?;
            Ok(path)
        });
        commands.spawn(ScreenshotSaveTask(task));
        // One-shot; drop the capture entity so a save does not leak one.
        commands.entity(capture_entity).despawn();
    }
}

/// Poll the off-thread screenshot writes; when one finishes, log the saved path
/// (or the write error), then drop the task entity. Runs every frame; a write in
/// flight costs one cheap non-blocking poll.
pub(crate) fn poll_screenshot_saves(
    mut commands: Commands,
    mut schedule: ResMut<ScreenshotSchedule>,
    mut tasks: Query<(Entity, &mut ScreenshotSaveTask)>,
) {
    for (entity, mut task) in &mut tasks {
        let Some(result) = block_on(poll_once(&mut task.0)) else {
            continue;
        };
        match result {
            Ok(path) => {
                info!("screenshot: saved {}", path.display());
                schedule.record_written();
            }
            Err(error) => {
                error!("screenshot: save failed: {error}");
                // A frame the harness thinks it captured but that never reached
                // the disk is exactly the gap the status file exists to close:
                // the run is short by one frame, and it must say so.
                schedule.record_failed(format!("a frame failed to reach the disk: {error}"));
            }
        }
        commands.entity(entity).despawn();
    }
}

#[cfg(test)]
mod tests {
    use bevy::app::App;
    use bevy::camera::visibility::RenderLayers;
    use bevy::ecs::system::RunSystemOnce as _;
    use pretty_assertions::assert_eq;

    use sl_viewer_kit::probe_layers::main_camera_render_layers;
    use sl_viewer_world_api::{OverlayCamera, ViewerCamera};
    use sl_viewer_world_objects::name_tag_billboard::tag_render_layers;
    use sl_viewer_world_scene::viewer_camera::apply_world_ui_visibility;

    use super::{
        CaptureContent, CaptureSize, CaptureTarget, MAX_CAPTURE_DIMENSION, MIN_SETTLE_SECS,
        QUIET_HOLD_FRAMES, SceneReading, ScheduleStep, ScreenshotPlugin, ScreenshotSchedule,
        parse_capture_size,
    };
    use sl_viewer_world_scene::environment::DayPositionPin;

    /// The boxed error every test in this module reports through.
    type TestError = Box<dyn core::error::Error>;

    /// A run whose first seconds report a substituted sky — which every run's
    /// do, because a viewer starts on its built-in single-frame default and only
    /// asks the region for an environment once it is in world — must not carry
    /// that into its status. Nothing was photographed under it.
    ///
    /// This is not hypothetical: the first cross-check run of the pinned sun
    /// failed exactly here, reporting "the region's day cycle schedules one sky"
    /// for a viewer whose own log showed it had ingested a four-frame cycle
    /// seconds later and long before the first frame.
    #[test]
    fn the_startup_sky_is_not_the_sky_the_frames_were_taken_under() {
        let mut schedule = ScreenshotSchedule::new(std::env::temp_dir(), true);
        schedule.observe_day_position(DayPositionPin::SubstitutedPresets { position: 0.5 });
        schedule.observe_day_position(DayPositionPin::RegionDayCycle { position: 0.5 });
        assert_eq!(
            schedule.day_position.as_ref().map(|pin| pin.honoured),
            Some(true),
            "the region's cycle arrived before any frame was taken"
        );
    }

    /// Once a frame is on disk, a later good reading does not un-take it: the
    /// captured frames really were lit by the substitute.
    #[test]
    fn a_substituted_sky_sticks_from_the_first_frame() {
        let mut schedule = ScreenshotSchedule::new(std::env::temp_dir(), true);
        schedule.written = 1;
        schedule.observe_day_position(DayPositionPin::SubstitutedPresets { position: 0.5 });
        schedule.observe_day_position(DayPositionPin::RegionDayCycle { position: 0.5 });
        assert_eq!(
            schedule.day_position.as_ref().map(|pin| pin.honoured),
            Some(false)
        );
    }

    /// A schedule that has captured `captured` of `expected` frames, settled.
    fn captured(captured: usize, expected: usize) -> ScreenshotSchedule {
        let mut schedule = ScreenshotSchedule::new(std::env::temp_dir(), true);
        schedule.max_frames = expected;
        schedule.index = captured;
        schedule.settled = true;
        schedule
    }

    /// The observed failure: the last frame captured but not yet read back, so
    /// no save task exists for it. The run is not drained, and once it is the
    /// status counts every frame.
    #[test]
    fn a_frame_not_yet_read_back_holds_the_status() {
        let mut schedule = captured(3, 3);
        schedule.record_written();
        schedule.record_written();
        assert_eq!(schedule.outstanding(), 1);
        assert!(!schedule.drained(0.0), "the third frame has no outcome yet");
        schedule.record_written();
        assert!(schedule.drained(0.1));
        let status = schedule.status();
        assert_eq!(
            (status.ok, status.reason.as_str(), status.frames_written),
            (true, "complete", 3)
        );
    }

    /// A short set is never `complete`, whatever else the run recorded.
    #[test]
    fn fewer_frames_written_than_expected_is_not_complete() {
        let mut schedule = captured(30, 30);
        for _ in 0..29 {
            schedule.record_written();
        }
        let status = schedule.status();
        assert_eq!(
            (status.ok, status.reason.as_str(), status.frames_written),
            (false, "only 29 of 30 frames were written", 29)
        );
    }

    /// A frame that failed on its way to the disk is an outcome: the run is
    /// drained without waiting for it, and fails with the reason it recorded.
    #[test]
    fn a_failed_frame_counts_as_an_outcome() {
        let mut schedule = captured(2, 2);
        schedule.record_written();
        schedule.record_failed("a frame could not be decoded from its capture: bad".to_owned());
        assert!(schedule.drained(0.0));
        let status = schedule.status();
        assert_eq!(
            (status.ok, status.reason.as_str(), status.frames_written),
            (
                false,
                "a frame could not be decoded from its capture: bad",
                1
            )
        );
    }

    /// A capture that never reads back fails the run once the drain timeout
    /// runs out, rather than hanging it.
    #[test]
    fn a_capture_that_never_reads_back_times_out() {
        let mut schedule = captured(2, 2);
        schedule.record_written();
        assert!(!schedule.drained(10.0));
        assert!(!schedule.drained(10.0 + super::DRAIN_TIMEOUT_SECS - 1.0));
        assert!(schedule.drained(10.0 + super::DRAIN_TIMEOUT_SECS));
        assert_eq!(schedule.outstanding(), 0);
        let status = schedule.status();
        assert_eq!(
            (status.ok, status.reason.as_str(), status.frames_written),
            (false, "1 captured frame(s) not written within 30 s", 1)
        );
    }

    /// A run that pinned nothing reports nothing, whatever the environment says.
    #[test]
    fn an_unpinned_run_reports_no_sun() {
        let mut schedule = ScreenshotSchedule::new(std::env::temp_dir(), true);
        schedule.observe_day_position(DayPositionPin::NotPinned);
        assert!(schedule.day_position.is_none());
    }

    /// The ordinary form: the 1080p grid both viewers' harnesses are pointed at.
    #[test]
    fn a_pixel_grid_parses() -> Result<(), TestError> {
        assert_eq!(
            parse_capture_size("1920x1080")?,
            CaptureSize {
                width: 1920,
                height: 1080,
            }
        );
        Ok(())
    }

    /// A capital `X` and whitespace around the value are accepted, because a
    /// value that arrives through an environment block gets typed by hand.
    #[test]
    fn the_separator_and_surrounding_space_are_forgiving() -> Result<(), TestError> {
        let expected = CaptureSize {
            width: 1280,
            height: 720,
        };
        assert_eq!(parse_capture_size("1280X720")?, expected);
        assert_eq!(parse_capture_size("  1280 x 720  ")?, expected);
        Ok(())
    }

    /// A size prints back the way it is written, so a log line and a command line
    /// can be compared without translating between them.
    #[test]
    fn a_size_prints_the_way_it_parses() -> Result<(), TestError> {
        assert_eq!(parse_capture_size("800x600")?.to_string(), "800x600");
        Ok(())
    }

    /// The largest dimension every adapter can allocate is accepted; one pixel
    /// more is not — refused at the command line rather than at the first
    /// capture, a run in.
    #[test]
    fn the_dimension_ceiling_is_the_last_accepted_value() -> Result<(), TestError> {
        let at_ceiling = format!("{MAX_CAPTURE_DIMENSION}x{MAX_CAPTURE_DIMENSION}");
        assert_eq!(
            parse_capture_size(&at_ceiling)?,
            CaptureSize {
                width: MAX_CAPTURE_DIMENSION,
                height: MAX_CAPTURE_DIMENSION,
            }
        );
        let over = format!("{}x1080", MAX_CAPTURE_DIMENSION.saturating_add(1));
        assert!(
            parse_capture_size(&over).is_err(),
            "`{over}` is past the ceiling and should have been refused"
        );
        Ok(())
    }

    /// Every malformed value is an error rather than a fallback to a default.
    ///
    /// A silent fallback is the failure this whole flag exists to prevent: it
    /// produces a full run of frames that are the wrong size, whose only symptom
    /// is that the diff step later refuses them.
    #[test]
    fn a_malformed_size_is_refused_rather_than_defaulted() {
        for text in [
            "",
            "1920",
            "1920x",
            "x1080",
            "0x1080",
            "1920x0",
            "axb",
            "-1x1080",
            "1920.5x1080",
            "1920x1080x2",
        ] {
            assert!(
                parse_capture_size(text).is_err(),
                "`{text}` should have been refused"
            );
        }
    }

    /// A capture with the given layers, at the default size.
    const fn content(ui: bool, hud: bool, gizmos: bool) -> CaptureContent {
        CaptureContent {
            size: CaptureSize::DEFAULT,
            ui,
            hud,
            gizmos,
        }
    }

    /// Whether the world camera of a capture run with `content` draws the hover
    /// text / name-tag layer, after the scene layer has applied the run's
    /// world-UI holds to it.
    fn capture_draws_tags(content: CaptureContent) -> Result<bool, TestError> {
        let mut app = App::new();
        app.add_plugins(ScreenshotPlugin {
            dir: std::env::temp_dir(),
            content,
            grid_expected: true,
            target: CaptureTarget::PinnedImage,
        });
        let camera = app
            .world_mut()
            .spawn((ViewerCamera, main_camera_render_layers(true)))
            .id();
        app.world_mut()
            .run_system_once(apply_world_ui_visibility)
            .map_err(|error| error.to_string())?;
        let layers = app
            .world()
            .entity(camera)
            .get::<RenderLayers>()
            .ok_or("the viewer camera lost its render layers")?;
        Ok(layers.intersects(&tag_render_layers()))
    }

    /// Hover text and name tags are UI, as in the reference (whose
    /// `LLHUDObject::renderAll` runs only with the UI): a world-only capture's
    /// world camera does not draw them, and a capture with the UI does — and
    /// the HUD alone does not bring them back.
    #[test]
    fn hover_text_and_name_tags_are_in_a_capture_exactly_with_the_ui() -> Result<(), TestError> {
        assert!(
            !capture_draws_tags(CaptureContent::WORLD_ONLY)?,
            "a world-only capture draws hover text and name tags"
        );
        assert!(
            !capture_draws_tags(content(false, true, true))?,
            "a HUD and gizmo capture without the UI draws hover text and name tags"
        );
        assert!(
            capture_draws_tags(content(true, false, false))?,
            "a capture with the UI leaves hover text and name tags out"
        );
        Ok(())
    }

    /// The default is the world alone at 1080p — the comparison the cross-check
    /// asks for, and the same default the Firestorm side carries.
    #[test]
    fn the_default_capture_is_the_world_alone_at_1080p() {
        assert_eq!(
            CaptureContent::WORLD_ONLY,
            content(false, false, false),
            "the world-only constant must not drift from its fields"
        );
        assert_eq!(CaptureSize::DEFAULT.to_string(), "1920x1080");
        assert_eq!(CaptureContent::WORLD_ONLY.describe(), "world");
    }

    /// Each layer is an independent switch: asking for one does not route
    /// another's camera into the frame.
    #[test]
    fn each_layer_routes_its_own_camera_only() {
        let gizmos_only = content(false, false, true);
        assert!(gizmos_only.draws_wanted_layer(OverlayCamera::Gizmos));
        assert!(!gizmos_only.draws_wanted_layer(OverlayCamera::HudAndUi));

        let hud_only = content(false, true, false);
        assert!(hud_only.draws_wanted_layer(OverlayCamera::HudAndUi));
        assert!(!hud_only.draws_wanted_layer(OverlayCamera::Gizmos));

        let ui_only = content(true, false, false);
        assert!(ui_only.draws_wanted_layer(OverlayCamera::HudAndUi));
        assert!(!ui_only.draws_wanted_layer(OverlayCamera::Gizmos));
    }

    /// The HUD layer and the UI share one camera, so exactly one of them is the
    /// case that has to hide the other's content — and neither, or both, is not.
    #[test]
    fn only_an_asymmetric_hud_and_ui_request_hides_anything() {
        assert!(content(true, false, false).splits_hud_camera());
        assert!(content(false, true, false).splits_hud_camera());
        assert!(!content(false, false, false).splits_hud_camera());
        assert!(!content(true, true, false).splits_hud_camera());
        // The gizmo switch never enters it: its camera routes on its own.
        assert!(!content(true, true, true).splits_hud_camera());
    }

    /// A run says in its first line which layers it is capturing, so a run that
    /// captured the wrong thing is caught before its frames are read.
    #[test]
    fn the_opening_line_names_every_captured_layer() {
        assert_eq!(content(false, false, true).describe(), "world + gizmos");
        assert_eq!(content(false, true, false).describe(), "world + HUD");
        assert_eq!(content(true, false, false).describe(), "world + UI");
        assert_eq!(
            content(true, true, true).describe(),
            "world + gizmos + HUD + UI"
        );
    }

    /// The preview quad is fitted with the *frame's* aspect, so a 16:9 capture
    /// previewed in a 16:10 window is letterboxed rather than stretched.
    #[test]
    fn the_aspect_is_the_pinned_frames_own() -> Result<(), TestError> {
        let aspect = parse_capture_size("1920x1080")?.aspect();
        assert!(
            (aspect - 16.0 / 9.0).abs() < 1e-6,
            "1920x1080 is 16:9, got {aspect}"
        );
        Ok(())
    }

    /// A schedule built from exactly these settings, as if they were the whole
    /// environment.
    fn schedule_with(settings: &[(&str, &str)], grid_expected: bool) -> ScreenshotSchedule {
        let settings: Vec<(String, String)> = settings
            .iter()
            .map(|&(key, value)| (key.to_owned(), value.to_owned()))
            .collect();
        ScreenshotSchedule::from_settings(std::env::temp_dir(), grid_expected, move |key| {
            settings
                .iter()
                .find(|(name, _value)| name == key)
                .map(|(_name, value)| value.clone())
        })
    }

    /// A settled scene: region up and nothing loading.
    const SETTLED: SceneReading = SceneReading {
        region_up: true,
        quiet: true,
        outstanding: 0,
    };

    /// A scene still loading.
    const BUSY: SceneReading = SceneReading {
        region_up: true,
        quiet: false,
        outstanding: 3,
    };

    /// Unset variables take their defaults, and set ones are read.
    #[test]
    fn the_schedule_reads_its_settings_and_defaults_the_rest() {
        let defaults = schedule_with(&[], true);
        assert!(defaults.failure.is_none());
        assert_eq!(defaults.max_frames, 30);
        assert!((defaults.interval - 0.5).abs() < f32::EPSILON);
        assert!((defaults.start_delay - 25.0).abs() < f32::EPSILON);

        let set = schedule_with(
            &[
                ("SL_VIEWER_SCREENSHOT_FRAMES", "3"),
                ("SL_VIEWER_SCREENSHOT_INTERVAL", " 2 "),
                ("SL_VIEWER_SCREENSHOT_DELAY", "40"),
                ("SL_VIEWER_LOGIN_TIMEOUT", "60"),
            ],
            true,
        );
        assert!(set.failure.is_none());
        assert_eq!(set.max_frames, 3);
        assert!((set.interval - 2.0).abs() < f32::EPSILON);
        assert!((set.start_delay - 40.0).abs() < f32::EPSILON);
        assert!((set.login_timeout - 60.0).abs() < f32::EPSILON);
    }

    /// A value that is set but unusable is a refused configuration: the run
    /// fails before its first frame, naming every bad variable, rather than
    /// quietly running on the default — and the status says so.
    #[test]
    fn an_unusable_setting_refuses_the_run() {
        for (key, value) in [
            ("SL_VIEWER_SCREENSHOT_INTERVAL", "half a second"),
            ("SL_VIEWER_SCREENSHOT_INTERVAL", "-1"),
            ("SL_VIEWER_SCREENSHOT_DELAY", "NaN"),
            ("SL_VIEWER_SCREENSHOT_DELAY", "inf"),
            ("SL_VIEWER_LOGIN_TIMEOUT", ""),
            ("SL_VIEWER_SCREENSHOT_FRAMES", "2.5"),
            ("SL_VIEWER_SCREENSHOT_FRAMES", "-3"),
        ] {
            let mut schedule = schedule_with(&[(key, value)], true);
            let reason = schedule.failure.clone().unwrap_or_default();
            assert!(reason.contains(key), "{key}={value:?}: {reason:?}");
            assert_eq!(
                schedule.step(0.0, SETTLED),
                ScheduleStep::Abort,
                "{key}={value:?} ends the run at once"
            );
            let status = schedule.status();
            assert!(!status.ok, "{key}={value:?}");
            assert_eq!(status.reason, reason);
        }

        let both = schedule_with(
            &[
                ("SL_VIEWER_SCREENSHOT_FRAMES", "lots"),
                ("SL_VIEWER_SCREENSHOT_DELAY", "soon"),
            ],
            true,
        );
        let reason = both.failure.unwrap_or_default();
        assert!(
            reason.contains("SL_VIEWER_SCREENSHOT_FRAMES")
                && reason.contains("SL_VIEWER_SCREENSHOT_DELAY"),
            "{reason:?}"
        );
    }

    /// The cadence of a settled run: the first frame once the region has been up
    /// for the settle time and the scene quiet for the hold, then one frame per
    /// interval exactly, `max_frames` of them, and a hold — not the finish —
    /// while any is still on its way to the disk.
    #[test]
    fn a_settled_run_captures_on_the_interval_and_holds_for_its_saves() {
        let mut schedule = schedule_with(
            &[
                ("SL_VIEWER_SCREENSHOT_FRAMES", "3"),
                ("SL_VIEWER_SCREENSHOT_INTERVAL", "2"),
                ("SL_VIEWER_SCREENSHOT_DELAY", "100"),
            ],
            true,
        );
        // Region up at 1 s; quiet every frame from then on, four frames a second.
        let mut now = 1.0_f32;
        let mut step = schedule.step(now, SETTLED);
        while step == ScheduleStep::Wait && now < 50.0 {
            now += 0.25;
            step = schedule.step(now, SETTLED);
        }
        assert_eq!(step, ScheduleStep::Capture(0));
        assert!(
            now - 1.0 >= MIN_SETTLE_SECS,
            "not before the settle time: {now}"
        );
        assert_eq!(
            schedule.quiet_frames, QUIET_HOLD_FRAMES,
            "on the first frame the hold is met"
        );
        let first_at = now;
        schedule.record_capture(first_at);
        assert!(
            schedule.settled,
            "the first frame waited for a settled scene"
        );

        assert_eq!(schedule.step(first_at + 1.999, SETTLED), ScheduleStep::Wait);
        assert_eq!(
            schedule.step(first_at + 2.0, BUSY),
            ScheduleStep::Capture(1)
        );
        schedule.record_capture(first_at + 2.0);
        assert_eq!(
            schedule.step(first_at + 4.0, SETTLED),
            ScheduleStep::Capture(2)
        );
        schedule.record_capture(first_at + 4.0);

        // Three captured, none written yet: hold rather than finish.
        assert_eq!(
            schedule.step(first_at + 6.0, SETTLED),
            ScheduleStep::HoldForSaves
        );
        schedule.record_written();
        schedule.record_written();
        assert_eq!(
            schedule.step(first_at + 6.5, SETTLED),
            ScheduleStep::HoldForSaves
        );
        schedule.record_written();
        assert_eq!(schedule.step(first_at + 7.0, SETTLED), ScheduleStep::Finish);
        assert_eq!(schedule.index, 3, "exactly max_frames captures");
        assert!(schedule.status().ok);
    }

    /// A scene that never goes quiet is captured anyway once the start delay
    /// runs out, and the run says it was not settled.
    #[test]
    fn a_busy_scene_is_captured_at_the_start_delay() {
        let mut schedule = schedule_with(&[("SL_VIEWER_SCREENSHOT_DELAY", "25")], true);
        assert_eq!(schedule.step(1.0, BUSY), ScheduleStep::Wait);
        assert_eq!(schedule.step(24.9, BUSY), ScheduleStep::Wait);
        assert_eq!(schedule.step(25.0, BUSY), ScheduleStep::Capture(0));
        assert!(!schedule.settled);
    }

    /// A login that never lands fails the run at the login timeout, capturing
    /// nothing; a grid-less replay run has no login to wait for and captures at
    /// the start delay.
    #[test]
    fn no_region_means_no_frames_unless_there_is_no_grid() {
        let nowhere = SceneReading::default();
        let mut login = schedule_with(&[("SL_VIEWER_LOGIN_TIMEOUT", "60")], true);
        assert_eq!(login.step(59.0, nowhere), ScheduleStep::Wait);
        assert_eq!(login.step(60.0, nowhere), ScheduleStep::Abort);
        assert!(
            login
                .failure
                .as_deref()
                .is_some_and(|reason| reason.contains("login"))
        );
        assert_eq!(login.index, 0);

        let mut replay = schedule_with(&[("SL_VIEWER_SCREENSHOT_DELAY", "5")], false);
        assert_eq!(replay.step(4.0, nowhere), ScheduleStep::Wait);
        assert_eq!(replay.step(5.0, nowhere), ScheduleStep::Capture(0));
    }
}
