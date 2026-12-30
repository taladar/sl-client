//! The viewer camera: **one** main camera entity ([`ViewerCamera`]) driven by a
//! [`CameraMode`] state machine, modelled closely on the reference viewer's
//! `LLAgentCamera`.
//!
//! # One camera, three modes
//!
//! The reference viewer positions a single camera (`LLViewerCamera`) through
//! `LLAgentCamera`; mouselook, third-person and the joystick flycam are *modes*
//! of it, and focus-on-object is third-person with the focus point moved off the
//! avatar. We mirror that: one entity carrying [`ViewerCamera`] (the marker every
//! other system means when it says "the main camera", as distinct from the
//! reflection-probe / mirror / minimap cameras), a [`CameraMode`] resource, and a
//! [`CameraRig`] holding the drivable state. The modes bleed into each other the
//! way they do in Second Life — zoom third-person in past the head and it becomes
//! mouselook; drop into flycam and it keeps the pose it had — which is exactly why
//! one continuous transform, not a camera per mode, is the right model.
//!
//! - **Third person** ([`CameraMode::ThirdPerson`]) orbits a focus point. The
//!   focus is the avatar by default ([`FocusTarget::Avatar`]) but can be a picked
//!   point ([`FocusTarget::Point`], the alt-zoom of `lltoolfocus`). The geometry
//!   reproduces the reference's `CameraOffsetRearView` `(-3, 0, 0.75)` /
//!   `FocusOffsetRearView` `(1, 0, 1)` in the agent's own frame, so a scripted
//!   vehicle camera (`llSetCameraParams`, a later task) composes against the same
//!   numbers it does in the reference.
//! - **Mouselook** ([`CameraMode::Mouselook`]) sits at the avatar's eyes; the
//!   mouse aims and the cursor is captured (by [`crate::input_context`], which
//!   grabs the pointer in this mode and nowhere else).
//! - **Flycam** ([`CameraMode::Flycam`]) is the free 6-DOF spectator camera, the
//!   promotion of the old debug fly-camera. It is what the SpaceNavigator
//!   ([`sl_viewer_spacenav`]) drives, and what the "Stop flycam" button leaves.
//!
//! # Two reference bugs deliberately not reproduced
//!
//! The reference viewer has two long-standing camera glitches this design is
//! immune to *by construction*, and the immunity is worth stating so a later
//! change does not quietly reintroduce them:
//!
//! 1. **Sideways camera after a region crossing.** Third person derives its whole
//!    pose from the live avatar transform every frame, and the flycam is only
//!    *translated* by the origin shift ([`sl_viewer_world_scene::terrain::recenter_terrain`]),
//!    never rotated — so a crossing can never leave the view yawed.
//! 2. **Vehicle camera orbiting the avatar on the arrow keys** after a laggy
//!    crossing. The arrow keys are avatar-movement *actions*
//!    ([`crate::input_action`]) routed only to [`crate::movement`], never to camera
//!    orbit (orbit is a mouse-drag alone), and third person always follows the live
//!    avatar / seat — so the camera cannot end up spinning around a frozen avatar.
//!
//! Reference (Firestorm, read-only): `indra/newview/llagentcamera.cpp/h`
//! (`calcCameraPositionTargetGlobal`, the mode machine, orbit / zoom smoothing),
//! `indra/newview/lltoolfocus.cpp` (alt-zoom), `indra/newview/llviewerjoystick`
//! (the flycam).

use bevy::diagnostic::{Diagnostic, DiagnosticsStore, FrameTimeDiagnosticsPlugin};
use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll, MouseScrollUnit};
use bevy::prelude::*;
use bevy::window::{CursorIcon, PrimaryWindow, SystemCursorIcon};
use sl_viewer_kit::raycast_index::{DynamicColliders, StaticRaycastIndex};

use crate::gpu_pick::{GpuPickResolved, GpuPicker, PickPurpose};
use crate::input_action::{Action, InputMode};
use sl_client_bevy::{RegionHandle, SlIdentity, Vector};
use sl_viewer_kit::coords::{bevy_to_sl_vec, sl_to_bevy_vec};
use sl_viewer_spacenav::{FlycamAxisSettings, SpacenavInput};
use sl_viewer_world_api::AvatarState;
use sl_viewer_world_api::CameraRequest;
use sl_viewer_world_api::InputContext;
use sl_viewer_world_api::TerrainState;
use sl_viewer_world_api::rlv::{RlvCameraControls, RlvExtFacts};

use crate::camera_rlv::{
    RlvDistanceHit, apply_rlv_camera, clamp_camera, focus_shift, origin_orbit, rlv_orbit,
};
use sl_viewer_world_api::{
    AvatarMotion, CameraMode, CameraRig, FrameObject, MAX_DISTANCE, MAX_PITCH,
    MOUSELOOK_CROSS_DISTANCE, SceneOriginShifted, ToggleFlycam, ViewerCamera,
};
use sl_viewer_world_avatar::avatars::{SeatChainQuery, seat_world_transform};

/// The agent-frame focus offset (forward, left, up metres) used only as the
/// **fallback** third-person focus for a placeholder-sphere avatar with no head
/// joint — one metre ahead of and above the anchor. A rigged avatar focuses on its
/// actual head instead ([`third_person_focus`]). It is also the reference's
/// default focus offset, which an RLV focus offset is measured against
/// ([`crate::camera_rlv::focus_shift`]).
pub(crate) const FOCUS_OFFSET: Vec3 = Vec3::new(1.0, 0.0, 1.0);

/// The mouselook eye offsets: `x` is the forward nudge (metres) from the head
/// joint so the view looks out past the face rather than through it; `z` is the
/// fallback head height above the body-root anchor used only for a
/// placeholder-sphere avatar with no head joint.
const MOUSELOOK_EYE_OFFSET: Vec3 = Vec3::new(0.1, 0.0, 1.2);

/// Radians of orbit per pixel of alt-drag mouse motion (azimuth and, under Ctrl,
/// elevation) — kept gentle so a small drag does not whip the camera around.
const MOUSE_SENSITIVITY: f32 = 0.003;

/// Wheel-notch-equivalent zoom per pixel of vertical alt-drag, so an alt-drag up /
/// down zooms the third-person camera in / out at a brisk rate.
const DRAG_ZOOM_RATE: f32 = 0.05;

/// Pixels of a `Pixel`-unit scroll that count as one `Line`-unit notch, so the
/// wheel zoom behaves the same whether the platform reports line or pixel scroll
/// deltas (a pixel-reporting device otherwise gives tiny per-notch deltas that
/// never zoom far enough to cross into mouselook).
const PIXELS_PER_LINE: f32 = 20.0;

/// Radians of yaw/pitch per pixel of mouse motion in mouselook / flycam look —
/// finer than the orbit rate so aiming is steady.
const AIM_SENSITIVITY: f32 = 0.003;

/// The multiplicative zoom step per mouse-wheel notch (scroll in shrinks the
/// distance by this factor), matching the reference's geometric zoom.
const ZOOM_STEP: f32 = 0.9;

/// Base flycam translation speed, metres per second.
const FLYCAM_SPEED: f32 = 10.0;

/// Multiplier applied to [`FLYCAM_SPEED`] while [`Action::Run`] is held.
const FLYCAM_FAST: f32 = 4.0;

/// How much of the remaining gap the smoothed pose closes each frame's worth of a
/// ~0.1 s half-life, so mode transitions glide rather than snap. Applied as
/// `1 - 0.5^(dt / HALF_LIFE)`.
const SMOOTH_HALF_LIFE: f32 = 0.1;

/// Below this squared positional delta (`(0.5 mm)^2`) the smoothed camera pose
/// is treated as settled and `apply_pose` leaves the transform untouched, so a
/// parked camera stops re-writing (and thus `Changed`-marking) its transform
/// every frame — see the write guard in `apply_pose`.
const CAMERA_SETTLE_POS_EPSILON_SQ: f32 = 0.000_000_25;

/// The rotational companion to [`CAMERA_SETTLE_POS_EPSILON_SQ`] (radians,
/// ~0.017°): below this the settled camera's transform is left untouched.
const CAMERA_SETTLE_ROT_EPSILON: f32 = 0.000_3;

/// The mouselook eye's smoothing half-life (seconds) — short, so the first-person
/// aim stays responsive, but enough to filter out the animated head joint's
/// per-frame vibration (the idle-animation micro-motion that otherwise shakes the
/// whole view).
const MOUSELOOK_EYE_HALF_LIFE: f32 = 0.06;

/// The clearance kept between the third-person camera and an obstruction it would
/// otherwise clip through, so the pulled-in camera sits just short of the wall.
const COLLISION_PADDING: f32 = 0.2;

/// How far above the ground under it the third-person eye stays at the least,
/// metres: the reference's `getCameraMinOffGround` outside mouselook.
const CAMERA_MIN_OFF_GROUND: f32 = 0.5;

/// The user-tunable camera parameters, refreshed every frame from the typed
/// settings store by the camera & movement preferences tab
/// (`sl_viewer_preferences::preferences_camera_move`). The defaults reproduce the module
/// constants exactly, so a run without a settings store (the gallery, headless
/// tests) behaves as it always did.
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct CameraTuning {
    /// Multiplier on the third-person orbit distance — the reference's
    /// `CameraOffsetScale`, scaling how far the camera sits from the avatar
    /// without changing the orbit angles.
    pub offset_scale: f32,
    /// The camera-pose smoothing half-life (seconds) `apply_pose` eases with;
    /// `0` snaps. Replaces the fixed `SMOOTH_HALF_LIFE`.
    pub smoothing_half_life: f32,
    /// The farthest the third-person camera zooms from the avatar (metres) —
    /// the reference's `MAX_CAMERA_DISTANCE_FROM_AGENT`, replacing the fixed
    /// `MAX_DISTANCE`.
    pub max_distance: f32,
    /// When set, the mouse wheel no longer zooms the third-person camera (the
    /// reference's `FSDisableMouseWheelCameraZoom`); alt-drag zoom still works.
    pub wheel_zoom_disabled: bool,
    /// Radians of mouselook yaw / pitch per pixel of mouse motion — the
    /// reference's `MouseSensitivity` mapped to our units, replacing the fixed
    /// `AIM_SENSITIVITY` for mouselook (the flycam right-drag keeps the
    /// constant).
    pub mouselook_sensitivity_rad_per_px: f32,
    /// Invert the mouselook pitch axis (mouse up looks down) — the reference's
    /// `InvertMouse`. Applies to mouselook only, as the reference does.
    pub invert_mouse_y: bool,
    /// Whether the third-person camera goes up and down with the avatar's
    /// hover height — the reference's `HoverHeightAffectsCamera`. Off, the
    /// view stays where it is while the avatar is raised.
    pub hover_affects_camera: bool,
}

impl Default for CameraTuning {
    /// Today's constants — the out-of-the-box behaviour is unchanged.
    fn default() -> Self {
        Self {
            offset_scale: 1.0,
            smoothing_half_life: SMOOTH_HALF_LIFE,
            max_distance: MAX_DISTANCE,
            wheel_zoom_disabled: false,
            mouselook_sensitivity_rad_per_px: AIM_SENSITIVITY,
            invert_mouse_y: false,
            hover_affects_camera: false,
        }
    }
}

/// Which of the camera's own axes an [auto-rotation](CameraSpin) spins about.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum SpinAxis {
    /// About the vertical (Bevy `+Y`) axis — pans left/right.
    #[default]
    Yaw,
    /// About the camera's local right axis — tilts up/down (clamped to
    /// `±MAX_PITCH`).
    Pitch,
    /// About the camera's local forward axis — rolls the horizon.
    Roll,
}

/// A debug affordance: auto-rotate the flycam at a fixed rate for unattended
/// screenshot pans. Inserted from `--camera-spin` / `--camera-spin-axis`; a zero
/// [`rate`](Self::rate) disables it.
#[derive(Debug, Resource, Default)]
pub struct CameraSpin {
    /// Radians per second to auto-rotate; `0.0` disables the spin.
    pub rate: f32,
    /// Which of the camera's axes the spin rotates about.
    pub axis: SpinAxis,
}

/// A debug affordance: place the camera at an absolute flycam pose on startup
/// (from `--camera-position` / `--camera-look-at`) so an unattended capture frames
/// a fixed viewpoint. A `None` [`position`](Self::position) keeps the default
/// third-person follow.
#[derive(Debug, Resource, Default)]
pub struct CameraStart {
    /// The absolute Bevy-space camera position, or `None` to follow the agent.
    pub position: Option<Vec3>,
    /// The Bevy-space look direction (un-normalised is fine), or `None` to keep
    /// the default forward aim.
    pub look: Option<Vec3>,
    /// Where the third-person orbit starts (the default rear view when empty).
    pub orbit: sl_viewer_world_api::OrbitSeed,
}

/// What the third-person camera orbits around.
///
/// The alt-zoom focus tool (`lltoolfocus`) moves this off the avatar onto a picked
/// object; a vehicle would move it onto the seat. Defaults to the avatar.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq)]
pub enum FocusTarget {
    /// The agent's own avatar (rear-view follow).
    #[default]
    Avatar,
    /// A fixed world point (the alt-click focus of `lltoolfocus`).
    Point(Vec3),
}

/// A debug affordance (env `SL_VIEWER_CAMERA_DUMP`): log the current camera pose and the
/// smoothed frame rate once a second. The pose is emitted as a ready-to-paste
/// `--camera-position X,Y,Z --camera-look-at X,Y,Z`, so an operator can fly to a chosen
/// viewpoint (e.g. framing a particle fountain for a repeatable benchmark or screenshot)
/// and then pin that exact pose on later runs — the pose the CLI wants is not otherwise
/// shown anywhere. Coordinates are emitted in Second Life region-local space (Z-up
/// metres), the same convention `--camera-position` parses; the FPS lets an A/B benchmark
/// be read straight from the log rather than off the status bar.
///
/// Off by default, throttled to 1 Hz, and a plain main-world read, so it does not perturb
/// render-world timing.
pub(crate) fn dump_camera_pose(
    time: Res<Time>,
    diagnostics: Res<DiagnosticsStore>,
    camera: Query<&GlobalTransform, With<ViewerCamera>>,
    mut enabled: Local<Option<bool>>,
    mut timer: Local<f32>,
) {
    let on = *enabled.get_or_insert_with(|| std::env::var_os("SL_VIEWER_CAMERA_DUMP").is_some());
    if !on {
        return;
    }
    *timer += time.delta_secs();
    if *timer < 1.0 {
        return;
    }
    *timer = 0.0;
    let Ok(global) = camera.single() else {
        return;
    };
    let pos = global.translation();
    // A point ten metres down the view ray; `--camera-look-at` only needs a point on the
    // ray, so the exact distance is irrelevant.
    let forward = global.forward();
    let look = Vec3::new(
        pos.x + forward.x * 10.0,
        pos.y + forward.y * 10.0,
        pos.z + forward.z * 10.0,
    );
    let sl_pos = bevy_to_sl_vec(pos);
    let sl_look = bevy_to_sl_vec(look);
    let fps = diagnostics
        .get(&FrameTimeDiagnosticsPlugin::FPS)
        .and_then(Diagnostic::smoothed)
        .unwrap_or(0.0);
    info!(
        "benchmark: fps={fps:.1} --camera-position {:.2},{:.2},{:.2} --camera-look-at {:.2},{:.2},{:.2}",
        sl_pos.x, sl_pos.y, sl_pos.z, sl_look.x, sl_look.y, sl_look.z,
    );
}

/// The feathering state of the SpaceNavigator flycam: the per-axis smoothed
/// per-frame delta (`sDelta` in the reference `moveFlycam`), in flycam-function
/// order `[forward, strafe, up, roll, pitch, yaw]`. Each frame it eases toward the
/// dead-zoned, scaled input and is then applied to the camera, so the flycam ramps
/// up and down rather than snapping.
#[derive(Resource, Debug, Clone, Copy, Default)]
pub(crate) struct FlycamSmoothing {
    /// The smoothed per-frame deltas in flycam-function order.
    delta: [f32; 6],
}

/// The avatar heading the camera aims at in mouselook, published for
/// [`crate::movement`] so the body faces where the mouse looks.
#[derive(Resource, Debug, Clone, Copy, Default)]
pub(crate) struct CameraAim {
    /// The Second Life heading (yaw about the SL up axis, radians) the mouselook
    /// camera is pointed along; the avatar body follows it while in mouselook.
    pub(crate) sl_yaw: f32,
    /// Whether the camera is in mouselook this frame.
    pub(crate) mouselook: bool,
}

/// Component-wise vector add (`a + b`), avoiding the glam `+` operator the
/// workspace `arithmetic_side_effects` lint trips on.
pub(crate) const fn vadd(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x + b.x, a.y + b.y, a.z + b.z)
}

/// Component-wise vector subtract (`a - b`).
pub(crate) const fn vsub(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x - b.x, a.y - b.y, a.z - b.z)
}

/// Component-wise vector scale (`v * s`).
pub(crate) const fn vscale(v: Vec3, s: f32) -> Vec3 {
    Vec3::new(v.x * s, v.y * s, v.z * s)
}

/// Linear interpolation from `a` to `b` by `t`.
const fn vlerp(a: Vec3, b: Vec3, t: f32) -> Vec3 {
    vadd(a, vscale(vsub(b, a), t))
}

/// The avatar's flattened Bevy-space facing (horizontal forward) from its Second
/// Life heading `sl_yaw`. A Second Life avatar faces its region `+X` turned by the
/// heading; the axis map `(x, y, z) -> (x, z, -y)` carries that into Bevy.
pub(crate) fn facing_from_yaw(sl_yaw: f32) -> Vec3 {
    let (sin, cos) = sl_yaw.sin_cos();
    sl_to_bevy_vec(&Vector {
        x: cos,
        y: sin,
        z: 0.0,
    })
}

/// The third-person eye (Bevy world) given the focus point, the avatar's flattened
/// facing, and the orbit state — the camera sits `distance` back along the rear
/// direction (dead-behind `-flat` rotated by `azimuth` about vertical and tilted up
/// by `elevation`). Pure, so the reference rear-view offset is unit-testable.
pub(crate) fn third_person_eye(
    focus: Vec3,
    facing: Vec3,
    azimuth: f32,
    elevation: f32,
    distance: f32,
) -> Vec3 {
    let flat = flatten(facing);
    let behind = Quat::from_rotation_y(azimuth).mul_vec3(vscale(flat, -1.0));
    let (sin_elev, cos_elev) = elevation.sin_cos();
    let dir = vadd(vscale(behind, cos_elev), Vec3::new(0.0, sin_elev, 0.0));
    vadd(focus, vscale(dir, distance))
}

/// The third-person **focus point**: the avatar's head (so orbit and zoom pivot on
/// the back of the head, as the reference does), or a head-height offset above the
/// body-root `anchor` when no head joint is available (a placeholder sphere).
fn third_person_focus(head: Option<Vec3>, anchor: Vec3, facing: Vec3) -> Vec3 {
    match head {
        Some(head) => head,
        None => {
            let flat = flatten(facing);
            vadd(
                anchor,
                vadd(
                    vscale(flat, FOCUS_OFFSET.x),
                    Vec3::new(0.0, FOCUS_OFFSET.z, 0.0),
                ),
            )
        }
    }
}

/// `focus` as if the avatar had no hover height: lowered by the `hover` it is
/// drawn raised by, unless the user has the camera follow it (`follows`). The
/// reference takes it out of the camera's base
/// (`LLAgentCamera::getAvatarRootPosition`).
fn without_hover(focus: Vec3, hover: f32, follows: bool) -> Vec3 {
    if follows {
        focus
    } else {
        vadd(focus, Vec3::new(0.0, -hover, 0.0))
    }
}

/// Flatten a direction onto the horizontal plane and normalise it, falling back to
/// Bevy `-Z` (north-ish) for a straight-up/down input so the camera never loses
/// its heading.
pub(crate) fn flatten(direction: Vec3) -> Vec3 {
    Vec3::new(direction.x, 0.0, direction.z)
        .try_normalize()
        .unwrap_or(Vec3::NEG_Z)
}

