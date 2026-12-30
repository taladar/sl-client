//! Outfits over a small inventory: resolving links, rewriting the Current
//! Outfit Folder, the dirty check and the save. The fixtures serve the row
//! and window tests too.

use super::*;
use pretty_assertions::assert_eq;
use sl_client_bevy::{OwnerKey, Permissions, Permissions5, SaleInfo};

/// My Inventory.
pub(crate) const ROOT: u128 = 0x100;
/// The Clothing folder, where the originals live.
pub(crate) const CLOTHING: u128 = 0x101;
/// The Trash.
pub(crate) const TRASH: u128 = 0x102;
/// My Outfits.
pub(crate) const MY_OUTFITS: u128 = 0x103;
/// The Current Outfit Folder.
pub(crate) const COF: u128 = 0x104;
/// The saved outfit *Summer*.
pub(crate) const SUMMER: u128 = 0x110;
/// The saved outfit *Office*.
pub(crate) const OFFICE: u128 = 0x111;

/// The original shape.
pub(crate) const SHAPE: u128 = 0x1;
/// The original red shirt.
pub(crate) const RED_SHIRT: u128 = 0x2;
/// The original blue shirt.
pub(crate) const BLUE_SHIRT: u128 = 0x3;
/// The original hat, an object.
pub(crate) const HAT: u128 = 0x4;
/// The original wave, a gesture.
pub(crate) const WAVE: u128 = 0x5;
/// Another original shape.
pub(crate) const TALL_SHAPE: u128 = 0x6;

/// The folder key `id`.
pub(crate) fn folder_key(id: u128) -> InventoryFolderKey {
    InventoryFolderKey::from(Uuid::from_u128(id))
}

/// The item key `id`.
pub(crate) fn item_key(id: u128) -> InventoryKey {
    InventoryKey::from(Uuid::from_u128(id))
}

/// A fetched folder.
pub(crate) fn folder(id: u128, parent: Option<u128>, name: &str, kind: FolderType) -> FolderInfo {
    FolderInfo {
        folder_id: folder_key(id),
        parent_id: parent.map(folder_key),
        name: name.to_owned(),
        folder_type: kind,
        version: 1,
        state: FolderState::Loaded { version: 1 },
    }
}

/// An item of `inv_type` in `folder`.
pub(crate) fn item(id: u128, folder: u128, name: &str, inv_type: InventoryType) -> ItemInfo {
    ItemInfo {
        item_id: item_key(id),
        folder_id: folder_key(folder),
        name: name.to_owned(),
        description: String::new(),
        asset_id: Uuid::from_u128(id | 0xa000),
        asset_type: match inv_type {
            InventoryType::Gesture => AssetType::Gesture,
            _other => AssetType::Object,
        },
        inv_type,
        flags: 0,
        sale: SaleInfo::default(),
        creation_date: 0,
        owner: OwnerKey::Agent(AgentKey::from(Uuid::from_u128(0xa))),
        last_owner_id: Uuid::nil(),
        creator_id: AgentKey::from(Uuid::from_u128(0xa)),
        group: None,
        permissions: Permissions5 {
            owner: Permissions::ALL,
            ..Permissions5::empty()
        },
    }
}

/// A wearable of `slot` among the originals.
pub(crate) fn wearable(id: u128, name: &str, slot: WearableType) -> ItemInfo {
    ItemInfo {
        asset_type: if slot.is_body_part() {
            AssetType::Bodypart
        } else {
            AssetType::Clothing
        },
        flags: u32::from(slot.to_code()),
        ..item(id, CLOTHING, name, InventoryType::Wearable)
    }
}

/// A link `id` in `folder` to `target`, described `description`. As on the
/// grid, it says nothing of the wearable slot itself.
pub(crate) fn link(id: u128, folder: u128, target: &ItemInfo, description: &str) -> ItemInfo {
    ItemInfo {
        asset_id: target.item_id.uuid(),
        asset_type: AssetType::Other(ASSET_CODE_LINK),
        description: description.to_owned(),
        ..item(id, folder, &target.name, target.inv_type)
    }
}

