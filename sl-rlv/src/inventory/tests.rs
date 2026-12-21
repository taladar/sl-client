//! The `#RLV` naming, path and collection rules.

use pretty_assertions::assert_eq;
use uuid::Uuid;

use super::{
    RlvInventoryItem, RlvItemKind, RlvOutfitAction, RlvSharedInventory, RlvSharedSettings,
    attach_point_of_folder_name, attach_point_of_item, is_folded_folder, is_item_strippable,
};
use crate::query::{RlvAttachmentPoint, RlvFolderWearChild, RlvFolderWearCounts};
use crate::test_fixture::{Inventory, ROOT};

/// A boxed error so tests can use `?` instead of the disallowed `unwrap`.
type TestError = Box<dyn core::error::Error>;

/// Shorthand for a fixture id.
const fn id(value: u128) -> Uuid {
    Uuid::from_u128(value)
}

/// The point `name` spells.
fn point(name: &str) -> Result<RlvAttachmentPoint, TestError> {
    RlvAttachmentPoint::from_name(name).ok_or_else(|| format!("no point {name}").into())
}

/// `#RLV` with an outfit of a few folders:
///
/// ```text
/// #RLV (0x10)
///   Outfits (0x11)
///     Latex (0x12)          Catsuit [upper], Gloves (left hand)
///       .(neck) (0x13)      Collar
///       +Extras (0x14)      Belt (pelvis)
///       .hidden (0x15)      Secret (chest)
///     Cotton (0x16)         Dress
///   ~gift (0x17)
/// ```
fn outfits() -> Inventory {
    Inventory::new()
        .folder(0x10, ROOT, "#RLV")
        .folder(0x11, id(0x10), "Outfits")
        .folder(0x12, id(0x11), "Latex")
        .folder(0x13, id(0x12), ".(neck)")
        .folder(0x14, id(0x12), "+Extras")
        .folder(0x15, id(0x12), ".hidden")
        .folder(0x16, id(0x11), "Cotton")
        .folder(0x17, id(0x10), "~gift")
        .clothing(0x20, id(0x12), "Catsuit", "undershirt")
        .object(0x21, id(0x12), "Gloves (left hand)")
        .object(0x22, id(0x13), "Collar")
        .object(0x23, id(0x14), "Belt (pelvis)")
        .object(0x24, id(0x15), "Secret (chest)")
        .clothing(0x25, id(0x16), "Dress", "skirt")
}

#[test]
fn folder_names_name_points_the_modern_and_the_legacy_way() -> Result<(), TestError> {
    assert_eq!(
        attach_point_of_folder_name(".(skull)", false),
        Some(point("skull")?)
    );
    assert_eq!(attach_point_of_folder_name("(skull)", false), None);
    assert_eq!(attach_point_of_folder_name("Hat (skull)", false), None);

    assert_eq!(
        attach_point_of_folder_name(".(skull)", true),
        Some(point("skull")?)
    );
    assert_eq!(
        attach_point_of_folder_name("(skull)", true),
        Some(point("skull")?)
    );
    assert_eq!(
        attach_point_of_folder_name("skull", true),
        Some(point("skull")?)
    );
    assert_eq!(
        attach_point_of_folder_name(".skull", true),
        Some(point("skull")?)
    );
    assert_eq!(
        attach_point_of_folder_name("Hat (red) (skull)", true),
        Some(point("skull")?),
        "anything around the parentheses reads the last block"
    );
    assert_eq!(attach_point_of_folder_name("Hats", true), None);

    assert!(is_folded_folder(".(nostrip)", false));
    assert!(
        !is_folded_folder("(nostrip)", true),
        "only the dotted nostrip folds"
    );
    Ok(())
}

