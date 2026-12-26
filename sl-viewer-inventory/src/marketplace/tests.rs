//! Tests of the marketplace rules, the listing check, the moves into the
//! listings, the service's replies, the plan executor, the menu conditions,
//! the folder labels and the Received Items count.

use std::collections::HashSet;
use std::time::Duration;

use pretty_assertions::assert_eq;
use sl_client_bevy::{
    AgentKey, AssetType, Command, FolderInfo, FolderState, FolderType, InventoryFolderKey,
    InventoryKey, InventoryType, ItemInfo, Listing, ListingId, MarketplaceApiError,
    MarketplaceApiErrorKind, MarketplaceInventoryInfo, MarketplaceOperation, MerchantStatus,
    OwnerKey, Permissions, Permissions5, SaleInfo, SlSessionEvent, Uuid,
};

use super::data::{MarketEffect, MarketplaceData};
use super::inbox::{bar_layout, fresh_count, is_fresh};
use super::moving::{can_drop, plan_folder, plan_item};
use super::ops::{FOLDER_CREATE_DEADLINE, MarketOps};
use super::tree::{MarketNode, MarketTree, Refusal, StockCount};
use super::validate::{FindingKind, Level, PlanStep, validate};
use super::{
    CONFIRM_ACTIVE_CHANGE, CONFIRM_CLEAR_VERSION, CONFIRM_CUT_OR_DELETE, CONFIRM_MOVE_INVENTORY,
    CONFIRM_UNLIST, MARKET_CAN_ACTIVATE, MARKET_CAN_ASSOCIATE, MARKET_CAN_CREATE,
    MARKET_CAN_DEACTIVATE, MARKET_CAN_EDIT, MARKET_CAN_LIST, MARKET_CAN_SEND, MARKET_CAN_SEND_NOW,
    MARKET_CAN_UNLIST, MARKET_INSIDE, MARKET_LISTING, MARKET_SHOW_GET, MARKET_VERSION, MarketLabel,
    StockLabel, consistency_commands, delete_confirmation, folder_labels, is_protected_type,
    menu_conditions, move_confirmation,
};
use crate::inventory::{InventoryModel, RowKey};
use crate::inventory_actions::{MenuTarget, WornAttachments};

/// A test's failure.
type TestError = String;

/// A plan the rules refused, as a test failure.
fn refused(what: &str) -> impl FnOnce(Refusal) -> TestError + '_ {
    move |refusal| format!("{what}: refused with {refusal:?}")
}

/// The agent root.
const ROOT: u128 = 0x100;
/// The Trash.
const TRASH: u128 = 0x101;
/// The Marketplace Listings folder.
const LISTINGS: u128 = 0x110;
/// A listing folder.
const LISTING: u128 = 0x111;
/// The listing's version folder.
const VERSION: u128 = 0x112;
/// A plain folder outside the listings.
const OUTSIDE: u128 = 0x120;
/// The Received Items folder.
const INBOX: u128 = 0x130;

/// A folder key.
fn folder_key(id: u128) -> InventoryFolderKey {
    InventoryFolderKey::from(Uuid::from_u128(id))
}

/// An item key.
fn item_key(id: u128) -> InventoryKey {
    InventoryKey::from(Uuid::from_u128(id))
}

/// A loaded folder.
fn folder(id: u128, parent: Option<u128>, name: &str, folder_type: FolderType) -> FolderInfo {
    FolderInfo {
        folder_id: folder_key(id),
        parent_id: parent.map(folder_key),
        name: name.to_owned(),
        folder_type,
        version: 1,
        state: FolderState::Loaded { version: 1 },
    }
}

/// An object item in `folder`, with the owner permissions `owner`.
fn item(id: u128, folder: u128, name: &str, owner: Permissions) -> ItemInfo {
    let agent = AgentKey::from(Uuid::from_u128(0x5A));
    let full = Permissions::MODIFY | Permissions::COPY | Permissions::TRANSFER | Permissions::MOVE;
    ItemInfo {
        item_id: item_key(id),
        folder_id: folder_key(folder),
        name: name.to_owned(),
        description: String::new(),
        asset_id: Uuid::from_u128(id.saturating_add(0x1000)),
        asset_type: AssetType::Object,
        inv_type: InventoryType::Object,
        flags: 0,
        sale: SaleInfo::default(),
        creation_date: 1_710_000_000,
        owner: OwnerKey::Agent(agent),
        last_owner_id: Uuid::nil(),
        creator_id: agent,
        group: None,
        permissions: Permissions5 {
            base: full,
            owner,
            group: Permissions::empty(),
            everyone: Permissions::empty(),
            next_owner: full,
        },
    }
}

