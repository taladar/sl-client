//! Who may do what with an object, and what an agent that may not is told.
//!
//! Until `server-fake-grid-edit-permission-enforcement` any session could
//! edit any prim: a stranger moved, renamed, took and linked somebody else's
//! objects, and a viewer that drew a refused edit was never put right. Both
//! live grids refuse those edits (`object-edit-stranger`,
//! `object-link-stranger`, `task-inventory-stranger`;
//! `book/src/gridspec/building.md` § Somebody else's object), and they agree
//! on **who** may do what. What they disagree on is what a refusal says, which
//! is the grid's ([`Refusals`]).
//!
//! The rule is OpenSim's `PermissionsModule.GetObjectPermissions`, read for
//! the linkset's root: the owner holds the owner mask; a member of the
//! object's group holds the group and everyone masks, and the owner mask
//! where the group owns the object and the member may manipulate its objects;
//! anybody else holds the everyone mask. An object whose owner may not move
//! it is **locked**, and nobody may move or modify it. Somebody other than
//! the owner may copy only what the owner may transfer.
//!
//! A **return** asks more than a take does: OpenSim's `CanReturnObjects` also
//! lets an estate manager return anybody's object, the land's owner what
//! stands on its land, and a member of the group that owns the land what its
//! powers there let it (`GP_LAND_RETURN_GROUP_OWNED`, `_GROUP_SET` and
//! `_NON_GROUP`) — the owner's return the `object-rez-land` case measures.
//!
//! Two rights are left out, each because the live measurement it would be
//! held to was made without it:
//!
//! - **A god.** OpenSim makes an estate owner a god of its region
//!   (`region_owner_is_god`, on by default), and a god may edit anything. The
//!   fake conformance grid's primary is its estate owner, as no live test
//!   avatar is, so a fake grid that honoured it would edit the stranger's
//!   prims the live runs could not.
//! - **A friend with edit rights** (`server-fake-grid-friend-edit-rights`).
//!
//! [`gate`] answers every edit message first: it lets an edit through, narrows
//! a message naming several objects to the ones the agent may touch, or
//! refuses it as the grid does. The edit handlers after it
//! ([`crate::object_edits`], the derez in [`crate::world`]) see only what
//! passed.

use std::time::Instant;

use sl_proto::{DeRezDestination, ObjectProperties, RegionLocalObjectId, ServerEvent, SimSession};
use sl_types::key::OwnerKey;
use sl_wire::Permissions;

use crate::imitates::{LinkPolicy, LinkRights, NamedAlert, RefusedEdit, Resent, UndoRight};
use crate::object_edits::{GroupRights, push_object, push_properties, push_terse, send_alert};
use crate::world::SceneFixtures;

/// What [`gate`] decided about an edit message.
#[derive(Debug)]
pub(crate) enum Gate {
    /// The agent may make every edit the message asks for.
    Pass,
    /// The agent may make none of it; it has been told as the grid tells it.
    Refused,
    /// The agent may make some of it: the message as it would read naming
    /// only those objects. The rest have been refused.
    Narrowed(Box<ServerEvent>),
}

/// The record of the linkset `local_id` is in, read off its root: rights are
/// a linkset's, never a single prim's.
fn root_record(world: &SceneFixtures, local_id: RegionLocalObjectId) -> Option<ObjectProperties> {
    world.properties_of(world.root_of(local_id))
}

/// What the agent of `rights` may do with the linkset `local_id` is in:
/// OpenSim's `GetObjectPermissions`. `locked` is whether an object its owner
/// may not move is closed to moving and modifying (`denyOnLocked`), which
/// every check but a duplicate asks for.
///
/// An avatar has no record and grants nothing.
pub(crate) fn effective(
    world: &SceneFixtures,
    local_id: RegionLocalObjectId,
    rights: &GroupRights<'_>,
    locked: bool,
) -> Permissions {
    let Some(record) = root_record(world, local_id) else {
        return Permissions::NONE;
    };
    let masks = record.permissions;
    let lockmask = if locked && !masks.owner.contains(Permissions::MOVE) {
        Permissions::ALL.difference(Permissions::MODIFY.union(Permissions::MOVE))
    } else {
        Permissions::ALL
    };
    let shares = Shares::of(masks);
    if record.owner == OwnerKey::Agent(rights.agent) {
        return shares.owner & lockmask;
    }
    let mut owners = shares.owner;
    if !owners.contains(Permissions::TRANSFER) {
        owners = owners.difference(Permissions::COPY);
    }
    if let Some(group) = record.group
        && rights.groups.is_member(group)
    {
        let group_owned = record.owner == OwnerKey::Group(group);
        if group_owned
            && rights
                .groups
                .may(group, crate::groups::POWER_OBJECT_MANIPULATE)
        {
            return owners & lockmask;
        }
        return shares.group_or_everyone & lockmask;
    }
    shares.everyone & lockmask
}