/// The wheel scroll in `Line`-unit notches, normalising a pixel-unit scroll (a
/// touchpad / high-resolution wheel) so the zoom behaves the same on any platform.
fn scroll_notches(wheel: &AccumulatedMouseScroll) -> f32 {
    match wheel.unit {
        MouseScrollUnit::Pixel => wheel.delta.y / PIXELS_PER_LINE,
        // `Line` (and any future unit) is already in notches.
        _other => wheel.delta.y,
    }
}

/// Publish the 3D view's aspect ratio for RLV's `@getdebug_aspectratio`
/// (`RlvExtGetSet::onGetPseudoDebug`, which divides the reference's world-view
/// width by its height).
///
/// The camera owns this because the camera owns the view: the answer is the
/// shape of what is being rendered, not of the window chrome around it. Here
/// the 3D view *is* the window — the UI is drawn over it rather than beside it
/// — so the window's own ratio is the world view's.
fn publish_view_aspect_ratio(
    windows: Query<&Window, With<PrimaryWindow>>,
    mut facts: ResMut<RlvExtFacts>,
) {
    let ratio = windows.iter().next().and_then(|window| {
        let (width, height) = (window.width(), window.height());
        (height > 0.0).then_some(width / height)
    });
    if facts.aspect_ratio != ratio {
        facts.aspect_ratio = ratio;
    }
}

/// The camera plugin: the mode machine, the per-mode drivers, and the final pose.
#[derive(Debug, Clone, Copy, Default)]
pub struct CameraPlugin;

impl Plugin for CameraPlugin {
    /// Wire the camera systems. `sync_input_mode` runs in `PreUpdate` so the action
    /// map's profile matches this frame's mode; the drivers and `position_camera`
    /// run in `Update`, in order, so every `.after(position_camera)` consumer (sky,
    /// water, particles, interest reporting) reads the finished pose.
    fn build(&self, app: &mut App) {
        app.init_resource::<CameraMode>()
            .init_resource::<FocusTarget>()
            .init_resource::<CameraAim>()
            .init_resource::<CameraTuning>()
            .init_resource::<FlycamSmoothing>()
            .init_resource::<FramedObject>()
            // The focus pick asks the picker and reads its answers. The picker's
            // own plugin registers the same two; a host without one gets a click
            // that is never answered and so changes nothing.
            .init_resource::<AwaitedFocusPick>()
            .init_resource::<GpuPicker>()
            .add_message::<GpuPickResolved>()
            // The auto-spin is this module's own resource, and the viewer's
            // `--camera-spin` only ever *overrides* it: without this, a host that
            // does not set the debug option at all leaves `drive_flycam` with a
            // missing `Res<CameraSpin>`, which is a parameter-validation panic the
            // first frame the flycam runs.
            .init_resource::<CameraSpin>()
            // The 6-DOF device state and its flycam sensitivities are published by
            // `SpacenavPlugin`, which a host may legitimately leave out (no device
            // support compiled in, a fixture world that must not be steered by
            // whatever puck is plugged in). Their defaults are exactly "no device
            // attached, reference sensitivities", so the camera declares the reads
            // it makes rather than requiring that plugin: `init_resource` is
            // idempotent, so where `SpacenavPlugin` *is* present it still owns them.
            .init_resource::<SpacenavInput>()
            .init_resource::<FlycamAxisSettings>()
            // The out-of-world way into and out of flycam (the menu entry and its
            // accelerator). Registered here, with the system that reads it, so a
            // host that mounts the camera gets the request channel with it.
            .add_message::<ToggleFlycam>()
            .add_message::<FrameObject>()
            .add_message::<SceneOriginShifted>()
            // RLV's requests and the clamp the zoom reads back; the RLV layer
            // writes the requests and owns `RlvCameraControls`, which a host
            // without it simply lacks.
            .add_message::<CameraRequest>()
            .init_resource::<RlvDistanceHit>()
            .add_systems(PreUpdate, sync_input_mode)
            .add_systems(
                Update,
                (
                    // First, so that everything below works in the new frame.
                    shift_focus_with_origin,
                    switch_camera_mode,
                    reset_camera_view,
                    // After the user's own switches, so RLV has the last word
                    // on the mode and the focus this frame.
                    apply_rlv_camera,
                    // Ungated: its movement-resets-focus branch applies in every
                    // mode, and it has to see every change of mode or focus that
                    // makes an awaited pick out of date. Before the orbit, so
                    // that the drag a click starts is held from the click's own
                    // frame, and turns around the new focus from the frame its
                    // answer arrives.
                    focus_on_object,
                    // Each mode driver runs only in its own mode (the internal
                    // early-returns keep the `context.is_world()` half of the
                    // gate).
                    orbit_third_person
                        .run_if(resource_equals(CameraMode::ThirdPerson))
                        .in_set(sl_viewer_world_api::WorldPhase::CameraOrbited),
                    aim_look.run_if(resource_equals(CameraMode::Mouselook)),
                    frame_object,
                    log_focus_changes.after(frame_object).after(focus_on_object),
                    // The flycam writes the camera `Transform` itself rather
                    // than through `position_camera`, so it needs the same
                    // stand-aside while a 360 capture owns the pose.
                    drive_flycam
                        .run_if(resource_equals(CameraMode::Flycam))
                        .run_if(not(resource_exists::<crate::panorama::CameraBorrowed>)),
                    // Not while a 360 capture owns the camera: a panorama's six
                    // faces are rotations about a fixed eye point, and a driver
                    // that kept writing the follow pose would overwrite each
                    // face the frame after it was framed. The capture writes the
                    // pose inside this same set, so everything that follows the
                    // viewpoint still reads a settled one.
                    position_camera
                        .in_set(sl_viewer_world_api::WorldPhase::CameraPositioned)
                        .run_if(not(resource_exists::<crate::panorama::CameraBorrowed>)),
                )
                    .chain()
                    // Run after the avatar dead-reckoner so `position_camera` reads
                    // the anchor's Transform *after* this frame's motion is applied —
                    // otherwise the follow trails the avatar by a frame (metres, at
                    // fly speed). `drive_avatar_motion` is itself after the avatar
                    // object update, so the anchor is fully current here.
                    .after(crate::physics::drive_avatar_motion)
                    // The origin shift moves the camera, and the focus point has
                    // to follow in the same frame or the view jumps for one.
                    .after(sl_viewer_world_scene::terrain::recenter_terrain),
            )
            .init_resource::<RlvExtFacts>()
            .add_systems(Update, (update_camera_cursor, publish_view_aspect_ratio));
        if std::env::var_os("SL_VIEWER_CAMERA_DUMP").is_some() {
            // Log the camera pose as a ready-to-paste `--camera-position` /
            // `--camera-look-at` for repeatable framing. Registered here rather
            // than by the viewer: which system the dump must follow is this
            // module's business.
            app.add_systems(
                Update,
                dump_camera_pose.after(sl_viewer_world_api::WorldPhase::CameraPositioned),
            );
        }
    }
}

/// Derive the action-map `InputMode` from the [`CameraMode`], so a key resolves
/// against the profile that matches the camera.
pub(crate) fn sync_input_mode(mode: Res<CameraMode>, mut input_mode: ResMut<InputMode>) {
    let next = match *mode {
        CameraMode::Mouselook => InputMode::Mouselook,
        CameraMode::ThirdPerson => InputMode::ThirdPerson,
        CameraMode::Flycam => InputMode::Flycam,
    };
    if *input_mode != next {
        *input_mode = next;
    }
}

/// Handle the mode-toggle actions and the seamless zoom-through transitions, and
/// enter / leave flycam on the 6-DOF device's button or a [`ToggleFlycam`]
/// request.
///
/// Toggling seeds the rig so the new mode picks up where the old one left off — a
/// dropped-into flycam keeps the current aim, and leaving mouselook restores an
/// orbit just outside the head — which is what makes the transitions
/// ([`position_camera`]'s smoothing does the visual glide) seamless.
///
/// **Every mode change here is logged with the input that caused it**
/// (viewer-wasd-moves-flycam-in-world). Which mode the camera is in decides what
/// the whole WASD cluster means — the avatar in third person and mouselook, the
/// camera in flycam ([`crate::input_action`]) — so a mode entered by a stray
/// press of a 6-DOF puck's button reads as "my movement keys started flying the
/// camera", with nothing in the log to say otherwise. That is the report this
/// logging answers.
pub(crate) fn switch_camera_mode(
    actions: Res<ButtonInput<Action>>,
    spacenav: Res<SpacenavInput>,
    mut requests: MessageReader<ToggleFlycam>,
    rlv: Option<Res<RlvCameraControls>>,
    mut mode: ResMut<CameraMode>,
    mut focus: ResMut<FocusTarget>,
    mut cameras: Query<(&Transform, &mut CameraRig), With<ViewerCamera>>,
) {
    // Drain the requests whatever happens, so one queued while there was no camera
    // does not fire late, on a frame the user did not ask for.
    let requested = requests.read().count() > 0;
    let Ok((transform, mut rig)) = cameras.single_mut() else {
        return;
    };

    // Mouselook toggle: into mouselook seeds the aim from the current forward;
    // out of it drops to a third-person orbit just outside the head.
    if actions.just_pressed(Action::ToggleMouselook) {
        match *mode {
            CameraMode::Mouselook => {
                leave_for_third_person(&mut mode, &mut focus, &mut rig, "mouselook key");
            }
            // RLV may forbid mouselook (`changeCameraToMouselook` asks
            // `canChangeToMouselook`); the key then does nothing.
            CameraMode::ThirdPerson | CameraMode::Flycam
                if rlv
                    .as_deref()
                    .is_some_and(|rlv| rlv.limits.mouselook_blocked) =>
            {
                info!("camera: RLV blocks mouselook; the mouselook key is refused");
            }
            CameraMode::ThirdPerson | CameraMode::Flycam => {
                rig.aim_along(transform.forward().as_vec3());
                let previous = *mode;
                *mode = CameraMode::Mouselook;
                info!("camera: {previous:?} → mouselook (mouselook key)");
            }
        }
    }

    // Flycam toggle: into flycam keeps the current pose (the entity transform is
    // already the eye; seed the aim from the forward); out of it returns to
    // third-person. The `ToggleFlycam` action, a [`ToggleFlycam`] request (the
    // menu entry and its accelerator) and the SpaceNavigator's **first button** all
    // toggle it — matching the reference, where the joystick's flycam button and
    // View ▸ Joystick Flycam are the same switch from either side.
    let cause = if actions.just_pressed(Action::ToggleFlycam) {
        Some("flycam key")
    } else if requested {
        Some("Joystick Flycam menu entry")
    } else if spacenav.toggle_flycam {
        Some("6-DOF device button")
    } else {
        None
    };
    if let Some(cause) = cause {
        toggle_flycam(&mut mode, &mut focus, &mut rig, transform, cause);
    }
}

/// Enter or leave flycam, seeding the aim from the current forward so the pose is
/// continuous across the switch. `cause` names the input that asked, for the log
/// line the switch leaves behind.
fn toggle_flycam(
    mode: &mut CameraMode,
    focus: &mut FocusTarget,
    rig: &mut CameraRig,
    transform: &Transform,
    cause: &str,
) {
    match *mode {
        CameraMode::Flycam => {
            *mode = CameraMode::ThirdPerson;
            *focus = FocusTarget::Avatar;
            // Leaving flycam **warps** to the third-person view rather than gliding
            // back, matching the reference (the flycam pose and the follow pose are
            // unrelated, so an interpolation between them just flies through the
            // scene).
            rig.resnap();
            info!("camera: flycam → third person ({cause}); the movement keys walk the avatar");
        }
        CameraMode::Mouselook | CameraMode::ThirdPerson => {
            rig.aim_along(transform.forward().as_vec3());
            let previous = *mode;
            *mode = CameraMode::Flycam;
            info!("camera: {previous:?} → flycam ({cause}); the movement keys now fly the camera");
        }
    }
}

/// Reset the camera to the default third-person rear view on `Escape` in the
/// world — the reference's "reset camera" (`Escape` recentres behind the avatar).
///
/// Returns from mouselook / flycam, re-centres the focus on the avatar and resets
/// the orbit; the smoothing then glides the view back rather than snapping. Only
/// in the world context — a focused UI's `Escape` releases focus
/// ([`crate::input_context`]) instead, and quit is now `Ctrl+Q` — the accelerator
/// drawn against Avatar ▸ Quit — so `Escape` is free to mean this.
pub(crate) fn reset_camera_view(
    keyboard: Res<ButtonInput<KeyCode>>,
    context: Res<InputContext>,
    mut mode: ResMut<CameraMode>,
    mut focus: ResMut<FocusTarget>,
    mut cameras: Query<&mut CameraRig, With<ViewerCamera>>,
) {
    if !context.is_world() || !keyboard.just_pressed(KeyCode::Escape) {
        return;
    }
    if let Ok(mut rig) = cameras.single_mut() {
        reset_view(&mut mode, &mut focus, &mut rig, "Escape");
    } else {
        *mode = CameraMode::ThirdPerson;
        *focus = FocusTarget::Avatar;
    }
}

/// Reset the camera to the default third-person rear view
/// (`handle_reset_view`): what `Escape` does, and what RLV's `@setcam_unlock`
/// and `@setcam_mode=force` ask for. `cause` names the asker in the log line.
pub(crate) fn reset_view(
    mode: &mut CameraMode,
    focus: &mut FocusTarget,
    rig: &mut CameraRig,
    cause: &str,
) {
    let was_flycam = *mode == CameraMode::Flycam;
    *mode = CameraMode::ThirdPerson;
    *focus = FocusTarget::Avatar;
    rig.reset_orbit();
    if was_flycam {
        // Leaving flycam **warps**, exactly as [`toggle_flycam`] and
        // `sit_camera::clear_sit_camera_on_stand` do: the flycam pose and the
        // rear-view follow pose are unrelated, so easing between them flies the
        // camera through the scene. Leaving mouselook (or resetting the orbit
        // while already in third person) deliberately keeps gliding — those
        // poses *are* related, and the glide is the seamless transition.
        rig.resnap();
        info!(
            "camera: flycam → third person ({cause} reset); the movement keys walk the avatar again"
        );
    } else {
        info!("camera: reset to third-person rear view ({cause})");
    }
}

/// Leave mouselook or flycam for the third-person follow: from mouselook an
/// orbit just outside the head, from flycam a warp, the focus back on the
/// avatar either way. `cause` names the asker in the log line.
pub(crate) fn leave_for_third_person(
    mode: &mut CameraMode,
    focus: &mut FocusTarget,
    rig: &mut CameraRig,
    cause: &str,
) {
    if *mode == CameraMode::Flycam {
        rig.resnap();
    }
    rig.distance = rig.distance.max(MOUSELOOK_CROSS_DISTANCE);
    info!("camera: {:?} → third person ({cause})", *mode);
    *mode = CameraMode::ThirdPerson;
    *focus = FocusTarget::Avatar;
}

/// Swap the mouse cursor to signal the third-person camera gesture the modifiers
/// arm, before the click — matching the reference: **Alt** shows the zoom cursor,
/// **Ctrl+Alt** the orbit cursor, and anything else the default arrow.
///
/// Only in third person with a free cursor; mouselook captures the cursor and
/// flycam does not use the modifiers, so both keep the default.
pub fn update_camera_cursor(
    mode: Res<CameraMode>,
    context: Res<InputContext>,
    keyboard: Res<ButtonInput<KeyCode>>,
    windows: Query<Entity, With<PrimaryWindow>>,
    mut last: Local<Option<SystemCursorIcon>>,
    mut commands: Commands,
) {
    let alt = keyboard.pressed(KeyCode::AltLeft) || keyboard.pressed(KeyCode::AltRight);
    let ctrl = keyboard.pressed(KeyCode::ControlLeft) || keyboard.pressed(KeyCode::ControlRight);
    let desired = if *mode == CameraMode::ThirdPerson && context.is_world() && alt {
        if ctrl {
            // The orbit gesture — a grab/hand cursor, clearly distinct from the zoom
            // magnifier.
            SystemCursorIcon::Grab
        } else {
            SystemCursorIcon::ZoomIn
        }
    } else {
        SystemCursorIcon::Default
    };
    // Only write when the icon actually changes, so this is idle most frames.
    if *last == Some(desired) {
        return;
    }
    *last = Some(desired);
    if let Ok(entity) = windows.single() {
        commands.entity(entity).insert(CursorIcon::System(desired));
    }
}

/// The raw input every camera control reads, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the focus context that gates
/// world input, the modifier keys, the mouse buttons / motion / wheel, and the
/// movement actions that return the focus to the avatar.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub(crate) struct CameraInput<'w> {
    /// Where keyboard / mouse input is going this frame.
    context: Res<'w, InputContext>,
    /// The modifier keys (`Alt` orbits, `Ctrl` switches zoom for elevation).
    keyboard: Res<'w, ButtonInput<KeyCode>>,
    /// The mouse buttons.
    buttons: Res<'w, ButtonInput<MouseButton>>,
    /// The bound movement actions.
    actions: Res<'w, ButtonInput<Action>>,
    /// This frame's accumulated mouse motion.
    motion: Res<'w, AccumulatedMouseMotion>,
    /// This frame's accumulated wheel scroll.
    wheel: Res<'w, AccumulatedMouseScroll>,
}

impl CameraInput<'_> {
    /// Whether input is going to the world rather than a focused UI widget.
    fn is_world(&self) -> bool {
        self.context.is_world()
    }

    /// Whether either `Alt` is held — the modifier that turns a left-drag into an
    /// orbit and a left-click into a focus pick.
    fn alt(&self) -> bool {
        self.keyboard.pressed(KeyCode::AltLeft) || self.keyboard.pressed(KeyCode::AltRight)
    }

    /// Whether either `Ctrl` is held.
    fn ctrl(&self) -> bool {
        self.keyboard.pressed(KeyCode::ControlLeft) || self.keyboard.pressed(KeyCode::ControlRight)
    }

    /// This frame's wheel scroll in notches ([`scroll_notches`]).
    fn scroll(&self) -> f32 {
        scroll_notches(&self.wheel)
    }

    /// Whether any avatar-movement action is held — what returns the camera focus
    /// to the avatar.
    fn moving(&self) -> bool {
        self.actions.pressed(Action::MoveForward)
            || self.actions.pressed(Action::MoveBackward)
            || self.actions.pressed(Action::MoveLeft)
            || self.actions.pressed(Action::MoveRight)
    }
}

/// What says whether the pointer is over a blocking UI panel, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam) — the wheel scrolls such a
/// panel rather than zooming the camera.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub(crate) struct UiHover<'w, 's> {
    /// What the pointer is over this frame.
    hover_map: Res<'w, bevy::picking::hover::HoverMap>,
    /// Which of those entities are pickable.
    pickables: Query<'w, 's, &'static Pickable>,
    /// Their computed sizes, for the hit test.
    node_sizes: Query<'w, 's, &'static ComputedNode>,
}

impl UiHover<'_, '_> {
    /// Whether the pointer is over a UI panel that takes the wheel for itself.
    fn over_blocking_ui(&self) -> bool {
        sl_viewer_world_api::pointer_over_blocking_ui(
            &self.hover_map,
            &self.pickables,
            &self.node_sizes,
        )
    }
}

/// The flycam's 6-DOF axis state, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the device's raw axes, the
/// dead-zone / scale / feathering settings applied to them, the auto-spin, and
/// the smoothed per-frame delta the feathering accumulates into.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub(crate) struct FlycamAxes<'w> {
    /// The SpaceNavigator's raw axes.
    spacenav: Res<'w, SpacenavInput>,
    /// The dead zone / scale / feathering applied to them.
    settings: Res<'w, FlycamAxisSettings>,
    /// The `--camera-spin` auto-rotation.
    spin: Res<'w, CameraSpin>,
    /// The feathered per-frame delta that actually drives the camera.
    smoothing: ResMut<'w, FlycamSmoothing>,
}

