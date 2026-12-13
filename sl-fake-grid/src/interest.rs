//! What a region tells each viewer of its objects, and in which form —
//! measured by `object-update-decode` and `object-handshake-flags` on aditi and
//! the local OpenSim (2026-10-09, `book/src/gridspec/objects.md` § Updates).
//!
//! Both live grids send a region's prims, trees and grass packed, as
//! `ObjectUpdateCompressed` — four to a message on Second Life, five on
//! OpenSim as a rule — and its avatars as full `ObjectUpdate`s; OpenSim packs
//! only a linkset that has stood unchanged for five minutes and is not
//! physical, temporary or worn, and sends the rest in full. A viewer whose
//! `RegionHandshakeReply` did not say its object cache is empty is first sent
//! an `ObjectUpdateCached` probe naming every prim, to answer from that cache
//! or ask for with `RequestMultipleObjects`; the answer to that request is
//! packed too.
//!
//! Second Life alone keeps a list per viewer of the objects in range: a
//! linkset whose root stands beyond the viewer's draw distance is killed —
//! its root named, never a prim under it — and sent again whole when it comes
//! back in range, and a probed object out of range is killed rather than sent
//! when the viewer asks for it, unless the handshake reply asked for every
//! cacheable object. OpenSim sends a region's objects whatever the viewer
//! says of its range.
//!
//! What a viewer is shown is kept per circuit. The range is drawn round the
//! agent's avatar only: Second Life's reaches a little further where the
//! camera is, by a handful of objects of a thousand, which is not imitated. A
//! child circuit is streamed as it opens, before its handshake is answered,
//! so it is never probed, and its agent stands in another region, so nothing
//! is culled down it.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use sl_proto::{
    CachedObject, Object, RegionHandshakeReplyFlags, RegionLocalObjectId, SimSession, pcode,
    prim_flags,
};
use sl_types::lsl::Vector;

use crate::world::{REAL_TIME_DILATION, SceneFixtures, as_seen_by, send_objects};

/// How a region streams its objects to a viewer, where the live grids differ
/// ([`ImitatedGrid::object_stream_policy`](crate::ImitatedGrid::object_stream_policy)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ObjectStreamPolicy {
    /// How many objects one `ObjectUpdateCompressed` carries: four on Second
    /// Life, five on OpenSim, as a rule (one to seven were seen).
    pub compressed_per_message: usize,
    /// How many objects one `ObjectUpdateCached` probe names at most: 98 on
    /// Second Life, 45 on OpenSim.
    pub probes_per_message: usize,
    /// Whether a linkset whose root stands beyond the viewer's draw distance
    /// is withheld from it, killed when it goes and sent again when it comes
    /// back: Second Life's.
    pub culls_beyond_draw_distance: bool,
    /// How long a linkset must have stood unchanged before it goes packed (and
    /// probed), where it is not packed whatever it is ([`None`]): OpenSim's
    /// `SceneObjectGroup.IsViewerCachable` asks five minutes, and not physical,
    /// temporary or worn, and sends anything else in full, probe or none.
    /// `effects-sounds` saw a prim whose loop started moments before an
    /// arrival come in full on both grids; how long Second Life waits, and
    /// what else it sends in full (24 objects of an arrival on aditi, avatars
    /// among them), is not measured, so it is given OpenSim's rule.
    pub packs_only_settled: Option<Duration>,
}

impl ObjectStreamPolicy {
    /// Second Life's.
    pub const SECOND_LIFE: Self = Self {
        compressed_per_message: 4,
        probes_per_message: 98,
        culls_beyond_draw_distance: true,
        packs_only_settled: Some(Duration::from_secs(300)),
    };

    /// OpenSim's.
    pub const OPENSIM: Self = Self {
        compressed_per_message: 5,
        probes_per_message: 45,
        culls_beyond_draw_distance: false,
        packs_only_settled: Some(Duration::from_secs(300)),
    };
}

impl Default for ObjectStreamPolicy {
    fn default() -> Self {
        Self::SECOND_LIFE
    }
}

/// What one viewer's circuit is shown of the region's objects.
#[derive(Debug, Clone, Default)]
pub(crate) struct Interest {
    /// The draw distance the viewer's latest `AgentUpdate` stated, in metres;
    /// [`None`] until one comes, and nothing is culled until then.
    far: Option<f32>,
    /// The roots of the linksets withheld from the viewer for being out of
    /// range: killed for it, or never sent.
    culled: BTreeSet<RegionLocalObjectId>,
    /// Whether the region's objects are owed to a viewer that arrived before
    /// it answered the region's handshake: they go when the answer comes
    /// ([`Self::take_owed`]).
    owed: bool,
}

