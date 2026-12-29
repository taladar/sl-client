//! The client-side physics foundation (P31.1): server-authoritative prim /
//! avatar dead-reckoning plus collision geometry for the viewer's spatial
//! queries, bridged into the Bevy Y-up scene.
//!
//! The viewer has **no dynamic solver** — it does not simulate physics. Every
//! moving object is a *kinematic mover* snapped to the server and dead-reckoned
//! between updates; the only client-side soft simulation (flexi prims, Phase 32)
//! runs its own bespoke chain solver. So this module needs no physics engine.
//! What it needs is (a) the dead-reckoning motion model and (b) collision
//! geometry for raycasts (camera collision) and prim–prim contact (collision
//! sounds). Both are provided directly: collision shapes are built with
//! [`parry3d`] and handed to the custom [`sl_viewer_kit::raycast_index`] index (the
//! replacement for avian's `SpatialQuery`,
//! [[viewer-perf-custom-static-raycast-index]]), which maintains a BVH over the
//! static prims off-thread and a small linear set for the moving ones.
//!
//! - **Time dilation.** A laden region does not keep up with 45 Hz; it reports
//!   the fraction of real time its physics frame is achieving in the
//!   `RegionData.TimeDilation` field of every object-update message (surfaced as
//!   [`SlSessionEvent::TimeDilation`]) and folded into `RegionTimeDilation` by
//!   `ingest_time_dilation`. `drive_physical_objects` scales its
//!   dead-reckoning step by the agent region's dilation so the prediction slows
//!   in lock-step with the dilated sim instead of drifting ahead of it.
//!
//! **P31.2 — physical objects.** Every server-flagged physical root prim
//! (`FLAGS_USE_PHYSICS`, marked by `apply_physics` from
//! `apply_object`, both in [`sl_viewer_world_objects::objects`]) is a kinematic mover. The simulator stays
//! authoritative: `drive_physical_objects` snaps the pose to each
//! `ObjectUpdate` and, between updates, dead-reckons it forward exactly as the
//! reference viewer's `LLViewerObject::interpolateLinearMotion` does — the
//! velocity/acceleration extrapolation, the circuit-health phase-out (easing a
//! silent object to a halt once the circuit looks stalled), and the geometric
//! clamps (region-height ceiling, permissive ground floor, off-region-edge clip,
//! region-crossing cap). There is no free-run under gravity, so a settled object
//! the sim has gone silent about cannot drift.
//!
//! **P31.3 — physics-shape-aware colliders.** A physical prim starts with a
//! placeholder cuboid collider sized to its prim scale. Once the object's
//! `LLPhysicsShapeType` is known — fetched via the `GetObjectPhysicsData`
//! capability ([`Command::RequestObjectPhysicsData`], requested by
//! `request_object_physics_data`) and folded, with any unsolicited
//! `ObjectPhysicsProperties` pushes, into `ObjectPhysicsShapes` by
//! `ingest_object_physics_data` — `refine_physical_colliders` builds the
//! matching [`parry3d`] [`SharedShape`] from the geometry the viewer already
//! tessellates (the object's own `GeometryHolder` faces, so linkset children
//! are excluded): **none** → no collider; **convex hull** → a convex hull of the
//! prim / mesh vertices; **prim** → a trimesh of that geometry. These shapes are
//! published each frame into the moving-collider set
//! ([`sl_viewer_kit::raycast_index::DynamicColliders`]) so camera collision
//! sees them.
//!
//! **P31.4 — avatar dead-reckoning.** The same `interpolateLinearMotion` port is
//! extended to the own and other full-object avatars (the [`sl_viewer_world_avatar::avatars`] path,
//! not the object path): `apply_object`(sl_viewer_world_avatar::avatars) stamps each avatar's
//! anchor with an [`AvatarMotion`] marker, and `drive_avatar_motion` dead-reckons
//! it between updates with the same phase-out taper and geometric clamps — but with
//! the **stricter avatar ground floor** (`avatar_ground_floor`:
//! `land + 0.5 * height`) so a laggy avatar does not sink under the terrain. The
//! shared `MotionState` + `advance_motion` step drive both the object and avatar
//! paths; they differ only in that ground floor. Avatars stay kinematic
//! (sim-authoritative); the predicted motion is applied to the anchor as a
//! translation delta so the root-drop render offset (R23) is preserved.
//!
//! No `sl-client-tokio` counterpart is needed: like the render materials and the
//! other viewer-only simulations (sky, water, particles), the physics world is a
//! viewer rendering concern, not a protocol capability, so the runtime-parity
//! rule does not apply.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bevy::mesh::{Indices, VertexAttributeValues};
use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};
use parry3d::math::{Pose as ParryPose, Vector as ParryVec};
use parry3d::shape::SharedShape;
use sl_client_bevy::{
    Command, MeshKey, MeshPhysics, ObjectKey, ObjectPhysicsData, PhysicsShapeType, RegionHandle,
    SlCommand, SlEvent, SlIdentity, SlSessionEvent, Submesh, Vector,
};

use sl_viewer_kit::coords::{
    region_offset_bevy, sl_rotation_to_quat, sl_to_bevy_rotation, sl_to_bevy_vec,
};
use sl_viewer_kit::raycast_index::{DynamicColliders, RaycastIndexColliders};
use sl_viewer_world_api::ObjectState;
use sl_viewer_world_avatar::avatars::{
    SeatChainQuery, seat_world_transform, update_avatar_objects,
};
use sl_viewer_world_objects::meshes::{MeshManager, MeshPhysicsAvailability};
use sl_viewer_world_objects::objects::{
    GeometryHolder, ObjectCategory, ObjectSlMotion, SceneObject, update_objects,
};

use sl_viewer_world_api::AvatarState;
use sl_viewer_world_api::TerrainState;
use sl_viewer_world_api::avatar_pose_override::AvatarPoseOverrides;
use sl_viewer_world_api::region_scoped::{RegionScoped, RegionScopedAppExt as _};
use sl_viewer_world_api::world_scoped::{WorldPurge, WorldScoped, WorldScopedAppExt as _};
use sl_viewer_world_api::{
    AvatarControls, AvatarInterp, AvatarMotion, MotionState, ObjectSpin, PhysicalObject,
    ViewerCamera, bevy_rotation_of,
};

use crate::object_spin::{SpinningLinksets, drive_object_spin};

/// Clamp a raw region time dilation into the `0.0..=1.0` speed factor the
/// dead-reckoning step multiplies by. Guard a non-finite value (falling back to
/// a healthy `1.0`) and clamp into range so a malformed update can never poison
/// the prediction.
#[must_use]
const fn clamp_dilation(dilation: f32) -> f32 {
    if dilation.is_finite() {
        dilation.clamp(0.0, 1.0)
    } else {
        1.0
    }
}

/// The most recent `RegionData.TimeDilation` seen per region, folded from the
/// session event stream by `ingest_time_dilation` and read (for the agent's
/// current region) by `drive_physical_objects`.
#[derive(Resource, Default)]
pub(crate) struct RegionTimeDilation {
    /// The latest dilation (`0.0..=1.0`) for each region, keyed by handle.
    per_region: HashMap<RegionHandle, f32>,
}

impl RegionTimeDilation {
    /// The factor (`0.0..=1.0`) `region`'s time runs at, full speed while its
    /// dilation is not known.
    pub(crate) fn speed_factor(&self, region: RegionHandle) -> f32 {
        clamp_dilation(self.per_region.get(&region).copied().unwrap_or(1.0))
    }
}

impl WorldScoped for RegionTimeDilation {
    /// Forget every region's dilation.
    ///
    /// The map doubles as the viewer's "which regions are live" answer
    /// ([`neighbours_known`]), so leaving the departed grid's entries in it made
    /// [`clamp_prediction`] treat long-gone neighbours as present and stay on the
    /// `crossing: true` branch instead of clipping a mover to the void edge. The
    /// destination re-fills it from its first `RegionData`, and until then "no
    /// neighbour known" is the conservative answer.
    fn purge_world(&mut self, _purge: WorldPurge, _commands: &mut Commands) {
        self.per_region.clear();
    }
}

impl RegionScoped for RegionTimeDilation {
    /// Forget a retired neighbour's dilation, so [`neighbours_known`] stops
    /// counting it as present and a mover heading for it is clipped at the
    /// void edge again, as it is where no neighbour was ever announced.
    fn forget_region(&mut self, region: RegionHandle, _commands: &mut Commands) {
        let _dilation = self.per_region.remove(&region);
    }
}

/// The viewer's physics plugin: dead-reckoning of kinematic movers + building
/// collision geometry for the custom raycast index. No physics *engine* — see
/// the module docs; the viewer simulates nothing, so there is no solver, no
/// gravity resource, and no fixed-step schedule to configure.
#[derive(Debug)]
pub struct PhysicsPlugin;

impl Plugin for PhysicsPlugin {
    fn build(&self, app: &mut App) {
        app.init_world_scoped::<RegionTimeDilation>()
            .register_region_scoped::<RegionTimeDilation>()
            .init_resource::<CircuitLiveness>()
            .init_world_scoped::<ObjectPhysicsShapes>()
            .add_systems(
                Update,
                (
                    ingest_time_dilation,
                    ingest_circuit_liveness,
                    // P31.3: fold the object physics-shape data (capability reply +
                    // event-queue pushes) and request it for newly-physical objects.
                    ingest_object_physics_data,
                    request_object_physics_data,
                    // P31.2: give server-flagged physical prims a kinematic body and
                    // dead-reckon them between updates. Runs after `update_objects`
                    // has attached / refreshed the [`PhysicalObject`] marker.
                    drive_physical_objects.after(update_objects),
                    detach_physical_bodies.after(update_objects),
                    // Turn the prims a script spins (`llTargetOmega`), after an
                    // update put them back at their authored rotation and before
                    // whoever sits on one is placed.
                    drive_object_spin
                        .after(update_objects)
                        .before(sl_viewer_world_avatar::avatars::place_seated_avatars),
                    // P31.4: dead-reckon avatars between updates (the avatars.rs
                    // path), after `apply_object` has refreshed the [`AvatarMotion`]
                    // and after anything that re-plants a body, so a newly tracked
                    // avatar's interpolation is seeded from the final plant.
                    drive_avatar_motion
                        .after(update_avatar_objects)
                        .after(sl_viewer_world_api::WorldPhase::AvatarAppearanceApplied),
                    // The avatars the build tools moved stand where they were put,
                    // whatever the dead-reckoner made of the grid's updates.
                    hold_avatar_pose_overrides
                        .after(drive_avatar_motion)
                        .before(crate::camera::position_camera),
                    // Seated avatars ride their seat, not the region: place them from
                    // the seat's current-frame world transform (composed from local
                    // transforms — the seat's `GlobalTransform` is a frame stale), so
                    // this must run after every mover that writes a seat's local
                    // transform this frame — `update_objects` (authoritative snap) and
                    // `drive_physical_objects` (between-update dead-reckon) — and after
                    // `drive_avatar_motion` (whose write it overrides for a seated
                    // anchor), and before the camera follow reads the own avatar's pose.
                    sl_viewer_world_avatar::avatars::place_seated_avatars
                        .after(update_objects)
                        .after(drive_physical_objects)
                        .after(drive_avatar_motion)
                        .before(crate::camera::position_camera),
                    // P31.3: replace the placeholder cuboid with a shape-aware
                    // collider once the physics data and geometry are available.
                    refine_physical_colliders
                        .after(update_objects)
                        .after(drive_physical_objects)
                        .after(ingest_object_physics_data),
                    // Strip a stale static collider from a prim that just became a
                    // physical root (the physical path now owns its collider). Runs
                    // before the physical drivers install the kinematic collider, so a
                    // static→physical transition in one frame does not have this remove
                    // the collider the physical path just added.
                    detach_static_colliders
                        .after(update_objects)
                        .before(drive_physical_objects)
                        .before(refine_physical_colliders),
                    // Insert finished off-thread collider builds before the scanner
                    // re-scans (so a completed build clears its in-flight slot first).
                    apply_static_colliders.after(update_objects),
                    // Populate the scene collision geometry: give every non-physical,
                    // non-avatar prim a static collider (budgeted, nearest-first), so
                    // the raycast index finds walls / floors for camera collision and
                    // the "objects near X" broad phase (viewer-physics-static-prim-colliders).
                    // Collider construction runs off-thread (`apply_static_colliders`
                    // installs the result).
                    build_static_colliders
                        .after(update_objects)
                        .after(detach_static_colliders)
                        .after(apply_static_colliders)
                        .after(ingest_object_physics_data),
                    // Mirror each installed static collider into the custom
                    // off-thread raycast index (viewer-perf-custom-static-raycast-index),
                    // the replacement for avian's `SpatialQuery`. Change-driven — only
                    // added / moved / removed colliders touch it — so it never re-scans
                    // the whole prim set. The `.after` edges below order it against the
                    // installer and the detacher, but `apply_static_colliders` installs
                    // through `Commands`, so the component only exists once those are
                    // applied at the end of the schedule: a freshly built collider is
                    // in fact picked up on the *next* frame's `Added<StaticCollider>`.
                    // That one-frame lag is harmless — a collider that does not exist
                    // yet cannot be missing from the index — but the edges are not what
                    // makes it correct, so do not read them as "same frame".
                    sync_raycast_index
                        .after(apply_static_colliders)
                        .after(detach_static_colliders),
                    // Refill the moving-collider set from the current poses of the
                    // physical and the spinning prims each frame (camera collision
                    // sees them), after their collider shapes and world poses are up
                    // to date.
                    sync_dynamic_colliders
                        .after(refine_physical_colliders)
                        .after(drive_physical_objects)
                        .after(drive_object_spin),
                    // Diagnostic (SL_VIEWER_LOG_CAMERA_COLLISION=1): list colliders
                    // near the avatar to hunt a stray one the camera pulls in on.
                    log_colliders_near_avatar,
                ),
            );
    }
}

/// Fold each region's most recent `TimeDilation` into `RegionTimeDilation`.
pub(crate) fn ingest_time_dilation(
    mut events: MessageReader<SlEvent>,
    mut dilations: ResMut<RegionTimeDilation>,
) {
    for event in events.read() {
        if let SlSessionEvent::TimeDilation {
            region_handle,
            dilation,
        } = &event.0
        {
            dilations.per_region.insert(*region_handle, *dilation);
        }
    }
}

/// The simulator's physics timestep, in seconds (`llviewerobject.cpp`
/// `PHYSICS_TIMESTEP = 1/45`). The dead-reckoning correction below uses it to
/// account for the fact that an object update's velocity is the *average* over
/// the last step rather than the final velocity.
const PHYSICS_TIMESTEP: f32 = 1.0 / 45.0;

/// Seconds of silence after which motion prediction begins to taper off
/// (`sPhaseOutUpdateInterpolationTime`), *if* the circuit also looks stalled.
const PHASE_OUT_START_SECS: f64 = 2.0;

/// Seconds of silence after which motion prediction is fully off
/// (`sMaxUpdateInterpolationTime`) — the object is eased to a halt by then.
const MAX_INTERP_SECS: f64 = 3.0;

/// The tighter interpolation cap while an object is predicted to be crossing a
/// region border (`sMaxRegionCrossingInterpolationTime`) — the classic "shot off
/// across the region" source is bounded to a second.
const REGION_CROSSING_CAP_SECS: f64 = 1.0;

/// The position error, in metres, a ridden vehicle's crossing extrapolation
/// should stay within (`FSRegionCrossingPositionErrorLimit`, default 0.25).
const CROSSING_POSITION_ERROR_LIMIT_M: f32 = 0.25;

/// The angle error budget of a ridden vehicle's crossing extrapolation
/// (`FSRegionCrossingAngleErrorLimit`, default 20). The reference labels it
/// degrees but divides it by an angular-velocity deviation in **radians** per
/// second, so it acts as 20 rad and only shortens a crossing whose spin
/// deviates by more than 20 rad/s. Kept as the reference computes it, so a
/// crossing lasts as long here as there.
const CROSSING_ANGLE_ERROR_LIMIT: f32 = 20.0;

/// The low-pass filter's smoothing time, in seconds, for a ridden vehicle's
/// velocity and angular velocity (`FSRegionCrossingSmoothingTime`, default 10).
const CROSSING_SMOOTHING_SECS: f32 = 10.0;

/// The interval assumed for the first sample of a ridden vehicle's motion: one
/// simulator physics frame, as the reference assumes.
const CROSSING_FIRST_SAMPLE_SECS: f64 = 1.0 / 45.0;

/// The low-pass filter of `fsregioncross.cpp`'s `LowPassFilter`, over a vector
/// sampled at uneven intervals: a sample covering more time weighs more.
#[derive(Debug, Default, Clone, Copy)]
struct LowPassFilter {
    /// The filtered value, or [`None`] before the first sample.
    filtered: Option<[f32; 3]>,
}

impl LowPassFilter {
    /// Fold in `value`, which held for `secs` seconds. The weight of the new
    /// sample is `1 - 1/(1 + 1/T)^secs` for the smoothing time `T`; the first
    /// sample is taken as is.
    fn update(&mut self, value: [f32; 3], secs: f32) {
        let Some(filtered) = self.filtered else {
            self.filtered = Some(value);
            return;
        };
        let weight = 1.0 - 1.0 / (1.0 + 1.0 / CROSSING_SMOOTHING_SECS).powf(secs);
        let [vx, vy, vz] = value;
        let [fx, fy, fz] = filtered;
        self.filtered = Some([
            vx * weight + fx * (1.0 - weight),
            vy * weight + fy * (1.0 - weight),
            vz * weight + fz * (1.0 - weight),
        ]);
    }

    /// The filtered value, zero before the first sample.
    fn get(&self) -> [f32; 3] {
        self.filtered.unwrap_or([0.0; 3])
    }
}

/// The adaptive crossing limit of a ridden vehicle, reproducing Firestorm's
/// `RegionCrossExtrapolateImpl` (`fsregioncross.cpp`). It exists while an avatar
/// sits on the object, and starts filtering once the object has been seen to
/// move. At a predicted border crossing the extrapolation is then bounded by
/// the time its current motion would take to stray from the filtered motion by
/// the error budgets: a vehicle moving steadily keeps gliding through the
/// hand-over, an erratic one stops sooner. [`REGION_CROSSING_CAP_SECS`] still
/// bounds it.
#[derive(Debug, Default, Clone, Copy)]
struct CrossingExtrapolator {
    /// The object has moved since it was sat on, so it is a vehicle.
    moved: bool,
    /// Elapsed seconds of the last sample, or [`None`] before the first.
    previous_sample_secs: Option<f64>,
    /// The filtered velocity, in the object's own frame.
    velocity: LowPassFilter,
    /// The filtered angular velocity, in the object's own frame.
    angular_velocity: LowPassFilter,
}

/// A region-frame vector expressed in an object's own frame (the reference's
/// `vector * rotation.conjugate()`).
fn to_object_frame(rotation: Quat, vector: [f32; 3]) -> [f32; 3] {
    let [x, y, z] = vector;
    rotation.conjugate().mul_vec3(Vec3::new(x, y, z)).to_array()
}

/// The length of the difference of two vectors.
fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    Vec3::new(ax - bx, ay - by, az - bz).length()
}

/// `numerator / denominator`, or infinity for a denominator near zero (the
/// reference's `dividesafe`).
fn divide_safe(numerator: f32, denominator: f32) -> f32 {
    if denominator.abs() > f32::EPSILON {
        numerator / denominator
    } else {
        f32::INFINITY
    }
}

impl CrossingExtrapolator {
    /// Fold in an authoritative update of the ridden object at `now`: nothing
    /// until it has been seen to move, then its velocity and angular velocity
    /// in its own frame, weighted by the time since the previous sample. An
    /// update with neither velocity nor acceleration is skipped, as the
    /// reference only folds in updates that move the object.
    fn observe(&mut self, motion: &MotionState, now: f64) {
        let still = |vector: &[f32; 3]| vector.iter().all(|c| c.abs() <= f32::EPSILON);
        if !self.moved {
            if still(&motion.velocity) {
                return;
            }
            self.moved = true;
        }
        if still(&motion.velocity) && still(&motion.acceleration) {
            return;
        }
        let secs = self
            .previous_sample_secs
            .map_or(CROSSING_FIRST_SAMPLE_SECS, |previous| now - previous);
        self.previous_sample_secs = Some(now);
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "seconds between two object updates; f32 precision is ample"
        )]
        let secs = secs as f32;
        self.velocity
            .update(to_object_frame(motion.rotation, motion.velocity), secs);
        self.angular_velocity.update(
            to_object_frame(motion.rotation, motion.angular_velocity),
            secs,
        );
    }

    /// The seconds this vehicle's motion can be extrapolated through a crossing
    /// before its position or angle error exceeds the budget: the smaller of
    /// the two, infinite for motion that matches the filtered motion exactly.
    fn time_limit(&self, motion: &MotionState) -> f64 {
        let velocity_deviation = distance(
            to_object_frame(motion.rotation, motion.velocity),
            self.velocity.get(),
        );
        let angular_deviation = distance(
            to_object_frame(motion.rotation, motion.angular_velocity),
            self.angular_velocity.get(),
        );
        f64::from(
            divide_safe(CROSSING_POSITION_ERROR_LIMIT_M, velocity_deviation)
                .min(divide_safe(CROSSING_ANGLE_ERROR_LIMIT, angular_deviation)),
        )
    }
}

/// How a predicted border crossing is bounded for one body.
#[derive(Debug, Clone, Copy)]
struct CrossingPolicy {
    /// The seconds the crossing may be extrapolated before motion stops.
    cap_secs: f64,
    /// Also stop spin and acceleration when the cap runs out: true for a
    /// vehicle carrying an avatar, which the reference stops entirely.
    stop_spin: bool,
}

impl CrossingPolicy {
    /// The reference's fixed bound for an object nobody rides, and for avatars.
    const FIXED: Self = Self {
        cap_secs: REGION_CROSSING_CAP_SECS,
        stop_spin: false,
    };

    /// The bound for a body, from its crossing extrapolator if it has one.
    fn for_motion(extrapolator: Option<&CrossingExtrapolator>, motion: &MotionState) -> Self {
        match extrapolator {
            Some(extrapolator) if extrapolator.moved => Self {
                cap_secs: extrapolator
                    .time_limit(motion)
                    .min(REGION_CROSSING_CAP_SECS),
                stop_spin: true,
            },
            _ => Self::FIXED,
        }
    }
}

/// A standard region's edge length, in metres. Variable-region sizes are out of
/// scope here; the off-region-edge clip below assumes the 256 m grid the local
/// test grid and Second Life mainland use.
const REGION_WIDTH_M: f32 = 256.0;

/// The region-height ceiling an extrapolated object is clamped under
/// (`getRegionMaxHeight`). Second Life's `SL_MAX_OBJECT_Z`; OpenSim's is higher
/// (`OS_MAX_OBJECT_Z = 10000`), but this only bounds runaway *prediction* — an
/// authoritative update always reseeds the true position first — and Second Life
/// is the primary target.
const REGION_MAX_HEIGHT_M: f32 = 4096.0;

/// The smallest collider extent, in metres, so a prim with a degenerate (zero)
/// scale axis still gets a valid, non-panicking avian cuboid.
const MIN_COLLIDER_EXTENT_M: f32 = 0.01;

/// Exponential-smoothing time constant (seconds) for easing a physical object's
/// *rendered* pose toward its authoritative / dead-reckoned pose — the object
/// counterpart of [`ROTATION_SMOOTHING_TAU_SECS`]. Unlike the avatar rotation
/// ease (which slerps the absolute facing toward a mostly-static target), the
/// object path eases the per-update *correction* as a decaying residual
/// ([`PhysicsInterp::render_offset`] / [`PhysicsInterp::render_rot_offset`]), so a
/// steadily dead-reckoned vehicle carries no velocity-proportional standing lag —
/// only the divergence between prediction and the next authoritative update is
/// smoothed away. A ~100 ms constant hides the per-update snap (the object
/// rubberband) while staying responsive, and turns a keyframed
/// (velocity-less) vehicle's discrete per-update jumps into a continuous glide.
const OBJECT_SMOOTHING_TAU_SECS: f32 = 0.1;

/// If an authoritative update leaves a rendered-vs-truth residual larger than this
/// (metres), the object is **snapped** rather than eased: a region crossing /
/// rebase or a scripted teleport, where easing would visibly slide the object
/// across the gap. A normal per-update prediction correction is far smaller than a
/// region-scale jump, so this cleanly separates the two.
const OBJECT_SNAP_DISTANCE_M: f32 = 32.0;

