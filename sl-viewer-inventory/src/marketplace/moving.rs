//! Moving or copying something into the Marketplace Listings folder.
//!
//! The reference's `move_item_to_marketplacelistings` and
//! `move_folder_to_marketplacelistings`: an item dropped straight on the
//! Marketplace Listings folder gets a listing folder and a version folder made
//! for it, one dropped on a listing gets a version folder, and a no-copy item
//! dropped anywhere but a stock folder gets a stock folder; a folder moved in
//! is followed by a fixing validation of where it landed. Each is planned over
//! a [`MarketTree`] as [`PlanStep`]s.

use sl_client_bevy::{FolderType, InventoryFolderKey, InventoryKey};

use super::tree::{MarketNode, MarketTree, Refusal};
use super::validate::{PlanStep, validate};

/// What a move into the listings plans.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct MoveIn {
    /// The changes, in order.
    pub(crate) plan: Vec<PlanStep>,
    /// The fixing validation had to split a stock folder
    /// (`AlertMerchantStockFolderSplit`).
    pub(crate) stock_split: bool,
}

/// Whether `node` may be dropped on `dest` with `bundle_size` siblings
/// moving alongside it, the drag-time check (the reference's
/// `LLFolderBridge::dragItemIntoFolder` / `dragCategoryIntoFolder` marketplace
/// branch, over `can_move_item_to_marketplace` /
/// `can_move_folder_to_marketplace`).
pub(crate) fn can_drop(
    tree: &MarketTree,
    node: MarketNode,
    dest: InventoryFolderKey,
    bundle_size: usize,
    from_paste: bool,
) -> Result<(), Refusal> {
    let Some(depth) = tree.depth(MarketNode::Folder(dest)) else {
        return Err(Refusal::NotMerchant);
    };
    let listing = tree.listing_of(MarketNode::Folder(dest), depth);
    match node {
        MarketNode::Item(item) => tree.can_move_item(listing, dest, item, bundle_size, from_paste),
        MarketNode::Folder(folder) => {
            if folder == dest || tree.is_within(MarketNode::Folder(dest), folder) {
                return Err(Refusal::NotAccepted);
            }
            if tree.folder_type(dest) == FolderType::MarketplaceStock {
                return Err(Refusal::NotAccepted);
            }
            tree.can_move_folder(listing, dest, folder, bundle_size, true, from_paste)
        }
    }
}

/// Plan moving (or with `copy`, copying) `item` into `dest` (the reference's
/// `move_item_to_marketplacelistings`, links already resolved to what they
/// point at). A no-copy item asked to be copied plans nothing, as the
/// reference fails it silently.
pub(crate) fn plan_item(
    tree: &mut MarketTree,
    item: InventoryKey,
    dest: InventoryFolderKey,
    copy: bool,
    new_key: &mut dyn FnMut() -> InventoryFolderKey,
) -> Result<MoveIn, Refusal> {
    let Some(depth) = tree.depth(MarketNode::Folder(dest)) else {
        return Err(Refusal::NotMerchant);
    };
    let Some(facts) = tree.item(item).cloned() else {
        return Err(Refusal::NotAccepted);
    };
    if copy && !facts.copy {
        return Ok(MoveIn::default());
    }
    tree.can_sell(item)?;
    let mut plan = Vec::new();
    let mut create = |tree: &mut MarketTree,
                      plan: &mut Vec<PlanStep>,
                      parent: InventoryFolderKey,
                      folder_type: FolderType| {
        let folder = new_key();
        tree.add_folder(folder, parent, folder_type, &facts.name);
        plan.push(PlanStep::CreateFolder {
            folder,
            parent,
            folder_type,
            name: facts.name.clone(),
        });
        folder
    };
    let mut target = dest;
    if depth == 0 {
        // A listing folder, then its version folder, both named after the
        // item.
        let listing = create(tree, &mut plan, target, FolderType::None);
        target = create(tree, &mut plan, listing, FolderType::None);
    } else if depth == 1 {
        target = create(tree, &mut plan, target, FolderType::None);
    }
    if !facts.copy && tree.folder_type(target) != FolderType::MarketplaceStock {
        target = create(tree, &mut plan, target, FolderType::MarketplaceStock);
    }
    if !tree.accepts(target, item) {
        return Err(Refusal::NotAccepted);
    }
    if copy {
        plan.push(PlanStep::CopyItem { item, to: target });
    } else {
        tree.move_item(item, target);
        plan.push(PlanStep::MoveItem { item, to: target });
    }
    Ok(MoveIn {
        plan,
        stock_split: false,
    })
}

/// Plan moving (or with `copy`, copying) `folder` into `dest` (the reference's
/// `move_folder_to_marketplacelistings`). A move is followed by a fixing
/// validation of `dest`; `move_no_copy` makes a copy take the no-copy items
/// along.
pub(crate) fn plan_folder(
    tree: &mut MarketTree,
    folder: InventoryFolderKey,
    dest: InventoryFolderKey,
    copy: bool,
    move_no_copy: bool,
    new_key: &mut dyn FnMut() -> InventoryFolderKey,
) -> Result<MoveIn, Refusal> {
    if tree.depth(MarketNode::Folder(dest)).is_none() {
        return Err(Refusal::NotMerchant);
    }
    tree.can_sell_all(folder)?;
    if tree.folder_type(dest) == FolderType::MarketplaceStock {
        return Err(Refusal::NotAccepted);
    }
    if copy {
        return Ok(MoveIn {
            plan: vec![PlanStep::CopyFolder {
                folder,
                to: dest,
                move_no_copy,
            }],
            stock_split: false,
        });
    }
    tree.move_folder(folder, dest);
    let mut plan = vec![PlanStep::MoveFolder { folder, to: dest }];
    let validation = validate(tree, dest, true, new_key);
    plan.extend(validation.plan);
    Ok(MoveIn {
        plan,
        stock_split: validation.stock_split,
    })
}