/// What a linkset's masks give its owner, its group and everyone: OpenSim's
/// `SceneObjectGroup.AggregatePerms`, for a prim with nothing in it to narrow
/// them.
///
/// The owner holds its mask within the base mask, and transfer where it holds
/// neither copy nor transfer. Everyone holds its mask without modify, the
/// owner's transfer added — so a stranger may take a copy of an object whose
/// everyone mask states copy alone — and nothing the owner does not hold. The
/// group the same, modify kept. Where the base mask lacks transfer nobody but
/// the owner may copy.
///
/// The update flags each viewer is sent are read from the same shares
/// ([`crate::world::as_seen_by`]), so a viewer is never told it may do what
/// the checks here refuse.
pub(crate) struct Shares {
    /// The owner's.
    pub(crate) owner: Permissions,
    /// Everyone's.
    pub(crate) everyone: Permissions,
    /// A member's of the object's group: the group's and everyone's.
    group_or_everyone: Permissions,
}

impl Shares {
    /// What `masks` give each.
    pub(crate) fn of(masks: sl_wire::Permissions5) -> Self {
        let base = masks.base | Permissions::MOVE;
        let mut owner = masks.owner;
        if !owner.contains(Permissions::COPY) && !owner.contains(Permissions::TRANSFER) {
            owner |= Permissions::TRANSFER;
        }
        let owner = owner & base;
        let owners_transfer = owner & Permissions::TRANSFER;
        let shared = |mask: Permissions| {
            if base.contains(Permissions::TRANSFER) {
                mask | owners_transfer
            } else {
                mask.difference(Permissions::COPY)
            }
        };
        let group = shared(masks.group);
        let everyone = shared(masks.everyone.difference(Permissions::MODIFY));
        Self {
            owner,
            everyone: everyone & owner,
            group_or_everyone: (group | everyone) & owner,
        }
    }
}

/// Whether the agent of `rights` holds `right` over the linkset `local_id` is
/// in.
pub(crate) fn may(
    world: &SceneFixtures,
    local_id: RegionLocalObjectId,
    rights: &GroupRights<'_>,
    right: Permissions,
) -> bool {
    effective(world, local_id, rights, true).contains(right)
}

/// Whether the agent of `rights` may copy the linkset `local_id` is in — a
/// duplicate, a take of a copy: copy, and transfer too where the object is
/// somebody else's (OpenSim's `CanDuplicateObject`, `CanTakeCopyObject`).
fn may_copy(
    world: &SceneFixtures,
    local_id: RegionLocalObjectId,
    rights: &GroupRights<'_>,
    locked: bool,
) -> bool {
    let granted = effective(world, local_id, rights, locked);
    granted.contains(Permissions::COPY)
        && (owns(world, local_id, rights) || granted.contains(Permissions::TRANSFER))
}

/// Whether the agent of `rights` owns the linkset `local_id` is in.
fn owns(world: &SceneFixtures, local_id: RegionLocalObjectId, rights: &GroupRights<'_>) -> bool {
    root_record(world, local_id).is_some_and(|record| record.owner == OwnerKey::Agent(rights.agent))
}

/// Whether the agent of `rights` may take the linkset `local_id` is in out of
/// the world — a take, a delete, a return: its owner, or a member of its
/// group the group lets (OpenSim's `CanTakeObject`, `CanDeleteObject`).
fn may_remove(
    world: &SceneFixtures,
    local_id: RegionLocalObjectId,
    rights: &GroupRights<'_>,
) -> bool {
    let Some(record) = root_record(world, local_id) else {
        return false;
    };
    if record.owner == OwnerKey::Agent(rights.agent) {
        return true;
    }
    let Some(group) = record.group else {
        return false;
    };
    if !rights.groups.is_member(group) {
        return false;
    }
    if record.owner == OwnerKey::Group(group)
        && rights
            .groups
            .may(group, crate::groups::POWER_OBJECT_MANIPULATE)
    {
        return true;
    }
    record.permissions.group.contains(Permissions::MODIFY)
}