/// Advance a `MotionState` one dead-reckoning frame, exactly as the reference
/// viewer's `LLViewerObject::interpolateLinearMotion` does: extrapolate the
/// linear motion (only for an actually-moving body — the reference's
/// `!accel.isExactlyZero() || !vel.isExactlyZero()` gate), apply the geometric
/// clamps, then spin the orientation by the angular velocity. `floor_at` resolves
/// the ground floor for the *predicted* horizontal position — the object and
/// avatar paths differ only in this floor, so the caller supplies it. `crossing`
/// bounds a predicted border crossing.
fn advance_motion<F>(
    motion: &mut MotionState,
    neighbours: [bool; 4],
    dt: f32,
    phase_out: f32,
    now: f64,
    crossing: CrossingPolicy,
    floor_at: F,
) where
    F: FnOnce(f32, f32) -> Option<f32>,
{
    let moving = motion
        .velocity
        .iter()
        .chain(&motion.acceleration)
        .any(|c| c.abs() > f32::EPSILON);
    if moving {
        let (predicted, velocity) = dead_reckon(
            motion.position,
            motion.velocity,
            motion.acceleration,
            dt,
            phase_out,
        );
        let [predicted_x, predicted_y, _] = predicted;
        let clamped = clamp_prediction(ClampInput {
            position: predicted,
            velocity,
            acceleration: motion.acceleration,
            floor: floor_at(predicted_x, predicted_y),
            neighbours,
            region_cross_expire: motion.region_cross_expire,
            now,
            crossing,
        });
        motion.position = clamped.position;
        motion.velocity = clamped.velocity;
        motion.acceleration = clamped.acceleration;
        motion.region_cross_expire = clamped.region_cross_expire;
        if clamped.stop_spin {
            motion.angular_velocity = [0.0; 3];
        }
    }
    // Angular velocity is applied even for a purely spinning body.
    motion.rotation = angular_step(motion.rotation, motion.angular_velocity, dt);
}

/// The viewer-side interpolation state for one physical object, owned entirely by
/// `drive_physical_objects`: the extrapolated (predicted) pose advanced each
/// frame between server updates, the timing the phase-out reads, and the collider
/// scale (to rebuild the cuboid only on a genuine resize). Mirrors the reference
/// viewer's per-`LLViewerObject` interpolation bookkeeping.
#[derive(Component)]
pub(crate) struct PhysicsInterp {
    /// The shared dead-reckoning prediction (pose + motion) advanced each frame.
    motion: MotionState,
    /// Elapsed seconds when the last server update was ingested
    /// (`mLastMessageUpdateSecs`).
    last_message_secs: f64,
    /// Elapsed seconds at the last interpolation step (`mLastInterpUpdateSecs`).
    last_interp_secs: f64,
    /// The collider's current extents (metres), to detect a resize.
    collider_scale: [f32; 3],
    /// The residual between the last *rendered* position and the authoritative /
    /// dead-reckoned position (Bevy space), decayed toward zero each frame so a
    /// per-update correction eases in instead of snapping (the translation
    /// counterpart of the avatar's P31.7 rotation ease). Zero in steady
    /// dead-reckoned motion (prediction ≈ truth); non-zero only just after a
    /// divergent update, then absorbed over [`OBJECT_SMOOTHING_TAU_SECS`].
    render_offset: Vec3,
    /// The residual between the last *rendered* orientation and the authoritative /
    /// dead-reckoned orientation (a Bevy-space world-rotation correction applied as
    /// `render_rot_offset * predicted`), decayed toward identity each frame — the
    /// rotation counterpart of [`PhysicsInterp::render_offset`], so a turning
    /// vehicle's per-update rotation snap eases away too.
    render_rot_offset: Quat,
    /// The rest latch (the flexi settle-latch pattern): `Some(region_offset)` once
    /// the authoritative motion is stationary and the render residuals have
    /// settled — the pose was written exactly once and the per-frame drive is
    /// skipped, so a parked physical prim stops dirtying its `Transform` every
    /// frame. The latched scene-origin offset is stored because the per-frame
    /// write *is* the re-baser across an origin move: a latched prim wakes when
    /// the offset changes (and on any fresh server update via [`Self::reseed`]).
    rest: Option<Vec3>,
    /// The adaptive crossing limit, while an avatar sits on this object.
    crossing: Option<CrossingExtrapolator>,
}

impl PhysicsInterp {
    /// Seed the interpolation state from an authoritative update at time `now`.
    fn seeded(phys: &PhysicalObject, now: f64) -> Self {
        Self {
            motion: MotionState::new(
                &phys.position,
                &phys.velocity,
                &phys.acceleration,
                &phys.rotation,
                &phys.angular_velocity,
                phys.region_handle,
            ),
            last_message_secs: now,
            last_interp_secs: now,
            collider_scale: collider_extents(&phys.scale),
            // A freshly-seeded object renders exactly at truth (no correction yet).
            render_offset: Vec3::ZERO,
            render_rot_offset: Quat::IDENTITY,
            rest: None,
            crossing: None,
        }
    }

    /// Keep the crossing extrapolator in step with whether an avatar sits on
    /// this object: start one when the first rider arrives, drop it when the
    /// last one leaves (the reference's `changedlink`).
    fn track_riders(&mut self, ridden: bool) {
        match (ridden, self.crossing.is_some()) {
            (true, false) => self.crossing = Some(CrossingExtrapolator::default()),
            (false, true) => self.crossing = None,
            _ => {}
        }
    }

    /// Re-seed the predicted pose to a fresh authoritative update at time `now`,
    /// snapping the prediction back to the server truth and restarting the timers.
    fn reseed(&mut self, phys: &PhysicalObject, now: f64) {
        self.motion = MotionState::new(
            &phys.position,
            &phys.velocity,
            &phys.acceleration,
            &phys.rotation,
            &phys.angular_velocity,
            phys.region_handle,
        );
        self.last_message_secs = now;
        self.last_interp_secs = now;
        // Keep the cached scale current so the ground-floor bounding radius (and a
        // later collider resize by `refine_physical_colliders`) track a resize.
        self.collider_scale = collider_extents(&phys.scale);
        // Fresh server truth wakes a latched prim: the update may set it moving.
        self.rest = None;
        if let Some(crossing) = &mut self.crossing {
            crossing.observe(&self.motion, now);
        }
    }
}

/// The per-axis motion magnitude (m/s, m/s², rad/s) below which a dead-reckoned
/// physical prim counts as stationary for the rest latch. A settled server object
/// reports exact zeros (and the phase-out taper multiplies the prediction to
/// exactly zero at its end), so this margin only has to absorb denormal noise.
const REST_MOTION_EPSILON: f32 = 1.0e-4;

/// The squared render-residual length (metres²) below which the positional
/// correction counts as absorbed for the rest latch (~0.1 mm — far below a
/// pixel at any usable camera distance).
const REST_OFFSET_EPSILON_SQ: f32 = 1.0e-8;

/// The squared length of the residual quaternion's vector part below which the
/// rotation correction counts as absorbed for the rest latch: `|xyz| ≈ angle/2`
/// for a small rotation, so `5e-5` is ~1e-4 rad (~0.006°) — invisible. (A cosine
/// margin on `w` cannot express this: `1 - 1e-8` is not representable in `f32`.)
const REST_ROTATION_EPSILON_SQ: f32 = 2.5e-9;

/// Whether a physical prim's dead-reckoned motion and render residuals have
/// settled enough to latch it at rest ([`PhysicsInterp::rest`]): the
/// authoritative motion is stationary on every axis and both residual
/// corrections are visually fully absorbed. Pure, so it is unit-testable.
fn physical_object_settled(
    motion: &MotionState,
    render_offset: Vec3,
    render_rot_offset: Quat,
) -> bool {
    let stationary = motion
        .velocity
        .iter()
        .chain(motion.acceleration.iter())
        .chain(motion.angular_velocity.iter())
        .all(|component| component.abs() < REST_MOTION_EPSILON);
    let residual_axis = Vec3::new(
        render_rot_offset.x,
        render_rot_offset.y,
        render_rot_offset.z,
    );
    stationary
        && render_offset.length_squared() < REST_OFFSET_EPSILON_SQ
        && residual_axis.length_squared() < REST_ROTATION_EPSILON_SQ
}

/// The cuboid collider extents for a prim scale, each floored to a valid
/// non-degenerate length.
const fn collider_extents(scale: &Vector) -> [f32; 3] {
    [
        scale.x.max(MIN_COLLIDER_EXTENT_M),
        scale.y.max(MIN_COLLIDER_EXTENT_M),
        scale.z.max(MIN_COLLIDER_EXTENT_M),
    ]
}

/// The last elapsed-seconds time any inbound session event was seen, a proxy for
/// the reference viewer's per-circuit last-packet time (`getLastPacketInTime`):
/// the phase-out taper only engages once this goes stale, separating "quiet
/// because the prediction is right" from "quiet because the sim is lagging".
#[derive(Resource, Default)]
pub(crate) struct CircuitLiveness {
    /// Elapsed seconds at the most recent inbound [`SlEvent`], or `None` before
    /// any event has arrived (treated as freshly alive).
    last_event_secs: Option<f64>,
}

/// Refresh [`CircuitLiveness`] whenever any inbound session event arrives: a
/// healthy circuit keeps a steady stream flowing (object, terrain, ping, …), so a
/// stale timestamp means the circuit — not just one silent object — has gone
/// quiet, which is exactly when the reference viewer tapers off prediction.
pub(crate) fn ingest_circuit_liveness(
    time: Res<Time>,
    mut events: MessageReader<SlEvent>,
    mut liveness: ResMut<CircuitLiveness>,
) {
    // Drain the frame's events (advancing the cursor); any inbound traffic marks
    // the circuit alive right now.
    if events.read().count() > 0 {
        liveness.last_event_secs = Some(time.elapsed_secs_f64());
    }
}

/// The `getMinAllowedZ`-style ground floor for a physical object: the land height
/// under it minus the object's bounding radius (half its scale length). The
/// reference viewer deliberately keeps this permissive for objects (they may sink
/// underground) — it only stops a laggy prediction running arbitrarily far below
/// the terrain. `None` land height (terrain not yet ingested) means no floor.
fn ground_floor(land_height: Option<f32>, scale: &Vector) -> Option<f32> {
    land_height.map(|height| {
        let radius = 0.5 * (scale.x * scale.x + scale.y * scale.y + scale.z * scale.z).sqrt();
        height - radius
    })
}

/// The interpolation phase-out factor (`1.0` full prediction … `0.0` stopped),
/// reproducing `LLViewerObject::interpolateLinearMotion`'s ramp. `now`-relative
/// times are elapsed seconds; `circuit_stale` is whether the circuit looks lagged
/// (only then does prediction taper — otherwise silence means the prediction is
/// still correct and we keep going at `1.0`).
fn phase_out_factor(
    time_since_last_update: f64,
    time_since_last_interp: f64,
    last_update_already_phased: bool,
    circuit_stale: bool,
) -> f64 {
    if time_since_last_update <= PHASE_OUT_START_SECS || !circuit_stale {
        return 1.0;
    }
    if time_since_last_update > MAX_INTERP_SECS {
        // Past the limit: stop the object.
        return 0.0;
    }
    let raw = if last_update_already_phased {
        // The previous step was already tapering: ramp relative to it.
        let denom = MAX_INTERP_SECS - time_since_last_interp;
        if denom.abs() < f64::EPSILON {
            1.0
        } else {
            (MAX_INTERP_SECS - time_since_last_update) / denom
        }
    } else {
        // Start the taper from the full value.
        (MAX_INTERP_SECS - time_since_last_update) / (MAX_INTERP_SECS - PHASE_OUT_START_SECS)
    };
    raw.clamp(0.0, 1.0)
}

/// Advance a predicted position/velocity one dead-reckoning step, reproducing the
/// reference viewer's `new_pos = (vel + 0.5*(dt - PHYSICS_TIMESTEP)*accel) * dt`
/// (scaled by the phase-out), returning the new `(position, velocity)`.
fn dead_reckon(
    position: [f32; 3],
    velocity: [f32; 3],
    acceleration: [f32; 3],
    dt: f32,
    phase_out: f32,
) -> ([f32; 3], [f32; 3]) {
    let half_correction = 0.5 * (dt - PHYSICS_TIMESTEP);
    let [px, py, pz] = position;
    let [vx, vy, vz] = velocity;
    let [ax, ay, az] = acceleration;
    // One axis's predicted `(position, velocity)` step.
    let step = |p: f32, v: f32, a: f32| -> (f32, f32) {
        let delta = (v + half_correction * a) * dt * phase_out;
        (p + delta, v + a * dt * phase_out)
    };
    let (npx, nvx) = step(px, vx, ax);
    let (npy, nvy) = step(py, vy, ay);
    let (npz, nvz) = step(pz, vz, az);
    ([npx, npy, npz], [nvx, nvy, nvz])
}

/// Advance an orientation by its angular velocity over `dt`, reproducing
/// `LLViewerObject::applyAngularVelocity` (a delta quaternion about the normalised
/// angular-velocity axis). A near-zero angular velocity leaves the rotation
/// unchanged.
///
/// The axis is in the region's frame, not the object's own, so the delta turns the
/// object after its rotation so far (the reference's `getRotation() * dQ`, which
/// reads left to right).
fn angular_step(rotation: Quat, angular_velocity: [f32; 3], dt: f32) -> Quat {
    let [ax, ay, az] = angular_velocity;
    let omega_sq = ax * ax + ay * ay + az * az;
    if omega_sq <= 1.0e-8 {
        return rotation;
    }
    let omega = omega_sq.sqrt();
    let angle = omega * dt;
    let axis = Vec3::new(ax / omega, ay / omega, az / omega);
    Quat::from_axis_angle(axis, angle)
        .mul_quat(rotation)
        .normalize()
}

/// Exponential-smoothing time constant (seconds) for easing the avatar's *rendered*
/// orientation toward its authoritative / dead-reckoned facing (P31.7). The own
/// avatar's facing arrives only as sparse `ObjectUpdate`s echoing the client-driven
/// `SetRotation` (P31.5, throttled to ~20 Hz and coarser once the sim re-broadcasts
/// it), so the target jumps in steps; a ~80 ms constant smooths those steps into a
/// fluid turn while staying responsive (it covers ~63 % of a step in one constant,
/// ~95 % in three) and converges to the target once turning stops, leaving no
/// standing lag.
const ROTATION_SMOOTHING_TAU_SECS: f32 = 0.08;

/// The time constant (seconds) for easing the avatar anchor's rendered
/// **translation** toward the authoritative / dead-reckoned position, the
/// translation counterpart of [`ROTATION_SMOOTHING_TAU_SECS`]. Kept short (~100 ms)
/// so the own avatar's rendered position stays responsive to input while the
/// per-update correction that used to hard-snap (the dead-reckoning rubberband) is
/// spread across a few frames instead of jumping in one.
const TRANSLATION_SMOOTHING_TAU_SECS: f32 = 0.1;

/// The distance (metres) beyond which a fresh authoritative avatar position is
/// **snapped** rather than eased: a region crossing's 256 m rebase or a teleport
/// must not glide across, exactly as the object path snaps past
/// [`OBJECT_SNAP_DISTANCE_M`]. Region-scale, so ordinary per-update prediction
/// error (sub-metre to a few metres) always eases.
const TRANSLATION_SNAP_DISTANCE_M: f32 = 32.0;

/// The framerate-independent exponential-smoothing blend factor for a frame of
/// length `dt` seconds and time constant `tau_secs` (`1 - e^(-dt/τ)`). A
/// non-positive `dt` blends fully (snap) so a paused / first frame cannot stall.
fn smoothing_alpha(dt: f32, tau_secs: f32) -> f32 {
    if dt <= 0.0 {
        return 1.0;
    }
    1.0 - (-dt / tau_secs).exp()
}

/// The exponential-smoothing blend factor for a frame of length `dt` seconds
/// (`1 - e^(-dt/τ)`), the framerate-independent easing toward the target facing. A
/// non-positive `dt` blends fully (snap) so a paused / first frame cannot stall.
fn rotation_smoothing_alpha(dt: f32) -> f32 {
    smoothing_alpha(dt, ROTATION_SMOOTHING_TAU_SECS)
}

/// The exponential-smoothing blend factor for a frame of length `dt` seconds, the
/// framerate-independent easing of the rendered translation toward the
/// authoritative / dead-reckoned position.
fn translation_smoothing_alpha(dt: f32) -> f32 {
    smoothing_alpha(dt, TRANSLATION_SMOOTHING_TAU_SECS)
}

/// The squared residual distance (metres²) below which [`eased_translation`]
/// converges exactly (~0.1 mm): the exponential ease is asymptotic and `f32`
/// rounding can stall it just short of the target, which would keep the anchor
/// `Transform` marked changed — and its whole subtree re-propagated — forever.
const TRANSLATION_SETTLE_EPSILON_SQ: f32 = 1.0e-8;

/// The next eased rendered anchor translation, given the last `rendered`
/// position, the current authoritative/dead-reckoned `target`, whether a region
/// crossing occurred this frame, and the frame's easing `alpha`. Called every
/// frame (the ease is continuous, not update-gated).
///
/// Snaps (returns `target`) across a region crossing or any region-scale jump
/// (a teleport / 256 m rebase) so the world does not glide across it; otherwise
/// eases from `rendered` toward `target`, spreading an ordinary per-update
/// prediction correction over a few frames instead of the visible hard snap —
/// with a terminal snap once the residual is sub-visible, so an idle avatar's
/// anchor actually reaches equality and settles.
fn eased_translation(rendered: Vec3, target: Vec3, region_crossed: bool, alpha: f32) -> Vec3 {
    if region_crossed || target.distance(rendered) > TRANSLATION_SNAP_DISTANCE_M {
        target
    } else {
        let next = rendered.lerp(target, alpha);
        if next.distance_squared(target) < TRANSLATION_SETTLE_EPSILON_SQ {
            target
        } else {
            next
        }
    }
}

/// The per-component margin for the rotation ease's terminal snap: an eased
/// quaternion within this of the target on every component is a sub-0.005°
/// residual — invisible, so the slerp converges exactly instead of stalling a
/// hair short (which would keep the anchor marked changed forever). (A cosine
/// margin cannot express this in `f32`: `1 - 1e-8` rounds to `1.0`.)
const ROTATION_SETTLE_EPSILON: f32 = 1.0e-5;

/// The Bevy-world orientation an avatar anchor is eased towards: the viewer's own
/// `held_heading` for the **own** avatar once it is known
/// ([`AvatarControls::held_heading`](sl_viewer_world_api::AvatarControls::held_heading)),
/// otherwise the authoritative / dead-reckoned facing of `motion`.
///
/// Every other avatar can only be drawn from what the simulator reports. The own
/// one is drawn from the heading the viewer turned it to, as the reference draws
/// its self avatar from the agent frame: the echo reaches that heading late and
/// parks short of it, and an idle avatar must not turn for anything but a key.
fn avatar_facing_target(motion: &MotionState, held_heading: Option<f32>) -> Quat {
    held_heading.map_or_else(
        || bevy_rotation_of(motion),
        |yaw| sl_to_bevy_rotation().mul_quat(Quat::from_rotation_z(yaw)),
    )
}

/// Ease the avatar anchor's rendered orientation toward `target` (its
/// [`avatar_facing_target`]) and return the value to write (P31.7), or `None` for a
/// placeholder sphere (which does not carry the object rotation), so only rigged
/// bodies smooth-turn. `dt` is the real (undilated) frame time — the smoothing is a
/// visual concern, independent of the physics clock.
///
/// Deliberately returns the rotation instead of taking the anchor's `Transform`:
/// passing a `Mut<Transform>` into a `&mut Transform` parameter deref-mut-coerces
/// and marks the component changed **every call**, no matter what is written
/// inside — which kept every idle avatar's anchor dirty per frame and defeated
/// the pose gate. The caller writes through the `Mut` only on an actual change.
fn smoothed_rotation(interp: &mut AvatarInterp, target: Quat, dt: f32) -> Option<Quat> {
    if !interp.apply_rotation {
        return None;
    }
    let alpha = rotation_smoothing_alpha(dt);
    let next = interp.rendered_rotation.slerp(target, alpha);
    interp.rendered_rotation = if next.abs_diff_eq(target, ROTATION_SETTLE_EPSILON) {
        target
    } else {
        next
    };
    Some(interp.rendered_rotation)
}

/// Which of the four axis-neighbour regions (`[-x, +x, -y, +y]`) are currently
/// known (a circuit / terrain seen for them), from the regions the session has
/// reported a time dilation for — the analogue of the reference viewer's
/// `clipToVisibleRegions`.
fn neighbours_known(dilations: &RegionTimeDilation, region: RegionHandle) -> [bool; 4] {
    let (gx, gy) = region.global_coordinates();
    let width = 256_u32;
    let known = |x: Option<u32>, y: Option<u32>| match (x, y) {
        (Some(x), Some(y)) => dilations
            .per_region
            .contains_key(&RegionHandle::from_global(x, y)),
        _ => false,
    };
    [
        known(gx.checked_sub(width), Some(gy)),
        known(gx.checked_add(width), Some(gy)),
        known(Some(gx), gy.checked_sub(width)),
        known(Some(gx), gy.checked_add(width)),
    ]
}

/// The inputs to [`clamp_prediction`]: an extrapolated pose plus the world facts
/// its guards need.
struct ClampInput {
    /// The extrapolated region-local position (Second Life Z-up metres).
    position: [f32; 3],
    /// The extrapolated linear velocity (metres/second).
    velocity: [f32; 3],
    /// The current linear acceleration (metres/second²).
    acceleration: [f32; 3],
    /// The ground floor to clamp the height above, or `None` for no floor.
    floor: Option<f32>,
    /// Which axis-neighbour regions are known (`[-x, +x, -y, +y]`).
    neighbours: [bool; 4],
    /// The current region-cross deadline (elapsed seconds), if crossing.
    region_cross_expire: Option<f64>,
    /// The current time (elapsed seconds).
    now: f64,
    /// How a crossing that starts now is bounded.
    crossing: CrossingPolicy,
}

/// The result of [`clamp_prediction`]: the clamped pose and the (possibly zeroed)
/// motion state to store back.
struct ClampOutput {
    /// The clamped region-local position.
    position: [f32; 3],
    /// The velocity to store (zeroed on an empty-edge clip / crossing timeout).
    velocity: [f32; 3],
    /// The acceleration to store (zeroed on an empty-edge clip or a crossing).
    acceleration: [f32; 3],
    /// The updated region-cross deadline.
    region_cross_expire: Option<f64>,
    /// The crossing ran out on a ridden vehicle: stop its spin too.
    stop_spin: bool,
}

/// The clamp result for one horizontal axis: its clamped coordinate, whether it
/// left the region into a void (an empty edge), and whether it left into a known
/// neighbour (a border crossing).
struct AxisClip {
    /// The coordinate after an empty-edge clip (unchanged when in-region or
    /// crossing into a neighbour).
    coordinate: f32,
    /// Left the region with no neighbour to enter.
    into_void: bool,
    /// Left the region into a known neighbour.
    crossing: bool,
}

/// Clip one horizontal coordinate against the region bounds, given whether the
/// lower / upper neighbour region is known.
fn clip_axis(coordinate: f32, lower_known: bool, upper_known: bool) -> AxisClip {
    if coordinate < 0.0 {
        if lower_known {
            AxisClip {
                coordinate,
                into_void: false,
                crossing: true,
            }
        } else {
            AxisClip {
                coordinate: 0.0,
                into_void: true,
                crossing: false,
            }
        }
    } else if coordinate > REGION_WIDTH_M {
        if upper_known {
            AxisClip {
                coordinate,
                into_void: false,
                crossing: true,
            }
        } else {
            AxisClip {
                coordinate: REGION_WIDTH_M,
                into_void: true,
                crossing: false,
            }
        }
    } else {
        AxisClip {
            coordinate,
            into_void: false,
            crossing: false,
        }
    }
}

/// The geometric guards on an extrapolated step, reproducing the reference
/// viewer's clamps: a region-height ceiling, a (permissive) ground floor, and the
/// off-region-edge clip / region-crossing cap. Returns the clamped position and
/// the (possibly zeroed) velocity / acceleration / region-cross deadline to store.
///
/// - Leaving the region into a **void** (no known neighbour): clip to the edge and
///   zero velocity + acceleration, waiting for a server update.
/// - Leaving into a **known neighbour**: a border crossing — zero acceleration and
///   bound the crossing to the policy's cap (at most [`REGION_CROSSING_CAP_SECS`]),
///   stopping motion past it; a ridden vehicle stops spinning as well.
fn clamp_prediction(input: ClampInput) -> ClampOutput {
    let [x, y, z] = input.position;
    let mut velocity = input.velocity;
    let mut acceleration = input.acceleration;

    // Region-height ceiling and (permissive) ground floor.
    let mut clamped_z = z.min(REGION_MAX_HEIGHT_M);
    if let Some(floor) = input.floor {
        clamped_z = clamped_z.max(floor);
    }

    // Off-region-edge clip, per horizontal axis. `neighbours` is `[-x, +x, -y, +y]`.
    let [neg_x, pos_x, neg_y, pos_y] = input.neighbours;
    let clip_x = clip_axis(x, neg_x, pos_x);
    let clip_y = clip_axis(y, neg_y, pos_y);
    let position = [clip_x.coordinate, clip_y.coordinate, clamped_z];
    let into_void = clip_x.into_void || clip_y.into_void;
    let crossing = clip_x.crossing || clip_y.crossing;

    let mut region_cross_expire = input.region_cross_expire;
    let mut stop_spin = false;
    if into_void {
        // Hit an empty region edge: stop motion and wait for a server update.
        velocity = [0.0; 3];
        acceleration = [0.0; 3];
        region_cross_expire = None;
    } else if crossing {
        // A predicted border crossing: no acceleration while crossing, and bound
        // the extrapolation (a second at most) so a laggy crossing does not
        // shoot off.
        acceleration = [0.0; 3];
        match region_cross_expire {
            None => region_cross_expire = Some(input.now + input.crossing.cap_secs),
            Some(expire) if input.now > expire => {
                velocity = [0.0; 3];
                stop_spin = input.crossing.stop_spin;
                region_cross_expire = None;
            }
            Some(_) => {}
        }
    } else {
        region_cross_expire = None;
    }

    ClampOutput {
        position,
        velocity,
        acceleration,
        region_cross_expire,
        stop_spin,
    }
}

