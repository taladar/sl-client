//! The Marketplace Listings folder's structure, as plain data.
//!
//! The reference viewer keeps every rule about how a listing may be laid out
//! in `llinventoryfunctions.cpp`: how deep an object sits under the Marketplace
//! Listings folder (`depth_nesting_in_marketplace`), which listing it belongs
//! to (`nested_parent_id`), how much stock a folder holds
//! (`compute_stock_count`), and whether an item or a folder may go into a
//! listing at all (`can_move_to_marketplace`, `can_move_item_to_marketplace`,
//! `can_move_folder_to_marketplace`). They all walk the live inventory model.
//!
//! Here they walk a [`MarketTree`] instead: a snapshot of the folders that
//! matter (the Marketplace Listings subtree, plus whatever is being moved into
//! it), taken from the [`InventoryModel`]. A snapshot keeps the rules pure, so
//! they are tested without an app, and it can be **changed**: the listing
//! validation ([`super::validate`]) rearranges a listing in its snapshot as it
//! plans the moves that do the same to the real inventory, and every later rule
//! it applies reads the rearranged layout, as the reference's do after its
//! moves have landed.

use std::collections::HashMap;

use sl_client_bevy::{
    ASSET_CODE_LINK_FOLDER, AssetType, FolderState, FolderType, InventoryFolderKey, InventoryKey,
    InventoryType, ItemInfo, Permissions,
};

use super::data::MarketplaceData;
use crate::inventory::InventoryModel;
use crate::inventory_drag::is_link;

/// The most subfolders one listing's version folder may hold
/// (`InventoryOutboxMaxFolderCount`).
pub(crate) const MAX_FOLDER_COUNT: usize = 20;

/// The deepest a listing's folders may nest below its version folder
/// (`InventoryOutboxMaxFolderDepth`).
pub(crate) const MAX_FOLDER_DEPTH: usize = 4;

/// The most items one listing may hold, a stock folder counting as one
/// (`InventoryOutboxMaxItemCount`).
pub(crate) const MAX_ITEM_COUNT: usize = 200;

/// The most items the stock folders of one listing may hold together
/// (`InventoryOutboxMaxStockItemCount`).
pub(crate) const MAX_STOCK_ITEM_COUNT: usize = 200;

/// The deepest a walk up the parents goes before giving up, a backstop
/// against a parent cycle in a malformed inventory.
const MAX_WALK: usize = 64;

/// How much stock a folder holds, the reference's `compute_stock_count`.
///
/// Ordered as the reference's integers compare: a count that cannot be
/// evaluated (`COMPUTE_STOCK_NOT_EVALUATED`, -2) is lower than any count, and
/// "no stock folder here" (`COMPUTE_STOCK_INFINITE`, -1) is no limit at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StockCount {
    /// No stock folder below, so no limit (`COMPUTE_STOCK_INFINITE`).
    Infinite,
    /// A stock folder below has not been fetched yet
    /// (`COMPUTE_STOCK_NOT_EVALUATED`).
    NotEvaluated,
    /// The fewest items any stock folder below holds.
    Count(u32),
}

impl StockCount {
    /// The count as the marketplace service takes it: the reference sends its
    /// sentinels as they are.
    pub(crate) fn wire(self) -> i32 {
        match self {
            Self::Infinite => -1,
            Self::NotEvaluated => -2,
            Self::Count(count) => i32::try_from(count).unwrap_or(i32::MAX),
        }
    }

    /// The smaller of two counts of sibling folders, the reference's
    /// `(curr == INFINITE) || (count != INFINITE && count < curr)`.
    fn min_with(self, other: Self) -> Self {
        match (self, other) {
            (Self::Infinite, other) | (other, Self::Infinite) => other,
            (Self::NotEvaluated, _) | (_, Self::NotEvaluated) => Self::NotEvaluated,
            (Self::Count(a), Self::Count(b)) => Self::Count(a.min(b)),
        }
    }
}

