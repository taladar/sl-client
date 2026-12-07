//! Objects that leave a region without their owner taking them, and what the
//! owner is told: a return by somebody with rights over the land, a parcel's
//! auto-return, and the instant message every return is followed by.
//!
//! `object-rez-derez` and `object-rez-land` measured them on both grids
//! (`book/src/gridspec/building.md` § Land that says no). A return files the
//! object in its **owner's** Lost And Found, whoever made it — an inventory
//! that is another session's, in another region, or nobody's while its owner
//! is away. So a derez does not file somebody else's object itself: it hands
//! the item to the region ([`Returns::file`]), and the region's tick hands it
//! on to the owner's session wherever that is, or to the inventory the
//! owner's last session left ([`crate::inventory::Inventories::file`]).
//!
//! The rest is the region's own clock, the physics clock every tick advances
//! ([`housekeep`]): a temporary object's minute ([`crate::temporary`]), a
//! parcel's auto-return time, and on OpenSim the frame counts its sweeps go
//! by ([`Sweeps`]). Every one of them is counted in the region's **object
//! minute** ([`RegionConfig::object_minute`](crate::RegionConfig)), sixty
//! seconds unless a test shortens it: a minute is too long for `cargo test`.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use sl_proto::{InventoryItem, RegionLocalObjectId, Vector};
use sl_types::key::{AgentKey, InventoryFolderKey, ObjectKey, OwnerKey};

use crate::imitates::{ReturnNotice, ReturnNotices, RezPolicy, Sweeps};
use crate::world::{RegionChange, SceneFixtures};

/// A minute as the live grids count it: what a region's object minute
/// stands for.
pub(crate) const MINUTE: Duration = Duration::from_secs(60);

/// OpenSim's frame (`Scene.FrameTime`, 0.0908 s by default), which its
/// sweeps are counted in.
const OPENSIM_FRAME: Duration = Duration::from_micros(90_800);

/// How many frames apart OpenSim sweeps its expired temporary objects away
/// (`m_update_temp_cleaning`).
const TEMPORARY_SWEEP_FRAMES: u32 = 180;

/// How many frames apart OpenSim backs a region up (`m_update_backup`): when
/// it looks for objects due an auto-return and sends the notices of every
/// return since the last.
const BACKUP_FRAMES: u32 = 200;

/// Why an object went back to its owner, which is what its notice says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReturnReason {
    /// Its owner returned it.
    ByItsOwner,
    /// Somebody with a right over the land it stood on returned it.
    ByTheLand {
        /// Who, by name.
        by: String,
    },
    /// The parcel it stood on returns other people's objects after a time,
    /// and the time was up.
    AutoReturn,
    /// It was moved out of the world (Second Life's
    /// [`OutOfWorld::Returned`](crate::imitates::OutOfWorld::Returned)).
    OffWorld,
}

/// A return its owner has yet to be told of.
#[derive(Debug, Clone)]
pub(crate) struct Notice {
    /// Whose inventory the object went to.
    pub(crate) owner: AgentKey,
    /// The object's name.
    pub(crate) name: String,
    /// Where it stood.
    pub(crate) at: Vector,
    /// The name of the parcel it stood on.
    pub(crate) parcel: String,
    /// Why it went.
    pub(crate) reason: ReturnReason,
}

/// What the region holds of its returns between ticks, and its clocks.
#[derive(Debug, Clone, Default)]
pub(crate) struct Returns {
    /// Items filed for an owner whose inventory is not the session's that
    /// made them, each with its owner, to be handed on.
    filings: Vec<(AgentKey, InventoryItem)>,
    /// Returns nobody has been told of yet.
    notices: Vec<Notice>,
    /// When, on the physics clock, the region first held each object at its
    /// root: the time an auto-return counts from (OpenSim's
    /// `SceneObjectPart.Rezzed`).
    rezzed: BTreeMap<ObjectKey, Duration>,
    /// When OpenSim's last backup was, on the physics clock.
    last_backup: Duration,
    /// When OpenSim's last sweep of temporary objects was.
    last_temporary_sweep: Duration,
}

impl Returns {
    /// Hands `item`, an object of `owner`'s that was returned, to the region,
    /// to be filed in the owner's Lost And Found wherever the owner is.
    pub(crate) fn file(&mut self, owner: AgentKey, item: InventoryItem) {
        self.filings.push((owner, item));
    }

    /// Notes a return its owner is to be told of, when the grid tells it.
    pub(crate) fn tell(&mut self, notice: Notice) {
        self.notices.push(notice);
    }
}