/// Third-person camera control from the mouse, matching Second Life:
///
/// - **Alt + left-drag** orbits — horizontal motion swings the azimuth, vertical
///   motion **zooms** in / out.
/// - **Ctrl + Alt + left-drag** orbits — horizontal is still azimuth, but vertical
///   is the **elevation** (over / under) instead of zoom.
/// - The **wheel** always zooms, and zooming in past [`MOUSELOOK_CROSS_DISTANCE`]
///   crosses into mouselook.
///
/// The camera orbits only under `Alt` (a plain left-click is a *touch*, handled by
/// `crate::hud_pick`) and never on the arrow keys — so a vehicle's arrow-key
/// steering can never be mistaken for a camera orbit (reference bug #2 in the
/// module docs). The alt-drag focus point is set by `focus_on_object`, and
/// until its pick is answered the drag does nothing, as in the reference
/// (`LLToolCamera`'s `mValidClickPoint`): it would turn around the old focus.
pub(crate) fn orbit_third_person(
    mut mode: ResMut<CameraMode>,
    focus: Res<FocusTarget>,
    awaited: Res<AwaitedFocusPick>,
    limits: (
        Res<CameraTuning>,
        Option<Res<RlvCameraControls>>,
        Res<RlvDistanceHit>,
    ),
    input: CameraInput,
    hover: UiHover,
    mut cameras: Query<&mut CameraRig, With<ViewerCamera>>,
) {
    // The user's tuning, and what RLV holds the zoom to.
    let (tuning, controls, hit) = limits;
    let mouselook_blocked = controls.is_some_and(|controls| controls.limits.mouselook_blocked);
    // A wheel scroll over a blocking UI panel (a floater's scrolling list) scrolls
    // that panel, not the camera — `InputContext` is focus-based, so hovering a
    // list does not leave the world context, and without this the wheel would
    // both scroll the list and zoom the camera. The wheel-zoom preference gates
    // only the wheel: an alt-drag zoom still works with it off.
    let over_ui = hover.over_blocking_ui();
    let scroll = if over_ui || tuning.wheel_zoom_disabled {
        0.0
    } else {
        input.scroll()
    };
    if *mode != CameraMode::ThirdPerson || !input.is_world() {
        return;
    }
    let Ok(mut rig) = cameras.single_mut() else {
        return;
    };
    let alt = input.alt();
    let ctrl = input.ctrl();
    // Only an Alt-held left-drag orbits; otherwise the mouse motion is left alone.
    let drag = if alt && input.buttons.pressed(MouseButton::Left) && awaited.pick.is_none() {
        input.motion.delta
    } else {
        Vec2::ZERO
    };

    let azimuth_delta = drag.x * MOUSE_SENSITIVITY;
    // Vertical drag is elevation while Ctrl is held, else zoom (up = closer). The
    // wheel always adds to the zoom.
    let elevation_delta = if ctrl {
        drag.y * MOUSE_SENSITIVITY
    } else {
        0.0
    };
    let zoom_in = scroll + if ctrl { 0.0 } else { -drag.y * DRAG_ZOOM_RATE };
    // A zoom pushing further against an RLV distance clamp the camera already
    // met is refused (`allowFocusOffsetChange`): the clamp holds the eye, so the
    // zoom would only wind up distance the user then has to unwind.
    let zoom_in = if hit.refuses_zoom(zoom_in) {
        0.0
    } else {
        zoom_in
    };

    match *focus {
        // Rear-view orbit around the avatar: the orbit is avatar-relative
        // (azimuth / elevation / distance), so it follows the heading.
        FocusTarget::Avatar => {
            rig.azimuth += azimuth_delta;
            rig.elevation = (rig.elevation + elevation_delta).clamp(-MAX_PITCH, MAX_PITCH);
            if zoom_in != 0.0 {
                let next = rig.distance * ZOOM_STEP.powf(zoom_in);
                // Under RLV's mouselook block the zoom stops at the minimum
                // instead of going through it.
                if zoom_in > 0.0 && next < MOUSELOOK_CROSS_DISTANCE && !mouselook_blocked {
                    // A zoom-in that would cross the minimum distance steps into
                    // mouselook — seeding the aim from the current view direction so
                    // the transition is continuous.
                    let forward = vsub(rig.smoothed_focus, rig.smoothed_eye);
                    rig.aim_along(forward);
                    *mode = CameraMode::Mouselook;
                    // Logged like the keyed transitions
                    // (viewer-wasd-moves-flycam-in-world): a zoom that carries on
                    // past the minimum distance changes what the movement keys
                    // mean, and a scroll wheel is an easy thing to do by accident.
                    info!("camera: third person → mouselook (zoomed through the minimum distance)");
                } else {
                    rig.distance = next.clamp(MOUSELOOK_CROSS_DISTANCE, tuning.max_distance);
                }
            }
        }
        // Focus on a point: orbit / zoom the fixed world offset around the point,
        // so the object stays put and the camera swings around it.
        FocusTarget::Point(_point) => {
            if azimuth_delta != 0.0 || elevation_delta != 0.0 {
                rig.point_offset = orbit_offset(rig.point_offset, azimuth_delta, elevation_delta);
                // An orbit swings about world up; a media zoom's roll would
                // tumble with it.
                rig.point_up = None;
            }
            if zoom_in != 0.0 {
                let factor = ZOOM_STEP.powf(zoom_in);
                let length = rig.point_offset.length();
                if length > 1.0e-4 {
                    let next =
                        (length * factor).clamp(MOUSELOOK_CROSS_DISTANCE, tuning.max_distance);
                    rig.point_offset = vscale(rig.point_offset, next / length);
                }
            }
        }
    }
}

/// Orbit a world-space camera offset around the focus: `azimuth` yaws it about
/// vertical, `elevation` tilts it about the horizontal axis perpendicular to the
/// offset — pivoting the camera around the focus point without changing its
/// distance.
fn orbit_offset(offset: Vec3, azimuth: f32, elevation: f32) -> Vec3 {
    let yawed = Quat::from_rotation_y(azimuth).mul_vec3(offset);
    if elevation == 0.0 {
        return yawed;
    }
    // The horizontal axis to tilt about: perpendicular to the offset's horizontal
    // projection. A near-vertical offset has no stable axis, so skip the tilt then.
    let horizontal = Vec3::new(yawed.x, 0.0, yawed.z);
    match Dir3::new(Vec3::Y.cross(horizontal)) {
        Ok(axis) => Quat::from_axis_angle(axis.as_vec3(), elevation).mul_vec3(yawed),
        Err(_degenerate) => yawed,
    }
}

/// The Alt-click whose pick has not been answered yet, if any.
#[derive(Resource, Debug, Default)]
pub(crate) struct AwaitedFocusPick {
    /// How many Alt-clicks have asked for a pick: the latest one's number.
    clicks: u32,
    /// The latest click's pick, until it is answered or dropped.
    pick: Option<AwaitedPick>,
}

/// What an awaited focus pick's answer is checked against.
#[derive(Debug, Clone, Copy)]
struct AwaitedPick {
    /// The click that asked ([`PickPurpose::Focus`]).
    click: u32,
    /// The scene origin at the click. The answer is a point in that frame, so
    /// it is no use once a region crossing has moved the origin.
    origin: Option<RegionHandle>,
}

/// The focus pick's two ends, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the picker it asks, the
/// answers, the click still waiting for one, and the terrain whose scene origin
/// an answer is relative to.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub(crate) struct FocusPicking<'w, 's> {
    /// The shader picker's request queue.
    picker: ResMut<'w, GpuPicker>,
    /// Its answers, to every consumer's requests.
    answers: MessageReader<'w, 's, GpuPickResolved>,
    /// The click still waiting for its answer.
    awaited: ResMut<'w, AwaitedFocusPick>,
    /// The scene origin, where there is terrain bookkeeping at all.
    terrain: Option<Res<'w, TerrainState>>,
}

impl FocusPicking<'_, '_> {
    /// The scene origin now.
    fn origin(&self) -> Option<RegionHandle> {
        self.terrain.as_ref().and_then(|terrain| terrain.origin)
    }

    /// Ask for the pick of a new click at `cursor`, in place of any earlier
    /// click's.
    fn ask(&mut self, cursor: Vec2) {
        let origin = self.origin();
        let click = self.awaited.clicks.wrapping_add(1);
        self.awaited.clicks = click;
        self.awaited.pick = Some(AwaitedPick { click, origin });
        self.picker.request(cursor, PickPurpose::Focus { click });
    }

    /// Stop waiting: whatever the awaited pick answers is out of date.
    fn drop_awaited(&mut self) {
        if self.awaited.pick.is_some() {
            debug!("camera: the awaited focus pick is out of date, its answer will be ignored");
            self.awaited.pick = None;
        }
    }

    /// The point the awaited click's pick hit, once it is answered. `None`
    /// while it is not, for a miss, and for a point in a scene frame the origin
    /// has since left.
    fn take_answer(&mut self) -> Option<Vec3> {
        // Read whether or not a click is waiting, so that no answer is kept for
        // a later one.
        let awaited = self.awaited.pick;
        let hit = self
            .answers
            .read()
            .filter(|answer| {
                awaited
                    .is_some_and(|pick| answer.purpose == PickPurpose::Focus { click: pick.click })
            })
            .last()
            .map(|answer| answer.hit)?;
        self.awaited.pick = None;
        if awaited.is_some_and(|pick| pick.origin != self.origin()) {
            debug!("camera: the scene origin moved since the focus click, ignoring its answer");
            return None;
        }
        hit.map(|hit| hit.world_point)
    }
}

/// Alt-click **focus-on-object** (`lltoolfocus`): with `Alt` held, a left click in
/// third person focuses the camera on the picked world point, so orbit and zoom
/// pivot around it instead of the avatar. Any avatar-movement action returns the
/// focus to the avatar — the reference's `setFocusOnAvatar(true)` on move.
///
/// The point comes from the shader picker ([`crate::gpu_pick`]), like every
/// other cursor pick, so a click on a posed avatar lands where the avatar is
/// drawn. Water is not a focus target: it covers everything below sea level, so
/// the pick looks through it ([`PickPurpose::Focus`]).
///
/// The answer arrives a frame or two after the click. It is dropped if the
/// avatar moved, the camera mode changed, anything else set the focus or the
/// scene origin moved in between; a miss leaves the focus as it is.
pub(crate) fn focus_on_object(
    mode: Res<CameraMode>,
    input: CameraInput,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut cameras: Query<(&Transform, &mut CameraRig), With<ViewerCamera>>,
    mut picking: FocusPicking,
    mut focus: ResMut<FocusTarget>,
) {
    // Written by anything but this system since it last ran: a framing, a reset,
    // an arrival. The change is what counts rather than the value, so a reset
    // onto the avatar the camera already follows is one too.
    if mode.is_changed() || focus.is_changed() || input.moving() {
        picking.drop_awaited();
    }
    let answer = picking.take_answer();
    // Moving the avatar returns the focus to it (and pre-empts a focus this frame).
    if input.moving() {
        if !matches!(*focus, FocusTarget::Avatar) {
            *focus = FocusTarget::Avatar;
        }
        return;
    }
    if let Some(point) = answer
        && let Ok((eye, mut rig)) = cameras.single_mut()
    {
        // Keep the camera exactly where it is and re-pivot around the picked point:
        // store the world offset from the point to the eye as it is now rather
        // than at the click, so the eye does not jump (the reference does not
        // move the camera on an alt-click focus).
        rig.set_point_offset(vsub(eye.translation, point));
        *focus = FocusTarget::Point(point);
        info!("camera: focus on {point:?}");
    }
    if *mode != CameraMode::ThirdPerson || !input.is_world() {
        return;
    }
    if !input.alt() || !input.buttons.just_pressed(MouseButton::Left) {
        return;
    }
    let Ok(window) = windows.single() else {
        return;
    };
    let cursor = window
        .cursor_position()
        .unwrap_or_else(|| Vec2::new(window.width() * 0.5, window.height() * 0.5));
    picking.ask(cursor);
}

/// Move what the camera is focused on when the scene origin moves, by as much
/// as the camera itself was moved: a picked point, a zoomed media face or a
/// framed object's centre. Otherwise the camera, which a point focus places
/// relative to its point, would look at a place a region away after a crossing
/// that nothing else returns to the avatar, such as a passenger's.
///
/// The focus point and the framed centre move by the same addition, so a
/// framing's focus still equals the centre it is recognised by.
pub(crate) fn shift_focus_with_origin(
    mut shifts: MessageReader<SceneOriginShifted>,
    mut focus: ResMut<FocusTarget>,
    mut framed: ResMut<FramedObject>,
) {
    for SceneOriginShifted(by) in shifts.read() {
        if let FocusTarget::Point(point) = *focus {
            *focus = FocusTarget::Point(vadd(point, *by));
        }
        framed.center = vadd(framed.center, *by);
    }
}

/// How far the old reference `handle_zoom_to_object` padded an object's extent
/// when it framed one (`PADDING_FACTOR`).
const FRAME_PADDING: f32 = 2.0;

/// The narrowest angle of view the framing distance is computed for, radians
/// (the reference's `llmax(0.1f, …)`), so a degenerate projection cannot send
/// the camera to infinity.
const FRAME_MIN_VIEW: f32 = 0.1;

/// The distance from an object's centre at which the camera frames it: the
/// reference's `extent * PADDING_FACTOR / atan(angle_of_view)`, with the extent
/// the diameter of the object's bounding sphere and the angle of view the wider
/// of the vertical field and the horizontal one.
fn framing_distance(radius: f32, vertical_fov: f32, aspect: f32) -> f32 {
    let view = if aspect > 1.0 {
        vertical_fov * aspect
    } else {
        vertical_fov
    };
    (2.0 * radius * FRAME_PADDING) / view.max(FRAME_MIN_VIEW).atan()
}

/// Say at debug what the camera orbits and in which mode, whenever either
/// changes: a framing that does not hold was lost to one of the two, and
/// nothing else in the log says which.
pub(crate) fn log_focus_changes(
    focus: Res<FocusTarget>,
    mode: Res<CameraMode>,
    mut last: Local<Option<String>>,
) {
    if !focus.is_changed() && !mode.is_changed() {
        return;
    }
    let now = format!("{:?} in {:?}", *focus, *mode);
    if last.as_deref() != Some(now.as_str()) {
        debug!("camera: the focus is {now}");
        *last = Some(now);
    }
}

/// How many radii of a framed sphere camera collision may leave clear
/// around its centre. The sphere itself always is; out to twice it,
/// something that stands right at the edge of what is clear already is
/// taken for part of the picture and not for a wall in front of it. Seen on
/// a live grid: a prim rezzed a hand's width from where one had just been
/// framed stopped the camera at the framed sphere's surface — inside the
/// new prim, from where a click on it finds only the backs of its faces.
/// A wall that stands clear of the sphere stops the camera as it always
/// did.
const FRAMED_CLEAR_RADII: f32 = 2.0;

/// How far above level a framing looks down from at the least, as the
/// vertical part of the unit vector from the centre to the eye: about 15°.
const FRAMING_MIN_RISE: f32 = 0.26;

/// The side a framing looks from: the unit vector from `center` towards
/// `eye`, lifted so that the eye never stands below [`FRAMING_MIN_RISE`]
/// above the centre's own level. `back` is the camera's own backward
/// direction, for an eye that sits at the centre.
///
/// A framing from wherever the camera happens to be can be a framing from
/// under the ground, which stops no camera. Seen on a live grid: the camera
/// framed a point of the ground, a prim was rezzed on that point, and the
/// collision with the prim brought the eye down onto the point — so that
/// the framing of the prim that followed looked up at it from 1.6 m
/// straight below, from under the ground and the water.
fn framing_side(eye: Vec3, center: Vec3, back: Vec3) -> Vec3 {
    let away = vsub(eye, center).try_normalize().unwrap_or(back);
    if away.y >= FRAMING_MIN_RISE {
        return away;
    }
    let level = Vec3::new(away.x, 0.0, away.z)
        .try_normalize()
        .or_else(|| Vec3::new(back.x, 0.0, back.z).try_normalize())
        .unwrap_or(Vec3::X);
    let along = FRAMING_MIN_RISE.mul_add(-FRAMING_MIN_RISE, 1.0).sqrt();
    vadd(vscale(level, along), vscale(Vec3::Y, FRAMING_MIN_RISE))
}

/// The rises a framing tries in turn when the ground hides the centre from
/// the side it would look from, as the vertical part of the unit vector from
/// the centre to the eye: 30°, 45°, 60° and 75° above level.
const FRAMING_RISES: [f32; 4] = [0.5, 0.71, 0.87, 0.97];

/// The turns about the vertical a framing tries at each rise, radians: the
/// side it would look from first, then further round either way, the far
/// side last.
const FRAMING_TURNS: [f32; 8] = [
    0.0,
    core::f32::consts::FRAC_PI_4,
    -core::f32::consts::FRAC_PI_4,
    core::f32::consts::FRAC_PI_2,
    -core::f32::consts::FRAC_PI_2,
    3.0 * core::f32::consts::FRAC_PI_4,
    -3.0 * core::f32::consts::FRAC_PI_4,
    core::f32::consts::PI,
];

/// How far from a framed centre its line of sight starts to be held to the
/// ground, metres: closer in, the ground the centre lies on is what is
/// framed, not what hides it.
const SIGHT_START: f32 = 1.0;

/// How far apart the points of a line of sight held to the ground are,
/// metres: half a height cell, so a terrace edge cannot fall between two.
const SIGHT_STEP: f32 = 0.5;

/// Whether an eye at `center + offset` sees `center` past the ground — the
/// line between them stays above the ground from [`SIGHT_START`] out — and
/// stands [`CAMERA_MIN_OFF_GROUND`] above the ground under it, where the
/// camera would lift it to anyway. `ground` is the ground height under a
/// point; where it is not known, nothing is in the way.
fn sight_clears_ground(center: Vec3, offset: Vec3, ground: &impl Fn(Vec3) -> Option<f32>) -> bool {
    let eye = vadd(center, offset);
    if ground(eye).is_some_and(|height| eye.y < height + CAMERA_MIN_OFF_GROUND) {
        return false;
    }
    let distance = offset.length();
    let Some(direction) = offset.try_normalize() else {
        return true;
    };
    let mut along = SIGHT_START;
    while along < distance {
        let point = vadd(center, vscale(direction, along));
        if ground(point).is_some_and(|height| point.y < height) {
            return false;
        }
        along += SIGHT_STEP;
    }
    true
}

/// The side a framing at `distance` from `center` looks from, so that the
/// ground does not hide the centre: `side` itself where its line of sight is
/// clear ([`sight_clears_ground`]); else the first clear one of the same rise
/// turned further round ([`FRAMING_TURNS`]), then of each steeper rise
/// ([`FRAMING_RISES`]) in turn; and `side` when none is clear.
///
/// A framing that only looks from the side the camera was on can look from
/// inside a hill. Seen on the fake grid: a point of low ground 2.4 m from the
/// foot of a 2 m terrace wall, framed from the terrace, put the eye over the
/// terrace below its top, and no click from there reached the point.
fn clear_framing_side(
    center: Vec3,
    distance: f32,
    side: Vec3,
    ground: &impl Fn(Vec3) -> Option<f32>,
) -> Vec3 {
    if sight_clears_ground(center, vscale(side, distance), ground) {
        return side;
    }
    let level = Vec3::new(side.x, 0.0, side.z)
        .try_normalize()
        .unwrap_or(Vec3::X);
    let rises =
        core::iter::once(side.y).chain(FRAMING_RISES.into_iter().filter(|rise| *rise > side.y));
    for rise in rises {
        let across = rise.mul_add(-rise, 1.0).max(0.0).sqrt();
        for turn in FRAMING_TURNS {
            let turned = Quat::from_rotation_y(turn).mul_vec3(level);
            let candidate = vadd(vscale(turned, across), vscale(Vec3::Y, rise));
            if sight_clears_ground(center, vscale(candidate, distance), ground) {
                return candidate;
            }
        }
    }
    side
}