/// Why an item or a folder may not go into a listing: the reference's
/// `TooltipOutbox*` and `Marketplace Error *` strings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// A link (`TooltipOutboxLinked`).
    Linked,
    /// The owner may not transfer it (`TooltipOutboxNoTransfer`).
    NoTransfer,
    /// It is worn (`TooltipOutboxWorn`).
    Worn,
    /// It is not in the agent's own inventory (`TooltipOutboxNotInInventory`).
    NotInInventory,
    /// A calling card (`TooltipOutboxCallingCard`).
    CallingCard,
    /// A stock folder takes only no-copy items alike in type and permissions
    /// (`TooltipOutboxMixedStock`).
    MixedStock,
    /// More items than a listing may hold (`TooltipOutboxTooManyObjects`).
    TooManyObjects,
    /// More stock items than a listing may hold
    /// (`TooltipOutboxTooManyStockItems`).
    TooManyStockItems,
    /// More subfolders than a listing may hold (`TooltipOutboxTooManyFolders`).
    TooManyFolders,
    /// Folders nested deeper than a listing may hold
    /// (`TooltipOutboxFolderLevels`).
    FolderLevels,
    /// The destination does not take it (`Marketplace Error Not Accepted`).
    NotAccepted,
    /// The destination is not in the Marketplace Listings folder
    /// (`Marketplace Error Not Merchant`).
    NotMerchant,
}

impl Refusal {
    /// The Fluent key of the refusal's text.
    pub(crate) const fn message_key(self) -> &'static str {
        match self {
            Self::Linked => "marketplace-refusal-linked",
            Self::NoTransfer => "marketplace-refusal-no-transfer",
            Self::Worn => "marketplace-refusal-worn",
            Self::NotInInventory => "marketplace-refusal-not-in-inventory",
            Self::CallingCard => "marketplace-refusal-calling-card",
            Self::MixedStock => "marketplace-refusal-mixed-stock",
            Self::TooManyObjects => "marketplace-refusal-too-many-objects",
            Self::TooManyStockItems => "marketplace-refusal-too-many-stock-items",
            Self::TooManyFolders => "marketplace-refusal-too-many-folders",
            Self::FolderLevels => "marketplace-refusal-folder-levels",
            Self::NotAccepted => "marketplace-refusal-not-accepted",
            Self::NotMerchant => "marketplace-refusal-not-merchant",
        }
    }

    /// The limit the refusal names, its `[AMOUNT]`, if it names one.
    pub(crate) const fn amount(self) -> Option<usize> {
        match self {
            Self::TooManyObjects => Some(MAX_ITEM_COUNT),
            Self::TooManyStockItems => Some(MAX_STOCK_ITEM_COUNT),
            Self::TooManyFolders => Some(MAX_FOLDER_COUNT),
            Self::FolderLevels => Some(MAX_FOLDER_DEPTH),
            Self::Linked
            | Self::NoTransfer
            | Self::Worn
            | Self::NotInInventory
            | Self::CallingCard
            | Self::MixedStock
            | Self::NotAccepted
            | Self::NotMerchant => None,
        }
    }
}

/// What an inventory link points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LinkTarget {
    /// A link to an item.
    Item(InventoryKey),
    /// A link to a folder.
    Folder(InventoryFolderKey),
}

/// One folder of a [`MarketTree`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MarketFolder {
    /// The folder's parent, `None` for a root of the inventory.
    pub(crate) parent: Option<InventoryFolderKey>,
    /// The folder's name.
    pub(crate) name: String,
    /// The folder's preferred type.
    pub(crate) folder_type: FolderType,
    /// Whether the folder's contents have been fetched (the reference's
    /// `getVersion() != VERSION_UNKNOWN`).
    pub(crate) loaded: bool,
    /// The child folders, in the model's order.
    pub(crate) children: Vec<InventoryFolderKey>,
    /// The items, in the model's order.
    pub(crate) items: Vec<InventoryKey>,
}