/// What a region's tick did by itself: the changes its sessions are to be
/// told, the items to file in owners' inventories and the notices to send.
#[derive(Debug, Default)]
pub(crate) struct Housekept {
    /// What the region's sessions are to be told.
    pub(crate) changes: Vec<RegionChange>,
    /// Each returned object's item, with the owner it is filed for.
    pub(crate) filings: Vec<(AgentKey, InventoryItem)>,
    /// The instant messages telling owners of their returned objects.
    pub(crate) notices: Vec<sl_proto::InstantMessage>,
}

/// What filing a returned object needs beyond the region: where its body is
/// written, whether its item names it, and the grid's id mint.
pub(crate) struct Filer<'a> {
    /// The grid's assets.
    pub(crate) assets: &'a crate::assets::GridAssets,
    /// Whether a filed object's item names its body.
    pub(crate) object_assets: crate::assets::ObjectAssetPolicy,
    /// The grid's id mint.
    pub(crate) mint: &'a dyn Fn() -> uuid::Uuid,
}

/// What a region's housekeeping needs to know beyond the region itself.
pub(crate) struct Housekeeping<'a> {
    /// The region's name, which a notice names.
    pub(crate) region: &'a str,
    /// How long a minute is to the region's objects.
    pub(crate) minute: Duration,
    /// The grid's assets, where a returned object's body is written.
    pub(crate) assets: &'a crate::assets::GridAssets,
    /// Whether a filed object's item names its body.
    pub(crate) object_assets: crate::assets::ObjectAssetPolicy,
    /// The grid's id mint.
    pub(crate) mint: &'a dyn Fn() -> uuid::Uuid,
    /// The grid's clock.
    pub(crate) now: Instant,
}

/// `frames` of OpenSim's, in a region whose minute is `minute`.
fn frames(count: u32, minute: Duration) -> Duration {
    OPENSIM_FRAME
        .saturating_mul(count)
        .mul_f64(minute.div_duration_f64(MINUTE))
}

/// Whether a sweep `interval` apart is due at `clock`, the last one having
/// been at `last`; notes it when it is.
fn due(last: &mut Duration, clock: Duration, interval: Duration) -> bool {
    if clock.saturating_sub(*last) < interval {
        return false;
    }
    *last = clock;
    true
}

/// One tick of what a region does with its objects by itself: it notes the
/// objects it holds, takes away its expired temporary objects, returns what a
/// parcel's auto-return is due, and hands on the returns its sessions made —
/// each when the grid it imitates gets round to it.
pub(crate) fn housekeep(world: &mut SceneFixtures, terms: &Housekeeping<'_>) -> Housekept {
    let clock = world.physics.clock;
    let policy = world.rez;
    let (sweep_temporaries, backup) = match policy.sweeps {
        Sweeps::EachInItsOwnTime => (true, true),
        Sweeps::OpenSimFrames => {
            let returns = &mut world.returns;
            (
                due(
                    &mut returns.last_temporary_sweep,
                    clock,
                    frames(TEMPORARY_SWEEP_FRAMES, terms.minute),
                ),
                due(
                    &mut returns.last_backup,
                    clock,
                    frames(BACKUP_FRAMES, terms.minute),
                ),
            )
        }
    };
    let mut kept = Housekept {
        changes: crate::temporary::sweep(world, terms.minute, sweep_temporaries),
        ..Housekept::default()
    };
    note_rezzed(world, clock);
    if backup {
        kept.changes.extend(auto_return(world, terms));
    }
    kept.filings = core::mem::take(&mut world.returns.filings);
    let tell = match policy.return_notices {
        ReturnNotices::EachAtOnce => true,
        ReturnNotices::GatheredAtBackup => backup,
    };
    if tell {
        let notices = core::mem::take(&mut world.returns.notices);
        kept.notices = messages(&policy, notices, terms.region);
    }
    kept
}

/// Notes when each object at its root in the region was first held, and
/// forgets those it no longer holds.
fn note_rezzed(world: &mut SceneFixtures, clock: Duration) {
    let roots: Vec<ObjectKey> = world
        .objects
        .iter()
        .filter(|object| object.parent_id.0 == 0)
        .map(|object| object.full_id)
        .collect();
    let rezzed = &mut world.returns.rezzed;
    rezzed.retain(|key, _at| roots.contains(key));
    for key in roots {
        let _first = rezzed.entry(key).or_insert(clock);
    }
}

