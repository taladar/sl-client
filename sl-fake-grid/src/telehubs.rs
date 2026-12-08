//! A region's telehub: the object arrivals are routed to, its spawn points,
//! and the estate commands that set it up.
//!
//! The record is OpenSim's (`RegionSettings.TelehubObject` and its
//! `SpawnPoint` list), since Second Life's side of it is not measured: no test
//! avatar holds estate rights on aditi. A spawn point is not a position but a
//! bearing from the telehub — a yaw, a pitch and a distance in the telehub's
//! own frame — so it moves and turns with the object; and the telehub is named
//! by the id of its linkset's root, so it is gone once that object is
//! (OpenSim's `GetSceneObjectGroup` finding nothing).
//!
//! Three things read it:
//!
//! - **the estate's `telehub` methods** (`answer_telehub_request`): an
//!   estate manager connects an object, adds and removes spawn points and
//!   reads the record back as a `TelehubInfo`, which OpenSim sends after every
//!   one of them; anybody else is answered with nothing, as both grids answer
//!   a resident (the `estate` census's `refuse_telehub`);
//! - **Set Home** (`agent_requests::set_home`): OpenSim lets anybody
//!   set home on the parcel holding the telehub
//!   (`LandManagementModule.ClientOnSetHome`'s rule (d));
//! - **arrivals** (`routed_arrival`, `routed_local_teleport`): a region
//!   whose estate does not allow direct teleport lands a login, a teleport to
//!   a location and a landmark teleport at the spawn point closest to where it
//!   asked (OpenSim's `CheckAndAdjustTelehub` with its default
//!   `SpawnPointRouting = closest`). The local OpenSim's estate allows direct
//!   teleport, so it routes nobody, and the fake grid's stock estate does the
//!   same.
//!
//! The world map's telehub items are the `world_map` module's, read off
//! `hub_mark`.

use std::time::Instant;

use sl_proto::{RegionLocalObjectId, ServerEvent, SimSession, TelehubInfo};
use sl_types::key::ObjectKey;
use sl_types::lsl::{Rotation, Vector};

use crate::world::SceneFixtures;

/// One spawn point of a telehub: where an arrival lands, as a bearing and a
/// distance from the telehub in its own frame (OpenSim's `SpawnPoint`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpawnPoint {
    /// The bearing about the telehub's up axis, in radians from its forward
    /// axis.
    pub yaw: f32,
    /// The elevation, in radians, negative above the telehub's horizontal.
    pub pitch: f32,
    /// How far from the telehub, in metres.
    pub distance: f32,
}

impl SpawnPoint {
    /// The spawn point at the region position `point`, for a telehub at
    /// `hub` turned by `turn` (`SpawnPoint.SetLocation`).
    #[must_use]
    pub fn toward(hub: &Vector, turn: &Rotation, point: &Vector) -> Self {
        let offset = Vector {
            x: point.x - hub.x,
            y: point.y - hub.y,
            z: point.z - hub.z,
        };
        let distance = length(&offset);
        if distance <= f32::EPSILON {
            return Self {
                yaw: 0.0,
                pitch: 0.0,
                distance,
            };
        }
        let local = crate::object_edits::rotate(&inverse(turn), &offset);
        let level = local.x.hypot(local.y);
        Self {
            yaw: local.y.atan2(local.x),
            pitch: -local.z.atan2(level),
            distance,
        }
    }

    /// The offset from its telehub this spawn point names, in the telehub's
    /// own frame: what a `TelehubInfo` lists (`GetLocation(Vector3.Zero,
    /// Quaternion.Identity)`).
    #[must_use]
    pub fn offset(&self) -> Vector {
        let (yaw_sin, yaw_cos) = self.yaw.sin_cos();
        let (pitch_sin, pitch_cos) = self.pitch.sin_cos();
        Vector {
            x: pitch_cos * yaw_cos * self.distance,
            y: pitch_cos * yaw_sin * self.distance,
            z: -pitch_sin * self.distance,
        }
    }