/// Whether the agent of `rights` may return the linkset `local_id` is in by
/// a right over the land it stands on: OpenSim's `CanReturnObjects`. An estate
/// manager may return anything; the land's owner what stands on its land; on
/// land a group owns, a member whose powers there cover the object. An
/// attachment is nobody's to return.
fn may_return(
    world: &SceneFixtures,
    local_id: RegionLocalObjectId,
    rights: &GroupRights<'_>,
) -> bool {
    let root = world.root_of(local_id);
    if world.objects.attached_to(root).is_some() {
        return false;
    }
    if rights.estate_manager {
        return true;
    }
    let (Some(object), Some(record)) = (world.object_by_local_id(root), root_record(world, root))
    else {
        return false;
    };
    let at = &object.motion.position;
    let Some(parcel) = world.parcel_at(at.x, at.y) else {
        return false;
    };
    match parcel.owner {
        OwnerKey::Agent(owner) => owner == rights.agent,
        // Every object asks for the power over anybody's, and the group's own
        // and one set to the group the power over those as well, as
        // `CanReturnObjects` checks them one after another.
        OwnerKey::Group(group) => [
            (true, crate::groups::POWER_LAND_RETURN_NON_GROUP),
            (
                record.owner == OwnerKey::Group(group),
                crate::groups::POWER_LAND_RETURN_GROUP_OWNED,
            ),
            (
                record.group == Some(group),
                crate::groups::POWER_LAND_RETURN_GROUP_SET,
            ),
        ]
        .into_iter()
        .all(|(asked, power)| !asked || rights.groups.may(group, power)),
    }
}

/// Whether the agent of `rights` may change the sale and the masks of the
/// linkset `local_id` is in: its owner, or a member who may manipulate the
/// objects of the group that owns it (OpenSim's `CanEditObjectPerms`).
fn may_edit_masks(
    world: &SceneFixtures,
    local_id: RegionLocalObjectId,
    rights: &GroupRights<'_>,
) -> bool {
    let Some(record) = root_record(world, local_id) else {
        return false;
    };
    match record.owner {
        OwnerKey::Agent(owner) => owner == rights.agent,
        OwnerKey::Group(group) => {
            record.group == Some(group)
                && record.permissions.owner.contains(Permissions::MODIFY)
                && rights
                    .groups
                    .may(group, crate::groups::POWER_OBJECT_MANIPULATE)
        }
    }
}