/// Full owner permissions.
fn full() -> Permissions {
    Permissions::MODIFY | Permissions::COPY | Permissions::TRANSFER | Permissions::MOVE
}

/// No-copy owner permissions.
fn no_copy() -> Permissions {
    full().difference(Permissions::COPY)
}

/// An inventory with the Marketplace Listings folder holding one listing
/// folder and its version folder (holding one copyable item), a Trash, a
/// plain folder outside holding two items and the Received Items folder.
fn model() -> InventoryModel {
    let mut model = InventoryModel::default();
    model.merge_folders(
        &[
            folder(ROOT, None, "My Inventory", FolderType::RootInventory),
            folder(TRASH, Some(ROOT), "Trash", FolderType::Trash),
            folder(
                LISTINGS,
                Some(ROOT),
                "Marketplace Listings",
                FolderType::MarketplaceListings,
            ),
            folder(LISTING, Some(LISTINGS), "Chair", FolderType::None),
            folder(VERSION, Some(LISTING), "Chair v1", FolderType::None),
            folder(OUTSIDE, Some(ROOT), "Things", FolderType::None),
            folder(INBOX, Some(ROOT), "Received Items", FolderType::Inbox),
        ],
        false,
    );
    for empty in [ROOT, TRASH, LISTINGS, LISTING, INBOX] {
        model.set_items(folder_key(empty), &[]);
    }
    model.set_items(
        folder_key(VERSION),
        &[item(0x201, VERSION, "Chair", full())],
    );
    model.set_items(
        folder_key(OUTSIDE),
        &[
            item(0x301, OUTSIDE, "Lamp", full()),
            item(0x302, OUTSIDE, "Rug", no_copy()),
        ],
    );
    model
}

/// The snapshot of [`model`] with `extra` folders taken along, nothing worn.
fn tree_of(model: &InventoryModel, extra: &[u128]) -> MarketTree {
    let extra: Vec<InventoryFolderKey> = extra.iter().copied().map(folder_key).collect();
    MarketTree::build(model, &extra, &|_item: &ItemInfo| false)
}

/// A listing the service describes.
fn listing(id: u32, folder: u128, version: Option<u128>, listed: bool) -> Listing {
    Listing {
        id: ListingId(id),
        is_listed: listed,
        edit_url: format!("https://marketplace.example/listing/{id}/edit"),
        inventory_info: MarketplaceInventoryInfo {
            listing_folder_id: folder_key(folder),
            version_folder_id: version.map_or_else(|| folder_key(0), folder_key),
            count_on_hand: -1,
        },
    }
}

/// The listings state of a merchant whose listing [`LISTING`] has `version`
/// as its version folder and is listed when `listed`.
fn merchant_with(version: Option<u128>, listed: bool) -> MarketplaceData {
    let mut data = MarketplaceData::default();
    let _effects = data.apply(&SlSessionEvent::MarketplaceMerchantStatus(
        MerchantStatus::Merchant,
    ));
    let _fetch = data.fetch_listings(Some(folder_key(LISTINGS)));
    let _effects = data.apply(&SlSessionEvent::MarketplaceListings(vec![listing(
        1234, LISTING, version, listed,
    )]));
    data
}

/// A key minter for plans, counting up from `0xF00`.
fn minter() -> impl FnMut() -> InventoryFolderKey {
    let mut next = 0xF00_u128;
    move || {
        next = next.saturating_add(1);
        folder_key(next)
    }
}

// ---------------------------------------------------------------------------
// The rules
// ---------------------------------------------------------------------------

#[test]
fn depths_count_from_the_listings_folder() {
    let model = model();
    let tree = tree_of(&model, &[]);
    assert_eq!(
        tree.depth(MarketNode::Folder(folder_key(LISTINGS))),
        Some(0)
    );
    assert_eq!(tree.depth(MarketNode::Folder(folder_key(LISTING))), Some(1));
    assert_eq!(tree.depth(MarketNode::Folder(folder_key(VERSION))), Some(2));
    assert_eq!(tree.depth(MarketNode::Item(item_key(0x201))), Some(3));
    assert_eq!(tree.depth(MarketNode::Folder(folder_key(OUTSIDE))), None);
    assert_eq!(
        tree.listing_containing(MarketNode::Item(item_key(0x201))),
        Some(folder_key(LISTING))
    );
}

