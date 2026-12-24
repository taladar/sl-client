//! What an avatar a parcel's allow or ban list keeps out meets at the
//! parcel's edge, and the ban line it is pushed
//! (`server-fake-grid-parcel-access-enforcement`).
//!
//! The lists themselves — read, replaced, the use flags a save switches — are
//! `parcel_edits`'. This module is what they *do*, from the side of
//! the avatar they are about, measured by `parcel-ban-enforcement` on OpenSim
//! and by `parcel-ban-line` and `ban-line-trigger` on aditi
//! (`book/src/gridspec/land.md` § At the parcel's edge, § The ban line); each
//! difference is a row of [`AccessPolicy`].
//!
//! - **Who is kept out** ([`refusal`]): OpenSim's `LandObject.IsBannedFromLand`
//!   and `IsRestrictedFromLand`. Never the parcel's owner, an estate manager or
//!   an administrator. A ban counts where the parcel uses its ban list and the
//!   avatar is on it; an allow list closes the parcel where it is used, to
//!   everybody not on it — the parcel's group let in beside it where the
//!   parcel says so. An entry past its expiry counts for nothing.
//! - **At the edge**: Second Life's wall, which [`crate::movement`] meets as a
//!   [`Fence`], and OpenSim's put-back, which `after_step` does
//!   ([`AccessEdge`]).
//! - **The ban line**: the parcel's ordinary record under a collision sequence
//!   id ([`Refusal::sequence_id`]), pushed over the event queue by the agent's
//!   camera on Second Life (`look`) and by its movement on OpenSim
//!   (`after_step`) ([`BanLineTrigger`]).
//!
//! Neither a parcel's payment nor its age restriction is enforced: the fake
//! grid's accounts hold both, as the live test avatars do.

use std::time::Instant;

use sl_proto::{ParcelAccessEntry, ParcelFlags, ParcelInfo, ParcelRequestResult};
use sl_types::key::{AgentKey, GroupKey, OwnerKey};
use sl_types::lsl::Vector;

use crate::driver::SimState;
use crate::imitates::{AccessEdge, AccessPolicy, BanLineTrigger, RefusalWords};
use crate::world::{AVATAR_CENTRE_ABOVE_GROUND_M, SceneFixtures};

/// The ban line's sequence id for an avatar not in the parcel's group
/// (`COLLISION_NOT_IN_GROUP_PARCEL_SEQ_ID`).
pub const NOT_IN_GROUP_SEQUENCE_ID: i32 = -20_000;

/// The ban line's sequence id for a banned avatar
/// (`COLLISION_BANNED_PARCEL_SEQ_ID`).
pub const BANNED_SEQUENCE_ID: i32 = -30_000;

/// The ban line's sequence id for an avatar not on the allow list
/// (`COLLISION_NOT_ON_LIST_PARCEL_SEQ_ID`).
pub const NOT_ON_LIST_SEQUENCE_ID: i32 = -40_000;

/// How far an avatar moves before OpenSim looks at the parcel under it again,
/// metres (`ScenePresence.MOVEMENT`, 0.25 squared).
const MOVEMENT_M: f32 = 0.5;

/// How far an avatar moves before OpenSim pushes it the nearest ban line
/// again, metres (`ScenePresence.SIGNIFICANT_MOVEMENT`, 16 squared).
const SIGNIFICANT_MOVEMENT_M: f32 = 4.0;

/// How far under the line's top OpenSim lifts an avatar over it rather than
/// putting it back, and how far over the top it lifts it, metres
/// (`EnforceBans`).
const LIFT_OVER_M: f32 = 4.0;

/// How far round the avatar OpenSim looks for a parcel to push the ban line
/// of, metres, and how far apart the points it looks at are
/// (`ParcelsNearPoint`).
const NEAR_REACH_M: i8 = 8;

/// The step of [`NEAR_REACH_M`]'s points, metres.
const NEAR_STEP_M: usize = 4;

/// How high over the avatar's centre the camera stands before the viewer has
/// said where it is, metres: its eyes.
const EYES_ABOVE_CENTRE_M: f32 = 0.8;

/// How far apart the points of a parcel's column the camera test samples
/// are, metres.
const SAMPLE_M: f32 = 1.0;

/// The edge of one parcel cell, metres.
const CELL_M: f32 = 4.0;

/// The cells along a region's edge.
const CELLS: usize = 64;

/// The width of a region, metres.
const REGION_M: f32 = 256.0;

/// How far in from the region's edge OpenSim puts an avatar it has nowhere
/// else to put, metres (`GetNearestRegionEdgePosition`).
const EDGE_IN_M: f32 = 0.5;

/// Why a parcel keeps an avatar out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// It is on the parcel's ban list.
    Banned,
    /// It is not on the parcel's allow list.
    NotOnList,
    /// It is not on the allow list and not in the group the parcel lets in
    /// beside it — told apart on Second Life only
    /// ([`AccessPolicy::group_line`]).
    NotInGroup,
}

impl Refusal {
    /// The sequence id of the ban line pushed for it.
    #[must_use]
    pub const fn sequence_id(self) -> i32 {
        match self {
            Self::Banned => BANNED_SEQUENCE_ID,
            Self::NotOnList => NOT_ON_LIST_SEQUENCE_ID,
            Self::NotInGroup => NOT_IN_GROUP_SEQUENCE_ID,
        }
    }

    /// What the avatar is told, in the grid's words.
    #[must_use]
    pub const fn words(self, words: RefusalWords) -> &'static str {
        match (words, self) {
            (RefusalWords::Named, Self::Banned) => "NOTIFY: Cannot enter parcel: banned",
            (RefusalWords::Named, Self::NotOnList) => {
                "NOTIFY: Cannot enter parcel: not on access list"
            }
            (RefusalWords::Named, Self::NotInGroup) => {
                "NOTIFY: Cannot enter parcel: not a group member"
            }
            (RefusalWords::Plain, Self::Banned) => "You are banned from parcel",
            (RefusalWords::Plain, Self::NotOnList | Self::NotInGroup) => {
                "You do not have access to the parcel"
            }
        }
    }

    /// How far above the ground the line reaches, metres.
    #[must_use]
    pub fn height_m(self, policy: &AccessPolicy) -> f32 {
        f32::from(match self {
            Self::Banned => policy.ban_height_m,
            Self::NotOnList | Self::NotInGroup => policy.list_height_m,
        })
    }
}