impl Interest {
    /// Whether the region's objects were owed to the viewer, which they no
    /// longer are: the caller sends them now that its handshake is answered.
    pub(crate) const fn take_owed(&mut self) -> bool {
        core::mem::replace(&mut self.owed, false)
    }

    /// Takes the draw distance an `AgentUpdate` stated.
    pub(crate) const fn hear_far(&mut self, far: f32) {
        self.far = Some(far);
    }

    /// The draw distance the viewer's latest `AgentUpdate` stated, in metres;
    /// [`None`] until one comes.
    pub(crate) const fn far(&self) -> Option<f32> {
        self.far
    }

    /// Whether `object` goes down this circuit: it is not part of a linkset
    /// withheld for being out of range.
    pub(crate) fn shows(&self, world: &SceneFixtures, object: &Object) -> bool {
        self.culled.is_empty() || !self.culled.contains(&world.root_of(object.local_id))
    }

    /// Whether a newly rezzed `object` goes down this circuit, withholding it
    /// — as Second Life does not send it — where it is the root of a linkset
    /// out of range of the agent standing `at`.
    pub(crate) fn admits_new(
        &mut self,
        world: &SceneFixtures,
        object: &Object,
        at: &Vector,
    ) -> bool {
        if !self.shows(world, object) {
            return false;
        }
        if is_cullable_root(world, object) && !self.in_range(world, object, at) {
            let _new = self.culled.insert(object.local_id);
            return false;
        }
        true
    }

    /// Whether the root `object` is in range of an agent standing `at`: on a
    /// grid that culls, once the viewer has stated a draw distance, within it.
    fn in_range(&self, world: &SceneFixtures, object: &Object, at: &Vector) -> bool {
        match self.far {
            Some(far) if world.stream.culls_beyond_draw_distance => {
                distance(&object.motion.position, at) <= far
            }
            _other => true,
        }
    }
}

/// The distance between two region positions, in metres.
fn distance(a: &Vector, b: &Vector) -> f32 {
    let (x, y, z) = (a.x - b.x, a.y - b.y, a.z - b.z);
    z.mul_add(z, x.mul_add(x, y * y)).sqrt()
}

/// Whether `object` is the root of a linkset a range decides about: a prim
/// standing in the region by itself, not an avatar and not worn. An avatar is
/// sent to every viewer in the region however far off (`avatar-presence`,
/// 2026-10-08), and what it wears follows it.
fn is_cullable_root(world: &SceneFixtures, object: &Object) -> bool {
    object.parent_id == RegionLocalObjectId(0)
        && object.pcode != pcode::AVATAR
        && world.objects.attached_to(object.local_id).is_none()
}

/// Whether `object` goes out packed at `now`: anything but an avatar, and on
/// OpenSim only a linkset that has stood unchanged long enough and is not
/// physical, temporary or worn
/// ([`ObjectStreamPolicy::packs_only_settled`]).
fn is_packed(world: &SceneFixtures, object: &Object, now: Instant) -> bool {
    if object.pcode == pcode::AVATAR {
        return false;
    }
    let Some(settled) = world.stream.packs_only_settled else {
        return true;
    };
    let root_id = world.root_of(object.local_id);
    let Some(root) = world.objects.get(root_id) else {
        return false;
    };
    root.update_flags & (prim_flags::USE_PHYSICS | prim_flags::TEMPORARY_ON_REZ) == 0
        && world.objects.attached_to(root_id).is_none()
        && world
            .changed
            .get(&root_id)
            .is_none_or(|changed| now.saturating_duration_since(*changed) > settled)
}

/// Sends `objects` to the session's viewer in the forms a region streams
/// them: each avatar, and on OpenSim what has not settled, as a full
/// `ObjectUpdate`, everything else packed,
/// [`ObjectStreamPolicy::compressed_per_message`] to an
/// `ObjectUpdateCompressed`, each [as that viewer's agent sees it](as_seen_by)
/// and stamped with its [checksum](sl_proto::object_checksum).
///
/// # Errors
///
/// What [`SimSession::send_object_update`] and
/// [`SimSession::send_object_update_compressed`] fail with.
pub(crate) fn send_streamed<'object>(
    world: &SceneFixtures,
    sim: &mut SimSession,
    objects: impl IntoIterator<Item = &'object Object>,
    now: Instant,
) -> Result<(), sl_proto::Error> {
    let policy = world.stream;
    let (packed, full): (Vec<&Object>, Vec<&Object>) = objects
        .into_iter()
        .partition(|object| is_packed(world, object, now));
    if !full.is_empty() {
        send_objects(sim, full, now)?;
    }
    if packed.is_empty() {
        return Ok(());
    }
    let agent = sim.agent_id();
    let seen: Vec<Object> = packed
        .into_iter()
        .map(|object| {
            let mut seen = as_seen_by(object, agent, sim.owner_modify_to_others());
            seen.crc = sl_proto::object_checksum(&seen);
            seen
        })
        .collect();
    sim.send_object_update_compressed(
        &seen,
        policy.compressed_per_message,
        REAL_TIME_DILATION,
        now,
    )
}