/// The third-person `eye` lifted to [`CAMERA_MIN_OFF_GROUND`] above the
/// `ground` height under it, as the reference keeps its camera out of the
/// land; unchanged where it is that high already, or the ground is not known.
fn lift_above_ground(eye: Vec3, ground: Option<f32>) -> Vec3 {
    match ground {
        Some(height) if eye.y < height + CAMERA_MIN_OFF_GROUND => {
            Vec3::new(eye.x, height + CAMERA_MIN_OFF_GROUND, eye.z)
        }
        _other => eye,
    }
}

/// **Frame an object** on a [`FrameObject`] request: focus the camera on its
/// centre from the side the camera is on — never from below it
/// ([`framing_side`]), nor from where the ground hides it
/// ([`clear_framing_side`]) — at [`framing_distance`], in third person. The
/// eye then glides there like any focus change, and camera collision pulls it
/// in front of anything between that side and the framed sphere.
pub(crate) fn frame_object(
    mut requests: MessageReader<FrameObject>,
    mut mode: ResMut<CameraMode>,
    mut focus: ResMut<FocusTarget>,
    mut framed: ResMut<FramedObject>,
    terrain: Option<Res<TerrainState>>,
    mut cameras: Query<(&GlobalTransform, Option<&Projection>, &mut CameraRig), With<ViewerCamera>>,
) {
    let Some(request) = requests.read().last().cloned() else {
        return;
    };
    let Ok((camera_transform, projection, mut rig)) = cameras.single_mut() else {
        return;
    };
    let (fov, aspect) = match projection {
        Some(Projection::Perspective(perspective)) => (perspective.fov, perspective.aspect_ratio),
        _ => (PerspectiveProjection::default().fov, 1.0),
    };
    let distance = framing_distance(request.radius, fov, aspect);
    let eye = camera_transform.translation();
    // From the side the camera is already on, and from above; a camera
    // sitting at the centre backs out along its own view.
    let preferred = framing_side(eye, request.center, camera_transform.back().as_vec3());
    let ground = |point: Vec3| {
        terrain
            .as_ref()
            .and_then(|terrain| terrain.ground_at(point))
    };
    let away = clear_framing_side(request.center, distance, preferred, &ground);
    if away != preferred {
        debug!(
            ?preferred,
            ?away,
            "camera: the ground hides the framed centre from the side the eye was on"
        );
    }
    rig.set_point_offset(vscale(away, distance));
    *focus = FocusTarget::Point(request.center);
    framed.center = request.center;
    framed.radius = request.radius;
    framed.entities = request.passes_through;
    if *mode != CameraMode::ThirdPerson {
        *mode = CameraMode::ThirdPerson;
    }
    info!("camera: framing {:?} from {distance:.2} m", request.center);
    debug!(
        ?eye,
        ?away,
        seeded = rig.seeded,
        "camera: the framing looks from the side the eye was on"
    );
}

/// Mouselook aim from the (captured) mouse: raw motion aims the first-person view,
/// and scrolling out returns to third person. Flycam aim is handled in
/// `drive_flycam` (with a local-frame quaternion, so it has no gimbal lock).
pub(crate) fn aim_look(
    mut mode: ResMut<CameraMode>,
    input: CameraInput,
    tuning: Res<CameraTuning>,
    mut cameras: Query<&mut CameraRig, With<ViewerCamera>>,
) {
    let scroll = input.scroll();
    if *mode != CameraMode::Mouselook || !input.is_world() {
        return;
    }
    let Ok(mut rig) = cameras.single_mut() else {
        return;
    };
    let (yaw_delta, pitch_delta) = aim_deltas(
        input.motion.delta,
        tuning.mouselook_sensitivity_rad_per_px,
        tuning.invert_mouse_y,
    );
    rig.yaw += yaw_delta;
    rig.pitch = (rig.pitch + pitch_delta).clamp(-MAX_PITCH, MAX_PITCH);
    // Scroll out of mouselook back into third person, dropping just outside the head.
    if scroll < 0.0 {
        *mode = CameraMode::ThirdPerson;
    }
}

/// The mouselook yaw / pitch deltas (radians) a mouse motion `delta` produces at
/// `sensitivity` radians per pixel. Mouse right always yaws right (negative yaw);
/// `invert_y` flips only the pitch axis, so mouse up looks down — the reference's
/// `InvertMouse`. Pure, so the sensitivity scaling and the invert are
/// unit-testable.
fn aim_deltas(delta: Vec2, sensitivity: f32, invert_y: bool) -> (f32, f32) {
    let pitch_sign = if invert_y { 1.0 } else { -1.0 };
    (-delta.x * sensitivity, pitch_sign * delta.y * sensitivity)
}

/// Drive the flycam's free position and orientation from the movement actions, the
/// SpaceNavigator, a right-drag mouse-look, and the [`CameraSpin`] auto-rotation.
///
/// The flycam eye is the entity `Transform`'s translation; the `Flycam*`
/// actions (the WASD cluster, `E` / `C`) and the 6-DOF device translate it
/// along the current basis, while the avatar's own movement actions stay with
/// `crate::movement::drive_avatar_controls`. The
/// orientation is composed **incrementally in the camera's local frame** (a
/// quaternion multiply), not rebuilt from accumulated Euler angles — so it is true
/// 6-DOF with no gimbal lock looking straight up or down, and rotations act on the
/// camera's own axes, as the reference flycam does. Only runs in flycam.
pub(crate) fn drive_flycam(
    mode: Res<CameraMode>,
    input: CameraInput,
    mut axes: FlycamAxes,
    time: Res<Time>,
    mut cameras: Query<&mut Transform, With<ViewerCamera>>,
) {
    if *mode != CameraMode::Flycam {
        return;
    }
    let Ok(mut transform) = cameras.single_mut() else {
        return;
    };
    // The reference clamps the frame time so a big frame-rate drop does not make a
    // huge jump.
    let dt = time.delta_secs().min(0.2);

    // The SpaceNavigator feathering pipeline (reference `moveFlycam`): per flycam
    // function, apply the soft dead-zone (subtract, so it ramps from zero), the
    // per-axis scale, the frame time, and then ease the smoothed per-frame delta
    // toward it at the feathering rate. The smoothed delta is what actually drives
    // the camera each frame, so it ramps up on push and down on release.
    let feather = axes.settings.feathering;
    for (index, smoothed) in axes.smoothing.delta.iter_mut().enumerate() {
        let raw = axes.spacenav.axes.get(index).copied().unwrap_or(0.0);
        let dead_zone = axes.settings.dead_zone.get(index).copied().unwrap_or(0.0);
        let scale = axes.settings.scale.get(index).copied().unwrap_or(0.0);
        let deadzoned = if raw > 0.0 {
            (raw - dead_zone).max(0.0)
        } else {
            (raw + dead_zone).min(0.0)
        };
        let target = deadzoned * scale * dt;
        *smoothed += (target - *smoothed) * dt * feather;
    }
    let [
        nav_forward,
        nav_strafe,
        nav_up,
        nav_roll,
        nav_pitch,
        nav_yaw,
    ] = axes.smoothing.delta;

    // Rotation: the device's feathered roll / pitch / yaw, plus a right-drag
    // mouse-look and the auto-spin, composed as one **local-frame** delta
    // (right-multiply) — true 6-DOF, gimbal-free looking straight up or down, and
    // an enabled roll axis rolls the camera. Composing local yaw and pitch drifts
    // roll in, which AutoLeveling below removes.
    let mut pitch = nav_pitch;
    let mut yaw = nav_yaw;
    let mut roll = nav_roll;
    if input.is_world() && input.buttons.pressed(MouseButton::Right) {
        yaw -= input.motion.delta.x * AIM_SENSITIVITY;
        pitch -= input.motion.delta.y * AIM_SENSITIVITY;
    }
    if axes.spin.rate != 0.0 {
        let step = axes.spin.rate * dt;
        match axes.spin.axis {
            SpinAxis::Yaw => yaw += step,
            SpinAxis::Pitch => pitch += step,
            SpinAxis::Roll => roll += step,
        }
    }
    if pitch != 0.0 || yaw != 0.0 || roll != 0.0 {
        let delta = Quat::from_euler(EulerRot::YXZ, yaw, pitch, roll);
        transform.rotation = transform.rotation.mul_quat(delta).normalize();
    }

    // AutoLeveling (reference `AutoLeveling`, on by default for a SpaceNavigator):
    // ease the camera's horizon back to level each frame, which both removes the
    // roll drift that local yaw+pitch composition introduces *and* makes an
    // intentional roll transient (it self-levels), matching the reference.
    //
    // Level by forcing the camera's **right** axis horizontal (as the reference
    // levels its left axis), *not* by deriving up from forward: the right axis
    // stays well-defined looking straight up or down, where a forward-based level
    // is singular — which is what caused the artefacts at those poles.
    if axes.settings.auto_leveling {
        let forward = transform.forward().as_vec3();
        let right = transform.right().as_vec3();
        if let Some(level_right) = Vec3::new(right.x, 0.0, right.z).try_normalize() {
            let up = level_right.cross(forward).normalize_or_zero();
            if up != Vec3::ZERO {
                // Columns are the rotated frame's axes: X = right, Y = up, Z = back
                // (the camera looks down its local `-Z`).
                let leveled =
                    Quat::from_mat3(&Mat3::from_cols(level_right, up, vscale(forward, -1.0)));
                // Only ease when the horizon is actually off level. The slerp
                // approaches `leveled` asymptotically and never lands on it, so an
                // unguarded write marks the camera `Changed` every frame a flycam
                // sits still — the same invariant `camera_pose_moved` guards for
                // the other two modes.
                if rotation_moved(transform.rotation, leveled, CAMERA_SETTLE_ROT_EPSILON) {
                    let ease = (axes.settings.feathering * dt).min(1.0);
                    transform.rotation = transform.rotation.slerp(leveled, ease).normalize();
                }
            }
        }
    }

    // The camera basis after the rotation update.
    let forward = transform.forward().as_vec3();
    let right = transform.right().as_vec3();

    // SpaceNavigator translation in the camera-local frame (as the reference
    // rotates its translation delta by the camera orientation): forward / strafe /
    // up from the feathered functions.
    let nav_move = vadd(
        vadd(vscale(forward, nav_forward), vscale(right, nav_strafe)),
        vscale(Vec3::Y, nav_up),
    );
    if nav_move.length_squared() > 0.0 {
        transform.translation = vadd(transform.translation, nav_move);
    }

    // Keyboard translation along the camera basis (unaffected by the device
    // feathering), accumulated per component so the arithmetic stays in plain `f32`.
    let mut move_vec = Vec3::ZERO;
    if input.actions.pressed(Action::FlycamForward) {
        move_vec = vadd(move_vec, forward);
    }
    if input.actions.pressed(Action::FlycamBackward) {
        move_vec = vsub(move_vec, forward);
    }
    if input.actions.pressed(Action::FlycamRight) {
        move_vec = vadd(move_vec, right);
    }
    if input.actions.pressed(Action::FlycamLeft) {
        move_vec = vsub(move_vec, right);
    }
    if input.actions.pressed(Action::FlycamUp) {
        move_vec = vadd(move_vec, Vec3::Y);
    }
    if input.actions.pressed(Action::FlycamDown) {
        move_vec = vsub(move_vec, Vec3::Y);
    }
    let length_squared = move_vec.length_squared();
    if length_squared > 0.0 {
        let boost = if input.actions.pressed(Action::Run) {
            FLYCAM_FAST
        } else {
            1.0
        };
        let step = FLYCAM_SPEED * boost * dt / length_squared.sqrt();
        transform.translation = vadd(transform.translation, vscale(move_vec, step));
    }
}

/// Everything [`position_camera`] needs to find the own avatar's world pose.
type AvatarPoseQuery<'world, 'state> = Query<'world, 'state, &'static GlobalTransform>;

/// The own avatar anchor's **current-frame** local `Transform`. The body-root
/// anchor is a top-level entity (spawned with no parent), so its `Transform` is its
/// world pose — and, crucially, it is the value written *this* frame by the
/// avatar-motion systems, whereas its `GlobalTransform` is only recomputed in
/// `PostUpdate` and so lags a frame. Reading the `Transform` (with
/// [`position_camera`] ordered after `drive_avatar_motion`) lets the follow track
/// the avatar's live position with **no frame lag** — at fast fly speeds a single
/// frame of staleness is metres, enough to throw the avatar off screen. Filtered
/// `Without<ViewerCamera>` so it never overlaps the camera's own `&mut Transform`.
type AvatarTransformQuery<'world, 'state> =
    Query<'world, 'state, &'static Transform, Without<ViewerCamera>>;

/// The camera's read-only control state, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): which mode is active, what
/// it is focused on, and the user's tuning.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub(crate) struct CameraState<'w> {
    /// The active camera mode.
    mode: Res<'w, CameraMode>,
    /// What the third-person camera pivots around.
    focus: Res<'w, FocusTarget>,
    /// The user's camera settings.
    tuning: Res<'w, CameraTuning>,
}

/// Everything the camera needs to find the **own** avatar, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): who we are, the avatar
/// mirror, the current-frame anchor transforms and frame-late globals the pose
/// and head are read from, the heading the follow tracks, and the body
/// sub-hierarchy the collision ray ignores.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub(crate) struct OwnAvatar<'w, 's> {
    /// Our own agent.
    identity: Res<'w, SlIdentity>,
    /// The avatar mirror: body root, seat state, head socket.
    avatars: Res<'w, AvatarState>,
    /// Frame-late world transforms, for the head socket.
    globals: AvatarPoseQuery<'w, 's>,
    /// The current-frame anchor locals, so the follow has no frame lag.
    transforms: AvatarTransformQuery<'w, 's>,
    /// The avatar's reported motion — the heading fallback.
    motions: Query<'w, 's, &'static AvatarMotion>,
    /// The heading the viewer holds for the avatar, which the follow tracks.
    controls: Res<'w, sl_viewer_world_api::AvatarControls>,
    /// The body sub-hierarchy, so the collision ray ignores our own mesh.
    children: Query<'w, 's, &'static Children>,
}

impl OwnAvatar<'_, '_> {
    /// The own avatar's live world position and stable (heading-derived) facing,
    /// if it has arrived — see [`own_avatar_pose`].
    fn pose(&self) -> Option<(Vec3, Vec3)> {
        own_avatar_pose(
            &self.identity,
            &self.avatars,
            &self.transforms,
            &self.motions,
            &self.controls,
        )
    }

    /// How far the own avatar is drawn raised by its hover height, metres.
    fn hover(&self) -> f32 {
        self.identity
            .agent_id
            .map_or(0.0, |agent| self.avatars.hover_offset(agent))
    }

    /// The own avatar's head-joint world position — see [`own_avatar_head`].
    fn head(&self) -> Option<Vec3> {
        own_avatar_head(
            &self.identity,
            &self.avatars,
            &self.globals,
            &self.transforms,
        )
    }

    /// The own avatar's anchor and its whole rigged-body sub-hierarchy, so
    /// [`collide_camera`] does not treat the agent's own body as an occluder.
    /// Without this the ray cast from the head focus exits through the skull /
    /// hair a few centimetres out and yanks the camera into the head — worst
    /// while the walk animation tilts the head into the rearward ray. The
    /// reference viewer excludes the agent's own avatar from the same test.
    fn body_entities(&self) -> std::collections::HashSet<Entity> {
        self.identity
            .agent_id
            .and_then(|agent| self.avatars.body_root_of(agent))
            .map(|anchor| {
                let mut set: std::collections::HashSet<Entity> =
                    self.children.iter_descendants(anchor).collect();
                set.insert(anchor);
                set
            })
            .unwrap_or_default()
    }
}

/// The scripted sit camera and what resolves its seat, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the offsets the seat set, the
/// object model the seat entity is looked up in, the linkset chain its
/// current-frame world pose is composed from, and whether the path was engaged
/// last frame (so the diagnostic logs only on the transition).
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub(crate) struct SeatCamera<'w, 's> {
    /// The `llSetCamera*Offset` offsets the seat set, if any.
    sit_camera: Res<'w, crate::sit_camera::SitCamera>,
    /// The object model, for the seat entity.
    objects: Res<'w, sl_viewer_world_api::ObjectState>,
    /// The seat and its linkset ancestors' current-frame locals.
    seat_chain: SeatChainQuery<'w, 's>,
    /// Whether the scripted path was active last frame.
    active: Local<'s, bool>,
}

impl SeatCamera<'_, '_> {
    /// The scripted sit camera's world `(eye, focus)` — see [`sit_camera_pose`].
    fn pose(&self) -> Option<(Vec3, Vec3)> {
        sit_camera_pose(&self.sit_camera, &self.objects, &self.seat_chain)
    }
}

/// What the camera's line of sight is tested against, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the static prim BVH and the
/// moving (physical-prim) colliders cast alongside it.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub(crate) struct CameraColliders<'w> {
    /// The custom static raycast index — a parry BVH broad phase over the prim
    /// colliders, maintained off-thread, so [`collide_camera`] tests only the
    /// colliders near the short head→eye segment instead of every mesh in the
    /// scene (viewer-perf-custom-static-raycast-index).
    index: Res<'w, StaticRaycastIndex>,
    /// The moving (physical-prim) colliders, so the camera also occludes on a
    /// physical mover.
    dynamic: Res<'w, DynamicColliders>,
    /// The object a [`FrameObject`] request framed, whose own colliders the
    /// camera passes through while it is the focus.
    framed: Res<'w, FramedObject>,
    /// The ground, which the third-person eye is kept above.
    terrain: Option<Res<'w, TerrainState>>,
}

/// The object the last [`FrameObject`] request framed: its centre (the focus
/// point it set) and its prims, which camera collision ignores for as long as
/// the focus is that point.
#[derive(Resource, Debug, Default)]
pub(crate) struct FramedObject {
    /// The focus point the framing set.
    center: Vec3,
    /// The radius of the sphere that was framed, metres. Nothing inside it
    /// stops the camera: what is framed is what is in there — the object's
    /// own prims, or whatever stands on a framed point of the ground, a prim
    /// rezzed on it a moment later included.
    radius: f32,
    /// The framed object's prims.
    entities: Vec<Entity>,
}

/// What the pose pass writes, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the published mouselook aim
/// and the camera entity's transform and rig.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub(crate) struct CameraOut<'w, 's> {
    /// The aim the avatar body follows in mouselook.
    aim: ResMut<'w, CameraAim>,
    /// The camera itself.
    cameras: Query<'w, 's, (&'static mut Transform, &'static mut CameraRig), With<ViewerCamera>>,
}

/// RLV's side of the pose pass, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the RLV view and limits it
/// reads, and the clamp it reports back to the zoom.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub(crate) struct RlvPose<'w> {
    /// The RLV view and the limits, where the RLV layer is mounted.
    controls: Option<Res<'w, RlvCameraControls>>,
    /// Which distance clamp the eye met this frame.
    hit: ResMut<'w, RlvDistanceHit>,
}