/// Who wants to come in, as [`refusal`] asks after it.
pub struct Visitor<'groups> {
    /// The agent.
    pub agent: AgentKey,
    /// Whether no parcel keeps it out: an estate manager or an administrator
    /// (OpenSim's `IsEstateManagerOrOwner` and `IsAdministrator`).
    pub exempt: bool,
    /// Whether it is a member of a group.
    pub member_of: &'groups dyn Fn(GroupKey) -> bool,
}

impl core::fmt::Debug for Visitor<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Visitor")
            .field("agent", &self.agent)
            .field("exempt", &self.exempt)
            .finish_non_exhaustive()
    }
}

/// Whether `agent` is on `entries` with an entry that has not run out by the
/// Unix time `now`.
fn listed(entries: &[ParcelAccessEntry], agent: AgentKey, now: i64) -> bool {
    entries
        .iter()
        .any(|entry| entry.id == agent.uuid() && (entry.time == 0 || i64::from(entry.time) > now))
}

/// Why `parcel`, with its ban list `ban` and allow list `access`, keeps
/// `visitor` out at the Unix time `now`, if it does; `group_line` tells the
/// group's refusal apart.
#[must_use]
pub fn refusal(
    parcel: &ParcelInfo,
    (ban, access): (&[ParcelAccessEntry], &[ParcelAccessEntry]),
    visitor: &Visitor<'_>,
    now: i64,
    group_line: bool,
) -> Option<Refusal> {
    if visitor.exempt || parcel.owner == OwnerKey::Agent(visitor.agent) {
        return None;
    }
    let flags = parcel.flags();
    if flags.contains(ParcelFlags::USE_BAN_LIST) && listed(ban, visitor.agent, now) {
        return Some(Refusal::Banned);
    }
    if !flags.contains(ParcelFlags::USE_ACCESS_LIST) || listed(access, visitor.agent, now) {
        return None;
    }
    let group = parcel
        .group
        .filter(|_group| flags.contains(ParcelFlags::USE_ACCESS_GROUP));
    match group {
        Some(group) if (visitor.member_of)(group) => None,
        Some(_group) if group_line => Some(Refusal::NotInGroup),
        _other => Some(Refusal::NotOnList),
    }
}

/// Why the parcel at (`x`, `y`) of `world` keeps `visitor` out, with the
/// parcel.
fn refusal_at<'world>(
    world: &'world SceneFixtures,
    (x, y): (f32, f32),
    visitor: &Visitor<'_>,
    now: i64,
    group_line: bool,
) -> Option<(&'world ParcelInfo, Refusal)> {
    let parcel = world.parcel_at(x, y)?;
    refusal_of(world, parcel, visitor, now, group_line).map(|why| (parcel, why))
}

/// Why `parcel` of `world` keeps `visitor` out.
fn refusal_of(
    world: &SceneFixtures,
    parcel: &ParcelInfo,
    visitor: &Visitor<'_>,
    now: i64,
    group_line: bool,
) -> Option<Refusal> {
    let lists = (
        world.access_list(parcel.local_id, sl_proto::ParcelAccessScope::Ban),
        world.access_list(parcel.local_id, sl_proto::ParcelAccessScope::Access),
    );
    refusal(parcel, lists, visitor, now, group_line)
}

/// Whether the 64 × 64 cell bitmap `bitmap` covers the cell (`column`,
/// `row`).
fn covers_cell(bitmap: &[u8], column: usize, row: usize) -> bool {
    if column >= CELLS || row >= CELLS {
        return false;
    }
    let bit = row.saturating_mul(CELLS).saturating_add(column);
    bitmap
        .get(bit / 8)
        .is_some_and(|byte| byte & (1_u8 << (bit % 8)) != 0)
}

/// The cell a region coordinate falls in, if it is in the region.
fn cell_of(metres: f32) -> Option<usize> {
    if !(0.0..REGION_M).contains(&metres) {
        return None;
    }
    // In range, so the cast keeps the value.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::as_conversions,
        reason = "a non-negative coordinate below the region's width, floored to its cell"
    )]
    let cell = (metres / CELL_M) as usize;
    Some(cell)
}

/// Whether the bitmap `bitmap` covers the region point (`x`, `y`).
fn covers(bitmap: &[u8], x: f32, y: f32) -> bool {
    match (cell_of(x), cell_of(y)) {
        (Some(column), Some(row)) => covers_cell(bitmap, column, row),
        _outside => false,
    }
}

/// The metres of a cell index.
fn metres_of(cell: usize) -> f32 {
    f32::from(u16::try_from(cell).unwrap_or(u16::MAX)) * CELL_M
}

/// A parcel's column a walking or flying avatar may not enter: Second Life's
/// wall ([`AccessEdge::Wall`]), which [`crate::movement`] stops the avatar
/// at.
#[derive(Debug, Clone, PartialEq)]
pub struct Fence {
    /// The cells it stands on: the parcel's bitmap.
    pub bitmap: Vec<u8>,
    /// How far above the ground it reaches, metres.
    pub height_m: f32,
    /// How fast it lifts a flying avatar pressed against it, metres a
    /// second; [`None`] for a fence that lifts nobody.
    pub lift_m_per_s: Option<f32>,
    /// Why it keeps the avatar out.
    pub refusal: Refusal,
}

impl Fence {
    /// Whether a move from `from` to `to` over ground of height `ground` at
    /// `to` comes in through the fence: from outside its cells into them,
    /// under its top.
    #[must_use]
    pub fn stops(&self, from: &Vector, to: &Vector, ground: f32) -> bool {
        covers(&self.bitmap, to.x, to.y)
            && !covers(&self.bitmap, from.x, from.y)
            && to.z < ground + self.height_m
    }
}

