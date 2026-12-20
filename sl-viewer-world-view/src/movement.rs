//! Keyboard controls that walk / turn / fly the agent's **own** avatar, distinct
//! from the WASD + mouse debug fly-camera (which only moves the viewpoint).
//!
//! Second Life avatar motion is entirely simulator-authoritative: the client does
//! not move the body itself, it advertises *intent* in the `AgentUpdate` message —
//! a set of [`ControlFlags`] (walk forward / back, ascend / descend, fly) plus the
//! body facing the walk direction follows — and the simulator moves the avatar and
//! streams the resulting motion back as `ObjectUpdate`s. Those updates are exactly
//! what the P31.4 avatar dead-reckoner (`drive_avatar_motion`(crate::physics))
//! extrapolates between, so driving the own avatar with these controls is also how
//! that path is exercised live.
//!
//! The controls live on keys the fly-camera does not use, so both work at once with
//! no mode switch:
//!
//! - **↑ / ↓** — walk forward / back ([`ControlFlags::AT_POS`] / [`AT_NEG`]).
//! - **← / →** — turn the body left / right (client-tracked heading, sent as the
//!   `AgentUpdate` body rotation the walk direction follows).
//! - **PageUp / PageDown** — ascend / descend ([`UP_POS`] / [`UP_NEG`], while flying).
//!   Holding **PageUp** also *starts* flying (P31.16), once held past a short
//!   threshold and if the region / parcel permit it — a quick tap does not,
//!   matching the reference viewer's hold-to-fly. The hop the simulator answers the
//!   first ascend bit with does not cancel it: the take-off is decided by the hold
//!   alone, never by whether the avatar is still on the ground by then.
//! - **F** — toggle flying ([`ControlFlags::FLY`]). Flight also stops itself on
//!   landing (P31.11): descending onto the ground with no ascend key held drops
//!   the fly intent so the avatar stands rather than hovering; **F** takes off again.
//! - **Shift + ↑ / ↓** — run ([`ControlFlags::FAST_AT`]).
//!
//! There is no stop key: the control flags are recomputed from the currently-held
//! keys every frame, so releasing a key drops its flag and the avatar stops.
//!
//! Because the simulator's keep-alive loop re-sends the last advertised controls
//! automatically, the viewer only emits a command when the intent *changes* — a
//! [`Command::SetControls`] when the flag set changes and a [`Command::SetRotation`]
//! (throttled) while turning — rather than every frame.
//!
//! [`AT_NEG`]: ControlFlags::AT_NEG
//! [`UP_POS`]: ControlFlags::UP_POS
//! [`UP_NEG`]: ControlFlags::UP_NEG

use bevy::prelude::*;
use sl_client_bevy::{Command, ControlFlags, Rotation, SlAgentParcel, SlCommand, SlIdentity};

use crate::camera::CameraAim;
use crate::input_action::Action;
use sl_viewer_spacenav::{
    AvatarAxisSettings, AvatarNavDrive, AvatarNavSmoothing, SpacenavInput, avatar_nav_drive,
};

use sl_viewer_world_api::AvatarState;
use sl_viewer_world_api::TerrainState;
use sl_viewer_world_api::rlv_gate::RlvGate;
use sl_viewer_world_api::{
    AvatarControls, AvatarMotion, CameraMode, DoubleTapRun, ROTATION_SEND_INTERVAL_SECS, WorldPhase,
};

/// Avatar movement's own scheduling: walk / turn / fly the own avatar from the
/// movement actions (viewer-input-action-map).
///
/// The simulator moves the avatar and the P31.4 dead-reckoner smooths the
/// returned motion; the camera itself is driven by [`crate::camera::CameraPlugin`].
/// Actions are already gated on focus by the action map, so no `run_if` is
/// needed. The advertised intent is published as
/// [`WorldPhase::AvatarControlsDriven`] so the object layer's client-side
/// locomotion animations can order against it without naming this system.
#[derive(Debug, Default)]
pub struct AvatarMovementPlugin;

impl Plugin for AvatarMovementPlugin {
    fn build(&self, app: &mut App) {
        // The tuning is this module's own resource — the preferences UI only
        // *refreshes* it from the settings store — and the 6-DOF device state and
        // its avatar sensitivities are published by `SpacenavPlugin`, which a host
        // may legitimately leave out. Every default here is the reference
        // behaviour (`MovementTuning::default` is today's constants; a defaulted
        // `SpacenavInput` is a centred, un-pressed device), so the driver declares
        // the reads it makes rather than requiring either plugin. `init_resource`
        // is idempotent, so where those plugins are present they still own these.
        app.init_resource::<sl_viewer_world_api::AvatarControls>()
            .init_resource::<MovementTuning>()
            .init_resource::<SpacenavInput>()
            .init_resource::<AvatarAxisSettings>()
            .init_resource::<AvatarNavSmoothing>()
            .add_systems(
                Update,
                // Before the dead-reckoner: it draws the own avatar facing the
                // heading this driver holds, so this frame's turn is this frame's
                // body rather than last frame's.
                drive_avatar_controls
                    .in_set(WorldPhase::AvatarControlsDriven)
                    .before(crate::physics::drive_avatar_motion),
            )
            // The arrival slam (`crate::arrival`) belongs to the same concern — which
            // way the own avatar faces — and feeds this driver's heading, so it is
            // wired here rather than by the viewer. It sits between the avatar object
            // fold and the dead-reckoner that poses the anchor from what it finds,
            // and **before this driver**: both hold `AvatarControls`, so without that
            // edge the frame the forced heading is taken in — and therefore the frame
            // the arrival facing is stated to the simulator — would be whichever way
            // the scheduler happened to resolve the ambiguity.
            .add_systems(
                Update,
                crate::arrival::slam_arrival_facing
                    .after(sl_viewer_world_avatar::avatars::update_avatar_objects)
                    .before(crate::physics::drive_avatar_motion)
                    .before(drive_avatar_controls),
            );
    }
}