/// A folder link `id` in the Current Outfit Folder to `target`.
pub(crate) fn folder_link(id: u128, target: u128) -> ItemInfo {
    ItemInfo {
        asset_id: Uuid::from_u128(target),
        asset_type: AssetType::Other(ASSET_CODE_LINK_FOLDER),
        ..item(id, COF, "outfit", InventoryType::Category)
    }
}

/// The originals.
pub(crate) fn originals() -> Vec<ItemInfo> {
    vec![
        wearable(SHAPE, "My shape", WearableType::Shape),
        wearable(RED_SHIRT, "Red shirt", WearableType::Shirt),
        wearable(BLUE_SHIRT, "Blue shirt", WearableType::Shirt),
        item(HAT, CLOTHING, "Hat", InventoryType::Object),
        item(WAVE, CLOTHING, "Wave", InventoryType::Gesture),
        wearable(TALL_SHAPE, "Tall shape", WearableType::Shape),
    ]
}

/// The original `id`.
pub(crate) fn original(id: u128) -> ItemInfo {
    originals()
        .into_iter()
        .find(|item| item.item_id == item_key(id))
        .unwrap_or_else(|| item(id, CLOTHING, "missing", InventoryType::Object))
}

/// The inventory: the originals; *Summer* (the shape, the blue shirt over the
/// red one, the hat); *Office* (the red shirt); and Summer worn.
pub(crate) fn inventory() -> InventoryModel {
    let mut model = InventoryModel::default();
    model.merge_folders(
        &[
            folder(ROOT, None, "My Inventory", FolderType::RootInventory),
            folder(CLOTHING, Some(ROOT), "Clothing", FolderType::Clothing),
            folder(TRASH, Some(ROOT), "Trash", FolderType::Trash),
            folder(MY_OUTFITS, Some(ROOT), "My Outfits", FolderType::MyOutfits),
            folder(COF, Some(ROOT), "Current Outfit", FolderType::CurrentOutfit),
            folder(SUMMER, Some(MY_OUTFITS), "Summer", FolderType::Outfit),
            folder(OFFICE, Some(MY_OUTFITS), "Office", FolderType::Outfit),
        ],
        false,
    );
    model.set_items(folder_key(CLOTHING), &originals());
    model.set_items(
        folder_key(SUMMER),
        &[
            link(0x22, SUMMER, &original(BLUE_SHIRT), "@401"),
            link(0x21, SUMMER, &original(RED_SHIRT), "@400"),
            link(0x20, SUMMER, &original(SHAPE), ""),
            link(0x23, SUMMER, &original(HAT), ""),
        ],
    );
    model.set_items(
        folder_key(OFFICE),
        &[link(0x30, OFFICE, &original(RED_SHIRT), "@400")],
    );
    model.set_items(folder_key(COF), &worn_summer());
    model
}

/// The Current Outfit Folder's links while *Summer* is worn unchanged.
pub(crate) fn worn_summer() -> Vec<ItemInfo> {
    vec![
        folder_link(0x40, SUMMER),
        link(0x41, COF, &original(SHAPE), ""),
        link(0x42, COF, &original(RED_SHIRT), "@400"),
        link(0x43, COF, &original(BLUE_SHIRT), "@401"),
        link(0x44, COF, &original(HAT), ""),
    ]
}

/// The links `commands` make, as (target, description).
fn made(commands: &[Command]) -> Vec<(Uuid, String)> {
    commands
        .iter()
        .filter_map(|command| match command {
            Command::LinkInventoryItem(link) => Some((
                match link.linked_id {
                    InventoryItemOrFolderKey::Item(item) => item.uuid(),
                    InventoryItemOrFolderKey::Folder(folder) => folder.uuid(),
                },
                link.description.clone(),
            )),
            _other => None,
        })
        .collect()
}

/// The links `commands` remove.
fn removed(commands: &[Command]) -> Vec<InventoryKey> {
    commands
        .iter()
        .filter_map(|command| match command {
            Command::RemoveInventoryItems(items) => Some(items.clone()),
            _other => None,
        })
        .flatten()
        .collect()
}