/// One session's watch over the parcels its avatar moves among: OpenSim's
/// `ScenePresence` positions and `forcedPosition` set, and Second Life's
/// camera clock.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AccessWatch {
    /// Where the avatar was the last time it was looked at
    /// (`posLastMove`).
    last_move: Option<Vector>,
    /// Where it was the last time it was pushed the nearest ban line
    /// (`posLastSignificantMove`).
    last_significant: Option<Vector>,
    /// Where it last stood somewhere it was allowed
    /// (`lastKnownAllowedPosition`).
    last_allowed: Option<Vector>,
    /// Where the last tick left it.
    last_tick: Option<Vector>,
    /// The parcel it stood on the last time it was looked at, so that coming
    /// onto another is a look of its own, as OpenSim's
    /// `EventManagerOnAvatarEnteringNewParcel` looks.
    last_parcel: Option<sl_proto::RegionLocalParcelId>,
    /// Whether it was put back the last time it was looked at, so it is not
    /// alerted again until it has stood somewhere allowed (`forcedPosition`).
    forced: bool,
    /// Whether it was against a fence the last tick, so it is alerted once
    /// a contact.
    against_fence: bool,
    /// When the camera is next looked at.
    next_look: Option<Instant>,
}

/// The visitor the session `state`'s agent is.
const fn visitor_of(state: &SimState) -> (AgentKey, bool) {
    (
        state.avatar.agent_id,
        state.policy.estate_manager || state.god_mode.rights >= crate::god_powers::GOD_LEVEL_FLOOR,
    )
}