/// Whose inventory the object `local_id` goes back to: its owner's, or the
/// last owner's where a group owns it (`OwnerID == GroupID ? LastOwnerID :
/// OwnerID`, as OpenSim's every return reads it).
pub(crate) fn returned_to(
    world: &SceneFixtures,
    local_id: RegionLocalObjectId,
) -> Option<AgentKey> {
    let record = world.properties_of(local_id)?;
    Some(match record.owner {
        OwnerKey::Agent(agent) => agent,
        OwnerKey::Group(_) => AgentKey::from(record.last_owner_id),
    })
}

/// Returns every object due a parcel's auto-return (OpenSim's
/// `SceneObjectGroup.ProcessBackup`): one standing at its root on a parcel
/// set to return other people's objects, neither owned by the parcel's owner
/// nor set to the parcel's group, held for longer than the parcel's minutes,
/// and sat on by nobody. A temporary object is the temporary sweep's, and an
/// attachment nobody's. Each is filed in its owner's Lost And Found and its
/// owner told "due to parcel autoreturn".
fn auto_return(world: &mut SceneFixtures, terms: &Housekeeping<'_>) -> Vec<RegionChange> {
    let clock = world.physics.clock;
    let due: Vec<(RegionLocalObjectId, Vector, String)> = world
        .objects
        .iter()
        .filter(|object| {
            object.parent_id.0 == 0
                && object.update_flags & sl_proto::prim_flags::TEMPORARY_ON_REZ == 0
                && world.objects.attached_to(object.local_id).is_none()
        })
        .filter_map(|object| {
            let at = object.motion.position.clone();
            let parcel = world.parcel_at(at.x, at.y)?;
            let minutes = u32::try_from(parcel.other_clean_time).ok()?;
            if minutes == 0 {
                return None;
            }
            let record = world.properties_of(object.local_id)?;
            if record.owner == parcel.owner {
                return None;
            }
            if parcel.group.is_some() && parcel.group == record.group {
                return None;
            }
            let rezzed = *world.returns.rezzed.get(&object.full_id)?;
            (clock.saturating_sub(rezzed) > terms.minute.saturating_mul(minutes))
                .then(|| (object.local_id, at, parcel.name.clone()))
        })
        .collect();
    let mut changes = Vec::new();
    for (local_id, at, parcel) in due {
        if !crate::seating::sitters_of(world, local_id).is_empty() {
            continue;
        }
        let Some(owner) = returned_to(world, local_id) else {
            continue;
        };
        let Some(item) = crate::world::file_linkset(
            world,
            terms.assets,
            local_id,
            (InventoryFolderKey::from(uuid::Uuid::nil()), owner, true),
            terms.object_assets,
            terms.mint,
            terms.now,
        ) else {
            continue;
        };
        world.returns.tell(Notice {
            owner,
            name: item.name.clone(),
            at,
            parcel,
            reason: ReturnReason::AutoReturn,
        });
        world.returns.file(owner, item);
        changes.extend(crate::scripts::remove_linkset(world, local_id));
    }
    changes
}

/// The instant messages that tell of `notices`, as the grid of `policy`
/// sends them: one for each return, or one for each owner telling of all its
/// objects from the first one's spot and reason.
fn messages(
    policy: &RezPolicy,
    notices: Vec<Notice>,
    region: &str,
) -> Vec<sl_proto::InstantMessage> {
    match policy.return_notices {
        ReturnNotices::EachAtOnce => notices
            .iter()
            .map(|notice| message(policy.return_notice, notice, 1, region))
            .collect(),
        ReturnNotices::GatheredAtBackup => {
            let mut gathered: Vec<(Notice, usize)> = Vec::new();
            for notice in notices {
                match gathered
                    .iter_mut()
                    .find(|(first, _count)| first.owner == notice.owner)
                {
                    Some((_first, count)) => *count = count.saturating_add(1),
                    None => gathered.push((notice, 1)),
                }
            }
            gathered
                .iter()
                .map(|(notice, count)| message(policy.return_notice, notice, *count, region))
                .collect()
        }
    }
}