/// The links `commands` describe anew, as (link, description).
fn described(commands: &[Command]) -> Vec<(InventoryKey, String)> {
    commands
        .iter()
        .filter_map(|command| match command {
            Command::UpdateInventoryItem { item, .. } => {
                Some((item.item_id, item.description.clone()))
            }
            _other => None,
        })
        .collect()
}

/// An outfit's links resolve to the originals, the clothing innermost first by
/// its tokens whatever order the folder lists it in.
#[test]
fn an_outfit_resolves_to_its_originals_in_layer_order() {
    let model = inventory();
    let pieces: Vec<InventoryKey> = outfit_pieces(&model, folder_key(SUMMER))
        .into_iter()
        .map(|piece| piece.item_id)
        .collect();
    let shirts: Vec<InventoryKey> = pieces
        .iter()
        .copied()
        .filter(|piece| *piece == item_key(RED_SHIRT) || *piece == item_key(BLUE_SHIRT))
        .collect();
    assert_eq!(shirts, vec![item_key(RED_SHIRT), item_key(BLUE_SHIRT)]);
    assert!(pieces.contains(&item_key(SHAPE)));
    assert!(pieces.contains(&item_key(HAT)));
    assert_eq!(pieces.len(), 4);
}

/// A second body part of a slot and a link to nothing are left out.
#[test]
fn a_broken_link_and_a_second_body_part_are_left_out() {
    let mut model = inventory();
    let gone = wearable(0x99, "Gone", WearableType::Pants);
    model.set_items(
        folder_key(OFFICE),
        &[
            link(0x30, OFFICE, &original(SHAPE), ""),
            link(0x31, OFFICE, &original(TALL_SHAPE), ""),
            link(0x32, OFFICE, &gone, "@500"),
        ],
    );
    let pieces: Vec<InventoryKey> = outfit_pieces(&model, folder_key(OFFICE))
        .into_iter()
        .map(|piece| piece.item_id)
        .collect();
    assert_eq!(pieces, vec![item_key(SHAPE)]);
    assert!(!links_resolve(&model, folder_key(OFFICE)));
    assert!(links_resolve(&model, folder_key(SUMMER)));
}

/// Several new layers of one slot get a place each, above what stays, which is
/// numbered from the innermost.
#[test]
fn each_new_layer_gets_its_own_place() {
    let red = original(RED_SHIRT);
    let blue = original(BLUE_SHIRT);
    let green = wearable(0x7, "Green shirt", WearableType::Shirt);
    let links = vec![(link(0x42, COF, &red, "@403"), Some(WearableType::Shirt))];
    let commands = cof_rewrite_commands(Some(folder_key(COF)), &links, &[], &[blue, green]);
    assert_eq!(
        described(&commands),
        vec![(item_key(0x42), "@400".to_owned())]
    );
    assert_eq!(
        made(&commands),
        vec![
            (Uuid::from_u128(BLUE_SHIRT), "@401".to_owned()),
            (Uuid::from_u128(0x7), "@402".to_owned()),
        ]
    );
    assert_eq!(removed(&commands), Vec::new());
}

/// An item that is linked already keeps its link and takes its new place; an
/// attachment is not linked here.
#[test]
fn a_linked_piece_keeps_its_link() {
    let model = inventory();
    let pieces = [original(BLUE_SHIRT), original(RED_SHIRT), original(HAT)];
    let commands = cof_rewrite_commands(
        Some(folder_key(COF)),
        &cof_links_with_slots(&model),
        &[],
        &pieces,
    );
    assert_eq!(made(&commands), Vec::new());
    assert_eq!(
        described(&commands),
        vec![
            (item_key(0x43), "@400".to_owned()),
            (item_key(0x42), "@401".to_owned()),
        ]
    );
}

