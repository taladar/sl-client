//! The joint constraints a keyframe animation carries of its own: a foot held
//! on the ground, a hand held on a hip ([[viewer-avatar-keyframe-constraints]]).
//!
//! An `.anim` file can end in a list of constraints. Each names a **source**
//! point on one of the body's collision volumes, a **target** (the ground under
//! that point, or a point on another collision volume) and a chain of joints
//! above the source volume that bends to bring the two together, over a time
//! window with its own easing. This is the reference's
//! `LLKeyframeMotion::applyConstraints`:
//!
//! - a constraint **activates** when the animation's clock enters its window,
//!   and again every frame until it has fully eased in. A ground constraint
//!   looks for the ground then, and holds that point until it ends, so the foot
//!   stays where it was planted while the body moves over it;
//! - a **point** constraint brings the source onto the target; a **plane**
//!   constraint only moves it along the plane's normal, so a foot keeps the
//!   ground's height but may slide;
//! - the chain's middle joints are found by a small damped spring simulation
//!   that keeps the bones' lengths, eased from where it left them last frame,
//!   and the chain's joints are then turned to point along it;
//! - a target the chain cannot reach fades the constraint out;
//! - a constraint is skipped where a more recent animation of at least this
//!   one's priority owns one of its joints.
//!
//! The solved rotations replace the animation's own before the animations are
//! blended, so an animation easing in brings its constraint in with it.
//!
//! The GPU samples and blends the keyframes itself (`crate::gpu_avatars`) and
//! knows nothing of this. The pose pass lays the constrained joints over the
//! blended pose, and the difference reaches the GPU as corrections, as every
//! procedural adjuster's does. A joint keeps its constrained value after the
//! animation ends until another animation moves it, as any animated joint does
//! ([`AnimationPose::hold`]).
//!
//! Differences from the reference:
//!
//! - The bones' lengths are measured every frame, not once per skeleton change,
//!   so they are always those of the pose being solved.
//! - The pose a constraint starts from is this frame's blend with last frame's
//!   constrained joints, not all of last frame's final pose. The other
//!   adjusters (the head's gaze, the foot IK) do not feed back into it.
//! - A pelvis constraint moves the pelvis from its keyframed position rather
//!   than from last frame's, so one that is easing in does not creep ahead of
//!   its weight.
//! - The reference refuses an animation whose constraint names a volume the
//!   skeleton lacks or a joint the animation does not key. Ours plays it
//!   without that constraint.

use std::collections::{HashMap, HashSet};

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use sl_anim::{
    Constraint, ConstraintTargetType, ConstraintType, JointContribution, Motion, blend_joint,
};
use sl_client_bevy::{
    AnimationPose, BevySkeleton, JointOverrides, RegionHandle, ScreenMetrics, SkeletalDeformations,
    VolumeDeformations,
};
use sl_viewer_kit::coords::origin_shift_bevy;
use sl_viewer_world_api::ViewerCamera;

use crate::ground::GroundHit;
use crate::locomotion_ik::clamp_rescale;
use crate::look_at::smooth_interpolant;

/// The spring constant pulling a chain's joints to their bones' lengths
/// (`JOINT_LENGTH_K`).
const JOINT_LENGTH_K: f32 = 0.7;

/// How much of a joint's speed survives one step of the simulation.
const VELOCITY_DAMPING: f32 = 0.7;

/// The most simulation steps a frame takes (`MAX_ITERATIONS`), for an avatar
/// covering at least [`MAX_PIXEL_AREA`].
const MAX_ITERATIONS: u8 = 20;

/// The fewest simulation steps a frame takes (`MIN_ITERATIONS`), for an avatar
/// covering at most [`MIN_PIXEL_AREA`].
const MIN_ITERATIONS: u8 = 1;

/// The steps taken before a settled chain may stop early
/// (`MIN_ITERATION_COUNT`).
const MIN_ITERATION_COUNT: u8 = 2;

/// The screen area, in pixels, from which an avatar gets every step
/// (`MAX_PIXEL_AREA_CONSTRAINTS`).
const MAX_PIXEL_AREA: f32 = 80_000.0;

/// The screen area, in pixels, below which an avatar gets the fewest steps
/// (`MIN_PIXEL_AREA_CONSTRAINTS`).
const MIN_PIXEL_AREA: f32 = 1_000.0;

/// The squared acceleration below which a joint counts as settled
/// (`MIN_ACCELERATION_SQUARED`).
const MIN_ACCELERATION_SQUARED: f32 = 0.0005 * 0.0005;

/// The longest chain the reference has room for: its arrays hold
/// `MAX_CHAIN_LENGTH` (4) positions, the source point and three joints. A
/// longer one overruns them there and is left out here.
const MAX_CHAIN_LENGTH: usize = 3;

/// The half-life, in seconds, a constraint fades out over while its target is
/// out of the chain's reach.
const UNREACHABLE_HALF_LIFE: f32 = 0.1;

/// The half-life, in seconds, it comes back over.
const REACHABLE_HALF_LIFE: f32 = 0.3;

/// The shortest frame, in seconds, the fix-up distance is measured over.
const MIN_FIXUP_TIME: f32 = 0.02;

/// A constraint at least this strong is applied outright rather than blended.
const FULL_WEIGHT: f32 = 1.0 - f32::EPSILON;

/// The bounding radius, in metres, an avatar's screen area is measured with.
const AVATAR_RADIUS: f32 = 1.0;

/// The view an avatar's size on the screen is measured in.
#[derive(SystemParam)]
pub(crate) struct ScreenArea<'w, 's> {
    /// The world camera.
    camera: Query<'w, 's, (&'static GlobalTransform, &'static Projection), With<ViewerCamera>>,
    /// The window it draws into.
    windows: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
}

impl ScreenArea<'_, '_> {
    /// How many pixels an avatar at `place` covers (`getPixelArea`). Without a
    /// camera or a window, enough for a full solve.
    pub(crate) fn of_avatar(&self, place: Vec3) -> f32 {
        let (Ok((camera, Projection::Perspective(lens))), Ok(window)) =
            (self.camera.single(), self.windows.single())
        else {
            return MAX_PIXEL_AREA;
        };
        ScreenMetrics::new(window.height(), lens.fov)
            .pixel_area(AVATAR_RADIUS, camera.translation().distance(place))
    }
}

/// One animation an avatar is playing, as the constraint pass needs it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PlayingMotion<'a> {
    /// The decoded animation.
    pub(crate) motion: &'a Motion,
    /// Its activation stamp: higher is more recent, unique within an avatar.
    pub(crate) order: u64,
    /// Its ease-in/out weight this frame.
    pub(crate) weight: f32,
    /// How long it has been sampled for, in seconds, before looping.
    pub(crate) elapsed: f32,
}

/// The body a constraint bends and where it stands.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ConstrainedBody<'a> {
    /// The skeleton every joint index refers to.
    pub(crate) skeleton: &'a BevySkeleton,
    /// The shape's bone deformations.
    pub(crate) deform: &'a SkeletalDeformations,
    /// The shape's collision-volume displacements.
    pub(crate) volumes: &'a VolumeDeformations,
    /// The worn rigs' joint position overrides.
    pub(crate) overrides: &'a JointOverrides,
    /// The body root in the Bevy world.
    pub(crate) root: &'a GlobalTransform,
    /// The region the Bevy world's origin is in.
    pub(crate) origin: Option<RegionHandle>,
    /// The screen area the body covers, in pixels.
    pub(crate) pixel_area: f32,
    /// The frame's length, in seconds.
    pub(crate) dt: f32,
}

