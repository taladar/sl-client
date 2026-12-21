use std::collections::{HashMap, HashSet};

use pretty_assertions::assert_eq;
use sl_client_bevy::{
    ASSET_CODE_LINK, ASSET_CODE_LINK_FOLDER, AgentKey, AssetType, Command, FolderInfo, FolderState,
    FolderType, InventoryFolderKey, InventoryKey, InventoryType, ItemInfo, OwnerKey, Permissions,
    Permissions5, SaleInfo, Uuid, Wearable, WearableType,
};

use super::{build_mirror, rlv_item, wearable_commands};
use crate::inventory::InventoryModel;
use crate::world_api::rlv_inventory::{
    RlvInventorySource as _, RlvItemKind, RlvOutfitChange, RlvWearableSlot,
};

/// A folder of the skeleton.
fn folder(id: u128, parent: Option<u128>, name: &str, folder_type: FolderType) -> FolderInfo {
    FolderInfo {
        folder_id: InventoryFolderKey::from(Uuid::from_u128(id)),
        parent_id: parent.map(|key| InventoryFolderKey::from(Uuid::from_u128(key))),
        name: name.to_owned(),
        folder_type,
        version: 1,
        state: FolderState::Loaded { version: 1 },
    }
}

/// An item of a fetched page.
fn item(id: u128, folder: u128, name: &str, inv_type: InventoryType, flags: u32) -> ItemInfo {
    let permissions = Permissions5 {
        owner: Permissions::MODIFY,
        ..Permissions5::default()
    };
    ItemInfo {
        item_id: InventoryKey::from(Uuid::from_u128(id)),
        folder_id: InventoryFolderKey::from(Uuid::from_u128(folder)),
        name: name.to_owned(),
        description: String::new(),
        asset_id: Uuid::from_u128(id.wrapping_add(0x1_0000)),
        asset_type: match inv_type {
            InventoryType::Wearable if flags < 4 => AssetType::Bodypart,
            InventoryType::Wearable => AssetType::Clothing,
            InventoryType::Gesture => AssetType::Gesture,
            _other => AssetType::Object,
        },
        inv_type,
        flags,
        sale: SaleInfo::default(),
        creation_date: 0,
        owner: OwnerKey::Agent(AgentKey::from(Uuid::from_u128(0))),
        last_owner_id: Uuid::from_u128(0),
        creator_id: AgentKey::from(Uuid::from_u128(0)),
        group: None,
        permissions,
    }
}

/// A link in `folder` to `target`, with the target's type and flags.
fn link(id: u128, folder: u128, target: &ItemInfo, folder_link: bool) -> ItemInfo {
    let mut link = target.clone();
    link.item_id = InventoryKey::from(Uuid::from_u128(id));
    link.folder_id = InventoryFolderKey::from(Uuid::from_u128(folder));
    link.asset_id = target.item_id.uuid();
    link.asset_type = AssetType::Other(if folder_link {
        ASSET_CODE_LINK_FOLDER
    } else {
        ASSET_CODE_LINK
    });
    link
}

/// The wire code of the shirt slot.
const SHIRT: u32 = 4;

/// Root (1) with `#RLV` (2) › `Outfit` (3) holding a shirt (30) and a link to
/// the jacket (40) in `Clothes` (4); a Current Outfit Folder (5) wearing the
/// sweater (41), also in `Clothes`; and an outfit folder (6) outside `#RLV`.
fn model() -> InventoryModel {
    let mut model = InventoryModel::default();
    model.merge_folders(
        &[
            folder(1, None, "My Inventory", FolderType::RootInventory),
            folder(2, Some(1), "#RLV", FolderType::None),
            folder(3, Some(2), "Outfit", FolderType::None),
            folder(4, Some(1), "Clothes", FolderType::Clothing),
            folder(5, Some(1), "Current Outfit", FolderType::CurrentOutfit),
            folder(6, Some(1), "Party", FolderType::Outfit),
        ],
        false,
    );
    let shirt = item(30, 3, "Shirt", InventoryType::Wearable, SHIRT);
    let jacket = item(40, 4, "Jacket", InventoryType::Wearable, 8);
    let sweater = item(41, 4, "Sweater", InventoryType::Wearable, SHIRT);
    let jacket_link = link(31, 3, &jacket, false);
    let sweater_link = link(50, 5, &sweater, false);
    model.set_items(key(3), &[shirt, jacket_link]);
    model.set_items(key(4), &[jacket, sweater]);
    model.set_items(key(5), &[sweater_link]);
    model
}