/// One item of a [`MarketTree`]: what the marketplace rules ask of it.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts about one item, each read by a different rule"
)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MarketItem {
    /// The folder the item is in.
    pub(crate) folder: InventoryFolderKey,
    /// The item's name.
    pub(crate) name: String,
    /// The item's inventory type, which a stock folder's items share.
    pub(crate) inv_type: InventoryType,
    /// The item's asset type.
    pub(crate) asset_type: AssetType,
    /// The owner may copy it: a no-copy item is **stock**.
    pub(crate) copy: bool,
    /// The owner may transfer it.
    pub(crate) transfer: bool,
    /// The next owner's permissions, which a stock folder's items share.
    pub(crate) next_owner: u32,
    /// The item is worn.
    pub(crate) worn: bool,
    /// The item is a link, and to what.
    pub(crate) link: Option<LinkTarget>,
    /// The item is in the agent's own inventory (not the Library).
    pub(crate) in_agent_inventory: bool,
}

impl MarketItem {
    /// The rule-relevant facts of a model item.
    pub(crate) fn from_info(item: &ItemInfo, worn: bool, in_agent_inventory: bool) -> Self {
        let link = is_link(item).then(|| match item.asset_type {
            AssetType::Other(ASSET_CODE_LINK_FOLDER) => {
                LinkTarget::Folder(InventoryFolderKey::from(item.asset_id))
            }
            _link => LinkTarget::Item(InventoryKey::from(item.asset_id)),
        });
        Self {
            folder: item.folder_id,
            name: item.name.clone(),
            inv_type: item.inv_type,
            asset_type: item.asset_type,
            copy: item.permissions.owner.contains(Permissions::COPY),
            transfer: item.permissions.owner.contains(Permissions::TRANSFER),
            next_owner: item.permissions.next_owner.bits(),
            worn,
            link,
            in_agent_inventory,
        }
    }

    /// The key a stock folder's items must share: the inventory type and the
    /// next-owner permissions of a no-copy item, or one key for every copyable
    /// item (the reference's composite `(type, permissions)` map key).
    pub(crate) const fn stock_key(&self) -> Option<(i32, u32)> {
        if self.copy {
            None
        } else {
            Some((self.inv_type.to_code(), self.next_owner))
        }
    }
}

/// A node of the tree: a folder or an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum MarketNode {
    /// A folder.
    Folder(InventoryFolderKey),
    /// An item.
    Item(InventoryKey),
}

/// A snapshot of the folders the marketplace rules read (see the module
/// documentation).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct MarketTree {
    /// The Marketplace Listings folder, if the inventory has one.
    pub(crate) root: Option<InventoryFolderKey>,
    /// The Trash, where the validation puts the folders it empties.
    pub(crate) trash: Option<InventoryFolderKey>,
    /// Every folder taken into the snapshot.
    pub(crate) folders: HashMap<InventoryFolderKey, MarketFolder>,
    /// Every item taken into the snapshot.
    pub(crate) items: HashMap<InventoryKey, MarketItem>,
}

impl MarketTree {
    /// Snapshot the Marketplace Listings subtree and the subtrees of
    /// `extra_roots` (what is about to be moved or copied into it), reading
    /// whether an item is worn through `is_worn`.
    pub(crate) fn build(
        model: &InventoryModel,
        extra_roots: &[InventoryFolderKey],
        is_worn: &dyn Fn(&ItemInfo) -> bool,
    ) -> Self {
        let mut tree = Self {
            root: model.folder_by_type(FolderType::MarketplaceListings),
            trash: model.folder_by_type(FolderType::Trash),
            ..Self::default()
        };
        let mut roots: Vec<InventoryFolderKey> = tree.root.into_iter().collect();
        roots.extend_from_slice(extra_roots);
        for root in roots {
            tree.take_subtree(model, root, is_worn);
        }
        tree
    }