/// Answers `event` first where it is an edit the agent of `rights` may not
/// make: refusing it as the grid does, or narrowing it to the objects the
/// agent may touch. Anything that is not an object edit passes.
#[expect(
    clippy::too_many_lines,
    reason = "one arm per edit message, each the right it asks for and the refusal; \
              apart they would be harder to compare"
)]
pub(crate) fn gate(
    world: &SceneFixtures,
    sim: &mut SimSession,
    rights: &GroupRights<'_>,
    event: &ServerEvent,
    now: Instant,
) -> Gate {
    let refusals = world.edit.refusals;
    let modify = |local_id: RegionLocalObjectId| may(world, local_id, rights, Permissions::MODIFY);
    match event {
        ServerEvent::ObjectTransformSet {
            local_id,
            transform,
        } => {
            // A group's object is the group's to move ([`crate::object_edits`]
            // answers that, as the `groups` case measured it).
            if root_record(world, *local_id)
                .is_some_and(|record| matches!(record.owner, OwnerKey::Group(_)))
            {
                return Gate::Pass;
            }
            let moves = may(world, *local_id, rights, Permissions::MOVE);
            let refusal = if transform.position.is_some() && !moves {
                refusals.move_
            } else if transform.rotation.is_some() && !moves {
                refusals.turn
            } else if transform.scale.is_some() && !modify(*local_id) {
                refusals.resize
            } else {
                return Gate::Pass;
            };
            let target = if transform.group {
                world.root_of(*local_id)
            } else {
                *local_id
            };
            refuse(world, sim, target, refusal, now)
        }
        ServerEvent::ObjectShapeSet { local_id, .. } => refuse_unless(
            world,
            sim,
            *local_id,
            modify(*local_id),
            refusals.shape,
            now,
        ),
        ServerEvent::ObjectFlagsSet { local_id, .. } => refuse_unless(
            world,
            sim,
            *local_id,
            modify(*local_id),
            refusals.flags,
            now,
        ),
        // Answered with nothing on both grids (a material, a click action),
        // or not measured, and answered with nothing here.
        ServerEvent::ObjectMaterialSet { local_id, .. }
        | ServerEvent::ObjectClickActionSet { local_id, .. }
        | ServerEvent::ObjectIncludeInSearchSet { local_id, .. }
        | ServerEvent::ObjectImageSet { local_id, .. }
        | ServerEvent::ObjectExtraParamsSet { local_id, .. } => refuse_unless(
            world,
            sim,
            *local_id,
            modify(*local_id),
            RefusedEdit::SILENT,
            now,
        ),
        ServerEvent::ObjectNameSet { local_id, .. }
        | ServerEvent::ObjectDescriptionSet { local_id, .. } => {
            refuse_unless(world, sim, *local_id, modify(*local_id), refusals.text, now)
        }
        ServerEvent::ObjectSaleInfoSet { local_id, .. } => refuse_unless(
            world,
            sim,
            *local_id,
            may_edit_masks(world, *local_id, rights),
            refusals.sale,
            now,
        ),
        // Both grids send the object and its record back as they stand.
        ServerEvent::ObjectPermissionsSet { local_id, .. } => {
            if may_edit_masks(world, *local_id, rights) {
                return Gate::Pass;
            }
            if let Some(object) = world.object_by_local_id(*local_id) {
                push_object(sim, &object, now);
            }
            if let Some(record) = world.record_of(*local_id) {
                push_properties(sim, &record, now);
            }
            Gate::Refused
        }
        ServerEvent::ObjectsUndone { object_ids } | ServerEvent::ObjectsRedone { object_ids } => {
            if refusals.undo == UndoRight::Anyone {
                return Gate::Pass;
            }
            let kept: Vec<_> = object_ids
                .iter()
                .copied()
                .filter(|object_id| world.local_id_of(*object_id).is_some_and(&modify))
                .collect();
            narrowed(event, kept.len(), object_ids.len(), |event| match event {
                ServerEvent::ObjectsUndone { object_ids }
                | ServerEvent::ObjectsRedone { object_ids } => *object_ids = kept,
                _other => {}
            })
        }
        ServerEvent::ObjectsDuplicated { local_ids, .. }
        | ServerEvent::DuplicateObjectsOnRay { local_ids, .. } => {
            let kept = sift(local_ids, |local_id| {
                if may_copy(world, local_id, rights, false) {
                    return true;
                }
                tell_named(world, sim, local_id, refusals.duplicate, now);
                false
            });
            narrowed(event, kept.len(), local_ids.len(), |event| match event {
                ServerEvent::ObjectsDuplicated { local_ids, .. }
                | ServerEvent::DuplicateObjectsOnRay { local_ids, .. } => *local_ids = kept,
                _other => {}
            })
        }
        ServerEvent::DerezObjects {
            local_ids,
            destination,
            ..
        } => {
            // What the derez asks for, and what it is refused with.
            let (allowed, told): (&dyn Fn(RegionLocalObjectId) -> bool, Option<NamedAlert>) =
                match destination {
                    DeRezDestination::AcquireToAgentInventory(_) => (
                        &|local_id| may_copy(world, local_id, rights, true),
                        refusals.take_copy,
                    ),
                    DeRezDestination::TakeIntoAgentInventory(_) => (
                        &|local_id| may_remove(world, local_id, rights),
                        refusals.removal,
                    ),
                    DeRezDestination::ReturnToOwner | DeRezDestination::ReturnToLastOwner => (
                        &|local_id| {
                            may_remove(world, local_id, rights)
                                || may_return(world, local_id, rights)
                        },
                        refusals.removal,
                    ),
                    DeRezDestination::Trash(_) => {
                        (&|local_id| may_remove(world, local_id, rights), None)
                    }
                    _other => return Gate::Pass,
                };
            let kept = sift(local_ids, |local_id| {
                // A client that believes in an object this region does not
                // have is put right by the derez itself.
                if world.object_by_local_id(local_id).is_none() || allowed(local_id) {
                    return true;
                }
                tell_named(world, sim, local_id, told, now);
                false
            });
            narrowed(event, kept.len(), local_ids.len(), |event| {
                if let ServerEvent::DerezObjects { local_ids, .. } = event {
                    *local_ids = kept;
                }
            })
        }
        ServerEvent::ObjectsDeleted { local_ids, .. } => {
            let kept = sift(local_ids, |local_id| {
                world.object_by_local_id(local_id).is_none() || may_remove(world, local_id, rights)
            });
            narrowed(event, kept.len(), local_ids.len(), |event| {
                if let ServerEvent::ObjectsDeleted { local_ids, .. } = event {
                    *local_ids = kept;
                }
            })
        }
        ServerEvent::ObjectsLinked { local_ids } => link(world, sim, rights, local_ids, now),
        ServerEvent::ObjectsDelinked { local_ids } => {
            let kept = sift(local_ids, &modify);
            if kept.len() != local_ids.len() && refusals.link == LinkRights::Alerted {
                send_alert(sim, LinkPolicy::UNLINK_REFUSED, &[], now);
            }
            narrowed(event, kept.len(), local_ids.len(), |event| {
                if let ServerEvent::ObjectsDelinked { local_ids } = event {
                    *local_ids = kept;
                }
            })
        }
        _other => Gate::Pass,
    }
}