/// Sends the `ObjectUpdateCached` probes naming `objects`, at most
/// [`ObjectStreamPolicy::probes_per_message`] to a message, each with the
/// checksum and the flags an update of it would carry to this viewer.
///
/// # Errors
///
/// What [`SimSession::send_object_update_cached`] fails with.
fn send_probes<'object>(
    policy: ObjectStreamPolicy,
    sim: &mut SimSession,
    objects: impl IntoIterator<Item = &'object Object>,
    now: Instant,
) -> Result<(), sl_proto::Error> {
    let agent = sim.agent_id();
    let probes: Vec<CachedObject> = objects
        .into_iter()
        .map(|object| {
            let seen = as_seen_by(object, agent, sim.owner_modify_to_others());
            CachedObject {
                local_id: seen.local_id,
                crc: sl_proto::object_checksum(&seen),
                update_flags: seen.update_flags,
            }
        })
        .collect();
    sim.send_object_update_cached(&probes, policy.probes_per_message, REAL_TIME_DILATION, now)
}

/// Streams the region's `objects` to a root agent arriving `at`, and returns
/// those it sent (the rest were probed, or withheld for being out of range).
///
/// The viewer's list starts afresh. A viewer that did not say its cache is
/// empty is named every prim in a probe; one that did is sent at once what is
/// in range, and the linksets out of it are withheld. Avatars go in full
/// either way, and so does, unprobed, what OpenSim does not pack. A viewer that has not answered the region's handshake yet has
/// not said which it is: nothing goes, and the objects are owed until it
/// answers, as OpenSim's `SendInitialData` waits for the answer.
pub(crate) fn stream_arrival<'object>(
    world: &SceneFixtures,
    interest: &mut Interest,
    sim: &mut SimSession,
    (objects, at): (&[&'object Object], &Vector),
    now: Instant,
) -> Vec<&'object Object> {
    interest.culled.clear();
    let Some(flags) = sim.handshake_reply_flags() else {
        interest.owed = true;
        return Vec::new();
    };
    interest.owed = false;
    let policy = world.stream;
    if !flags.contains(RegionHandshakeReplyFlags::CACHE_EMPTY) {
        let (packed, full): (Vec<&Object>, Vec<&Object>) = objects
            .iter()
            .partition(|object| is_packed(world, object, now));
        if !full.is_empty()
            && let Err(error) = send_objects(sim, full.iter().copied(), now)
        {
            tracing::warn!("rezzing the arrival's avatars failed: {error}");
        }
        if !packed.is_empty()
            && let Err(error) = send_probes(policy, sim, packed.iter().copied(), now)
        {
            tracing::warn!("probing the arrival's objects failed: {error}");
        }
        return full;
    }
    for object in objects {
        if is_cullable_root(world, object) && !interest.in_range(world, object, at) {
            let _new = interest.culled.insert(object.local_id);
        }
    }
    let sent: Vec<&Object> = objects
        .iter()
        .copied()
        .filter(|object| interest.shows(world, object))
        .collect();
    if !sent.is_empty()
        && let Err(error) = send_streamed(world, sim, sent.iter().copied(), now)
    {
        tracing::warn!("rezzing the fixture objects failed: {error}");
    }
    sent
}