    /// Take `folder` and everything loaded below it into the snapshot.
    fn take_subtree(
        &mut self,
        model: &InventoryModel,
        folder: InventoryFolderKey,
        is_worn: &dyn Fn(&ItemInfo) -> bool,
    ) {
        let mut stack = vec![(folder, 0_usize)];
        while let Some((key, depth)) = stack.pop() {
            if depth > MAX_WALK || self.folders.contains_key(&key) {
                continue;
            }
            let Some(info) = model.folder_info(key) else {
                continue;
            };
            let in_agent = !model.is_library(key);
            let items = model.loaded_items_of(key);
            for item in items {
                self.items.insert(
                    item.item_id,
                    MarketItem::from_info(item, is_worn(item), in_agent),
                );
            }
            let children = model.child_folders_of(key).to_vec();
            for &child in &children {
                stack.push((child, depth.saturating_add(1)));
            }
            self.folders.insert(
                key,
                MarketFolder {
                    parent: info.parent_id,
                    name: info.name.clone(),
                    folder_type: info.folder_type,
                    loaded: model.contents_known(key)
                        || matches!(info.state, FolderState::Loaded { .. }),
                    children,
                    items: items.iter().map(|item| item.item_id).collect(),
                },
            );
        }
    }

    /// Take one item (one being moved in on its own) into the snapshot.
    pub(crate) fn take_item(&mut self, key: InventoryKey, item: MarketItem) {
        self.items.insert(key, item);
    }

    /// The parent of a node: an item's folder, a folder's parent folder.
    pub(crate) fn parent(&self, node: MarketNode) -> Option<InventoryFolderKey> {
        match node {
            MarketNode::Folder(folder) => self.folders.get(&folder)?.parent,
            MarketNode::Item(item) => Some(self.items.get(&item)?.folder),
        }
    }

    /// How deep `node` sits below the Marketplace Listings folder: 0 for the
    /// folder itself, 1 for a listing, 2 for a version folder; `None` outside
    /// it (the reference's -1), or with no such folder.
    pub(crate) fn depth(&self, node: MarketNode) -> Option<usize> {
        let root = self.root?;
        let mut current = node;
        let mut depth = 0_usize;
        loop {
            if current == MarketNode::Folder(root) {
                return Some(depth);
            }
            if depth > MAX_WALK {
                return None;
            }
            current = MarketNode::Folder(self.parent(current)?);
            depth = depth.saturating_add(1);
        }
    }

    /// The listing folder `node` belongs to, given its `depth`: the node
    /// itself for a folder at depth 1, its ancestor at depth 1 below that, and
    /// `None` for the root, an item at depth 1 and anything outside (the
    /// reference's `nested_parent_id`).
    pub(crate) fn listing_of(&self, node: MarketNode, depth: usize) -> Option<InventoryFolderKey> {
        match (depth, node) {
            (0, _) | (1, MarketNode::Item(_)) => None,
            (1, MarketNode::Folder(folder)) => Some(folder),
            (depth, mut current) => {
                for _ in 1..depth {
                    current = MarketNode::Folder(self.parent(current)?);
                }
                match current {
                    MarketNode::Folder(folder) => Some(folder),
                    MarketNode::Item(_) => None,
                }
            }
        }
    }

    /// The listing folder `node` belongs to, its depth evaluated.
    pub(crate) fn listing_containing(&self, node: MarketNode) -> Option<InventoryFolderKey> {
        self.listing_of(node, self.depth(node)?)
    }

    /// Whether `node` is `ancestor` or sits anywhere below it (the reference's
    /// `isObjectDescendentOf`).
    pub(crate) fn is_within(&self, node: MarketNode, ancestor: InventoryFolderKey) -> bool {
        let mut current = node;
        for _ in 0..=MAX_WALK {
            if current == MarketNode::Folder(ancestor) {
                return true;
            }
            let Some(parent) = self.parent(current) else {
                return false;
            };
            current = MarketNode::Folder(parent);
        }
        false
    }

    /// The child of `ancestor` on the way down to `node` — the node itself
    /// when it is a direct child folder — or `None` when `node` is not below
    /// `ancestor` (the reference's `getFirstDescendantOf`).
    pub(crate) fn first_descendant_of(
        &self,
        ancestor: InventoryFolderKey,
        node: MarketNode,
    ) -> Option<InventoryFolderKey> {
        let mut current = node;
        for _ in 0..=MAX_WALK {
            let parent = self.parent(current)?;
            if parent == ancestor {
                return match current {
                    MarketNode::Folder(folder) => Some(folder),
                    MarketNode::Item(_) => None,
                };
            }
            current = MarketNode::Folder(parent);
        }
        None
    }