#[test]
fn an_item_names_its_point_by_name_or_folder() -> Result<(), TestError> {
    let inventory = Inventory::new()
        .folder(0x10, ROOT, ".(chest)")
        .object(0x20, id(0x10), "Badge (left shoulder)")
        .with(
            RlvInventoryItem::new(
                id(0x21),
                id(0x10),
                "Badge (left shoulder)",
                RlvItemKind::Object,
            )
            .no_modify(),
        )
        .object(0x22, id(0x10), "Badge");
    let item = |value| inventory_item(&inventory, value);
    assert_eq!(
        attach_point_of_item(&item(0x20)?, &inventory, true),
        Some(point("left shoulder")?),
        "a modifiable item's own name wins"
    );
    assert_eq!(
        attach_point_of_item(&item(0x21)?, &inventory, true),
        Some(point("chest")?),
        "a no-modify item's folder wins"
    );
    assert_eq!(
        attach_point_of_item(&item(0x22)?, &inventory, true),
        Some(point("chest")?)
    );
    Ok(())
}

/// One item of the fixture.
fn inventory_item(inventory: &Inventory, value: u128) -> Result<RlvInventoryItem, TestError> {
    use super::RlvInventorySource as _;
    inventory
        .item(id(value))
        .ok_or_else(|| format!("no item {value:#x}").into())
}

#[test]
fn nostrip_is_read_from_the_item_and_its_folded_folders() -> Result<(), TestError> {
    let inventory = Inventory::new()
        .folder(0x10, ROOT, "Outfit nostrip")
        .folder(0x11, id(0x10), ".(nostrip)")
        .folder(0x12, ROOT, "Outfit")
        .folder(0x13, id(0x12), ".(nostrip)")
        .folder(0x14, id(0x12), "Shoes")
        .object(0x20, id(0x13), "Collar")
        .object(0x21, id(0x14), "Boots")
        .object(0x22, id(0x12), "Ring nostrip")
        .with(
            RlvInventoryItem::new(id(0x23), id(0x14), "a link", RlvItemKind::Object)
                .linking(id(0x22)),
        );
    assert!(!is_item_strippable(
        &inventory_item(&inventory, 0x20)?,
        &inventory,
        true
    ));
    assert!(is_item_strippable(
        &inventory_item(&inventory, 0x21)?,
        &inventory,
        true
    ));
    assert!(!is_item_strippable(
        &inventory_item(&inventory, 0x22)?,
        &inventory,
        true
    ));
    assert!(
        !is_item_strippable(&inventory_item(&inventory, 0x23)?, &inventory, true),
        "a link is as strippable as what it links to"
    );
    Ok(())
}

#[test]
fn paths_resolve_exactly_then_partially_and_never_into_hidden_folders() {
    let inventory = outfits();
    let settings = RlvSharedSettings::default();
    let shared = RlvSharedInventory::new(&inventory, &settings);
    assert_eq!(shared.shared_root(), Some(id(0x10)));
    assert_eq!(shared.folder_at("", true), Some(id(0x10)));
    assert_eq!(shared.folder_at("outfits/latex", true), Some(id(0x12)));
    assert_eq!(shared.folder_at("//Outfits//LATEX/", true), Some(id(0x12)));
    assert_eq!(shared.folder_at("outfits/tex", true), Some(id(0x12)));
    assert_eq!(shared.folder_at("outfits/tex", false), None);
    assert_eq!(shared.folder_at("outfits/latex/hid", true), None);
    assert_eq!(
        shared.folder_at("outfits/latex/.hidden", true),
        Some(id(0x15))
    );
    assert_eq!(
        shared.path_of(id(0x13)).as_deref(),
        Some("Outfits/Latex/.(neck)")
    );
    assert!(shared.is_shared_folder(id(0x12)));
    assert!(
        !shared.is_shared_folder(id(0x10)),
        "#RLV itself is not a shared folder"
    );
}

#[test]
fn the_shared_root_prefers_one_with_sub_folders() {
    let inventory = Inventory::new()
        .folder(0x10, ROOT, "#RLV")
        .folder(0x11, ROOT, "#RLV")
        .folder(0x12, id(0x11), "Outfits")
        .folder(0x13, ROOT, "#RLV");
    let settings = RlvSharedSettings::default();
    assert_eq!(
        RlvSharedInventory::new(&inventory, &settings).shared_root(),
        Some(id(0x11))
    );
    let empty = Inventory::new()
        .folder(0x10, ROOT, "#RLV")
        .folder(0x11, ROOT, "#RLV");
    assert_eq!(
        RlvSharedInventory::new(&empty, &settings).shared_root(),
        Some(id(0x11)),
        "with none, the last"
    );
}

