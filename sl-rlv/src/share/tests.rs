//! Give to `#RLV`, and rename on wear.

use pretty_assertions::assert_eq;
use uuid::Uuid;

use super::{
    RlvGivePlan, RlvRenameOnWear, correct_inventory_name, is_give_to_rlv_offer,
    offered_name_for_notice, plan_give_to_rlv, plan_rename_on_wear,
};
use crate::inventory::{RlvInventoryItem, RlvItemKind, RlvSharedInventory, RlvSharedSettings};
use crate::query::RlvAttachmentPoint;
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

/// ```text
/// #RLV (0x10)
///   ~cuffs (0x11)
///     Left (0x12)
///   Collar (0x13)           Collar, Tag (no modify)
///     New Folder (0x14)     Bell (no modify)
///   .(neck) (0x15)          Choker (no modify)
///                           Loose (no modify)
/// Elsewhere (0x20)          Hat
/// ```
fn inventory() -> Inventory {
    Inventory::new()
        .folder(0x10, ROOT, "#RLV")
        .folder(0x11, id(0x10), "~cuffs")
        .folder(0x12, id(0x11), "Left")
        .folder(0x13, id(0x10), "Collar")
        .folder(0x14, id(0x13), "New Folder")
        .folder(0x15, id(0x10), ".(neck)")
        .folder(0x20, ROOT, "Elsewhere")
        .object(0x30, id(0x13), "Collar")
        .with(RlvInventoryItem::new(id(0x31), id(0x13), "Tag", RlvItemKind::Object).no_modify())
        .with(RlvInventoryItem::new(id(0x32), id(0x14), "Bell", RlvItemKind::Object).no_modify())
        .with(RlvInventoryItem::new(id(0x33), id(0x15), "Choker", RlvItemKind::Object).no_modify())
        .with(RlvInventoryItem::new(id(0x34), id(0x10), "Loose", RlvItemKind::Object).no_modify())
        .object(0x35, id(0x20), "Hat")
}

#[test]
fn a_give_to_rlv_offer_is_a_prefixed_folder() {
    // An object quotes the name; Second Life adds where it stands.
    let task = "'#RLV/~cuffs'  ( http://slurl.com/secondlife/Mauve/128/128/22 )";
    assert!(is_give_to_rlv_offer(task, true, true));
    assert!(is_give_to_rlv_offer("'#RLV/~cuffs'", true, true));
    assert!(!is_give_to_rlv_offer(task, false, true), "an item is not");
    assert!(!is_give_to_rlv_offer("#RLV/~cuffs", true, true));
    // An agent's offer names the folder bare.
    assert!(is_give_to_rlv_offer("#RLV/~cuffs", true, false));
    assert!(!is_give_to_rlv_offer("'#RLV/~cuffs'", true, false));
    assert!(!is_give_to_rlv_offer("#RLV/cuffs", true, false));
}

#[test]
fn a_notice_names_what_stands_between_the_quote_and_the_location() {
    assert_eq!(
        offered_name_for_notice("'#RLV/~cuffs'  ( http://slurl.com/secondlife/Mauve/128/128/22 )"),
        Some("#RLV/~cuffs")
    );
    assert_eq!(
        offered_name_for_notice("'#RLV/~cuffs'"),
        None,
        "OpenSim names no location, and the reference sends nothing then"
    );
}

#[test]
fn a_name_is_corrected_as_the_inventory_takes_it() {
    assert_eq!(correct_inventory_name("  a|b  "), "a b");
    assert_eq!(correct_inventory_name("tea\u{e9}"), "tea");
    assert_eq!(correct_inventory_name("tea\u{e9}s"), "tea  s");
    assert_eq!(correct_inventory_name(&"x".repeat(70)).len(), 63);
}