    /// A folder of the snapshot.
    pub(crate) fn folder(&self, folder: InventoryFolderKey) -> Option<&MarketFolder> {
        self.folders.get(&folder)
    }

    /// An item of the snapshot.
    pub(crate) fn item(&self, item: InventoryKey) -> Option<&MarketItem> {
        self.items.get(&item)
    }

    /// A folder's preferred type, [`FolderType::None`] for a folder the
    /// snapshot does not hold.
    pub(crate) fn folder_type(&self, folder: InventoryFolderKey) -> FolderType {
        self.folder(folder)
            .map_or(FolderType::None, |info| info.folder_type)
    }

    /// Every folder and item below `folder`, not counting itself (the
    /// reference's `collectDescendents`).
    pub(crate) fn descendants(
        &self,
        folder: InventoryFolderKey,
    ) -> (Vec<InventoryFolderKey>, Vec<InventoryKey>) {
        let mut folders = Vec::new();
        let mut items = Vec::new();
        let mut stack = vec![(folder, 0_usize)];
        while let Some((key, depth)) = stack.pop() {
            let Some(info) = self.folder(key) else {
                continue;
            };
            items.extend(info.items.iter().copied());
            if depth >= MAX_WALK {
                continue;
            }
            for &child in &info.children {
                folders.push(child);
                stack.push((child, depth.saturating_add(1)));
            }
        }
        (folders, items)
    }

    /// Whether the contents of `folder` and of every folder below it have
    /// been fetched, so a count over it or a fix to it sees everything.
    pub(crate) fn fully_loaded(&self, folder: InventoryFolderKey) -> bool {
        let (folders, _items) = self.descendants(folder);
        std::iter::once(folder)
            .chain(folders)
            .all(|key| self.folder(key).is_some_and(|info| info.loaded))
    }

    /// How many items `folder` holds at every depth (the reference's
    /// `count_descendants_items`).
    pub(crate) fn count_descendant_items(&self, folder: InventoryFolderKey) -> usize {
        self.descendants(folder).1.len()
    }

    /// Whether `node`, or anything below it, is a no-copy item (the
    /// reference's `contains_nocopy_items`).
    pub(crate) fn contains_no_copy(&self, node: MarketNode) -> bool {
        match node {
            MarketNode::Item(item) => self.item(item).is_some_and(|item| !item.copy),
            MarketNode::Folder(folder) => self
                .descendants(folder)
                .1
                .iter()
                .any(|&item| self.item(item).is_some_and(|item| !item.copy)),
        }
    }

    /// How much stock `folder` holds (the reference's `compute_stock_count`).
    ///
    /// A stock folder's count is its items, always; with `force` the count of
    /// any other folder is the fewest items of the stock folders below it.
    /// Without `force` the listing state decides first: an unlisted listing
    /// has no stock to speak of, a listing's stock is its version folder's,
    /// and a version folder other than the active one has none.
    pub(crate) fn stock_count(
        &self,
        folder: InventoryFolderKey,
        force: bool,
        listings: &MarketplaceData,
    ) -> StockCount {
        self.stock_count_at(folder, force, listings, 0)
    }

    /// [`Self::stock_count`], `level` deep into its own recursion.
    fn stock_count_at(
        &self,
        folder: InventoryFolderKey,
        force: bool,
        listings: &MarketplaceData,
        level: usize,
    ) -> StockCount {
        let Some(info) = self.folder(folder) else {
            return StockCount::Infinite;
        };
        if info.folder_type == FolderType::MarketplaceStock {
            if !info.loaded {
                return StockCount::NotEvaluated;
            }
            return StockCount::Count(u32::try_from(info.items.len()).unwrap_or(u32::MAX));
        }
        if !force {
            let node = MarketNode::Folder(folder);
            let depth = self.depth(node);
            let listing = depth.and_then(|depth| self.listing_of(node, depth));
            let Some(listing) = listing.filter(|&listing| listings.is_listed(listing)) else {
                return StockCount::Infinite;
            };
            let version = listings.version_folder(listing);
            match depth {
                Some(1) => {
                    return version.map_or(StockCount::Infinite, |version| {
                        self.stock_count_at(version, true, listings, level.saturating_add(1))
                    });
                }
                Some(2) if version.is_some_and(|version| version != folder) => {
                    return StockCount::Infinite;
                }
                _other => {}
            }
        }
        if level >= MAX_WALK {
            return StockCount::Infinite;
        }
        info.children
            .iter()
            .map(|&child| self.stock_count_at(child, true, listings, level.saturating_add(1)))
            .fold(StockCount::Infinite, StockCount::min_with)
    }

