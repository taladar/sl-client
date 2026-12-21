//! The inventory's side of RLV: publishing what the shared-folder rules read,
//! and carrying out the outfit changes the engine decides on.
//!
//! The engine lives a tier below this crate and cannot see
//! [`InventoryModel`], so this module copies the part it reads into
//! [`RlvInventoryMirror`] whenever the model, the worn attachments or the
//! active gestures change (see `sl_viewer_world_api::rlv_inventory`). And it
//! fetches the `#RLV` tree as soon as the skeleton names it: a folder whose
//! items were never fetched holds nothing a script can wear, so without the
//! fetch `@attach:outfit=force` would do nothing until the user happened to
//! open the folder. The reference fetches the same tree at login
//! (`RlvInventory::fetchSharedInventory`).
//!
//! What comes back is an [`RlvOutfitRequest`]: the items to take off, detach
//! and deactivate, then to wear, attach and activate. It is carried out with the
//! same commands the inventory's own Wear and Take Off send, Current Outfit
//! Folder links included, so a forced wear and a clicked one leave the same
//! outfit behind (`RlvForceWear::done`, `rlvhelper.cpp:1720`).

use std::collections::{HashMap, HashSet};

use bevy::prelude::*;
use sl_client_bevy::{
    ASSET_CODE_LINK, ASSET_CODE_LINK_FOLDER, AssetType, AttachmentMode, AttachmentPoint, Command,
    FolderType, GestureActivation, InventoryFolderKey, InventoryKey, InventoryType, ItemInfo,
    Permissions, RezAttachment, SlCommand, SlIdentity, Uuid, Wearable, WearableType,
};

use crate::inventory::{InventoryModel, request_folder};
use crate::inventory_actions::{
    ActiveGestures, CofLink, WornAttachments, cof_links_with_slots, cof_remove_link_commands,
    cof_wear_link_commands, replaced_by_wear, take_off_set, wear_set, wearable_type_of,
    write_cof_commands,
};
use crate::world_api::ObjectState;
use crate::world_api::rlv_inventory::{
    RlvInventoryItem, RlvInventoryMirror, RlvItemKind, RlvOutfitChange, RlvOutfitRequest,
    RlvWearableSlot, SHARED_ROOT_FOLDER,
};

/// The engine's record of one inventory item.
///
/// A link stands for its target as the reference's `getLinkedItem` makes it:
/// the kind and slot come from the inventory type and flags, which a link
/// carries copied from its target, and the link names what it points at.
fn rlv_item(item: &ItemInfo) -> RlvInventoryItem {
    let kind = match (item.asset_type, item.inv_type) {
        (AssetType::Other(ASSET_CODE_LINK_FOLDER), _inv) => RlvItemKind::FolderLink,
        (_asset, InventoryType::Wearable) => {
            if wearable_type_of(item).is_body_part() {
                RlvItemKind::BodyPart
            } else {
                RlvItemKind::Clothing
            }
        }
        (_asset, InventoryType::Object | InventoryType::Attachment) => RlvItemKind::Object,
        (_asset, InventoryType::Gesture) => RlvItemKind::Gesture,
        _other => RlvItemKind::Other,
    };
    let mut record =
        RlvInventoryItem::new(item.item_id.uuid(), item.folder_id.uuid(), &item.name, kind);
    if matches!(
        item.asset_type,
        AssetType::Other(ASSET_CODE_LINK | ASSET_CODE_LINK_FOLDER)
    ) {
        record = record.linking(item.asset_id);
    }
    if item.inv_type == InventoryType::Wearable
        && let Some(slot) = RlvWearableSlot::from_code(wearable_type_of(item).to_code())
    {
        record = record.on_slot(slot);
    }
    if !item.permissions.owner.contains(Permissions::MODIFY) {
        record = record.no_modify();
    }
    record
}

/// The `#RLV` folders directly under the inventory root — usually one; the
/// rules pick among several themselves.
fn shared_roots(model: &InventoryModel, root: InventoryFolderKey) -> Vec<InventoryFolderKey> {
    model
        .child_folders_of(root)
        .iter()
        .copied()
        .filter(|&folder| {
            model
                .folder_info(folder)
                .is_some_and(|info| info.name == SHARED_ROOT_FOLDER)
        })
        .collect()
}