#[test]
fn a_stock_folder_counts_its_items_and_a_copyable_listing_is_infinite() {
    let mut model = model();
    model.merge_folders(
        &[folder(
            0x113,
            Some(VERSION),
            "Stock",
            FolderType::MarketplaceStock,
        )],
        false,
    );
    model.set_items(
        folder_key(0x113),
        &[
            item(0x202, 0x113, "Rug A", no_copy()),
            item(0x203, 0x113, "Rug B", no_copy()),
        ],
    );
    let tree = tree_of(&model, &[]);
    let data = MarketplaceData::default();
    assert_eq!(
        tree.stock_count(folder_key(0x113), false, &data),
        StockCount::Count(2)
    );
    // Counted outright, the version folder delivers as many as the stock
    // folder holds; read as a listing, an unknown listing has no stock to
    // speak of.
    assert_eq!(
        tree.stock_count(folder_key(VERSION), true, &data),
        StockCount::Count(2)
    );
    assert_eq!(
        tree.stock_count(folder_key(VERSION), false, &data),
        StockCount::Infinite
    );
    // Listed with that version folder, the listing's stock is its count.
    let listed = merchant_with(Some(VERSION), true);
    assert_eq!(
        tree.stock_count(folder_key(LISTING), false, &listed),
        StockCount::Count(2)
    );
    assert_eq!(StockCount::Infinite.wire(), -1);
    // Without the stock folder, the copyable chair is never out of stock.
    let tree = tree_of(&self::model(), &[]);
    assert_eq!(
        tree.stock_count(folder_key(VERSION), true, &data),
        StockCount::Infinite
    );
}

#[test]
fn unsellable_items_are_refused_with_their_reason() {
    let mut model = model();
    let mut no_transfer = item(
        0x303,
        OUTSIDE,
        "Gift",
        full().difference(Permissions::TRANSFER),
    );
    no_transfer.asset_type = AssetType::Object;
    let mut card = item(0x304, OUTSIDE, "Friend", full());
    card.asset_type = AssetType::CallingCard;
    card.inv_type = InventoryType::CallingCard;
    model.set_items(folder_key(OUTSIDE), &[no_transfer, card]);
    let tree = tree_of(&model, &[OUTSIDE]);
    assert_eq!(tree.can_sell(item_key(0x303)), Err(Refusal::NoTransfer));
    assert_eq!(tree.can_sell(item_key(0x304)), Err(Refusal::CallingCard));
    // A worn item is refused too.
    let model = self::model();
    let worn_tree = MarketTree::build(&model, &[folder_key(OUTSIDE)], &|item: &ItemInfo| {
        item.item_id == item_key(0x301)
    });
    assert_eq!(worn_tree.can_sell(item_key(0x301)), Err(Refusal::Worn));
}

#[test]
fn protected_folder_types_never_go_to_the_marketplace() {
    assert!(is_protected_type(FolderType::Trash));
    assert!(is_protected_type(FolderType::Inbox));
    assert!(is_protected_type(FolderType::CurrentOutfit));
    assert!(!is_protected_type(FolderType::None));
    assert!(!is_protected_type(FolderType::Outfit));
    assert!(!is_protected_type(FolderType::MarketplaceStock));
}

// ---------------------------------------------------------------------------
// The listing check
// ---------------------------------------------------------------------------

#[test]
fn a_clean_listing_checks_out_without_problems() {
    let model = model();
    let mut tree = tree_of(&model, &[]);
    let validation = validate(&mut tree, folder_key(LISTING), false, &mut minter());
    assert!(validation.ok, "{:?}", validation.findings);
    assert!(!validation.has_problems(), "{:?}", validation.findings);
    assert!(validation.plan.is_empty());
}

#[test]
fn an_item_straight_in_a_listing_is_an_error_until_fixed_into_a_version_folder()
-> Result<(), TestError> {
    let mut model = model();
    model.set_items(
        folder_key(LISTING),
        &[item(0x204, LISTING, "Loose lamp", full())],
    );
    let mut tree = tree_of(&model, &[]);
    let checked = validate(&mut tree.clone(), folder_key(LISTING), false, &mut minter());
    assert!(!checked.ok);
    assert!(checked.findings.iter().any(|finding| {
        finding.kind == FindingKind::UnwrappedItem && finding.level == Level::Error
    }));

    let fixed = validate(&mut tree, folder_key(LISTING), true, &mut minter());
    assert!(fixed.ok, "{:?}", fixed.findings);
    let created = fixed.plan.iter().find_map(|step| match step {
        PlanStep::CreateFolder {
            folder,
            parent,
            folder_type: FolderType::None,
            ..
        } if *parent == folder_key(LISTING) => Some(*folder),
        _other => None,
    });
    let created = created.ok_or("no version folder is created in the listing")?;
    assert!(fixed.plan.contains(&PlanStep::MoveItem {
        item: item_key(0x204),
        to: created,
    }));
    Ok(())
}