    /// The listing's version folder if it has exactly one subfolder, the
    /// version folder a new or newly associated listing starts with (the
    /// reference's `getVersionFolderIfUnique`; the caller raises
    /// `AlertMerchantListingActivateRequired` when there is none).
    pub(crate) fn unique_version_folder(
        &self,
        listing: InventoryFolderKey,
    ) -> Option<InventoryFolderKey> {
        match self.folder(listing)?.children.as_slice() {
            [only] => Some(*only),
            _none_or_several => None,
        }
    }

    /// Whether `item` may be sold at all (the reference's
    /// `can_move_to_marketplace`).
    pub(crate) fn can_sell(&self, item: InventoryKey) -> Result<(), Refusal> {
        let Some(item) = self.item(item) else {
            return Err(Refusal::NotAccepted);
        };
        if item.link.is_some() {
            Err(Refusal::Linked)
        } else if !item.transfer {
            Err(Refusal::NoTransfer)
        } else if item.worn {
            Err(Refusal::Worn)
        } else if !item.in_agent_inventory {
            Err(Refusal::NotInInventory)
        } else if item.asset_type == AssetType::CallingCard {
            Err(Refusal::CallingCard)
        } else {
            Ok(())
        }
    }

    /// Whether `folder` takes `item`: only a stock folder is choosy, taking a
    /// no-copy item alike in type and next-owner permissions to what it holds
    /// (the reference's `LLViewerInventoryCategory::acceptItem`).
    pub(crate) fn accepts(&self, folder: InventoryFolderKey, item: InventoryKey) -> bool {
        let (Some(info), Some(item)) = (self.folder(folder), self.item(item)) else {
            return false;
        };
        if info.folder_type != FolderType::MarketplaceStock {
            return true;
        }
        if item.copy {
            return false;
        }
        info.items
            .first()
            .and_then(|&first| self.item(first))
            .is_none_or(|first| first.stock_key() == item.stock_key())
    }

    /// The counts the listing limits are measured in, over `folders` and
    /// `items`: the items (a stock folder counting as one, its no-copy items
    /// not at all), the stock items, and the folders.
    fn tally(&self, folders: &[InventoryFolderKey], items: &[InventoryKey]) -> Tally {
        let copyable = items
            .iter()
            .filter(|&&item| self.item(item).is_some_and(|item| item.copy))
            .count();
        let stock_folders = folders
            .iter()
            .filter(|&&folder| self.folder_type(folder) == FolderType::MarketplaceStock)
            .count();
        Tally {
            items: copyable.saturating_add(stock_folders),
            stock: items.len().saturating_sub(copyable),
            folders: folders.len(),
        }
    }

    /// Whether `item` may be dropped into `dest`, a folder of the listing
    /// `listing` (`None` for the Marketplace Listings folder itself), with
    /// `bundle_size` siblings moving alongside it (the reference's
    /// `can_move_item_to_marketplace`).
    pub(crate) fn can_move_item(
        &self,
        listing: Option<InventoryFolderKey>,
        dest: InventoryFolderKey,
        item: InventoryKey,
        bundle_size: usize,
        from_paste: bool,
    ) -> Result<(), Refusal> {
        if !self.accepts(dest, item) {
            return Err(Refusal::MixedStock);
        }
        self.can_sell(item)?;
        let into_stock = self.folder_type(dest) == FolderType::MarketplaceStock;
        let mut tally = Tally {
            items: if into_stock { 0 } else { bundle_size },
            stock: if into_stock { bundle_size } else { 0 },
            folders: 0,
        };
        let version = listing
            .filter(|&listing| listing != dest)
            .and_then(|listing| self.first_descendant_of(listing, MarketNode::Folder(dest)));
        if let Some(version) = version {
            if !from_paste && self.is_within(MarketNode::Item(item), version) {
                tally.items = 0;
            }
            let (folders, items) = self.descendants(version);
            tally = tally.plus(self.tally(&folders, &items));
            let no_copy = self.item(item).is_some_and(|item| !item.copy);
            if no_copy && !into_stock {
                tally.folders = tally.folders.saturating_add(1);
            }
        }
        tally.check_items_first()
    }