/// Runs `f` with the session `state`'s agent as a [`Visitor`].
fn as_visitor<R>(state: &SimState, f: impl FnOnce(&Visitor<'_>) -> R) -> R {
    let (agent, exempt) = visitor_of(state);
    let member_of = |group: GroupKey| state.groups.is_member(group);
    f(&Visitor {
        agent,
        exempt,
        member_of: &member_of,
    })
}

/// The fences round the avatar of `state`: every parcel of its region that
/// keeps it out, on a grid that walls them ([`AccessEdge::Wall`]); none on
/// one that does not.
pub(crate) fn fences(state: &SimState) -> Vec<Fence> {
    let policy = state.parcel_policy.access;
    let AccessEdge::Wall { lift_m_per_s } = policy.edge else {
        return Vec::new();
    };
    as_visitor(state, |visitor| {
        let world = state.world.lock();
        let now = i64::from(world.wall.unix_seconds_i32());
        world
            .parcels
            .iter()
            .filter_map(|parcel| {
                let refusal = refusal_of(&world, parcel, visitor, now, policy.group_line)?;
                Some(Fence {
                    bitmap: parcel.bitmap.clone(),
                    height_m: refusal.height_m(&policy),
                    // A ban's line reaches out of reach; only an allow list
                    // was seen to lift an avatar over it.
                    lift_m_per_s: (refusal != Refusal::Banned).then_some(f32::from(lift_m_per_s)),
                    refusal,
                })
            })
            .collect()
    })
}

/// Tells the agent of `state` it may not enter where a tick stopped its
/// avatar at a fence for `fenced`, once each time it comes up against one.
pub(crate) fn met_fence(state: &mut SimState, fenced: Option<Refusal>, now: Instant) {
    let Some(refusal) = fenced else {
        state.access.against_fence = false;
        return;
    };
    if core::mem::replace(&mut state.access.against_fence, true) {
        return;
    }
    tell(state, refusal, now);
}

/// Alerts the agent of `state` that `refusal` keeps it out.
fn tell(state: &mut SimState, refusal: Refusal, now: Instant) {
    let text = refusal.words(state.parcel_policy.access.refusal);
    if let Err(error) = state.sim.send_alert_message(text, &[], &[], now) {
        tracing::warn!("telling an avatar it may not enter a parcel failed: {error}");
    }
}

/// Pushes the agent of `state` the ban line of `parcel` for `refusal`.
fn push_line(state: &mut SimState, parcel: &ParcelInfo, refusal: Refusal) {
    let mut record = parcel.clone();
    record.sequence_id = refusal.sequence_id();
    record.snap_selection = false;
    record.request_result = ParcelRequestResult::Single;
    state.sim.enqueue_parcel_properties(&record);
}

/// The squared distance between two points.
fn distance_squared(a: &Vector, b: &Vector) -> f32 {
    let (dx, dy, dz) = (a.x - b.x, a.y - b.y, a.z - b.z);
    dx.mul_add(dx, dy.mul_add(dy, dz * dz))
}

/// Looks at the avatar of `state` after a tick left it at `at` going at
/// `velocity`, as OpenSim's `CheckForSignificantMovement` does: pushes the
/// nearest ban line on a grid that pushes it by movement, and — wherever the
/// avatar stands on a parcel that keeps it out, under its line — alerts it
/// and says where it is to be put back, which the caller does once it has
/// told the region where the tick left it.
///
/// OpenSim looks once the avatar has moved half a metre, and when it comes
/// onto another parcel; the fake grid also looks at every tick that moves the
/// avatar while it stands where it may not, so that no update ever shows it
/// there. An avatar that does not move is not looked at, so one banned where
/// it stands is left alone until it moves.
pub(crate) fn after_step(
    state: &mut SimState,
    at: &Vector,
    velocity: &Vector,
    now: Instant,
) -> Option<Vector> {
    let here = state
        .world
        .lock()
        .parcel_at(at.x, at.y)
        .map(|parcel| parcel.local_id);
    let ticked = state.access.last_tick.as_ref() != Some(at);
    state.access.last_tick = Some(at.clone());
    let Some(last_move) = state.access.last_move.clone() else {
        // An arrival: where it stands is allowed until it moves.
        state.access.last_move = Some(at.clone());
        state.access.last_significant = Some(at.clone());
        state.access.last_allowed = Some(at.clone());
        state.access.last_parcel = here;
        return None;
    };
    let policy = state.parcel_policy.access;
    if state
        .access
        .last_significant
        .as_ref()
        .is_none_or(|last| distance_squared(at, last) > SIGNIFICANT_MOVEMENT_M.powi(2))
    {
        state.access.last_significant = Some(at.clone());
        if policy.ban_lines == BanLineTrigger::Movement {
            nearest_line(state, at);
        }
    }
    let crossed = state.access.last_parcel != here;
    let moved = crossed || distance_squared(at, &last_move) > MOVEMENT_M.powi(2);
    if !moved && !ticked {
        return None;
    }
    let (refused, put) = as_visitor(state, |visitor| {
        let decide = |world: &SceneFixtures| {
            let now = i64::from(world.wall.unix_seconds_i32());
            let Some((parcel, refusal)) =
                refusal_at(world, (at.x, at.y), visitor, now, policy.group_line)
            else {
                return (None, None);
            };
            let ground = world.edits.ground(&state.terrain);
            let top = ground.height_at(at.x, at.y) + refusal.height_m(&policy);
            if at.z > top {
                return (None, None);
            }
            let put = if policy.edge == AccessEdge::PutBack && at.z - top > -LIFT_OVER_M {
                Vector {
                    x: at.x,
                    y: at.y,
                    z: top + LIFT_OVER_M,
                }
            } else {
                let last_allowed = state.access.last_allowed.clone();
                match &last_allowed {
                    Some(last) if !parcel.contains_point(last.x, last.y) => last.clone(),
                    _on_the_parcel => nearest_allowed(
                        world,
                        at,
                        velocity,
                        last_allowed.as_ref(),
                        &|other| {
                            refusal_of(world, other, visitor, now, policy.group_line).is_some()
                        },
                        &|x, y| ground.height_at(x, y),
                    ),
                }
            };
            (Some(refusal), Some(put))
        };
        decide(&state.world.lock())
    });
    if moved {
        state.access.last_move = Some(at.clone());
        state.access.last_parcel = here;
    }
    let Some(refusal) = refused else {
        if moved {
            state.access.forced = false;
            state.access.last_allowed = Some(at.clone());
        }
        return None;
    };
    if !state.access.forced {
        tell(state, refusal, now);
    }
    put
}

/// Puts the avatar of `state` at `position`, its motion stopped, as OpenSim's
/// `ForceAvatarToPosition` does, and looks at where it was put: OpenSim's
/// movement handler finds the avatar on another parcel than the one it
/// looked at and has it enter that one (`EventManagerOnAvatarEnteringNewParcel`),
/// whose own look finds it allowed there and forgets it was put back — which
/// is why an avatar that keeps flying at the line is alerted at every
/// entry.
pub(crate) fn put_back(state: &mut SimState, position: &Vector, now: Instant) {
    let still = Vector {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };
    if let Err(error) = crate::teleport::place(state, position, Some(&still), None, now) {
        tracing::warn!("putting an avatar back off a parcel failed: {error}");
    }
    let policy = state.parcel_policy.access;
    let (parcel, refused) = as_visitor(state, |visitor| {
        let decide = |world: &SceneFixtures| {
            let unix = i64::from(world.wall.unix_seconds_i32());
            let parcel = world
                .parcel_at(position.x, position.y)
                .map(|parcel| parcel.local_id);
            let ground = world.edits.ground(&state.terrain);
            let refused = refusal_at(
                world,
                (position.x, position.y),
                visitor,
                unix,
                policy.group_line,
            )
            .is_some_and(|(_parcel, refusal)| {
                position.z <= ground.height_at(position.x, position.y) + refusal.height_m(&policy)
            });
            (parcel, refused)
        };
        decide(&state.world.lock())
    });
    state.access.forced = refused;
    state.access.last_allowed = Some(position.clone());
    if !refused {
        state.access.last_parcel = parcel;
    }
}

/// Pushes the agent of `state`, at `at`, the ban line of the first parcel
/// near it that keeps it out (OpenSim's `SendOutNearestBanLine`, which reads
/// the ban before the allow list).
fn nearest_line(state: &mut SimState, at: &Vector) {
    let policy = state.parcel_policy.access;
    let found = as_visitor(state, |visitor| {
        let decide = |world: &SceneFixtures| {
            let now = i64::from(world.wall.unix_seconds_i32());
            let mut looked: Vec<sl_proto::RegionLocalParcelId> = Vec::new();
            for dx in (-NEAR_REACH_M..=NEAR_REACH_M).step_by(NEAR_STEP_M) {
                for dy in (-NEAR_REACH_M..=NEAR_REACH_M).step_by(NEAR_STEP_M) {
                    let (x, y) = (at.x + f32::from(dx), at.y + f32::from(dy));
                    let Some(parcel) = world.parcel_at(x, y) else {
                        continue;
                    };
                    if looked.contains(&parcel.local_id) {
                        continue;
                    }
                    looked.push(parcel.local_id);
                    if let Some(refusal) =
                        refusal_of(world, parcel, visitor, now, policy.group_line)
                    {
                        return Some((parcel.clone(), refusal));
                    }
                }
            }
            None
        };
        decide(&state.world.lock())
    });
    if let Some((parcel, refusal)) = found {
        push_line(state, &parcel, refusal);
    }
}

/// Looks through the camera of the agent of `state` on a grid that pushes
/// ban lines by it ([`BanLineTrigger::Camera`]): once a period, the ban line
/// of every parcel keeping the agent out whose column the camera sees from
/// close by.
pub(crate) fn look(state: &mut SimState, now: Instant) {
    let policy = state.parcel_policy.access;
    let BanLineTrigger::Camera {
        period,
        reach_m,
        half_angle_deg,
    } = policy.ban_lines
    else {
        return;
    };
    match state.access.next_look {
        Some(next) if now < next => return,
        Some(_due) => {}
        // The first look a period after the arrival.
        None => {
            state.access.next_look = now.checked_add(period);
            return;
        }
    }
    state.access.next_look = now.checked_add(period);
    let (eye, axis) = camera_of(state);
    let lines = as_visitor(state, |visitor| {
        let world = state.world.lock();
        let now = i64::from(world.wall.unix_seconds_i32());
        let ground = world.edits.ground(&state.terrain);
        let view = View {
            eye: &eye,
            axis: &axis,
            reach_m: f32::from(reach_m),
            half_angle_deg: f32::from(half_angle_deg),
        };
        world
            .parcels
            .iter()
            .filter_map(|parcel| {
                let refusal = refusal_of(&world, parcel, visitor, now, policy.group_line)?;
                let height = refusal.height_m(&policy);
                view.sees(&parcel.bitmap, height, &|x, y| ground.height_at(x, y))
                    .then(|| (parcel.clone(), refusal))
            })
            .collect::<Vec<_>>()
    });
    for (parcel, refusal) in lines {
        push_line(state, &parcel, refusal);
    }
}

/// Where the agent of `state`'s camera is and the way it looks: what its
/// viewer last said, or before that its avatar's eyes, looking the way the
/// avatar faces.
fn camera_of(state: &SimState) -> (Vector, Vector) {
    if let Some(camera) = state.motion.camera() {
        return (camera.center.clone(), camera.at_axis.clone());
    }
    let placement = state.sim.arrival_position();
    let at = &placement.position;
    let look = &placement.look_at;
    (
        Vector {
            x: at.x(),
            y: at.y(),
            z: at.z() + EYES_ABOVE_CENTRE_M,
        },
        Vector {
            x: look.x,
            y: look.y,
            z: look.z,
        },
    )
}

/// A camera, as the ban-line test needs it.
#[derive(Debug, Clone, Copy)]
pub struct View<'camera> {
    /// Where it is.
    pub eye: &'camera Vector,
    /// The way it looks.
    pub axis: &'camera Vector,
    /// How close a column has to come, metres.
    pub reach_m: f32,
    /// How far off the axis it may lie, degrees.
    pub half_angle_deg: f32,
}