impl ConstrainedBody<'_> {
    /// The avatar-frame matrices of `targets` and everything above them under
    /// `pose`.
    fn world(&self, pose: &AnimationPose, targets: &[usize]) -> HashMap<usize, Mat4> {
        self.skeleton
            .deformed_world_chain(self.deform, self.volumes, self.overrides, pose, targets)
    }
}

/// The ground point a constraint holds its source to.
#[derive(Debug, Clone, Copy, PartialEq)]
struct HeldGround {
    /// The held point in the Bevy world, the target offset included.
    point: Vec3,
    /// The ground's normal there, in the Bevy world.
    normal: Vec3,
    /// The region the Bevy world's origin was in when the point was taken.
    origin: Option<RegionHandle>,
}

impl HeldGround {
    /// Follow the Bevy world's origin into the region it is in now, so the
    /// point stays where it was on the grid.
    fn rebase(&mut self, origin: Option<RegionHandle>) {
        if let (Some(previous), Some(current)) = (self.origin, origin)
            && previous != current
        {
            self.point = vsub(self.point, origin_shift_bevy(previous, current));
        }
        self.origin = origin;
    }
}

/// What one active constraint remembers between frames.
#[derive(Debug, Clone, PartialEq)]
struct ActiveConstraint {
    /// How far it is applied (`mWeight`): it fades while its target is out of
    /// reach.
    weight: f32,
    /// The ground it holds to; absent for a body target.
    ground: Option<HeldGround>,
    /// Where the simulation left the chain's middle joints, in the pelvis's
    /// frame.
    positions: Vec<Vec3>,
    /// How far, per second, the simulation moved them last frame
    /// (`mFixupDistanceRMS`): the further, the faster they follow the
    /// keyframes.
    fixup_rms: f32,
}

/// What an avatar's constraints remember between frames.
#[derive(Debug, Clone, Default)]
pub(crate) struct ConstraintMemory {
    /// The active constraints, by their animation's activation stamp and their
    /// place in its list.
    active: HashMap<(u64, usize), ActiveConstraint>,
    /// The constrained joints as last blended, held until another animation
    /// moves them.
    held: AnimationPose,
    /// The joints a constraint moved this frame.
    moved: HashSet<usize>,
}

impl ConstraintMemory {
    /// Whether there is nothing to remember.
    pub(crate) fn is_empty(&self) -> bool {
        self.active.is_empty() && self.held.is_empty()
    }

    /// Lay the constrained joints over `pose`.
    pub(crate) fn overlay(&self, pose: &mut AnimationPose) {
        pose.hold(&self.held);
    }

    /// Whether a constraint moved `joint` this frame.
    pub(crate) fn moves(&self, joint: usize) -> bool {
        self.moved.contains(&joint)
    }

    /// Apply the constraints of the animations an avatar plays, for
    /// [`overlay`](Self::overlay) to lay over its pose.
    ///
    /// `blended` is the pose the animations blend to without any constraint
    /// (the procedural idle motion may be folded in: only joints a constraint
    /// drives are replaced for the solve), and `ground` finds the ground at a
    /// point of the Bevy world.
    pub(crate) fn apply(
        &mut self,
        playing: &mut [PlayingMotion<'_>],
        blended: &AnimationPose,
        body: &ConstrainedBody<'_>,
        ground: &dyn Fn(Vec3) -> Option<GroundHit>,
    ) {
        self.moved.clear();
        let constrained = playing
            .iter()
            .any(|play| !play.motion.constraints.is_empty());
        if !constrained && self.is_empty() {
            return;
        }
        // The reference updates the most recently activated animation first.
        playing.sort_unstable_by_key(|play| core::cmp::Reverse(play.order));
        self.active
            .retain(|&(order, _index), _state| playing.iter().any(|play| play.order == order));
        let mut ambient = blended.clone();
        ambient.hold(&self.held);

        // The joints to blend again: the held ones, and whatever is moved below.
        let mut joints: HashSet<usize> = self
            .held
            .rotations()
            .map(|(joint, _rotation)| joint)
            .chain(self.held.positions().map(|(joint, _position)| joint))
            .collect();
        // Each motion's joints as its keyframes and constraints leave them.
        let mut states: Vec<(u64, AnimationPose)> = Vec::with_capacity(playing.len());
        let mut turned: HashSet<usize> = HashSet::new();
        let mut shifted: HashSet<usize> = HashSet::new();
        for (index, play) in playing.iter().enumerate() {
            let mut state = sampled_pose(play, body.skeleton);
            for (place, constraint) in play.motion.constraints.iter().enumerate() {
                let Some(chain) = Chain::resolve(constraint, body.skeleton, &state) else {
                    continue;
                };
                let more_recent = playing.get(..index).unwrap_or_default();
                let masked = play.weight >= FULL_WEIGHT
                    && chain
                        .joints
                        .iter()
                        .any(|&joint| owned_by(more_recent, joint, play, body.skeleton));
                let solver = Solver {
                    constraint,
                    chain: &chain,
                    body,
                    ambient: &ambient,
                    ground,
                    time: play.motion.playback_time(play.elapsed),
                    masked,
                };
                match solver.solve(&mut self.active, (play.order, place), &mut state) {
                    Moved::Nothing => {}
                    Moved::Rotations => turned.extend(chain.joints.iter().copied()),
                    Moved::Position => {
                        if let Some(&joint) = chain.joints.first() {
                            let _new = shifted.insert(joint);
                        }
                    }
                }
            }
            states.push((play.order, state));
        }
        joints.extend(turned.iter().copied());
        joints.extend(shifted.iter().copied());
        self.moved = turned.union(&shifted).copied().collect();
        self.held = reblend(
            &self.held,
            playing,
            &states,
            body.skeleton,
            &Touched {
                joints: &joints,
                turned: &turned,
                shifted: &shifted,
            },
        );
    }
}

/// The joints [`reblend`] looks at.
struct Touched<'a> {
    /// Every joint a constraint moved this frame or holds from an earlier one.
    joints: &'a HashSet<usize>,
    /// Those whose rotation a constraint set this frame.
    turned: &'a HashSet<usize>,
    /// Those whose position a constraint set this frame.
    shifted: &'a HashSet<usize>,
}

