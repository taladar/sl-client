//! An object that is not worn crossing into a neighbouring region by itself.
//!
//! Measured on OpenSim by the `events/changed-crossing` probe under YEngine
//! and XEngine (2026-12-10, `book/src/gridspec/lsl.md` § `changed`): a
//! script's `llSetPos` past an edge with a neighbour beyond it, a viewer's
//! move there and a physical object's motion over it take the whole linkset
//! into the neighbour, and every prim's scripts hear `CHANGED_REGION` there.
//! The grids differ in `llSetRegionPos` and in a `CHANGED_TELEPORT` beside it
//! ([`ObjectCrossingPolicy`]).
//!
//! What moves an unworn root past an edge with a neighbour beyond it leaves
//! it standing there and files a departure ([`ObjectCrossing::depart`]); the
//! region's heartbeat, once its tick is over and its world let go, carries
//! each such linkset over ([`cross_departures`]): it takes the prims out of
//! the region with their contents, what scripts wrote of them, their running
//! scripts and the root's physics, kills them for the region's viewers, and
//! puts them into the neighbour under the same full ids and fresh local ids,
//! announced to the neighbour's viewers, the scripts brought back as a
//! travelling script is ([`crate::scripts::RegionScripts::travel`]).

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use sl_proto::{Object, ObjectKey, RegionLocalObjectId, Vector};

use crate::imitates::ObjectCrossingPolicy;
use crate::runtime::GridCore;
use crate::world::{RegionChange, RegionUpdate, SceneFixtures, TaskInventory};

/// A region's side, in metres.
const REGION_SIDE_M: f32 = 256.0;

/// How the agent came to be rooted in a region ([`crate::driver::SimState`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AgentArrival {
    /// Its login.
    Login,
    /// A teleport.
    Teleport,
    /// A crossing from a neighbour.
    Crossing,
}

/// What a region knows of crossing objects: its grid's rules, the sides a
/// neighbour lies on, and the objects waiting to cross.
#[derive(Debug, Clone, Default)]
pub(crate) struct ObjectCrossing {
    /// The imitated grid's rules.
    pub(crate) policy: ObjectCrossingPolicy,
    /// The grid offsets, each of `-1`, `0` or `1` east and north, of the
    /// neighbours an object may cross into.
    pub(crate) neighbours: BTreeSet<(i8, i8)>,
    /// The roots standing past an edge, waiting for the heartbeat to carry
    /// them over, in the order they got there.
    departures: Vec<RegionLocalObjectId>,
    /// The `osTeleportObject` crossings waiting for OpenSim's next async
    /// pass ([`release_teleports`]), in the order they were asked for.
    held: Vec<HeldTeleport>,
}

/// An `osTeleportObject` of an object to a point in a neighbour, answered
/// and not yet made. OpenSim crosses it on a thread of its own, and the
/// `events/os-teleport-crossing` probe found a line said in the same event
/// as the call reach the object's scripts before it left, and one said a
/// tenth of a second later never (2026-12-10): the crossing is made once
/// the async pass after the call has handed out what the scripts heard.
/// Meanwhile the object stays where it was, in transit.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HeldTeleport {
    /// The object's root.
    pub(crate) root: RegionLocalObjectId,
    /// Where it lands past the edge, and how it moves on.
    pub(crate) landing: crate::script_physics::Landing,
    /// The tick the call was made in.
    pub(crate) since: sl_lsl_runtime::vm::Tick,
}

impl ObjectCrossing {
    /// The grid offset of the region `to` lies in, from this one.
    fn offset_of(to: &Vector) -> (i8, i8) {
        let side = |at: f32| {
            if at < 0.0 {
                -1
            } else if at >= REGION_SIDE_M {
                1
            } else {
                0
            }
        };
        (side(to.x), side(to.y))
    }

    /// Whether `to`, a point outside the region, lies in a neighbour an
    /// object may cross into.
    pub(crate) fn enters(&self, to: &Vector) -> bool {
        let offset = Self::offset_of(to);
        offset != (0, 0) && self.neighbours.contains(&offset)
    }

    /// Whether `llSetRegionPos` takes an object to `to`: a point in a
    /// neighbour within the grid's reach of the edge.
    pub(crate) fn region_pos_reaches(&self, to: &Vector) -> bool {
        let Some(reach) = self.policy.region_pos_reach else {
            return false;
        };
        let within = |at: f32| (-reach..REGION_SIDE_M + reach).contains(&at);
        self.enters(to) && within(to.x) && within(to.y)
    }

    /// Files the root `root`, now standing past an edge, to cross.
    pub(crate) fn depart(&mut self, root: RegionLocalObjectId) {
        if !self.departures.contains(&root) {
            self.departures.push(root);
        }
    }