/// The ids of `local_ids` that `keep` keeps, in their order.
fn sift(
    local_ids: &[RegionLocalObjectId],
    mut keep: impl FnMut(RegionLocalObjectId) -> bool,
) -> Vec<RegionLocalObjectId> {
    local_ids
        .iter()
        .copied()
        .filter(|local_id| keep(*local_id))
        .collect()
}

/// What a message naming `asked` objects, of which the agent may touch
/// `kept`, comes to: passed whole, refused whole, or `event` rewritten by
/// `narrow` to name the ones it may.
fn narrowed(
    event: &ServerEvent,
    kept: usize,
    asked: usize,
    narrow: impl FnOnce(&mut ServerEvent),
) -> Gate {
    if kept == asked {
        Gate::Pass
    } else if kept == 0 {
        Gate::Refused
    } else {
        let mut rewritten = event.clone();
        narrow(&mut rewritten);
        Gate::Narrowed(Box::new(rewritten))
    }
}

/// Lets an edit of `local_id` through where `allowed`, and refuses it with
/// `refusal` where not.
fn refuse_unless(
    world: &SceneFixtures,
    sim: &mut SimSession,
    local_id: RegionLocalObjectId,
    allowed: bool,
    refusal: RefusedEdit,
    now: Instant,
) -> Gate {
    if allowed {
        Gate::Pass
    } else {
        refuse(world, sim, local_id, refusal, now)
    }
}

/// Refuses an edit of `local_id` with `refusal`: the object as the grid has
/// it, in the form the grid sends it in, and the grid's alert.
fn refuse(
    world: &SceneFixtures,
    sim: &mut SimSession,
    local_id: RegionLocalObjectId,
    refusal: RefusedEdit,
    now: Instant,
) -> Gate {
    match refusal.resent {
        Resent::Nothing => {}
        Resent::Terse => {
            if let Some(object) = world.object_by_local_id(local_id) {
                push_terse(sim, &object, now);
            }
        }
        Resent::Full => {
            if let Some(object) = world.object_by_local_id(local_id) {
                push_object(sim, &object, now);
            }
        }
        Resent::Record => {
            if let Some(record) = world.record_of(local_id) {
                push_properties(sim, &record, now);
            }
        }
    }
    if let Some(alert) = refusal.alert {
        send_alert(sim, alert, &[], now);
    }
    Gate::Refused
}