/// Give each server-flagged physical prim a kinematic avian body and drive it: on
/// the frame an [`PhysicalObject`] update lands, snap to the authoritative pose
/// and (re)seed the interpolation; between updates, dead-reckon the pose forward
/// with the phase-out taper and the geometric clamps, exactly as the reference
/// viewer's `interpolateLinearMotion` does. The body stays **kinematic** (the sim
/// is authoritative) — it is never free-run under world gravity, so a settled
/// object the sim has gone silent about cannot drift. A vehicle an avatar sits
/// on gets the adaptive crossing limit of [`CrossingExtrapolator`].
#[expect(
    clippy::too_many_arguments,
    reason = "a Bevy system's parameters are its data access"
)]
pub(crate) fn drive_physical_objects(
    time: Res<Time>,
    liveness: Res<CircuitLiveness>,
    dilations: Res<RegionTimeDilation>,
    terrain: Res<TerrainState>,
    avatars: Res<AvatarState>,
    object_state: Res<ObjectState>,
    mut objects: Query<(
        Entity,
        Ref<PhysicalObject>,
        Option<&mut PhysicsInterp>,
        &mut Transform,
    )>,
    mut commands: Commands,
) {
    let now = time.elapsed_secs_f64();
    // The objects an avatar sits on. A seated avatar's parent is its linkset's
    // root, and only a root carries `PhysicalObject`, so a ridden vehicle is
    // matched directly.
    let ridden: HashSet<Entity> = avatars
        .seated
        .values()
        .filter_map(|target| object_state.entity_by_scoped(&target.seat))
        .collect();
    let dt_raw = time.delta_secs();
    // The scene origin, so a physical prim in a neighbour region is placed onto the
    // right terrain and re-based across a crossing (like avatars and static objects).
    let origin = terrain.origin();
    // The circuit looks stalled if no inbound event has been seen for longer than
    // the phase-out window (the analogue of `isBlocked` / a stale last-packet time).
    let circuit_stale = liveness
        .last_event_secs
        .is_some_and(|seen| now - seen > PHASE_OUT_START_SECS);

    for (entity, phys, interp, mut transform) in &mut objects {
        let Some(mut interp) = interp else {
            // Newly physical: seed the interpolation and place the entity at the
            // authoritative pose. The collision shape is owned by
            // `refine_physical_colliders` (a placeholder cuboid until the physics
            // shape and geometry arrive) and published to the moving-collider set
            // by `sync_dynamic_colliders`.
            debug!("physical object {entity} → kinematic mover");
            place(
                &mut transform,
                &phys.position,
                &sl_rotation_to_quat(&phys.rotation),
                region_offset_bevy(phys.region_handle, origin),
            );
            commands
                .entity(entity)
                .insert(PhysicsInterp::seeded(&phys, now));
            continue;
        };
        interp.track_riders(ridden.contains(&entity));

        // A fresh server update: reseed the prediction to truth and restart the
        // timers. Rather than *snapping* the rendered pose to truth (the visible
        // per-update rubberband), re-aim the decaying residual so the object eases
        // toward truth from wherever it was rendered last frame — the translation +
        // rotation counterpart of the avatar's P31.7 rotation ease. The collider
        // itself (including a rebuild on resize) is owned by
        // `refine_physical_colliders`; `reseed` only refreshes the cached scale.
        if phys.is_changed() {
            let predicted_pos = bevy_position_of(&interp.motion);
            let rendered_pos_before = Vec3::new(
                predicted_pos.x + interp.render_offset.x,
                predicted_pos.y + interp.render_offset.y,
                predicted_pos.z + interp.render_offset.z,
            );
            let rendered_rot_before = interp
                .render_rot_offset
                .mul_quat(bevy_rotation_of(&interp.motion));
            interp.reseed(&phys, now);
            reaim_residual(&mut interp, rendered_pos_before, rendered_rot_before);
            let region_offset = region_offset_bevy(interp.motion.region_handle, origin);
            place_smoothed(&mut interp, &mut transform, dt_raw, region_offset);
            continue;
        }

        // At rest (the flexi settle-latch pattern): a stationary prim whose
        // residuals are absorbed was written exactly once at latch time, so
        // skip the dead-reckon and the per-frame Transform write entirely. The
        // latched scene-origin offset must still match — the per-frame write is
        // the re-baser across an origin move — and any fresh server update
        // cleared the latch above (`reseed`).
        let region = interp.motion.region_handle;
        let region_offset = region_offset_bevy(region, origin);
        if let Some(rest_offset) = interp.rest {
            if rest_offset == region_offset {
                continue;
            }
            interp.rest = None;
        }

        // Between updates: dead-reckon forward.
        let region_dilation = dilations.per_region.get(&region).copied().unwrap_or(1.0);
        let dt = clamp_dilation(region_dilation) * dt_raw;
        let time_since_last_update = now - interp.last_message_secs;
        if dt <= 0.0 || time_since_last_update <= 0.0 {
            interp.last_interp_secs = now;
            // Keep easing any outstanding residual even on a stalled physics frame.
            place_smoothed(&mut interp, &mut transform, dt_raw, region_offset);
            continue;
        }

        let phase_out = phase_out_factor(
            time_since_last_update,
            now - interp.last_interp_secs,
            interp.last_interp_secs - interp.last_message_secs > PHASE_OUT_START_SECS,
            circuit_stale,
        );
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "phase_out is a 0.0..=1.0 ratio; f32 precision is ample"
        )]
        let phase_out_f32 = phase_out as f32;
        let neighbours = neighbours_known(&dilations, region);
        let [scale_x, scale_y, scale_z] = interp.collider_scale;
        let crossing = CrossingPolicy::for_motion(interp.crossing.as_ref(), &interp.motion);
        advance_motion(
            &mut interp.motion,
            neighbours,
            dt,
            phase_out_f32,
            now,
            crossing,
            // Objects use the permissive ground floor (they may sink underground);
            // only a laggy prediction running arbitrarily far below is stopped.
            |predicted_x, predicted_y| {
                ground_floor(
                    terrain.land_height(region, predicted_x, predicted_y),
                    &Vector {
                        x: scale_x,
                        y: scale_y,
                        z: scale_z,
                    },
                )
            },
        );
        interp.last_interp_secs = now;
        // Render the freshly dead-reckoned pose, easing away any residual left over
        // from the last authoritative correction (zero in steady prediction).
        place_smoothed(&mut interp, &mut transform, dt_raw, region_offset);

        // Settled? Zero the residuals exactly, write the exact pose one final
        // time, and latch — the next frames skip this prim entirely until a
        // server update or an origin move wakes it.
        if physical_object_settled(
            &interp.motion,
            interp.render_offset,
            interp.render_rot_offset,
        ) {
            interp.render_offset = Vec3::ZERO;
            interp.render_rot_offset = Quat::IDENTITY;
            place_smoothed(&mut interp, &mut transform, dt_raw, region_offset);
            interp.rest = Some(region_offset);
        }
    }
}

/// A `[f32; 3]` motion component triple as a Second Life [`Vector`], for handing a
/// predicted position back to [`place`] (destructured rather than indexed to satisfy
/// the workspace lints).
const fn array_to_vector(array: [f32; 3]) -> Vector {
    let [x, y, z] = array;
    Vector { x, y, z }
}

/// Write a physical object's Second Life region-local pose into its Bevy world
/// [`Transform`], applying the single Second Life → Bevy basis change (the same
/// mapping a root object's `object_transform` uses). The entity carries no scale
/// (it rides the geometry holder), so only translation and rotation are set.
fn place(transform: &mut Transform, position: &Vector, sl_rotation: &Quat, region_offset: Vec3) {
    let local = sl_to_bevy_vec(position);
    // `region_offset` places a physical prim in a neighbour region onto the right
    // terrain (zero for the root region); added only to the final translation, so
    // the residual math stays in region-local space and self-corrects the offset
    // every frame when the scene origin moves (a crossing).
    transform.translation = Vec3::new(
        local.x + region_offset.x,
        local.y + region_offset.y,
        local.z + region_offset.z,
    );
    transform.rotation = sl_to_bevy_rotation().mul_quat(*sl_rotation);
}

/// The Bevy-world position of a predicted motion: its Second Life region-local
/// position carried through the single Second Life → Bevy basis change (the same
/// mapping [`place`] applies).
fn bevy_position_of(motion: &MotionState) -> Vec3 {
    sl_to_bevy_vec(&array_to_vector(motion.position))
}

/// Decay a physical object's render residual one frame and write the resulting
/// **rendered** pose (predicted pose composed with the decaying residual) into its
/// [`Transform`]. `dt` is the real (undilated) frame time — the smoothing is a
/// visual concern, independent of the physics clock. In steady dead-reckoned
/// motion the residual is zero, so the rendered pose is the prediction; just after
/// a divergent authoritative update it eases the correction in over
/// [`OBJECT_SMOOTHING_TAU_SECS`] instead of snapping (the object rubberband fix).
fn place_smoothed(
    interp: &mut PhysicsInterp,
    transform: &mut Transform,
    dt: f32,
    region_offset: Vec3,
) {
    let alpha = smoothing_alpha(dt, OBJECT_SMOOTHING_TAU_SECS);
    // Decay the residual toward zero (position) / identity (rotation).
    interp.render_offset = interp.render_offset.lerp(Vec3::ZERO, alpha);
    interp.render_rot_offset = interp.render_rot_offset.slerp(Quat::IDENTITY, alpha);
    let predicted_pos = bevy_position_of(&interp.motion);
    let predicted_rot = bevy_rotation_of(&interp.motion);
    // `region_offset` is applied only to the final translation (a neighbour
    // region's prim onto the right terrain, zero for the root region); the
    // residual (`render_offset`) stays in region-local space, so a crossing that
    // moves the origin self-corrects here each frame without re-basing the interp.
    transform.translation = Vec3::new(
        predicted_pos.x + interp.render_offset.x + region_offset.x,
        predicted_pos.y + interp.render_offset.y + region_offset.y,
        predicted_pos.z + interp.render_offset.z + region_offset.z,
    );
    transform.rotation = interp.render_rot_offset.mul_quat(predicted_rot).normalize();
}

/// Re-aim a physical object's render residual so its rendered pose stays continuous
/// across an authoritative re-seed: the residual is set to the gap between the pose
/// rendered *last* frame (`rendered_*_before`) and the fresh truth
/// (`interp.motion`, already re-seeded), so the ease continues from where the object
/// visibly was rather than jumping to truth. A gap larger than
/// [`OBJECT_SNAP_DISTANCE_M`] is a discontinuity (region crossing / rebase /
/// teleport): the residual is zeroed so the object snaps to truth instead of sliding.
fn reaim_residual(
    interp: &mut PhysicsInterp,
    rendered_pos_before: Vec3,
    rendered_rot_before: Quat,
) {
    let predicted_pos = bevy_position_of(&interp.motion);
    let predicted_rot = bevy_rotation_of(&interp.motion);
    let offset = Vec3::new(
        rendered_pos_before.x - predicted_pos.x,
        rendered_pos_before.y - predicted_pos.y,
        rendered_pos_before.z - predicted_pos.z,
    );
    if offset.length() > OBJECT_SNAP_DISTANCE_M {
        // A region-scale jump: snap (render at truth), don't slide across the gap.
        interp.render_offset = Vec3::ZERO;
        interp.render_rot_offset = Quat::IDENTITY;
    } else {
        interp.render_offset = offset;
        interp.render_rot_offset = rendered_rot_before.mul_quat(predicted_rot.inverse());
    }
}

/// Strip the dead-reckoning state from an entity that is no longer a physical
/// root (its [`PhysicalObject`] marker was removed by `apply_physics`
/// ([`sl_viewer_world_objects::objects`]) — e.g. a
/// prim made non-physical, relinked as a child, or attached), so it stops being
/// driven. Dropping [`RefinedCollider`] also drops it from the moving-collider
/// set on the next [`sync_dynamic_colliders`] pass.
pub(crate) fn detach_physical_bodies(
    stale: Query<Entity, (With<PhysicsInterp>, Without<PhysicalObject>)>,
    mut commands: Commands,
) {
    for entity in &stale {
        commands
            .entity(entity)
            .remove::<(PhysicsInterp, RefinedCollider)>();
    }
}

/// The stricter `getMinAllowedZ` ground floor the reference viewer applies to an
/// **avatar**: the land height under it plus half its bounding-box height, so a
/// laggy avatar's reported (near-pelvis) position stays above the terrain and its
/// feet do not sink under it (`resolveLandHeightGlobal + 0.5 * size.mV[VZ]`). This
/// is the one guard [`ground_floor`] deliberately keeps permissive for objects
/// (which may legitimately sink underground). `None` land height (terrain not yet
/// ingested) means no floor.
fn avatar_ground_floor(land_height: Option<f32>, height: f32) -> Option<f32> {
    land_height.map(|land| land + 0.5 * height)
}

/// A collision plane whose up-axis component is below this is treated as absent (a
/// near-vertical plane cannot be a floor, and dividing by its tiny `nz` would
/// explode). Mirrors [`sl_viewer_world_avatar::ground`]'s guard.
const PLANE_NORMAL_EPSILON: f32 = 1.0e-3;

/// `SL_VIEWER_LOG_AVATAR_GROUND=1` traces the avatar ground floor
/// ([`avatar_collision_floor`]): the reported / floored Second Life Z, the land
/// height and whether a collision plane was present, the resolved floor, and the
/// anchor's target vs rendered Y. Fires only when the floor actually lifted the
/// avatar (or a plane was present), so a settled avatar does not flood the trace.
/// Silent by default; read once.
fn log_avatar_ground_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var("SL_VIEWER_LOG_AVATAR_GROUND")
            .is_ok_and(|value| value == "1" || value == "true")
    })
}

/// The Second Life **capsule-centre Z** floor for an avatar at region-local
/// `(x, y)`: the terrain land height and, when the simulator reports a collision
/// (foot) plane, that plane's height there — whichever is higher — each lifted by
/// half the avatar's height (the reported position is the capsule centre, the feet
/// `0.5·height` below it). `None` when neither is known.
///
/// This is the authoritative-ground version of `avatar_ground_floor`: the
/// simulator's foot plane is the surface it says the avatar is standing on
/// (including a prim floor above the terrain, and present even while the region's
/// land patches are mid-rebuild), so flooring the rendered avatar to it is what
/// keeps a bouncing / low authoritative position from dropping the avatar through
/// the ground — the same plane the reference viewer plants feet on
/// ([`sl_viewer_world_avatar::ground`]).
fn avatar_collision_floor(
    plane: Option<[f32; 4]>,
    land_height: Option<f32>,
    x: f32,
    y: f32,
    height: f32,
) -> Option<f32> {
    let plane_z = plane.and_then(|[nx, ny, nz, w]| {
        (nz.abs() >= PLANE_NORMAL_EPSILON).then_some((w - nx * x - ny * y) / nz)
    });
    let ground = match (land_height, plane_z) {
        (Some(land), Some(plane_z)) => Some(land.max(plane_z)),
        (Some(land), None) => Some(land),
        (None, Some(plane_z)) => Some(plane_z),
        (None, None) => None,
    };
    ground.map(|ground| ground + 0.5 * height)
}

/// Dead-reckon every full-object avatar between server updates (P31.4), the avatar
/// counterpart of `drive_physical_objects`: on the frame an [`AvatarMotion`]
/// update lands, `apply_object`(sl_viewer_world_avatar::avatars) has already snapped the anchor to
/// the authoritative pose, so this only (re)seeds the interpolation; between
/// updates it advances the predicted pose with the same phase-out taper and
/// geometric clamps as the object path — but with the **stricter avatar ground
/// floor** (`avatar_ground_floor`) so a laggy avatar does not sink under the
/// terrain. The avatar stays kinematic (sim-authoritative); the predicted motion is
/// applied to the anchor as a translation *delta* (plus, for a rigged body, the
/// predicted orientation), leaving the root-drop render offset intact.
#[expect(
    clippy::type_complexity,
    reason = "the dead-reckoner's avatar query — motion, interpolation state, anchor transform \
              and whether its seat went away — with a `Without<Seated>` filter so a \
              seat-driven avatar is left alone"
)]
pub(crate) fn drive_avatar_motion(
    time: Res<Time>,
    liveness: Res<CircuitLiveness>,
    dilations: Res<RegionTimeDilation>,
    terrain: Res<TerrainState>,
    mut avatars: Query<
        (
            Entity,
            Ref<AvatarMotion>,
            Option<&mut AvatarInterp>,
            &mut Transform,
            Has<sl_viewer_world_api::SeatLost>,
        ),
        // A seated avatar rides its seat, not the region: `place_seated_avatars`
        // drives its anchor, so the region-space dead-reckoner must leave it be.
        Without<sl_viewer_world_api::Seated>,
    >,
    // Which anchor is the own avatar's, and the heading it is drawn facing
    // ([`avatar_facing_target`]).
    own: (Res<SlIdentity>, Res<AvatarState>, Res<AvatarControls>),
    mut commands: Commands,
) {
    let (identity, avatar_state, controls) = own;
    let own_anchor = identity
        .agent_id
        .and_then(|agent| avatar_state.body_root_of(agent));
    let now = time.elapsed_secs_f64();
    let dt_raw = time.delta_secs();
    let circuit_stale = liveness
        .last_event_secs
        .is_some_and(|seen| now - seen > PHASE_OUT_START_SECS);

    for (entity, motion, interp, mut transform, seat_lost) in &mut avatars {
        if seat_lost {
            if !motion.is_changed() {
                // Its seat went away before the simulator stood it up: its
                // motion is relative to that seat and its interpolation is
                // where it stood before it sat, so it stays where the seat
                // left it. The eased pose follows the anchor, so the glide
                // after the next update starts from here.
                if let Some(mut interp) = interp {
                    interp.rendered_translation = transform.translation;
                    interp.target_translation = transform.translation;
                    interp.rendered_rotation = transform.rotation;
                }
                continue;
            }
            commands
                .entity(entity)
                .remove::<sl_viewer_world_api::SeatLost>();
        }
        let Some(mut interp) = interp else {
            // Newly tracked: seed the interpolation. The anchor is already at the
            // authoritative pose (placed by `apply_object`), so nothing to move.
            debug!(
                "avatar {entity} → dead-reckoned (height {:.2} m, rotates {})",
                motion.height, motion.apply_rotation
            );
            commands.entity(entity).insert(AvatarInterp::seeded(
                &motion,
                now,
                transform.translation,
            ));
            continue;
        };

        // Update the authoritative/predicted `target_translation` this frame, and
        // note whether it moved discontinuously (a region crossing) so the ease
        // below snaps rather than glides.
        let mut region_crossed = false;
        if motion.is_changed() {
            // A fresh server update: `apply_object` already snapped the anchor to
            // the authoritative pose, so capture that as the new target.
            region_crossed = interp.motion.region_handle != motion.region_handle;
            interp.target_translation = transform.translation;
            interp.reseed(&motion, now);
        } else {
            // Between updates: dead-reckon forward and advance the target by the
            // prediction delta (a Bevy-space delta, so the root-drop render offset
            // R23 baked into the target is preserved).
            let region = interp.motion.region_handle;
            let region_dilation = dilations.per_region.get(&region).copied().unwrap_or(1.0);
            let dt = clamp_dilation(region_dilation) * dt_raw;
            let time_since_last_update = now - interp.last_message_secs;
            if dt > 0.0 && time_since_last_update > 0.0 {
                let phase_out = phase_out_factor(
                    time_since_last_update,
                    now - interp.last_interp_secs,
                    interp.last_interp_secs - interp.last_message_secs > PHASE_OUT_START_SECS,
                    circuit_stale,
                );
                #[expect(
                    clippy::as_conversions,
                    clippy::cast_possible_truncation,
                    reason = "phase_out is a 0.0..=1.0 ratio; f32 precision is ample"
                )]
                let phase_out_f32 = phase_out as f32;
                let neighbours = neighbours_known(&dilations, region);
                let height = interp.height;
                let previous = interp.motion.position;
                advance_motion(
                    &mut interp.motion,
                    neighbours,
                    dt,
                    phase_out_f32,
                    now,
                    CrossingPolicy::FIXED,
                    // Avatars use the stricter ground floor so a laggy avatar does
                    // not sink under the terrain (the one guard the object path
                    // leaves permissive).
                    |predicted_x, predicted_y| {
                        avatar_ground_floor(
                            terrain.land_height(region, predicted_x, predicted_y),
                            height,
                        )
                    },
                );
                let [prev_x, prev_y, prev_z] = previous;
                let [next_x, next_y, next_z] = interp.motion.position;
                let delta = sl_to_bevy_vec(&Vector {
                    x: next_x - prev_x,
                    y: next_y - prev_y,
                    z: next_z - prev_z,
                });
                interp.target_translation = Vec3::new(
                    interp.target_translation.x + delta.x,
                    interp.target_translation.y + delta.y,
                    interp.target_translation.z + delta.z,
                );
            }
            interp.last_interp_secs = now;
        }

        // Floor the avatar to the simulator's **authoritative ground** — the terrain
        // land height and, when present, the collision (foot) plane the sim reports
        // (the surface it says the avatar's feet are on, including a prim floor above
        // the terrain). Applied to the authoritative *and* dead-reckoned position, so
        // a bouncing / low reported Z (an unstable avatar the sim reports metres below
        // the ground it is standing on) can never drop the avatar through it. The
        // anchor's Bevy Y is a constant offset from the Second Life capsule Z (root
        // drop + region offset), so raising the capsule Z by `Δ` raises the anchor Y
        // by the same `Δ` — no root-drop maths needed. Released (`None`) only when the
        // sim reports no ground at all (airborne over an un-ingested region).
        let [px, py, reported_z] = interp.motion.position;
        let land = terrain.land_height(interp.motion.region_handle, px, py);
        let plane_present = motion.collision_plane().is_some();
        let floor_z = avatar_collision_floor(motion.collision_plane(), land, px, py, interp.height);
        let floor_bevy_y = floor_z.map(|floor_z| {
            // The Bevy anchor Y of the floor, via the constant `anchor.y − capsule.z`.
            let floor_y = interp.target_translation.y + (floor_z - reported_z);
            interp.motion.position = [px, py, reported_z.max(floor_z)];
            interp.target_translation.y = interp.target_translation.y.max(floor_y);
            floor_y
        });

        // Ease the rendered translation toward the target *every* frame (the
        // translation counterpart of the orientation easing, P31.7) so a per-update
        // correction spreads over a few frames instead of hard-snapping (the
        // dead-reckoning rubberband) — and, crucially, so a short teleport that
        // leaves the avatar standing still still converges fully to the destination
        // rather than freezing part-way once updates stop. A region crossing /
        // teleport-scale jump snaps instead of gliding.
        interp.rendered_translation = eased_translation(
            interp.rendered_translation,
            interp.target_translation,
            region_crossed,
            translation_smoothing_alpha(dt_raw),
        );
        // Hard-floor the rendered height (no eased glide up from a sink): the avatar
        // must never render below the authoritative ground even mid-ease.
        if let Some(floor_y) = floor_bevy_y {
            interp.rendered_translation.y = interp.rendered_translation.y.max(floor_y);
        }

        if log_avatar_ground_enabled() {
            // Only when the floor lifted the avatar (the fall-through it prevents) or a
            // plane was present (so a trapped jump/fall would show up as a lift while
            // airborne), to keep the trace readable.
            let lifted = floor_z.is_some_and(|floor_z| reported_z < floor_z - 0.01);
            if lifted || plane_present {
                let floored_z = floor_z.map_or(reported_z, |floor_z| reported_z.max(floor_z));
                info!(
                    "avatar-ground {entity}: reported_z={reported_z:.3} floored_z={floored_z:.3} \
                     land={land:?} plane={plane_present} floor_z={floor_z:?} lifted={lifted} \
                     target_y={:.3} rendered_y={:.3} update={}",
                    interp.target_translation.y,
                    interp.rendered_translation.y,
                    motion.is_changed(),
                );
            }
        }
        // Write-on-change: once the ease's terminal snap converges, an idle
        // avatar's anchor stops being marked changed — which stops Bevy's
        // change-gated propagation re-walking its ~200-entity subtree every
        // frame (and is the precondition for skipping the skeleton driver).
        if transform.translation != interp.rendered_translation {
            transform.translation = interp.rendered_translation;
        }
        let held_heading = (own_anchor == Some(entity))
            .then(|| controls.held_heading())
            .flatten();
        let target = avatar_facing_target(&interp.motion, held_heading);
        if let Some(rotation) = smoothed_rotation(&mut interp, target, dt_raw)
            && transform.rotation != rotation
        {
            transform.rotation = rotation;
        }
    }
}