    /// The roots filed to cross, in order.
    #[cfg(test)]
    pub(crate) fn departures(&self) -> &[RegionLocalObjectId] {
        &self.departures
    }

    /// Holds an `osTeleportObject` crossing for OpenSim's next async pass.
    pub(crate) fn hold(&mut self, teleport: HeldTeleport) {
        self.held.retain(|held| held.root != teleport.root);
        self.held.push(teleport);
    }

    /// Whether the object whose root is `root` is in transit, an
    /// `osTeleportObject` crossing held for it.
    pub(crate) fn in_transit(&self, root: RegionLocalObjectId) -> bool {
        self.held.iter().any(|held| held.root == root)
    }
}

/// Makes the `osTeleportObject` crossings held in `world` whose async pass
/// has come: those asked for before the last tick its scripts ran, when that
/// tick held a pass, or at once in a region with no script left to hear
/// anything. Each goes past its edge and is filed to cross, or, where it may
/// no longer cross, stays and stops, as a failed crossing leaves it.
pub(crate) fn release_teleports(world: &mut SceneFixtures) {
    if world.crossing.held.is_empty() {
        return;
    }
    let unscripted = world.script_instances.is_empty();
    if !unscripted && !world.script_instances.last_turn_held_a_pass() {
        return;
    }
    let now = world.script_instances.last_turn();
    let (due, waiting): (Vec<HeldTeleport>, Vec<HeldTeleport>) =
        std::mem::take(&mut world.crossing.held)
            .into_iter()
            .partition(|held| unscripted || held.since < now);
    world.crossing.held = waiting;
    for teleport in due {
        if may_cross(world, teleport.root, &teleport.landing.position) {
            crate::script_physics::land(world, teleport.root, teleport.landing);
            world.crossing.depart(teleport.root);
        } else {
            crate::script_physics::stop(world, teleport.root);
        }
    }
}

/// Whether the object whose root is `root` may cross by itself to `to`: a
/// point in a neighbour, the object not worn and nobody sitting on any of
/// its prims. A ridden vehicle's crossing carries its riders, which is
/// [`crate::runtime::FakeGrid::cross_vehicle`]'s, asked for by a test; the
/// moves that would take one over leave it where it was.
pub(crate) fn may_cross(world: &SceneFixtures, root: RegionLocalObjectId, to: &Vector) -> bool {
    world.crossing.enters(to)
        && world.objects.attached_to(root).is_none()
        && std::iter::once(root)
            .chain(crate::link_sets::children_in_order(world, root))
            .all(|prim| world.objects.sitters(prim).is_empty())
}

/// The grid offsets of the neighbours of the region at `index` an object
/// may cross into: every region of the grid that touches it, whatever its
/// viewers are told of them.
pub(crate) fn neighbour_offsets(core: &GridCore, index: usize) -> BTreeSet<(i8, i8)> {
    let Some(here) = core.region(index) else {
        return BTreeSet::new();
    };
    (0..)
        .map_while(|other| core.region(other))
        .filter_map(|there| {
            let step = |from: u32, to: u32| -> Option<i8> {
                if to == from {
                    Some(0)
                } else if from.checked_add(1) == Some(to) {
                    Some(1)
                } else if to.checked_add(1) == Some(from) {
                    Some(-1)
                } else {
                    None
                }
            };
            Some((
                step(here.config.grid_x, there.config.grid_x)?,
                step(here.config.grid_y, there.config.grid_y)?,
            ))
        })
        .filter(|offset| *offset != (0, 0))
        .collect()
}

/// One prim of a crossing linkset, as it left.
#[derive(Debug)]
struct Prim {
    /// Its record.
    object: Object,
    /// What it contains.
    contents: TaskInventory,
    /// What its scripts last wrote of it.
    scripted: Option<crate::prim_state::Scripted>,
    /// Its seat settings.
    seat: Option<sl_lsl_runtime::vm::seating::Seat>,
    /// Its scripts, saved as they left.
    scripts: BTreeMap<sl_proto::InventoryKey, sl_lsl_runtime::vm::SavedScript>,
}

/// A linkset on its way to a neighbour.
#[derive(Debug)]
struct Crossing {
    /// The prims, the root first, the children in link order.
    prims: Vec<Prim>,
    /// What the region's scripts kept of the object as a whole.
    held: crate::scripts::ObjectData,
    /// The root's physics.
    physics: crate::physics::CarriedPhysics,
    /// The grid offset of the region it goes to.
    offset: (i8, i8),
    /// The rules of the grid it crosses on.
    policy: ObjectCrossingPolicy,
    /// When it left.
    left_at: Instant,
}