/// How fast the ← / → keys turn the avatar's heading, in radians per second
/// (~183°/s — a brisk turn that feels responsive rather than sluggish).
const TURN_RATE_RAD_PER_SEC: f32 = 3.2;

/// The slack (metres) above the stricter avatar ground floor still counted as
/// "on / very close to the ground" for the P31.11 auto-stop-flying-on-landing
/// rule — a small margin so flight ends as the avatar settles onto the surface
/// rather than only once its reported position reaches the floor exactly.
const LANDING_HEIGHT_MARGIN_M: f32 = 0.5;

/// The vertical speed (metres/second, negative = downward) below which the avatar
/// counts as descending for the P31.11 landing check when no descend key is held.
/// A tiny negative threshold (rather than `< 0.0`) ignores dead-reckoning jitter so
/// level low-altitude flight is not mistaken for a descent onto the ground.
const LANDING_DESCENT_SPEED_MPS: f32 = -0.1;

/// How long (seconds) the ascend key must be held before flight auto-engages
/// (P31.16), matching the reference viewer's `FLY_TIME` — a quick tap is a jump /
/// hop, a sustained hold takes off. It also debounces the take-off from the
/// P31.11 auto-land, so a landing does not instantly re-launch.
const TAKE_OFF_HOLD_SECS: f32 = 0.5;

/// How many frames the ascend key must have been held, on top of
/// [`TAKE_OFF_HOLD_SECS`], before flight auto-engages — the reference's
/// `FLY_FRAMES`, which `agent_jump` tests alongside `FLY_TIME`. At an ordinary
/// frame rate the seconds threshold is the binding one; the frame count is what
/// keeps a single stalled frame longer than `FLY_TIME` from turning a tap into a
/// take-off.
const TAKE_OFF_HOLD_FRAMES: u32 = 4;

/// The window (seconds) within which a second tap of the same walk key counts as
/// a double-tap for tap-tap-hold-to-run. Deliberately its own constant — the
/// *mouse* double-click interval has its own consolidation task
/// (`viewer-consolidate-double-click-interval`) and this is a keyboard gesture.
const DOUBLE_TAP_RUN_WINDOW_SECS: f32 = 0.3;

/// The user-tunable movement parameters, refreshed every frame from the typed
/// settings store by the camera & movement preferences tab
/// (`sl_viewer_preferences::preferences_camera_move`). The defaults reproduce the module
/// constants / established behaviour, so a run without a settings store (the
/// gallery, headless tests) behaves as before — except
/// [`allow_tap_tap_hold_run`](Self::allow_tap_tap_hold_run), a new gesture that
/// ships enabled to match the reference default.
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct MovementTuning {
    /// How fast the ← / → keys turn the avatar's heading, radians per second —
    /// replaces the fixed `TURN_RATE_RAD_PER_SEC`.
    pub turn_rate_rad_per_sec: f32,
    /// Whether double-tapping and holding a walk key runs — the reference's
    /// `AllowTapTapHoldRun`.
    pub allow_tap_tap_hold_run: bool,
    /// Whether holding the ascend key auto-engages flight
    /// (P31.16) — the reference's `AutomaticFly`. Off, only the explicit fly
    /// toggle starts flying; auto-land (P31.11) stays on either way, as the
    /// reference does.
    pub automatic_fly: bool,
}

impl Default for MovementTuning {
    /// Today's constants / behaviour (tap-tap-hold-run enabled, the reference
    /// default).
    fn default() -> Self {
        Self {
            turn_rate_rad_per_sec: TURN_RATE_RAD_PER_SEC,
            allow_tap_tap_hold_run: true,
            automatic_fly: true,
        }
    }
}

/// Advance one walk key's tap-tap-hold-to-run state by a frame and return
/// whether it is running: a fresh press within
/// [`DOUBLE_TAP_RUN_WINDOW_SECS`] of the previous one latches the run, and the
/// latch holds until the key is released. Pure, so the gesture is
/// unit-testable frame by frame.
fn double_tap_run(state: &mut DoubleTapRun, just_pressed: bool, held: bool, dt: f32) -> bool {
    if !held {
        state.latched = false;
    }
    if just_pressed {
        if state.since_last_tap <= DOUBLE_TAP_RUN_WINDOW_SECS {
            state.latched = true;
        }
        state.since_last_tap = 0.0;
    } else {
        state.since_last_tap += dt;
    }
    state.latched && held
}

/// A Second Life body [`Rotation`] for a heading `yaw` (radians about the up axis):
/// a unit quaternion turning about Second Life's Z.
#[must_use]
pub(crate) fn rotation_from_yaw(yaw: f32) -> Rotation {
    let (sin, cos) = (yaw * 0.5).sin_cos();
    Rotation {
        x: 0.0,
        y: 0.0,
        z: sin,
        s: cos,
    }
}

/// What the movement drive reads its **input** from, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the bound actions, the
/// SpaceNavigator's axes with their settings and feathered state, and the user's
/// movement tuning that says what each means.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub(crate) struct MovementInput<'w> {
    /// The bound movement actions.
    actions: Res<'w, ButtonInput<Action>>,
    /// The SpaceNavigator's raw axes.
    spacenav: Res<'w, SpacenavInput>,
    /// The dead zone / scale / feathering applied to them.
    avatar_axes: Res<'w, AvatarAxisSettings>,
    /// The feathered per-frame device contribution.
    nav_smoothing: ResMut<'w, AvatarNavSmoothing>,
    /// The user's movement settings (tap-tap-hold run, turn rate, auto-fly).
    tuning: Res<'w, MovementTuning>,
}