    /// The region position this spawn point names for a telehub at `hub`
    /// turned by `turn` (`SpawnPoint.GetLocation`).
    #[must_use]
    pub fn location(&self, hub: &Vector, turn: &Rotation) -> Vector {
        let turned = crate::object_edits::rotate(turn, &self.offset());
        Vector {
            x: hub.x + turned.x,
            y: hub.y + turned.y,
            z: hub.z + turned.z,
        }
    }
}

/// A region's telehub: which object it is and where it lands arrivals.
#[derive(Debug, Clone, PartialEq)]
pub struct Telehub {
    /// The full id of the telehub's linkset root.
    pub object: ObjectKey,
    /// Its spawn points, in the order they were added.
    pub spawn_points: Vec<SpawnPoint>,
}

/// The telehub's object as the region holds it now.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HubMark {
    /// The object's full id.
    pub(crate) object: ObjectKey,
    /// The object's region-local id.
    pub(crate) local_id: RegionLocalObjectId,
    /// The object's name.
    pub(crate) name: String,
    /// Where it stands in the region.
    pub(crate) position: Vector,
    /// How it is turned.
    pub(crate) rotation: Rotation,
}

/// The region's telehub object, where the region has a telehub and still
/// holds its object as a linkset's root.
pub(crate) fn hub_mark(world: &SceneFixtures) -> Option<HubMark> {
    let telehub = world.telehub.as_ref()?;
    let object = world.objects.get_by_key(telehub.object)?;
    if object.parent_id.0 != 0 {
        return None;
    }
    let name = world
        .properties_of(object.local_id)
        .map(|record| record.name)
        .unwrap_or_default();
    Some(HubMark {
        object: telehub.object,
        local_id: object.local_id,
        name,
        position: object.motion.position.clone(),
        rotation: object.motion.rotation.clone(),
    })
}

/// The region's telehub as a `TelehubInfo` states it: its object and the
/// offsets of its spawn points, or the empty record of a region with none
/// (`EstateManagementModule.SendTelehubInfo`).
#[must_use]
pub fn info(world: &SceneFixtures) -> TelehubInfo {
    match (hub_mark(world), world.telehub.as_ref()) {
        (Some(mark), Some(telehub)) => TelehubInfo {
            object_id: Some(mark.object),
            object_name: mark.name,
            position: mark.position,
            rotation: mark.rotation,
            spawn_points: telehub
                .spawn_points
                .iter()
                .map(SpawnPoint::offset)
                .collect(),
        },
        _ => TelehubInfo {
            object_id: None,
            object_name: String::new(),
            position: sl_lsl_runtime::ZERO_VECTOR,
            rotation: identity(),
            spawn_points: Vec::new(),
        },
    }
}

/// Whether the parcel covering `(x, y)` holds the region's telehub: whether
/// the telehub's position, cut to whole metres, is on the same parcel
/// (`ILandObject.ContainsPoint((int)X, (int)Y)`).
pub(crate) fn on_telehub_parcel(world: &SceneFixtures, x: f32, y: f32) -> bool {
    let Some(mark) = hub_mark(world) else {
        return false;
    };
    let (Some(here), Some(hub)) = (
        world.parcel_at(x, y).map(|parcel| parcel.local_id),
        world
            .parcel_at(mark.position.x.trunc(), mark.position.y.trunc())
            .map(|parcel| parcel.local_id),
    ) else {
        return false;
    };
    here == hub
}

/// Where the region's telehub lands an arrival that asked for `aim`, on a
/// region whose estate does not allow direct teleport: the spawn point
/// closest to it, or the telehub itself where it has none
/// (`ScenePresence.CheckAndAdjustTelehub`, `closest`). [`None`] where the
/// region routes nobody: its estate allows direct teleport, or it has no
/// telehub.
///
/// Who is routed is the caller's: a login, a teleport to a location and a
/// landmark teleport ([`routes`]), whoever is arriving, estate managers too.
/// A banned parcel's spawn point is not skipped, since the fake grid keeps
/// nobody off a parcel (`server-fake-grid-parcel-access-enforcement`).
pub(crate) fn routed_arrival(world: &SceneFixtures, aim: &Vector) -> Option<Vector> {
    let mark = routing_hub(world)?;
    let spawns = spawn_locations(world, &mark);
    if spawns.is_empty() {
        return Some(mark.position);
    }
    closest(spawns, aim)
}