/// Sends the agent `alert`, naming the linkset `local_id` is in, where there
/// is one.
fn tell_named(
    world: &SceneFixtures,
    sim: &mut SimSession,
    local_id: RegionLocalObjectId,
    alert: Option<NamedAlert>,
    now: Instant,
) {
    let Some(alert) = alert else {
        return;
    };
    let name = root_record(world, local_id)
        .map(|record| record.name)
        .unwrap_or_default();
    let info: Vec<sl_proto::AlertInfo> = alert
        .key
        .map(|key| sl_proto::AlertInfo {
            message: key.to_owned(),
            extra_params: String::new(),
        })
        .into_iter()
        .collect();
    if let Err(error) = sim.send_alert_message(&alert.naming(&name), &info, &[], now) {
        tracing::warn!("refusing an edit failed: {error}");
    }
}

/// An `ObjectLink` by the agent of `rights`, refused or narrowed as the grid
/// does ([`LinkRights`]). The first id named is the root.
fn link(
    world: &SceneFixtures,
    sim: &mut SimSession,
    rights: &GroupRights<'_>,
    local_ids: &[RegionLocalObjectId],
    now: Instant,
) -> Gate {
    let Some((first, rest)) = local_ids.split_first() else {
        return Gate::Pass;
    };
    if world.object_by_local_id(*first).is_none() {
        return Gate::Pass;
    }
    let modify = |local_id: RegionLocalObjectId| may(world, local_id, rights, Permissions::MODIFY);
    let owner_of =
        |local_id: RegionLocalObjectId| root_record(world, local_id).map(|record| record.owner);
    let present: Vec<RegionLocalObjectId> = rest
        .iter()
        .copied()
        .filter(|local_id| world.object_by_local_id(*local_id).is_some())
        .collect();
    match world.edit.refusals.link {
        LinkRights::Alerted => {
            let root_owner = owner_of(*first);
            let refusal = if !modify(*first) {
                Some(LinkPolicy::NO_EDIT_PERMISSION)
            } else if present.iter().any(|prim| owner_of(*prim) != root_owner) {
                Some(LinkPolicy::OWNERS_DIFFER)
            } else if present.iter().any(|prim| !modify(*prim)) {
                Some(LinkPolicy::NO_EDIT_PERMISSION)
            } else {
                None
            };
            match refusal {
                None => Gate::Pass,
                Some(alert) => {
                    send_alert(sim, alert, &[], now);
                    Gate::Refused
                }
            }
        }
        LinkRights::OpenSims => {
            if !modify(*first) {
                return Gate::Refused;
            }
            let mut owners: Vec<OwnerKey> =
                present.iter().filter_map(|prim| owner_of(*prim)).collect();
            owners.sort_by_key(|owner| owner.uuid());
            owners.dedup();
            if owners.len() > 1 {
                return Gate::Refused;
            }
            let kept: Vec<RegionLocalObjectId> = std::iter::once(*first)
                .chain(present.iter().copied().filter(|prim| modify(*prim)))
                .collect();
            if kept.len() == 1 {
                return Gate::Refused;
            }
            if kept.len() == local_ids.len() {
                return Gate::Pass;
            }
            Gate::Narrowed(Box::new(ServerEvent::ObjectsLinked { local_ids: kept }))
        }
    }
}

/// The masks a copy of an object comes to when it changes hands: the base,
/// owner, group and everyone masks cut to the next-owner mask — and, where
/// `keeps_export`, the base mask keeps its export bit, as OpenSim's
/// `ApplyNextOwnerPermissions` keeps it. A duplicate by somebody other than
/// the owner makes one (`object-edit-stranger`, 2026-10-10:
/// a next-owner mask of `0x0008a000` gives a copy base `0x0008a000` on Second
/// Life and `0x0009a000` on OpenSim). A deed is cut differently
/// (`object_edits::deed`).
pub(crate) const fn next_owners(
    masks: sl_wire::Permissions5,
    keeps_export: bool,
) -> sl_wire::Permissions5 {
    let next = masks.next_owner.bits();
    let kept_base = if keeps_export {
        next | (masks.base.bits() & Permissions::EXPORT.bits())
    } else {
        next
    };
    sl_wire::Permissions5 {
        base: Permissions::from_bits(masks.base.bits() & kept_base),
        owner: Permissions::from_bits(masks.owner.bits() & next),
        group: Permissions::from_bits(masks.group.bits() & next),
        everyone: Permissions::from_bits(masks.everyone.bits() & next),
        next_owner: masks.next_owner,
    }
}

