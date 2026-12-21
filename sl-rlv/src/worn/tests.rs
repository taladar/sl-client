use pretty_assertions::assert_eq;
use uuid::Uuid;

use super::{RlvAgentFacts, RlvFacts, RlvOutfit, RlvWornInventory};
use crate::inventory::{RlvSharedInventory, RlvSharedSettings};
use crate::locks::{RlvFolderLockSource, RlvLockSource as _, RlvLocks, RlvWornAttachment};
use crate::query::{RlvAttachmentPoint, RlvPathTarget, RlvQuerySource as _, RlvWearableSlot};
use crate::test_fixture::{Inventory, ROOT};
use crate::{RlvState, parse_chat_line};

/// `#RLV/Collar` (a folded `.(neck)` folder inside it holding the collar) and
/// `#RLV/Latex` (a shirt), and a sweater outside `#RLV`.
fn wardrobe() -> Inventory {
    let rlv = Uuid::from_u128(0x10);
    let collar = Uuid::from_u128(0x11);
    let latex = Uuid::from_u128(0x13);
    Inventory::new()
        .folder(0x10, ROOT, "#RLV")
        .folder(0x11, rlv, "Collar")
        .folder(0x12, collar, ".(neck)")
        .folder(0x13, rlv, "Latex")
        .folder(0x14, ROOT, "Clothes")
        .object(0x100, Uuid::from_u128(0x12), "Collar")
        .clothing(0x101, latex, "Latex shirt", "shirt")
        .clothing(0x102, Uuid::from_u128(0x14), "Sweater", "shirt")
}

/// The collar worn on the neck, the latex shirt and the sweater on the
/// shirt layer.
fn dressed() -> RlvOutfit {
    let mut outfit = RlvOutfit::new();
    let neck = RlvAttachmentPoint::from_name("neck");
    let shirt = RlvWearableSlot::from_name("shirt");
    if let (Some(neck), Some(shirt)) = (neck, shirt) {
        outfit.attach(RlvWornAttachment::new(
            Uuid::from_u128(0xC0),
            neck,
            Some(Uuid::from_u128(0x100)),
        ));
        outfit.wear(shirt, Uuid::from_u128(0x101));
        outfit.wear(shirt, Uuid::from_u128(0x102));
    }
    outfit
}

#[test]
fn lock_sources_resolve_to_the_folders_the_reference_locks() {
    let inventory = wardrobe();
    let outfit = dressed();
    let settings = RlvSharedSettings::default();
    let worn = RlvWornInventory::new(&inventory, &outfit, &settings);
    // The issuer's own folder, not its folded parent.
    assert_eq!(
        worn.lock_source_folders(&RlvFolderLockSource::Attachment(Uuid::from_u128(0xC0))),
        vec![Uuid::from_u128(0x12)]
    );
    // A point's attachments resolve through `getPath`, which folds.
    let neck = RlvAttachmentPoint::from_name("neck");
    if let Some(neck) = neck {
        assert_eq!(
            worn.lock_source_folders(&RlvFolderLockSource::AttachmentPoint(neck)),
            vec![Uuid::from_u128(0x11)]
        );
    }
    // Only the shirt that is under `#RLV` names a folder.
    let shirt = RlvWearableSlot::from_name("shirt");
    if let Some(shirt) = shirt {
        assert_eq!(
            worn.lock_source_folders(&RlvFolderLockSource::WearableType(shirt)),
            vec![Uuid::from_u128(0x13)]
        );
    }
    assert_eq!(
        worn.lock_source_folders(&RlvFolderLockSource::SharedPath("latex".to_owned())),
        vec![Uuid::from_u128(0x13)]
    );
    assert_eq!(
        worn.lock_source_folders(&RlvFolderLockSource::RootFolder),
        vec![ROOT]
    );
    // Something not worn locks nothing.
    assert_eq!(
        worn.lock_source_folders(&RlvFolderLockSource::Attachment(Uuid::from_u128(0xC1))),
        Vec::<Uuid>::new()
    );
}

#[test]
fn a_body_part_and_physics_take_one_and_clothing_sixty_in_all() {
    let inventory = wardrobe();
    let settings = RlvSharedSettings::default();
    let mut outfit = RlvOutfit::new();
    let (Some(shape), Some(physics), Some(shirt), Some(pants)) = (
        RlvWearableSlot::from_name("shape"),
        RlvWearableSlot::from_name("physics"),
        RlvWearableSlot::from_name("shirt"),
        RlvWearableSlot::from_name("pants"),
    ) else {
        return;
    };
    outfit.wear(shape, Uuid::from_u128(1));
    outfit.wear(physics, Uuid::from_u128(2));
    for layer in 0..59_u128 {
        outfit.wear(shirt, Uuid::from_u128(100 + layer));
    }
    let worn = RlvWornInventory::new(&inventory, &outfit, &settings);
    assert!(!worn.can_add_wearable(shape));
    assert!(!worn.can_add_wearable(physics));
    // 59 shirts and a physics layer: the physics layer is clothing too.
    assert!(!worn.can_add_wearable(pants));
    let mut fewer = RlvOutfit::new();
    fewer.wear(shirt, Uuid::from_u128(100));
    let worn = RlvWornInventory::new(&inventory, &fewer, &settings);
    assert!(worn.can_add_wearable(pants));
    assert!(worn.can_add_wearable(shape));
}

#[test]
fn the_facts_answer_paths_and_locks_from_the_outfit() {
    let inventory = wardrobe();
    let outfit = dressed();
    let settings = RlvSharedSettings::default();
    let worn = RlvWornInventory::new(&inventory, &outfit, &settings);
    let collar = Uuid::from_u128(0xC0);
    let mut state = RlvState::new();
    let commands = parse_chat_line("@detach=n,remoutfit:shirt=n").unwrap_or_default();
    for command in commands.into_iter().flatten() {
        let _outcome = state.apply(collar, &command);
    }
    state.set_object_attachment(
        collar,
        RlvAttachmentPoint::from_name("neck")
            .map(|neck| crate::locks::RlvObjectAttachment::new(collar, neck)),
    );
    let locks = RlvLocks::of(&state);
    let agent = RlvAgentFacts::of(Uuid::from_u128(0xA));
    let facts = RlvFacts::new(worn, &locks, &agent);
    assert_eq!(
        facts.shared_paths_of(RlvPathTarget::Issuer, collar),
        vec!["Collar".to_owned()]
    );
    let (Some(neck), Some(shirt)) = (
        RlvAttachmentPoint::from_name("neck"),
        RlvWearableSlot::from_name("shirt"),
    ) else {
        return;
    };
    assert_eq!(facts.attachment_count(neck), 1);
    assert!(!facts.can_detach(neck, None));
    // The collar's own lock does not stop the collar asking for itself.
    assert!(facts.can_detach(neck, Some(collar)));
    assert_eq!(facts.wearable_count(shirt), 2);
    assert!(!facts.can_remove(shirt, None));
    assert!(facts.has_shared_root());
    assert_eq!(
        facts.shared_folder_children(""),
        Some(vec!["Collar".to_owned(), "Latex".to_owned()])
    );
    assert_eq!(facts.find_shared_folders("lat"), vec!["Latex".to_owned()]);
    // The sweater is not under `#RLV`; the latex shirt is and counts as worn.
    let shared = RlvSharedInventory::new(&worn, &settings);
    assert_eq!(
        shared.paths_of_items(&[Uuid::from_u128(0x102)]),
        Vec::<String>::new()
    );
    assert!(
        facts
            .shared_folder_wear("latex")
            .is_some_and(|wear| wear.worn == 1 && wear.total == 1)
    );
}