/// Blend the joints the constraints touch from the constrained `states`: a
/// channel a constraint set this frame takes the blend, one only other
/// animations drive is let go, and one nothing drives keeps its held value.
fn reblend(
    held: &AnimationPose,
    playing: &[PlayingMotion<'_>],
    states: &[(u64, AnimationPose)],
    skeleton: &BevySkeleton,
    touched: &Touched<'_>,
) -> AnimationPose {
    let mut out = AnimationPose::new();
    for &joint in touched.joints {
        let mut contributions: Vec<JointContribution> = playing
            .iter()
            .zip(states)
            .filter(|(play, _state)| play.weight > 0.0)
            .filter_map(|(play, (order, state))| {
                let rotation = state.rotation(joint);
                let position = state.position(joint);
                if rotation.is_none() && position.is_none() {
                    return None;
                }
                Some(JointContribution {
                    priority: joint_priority(play.motion, joint, skeleton)?,
                    order: *order,
                    weight: play.weight,
                    rotation: rotation.map(|rotation| rotation.to_array()),
                    position: position.map(|position| position.to_array()),
                })
            })
            .collect();
        let blend = blend_joint(&mut contributions);
        match blend.rotation {
            Some(rotation) if touched.turned.contains(&joint) => {
                out.set_rotation(joint, Quat::from_array(rotation));
            }
            Some(_unconstrained) => {}
            None => {
                if let Some(rotation) = held.rotation(joint) {
                    out.set_rotation(joint, rotation);
                }
            }
        }
        match blend.position {
            Some(position) if touched.shifted.contains(&joint) => {
                out.set_position(joint, Vec3::from_array(position));
            }
            Some(_unconstrained) => {}
            None => {
                if let Some(position) = held.position(joint) {
                    out.set_position(joint, position);
                }
            }
        }
    }
    out
}

/// The joints `play` keys, as its keyframes have them now.
fn sampled_pose(play: &PlayingMotion<'_>, skeleton: &BevySkeleton) -> AnimationPose {
    let mut pose = AnimationPose::new();
    for sampled in sl_client_bevy::sample_motion(play.motion, play.elapsed) {
        let Some(joint) = skeleton.find(sampled.name) else {
            continue;
        };
        if let Some(rotation) = sampled.rotation {
            pose.set_rotation(joint, rotation);
        }
        if let Some(position) = sampled.position {
            pose.set_position(joint, position);
        }
    }
    pose
}

/// The priority `motion` has on `joint`, or `None` if it does not key it.
fn joint_priority(motion: &Motion, joint: usize, skeleton: &BevySkeleton) -> Option<i32> {
    motion
        .joints
        .iter()
        .find(|track| skeleton.find(&track.name) == Some(joint))
        .map(|track| track.effective_priority(motion.base_priority))
}

/// Whether one of the `more_recent` animations turns `joint` at full weight
/// with at least the base priority of `play` (the reference's joint mask).
fn owned_by(
    more_recent: &[PlayingMotion<'_>],
    joint: usize,
    play: &PlayingMotion<'_>,
    skeleton: &BevySkeleton,
) -> bool {
    more_recent
        .iter()
        .filter(|other| other.weight >= FULL_WEIGHT)
        .flat_map(|other| {
            other
                .motion
                .joints
                .iter()
                .map(|track| (track, other.motion.base_priority))
        })
        .any(|(track, base)| {
            !track.rotation_keys.is_empty()
                && track.effective_priority(base) >= play.motion.base_priority.value()
                && skeleton.find(&track.name) == Some(joint)
        })
}

/// The joints and volumes one constraint works on.
#[derive(Debug, Clone, PartialEq)]
struct Chain {
    /// The collision volume the source point is on.
    source: usize,
    /// The collision volume the target point is on, for a body target.
    target: Option<usize>,
    /// The joints of the chain, from the source volume's bone up to the joint
    /// that stays put.
    joints: Vec<usize>,
    /// The pelvis, whose frame the middle joints are remembered in.
    pelvis: usize,
}

impl Chain {
    /// Look up what `constraint` names, or `None` if the skeleton lacks a
    /// volume, the chain runs off the top of it, or the animation's `state`
    /// leaves out one of the chain's joints.
    fn resolve(
        constraint: &Constraint,
        skeleton: &BevySkeleton,
        state: &AnimationPose,
    ) -> Option<Self> {
        let volume = |name: &str| {
            skeleton
                .find(name)
                .filter(|&index| skeleton.is_collision_volume(index))
        };
        let source = volume(&constraint.source_volume)?;
        let target = match constraint.target_type {
            ConstraintTargetType::Body => Some(volume(&constraint.target_volume)?),
            ConstraintTargetType::Ground => None,
            // A kind of target this module does not know.
            _ => return None,
        };
        let length = usize::from(constraint.chain_length);
        if length > MAX_CHAIN_LENGTH {
            return None;
        }
        let parent = |joint: usize| skeleton.parents().get(joint).copied().flatten();
        let joints: Vec<usize> = core::iter::successors(parent(source), |&joint| parent(joint))
            .take(length.saturating_add(1))
            .collect();
        let whole = joints.len() == length.saturating_add(1);
        let keyed = joints
            .iter()
            .all(|&joint| state.rotation(joint).is_some() || state.position(joint).is_some());
        (whole && keyed).then_some(Self {
            source,
            target,
            joints,
            pelvis: skeleton.find("mPelvis")?,
        })
    }

    /// Every index the solve reads a matrix of.
    fn targets(&self) -> Vec<usize> {
        let mut targets = vec![self.source, self.pelvis];
        targets.extend(self.target);
        targets
    }
}

/// What a constraint changed of its animation's joints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Moved {
    /// Nothing: it is outside its window, masked, or has no ground to hold to.
    Nothing,
    /// The rotation of every joint of its chain.
    Rotations,
    /// The position of the source volume's bone.
    Position,
}

/// One constraint's solve this frame.
struct Solver<'a> {
    /// The constraint.
    constraint: &'a Constraint,
    /// The joints and volumes it names.
    chain: &'a Chain,
    /// The body it bends.
    body: &'a ConstrainedBody<'a>,
    /// The pose the body is in before the solve.
    ambient: &'a AnimationPose,
    /// Finds the ground at a point of the Bevy world.
    ground: &'a dyn Fn(Vec3) -> Option<GroundHit>,
    /// The time within the animation, in seconds.
    time: f32,
    /// Whether a more recent animation owns one of the chain's joints.
    masked: bool,
}