/// Compute and apply the final camera pose for the active mode, easing it toward
/// the target so mode transitions glide.
///
/// - **Third person** follows the avatar (or focus point), pulls in on collision,
///   and looks at the focus.
/// - **Mouselook** sits at the avatar's eyes, aimed by the rig.
/// - **Flycam** is already positioned by `drive_flycam`; this only seeds the
///   smoothed pose so a switch *into* it glides.
pub(crate) fn position_camera(
    state: CameraState,
    own: OwnAvatar,
    mut seat: SeatCamera,
    colliders: CameraColliders,
    time: Res<Time>,
    mut out: CameraOut,
    mut rlv: RlvPose,
) {
    let Ok((mut transform, mut rig)) = out.cameras.single_mut() else {
        return;
    };
    // The RLV view's offsets, and the limits, when RLV holds the camera.
    let (eye_offset, eye_offset_scale, focus_offset, limits) =
        rlv.controls
            .as_deref()
            .map_or((None, None, None, None), |controls| {
                (
                    controls.view.eye_offset(),
                    controls.view.eye_offset_scale(),
                    controls.view.focus_offset(),
                    Some(controls.limits),
                )
            });
    let mut hit = RlvDistanceHit::default();
    // Only the third-person pose meets a clamp; out of it, none is held.
    if *state.mode != CameraMode::ThirdPerson && *rlv.hit != hit {
        *rlv.hit = hit;
    }
    out.aim.mouselook = *state.mode == CameraMode::Mouselook;

    // The own avatar's live world position and stable (heading-derived) facing, if
    // it has arrived. Read from the current-frame anchor `Transform`, not the
    // frame-late `GlobalTransform`, so the follow does not trail by a frame.
    let avatar_pose = own.pose();
    let own_avatar_entities = own.body_entities();

    match *state.mode {
        CameraMode::Flycam => {
            // `drive_flycam` owns the transform; just keep the smoothed pose in sync
            // so a later switch out of flycam glides from here.
            rig.smoothed_eye = transform.translation;
            let forward = transform.forward().as_vec3();
            rig.smoothed_focus = vadd(transform.translation, forward);
            rig.follow_focus = None;
            rig.seeded = true;
        }
        CameraMode::Mouselook => {
            let dt = time.delta_secs();
            let look = Quat::from_euler(EulerRot::YXZ, rig.yaw, rig.pitch, rig.roll);
            let look_forward = look.mul_vec3(Vec3::NEG_Z);
            // The first-person eye: the avatar's **head joint** (accurate eye
            // height), nudged a touch forward along the look so the view is not
            // inside the face. Falls back to the anchor plus a head-height offset for
            // a placeholder-sphere avatar with no skeleton.
            let eye = own
                .head()
                .map(|head| vadd(head, vscale(look_forward, MOUSELOOK_EYE_OFFSET.x)))
                .or_else(|| {
                    avatar_pose.map(|(avatar, facing)| {
                        let flat = flatten(facing);
                        vadd(
                            avatar,
                            vadd(
                                vscale(flat, MOUSELOOK_EYE_OFFSET.x),
                                Vec3::new(0.0, MOUSELOOK_EYE_OFFSET.z, 0.0),
                            ),
                        )
                    })
                });
            let Some(desired_eye) = eye else {
                return;
            };
            // Smooth the eye position (the head joint is animated and would otherwise
            // shake the whole view), but set the rotation directly from the
            // mouse-driven look so the aim stays responsive. On entering mouselook the
            // smoothing eases from the previous (third-person) eye, giving the
            // zoom-through glide.
            let eye = if rig.seeded {
                let t = 1.0 - 0.5_f32.powf(dt / MOUSELOOK_EYE_HALF_LIFE);
                vlerp(rig.smoothed_eye, desired_eye, t)
            } else {
                desired_eye
            };
            rig.smoothed_eye = eye;
            rig.smoothed_focus = vadd(eye, look_forward);
            rig.follow_focus = None;
            rig.seeded = true;
            // Publish the heading for the avatar body to follow.
            out.aim.sl_yaw = sl_heading_from_bevy_forward(look_forward);
            let mut posed = Transform::from_translation(eye);
            posed.rotation = look;
            // Mouselook builds its pose directly rather than through
            // [`apply_pose`] (the aim is set from the mouse with no smoothing, so
            // there is nothing to ease), but it owes the same write guard: the eye
            // is eased toward the animated head joint and so never settles
            // exactly. See [`camera_pose_moved`].
            if camera_pose_moved(&transform, &posed) {
                *transform = posed;
            }
        }
        CameraMode::ThirdPerson => {
            // A scripted sit camera (the seat set `llSetCamera*Offset`) overrides the
            // ordinary follow while seated and focused on the avatar: the eye and
            // focus ride the seat at the script's offsets. It is not collided (the
            // script's placement is authoritative — e.g. a camera inside a vehicle).
            let sit_pose = matches!(*state.focus, FocusTarget::Avatar)
                .then(|| seat.pose())
                .flatten();
            // Log only when the scripted-sit-camera path engages / disengages (not
            // every frame), so a live run reveals whether the seat a driver rides uses
            // a scripted sit camera (this rigid-seat path) or the ordinary rear-view
            // follow — the two track the vehicle differently.
            let sit_now = sit_pose.is_some();
            if sit_now != *seat.active {
                *seat.active = sit_now;
                debug!(
                    "camera: scripted sit-camera path {}",
                    if sit_now {
                        "engaged (rigid seat follow)"
                    } else {
                        "disengaged"
                    }
                );
            }
            // A point focus may hold its own up (a media zoom's, framing the
            // page upright); everything else looks with world up.
            let up = match (sit_pose, *state.focus) {
                (None, FocusTarget::Point(_)) => rig.point_up.unwrap_or(Vec3::Y),
                _ => Vec3::Y,
            };
            // A framing is the one point focus the camera collides for; see the
            // arm for a picked point below.
            let framed = matches!(
                (sit_pose, *state.focus),
                (None, FocusTarget::Point(point)) if point == colliders.framed.center
            );
            let (mut eye, focus, follow_avatar, collide) = match (sit_pose, *state.focus) {
                // Scripted sit camera: fixed offsets from the (moving) seat, tracked
                // rigidly like a follow, never collided.
                (Some((eye, focus)), _) => (eye, focus, true, false),
                // Focus on a picked point: the camera keeps the world offset it had
                // when the point was picked (and as orbit / zoom has changed it
                // since), so alt-clicking re-pivots around the object *without*
                // moving the camera — the reference's `setFocusGlobal` behaviour. A
                // fixed world point is smoothed in world space (there is nothing to
                // trail), so it is not an avatar follow. Nor does it collide, as
                // the reference's does not (`calcCameraPositionTargetGlobal`
                // collides only its avatar follow): the point is on the surface
                // of what was picked, so a cast from it finds that surface at
                // once and would bring the eye onto the point. A framing, which
                // moves the camera by itself, still collides, outside the
                // sphere it leaves clear.
                (None, FocusTarget::Point(point)) => {
                    (vadd(point, rig.point_offset), point, false, framed)
                }
                // Rear-view follow: orbit around the avatar's **head**, so zooming
                // in converges on the back of the head (and into mouselook), not the
                // avatar root. The focus is recomputed from the live avatar every
                // frame and followed **rigidly** (only the orbit offset is smoothed),
                // so the camera and avatar stay a locked pair — no trailing on a
                // sustained vertical flight.
                (None, FocusTarget::Avatar) => {
                    let Some((anchor, facing)) = avatar_pose else {
                        return;
                    };
                    let head = own.head();
                    // An RLV focus offset moves the point looked at from where
                    // the default offset puts it.
                    let focus = vadd(
                        without_hover(
                            third_person_focus(head, anchor, facing),
                            own.hover(),
                            state.tuning.hover_affects_camera,
                        ),
                        focus_shift(facing, focus_offset),
                    );
                    // The user's `CameraOffsetScale` multiplies the orbit distance
                    // (not the angles), pushing the whole rear view in or out; an
                    // RLV offset scale stands in for it, and an RLV eye offset
                    // re-bases the orbit.
                    let scale = eye_offset_scale.unwrap_or(state.tuning.offset_scale);
                    let (azimuth, elevation, distance) = rlv_orbit(&rig, eye_offset);
                    let eye = third_person_eye(focus, facing, azimuth, elevation, distance * scale);
                    (eye, focus, true, true)
                }
            };
            // Camera collision: pull the eye in toward the focus if the line of
            // sight is obstructed, so the camera does not clip through a wall.
            if collide {
                // A framed object's own prims do not stop the camera: the focus
                // sits inside the object.
                let mut ignored = own_avatar_entities;
                let mut clear = 0.0;
                if framed {
                    ignored.extend(colliders.framed.entities.iter().copied());
                    clear = colliders.framed.radius;
                }
                eye = collide_camera(
                    &colliders.index,
                    &colliders.dynamic,
                    focus,
                    eye,
                    clear,
                    &ignored,
                );
            }
            // RLV's distance limits, after the collision and before the ground,
            // as the reference applies them in third person whatever the focus.
            if let Some(limits) = limits.filter(|limits| {
                limits.avatar_distance.is_some() || limits.origin_distance.is_some()
            }) && let Some((anchor, facing)) = avatar_pose
            {
                let head = third_person_focus(own.head(), anchor, facing);
                let scale = eye_offset_scale.unwrap_or(state.tuning.offset_scale);
                let (azimuth, elevation, distance) = origin_orbit(&rig, eye_offset);
                let rest = without_hover(head, own.hover(), state.tuning.hover_affects_camera);
                let origin = third_person_eye(
                    vadd(rest, focus_shift(facing, focus_offset)),
                    facing,
                    azimuth,
                    elevation,
                    distance * scale,
                );
                eye = clamp_camera(eye, head, origin, &limits, &mut hit);
            }
            if *rlv.hit != hit {
                *rlv.hit = hit;
            }
            // Out of the land, as the reference keeps it — the scripted sit
            // camera too, which is otherwise left where the script put it.
            let ground = colliders
                .terrain
                .as_ref()
                .and_then(|terrain| terrain.ground_at(eye));
            eye = lift_above_ground(eye, ground);
            // `&transform` reads through the `Mut` without marking it; the write
            // below is the only mutable deref, so a settled camera stays
            // unchanged for this frame's change-driven consumers.
            if let Some(posed) = apply_pose(
                &transform,
                &mut rig,
                &time,
                &PoseTarget {
                    eye,
                    focus,
                    up,
                    follow_avatar,
                    half_life: state.tuning.smoothing_half_life,
                    snap: false,
                },
            ) {
                trace!(
                    target: "camera_glide",
                    focus_kind = ?*state.focus,
                    target_eye = ?eye,
                    target_focus = ?focus,
                    eased_eye = ?rig.smoothed_eye,
                    eased_focus = ?rig.smoothed_focus,
                    framed_center = ?colliders.framed.center,
                    framed_radius = colliders.framed.radius,
                    "camera: third-person pose"
                );
                *transform = posed;
            }
        }
    }
}

/// Whether `new` differs from `current` by more than the sub-perceptible settle
/// epsilons ([`CAMERA_SETTLE_POS_EPSILON_SQ`] / [`CAMERA_SETTLE_ROT_EPSILON`]) —
/// i.e. whether the camera pose is worth writing at all.
///
/// Every camera mode routes its transform write through this. The exponential
/// smoothing the modes use approaches its target asymptotically and never settles
/// *exactly*, so an unguarded write marks the camera `Changed` every single frame
/// even when parked — which defeats every change-driven consumer that gates on
/// camera movement, `GlobalTransform` propagation and frustum recomputation
/// included. The caller must also keep the write itself inside the `if`:
/// `Mut<Transform>` marks the component changed on the *first* mutable deref, so
/// passing `&mut transform` into a function that decides not to write is already
/// too late.
fn camera_pose_moved(current: &Transform, new: &Transform) -> bool {
    current.translation.distance_squared(new.translation) > CAMERA_SETTLE_POS_EPSILON_SQ
        || rotation_moved(current.rotation, new.rotation, CAMERA_SETTLE_ROT_EPSILON)
}

/// Whether `current` and `new` differ by more than `epsilon` radians.
///
/// Deliberately **not** `Quat::angle_between`. That is `acos(dot)`, and a
/// near-identity `dot` sits where `f32` has only ~6e-8 of resolution: feed it a
/// quaternion and its own `f32` round-trip and the arc-cosine already reports
/// **~8e-4 rad**, well above [`CAMERA_SETTLE_ROT_EPSILON`]. A settle test written
/// that way can never say "settled" — which is why the camera kept rewriting its
/// transform every frame even with a guard in place.
///
/// Comparing components stays linear where `acos` is not: a rotation of `θ` about
/// any axis moves the quaternion components by `≈ θ/2`, and component resolution
/// near 1 is that same ~6e-8 — four orders below the epsilon this is asked about.
fn rotation_moved(current: Quat, new: Quat, epsilon: f32) -> bool {
    !current.abs_diff_eq(new, epsilon * 0.5)
}

/// One pose for [`apply_pose`] to ease the camera onto, and how: the desired eye
/// / focus pair, whether the focus is a rigid avatar follow, and the two
/// smoothing controls.
#[derive(Debug, Clone, Copy)]
struct PoseTarget {
    /// Where the camera wants its eye.
    eye: Vec3,
    /// The world point it looks at.
    focus: Vec3,
    /// The camera's up direction (world up but for a media zoom's).
    up: Vec3,
    /// Rigid avatar follow (only the eye's offset from the focus eases) rather
    /// than smoothing the whole pose in world space.
    follow_avatar: bool,
    /// The exponential easing half-life in seconds; zero or less snaps.
    half_life: f32,
    /// Bypass the smoothing entirely — a deliberate discontinuity, which always
    /// writes.
    snap: bool,
}

/// Ease the camera from its smoothed pose toward `(eye, focus)` and return the
/// transform to write, seeding (snapping) on the first frame so it does not glide
/// in from the origin. `half_life` is the exponential easing's half-life in
/// seconds ([`CameraTuning::smoothing_half_life`]); zero (or less) snaps every
/// frame. `snap` bypasses the smoothing (mouselook, where a lag reads as sluggish
/// aim).
///
/// Returns `None` when the eased pose has settled onto the one the transform
/// already holds ([`camera_pose_moved`]) — the caller must then leave the
/// `Mut<Transform>` untouched rather than writing an identical value, which is why
/// this takes `&Transform` and hands the pose back instead of writing it.
///
/// `follow_avatar` selects **rigid follow**: the focus is taken from the live
/// avatar every frame with no world-space easing, and only the eye's **offset from
/// the focus** — the orbit / zoom / collision geometry — is smoothed. So the camera
/// and avatar move as a **locked pair**: they can jump together against the world
/// (whatever the avatar's rendered position does, the camera does too), but never
/// drift relative to each other — a sustained vertical flight has zero follow lag,
/// as the reference viewer does. A follow that has just begun (the frame before
/// was not one, [`CameraRig::follow_focus`]) still starts from where the camera
/// looked: the look-at point's lag behind the avatar decays, riding with it, so
/// the eye glides on a straight line from where it was, as the reference's
/// camera animation does. `false` (a fixed focus point) smooths the whole pose
/// in world space as before — a static point has nothing to trail.
fn apply_pose(
    transform: &Transform,
    rig: &mut CameraRig,
    time: &Time,
    target: &PoseTarget,
) -> Option<Transform> {
    let &PoseTarget {
        eye,
        focus,
        up,
        follow_avatar,
        half_life,
        snap,
    } = target;
    let (final_eye, final_focus) = if !rig.seeded || snap {
        (eye, focus)
    } else {
        let dt = time.delta_secs();
        // A non-positive half-life means "no smoothing": snap the full way. (The
        // formula would otherwise hit 0/0 = NaN on a zero-dt frame.)
        let t = if half_life > 0.0 {
            1.0 - 0.5_f32.powf(dt / half_life)
        } else {
            1.0
        };
        if follow_avatar {
            // Rigid follow: the focus tracks the avatar this frame (no world-space
            // easing, so the camera never trails the body's translation), and only
            // the eye's offset from the focus is eased — the orbit / zoom / collision
            // geometry — so those changes still glide while the follow stays locked.
            //
            // What the look-at point lagged the focus by last frame decays and
            // rides with the avatar. It is zero in a settled follow, which
            // stays rigid; a follow that has just begun lags by the whole step
            // from where the camera looked, so an `Escape` reset from an object
            // focus glides from the eye it had, where re-applying the old
            // offset to the avatar's head moved the eye metres in one frame.
            let lagged_from = rig.follow_focus.unwrap_or(focus);
            let lag = vscale(vsub(rig.smoothed_focus, lagged_from), 1.0 - t);
            let eased_focus = vadd(focus, lag);
            let previous_offset = vsub(rig.smoothed_eye, rig.smoothed_focus);
            let offset = vlerp(previous_offset, vsub(eye, focus), t);
            (vadd(eased_focus, offset), eased_focus)
        } else {
            (
                vlerp(rig.smoothed_eye, eye, t),
                vlerp(rig.smoothed_focus, focus, t),
            )
        }
    };
    rig.smoothed_eye = final_eye;
    rig.smoothed_focus = final_focus;
    rig.follow_focus = follow_avatar.then_some(focus);
    rig.seeded = true;
    // A degenerate eye==focus (fully zoomed in) would make `looking_at` fail; nudge
    // the focus a hair forward along the previous forward in that case.
    let dir = vsub(final_focus, final_eye);
    let target = if dir.length_squared() > 1.0e-6 {
        final_focus
    } else {
        vadd(final_eye, transform.forward().as_vec3())
    };
    let new_transform = Transform::from_translation(final_eye).looking_at(target, up);
    // Only ask for a write when the pose actually moved beyond a sub-perceptible
    // epsilon — see [`camera_pose_moved`]. A `snap` always writes: it is a
    // deliberate discontinuity, and a consumer that gates on camera movement has
    // to see it even when the two poses happen to coincide.
    (snap || camera_pose_moved(transform, &new_transform)).then_some(new_transform)
}

/// Pull the camera `eye` in toward `focus` if a world surface obstructs the line
/// of sight, leaving [`COLLISION_PADDING`] of clearance — the reference's
/// occlusion pushback. Casts from the focus outward (so the near surface, not a
/// far one, is what limits the camera).
///
/// Uses the custom [`StaticRaycastIndex`] BVH (plus the moving-collider set)
/// rather than a whole-scene `MeshRayCast`: the ray is bounded to the short
/// head→eye segment (`max_distance = distance`), so the broad phase only tests the
/// few colliders near it, not every mesh in the scene (which at crowd scale cost
/// tens of milliseconds — the third-person `position_camera` spike,
/// [[viewer-perf-custom-static-raycast-index]]). The index holds a collider for
/// *every* prim (`build_static_colliders`), so the
/// camera occludes on all of them — phantom and physics-shape-`None` prims
/// included (they are visually solid); the query uses all collision layers. The
/// one thing with no collider is an **avatar**, so the camera never pulls in for
/// another avatar walking behind you (the reference behaviour).
///
/// Nothing within `clear` metres of the focus stops the camera: a framed
/// sphere holds what is being looked at, and a surface in it that the focus
/// sits on — a prim rezzed on a framed point of the ground — would bring the
/// eye all the way in.
fn collide_camera(
    index: &StaticRaycastIndex,
    dynamic: &DynamicColliders,
    focus: Vec3,
    eye: Vec3,
    clear: f32,
    ignore: &std::collections::HashSet<Entity>,
) -> Vec3 {
    let offset = vsub(eye, focus);
    let distance = offset.length();
    let Some(direction) = Dir3::new(offset).ok() else {
        return eye;
    };
    // Camera collision is *visual* occlusion: the camera pulls in at any opaque
    // surface, so the ray tests **all** layers of the shared index — including
    // phantom / physics-shape-`None` prims (in the `NonSolid` layer), which are
    // still visually solid (the whole-scene `MeshRayCast` this replaced hit them
    // too). Only the own avatar is excluded (its worn rigid attachments can carry
    // colliders; the focus sits at the head, so a nearby own-attachment collider
    // would otherwise pull the camera in). Other avatars carry no collider, so they
    // are excluded for free — the reference does not pull in for them.
    //
    // `solid = false` (treat colliders as **hollow**): the prim colliders are solid
    // volumes (cuboids, mesh convex hulls, a prim's transient bounding-box
    // placeholder), and when the head focus sits *inside* one — the avatar standing
    // in a building, or a large prim's placeholder cuboid enveloping it — a solid
    // cast returns the ray origin itself (`distance == 0`) and slams the eye into
    // the head. Hollow casting reports the collider's boundary instead: from
    // *outside* a wall it still hits the near surface (so wall pushback is
    // unchanged — the whole point), and from *inside* a volume it reports the far
    // exit rather than the origin, so the camera is not yanked in. This matches the
    // old visual-mesh cast, whose surfaces had no solid interior. Bounded to
    // `distance` so only the head→eye segment is tested.
    // `solid_only = false`: the camera occludes on every indexed collider,
    // including phantom / physics-shape-`None` prims (still visually solid). The
    // own avatar's entities are excluded so a nearby own-attachment collider does
    // not pull the camera into the head; other avatars carry no collider.
    let ray = direction.as_vec3();
    // What stands right at the surface of the sphere left clear is touching
    // what is framed, not standing in front of it: the cast starts over from
    // further out, as far as [`FRAMED_CLEAR_RADII`] radii, rather than stop
    // the eye there — inside the thing that touches.
    let limit = (clear * FRAMED_CLEAR_RADII).clamp(0.0, distance);
    let mut clear = clear.clamp(0.0, distance);
    loop {
        let from = vadd(focus, vscale(ray, clear));
        let reach = distance - clear;
        let static_hit = index.cast_ray(from, ray, reach, false, false, ignore);
        let dynamic_hit = dynamic.cast_ray(from, ray, reach, false, false, ignore);
        // Nearest of the static-index and moving-collider hits.
        let hit_distance = match (static_hit, dynamic_hit) {
            (Some(a), Some(b)) => a.min(b),
            (hit, None) | (None, hit) => match hit {
                Some(distance) => distance,
                None => return eye,
            },
        };
        if hit_distance < COLLISION_PADDING && clear < limit {
            trace!(
                hit_distance,
                clear, "camera: what obstructs a framed view touches what is framed"
            );
            clear = (clear + (limit - clear).max(COLLISION_PADDING) * 0.5).min(limit);
            continue;
        }
        // The padding steps back from the obstruction, and never into the
        // stretch that was left clear.
        let pulled = (clear + hit_distance - COLLISION_PADDING).max(clear);
        return vadd(focus, vscale(ray, pulled));
    }
}