/// The world state the movement drive is gated and seeded by, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): who we are, the avatar
/// mirror the own body is found in, the terrain the landing check reads, the
/// parcel's fly permission and our seat, and the away presence folded into the
/// control word.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub(crate) struct MovementWorld<'w, 's> {
    /// What RLV leaves of flying, jumping and running (`@fly`, `@jump`,
    /// `@temprun`).
    rlv: RlvGate<'w, 's>,
    /// Our own agent.
    identity: Res<'w, SlIdentity>,
    /// The avatar mirror: our body root and seat state.
    avatars: Res<'w, AvatarState>,
    /// The terrain, for the ground under the avatar.
    terrain: Res<'w, TerrainState>,
    /// The parcel's fly permission and what we are seated on.
    agent: Res<'w, SlAgentParcel>,
    /// Our away state, which rides along in the same control word.
    presence: Option<Res<'w, sl_viewer_social::PresenceState>>,
}

/// Where the camera is looking, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the mode that decides what
/// the actions mean, and the mouselook aim the body turns to follow.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub(crate) struct CameraGaze<'w> {
    /// The active camera mode.
    mode: Res<'w, CameraMode>,
    /// The published mouselook aim.
    aim: Res<'w, CameraAim>,
}

/// Read the movement **actions** ([`crate::input_action`]) each frame and advertise
/// the avatar's intent to the simulator: the [`ControlFlags`] for the held walk /
/// fly actions (emitted only when they change) and, while turning, the body
/// rotation the walk direction follows (throttled). The simulator moves the avatar
/// and streams it back for the P31.4 dead-reckoner to extrapolate.
///
/// The actions mean different things by camera mode, deliberately close to the
/// reference so scripted vehicles behave:
///
/// - **Flycam** — the camera moves on its own keys (`Action::Flycam*`, the WASD
///   cluster) and the 6-DOF device, so neither reaches this driver; the avatar
///   keys still drive the avatar exactly as in third person, as the reference's
///   flycam leaves the keyboard to the avatar. A flying avatar with no key held
///   keeps `FLY` and hovers, so switching the camera never drops it.
/// - **Seated on a vehicle** — left / right (or the SpaceNavigator's twist) send the
///   **yaw** control bits that *steer the vehicle*, never turning the avatar body,
///   while forward / back and up / down send their control bits unchanged — so the
///   device drives a vehicle through the very same `AgentUpdate` a script sees from
///   the keys. Crucially this holds through a region / corner crossing: our session
///   keeps the seat across the border (unlike the reference, whose transient unseat
///   there is what flips the keys back to avatar-turn and orbits the camera), so
///   [`SlAgentParcel::seated_on`] stays set and the steering never reverts
///   mid-crossing.
/// - **Mouselook** — the mouse turns the body (its heading follows
///   [`CameraAim`]), so left / right *strafe* instead.
/// - **Third person** — left / right turn the avatar heading, the classic default.
///
/// The **SpaceNavigator** ([`sl_viewer_spacenav`]) composes with the keyboard here the
/// way the reference `LLViewerJoystick::moveAvatar` composes with the keys: its
/// forward axis walks (either source moving the avatar, neither blocking the other),
/// its up axis flies up / down exactly as PageUp / PageDown do, and its twist turns
/// the body. It only drives the avatar when flycam is off (in flycam it drives the
/// camera instead, via `crate::camera::drive_flycam`), as the reference's
/// `LLViewerJoystick` calls `moveFlycam` *instead of* `moveAvatar`.
///
/// [`SlAgentParcel::seated_on`]: sl_client_bevy::AgentParcel::seated_on
pub(crate) fn drive_avatar_controls(
    mut input: MovementInput,
    world: MovementWorld,
    gaze: CameraGaze,
    time: Res<Time>,
    motions: Query<(Ref<AvatarMotion>, &Transform)>,
    mut controls: ResMut<AvatarControls>,
    mut writer: MessageWriter<SlCommand>,
) {
    // The away bit rides along with the movement bits: the reference keeps
    // `AGENT_CONTROL_AWAY` in the same control word across its per-frame reset
    // (`LLAgent::resetControlFlags`), so it is folded in here rather than sent
    // by a second writer that would fight this one for the field.
    let away_bit = if world.presence.is_some_and(|presence| presence.is_away()) {
        ControlFlags::AWAY
    } else {
        ControlFlags::empty()
    };
    // The reference clamps the frame time so a big frame-rate drop does not make a
    // huge feathered turn jump.
    let dt = time.delta_secs().min(0.2);

    // The SpaceNavigator's walk / fly / turn contribution this frame (empty when no
    // device is connected — the axes are zero), composed with the keyboard below.
    // In flycam the device flies the camera (`crate::camera::drive_flycam`) and
    // contributes nothing here; the keyboard's avatar keys still do, since the
    // flycam's own keys are separate actions this driver never reads.
    let nav = if *gaze.mode == CameraMode::Flycam {
        AvatarNavDrive::default()
    } else {
        avatar_nav_drive(
            &input.spacenav,
            &input.avatar_axes,
            &mut input.nav_smoothing,
            dt,
        )
    };

    let seated = world.agent.seated_on.is_some();
    let mouselook = *gaze.mode == CameraMode::Mouselook;

    // The own avatar's authoritative motion (facing, vertical speed, ground floor),
    // used to seed the walk heading and to auto-stop flying on landing.
    let own_anchor = world
        .identity
        .agent_id
        .and_then(|own| world.avatars.body_root_of(own))
        .and_then(|anchor| motions.get(anchor).ok());
    let own_motion = own_anchor.as_ref().map(|(motion, _transform)| motion);

    // While the body rides a seat, the held heading is the way the seat turns it.
    // The held heading is what the standing body is drawn facing
    // (`AvatarControls::held_heading`), and a seat turns the body without this
    // driver turning the heading — so a heading held across a sit is stale by
    // however far the seat faced away from it. The reference takes the seated
    // body's world facing into its agent frame on the way off the seat
    // (`LLVOAvatar::getOffObject` → `gAgent.resetAxes`) and states it in its next
    // `AgentUpdate`; here the heading follows the seated anchor's world facing
    // (written from the seat by `place_seated_avatars`) for as long as it sits, so
    // the frame it stands the heading already is that facing, and it is stated
    // once — the simulator would otherwise keep the pre-sit one the keep-alive
    // re-sends. Not the simulator's own report of the stand: that is not the
    // seated facing, and seeding from it stood the avatar up facing somewhere else.
    let body_seated = world
        .identity
        .agent_id
        .is_some_and(|own| world.avatars.is_seated(own));
    if body_seated {
        if let Some((_motion, transform)) = &own_anchor
            && let Some(yaw) = seated_heading(transform.rotation)
        {
            controls.yaw = yaw;
            controls.seeded = true;
        }
        controls.sent_initial_rotation = false;
    } else if !controls.seeded
        && let Some(motion) = own_motion
    {
        // Seed the walk heading from the own avatar's reported facing the first time
        // it is available, so the first step keeps its orientation instead of
        // snapping.
        controls.yaw = motion.yaw();
        controls.seeded = true;
    }

    // The one time a report turns the held heading: the simulator is steering the
    // agent (`FLAGS_SERVER_AUTOPILOT` — a walk to a seat, a server autopilot), so
    // the facing it reports is the one to hold. The reference's `gAgent.rotate` on
    // the same flag. Taken as a forced heading so it is also stated back at once.
    if let Some(motion) = own_motion
        && motion.is_changed()
        && motion.is_server_autopiloted()
    {
        controls.forced_heading = Some(motion.yaw());
    }

    // Ascend / descend from PageUp / PageDown or the SpaceNavigator's up axis (a
    // lift ascends, a press descends — the same intent as the keys), so the two
    // sources compose and either flies the avatar up or down.
    let ascend = input.actions.pressed(Action::MoveUp) || nav.vertical > 0;
    let descend = input.actions.pressed(Action::MoveDown) || nav.vertical < 0;

    // Flight is an avatar concern, not a vehicle one: skip the whole fly toggle /
    // take-off / auto-land machinery while seated (the vehicle owns vertical motion
    // via the up/down control bits below).
    // `@fly` refuses taking off and lands an avatar already in the air, as the
    // reference's `setFlying` and `RlvUIEnabler::onToggleMovement` do.
    let rlv_can_fly = world.rlv.allows(|rlv| rlv.can_fly());
    if !seated {
        // The fly action toggles flying.
        if input.actions.just_pressed(Action::ToggleFly) {
            if controls.flying || rlv_can_fly {
                controls.flying = !controls.flying;
                info!(
                    flying = controls.flying,
                    "movement: the fly key toggled flight"
                );
            } else {
                info!("movement: RLV forbids flying");
            }
        }
        if controls.flying && !rlv_can_fly {
            info!("movement: RLV forbids flying; landing");
            controls.flying = false;
        }

        // Auto-take-off (P31.16): holding ascend engages flight once held past the
        // threshold, if flying is permitted here. A quick tap does not (that is a
        // jump); the hold also keeps the P31.11 auto-land from firing.
        let (hold_secs, hold_frames) = advance_ascend_hold(
            controls.ascend_hold_secs,
            controls.ascend_hold_frames,
            !controls.flying && ascend,
            dt,
        );
        controls.ascend_hold_secs = hold_secs;
        controls.ascend_hold_frames = hold_frames;
        if should_take_off(
            input.tuning.automatic_fly,
            controls.flying,
            controls.ascend_hold_secs,
            controls.ascend_hold_frames,
            world.agent.can_fly && rlv_can_fly,
        ) {
            info!(
                held_secs = controls.ascend_hold_secs,
                held_frames = controls.ascend_hold_frames,
                "movement: a held ascend took off into flight"
            );
            controls.flying = true;
            controls.ascend_hold_secs = 0.0;
            controls.ascend_hold_frames = 0;
        }

        // Auto-stop flying on landing (P31.11): descending onto the ground with no
        // ascend held drops the fly intent so the avatar stands rather than hovering.
        if let Some(motion) = own_motion
            && should_auto_stop_flying(
                controls.flying,
                ascend,
                descend,
                motion.vertical_speed(),
                crate::physics::avatar_at_ground_floor(
                    motion,
                    &world.terrain,
                    LANDING_HEIGHT_MARGIN_M,
                ),
            )
        {
            info!("movement: flight ended on landing");
            controls.flying = false;
        }
    } else {
        // A seated avatar is never flying; keep the state tidy so standing up later
        // starts from a clean slate.
        controls.flying = false;
        controls.ascend_hold_secs = 0.0;
        controls.ascend_hold_frames = 0;
    }

    // Assemble the control-flag set from the currently-held actions (releasing an
    // action simply drops its flag — no explicit stop).
    let mut flags = ControlFlags::empty();
    if controls.flying {
        flags = flags.union(ControlFlags::FLY);
    }
    // Walk forward / back from the keys or the SpaceNavigator's forward axis (push
    // walks forward, pull back walks back).
    let forward = input.actions.pressed(Action::MoveForward) || nav.forward > 0;
    let backward = input.actions.pressed(Action::MoveBackward) || nav.forward < 0;
    if forward {
        flags = flags.union(ControlFlags::AT_POS);
    }
    if backward {
        flags = flags.union(ControlFlags::AT_NEG);
    }
    // Tap-tap-hold-to-run: double-tapping and holding a walk key latches a run
    // for as long as it stays held. The detectors advance every frame (keeping
    // their state fresh) and the preference gates only whether the latch counts.
    let tap_forward = double_tap_run(
        &mut controls.tap_run_forward,
        input.actions.just_pressed(Action::MoveForward),
        input.actions.pressed(Action::MoveForward),
        dt,
    );
    let tap_backward = double_tap_run(
        &mut controls.tap_run_backward,
        input.actions.just_pressed(Action::MoveBackward),
        input.actions.pressed(Action::MoveBackward),
        dt,
    );
    let tap_run = input.tuning.allow_tap_tap_hold_run && (tap_forward || tap_backward);
    // Run from Shift, a forward push past the SpaceNavigator run threshold, or a
    // latched double-tap — every one a temporary run, which `@temprun` takes
    // away (`LLAgent::setTempRun`).
    if (input.actions.pressed(Action::Run) || nav.run || tap_run)
        && (forward || backward)
        && world.rlv.allows(|rlv| rlv.can_temp_run())
    {
        flags = flags.union(ControlFlags::FAST_AT);
    }
    // `@jump` stops every ascend outside flight, as the reference's
    // `LLAgent::moveUp` does (which a vehicle's up key goes through as well).
    if ascend && (controls.flying || world.rlv.allows(|rlv| rlv.can_jump())) {
        flags = flags.union(ControlFlags::UP_POS);
    }
    if descend {
        flags = flags.union(ControlFlags::UP_NEG);
    }

    // Left / right: steer a vehicle, strafe in mouselook, or turn the avatar in
    // third person. `turning` marks that a body rotation should be advertised.
    let left = input.actions.pressed(Action::MoveLeft);
    let right = input.actions.pressed(Action::MoveRight);
    let mut turning = false;
    if seated {
        // Steer the vehicle with the yaw bits; never turn the avatar body (which is
        // what the reference bug does after a laggy crossing). The SpaceNavigator's
        // twist steers it the same way the keys do (a positive twist turns left, like
        // MoveLeft), so a vehicle can be flown with the device — the forward / back
        // and up / down bits already come through the uniform flags above, so the
        // whole device drives the same control message a script sees from the keys.
        if left || nav.yaw_delta > 0.0 {
            flags = flags.union(ControlFlags::YAW_POS);
        }
        if right || nav.yaw_delta < 0.0 {
            flags = flags.union(ControlFlags::YAW_NEG);
        }
    } else if mouselook {
        // The mouse turns the body (heading follows the camera aim); left / right
        // strafe.
        if left {
            flags = flags.union(ControlFlags::LEFT_POS);
        }
        if right {
            flags = flags.union(ControlFlags::LEFT_NEG);
        }
        controls.yaw = gaze.aim.sl_yaw;
        turning = true;
    } else {
        if left {
            controls.yaw += input.tuning.turn_rate_rad_per_sec * dt;
            turning = true;
        }
        if right {
            controls.yaw -= input.tuning.turn_rate_rad_per_sec * dt;
            turning = true;
        }
        // The SpaceNavigator's twist turns the body too (feathered per frame); it
        // composes with the keys and, like them, only turns in third person (in
        // mouselook the camera aim owns the heading, seated the vehicle does).
        if nav.yaw_delta != 0.0 {
            controls.yaw += nav.yaw_delta;
            turning = true;
        }
    }
    // A heading something *told* the avatar to face — RLV's `@setrot`, or the
    // facing a teleport arrival placed the agent at (`crate::arrival`) — replaces
    // whatever this frame's input turned it to, and is advertised at once rather
    // than waiting out the turning throttle. Taken here, after the per-mode turn
    // above, so it wins over the mouselook aim; a seated avatar is left alone for
    // the same reason its keys are (the vehicle owns its orientation). Flycam
    // takes it like any other mode: the body is still the avatar's to turn.
    if let Some(heading) = controls.forced_heading.take() {
        controls.yaw = heading;
        // A forced heading is authoritative even before the own avatar has
        // reported one, so it is a seed as well as a turn.
        controls.seeded = true;
        controls.rotation_send_accum = ROTATION_SEND_INTERVAL_SECS;
        turning = true;
    }
    if turning {
        // Keep the heading bounded so a long session cannot accumulate a huge angle.
        controls.yaw = wrap_angle(controls.yaw);
    }

    // Emit a `SetControls` only when the flag set changes; the simulator holds the
    // last set via its keep-alive re-sends.
    let flags = flags.union(away_bit);
    let controls_changed = flags != controls.last_controls;
    if controls_changed {
        writer.write(SlCommand(Command::SetControls(flags)));
        controls.last_controls = flags;
    }

    // Advertise the body facing — but never while seated: the vehicle owns the
    // avatar's orientation, and sending a body rotation would fight it (the other
    // half of the reference's arrow-key-orbits-the-vehicle bug).
    if !seated {
        controls.rotation_send_accum += dt;
        let starting_walk = controls_changed
            && (flags.contains(ControlFlags::AT_POS) || flags.contains(ControlFlags::AT_NEG));
        let send_rotation = controls.seeded
            && (!controls.sent_initial_rotation
                || starting_walk
                || (turning && controls.rotation_send_accum >= ROTATION_SEND_INTERVAL_SECS));
        if send_rotation {
            let body = rotation_from_yaw(controls.yaw);
            writer.write(SlCommand(Command::SetRotation {
                body: body.clone(),
                head: body,
            }));
            controls.sent_initial_rotation = true;
            controls.rotation_send_accum = 0.0;
        }
    }
}