    /// Whether `folder` may be dropped into `dest`, a folder of the listing
    /// `listing` (`None` for the Marketplace Listings folder itself), with
    /// `bundle_size` siblings moving alongside it; with `check_items` every
    /// item it holds must be sellable too (the reference's
    /// `can_move_folder_to_marketplace`).
    pub(crate) fn can_move_folder(
        &self,
        listing: Option<InventoryFolderKey>,
        dest: InventoryFolderKey,
        folder: InventoryFolderKey,
        bundle_size: usize,
        check_items: bool,
        from_paste: bool,
    ) -> Result<(), Refusal> {
        let incoming_depth = self.folder_levels(folder);
        // One more when inserting below a listing, the listing folder itself
        // counting.
        let insertion_depth = listing.map_or(1, |listing| {
            self.path_length(listing, dest)
                .map_or(0, |length| length.saturating_add(1))
        });
        let version = (insertion_depth >= 2)
            .then(|| {
                listing
                    .and_then(|listing| self.first_descendant_of(listing, MarketNode::Folder(dest)))
            })
            .flatten();
        // The listing and its version folder do not count toward the limit.
        if incoming_depth
            .saturating_add(insertion_depth)
            .saturating_sub(2)
            > MAX_FOLDER_DEPTH
        {
            return Err(Refusal::FolderLevels);
        }
        let (folders, items) = self.descendants(folder);
        let mut dragged = self.tally(&folders, &items);
        // The reference assumes a bunch of folders moving in.
        dragged.folders = dragged.folders.saturating_add(bundle_size);
        let mut existing = Tally::default();
        if let Some(version) = version {
            if !from_paste && self.is_within(MarketNode::Folder(folder), version) {
                dragged = Tally::default();
            }
            let (version_folders, version_items) = self.descendants(version);
            existing = self.tally(&version_folders, &version_items);
        }
        existing.plus(dragged).check_folders_first()?;
        if check_items {
            for &item in &items {
                self.can_sell(item)?;
            }
        }
        Ok(())
    }

    /// Whether every item at every depth of `folder` is sellable (the
    /// reference's `has_correct_permissions_for_sale`), the first refusal if
    /// not.
    pub(crate) fn can_sell_all(&self, folder: InventoryFolderKey) -> Result<(), Refusal> {
        self.descendants(folder)
            .1
            .iter()
            .try_for_each(|&item| self.can_sell(item))
    }

    /// How many folder levels `folder` spans, itself included (the
    /// reference's `get_folder_levels`).
    pub(crate) fn folder_levels(&self, folder: InventoryFolderKey) -> usize {
        self.folder_levels_at(folder, 0)
    }

    /// [`Self::folder_levels`], `level` deep into its own recursion.
    fn folder_levels_at(&self, folder: InventoryFolderKey, level: usize) -> usize {
        if level >= MAX_WALK {
            return 1;
        }
        let deepest = self.folder(folder).map_or(0, |info| {
            info.children
                .iter()
                .map(|&child| self.folder_levels_at(child, level.saturating_add(1)))
                .max()
                .unwrap_or(0)
        });
        deepest.saturating_add(1)
    }

    /// How many folder steps lead from `ancestor` down to `descendant`, `None`
    /// when they are not related (the reference's `get_folder_path_length`).
    pub(crate) fn path_length(
        &self,
        ancestor: InventoryFolderKey,
        descendant: InventoryFolderKey,
    ) -> Option<usize> {
        let mut current = descendant;
        for steps in 0..=MAX_WALK {
            if current == ancestor {
                return Some(steps);
            }
            current = self.folder(current)?.parent?;
        }
        None
    }