#[test]
fn listing_leaves_folded_folders_out_and_finding_skips_hidden_and_given() {
    let inventory = outfits();
    let settings = RlvSharedSettings::default();
    let shared = RlvSharedInventory::new(&inventory, &settings);
    assert_eq!(
        shared.listed_children("outfits/latex"),
        Some(vec!["+Extras".to_owned(), ".hidden".to_owned()])
    );
    assert_eq!(shared.listed_children("nowhere"), None);
    assert_eq!(
        shared.find_folders("t"),
        vec![
            "Outfits".to_owned(),
            "Outfits/Latex".to_owned(),
            "Outfits/Latex/+Extras".to_owned(),
            "Outfits/Cotton".to_owned(),
        ]
    );
    assert_eq!(
        shared.find_folders("lat&&ex"),
        vec!["Outfits/Latex".to_owned()]
    );
    assert_eq!(shared.find_folders("gift"), Vec::<String>::new());
}

#[test]
fn an_item_in_a_folded_folder_reports_its_parents_path() {
    let inventory = outfits();
    let settings = RlvSharedSettings::default();
    let shared = RlvSharedInventory::new(&inventory, &settings);
    assert_eq!(
        shared.paths_of_items(&[id(0x22), id(0x21), id(0x25)]),
        vec![
            "Outfits/Latex".to_owned(),
            "Outfits/Latex".to_owned(),
            "Outfits/Cotton".to_owned(),
        ]
    );
}

#[test]
fn collecting_a_folder_takes_its_folded_children_but_not_its_sub_folders() {
    let inventory = outfits();
    let settings = RlvSharedSettings::default();
    let shared = RlvSharedInventory::new(&inventory, &settings);
    let ids = |collected: &super::RlvCollected| -> Vec<Uuid> {
        collected.items.iter().map(|item| item.id).collect()
    };

    let node = shared.collect(id(0x12), RlvOutfitAction::Replace, false);
    assert_eq!(ids(&node), vec![id(0x22), id(0x20), id(0x21)]);

    let all = shared.collect(id(0x12), RlvOutfitAction::Replace, true);
    assert_eq!(
        ids(&all),
        vec![id(0x22), id(0x23), id(0x20), id(0x21)],
        "the hidden folder stays out of an `all`"
    );
    assert_eq!(all.folders, vec![id(0x14)]);
    assert_eq!(
        all.action_for(id(0x14), &inventory),
        RlvOutfitAction::Add,
        "a `+` folder is worn over"
    );
    assert_eq!(
        all.action_for(id(0x12), &inventory),
        RlvOutfitAction::Replace
    );
}

#[test]
fn a_folded_folder_with_more_than_one_object_means_nothing_when_attaching() {
    let inventory = Inventory::new()
        .folder(0x10, ROOT, "#RLV")
        .folder(0x11, id(0x10), "Set")
        .folder(0x12, id(0x11), ".(neck)")
        .object(0x20, id(0x12), "Collar")
        .object(0x21, id(0x12), "Bell");
    let settings = RlvSharedSettings::default();
    let shared = RlvSharedInventory::new(&inventory, &settings);
    assert!(
        shared
            .collect(id(0x11), RlvOutfitAction::Replace, false)
            .items
            .is_empty()
    );
    assert_eq!(
        shared
            .collect(id(0x11), RlvOutfitAction::Remove, false)
            .items
            .len(),
        2,
        "taking off still reads it"
    );
}