/// Whether the auto-stop-flying-on-landing rule (P31.11) fires this frame: the
/// avatar is `flying`, is not being held aloft (`ascend_key`, i.e. PageUp), is
/// descending (`descend_key` / PageDown held, or moving downward faster than
/// [`LANDING_DESCENT_SPEED_MPS`]), and is `at_ground_floor` (on / very close to the
/// ground). Requiring a descent — not merely the absence of lift — means pressing
/// **F** to take off from the ground does not immediately re-land the avatar. Pure
/// so the decision is unit-testable without a live terrain / avatar.
#[must_use]
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "the landing decision is a conjunction of independent binary conditions — flying, ascend / descend key held, and at the ground floor — that read clearest as the flags they are"
)]
fn should_auto_stop_flying(
    flying: bool,
    ascend_key: bool,
    descend_key: bool,
    vertical_speed: f32,
    at_ground_floor: bool,
) -> bool {
    let descending = descend_key || vertical_speed < LANDING_DESCENT_SPEED_MPS;
    flying && !ascend_key && descending && at_ground_floor
}

/// Advance the ascend key's hold by one frame: `holding` (the key down with
/// flight not already engaged) accumulates the elapsed seconds and frames the
/// P31.16 take-off is decided from, and anything else clears both. The reference
/// reads the same two numbers straight off the keyboard
/// (`getCurKeyElapsedTime` / `getCurKeyElapsedFrameCount`), which reset when the
/// key comes up; this driver tracks them itself because the ascend *action* can
/// come from a key or the SpaceNavigator's up axis.
#[must_use]
fn advance_ascend_hold(secs: f32, frames: u32, holding: bool, dt: f32) -> (f32, u32) {
    if holding {
        (secs + dt, frames.saturating_add(1))
    } else {
        (0.0, 0)
    }
}