/// Carries every object filed to cross in the region at `index` into the
/// neighbour it stands in ([`ObjectCrossing::depart`]). Runs between ticks,
/// each world locked in turn and never two at once.
pub(crate) async fn cross_departures(core: &GridCore, index: usize) {
    let Some(region) = core.region(index) else {
        return;
    };
    let departures = {
        let mut world = region.world.lock();
        release_teleports(&mut world);
        std::mem::take(&mut world.crossing.departures)
    };
    for root in departures {
        let now = (core.clock)();
        let Some(crossing) = pack(&mut region.world.lock(), root, now) else {
            continue;
        };
        for prim in &crossing.prims {
            let _sent = region.changes.send(RegionUpdate {
                source: crate::scripts::REGION_SOURCE,
                change: RegionChange::Killed(prim.object.local_id),
            });
        }
        let Some(destination) = destination_of(core, index, crossing.offset) else {
            tracing::error!(
                ?root,
                "an object crossed towards a region the grid does not have"
            );
            continue;
        };
        let change = change_bits(core, destination, &crossing).await;
        let Some(there) = core.region(destination) else {
            continue;
        };
        let records = unpack(
            &mut there.world.lock(),
            crossing,
            there.handle(),
            change,
            now,
        );
        for record in records {
            let _sent = there.changes.send(RegionUpdate {
                source: crate::scripts::REGION_SOURCE,
                change: RegionChange::Rezzed(Box::new(record)),
            });
        }
    }
}

/// The index of the region `offset` grid steps from the one at `index`.
fn destination_of(core: &GridCore, index: usize, offset: (i8, i8)) -> Option<usize> {
    let here = core.region(index)?;
    let x = here.config.grid_x.checked_add_signed(i32::from(offset.0))?;
    let y = here.config.grid_y.checked_add_signed(i32::from(offset.1))?;
    core.region_by_handle(sl_wire::RegionHandle::from_grid(x, y))
}

/// What the scripts of `crossing` hear as it arrives in the region at
/// `destination`: `CHANGED_REGION`, with `CHANGED_TELEPORT` on a grid that
/// takes it from the owner's presence there, where that last came by a login
/// or a teleport.
async fn change_bits(core: &GridCore, destination: usize, crossing: &Crossing) -> i32 {
    let region = sl_lsl_runtime::vm::CHANGED_REGION;
    if !crossing.policy.teleport_bit_from_owner {
        return region;
    }
    let Some(sl_proto::OwnerKey::Agent(owner)) = crossing
        .prims
        .first()
        .and_then(|root| root.object.properties.as_ref())
        .map(|properties| properties.owner)
    else {
        return region;
    };
    let Some(presence) = core.session_of(owner, destination).await else {
        return region;
    };
    let arrived = presence.state.lock().await.arrived_by;
    match arrived {
        Some(AgentArrival::Login | AgentArrival::Teleport) => {
            region | sl_lsl_runtime::vm::CHANGED_TELEPORT
        }
        Some(AgentArrival::Crossing) | None => region,
    }
}

/// Takes the linkset whose root is `root` out of `world`, if it is still
/// here, unworn, nobody sits on it and it stands past an edge with a
/// neighbour beyond: its prims with all the region kept of them, and its
/// scripts as they stood.
fn pack(world: &mut SceneFixtures, root: RegionLocalObjectId, now: Instant) -> Option<Crossing> {
    let record = world.objects.get(root)?;
    let position = record.motion.position.clone();
    if record.parent_id != RegionLocalObjectId(0) || !may_cross(world, root, &position) {
        return None;
    }
    let offset = ObjectCrossing::offset_of(&position);
    let members: Vec<RegionLocalObjectId> = std::iter::once(root)
        .chain(crate::link_sets::children_in_order(world, root))
        .collect();
    let root_key = world.objects.get(root)?.full_id;
    let keys: Vec<ObjectKey> = members
        .iter()
        .filter_map(|member| world.objects.get(*member).map(|object| object.full_id))
        .collect();
    let policy = world.crossing.policy;
    let held = world.script_instances.take_object_data(root_key, &keys);
    let physics = world.physics.take_object(root_key);
    let mut prims = Vec::with_capacity(members.len());
    for member in members {
        let Some(mut object) = world.objects.get(member).cloned() else {
            continue;
        };
        if let Some(properties) = world.properties_of(member) {
            object.properties = Some(properties);
        }
        let contents = world.objects.contents(member).cloned().unwrap_or_default();
        let scripted = world.objects.scripted(member).cloned();
        let seat = world.objects.seat_settings(member).cloned();
        let scripts = world.script_instances.save_prim(object.full_id, true);
        let _removed = world.remove_object(member);
        prims.push(Prim {
            object,
            contents,
            scripted,
            seat,
            scripts,
        });
    }
    Some(Crossing {
        prims,
        held,
        physics,
        offset,
        policy,
        left_at: now,
    })
}