/// Answers a viewer's request for `objects` (`RequestMultipleObjects`) for an
/// agent standing `at`, and returns those it sent.
///
/// On Second Life a linkset out of range is killed — its root named — rather
/// than sent, unless the viewer's handshake reply asked for every cacheable
/// object; everything else goes in the forms of an arrival.
pub(crate) fn answer_refetch<'object>(
    world: &SceneFixtures,
    interest: &mut Interest,
    sim: &mut SimSession,
    (objects, at): (&'object [Object], &Vector),
    now: Instant,
) -> Vec<&'object Object> {
    let sends_all = sim
        .handshake_reply_flags()
        .is_some_and(|flags| flags.contains(RegionHandshakeReplyFlags::CACHE_ALL));
    let mut killed = Vec::new();
    if !sends_all {
        for object in objects {
            let root_id = world.root_of(object.local_id);
            let Some(root) = world.objects.get(root_id) else {
                continue;
            };
            if is_cullable_root(world, root) && !interest.in_range(world, root, at) {
                let _new = interest.culled.insert(root_id);
                if !killed.contains(&root_id) {
                    killed.push(root_id);
                }
            } else {
                let _shown = interest.culled.remove(&root_id);
            }
        }
    }
    let sent: Vec<&Object> = objects
        .iter()
        .filter(|object| sends_all || interest.shows(world, object))
        .collect();
    if !sent.is_empty()
        && let Err(error) = send_streamed(world, sim, sent.iter().copied(), now)
    {
        tracing::warn!("answering an object refetch failed: {error}");
    }
    if !killed.is_empty()
        && let Err(error) = sim.send_kill_object(&killed, now)
    {
        tracing::warn!("killing a refetch out of range failed: {error}");
    }
    sent
}