/// Whether the auto-take-off rule (P31.16) fires this frame: the feature is on
/// (`automatic_fly`, the user preference), the avatar is not already `flying`,
/// flying is permitted here (`can_fly` — the region + parcel decision from the
/// session), and the ascend key has been held for at least
/// [`TAKE_OFF_HOLD_SECS`] *and* [`TAKE_OFF_HOLD_FRAMES`] frames. The hold
/// requirement is what makes a quick tap a jump but a sustained press a
/// take-off, and debounces it from the P31.11 auto-land. Pure so the decision is
/// unit-testable without a live terrain / avatar.
///
/// Deliberately **not** gated on standing on the ground, which is what made a
/// held key hop instead of fly: the simulator jumps on the very first
/// `AGENT_CONTROL_UP_POS` — the reference sends it too — so by the time the hold
/// matures the avatar is airborne and a grounded gate can never fire. The
/// reference's `agent_jump` has no such gate either; a fall caught by holding the
/// key is a take-off there, and now here.
#[must_use]
fn should_take_off(
    automatic_fly: bool,
    flying: bool,
    ascend_held_secs: f32,
    ascend_held_frames: u32,
    can_fly: bool,
) -> bool {
    automatic_fly
        && !flying
        && can_fly
        && ascend_held_secs >= TAKE_OFF_HOLD_SECS
        && ascend_held_frames > TAKE_OFF_HOLD_FRAMES
}