/// The standing avatar anchors [`hold_avatar_pose_overrides`] may place: their
/// interpolation and transform (a type alias per `clippy::type_complexity`).
type HeldAvatarAnchors<'w, 's> = Query<
    'w,
    's,
    (&'static mut AvatarInterp, &'static mut Transform),
    (With<AvatarMotion>, Without<sl_viewer_world_api::Seated>),
>;

/// Draw every avatar the build tools moved where they put it
/// ([`AvatarPoseOverrides`], the reference's `overrideAvatarUpdates`), over
/// what [`drive_avatar_motion`] made of the grid's updates this frame.
///
/// A held position goes through the same offset between the anchor and the
/// reported position the dead-reckoner keeps (the root drop and the region
/// offset), so a moved body stands as it would standing there. The eased pose
/// is moved with it, so an avatar let go glides back to where the grid has it.
/// A seated avatar rides its seat and is not held, as the reference holds only
/// an avatar without a parent.
pub(crate) fn hold_avatar_pose_overrides(
    overrides: Option<Res<AvatarPoseOverrides>>,
    avatar_state: Res<AvatarState>,
    mut avatars: HeldAvatarAnchors,
) {
    let Some(overrides) = overrides else {
        return;
    };
    for (agent, held) in overrides.iter() {
        let Some(anchor) = avatar_state.body_root_of(agent) else {
            continue;
        };
        let Ok((mut interp, mut transform)) = avatars.get_mut(anchor) else {
            continue;
        };
        if let Some(position) = &held.position {
            let [x, y, z] = interp.motion.position;
            let reckoned = sl_to_bevy_vec(&Vector { x, y, z });
            let edited = sl_to_bevy_vec(position);
            let translation = Vec3::new(
                edited.x + (interp.target_translation.x - reckoned.x),
                edited.y + (interp.target_translation.y - reckoned.y),
                edited.z + (interp.target_translation.z - reckoned.z),
            );
            interp.rendered_translation = translation;
            if transform.translation != translation {
                transform.translation = translation;
            }
        }
        if let Some(rotation) = &held.rotation
            && interp.apply_rotation
        {
            let rotation = sl_viewer_kit::coords::sl_to_bevy_object_rotation(rotation);
            interp.rendered_rotation = rotation;
            if transform.rotation != rotation {
                transform.rotation = rotation;
            }
        }
    }
}

/// The per-object physics-shape data the viewer has learned, keyed by full
/// [`ObjectKey`] (the id the `GetObjectPhysicsData` capability reply uses). Folded
/// by `ingest_object_physics_data` from both the capability reply
/// ([`SlSessionEvent::ObjectPhysicsData`]) and the unsolicited event-queue push
/// ([`SlSessionEvent::ObjectPhysicsProperties`]), and read by
/// `refine_physical_colliders` to pick each physical object's collision shape
/// and by the build floater's Features tab to show and edit a prim's physics
/// shape type and material.
#[derive(Resource, Debug, Default)]
pub struct ObjectPhysicsShapes {
    /// The latest physics data for each object, keyed by full key.
    data: HashMap<ObjectKey, ObjectPhysicsData>,
    /// The objects a `GetObjectPhysicsData` request has already been sent for, so
    /// `request_object_physics_data` asks the grid exactly once per object.
    requested: HashSet<ObjectKey>,
}

impl ObjectPhysicsShapes {
    /// The physics record the grid last stated for `key` (or the viewer last
    /// sent for it), or [`None`] before any arrived. Both grids push one over
    /// the event queue whenever the object is selected.
    #[must_use]
    pub fn get(&self, key: &ObjectKey) -> Option<&ObjectPhysicsData> {
        self.data.get(key)
    }

    /// Record `data` as `key`'s physics at once, ahead of the grid's answer
    /// to the edit that sends it: the reference's `LLViewerObject::
    /// setPhysics*` setters, which change the object before `updateFlags`
    /// goes out. The grid's own record replaces it when it arrives.
    pub fn apply_local_edit(&mut self, key: ObjectKey, data: ObjectPhysicsData) {
        let _previous = self.data.insert(key, data);
    }
}

impl WorldScoped for ObjectPhysicsShapes {
    /// Forget every learned shape and every "already asked" mark.
    ///
    /// Both are keyed by objects only the departed region streams; neither map
    /// had a removal of any kind, so they grew for the whole session. The
    /// destination's physical objects re-request on their first
    /// [`PhysicalObject`] insertion, exactly as they did on login.
    fn purge_world(&mut self, _purge: WorldPurge, _commands: &mut Commands) {
        self.data.clear();
        self.requested.clear();
    }
}

/// Request the `GetObjectPhysicsData` capability data for every newly-flagged
/// physical object exactly once. The grid only *pushes* `ObjectPhysicsProperties`
/// when a prim's physics material changes (OpenSim `SceneGraph.UpdateExtraPhysics`),
/// so a proactive request is the reliable way to learn a streamed-in object's
/// collision shape. A no-op when the region seed omits the capability.
pub(crate) fn request_object_physics_data(
    new_physical: Query<&PhysicalObject, Added<PhysicalObject>>,
    mut shapes: ResMut<ObjectPhysicsShapes>,
    mut writer: MessageWriter<SlCommand>,
) {
    let mut object_ids = Vec::new();
    for phys in &new_physical {
        if shapes.requested.insert(phys.full_key) {
            object_ids.push(phys.full_key);
        }
    }
    if !object_ids.is_empty() {
        writer.write(SlCommand(Command::RequestObjectPhysicsData { object_ids }));
    }
}

/// Fold the object physics data from both delivery paths into
/// `ObjectPhysicsShapes`: the `GetObjectPhysicsData` capability reply (already
/// keyed by full [`ObjectKey`]) and the unsolicited `ObjectPhysicsProperties`
/// event-queue push (keyed by [`ScopedObjectId`](sl_client_bevy::ScopedObjectId),
/// translated to the full key via the tracked object table so both paths land
/// under the same key).
pub(crate) fn ingest_object_physics_data(
    mut events: MessageReader<SlEvent>,
    objects: Res<ObjectState>,
    mut shapes: ResMut<ObjectPhysicsShapes>,
) {
    for event in events.read() {
        match &event.0 {
            SlSessionEvent::ObjectPhysicsData(entries) => {
                for (key, data) in entries {
                    shapes.data.insert(*key, *data);
                }
            }
            SlSessionEvent::ObjectPhysicsProperties(entries) => {
                for (scoped, data) in entries {
                    if let Some(key) = objects.full_key(scoped) {
                        shapes.data.insert(key, *data);
                    }
                }
            }
            _ => {}
        }
    }
}

/// Records the current collision [`SharedShape`] (and what shape / scale it was
/// built for) of a physical object, so `refine_physical_colliders` rebuilds it
/// only when the shape data, the geometry, or the scale actually change, and
/// [`sync_dynamic_colliders`] publishes it into the moving-collider set.
#[derive(Component)]
pub(crate) struct RefinedCollider {
    /// The parry collision shape at the current scale, or [`None`] for a
    /// `PhysicsShapeType::None` prim (no collider).
    collider: Option<SharedShape>,
    /// The physics-shape type the collider was built for, or [`None`] while the
    /// object's physics data has not yet arrived (a placeholder cuboid stands in).
    shape: Option<PhysicsShapeType>,
    /// What this collider is still waiting for, if anything — a stand-in cuboid
    /// awaiting the object's tessellated geometry, or a visual-geometry shape
    /// awaiting the mesh's lighter uploaded physics shape. See [`ColliderWait`].
    wait: ColliderWait,
    /// The object scale (floored extents, metres per axis) the collider was built
    /// for, so a genuine resize rebuilds it.
    scale: [f32; 3],
}

/// Whether a physics-shape type needs the object's tessellated geometry to build
/// its collider (convex hull / prim / an unrecognised type), as opposed to
/// [`PhysicsShapeType::None`] (no collider) which needs no geometry.
const fn shape_wants_geometry(shape: PhysicsShapeType) -> bool {
    matches!(
        shape,
        PhysicsShapeType::Prim | PhysicsShapeType::ConvexHull | PhysicsShapeType::Other(_)
    )
}

/// What an object's current collision shape is still waiting for — the whole of
/// "is it worth building this one again?" in one value, recorded on the collider
/// when it is installed and consulted by [`collider_wait_due`] on the frames after.
///
/// Both collider builders used to record this as a bare "is it final?" flag and
/// answer *no* for two unrelated situations: geometry that has not streamed in yet
/// (which arrives, and announces itself no other way, so the retry is right) and a
/// mesh standing on its heavy visual geometry while its light uploaded physics
/// shape fetches (where the retry is right only until that fetch *answers*). A mesh
/// that carries no physics block never answers with a shape, so the second case
/// used to retry every frame forever — re-gathering the geometry, rebuilding the
/// trimesh, re-inserting the collider and rebuilding the raycast BVH behind it
/// (`viewer-audit-collider-settle-treadmill`). Naming the wait is what lets
/// "no physics block" settle while "not fetched yet" keeps trying.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ColliderWait {
    /// Nothing. This is the shape the object keeps until the object itself changes
    /// (a resize, a new physics-shape type), which the ordinary staleness tests
    /// catch.
    Nothing,
    /// The object's tessellated geometry, not yet spawned / uploaded. Retried every
    /// frame: its arrival is not observable any other way, and until there are
    /// vertices the retry builds nothing.
    Geometry,
    /// The named mesh's uploaded physics shape, which would replace a stand-in built
    /// from the visual geometry. Retried only once that fetch resolves, one way or
    /// the other.
    MeshPhysics(MeshKey),
}

/// What a collider just built from an object's **visual geometry** is still waiting
/// for. `mesh` is the object's mesh id and that mesh's physics availability, or
/// [`None`] for a plain prim / sculpt, whose tessellated geometry is the final word.
///
/// The invariant this exists to make assertable: a mesh whose physics is terminally
/// [`Absent`](MeshPhysicsAvailability::Absent), with usable geometry to stand on,
/// settles.
const fn geometry_collider_wait(
    mesh: Option<(MeshKey, MeshPhysicsAvailability)>,
    points_empty: bool,
) -> ColliderWait {
    if points_empty {
        // Nothing was built from: a placeholder cuboid stands in until the faces
        // arrive.
        return ColliderWait::Geometry;
    }
    match mesh {
        // The physics fetch has not answered yet, so this heavier shape is a
        // stand-in worth replacing when it does.
        Some((key, MeshPhysicsAvailability::Pending)) => ColliderWait::MeshPhysics(key),
        // `Absent` is an answer: the mesh carries no physics block, so the visual
        // geometry *is* its final collision shape. `Ready` reaches here only when the
        // decoded physics turned out to hold no usable shape — equally final. And a
        // plain prim never had anything else coming.
        _ => ColliderWait::Nothing,
    }
}

/// Whether a collider that recorded `wait` is worth building again this frame.
/// `physics` answers where a mesh's uploaded physics shape stands —
/// [`MeshManager::physics_availability`] in the viewer, a fixed answer in the tests.
///
/// The one case that must say *no* is a wait on a physics fetch that has not
/// answered: rebuilding then produces the identical shape from the identical
/// geometry, at the cost of a trimesh and a raycast-BVH rebuild.
fn collider_wait_due(
    wait: ColliderWait,
    physics: impl FnOnce(MeshKey) -> MeshPhysicsAvailability,
) -> bool {
    match wait {
        ColliderWait::Nothing => false,
        ColliderWait::Geometry => true,
        ColliderWait::MeshPhysics(key) => physics(key) != MeshPhysicsAvailability::Pending,
    }
}

/// Whether two floored collider-extent triples differ enough to warrant a rebuild.
fn extents_differ(a: [f32; 3], b: [f32; 3]) -> bool {
    a.iter().zip(&b).any(|(x, y)| (x - y).abs() > f32::EPSILON)
}

/// Append a mesh's triangle indices to `out`, offsetting each vertex index by
/// `base` (the count of vertices already gathered from earlier faces) so several
/// faces combine into one trimesh index buffer. Handles both `u16` and `u32` index
/// buffers; a non-triangle-list remainder is ignored.
fn append_triangles(out: &mut Vec<[u32; 3]>, indices: &Indices, base: u32) {
    match indices {
        Indices::U16(values) => {
            for &[a, b, c] in values.as_chunks::<3>().0 {
                out.push([
                    base.saturating_add(u32::from(a)),
                    base.saturating_add(u32::from(b)),
                    base.saturating_add(u32::from(c)),
                ]);
            }
        }
        Indices::U32(values) => {
            for &[a, b, c] in values.as_chunks::<3>().0 {
                out.push([
                    base.saturating_add(a),
                    base.saturating_add(b),
                    base.saturating_add(c),
                ]);
            }
        }
    }
}

/// Gather an object's own tessellated geometry — the faces under its
/// `GeometryHolder` child, **excluding** the linkset child prims that also parent
/// to the object entity — as a point cloud plus a triangle index buffer, each
/// vertex carried through the holder's own [`Transform`] into the object entity's
/// local frame (the frame its collision [`SharedShape`] lives in). Empty until the
/// geometry has been spawned and its meshes uploaded (an object still waiting on a
/// mesh / sculpt fetch).
///
/// The holder's transform, not the object scale, is what puts the vertices in
/// metres, because that is what the faces render through: a rigid prim's holder
/// carries the object scale, but a flexi prim's or a grass clump's geometry is
/// already in metres under an identity holder, and a tree's holder carries the
/// reference's magnitude-of-scale radius, its fixed yaw and its trunk nudge.
/// Multiplying by the object scale here scaled a physical flexi twice and a tree by
/// the wrong amount.
fn gather_object_geometry(
    object_entity: Entity,
    children_q: &Query<&Children>,
    holders: &Query<&Transform, With<GeometryHolder>>,
    mesh_handles: &Query<&Mesh3d>,
    meshes: &Assets<Mesh>,
) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let mut points = Vec::new();
    let mut indices = Vec::new();
    let Ok(object_children) = children_q.get(object_entity) else {
        return (points, indices);
    };
    // The object's own geometry hangs off its single geometry-holder child; its
    // linkset children (separate `SceneObject`s with their own holders/scales) are
    // skipped so a root prim's collider is its own shape, not the whole linkset.
    let Some((holder, holder_transform)) = object_children
        .iter()
        .find_map(|child| holders.get(child).ok().map(|transform| (child, *transform)))
    else {
        return (points, indices);
    };
    let Ok(faces) = children_q.get(holder) else {
        return (points, indices);
    };
    for &face in faces {
        let Ok(mesh3d) = mesh_handles.get(face) else {
            continue;
        };
        let Some(mesh) = meshes.get(&mesh3d.0) else {
            continue;
        };
        let Some(VertexAttributeValues::Float32x3(positions)) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            continue;
        };
        let base = u32::try_from(points.len()).unwrap_or(u32::MAX);
        points.extend(
            positions
                .iter()
                .map(|&position| holder_transform.transform_point(Vec3::from_array(position))),
        );
        if let Some(mesh_indices) = mesh.indices() {
            append_triangles(&mut indices, mesh_indices, base);
        }
    }
    (points, indices)
}

/// What a prim's collider is built from, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the server physics shapes,
/// the object model, the decoded-mesh cache the physics LOD comes out of, the
/// Bevy mesh store, and the hierarchy walk from an object down to the rendered
/// mesh handles a visual-geometry fallback reads.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct ColliderSources<'w, 's> {
    /// The server-reported physics shapes.
    shapes: Res<'w, ObjectPhysicsShapes>,
    /// The object model, for a prim's mesh key and collider facts.
    object_state: Res<'w, ObjectState>,
    /// The decoded-mesh cache the physics LOD is fetched and read from.
    mesh_manager: ResMut<'w, MeshManager>,
    /// The Bevy mesh store, for the visual-geometry fallback.
    meshes: Res<'w, Assets<Mesh>>,
    /// Hierarchy links, walked from the object to its geometry holder.
    children_q: Query<'w, 's, &'static Children>,
    /// Which child is that holder.
    holders: Query<'w, 's, &'static Transform, With<GeometryHolder>>,
    /// The face entities' mesh handles.
    mesh_handles: Query<'w, 's, &'static Mesh3d>,
}

/// Replace the P31.2 placeholder cuboid on each physical object with a collider
/// that matches its simulator `LLPhysicsShapeType` and geometry, once both the
/// physics-shape data (`ObjectPhysicsShapes`) and the object's tessellated
/// geometry are available:
///
/// - **unknown** (data not yet in) → keep the placeholder cuboid;
/// - **none** ([`PhysicsShapeType::None`]) → no collider (a physical prim that
///   collides with nothing);
/// - **convex hull** → a convex hull of the prim / mesh vertices;
/// - **prim** (or an unrecognised type) → a trimesh of that geometry.
///
/// The [`SharedShape`] is recorded in [`RefinedCollider`] (rebuilt only on a real
/// change — new shape data, a resize, or geometry finally arriving) and published
/// each frame into the moving-collider set by [`sync_dynamic_colliders`], so
/// camera collision sees the physical prims.
pub(crate) fn refine_physical_colliders(
    mut sources: ColliderSources,
    objects: Query<
        (
            Entity,
            &SceneObject,
            &PhysicalObject,
            Option<&RefinedCollider>,
        ),
        With<PhysicsInterp>,
    >,
    mut commands: Commands,
) {
    for (entity, scene, phys, existing) in &objects {
        let desired = sources
            .shapes
            .data
            .get(&phys.full_key)
            .map(|data| data.physics_shape_type);
        let scale = collider_extents(&phys.scale);
        let scale_changed = existing.is_none_or(|state| extents_differ(state.scale, scale));
        let shape_changed = existing.is_none_or(|state| state.shape != desired);
        // A geometry-needing shape whose collider is still the placeholder cuboid /
        // visual-geometry fallback: retry until the meshes are uploaded (or, for a
        // mesh object, until its lighter physics shape resolves — *not* every frame
        // for one that will never have one).
        let waiting = existing.is_some_and(|state| {
            collider_wait_due(state.wait, |key| {
                sources.mesh_manager.physics_availability(key)
            })
        }) && desired.is_some_and(shape_wants_geometry);
        if !(scale_changed || shape_changed || waiting) {
            continue;
        }
        let [ex, ey, ez] = scale;

        match desired {
            // Physics data not yet learned: keep the P31.2 placeholder cuboid, sized
            // to the current scale, until the shape type arrives. It waits on the
            // shape *data*, whose arrival `shape_changed` catches, not on anything
            // this collider could be rebuilt from.
            None => {
                commands.entity(entity).insert(RefinedCollider {
                    collider: Some(SharedShape::cuboid(ex, ey, ez)),
                    shape: None,
                    wait: ColliderWait::Nothing,
                    scale,
                });
            }
            // No collision shape: drop the collider (the mover keeps dead-reckoning).
            Some(PhysicsShapeType::None) => {
                debug!("physical object {entity} → no collider (PhysicsShapeType::None)");
                commands.entity(entity).insert(RefinedCollider {
                    collider: None,
                    shape: desired,
                    wait: ColliderWait::Nothing,
                    scale,
                });
            }
            // Convex hull / exact prim / an unrecognised type.
            Some(shape) => {
                // A mesh object: prefer its uploaded physics shape — the analysed
                // collision hull the simulator uses, accurate and far lighter than the
                // visual mesh (the switch [[viewer-physics-static-prim-colliders]]
                // called for). Request it on demand and fall back to the visual
                // geometry until it decodes.
                let mesh_key = sources
                    .object_state
                    .static_collider_facts(&scene.scoped_id)
                    .and_then(|facts| facts.mesh);
                let mut mesh = None;
                if let Some(mesh_key) = mesh_key {
                    sources.mesh_manager.request_physics(mesh_key);
                    mesh = Some((
                        mesh_key,
                        sources.mesh_manager.physics_availability(mesh_key),
                    ));
                    if let Some(collider) = sources
                        .mesh_manager
                        .physics(mesh_key)
                        .and_then(|physics| mesh_physics_collider(physics, scale))
                    {
                        debug!("physical object {entity} → {shape:?} collider from mesh physics");
                        commands.entity(entity).insert(RefinedCollider {
                            collider: Some(collider),
                            shape: desired,
                            wait: ColliderWait::Nothing,
                            scale,
                        });
                        continue;
                    }
                }
                // Non-mesh (or a mesh whose physics is still fetching): build from the
                // object's own tessellated geometry.
                let (points, indices) = gather_object_geometry(
                    entity,
                    &sources.children_q,
                    &sources.holders,
                    &sources.mesh_handles,
                    &sources.meshes,
                );
                if points.is_empty() {
                    // Geometry not spawned / uploaded yet: keep a placeholder cuboid
                    // (installed only on a real change, not on a pure retry) and try
                    // again next frame.
                    let collider = if scale_changed || shape_changed {
                        Some(SharedShape::cuboid(ex, ey, ez))
                    } else {
                        existing.and_then(|state| state.collider.clone())
                    };
                    commands.entity(entity).insert(RefinedCollider {
                        collider,
                        shape: desired,
                        wait: geometry_collider_wait(mesh, true),
                        scale,
                    });
                    continue;
                }
                let point_count = points.len();
                let wait = geometry_collider_wait(mesh, false);
                let collider = prim_geometry_collider(Some(shape), points, indices, scale);
                debug!("physical object {entity} → {shape:?} collider from {point_count} vertices");
                // A mesh whose physics fetch has not answered yet keeps waiting on it,
                // so the lighter shape replaces this one when it lands; a plain prim's
                // tessellated geometry — and a mesh that turns out to carry no physics
                // block — is final.
                commands.entity(entity).insert(RefinedCollider {
                    collider: Some(collider),
                    shape: desired,
                    wait,
                    scale,
                });
            }
        }
    }
}

/// Scale a point cloud (mesh-local `[f32; 3]`) into an object entity's local frame
/// by the object scale — the frame its collision [`SharedShape`] lives in (the
/// entity carries no scale; that rides the geometry holder). A mesh's physics
/// shape is authored in the same unit box its visual geometry is, which a mesh's
/// holder scales by exactly this.
fn scaled_points(points: impl Iterator<Item = [f32; 3]>, scale: [f32; 3]) -> Vec<Vec3> {
    let [sx, sy, sz] = scale;
    points
        .map(|[x, y, z]| Vec3::new(x * sx, y * sy, z * sz))
        .collect()
}

/// Convert a Bevy point cloud into [`parry3d`]'s vector type. parry builds on its
/// own `glam` release, so the vector type does not unify with Bevy's — round-trip
/// through a plain array (cf. [`sl_viewer_kit::raycast_index`]).
fn to_parry_points(points: &[Vec3]) -> Vec<ParryVec> {
    points
        .iter()
        .map(|point| ParryVec::from_array(point.to_array()))
        .collect()
}

/// Assemble a mesh's physics **triangle** submeshes into one scaled point cloud +
/// triangle index buffer (the exact-collision fallback when a mesh carries no
/// convex decomposition).
fn submesh_trimesh(submeshes: &[Submesh], scale: [f32; 3]) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let [sx, sy, sz] = scale;
    let mut points = Vec::new();
    let mut indices = Vec::new();
    for submesh in submeshes {
        let base = u32::try_from(points.len()).unwrap_or(u32::MAX);
        for &[x, y, z] in &submesh.positions {
            points.push(Vec3::new(x * sx, y * sy, z * sz));
        }
        for &[a, b, c] in submesh.indices.as_chunks::<3>().0 {
            indices.push([
                base.saturating_add(a),
                base.saturating_add(b),
                base.saturating_add(c),
            ]);
        }
    }
    (points, indices)
}

/// Build a [`parry3d`] [`SharedShape`] for a mesh object from its uploaded physics
/// shape ([`MeshPhysics`]), scaled by the object scale into the object entity's
/// local frame. Prefers the **convex-hull decomposition** (a compound of one
/// `convex_hull` per decomposed piece — the analysed collision shape the simulator
/// itself uses, concave-accurate yet far cheaper than the visual mesh); falls back
/// to the single low-detail **bounding hull**, then to the exact **physics triangle
/// mesh**. Returns `None` if the physics blocks held no usable geometry (the caller
/// then falls back to the visual geometry).
fn mesh_physics_collider(physics: &MeshPhysics, scale: [f32; 3]) -> Option<SharedShape> {
    if let Some(convex) = physics.convex.as_ref() {
        let hulls: Vec<(ParryPose, SharedShape)> = convex
            .hulls
            .iter()
            .filter_map(|hull| {
                let points = to_parry_points(&scaled_points(hull.iter().copied(), scale));
                SharedShape::convex_hull(&points).map(|shape| (ParryPose::identity(), shape))
            })
            .collect();
        if !hulls.is_empty() {
            return Some(SharedShape::compound(hulls));
        }
        // No per-piece hulls decoded: the single low-detail bounding hull is the
        // cheap broad-phase shape.
        if !convex.bounding_verts.is_empty() {
            let points =
                to_parry_points(&scaled_points(convex.bounding_verts.iter().copied(), scale));
            if let Some(shape) = SharedShape::convex_hull(&points) {
                return Some(shape);
            }
        }
    }
    // No convex block: the exact physics triangle mesh.
    if let Some(submeshes) = physics.mesh.as_ref() {
        let (points, indices) = submesh_trimesh(submeshes, scale);
        if !points.is_empty()
            && !indices.is_empty()
            && let Ok(shape) = SharedShape::trimesh(to_parry_points(&points), indices)
        {
            return Some(shape);
        }
    }
    None
}