impl Solver<'_> {
    /// Apply the constraint to its animation's joints in `state`, keeping what
    /// it remembers under `key` in `active` (`applyConstraint`).
    fn solve(
        &self,
        active: &mut HashMap<(u64, usize), ActiveConstraint>,
        key: (u64, usize),
        state: &mut AnimationPose,
    ) -> Moved {
        let constraint = self.constraint;
        if self.time < constraint.ease_in_start_time {
            return Moved::Nothing;
        }
        if self.time > constraint.ease_out_stop_time {
            let _ended = active.remove(&key);
            return Moved::Nothing;
        }
        if !active.contains_key(&key) || self.time < constraint.ease_in_stop_time {
            let fixup_rms = active.get(&key).map_or(0.0, |previous| previous.fixup_rms);
            let Some(started) = self.activate(fixup_rms) else {
                // No ground known here yet: look again next frame.
                let _ended = active.remove(&key);
                return Moved::Nothing;
            };
            let _previous = active.insert(key, started);
        }
        if self.masked {
            return Moved::Nothing;
        }
        let Some(memory) = active.get_mut(&key) else {
            return Moved::Nothing;
        };
        if let Some(ground) = memory.ground.as_mut() {
            ground.rebase(self.body.origin);
        }

        // The body with the chain as this animation's keyframes have it.
        let mut pose = self.ambient.clone();
        for &joint in &self.chain.joints {
            if let Some(rotation) = state.rotation(joint) {
                pose.set_rotation(joint, rotation);
            }
        }
        let is_shift = self.chain.joints.len() == 1;
        let keyed_position = self
            .chain
            .joints
            .first()
            .and_then(|&joint| Some((joint, state.position(joint)?)));
        if is_shift && let Some((joint, position)) = keyed_position {
            pose.set_position(joint, position);
        }
        let world = self.body.world(&pose, &self.chain.targets());
        let Some(source) = point_on(&world, self.chain.source, constraint.source_offset) else {
            return Moved::Nothing;
        };
        let Some(target) = self.target_point(memory, &world, source) else {
            return Moved::Nothing;
        };

        let bones = Bones::measure(&self.chain.joints, &world, source);
        let reachable = is_shift
            || self
                .chain
                .joints
                .last()
                .and_then(|&joint| position_of(&world, joint))
                .is_some_and(|top| {
                    top.distance_squared(target) * 0.95 <= bones.total * bones.total
                });
        let (goal, half_life) = if reachable {
            (1.0, REACHABLE_HALF_LIFE)
        } else {
            (0.0, UNREACHABLE_HALF_LIFE)
        };
        memory.weight += (goal - memory.weight) * smooth_interpolant(half_life, self.body.dt);
        let weight = memory.weight * ease(constraint, self.time);

        if is_shift {
            // A chain of no joints moves the source volume's own bone, which
            // in practice is the pelvis.
            let Some((joint, position)) = keyed_position else {
                return Moved::Nothing;
            };
            let parent = self
                .body
                .skeleton
                .parents()
                .get(joint)
                .copied()
                .flatten()
                .map_or(Quat::IDENTITY, |parent| rotation_of(&world, parent));
            let delta = parent
                .inverse()
                .mul_vec3(vscale(vsub(target, source), weight));
            state.set_position(joint, vadd(position, delta));
            return Moved::Position;
        }
        let points = self.simulate(memory, &bones, &world, (source, target, weight));
        self.turn_chain(&mut pose, state, &points, weight);
        Moved::Rotations
    }

    /// Start the constraint, or start it again, from the pose the body is in
    /// (`activateConstraint`). `None` when it needs the ground and none is
    /// known there.
    fn activate(&self, fixup_rms: f32) -> Option<ActiveConstraint> {
        let world = self.body.world(self.ambient, &self.chain.targets());
        let ground = match self.constraint.target_type {
            ConstraintTargetType::Body => None,
            ConstraintTargetType::Ground => {
                let source = point_on(&world, self.chain.source, self.constraint.source_offset)?;
                let hit = (self.ground)(self.body.root.transform_point(source))?;
                // The offset is in the grid's axes, Z up.
                let [x, y, z] = self.constraint.target_offset;
                Some(HeldGround {
                    point: vadd(hit.point, Vec3::new(x, z, -y)),
                    normal: hit.normal,
                    origin: self.body.origin,
                })
            }
            // `Chain::resolve` leaves out a target of any other kind.
            _ => return None,
        };
        let positions = middle(&self.chain.joints)
            .iter()
            .map(|&joint| {
                position_of(&world, joint).map_or(Vec3::ZERO, |position| {
                    to_pelvis(&world, self.chain.pelvis, position)
                })
            })
            .collect();
        Some(ActiveConstraint {
            weight: 1.0,
            ground,
            positions,
            fixup_rms,
        })
    }

    /// Where the source point should be, in the avatar's frame. A plane
    /// constraint keeps the source's place along the plane.
    fn target_point(
        &self,
        memory: &ActiveConstraint,
        world: &HashMap<usize, Mat4>,
        source: Vec3,
    ) -> Option<Vec3> {
        let to_body = self.body.root.affine().inverse();
        let target = match (memory.ground, self.chain.target) {
            (Some(ground), _) => to_body.transform_point3(ground.point),
            (None, Some(volume)) => point_on(world, volume, self.constraint.target_offset)?,
            (None, None) => return None,
        };
        if self.constraint.constraint_type != ConstraintType::Plane {
            return Some(target);
        }
        let normal = match (memory.ground, self.chain.target) {
            (Some(ground), _) => to_body.transform_vector3(ground.normal),
            (None, Some(volume)) => {
                let out = vsub(target, position_of(world, volume)?);
                if out.length_squared() > 0.0 {
                    out
                } else {
                    let [x, y, z] = self.constraint.source_offset;
                    rotation_of(world, self.chain.source).mul_vec3(Vec3::new(-x, -y, -z))
                }
            }
            (None, None) => Vec3::ZERO,
        }
        .normalize_or_zero();
        let along = vsub(target, source).dot(normal);
        Some(vadd(source, vscale(normal, along)))
    }

    /// Find where the chain's points go: the source eased onto its target by
    /// `weight`, the top joint where it is, and the joints between by the
    /// spring simulation, which `memory` carries to the next frame.
    fn simulate(
        &self,
        memory: &mut ActiveConstraint,
        bones: &Bones,
        world: &HashMap<usize, Mat4>,
        (source, target, weight): (Vec3, Vec3, f32),
    ) -> Vec<Vec3> {
        let shift = vsub(target, source);
        let half_life = 1.0 / clamp_rescale(memory.fixup_rms, 0.0, 0.5, 0.2, 8.0);
        let follow = smooth_interpolant(half_life, self.body.dt);
        let mut points = vec![source.lerp(target, weight)];
        for (offset, &joint) in middle(&self.chain.joints).iter().enumerate() {
            let keyed = position_of(world, joint).unwrap_or_default();
            // Shear the whole chain towards the target.
            let fraction = bones
                .lengths
                .get(offset.saturating_add(1))
                .map_or(0.0, |length| length / bones.sheared.max(f32::EPSILON));
            let sheared = vadd(keyed, vscale(shift, fraction));
            let left = memory.positions.get(offset).map_or(sheared, |&position| {
                from_pelvis(world, self.chain.pelvis, position)
            });
            points.push(left.lerp(sheared, follow));
        }
        points.extend(
            self.chain
                .joints
                .last()
                .and_then(|&joint| position_of(world, joint)),
        );

        relax(
            &mut points,
            &bones.lengths,
            iterations(self.body.pixel_area),
        );

        let settled: Vec<Vec3> = points
            .get(1..self.chain.joints.len().saturating_sub(1))
            .unwrap_or_default()
            .iter()
            .map(|&point| to_pelvis(world, self.chain.pelvis, point))
            .collect();
        if !settled.is_empty() && bones.total > 0.0 {
            let frame = self.body.dt.max(MIN_FIXUP_TIME);
            let (sum, count) = settled
                .iter()
                .zip(&memory.positions)
                .fold((0.0_f32, 0.0_f32), |(sum, count), (new, old)| {
                    (sum + new.distance_squared(*old) / frame, count + 1.0)
                });
            memory.fixup_rms = (sum / (bones.total * count.max(1.0))).sqrt();
        }
        memory.positions = settled;
        points
    }

    /// Turn the chain's joints, from the top down, so each points at the next
    /// of `points`, then give the source volume's bone the heading it had, and
    /// write the results, blended in by `weight`, into the animation's `state`.
    fn turn_chain(
        &self,
        pose: &mut AnimationPose,
        state: &mut AnimationPose,
        points: &[Vec3],
        weight: f32,
    ) {
        let chain = &self.chain.joints;
        let Some((&end, above)) = chain.split_first() else {
            return;
        };
        let targets = [self.chain.source];
        let world = self.body.world(pose, &targets);
        let end_heading = rotation_of(&world, end);
        // Each joint above the end, with the joint below it and the two points
        // it is to line up with.
        let links: Vec<(usize, usize, Vec3, Vec3)> = above
            .iter()
            .zip(chain)
            .zip(points.iter().skip(1).zip(points))
            .map(|((&joint, &below), (&at, &next))| (joint, below, at, next))
            .collect();
        for &(joint, below, at, next) in links.iter().rev() {
            let world = self.body.world(pose, &targets);
            let Some(place) = position_of(&world, joint) else {
                return;
            };
            // The lowest link is measured to the source point itself.
            let tip = if below == end {
                point_on(&world, self.chain.source, self.constraint.source_offset)
            } else {
                position_of(&world, below)
            };
            let Some(tip) = tip else {
                return;
            };
            let heading = rotation_of(&world, joint);
            let turn = crate::ik::shortest_arc(vsub(tip, place), vsub(next, at));
            let local = self.to_local(&world, joint, turn.mul_quat(heading));
            write_rotation(pose, state, joint, local, weight);
        }
        let world = self.body.world(pose, &targets);
        let local = self.to_local(&world, end, end_heading);
        write_rotation(pose, state, end, local, weight);
    }

    /// `heading` relative to the parent of `joint`.
    fn to_local(&self, world: &HashMap<usize, Mat4>, joint: usize, heading: Quat) -> Quat {
        self.body
            .skeleton
            .parents()
            .get(joint)
            .copied()
            .flatten()
            .map_or(heading, |parent| {
                rotation_of(world, parent).inverse().mul_quat(heading)
            })
            .normalize()
    }
}