/// The Second Life heading (radians about the up axis) a seated anchor's Bevy
/// world `rotation` faces: its forward (Second Life +X) axis projected onto the
/// horizontal, as the reference flattens the seated at-axis before resetting its
/// agent frame to it. `None` for a body pitched straight up or down, which faces
/// no heading.
#[must_use]
fn seated_heading(rotation: Quat) -> Option<f32> {
    let sl_rotation = sl_viewer_kit::coords::sl_to_bevy_rotation()
        .inverse()
        .mul_quat(rotation);
    let forward = sl_rotation.mul_vec3(Vec3::X);
    (forward.x.hypot(forward.y) > 1.0e-3).then(|| forward.y.atan2(forward.x))
}

/// Wrap an angle (radians) into `(-π, π]`, keeping the tracked heading bounded over
/// a long session.
#[must_use]
fn wrap_angle(angle: f32) -> f32 {
    let two_pi = core::f32::consts::TAU;
    let wrapped = angle.rem_euclid(two_pi);
    if wrapped > core::f32::consts::PI {
        wrapped - two_pi
    } else {
        wrapped
    }
}

#[cfg(test)]
mod tests {
    use super::{
        LANDING_DESCENT_SPEED_MPS, TAKE_OFF_HOLD_FRAMES, TAKE_OFF_HOLD_SECS, rotation_from_yaw,
        should_auto_stop_flying, should_take_off, wrap_angle,
    };
    use pretty_assertions::assert_eq;
    use sl_client_bevy::Rotation;

    /// Frames comfortably past [`TAKE_OFF_HOLD_FRAMES`], so a case that is about
    /// the *seconds* threshold is not accidentally decided by the frame one.
    const HELD_FRAMES: u32 = TAKE_OFF_HOLD_FRAMES + 1;