/// Puts `crossing` into `world`, the region whose handle is `region_handle`,
/// under the same full ids and local ids of this region's minting, where it
/// stands on this side of the edge it crossed; its scripts brought back, each
/// raised `changed(change)`. The records, the root first.
fn unpack(
    world: &mut SceneFixtures,
    crossing: Crossing,
    region_handle: sl_wire::RegionHandle,
    change: i32,
    now: Instant,
) -> Vec<Object> {
    let ids: Vec<RegionLocalObjectId> = crossing
        .prims
        .iter()
        .map(|_prim| world.mint_local_id())
        .collect();
    let Some(root_id) = ids.first().copied() else {
        return Vec::new();
    };
    let shift = |at: f32, step: i8| at - f32::from(step) * REGION_SIDE_M;
    let away = now.saturating_duration_since(crossing.left_at);
    let mut records = Vec::with_capacity(ids.len());
    for (prim, id) in crossing.prims.iter().zip(&ids) {
        let mut object = prim.object.clone();
        object.local_id = *id;
        object.region_handle = region_handle;
        if *id == root_id {
            object.parent_id = RegionLocalObjectId(0);
            object.motion.position.x = shift(object.motion.position.x, crossing.offset.0);
            object.motion.position.y = shift(object.motion.position.y, crossing.offset.1);
        } else {
            object.parent_id = root_id;
        }
        records.push(object);
    }
    world.objects.extend(records.iter().cloned());
    let children: Vec<RegionLocalObjectId> = ids.iter().skip(1).copied().collect();
    if !children.is_empty()
        && let Some(order) = world.objects.link_order_mut(root_id)
    {
        order.children = Some(children);
    }
    for (prim, record) in crossing.prims.into_iter().zip(&records) {
        if let Some(mut scripted) = prim.scripted {
            scripted.written.local_id = record.local_id;
            scripted.written.parent_id = record.parent_id;
            scripted.written.region_handle = region_handle;
            scripted.written.motion.position = record.motion.position.clone();
            world.objects.set_scripted(record.local_id, scripted);
        }
        if let Some(seat) = prim.seat
            && let Some(settings) = world.objects.seat_settings_mut(record.local_id)
        {
            *settings = seat;
        }
        let mut scripts = prim.scripts;
        for item in prim
            .contents
            .items
            .iter()
            .filter(|item| item.inv_type == sl_proto::InventoryType::Script)
        {
            world.script_instances.travel(
                record.full_id,
                item.item_id,
                scripts.remove(&item.item_id),
                away,
                change,
            );
        }
        if world
            .objects
            .set_contents(record.local_id, prim.contents)
            .is_err()
        {
            tracing::error!(
                local_id = record.local_id.0,
                "a crossing prim is not in the region"
            );
        }
    }
    if let Some(root) = records.first() {
        world
            .script_instances
            .restore_object_data(root.full_id, crossing.held);
        world.physics.restore_object(root.full_id, crossing.physics);
    }
    tracing::debug!(local_ids = ?ids, "an object crossed into the region");
    records
}

#[cfg(test)]
mod test {
    use super::*;
    use pretty_assertions::assert_eq;

    /// A policy with Second Life's reach and a neighbour to the east.
    fn east_only() -> ObjectCrossing {
        ObjectCrossing {
            policy: crate::ImitatedGrid::SecondLife.object_crossing_policy(),
            neighbours: BTreeSet::from([(1, 0)]),
            departures: Vec::new(),
            held: Vec::new(),
        }
    }

    fn at(x: f32, y: f32) -> Vector {
        Vector { x, y, z: 30.0 }
    }

    #[test]
    fn a_point_past_an_edge_enters_only_a_neighbour_there() {
        let crossing = east_only();
        assert!(crossing.enters(&at(258.0, 128.0)));
        assert!(!crossing.enters(&at(128.0, 258.0)));
        assert!(!crossing.enters(&at(-2.0, 128.0)));
        assert!(!crossing.enters(&at(258.0, 258.0)));
        assert!(!crossing.enters(&at(128.0, 128.0)));
    }

    #[test]
    fn region_pos_reaches_ten_metres_on_second_life_and_nowhere_on_opensim() {
        let crossing = east_only();
        assert!(crossing.region_pos_reaches(&at(265.0, 128.0)));
        assert!(!crossing.region_pos_reaches(&at(267.0, 128.0)));
        let opensim = ObjectCrossing {
            policy: crate::ImitatedGrid::OpenSim.object_crossing_policy(),
            ..east_only()
        };
        assert!(!opensim.region_pos_reaches(&at(258.0, 128.0)));
    }

    #[test]
    fn a_departure_is_filed_once() {
        let mut crossing = east_only();
        crossing.depart(RegionLocalObjectId(7));
        crossing.depart(RegionLocalObjectId(7));
        assert_eq!(crossing.departures, vec![RegionLocalObjectId(7)]);
    }
}