#[test]
fn a_folder_link_brings_in_the_linked_folders_own_contents() {
    let inventory = Inventory::new()
        .folder(0x10, ROOT, "#RLV")
        .folder(0x11, id(0x10), "Look")
        .folder(0x12, ROOT, "Clothes")
        .folder(0x13, id(0x12), "Deeper")
        .clothing(0x20, id(0x12), "Shirt", "shirt")
        .clothing(0x21, id(0x13), "Socks", "socks")
        .with(
            RlvInventoryItem::new(id(0x22), id(0x11), "Clothes", RlvItemKind::FolderLink)
                .linking(id(0x12)),
        );
    let settings = RlvSharedSettings::default();
    let shared = RlvSharedInventory::new(&inventory, &settings);
    let collected = shared.collect(id(0x11), RlvOutfitAction::Replace, true);
    let ids: Vec<Uuid> = collected.items.iter().map(|item| item.id).collect();
    assert_eq!(ids, vec![id(0x20)], "one level deep, no further");
    assert_eq!(collected.folded_parent(id(0x12)), id(0x11));
}

#[test]
fn a_link_to_an_outfit_folder_brings_in_nothing() {
    let inventory = Inventory::new()
        .folder(0x10, ROOT, "#RLV")
        .folder(0x11, id(0x10), "Look")
        .outfit_folder(0x12, ROOT, "Saved look")
        .clothing(0x20, id(0x12), "Shirt", "shirt")
        .with(
            RlvInventoryItem::new(id(0x22), id(0x11), "Saved look", RlvItemKind::FolderLink)
                .linking(id(0x12)),
        );
    let settings = RlvSharedSettings::default();
    let shared = RlvSharedInventory::new(&inventory, &settings);
    assert!(
        shared
            .collect(id(0x11), RlvOutfitAction::Replace, true)
            .items
            .is_empty()
    );
}

#[test]
fn an_active_gesture_counts_as_worn() {
    let inventory = Inventory::new()
        .folder(0x10, ROOT, "#RLV")
        .folder(0x11, id(0x10), "Moves")
        .with(RlvInventoryItem::new(
            id(0x20),
            id(0x11),
            "Wave",
            RlvItemKind::Gesture,
        ))
        .with(RlvInventoryItem::new(
            id(0x21),
            id(0x11),
            "Bow",
            RlvItemKind::Gesture,
        ))
        .active(0x20);
    let settings = RlvSharedSettings::default();
    let shared = RlvSharedInventory::new(&inventory, &settings);
    let Some(wear) = shared.wear_info("moves") else {
        unreachable_test("moves resolves");
    };
    assert_eq!((wear.worn, wear.total), (1, 2));
}

#[test]
fn an_object_without_a_point_is_worn_only_with_shared_wear() {
    let inventory = Inventory::new()
        .folder(0x10, ROOT, "#RLV")
        .folder(0x11, id(0x10), "Set")
        .object(0x20, id(0x11), "Bracelet");
    let on = RlvSharedSettings::default();
    let off = RlvSharedSettings::default().with_shared_wear(false);
    assert_eq!(
        RlvSharedInventory::new(&inventory, &on)
            .collect(id(0x11), RlvOutfitAction::Replace, false)
            .items
            .len(),
        1
    );
    assert!(
        RlvSharedInventory::new(&inventory, &off)
            .collect(id(0x11), RlvOutfitAction::Replace, false)
            .items
            .is_empty()
    );
}

#[test]
fn wear_info_counts_each_folder_and_what_is_below_it() {
    let inventory = outfits()
        .worn(0x20, "undershirt")
        .attached(0x90, "pelvis", 0x23);
    let settings = RlvSharedSettings::default();
    let shared = RlvSharedInventory::new(&inventory, &settings);
    let Some(wear) = shared.wear_info("outfits") else {
        unreachable_test("outfits resolves");
    };
    assert_eq!((wear.worn, wear.total), (0, 0));
    let counts = |worn, total, child_worn, child_total| RlvFolderWearCounts {
        worn,
        total,
        child_worn,
        child_total,
    };
    // In id order: Latex is 0x12, Cotton 0x16.
    assert_eq!(
        wear.children,
        vec![
            RlvFolderWearChild::new("Latex".to_owned(), counts(1, 3, 1, 1)),
            RlvFolderWearChild::new("Cotton".to_owned(), counts(0, 1, 0, 0)),
        ]
    );
}

/// A precondition of the test did not hold.
#[expect(clippy::panic, reason = "a failed precondition is a failed test")]
fn unreachable_test(what: &str) -> ! {
    panic!("test precondition failed: {what}")
}