    /// Every resource the plugin's own driver reads is registered by the plugin.
    ///
    /// `MovementTuning` is this module's (the preferences UI only refreshes it
    /// from the settings store) and the SpaceNavigator trio belongs to a device
    /// plugin a host may leave out — so without these, adding
    /// `AvatarMovementPlugin` on its own was a parameter-validation panic on the
    /// first frame.
    #[test]
    fn the_plugin_registers_the_resources_its_driver_reads() {
        use super::{
            AvatarAxisSettings, AvatarMovementPlugin, AvatarNavSmoothing, MovementTuning,
            SpacenavInput,
        };
        use bevy::prelude::App;

        let mut app = App::new();
        app.add_plugins(AvatarMovementPlugin);
        let world = app.world();
        assert!(
            world.contains_resource::<MovementTuning>(),
            "MovementTuning"
        );
        assert!(world.contains_resource::<SpacenavInput>(), "SpacenavInput");
        assert!(
            world.contains_resource::<AvatarAxisSettings>(),
            "AvatarAxisSettings"
        );
        assert!(
            world.contains_resource::<AvatarNavSmoothing>(),
            "AvatarNavSmoothing"
        );
    }

    /// Holding the ascend key past the threshold with fly permission takes off; a
    /// short hold, no permission, already flying, or the preference switched off
    /// does not.
    #[test]
    fn auto_take_off_needs_a_sustained_permitted_ascend() {
        // Enabled, not flying, permitted, held past the threshold → take off.
        assert!(should_take_off(
            true,
            false,
            TAKE_OFF_HOLD_SECS,
            HELD_FRAMES,
            true
        ));
        assert!(should_take_off(
            true,
            false,
            TAKE_OFF_HOLD_SECS + 1.0,
            HELD_FRAMES,
            true
        ));

        // Held, but not long enough yet → keep standing (a tap is a jump).
        assert!(!should_take_off(
            true,
            false,
            TAKE_OFF_HOLD_SECS - 0.01,
            HELD_FRAMES,
            true
        ));
        // Flying disallowed here (region / parcel) → no take-off.
        assert!(!should_take_off(
            true,
            false,
            TAKE_OFF_HOLD_SECS,
            HELD_FRAMES,
            false
        ));
        // Already flying → nothing to start.
        assert!(!should_take_off(
            true,
            true,
            TAKE_OFF_HOLD_SECS,
            HELD_FRAMES,
            true
        ));
        // The `AutomaticFly` preference off → an arbitrarily long hold never takes
        // off (only the explicit fly toggle starts flight).
        assert!(!should_take_off(
            false,
            false,
            TAKE_OFF_HOLD_SECS + 60.0,
            HELD_FRAMES,
            true
        ));
    }

    /// The frame count is a second, independent gate (the reference's
    /// `FLY_FRAMES`): a hold that has outlasted [`TAKE_OFF_HOLD_SECS`] in too few
    /// frames — one enormous stalled frame — is still a tap, and takes off only
    /// once the frames catch up.
    #[test]
    fn auto_take_off_also_needs_the_frames() {
        for frames in 0..=TAKE_OFF_HOLD_FRAMES {
            assert!(
                !should_take_off(true, false, TAKE_OFF_HOLD_SECS + 10.0, frames, true),
                "{frames} frame(s) of hold is still a tap"
            );
        }
        assert!(should_take_off(
            true,
            false,
            TAKE_OFF_HOLD_SECS,
            TAKE_OFF_HOLD_FRAMES + 1,
            true
        ));
    }

    /// The gesture frame by frame, as the driver runs it: holding the ascend key
    /// hops for the first [`TAKE_OFF_HOLD_SECS`] (the simulator jumps on the
    /// `AGENT_CONTROL_UP_POS` the hold is already sending) and then takes off —
    /// *while the avatar is airborne from that very jump*, which is what the old
    /// grounded gate made impossible. Releasing the key clears the hold, so the
    /// next tap starts a fresh one.
    #[test]
    fn holding_ascend_takes_off_after_the_jump_it_started() {
        use super::advance_ascend_hold;

        let dt = 1.0 / 60.0;
        let (mut secs, mut frames) = (0.0, 0);
        let mut flying = false;
        let mut took_off_at = None;

        // Hold the key for a second of frames. Nothing flies until the threshold;
        // then it does, on the frame the hold matures.
        for _frame in 0..60 {
            (secs, frames) = advance_ascend_hold(secs, frames, !flying, dt);
            if should_take_off(true, flying, secs, frames, true) {
                flying = true;
                took_off_at = Some(secs);
            }
        }
        // The hop lasted exactly as long as the reference's `FLY_TIME`, not a frame
        // more.
        assert!(
            took_off_at
                .is_some_and(|at| at >= TAKE_OFF_HOLD_SECS && at - TAKE_OFF_HOLD_SECS <= 2.0 * dt),
            "a sustained hold takes off at the threshold, not {took_off_at:?}s in"
        );

        // Releasing clears the hold, so a later tap is a jump again rather than
        // resuming where the last one left off.
        flying = false;
        (secs, frames) = advance_ascend_hold(secs, frames, false, dt);
        assert_eq!((secs, frames), (0.0_f32, 0_u32));
        (secs, frames) = advance_ascend_hold(secs, frames, true, dt);
        assert!(!should_take_off(true, flying, secs, frames, true));
    }