/// Set `joint` to the solved `local` rotation in both the working `pose` and
/// the animation's `state`, blended from the state's own by `weight`.
fn write_rotation(
    pose: &mut AnimationPose,
    state: &mut AnimationPose,
    joint: usize,
    local: Quat,
    weight: f32,
) {
    let rotation = if weight >= FULL_WEIGHT {
        local
    } else {
        state
            .rotation(joint)
            .unwrap_or(Quat::IDENTITY)
            .lerp(local, weight.clamp(0.0, 1.0))
    };
    pose.set_rotation(joint, rotation);
    state.set_rotation(joint, rotation);
}

/// The lengths a chain keeps while it bends.
#[derive(Debug, Clone, PartialEq)]
struct Bones {
    /// From the source point to the second joint, then from each joint to the
    /// one above it (`mJointLengths`).
    lengths: Vec<f32>,
    /// Their sum, which a joint's share of the shear is taken of.
    sheared: f32,
    /// How far the chain can reach: the sum plus the distance from the source
    /// point to its bone (`mTotalLength`).
    total: f32,
}

impl Bones {
    /// Measure the chain of `joints` with its source point at `source`.
    fn measure(joints: &[usize], world: &HashMap<usize, Mat4>, source: Vec3) -> Self {
        let places: Vec<Vec3> = joints
            .iter()
            .filter_map(|&joint| position_of(world, joint))
            .collect();
        // The bone the source is on does not bend, so the chain runs from the
        // source point straight to the joint above it.
        let bends = places.get(1..).unwrap_or_default();
        let lengths: Vec<f32> = core::iter::once(source)
            .chain(bends.iter().copied())
            .zip(bends)
            .map(|(below, above)| below.distance(*above))
            .collect();
        let sheared: f32 = lengths.iter().sum();
        let tip = places.first().map_or(0.0, |bone| bone.distance(source));
        Self {
            lengths,
            sheared,
            total: sheared + tip,
        }
    }
}

/// The joints of a chain that are neither its source's bone nor its top.
fn middle(joints: &[usize]) -> &[usize] {
    joints
        .get(1..joints.len().saturating_sub(1))
        .unwrap_or_default()
}

/// How many simulation steps an avatar covering `pixel_area` gets.
fn iterations(pixel_area: f32) -> f32 {
    clamp_rescale(
        pixel_area,
        MAX_PIXEL_AREA,
        MIN_PIXEL_AREA,
        f32::from(MAX_ITERATIONS),
        f32::from(MIN_ITERATIONS),
    )
    .round()
}

/// Pull every point but the first and the last towards the `lengths` between
/// them, for at most `steps` steps.
fn relax(points: &mut [Vec3], lengths: &[f32], steps: f32) {
    let inner = points.len().saturating_sub(2);
    let mut velocities = vec![Vec3::ZERO; inner];
    for step in 0..MAX_ITERATIONS {
        if f32::from(step) >= steps {
            return;
        }
        let mut settled = true;
        for (index, velocity) in velocities.iter_mut().enumerate() {
            let here = index.saturating_add(1);
            let (Some(&below), Some(&point), Some(&above)) = (
                points.get(index),
                points.get(here),
                points.get(here.saturating_add(1)),
            ) else {
                return;
            };
            let (Some(&down), Some(&up)) = (lengths.get(index), lengths.get(here)) else {
                return;
            };
            let pull = |to: Vec3, length: f32| {
                vscale(
                    vsub(to, point),
                    (point.distance(to) - length) * JOINT_LENGTH_K,
                )
            };
            let acceleration = vadd(pull(below, down), pull(above, up));
            settled &= acceleration.length_squared() < MIN_ACCELERATION_SQUARED;
            *velocity = vscale(*velocity, VELOCITY_DAMPING);
            if let Some(slot) = points.get_mut(here) {
                *slot = vadd(point, vadd(*velocity, vscale(acceleration, 0.5)));
            }
            *velocity = vadd(*velocity, acceleration);
        }
        if step >= MIN_ITERATION_COUNT && settled {
            return;
        }
    }
}

/// How far `constraint` is eased in at `time`, which lies in its window. A ramp
/// of no length is a step.
fn ease(constraint: &Constraint, time: f32) -> f32 {
    let ramp = |start: f32, stop: f32, from: f32, to: f32, at_step: f32| {
        if stop > start {
            clamp_rescale(time, start, stop, from, to)
        } else {
            at_step
        }
    };
    let rising = ramp(
        constraint.ease_in_start_time,
        constraint.ease_in_stop_time,
        0.0,
        1.0,
        1.0,
    );
    let falling = ramp(
        constraint.ease_out_start_time,
        constraint.ease_out_stop_time,
        1.0,
        0.0,
        1.0,
    );
    rising.min(falling)
}

/// The point `offset` of the collision volume `volume`, in the avatar's frame.
/// The offset is in units of the volume's size (`getVolumePos`).
fn point_on(world: &HashMap<usize, Mat4>, volume: usize, offset: [f32; 3]) -> Option<Vec3> {
    world
        .get(&volume)
        .map(|matrix| matrix.transform_point3(Vec3::from_array(offset)))
}

/// Where `joint` is, in the avatar's frame.
fn position_of(world: &HashMap<usize, Mat4>, joint: usize) -> Option<Vec3> {
    world.get(&joint).map(|matrix| matrix.w_axis.truncate())
}

/// Which way `joint` is turned, in the avatar's frame; the identity for one the
/// recurrence has no matrix of (the root above the pelvis).
fn rotation_of(world: &HashMap<usize, Mat4>, joint: usize) -> Quat {
    world.get(&joint).map_or(Quat::IDENTITY, |matrix| {
        matrix.to_scale_rotation_translation().1
    })
}

/// `point` in the pelvis's frame.
fn to_pelvis(world: &HashMap<usize, Mat4>, pelvis: usize, point: Vec3) -> Vec3 {
    let place = position_of(world, pelvis).unwrap_or_default();
    rotation_of(world, pelvis)
        .inverse()
        .mul_vec3(vsub(point, place))
}

/// A point of the pelvis's frame back in the avatar's.
fn from_pelvis(world: &HashMap<usize, Mat4>, pelvis: usize, point: Vec3) -> Vec3 {
    let place = position_of(world, pelvis).unwrap_or_default();
    vadd(rotation_of(world, pelvis).mul_vec3(point), place)
}

/// Component-wise `a - b`, avoiding the glam operator the workspace's
/// `arithmetic_side_effects` lint trips on.
fn vsub(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x - b.x, a.y - b.y, a.z - b.z)
}