/// Every folder whose items the rules read: the `#RLV` subtrees, and the
/// folders a folder link in them points at (one level, as the collector follows
/// them).
fn shared_folders(model: &InventoryModel, root: InventoryFolderKey) -> Vec<InventoryFolderKey> {
    let mut folders: Vec<InventoryFolderKey> = shared_roots(model, root)
        .into_iter()
        .flat_map(|shared| model.subtree_folders(shared))
        .collect();
    let linked: Vec<InventoryFolderKey> = folders
        .iter()
        .flat_map(|&folder| model.loaded_items_of(folder))
        .filter(|item| item.asset_type == AssetType::Other(ASSET_CODE_LINK_FOLDER))
        .map(|item| InventoryFolderKey::from(item.asset_id))
        .collect();
    for folder in linked {
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    folders
}

/// The wearables worn, by slot and item, read the way the Worn tab reads them:
/// the Current Outfit Folder's wearable links where the grid keeps one, the
/// legacy `AgentWearables` set where it does not.
fn worn_wearables(model: &InventoryModel) -> Vec<(WearableType, InventoryKey)> {
    if model.cof_key().is_none() {
        return model
            .worn_wearables()
            .iter()
            .map(|wearable| (wearable.wearable_type, wearable.item_id))
            .collect();
    }
    let mut worn: Vec<(WearableType, InventoryKey)> = Vec::new();
    for link in model.cof_items() {
        if link.inv_type != InventoryType::Wearable {
            continue;
        }
        let target = if link.asset_type == AssetType::Other(ASSET_CODE_LINK) {
            InventoryKey::from(link.asset_id)
        } else {
            link.item_id
        };
        if !worn.iter().any(|&(_slot, item)| item == target) {
            worn.push((wearable_type_of(link), target));
        }
    }
    worn
}

/// The mirror of `model`, with `attachments` worn and `gestures` active, or
/// `None` before the skeleton names the inventory root.
fn build_mirror(
    model: &InventoryModel,
    attachments: &HashSet<InventoryKey>,
    gestures: &HashSet<InventoryKey>,
) -> Option<RlvInventoryMirror> {
    let root = model.agent_root()?;
    let mut mirror = RlvInventoryMirror::new(root.uuid());
    // Breadth first, so every parent is in before its children.
    for folder in model.subtree_folders(root) {
        let Some(info) = model.folder_info(folder) else {
            continue;
        };
        let Some(parent) = info.parent_id else {
            continue;
        };
        mirror.add_folder(
            folder.uuid(),
            parent.uuid(),
            &info.name,
            info.folder_type == FolderType::Outfit,
        );
    }
    let by_id: HashMap<InventoryKey, &ItemInfo> = model
        .all_loaded_items()
        .map(|item| (item.item_id, item))
        .collect();
    for item in by_id.keys() {
        mirror.note_present(item.uuid());
    }
    for folder in shared_folders(model, root) {
        for item in model.loaded_items_of(folder) {
            mirror.add_item(rlv_item(item));
            // A link's target, wherever it lives, is what a wear puts on.
            if item.asset_type == AssetType::Other(ASSET_CODE_LINK)
                && let Some(target) = by_id.get(&InventoryKey::from(item.asset_id))
            {
                mirror.add_item(rlv_item(target));
            }
        }
    }
    let wearables = worn_wearables(model);
    // The two sets in a fixed order, so a rebuild of an unchanged inventory is
    // the same mirror and does not wake what watches it.
    let mut attachments: Vec<InventoryKey> = attachments.iter().copied().collect();
    attachments.sort_unstable();
    let mut gestures: Vec<InventoryKey> = gestures.iter().copied().collect();
    gestures.sort_unstable();
    let worn_items = wearables
        .iter()
        .map(|&(_slot, item)| item)
        .chain(attachments.iter().copied())
        .chain(gestures.iter().copied());
    for item in worn_items {
        if let Some(info) = by_id.get(&item) {
            mirror.add_item(rlv_item(info));
        }
    }
    for (slot, item) in wearables {
        if let Some(slot) = RlvWearableSlot::from_code(slot.to_code()) {
            mirror.wear(slot, item.uuid());
        }
    }
    for gesture in gestures {
        mirror.activate_gesture(gesture.uuid());
    }
    Some(mirror)
}

/// Rebuild [`RlvInventoryMirror`] when the inventory, the worn attachments or
/// the active gestures change.
pub(crate) fn publish_rlv_inventory(
    model: Res<InventoryModel>,
    attachments: Res<WornAttachments>,
    gestures: Res<ActiveGestures>,
    mut mirror: ResMut<RlvInventoryMirror>,
) {
    if !model.is_changed() && !attachments.is_changed() && !gestures.is_changed() {
        return;
    }
    let rebuilt = build_mirror(&model, &attachments.items, &gestures.items).unwrap_or_default();
    mirror.set_if_neq(rebuilt);
}

/// Fetch every folder of the `#RLV` tree (and every folder a link in it points
/// at) as soon as it is known — each at most once, a page arriving adding its
/// child folders to the next pass, as the settings prefetch does.
fn prefetch_rlv_folders(mut model: ResMut<InventoryModel>, mut commands: MessageWriter<SlCommand>) {
    if !model.is_changed() {
        return;
    }
    let Some(root) = model.agent_root() else {
        return;
    };
    let wanted: Vec<InventoryFolderKey> = shared_folders(&model, root)
        .into_iter()
        .filter(|&folder| model.needs_fetch(folder))
        .collect();
    for folder in wanted {
        request_folder(&mut model, folder, &mut commands);
    }
}

/// The commands that wear and take off what `change` names, against the
/// inventory's current wear set — the legacy `AgentIsNowWearing` set and the
/// Current Outfit Folder links, as the inventory's own Wear and Take Off write
/// them.
///
/// A body part replaces its slot, as it always does; clothing is added beside
/// what stays on, because the engine has already listed what a replace takes
/// off.
fn wearable_commands(
    model: &InventoryModel,
    by_id: &HashMap<InventoryKey, &ItemInfo>,
    change: &RlvOutfitChange,
) -> (Vec<Command>, Vec<Command>) {
    let current = model.worn_wearables();
    let mut set: Vec<Wearable> = current.to_vec();
    let mut cof_links: Vec<CofLink> = cof_links_with_slots(model);
    let removed: Vec<InventoryKey> = change
        .take_off
        .iter()
        .map(|&item| InventoryKey::from(item))
        .collect();
    for &item in &removed {
        set = take_off_set(&set, item);
    }
    let mut cof = cof_remove_link_commands(&cof_links, &removed);
    cof_links.retain(|(link, _slot)| !removed.iter().any(|item| link.asset_id == item.uuid()));
    for &item in &change.wear {
        let Some(info) = by_id.get(&InventoryKey::from(item)).copied() else {
            warn!("rlv: cannot wear {item}: the inventory does not hold it");
            continue;
        };
        let body_part = wearable_type_of(info).is_body_part();
        let replaced = if body_part {
            replaced_by_wear(&set, info)
        } else {
            Vec::new()
        };
        set = wear_set(&set, info, !body_part);
        cof.extend(cof_wear_link_commands(
            model.cof_key(),
            &cof_links,
            info,
            &replaced,
        ));
        // The next layer of the same slot is numbered after this one.
        cof_links.retain(|(link, _slot)| !replaced.iter().any(|old| link.asset_id == old.uuid()));
        let mut linked = info.clone();
        linked.asset_id = info.item_id.uuid();
        cof_links.push((linked, Some(wearable_type_of(info))));
    }
    let wire = if set == current {
        Vec::new()
    } else {
        vec![Command::SetWearing(set), Command::RequestWearables]
    };
    (wire, cof)
}

/// What carrying out an outfit change needs.
#[derive(bevy::ecs::system::SystemParam)]
struct OutfitTargets<'w> {
    /// The inventory.
    model: Res<'w, InventoryModel>,
    /// Who the agent is, the owner every attach names.
    identity: Option<Res<'w, SlIdentity>>,
    /// The object mirror, for a temporary attachment's local id.
    objects: Option<Res<'w, ObjectState>>,
    /// The active gestures, kept in step with what is sent.
    gestures: ResMut<'w, ActiveGestures>,
}