/// A prim's contents as they are listed to the agent of `rights`: every
/// asset id left out for an agent that may not modify the prim, on both
/// grids (`task-inventory-stranger`: OpenSim's `RequestInventoryFile` leaves
/// them out, and Second Life lists the prim with every asset id nil).
pub(crate) fn listed_to(
    world: &SceneFixtures,
    local_id: RegionLocalObjectId,
    rights: &GroupRights<'_>,
    items: &[sl_proto::TaskInventoryItem],
) -> Vec<sl_proto::TaskInventoryItem> {
    let editor = may(world, local_id, rights, Permissions::MODIFY);
    items
        .iter()
        .map(|item| sl_proto::TaskInventoryItem {
            asset_id: if editor { item.asset_id } else { None },
            ..item.clone()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use sl_proto::{Object, prim_flags};
    use sl_types::key::{AgentKey, ObjectKey};
    use sl_types::lsl::Vector;

    use super::*;
    use crate::imitates::ImitatedGrid;

    /// The owner of the prim.
    const OWNER: u128 = 0x1;

    /// An avatar who owns nothing in the region.
    const STRANGER: u128 = 0x2;

    /// A cube owned by [`OWNER`] whose owner mask is `owner` and everyone
    /// mask `everyone`.
    fn cube(owner: Permissions, everyone: Permissions) -> Object {
        let origin = Vector {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        };
        let mut object = crate::world::box_prim(
            RegionLocalObjectId(1),
            ObjectKey::from(uuid::Uuid::from_u128(0x10)),
            AgentKey::from(uuid::Uuid::from_u128(OWNER)),
            origin.clone(),
            origin,
        );
        let mut properties = crate::world::default_object_properties(&object);
        properties.permissions.owner = owner;
        properties.permissions.everyone = everyone;
        object.properties = Some(properties);
        object
    }

    /// Every combination of the four rights a mask holds.
    fn masks() -> Vec<Permissions> {
        let rights = [
            Permissions::MODIFY,
            Permissions::COPY,
            Permissions::MOVE,
            Permissions::TRANSFER,
        ];
        (0_u8..16)
            .map(|bits| {
                rights
                    .iter()
                    .enumerate()
                    .filter(|(index, _right)| bits & (1 << index) != 0)
                    .fold(Permissions::NONE, |mask, (_index, right)| mask | *right)
            })
            .collect()
    }

    /// The flags a viewer is sent and the rights the grid checks agree, for
    /// the owner and a stranger, whatever the owner and everyone masks: a
    /// viewer is told it may modify, move or copy exactly what the grid lets
    /// it. An everyone mask holding modify gives a stranger no modify on
    /// either side (`fake-grid-everyone-modify-flags-disagree-with-rights`).
    #[test]
    fn the_flags_a_viewer_is_sent_agree_with_the_rights_checked() {
        let groups = crate::groups::AgentGroups::default();
        let policy = ImitatedGrid::SecondLife.groups_policy();
        for owner_mask in masks() {
            for everyone_mask in masks() {
                let object = cube(owner_mask, everyone_mask);
                let mut world = SceneFixtures::new();
                world.objects.push(object.clone());
                for agent in [OWNER, STRANGER] {
                    let rights = GroupRights {
                        agent: AgentKey::from(uuid::Uuid::from_u128(agent)),
                        groups: &groups,
                        policy: &policy,
                        estate_manager: false,
                        god: false,
                    };
                    let flags =
                        crate::world::as_seen_by(&object, Some(rights.agent), false).update_flags;
                    let granted = effective(&world, RegionLocalObjectId(1), &rights, true);
                    for (right, flag) in [
                        (Permissions::MODIFY, prim_flags::OBJECT_MODIFY),
                        (Permissions::MOVE, prim_flags::OBJECT_MOVE),
                        (Permissions::COPY, prim_flags::OBJECT_COPY),
                    ] {
                        assert_eq!(
                            flags & flag != 0,
                            granted.contains(right),
                            "{right:?} for agent {agent} with owner mask {owner_mask:?} and \
                             everyone mask {everyone_mask:?}"
                        );
                    }
                }
            }
        }
    }
}