/// Shorthand for a folder key.
fn key(id: u128) -> InventoryFolderKey {
    InventoryFolderKey::from(Uuid::from_u128(id))
}

/// Shorthand for an item uuid.
fn id(id: u128) -> Uuid {
    Uuid::from_u128(id)
}

#[test]
fn the_mirror_holds_the_shared_tree_its_link_targets_and_what_is_worn() {
    let model = model();
    let mirror = build_mirror(&model, &HashSet::new(), &HashSet::new()).unwrap_or_default();
    assert_eq!(mirror.inventory_root(), Some(id(1)));
    assert!(mirror.is_outfit_folder(id(6)));
    assert_eq!(
        mirror
            .folder_items(id(3))
            .iter()
            .map(|item| item.id)
            .collect::<Vec<_>>(),
        vec![id(31), id(30)],
        "in the inventory's order, by name: the jacket link, then the shirt"
    );
    // The link's target is held although its folder is outside `#RLV`, and
    // so is the worn sweater; the rest of `Clothes` is not.
    assert!(mirror.item(id(40)).is_some());
    assert!(mirror.item(id(41)).is_some());
    assert_eq!(
        mirror
            .folder_items(id(4))
            .iter()
            .map(|item| item.id)
            .collect::<Vec<_>>(),
        vec![id(40), id(41)]
    );
    let shirt = RlvWearableSlot::from_name("shirt");
    if let Some(shirt) = shirt {
        assert_eq!(mirror.outfit().wearables_on(shirt), &[id(41)]);
    }
    assert!(mirror.is_worn(id(41)));
    assert!(!mirror.is_worn(id(30)));
}

#[test]
fn an_item_maps_its_kind_slot_link_and_permissions() {
    let shirt = item(30, 3, "Shirt", InventoryType::Wearable, SHIRT);
    let record = rlv_item(&shirt);
    assert_eq!(record.kind, RlvItemKind::Clothing);
    assert_eq!(record.slot, RlvWearableSlot::from_name("shirt"));
    assert!(record.modifiable);
    let shape = item(32, 3, "Shape", InventoryType::Wearable, 0);
    assert_eq!(rlv_item(&shape).kind, RlvItemKind::BodyPart);
    let mut locked = item(33, 3, "Cuffs", InventoryType::Object, 0);
    locked.permissions.owner = Permissions::empty();
    let record = rlv_item(&locked);
    assert_eq!(record.kind, RlvItemKind::Object);
    assert!(!record.modifiable);
    let folder_link = link(34, 3, &shirt, true);
    let record = rlv_item(&folder_link);
    assert_eq!(record.kind, RlvItemKind::FolderLink);
    assert_eq!(record.link, Some(id(30)));
}

#[test]
fn a_forced_change_takes_off_then_wears_with_cof_links() {
    let model = model();
    let by_id: HashMap<InventoryKey, &ItemInfo> = model
        .all_loaded_items()
        .map(|item| (item.item_id, item))
        .collect();
    let mut change = RlvOutfitChange::default();
    change.take_off = vec![id(41)];
    change.wear = vec![id(30)];
    let (wire, cof) = wearable_commands(&model, &by_id, &change);
    // The legacy set is empty here (the grid keeps a COF), so the shirt goes
    // on alone.
    let expected = vec![Wearable {
        item_id: InventoryKey::from(id(30)),
        asset_id: None,
        wearable_type: WearableType::from_code(4),
    }];
    assert!(matches!(
        wire.as_slice(),
        [Command::SetWearing(set), Command::RequestWearables] if set == &expected
    ));
    // The sweater's link goes, and the shirt is linked in.
    assert!(matches!(
        cof.first(),
        Some(Command::RemoveInventoryItems(links)) if links == &vec![InventoryKey::from(id(50))]
    ));
    assert!(cof.iter().any(|command| matches!(
        command,
        Command::LinkInventoryItem(link) if link.linked_id
            == sl_client_bevy::InventoryItemOrFolderKey::Item(InventoryKey::from(id(30)))
    )));
}