/// What a teleport within the region comes to on a region whose estate does
/// not allow direct teleport (`ScenePresence.CheckLocalTPLandingPoint`): the
/// spawn point closest to `aim` — the region's centre at `aim`'s height for a
/// telehub with none — or a refusal where that is further from `aim` than
/// `standing`. [`None`] where the telehub has no say: the region allows direct
/// teleport or has no telehub, the agent manages the estate, or the teleport
/// is an accepted lure.
pub(crate) fn routed_local_teleport(
    world: &SceneFixtures,
    (standing, aim): (&Vector, &Vector),
    estate_manager: bool,
    flags: u32,
) -> Option<LocalRouting> {
    if estate_manager || flags & sl_types::map::TeleportFlags::VIA_LURE != 0 {
        return None;
    }
    let mark = routing_hub(world)?;
    let spawns = spawn_locations(world, &mark);
    let spawn = if spawns.is_empty() {
        Vector {
            x: 128.0,
            y: 128.0,
            z: aim.z,
        }
    } else {
        closest(spawns, aim)?
    };
    if distance_squared(standing, aim) < distance_squared(&spawn, aim) {
        return Some(LocalRouting::NoCloser);
    }
    Some(LocalRouting::To(spawn))
}

/// What a telehub makes of a teleport within its region
/// ([`routed_local_teleport`]).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum LocalRouting {
    /// The teleport lands at this spawn point.
    To(Vector),
    /// The teleport fails: no spawn point is closer to its aim than the agent
    /// already stands.
    NoCloser,
}

/// Whether a teleport arriving with `flags` is one a telehub routes: a login,
/// a teleport to a location or a landmark teleport, and not a home teleport or
/// an accepted lure (`TeleHubTPFlags` and `ViaLandmark`, with OpenSim's
/// `TelehubAllowLandmark` off as it is by default).
pub(crate) const fn routes(flags: u32) -> bool {
    use sl_types::map::TeleportFlags;
    flags & (TeleportFlags::VIA_HOME | TeleportFlags::VIA_LURE) == 0
        && flags
            & (TeleportFlags::VIA_LOGIN | TeleportFlags::VIA_LOCATION | TeleportFlags::VIA_LANDMARK)
            != 0
}

/// The telehub of a region whose estate does not allow direct teleport.
fn routing_hub(world: &SceneFixtures) -> Option<HubMark> {
    if world
        .estate
        .flags
        .contains(sl_proto::RegionFlags::ALLOW_DIRECT_TELEPORT)
    {
        return None;
    }
    hub_mark(world)
}

/// Where each of the telehub's spawn points is in the region.
fn spawn_locations(world: &SceneFixtures, mark: &HubMark) -> Vec<Vector> {
    world
        .telehub
        .iter()
        .flat_map(|telehub| telehub.spawn_points.iter())
        .map(|spawn| spawn.location(&mark.position, &mark.rotation))
        .collect()
}

/// The one of `spawns` closest to `aim`, the first of equals.
fn closest(spawns: Vec<Vector>, aim: &Vector) -> Option<Vector> {
    spawns
        .into_iter()
        .fold(None, |best: Option<Vector>, spawn| match best {
            Some(best) if distance_squared(&best, aim) <= distance_squared(&spawn, aim) => {
                Some(best)
            }
            _ => Some(spawn),
        })
}