/// Replacing takes off everything the new outfit lacks but a body part it has
/// no other for.
#[test]
fn a_replacement_keeps_the_body_parts_it_lacks() {
    let model = inventory();
    let dropped = |pieces: &[ItemInfo]| {
        let mut dropped = dropped_by_replace(&model, pieces);
        dropped.sort_unstable();
        dropped
    };
    assert_eq!(
        dropped(&[original(RED_SHIRT)]),
        vec![item_key(BLUE_SHIRT), item_key(HAT)]
    );
    assert_eq!(
        dropped(&[original(TALL_SHAPE)]),
        vec![
            item_key(SHAPE),
            item_key(RED_SHIRT),
            item_key(BLUE_SHIRT),
            item_key(HAT),
        ]
    );
}

/// The base outfit is the outfit folder the Current Outfit Folder links,
/// unless it is in the Trash.
#[test]
fn the_base_outfit_is_the_linked_folder() {
    let mut model = inventory();
    assert_eq!(
        base_outfit(&model).map(|info| info.folder_id),
        Some(folder_key(SUMMER))
    );
    model.set_items(folder_key(COF), &[folder_link(0x40, CLOTHING)]);
    assert_eq!(base_outfit(&model), None, "not an outfit folder");
    model.merge_folders(
        &[folder(0x112, Some(TRASH), "Old", FolderType::Outfit)],
        false,
    );
    model.set_items(folder_key(COF), &[folder_link(0x40, 0x112)]);
    assert_eq!(base_outfit(&model), None, "thrown away");
}

/// Naming another outfit replaces the folder link; naming the same one again
/// does nothing; naming none drops it.
#[test]
fn the_base_link_follows_the_outfit() {
    let model = inventory();
    let cof = Some(folder_key(COF));
    let to_office =
        base_link_commands(cof, model.cof_items(), Some((folder_key(OFFICE), "Office")));
    assert_eq!(removed(&to_office), vec![item_key(0x40)]);
    assert_eq!(
        made(&to_office),
        vec![(Uuid::from_u128(OFFICE), String::new())]
    );
    let again = base_link_commands(cof, model.cof_items(), Some((folder_key(SUMMER), "Summer")));
    assert_eq!(again.len(), 0);
    let none = base_link_commands(cof, model.cof_items(), None);
    assert_eq!(removed(&none), vec![item_key(0x40)]);
    assert_eq!(made(&none), Vec::new());
}

/// An outfit is changed by an item more or less and by another layer order,
/// not by how its links are named or numbered.
#[test]
fn an_outfit_is_dirty_when_it_differs() {
    let mut model = inventory();
    assert!(!is_outfit_dirty(&model));

    let mut renumbered = worn_summer();
    for (link, description) in renumbered.iter_mut().skip(2).zip(["@405", "@409"]) {
        description.clone_into(&mut link.description);
        "renamed".clone_into(&mut link.name);
    }
    model.set_items(folder_key(COF), &renumbered);
    assert!(!is_outfit_dirty(&model), "same outfit, other spelling");

    let mut swapped = worn_summer();
    for (link, description) in swapped.iter_mut().skip(2).zip(["@401", "@400"]) {
        description.clone_into(&mut link.description);
    }
    model.set_items(folder_key(COF), &swapped);
    assert!(is_outfit_dirty(&model), "the layers changed places");

    let mut without_hat = worn_summer();
    without_hat.truncate(4);
    model.set_items(folder_key(COF), &without_hat);
    assert!(is_outfit_dirty(&model), "the hat is off");
}