impl View<'_> {
    /// Whether the camera sees the column of the parcel with bitmap
    /// `bitmap` — from the ground (`ground`) to `height_m` above it — within
    /// its reach and its half-angle, sampled every metre.
    #[must_use]
    pub fn sees(&self, bitmap: &[u8], height_m: f32, ground: &dyn Fn(f32, f32) -> f32) -> bool {
        let length = distance_squared(
            self.axis,
            &Vector {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
        )
        .sqrt();
        if length <= f32::EPSILON {
            return false;
        }
        let cos_limit = self.half_angle_deg.to_radians().cos();
        let eye = self.eye;
        for row in 0..CELLS {
            for column in 0..CELLS {
                if !covers_cell(bitmap, column, row) {
                    continue;
                }
                let (west, south) = (metres_of(column), metres_of(row));
                let dx = (west - eye.x).max(eye.x - (west + CELL_M)).max(0.0);
                let dy = (south - eye.y).max(eye.y - (south + CELL_M)).max(0.0);
                if dx.hypot(dy) >= self.reach_m {
                    continue;
                }
                if self.sees_cell((west, south), height_m, ground, length, cos_limit) {
                    return true;
                }
            }
        }
        false
    }

    /// [`sees`](Self::sees) for one cell, whose south-west corner is
    /// (`west`, `south`).
    fn sees_cell(
        &self,
        (west, south): (f32, f32),
        height_m: f32,
        ground: &dyn Fn(f32, f32) -> f32,
        length: f32,
        cos_limit: f32,
    ) -> bool {
        let eye = self.eye;
        let steps = 4_u8;
        for along in 0..=steps {
            for across in 0..=steps {
                let x = west + f32::from(along) * SAMPLE_M;
                let y = south + f32::from(across) * SAMPLE_M;
                let floor = ground(x.min(REGION_M - 0.01), y.min(REGION_M - 0.01));
                let low = floor.max(eye.z - self.reach_m);
                let high = (floor + height_m).min(eye.z + self.reach_m);
                let mut z = low;
                while z <= high {
                    let point = Vector { x, y, z };
                    let apart = distance_squared(&point, eye).sqrt();
                    if apart < self.reach_m {
                        if apart <= f32::EPSILON {
                            return true;
                        }
                        let dot = (point.x - eye.x).mul_add(
                            self.axis.x,
                            (point.y - eye.y).mul_add(self.axis.y, (point.z - eye.z) * self.axis.z),
                        );
                        if dot / (apart * length) >= cos_limit {
                            return true;
                        }
                    }
                    // The column's top is looked at too.
                    z = if z < high && z + SAMPLE_M > high {
                        high
                    } else {
                        z + SAMPLE_M
                    };
                }
            }
        }
        false
    }
}

/// A parcel's extent in cells, from its bitmap: the first column, one past
/// the last, the first row and one past the last (OpenSim's `m_AABBmin` and
/// `m_AABBmax` over the cell size).
fn extent(bitmap: &[u8]) -> Option<(usize, usize, usize, usize)> {
    let mut found: Option<(usize, usize, usize, usize)> = None;
    for row in 0..CELLS {
        for column in 0..CELLS {
            if !covers_cell(bitmap, column, row) {
                continue;
            }
            let (past_column, past_row) = (column.saturating_add(1), row.saturating_add(1));
            found = Some(found.map_or(
                (column, past_column, row, past_row),
                |(min_x, max_x, min_y, max_y)| {
                    (
                        min_x.min(column),
                        max_x.max(past_column),
                        min_y.min(row),
                        max_y.max(past_row),
                    )
                },
            ));
        }
    }
    found
}

/// A parcel's centre: the mean of its cells' indices, at the middle of a
/// cell (OpenSim's `m_centerPoint`).
fn centre(bitmap: &[u8]) -> Option<(f32, f32)> {
    let (mut sum_x, mut sum_y, mut count) = (0.0_f32, 0.0_f32, 0.0_f32);
    for row in 0..CELLS {
        for column in 0..CELLS {
            if covers_cell(bitmap, column, row) {
                sum_x += metres_of(column);
                sum_y += metres_of(row);
                count += 1.0;
            }
        }
    }
    (count > 0.0).then_some((sum_x / count + CELL_M / 2.0, sum_y / count + CELL_M / 2.0))
}