/// Answers one drained [`ServerEvent`] of the estate's `telehub` method for
/// an agent who manages the estate or not, as OpenSim's
/// `EstateManagementModule.HandleOnEstateManageTelehub` answers it: the
/// change, then the record as it now stands — and nothing to anybody else,
/// nor to a request naming an object the region does not have, nor to a
/// removal of a spawn point the telehub does not have (OpenSim's `RemoveAt`
/// throws before the answer). Anything else is left alone.
pub(crate) fn answer_telehub_request(
    world: &mut SceneFixtures,
    estate_manager: bool,
    sim: &mut SimSession,
    event: &ServerEvent,
    now: Instant,
) {
    let telehub_method = matches!(
        event,
        ServerEvent::RequestTelehubInfo
            | ServerEvent::ConnectTelehub { .. }
            | ServerEvent::DisconnectTelehub
            | ServerEvent::AddTelehubSpawnPoint { .. }
            | ServerEvent::RemoveTelehubSpawnPoint { .. }
    );
    // The gate is the first thing OpenSim reads (`CanIssueEstateCommand`).
    if !telehub_method || !estate_manager {
        return;
    }
    let answered = match event {
        ServerEvent::RequestTelehubInfo => true,
        ServerEvent::ConnectTelehub { object_local_id } => connect(world, *object_local_id),
        ServerEvent::DisconnectTelehub => {
            world.telehub = None;
            true
        }
        ServerEvent::AddTelehubSpawnPoint { object_local_id } => {
            add_spawn_point(world, *object_local_id)
        }
        ServerEvent::RemoveTelehubSpawnPoint { spawn_index } => {
            remove_spawn_point(world, *spawn_index)
        }
        _other => false,
    };
    if !answered {
        return;
    }
    if let Err(error) = sim.send_telehub_info(&info(world), now) {
        tracing::warn!("answering a telehub request failed: {error}");
    }
}

/// Makes the linkset of the prim `local_id` the region's telehub, with no
/// spawn points (`TelehubManager.Connect`); `false` for a prim the region
/// does not have.
fn connect(world: &mut SceneFixtures, local_id: RegionLocalObjectId) -> bool {
    if !world.objects.contains(local_id) {
        return false;
    }
    let root = world.root_of(local_id);
    let Some(object) = world.objects.get(root).map(|root| root.full_id) else {
        return false;
    };
    world.telehub = Some(Telehub {
        object,
        spawn_points: Vec::new(),
    });
    true
}

/// Adds a spawn point where the prim `local_id` stands
/// (`TelehubManager.AddSpawnPoint`), where the region has a telehub; `false`
/// for a prim the region does not have.
fn add_spawn_point(world: &mut SceneFixtures, local_id: RegionLocalObjectId) -> bool {
    if !world.objects.contains(local_id) {
        return false;
    }
    let point = crate::touches::prim_position(world, local_id);
    let Some(mark) = hub_mark(world) else {
        return true;
    };
    if let Some(telehub) = world.telehub.as_mut() {
        telehub
            .spawn_points
            .push(SpawnPoint::toward(&mark.position, &mark.rotation, &point));
    }
    true
}

/// Removes the spawn point at `index` (`TelehubManager.RemoveSpawnPoint`),
/// where the region has a telehub; `false` for an index it has no spawn point
/// at.
fn remove_spawn_point(world: &mut SceneFixtures, index: u32) -> bool {
    let Some(telehub) = world.telehub.as_mut() else {
        return true;
    };
    let Ok(index) = usize::try_from(index) else {
        return false;
    };
    if index >= telehub.spawn_points.len() {
        return false;
    }
    let _removed = telehub.spawn_points.remove(index);
    true
}

/// The length of `vector`.
fn length(vector: &Vector) -> f32 {
    distance_squared(vector, &sl_lsl_runtime::ZERO_VECTOR).sqrt()
}

/// The square of the distance between `left` and `right`.
fn distance_squared(left: &Vector, right: &Vector) -> f32 {
    let (x, y, z) = (left.x - right.x, left.y - right.y, left.z - right.z);
    x.mul_add(x, y.mul_add(y, z * z))
}