    // -----------------------------------------------------------------------
    // Rearranging the snapshot (what the validation's planned moves do)
    // -----------------------------------------------------------------------

    /// Add a new, empty and loaded folder.
    pub(crate) fn add_folder(
        &mut self,
        folder: InventoryFolderKey,
        parent: InventoryFolderKey,
        folder_type: FolderType,
        name: &str,
    ) {
        self.folders.insert(
            folder,
            MarketFolder {
                parent: Some(parent),
                name: name.to_owned(),
                folder_type,
                loaded: true,
                children: Vec::new(),
                items: Vec::new(),
            },
        );
        if let Some(parent) = self.folders.get_mut(&parent) {
            parent.children.push(folder);
        }
    }

    /// Move an item into another folder.
    pub(crate) fn move_item(&mut self, item: InventoryKey, to: InventoryFolderKey) {
        let Some(from) = self.items.get(&item).map(|info| info.folder) else {
            return;
        };
        if let Some(from) = self.folders.get_mut(&from) {
            from.items.retain(|&held| held != item);
        }
        if let Some(to) = self.folders.get_mut(&to) {
            to.items.push(item);
        }
        if let Some(info) = self.items.get_mut(&item) {
            info.folder = to;
        }
    }

    /// Move a folder below another.
    pub(crate) fn move_folder(&mut self, folder: InventoryFolderKey, to: InventoryFolderKey) {
        let Some(from) = self.folders.get(&folder).and_then(|info| info.parent) else {
            return;
        };
        if let Some(from) = self.folders.get_mut(&from) {
            from.children.retain(|&held| held != folder);
        }
        if let Some(to) = self.folders.get_mut(&to) {
            to.children.push(folder);
        }
        if let Some(info) = self.folders.get_mut(&folder) {
            info.parent = Some(to);
        }
    }

    /// Take a folder and everything below it out of the snapshot.
    pub(crate) fn remove_folder(&mut self, folder: InventoryFolderKey) {
        let (folders, items) = self.descendants(folder);
        if let Some(parent) = self.folders.get(&folder).and_then(|info| info.parent)
            && let Some(parent) = self.folders.get_mut(&parent)
        {
            parent.children.retain(|&held| held != folder);
        }
        for item in items {
            self.items.remove(&item);
        }
        for below in folders {
            self.folders.remove(&below);
        }
        self.folders.remove(&folder);
    }
}

/// The three counts a listing's limits are checked against.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Tally {
    /// The items, a stock folder counting as one.
    items: usize,
    /// The stock items.
    stock: usize,
    /// The folders.
    folders: usize,
}

impl Tally {
    /// The two tallies added.
    const fn plus(self, other: Self) -> Self {
        Self {
            items: self.items.saturating_add(other.items),
            stock: self.stock.saturating_add(other.stock),
            folders: self.folders.saturating_add(other.folders),
        }
    }

    /// The limits in the order an item drop checks them: items, stock, folders.
    const fn check_items_first(self) -> Result<(), Refusal> {
        if self.items > MAX_ITEM_COUNT {
            Err(Refusal::TooManyObjects)
        } else if self.stock > MAX_STOCK_ITEM_COUNT {
            Err(Refusal::TooManyStockItems)
        } else if self.folders > MAX_FOLDER_COUNT {
            Err(Refusal::TooManyFolders)
        } else {
            Ok(())
        }
    }

    /// The limits in the order a folder drop checks them: folders, items,
    /// stock.
    const fn check_folders_first(self) -> Result<(), Refusal> {
        if self.folders > MAX_FOLDER_COUNT {
            Err(Refusal::TooManyFolders)
        } else if self.items > MAX_ITEM_COUNT {
            Err(Refusal::TooManyObjects)
        } else if self.stock > MAX_STOCK_ITEM_COUNT {
            Err(Refusal::TooManyStockItems)
        } else {
            Ok(())
        }
    }
}