/// The point of the parcel with bitmap `bitmap` an avatar at `at` reaches
/// first going in direction `towards`, laid half a metre inside its edge
/// (OpenSim's `LandObject.GetNearestPointAlongDirection`, ported line for
/// line, the cell walk included); [`None`] when that way never reaches it.
#[must_use]
pub fn nearest_point_along(
    bitmap: &[u8],
    at: (f32, f32),
    towards: (f32, f32),
) -> Option<(f32, f32)> {
    if covers(bitmap, at.0, at.1) {
        return Some(at);
    }
    let length = towards.0.hypot(towards.1);
    if length <= 0.0 {
        return None;
    }
    let (dx, dy) = (towards.0 / length, towards.1 / length);
    let (min_x, max_x, min_y, max_y) = extent(bitmap)?;
    let bound = |cell: usize| f32::from(u16::try_from(cell).unwrap_or(u16::MAX));
    let (min_x, max_x, min_y, max_y) = (bound(min_x), bound(max_x), bound(min_y), bound(max_y));
    let mut x = at.0 / CELL_M;
    let mut y = at.1 / CELL_M;
    let clamp_in = |position: &mut f32, delta: f32, min: f32, max: f32| -> bool {
        if delta > 0.0 {
            if *position >= max {
                return false;
            }
            if *position < min {
                *position = min;
            }
        } else if delta < 0.0 {
            if *position < min {
                return false;
            }
            if *position >= max {
                *position = max - 1.0;
            }
        } else if *position < min || *position >= max {
            return false;
        }
        true
    };
    if !clamp_in(&mut x, dx, min_x, max_x) || !clamp_in(&mut y, dy, min_y, max_y) {
        return None;
    }
    while !covers(bitmap, x * CELL_M, y * CELL_M) {
        x += dx;
        y += dy;
        if x < min_x || x >= max_x || y < min_y || y >= max_y {
            return None;
        }
    }
    x *= CELL_M;
    y *= CELL_M;
    if dx.abs() > dy.abs() {
        x += if dx < 0.0 { CELL_M - 0.5 } else { 0.5 };
        let mut across = ((x - at.0) / dx).abs().mul_add(dy, at.1);
        if across < y + 0.5 {
            across = y + 0.5;
        } else {
            y += CELL_M - 0.5;
            if across > y {
                across = y;
            }
        }
        y = across;
    } else {
        y += if dy < 0.0 { CELL_M - 0.5 } else { 0.5 };
        let mut across = ((y - at.1) / dy).abs().mul_add(dx, at.0);
        if across < x + 0.5 {
            across = x + 0.5;
        } else {
            x += CELL_M - 0.5;
            if across > x {
                across = x;
            }
        }
        x = across;
    }
    Some((x, y))
}

/// Where an avatar at `at` going at `velocity`, last allowed at
/// `last_allowed`, is put by OpenSim's `Scene.GetNearestAllowedPosition`: on
/// the parcel whose centre is nearest among those `refuses` lets it onto —
/// at the point it reaches first going back the way it came when it is
/// going faster than a metre a second, else towards that parcel's centre;
/// failing that where it was last allowed, or at the region's nearest edge
/// half a metre in. At its height, or on the ground (`ground`) where that is
/// higher.
#[must_use]
pub fn nearest_allowed(
    world: &SceneFixtures,
    at: &Vector,
    velocity: &Vector,
    last_allowed: Option<&Vector>,
    refuses: &dyn Fn(&ParcelInfo) -> bool,
    ground: &dyn Fn(f32, f32) -> f32,
) -> Vector {
    let standing = |x: f32, y: f32| Vector {
        x,
        y,
        z: at.z.max(ground(x, y) + AVATAR_CENTRE_ABOVE_GROUND_M),
    };
    let nearest = world
        .parcels
        .iter()
        .filter(|parcel| !refuses(parcel))
        .filter_map(|parcel| {
            let (cx, cy) = centre(&parcel.bitmap)?;
            let (dx, dy) = (cx - at.x, cy - at.y);
            Some((parcel, (cx, cy), dx.mul_add(dx, dy * dy)))
        })
        .min_by(|a, b| a.2.total_cmp(&b.2));
    if let Some((parcel, (cx, cy), _distance)) = nearest {
        let back = (-velocity.x, -velocity.y);
        let point = (back.0.hypot(back.1) > 1.0)
            .then(|| nearest_point_along(&parcel.bitmap, (at.x, at.y), back))
            .flatten()
            .or_else(|| nearest_point_along(&parcel.bitmap, (at.x, at.y), (cx - at.x, cy - at.y)));
        if let Some((x, y)) = point {
            return standing(x, y);
        }
        if let Some(last) = last_allowed
            && world.parcel_at(last.x, last.y).is_some()
        {
            return last.clone();
        }
    }
    let (from_x, from_y) = (at.x.min(REGION_M - at.x), at.y.min(REGION_M - at.y));
    if from_x < from_y {
        let x = if at.x < REGION_M / 2.0 {
            EDGE_IN_M
        } else {
            REGION_M - EDGE_IN_M
        };
        standing(x, at.y)
    } else {
        let y = if at.y < REGION_M / 2.0 {
            EDGE_IN_M
        } else {
            REGION_M - EDGE_IN_M
        };
        standing(at.x, y)
    }
}

#[cfg(test)]
mod test {
    use pretty_assertions::assert_eq;
    use sl_proto::{ParcelAccessEntry, ParcelFlags, ParcelInfo};
    use sl_types::key::{AgentKey, GroupKey};
    use sl_types::lsl::Vector;
    use sl_types::parcel::ParcelAccessFlags;