    /// The tap-tap-hold-to-run gesture: a second tap within the window latches a
    /// run for as long as the key stays held; a slow second tap is just walking,
    /// and releasing the key drops the latch.
    #[test]
    fn double_tap_run_latches_within_the_window_only() {
        use super::{DOUBLE_TAP_RUN_WINDOW_SECS, DoubleTapRun, double_tap_run};

        let dt = 1.0 / 60.0;

        // Tap, release briefly, tap again inside the window and hold → running,
        // and it stays latched while held.
        let mut state = DoubleTapRun::default();
        assert!(
            !double_tap_run(&mut state, true, true, dt),
            "first tap walks"
        );
        assert!(!double_tap_run(&mut state, false, false, dt), "released");
        assert!(
            double_tap_run(&mut state, true, true, dt),
            "second tap within the window runs"
        );
        assert!(
            double_tap_run(&mut state, false, true, dt),
            "held: still running"
        );
        // Releasing drops the latch; holding again (no fresh double-tap) walks.
        assert!(
            !double_tap_run(&mut state, false, false, dt),
            "released: latch drops"
        );

        // A second tap *after* the window is just another first tap.
        let mut slow = DoubleTapRun::default();
        assert!(!double_tap_run(&mut slow, true, true, dt));
        assert!(!double_tap_run(&mut slow, false, false, dt));
        // Let more than the window elapse.
        let mut elapsed = 0.0;
        while elapsed <= DOUBLE_TAP_RUN_WINDOW_SECS {
            assert!(!double_tap_run(&mut slow, false, false, dt));
            elapsed += dt;
        }
        assert!(
            !double_tap_run(&mut slow, true, true, dt),
            "a slow second tap walks"
        );

        // The very first tap of a session can never pair with "before the session".
        let mut fresh = DoubleTapRun::default();
        assert!(!double_tap_run(&mut fresh, true, true, dt));
    }

    /// Descending onto the ground with no ascend key held stops flight; the same
    /// situation while ascending, while airborne, or while not flying does not.
    #[test]
    fn auto_stop_flying_only_on_a_grounded_descent() {
        // Flying, descending (downward speed past the threshold), at the ground,
        // ascend key up → land.
        assert!(should_auto_stop_flying(true, false, false, -1.0, true));
        // The descend key counts as descending even with no downward speed reported.
        assert!(should_auto_stop_flying(true, false, true, 0.0, true));

        // Not flying → nothing to stop.
        assert!(!should_auto_stop_flying(false, false, false, -1.0, true));
        // Holding the ascend key keeps the avatar aloft even at the ground floor,
        // so pressing F to take off is not immediately undone.
        assert!(!should_auto_stop_flying(true, true, false, -1.0, true));
        // Level / rising flight near the ground (no descent) keeps flying.
        assert!(!should_auto_stop_flying(true, false, false, 0.0, true));
        assert!(!should_auto_stop_flying(true, false, false, 5.0, true));
        // Descending but still high above the ground keeps flying.
        assert!(!should_auto_stop_flying(true, false, false, -5.0, false));
        // A downward drift slower than the threshold is jitter, not a landing.
        assert!(!should_auto_stop_flying(
            true,
            false,
            false,
            LANDING_DESCENT_SPEED_MPS + 0.01,
            true
        ));
    }

    /// A zero heading is the identity rotation; a quarter turn about the up axis is a
    /// unit quaternion with the expected Z / W components.
    /// A seated anchor's world rotation reads back as the heading it faces: an
    /// avatar turned north about the Second Life up axis is facing north, and one
    /// also rolled by a tilted seat still faces the heading its forward axis
    /// points along on the horizontal.
    #[test]
    fn a_seated_anchor_faces_the_heading_its_forward_axis_points_along() {
        let north = core::f32::consts::FRAC_PI_2;
        let to_bevy = sl_viewer_kit::coords::sl_to_bevy_rotation();
        let upright = to_bevy.mul_quat(bevy::math::Quat::from_rotation_z(north));
        let heading = super::seated_heading(upright).unwrap_or(f32::NAN);
        assert!((heading - north).abs() < 1.0e-4, "upright: {heading}");
        let rolled = to_bevy.mul_quat(
            bevy::math::Quat::from_rotation_z(north)
                .mul_quat(bevy::math::Quat::from_rotation_x(0.4)),
        );
        let heading = super::seated_heading(rolled).unwrap_or(f32::NAN);
        assert!((heading - north).abs() < 1.0e-4, "rolled: {heading}");
    }

    #[test]
    fn rotation_from_yaw_builds_a_z_axis_turn() {
        let Rotation { x, y, z, s } = rotation_from_yaw(0.0);
        assert!(x.abs() < 1.0e-6 && y.abs() < 1.0e-6 && z.abs() < 1.0e-6);
        assert!((s - 1.0).abs() < 1.0e-6);

        let quarter = core::f32::consts::FRAC_PI_2;
        let turned = rotation_from_yaw(quarter);
        let expected = (quarter * 0.5).sin();
        assert!((turned.z - expected).abs() < 1.0e-6);
        assert!((turned.s - expected).abs() < 1.0e-6);
        // A unit quaternion.
        let norm_sq =
            turned.x * turned.x + turned.y * turned.y + turned.z * turned.z + turned.s * turned.s;
        assert!((norm_sq - 1.0).abs() < 1.0e-6);
    }

    /// Angles past ±π wrap back into `(-π, π]`.
    #[test]
    fn wrap_angle_bounds_the_heading() {
        let pi = core::f32::consts::PI;
        assert!((wrap_angle(0.0)).abs() < 1.0e-6);
        assert!((wrap_angle(pi) - pi).abs() < 1.0e-4);
        // 3π wraps to π.
        assert!((wrap_angle(3.0 * pi) - pi).abs() < 1.0e-4);
        // -3π/2 wraps to +π/2.
        assert!((wrap_angle(-1.5 * pi) - 0.5 * pi).abs() < 1.0e-4);
    }
}