/// The own avatar's Bevy world position (its body-root anchor) and **stable**
/// facing. `None` until the avatar has spawned.
///
/// The facing is the **heading** the viewer holds for the avatar
/// ([`AvatarControls::held_heading`](sl_viewer_world_api::AvatarControls::held_heading)),
/// the same one its body is drawn facing, and until that is seeded the avatar's
/// reported heading ([`AvatarMotion::yaw`]). Never a skeleton joint's rotation:
/// the chest / upper-body joints sway with the idle animation, and following that
/// swings the third-person camera left-and-right. Nor the reported heading once
/// the held one is known: the simulator parks a turned body a couple of degrees
/// short of it, and the reference camera follows its agent frame, not the echo.
/// The anchor's own rotation is the fallback when no motion is tracked.
fn own_avatar_pose(
    identity: &SlIdentity,
    avatars: &AvatarState,
    transforms: &AvatarTransformQuery,
    motions: &Query<&AvatarMotion>,
    controls: &sl_viewer_world_api::AvatarControls,
) -> Option<(Vec3, Vec3)> {
    let agent = identity.agent_id?;
    let anchor = avatars.body_root_of(agent)?;
    // Seated on an object, the anchor still holds its **world** pose (a top-level
    // entity), written this frame by `place_seated_avatars` from the seat's
    // current-frame transform — so read its local `Transform` (this frame's value),
    // not the frame-late `GlobalTransform`, and take the facing from that world
    // orientation. Reading the stale global here was the seated-vehicle rubber-band
    // (`viewer-seated-avatar-vehicle-rubberband`).
    if avatars.is_seated(agent) {
        let transform = transforms.get(anchor).ok()?;
        return Some((transform.translation, transform.rotation.mul_vec3(Vec3::X)));
    }
    // Standing, the anchor is a root entity, so its local `Transform` is its world
    // pose — and it is this frame's value (unlike the frame-late `GlobalTransform`),
    // so the camera follows the avatar's live position without a frame of drift.
    let transform = transforms.get(anchor).ok()?;
    let facing = motions.get(anchor).map_or_else(
        |_error| transform.rotation.mul_vec3(Vec3::X),
        |motion| facing_from_yaw(controls.held_heading().unwrap_or_else(|| motion.yaw())),
    );
    Some((transform.translation, facing))
}

/// The scripted sit camera's world `(eye, focus)`, or `None` when no sit camera is
/// set or its seat is not currently in the scene. The seat set eye / at offsets in
/// its own Second Life frame; the seat entity's world transform carries the single
/// SL→Bevy basis change, so [`Transform::transform_point`] composes each offset onto
/// the seat's live world pose — the reference's `object_pos + mSitCameraPos *
/// object_rot` / `object_pos + mSitCameraFocus * object_rot`.
///
/// The seat's world pose is composed **this frame** from the chain of local
/// [`Transform`]s up its `ChildOf` parents ([`seat_world_transform`]), *not* the
/// seat's [`GlobalTransform`] (which Bevy only recomputes in `PostUpdate`, so it is a
/// frame stale). Reading the stale global made the scripted sit camera trail the
/// vehicle by a frame, so the vehicle **wobbled in the driver's view** on each of the
/// object's dead-reckon / snap corrections — the sit-camera counterpart of the
/// seated-rider fix ([[viewer-seated-avatar-vehicle-rubberband]]), which already
/// composes the rider from the current-frame seat locals. Composing the camera the
/// same way locks the driver's viewpoint rigidly to the seat, so the vehicle holds
/// its place on screen and only the world jitters past it
/// ([[viewer-physical-object-motion-not-smooth]]).
fn sit_camera_pose(
    sit_camera: &crate::sit_camera::SitCamera,
    objects: &sl_viewer_world_api::ObjectState,
    chain: &SeatChainQuery,
) -> Option<(Vec3, Vec3)> {
    let (seat, eye_offset, at_offset) = sit_camera.offsets()?;
    let seat_entity = objects.entity_of(seat)?;
    let seat_world = seat_world_transform(seat_entity, chain)?;
    Some((
        seat_world.transform_point(eye_offset),
        seat_world.transform_point(at_offset),
    ))
}

/// The own avatar's head-joint (`mHead`) world position, for the third-person
/// focus and the mouselook eye — correct even when the avatar is sitting or
/// otherwise not upright. `None` if no rigged head is available (a
/// placeholder-sphere avatar), where the caller falls back to a head-height offset
/// above the anchor.
fn own_avatar_head(
    identity: &SlIdentity,
    avatars: &AvatarState,
    globals: &AvatarPoseQuery,
    transforms: &AvatarTransformQuery,
) -> Option<Vec3> {
    let agent = identity.agent_id?;
    let anchor = avatars.body_root_of(agent)?;
    // The head-focus socket (§5.4): an avatar-root child the pose driver places
    // at the posed `mHead` joint, so the camera holds the animated head without a
    // head joint entity.
    let head = avatars.head_socket_of(agent)?;
    // The socket's world pose is available through its `GlobalTransform` — which
    // lags a frame (its local is written in `PostUpdate`, propagated next frame).
    // Correct it by the anchor's own motion this frame (current `Transform` minus
    // frame-late `GlobalTransform`, both taken from the same root anchor) so the
    // head focus tracks the avatar's live position — the per-frame head sway
    // relative to the anchor is negligible (measured `d_head ≈ d_root`).
    let head_global = globals.get(head).ok()?.translation();
    let anchor_global = globals.get(anchor).ok()?.translation();
    let anchor_now = transforms.get(anchor).ok()?.translation;
    Some(vadd(head_global, vsub(anchor_now, anchor_global)))
}

/// The Second Life heading (yaw about the SL up axis) a Bevy-space forward points
/// along — the inverse of [`facing_from_yaw`], for publishing the mouselook aim to
/// the avatar body.
fn sl_heading_from_bevy_forward(forward: Vec3) -> f32 {
    // Bevy `(x, y, z)` maps back to Second Life `(x, -z, y)`; the heading is the
    // atan2 of the horizontal region components.
    (-forward.z).atan2(forward.x)
}

#[cfg(test)]
mod tests {
    use super::{
        PoseTarget, facing_from_yaw, flatten, sl_heading_from_bevy_forward, third_person_eye,
    };
    use bevy::math::Vec3;
    use sl_viewer_world_api::{CAMERA_OFFSET, CameraRig};

    /// A raised avatar leaves the view where it was, unless the user has the
    /// camera follow its hover height.
    #[test]
    fn the_hover_height_moves_the_view_only_when_asked() {
        let raised = Vec3::new(1.0, 2.5, 3.0);
        assert!(
            super::without_hover(raised, 0.5, false).abs_diff_eq(Vec3::new(1.0, 2.0, 3.0), 1e-6)
        );
        assert!(super::without_hover(raised, 0.5, true).abs_diff_eq(raised, 1e-6));
    }

    /// Every resource the plugin's own systems read is registered by the plugin.
    ///
    /// `CameraSpin` is this module's, and `SpacenavInput` / `FlycamAxisSettings`
    /// belong to a device plugin a host may leave out — before this, adding
    /// `CameraPlugin` alone and entering flycam was a parameter-validation panic,
    /// and the fixture worlds papered over it by inserting `CameraSpin` by hand.
    #[test]
    fn the_plugin_registers_the_resources_its_systems_read() {
        use super::{CameraMode, CameraPlugin, CameraSpin, FlycamAxisSettings, SpacenavInput};
        use bevy::prelude::App;

        let mut app = App::new();
        app.add_plugins(CameraPlugin);
        let world = app.world();
        assert!(world.contains_resource::<CameraSpin>(), "CameraSpin");
        assert!(world.contains_resource::<SpacenavInput>(), "SpacenavInput");
        assert!(
            world.contains_resource::<FlycamAxisSettings>(),
            "FlycamAxisSettings"
        );
        // One it already owned, so a future reshuffle cannot drop the rest.
        assert!(world.contains_resource::<CameraMode>(), "CameraMode");
    }

    /// The default rig reproduces the reference rear-view offset: with the focus at
    /// the origin the camera lands 3 m behind and 0.75 m up, matching
    /// `CameraOffsetRearView`.
    #[test]
    fn default_rig_matches_reference_rear_view() {
        let rig = CameraRig::default();
        assert!((rig.azimuth).abs() < 1.0e-6, "rear view is dead behind");
        assert!((rig.distance - CAMERA_OFFSET.length()).abs() < 1.0e-6);
        // A north-facing avatar with the focus at the origin: the camera is behind
        // (further +Z) and above.
        let facing = Vec3::NEG_Z; // Bevy forward
        let eye = third_person_eye(Vec3::ZERO, facing, rig.azimuth, rig.elevation, rig.distance);
        // Camera 0.75 m above the focus and |CameraOffset.x| = 3 m behind it.
        assert!(
            (eye.y - CAMERA_OFFSET.z).abs() < 1.0e-3,
            "camera 0.75 m above focus: {eye:?}"
        );
        assert!(
            (eye.z - CAMERA_OFFSET.x.abs()).abs() < 1.0e-3,
            "camera 3 m behind focus: {eye:?}"
        );
    }

    /// Orbiting the azimuth by a quarter turn swings the camera to the side without
    /// moving the focus — orbit pivots around the (fixed) focus point.
    #[test]
    fn azimuth_orbits_around_the_focus() {
        let facing = Vec3::NEG_Z;
        let rig = CameraRig::default();
        let rear_eye = third_person_eye(Vec3::ZERO, facing, 0.0, rig.elevation, rig.distance);
        let side_eye = third_person_eye(
            Vec3::ZERO,
            facing,
            core::f32::consts::FRAC_PI_2,
            rig.elevation,
            rig.distance,
        );
        // The camera swung sideways (its X moved off the centre line the rear view
        // sat on); the focus (origin) is unchanged by construction.
        assert!(
            rear_eye.x.abs() < 1.0e-3,
            "rear view is centred: {rear_eye:?}"
        );
        assert!(side_eye.x.abs() > 1.0, "orbited to the side: {side_eye:?}");
    }

    /// The facing round-trips: a Second Life heading to a Bevy forward and back.
    #[test]
    fn facing_round_trips_through_the_axis_map() {
        for yaw in [0.0_f32, 0.5, 1.5, -2.0, 3.0] {
            let forward = facing_from_yaw(yaw);
            // Flattened facing is unit length and horizontal.
            assert!((forward.y).abs() < 1.0e-6, "facing is horizontal");
            let back = sl_heading_from_bevy_forward(forward);
            let (s0, c0) = yaw.sin_cos();
            let (s1, c1) = back.sin_cos();
            assert!(
                (s0 - s1).abs() < 1.0e-4 && (c0 - c1).abs() < 1.0e-4,
                "yaw {yaw} → {back}"
            );
        }
    }

    /// A straight-up facing flattens to a stable default rather than collapsing to
    /// zero, so the camera never loses its heading.
    #[test]
    fn flatten_guards_a_vertical_facing() {
        let flat = flatten(Vec3::Y);
        assert!((flat.length() - 1.0).abs() < 1.0e-6, "still unit length");
        assert!(flat.y.abs() < 1.0e-6, "and horizontal");
    }

    /// `aim_along` sets yaw/pitch so the reconstructed forward matches the input
    /// direction.
    #[test]
    fn aim_along_reconstructs_the_direction() {
        use bevy::math::{EulerRot, Quat};
        let mut rig = CameraRig::default();
        let dir = Vec3::new(1.0, 0.5, -2.0).normalize();
        rig.aim_along(dir);
        let forward =
            Quat::from_euler(EulerRot::YXZ, rig.yaw, rig.pitch, 0.0).mul_vec3(Vec3::NEG_Z);
        assert!(
            forward.abs_diff_eq(dir, 1.0e-4),
            "aim {forward:?} vs {dir:?}"
        );
    }

    /// A third-person camera following the avatar tracks a **sustained** vertical
    /// flight with **zero** steady-state lag: rigid follow re-derives the focus from
    /// the avatar every frame and smooths only the eye's offset from it, so a
    /// constant climb leaves the smoothed eye exactly on the desired eye — the
    /// reference's "camera moves up and down with the avatar" — and the eye stays a
    /// fixed offset from the focus (a locked pair). World-space smoothing (a fixed
    /// focus point) instead trails the climb, so the assertion pins the fix rather
    /// than the framework.
    #[test]
    fn follow_has_no_steady_state_vertical_lag() {
        use super::{CameraRig, SMOOTH_HALF_LIFE, apply_pose, vadd, vsub};
        use bevy::math::Vec3;
        use bevy::prelude::{Time, Transform};
        use std::time::Duration;

        let dt = 1.0 / 60.0;
        let mut time = Time::default();
        time.advance_by(Duration::from_secs_f32(dt));

        // The fixed rear-view geometry (eye behind + above the anchor, focus above
        // it) and a steady climb of ~6 m/s (0.1 m per 60 Hz frame).
        let eye_off = Vec3::new(0.0, 0.75, 3.0);
        let focus_off = Vec3::new(0.0, 0.5, 0.0);
        let climb = Vec3::new(0.0, 0.1, 0.0);

        // One frame, driven exactly as the camera systems drive it: read the
        // transform, write it back only when `apply_pose` says the pose moved.
        let frame =
            |transform: &mut Transform, rig: &mut CameraRig, anchor: Vec3, follow_avatar: bool| {
                if let Some(posed) = apply_pose(
                    transform,
                    rig,
                    &time,
                    &PoseTarget {
                        eye: vadd(anchor, eye_off),
                        focus: vadd(anchor, focus_off),
                        up: Vec3::Y,
                        follow_avatar,
                        half_life: SMOOTH_HALF_LIFE,
                        snap: false,
                    },
                ) {
                    *transform = posed;
                }
            };

        // Run a constant-velocity climb through the smoother and return the final
        // smoothed eye and focus once it has settled.
        let settle = |follow_avatar: bool| -> (Vec3, Vec3, Vec3) {
            let mut rig = CameraRig::default();
            let mut transform = Transform::default();
            let mut anchor = Vec3::new(100.0, 20.0, 50.0);
            // Seed on the first frame (snaps), then climb for long enough to reach
            // steady state.
            frame(&mut transform, &mut rig, anchor, follow_avatar);
            for _frame in 0..60 {
                anchor = vadd(anchor, climb);
                frame(&mut transform, &mut rig, anchor, follow_avatar);
            }
            (rig.smoothed_eye, rig.smoothed_focus, vadd(anchor, eye_off))
        };

        // Following the avatar: the smoothed eye sits exactly on the desired eye (no
        // vertical trailing) and stays the fixed rear-view offset from the focus (a
        // locked pair).
        let (eye, focus, desired) = settle(true);
        assert!(
            vsub(eye, desired).length() < 1.0e-4,
            "following the avatar should have zero steady-state lag"
        );
        assert!(
            vsub(vsub(eye, focus), vsub(eye_off, focus_off)).length() < 1.0e-4,
            "the eye stays a fixed offset from the focus (camera + avatar locked)"
        );
        // World-space smoothing (a fixed focus point) trails the climb by a visible
        // margin (a fraction of a metre), which is the reported bug.
        let (lagging_eye, _focus, desired) = settle(false);
        assert!(
            vsub(lagging_eye, desired).length() > 0.1,
            "world-space smoothing lags a sustained climb (the bug)"
        );
    }

    /// Framing puts the camera further from a bigger object and nearer under a
    /// wider lens — the reference's `extent * 2 / atan(view)` — and a
    /// degenerate lens still gives a finite distance.
    #[test]
    fn framing_distance_follows_the_extent_and_the_lens() {
        use super::framing_distance;

        let fov = core::f32::consts::FRAC_PI_3;
        let near = framing_distance(0.5, fov, 1.0);
        // Extent 1 m, padded twice, over atan(60°).
        assert!((near - 2.0 / fov.atan()).abs() < 1.0e-5, "{near}");
        assert!(
            (framing_distance(1.0, fov, 1.0) - 2.0 * near).abs() < 1.0e-5,
            "twice the size, twice the distance"
        );
        assert!(
            framing_distance(0.5, fov, 16.0 / 9.0) < near,
            "a wide window's horizontal view is the wider angle"
        );
        assert!(framing_distance(0.5, 0.0, 1.0).is_finite());
    }

    /// A framing keeps the side the camera is on and never looks up at its
    /// target: an eye below the target's level is lifted to look down on it,
    /// and an eye already above is left where it is.
    #[test]
    fn a_framing_never_looks_up_from_below() {
        use super::{FRAMING_MIN_RISE, framing_side};

        // The cube a live test framed, and the eye the collision with it had
        // left a quarter of a metre under its centre.
        let center = Vec3::new(130.858, 21.25, -119.888);
        let eye = Vec3::new(130.832, 21.017, -119.980);
        let side = framing_side(eye, center, Vec3::Z);
        assert!(
            (side.length() - 1.0).abs() < 1.0e-5,
            "a unit vector: {side:?}"
        );
        assert!(
            (side.y - FRAMING_MIN_RISE).abs() < 1.0e-5,
            "lifted to look down: {side:?}"
        );
        let level = Vec3::new(eye.x - center.x, 0.0, eye.z - center.z).normalize();
        assert!(
            Vec3::new(side.x, 0.0, side.z)
                .normalize()
                .abs_diff_eq(level, 1.0e-4),
            "on the side the camera was: {side:?}"
        );

        let above = Vec3::new(134.0, 26.0, -120.0);
        assert!(
            framing_side(above, center, Vec3::Z).abs_diff_eq((above - center).normalize(), 1.0e-6),
            "an eye above its target is where the framing looks from"
        );

        // Straight below, and at the centre itself: out along the camera's
        // own back, levelled.
        let below = framing_side(center - Vec3::Y, center, Vec3::Z);
        assert!(below.y > 0.0 && below.z > 0.9, "{below:?}");
        let at = framing_side(center, center, Vec3::new(0.0, -1.0, 0.0));
        assert!(at.y > 0.0 && at.is_finite(), "{at:?}");
    }

    /// The fake grid's terraced ground ([[gridspec-terrain]]) along Bevy `x`:
    /// 24 m west of the terrace wall at 102.4 m, 26 m east of it.
    fn terraced(point: Vec3) -> Option<f32> {
        Some(if point.x < 102.4 { 24.0 } else { 26.0 })
    }