/// A save writes only what differs, numbers the layers afresh, and leaves the
/// outfit's picture and what is not a link alone.
#[test]
fn a_save_writes_the_difference() {
    let mut model = inventory();
    let picture = item(0x8, CLOTHING, "Photo", InventoryType::Texture);
    let existing = [
        link(0x30, OFFICE, &original(RED_SHIRT), "@400"),
        link(0x31, OFFICE, &original(TALL_SHAPE), ""),
        link(0x32, OFFICE, &picture, ""),
        item(0x33, OFFICE, "A real object", InventoryType::Object),
    ];
    model.set_items(
        folder_key(COF),
        &[
            folder_link(0x40, OFFICE),
            link(0x41, COF, &original(SHAPE), ""),
            link(0x42, COF, &original(RED_SHIRT), "@407"),
            link(0x43, COF, &original(BLUE_SHIRT), "@403"),
        ],
    );
    let commands = save_commands(folder_key(OFFICE), &existing, &cof_links_with_slots(&model));
    assert_eq!(removed(&commands), vec![item_key(0x31)]);
    assert_eq!(
        described(&commands),
        vec![(item_key(0x30), "@401".to_owned())]
    );
    assert_eq!(
        made(&commands),
        vec![
            (Uuid::from_u128(BLUE_SHIRT), "@400".to_owned()),
            (Uuid::from_u128(SHAPE), String::new()),
        ]
    );
}

/// A new outfit's folder gets a link for everything worn, and not the link to
/// the outfit it came from.
#[test]
fn a_new_outfit_links_everything_worn() {
    let model = inventory();
    let commands = save_commands(folder_key(0x120), &[], &cof_links_with_slots(&model));
    assert_eq!(removed(&commands), Vec::new());
    let mut targets: Vec<Uuid> = made(&commands)
        .into_iter()
        .map(|(target, _description)| target)
        .collect();
    targets.sort_unstable();
    assert_eq!(
        targets,
        [SHAPE, RED_SHIRT, BLUE_SHIRT, HAT]
            .map(Uuid::from_u128)
            .to_vec()
    );
}

/// The links' new descriptions when the worn link `id` moves `direction`.
fn moved(links: &[ItemInfo], id: u128, direction: LayerMove) -> Vec<(InventoryKey, String)> {
    let mut model = inventory();
    model.set_items(folder_key(COF), links);
    described(&move_layer_commands(
        &cof_links_with_slots(&model),
        item_key(id),
        direction,
    ))
}

/// A layer swaps its token with its neighbour's, and stays where it is at the
/// end of its slot.
#[test]
fn a_layer_moves_past_its_neighbour() {
    let links = worn_summer();
    let swapped = vec![
        (item_key(0x43), "@400".to_owned()),
        (item_key(0x42), "@401".to_owned()),
    ];
    assert_eq!(moved(&links, 0x42, LayerMove::Outward), swapped);
    assert_eq!(moved(&links, 0x43, LayerMove::Inward), swapped);
    assert_eq!(moved(&links, 0x42, LayerMove::Inward), vec![]);
    assert_eq!(moved(&links, 0x43, LayerMove::Outward), vec![]);
}

/// What is no clothing layer of the Current Outfit Folder does not move: a
/// body part, an attachment, the outfit's own link, or the original item.
#[test]
fn only_a_worn_layer_moves() {
    let links = worn_summer();
    for id in [0x41, 0x44, 0x40, RED_SHIRT] {
        assert_eq!(moved(&links, id, LayerMove::Outward), vec![], "{id:#x}");
        assert_eq!(moved(&links, id, LayerMove::Inward), vec![], "{id:#x}");
    }
}

/// A move numbers the whole slot afresh, so layers without a token, or with
/// gaps between them, end up in the order they were shown in.
#[test]
fn a_move_numbers_the_slot_afresh() {
    let green = wearable(0x7, "Green shirt", WearableType::Shirt);
    let links = vec![
        link(0x42, COF, &original(RED_SHIRT), "@405"),
        link(0x43, COF, &original(BLUE_SHIRT), ""),
        link(0x45, COF, &green, "@400"),
    ];
    let mut model = inventory();
    let mut all = originals();
    all.push(green);
    model.set_items(folder_key(CLOTHING), &all);
    model.set_items(folder_key(COF), &links);
    // Shown from the body out: green, red, blue. The blue one moves inward.
    let commands = move_layer_commands(
        &cof_links_with_slots(&model),
        item_key(0x43),
        LayerMove::Inward,
    );
    assert_eq!(
        described(&commands),
        vec![
            (item_key(0x43), "@401".to_owned()),
            (item_key(0x42), "@402".to_owned()),
        ]
    );
}