/// The instant message telling `notice`'s owner of it and of `count` objects
/// in all, in the words and under the signature of `form`.
fn message(
    form: ReturnNotice,
    notice: &Notice,
    count: usize,
    region: &str,
) -> sl_proto::InstantMessage {
    // Second Life signs a return with the id of the agent it tells, and one of
    // an object that went off-world with none.
    let signed = form.states_an_id() && notice.reason != ReturnReason::OffWorld;
    sl_proto::InstantMessage {
        from_agent_id: if signed {
            notice.owner
        } else {
            AgentKey::from(uuid::Uuid::nil())
        },
        from_agent_name: form.sender().to_owned(),
        to_agent_id: notice.owner,
        dialog: sl_proto::ImDialog::FromTask,
        from_group: false,
        region_id: None,
        position: sl_types::map::RegionCoordinates::new(0.0, 0.0, 0.0),
        offline: false,
        timestamp: None,
        id: uuid::Uuid::nil(),
        parent_estate_id: crate::world::ESTATE_ID,
        message: text(form, notice, count, region),
        binary_bucket: Vec::new(),
    }
}

/// What a notice says.
///
/// Second Life's words for an owner's own return and for an object that went
/// off-world are measured; for a return by the land and an auto-return they
/// are its words of the same family, unmeasured since we hold no land there
/// (`gridspec-aditi-test-land`). OpenSim's are `Scene.Backup`'s.
fn text(form: ReturnNotice, notice: &Notice, count: usize, region: &str) -> String {
    let Notice {
        name,
        at,
        parcel,
        reason,
        ..
    } = notice;
    match form {
        ReturnNotice::SecondLife => match reason {
            ReturnReason::OffWorld => {
                crate::imitates::EditPolicy::off_world_notice(name, parcel, region, at)
            }
            ReturnReason::ByItsOwner => format!(
                "Your object '{name}' has been returned to your inventory Lost and Found \
                 folder by you from parcel '{parcel}' at {region} {:.0}, {:.0}.",
                at.x, at.y
            ),
            ReturnReason::ByTheLand { by } => format!(
                "Your object '{name}' has been returned to your inventory Lost and Found \
                 folder by {by} from parcel '{parcel}' at {region} {:.0}, {:.0}.",
                at.x, at.y
            ),
            ReturnReason::AutoReturn => format!(
                "Your object '{name}' has been returned to your inventory Lost and Found \
                 folder from parcel '{parcel}' at {region} {:.0}, {:.0} due to parcel auto \
                 return.",
                at.x, at.y
            ),
        },
        ReturnNotice::Server => {
            let why = match reason {
                ReturnReason::ByItsOwner | ReturnReason::ByTheLand { .. } => "parcel owner return",
                ReturnReason::AutoReturn => "parcel autoreturn",
                ReturnReason::OffWorld => "Returned at region cross",
            };
            let spot = format!("<{}, {}, {}>", at.x, at.y, at.z);
            if count > 1 {
                format!(
                    "Your {count} objects were returned from {spot} in region {region} due to \
                     {why}"
                )
            } else {
                format!(
                    "Your object {name} was returned from {spot} in region {region} due to {why}"
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    /// The resident whose objects these tests rez.
    const BUILDER: u128 = 0xB0;

    /// The resident who owns the land.
    const LANDLORD: u128 = 0x1A;

    /// A one-second object minute, so a parcel's minute is a second.
    const SECOND: Duration = Duration::from_secs(1);

    /// A region flavoured as `grid` is, holding one parcel of the landlord's
    /// over all of it set to return other people's objects after
    /// `clean_minutes`, and a half-metre box of the builder's on it.
    fn region(grid: crate::ImitatedGrid, clean_minutes: i32) -> SceneFixtures {
        let mut world = SceneFixtures::default();
        world.rez = grid.rez_policy();
        let mut parcel = crate::world::region_wide_parcel(
            sl_proto::RegionLocalParcelId(1),
            OwnerKey::Agent(AgentKey::from(uuid::Uuid::from_u128(LANDLORD))),
            "Plot",
        );
        parcel.other_clean_time = clean_minutes;
        world.parcels = vec![parcel];
        let prim = crate::world::box_prim(
            RegionLocalObjectId(1),
            ObjectKey::from(uuid::Uuid::from_u128(1)),
            AgentKey::from(uuid::Uuid::from_u128(BUILDER)),
            Vector {
                x: 100.0,
                y: 100.0,
                z: 25.0,
            },
            Vector {
                x: 0.5,
                y: 0.5,
                z: 0.5,
            },
        );
        world.objects.push(prim);
        world
    }

    /// Runs the region's housekeeping at `clock`.
    fn at(world: &mut SceneFixtures, clock: Duration) -> Housekept {
        world.physics.clock = clock;
        let assets = crate::assets::GridAssets::default();
        let counter = std::cell::Cell::new(0x1000_u128);
        let mint = || {
            counter.set(counter.get().saturating_add(1));
            uuid::Uuid::from_u128(counter.get())
        };
        housekeep(
            world,
            &Housekeeping {
                region: "Fake Region",
                minute: SECOND,
                assets: &assets,
                object_assets: crate::assets::ObjectAssetPolicy::Served,
                mint: &mint,
                now: Instant::now(),
            },
        )
    }

    /// An object of somebody else's on a parcel set to return them after a
    /// minute goes when the minute is past, filed for its owner, who is told
    /// "parcel autoreturn" — on OpenSim at the backup that found it.
    #[test]
    fn an_object_past_its_parcels_minute_goes_back_to_its_owner() {
        let mut world = region(crate::ImitatedGrid::OpenSim, 1);
        // First held at the start; OpenSim's backups are 200 frames of a
        // sixtieth, a third of a second, apart.
        let early = at(&mut world, Duration::ZERO);
        assert!(early.changes.is_empty() && early.filings.is_empty());
        let before = at(&mut world, Duration::from_millis(900));
        assert!(before.filings.is_empty(), "returned within its minute");
        let gone = at(&mut world, Duration::from_millis(1210));
        assert_eq!(
            gone.changes
                .iter()
                .filter(|change| matches!(change, RegionChange::Killed(RegionLocalObjectId(1))))
                .count(),
            1
        );
        let owners: Vec<AgentKey> = gone.filings.iter().map(|(owner, _item)| *owner).collect();
        assert_eq!(owners, vec![AgentKey::from(uuid::Uuid::from_u128(BUILDER))]);
        let told: Vec<&str> = gone.notices.iter().map(|im| im.message.as_str()).collect();
        assert_eq!(
            told,
            vec![
                "Your object Object was returned from <100, 100, 25> in region Fake Region due \
                 to parcel autoreturn"
            ]
        );
        assert!(world.object_by_local_id(RegionLocalObjectId(1)).is_none());
    }

    /// The land's owner's own objects, and a parcel that returns nothing,
    /// keep what stands on them.
    #[test]
    fn the_owners_objects_and_a_parcel_without_auto_return_stay() {
        let mut never = region(crate::ImitatedGrid::SecondLife, 0);
        let _first = at(&mut never, Duration::ZERO);
        assert!(at(&mut never, Duration::from_secs(600)).filings.is_empty());
        let mut owned = region(crate::ImitatedGrid::SecondLife, 1);
        if let Some(mut prim) = owned.object_mut(RegionLocalObjectId(1)) {
            prim.owner_id = uuid::Uuid::from_u128(LANDLORD);
        }
        let _first = at(&mut owned, Duration::ZERO);
        assert!(at(&mut owned, Duration::from_secs(600)).filings.is_empty());
    }

    /// OpenSim tells an owner of every object returned since its last backup
    /// in one message; Second Life of each in its own, at once.
    #[test]
    fn opensim_gathers_an_owners_notices_and_second_life_sends_each() {
        let builder = AgentKey::from(uuid::Uuid::from_u128(BUILDER));
        let notice = |name: &str| Notice {
            owner: builder,
            name: name.to_owned(),
            at: Vector {
                x: 10.0,
                y: 20.0,
                z: 30.0,
            },
            parcel: "Plot".to_owned(),
            reason: ReturnReason::ByTheLand {
                by: "Land Lord".to_owned(),
            },
        };
        let mut opensim = region(crate::ImitatedGrid::OpenSim, 0);
        opensim.returns.tell(notice("First"));
        opensim.returns.tell(notice("Second"));
        assert!(
            at(&mut opensim, Duration::from_millis(100))
                .notices
                .is_empty()
        );
        let told: Vec<String> = at(&mut opensim, Duration::from_millis(400))
            .notices
            .into_iter()
            .map(|im| im.message)
            .collect();
        assert_eq!(
            told,
            vec![
                "Your 2 objects were returned from <10, 20, 30> in region Fake Region due to \
                 parcel owner return"
                    .to_owned()
            ]
        );
        let mut second_life = region(crate::ImitatedGrid::SecondLife, 0);
        second_life.returns.tell(notice("First"));
        second_life.returns.tell(notice("Second"));
        let told = at(&mut second_life, Duration::from_millis(10)).notices;
        assert_eq!(told.len(), 2);
        assert_eq!(
            told.first().map(|im| im.message.as_str()),
            Some(
                "Your object 'First' has been returned to your inventory Lost and Found folder \
                 by Land Lord from parcel 'Plot' at Fake Region 10, 20."
            )
        );
        assert_eq!(told.first().map(|im| im.from_agent_id), Some(builder));
    }
}