    /// A ground point 2.4 m from the foot of a 2 m terrace wall, framed from
    /// the terrace as the automation's ground reveal did: the side the eye was
    /// on looks through the terrace, and the framing turns to a side whose
    /// line of sight clears the ground and whose eye stands above it.
    #[test]
    fn a_framing_turns_away_from_ground_that_hides_its_centre() {
        use super::{
            CAMERA_MIN_OFF_GROUND, clear_framing_side, framing_distance, framing_side,
            sight_clears_ground,
        };

        // Region <100, 120, 24> and the eye the reveal left at
        // <107.1, 121.8, 25.16>, in Bevy space.
        let center = Vec3::new(100.0, 24.0, -120.0);
        let eye = Vec3::new(107.1, 25.16, -121.8);
        let distance = framing_distance(2.0, core::f32::consts::FRAC_PI_3, 16.0 / 9.0);
        let preferred = framing_side(eye, center, Vec3::Z);
        assert!(
            !sight_clears_ground(center, preferred * distance, &terraced),
            "the side the eye was on looks through the terrace: {preferred:?}"
        );
        let chosen = clear_framing_side(center, distance, preferred, &terraced);
        assert!(
            (chosen.length() - 1.0).abs() < 1.0e-5,
            "a unit vector: {chosen:?}"
        );
        assert!(
            sight_clears_ground(center, chosen * distance, &terraced),
            "{chosen:?}"
        );
        let framed_eye = center + chosen * distance;
        assert!(
            framed_eye.y >= terraced(framed_eye).unwrap_or(0.0) + CAMERA_MIN_OFF_GROUND,
            "the eye stands above the ground: {framed_eye:?}"
        );
        assert!(
            (chosen.y - preferred.y).abs() < 1.0e-5,
            "turning round at the same rise was enough: {chosen:?} from {preferred:?}"
        );
    }

    /// Over level ground, and where nothing is known of the ground, a framing
    /// looks from the side the eye was on; where every side is hidden — a
    /// centre in a pit — it still does.
    #[test]
    fn a_framing_keeps_its_side_unless_the_ground_hides_the_centre() {
        use super::{clear_framing_side, framing_side};
        use pretty_assertions::assert_eq;

        let center = Vec3::new(100.0, 24.0, -120.0);
        let side = framing_side(Vec3::new(107.0, 26.0, -121.0), center, Vec3::Z);
        let level = |_point: Vec3| Some(24.0);
        assert_eq!(clear_framing_side(center, 7.0, side, &level), side);
        assert_eq!(clear_framing_side(center, 7.0, side, &|_point| None), side);
        let pit = |point: Vec3| {
            Some(if (point.x - center.x).hypot(point.z - center.z) < 0.5 {
                24.0
            } else {
                60.0
            })
        };
        assert_eq!(clear_framing_side(center, 7.0, side, &pit), side);
    }

    /// The third-person eye is kept half a metre above the ground under it,
    /// and left alone where it is higher or the ground is not known.
    #[test]
    fn the_eye_is_lifted_out_of_the_ground() {
        use super::lift_above_ground;
        use pretty_assertions::assert_eq;

        let eye = Vec3::new(107.1, 25.16, -121.8);
        assert_eq!(
            lift_above_ground(eye, Some(26.0)),
            Vec3::new(107.1, 26.5, -121.8)
        );
        assert_eq!(lift_above_ground(eye, Some(24.0)), eye);
        assert_eq!(lift_above_ground(eye, None), eye);
    }

    /// Camera collision leaves a framed sphere clear: a collider the focus
    /// sits on does not bring the eye in, one outside the sphere stops it
    /// short of itself, and one right at the sphere's surface leaves the eye
    /// on that surface rather than inside it.
    #[test]
    fn collision_leaves_the_framed_sphere_clear() {
        use super::{COLLISION_PADDING, collide_camera};
        use sl_viewer_kit::raycast_index::{DynamicColliders, StaticRaycastIndex};

        let focus = Vec3::new(10.0, 21.0, -10.0);
        let eye = focus + Vec3::X * 7.0;
        let cube = |at: Vec3, half: f32| {
            let mut colliders = DynamicColliders::default();
            colliders.push(
                bevy::prelude::Entity::PLACEHOLDER,
                parry3d::shape::SharedShape::cuboid(half, half, half),
                at,
                bevy::math::Quat::IDENTITY,
                true,
            );
            colliders
        };
        let index = StaticRaycastIndex::default();
        let nothing = std::collections::HashSet::new();

        // A half-metre cube standing on the focus: with nothing left clear
        // it brings the eye all the way in, and a clear two metres pass it.
        let on_the_focus = cube(focus + Vec3::Y * 0.25, 0.25);
        let slammed = collide_camera(&index, &on_the_focus, focus, eye, 0.0, &nothing);
        assert!(slammed.distance(focus) < 0.3, "{slammed:?}");
        let passed = collide_camera(&index, &on_the_focus, focus, eye, 2.0, &nothing);
        assert!(passed.abs_diff_eq(eye, 1.0e-5), "{passed:?}");

        // A wall four metres out stops the eye short of itself either way.
        let wall = cube(focus + Vec3::X * 4.5, 0.5);
        let stopped = collide_camera(&index, &wall, focus, eye, 2.0, &nothing);
        assert!(
            (stopped.distance(focus) - (4.0 - COLLISION_PADDING)).abs() < 1.0e-4,
            "{stopped:?}"
        );

        // One that touches the sphere, and ends within twice it: part of
        // what is framed, and the eye passes it.
        let touching = cube(focus + Vec3::X * 2.55, 0.5);
        let past = collide_camera(&index, &touching, focus, eye, 2.0, &nothing);
        assert!(past.abs_diff_eq(eye, 1.0e-5), "{past:?}");
    }

    /// The mouselook aim deltas scale linearly with the sensitivity, and the
    /// invert flag flips **only** the pitch axis — yaw is identical either way, so
    /// inverting can never mirror the horizontal look.
    #[test]
    fn aim_deltas_scale_and_invert_pitch_only() {
        use super::aim_deltas;
        use bevy::math::Vec2;

        let delta = Vec2::new(10.0, -4.0);
        let (yaw, pitch) = aim_deltas(delta, 0.003, false);
        assert!((yaw - (-0.03)).abs() < 1.0e-6, "yaw at 0.003 rad/px: {yaw}");
        assert!((pitch - 0.012).abs() < 1.0e-6, "pitch mouse-up looks up");

        // Double the sensitivity, double both deltas.
        let (yaw2, pitch2) = aim_deltas(delta, 0.006, false);
        assert!((yaw2 - 2.0 * yaw).abs() < 1.0e-6);
        assert!((pitch2 - 2.0 * pitch).abs() < 1.0e-6);

        // Inverting flips the pitch sign and leaves the yaw untouched.
        let (yaw_inv, pitch_inv) = aim_deltas(delta, 0.003, true);
        assert!((yaw_inv - yaw).abs() < 1.0e-6, "invert never touches yaw");
        assert!((pitch_inv + pitch).abs() < 1.0e-6, "invert flips pitch");
    }

    /// The offset scale multiplies the third-person eye's distance from the focus
    /// without changing its direction — the whole rear view slides in / out along
    /// the same ray.
    #[test]
    fn offset_scale_scales_distance_not_direction() {
        let facing = Vec3::NEG_Z;
        let rig = CameraRig::default();
        let near = third_person_eye(Vec3::ZERO, facing, 0.3, rig.elevation, rig.distance);
        let far = third_person_eye(Vec3::ZERO, facing, 0.3, rig.elevation, rig.distance * 2.0);
        assert!(
            (far.length() - 2.0 * near.length()).abs() < 1.0e-4,
            "doubled distance doubles the offset: {near:?} vs {far:?}"
        );
        assert!(
            near.normalize().abs_diff_eq(far.normalize(), 1.0e-5),
            "same direction from the focus"
        );
    }

    /// A zero smoothing half-life snaps the eased pose straight onto the desired
    /// pose (no residual glide), which is what the preferences slider's `0` means.
    #[test]
    fn zero_half_life_snaps_the_pose() {
        use super::{CameraRig, apply_pose, vadd, vsub};
        use bevy::prelude::{Time, Transform};
        use std::time::Duration;

        let mut time = Time::default();
        time.advance_by(Duration::from_secs_f32(1.0 / 60.0));
        let mut rig = CameraRig::default();
        let mut transform = Transform::default();
        let mut frame = |eye: Vec3, focus: Vec3| {
            if let Some(posed) = apply_pose(
                &transform,
                &mut rig,
                &time,
                &PoseTarget {
                    eye,
                    focus,
                    up: Vec3::Y,
                    follow_avatar: false,
                    half_life: 0.0,
                    snap: false,
                },
            ) {
                transform = posed;
            }
        };
        // Seed far away, then ask for a distant pose with half-life 0: it must
        // land exactly on it in a single frame.
        frame(Vec3::ZERO, Vec3::new(0.0, 0.0, -1.0));
        let eye = Vec3::new(50.0, 10.0, -20.0);
        let focus = vadd(eye, Vec3::new(0.0, 0.0, -1.0));
        frame(eye, focus);
        assert!(
            vsub(rig.smoothed_eye, eye).length() < 1.0e-5,
            "half-life 0 snaps: {:?}",
            rig.smoothed_eye
        );
    }

    /// A focus that changes into the avatar follow — the `Escape` reset from a
    /// framed object — glides from the eye the camera had, on a straight line
    /// to the rear view, while a settled follow stays rigid.
    ///
    /// The follow eased only the eye's offset from its focus, so the reset
    /// re-applied the eye's offset from the *framed point* to the avatar's
    /// head: on aditi the eye moved 6 m in one frame, then glided in from
    /// there.
    #[test]
    fn a_reset_into_the_follow_glides_from_the_eye_it_had() {
        use super::{CameraRig, apply_pose, vadd, vsub};
        use bevy::prelude::{Time, Transform};
        use std::time::Duration;

        let mut time = Time::default();
        time.advance_by(Duration::from_secs_f32(1.0 / 60.0));
        let mut rig = CameraRig::default();
        let mut transform = Transform::default();
        let mut frame = |eye: Vec3, focus: Vec3, follow_avatar: bool| {
            if let Some(posed) = apply_pose(
                &transform,
                &mut rig,
                &time,
                &PoseTarget {
                    eye,
                    focus,
                    up: Vec3::Y,
                    follow_avatar,
                    half_life: 0.1,
                    snap: false,
                },
            ) {
                transform = posed;
            }
            (rig.smoothed_eye, rig.smoothed_focus)
        };
        // Settled on a framed point 9 m ahead of the avatar's head.
        let point = Vec3::new(135.0, 25.0, -125.0);
        let framed_eye = vadd(point, Vec3::new(-4.0, 2.0, -6.0));
        let _seeded = frame(framed_eye, point, false);
        let head = Vec3::new(128.0, 26.8, -128.0);
        let rear = vadd(head, Vec3::new(-3.0, 0.75, 0.0));

        let mut eyes = vec![framed_eye];
        for _frame in 0..120 {
            let (eye, _focus) = frame(rear, head, true);
            eyes.push(eye);
        }
        let whole = vsub(rear, framed_eye).length();
        for pair in eyes.windows(2) {
            let [from, to] = pair else { continue };
            let step = vsub(*to, *from).length();
            assert!(
                step < 0.15 * whole,
                "the eye moved {step} m in one frame of a {whole} m glide: {from:?} → {to:?}"
            );
        }
        for eye in &eyes {
            let along = vsub(*eye, framed_eye);
            let line = vsub(rear, framed_eye).normalize();
            let off_line = vsub(along, line * along.dot(line)).length();
            assert!(
                off_line < 1.0e-3,
                "the eye leaves the line from where it was to the rear view by {off_line} m"
            );
        }
        let (eye, focus) = frame(rear, head, true);
        assert!(
            vsub(eye, rear).length() < 1.0e-3 && vsub(focus, head).length() < 1.0e-3,
            "the glide ends on the rear view: eye {eye:?}, focus {focus:?}"
        );

        // Settled, the follow is rigid: the avatar moves and the camera moves
        // with it in the same frame, by the same amount.
        let moved = Vec3::new(5.0, 0.0, 0.0);
        let (eye, focus) = frame(vadd(rear, moved), vadd(head, moved), true);
        assert!(
            vsub(eye, vadd(rear, moved)).length() < 1.0e-3
                && vsub(focus, vadd(head, moved)).length() < 1.0e-3,
            "a settled follow moves with the avatar at once: eye {eye:?}, focus {focus:?}"
        );
    }

    /// An app running the focus pick and the third-person orbit in the order
    /// the plugin gives them, with no resolver: a test answers the picks
    /// itself, and so decides how late an answer is.
    fn focus_app() -> bevy::app::App {
        use super::{
            AwaitedFocusPick, CameraMode, CameraTuning, FocusTarget, GpuPickResolved, GpuPicker,
            InputContext, TerrainState, ViewerCamera, focus_on_object, orbit_third_person,
        };
        use crate::input_action::Action;
        use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll};
        use bevy::prelude::*;