#[test]
fn a_no_copy_item_in_a_version_folder_is_fixed_into_a_stock_folder() {
    let mut model = model();
    model.set_items(
        folder_key(VERSION),
        &[item(0x205, VERSION, "Rug", no_copy())],
    );
    let mut tree = tree_of(&model, &[]);
    let checked = validate(&mut tree.clone(), folder_key(LISTING), false, &mut minter());
    assert!(!checked.ok);
    assert!(
        checked
            .findings
            .iter()
            .any(|finding| finding.kind == FindingKind::StockItem)
    );
    let fixed = validate(&mut tree, folder_key(LISTING), true, &mut minter());
    assert!(fixed.plan.iter().any(|step| matches!(
        step,
        PlanStep::CreateFolder {
            folder_type: FolderType::MarketplaceStock,
            parent,
            ..
        } if *parent == folder_key(VERSION)
    )));
}

#[test]
fn a_mixed_stock_folder_is_an_error_and_is_split_by_the_fix() {
    let mut model = model();
    model.merge_folders(
        &[folder(
            0x113,
            Some(VERSION),
            "Stock",
            FolderType::MarketplaceStock,
        )],
        false,
    );
    let mut texture = item(0x207, 0x113, "Picture", no_copy());
    texture.inv_type = InventoryType::Texture;
    texture.asset_type = AssetType::Texture;
    model.set_items(
        folder_key(0x113),
        &[item(0x206, 0x113, "Rug", no_copy()), texture],
    );
    let mut tree = tree_of(&model, &[]);
    let checked = validate(&mut tree.clone(), folder_key(LISTING), false, &mut minter());
    // The version folder's own check finds the mix first (the reference's
    // `can_move_folder_to_marketplace` on it), which stops the report from
    // repeating it at the stock folder.
    assert!(!checked.ok);
    assert!(checked.findings.iter().any(|finding| {
        finding.level == Level::Error
            && matches!(
                finding.kind,
                FindingKind::MixedStock | FindingKind::Refused(Refusal::MixedStock)
            )
    }));
    let fixed = validate(&mut tree, folder_key(LISTING), true, &mut minter());
    assert!(fixed.stock_split);
}

// ---------------------------------------------------------------------------
// Moving into the listings
// ---------------------------------------------------------------------------

#[test]
fn an_item_dropped_on_the_listings_folder_gets_a_listing_and_a_version_folder()
-> Result<(), TestError> {
    let model = model();
    let mut tree = tree_of(&model, &[OUTSIDE]);
    let moved = plan_item(
        &mut tree,
        item_key(0x301),
        folder_key(LISTINGS),
        false,
        &mut minter(),
    )
    .map_err(refused("a copyable, transferable item"))?;
    let creates: Vec<&PlanStep> = moved
        .plan
        .iter()
        .filter(|step| matches!(step, PlanStep::CreateFolder { .. }))
        .collect();
    assert_eq!(creates.len(), 2, "{:?}", moved.plan);
    assert!(matches!(
        moved.plan.last(),
        Some(PlanStep::MoveItem { item, .. }) if *item == item_key(0x301)
    ));
    Ok(())
}

#[test]
fn a_no_copy_item_dropped_on_a_listing_gets_a_version_and_a_stock_folder() -> Result<(), TestError>
{
    let model = model();
    let mut tree = tree_of(&model, &[OUTSIDE]);
    let moved = plan_item(
        &mut tree,
        item_key(0x302),
        folder_key(LISTING),
        false,
        &mut minter(),
    )
    .map_err(refused("a no-copy, transferable item"))?;
    assert!(moved.plan.iter().any(|step| matches!(
        step,
        PlanStep::CreateFolder {
            folder_type: FolderType::MarketplaceStock,
            ..
        }
    )));
    // Copying a no-copy item plans nothing, as the reference fails it.
    let mut tree = tree_of(&model, &[OUTSIDE]);
    let copied = plan_item(
        &mut tree,
        item_key(0x302),
        folder_key(LISTING),
        true,
        &mut minter(),
    )
    .map_err(refused("a no-copy copy is refused silently, not"))?;
    assert!(copied.plan.is_empty());
    Ok(())
}

