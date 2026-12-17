//! **Wear clothing now**: the Buy Contents floater's checkbox, which wears the
//! bought clothing once it is in the inventory.
//!
//! The reference sets `LLInventoryState::sWearNewClothing` on Buy and wears
//! every wearable of the next `BulkUpdateInventory` that carries any
//! (`LLDispatchBulkUpdateInventory`), replacing what is worn in its slot
//! (`wearItemOnAvatar(…, replace = true)`). Neither grid sends the items that
//! way: Second Life's bulk update after a contents purchase holds only the new
//! folder, named after the object, and OpenSim sends the folder and its items
//! as unasked `InventoryDescendents` (`book/src/gridspec/economy.md`). So the
//! reference's flag waits for some *later* bulk update with wearables in it,
//! which need not be the purchase's.
//!
//! Here the purchase is followed by its folder instead: arming notes the
//! folders already named after the object, the first new folder of that name
//! is the purchase's, its contents are asked for, and the wearables in them are
//! worn as the reference wears them — each replacing its slot, in the order
//! listed, and linked into the Current Outfit Folder as the Wear action links
//! them. Body parts and clothing alike: `wearItemOnAvatar` does both.
//! Attachments are not worn; the reference's check counts and wears
//! `IT_WEARABLE` items only.

use bevy::prelude::*;
use sl_client_bevy::{
    Command, InventoryFolder, InventoryFolderKey, InventoryItem, InventoryType, ItemInfo,
    SlCommand, SlEvent, SlSessionEvent, Wearable,
};
use std::collections::HashSet;

use crate::inventory::InventoryModel;
use crate::inventory_actions::{
    cof_links_with_slots, cof_wear_link_commands, replaced_by_wear, wear_set, write_cof_commands,
};

/// Wear the clothing of the contents just bought from the object named
/// `object_name`, once they are in the inventory.
#[derive(Message, Debug, Clone, PartialEq, Eq)]
pub struct WearBoughtContents {
    /// The object's name, which the grid gives the new folder.
    pub object_name: String,
}

/// A purchase whose clothing is waiting to be worn.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Pending {
    /// The name the new folder will have.
    name: String,
    /// The folders of that name held when the purchase was made, which are
    /// not the purchase's.
    known: HashSet<InventoryFolderKey>,
    /// The purchase's folder, once it has arrived, its contents asked for.
    folder: Option<InventoryFolderKey>,
}

/// The purchase waiting to have its clothing worn, if any. A second purchase
/// replaces the first, as the reference's single flag does.
#[derive(Resource, Debug, Default)]
pub struct PendingWearBought(Option<Pending>);

/// Take a request to wear what a purchase brings.
pub(crate) fn arm_wear_bought(
    mut requests: MessageReader<WearBoughtContents>,
    model: Res<InventoryModel>,
    mut pending: ResMut<PendingWearBought>,
) {
    for request in requests.read() {
        pending.0 = Some(Pending {
            known: model.folders_named(&request.object_name),
            name: request.object_name.clone(),
            folder: None,
        });
    }
}

/// The purchase's folder among `folders`, if one of them is it.
fn new_folder_of(pending: &Pending, folders: &[InventoryFolder]) -> Option<InventoryFolderKey> {
    folders
        .iter()
        .find(|folder| folder.name == pending.name && !pending.known.contains(&folder.folder_id))
        .map(|folder| folder.folder_id)
}

/// Follow the purchase to its folder, ask for the folder's contents, and wear
/// the wearables in them.
pub(crate) fn wear_bought_contents(
    mut events: MessageReader<SlEvent>,
    model: Res<InventoryModel>,
    mut pending: ResMut<PendingWearBought>,
    mut commands: MessageWriter<SlCommand>,
) {
    for event in events.read() {
        let Some(waiting) = pending.0.as_mut() else {
            return;
        };
        let (folders, items, page_of): (&[InventoryFolder], &[InventoryItem], _) = match &event.0 {
            SlSessionEvent::InventoryBulkUpdate { folders, items, .. } => (folders, items, None),
            SlSessionEvent::InventoryDescendents {
                folder_id,
                folders,
                items,
                ..
            } => (folders, items, Some(*folder_id)),
            _ => continue,
        };
        if waiting.folder.is_none()
            && let Some(folder) = new_folder_of(waiting, folders)
        {
            waiting.folder = Some(folder);
            commands.write(SlCommand(Command::RequestFolderContents(folder)));
        }
        let Some(folder) = waiting.folder else {
            continue;
        };
        // The folder's own listing is the answer; a bulk update carrying
        // items filed in it (a grid that sends them so) is one too.
        let bought: Vec<ItemInfo> = items
            .iter()
            .filter(|item| item.folder_id == folder)
            .map(ItemInfo::from_item)
            .collect();
        if page_of != Some(folder) && bought.is_empty() {
            continue;
        }
        pending.0 = None;
        wear_bought(&bought, &model, &mut commands);
    }
}