/// Carry out every [`RlvOutfitRequest`]: removals first, then additions, as
/// `RlvForceWear::done` sends them.
fn apply_rlv_outfit_requests(
    mut requests: MessageReader<RlvOutfitRequest>,
    targets: OutfitTargets,
    mut commands: MessageWriter<SlCommand>,
) {
    let OutfitTargets {
        model,
        identity,
        objects,
        mut gestures,
    } = targets;
    let owner = identity
        .as_deref()
        .and_then(|identity| identity.agent_id)
        .map_or_else(Uuid::nil, |agent| agent.uuid());
    for RlvOutfitRequest(change) in requests.read() {
        let by_id: HashMap<InventoryKey, &ItemInfo> = model
            .all_loaded_items()
            .map(|item| (item.item_id, item))
            .collect();
        for attachment in &change.detach {
            if let Some(item) = attachment.item {
                commands.write(SlCommand(Command::DetachAttachmentIntoInventory {
                    item_id: InventoryKey::from(item),
                }));
            } else if let Some(objects) = objects.as_deref() {
                let local_ids = objects.scoped_by_full_id(attachment.root);
                if !local_ids.is_empty() {
                    commands.write(SlCommand(Command::DetachObjects { local_ids }));
                }
            }
        }
        let deactivate: Vec<InventoryKey> = change
            .deactivate_gestures
            .iter()
            .map(|&item| InventoryKey::from(item))
            .collect();
        if !deactivate.is_empty() {
            for item in &deactivate {
                gestures.items.remove(item);
            }
            commands.write(SlCommand(Command::DeactivateGestures {
                item_ids: deactivate,
            }));
        }
        let (wire, cof) = wearable_commands(&model, &by_id, change);
        for command in wire {
            commands.write(SlCommand(command));
        }
        write_cof_commands(&model, cof, &mut commands);
        let activate: Vec<GestureActivation> = change
            .activate_gestures
            .iter()
            .filter_map(|&item| by_id.get(&InventoryKey::from(item)))
            .map(|info| GestureActivation {
                item_id: info.item_id,
                asset_id: info.asset_id,
            })
            .collect();
        if !activate.is_empty() {
            for activation in &activate {
                gestures.items.insert(activation.item_id);
            }
            commands.write(SlCommand(Command::ActivateGestures { gestures: activate }));
        }
        for request in &change.attach {
            let Some(info) = by_id.get(&InventoryKey::from(request.item)) else {
                warn!(
                    "rlv: cannot attach {}: the inventory does not hold it",
                    request.item
                );
                continue;
            };
            commands.write(SlCommand(Command::RezAttachment(RezAttachment {
                item_id: info.item_id,
                owner_id: owner,
                attachment_point: request.point.map_or(AttachmentPoint::Default, |point| {
                    AttachmentPoint::from_code(point.index())
                }),
                mode: if request.add {
                    AttachmentMode::Add
                } else {
                    AttachmentMode::Replace
                },
                name: info.name.clone(),
                description: info.description.clone(),
            })));
        }
    }
}

/// The inventory's RLV side: the mirror, the `#RLV` prefetch, the outfit
/// requests, and give to `#RLV` and rename on wear
/// ([`RlvSharePlugin`](crate::rlv_share::RlvSharePlugin)).
#[derive(Debug)]
pub struct RlvOutfitPlugin;

impl Plugin for RlvOutfitPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(crate::rlv_share::RlvSharePlugin)
            .init_resource::<RlvInventoryMirror>()
            .add_message::<RlvOutfitRequest>()
            .add_systems(
                Update,
                (
                    prefetch_rlv_folders,
                    publish_rlv_inventory,
                    apply_rlv_outfit_requests,
                )
                    .chain(),
            );
    }
}

#[cfg(test)]
mod tests;