#[test]
fn a_folder_cannot_go_into_itself_or_a_stock_folder() {
    let mut model = model();
    model.merge_folders(
        &[folder(
            0x113,
            Some(VERSION),
            "Stock",
            FolderType::MarketplaceStock,
        )],
        false,
    );
    model.set_items(folder_key(0x113), &[]);
    let tree = tree_of(&model, &[OUTSIDE]);
    assert_eq!(
        can_drop(
            &tree,
            MarketNode::Folder(folder_key(LISTING)),
            folder_key(VERSION),
            1,
            false
        ),
        Err(Refusal::NotAccepted)
    );
    assert_eq!(
        can_drop(
            &tree,
            MarketNode::Folder(folder_key(OUTSIDE)),
            folder_key(0x113),
            1,
            false
        ),
        Err(Refusal::NotAccepted)
    );
    // Outside the listings, nothing is the marketplace's to accept.
    assert_eq!(
        can_drop(
            &tree,
            MarketNode::Item(item_key(0x201)),
            folder_key(OUTSIDE),
            1,
            false
        ),
        Err(Refusal::NotMerchant)
    );
}

#[test]
fn a_folder_moved_in_is_followed_by_a_fixing_check_and_a_copy_is_one_step() -> Result<(), TestError>
{
    let model = model();
    let mut tree = tree_of(&model, &[OUTSIDE]);
    let moved = plan_folder(
        &mut tree,
        folder_key(OUTSIDE),
        folder_key(LISTINGS),
        false,
        false,
        &mut minter(),
    )
    .map_err(refused("a folder of sellable items"))?;
    assert_eq!(
        moved.plan.first(),
        Some(&PlanStep::MoveFolder {
            folder: folder_key(OUTSIDE),
            to: folder_key(LISTINGS),
        })
    );
    assert!(moved.plan.len() > 1, "the fix wraps the loose items");

    let mut tree = tree_of(&model, &[OUTSIDE]);
    let copied = plan_folder(
        &mut tree,
        folder_key(OUTSIDE),
        folder_key(LISTINGS),
        true,
        true,
        &mut minter(),
    )
    .map_err(refused("a folder copied"))?;
    assert_eq!(
        copied.plan,
        vec![PlanStep::CopyFolder {
            folder: folder_key(OUTSIDE),
            to: folder_key(LISTINGS),
            move_no_copy: true,
        }]
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// The service's replies
// ---------------------------------------------------------------------------

#[test]
fn the_fetched_listings_are_recorded_by_listing_and_version_folder() {
    let data = merchant_with(Some(VERSION), true);
    assert!(data.is_merchant());
    assert!(data.is_listed(folder_key(LISTING)));
    assert_eq!(data.listing_id(folder_key(LISTING)), Some(ListingId(1234)));
    assert_eq!(
        data.version_folder(folder_key(LISTING)),
        Some(folder_key(VERSION))
    );
    assert!(data.is_version_folder(folder_key(VERSION)));
    assert!(data.activation_state(folder_key(VERSION)));
    assert!(data.is_listed_and_active(folder_key(LISTING)));
}

#[test]
fn an_update_the_service_did_not_take_says_so_with_the_edit_page() {
    let mut data = merchant_with(Some(VERSION), false);
    let command = data.activate_listing(folder_key(LISTING), true, StockCount::Infinite);
    assert!(matches!(
        command,
        Some(Command::MarketplaceUpdateListing(ref update)) if update.is_listed
    ));
    // The service answers with the listing still unlisted.
    let effects = data.apply(&SlSessionEvent::MarketplaceListingUpdated(vec![listing(
        1234,
        LISTING,
        Some(VERSION),
        false,
    )]));
    assert_eq!(
        effects,
        vec![MarketEffect::Notify {
            template: "AlertMerchantListingNotUpdated",
            args: vec![(
                "URL",
                "https://marketplace.example/listing/1234/edit".to_owned()
            )],
        }]
    );
    // An empty answer asks for the listing again.
    let _command = data.activate_listing(folder_key(LISTING), true, StockCount::Infinite);
    let effects = data.apply(&SlSessionEvent::MarketplaceListingUpdated(Vec::new()));
    assert_eq!(effects, vec![MarketEffect::Refetch(ListingId(1234))]);
}

#[test]
fn a_failed_request_names_its_reason_and_an_incomplete_listing_its_own_notice() {
    let mut data = merchant_with(None, false);
    let effects = data.apply(&SlSessionEvent::MarketplaceError {
        operation: MarketplaceOperation::UpdateListing(ListingId(1234)),
        error: MarketplaceApiError {
            status: Some(400),
            kind: MarketplaceApiErrorKind::Api {
                error_code: Some("bad".to_owned()),
                error_description: Some("Bad listing".to_owned()),
                messages: Vec::new(),
            },
        },
    });
    assert_eq!(
        effects,
        vec![MarketEffect::Notify {
            template: "MerchantTransactionFailed",
            args: vec![
                ("ERROR_REASON", "'bad'\n".to_owned()),
                ("ERROR_DESCRIPTION", "Bad listing".to_owned()),
            ],
        }]
    );
    let effects = data.apply(&SlSessionEvent::MarketplaceError {
        operation: MarketplaceOperation::CreateListing,
        error: MarketplaceApiError {
            status: Some(422),
            kind: MarketplaceApiErrorKind::UnprocessableListing {
                messages: Vec::new(),
            },
        },
    });
    assert_eq!(
        effects,
        vec![MarketEffect::Notify {
            template: "MerchantUnprocessableEntity",
            args: Vec::new(),
        }]
    );
    // The merchant probe failing is silent: the agent is simply no merchant.
    let effects = data.apply(&SlSessionEvent::MarketplaceError {
        operation: MarketplaceOperation::MerchantStatus,
        error: MarketplaceApiError {
            status: None,
            kind: MarketplaceApiErrorKind::Transport("refused".to_owned()),
        },
    });
    assert!(effects.is_empty());
}

#[test]
fn the_merchant_probe_is_sent_once() {
    let mut data = MarketplaceData::default();
    assert!(matches!(
        data.probe_merchant(),
        Some(Command::MarketplaceMerchantStatus)
    ));
    assert!(data.probe_merchant().is_none());
}

// ---------------------------------------------------------------------------
// The plan executor
// ---------------------------------------------------------------------------

#[test]
fn steps_after_a_folder_creation_wait_for_it_and_read_its_real_key() {
    let asked = folder_key(0xA1);
    let made = folder_key(0xB1);
    let mut ops = MarketOps::default();
    ops.enqueue([
        PlanStep::CreateFolder {
            folder: asked,
            parent: folder_key(LISTING),
            folder_type: FolderType::None,
            name: "v2".to_owned(),
        },
        PlanStep::MoveItem {
            item: item_key(0x301),
            to: asked,
        },
    ]);
    assert!(matches!(ops.next(), Some(PlanStep::CreateFolder { .. })));
    assert_eq!(ops.next(), None, "the move waits for the folder");
    assert!(!ops.is_idle());
    assert!(ops.folder_created(asked, made));
    assert_eq!(
        ops.next(),
        Some(PlanStep::MoveItem {
            item: item_key(0x301),
            to: made,
        })
    );
    assert!(ops.is_idle());
}

#[test]
fn a_folder_creation_never_answered_gives_the_plan_up() {
    let mut ops = MarketOps::default();
    ops.enqueue([
        PlanStep::CreateFolder {
            folder: folder_key(0xA1),
            parent: folder_key(LISTING),
            folder_type: FolderType::None,
            name: "v2".to_owned(),
        },
        PlanStep::TrashFolder(folder_key(OUTSIDE)),
    ]);
    let _create = ops.next();
    assert!(!ops.tick(Duration::from_secs(1)));
    assert!(ops.tick(FOLDER_CREATE_DEADLINE));
    assert!(ops.is_idle());
    assert_eq!(ops.next(), None);
}

// ---------------------------------------------------------------------------
// The confirmations
// ---------------------------------------------------------------------------

#[test]
fn moves_ask_the_reference_confirmations() {
    let model = model();
    let tree = tree_of(&model, &[OUTSIDE]);
    let listed = merchant_with(Some(VERSION), true);
    let unlisted = merchant_with(Some(VERSION), false);
    let out = folder_key(OUTSIDE);
    // Moving a listed listing's version folder out unlists it.
    assert_eq!(
        move_confirmation(
            &tree,
            &listed,
            MarketNode::Folder(folder_key(VERSION)),
            out,
            false
        ),
        Some(CONFIRM_UNLIST.name())
    );
    // An unlisted listing's version folder moving clears it.
    assert_eq!(
        move_confirmation(
            &tree,
            &unlisted,
            MarketNode::Folder(folder_key(VERSION)),
            out,
            false
        ),
        Some(CONFIRM_CLEAR_VERSION.name())
    );
    // An unlisted listing folder moving out archives the listing.
    assert_eq!(
        move_confirmation(
            &tree,
            &unlisted,
            MarketNode::Folder(folder_key(LISTING)),
            out,
            false
        ),
        Some(CONFIRM_CUT_OR_DELETE.name())
    );
    // Something dropped into a listed version folder changes it.
    assert_eq!(
        move_confirmation(
            &tree,
            &listed,
            MarketNode::Item(item_key(0x301)),
            folder_key(VERSION),
            false
        ),
        Some(CONFIRM_ACTIVE_CHANGE.name())
    );
    // A drag in from outside asks whether to move it.
    assert_eq!(
        move_confirmation(
            &tree,
            &unlisted,
            MarketNode::Item(item_key(0x301)),
            folder_key(VERSION),
            false
        ),
        Some(CONFIRM_MOVE_INVENTORY.name())
    );
    // A paste into an unlisted listing asks nothing.
    assert_eq!(
        move_confirmation(
            &tree,
            &unlisted,
            MarketNode::Item(item_key(0x301)),
            folder_key(VERSION),
            true
        ),
        None
    );
}

#[test]
fn deletes_ask_the_reference_confirmations() -> Result<(), TestError> {
    let model = model();
    let tree = tree_of(&model, &[]);
    let target = |id: u128| {
        model
            .folder_info(folder_key(id))
            .cloned()
            .map(MenuTarget::Folder)
            .ok_or_else(|| format!("folder {id:#x} is not in the model"))
    };
    let listed = merchant_with(Some(VERSION), true);
    let unlisted = merchant_with(Some(VERSION), false);
    assert_eq!(
        delete_confirmation(&tree, &listed, &[target(LISTING)?]),
        Some(CONFIRM_UNLIST.name())
    );
    assert_eq!(
        delete_confirmation(&tree, &unlisted, &[target(LISTING)?]),
        Some(CONFIRM_CUT_OR_DELETE.name())
    );
    assert_eq!(
        delete_confirmation(&tree, &unlisted, &[target(VERSION)?]),
        None
    );
    assert_eq!(
        delete_confirmation(&tree, &listed, &[target(OUTSIDE)?]),
        None
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// The menu
// ---------------------------------------------------------------------------

/// The conditions a row gains.
fn conditions(key: RowKey, data: &MarketplaceData) -> Vec<&'static str> {
    menu_conditions(key, &model(), &WornAttachments::default(), data, false).add
}

#[test]
fn an_unknown_listing_folder_offers_create_and_associate() {
    let data = merchant_with(None, false);
    let mut data = data;
    data.delete_listing(folder_key(LISTING));
    let held = conditions(RowKey::Folder(folder_key(LISTING)), &data);
    for wanted in [
        MARKET_LISTING,
        MARKET_CAN_CREATE,
        MARKET_CAN_ASSOCIATE,
        MARKET_INSIDE,
    ] {
        assert!(held.contains(&wanted), "{wanted} missing from {held:?}");
    }
    for unwanted in [MARKET_CAN_LIST, MARKET_CAN_UNLIST, MARKET_SHOW_GET] {
        assert!(!held.contains(&unwanted), "{unwanted} in {held:?}");
    }
}

#[test]
fn a_listed_listing_offers_unlist_and_edit_and_its_version_folder_nothing_to_activate() {
    let data = merchant_with(Some(VERSION), true);
    let held = conditions(RowKey::Folder(folder_key(LISTING)), &data);
    assert!(held.contains(&MARKET_CAN_UNLIST), "{held:?}");
    assert!(!held.contains(&MARKET_CAN_LIST), "{held:?}");
    assert!(!held.contains(&MARKET_CAN_CREATE), "{held:?}");
    assert!(held.contains(&MARKET_CAN_EDIT), "{held:?}");
    let version = conditions(RowKey::Folder(folder_key(VERSION)), &data);
    assert!(version.contains(&MARKET_VERSION), "{version:?}");
    assert!(!version.contains(&MARKET_CAN_ACTIVATE), "{version:?}");
    // Listed: the version folder cannot be deactivated without unlisting.
    assert!(!version.contains(&MARKET_CAN_DEACTIVATE), "{version:?}");
    let unlisted = merchant_with(Some(VERSION), false);
    let version = conditions(RowKey::Folder(folder_key(VERSION)), &unlisted);
    assert!(version.contains(&MARKET_CAN_DEACTIVATE), "{version:?}");
    let listing = conditions(RowKey::Folder(folder_key(LISTING)), &unlisted);
    assert!(listing.contains(&MARKET_CAN_LIST), "{listing:?}");
}

#[test]
fn a_merchant_may_send_a_sellable_row_outside_and_never_a_system_folder() {
    let data = merchant_with(None, false);
    let lamp = conditions(RowKey::Item(item_key(0x301)), &data);
    assert!(lamp.contains(&MARKET_CAN_SEND), "{lamp:?}");
    assert!(lamp.contains(&MARKET_CAN_SEND_NOW), "{lamp:?}");
    let things = conditions(RowKey::Folder(folder_key(OUTSIDE)), &data);
    assert!(things.contains(&MARKET_CAN_SEND), "{things:?}");
    let trash = conditions(RowKey::Folder(folder_key(TRASH)), &data);
    assert!(!trash.contains(&MARKET_CAN_SEND), "{trash:?}");
    // No merchant, no marketplace entries.
    let lamp = conditions(RowKey::Item(item_key(0x301)), &MarketplaceData::default());
    assert!(lamp.is_empty(), "{lamp:?}");
}

#[test]
fn listing_logging_shows_get_listing() {
    let data = merchant_with(Some(VERSION), true);
    let held = menu_conditions(
        RowKey::Folder(folder_key(LISTING)),
        &model(),
        &WornAttachments::default(),
        &data,
        true,
    )
    .add;
    assert!(held.contains(&MARKET_SHOW_GET), "{held:?}");
}

// ---------------------------------------------------------------------------
// The labels and the consistency checks
// ---------------------------------------------------------------------------

#[test]
fn a_listed_listing_is_labelled_with_its_id_and_drawn_bold() -> Result<(), TestError> {
    let model = model();
    let tree = tree_of(&model, &[]);
    let labels = folder_labels(&tree, &merchant_with(Some(VERSION), true));
    let listing = labels
        .get(&folder_key(LISTING))
        .copied()
        .ok_or("the listing folder is not labelled")?;
    assert_eq!(listing.text(), "(1234) (listed)");
    assert!(listing.bold());
    let version = labels
        .get(&folder_key(VERSION))
        .copied()
        .ok_or("the version folder is not labelled")?;
    assert_eq!(version.text(), "(active)");
    Ok(())
}

#[test]
fn stock_labels_read_as_the_reference_spells_them() {
    let label = |stock| MarketLabel {
        stock: Some(stock),
        ..MarketLabel::default()
    };
    assert_eq!(label(StockLabel::OutOfStock).text(), "(out of stock)");
    assert_eq!(label(StockLabel::Stock(Some(3))).text(), "(stock=3)");
    assert_eq!(label(StockLabel::Max(None)).text(), "(max=updating...)");
    assert_eq!(
        MarketLabel {
            updating: true,
            ..MarketLabel::default()
        }
        .text(),
        "(updating...)"
    );
}

#[test]
fn an_emptied_version_folder_of_a_listed_listing_unlists_it() {
    let mut model = model();
    model.set_items(folder_key(VERSION), &[]);
    let tree = tree_of(&model, &[]);
    let mut data = merchant_with(Some(VERSION), true);
    let (commands, notices) = consistency_commands(&tree, &model, &mut data);
    assert_eq!(notices, vec!["AlertMerchantVersionFolderEmpty"]);
    assert!(matches!(
        commands.as_slice(),
        [Command::MarketplaceUpdateListing(update)] if !update.is_listed
    ));
}

#[test]
fn a_listing_folder_moved_out_of_the_listings_is_archived() {
    let mut model = model();
    model.merge_folders(
        &[folder(LISTING, Some(OUTSIDE), "Chair", FolderType::None)],
        false,
    );
    let tree = tree_of(&model, &[]);
    let mut data = merchant_with(Some(VERSION), false);
    let (commands, _notices) = consistency_commands(&tree, &model, &mut data);
    assert!(matches!(
        commands.as_slice(),
        [Command::MarketplaceDeleteListing(ListingId(1234))]
    ));
}

// ---------------------------------------------------------------------------
// Received Items
// ---------------------------------------------------------------------------

#[test]
fn received_items_count_what_arrived_since_the_last_opening() {
    let mut model = model();
    let mut old = item(0x401, INBOX, "Old", full());
    old.creation_date = 1_000;
    let mut new = item(0x402, INBOX, "New", full());
    new.creation_date = 2_000;
    model.set_items(folder_key(INBOX), &[old, new]);
    let inbox = folder_key(INBOX);
    assert_eq!(fresh_count(&model, inbox, 0, &HashSet::new()), 2);
    assert_eq!(fresh_count(&model, inbox, 1_500, &HashSet::new()), 1);
    let seen = HashSet::from([RowKey::Item(item_key(0x402))]);
    assert_eq!(fresh_count(&model, inbox, 1_500, &seen), 0);
    assert!(is_fresh(10, 0));
    assert!(!is_fresh(10, 10));
}

#[test]
fn the_received_items_button_shows_when_the_folder_is_not_in_the_tree() {
    // Firestorm's default: the folder in the tree, no button.
    assert_eq!(bar_layout(true, false, false), (false, false));
    // The button asked for anyway.
    assert_eq!(bar_layout(true, true, false), (true, false));
    // The folder out of the tree until the button opens it.
    assert_eq!(bar_layout(false, false, false), (true, true));
    assert_eq!(bar_layout(false, false, true), (true, false));
}