/// Build a prim's [`parry3d`] [`SharedShape`] from its own tessellated geometry
/// (`points` already scaled into object-local space, `indices` its triangles): a
/// `convex_hull` when the physics shape is explicitly **convex hull**, else the
/// exact **trimesh** (the reference default for a legacy prim, and what a concave
/// prim — a hollow / an archway — needs so the camera passes through the gap). A
/// degenerate convex hull / trimesh falls back to a cuboid of `extents`.
fn prim_geometry_collider(
    shape: Option<PhysicsShapeType>,
    points: Vec<Vec3>,
    indices: Vec<[u32; 3]>,
    extents: [f32; 3],
) -> SharedShape {
    let [ex, ey, ez] = extents;
    let points = to_parry_points(&points);
    match shape {
        Some(PhysicsShapeType::ConvexHull) => {
            SharedShape::convex_hull(&points).unwrap_or_else(|| SharedShape::cuboid(ex, ey, ez))
        }
        _prim_none_or_unknown => SharedShape::trimesh(points, indices)
            .unwrap_or_else(|_| SharedShape::cuboid(ex, ey, ez)),
    }
}

/// The most static-index collider builds *gathered + spawned* in one frame. The
/// heavy collider construction runs off-thread ([`apply_static_colliders`]), but the
/// main-thread work this bounds — gathering each prim's vertices (copying them out of
/// the mesh assets) and spawning its task — still costs, and a region hand-off can
/// deliver hundreds of prims at once, so the work is drained a budget at a time over
/// subsequent frames (the crowd-spawn / asset-upload budget pattern). Colliders
/// missing for a frame or two is invisible; a stall is not. The budgeted prims are
/// chosen nearest-camera-first so the geometry the viewer is most likely to collide
/// with gets its collider soonest.
///
/// Kept modest (16) because a batch of collider builds landing at once still costs
/// main-thread geometry gathering + off-thread BVH construction; spreading the
/// builds thinner trades a slightly longer collider-stream-in for a flatter frame.
const STATIC_COLLIDER_BUDGET: usize = 16;

/// Records the static [`SharedShape`] collider a non-physical prim currently
/// carries (mirrored into the raycast index by [`sync_raycast_index`]), so
/// [`build_static_colliders`] rebuilds it only on a real change (a resize, a
/// phantom / physics-shape toggle, or the intended shape finally becoming available
/// after a placeholder). Its presence marks a prim already handled this session.
#[derive(Component)]
pub(crate) struct StaticCollider {
    /// The parry collision shape, in the prim's object-local frame (object scale
    /// baked in). Mirrored into [`RaycastIndexColliders`] each time it changes.
    collider: SharedShape,
    /// The object scale (floored extents, metres) the collider was built for.
    scale: [f32; 3],
    /// Whether the prim is indexed-only (phantom / physics-shape-`None`), so a
    /// phantom / physics-`None` toggle re-files it and the index marks it non-solid.
    non_solid: bool,
    /// The physics-shape type the collider was built for (`None` = unknown, the
    /// default), so a later `ObjectPhysicsProperties` push that changes it rebuilds.
    shape: Option<PhysicsShapeType>,
    /// What this collider is still waiting for, if anything: [`ColliderWait::Nothing`]
    /// once it is the intended final shape (mesh physics for a mesh, tessellated
    /// geometry for a prim, or the visual geometry of a mesh that carries no physics
    /// block), else the thing whose arrival would replace it — which is what decides
    /// whether the scanner re-queues it.
    wait: ColliderWait,
}

/// Whether a prim category gets a static-index collider. Plain prims, sculpts, and
/// meshes do; avatars are dynamic (and carry no collider by design — see
/// [`crate::camera::collide_camera`]); trees and grass are billboard / impostor
/// geometry whose holder is unscaled, so a collider from it would be wrong.
const fn category_gets_collider(category: ObjectCategory) -> bool {
    matches!(
        category,
        ObjectCategory::Prim | ObjectCategory::Sculpt | ObjectCategory::Mesh
    )
}

/// The shape source for one off-thread collider build, gathered on the main thread
/// (it needs ECS / asset access) and moved into an [`AsyncComputeTaskPool`] task
/// that turns it into a [`SharedShape`] — the expensive part (parry trimesh /
/// convex hull + its internal BVH) off the frame thread.
enum ColliderBuildJob {
    /// A mesh object's uploaded physics shape, scaled by the object scale.
    MeshPhysics(Arc<MeshPhysics>, [f32; 3]),
    /// A prim's tessellated geometry (points already scaled into object-local
    /// space), built as a `convex_hull` / `trimesh` per its physics shape.
    Geometry {
        /// The scaled vertex point cloud.
        points: Vec<Vec3>,
        /// The triangle index buffer.
        indices: Vec<[u32; 3]>,
        /// The physics shape (convex vs trimesh).
        shape: Option<PhysicsShapeType>,
        /// The cuboid extents used if a convex hull comes out degenerate.
        extents: [f32; 3],
    },
}

/// Construct the [`SharedShape`] for a [`ColliderBuildJob`] — the CPU-heavy work run
/// on an [`AsyncComputeTaskPool`] thread. A mesh whose physics blocks turn out to
/// hold no usable geometry falls back to a cuboid of its scale.
fn run_collider_build(job: ColliderBuildJob) -> SharedShape {
    match job {
        ColliderBuildJob::MeshPhysics(physics, scale) => mesh_physics_collider(&physics, scale)
            .unwrap_or_else(|| {
                let [x, y, z] = scale;
                SharedShape::cuboid(x, y, z)
            }),
        ColliderBuildJob::Geometry {
            points,
            indices,
            shape,
            extents,
        } => prim_geometry_collider(shape, points, indices, extents),
    }
}

/// The off-thread static-index collider build a prim currently has in flight,
/// carried on the prim entity itself — the running [`Task`] plus the record to
/// attach once it finishes.
///
/// Living on the prim is what makes "is a build already in flight for this prim?"
/// a [`Without`] filter on the scanner's query rather than a hash lookup per
/// candidate prim, and what drops the build when the prim despawns — the case
/// [`apply_static_colliders`] used to have to check for by hand before installing.
#[derive(Component)]
pub(crate) struct StaticBuildTask {
    /// The running collider construction.
    task: Task<SharedShape>,
    /// The object scale the collider is being built for.
    scale: [f32; 3],
    /// Whether the prim is indexed-only (phantom / physics-shape-`None`), so the
    /// raycast index files it as non-solid.
    non_solid: bool,
    /// The physics shape the collider is being built for.
    shape: Option<PhysicsShapeType>,
    /// What the collider being built will still be waiting for once it is installed
    /// (see [`StaticCollider::wait`]).
    wait: ColliderWait,
}

/// One prim needing a static-index collider built this frame, with the world
/// position used to rank it by camera proximity.
struct ColliderWork {
    /// The prim entity to attach the collider to.
    entity: Entity,
    /// The prim's world position (Bevy), for the nearest-camera-first ordering.
    world_pos: Vec3,
    /// The mesh asset key when the prim is a mesh (its collider comes from the mesh
    /// physics shape), else `None` (built from tessellated geometry).
    mesh: Option<MeshKey>,
    /// The floored collider extents (object scale) — the placeholder cuboid size and
    /// the geometry scale.
    scale: [f32; 3],
    /// The physics-shape type, if known (drives convex vs trimesh; `Some(None)`
    /// files the prim as non-solid).
    shape: Option<PhysicsShapeType>,
    /// Whether the prim is indexed-only (phantom / physics-shape-`None`), so the
    /// raycast index files it as non-solid.
    non_solid: bool,
    /// Whether the prim already carries a collider (a placeholder or a stale shape),
    /// so a still-pending prim is not re-inserted with an identical placeholder each
    /// frame (which would dirty its transform subtree).
    has_collider: bool,
}

/// Give **every** non-physical, non-avatar, non-attachment prim a static
/// [`SharedShape`] collider (marked with [`StaticCollider`]), which
/// [`sync_raycast_index`] mirrors into the custom [`sl_viewer_kit::raycast_index`] index —
/// the shared scene index that makes [`crate::camera::collide_camera`] functional
/// ([[viewer-perf-custom-static-raycast-index]]). Physical roots keep their
/// collider (`refine_physical_colliders`); this handles all the other solid
/// world geometry — walls, floors, buildings, linkset children.
///
/// A mesh prim's collider comes from its uploaded physics shape ([`MeshPhysics`],
/// requested on demand); a plain prim / sculpt from its tessellated geometry. A
/// phantom prim or a physics-shape-`None` prim still gets a collider (so it is in
/// the index) but is marked non-solid, which physics-collision queries skip (the
/// camera, visual occlusion, uses all colliders).
///
/// Colliders are built lazily once the geometry (or mesh physics) is available and
/// **budgeted** ([`STATIC_COLLIDER_BUDGET`] gathers per frame, nearest-camera-first)
/// so a region hand-off streams them in over several frames instead of spiking one.
/// The CPU-heavy collider construction itself runs **off the frame thread** on an
/// [`AsyncComputeTaskPool`]; this system only gathers the shape source (which needs
/// asset access) and spawns the task, and [`apply_static_colliders`] installs the
/// finished collider. A prim with no geometry yet gets a cheap placeholder cuboid
/// (built inline — O(1)) and is retried.
#[expect(
    clippy::type_complexity,
    reason = "an ECS query whose optional components spell out the exact build state"
)]
pub(crate) fn build_static_colliders(
    mut sources: ColliderSources,
    camera: Query<&GlobalTransform, With<ViewerCamera>>,
    // A prim whose build is already in flight carries a `StaticBuildTask`, so
    // "is one running for this prim?" comes out of the archetype with the rest of
    // its components rather than out of a side map. It stays part of the fetched
    // data rather than a `Without` filter because a *disqualified* prim with a
    // build in flight still has to be seen — to strip its stale collider and
    // cancel the build.
    prims: Query<
        (
            Entity,
            &SceneObject,
            &ObjectSlMotion,
            &GlobalTransform,
            Option<&StaticCollider>,
            Option<&StaticBuildTask>,
        ),
        Without<PhysicalObject>,
    >,
    mut commands: Commands,
) {
    // Gather the prims whose static collider is missing / stale, each tagged with
    // the facts and the world position its proximity ranking needs. A prim whose
    // build is already in flight is skipped (it is not re-queued until it lands).
    let mut work: Vec<ColliderWork> = Vec::new();
    for (entity, scene, sl_motion, global, existing, building) in &prims {
        let facts = sources.object_state.static_collider_facts(&scene.scoped_id);
        // Whether this prim should carry a static-index collider at all: a plain
        // prim / sculpt / mesh, not worn, not flexi, and tracked.
        let disqualified = !category_gets_collider(scene.category)
            || sl_motion.attachment
            || facts.as_ref().is_none_or(|facts| facts.flexi);
        if disqualified {
            // Remove any collider it acquired **earlier**, then move on. A worn mesh
            // (a BoM body, rigged clothing) can stream in as a plain object *before*
            // its attachment point is known — so it briefly looks like an in-world
            // prim and gets a collider near the avatar. Once it is recognised as an
            // attachment the scanner would otherwise just skip it, leaving that stale
            // collider parked on the avatar to yank the third-person camera into the
            // head. Removing it (and cancelling any in-flight build) is the fix.
            if existing.is_some() {
                commands.entity(entity).remove::<StaticCollider>();
            }
            if building.is_some() {
                commands.entity(entity).remove::<StaticBuildTask>();
            }
            continue;
        }
        if building.is_some() {
            // Build already in flight: not re-queued until it lands.
            continue;
        }
        let Some(facts) = facts else {
            // Unreachable: `disqualified` is true when facts is `None`.
            continue;
        };
        let scale = collider_extents(&sl_motion.scale);
        let shape = sources
            .shapes
            .data
            .get(&facts.full_key)
            .map(|data| data.physics_shape_type);
        let non_solid = facts.phantom || shape == Some(PhysicsShapeType::None);
        // Skip prims whose collider is already the intended shape at the current
        // scale / layer / shape — the steady-state majority. A collider that is not
        // the final shape re-queues only when what it waits on could have changed:
        // re-queueing one whose mesh will never have a physics block rebuilds the
        // shape and the raycast BVH every frame for the life of the prim.
        let needs_build = existing.is_none_or(|state| {
            collider_wait_due(state.wait, |key| {
                sources.mesh_manager.physics_availability(key)
            }) || extents_differ(state.scale, scale)
                || state.non_solid != non_solid
                || state.shape != shape
        });
        if !needs_build {
            continue;
        }
        work.push(ColliderWork {
            entity,
            world_pos: global.translation(),
            mesh: facts.mesh,
            scale,
            shape,
            non_solid,
            has_collider: existing.is_some(),
        });
    }
    if work.is_empty() {
        return;
    }
    // Nearest-camera-first, so the geometry the viewer is most likely to collide
    // with gets its collider soonest. A missing camera leaves the (arbitrary) query
    // order.
    if let Ok(camera) = camera.single() {
        let eye = camera.translation();
        work.sort_by(|a, b| {
            a.world_pos
                .distance_squared(eye)
                .total_cmp(&b.world_pos.distance_squared(eye))
        });
    }

    for item in work.into_iter().take(STATIC_COLLIDER_BUDGET) {
        // Gather the shape source on the main thread (asset access), deciding the
        // intended shape vs a not-ready placeholder; `None` job = geometry / physics
        // not available yet.
        // Trigger the on-demand physics-block fetch for this (near-camera) mesh; use
        // it once decoded, else fall back to the visual geometry. The availability
        // read alongside it is what tells "still fetching" (fall back and try again
        // later) from "there is no physics block" (fall back for good).
        let mesh = item.mesh.map(|mesh_key| {
            sources.mesh_manager.request_physics(mesh_key);
            (
                mesh_key,
                sources.mesh_manager.physics_availability(mesh_key),
            )
        });
        let (job, wait): (Option<ColliderBuildJob>, ColliderWait) = match item
            .mesh
            .and_then(|mesh_key| sources.mesh_manager.physics(mesh_key))
        {
            Some(physics) => (
                Some(ColliderBuildJob::MeshPhysics(
                    Arc::clone(physics),
                    item.scale,
                )),
                ColliderWait::Nothing,
            ),
            None => {
                let (points, indices) = gather_object_geometry(
                    item.entity,
                    &sources.children_q,
                    &sources.holders,
                    &sources.mesh_handles,
                    &sources.meshes,
                );
                let wait = geometry_collider_wait(mesh, points.is_empty());
                if points.is_empty() {
                    (None, wait)
                } else {
                    (
                        Some(ColliderBuildJob::Geometry {
                            points,
                            indices,
                            shape: item.shape,
                            extents: item.scale,
                        }),
                        wait,
                    )
                }
            }
        };

        match job {
            // Neither geometry nor mesh physics ready: install a cheap placeholder
            // cuboid (only the first time, to avoid re-dirtying it every retry) and
            // try again next frame.
            None => {
                if !item.has_collider {
                    let [ex, ey, ez] = item.scale;
                    commands.entity(item.entity).insert(StaticCollider {
                        collider: SharedShape::cuboid(ex, ey, ez),
                        scale: item.scale,
                        non_solid: item.non_solid,
                        shape: item.shape,
                        wait,
                    });
                }
            }
            // Build the real shape off-thread; `apply_static_colliders` installs it.
            Some(job) => {
                let task =
                    AsyncComputeTaskPool::get().spawn(async move { run_collider_build(job) });
                commands.entity(item.entity).insert(StaticBuildTask {
                    task,
                    scale: item.scale,
                    non_solid: item.non_solid,
                    shape: item.shape,
                    wait,
                });
            }
        }
    }
}

/// Install each finished off-thread static-collider build ([`build_static_colliders`]):
/// poll the in-flight tasks, and for each that completed attach its
/// [`StaticCollider`] record (which carries the built [`SharedShape`];
/// [`sync_raycast_index`] then mirrors it into the index) — unless the prim has
/// become a physical root (the physical path owns its collider then), in which
/// case the built shape is simply dropped.
///
/// A prim that despawned while its build ran needs no check here at all: the task
/// is a component, so it went with the entity and never reaches this query.
pub(crate) fn apply_static_colliders(
    mut builds: Query<(Entity, &mut StaticBuildTask)>,
    physical: Query<(), With<PhysicalObject>>,
    mut commands: Commands,
) {
    for (entity, mut build) in &mut builds {
        let Some(collider) = block_on(poll_once(&mut build.task)) else {
            continue;
        };
        commands.entity(entity).remove::<StaticBuildTask>();
        // The prim became physical while its build ran: drop the collider (the
        // physical path owns it now).
        if physical.get(entity).is_ok() {
            continue;
        }
        commands.entity(entity).insert(StaticCollider {
            collider,
            scale: build.scale,
            non_solid: build.non_solid,
            shape: build.shape,
            wait: build.wait,
        });
    }
}

/// Strip the static-index collider from a prim that has become a **physical** root
/// (it gained a [`PhysicalObject`] marker): the physical path
/// (`drive_physical_objects` / `refine_physical_colliders`) now owns its
/// collider, and a leftover [`StaticCollider`] would both fight it and — once the
/// prim went non-physical again — wrongly mark it "already handled". Removing it
/// also drops it from the raycast index on the next [`sync_raycast_index`] pass,
/// and lets [`build_static_colliders`] rebuild a static collider if it reverts. Any
/// in-flight off-thread build is dropped by [`apply_static_colliders`] when it lands.
pub(crate) fn detach_static_colliders(
    now_physical: Query<Entity, (With<StaticCollider>, With<PhysicalObject>)>,
    mut commands: Commands,
) {
    for entity in &now_physical {
        commands.entity(entity).remove::<StaticCollider>();
    }
}

/// Mirror the static-index colliders into the custom [`RaycastIndexColliders`]
/// set (the [`sl_viewer_kit::raycast_index`] replacement for avian's `SpatialQuery`).
///
/// Change-driven: a collider is (re-)inserted only when it is freshly installed
/// ([`Added<StaticCollider>`]), rebuilt (a resize / shape change re-inserts
/// [`StaticCollider`], so [`Changed<StaticCollider>`] fires), or the prim's world
/// pose moves ([`Changed<GlobalTransform>`], e.g. a region-origin rebase), and
/// removed when its [`StaticCollider`] goes away ([`detach_static_colliders`] /
/// despawn). The prim's object scale is baked into the collider geometry, so the
/// index pose is the entity's world translation + rotation only. `solid` follows
/// the prim's collidability (`!non_solid`), though camera collision — the sole
/// consumer today — queries all colliders regardless.
///
/// A prim a spin moves ([`SpinningLinksets`]) changes pose every frame and would
/// have the whole index rebuilt without end, so its collider leaves the index for
/// the moving set ([`sync_dynamic_colliders`]) and comes back when the spin stops.
#[expect(
    clippy::type_complexity,
    reason = "an ECS system's arguments are its injected queries; the change-detection filter is inherently a nested tuple"
)]
pub(crate) fn sync_raycast_index(
    mut index: ResMut<RaycastIndexColliders>,
    spinning: SpinningLinksets,
    mut stopped: RemovedComponents<ObjectSpin>,
    children: Query<&Children>,
    colliders: Query<(&GlobalTransform, &StaticCollider)>,
    changed: Query<
        (Entity, &GlobalTransform, &StaticCollider),
        Or<(
            Added<StaticCollider>,
            Changed<StaticCollider>,
            Changed<GlobalTransform>,
        )>,
    >,
    mut removed: RemovedComponents<StaticCollider>,
) {
    for entity in removed.read() {
        index.remove(entity);
    }
    let mut file = |entity: Entity, global: &GlobalTransform, static_collider: &StaticCollider| {
        if spinning.moves(entity) {
            index.remove(entity);
            return;
        }
        let (_scale, rotation, translation) = global.to_scale_rotation_translation();
        index.upsert(
            entity,
            static_collider.collider.clone(),
            translation,
            rotation,
            !static_collider.non_solid,
        );
    };
    for (entity, global, static_collider) in &changed {
        file(entity, global, static_collider);
    }
    // What a spin that stopped used to move. Its last turn may have left it just
    // where it stands now, so its pose need not count as changed.
    for root in stopped.read() {
        for member in core::iter::once(root).chain(children.iter_descendants(root)) {
            if let Ok((global, static_collider)) = colliders.get(member) {
                file(member, global, static_collider);
            }
        }
    }
}

/// Refill the moving-collider set ([`DynamicColliders`]) from the current world
/// poses of the physical prims and of the prims a spin moves
/// ([`SpinningLinksets`]), each frame. They move continuously, so — unlike
/// the static BVH — they are kept in a small linear set that never triggers an
/// off-thread rebuild. A prim contributes only once its [`RefinedCollider`] holds
/// a shape (a `PhysicsShapeType::None` prim has no collider and is skipped, so it
/// does not block the camera).
///
/// Reads each prim's **`Transform`**, not its `GlobalTransform`: this system is
/// `.after(drive_physical_objects)`, but that driver writes the local `Transform`
/// and propagation runs in `PostUpdate` — the ordering edge buys no freshness, so a
/// `GlobalTransform` here would put the whole moving-collider set one frame behind
/// the pose the same frame renders (the seat placement in this crate handles the
/// same hazard the same way). A physical prim is a physical *root*
/// (`is_physical_root` requires no parent object and no attachment point), so it is
/// a top-level entity and its `Transform` is its world pose; the object scale is
/// baked into the collider geometry, so only the translation and rotation matter.
/// A spinning prim may be a linkset child, so its pose is composed from the local
/// transforms up its parents, for the same reason.
pub(crate) fn sync_dynamic_colliders(
    mut dynamic: ResMut<DynamicColliders>,
    physical: Query<(Entity, &Transform, &RefinedCollider), With<PhysicsInterp>>,
    spinning: SpinningLinksets,
    spun: Query<&StaticCollider>,
    chain: SeatChainQuery,
) {
    dynamic.clear();
    for (entity, transform, refined) in &physical {
        let Some(shape) = refined.collider.as_ref() else {
            continue;
        };
        dynamic.push(
            entity,
            shape.clone(),
            transform.translation,
            transform.rotation,
            true,
        );
    }
    for entity in spinning.moved() {
        let Ok(static_collider) = spun.get(entity) else {
            continue;
        };
        let Some(pose) = seat_world_transform(entity, &chain) else {
            continue;
        };
        dynamic.push(
            entity,
            static_collider.collider.clone(),
            pose.translation,
            pose.rotation,
            !static_collider.non_solid,
        );
    }
}

/// Whether `SL_VIEWER_LOG_CAMERA_COLLISION=1` is set — the diagnostic that hunts a
/// stray collider the third-person camera pulls in on (a collider sitting on / near
/// the avatar). Read once.
fn log_camera_collision_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var("SL_VIEWER_LOG_CAMERA_COLLISION")
            .is_ok_and(|value| value == "1" || value == "true")
    })
}

/// `SL_VIEWER_LOG_CAMERA_COLLISION=1`: once a second, log every collidered prim
/// within 6 m of the own avatar's body-root focus — its distance and identity
/// (object category, attachment flag, and which path owns the collider: the static
/// index or the physical-prim path) — so a collider the camera wrongly pulls in on
/// (the "eye stuck in the head" report) can be identified. Silent by default; a
/// pure read (no mutation).
#[expect(
    clippy::type_complexity,
    reason = "an ECS system's arguments are its injected queries / resources"
)]
pub(crate) fn log_colliders_near_avatar(
    time: Res<Time>,
    identity: Res<SlIdentity>,
    avatars: Res<AvatarState>,
    object_state: Res<ObjectState>,
    transforms: Query<&GlobalTransform>,
    colliders: Query<
        (
            Entity,
            &GlobalTransform,
            Option<&SceneObject>,
            Option<&ObjectSlMotion>,
            Has<StaticCollider>,
            Has<PhysicalObject>,
            Has<AvatarMotion>,
        ),
        Or<(With<StaticCollider>, With<RefinedCollider>)>,
    >,
    mut last: Local<f64>,
) {
    if !log_camera_collision_enabled() {
        return;
    }
    let now = time.elapsed_secs_f64();
    if now - *last < 1.0 {
        return;
    }
    let Some(agent) = identity.agent_id else {
        return;
    };
    let Some(anchor) = avatars.body_root_of(agent) else {
        return;
    };
    let Ok(anchor_transform) = transforms.get(anchor) else {
        return;
    };
    *last = now;
    let focus = anchor_transform.translation();
    let mut near: Vec<(
        Entity,
        f32,
        Vec3,
        Option<&SceneObject>,
        Option<&ObjectSlMotion>,
        bool,
        bool,
        bool,
    )> = colliders
        .iter()
        .map(
            |(entity, global, scene, sl_motion, is_static, is_physical, is_avatar)| {
                let pos = global.translation();
                (
                    entity,
                    focus.distance(pos),
                    pos,
                    scene,
                    sl_motion,
                    is_static,
                    is_physical,
                    is_avatar,
                )
            },
        )
        .filter(|entry| entry.1 < 6.0)
        .collect();
    near.sort_by(|a, b| a.1.total_cmp(&b.1));
    info!(
        "camera-collision: {} colliders within 6m of avatar focus {focus:?}",
        near.len()
    );
    for (entity, dist, pos, scene, sl_motion, is_static, is_physical, is_avatar) in
        near.into_iter().take(24)
    {
        let category = scene.map(|scene| scene.category);
        let attachment = sl_motion.is_some_and(|motion| motion.attachment);
        let mesh = scene.and_then(|scene| {
            object_state
                .static_collider_facts(&scene.scoped_id)
                .and_then(|facts| facts.mesh)
        });
        info!(
            "  collider {entity} d={dist:.2}m pos={pos:?} category={category:?} \
             attachment={attachment} static={is_static} physical={is_physical} \
             avatar={is_avatar} mesh={mesh:?}"
        );
    }
}