#[test]
fn a_given_folder_goes_below_the_folders_it_names() -> Result<(), TestError> {
    let inventory = inventory();
    let settings = RlvSharedSettings::default();
    let shared = RlvSharedInventory::new(&inventory, &settings);

    // Every folder on the way exists, matched without regard to case.
    let plan = plan_give_to_rlv("#RLV/~CUFFS/left/chain", &shared).ok_or("no plan")?;
    assert_eq!(
        plan,
        RlvGivePlan {
            found: id(0x12),
            create: Vec::new(),
            name: "chain".to_owned(),
            path: "~cuffs/Left/chain".to_owned(),
        }
    );
    // The rest is made, from the first that is missing.
    let plan = plan_give_to_rlv("#RLV/~cuffs/right/chain", &shared).ok_or("no plan")?;
    assert_eq!(plan.found, id(0x11));
    assert_eq!(plan.create, vec!["right".to_owned()]);
    assert_eq!(plan.path, "~cuffs/right/chain");
    // A bare name is renamed in `#RLV` itself.
    let plan = plan_give_to_rlv("#RLV/~gag", &shared).ok_or("no plan")?;
    assert_eq!((plan.found, plan.name.as_str()), (id(0x10), "~gag"));
    assert_eq!(plan.path, "~gag");
    // Too deep, not prefixed, or not `#RLV`: not filed at all.
    assert_eq!(plan_give_to_rlv("#RLV/~a/b/c/d", &shared), None);
    assert_eq!(plan_give_to_rlv("#RLV/cuffs", &shared), None);
    assert_eq!(plan_give_to_rlv("~cuffs", &shared), None);
    Ok(())
}

#[test]
fn without_rlv_the_whole_path_is_made() -> Result<(), TestError> {
    let inventory = Inventory::new().folder(0x20, ROOT, "Elsewhere");
    let settings = RlvSharedSettings::default();
    let shared = RlvSharedInventory::new(&inventory, &settings);
    let plan = plan_give_to_rlv("#RLV/~cuffs/chain", &shared).ok_or("no plan")?;
    assert_eq!(plan.found, ROOT);
    assert_eq!(plan.create, vec!["#RLV".to_owned(), "~cuffs".to_owned()]);
    assert_eq!(plan.path, "~cuffs/chain");
    Ok(())
}

#[test]
fn a_modifiable_object_takes_its_point_into_its_name() -> Result<(), TestError> {
    let inventory = inventory();
    let settings = RlvSharedSettings::default();
    let shared = RlvSharedInventory::new(&inventory, &settings);
    assert_eq!(
        plan_rename_on_wear(id(0x30), point("skull")?, &shared),
        Some(RlvRenameOnWear::Item {
            item: id(0x30),
            name: "Collar (skull)".to_owned(),
        })
    );
    // Cut to fit the point in.
    let long = Inventory::new()
        .folder(0x10, ROOT, "#RLV")
        .object(0x30, id(0x10), &"n".repeat(63));
    let shared = RlvSharedInventory::new(&long, &settings);
    let Some(RlvRenameOnWear::Item { name, .. }) =
        plan_rename_on_wear(id(0x30), point("skull")?, &shared)
    else {
        return Err("no rename".into());
    };
    assert_eq!(name.len(), 63);
    assert!(name.ends_with("n (skull)"));
    Ok(())
}

#[test]
fn a_no_modify_object_is_given_a_folder_that_names_its_point() -> Result<(), TestError> {
    let inventory = inventory();
    let settings = RlvSharedSettings::default();
    let shared = RlvSharedInventory::new(&inventory, &settings);
    // Its folder holds more than it: a new folder is made for it.
    assert_eq!(
        plan_rename_on_wear(id(0x31), point("chest")?, &shared),
        Some(RlvRenameOnWear::NewFolder {
            parent: id(0x13),
            name: ".(chest)".to_owned(),
            item: id(0x31),
        })
    );
    // A "New Folder" below a folder of `#RLV`, holding it alone, is renamed.
    assert_eq!(
        plan_rename_on_wear(id(0x32), point("chest")?, &shared),
        Some(RlvRenameOnWear::Folder {
            folder: id(0x14),
            name: ".(chest)".to_owned(),
        })
    );
    // Directly in `#RLV`, nothing is done.
    assert_eq!(
        plan_rename_on_wear(id(0x34), point("chest")?, &shared),
        None
    );
    Ok(())
}

#[test]
fn an_object_that_names_a_point_or_lives_elsewhere_keeps_its_name() -> Result<(), TestError> {
    let inventory = inventory();
    let settings = RlvSharedSettings::default();
    let shared = RlvSharedInventory::new(&inventory, &settings);
    // Its folder names the neck, even worn elsewhere.
    assert_eq!(
        plan_rename_on_wear(id(0x33), point("chest")?, &shared),
        None
    );
    // Not under `#RLV`.
    assert_eq!(
        plan_rename_on_wear(id(0x35), point("skull")?, &shared),
        None
    );
    // Unknown.
    assert_eq!(
        plan_rename_on_wear(id(0x99), point("skull")?, &shared),
        None
    );
    Ok(())
}