/// `turn` the other way round.
const fn inverse(turn: &Rotation) -> Rotation {
    Rotation {
        x: -turn.x,
        y: -turn.y,
        z: -turn.z,
        s: turn.s,
    }
}

/// No turn at all.
const fn identity() -> Rotation {
    Rotation {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        s: 1.0,
    }
}

#[cfg(test)]
mod test {
    use pretty_assertions::assert_eq;

    use super::*;

    /// A vector of three components.
    const fn at(x: f32, y: f32, z: f32) -> Vector {
        Vector { x, y, z }
    }

    /// Whether `left` and `right` agree to a millimetre.
    fn near(left: &Vector, right: &Vector) -> bool {
        distance_squared(left, right) < 1e-6
    }

    /// The live Default Region's spawn point, as the local OpenSim stores it
    /// (`spawn_points`: yaw −0.7934522, pitch 0, distance 3.775838), lands
    /// where its numbers say, and a spawn point made from that place gives
    /// them back.
    #[test]
    fn a_spawn_point_is_a_bearing_from_the_telehub() {
        let hub = at(129.886_26, 128.691_2, 21.25);
        let spawn = SpawnPoint {
            yaw: -0.793_452_2,
            pitch: 0.0,
            distance: 3.775_838,
        };
        let place = spawn.location(&hub, &identity());
        assert!(near(&place, &at(132.534_6, 125.999_9, 21.25)), "{place:?}");
        let again = SpawnPoint::toward(&hub, &identity(), &place);
        assert!((again.yaw - spawn.yaw).abs() < 1e-4, "{again:?}");
        assert!(again.pitch.abs() < 1e-4, "{again:?}");
        assert!((again.distance - spawn.distance).abs() < 1e-4, "{again:?}");
    }

    /// A spawn point turns with its telehub: one 2 m ahead of a telehub
    /// turned a quarter about its up axis is 2 m along the region's +Y, and
    /// one 2 m above it has a pitch of a negative quarter turn.
    #[test]
    fn a_spawn_point_turns_with_its_telehub() {
        let hub = at(100.0, 100.0, 20.0);
        let half = core::f32::consts::FRAC_PI_4;
        let quarter = Rotation {
            x: 0.0,
            y: 0.0,
            z: half.sin(),
            s: half.cos(),
        };
        let ahead = SpawnPoint {
            yaw: 0.0,
            pitch: 0.0,
            distance: 2.0,
        };
        assert!(near(
            &ahead.location(&hub, &quarter),
            &at(100.0, 102.0, 20.0)
        ));
        let made = SpawnPoint::toward(&hub, &quarter, &at(100.0, 102.0, 20.0));
        assert!(made.yaw.abs() < 1e-4, "{made:?}");
        let above = SpawnPoint::toward(&hub, &identity(), &at(100.0, 100.0, 22.0));
        assert!(
            (above.pitch + core::f32::consts::FRAC_PI_2).abs() < 1e-4,
            "{above:?}"
        );
        assert!(near(&above.offset(), &at(0.0, 0.0, 2.0)));
    }

    /// Only a login, a location and a landmark teleport are routed.
    #[test]
    fn a_telehub_routes_logins_locations_and_landmarks() {
        use sl_types::map::TeleportFlags;
        assert!(routes(TeleportFlags::VIA_LOGIN));
        assert!(routes(TeleportFlags::VIA_LOCATION));
        assert!(routes(TeleportFlags::VIA_LANDMARK));
        assert!(!routes(TeleportFlags::VIA_HOME));
        assert!(!routes(
            TeleportFlags::VIA_LURE | TeleportFlags::VIA_LOCATION
        ));
        assert!(!routes(0));
    }