/// Whether this avatar's authoritative position sits at (or within `margin`
/// metres above) the **stricter avatar ground floor** (`avatar_ground_floor`:
/// `land + 0.5 * height`) for the terrain beneath it — i.e. the avatar is on /
/// very close to the ground rather than up in the air. The viewer's movement
/// controls ([`crate::movement`]) use this to auto-stop flying on landing
/// (P31.11). Returns `false` when the land height under the avatar is not yet
/// known (terrain not ingested), so an unknown floor never forces a landing.
#[must_use]
pub(crate) fn avatar_at_ground_floor(
    motion: &AvatarMotion,
    terrain: &TerrainState,
    margin: f32,
) -> bool {
    on_avatar_ground_floor(
        motion.position.z,
        terrain.land_height(motion.region_handle, motion.position.x, motion.position.y),
        motion.height,
        margin,
    )
}

/// The decision behind [`avatar_at_ground_floor`], over plain numbers: whether an
/// avatar `height` metres tall at Second Life height `z` stands at or within
/// `margin` above its [`avatar_ground_floor`] over `land_height`. An unknown land
/// height is never the ground.
fn on_avatar_ground_floor(z: f32, land_height: Option<f32>, height: f32, margin: f32) -> bool {
    avatar_ground_floor(land_height, height).is_some_and(|floor| z <= floor + margin)
}

#[cfg(test)]
mod tests {
    use super::{
        ClampInput, CrossingExtrapolator, CrossingPolicy, LowPassFilter, MAX_INTERP_SECS,
        MotionState, OBJECT_SMOOTHING_TAU_SECS, PHASE_OUT_START_SECS, PhysicsInterp,
        REGION_CROSSING_CAP_SECS, REGION_MAX_HEIGHT_M, REGION_WIDTH_M, ROTATION_SMOOTHING_TAU_SECS,
        TRANSLATION_SNAP_DISTANCE_M, advance_motion, angular_step, append_triangles,
        avatar_collision_floor, avatar_facing_target, avatar_ground_floor, bevy_position_of,
        bevy_rotation_of, category_gets_collider, clamp_dilation, clamp_prediction, clip_axis,
        collider_extents, dead_reckon, eased_translation, extents_differ, ground_floor,
        mesh_physics_collider, neighbours_known, on_avatar_ground_floor, phase_out_factor,
        place_smoothed, prim_geometry_collider, reaim_residual, rotation_smoothing_alpha,
        shape_wants_geometry, smoothing_alpha, submesh_trimesh, to_parry_points,
    };
    use crate::physics::{ObjectPhysicsShapes, RegionTimeDilation};
    use bevy::ecs::world::CommandQueue;
    use bevy::ecs::world::World;
    use bevy::math::{Quat, Vec3};
    use bevy::mesh::Indices;
    use bevy::prelude::Commands;
    use bevy::transform::components::Transform;
    use parry3d::math::Pose as ParryPose;
    use parry3d::shape::SharedShape;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{
        MeshPhysics, ObjectKey, PhysicsConvex, PhysicsShapeType, RegionHandle, Rotation, Submesh,
        Vector,
    };
    use sl_viewer_world_api::region_scoped::RegionScoped;
    use sl_viewer_world_api::world_scoped::{WorldPurge, WorldScoped as _};
    use sl_viewer_world_objects::objects::ObjectCategory;