/// Component-wise `a + b`.
fn vadd(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x + b.x, a.y + b.y, a.z + b.z)
}

/// `v` scaled by `s`.
fn vscale(v: Vec3, s: f32) -> Vec3 {
    Vec3::new(v.x * s, v.y * s, v.z * s)
}

#[cfg(test)]
mod tests {
    use super::{ConstrainedBody, ConstraintMemory, PlayingMotion, ease, point_on};
    use crate::ground::GroundHit;
    use bevy::prelude::*;
    use pretty_assertions::assert_eq;
    use sl_anim::{
        Constraint, ConstraintTargetType, ConstraintType, HandPose, JointMotion, JointPriority,
        Motion, RotationKey,
    };
    use sl_client_bevy::{
        AnimationPose, BevySkeleton, JointOverrides, RegionHandle, SkeletalDeformations, Skeleton,
        VolumeDeformations,
    };

    /// A boxed error, so tests can use `?`.
    type TestError = Box<dyn core::error::Error>;

    /// The frame the tests step by, in seconds.
    const FRAME: f32 = 1.0 / 60.0;

    /// A pelvis with one leg, its foot's volume and one on the thigh.
    const LEG: &str = r#"<linden_skeleton num_bones="4" num_collision_volumes="2" version="2.0">
  <bone name="mPelvis" pos="0 0 1" rot="0 0 0" scale="1 1 1" pivot="0 0 1" end="0 0 0.1">
    <bone name="mHipLeft" pos="0 0.1 0" rot="0 0 0" scale="1 1 1" pivot="0 0.1 0" end="0 0 -0.5">
      <collision_volume name="L_UPPER_LEG" pos="0 0 -0.2" rot="0 0 0" scale="0.1 0.1 0.3" end="0 0 0"/>
      <bone name="mKneeLeft" pos="0 0 -0.5" rot="0 0 0" scale="1 1 1" pivot="0 0 -0.5" end="0 0 -0.4">
        <bone name="mAnkleLeft" pos="0 0 -0.4" rot="0 0 0" scale="1 1 1" pivot="0 0 -0.4" end="0.1 0 0">
          <collision_volume name="L_FOOT" pos="0.05 0 -0.05" rot="0 0 0" scale="0.1 0.05 0.05" end="0 0 0"/>
        </bone>
      </bone>
    </bone>
  </bone>
</linden_skeleton>"#;

    /// The test leg, with everything a solve needs beside it.
    struct Leg {
        /// The skeleton.
        skeleton: BevySkeleton,
        /// No shape.
        deform: SkeletalDeformations,
        /// No volume displacements.
        volumes: VolumeDeformations,
        /// No rigs.
        overrides: JointOverrides,
        /// Where the avatar stands.
        root: GlobalTransform,
        /// The region the world's origin is in.
        origin: Option<RegionHandle>,
    }

    impl Leg {
        /// The leg, standing with its root at height 20.
        fn new() -> Result<Self, TestError> {
            Ok(Self {
                skeleton: BevySkeleton::from_skeleton(&Skeleton::from_xml(LEG)?),
                deform: SkeletalDeformations::default(),
                volumes: VolumeDeformations::default(),
                overrides: JointOverrides::default(),
                root: root_at(Vec3::new(0.0, 20.0, 0.0)),
                origin: None,
            })
        }

        /// The body as a solve takes it.
        const fn body(&self) -> ConstrainedBody<'_> {
            ConstrainedBody {
                skeleton: &self.skeleton,
                deform: &self.deform,
                volumes: &self.volumes,
                overrides: &self.overrides,
                root: &self.root,
                origin: self.origin,
                pixel_area: super::MAX_PIXEL_AREA,
                dt: FRAME,
            }
        }

        /// The joint called `name`.
        fn joint(&self, name: &str) -> Result<usize, TestError> {
            Ok(self.skeleton.find(name).ok_or("no such joint")?)
        }

        /// Where the sole (the middle of the foot's volume) is in the Bevy
        /// world under `pose`.
        fn sole(&self, pose: &AnimationPose) -> Result<Vec3, TestError> {
            let foot = self.joint("L_FOOT")?;
            let world = self.body().world(pose, &[foot]);
            let local = point_on(&world, foot, [0.0; 3]).ok_or("no foot")?;
            Ok(self.root.transform_point(local))
        }