    /// The stock region with its scripted box as the telehub, two spawn
    /// points 4 m east and west of it, and an estate that does or does not
    /// allow direct teleport.
    fn hub_world(direct: bool) -> SceneFixtures {
        let mut world = crate::scenario::default_world();
        let hub = crate::scenario::STOCK_SCRIPTED_OBJECT_POSITION;
        let east = at(hub.x + 4.0, hub.y, hub.z);
        let west = at(hub.x - 4.0, hub.y, hub.z);
        world.telehub = Some(Telehub {
            object: crate::scenario::stock_scripted_object(),
            spawn_points: vec![
                SpawnPoint::toward(&hub, &identity(), &east),
                SpawnPoint::toward(&hub, &identity(), &west),
            ],
        });
        let flags = world
            .estate
            .flags
            .with(sl_proto::RegionFlags::ALLOW_DIRECT_TELEPORT, direct);
        world.set_estate_flags(flags);
        world
    }

    /// A region that allows direct teleport routes nobody; one that does not
    /// lands an arrival at the spawn point closest to its aim, and fails a
    /// teleport within it that the spawn point brings no closer — but for an
    /// estate manager's and an accepted lure.
    #[test]
    fn a_telehub_routes_only_where_direct_teleport_is_off() {
        use sl_types::map::TeleportFlags;
        let hub = crate::scenario::STOCK_SCRIPTED_OBJECT_POSITION;
        let far_east = at(hub.x + 50.0, hub.y, hub.z);
        let open = hub_world(true);
        assert_eq!(routed_arrival(&open, &far_east), None);
        let closed = hub_world(false);
        assert!(matches!(
            routed_arrival(&closed, &far_east),
            Some(spawn) if near(&spawn, &at(hub.x + 4.0, hub.y, hub.z))
        ));
        let flags = TeleportFlags::VIA_LOCATION;
        let standing = at(hub.x - 30.0, hub.y, hub.z);
        assert!(matches!(
            routed_local_teleport(&closed, (&standing, &far_east), false, flags),
            Some(LocalRouting::To(spawn)) if near(&spawn, &at(hub.x + 4.0, hub.y, hub.z))
        ));
        let close_by = at(hub.x + 49.0, hub.y, hub.z);
        assert_eq!(
            routed_local_teleport(&closed, (&close_by, &far_east), false, flags),
            Some(LocalRouting::NoCloser)
        );
        assert_eq!(
            routed_local_teleport(&closed, (&close_by, &far_east), true, flags),
            None
        );
        assert_eq!(
            routed_local_teleport(
                &closed,
                (&close_by, &far_east),
                false,
                TeleportFlags::VIA_LURE
            ),
            None
        );
    }

    /// The `TelehubInfo` names the object and lists each spawn point's offset
    /// in its frame; the region's one parcel holds the telehub; and a telehub
    /// whose object is gone is no telehub.
    #[test]
    fn the_record_names_the_object_and_its_offsets() {
        let mut world = hub_world(true);
        let record = info(&world);
        assert_eq!(
            record.object_id,
            Some(crate::scenario::stock_scripted_object())
        );
        assert_eq!(record.spawn_points.len(), 2);
        assert!(
            record
                .spawn_points
                .first()
                .is_some_and(|offset| near(offset, &at(4.0, 0.0, 0.0)))
        );
        assert!(on_telehub_parcel(&world, 10.0, 240.0));
        let _gone = world
            .objects
            .remove(crate::scenario::STOCK_SCRIPTED_OBJECT_LOCAL_ID);
        assert_eq!(info(&world).object_id, None);
        assert!(!on_telehub_parcel(&world, 10.0, 240.0));
    }

    /// The closest of several spawn points is the one taken.
    #[test]
    fn the_closest_spawn_point_is_taken() {
        let spawns = vec![
            at(10.0, 10.0, 0.0),
            at(20.0, 20.0, 0.0),
            at(30.0, 30.0, 0.0),
        ];
        assert_eq!(
            closest(spawns, &at(21.0, 19.0, 0.0)),
            Some(at(20.0, 20.0, 0.0))
        );
        assert_eq!(closest(Vec::new(), &at(0.0, 0.0, 0.0)), None);
    }
}