    /// Assert two `f32` are equal within a tight tolerance (the workspace lints
    /// forbid a strict `float_cmp`, and the clamp results are exact anyway).
    fn approx(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() <= f32::EPSILON,
            "{actual} should equal {expected}"
        );
    }

    /// Assert two `f32` are equal within a looser tolerance for accumulated
    /// floating-point arithmetic.
    fn near(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() <= 1.0e-4,
            "{actual} should be about {expected}"
        );
    }

    /// Component-wise [`near`] for a 3-vector (the workspace lints forbid a strict
    /// float-array equality).
    fn near3(actual: [f32; 3], expected: [f32; 3]) {
        for (a, e) in actual.iter().zip(&expected) {
            near(*a, *e);
        }
    }

    /// A healthy region (dilation `1.0`) runs the dead-reckoning step at full
    /// speed; a laden one scales it down; the endpoints pass through unchanged.
    #[test]
    fn dilation_clamps_into_the_relative_speed_domain() {
        approx(clamp_dilation(1.0), 1.0);
        approx(clamp_dilation(0.5), 0.5);
        approx(clamp_dilation(0.0), 0.0);
    }

    /// An out-of-range or non-finite dilation can never poison the prediction: it
    /// is clamped into range, and a `NaN` falls back to full speed.
    #[test]
    fn dilation_guards_against_bad_values() {
        approx(clamp_dilation(-0.5), 0.0);
        approx(clamp_dilation(2.0), 1.0);
        approx(clamp_dilation(f32::NAN), 1.0);
        approx(clamp_dilation(f32::INFINITY), 1.0);
    }

    /// Dead-reckoning at full phase-out advances position by the reference
    /// viewer's `(vel + 0.5*(dt - PHYSICS_TIMESTEP)*accel) * dt` and velocity by
    /// `accel * dt`. With `dt == PHYSICS_TIMESTEP` the acceleration correction
    /// vanishes, so the position step is exactly `vel * dt`.
    #[test]
    fn dead_reckon_matches_reference_formula() {
        let dt = 1.0 / 45.0;
        let (position, velocity) =
            dead_reckon([0.0, 0.0, 10.0], [2.0, 0.0, 0.0], [0.0, 0.0, -9.8], dt, 1.0);
        let [px, _, pz] = position;
        near(px, 2.0 * dt);
        // The Z position step is `vel_z * dt` (the accel term is zero at this dt).
        near(pz, 10.0);
        let [_, _, vz] = velocity;
        near(vz, -9.8 * dt);
    }

    /// A zero phase-out freezes the object: no position or velocity change.
    #[test]
    fn dead_reckon_phase_out_zero_freezes() {
        let (position, velocity) =
            dead_reckon([5.0, 6.0, 7.0], [1.0, 1.0, 1.0], [1.0, 1.0, 1.0], 0.1, 0.0);
        near3(position, [5.0, 6.0, 7.0]);
        near3(velocity, [1.0, 1.0, 1.0]);
    }

    /// The phase-out stays at full strength until the circuit looks stalled and
    /// the silence exceeds the start threshold, then ramps `1.0 → 0.0` between the
    /// start and max windows, reaching zero past the max.
    #[test]
    fn phase_out_ramps_only_when_stalled() {
        // A healthy circuit never tapers, however long the object is silent.
        assert!((phase_out_factor(10.0, 0.0, false, false) - 1.0).abs() < 1.0e-9);
        // Stalled but still inside the start window: full strength.
        assert!((phase_out_factor(1.0, 0.0, false, true) - 1.0).abs() < 1.0e-9);
        // Halfway between start (2 s) and max (3 s): half strength.
        let mid = f64::midpoint(PHASE_OUT_START_SECS, MAX_INTERP_SECS);
        assert!((phase_out_factor(mid, 0.0, false, true) - 0.5).abs() < 1.0e-9);
        // Past the max window: fully stopped.
        assert!(phase_out_factor(MAX_INTERP_SECS + 1.0, 0.0, false, true).abs() < 1.0e-9);
    }

    /// A spin about Z advances the orientation by `omega * dt` radians; a zero
    /// angular velocity leaves it untouched.
    #[test]
    fn angular_step_rotates_about_axis() {
        let quarter = core::f32::consts::FRAC_PI_2;
        let rotated = angular_step(Quat::IDENTITY, [0.0, 0.0, quarter], 1.0);
        let expected = Quat::from_rotation_z(quarter);
        assert!(rotated.abs_diff_eq(expected, 1.0e-5) || rotated.abs_diff_eq(-expected, 1.0e-5));
        let still = angular_step(Quat::IDENTITY, [0.0, 0.0, 0.0], 1.0);
        assert!(still.abs_diff_eq(Quat::IDENTITY, 1.0e-6));
    }

    /// A tilted object turns about the region's axis, not its own: one lying on
    /// its side that spins about the vertical swings round level, where its own Z
    /// would have it roll.
    #[test]
    fn angular_step_turns_a_tilted_object_about_the_region_axis() {
        let quarter = core::f32::consts::FRAC_PI_2;
        let on_its_side = Quat::from_rotation_x(quarter);
        let mut motion = moving([0.0; 3], [0.0, 0.0, quarter], on_its_side);
        for _frame in 0_u8..2 {
            advance_motion(
                &mut motion,
                [true; 4],
                0.5,
                1.0,
                0.0,
                CrossingPolicy::FIXED,
                |_x, _y| None,
            );
        }
        // The tilt leaves the object's X level and stands its Y up. A quarter turn
        // about the vertical takes X to Y and leaves the standing Y alone.
        near3(
            motion.rotation.mul_vec3(Vec3::X).to_array(),
            [0.0, 1.0, 0.0],
        );
        near3(
            motion.rotation.mul_vec3(Vec3::Y).to_array(),
            [0.0, 0.0, 1.0],
        );
    }

    /// The height clamps: an object predicted above the region ceiling is capped
    /// to it, and one predicted below the ground floor is lifted to it.
    #[test]
    fn clamp_prediction_bounds_height() {
        let ceilinged = clamp_prediction(ClampInput {
            position: [100.0, 100.0, REGION_MAX_HEIGHT_M + 500.0],
            velocity: [0.0; 3],
            acceleration: [0.0; 3],
            floor: None,
            neighbours: [true; 4],
            region_cross_expire: None,
            now: 0.0,
            crossing: CrossingPolicy::FIXED,
        });
        let [_, _, z] = ceilinged.position;
        near(z, REGION_MAX_HEIGHT_M);

        let floored = clamp_prediction(ClampInput {
            position: [100.0, 100.0, -50.0],
            velocity: [0.0; 3],
            acceleration: [0.0; 3],
            floor: Some(20.0),
            neighbours: [true; 4],
            region_cross_expire: None,
            now: 0.0,
            crossing: CrossingPolicy::FIXED,
        });
        let [_, _, z] = floored.position;
        near(z, 20.0);
    }

    /// Leaving the region into a **void** (no neighbour) clips the position to the
    /// edge and zeroes velocity + acceleration — the object waits for a server
    /// update instead of dead-reckoning off into infinity.
    #[test]
    fn clamp_prediction_clips_at_empty_edge() {
        let out = clamp_prediction(ClampInput {
            position: [-5.0, 100.0, 30.0],
            velocity: [-3.0, 0.0, 0.0],
            acceleration: [0.0, 0.0, -9.8],
            floor: None,
            neighbours: [false, false, false, false],
            region_cross_expire: None,
            now: 0.0,
            crossing: CrossingPolicy::FIXED,
        });
        let [x, _, _] = out.position;
        near(x, 0.0);
        near3(out.velocity, [0.0; 3]);
        near3(out.acceleration, [0.0; 3]);
    }

    /// Leaving into a **known neighbour** is a border crossing: the position is
    /// left beyond the edge (it continues into the neighbour), acceleration is
    /// zeroed, and a crossing deadline is opened; past the deadline motion stops.
    #[test]
    fn clamp_prediction_bounds_region_crossing() {
        let entering = clamp_prediction(ClampInput {
            position: [REGION_WIDTH_M + 5.0, 100.0, 30.0],
            velocity: [3.0, 0.0, 0.0],
            acceleration: [0.0, 0.0, -9.8],
            floor: None,
            neighbours: [false, true, false, false],
            region_cross_expire: None,
            now: 10.0,
            crossing: CrossingPolicy::FIXED,
        });
        let [x, _, _] = entering.position;
        near(x, REGION_WIDTH_M + 5.0);
        near3(entering.acceleration, [0.0; 3]);
        assert_eq!(
            entering.region_cross_expire,
            Some(10.0 + REGION_CROSSING_CAP_SECS)
        );

        let expired = clamp_prediction(ClampInput {
            position: [REGION_WIDTH_M + 5.0, 100.0, 30.0],
            velocity: [3.0, 0.0, 0.0],
            acceleration: [0.0, 0.0, 0.0],
            floor: None,
            neighbours: [false, true, false, false],
            region_cross_expire: Some(10.5),
            now: 12.0,
            crossing: CrossingPolicy::FIXED,
        });
        near3(expired.velocity, [0.0; 3]);
        assert!(expired.region_cross_expire.is_none());
        assert!(!expired.stop_spin, "an unridden object keeps spinning");
    }

    /// A motion state at the origin of region coordinates with the given
    /// velocity, angular velocity and rotation, for the crossing tests.
    fn moving(velocity: [f32; 3], angular_velocity: [f32; 3], rotation: Quat) -> MotionState {
        MotionState {
            position: [128.0, 128.0, 30.0],
            rotation,
            velocity,
            acceleration: [0.0; 3],
            angular_velocity,
            region_handle: test_region(),
            region_cross_expire: None,
        }
    }

    /// The low-pass filter takes its first sample as is, then weighs a new
    /// sample by `1 - 1/(1 + 1/T)^secs`: one second at the 10 s smoothing time
    /// moves it 1/11 of the way, and a longer sample moves it further.
    #[test]
    fn crossing_filter_weighs_samples_by_their_time() {
        let mut filter = LowPassFilter::default();
        near3(filter.get(), [0.0; 3]);
        filter.update([10.0, 0.0, 0.0], 0.1);
        near3(filter.get(), [10.0, 0.0, 0.0]);
        filter.update([21.0, 0.0, 0.0], 1.0);
        near3(filter.get(), [11.0, 0.0, 0.0]);

        let mut longer = LowPassFilter::default();
        longer.update([10.0, 0.0, 0.0], 0.1);
        longer.update([21.0, 0.0, 0.0], 5.0);
        let [x, _, _] = longer.get();
        assert!(x > 14.0, "a 5 s sample weighs more than a 1 s one: {x}");
    }

    /// A seat that never moves is not a vehicle: it gets the fixed crossing
    /// bound, and none of its updates are folded in.
    #[test]
    fn crossing_extrapolator_ignores_a_seat_that_never_moves() {
        let mut extrapolator = CrossingExtrapolator::default();
        let parked = moving([0.0; 3], [0.0; 3], Quat::IDENTITY);
        extrapolator.observe(&parked, 1.0);
        extrapolator.observe(&parked, 2.0);
        assert!(!extrapolator.moved);
        assert!(extrapolator.previous_sample_secs.is_none());
        let policy = CrossingPolicy::for_motion(Some(&extrapolator), &parked);
        assert!(!policy.stop_spin);
        assert!((policy.cap_secs - REGION_CROSSING_CAP_SECS).abs() < 1.0e-9);
    }

    /// A vehicle that keeps its course keeps the full second through a
    /// crossing, whatever direction it faces: its motion matches the filtered
    /// motion in its own frame, so the error budget allows any time.
    #[test]
    fn a_steady_vehicle_keeps_the_full_crossing() {
        let heading = Quat::from_rotation_z(1.0);
        let mut extrapolator = CrossingExtrapolator::default();
        let cruising = moving(
            heading.mul_vec3(Vec3::new(8.0, 0.0, 0.0)).to_array(),
            [0.0; 3],
            heading,
        );
        for step in 0..20_u8 {
            extrapolator.observe(&cruising, f64::from(step) * 0.1);
        }
        assert!(extrapolator.moved);
        assert!(extrapolator.time_limit(&cruising) > 100.0);
        let policy = CrossingPolicy::for_motion(Some(&extrapolator), &cruising);
        assert!(policy.stop_spin);
        assert!((policy.cap_secs - REGION_CROSSING_CAP_SECS).abs() < 1.0e-9);
    }

    /// A vehicle whose speed jumps away from its filtered speed gets a shorter
    /// crossing: the position budget over the deviation. At 4 m/s after a
    /// steady 8 m/s, the deviation is about 4 m/s, so 0.25 m lasts ~1/16 s.
    #[test]
    fn an_erratic_vehicle_gets_a_shorter_crossing() {
        let mut extrapolator = CrossingExtrapolator::default();
        let cruising = moving([8.0, 0.0, 0.0], [0.0; 3], Quat::IDENTITY);
        for step in 0..20_u8 {
            extrapolator.observe(&cruising, f64::from(step) * 0.1);
        }
        let braking = moving([4.0, 0.0, 0.0], [0.0; 3], Quat::IDENTITY);
        let limit = extrapolator.time_limit(&braking);
        assert!((limit - 0.0625).abs() < 1.0e-3, "limit {limit}");
        let policy = CrossingPolicy::for_motion(Some(&extrapolator), &braking);
        assert!((policy.cap_secs - limit).abs() < 1.0e-9);
    }

    /// The deviation is measured in the vehicle's own frame: a vehicle that
    /// turned with its velocity (still straight ahead at the same speed) has
    /// not deviated, but one whose velocity swung sideways has.
    #[test]
    fn the_crossing_deviation_is_measured_in_the_vehicle_frame() {
        let mut extrapolator = CrossingExtrapolator::default();
        let ahead = moving([8.0, 0.0, 0.0], [0.0; 3], Quat::IDENTITY);
        for step in 0..20_u8 {
            extrapolator.observe(&ahead, f64::from(step) * 0.1);
        }
        let turned = Quat::from_rotation_z(core::f32::consts::FRAC_PI_2);
        let turned_with_it = moving([0.0, 8.0, 0.0], [0.0; 3], turned);
        assert!(extrapolator.time_limit(&turned_with_it) > 100.0);
        let skidding = moving([0.0, 8.0, 0.0], [0.0; 3], Quat::IDENTITY);
        assert!(extrapolator.time_limit(&skidding) < 0.1);
    }

    /// A ridden vehicle's crossing opens with its own cap, and when the cap
    /// runs out the vehicle stops spinning as well as moving.
    #[test]
    fn a_ridden_vehicle_stops_spinning_when_its_crossing_runs_out() {
        let policy = CrossingPolicy {
            cap_secs: 0.25,
            stop_spin: true,
        };
        let entering = clamp_prediction(ClampInput {
            position: [REGION_WIDTH_M + 1.0, 100.0, 30.0],
            velocity: [3.0, 0.0, 0.0],
            acceleration: [0.0; 3],
            floor: None,
            neighbours: [false, true, false, false],
            region_cross_expire: None,
            now: 10.0,
            crossing: policy,
        });
        assert_eq!(entering.region_cross_expire, Some(10.25));
        assert!(!entering.stop_spin);

        let expired = clamp_prediction(ClampInput {
            position: [REGION_WIDTH_M + 1.0, 100.0, 30.0],
            velocity: [3.0, 0.0, 0.0],
            acceleration: [0.0; 3],
            floor: None,
            neighbours: [false, true, false, false],
            region_cross_expire: entering.region_cross_expire,
            now: 10.3,
            crossing: policy,
        });
        near3(expired.velocity, [0.0; 3]);
        assert!(expired.stop_spin);

        let mut motion = moving([3.0, 0.0, 0.0], [0.0, 0.0, 1.5], Quat::IDENTITY);
        motion.position = [REGION_WIDTH_M - 0.1, 100.0, 30.0];
        motion.region_cross_expire = Some(10.25);
        advance_motion(
            &mut motion,
            [false, true, false, false],
            0.1,
            1.0,
            10.3,
            policy,
            |_x, _y| None,
        );
        near3(motion.velocity, [0.0; 3]);
        near3(motion.angular_velocity, [0.0; 3]);
    }

    /// The extrapolator follows the riders: it starts with the first, drops
    /// with the last, and folds in each update while it exists.
    #[test]
    fn the_crossing_extrapolator_follows_the_riders() {
        let mut interp = interp_at([128.0, 128.0, 30.0]);
        interp.track_riders(false);
        assert!(interp.crossing.is_none());
        interp.track_riders(true);
        assert!(interp.crossing.is_some());
        interp.motion = moving([5.0, 0.0, 0.0], [0.0; 3], Quat::IDENTITY);
        if let Some(crossing) = &mut interp.crossing {
            crossing.observe(&interp.motion, 1.0);
        }
        interp.track_riders(true);
        assert!(interp.crossing.is_some_and(|crossing| crossing.moved));
        interp.track_riders(false);
        assert!(interp.crossing.is_none());
    }

    /// The ground floor is the land height minus the object's bounding radius
    /// (half its scale length), and is absent when no land height is known.
    #[test]
    fn ground_floor_subtracts_bounding_radius() {
        let scale = Vector {
            x: 2.0,
            y: 0.0,
            z: 0.0,
        };
        // radius = 0.5 * |(2,0,0)| = 1.0, so floor = 25.0 - 1.0.
        let floor = ground_floor(Some(25.0), &scale);
        assert!(
            floor.is_some_and(|f| (f - 24.0).abs() <= 1.0e-4),
            "floor should be about 24.0, got {floor:?}"
        );
        assert!(
            ground_floor(None, &scale).is_none(),
            "no floor without a known land height"
        );
    }

    /// Only the neighbour regions the session has actually heard from count as
    /// known — the analogue of the reference viewer's `clipToVisibleRegions`.
    #[test]
    fn neighbours_known_reads_seen_regions() {
        let width = 256_u32;
        let home = RegionHandle::from_global(1000 * width, 1000 * width);
        let east = RegionHandle::from_global(1001 * width, 1000 * width);
        let mut dilations = RegionTimeDilation::default();
        dilations.per_region.insert(home, 1.0);
        dilations.per_region.insert(east, 1.0);
        // `[-x, +x, -y, +y]`: only the eastern (+x) neighbour is known.
        assert_eq!(
            neighbours_known(&dilations, home),
            [false, true, false, false]
        );
    }

    /// A retired neighbour's dilation goes, so the mover heading for it is
    /// clipped at the void edge again; the other regions' stay.
    #[test]
    fn a_retired_neighbour_s_dilation_is_forgotten() {
        let width = 256_u32;
        let home = RegionHandle::from_global(1000 * width, 1000 * width);
        let east = RegionHandle::from_global(1001 * width, 1000 * width);
        let north = RegionHandle::from_global(1000 * width, 1001 * width);
        let mut dilations = RegionTimeDilation::default();
        for region in [home, east, north] {
            dilations.per_region.insert(region, 1.0);
        }

        let mut world = World::new();
        let mut queue = CommandQueue::default();
        {
            let mut commands = Commands::new(&mut queue, &world);
            RegionScoped::forget_region(&mut dilations, east, &mut commands);
        }
        queue.apply(&mut world);

        assert_eq!(
            neighbours_known(&dilations, home),
            [false, false, false, true],
            "only the northern neighbour is still known"
        );
    }

    /// A distant teleport empties the dilation map, so a long-departed neighbour
    /// stops being reported as live. Leaving it in kept `clamp_prediction` on
    /// its `crossing: true` branch instead of clipping a mover to the void edge.
    #[test]
    fn a_world_reset_forgets_every_region_dilation() {
        let width = 256_u32;
        let home = RegionHandle::from_global(1000 * width, 1000 * width);
        let east = RegionHandle::from_global(1001 * width, 1000 * width);
        let mut dilations = RegionTimeDilation::default();
        dilations.per_region.insert(home, 1.0);
        dilations.per_region.insert(east, 1.0);

        let mut world = World::new();
        let mut queue = CommandQueue::default();
        {
            let mut commands = Commands::new(&mut queue, &world);
            dilations.purge_world(WorldPurge::default(), &mut commands);
        }
        queue.apply(&mut world);

        assert_eq!(
            neighbours_known(&dilations, home),
            [false, false, false, false],
            "a purged map knows no neighbours, which is the conservative answer"
        );
    }

    /// The physics-shape maps had no removal of any kind, so every physical
    /// object of every region ever visited accumulated — including the
    /// "already asked" marks, which then suppressed the destination's requests
    /// had an id ever repeated.
    #[test]
    fn a_world_reset_forgets_learned_physics_shapes() {
        let key = ObjectKey::from(sl_client_bevy::Uuid::from_u128(7));
        let mut shapes = ObjectPhysicsShapes::default();
        shapes.requested.insert(key);

        let mut world = World::new();
        let mut queue = CommandQueue::default();
        {
            let mut commands = Commands::new(&mut queue, &world);
            shapes.purge_world(WorldPurge::default(), &mut commands);
        }
        queue.apply(&mut world);

        assert!(shapes.data.is_empty());
        assert!(shapes.requested.is_empty());
    }

    /// Convex hull and prim shapes need the object geometry to build a collider;
    /// the "no shape" type needs none.
    #[test]
    fn shape_geometry_requirements() {
        assert!(shape_wants_geometry(PhysicsShapeType::Prim));
        assert!(shape_wants_geometry(PhysicsShapeType::ConvexHull));
        assert!(shape_wants_geometry(PhysicsShapeType::Other(7)));
        assert!(!shape_wants_geometry(PhysicsShapeType::None));
    }

    /// A resize past the float tolerance forces a collider rebuild; an unchanged
    /// scale does not.
    #[test]
    fn extents_differ_detects_a_resize() {
        assert!(!extents_differ([1.0, 2.0, 3.0], [1.0, 2.0, 3.0]));
        assert!(extents_differ([1.0, 2.0, 3.0], [1.0, 2.5, 3.0]));
    }

    /// Combining several faces into one trimesh index buffer offsets each face's
    /// indices by the running vertex count, and both `u16` and `u32` index buffers
    /// are handled.
    #[test]
    fn append_triangles_offsets_indices() {
        let mut out = Vec::new();
        // First face: three vertices at base 0.
        append_triangles(&mut out, &Indices::U16(vec![0, 1, 2]), 0);
        // Second face: its own 0/1/2 shifted past the first face's three vertices.
        append_triangles(&mut out, &Indices::U32(vec![0, 1, 2]), 3);
        assert_eq!(out, vec![[0, 1, 2], [3, 4, 5]]);
    }

    /// A convex hull can be built from the eight corners of a unit cube (the
    /// convex-hull physics-shape path), yielding a valid collider.
    #[test]
    fn convex_hull_from_cube_corners_builds() {
        let corners = vec![
            Vec3::new(-0.5, -0.5, -0.5),
            Vec3::new(0.5, -0.5, -0.5),
            Vec3::new(-0.5, 0.5, -0.5),
            Vec3::new(0.5, 0.5, -0.5),
            Vec3::new(-0.5, -0.5, 0.5),
            Vec3::new(0.5, -0.5, 0.5),
            Vec3::new(-0.5, 0.5, 0.5),
            Vec3::new(0.5, 0.5, 0.5),
        ];
        assert!(
            SharedShape::convex_hull(&to_parry_points(&corners)).is_some(),
            "eight cube corners should form a convex hull"
        );
    }

    /// A trimesh collider can be built from a two-triangle quad (the exact-prim
    /// physics-shape path) — the aabb spans the quad's extent.
    #[test]
    fn trimesh_from_quad_builds() {
        let vertices = vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(2.0, 0.0, 0.0),
            Vec3::new(2.0, 2.0, 0.0),
            Vec3::new(0.0, 2.0, 0.0),
        ];
        let built = SharedShape::trimesh(to_parry_points(&vertices), vec![[0, 1, 2], [0, 2, 3]]);
        assert!(
            built.is_ok_and(|collider| {
                let aabb = collider.compute_aabb(&ParryPose::identity());
                (aabb.maxs.x - 2.0).abs() < 1.0e-4 && (aabb.maxs.y - 2.0).abs() < 1.0e-4
            }),
            "trimesh aabb should span the 2x2 quad"
        );
    }

    /// The eight corners of a unit cube, centred on the origin.
    fn cube_corners() -> Vec<[f32; 3]> {
        vec![
            [-0.5, -0.5, -0.5],
            [0.5, -0.5, -0.5],
            [-0.5, 0.5, -0.5],
            [0.5, 0.5, -0.5],
            [-0.5, -0.5, 0.5],
            [0.5, -0.5, 0.5],
            [-0.5, 0.5, 0.5],
            [0.5, 0.5, 0.5],
        ]
    }

    /// A mesh's convex-hull decomposition builds a compound collider, and its points
    /// are scaled by the object scale into the object-local frame (a unit cube at
    /// scale `[2, 4, 6]` spans that box).
    #[test]
    fn mesh_physics_collider_uses_scaled_convex_decomposition() {
        let physics = MeshPhysics {
            convex: Some(PhysicsConvex {
                hulls: vec![cube_corners()],
                ..PhysicsConvex::default()
            }),
            mesh: None,
        };
        let built = mesh_physics_collider(&physics, [2.0, 4.0, 6.0]);
        assert!(
            built.is_some_and(|collider| {
                let aabb = collider.compute_aabb(&ParryPose::identity());
                (aabb.maxs.x - 1.0).abs() < 1.0e-4
                    && (aabb.maxs.y - 2.0).abs() < 1.0e-4
                    && (aabb.maxs.z - 3.0).abs() < 1.0e-4
            }),
            "a scaled unit cube's convex hull spans half-extents [1, 2, 3]"
        );
    }

    /// With no per-piece hulls, the single low-detail bounding hull is used.
    #[test]
    fn mesh_physics_collider_falls_back_to_bounding_hull() {
        let physics = MeshPhysics {
            convex: Some(PhysicsConvex {
                hulls: Vec::new(),
                bounding_verts: cube_corners(),
                ..PhysicsConvex::default()
            }),
            mesh: None,
        };
        assert!(
            mesh_physics_collider(&physics, [1.0, 1.0, 1.0]).is_some(),
            "the bounding hull should build a collider when no decomposition is present"
        );
    }

    /// With no convex block at all, the exact physics triangle mesh is used.
    #[test]
    fn mesh_physics_collider_uses_physics_trimesh() {
        let submesh = Submesh {
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
            indices: vec![0, 1, 2],
            ..Submesh::default()
        };
        let physics = MeshPhysics {
            convex: None,
            mesh: Some(vec![submesh]),
        };
        assert!(
            mesh_physics_collider(&physics, [1.0, 1.0, 1.0]).is_some(),
            "the physics triangle mesh should build a collider"
        );
    }

    /// A mesh with no physics blocks yields no collider (the caller then falls back
    /// to the visual geometry).
    #[test]
    fn mesh_physics_collider_none_when_empty() {
        assert!(
            mesh_physics_collider(&MeshPhysics::default(), [1.0, 1.0, 1.0]).is_none(),
            "no physics blocks means no physics collider"
        );
    }

    /// Two physics submeshes combine into one trimesh: the second's indices are
    /// offset past the first's vertices, and every point is scaled by the object
    /// scale.
    #[test]
    fn submesh_trimesh_offsets_indices_and_scales() {
        let a = Submesh {
            positions: vec![[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            indices: vec![0, 1, 2],
            ..Submesh::default()
        };
        let b = Submesh {
            positions: vec![[1.0, 1.0, 1.0], [2.0, 2.0, 2.0], [3.0, 3.0, 3.0]],
            indices: vec![0, 1, 2],
            ..Submesh::default()
        };
        let (points, indices) = submesh_trimesh(&[a, b], [2.0, 2.0, 2.0]);
        assert_eq!(points.len(), 6);
        // First point scaled by 2.
        assert!(
            points
                .first()
                .is_some_and(|p| p.abs_diff_eq(Vec3::new(2.0, 0.0, 0.0), 1.0e-6))
        );
        // The second submesh's triangle references vertices 3/4/5.
        assert_eq!(indices, vec![[0, 1, 2], [3, 4, 5]]);
    }

    /// The convex-hull physics shape builds a convex collider; anything else (the
    /// exact prim, an unknown type) builds the trimesh, so a concave prim keeps its
    /// hole.
    #[test]
    fn prim_geometry_collider_picks_convex_or_trimesh() {
        let points = cube_corners().into_iter().map(Vec3::from).collect();
        let convex = prim_geometry_collider(
            Some(PhysicsShapeType::ConvexHull),
            points,
            Vec::new(),
            [1.0, 1.0, 1.0],
        );
        assert!(
            convex.compute_aabb(&ParryPose::identity()).maxs.x > 0.0,
            "the convex hull collider has a positive extent"
        );
        let quad = vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(2.0, 0.0, 0.0),
            Vec3::new(2.0, 2.0, 0.0),
        ];
        let trimesh = prim_geometry_collider(
            Some(PhysicsShapeType::Prim),
            quad,
            vec![[0, 1, 2]],
            [1.0, 1.0, 1.0],
        );
        let aabb = trimesh.compute_aabb(&ParryPose::identity());
        assert!(
            (aabb.maxs.x - 2.0).abs() < 1.0e-4,
            "the exact-prim trimesh spans its geometry, got {aabb:?}"
        );
    }

    /// Only plain prims, sculpts, and meshes get a static-index collider; avatars,
    /// trees, and grass do not.
    #[test]
    fn category_gets_collider_selects_solid_prim_kinds() {
        assert!(category_gets_collider(ObjectCategory::Prim));
        assert!(category_gets_collider(ObjectCategory::Sculpt));
        assert!(category_gets_collider(ObjectCategory::Mesh));
        assert!(!category_gets_collider(ObjectCategory::Avatar));
        assert!(!category_gets_collider(ObjectCategory::Tree));
        assert!(!category_gets_collider(ObjectCategory::Grass));
    }

    /// The avatar ground floor is the land height plus half the avatar's height —
    /// stricter than the object floor (which *subtracts* the radius) so the avatar's
    /// near-pelvis position stays above the terrain — and is absent without a land
    /// height.
    #[test]
    fn avatar_ground_floor_lifts_above_terrain() {
        // land 20 + 0.5 * height 2 = 21.
        let floor = avatar_ground_floor(Some(20.0), 2.0);
        assert!(
            floor.is_some_and(|f| (f - 21.0).abs() <= 1.0e-4),
            "avatar floor should be about 21.0, got {floor:?}"
        );
        assert!(
            avatar_ground_floor(None, 2.0).is_none(),
            "no floor without a known land height"
        );
    }

    /// The landing check that auto-stops flying: at or within the margin above the
    /// avatar floor is the ground, above it is the air, and an unknown land height
    /// never forces a landing.
    #[test]
    fn landing_needs_a_known_floor_within_the_margin() {
        // Land 20, height 2: the floor is 21.
        assert!(
            on_avatar_ground_floor(21.0, Some(20.0), 2.0, 0.1),
            "on the floor"
        );
        assert!(
            on_avatar_ground_floor(20.5, Some(20.0), 2.0, 0.1),
            "below it"
        );
        assert!(
            on_avatar_ground_floor(21.09, Some(20.0), 2.0, 0.1),
            "within the margin"
        );
        assert!(
            !on_avatar_ground_floor(21.2, Some(20.0), 2.0, 0.1),
            "above the margin"
        );
        assert!(
            !on_avatar_ground_floor(-100.0, None, 2.0, 0.1),
            "no land height, no landing, however low"
        );
    }

    /// One horizontal axis against the region bounds: inside is untouched, past
    /// an edge with a known neighbour is a crossing that keeps the coordinate, and
    /// past an edge into the void clips to that edge.
    #[test]
    fn clip_axis_tells_crossings_from_voids() {
        let inside = clip_axis(128.0, false, false);
        approx(inside.coordinate, 128.0);
        assert!(!inside.into_void && !inside.crossing, "inside the region");

        for edge in [0.0, REGION_WIDTH_M] {
            let on_edge = clip_axis(edge, false, false);
            approx(on_edge.coordinate, edge);
            assert!(
                !on_edge.into_void && !on_edge.crossing,
                "{edge} is still in the region"
            );
        }

        let crossing_low = clip_axis(-1.0, true, false);
        approx(crossing_low.coordinate, -1.0);
        assert!(
            crossing_low.crossing && !crossing_low.into_void,
            "into the -x neighbour"
        );
        let void_low = clip_axis(-1.0, false, true);
        approx(void_low.coordinate, 0.0);
        assert!(
            void_low.into_void && !void_low.crossing,
            "the upper neighbour is no help"
        );

        let crossing_high = clip_axis(REGION_WIDTH_M + 1.0, false, true);
        approx(crossing_high.coordinate, REGION_WIDTH_M + 1.0);
        assert!(
            crossing_high.crossing && !crossing_high.into_void,
            "into the +x neighbour"
        );
        let void_high = clip_axis(REGION_WIDTH_M + 1.0, true, false);
        approx(void_high.coordinate, REGION_WIDTH_M);
        assert!(
            void_high.into_void && !void_high.crossing,
            "the lower neighbour is no help"
        );
    }

    /// A collider's extents are the prim's scale, each axis floored so a flat or
    /// zero-size prim still yields a non-degenerate shape.
    #[test]
    fn collider_extents_floor_each_axis() {
        let [x, y, z] = collider_extents(&Vector {
            x: 2.0,
            y: 0.0,
            z: 0.5,
        });
        approx(x, 2.0);
        approx(y, super::MIN_COLLIDER_EXTENT_M);
        approx(z, 0.5);
        let [x, y, z] = collider_extents(&Vector {
            x: -1.0,
            y: 0.001,
            z: 64.0,
        });
        approx(x, super::MIN_COLLIDER_EXTENT_M);
        approx(y, super::MIN_COLLIDER_EXTENT_M);
        approx(z, 64.0);
    }

    #[test]
    fn collision_floor_takes_the_higher_of_land_and_plane() {
        // Flat plane at Z = 25 above land 20: the plane wins, +0.5·height 2 = 26.
        let plane = Some([0.0, 0.0, 1.0, 25.0]);
        let floor = avatar_collision_floor(plane, Some(20.0), 128.0, 128.0, 2.0);
        assert!(
            floor.is_some_and(|floor| (floor - 26.0).abs() <= 1.0e-4),
            "plane above land should floor at 26, got {floor:?}"
        );
        // Plane below the land: the land wins (21).
        let low_plane = Some([0.0, 0.0, 1.0, 18.0]);
        let floor = avatar_collision_floor(low_plane, Some(20.0), 128.0, 128.0, 2.0);
        assert!(
            floor.is_some_and(|floor| (floor - 21.0).abs() <= 1.0e-4),
            "plane below land should floor at the land 21, got {floor:?}"
        );
    }

    #[test]
    fn collision_floor_uses_the_plane_when_land_is_unknown() {
        // Terrain patches mid-rebuild → no land height. The plane still floors the
        // avatar (Z = 30, +0.5·height 2 = 31), so a bounce cannot sink it.
        let plane = Some([0.0, 0.0, 1.0, 30.0]);
        let floor = avatar_collision_floor(plane, None, 128.0, 128.0, 2.0);
        assert!(
            floor.is_some_and(|floor| (floor - 31.0).abs() <= 1.0e-4),
            "plane-only floor should be 31, got {floor:?}"
        );
        // Neither → no floor (airborne over an un-ingested region).
        assert!(avatar_collision_floor(None, None, 128.0, 128.0, 2.0).is_none());
        // A near-vertical plane is ignored; with no land there is no floor.
        let vertical = Some([1.0, 0.0, 0.0, 5.0]);
        assert!(avatar_collision_floor(vertical, None, 128.0, 128.0, 2.0).is_none());
    }

    /// A zero-length rotation. The identity Second Life quaternion, for seeding a
    /// `MotionState` whose orientation should stay put.
    fn identity_rotation() -> Rotation {
        Rotation {
            x: 0.0,
            y: 0.0,
            z: 0.0,
            s: 1.0,
        }
    }

    /// A falling body advances its position by the reference dead-reckoning step,
    /// and the supplied (avatar) ground floor lifts a prediction that drops below the
    /// terrain — the same `advance_motion` step drives both the object and avatar
    /// paths, differing only in that floor.
    #[test]
    fn advance_motion_dead_reckons_and_floors() {
        let vel = Vector {
            x: 2.0,
            y: 0.0,
            z: 0.0,
        };
        let accel = Vector {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        };
        let mut motion = MotionState::new(
            &Vector {
                x: 10.0,
                y: 10.0,
                z: 30.0,
            },
            &vel,
            &accel,
            &identity_rotation(),
            &Vector {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            RegionHandle::from_global(1000 * 256, 1000 * 256),
        );
        // One second at full phase-out, all neighbours known (no edge clip). The
        // floor closure lifts the body to a high floor to prove the clamp runs.
        advance_motion(
            &mut motion,
            [true; 4],
            1.0,
            1.0,
            0.0,
            CrossingPolicy::FIXED,
            |_x, _y| Some(100.0),
        );
        let [x, _y, z] = motion.position;
        near(x, 12.0);
        near(z, 100.0);
    }

    /// A stationary avatar (zero velocity and acceleration) does not dead-reckon its
    /// position, however long it is silent — only a moving body extrapolates.
    #[test]
    fn advance_motion_leaves_a_still_body_put() {
        let zero = Vector {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        };
        let mut motion = MotionState::new(
            &Vector {
                x: 5.0,
                y: 6.0,
                z: 7.0,
            },
            &zero,
            &zero,
            &identity_rotation(),
            &zero,
            RegionHandle::from_global(1000 * 256, 1000 * 256),
        );
        advance_motion(
            &mut motion,
            [true; 4],
            1.0,
            1.0,
            0.0,
            CrossingPolicy::FIXED,
            |_x, _y| None,
        );
        near3(motion.position, [5.0, 6.0, 7.0]);
    }

    /// The rotation-smoothing blend (P31.7) is `0` for a zero frame and rises toward
    /// `1` with the frame length, reaching ~63 % at exactly one time constant — the
    /// framerate-independent easing that turns sparse facing updates into a fluid
    /// turn. A non-positive frame snaps (blend `1`) so a paused frame cannot stall.
    #[test]
    fn rotation_smoothing_alpha_eases_by_frame_time() {
        near(rotation_smoothing_alpha(0.0), 1.0);
        near(rotation_smoothing_alpha(-1.0), 1.0);
        // One time constant covers 1 - 1/e ≈ 63.2 %.
        near(
            rotation_smoothing_alpha(ROTATION_SMOOTHING_TAU_SECS),
            1.0 - core::f32::consts::E.recip(),
        );
        // A longer frame eases further, but never past a full snap.
        let short = rotation_smoothing_alpha(0.008);
        let long = rotation_smoothing_alpha(0.033);
        assert!(short > 0.0 && short < long && long < 1.0);
    }

    /// Slerping the rendered facing toward a turned target by the per-frame blend
    /// advances part-way each frame (never snapping) and converges to the target once
    /// it stops moving — the whole point of P31.7. Yaw about the up axis stands in for
    /// the turning avatar.
    /// **The own avatar is drawn at the heading the viewer holds, not at the one
    /// the simulator parked it at** (viewer-own-avatar-facing-drifts-idle).
    ///
    /// The numbers are an aditi turn: the viewer sent 157.27° and the simulator
    /// settled the body at 154.38° with no further update. Drawn from the echo the
    /// body stays 2.9° off the heading it was turned to; drawn from the held
    /// heading it faces exactly that. With no held heading (the own avatar before
    /// its first report, and every other avatar) the echo is the facing.
    #[test]
    fn the_own_avatar_faces_its_held_heading_not_the_parked_echo() {
        let zero = Vector {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        };
        let parked = 154.38_f32.to_radians();
        let half = 0.5 * parked;
        let echo = MotionState::new(
            &zero,
            &zero,
            &zero,
            &Rotation {
                x: 0.0,
                y: 0.0,
                z: half.sin(),
                s: half.cos(),
            },
            &zero,
            RegionHandle(0),
        );
        let held = 157.27_f32.to_radians();

        let drawn = avatar_facing_target(&echo, Some(held));
        let expected =
            sl_viewer_kit::coords::sl_to_bevy_rotation().mul_quat(Quat::from_rotation_z(held));
        assert!(
            drawn.abs_diff_eq(expected, 1.0e-6),
            "the own avatar faces its held heading: {drawn:?} vs {expected:?}"
        );
        let off_by = drawn.angle_between(bevy_rotation_of(&echo)).to_degrees();
        assert!(
            (off_by - 2.89).abs() < 0.05,
            "…which is the parked offset away from the echo, got {off_by}°"
        );
        assert!(
            avatar_facing_target(&echo, None).abs_diff_eq(bevy_rotation_of(&echo), 1.0e-6),
            "with no held heading the echo is the facing"
        );
    }

    #[test]
    fn rotation_smoothing_converges_without_snapping() {
        let target = Quat::from_rotation_y(core::f32::consts::FRAC_PI_2);
        let mut rendered = Quat::IDENTITY;
        let alpha = rotation_smoothing_alpha(0.016);
        // The first frame closes part of the gap but does not reach the target.
        rendered = rendered.slerp(target, alpha);
        let after_one = rendered.angle_between(target);
        assert!(after_one > 0.0 && after_one < core::f32::consts::FRAC_PI_2);
        // Held steady, successive frames converge onto the target.
        for _ in 0..200 {
            rendered = rendered.slerp(target, alpha);
        }
        assert!(rendered.angle_between(target) < 1.0e-3);
    }

    /// A test region handle shared by the object-residual tests.
    fn test_region() -> RegionHandle {
        RegionHandle::from_global(1000 * 256, 1000 * 256)
    }

    /// Build a [`PhysicsInterp`] whose prediction sits at a Second Life region-local
    /// position with the identity facing and a zero residual (rendered exactly at
    /// truth) — the starting point for the object-easing tests.
    fn interp_at(position: [f32; 3]) -> PhysicsInterp {
        let [x, y, z] = position;
        let zero = Vector {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        };
        PhysicsInterp {
            motion: MotionState::new(
                &Vector { x, y, z },
                &zero,
                &zero,
                &identity_rotation(),
                &zero,
                test_region(),
            ),
            last_message_secs: 0.0,
            last_interp_secs: 0.0,
            collider_scale: [1.0, 1.0, 1.0],
            render_offset: Vec3::ZERO,
            render_rot_offset: Quat::IDENTITY,
            rest: None,
            crossing: None,
        }
    }

    /// Re-seed an interp's prediction to a fresh authoritative position (the reseed a
    /// new `ObjectUpdate` performs), leaving the residual for [`reaim_residual`].
    fn reseed_to(interp: &mut PhysicsInterp, position: [f32; 3]) {
        let [x, y, z] = position;
        let zero = Vector {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        };
        interp.motion = MotionState::new(
            &Vector { x, y, z },
            &zero,
            &zero,
            &identity_rotation(),
            &zero,
            test_region(),
        );
    }

    /// The rendered position `predicted + residual` (the pose [`place_smoothed`] writes
    /// before decaying the residual).
    fn rendered_of(interp: &PhysicsInterp) -> Vec3 {
        let p = bevy_position_of(&interp.motion);
        Vec3::new(
            p.x + interp.render_offset.x,
            p.y + interp.render_offset.y,
            p.z + interp.render_offset.z,
        )
    }

    /// The generic exponential-smoothing blend is `1` for a non-positive frame and
    /// reaches ~63 % at one time constant, for any tau (the object path uses its own
    /// [`OBJECT_SMOOTHING_TAU_SECS`], distinct from the avatar rotation tau).
    #[test]
    fn smoothing_alpha_reaches_63pct_at_one_tau() {
        near(smoothing_alpha(0.0, OBJECT_SMOOTHING_TAU_SECS), 1.0);
        near(smoothing_alpha(-1.0, OBJECT_SMOOTHING_TAU_SECS), 1.0);
        near(
            smoothing_alpha(OBJECT_SMOOTHING_TAU_SECS, OBJECT_SMOOTHING_TAU_SECS),
            1.0 - core::f32::consts::E.recip(),
        );
    }

    /// A divergent authoritative update does not snap the rendered object: after
    /// re-seeding to the new truth, [`reaim_residual`] sets the residual so the rendered
    /// pose (`predicted + residual`) stays exactly where it was last frame — the object
    /// rubberband fix. The residual then eases to zero, converging the render onto truth.
    #[test]
    fn reaim_residual_keeps_render_continuous_then_eases_to_truth() {
        let mut interp = interp_at([10.0, 20.0, 30.0]);
        // Rendered last frame exactly at the old prediction (zero residual).
        let rendered_before = bevy_position_of(&interp.motion);
        let rendered_rot_before = bevy_rotation_of(&interp.motion);
        // A new update corrects the position by 1 m (prediction diverged from truth).
        reseed_to(&mut interp, [11.0, 20.0, 30.0]);
        reaim_residual(&mut interp, rendered_before, rendered_rot_before);
        // The rendered pose is unchanged across the reseed (no visible snap).
        let rendered = rendered_of(&interp);
        near3(
            [rendered.x, rendered.y, rendered.z],
            [rendered_before.x, rendered_before.y, rendered_before.z],
        );
        // Easing many frames drives the residual to zero — the render converges to truth.
        let mut transform = Transform::IDENTITY;
        for _ in 0..300 {
            place_smoothed(&mut interp, &mut transform, 0.016, Vec3::ZERO);
        }
        let truth = bevy_position_of(&interp.motion);
        assert!(
            transform.translation.distance(truth) < 1.0e-3,
            "render should converge onto truth, got {:?} vs {truth:?}",
            transform.translation
        );
        assert!(interp.render_offset.length() < 1.0e-3);
    }

    /// A region-scale gap (a crossing / rebase / teleport) is snapped, not eased:
    /// [`reaim_residual`] zeroes the residual so the object renders at truth immediately
    /// rather than sliding hundreds of metres across the region.
    #[test]
    fn reaim_residual_snaps_a_region_scale_gap() {
        let mut interp = interp_at([250.0, 20.0, 30.0]);
        let rendered_before = bevy_position_of(&interp.motion);
        let rendered_rot_before = bevy_rotation_of(&interp.motion);
        // The object crosses a region border: its region-local X wraps ~245 m, well
        // past [`OBJECT_SNAP_DISTANCE_M`].
        reseed_to(&mut interp, [5.0, 20.0, 30.0]);
        reaim_residual(&mut interp, rendered_before, rendered_rot_before);
        assert!(
            interp.render_offset.length() < f32::EPSILON,
            "a region-scale gap should snap (zero residual), got {:?}",
            interp.render_offset
        );
        // The rendered pose is truth, not the pre-crossing position.
        let truth = bevy_position_of(&interp.motion);
        assert!(rendered_of(&interp).distance(truth) < 1.0e-4);
    }

    /// An ordinary per-update prediction correction eases: the next rendered
    /// position lies strictly between the last rendered position and the fresh
    /// authoritative truth, so a terse-update correction never hard-snaps.
    #[test]
    fn eased_translation_eases_a_small_correction() {
        let rendered = Vec3::new(10.0, 5.0, -3.0);
        let truth = Vec3::new(10.6, 5.0, -3.0);
        let next = eased_translation(rendered, truth, false, 0.3);
        assert!(
            next.x > rendered.x && next.x < truth.x,
            "eased toward truth, not snapped"
        );
        // 30 % of the 0.6 m gap.
        near(next.x, 10.18);
    }

    /// A region crossing snaps regardless of how small the numeric jump looks,
    /// so the 256 m rebase never glides across.
    #[test]
    fn eased_translation_snaps_on_region_crossing() {
        let rendered = Vec3::new(10.0, 5.0, -3.0);
        let truth = Vec3::new(10.2, 5.0, -3.0);
        let next = eased_translation(rendered, truth, true, 0.3);
        assert!(next.distance(truth) < 1.0e-6, "a crossing snaps to truth");
    }

    /// A region-scale jump (a teleport, or a rebase that read as a huge delta)
    /// snaps even without the region-crossing flag.
    #[test]
    fn eased_translation_snaps_a_region_scale_jump() {
        let rendered = Vec3::new(0.0, 0.0, 0.0);
        let truth = Vec3::new(TRANSLATION_SNAP_DISTANCE_M + 10.0, 0.0, 0.0);
        let next = eased_translation(rendered, truth, false, 0.3);
        assert!(
            next.distance(truth) < 1.0e-6,
            "a region-scale jump snaps to truth"
        );
    }

    /// A near-target ease converges *exactly* (the terminal snap): the asymptotic
    /// lerp alone can stall a hair short of the target in `f32`, which would keep
    /// the anchor `Transform` marked changed forever.
    #[test]
    fn eased_translation_settles_exactly_near_the_target() {
        let truth = Vec3::new(12.0, 3.0, -7.0);
        let rendered = Vec3::new(12.000_05, 3.0, -7.0);
        let next = eased_translation(rendered, truth, false, 0.3);
        assert_eq!(next, truth, "a sub-epsilon residual snaps to the target");
    }

    /// The rest-latch predicate: a stationary motion with absorbed residuals
    /// settles; any residual motion component, offset, or rotation keeps driving.
    #[test]
    fn physical_object_settled_requires_stationary_and_absorbed() {
        let zero = Vector {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        };
        let stationary = MotionState::new(
            &Vector {
                x: 128.0,
                y: 128.0,
                z: 22.0,
            },
            &zero,
            &zero,
            &identity_rotation(),
            &zero,
            RegionHandle(0),
        );
        assert!(
            super::physical_object_settled(&stationary, Vec3::ZERO, Quat::IDENTITY),
            "zeros settle"
        );
        let moving = MotionState::new(
            &Vector {
                x: 128.0,
                y: 128.0,
                z: 22.0,
            },
            &Vector {
                x: 0.5,
                y: 0.0,
                z: 0.0,
            },
            &zero,
            &identity_rotation(),
            &zero,
            RegionHandle(0),
        );
        assert!(
            !super::physical_object_settled(&moving, Vec3::ZERO, Quat::IDENTITY),
            "a live velocity keeps driving"
        );
        assert!(
            !super::physical_object_settled(&stationary, Vec3::new(0.01, 0.0, 0.0), Quat::IDENTITY),
            "an unabsorbed positional residual keeps driving"
        );
        assert!(
            !super::physical_object_settled(
                &stationary,
                Vec3::ZERO,
                Quat::from_rotation_y(0.05_f32)
            ),
            "an unabsorbed rotation residual keeps driving"
        );
    }

    /// A finished off-thread collider build installs its [`super::StaticCollider`]
    /// and drops the task component, and a prim that despawned while its build ran
    /// takes the task with it — which is why the applier no longer needs the "is
    /// this entity still alive?" check the resource map required before installing.
    #[test]
    fn finished_collider_builds_install_and_clear_the_task()
    -> Result<(), Box<dyn core::error::Error>> {
        use super::{ColliderWait, StaticBuildTask, StaticCollider, apply_static_colliders};
        use bevy::prelude::{App, Update};
        use bevy::tasks::AsyncComputeTaskPool;
        use parry3d::shape::SharedShape;

        AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::new);
        let mut app = App::new();
        app.add_systems(Update, apply_static_colliders);

        let build = |wait| StaticBuildTask {
            task: AsyncComputeTaskPool::get()
                .spawn(async move { SharedShape::cuboid(1.0, 1.0, 1.0) }),
            scale: [1.0, 1.0, 1.0],
            non_solid: false,
            shape: None,
            wait,
        };

        let prim = app.world_mut().spawn(build(ColliderWait::Nothing)).id();
        let doomed = app.world_mut().spawn(build(ColliderWait::Nothing)).id();

        // The prim whose build lands while it is gone simply is not in the query.
        app.world_mut().entity_mut(doomed).despawn();
        // Give the pool a chance to finish; the poll is retried each frame until it
        // does, so a slow pool just means one more update.
        for _ in 0..64 {
            app.update();
            if app.world().get::<StaticCollider>(prim).is_some() {
                break;
            }
        }

        assert!(
            app.world().get::<StaticCollider>(prim).is_some(),
            "the finished build installs its collider"
        );
        assert!(
            app.world().get::<StaticBuildTask>(prim).is_none(),
            "and the task component goes with it"
        );
        assert!(
            app.world().get_entity(doomed).is_err(),
            "the despawned prim's build died with it, unpolled"
        );
        Ok(())
    }

    /// The invariant the whole of `viewer-audit-collider-settle-treadmill` turns
    /// on: a mesh whose physics fetch has answered "there is no physics block",
    /// standing on usable visual geometry, is **finished**. Before the fix it kept
    /// waiting — and a wait that can never end is a re-gather, a re-trimesh, a
    /// re-inserted collider and a full raycast-BVH rebuild, every frame, for the
    /// life of the prim.
    #[test]
    fn a_mesh_with_no_physics_block_settles_on_its_visual_geometry() {
        use super::{ColliderWait, MeshPhysicsAvailability, geometry_collider_wait};
        use sl_client_bevy::{MeshKey, Uuid};

        let mesh = MeshKey::from(Uuid::from_u128(0x0C01_11DE));

        assert_eq!(
            geometry_collider_wait(Some((mesh, MeshPhysicsAvailability::Absent)), false),
            ColliderWait::Nothing,
            "a mesh that carries no physics block has its final shape already"
        );
        assert_eq!(
            geometry_collider_wait(Some((mesh, MeshPhysicsAvailability::Pending)), false),
            ColliderWait::MeshPhysics(mesh),
            "one whose fetch has not answered is standing in, and says so"
        );
        assert_eq!(
            geometry_collider_wait(Some((mesh, MeshPhysicsAvailability::Ready)), false),
            ColliderWait::Nothing,
            "and one that fell back despite a decoded shape has nothing better coming"
        );
        assert_eq!(
            geometry_collider_wait(None, false),
            ColliderWait::Nothing,
            "a plain prim's tessellated geometry is the whole story"
        );
        assert_eq!(
            geometry_collider_wait(Some((mesh, MeshPhysicsAvailability::Absent)), true),
            ColliderWait::Geometry,
            "with no vertices to build from, the placeholder waits on the geometry \
             whatever the physics says"
        );
    }

    /// What each recorded wait costs on the frames after: geometry is re-checked
    /// (its arrival is announced no other way, and the check builds nothing until
    /// there are vertices), an unanswered physics fetch is **not** (the rebuild
    /// would be byte-identical), and an answered one is — once.
    #[test]
    fn only_a_wait_that_could_have_ended_re_queues_a_collider() {
        use super::{ColliderWait, MeshPhysicsAvailability, collider_wait_due};
        use sl_client_bevy::{MeshKey, Uuid};

        let mesh = MeshKey::from(Uuid::from_u128(0x0C01_11DF));
        let due = |wait, availability| collider_wait_due(wait, |_key| availability);

        assert!(
            !due(ColliderWait::Nothing, MeshPhysicsAvailability::Pending),
            "a settled collider is never re-queued"
        );
        assert!(
            due(ColliderWait::Geometry, MeshPhysicsAvailability::Pending),
            "a placeholder keeps looking for the geometry"
        );
        assert!(
            !due(
                ColliderWait::MeshPhysics(mesh),
                MeshPhysicsAvailability::Pending
            ),
            "an unanswered physics fetch is not worth rebuilding for"
        );
        for answered in [
            MeshPhysicsAvailability::Ready,
            MeshPhysicsAvailability::Absent,
        ] {
            assert!(
                due(ColliderWait::MeshPhysics(mesh), answered),
                "{answered:?} is an answer, so the stand-in is rebuilt once and settles"
            );
        }
    }

    /// A gathered point cloud and its triangles, as `gather_object_geometry`
    /// returns them.
    type GatheredGeometry = (Vec<Vec3>, Vec<[u32; 3]>);

    /// Gather an object's collider geometry out of a hand-built hierarchy: the
    /// object entity, its geometry holder (at `holder`) with one triangle face, and
    /// a linkset child prim parented to the object with a holder and face of its
    /// own, which must not be gathered.
    fn gather_from_holder(
        holder: Transform,
    ) -> Result<GatheredGeometry, Box<dyn core::error::Error>> {
        use super::gather_object_geometry;
        use bevy::asset::{Assets, RenderAssetUsages};
        use bevy::ecs::system::RunSystemOnce as _;
        use bevy::mesh::{Mesh, Mesh3d, PrimitiveTopology};
        use bevy::prelude::{ChildOf, Children, Query, Res, With};
        use sl_viewer_world_objects::objects::GeometryHolder;

        let triangle = |corner: f32| {
            Mesh::new(
                PrimitiveTopology::TriangleList,
                RenderAssetUsages::default(),
            )
            .with_inserted_attribute(
                Mesh::ATTRIBUTE_POSITION,
                vec![[corner, 0.0, 0.0], [0.0, corner, 0.0], [0.0, 0.0, corner]],
            )
            .with_inserted_indices(Indices::U32(vec![0, 1, 2]))
        };
        let mut world = World::new();
        world.init_resource::<Assets<Mesh>>();
        let (own, linked) = {
            let mut meshes = world.resource_mut::<Assets<Mesh>>();
            (meshes.add(triangle(0.5)), meshes.add(triangle(7.0)))
        };
        let object = world.spawn_empty().id();
        let own_holder = world.spawn((GeometryHolder, holder, ChildOf(object))).id();
        world.spawn((Mesh3d(own), ChildOf(own_holder)));
        // A linkset child: a prim of its own under the object entity, with its own
        // (differently scaled) holder and face.
        let child_prim = world.spawn(ChildOf(object)).id();
        let child_holder = world
            .spawn((
                GeometryHolder,
                Transform::from_scale(Vec3::splat(10.0)),
                ChildOf(child_prim),
            ))
            .id();
        world.spawn((Mesh3d(linked), ChildOf(child_holder)));

        let gathered = world.run_system_once(
            move |children: Query<&Children>,
                  holders: Query<&Transform, With<GeometryHolder>>,
                  handles: Query<&Mesh3d>,
                  meshes: Res<Assets<Mesh>>| {
                gather_object_geometry(object, &children, &holders, &handles, &meshes)
            },
        );
        let gathered = gathered.map_err(|error| -> Box<dyn core::error::Error> {
            format!("gathering the geometry: {error}").into()
        })?;
        Ok(gathered)
    }

    /// Assert two point clouds agree vertex by vertex within a float tolerance.
    fn assert_points(actual: &[Vec3], expected: &[Vec3]) {
        assert_eq!(
            actual.len(),
            expected.len(),
            "{actual:?} against {expected:?}"
        );
        for (got, want) in actual.iter().zip(expected) {
            assert!(
                got.distance(*want) < 1e-5,
                "{got:?} should be {want:?} (all: {actual:?})"
            );
        }
    }

    /// The holder's transform reaches each gathered vertex exactly once, and the
    /// linkset child's faces are not gathered at all. A rigid prim's holder carries
    /// the object scale, so its unit-box vertices come out in metres.
    #[test]
    fn gathered_geometry_takes_the_holder_scale_once_and_skips_linkset_children()
    -> Result<(), Box<dyn core::error::Error>> {
        let (points, indices) =
            gather_from_holder(Transform::from_scale(Vec3::new(2.0, 3.0, 4.0)))?;
        assert_points(
            &points,
            &[
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.5, 0.0),
                Vec3::new(0.0, 0.0, 2.0),
            ],
        );
        assert_eq!(indices, vec![[0, 1, 2]], "only the object's own triangle");
        Ok(())
    }

    /// A flexi prim (and a grass clump) is tessellated in metres already, under an
    /// identity holder. Its collider geometry must be the drawn geometry, not that
    /// scaled a second time by the object scale — which is what a physical flexi
    /// got while the gather multiplied by the object scale itself.
    #[test]
    fn an_identity_holder_leaves_metre_geometry_unscaled() -> Result<(), Box<dyn core::error::Error>>
    {
        let (points, _indices) = gather_from_holder(Transform::IDENTITY)?;
        assert_points(
            &points,
            &[
                Vec3::new(0.5, 0.0, 0.0),
                Vec3::new(0.0, 0.5, 0.0),
                Vec3::new(0.0, 0.0, 0.5),
            ],
        );
        Ok(())
    }

    /// A tree's holder carries a uniform radius scale, a fixed yaw and a trunk
    /// nudge; all three reach the collider geometry the way they reach the frame.
    #[test]
    fn a_tree_holder_rotates_and_offsets_the_geometry_too()
    -> Result<(), Box<dyn core::error::Error>> {
        let holder = Transform {
            translation: Vec3::new(0.0, 0.0, -0.1),
            rotation: Quat::from_rotation_z(90_f32.to_radians()),
            scale: Vec3::splat(2.0),
        };
        let (points, _indices) = gather_from_holder(holder)?;
        assert_points(
            &points,
            &[
                Vec3::new(0.0, 1.0, -0.1),
                Vec3::new(-1.0, 0.0, -0.1),
                Vec3::new(0.0, 0.0, 0.9),
            ],
        );
        Ok(())
    }

    /// The moving-collider set must hold each physical prim's *current-frame*
    /// pose: `sync_dynamic_colliders` runs after `drive_physical_objects`, but that
    /// driver writes the local `Transform` and propagation only refreshes the
    /// `GlobalTransform` in `PostUpdate` — so reading the latter would leave camera
    /// collision chasing the pose a frame behind what the same frame draws.
    ///
    /// Stage a physical prim whose two poses disagree and probe the published set
    /// with a ray: it hits at the `Transform` pose and misses at the stale one.
    #[test]
    fn dynamic_colliders_take_the_current_frame_pose() {
        use super::{ColliderWait, RefinedCollider, sync_dynamic_colliders};
        use bevy::prelude::{App, GlobalTransform, Update};
        use sl_viewer_kit::raycast_index::DynamicColliders;
        use std::collections::HashSet;

        let mut app = App::new();
        app.init_resource::<DynamicColliders>()
            .add_systems(Update, sync_dynamic_colliders);

        // This frame's pose, as `drive_physical_objects` just wrote it, against
        // last frame's as propagation left the `GlobalTransform`.
        let current = Vec3::new(0.0, 0.0, 20.0);
        let stale = Vec3::new(0.0, 0.0, 60.0);
        app.world_mut().spawn((
            interp_at([1.0, 2.0, 3.0]),
            Transform::from_translation(current),
            GlobalTransform::from(Transform::from_translation(stale)),
            RefinedCollider {
                collider: Some(SharedShape::ball(1.0)),
                shape: Some(PhysicsShapeType::Prim),
                wait: ColliderWait::Nothing,
                scale: [1.0, 1.0, 1.0],
            },
        ));

        app.update();

        // A ray down +Z from the origin. The unit ball at this frame's pose is hit
        // at 19 m; one at the stale pose would sit at 59 m, past this ray's reach,
        // so a stale read shows up as a miss rather than a near-miss.
        let dynamic = app.world().resource::<DynamicColliders>();
        let hit = dynamic.cast_ray(Vec3::ZERO, Vec3::Z, 30.0, true, false, &HashSet::new());
        assert!(
            hit.is_some_and(|distance| (distance - 19.0).abs() < 0.1),
            "the collider sits at this frame's pose ({current:?}), not the frame-old \
             GlobalTransform's ({stale:?}) — got {hit:?}",
        );
    }

    /// The colliders a spin moves leave the static index, which would otherwise be
    /// rebuilt every frame, for the moving set — the spinning root's and its
    /// child's alike — and come back when the spin stops.
    #[test]
    fn a_spinning_linkset_s_colliders_are_in_the_moving_set()
    -> Result<(), Box<dyn core::error::Error>> {
        use super::{ColliderWait, StaticCollider, sync_dynamic_colliders, sync_raycast_index};
        use bevy::prelude::{App, ChildOf, IntoScheduleConfigs as _, MinimalPlugins, Update};
        use bevy::transform::TransformPlugin;
        use sl_viewer_kit::raycast_index::{
            DynamicColliders, RaycastIndexPlugin, StaticRaycastIndex,
        };
        use sl_viewer_world_api::{ObjectSpin, fixture_object};
        use std::collections::HashSet;

        /// How far down +Z the root and its child are met in the static index
        /// and in the moving set. Each is cast at from its own side, so that
        /// neither hides the other.
        fn hits(app: &App) -> [[Option<f32>; 2]; 2] {
            let none = HashSet::new();
            let fixed = app.world().resource::<StaticRaycastIndex>();
            let moving = app.world().resource::<DynamicColliders>();
            let rays = [
                (Vec3::ZERO, Vec3::Z),
                (Vec3::new(0.0, 0.0, 50.0), Vec3::NEG_Z),
            ];
            [
                rays.map(|(from, along)| fixed.cast_ray(from, along, 100.0, true, false, &none)),
                rays.map(|(from, along)| moving.cast_ray(from, along, 100.0, true, false, &none)),
            ]
        }

        /// Run frames until both rays hit in the `set`th set and miss in the
        /// other; the static index is built on a background task.
        fn wait_for(app: &mut App, set: usize) -> Result<(), String> {
            for _attempt in 0_u32..500 {
                app.update();
                let found = hits(app);
                let filed = found
                    .iter()
                    .enumerate()
                    .all(|(index, rays)| rays.iter().all(|hit| hit.is_some() == (index == set)));
                if filed {
                    return Ok(());
                }
                std::thread::sleep(core::time::Duration::from_millis(2));
            }
            Err(format!(
                "the colliders never settled in set {set}: {:?}",
                hits(app)
            ))
        }

        let mut app = App::new();
        app.add_plugins((MinimalPlugins, TransformPlugin, RaycastIndexPlugin))
            .add_systems(Update, (sync_raycast_index, sync_dynamic_colliders).chain());
        let collider = || StaticCollider {
            collider: SharedShape::ball(1.0),
            scale: [1.0, 1.0, 1.0],
            non_solid: false,
            shape: None,
            wait: ColliderWait::Nothing,
        };
        let root = app
            .world_mut()
            .spawn((Transform::from_xyz(0.0, 0.0, 20.0), collider()))
            .id();
        app.world_mut().spawn((
            Transform::from_xyz(0.0, 0.0, 10.0),
            collider(),
            ChildOf(root),
        ));
        wait_for(&mut app, 0)?;

        let mut object = fixture_object(sl_client_bevy::pcode::PRIMITIVE);
        object.motion.angular_velocity.z = 1.0;
        let spin = ObjectSpin::of(&object).ok_or("no spin")?;
        app.world_mut().entity_mut(root).insert(spin);
        // A turn, as the driver makes each frame: only a pose that changed is
        // looked at. It is about the line both stand on, so they stay on it.
        app.world_mut()
            .entity_mut(root)
            .insert(Transform::from_xyz(0.0, 0.0, 20.0).with_rotation(Quat::from_rotation_z(0.5)));
        wait_for(&mut app, 1)?;

        app.world_mut().entity_mut(root).remove::<ObjectSpin>();
        wait_for(&mut app, 0)?;
        Ok(())
    }

    /// An avatar the build tools moved and turned is drawn there, keeping the
    /// anchor's offset from its reported position (the root drop), and the
    /// eased pose moves with it so a release glides back from there; a seated
    /// avatar is left to its seat.
    #[test]
    fn a_held_avatar_is_drawn_where_it_was_put() {
        use bevy::prelude::{App, Update};
        use sl_client_bevy::{AgentKey, CircuitId, RegionLocalObjectId, ScopedObjectId, Uuid};
        use sl_viewer_kit::coords::{sl_to_bevy_object_rotation, sl_to_bevy_vec};
        use sl_viewer_world_api::avatar_pose_override::AvatarPoseOverrides;
        use sl_viewer_world_api::{
            AvatarEntities, AvatarInterp, AvatarMotion, AvatarState, Seated,
        };

        let mut app = App::new();
        let object =
            sl_viewer_world_objects::objects::fixture_object(sl_client_bevy::pcode::AVATAR);
        let motion = AvatarMotion::from_object(&object, true);
        // The anchor stands 0.9 m below its reported position (the root drop).
        let reported = sl_to_bevy_vec(&object.motion.position);
        let anchor_at = Vec3::new(reported.x, reported.y - 0.9, reported.z);
        let mut avatars = AvatarState::default();
        let mut overrides = AvatarPoseOverrides::default();
        let mut anchors = Vec::new();
        for (key, seated) in [(1_u128, false), (2_u128, true)] {
            let agent = AgentKey::from(Uuid::from_u128(key));
            let interp = AvatarInterp::seeded(&motion, 0.0, anchor_at);
            let mut anchor = app.world_mut().spawn((
                motion.clone(),
                interp,
                Transform::from_translation(anchor_at),
            ));
            if seated {
                anchor.insert(Seated);
            }
            let anchor = anchor.id();
            let label = app.world_mut().spawn_empty().id();
            avatars
                .objects
                .insert(agent, AvatarEntities { anchor, label });
            let scoped = ScopedObjectId::new(
                CircuitId::new(1),
                RegionLocalObjectId::new(u32::try_from(key).unwrap_or(0)),
            );
            overrides.set_position(
                agent,
                scoped,
                Vector {
                    x: 100.0,
                    y: 50.0,
                    z: 30.0,
                },
            );
            overrides.set_rotation(
                agent,
                scoped,
                Rotation {
                    x: 0.0,
                    y: 0.0,
                    z: 1.0,
                    s: 0.0,
                },
            );
            anchors.push(anchor);
        }
        app.insert_resource(avatars)
            .insert_resource(overrides)
            .add_systems(Update, super::hold_avatar_pose_overrides);
        app.update();

        let put = sl_to_bevy_vec(&Vector {
            x: 100.0,
            y: 50.0,
            z: 30.0,
        });
        let expected = Vec3::new(put.x, put.y - 0.9, put.z);
        let turned = sl_to_bevy_object_rotation(&Rotation {
            x: 0.0,
            y: 0.0,
            z: 1.0,
            s: 0.0,
        });
        let [standing, seated] = [anchors.first(), anchors.get(1)].map(|anchor| {
            anchor.and_then(|anchor| {
                let transform = app.world().get::<Transform>(*anchor)?;
                let interp = app.world().get::<AvatarInterp>(*anchor)?;
                Some((
                    transform.translation,
                    transform.rotation,
                    interp.rendered_translation,
                ))
            })
        });
        assert!(
            standing.is_some_and(|(translation, rotation, rendered)| {
                translation.abs_diff_eq(expected, 1.0e-4)
                    && rendered.abs_diff_eq(expected, 1.0e-4)
                    && rotation.abs_diff_eq(turned, 1.0e-5)
            }),
            "{standing:?} is not at {expected} turned {turned}"
        );
        assert_eq!(seated.map(|(translation, ..)| translation), Some(anchor_at));
    }
}