/// Settles the region's objects for a viewer whose agent stands `at`, after
/// its draw distance or its place changed: each linkset that left its range
/// is killed — its root named, as Second Life names nothing under a root —
/// and each that came back into it is sent again whole. Nothing on a grid
/// that does not cull. Send failures are logged, never fatal.
pub(crate) fn review(
    world: &SceneFixtures,
    interest: &mut Interest,
    sim: &mut SimSession,
    at: &Vector,
    now: Instant,
) {
    if !world.stream.culls_beyond_draw_distance || interest.far.is_none() {
        return;
    }
    let mut leaving = Vec::new();
    let mut returning = Vec::new();
    for root in world
        .objects
        .iter()
        .filter(|object| is_cullable_root(world, object))
    {
        let in_range = interest.in_range(world, root, at);
        let culled = interest.culled.contains(&root.local_id);
        if in_range && culled {
            returning.push(root.local_id);
        } else if !in_range && !culled {
            leaving.push(root.local_id);
        }
    }
    if !leaving.is_empty() {
        interest.culled.extend(leaving.iter().copied());
        if let Err(error) = sim.send_kill_object(&leaving, now) {
            tracing::warn!("killing what left the draw distance failed: {error}");
        }
    }
    if returning.is_empty() {
        return;
    }
    let mut back: Vec<&Object> = Vec::new();
    for root in returning {
        let _shown = interest.culled.remove(&root);
        back.extend(
            std::iter::once(root)
                .chain(crate::link_sets::children_in_order(world, root))
                .filter_map(|prim| world.objects.get(prim)),
        );
    }
    if let Err(error) = send_streamed(world, sim, back.iter().copied(), now) {
        tracing::warn!("sending what came back into range failed: {error}");
    }
    crate::object_materials::send_overrides(world, sim, back, now);
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{Interest, ObjectStreamPolicy, is_cullable_root, is_packed};
    use crate::ImitatedGrid;
    use crate::world::{SceneFixtures, box_prim};
    use pretty_assertions::assert_eq;
    use sl_proto::{Object, RegionLocalObjectId};
    use sl_types::key::{AgentKey, ObjectKey};
    use sl_types::lsl::Vector;
    use uuid::Uuid;

    /// A point `x` metres east of the region's corner.
    const fn east(x: f32) -> Vector {
        Vector { x, y: 0.0, z: 0.0 }
    }

    /// A half-metre box with id `id` standing `x` metres east of the corner.
    fn prim(id: u32, x: f32) -> Object {
        box_prim(
            RegionLocalObjectId(id),
            ObjectKey::from(Uuid::from_u128(u128::from(id))),
            AgentKey::from(Uuid::from_u128(1)),
            east(x),
            Vector {
                x: 0.5,
                y: 0.5,
                z: 0.5,
            },
        )
    }

    /// A region of `objects` streamed as `grid` streams it.
    fn region(grid: ImitatedGrid, objects: Vec<Object>) -> SceneFixtures {
        let mut world = SceneFixtures::new();
        world.objects = objects.into();
        world.stream = grid.object_stream_policy();
        world
    }

    /// The forms and the range are each grid's own, as measured.
    #[test]
    fn each_grid_streams_as_measured() {
        assert_eq!(
            ImitatedGrid::SecondLife.object_stream_policy(),
            ObjectStreamPolicy {
                compressed_per_message: 4,
                probes_per_message: 98,
                culls_beyond_draw_distance: true,
                packs_only_settled: Some(Duration::from_secs(300)),
            }
        );
        assert_eq!(
            ImitatedGrid::OpenSim.object_stream_policy(),
            ObjectStreamPolicy {
                compressed_per_message: 5,
                probes_per_message: 45,
                culls_beyond_draw_distance: false,
                packs_only_settled: Some(Duration::from_secs(300)),
            }
        );
    }

    /// A linkset goes packed only once it has stood unchanged five minutes,
    /// and never a physical one; a policy without the rule packs either.
    #[test]
    fn only_what_has_settled_goes_packed() {
        let start = Instant::now();
        let settled = prim(10, 0.0);
        let changed = prim(11, 0.0);
        let mut physical = prim(12, 0.0);
        physical.update_flags |= sl_proto::prim_flags::USE_PHYSICS;
        let mut avatar = prim(13, 0.0);
        avatar.pcode = sl_proto::pcode::AVATAR;
        let unsettled = ObjectStreamPolicy {
            packs_only_settled: None,
            ..ObjectStreamPolicy::SECOND_LIFE
        };
        for (grid, policy, fresh_packed) in [
            (
                ImitatedGrid::SecondLife,
                ImitatedGrid::SecondLife.object_stream_policy(),
                false,
            ),
            (
                ImitatedGrid::OpenSim,
                ImitatedGrid::OpenSim.object_stream_policy(),
                false,
            ),
            (ImitatedGrid::SecondLife, unsettled, true),
        ] {
            let mut world = region(
                grid,
                vec![
                    settled.clone(),
                    changed.clone(),
                    physical.clone(),
                    avatar.clone(),
                ],
            );
            world.stream = policy;
            let _was = world.changed.insert(changed.local_id, start);
            assert!(is_packed(&world, &settled, start), "{policy:?}: settled");
            assert_eq!(
                is_packed(&world, &changed, start + Duration::from_secs(60)),
                fresh_packed,
                "{policy:?}: changed a minute before"
            );
            assert!(
                is_packed(&world, &changed, start + Duration::from_secs(301)),
                "{policy:?}: changed five minutes before"
            );
            assert_eq!(
                is_packed(&world, &physical, start),
                fresh_packed,
                "{policy:?}: physical"
            );
            assert!(!is_packed(&world, &avatar, start), "{policy:?}: an avatar");
        }
    }

    /// Nothing is withheld until the viewer states a draw distance.
    #[test]
    fn nothing_is_culled_before_a_draw_distance() {
        let far = prim(10, 200.0);
        let world = region(ImitatedGrid::SecondLife, vec![far.clone()]);
        let mut interest = Interest::default();
        assert!(interest.admits_new(&world, &far, &east(0.0)));
    }

    /// Second Life withholds a new linkset beyond the draw distance, and
    /// what hangs off it with it; OpenSim withholds nothing.
    #[test]
    fn a_new_linkset_out_of_range_is_withheld_on_second_life_alone() {
        let root = prim(10, 100.0);
        let mut child = prim(11, 101.0);
        child.parent_id = root.local_id;
        let near = prim(12, 10.0);
        for (grid, withheld) in [
            (ImitatedGrid::SecondLife, true),
            (ImitatedGrid::OpenSim, false),
        ] {
            let world = region(grid, vec![root.clone(), child.clone(), near.clone()]);
            let mut interest = Interest::default();
            interest.hear_far(32.0);
            assert_eq!(
                interest.admits_new(&world, &root, &east(0.0)),
                !withheld,
                "{grid:?}: the root 100 m off"
            );
            assert_eq!(
                interest.shows(&world, &child),
                !withheld,
                "{grid:?}: a prim under it"
            );
            assert!(
                interest.admits_new(&world, &near, &east(0.0)),
                "{grid:?}: a prim 10 m off"
            );
        }
    }

    /// A range decides about a prim standing by itself, never about a child
    /// prim (its root does) or an avatar (shown however far off).
    #[test]
    fn only_a_free_standing_prim_is_a_root_a_range_decides() {
        let root = prim(10, 0.0);
        let mut child = prim(11, 0.0);
        child.parent_id = root.local_id;
        let mut avatar = prim(12, 0.0);
        avatar.pcode = sl_proto::pcode::AVATAR;
        let world = region(
            ImitatedGrid::SecondLife,
            vec![root.clone(), child.clone(), avatar.clone()],
        );
        assert!(is_cullable_root(&world, &root));
        assert!(!is_cullable_root(&world, &child));
        assert!(!is_cullable_root(&world, &avatar));
    }
}