/// The wear-set after wearing each of `items`' wearables in turn, each
/// replacing its slot: what the reference's loop of
/// `wearItemOnAvatar(…, replace = true)` ends with.
fn worn_after(current: &[Wearable], items: &[ItemInfo]) -> Vec<Wearable> {
    items
        .iter()
        .filter(|item| item.inv_type == InventoryType::Wearable)
        .fold(current.to_vec(), |set, item| wear_set(&set, item, false))
}

/// Wear the wearables among `items`, replacing their slots, and link them
/// into the Current Outfit Folder.
fn wear_bought(
    items: &[ItemInfo],
    model: &InventoryModel,
    commands: &mut MessageWriter<SlCommand>,
) {
    let wearables: Vec<&ItemInfo> = items
        .iter()
        .filter(|item| item.inv_type == InventoryType::Wearable)
        .collect();
    if wearables.is_empty() {
        return;
    }
    commands.write(SlCommand(Command::SetWearing(worn_after(
        model.worn_wearables(),
        items,
    ))));
    commands.write(SlCommand(Command::RequestWearables));
    let mut cof_batch = Vec::new();
    for item in wearables {
        let replaced = replaced_by_wear(model.worn_wearables(), item);
        cof_batch.extend(cof_wear_link_commands(
            model.cof_key(),
            &cof_links_with_slots(model),
            item,
            &replaced,
        ));
    }
    write_cof_commands(model, cof_batch, commands);
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{
        AgentKey, AssetType, InventoryKey, OwnerKey, Permissions5, SaleInfo, Uuid, WearableType,
    };

    /// A wearable item of `slot`, keyed `id`.
    fn wearable(id: u128, slot: WearableType) -> ItemInfo {
        ItemInfo {
            item_id: InventoryKey::from(Uuid::from_u128(id)),
            folder_id: InventoryFolderKey::from(Uuid::from_u128(1)),
            name: format!("item {id}"),
            description: String::new(),
            asset_id: Uuid::from_u128(id),
            asset_type: AssetType::Clothing,
            inv_type: InventoryType::Wearable,
            flags: u32::from(slot.to_code()),
            sale: SaleInfo::default(),
            creation_date: 0,
            owner: OwnerKey::Agent(AgentKey::from(Uuid::from_u128(2))),
            last_owner_id: Uuid::nil(),
            creator_id: AgentKey::from(Uuid::from_u128(2)),
            group: None,
            permissions: Permissions5::empty(),
        }
    }

    /// Each bought wearable replaces its slot, the later of two in one slot
    /// winning, and what else is worn stays on.
    #[test]
    fn bought_wearables_replace_their_slots_in_order() {
        let worn_shirt = Wearable {
            item_id: InventoryKey::from(Uuid::from_u128(10)),
            asset_id: None,
            wearable_type: WearableType::Shirt,
        };
        let worn_pants = Wearable {
            item_id: InventoryKey::from(Uuid::from_u128(11)),
            asset_id: None,
            wearable_type: WearableType::Pants,
        };
        let mut script = wearable(22, WearableType::Shirt);
        script.inv_type = InventoryType::Script;
        let bought = [
            wearable(20, WearableType::Shirt),
            wearable(21, WearableType::Shirt),
            script,
        ];
        let after = worn_after(&[worn_shirt, worn_pants], &bought);
        let ids: Vec<(WearableType, InventoryKey)> = after
            .iter()
            .map(|worn| (worn.wearable_type, worn.item_id))
            .collect();
        assert_eq!(
            ids,
            vec![
                (WearableType::Pants, worn_pants.item_id),
                (WearableType::Shirt, InventoryKey::from(Uuid::from_u128(21))),
            ]
        );
    }

    /// The purchase's folder is the first of its name that was not held
    /// before the purchase.
    #[test]
    fn the_purchase_folder_is_the_new_one_of_its_name() {
        let old = InventoryFolderKey::from(Uuid::from_u128(5));
        let new = InventoryFolderKey::from(Uuid::from_u128(6));
        let pending = Pending {
            name: "Vendor".to_owned(),
            known: HashSet::from([old]),
            folder: None,
        };
        let folder = |id, name: &str| InventoryFolder {
            folder_id: id,
            parent_id: None,
            name: name.to_owned(),
            folder_type: -1,
            version: 1,
        };
        assert_eq!(new_folder_of(&pending, &[folder(old, "Vendor")]), None);
        assert_eq!(
            new_folder_of(
                &pending,
                &[
                    folder(InventoryFolderKey::from(Uuid::from_u128(7)), "Other"),
                    folder(old, "Vendor"),
                    folder(new, "Vendor"),
                ]
            ),
            Some(new)
        );
    }
}