    use super::{Fence, Refusal, View, Visitor, nearest_allowed, nearest_point_along, refusal};
    use crate::fixtures::closed_parcel::{CLOSED_PARCEL_LOCAL_ID, closed_parcel};
    use crate::imitates::{AccessPolicy, RefusalWords};

    /// The stranger the tests keep out.
    const STRANGER: AgentKey = AgentKey(sl_types::key::Key(uuid::Uuid::from_u128(0x5)));

    /// The parcels' owner.
    const OWNER: AgentKey = AgentKey(sl_types::key::Key(uuid::Uuid::from_u128(0x0E)));

    /// The group the closed parcel lets in.
    const GROUP: GroupKey = GroupKey(sl_types::key::Key(uuid::Uuid::from_u128(0x6)));

    /// Flat ground at 21 m, as under the aditi parcel `ban-line-trigger`
    /// looked at.
    fn flat(_x: f32, _y: f32) -> f32 {
        21.0
    }

    /// Nobody's group.
    fn in_no_group(_group: GroupKey) -> bool {
        false
    }

    /// Every group.
    fn in_every_group(_group: GroupKey) -> bool {
        true
    }

    /// The closed parcel of the [`closed_parcel`] fixture, with `group` let
    /// in beside its list.
    fn closed(group: Option<GroupKey>) -> ParcelInfo {
        closed_parcel(OWNER, group)
            .world
            .parcel_by_local_id(CLOSED_PARCEL_LOCAL_ID)
            .cloned()
            .unwrap_or_else(|| unreachable!("the fixture has its closed parcel"))
    }

    /// An entry for `agent` running out at the Unix time `time` (0: never).
    fn entry(agent: AgentKey, time: i32) -> ParcelAccessEntry {
        ParcelAccessEntry {
            id: agent.uuid(),
            time,
            flags: ParcelAccessFlags::NONE,
        }
    }