        let mut app = App::new();
        app.insert_resource(CameraMode::ThirdPerson)
            .init_resource::<FocusTarget>()
            .init_resource::<AwaitedFocusPick>()
            .init_resource::<GpuPicker>()
            .init_resource::<CameraTuning>()
            .init_resource::<crate::camera_rlv::RlvDistanceHit>()
            .init_resource::<TerrainState>()
            .init_resource::<InputContext>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<ButtonInput<Action>>()
            .init_resource::<AccumulatedMouseMotion>()
            .init_resource::<AccumulatedMouseScroll>()
            .init_resource::<bevy::picking::hover::HoverMap>()
            .add_message::<GpuPickResolved>()
            .add_systems(Update, (focus_on_object, orbit_third_person).chain());
        // No cursor on it, so every pick is at its centre.
        app.world_mut()
            .spawn((Window::default(), bevy::window::PrimaryWindow));
        app.world_mut().spawn((
            ViewerCamera,
            CameraRig::default(),
            Transform::from_xyz(0.0, 2.0, 8.0),
        ));
        // The first frame sees every resource as just changed.
        app.update();
        app
    }

    /// Press `Alt` and the left button for one frame, then let go of the press
    /// edge (the button stays down, as in a drag).
    fn alt_press(app: &mut bevy::app::App) {
        use bevy::prelude::{ButtonInput, KeyCode, MouseButton};
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::AltLeft);
        let mut buttons = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
        buttons.release(MouseButton::Left);
        buttons.clear();
        buttons.press(MouseButton::Left);
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .clear();
    }

    /// Answer click number `click` with a hit at `point` (`None` is a miss),
    /// and run the frame that reads it.
    fn answer_focus(app: &mut bevy::app::App, click: u32, point: Option<Vec3>) {
        use crate::gpu_pick::{GpuPickHit, GpuPickResolved, PickPurpose, PickResolution};
        app.world_mut().write_message(GpuPickResolved {
            purpose: PickPurpose::Focus { click },
            cursor: bevy::math::Vec2::ZERO,
            ray: bevy::prelude::Ray3d::new(Vec3::ZERO, bevy::prelude::Dir3::NEG_Z),
            hit: point.map(|world_point| GpuPickHit {
                resolution: PickResolution::Terrain,
                world_point,
                distance: 1.0,
            }),
        });
        app.update();
    }

    /// The point the camera is focused on, or `None` for the avatar.
    fn focused_point(app: &bevy::app::App) -> Option<Vec3> {
        match *app.world().resource::<super::FocusTarget>() {
            super::FocusTarget::Avatar => None,
            super::FocusTarget::Point(point) => Some(point),
        }
    }

    /// The camera's rig, as it now stands.
    fn focus_rig(app: &mut bevy::app::App) -> Option<CameraRig> {
        let mut rigs = app.world_mut().query::<&CameraRig>();
        rigs.iter(app.world()).next().cloned()
    }

    /// **The eye stays where it is when the answer arrives, not where it was at
    /// the click**: a camera that moved while the pick was in flight is offset
    /// from the point by where it is now.
    #[test]
    fn a_late_focus_answer_keeps_the_eye_where_it_is_now() {
        use bevy::prelude::{Transform, With};
        use pretty_assertions::assert_eq;

        let mut app = focus_app();
        alt_press(&mut app);
        assert_eq!(focused_point(&app), None, "nothing is focused yet");
        let moved = Vec3::new(3.0, 4.0, 5.0);
        let mut cameras = app
            .world_mut()
            .query_filtered::<&mut Transform, With<super::ViewerCamera>>();
        for mut transform in cameras.iter_mut(app.world_mut()) {
            transform.translation = moved;
        }
        let point = Vec3::new(1.0, 1.0, 1.0);
        answer_focus(&mut app, 1, Some(point));
        assert_eq!(focused_point(&app), Some(point));
        assert_eq!(
            focus_rig(&mut app).map(|rig| super::vadd(point, rig.point_offset)),
            Some(moved),
            "the point and its offset give back the eye as it is now"
        );
    }

    /// **A miss leaves the focus as it is, and ends the wait.**
    #[test]
    fn a_focus_miss_keeps_the_focus() {
        use pretty_assertions::assert_eq;

        let mut app = focus_app();
        let point = Vec3::new(1.0, 1.0, 1.0);
        alt_press(&mut app);
        answer_focus(&mut app, 1, Some(point));
        alt_press(&mut app);
        answer_focus(&mut app, 2, None);
        assert_eq!(focused_point(&app), Some(point));
        assert!(
            app.world()
                .resource::<super::AwaitedFocusPick>()
                .pick
                .is_none(),
            "a miss is an answer"
        );
    }

    /// **An answer that is out of date is dropped**: whatever changed the
    /// camera's mode or focus, moved the avatar or moved the scene origin
    /// between the click and its answer wins over the click, even where it has
    /// been undone again by the time the answer arrives. So does a later click.
    #[test]
    fn an_out_of_date_focus_answer_is_dropped() {
        use super::{CameraMode, FocusTarget, TerrainState};
        use crate::input_action::Action;
        use bevy::prelude::*;
        use pretty_assertions::assert_eq;

        /// One thing that can happen between a click and its answer.
        type Happening = (&'static str, fn(&mut App));
        let happenings: [Happening; 5] = [
            ("the avatar moved and stopped", |app| {
                app.world_mut()
                    .resource_mut::<ButtonInput<Action>>()
                    .press(Action::MoveForward);
                app.update();
                app.world_mut()
                    .resource_mut::<ButtonInput<Action>>()
                    .release(Action::MoveForward);
            }),
            ("the camera mode changed and changed back", |app| {
                *app.world_mut().resource_mut::<CameraMode>() = CameraMode::Flycam;
                app.update();
                *app.world_mut().resource_mut::<CameraMode>() = CameraMode::ThirdPerson;
            }),
            ("a reset put the focus on the avatar it was on", |app| {
                *app.world_mut().resource_mut::<FocusTarget>() = FocusTarget::Avatar;
            }),
            ("the scene origin moved", |app| {
                app.world_mut().resource_mut::<TerrainState>().origin =
                    Some(super::RegionHandle(1));
            }),
            ("a second click asked for another pick", alt_press),
        ];
        for (what, happen) in happenings {
            let mut app = focus_app();
            alt_press(&mut app);
            happen(&mut app);
            answer_focus(&mut app, 1, Some(Vec3::ONE));
            assert_eq!(
                focused_point(&app),
                None,
                "{what}, so the first click's answer must be dropped"
            );
        }

        // The control: nothing happened for a while, and the answer counts.
        let mut app = focus_app();
        alt_press(&mut app);
        for _frame in 0..5 {
            app.update();
        }
        answer_focus(&mut app, 1, Some(Vec3::ONE));
        assert_eq!(focused_point(&app), Some(Vec3::ONE));
    }

    /// **A drag does nothing until its click is answered, and then turns around
    /// the new focus**: before the answer it would swing or zoom the old one,
    /// which for the avatar's follow stays changed after the focus returns to
    /// it.
    #[test]
    fn an_alt_drag_waits_for_the_focus_answer() {
        use bevy::input::mouse::AccumulatedMouseMotion;
        use bevy::prelude::Vec2;
        use pretty_assertions::assert_eq;

        let mut app = focus_app();
        let before = focus_rig(&mut app);
        app.world_mut()
            .resource_mut::<AccumulatedMouseMotion>()
            .delta = Vec2::new(40.0, -40.0);
        alt_press(&mut app);
        app.update();
        let held = focus_rig(&mut app);
        assert_eq!(
            held.as_ref().map(|rig| (rig.azimuth, rig.distance)),
            before.as_ref().map(|rig| (rig.azimuth, rig.distance)),
            "the drag is held from the click's own frame on"
        );

        let point = Vec3::new(1.0, 1.0, 1.0);
        answer_focus(&mut app, 1, Some(point));
        let dragged = focus_rig(&mut app);
        assert_eq!(
            dragged.as_ref().map(|rig| (rig.azimuth, rig.distance)),
            before.as_ref().map(|rig| (rig.azimuth, rig.distance)),
            "the follow's own orbit is untouched"
        );
        let still = super::vsub(Vec3::new(0.0, 2.0, 8.0), point);
        assert!(
            dragged.is_some_and(|rig| rig.point_offset.distance(still) > 0.1),
            "and the answer's own frame already turns around the new focus"
        );
    }

    /// **An origin shift moves a point focus and the framed centre together**,
    /// so a framing is still recognised as one, and leaves a follow alone.
    #[test]
    fn an_origin_shift_moves_the_focus_and_the_framed_centre() {
        use super::{FocusTarget, FramedObject, SceneOriginShifted, shift_focus_with_origin};
        use bevy::prelude::{App, Update};
        use pretty_assertions::assert_eq;

        let point = Vec3::new(250.3, 21.7, -128.1);
        let by = Vec3::new(-256.0, 0.0, 256.0);
        for (focus, expected) in [
            (FocusTarget::Point(point), Some(super::vadd(point, by))),
            (FocusTarget::Avatar, None),
        ] {
            let mut app = App::new();
            app.insert_resource(focus)
                .insert_resource(FramedObject {
                    center: point,
                    ..FramedObject::default()
                })
                .add_message::<SceneOriginShifted>()
                .add_systems(Update, shift_focus_with_origin);
            app.world_mut().write_message(SceneOriginShifted(by));
            app.update();
            app.update();
            assert_eq!(focused_point(&app), expected, "moved once, from {focus:?}");
            assert_eq!(
                app.world().resource::<FramedObject>().center,
                super::vadd(point, by),
                "the framed centre moves with it"
            );
        }
    }

    /// The mode toggles switch as expected: mouselook and flycam each toggle into
    /// their mode from third person and back out again. This is the spine of the
    /// seamless transitions, so it is pinned.
    #[test]
    fn mode_toggles_switch_the_camera_mode() {
        use super::{
            Action, CameraMode, FocusTarget, SpacenavInput, ToggleFlycam, ViewerCamera,
            switch_camera_mode,
        };
        use bevy::prelude::*;
        use pretty_assertions::assert_eq;

        // Toggle `action` from `start` and assert the mode lands on `want`.
        let run = |start: CameraMode, action: Action, want: CameraMode| {
            let mut app = App::new();
            app.insert_resource(start)
                .init_resource::<FocusTarget>()
                .init_resource::<ButtonInput<Action>>()
                .init_resource::<SpacenavInput>()
                .add_message::<ToggleFlycam>()
                .add_systems(Update, switch_camera_mode);
            app.world_mut()
                .spawn((ViewerCamera, CameraRig::default(), Transform::default()));
            app.world_mut()
                .resource_mut::<ButtonInput<Action>>()
                .press(action);
            app.update();
            assert_eq!(
                *app.world().resource::<CameraMode>(),
                want,
                "{start:?} + {action:?} should give {want:?}"
            );
        };

        run(
            CameraMode::ThirdPerson,
            Action::ToggleMouselook,
            CameraMode::Mouselook,
        );
        run(
            CameraMode::Mouselook,
            Action::ToggleMouselook,
            CameraMode::ThirdPerson,
        );
        run(
            CameraMode::ThirdPerson,
            Action::ToggleFlycam,
            CameraMode::Flycam,
        );
        run(
            CameraMode::Flycam,
            Action::ToggleFlycam,
            CameraMode::ThirdPerson,
        );
    }

    /// **A [`ToggleFlycam`] request is the same switch, from either side** — and
    /// it seeds and resnaps the rig exactly as the other two sources do.
    ///
    /// This is the menu entry's channel (World ▸ Photo and Video ▸ Joystick
    /// Flycam and its `Alt+Shift+F`). Before it, the only way into the flycam in
    /// an ordinary session was the 6-DOF device's first button — so a stray press
    /// of a puck on the desk reassigned the whole movement cluster from the avatar
    /// to the camera, and the keyboard offered no way back
    /// (viewer-wasd-moves-flycam-in-world). The point of the test is the **round
    /// trip**: in on one request, out on the next.
    #[test]
    fn a_toggle_flycam_request_enters_and_leaves_the_flycam() {
        use super::{
            Action, CameraMode, FocusTarget, SpacenavInput, ToggleFlycam, ViewerCamera,
            switch_camera_mode,
        };
        use bevy::prelude::*;
        use pretty_assertions::assert_eq;

        let mut app = App::new();
        app.init_resource::<CameraMode>()
            .init_resource::<FocusTarget>()
            .init_resource::<ButtonInput<Action>>()
            .init_resource::<SpacenavInput>()
            .add_message::<ToggleFlycam>()
            .add_systems(Update, switch_camera_mode);
        // A rig already seeded, so `resnap` on the way out is observable.
        app.world_mut().spawn((
            ViewerCamera,
            CameraRig {
                seeded: true,
                ..CameraRig::default()
            },
            Transform::default(),
        ));
        // Nothing asked yet: a frame on its own must not change the mode.
        app.update();
        assert_eq!(
            *app.world().resource::<CameraMode>(),
            CameraMode::ThirdPerson,
            "an idle frame leaves the camera in third person"
        );

        app.world_mut().write_message(ToggleFlycam);
        app.update();
        assert_eq!(
            *app.world().resource::<CameraMode>(),
            CameraMode::Flycam,
            "the request enters the flycam"
        );

        app.world_mut().write_message(ToggleFlycam);
        app.update();
        assert_eq!(
            *app.world().resource::<CameraMode>(),
            CameraMode::ThirdPerson,
            "the next request leaves it again — the entry is its own off switch"
        );
        assert!(
            matches!(*app.world().resource::<FocusTarget>(), FocusTarget::Avatar),
            "…refocused on the avatar"
        );
        let mut rigs = app.world_mut().query::<&CameraRig>();
        assert_eq!(
            rigs.iter(app.world()).next().map(|rig| rig.seeded),
            Some(false),
            "…and un-seeded, so the return warps rather than flying through the scene"
        );
    }

    /// `Escape` out of flycam **warps** to the rear view, exactly as the flycam
    /// toggle does, and `Escape` from the other two modes keeps gliding.
    ///
    /// The flycam pose and the follow pose are unrelated, so an interpolation
    /// between them flies the camera through the scene — which is why
    /// `toggle_flycam` resnaps. `reset_camera_view` reached third person by the
    /// same door and did not, so leaving flycam by `Escape` glided where leaving it
    /// by the toggle warped. Mouselook and a plain third-person reset stay seeded:
    /// those poses *are* related and the glide is the seamless transition.
    #[test]
    fn escape_warps_out_of_flycam_but_glides_out_of_the_rest() {
        use super::{CameraMode, FocusTarget, InputContext, ViewerCamera, reset_camera_view};
        use bevy::prelude::*;
        use pretty_assertions::assert_eq;

        // Press `Escape` from `start` with an already-seeded rig and hand back the
        // rig it left behind — `seeded` says whether the next frame glides.
        let escape_from = |start: CameraMode| -> Option<CameraRig> {
            let mut app = App::new();
            app.insert_resource(start)
                .init_resource::<FocusTarget>()
                .init_resource::<InputContext>()
                .init_resource::<ButtonInput<KeyCode>>()
                .add_systems(Update, reset_camera_view);
            let rig = CameraRig {
                seeded: true,
                ..CameraRig::default()
            };
            app.world_mut().spawn((ViewerCamera, rig));
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::Escape);
            app.update();
            assert_eq!(
                *app.world().resource::<CameraMode>(),
                CameraMode::ThirdPerson,
                "escape from {start:?} lands in third person"
            );
            let mut rigs = app.world_mut().query::<&CameraRig>();
            rigs.iter(app.world()).next().cloned()
        };

        // Whichever mode it came from, `Escape` resets the orbit; only flycam warps.
        for (start, want_seeded, note) in [
            (
                CameraMode::Flycam,
                false,
                "escape out of flycam warps instead of flying through the scene",
            ),
            (
                CameraMode::Mouselook,
                true,
                "escape out of mouselook keeps the zoom-through glide",
            ),
            (
                CameraMode::ThirdPerson,
                true,
                "a plain orbit reset glides back",
            ),
        ] {
            let rig = escape_from(start);
            assert_eq!(
                rig.as_ref().map(|rig| rig.seeded),
                Some(want_seeded),
                "{note}"
            );
            assert!(
                rig.is_some_and(|rig| (rig.azimuth - CameraRig::default().azimuth).abs() < 1.0e-6),
                "escape resets the orbit whichever mode it came from ({start:?})"
            );
        }
    }

    /// A settled pose is not written again: `apply_pose` hands back `None` once the
    /// eased pose is within the settle epsilons of the transform the camera already
    /// holds, so the `Mut<Transform>` is never dereferenced and the camera stops
    /// marking itself `Changed` every frame while parked. A `snap` still writes.
    #[test]
    fn a_settled_pose_is_not_written_again() {
        use super::{CameraRig, SMOOTH_HALF_LIFE, apply_pose, vadd};
        use bevy::prelude::{Time, Transform};
        use pretty_assertions::assert_eq;
        use std::time::Duration;

        let mut time = Time::default();
        time.advance_by(Duration::from_secs_f32(1.0 / 60.0));
        let mut rig = CameraRig::default();
        let mut transform = Transform::default();
        let eye = Vec3::new(10.0, 2.0, -5.0);
        let focus = vadd(eye, Vec3::NEG_Z);

        // Ease onto a parked pose until the writes stop, then assert they stay
        // stopped: the smoothing is asymptotic, so "stopped" is the guard working,
        // not the maths landing exactly.
        let mut wrote_in_a_row = 0_u32;
        for _frame in 0..600 {
            if let Some(posed) = apply_pose(
                &transform,
                &mut rig,
                &time,
                &PoseTarget {
                    eye,
                    focus,
                    up: Vec3::Y,
                    follow_avatar: false,
                    half_life: SMOOTH_HALF_LIFE,
                    snap: false,
                },
            ) {
                transform = posed;
                wrote_in_a_row = 0;
            } else {
                wrote_in_a_row += 1;
                if wrote_in_a_row >= 10 {
                    break;
                }
            }
        }
        assert_eq!(
            wrote_in_a_row, 10,
            "a parked camera settles and stops rewriting its transform"
        );

        // Moving the target again writes, and a snap writes even onto a pose the
        // camera is already sitting on.
        assert!(
            apply_pose(
                &transform,
                &mut rig,
                &time,
                &PoseTarget {
                    eye: vadd(eye, Vec3::new(5.0, 0.0, 0.0)),
                    focus: vadd(focus, Vec3::new(5.0, 0.0, 0.0)),
                    up: Vec3::Y,
                    follow_avatar: false,
                    half_life: SMOOTH_HALF_LIFE,
                    snap: false,
                },
            )
            .is_some(),
            "a moved target writes again"
        );
        assert!(
            apply_pose(
                &transform,
                &mut rig,
                &time,
                &PoseTarget {
                    eye: transform.translation,
                    focus: vadd(transform.translation, transform.forward().as_vec3()),
                    up: Vec3::Y,
                    follow_avatar: false,
                    half_life: SMOOTH_HALF_LIFE,
                    snap: true,
                },
            )
            .is_some(),
            "a snap is a deliberate discontinuity and always writes"
        );
    }

    /// A rotation has not moved from itself, and a real turn still registers.
    ///
    /// The first half is not as trivial as it looks: spelled the obvious way —
    /// `Quat::angle_between` — an `f32` quaternion compared against *itself*
    /// reports ~8e-4 rad, because `acos` near `dot == 1` amplifies the ~6e-8 of
    /// `f32` resolution left there. That is above [`CAMERA_SETTLE_ROT_EPSILON`],
    /// so the settle test could never be satisfied and the camera rewrote (and
    /// `Changed`-marked) its transform on every frame it stood still.
    #[test]
    fn a_rotation_has_not_moved_from_itself() {
        use super::{CAMERA_SETTLE_ROT_EPSILON, rotation_moved};
        use bevy::prelude::{Quat, Transform};

        // A pose a camera actually holds, not a hand-written unit quaternion.
        let rotation = Transform::from_translation(Vec3::new(20.0, 5.0, -32.0))
            .looking_at(Vec3::new(20.0, 3.0, -40.0), Vec3::Y)
            .rotation;
        assert!(
            !rotation_moved(rotation, rotation, CAMERA_SETTLE_ROT_EPSILON),
            "a rotation has not moved from itself"
        );
        assert!(
            rotation_moved(
                rotation,
                rotation * Quat::from_rotation_y(0.01),
                CAMERA_SETTLE_ROT_EPSILON,
            ),
            "and half a degree of turn is a move"
        );
    }

    /// A parked third-person camera stops marking its `Transform` as changed.
    ///
    /// `apply_pose` has always guarded the *value* write, but the call site passed
    /// `&mut transform` — and `Mut<Transform>`'s first mutable deref marks the
    /// component changed whatever the callee then decides. So the guard only ever
    /// saved the assignment, never the `Changed` flag, and every change-driven
    /// consumer that gates on camera movement saw a camera that moved every frame.
    /// `apply_pose` now hands the pose back and the system writes it inside the
    /// `if`, which is what this pins.
    #[test]
    fn a_parked_third_person_camera_stops_marking_itself_changed() {
        use super::{
            CameraAim, CameraMode, CameraTuning, FocusTarget, ViewerCamera, position_camera,
        };
        use bevy::prelude::*;
        use pretty_assertions::assert_eq;
        use sl_client_bevy::SlIdentity;
        use sl_viewer_kit::raycast_index::{DynamicColliders, StaticRaycastIndex};
        use sl_viewer_world_api::{AvatarState, ObjectState};
        use std::time::Duration;

        /// How many frames marked the camera's `Transform` as changed.
        #[derive(Resource, Default)]
        struct Writes(u32);

        fn count_writes(
            mut writes: ResMut<Writes>,
            cameras: Query<(), (With<ViewerCamera>, Changed<Transform>)>,
        ) {
            writes.0 += u32::try_from(cameras.iter().count()).unwrap_or(u32::MAX);
        }

        let mut app = App::new();
        // A focus *point* rather than the avatar: the follow-the-avatar branch
        // needs a whole rigged agent, and the smoothing under test is the same.
        app.insert_resource(CameraMode::ThirdPerson)
            .insert_resource(FocusTarget::Point(Vec3::new(20.0, 3.0, -40.0)))
            .init_resource::<CameraTuning>()
            .init_resource::<crate::camera_rlv::RlvDistanceHit>()
            .init_resource::<SlIdentity>()
            .init_resource::<AvatarState>()
            .init_resource::<ObjectState>()
            .init_resource::<crate::sit_camera::SitCamera>()
            .init_resource::<Time>()
            .init_resource::<StaticRaycastIndex>()
            .init_resource::<DynamicColliders>()
            .init_resource::<super::FramedObject>()
            .init_resource::<CameraAim>()
            .init_resource::<sl_viewer_world_api::AvatarControls>()
            .init_resource::<Writes>()
            .add_systems(Update, (position_camera, count_writes).chain());
        // A non-zero eye offset from the focus point, so the look direction is
        // well-defined rather than the degenerate fully-zoomed-in case.
        let rig = CameraRig {
            point_offset: Vec3::new(0.0, 2.0, 8.0),
            ..CameraRig::default()
        };
        app.world_mut()
            .spawn((ViewerCamera, rig, Transform::default()));

        // Run a stretch of frames and report how many of them marked the camera's
        // `Transform` changed.
        let run = |app: &mut App, frames: u32| -> u32 {
            app.world_mut().resource_mut::<Writes>().0 = 0;
            for _frame in 0..frames {
                app.world_mut()
                    .resource_mut::<Time>()
                    .advance_by(Duration::from_secs_f32(1.0 / 60.0));
                app.update();
            }
            app.world().resource::<Writes>().0
        };

        // Frame one seeds (an unseeded rig snaps, and the freshly spawned component
        // is `Changed` regardless); nothing after it moves, so nothing after it
        // writes. Before the fix this was 600.
        assert_eq!(
            run(&mut app, 600),
            1,
            "a camera parked on a fixed focus point writes once and then stays quiet"
        );

        // Moving the focus makes it glide again — the guard must not freeze the
        // camera — and then settle back to silence.
        app.world_mut()
            .insert_resource(FocusTarget::Point(Vec3::new(-15.0, 9.0, 12.0)));
        let gliding = run(&mut app, 600);
        assert!(
            (2..600).contains(&gliding),
            "a moved focus glides and then settles: {gliding} write(s) in 600 frames"
        );
        assert_eq!(
            run(&mut app, 60),
            0,
            "and the settled camera marks itself changed on no frame at all"
        );
    }

    /// A flycam sitting still with a level horizon stops writing its transform.
    ///
    /// AutoLeveling slerps toward the level orientation every frame, and a slerp
    /// approaches its target asymptotically, so the unguarded write marked the
    /// camera `Changed` on every single frame of an idle flycam — the same
    /// invariant `apply_pose` documents for the other two modes.
    #[test]
    fn an_idle_level_flycam_stops_writing_its_transform() {
        use super::{
            Action, CameraMode, CameraSpin, FlycamAxisSettings, FlycamSmoothing, InputContext,
            SpacenavInput, ViewerCamera, drive_flycam,
        };
        use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll};
        use bevy::prelude::*;
        use pretty_assertions::assert_eq;
        use std::time::Duration;

        /// How many frames marked the camera's `Transform` as changed.
        #[derive(Resource, Default)]
        struct Writes(u32);

        fn count_writes(
            mut writes: ResMut<Writes>,
            cameras: Query<(), (With<ViewerCamera>, Changed<Transform>)>,
        ) {
            writes.0 += u32::try_from(cameras.iter().count()).unwrap_or(u32::MAX);
        }

        let mut app = App::new();
        app.insert_resource(CameraMode::Flycam)
            .init_resource::<ButtonInput<Action>>()
            .init_resource::<SpacenavInput>()
            .init_resource::<FlycamAxisSettings>()
            .init_resource::<CameraSpin>()
            .init_resource::<Time>()
            .init_resource::<AccumulatedMouseMotion>()
            // The flycam reads its input through `CameraInput`, which is the whole
            // pointer + keyboard state every camera control shares.
            .init_resource::<AccumulatedMouseScroll>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<InputContext>()
            .init_resource::<FlycamSmoothing>()
            .init_resource::<Writes>()
            .add_systems(Update, (drive_flycam, count_writes).chain());
        // A level camera: identity leaves `right` on `+X` (horizontal) and `forward`
        // on `-Z`, which is exactly what AutoLeveling converges to.
        app.world_mut().spawn((ViewerCamera, Transform::default()));

        for _frame in 0..10 {
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(Duration::from_secs_f32(1.0 / 60.0));
            app.update();
        }
        // The spawn frame is the one legitimate write (a freshly inserted component
        // is `Changed`); every frame after it must be silent.
        assert_eq!(
            app.world().resource::<Writes>().0,
            1,
            "an idle level flycam writes its transform only on the spawn frame"
        );

        // And a rolled camera still levels: the guard must not freeze the horizon.
        let rolled = Quat::from_rotation_z(0.5);
        let mut cameras = app
            .world_mut()
            .query_filtered::<&mut Transform, With<ViewerCamera>>();
        for mut transform in cameras.iter_mut(app.world_mut()) {
            transform.rotation = rolled;
        }
        for _frame in 0..120 {
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(Duration::from_secs_f32(1.0 / 60.0));
            app.update();
        }
        let mut cameras = app
            .world_mut()
            .query_filtered::<&Transform, With<ViewerCamera>>();
        let transform = cameras.iter(app.world()).next().copied();
        assert!(
            transform.is_some_and(|transform| transform.rotation.angle_between(rolled) > 0.1),
            "AutoLeveling still eases a rolled horizon back to level: {transform:?}"
        );
        assert!(
            transform.is_some_and(|transform| transform.right().as_vec3().y.abs() < 1.0e-2),
            "the levelled camera's right axis is horizontal: {transform:?}"
        );
    }
}