        /// Play `motions` (each with its weight, the first the most recent)
        /// at `time` and return the constrained pose.
        fn play(
            &self,
            memory: &mut ConstraintMemory,
            motions: &[(&Motion, f32)],
            time: f32,
            ground: &dyn Fn(Vec3) -> Option<GroundHit>,
        ) -> AnimationPose {
            let mut playing: Vec<PlayingMotion<'_>> = motions
                .iter()
                .zip((0..100_u64).rev())
                .map(|(&(motion, weight), order)| PlayingMotion {
                    motion,
                    order,
                    weight,
                    elapsed: time,
                })
                .collect();
            let mut pose = AnimationPose::new();
            for play in playing.iter().rev() {
                pose.hold(&super::sampled_pose(play, &self.skeleton));
            }
            memory.apply(&mut playing, &pose, &self.body(), ground);
            memory.overlay(&mut pose);
            pose
        }
    }

    /// An avatar root at `place` in the Bevy world, facing east.
    fn root_at(place: Vec3) -> GlobalTransform {
        GlobalTransform::from(
            Transform::from_translation(place)
                .with_rotation(Quat::from_rotation_x(-core::f32::consts::FRAC_PI_2)),
        )
    }

    /// Flat ground at `height`.
    fn flat(height: f32) -> impl Fn(Vec3) -> Option<GroundHit> {
        move |at| {
            Some(GroundHit {
                point: Vec3::new(at.x, height, at.z),
                normal: Vec3::Y,
            })
        }
    }

    /// A track holding `joint` at `rotation`, then turning to `later` over the
    /// animation's ten seconds.
    fn track(joint: &str, rotation: Quat, later: Quat) -> JointMotion {
        JointMotion {
            name: joint.to_owned(),
            priority: JointPriority::USE_MOTION,
            rotation_keys: vec![
                RotationKey {
                    time: 0.0,
                    rotation: rotation.to_array(),
                },
                RotationKey {
                    time: 10.0,
                    rotation: later.to_array(),
                },
            ],
            position_keys: Vec::new(),
        }
    }

    /// A ten-second animation of the leg bent by `bend` radians at the hip and
    /// twice that back at the knee, swinging on by `swing` radians.
    fn bent_leg(bend: f32, swing: f32, constraints: Vec<Constraint>) -> Motion {
        let thigh = Quat::from_rotation_y(-bend);
        let shin = Quat::from_rotation_y(2.0 * bend);
        Motion {
            base_priority: JointPriority::HIGH,
            duration: 10.0,
            emote_name: String::new(),
            loop_in_point: 0.0,
            loop_out_point: 10.0,
            loops: true,
            ease_in_duration: 0.0,
            ease_out_duration: 0.0,
            hand_pose: HandPose::RELAXED,
            joints: vec![
                track("mHipLeft", thigh, Quat::from_rotation_y(-bend - swing)),
                track("mKneeLeft", shin, shin),
                track("mAnkleLeft", Quat::IDENTITY, Quat::IDENTITY),
            ],
            constraints,
        }
    }

    /// The foot held to the ground through the knee and the hip, for the whole
    /// animation.
    fn planted(constraint_type: ConstraintType) -> Constraint {
        Constraint {
            chain_length: 2,
            constraint_type,
            source_volume: "L_FOOT".to_owned(),
            source_offset: [0.0; 3],
            target_type: ConstraintTargetType::Ground,
            target_volume: String::new(),
            target_offset: [0.0; 3],
            target_dir: [0.0; 3],
            ease_in_start_time: -1.0,
            ease_in_stop_time: 0.0,
            ease_out_start_time: 10.0,
            ease_out_stop_time: 10.0,
        }
    }

    /// Assert that `a` and `b` are within `within` of each other.
    #[track_caller]
    fn near(a: f32, b: f32, within: f32) {
        assert!((a - b).abs() <= within, "{a} is not within {within} of {b}");
    }

    /// A foot the keyframes hold above or below the ground is put on it, and
    /// stays at the one point while the keyframes swing the leg on.
    #[test]
    fn a_grounded_foot_is_held_where_it_was_planted() -> Result<(), TestError> {
        let leg = Leg::new()?;
        let motion = bent_leg(0.5, 0.3, vec![planted(ConstraintType::Point)]);
        let free = bent_leg(0.5, 0.3, Vec::new());
        for height in [20.1_f32, 20.22] {
            let ground = flat(height);
            let mut memory = ConstraintMemory::default();
            let first = leg.sole(&leg.play(&mut memory, &[(&motion, 1.0)], 0.0, &ground))?;
            let keyed = leg.sole(&leg.play(
                &mut ConstraintMemory::default(),
                &[(&free, 1.0)],
                0.0,
                &ground,
            ))?;
            near(first.y, height, 0.01);
            assert!(
                (keyed.y - height).abs() > 0.02,
                "the keyframes alone leave the foot at {keyed}, off {height}"
            );
            let mut last = first;
            for step in 1..=300_u16 {
                let time = f32::from(step) * FRAME;
                last = leg.sole(&leg.play(&mut memory, &[(&motion, 1.0)], time, &ground))?;
            }
            assert!(
                last.distance(Vec3::new(first.x, height, first.z)) < 0.02,
                "planted at {first}, now {last}"
            );
            let swung = leg.sole(&leg.play(
                &mut ConstraintMemory::default(),
                &[(&free, 1.0)],
                5.0,
                &ground,
            ))?;
            assert!(
                swung.distance(keyed) > 0.05,
                "the keyframes swing the foot from {keyed} to {swung}"
            );
        }
        Ok(())
    }

    /// A plane constraint keeps the foot on a slope but lets it slide along it.
    #[test]
    fn a_plane_constraint_holds_the_slope_and_lets_the_foot_slide() -> Result<(), TestError> {
        let leg = Leg::new()?;
        let motion = bent_leg(0.5, 0.3, vec![planted(ConstraintType::Plane)]);
        // Rising eastwards, one in five, from 20.1 under the root.
        let height = |x: f32| 20.1 + 0.2 * x;
        let ground = |at: Vec3| {
            Some(GroundHit {
                point: Vec3::new(at.x, height(at.x), at.z),
                normal: Vec3::new(-0.2, 1.0, 0.0).normalize(),
            })
        };
        let mut memory = ConstraintMemory::default();
        let first = leg.sole(&leg.play(&mut memory, &[(&motion, 1.0)], 0.0, &ground))?;
        near(first.y, height(first.x), 0.01);
        let mut last = first;
        for step in 1..=300_u16 {
            let time = f32::from(step) * FRAME;
            last = leg.sole(&leg.play(&mut memory, &[(&motion, 1.0)], time, &ground))?;
            near(last.y, height(last.x), 0.02);
        }
        assert!(
            (last.x - first.x).abs() > 0.05,
            "the foot slides with the keyframes: {first} to {last}"
        );
        Ok(())
    }

    /// The held point belongs to the ground: the avatar moving over it leaves
    /// the foot behind, and the scene's origin moving to a neighbour region
    /// does not.
    #[test]
    fn the_held_point_stays_on_the_grid() -> Result<(), TestError> {
        let mut leg = Leg::new()?;
        leg.origin = Some(RegionHandle::from_global(256_000, 256_000));
        let motion = bent_leg(0.5, 0.0, vec![planted(ConstraintType::Point)]);
        let ground = flat(20.15);
        let mut memory = ConstraintMemory::default();
        let first = leg.sole(&leg.play(&mut memory, &[(&motion, 1.0)], 0.0, &ground))?;
        leg.root = root_at(Vec3::new(0.05, 20.0, 0.0));
        let mut sole = first;
        for _frame in 0..60_u8 {
            sole = leg.sole(&leg.play(&mut memory, &[(&motion, 1.0)], 1.0, &ground))?;
        }
        near(sole.distance(first), 0.0, 0.02);
        // One region east: everything in the scene moves 256 m west.
        leg.origin = Some(RegionHandle::from_global(256_256, 256_000));
        leg.root = root_at(Vec3::new(0.05 - 256.0, 20.0, 0.0));
        let crossed = leg.sole(&leg.play(&mut memory, &[(&motion, 1.0)], 1.1, &ground))?;
        near(crossed.x + 256.0, sole.x, 0.02);
        Ok(())
    }

    /// The easing ramps up and down over the constraint's window, and the foot
    /// follows it.
    #[test]
    fn a_constraint_eases_in_and_out() -> Result<(), TestError> {
        let window = Constraint {
            ease_in_start_time: 1.0,
            ease_in_stop_time: 3.0,
            ease_out_start_time: 6.0,
            ease_out_stop_time: 8.0,
            ..planted(ConstraintType::Point)
        };
        near(ease(&window, 1.0), 0.0, 1e-6);
        near(ease(&window, 2.0), 0.5, 1e-6);
        near(ease(&window, 5.0), 1.0, 1e-6);
        near(ease(&window, 7.0), 0.5, 1e-6);
        near(ease(&window, 8.0), 0.0, 1e-6);
        near(ease(&planted(ConstraintType::Point), 0.0), 1.0, 1e-6);

        let leg = Leg::new()?;
        // Bent enough that the keyframes hold the foot 30 cm off the ground.
        let motion = bent_leg(0.9, 0.0, vec![window]);
        let ground = flat(20.1);
        let mut memory = ConstraintMemory::default();
        let mut heights = Vec::new();
        for time in [0.5_f32, 2.0, 5.0, 7.0, 9.0] {
            let sole = leg.sole(&leg.play(&mut memory, &[(&motion, 1.0)], time, &ground))?;
            heights.push(sole.y);
        }
        let &[before, rising, held, falling, after] = heights.as_slice() else {
            return Err("five heights".into());
        };
        // The foot gets its heading back after the shin has turned, as in the
        // reference, which takes the sole a centimetre off the held point.
        near(held, 20.1, 0.02);
        near(before, after, 1e-4);
        for (half, name) in [(rising, "easing in"), (falling, "easing out")] {
            assert!(
                half > held + 0.01 && half < before - 0.01,
                "{name}: {half} lies between {held} and {before}"
            );
        }
        Ok(())
    }

    /// A body target brings the source volume onto the target volume's point.
    #[test]
    fn a_body_target_brings_the_foot_to_the_thigh() -> Result<(), TestError> {
        let leg = Leg::new()?;
        let motion = bent_leg(
            1.1,
            0.0,
            vec![Constraint {
                chain_length: 1,
                target_type: ConstraintTargetType::Body,
                target_volume: "L_UPPER_LEG".to_owned(),
                // Level with the knee and a shin's length behind it.
                target_offset: [-4.0, 0.0, -1.0],
                ..planted(ConstraintType::Point)
            }],
        );
        let free = bent_leg(1.1, 0.0, Vec::new());
        let gap = |pose: &AnimationPose| -> Result<f32, TestError> {
            let (foot, thigh) = (leg.joint("L_FOOT")?, leg.joint("L_UPPER_LEG")?);
            let world = leg.body().world(pose, &[foot, thigh]);
            let foot = point_on(&world, foot, [0.0; 3]).ok_or("no foot")?;
            let thigh = point_on(&world, thigh, [-4.0, 0.0, -1.0]).ok_or("no thigh")?;
            Ok(foot.distance(thigh))
        };
        let none = |_at: Vec3| None;
        let mut memory = ConstraintMemory::default();
        let held = gap(&leg.play(&mut memory, &[(&motion, 1.0)], 0.0, &none))?;
        let loose = gap(&leg.play(
            &mut ConstraintMemory::default(),
            &[(&free, 1.0)],
            0.0,
            &none,
        ))?;
        // The knee points the shin at the target; the foot then keeps the
        // heading it had, which moves the sole a few centimetres off it.
        assert!(held < 0.12, "the foot is {held} m from its target");
        assert!(loose > 0.2, "the keyframes alone leave it at {loose} m");
        Ok(())
    }

    /// A target the leg cannot reach fades the constraint out, and ground that
    /// is not known yet leaves the keyframes alone.
    #[test]
    fn unreachable_or_unknown_ground_leaves_the_keyframes() -> Result<(), TestError> {
        let leg = Leg::new()?;
        let motion = bent_leg(0.5, 0.0, vec![planted(ConstraintType::Point)]);
        let keyed = leg.sole(&leg.play(
            &mut ConstraintMemory::default(),
            &[(&motion, 1.0)],
            0.0,
            &|_at| None,
        ))?;
        let free = bent_leg(0.5, 0.0, Vec::new());
        let expected = leg.sole(&leg.play(
            &mut ConstraintMemory::default(),
            &[(&free, 1.0)],
            0.0,
            &|_at| None,
        ))?;
        assert_eq!(keyed, expected);
        let far = flat(15.0);
        let mut memory = ConstraintMemory::default();
        let mut sole = keyed;
        for step in 0..180_u8 {
            let time = f32::from(step) * FRAME;
            sole = leg.sole(&leg.play(&mut memory, &[(&motion, 1.0)], time, &far))?;
        }
        near(sole.distance(expected), 0.0, 1e-3);
        Ok(())
    }

    /// A more recent animation of the same priority that owns the leg keeps the
    /// constraint from applying; one easing in, or of a lower priority, does
    /// not.
    #[test]
    fn a_more_recent_animation_owning_the_leg_masks_the_constraint() -> Result<(), TestError> {
        let leg = Leg::new()?;
        let motion = bent_leg(0.5, 0.0, vec![planted(ConstraintType::Point)]);
        let same = bent_leg(0.1, 0.0, Vec::new());
        let mut lower = bent_leg(0.1, 0.0, Vec::new());
        lower.base_priority = JointPriority::LOW;
        let ground = flat(20.15);
        let hip = leg.joint("mHipLeft")?;
        for (other, weight, moves) in [(&same, 1.0, false), (&same, 0.5, true), (&lower, 1.0, true)]
        {
            let mut memory = ConstraintMemory::default();
            let _pose = leg.play(
                &mut memory,
                &[(other, weight), (&motion, 1.0)],
                0.0,
                &ground,
            );
            assert_eq!(
                memory.moves(hip),
                moves,
                "priority {:?} at weight {weight}",
                other.base_priority
            );
        }
        Ok(())
    }

    /// The constrained leg stays as it was when the animation ends, until
    /// another animation moves it.
    #[test]
    fn the_leg_is_held_until_another_animation_moves_it() -> Result<(), TestError> {
        let leg = Leg::new()?;
        let motion = bent_leg(0.5, 0.0, vec![planted(ConstraintType::Point)]);
        let ground = flat(20.15);
        let mut memory = ConstraintMemory::default();
        let posed = leg.play(&mut memory, &[(&motion, 1.0)], 0.0, &ground);
        let ended = leg.play(&mut memory, &[], 0.1, &ground);
        let hip = leg.joint("mHipLeft")?;
        assert_eq!(ended.rotation(hip), posed.rotation(hip));
        assert!(!memory.moves(hip), "nothing constrains it any more");
        let free = bent_leg(0.1, 0.0, Vec::new());
        let moved = leg.play(&mut memory, &[(&free, 1.0)], 0.0, &ground);
        assert!(memory.is_empty(), "the other animation took the leg over");
        near(
            moved
                .rotation(hip)
                .ok_or("the hip is keyed")?
                .dot(Quat::from_rotation_y(-0.1))
                .abs(),
            1.0,
            1e-5,
        );
        Ok(())
    }

    /// A constraint whose volume the skeleton lacks, whose chain the animation
    /// does not key, or that is longer than the reference allows is left out.
    #[test]
    fn an_unresolvable_constraint_is_left_out() -> Result<(), TestError> {
        let leg = Leg::new()?;
        let planted = planted(ConstraintType::Point);
        for constraint in [
            Constraint {
                source_volume: "TAIL".to_owned(),
                ..planted.clone()
            },
            Constraint {
                source_volume: "mAnkleLeft".to_owned(),
                ..planted.clone()
            },
            // The pelvis is above the hip, and has no track.
            Constraint {
                chain_length: 3,
                ..planted.clone()
            },
            Constraint {
                chain_length: 4,
                ..planted
            },
        ] {
            let motion = bent_leg(0.5, 0.0, vec![constraint.clone()]);
            let mut memory = ConstraintMemory::default();
            let _pose = leg.play(&mut memory, &[(&motion, 1.0)], 0.0, &flat(20.15));
            assert!(memory.is_empty(), "{constraint:?}");
        }
        Ok(())
    }

    /// A chain of no joints moves the pelvis itself, taking the body along.
    #[test]
    fn a_pelvis_constraint_moves_the_pelvis() -> Result<(), TestError> {
        let xml = LEG.replace("L_UPPER_LEG", "R_UPPER_LEG").replace(
            r#"end="0 0 0.1">"#,
            r#"end="0 0 0.1">
    <collision_volume name="PELVIS" pos="0 0 0" rot="0 0 0" scale="0.1 0.1 0.1" end="0 0 0"/>"#,
        );
        let mut leg = Leg::new()?;
        leg.skeleton = BevySkeleton::from_skeleton(&Skeleton::from_xml(&xml)?);
        let mut motion = bent_leg(
            0.0,
            0.0,
            vec![Constraint {
                chain_length: 0,
                source_volume: "PELVIS".to_owned(),
                target_offset: [0.0, 0.0, 0.6],
                ..planted(ConstraintType::Plane)
            }],
        );
        let mut pelvis = track("mPelvis", Quat::IDENTITY, Quat::IDENTITY);
        pelvis.position_keys = vec![sl_anim::PositionKey {
            time: 0.0,
            position: [0.0; 3],
        }];
        motion.joints.push(pelvis);
        let mut memory = ConstraintMemory::default();
        let pose = leg.play(&mut memory, &[(&motion, 1.0)], 0.0, &flat(20.0));
        let joint = leg.joint("mPelvis")?;
        // The pelvis rests 1 m above the root, and is held 0.6 m above ground.
        near(pose.position(joint).ok_or("a position")?.z, -0.4, 1e-3);
        Ok(())
    }
}