    /// A stranger in no group.
    fn stranger() -> Visitor<'static> {
        Visitor {
            agent: STRANGER,
            exempt: false,
            member_of: &in_no_group,
        }
    }

    /// An allow list keeps out everybody not on it but the owner and the
    /// exempt; an entry that has run out counts for nothing.
    #[test]
    fn an_allow_list_closes_the_parcel_to_everybody_not_on_it() {
        let parcel = closed(None);
        let now = 1_000;
        assert_eq!(
            refusal(&parcel, (&[], &[]), &stranger(), now, true),
            Some(Refusal::NotOnList)
        );
        assert_eq!(
            refusal(
                &parcel,
                (&[], &[entry(STRANGER, 0)]),
                &stranger(),
                now,
                true
            ),
            None
        );
        assert_eq!(
            refusal(
                &parcel,
                (&[], &[entry(STRANGER, 2_000)]),
                &stranger(),
                now,
                true
            ),
            None
        );
        assert_eq!(
            refusal(
                &parcel,
                (&[], &[entry(STRANGER, 500)]),
                &stranger(),
                now,
                true
            ),
            Some(Refusal::NotOnList)
        );
        let owner = Visitor {
            agent: OWNER,
            exempt: false,
            member_of: &in_no_group,
        };
        assert_eq!(refusal(&parcel, (&[], &[]), &owner, now, true), None);
        let manager = Visitor {
            exempt: true,
            ..stranger()
        };
        assert_eq!(refusal(&parcel, (&[], &[]), &manager, now, true), None);
    }

    /// A parcel that lets its group in admits a member, and tells a stranger
    /// it is not one on a grid with the group's line; elsewhere it is not on
    /// the list.
    #[test]
    fn the_group_is_let_in_beside_the_list() {
        let parcel = closed(Some(GROUP));
        let member = Visitor {
            member_of: &in_every_group,
            ..stranger()
        };
        assert_eq!(refusal(&parcel, (&[], &[]), &member, 0, true), None);
        assert_eq!(
            refusal(&parcel, (&[], &[]), &stranger(), 0, true),
            Some(Refusal::NotInGroup)
        );
        assert_eq!(
            refusal(&parcel, (&[], &[]), &stranger(), 0, false),
            Some(Refusal::NotOnList)
        );
    }

    /// A ban counts only where the parcel uses its ban list, and comes before
    /// the allow list.
    #[test]
    fn a_ban_needs_the_ban_list_switched_on() {
        let mut parcel = closed(None);
        parcel.raw_parcel_flags &= !ParcelFlags::USE_ACCESS_LIST.bits();
        let banned = [entry(STRANGER, 0)];
        assert_eq!(refusal(&parcel, (&banned, &[]), &stranger(), 0, true), None);
        parcel.raw_parcel_flags |=
            ParcelFlags::USE_BAN_LIST.bits() | ParcelFlags::USE_ACCESS_LIST.bits();
        assert_eq!(
            refusal(&parcel, (&banned, &[]), &stranger(), 0, true),
            Some(Refusal::Banned)
        );
    }

    /// Each grid's words and line heights.
    #[test]
    fn each_grid_says_it_in_its_own_words() {
        assert_eq!(
            Refusal::NotInGroup.words(RefusalWords::Named),
            "NOTIFY: Cannot enter parcel: not a group member"
        );
        assert_eq!(
            Refusal::Banned.words(RefusalWords::Plain),
            "You are banned from parcel"
        );
        assert_eq!(
            Refusal::NotOnList.words(RefusalWords::Plain),
            "You do not have access to the parcel"
        );
        assert!(
            (Refusal::NotOnList.height_m(&AccessPolicy::SECOND_LIFE) - 50.0).abs() < f32::EPSILON
        );
        assert!((Refusal::Banned.height_m(&AccessPolicy::OPENSIM) - 100.0).abs() < f32::EPSILON);
        assert_eq!(Refusal::Banned.sequence_id(), -30_000);
    }

    /// A fence stops a move into its cells under its top, and neither a move
    /// within them nor one over its top.
    #[test]
    fn a_fence_stops_only_a_move_in_under_its_top() {
        let fence = Fence {
            bitmap: closed(None).bitmap,
            height_m: 50.0,
            lift_m_per_s: Some(20.0),
            refusal: Refusal::NotOnList,
        };
        let at = |x: f32, z: f32| Vector { x, y: 128.0, z };
        assert!(fence.stops(&at(175.9, 22.0), &at(176.1, 22.0), 21.0));
        assert!(!fence.stops(&at(175.9, 72.0), &at(176.1, 72.0), 21.0));
        assert!(!fence.stops(&at(177.0, 22.0), &at(178.0, 22.0), 21.0));
        assert!(!fence.stops(&at(170.0, 22.0), &at(171.0, 22.0), 21.0));
    }

    /// OpenSim's walk back to the nearest allowed point lands half a metre
    /// inside the allowed parcel's nearest cell, whichever cell of the parcel
    /// it was in, and half a metre further along the other axis than the
    /// avatar was — its port keeps that quirk of the source.
    /// `parcel-ban-enforcement` measured the avatar banned where it stood
    /// 0.2 m short of the line once it moved.
    #[test]
    fn the_nearest_point_back_is_half_a_metre_inside_the_cell() {
        // Everything west of 140 m, as the measured plot's neighbour.
        let mut west = closed(None);
        west.bitmap.fill(0);
        for row in 0..64 {
            for column in 0..35 {
                crate::land_shapes::set_block(&mut west.bitmap, column, row, true);
            }
        }
        let back = (-3.0, 0.0);
        assert_eq!(
            nearest_point_along(&west.bitmap, (140.3, 128.0), back),
            Some((139.5, 128.5))
        );
        assert_eq!(
            nearest_point_along(&west.bitmap, (150.8, 129.7), back),
            Some((139.5, 130.2))
        );
        assert_eq!(
            nearest_point_along(&west.bitmap, (130.0, 128.0), back),
            Some((130.0, 128.0))
        );
        assert_eq!(
            nearest_point_along(&west.bitmap, (150.0, 128.0), (3.0, 0.0)),
            None
        );
    }

    /// With nowhere allowed but the parcel it stands on, an avatar is put at
    /// the region's nearest edge.
    #[test]
    fn nowhere_allowed_puts_the_avatar_at_the_edge() {
        let fixture = closed_parcel(OWNER, None);
        let at = Vector {
            x: 180.0,
            y: 128.0,
            z: 30.0,
        };
        let still = Vector {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        };
        let put = nearest_allowed(&fixture.world, &at, &still, None, &|_parcel| true, &flat);
        assert_eq!((put.x, put.y, put.z), (255.5, 128.0, 30.0));
        let put = nearest_allowed(
            &fixture.world,
            &at,
            &still,
            None,
            &|parcel| parcel.local_id == CLOSED_PARCEL_LOCAL_ID,
            &flat,
        );
        assert!(put.x < 176.0, "put on the open parcel: {put:?}");
    }

    /// Where Second Life's camera brought ban lines and where it did not
    /// (`ban-line-trigger`, aditi, 2026-10-28, `book/src/gridspec/land.md`
    /// § What makes Second Life push it), against the closed fixture parcel,
    /// whose west edge is at 176 m, its nearest square's centre at 178 m.
    #[test]
    fn the_camera_sees_the_column_as_aditi_did() {
        let bitmap = closed(None).bitmap;
        let policy = AccessPolicy::SECOND_LIFE;
        let crate::imitates::BanLineTrigger::Camera {
            reach_m,
            half_angle_deg,
            ..
        } = policy.ban_lines
        else {
            unreachable!("Second Life's lines are the camera's");
        };
        let sees = |eye: Vector, axis: Vector| {
            View {
                eye: &eye,
                axis: &axis,
                reach_m: f32::from(reach_m),
                half_angle_deg: f32::from(half_angle_deg),
            }
            .sees(&bitmap, 50.0, &flat)
        };
        let east = || Vector {
            x: 1.0,
            y: 0.0,
            z: 0.0,
        };
        let down = || Vector {
            x: 0.0,
            y: 0.0,
            z: -1.0,
        };
        let turned = |degrees: f32| Vector {
            x: degrees.to_radians().cos(),
            y: degrees.to_radians().sin(),
            z: 0.0,
        };
        let eye = |x: f32, z: f32| Vector { x, y: 128.0, z };
        // At eye height, looking at it: 21 m from the nearest square's centre
        // yes, 22 m no.
        assert!(sees(eye(178.0 - 21.0, 22.7), east()));
        assert!(!sees(eye(178.0 - 22.0, 22.7), east()));
        // Straight over it looking down: 68 m over the ground yes, 70 m no.
        assert!(sees(
            Vector {
                x: 180.0,
                y: 128.0,
                z: 21.0 + 68.0
            },
            down()
        ));
        assert!(!sees(
            Vector {
                x: 180.0,
                y: 128.0,
                z: 21.0 + 70.0
            },
            down()
        ));
        // 16 m out and 10 m over the column's top, looking at its top edge
        // yes; the same looking down no; 18 m over it no.
        let top = 21.0 + 50.0;
        let at_edge = Vector {
            x: 16.0,
            y: 0.0,
            z: -10.0,
        };
        assert!(sees(eye(176.0 - 16.0, top + 10.0), at_edge));
        assert!(!sees(eye(176.0 - 16.0, top + 10.0), down()));
        assert!(!sees(eye(176.0 - 16.0, top + 18.0), east()));
        // 4 m out turned 75° yes, 90° no; 16 m out turned 45° yes, 60° no.
        assert!(sees(eye(176.0 - 4.0, 22.7), turned(75.0)));
        assert!(!sees(eye(176.0 - 4.0, 22.7), turned(90.0)));
        assert!(sees(eye(176.0 - 16.0, 22.7), turned(45.0)));
        assert!(!sees(eye(176.0 - 16.0, 22.7), turned(60.0)));
        // The region's middle: no.
        assert!(!sees(
            Vector {
                x: 128.0,
                y: 128.0,
                z: 30.0
            },
            east()
        ));
    }
}
