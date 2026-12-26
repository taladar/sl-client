//! Selling on the Marketplace: the Marketplace Listings folder and its
//! listings.
//!
//! The reference viewer keeps a merchant's listings in the **Marketplace
//! Listings** folder of the inventory: each folder directly in it is a
//! **listing folder**, which the Second Life Marketplace (SLM) service knows by
//! a listing id once it is created or associated; each folder in a listing
//! folder is a **version** of what the listing delivers, one of which is the
//! listing's active **version folder**; and a **stock folder** holds the no-copy
//! items sold one at a time, its item count the listing's stock. The service is
//! spoken to over the region's `DirectDelivery` capability
//! ([`sl_client_bevy::Command::MarketplaceListings`] and friends).
//!
//! This module is the reference's `LLMarketplaceData` and the marketplace half
//! of `llinventorybridge.cpp` / `llinventoryfunctions.cpp`, inside the main
//! inventory window:
//!
//! - `data` — what the service said about the listings, and the requests that
//!   change them;
//! - `tree` — the listing structure rules (depth, stock count, limits, what
//!   may be sold) over a snapshot of the inventory;
//! - `validate` — the listing check and fix-up;
//! - `moving` — moving or copying something into the listings;
//! - `ops` — carrying a plan of changes out against the grid in order;
//! - [`inbox`] — the Received Items folder and its fresh-item count.
//!
//! The systems here probe whether the agent is a merchant, fetch the listings
//! and keep the Listings folder's contents loaded, fold the service's replies
//! in, keep each listing consistent with its folders (the reference's
//! `update_marketplace_category`), draw a listing's state after its folder's
//! name, and answer the marketplace entries of the inventory's context menus,
//! the drops and pastes into or out of the listings, and the deletes of a
//! listed folder.

mod data;
pub mod inbox;
mod moving;
mod ops;
mod tree;
mod validate;

#[cfg(test)]
mod tests;

use std::collections::HashMap;

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use sl_client_bevy::{
    AgentKey, Command, FolderType, InventoryFolderKey, ItemInfo, ListingId, OwnerKey, SlCommand,
    SlEvent, SlGrantedCapabilities, SlIdentity, SlSessionEvent, Uuid,
};
use sl_viewer_notifications::{
    NotificationResponse, OkCancel, ShowNotification, TemplateRef, YesNoCancel,
};

use data::MarketEffect;
pub use data::MarketplaceData;
use moving::{can_drop, plan_folder, plan_item};
use ops::MarketOps;
use tree::{LinkTarget, MarketNode, MarketTree, Refusal, StockCount};
use validate::{Finding, FindingKind, Level, PlanStep, Validation, validate};

use crate::i18n::{TransArgs, Translator};
use crate::inventory::{InventoryModel, RowKey};
use crate::inventory_actions::{
    INVENTORY_MENU_ELEMENT, InventoryClipboard, InventoryMenuTarget, MenuTarget,
    PendingFolderCopies, WornAttachments, begin_marketplace_copy, is_worn,
};
use crate::settings::ViewerSettings;
use crate::ui_element::UiAction;
use sl_settings::SettingValue;

/// The settings section the marketplace's settings live in.
pub const MARKETPLACE_SECTION: &[&str] = &["marketplace"];

/// Whether the SLM API is logged and its debug entries offered (the
/// reference's `MarketplaceListingsLogging`, which adds Get (Refresh) Listing
/// to a listing folder's menu).
pub const SETTING_LISTINGS_LOGGING: &str = "MarketplaceListingsLogging";

/// The region capability the Marketplace service is reached through.
const CAP_DIRECT_DELIVERY: &str = "DirectDelivery";

/// The name the Marketplace Listings folder is made with (the reference's
/// `FT_MARKETPLACE_LISTINGS` default name).
const LISTINGS_FOLDER_NAME: &str = "Marketplace Listings";

/// The deepest a folder may sit for a New Folder in it (the reference's
/// `InventoryOutboxMaxFolderDepth` plus the listing and version folders).
const NEW_FOLDER_MAX_DEPTH: usize = tree::MAX_FOLDER_DEPTH.saturating_add(1);

/// Register the marketplace's settings, and the Received Items ones.
pub fn register_settings(settings: &mut ViewerSettings) {
    settings.register_in(
        MARKETPLACE_SECTION,
        SETTING_LISTINGS_LOGGING,
        SettingValue::Bool(false),
        "setting-desc-MarketplaceListingsLogging",
    );
    inbox::register_settings(settings);
}

// ---------------------------------------------------------------------------
// Menu conditions
// ---------------------------------------------------------------------------

/// A listing folder: the listing block of the folder menu shows.
pub(crate) const MARKET_LISTING: &str = "market-listing";
/// Create Listing applies: the listing folder is not a listing yet.
pub(crate) const MARKET_CAN_CREATE: &str = "market-can-create";
/// Associate Listing applies: as [`MARKET_CAN_CREATE`].
pub(crate) const MARKET_CAN_ASSOCIATE: &str = "market-can-associate";
/// Check for Errors applies: the listing is not waiting for the service.
pub(crate) const MARKET_CAN_CHECK: &str = "market-can-check";
/// List applies: a listing with a version folder, not listed.
pub(crate) const MARKET_CAN_LIST: &str = "market-can-list";
/// Unlist applies: a listed listing.
pub(crate) const MARKET_CAN_UNLIST: &str = "market-can-unlist";
/// Get (Refresh) Listing shows: [`SETTING_LISTINGS_LOGGING`] is on.
pub(crate) const MARKET_SHOW_GET: &str = "market-show-get";
/// Get (Refresh) Listing applies: the folder is a listing.
pub(crate) const MARKET_CAN_GET: &str = "market-can-get";
/// A folder of a listing the service knows: Activate / Deactivate show.
pub(crate) const MARKET_VERSION: &str = "market-version";
/// Activate applies: the folder is not the listing's version folder.
pub(crate) const MARKET_CAN_ACTIVATE: &str = "market-can-activate";
/// Deactivate applies: the folder is the version folder of an unlisted
/// listing.
pub(crate) const MARKET_CAN_DEACTIVATE: &str = "market-can-deactivate";
/// The row is inside a listing: Edit Listing shows.
pub(crate) const MARKET_INSIDE: &str = "market-inside";
/// Edit Listing applies: the listing is known, has a version folder and an
/// edit page.
pub(crate) const MARKET_CAN_EDIT: &str = "market-can-edit";
/// Copy / Move to Marketplace Listings show: a merchant's sellable row
/// outside the listings.
pub(crate) const MARKET_CAN_SEND: &str = "market-can-send";
/// Copy / Move to Marketplace Listings apply: the row passes the listing
/// limits.
pub(crate) const MARKET_CAN_SEND_NOW: &str = "market-can-send-now";

/// What the marketplace adds to a row's context-menu conditions.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct MarketConditions {
    /// The conditions the row gains.
    pub(crate) add: Vec<&'static str>,
    /// New Folder is refused: the version folder holds its most folders, or
    /// the row is too deep (the reference greys "New Folder").
    pub(crate) block_new_folder: bool,
}

/// Whether a folder's type is one of the inventory's protected system types,
/// which never go to the Marketplace (the reference's
/// `LLFolderType::lookupIsProtectedType`).
const fn is_protected_type(folder_type: FolderType) -> bool {
    !matches!(
        folder_type,
        FolderType::None
            | FolderType::Outfit
            | FolderType::MarketplaceStock
            | FolderType::MarketplaceVersion
            | FolderType::Other(_)
    )
}

/// Snapshot the listings for the rules, items read as worn the way the menus
/// read them, with `extra` folders (something about to move in) taken along.
pub(crate) fn snapshot(
    model: &InventoryModel,
    worn: &WornAttachments,
    extra: &[InventoryFolderKey],
) -> MarketTree {
    MarketTree::build(model, extra, &|item: &ItemInfo| {
        is_worn(item, model.worn_wearables(), model.cof_items(), &worn.items)
    })
}

/// Take a model item into a snapshot that does not hold it (an item outside
/// the listings).
fn take_item(
    tree: &mut MarketTree,
    model: &InventoryModel,
    worn: &WornAttachments,
    item: &ItemInfo,
) {
    if tree.item(item.item_id).is_none() {
        let worn_now = is_worn(item, model.worn_wearables(), model.cof_items(), &worn.items);
        tree.take_item(
            item.item_id,
            tree::MarketItem::from_info(item, worn_now, !model.is_library(item.folder_id)),
        );
    }
}

/// Whether the listing `node` belongs to waits for the service, or its
/// contents are not all fetched yet, which the reference shows as loading.
fn is_busy(tree: &MarketTree, data: &MarketplaceData, node: MarketNode) -> bool {
    if data.is_updating(tree, node) {
        return true;
    }
    tree.listing_containing(node)
        .is_some_and(|listing| !tree.fully_loaded(listing))
}

/// The marketplace conditions of one context-menu row (the reference's
/// `addMarketplaceContextMenuOptions`, and its "Marketplace Copy" / "Marketplace
/// Move" entries).
pub(crate) fn menu_conditions(
    key: RowKey,
    model: &InventoryModel,
    worn: &WornAttachments,
    data: &MarketplaceData,
    logging: bool,
) -> MarketConditions {
    let mut out = MarketConditions::default();
    let Some(root) = model.folder_by_type(FolderType::MarketplaceListings) else {
        return out;
    };
    let extra: Vec<InventoryFolderKey> = match key {
        RowKey::Folder(folder) if !model.is_within(folder, root) => vec![folder],
        RowKey::Folder(_) | RowKey::Item(_) => Vec::new(),
    };
    let mut tree = snapshot(model, worn, &extra);
    let node = match key {
        RowKey::Folder(folder) => MarketNode::Folder(folder),
        RowKey::Item(item) => {
            if let Some(info) = model.find_item(item) {
                take_item(&mut tree, model, worn, info);
            }
            MarketNode::Item(item)
        }
    };
    match tree.depth(node) {
        Some(depth) => inside_conditions(&tree, data, node, depth, logging, &mut out),
        None => outside_conditions(&tree, model, data, root, node, &mut out),
    }
    out
}

/// The conditions of a row inside the Marketplace Listings folder.
fn inside_conditions(
    tree: &MarketTree,
    data: &MarketplaceData,
    node: MarketNode,
    depth: usize,
    logging: bool,
    out: &mut MarketConditions,
) {
    let busy = is_busy(tree, data, node);
    if let (1, MarketNode::Folder(folder)) = (depth, node) {
        out.add.push(MARKET_LISTING);
        if logging {
            out.add.push(MARKET_SHOW_GET);
        }
        if !busy {
            out.add.push(MARKET_CAN_CHECK);
            if data.is_listed(folder) {
                out.add.push(MARKET_CAN_GET);
                if data.version_folder(folder).is_some() {
                    out.add.push(if data.activation_state(folder) {
                        MARKET_CAN_UNLIST
                    } else {
                        MARKET_CAN_LIST
                    });
                }
            } else {
                out.add.push(MARKET_CAN_CREATE);
                out.add.push(MARKET_CAN_ASSOCIATE);
            }
        }
    }
    if let (2, MarketNode::Folder(folder)) = (depth, node)
        && tree
            .parent(node)
            .is_some_and(|listing| data.is_listed(listing))
    {
        out.add.push(MARKET_VERSION);
        if !busy {
            if data.is_version_folder(folder) {
                if !data.activation_state(folder) {
                    out.add.push(MARKET_CAN_DEACTIVATE);
                }
            } else {
                out.add.push(MARKET_CAN_ACTIVATE);
            }
        }
    }
    if depth >= 1 {
        out.add.push(MARKET_INSIDE);
        let listing = tree.listing_of(node, depth);
        let editable = listing.is_some_and(|listing| {
            data.is_listed(listing) && data.version_folder(listing).is_some()
        }) && data.edit_url(tree, node).is_some();
        if editable {
            out.add.push(MARKET_CAN_EDIT);
        }
    }
    if depth >= 2
        && let MarketNode::Folder(_) = node
    {
        let version = tree
            .listing_of(node, depth)
            .and_then(|listing| tree.first_descendant_of(listing, node));
        let folders = version.map_or(0, |version| tree.descendants(version).0.len());
        if folders >= tree::MAX_FOLDER_COUNT || depth > NEW_FOLDER_MAX_DEPTH {
            out.block_new_folder = true;
        }
    }
}

/// The conditions of a row outside the Marketplace Listings folder: Copy /
/// Move to Marketplace Listings, for a merchant (the reference's
/// `canListOnMarketplace` and `canListOnMarketplaceNow`).
fn outside_conditions(
    tree: &MarketTree,
    model: &InventoryModel,
    data: &MarketplaceData,
    root: InventoryFolderKey,
    node: MarketNode,
    out: &mut MarketConditions,
) {
    if !data.is_merchant() {
        return;
    }
    let inbox = model.folder_by_type(FolderType::Inbox);
    let (listable, now) = match node {
        MarketNode::Folder(folder) => {
            let Some(info) = tree.folder(folder) else {
                return;
            };
            let in_inbox = inbox.is_some_and(|inbox| model.is_within(folder, inbox));
            let listable =
                !is_protected_type(info.folder_type) && !model.is_library(folder) && !in_inbox;
            let now = tree.fully_loaded(folder)
                && tree
                    .can_move_folder(None, root, folder, 0, false, false)
                    .is_ok();
            (listable, now)
        }
        MarketNode::Item(item) => {
            let Some(facts) = tree.item(item) else {
                return;
            };
            let in_inbox = inbox.is_some_and(|inbox| model.is_within(facts.folder, inbox));
            let listable = facts.in_agent_inventory
                && facts.transfer
                && facts.asset_type != sl_client_bevy::AssetType::CallingCard
                && !in_inbox;
            let now = tree.can_move_item(None, root, item, 0, false).is_ok();
            (listable, now)
        }
    };
    if listable {
        out.add.push(MARKET_CAN_SEND);
        if now {
            out.add.push(MARKET_CAN_SEND_NOW);
        }
    }
}

/// The marketplace facts a context menu's conditions read, as one
/// [`SystemParam`].
#[derive(Debug, SystemParam)]
pub(crate) struct MarketMenuFacts<'w> {
    /// The listings; absent in an app without the marketplace (a UI
    /// specimen), where no marketplace entry applies.
    pub(crate) data: Option<Res<'w, MarketplaceData>>,
    /// The settings, for [`SETTING_LISTINGS_LOGGING`].
    pub(crate) settings: Option<Res<'w, ViewerSettings>>,
}

impl MarketMenuFacts<'_> {
    /// Whether the SLM debug entries are offered.
    pub(crate) fn logging(&self) -> bool {
        self.settings.as_deref().is_some_and(|settings| {
            settings
                .store()
                .get_bool(SETTING_LISTINGS_LOGGING)
                .unwrap_or(false)
        })
    }
}

// ---------------------------------------------------------------------------
// Row decorations
// ---------------------------------------------------------------------------

/// What a folder row of the listings draws after its name (the reference's
/// `LLMarketplaceFolderBridge::getLabelSuffix`), and whether it is bold.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MarketLabel {
    /// A listing folder the service knows: its listing id.
    pub listing: Option<ListingId>,
    /// The listing is listed (drawn bold, and `(listed)` on a listing folder).
    pub listed: bool,
    /// The folder is its listing's active version folder: `(active)`.
    pub active_version: bool,
    /// The stock, when there is a limit to speak of.
    pub stock: Option<StockLabel>,
    /// The listing waits for the service: `(updating...)`.
    pub updating: bool,
}

/// A folder's stock as drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StockLabel {
    /// No stock left: `(out of stock)`.
    OutOfStock,
    /// A stock folder's count: `(stock=N)`, `None` while being counted.
    Stock(Option<u32>),
    /// The most of the listing a folder can deliver: `(max=N)`, `None` while
    /// being counted.
    Max(Option<u32>),
}

impl MarketLabel {
    /// The suffix text: the reference's English strings, as every other row
    /// decoration is drawn.
    #[must_use]
    pub fn text(self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some(listing) = self.listing {
            parts.push(format!("({})", listing.0));
            if self.listed {
                parts.push("(listed)".to_owned());
            }
        } else if self.active_version {
            parts.push("(active)".to_owned());
        }
        match self.stock {
            Some(StockLabel::OutOfStock) => parts.push("(out of stock)".to_owned()),
            Some(StockLabel::Stock(count)) => parts.push(match count {
                Some(count) => format!("(stock={count})"),
                None => "(stock=updating...)".to_owned(),
            }),
            Some(StockLabel::Max(count)) => parts.push(match count {
                Some(count) => format!("(max={count})"),
                None => "(max=updating...)".to_owned(),
            }),
            None => {}
        }
        if self.updating {
            parts.push("(updating...)".to_owned());
        }
        parts.join(" ")
    }

    /// Whether the folder's label is bold: its listing is listed (the
    /// reference's `getLabelStyle`).
    #[must_use]
    pub const fn bold(self) -> bool {
        self.listed
    }
}

/// The label of every folder of the listings.
pub(crate) fn folder_labels(
    tree: &MarketTree,
    data: &MarketplaceData,
) -> HashMap<InventoryFolderKey, MarketLabel> {
    let mut labels = HashMap::new();
    let Some(root) = tree.root else {
        return labels;
    };
    let (folders, _items) = tree.descendants(root);
    for folder in folders {
        let node = MarketNode::Folder(folder);
        let listed_folder = data.is_listed(folder);
        let active = data.activation_state(folder);
        let count = tree.stock_count(folder, false, data);
        let is_stock = tree.folder_type(folder) == FolderType::MarketplaceStock;
        let stock = match count {
            StockCount::Count(0) => Some(StockLabel::OutOfStock),
            StockCount::Infinite => None,
            StockCount::Count(count) if is_stock => Some(StockLabel::Stock(Some(count))),
            StockCount::Count(count) => Some(StockLabel::Max(Some(count))),
            StockCount::NotEvaluated if is_stock => Some(StockLabel::Stock(None)),
            StockCount::NotEvaluated => Some(StockLabel::Max(None)),
        };
        let label = MarketLabel {
            listing: data.listing_id(folder),
            listed: active && (listed_folder || data.is_version_folder(folder)),
            active_version: !listed_folder && data.is_version_folder(folder),
            stock,
            updating: data.is_updating(tree, node),
        };
        if label != MarketLabel::default() {
            labels.insert(folder, label);
        }
    }
    labels
}

/// Publish the listings' folder labels into the model the rows are built
/// from, when they changed.
fn publish_labels(
    data: Res<MarketplaceData>,
    worn: Res<WornAttachments>,
    mut model: ResMut<InventoryModel>,
) {
    if !data.is_changed() && !model.is_changed() {
        return;
    }
    let tree = snapshot(&model, &worn, &[]);
    let labels = folder_labels(&tree, &data);
    if model.bypass_change_detection().market_labels() != &labels {
        model.set_market_labels(labels);
    }
}

// ---------------------------------------------------------------------------
// The service
// ---------------------------------------------------------------------------

/// Ask whether the agent is a merchant once the region offers the service
/// (the reference probes at login, on Second Life only: OpenSim grants no
/// `DirectDelivery`).
fn probe_merchant(
    caps: Option<Res<SlGrantedCapabilities>>,
    mut data: ResMut<MarketplaceData>,
    mut commands: MessageWriter<SlCommand>,
) {
    if caps.is_some_and(|caps| caps.grants(CAP_DIRECT_DELIVERY))
        && let Some(command) = data.probe_merchant()
    {
        commands.write(SlCommand(command));
    }
}

/// The writers and stashes the reply handling and the plan executor share.
#[derive(SystemParam)]
struct MarketOut<'w> {
    /// The listings.
    data: ResMut<'w, MarketplaceData>,
    /// The plans being carried out.
    ops: ResMut<'w, MarketOps>,
    /// The notifications raised.
    show: MessageWriter<'w, ShowNotification>,
    /// The commands sent.
    commands: MessageWriter<'w, SlCommand>,
}

/// Fold the service's replies, the server's `SLM_UPDATE_FOLDER` alerts and the
/// folder creations a plan waits for into the marketplace state.
fn apply_marketplace_events(
    mut events: MessageReader<SlEvent>,
    model: Res<InventoryModel>,
    worn: Res<WornAttachments>,
    mut out: MarketOut,
) {
    for event in events.read() {
        match &event.0 {
            SlSessionEvent::InventoryFolderCreated { requested, folder } => {
                let _waited = out.ops.folder_created(*requested, folder.folder_id);
            }
            SlSessionEvent::AlertMessage { alert_info, .. } => {
                for info in alert_info {
                    if info.message == SLM_UPDATE_FOLDER {
                        let parameters = info.parameters();
                        slm_update_folder(&parameters, &mut out);
                    }
                }
            }
            _other => {}
        }
        let effects = out.data.apply(&event.0);
        for effect in effects {
            match effect {
                MarketEffect::Notify { template, args } => {
                    let mut request = ShowNotification::new(template);
                    for (key, value) in args {
                        request = request.arg(key, value);
                    }
                    out.show.write(request);
                }
                MarketEffect::MerchantKnown => {
                    if out.data.is_merchant() {
                        merchant_known(&model, &mut out);
                    }
                }
                MarketEffect::Refetch(listing_id) => {
                    let command = out.data.read_listing(listing_id);
                    out.commands.write(SlCommand(command));
                }
                MarketEffect::RecountStock(folder) => {
                    let tree = snapshot(&model, &worn, &[]);
                    let count = tree.stock_count(folder, false, &out.data);
                    if let Some(command) = out.data.update_count_on_hand(folder, count) {
                        out.commands.write(SlCommand(command));
                    }
                }
            }
        }
    }
}

/// The server's marketplace alert key (`SLM_UPDATE_FOLDER`), which the
/// notices host leaves to this module.
pub const SLM_UPDATE_FOLDER: &str = "SLM_UPDATE_FOLDER";

/// A `SLM_UPDATE_FOLDER` alert: the service changed a listing behind the
/// viewer's back. A deleted listing is forgotten; any other is asked for
/// again, and only a listing that cannot be asked for (no id) raises the
/// alert's own notification (the reference's `attempt_standard_notification`).
fn slm_update_folder(parameters: &[(String, String)], out: &mut MarketOut) {
    let value = |key: &str| {
        parameters
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    };
    let listing_id = value("listing_id")
        .and_then(|id| id.trim().parse::<u32>().ok())
        .filter(|&id| id > 0)
        .map(ListingId);
    match (value("state"), listing_id) {
        (Some("deleted"), Some(listing_id)) => out.data.delete_listing_id(listing_id),
        (_state, Some(listing_id)) => {
            let command = out.data.read_listing(listing_id);
            out.commands.write(SlCommand(command));
        }
        (_state, None) => {
            let mut request = ShowNotification::new(SLM_UPDATE_FOLDER);
            for (key, value) in parameters {
                request = request.arg(key.clone(), value.clone());
            }
            out.show.write(request);
        }
    }
}

/// The agent is a merchant: ask for the listings, or make the Marketplace
/// Listings folder a merchant without one needs (the reference's
/// `findCategoryUUIDForType(FT_MARKETPLACE_LISTINGS, create)`).
fn merchant_known(model: &InventoryModel, out: &mut MarketOut) {
    let root = model.folder_by_type(FolderType::MarketplaceListings);
    if root.is_none()
        && let Some(agent_root) = model.agent_root()
    {
        out.commands
            .write(SlCommand(Command::CreateInventoryFolder {
                folder_id: InventoryFolderKey::from(Uuid::new_v4()),
                parent_id: agent_root,
                folder_type: FolderType::MarketplaceListings,
                name: LISTINGS_FOLDER_NAME.to_owned(),
            }));
        out.commands
            .write(SlCommand(Command::QueryInventoryFolders));
    }
    if let Some(command) = out.data.fetch_listings(root) {
        out.commands.write(SlCommand(command));
    }
}

/// Keep every folder of a merchant's Marketplace Listings folder fetched: a
/// listing's stock and its checks read every level of it (the reference
/// fetches the whole folder when the marketplace initialises).
fn keep_listings_fetched(
    data: Res<MarketplaceData>,
    mut model: ResMut<InventoryModel>,
    mut commands: MessageWriter<SlCommand>,
) {
    if !data.is_merchant() || (!model.is_changed() && !data.is_changed()) {
        return;
    }
    let Some(root) = model.folder_by_type(FolderType::MarketplaceListings) else {
        return;
    };
    let wanted: Vec<InventoryFolderKey> = model
        .subtree_folders(root)
        .into_iter()
        .filter(|&folder| model.needs_fetch(folder))
        .collect();
    for folder in wanted {
        crate::inventory::request_folder(&mut model, folder, &mut commands);
    }
}

/// The listings against their folders, the reference's
/// `update_marketplace_category`: a listing folder moved out of the listings
/// is archived, a version folder moved out of its listing is unset, a listed
/// listing whose version folder emptied is unlisted, and a stock count that
/// changed is sent. Waits while a plan is being carried out, so a listing is
/// not judged half rearranged.
fn enforce_consistency(model: Res<InventoryModel>, worn: Res<WornAttachments>, mut out: MarketOut) {
    if !model.is_changed() && !out.data.is_changed() {
        return;
    }
    if !out.data.is_merchant() || !out.ops.is_idle() {
        return;
    }
    let tree = snapshot(&model, &worn, &[]);
    let (commands, notices) = consistency_commands(&tree, &model, &mut out.data);
    for command in commands {
        out.commands.write(SlCommand(command));
    }
    for notice in notices {
        out.show.write(ShowNotification::new(notice));
    }
}

/// The commands [`enforce_consistency`] sends for one snapshot, and the
/// notifications it raises.
pub(crate) fn consistency_commands(
    tree: &MarketTree,
    model: &InventoryModel,
    data: &mut MarketplaceData,
) -> (Vec<Command>, Vec<&'static str>) {
    let mut commands = Vec::new();
    let mut notices = Vec::new();
    if tree.root.is_none() {
        return (commands, notices);
    }
    for listing in data.listing_folders() {
        let node = MarketNode::Folder(listing);
        if data.is_updating(tree, node) {
            continue;
        }
        // A listing folder that left the listings (or the inventory).
        if model.folder_info(listing).is_some() && tree.depth(node) != Some(1) {
            commands.extend(data.clear_listing(listing));
            continue;
        }
        if !tree.fully_loaded(listing) {
            continue;
        }
        // A version folder that left its listing.
        if let Some(version) = data.version_folder(listing)
            && tree.parent(MarketNode::Folder(version)) != Some(listing)
        {
            commands.extend(data.set_version_folder(listing, None, StockCount::Infinite));
            continue;
        }
        // A listed listing whose version folder has nothing left to deliver.
        if let Some(version) = data.version_folder(listing)
            && data.activation_state(listing)
            && tree.count_descendant_items(version) == 0
        {
            notices.push("AlertMerchantVersionFolderEmpty");
            commands.extend(data.activate_listing(listing, false, StockCount::Count(0)));
            continue;
        }
        let count = tree.stock_count(listing, false, data);
        commands.extend(data.update_count_on_hand(listing, count));
    }
    (commands, notices)
}

// ---------------------------------------------------------------------------
// Carrying plans out
// ---------------------------------------------------------------------------

/// Carry out the queued plan steps, as far as the grid has made the folders
/// they need.
fn dispatch_market_ops(
    model: Res<InventoryModel>,
    identity: Res<SlIdentity>,
    time: Res<Time<Real>>,
    mut folder_copies: ResMut<PendingFolderCopies>,
    mut out: MarketOut,
) {
    if out.ops.tick(time.delta()) {
        out.show.write(
            ShowNotification::new("ViewerRequestNoReply")
                .arg("REQUEST", "Marketplace Listings folder creation"),
        );
    }
    let trash = model.folder_by_type(FolderType::Trash);
    while let Some(step) = out.ops.next() {
        let commands = step_commands(
            step,
            &model,
            trash,
            identity.agent_id,
            &mut folder_copies,
            &mut out.data,
        );
        for command in commands {
            out.commands.write(SlCommand(command));
        }
    }
}

/// The commands that carry out one plan step.
fn step_commands(
    step: PlanStep,
    model: &InventoryModel,
    trash: Option<InventoryFolderKey>,
    own_agent: Option<AgentKey>,
    folder_copies: &mut PendingFolderCopies,
    data: &mut MarketplaceData,
) -> Vec<Command> {
    match step {
        PlanStep::CreateFolder {
            folder,
            parent,
            folder_type,
            name,
        } => vec![
            Command::CreateInventoryFolder {
                folder_id: folder,
                parent_id: parent,
                folder_type,
                name,
            },
            Command::QueryInventoryFolders,
        ],
        PlanStep::MoveItem { item, to } => {
            let mut out = vec![Command::MoveInventoryItem {
                item_id: item,
                folder_id: to,
                new_name: String::new(),
            }];
            if let Some(info) = model.find_item(item) {
                out.push(crate::inventory::folder_page_query(info.folder_id));
            }
            out.push(crate::inventory::folder_page_query(to));
            out
        }
        PlanStep::CopyItem { item, to } => {
            let owner = model
                .find_item(item)
                .and_then(|info| match info.owner {
                    OwnerKey::Agent(agent) => Some(agent),
                    _other => None,
                })
                .or(own_agent)
                .unwrap_or_else(|| AgentKey::from(Uuid::nil()));
            vec![
                Command::CopyInventoryItem {
                    old_agent_id: owner,
                    old_item_id: item,
                    new_folder_id: to,
                    new_name: String::new(),
                },
                crate::inventory::folder_page_query(to),
            ]
        }
        PlanStep::MoveFolder { folder, to } => vec![
            Command::MoveInventoryFolder {
                folder_id: folder,
                parent_id: to,
            },
            Command::QueryInventoryFolders,
        ],
        PlanStep::CopyFolder {
            folder,
            to,
            move_no_copy,
        } => {
            let name = model
                .folder_info(folder)
                .map_or_else(String::new, |info| info.name.clone());
            vec![
                begin_marketplace_copy(folder, &name, to, own_agent, move_no_copy, folder_copies),
                Command::QueryInventoryFolders,
            ]
        }
        PlanStep::TrashFolder(folder) => trash
            .map(|trash| {
                vec![
                    Command::MoveInventoryFolder {
                        folder_id: folder,
                        parent_id: trash,
                    },
                    Command::QueryInventoryFolders,
                ]
            })
            .unwrap_or_default(),
        PlanStep::CreateListing {
            folder,
            name,
            version,
            count,
        } => data
            .create_listing(folder, &name, version, count)
            .into_iter()
            .collect(),
        PlanStep::ActivateListing {
            listing,
            activate,
            count,
        } => data
            .activate_listing(listing, activate, count)
            .into_iter()
            .collect(),
        PlanStep::SetVersionFolder {
            listing,
            version,
            count,
        } => data
            .set_version_folder(listing, version, count)
            .into_iter()
            .collect(),
    }
}

/// Mint the key a planned folder is asked for under.
fn mint_folder_key() -> InventoryFolderKey {
    InventoryFolderKey::from(Uuid::new_v4())
}

// ---------------------------------------------------------------------------
// Reports
// ---------------------------------------------------------------------------

/// A refusal's text.
pub(crate) fn refusal_text(refusal: Refusal, tr: &Translator) -> String {
    match refusal.amount() {
        Some(amount) => tr.format(
            refusal.message_key(),
            &TransArgs::new().int("amount", i64::try_from(amount).unwrap_or(i64::MAX)),
        ),
        None => tr.get(refusal.message_key()),
    }
}

/// One finding as the reference's validation window prints it: indented, the
/// name, then what it says.
pub(crate) fn finding_text(finding: &Finding, tr: &Translator) -> String {
    let indent = "    ".repeat(finding.indent);
    let said = match finding.kind {
        FindingKind::Refused(refusal) => tr.format(
            finding.kind.message_key(),
            &TransArgs::new().text("reason", &refusal_text(refusal, tr)),
        ),
        FindingKind::StockMisplaced { .. }
        | FindingKind::Fine
        | FindingKind::EmptyVersion
        | FindingKind::EmptyStock
        | FindingKind::EmptyFolder
        | FindingKind::CreatedStock
        | FindingKind::CreatedVersion
        | FindingKind::Moved
        | FindingKind::Removed
        | FindingKind::MixedStock
        | FindingKind::SubfolderInStock
        | FindingKind::StockItem
        | FindingKind::UnwrappedItem => tr.get(finding.kind.message_key()),
    };
    format!("{indent}{}{said}", finding.name)
}

/// The whole report, or the reference's "no errors" line when nothing but the
/// folder names was found.
pub(crate) fn report_text(validation: &Validation, tr: &Translator) -> String {
    if !validation.has_problems() {
        return tr.get("marketplace-validation-no-errors");
    }
    validation
        .findings
        .iter()
        .map(|finding| finding_text(finding, tr))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The first error of a validation, its indent taken off, as a failed List or
/// Create Listing names it (the reference's `gatherMessage`).
pub(crate) fn first_error(validation: &Validation, tr: &Translator) -> String {
    validation
        .findings
        .iter()
        .find(|finding| finding.level == Level::Error)
        .map(|finding| finding_text(finding, tr).trim_start().to_owned())
        .unwrap_or_default()
}

/// The `[ERROR_CODE]` of a refused move into the listings.
fn paste_error(refusal: Refusal, tr: &Translator) -> String {
    tr.format(
        "marketplace-error-prefixed",
        &TransArgs::new().text("error", &refusal_text(refusal, tr)),
    )
}

// ---------------------------------------------------------------------------
// The menu entries, drops, pastes and deletes
// ---------------------------------------------------------------------------

/// The viewer-original notification asking for the listing id an Associate
/// Listing associates with (the reference's Associate Listing window).
const ASSOCIATE_LISTING: TemplateRef<OkCancel> = TemplateRef::new("MarketplaceAssociateListing");
/// The viewer-original notification holding a Check for Errors report (the
/// reference's Marketplace Validation window).
const VALIDATION_REPORT: &str = "MarketplaceValidationReport";
/// Confirms unlisting a listed listing.
const CONFIRM_UNLIST: TemplateRef<OkCancel> = TemplateRef::new("ConfirmMerchantUnlist");
/// Confirms changing the contents of a listed listing.
const CONFIRM_ACTIVE_CHANGE: TemplateRef<OkCancel> =
    TemplateRef::new("ConfirmMerchantActiveChange");
/// Confirms moving inventory into the listings.
const CONFIRM_MOVE_INVENTORY: TemplateRef<OkCancel> =
    TemplateRef::new("ConfirmMerchantMoveInventory");
/// Confirms moving or deleting a listing folder.
const CONFIRM_CUT_OR_DELETE: TemplateRef<OkCancel> = TemplateRef::new("ConfirmListingCutOrDelete");
/// Confirms moving a version folder out of its place.
const CONFIRM_CLEAR_VERSION: TemplateRef<OkCancel> =
    TemplateRef::new("ConfirmMerchantClearVersion");
/// Asks whether copying a folder holding no-copy items moves those.
const CONFIRM_COPY: TemplateRef<YesNoCancel> = TemplateRef::new("ConfirmCopyToMarketplace");

/// A drop or a paste that involves the listings, handed over by the
/// inventory's drag and paste paths.
#[derive(Message, Debug, Clone)]
pub(crate) struct MarketplaceDrop {
    /// What moves.
    pub(crate) sources: Vec<MenuTarget>,
    /// Where to.
    pub(crate) dest: InventoryFolderKey,
    /// Copy rather than move (a paste of a copied row).
    pub(crate) copy: bool,
    /// A paste rather than a drag (the reference's `from_paste`, which counts
    /// a row already in the version folder again).
    pub(crate) from_paste: bool,
}

/// Whether moving `sources` into `dest` touches the listings, so it is the
/// marketplace's to carry out.
pub(crate) fn drop_involves_listings(
    model: &InventoryModel,
    sources: &[MenuTarget],
    dest: InventoryFolderKey,
) -> bool {
    let Some(root) = model.folder_by_type(FolderType::MarketplaceListings) else {
        return false;
    };
    model.is_within(dest, root)
        || sources.iter().any(|source| match source {
            MenuTarget::Folder(folder) => model.is_within(folder.folder_id, root),
            MenuTarget::Item(item) => model.is_within(item.folder_id, root),
        })
}

/// Whether `dest` is the Marketplace Listings folder or inside it.
pub(crate) fn dest_in_listings(model: &InventoryModel, dest: InventoryFolderKey) -> bool {
    model
        .folder_by_type(FolderType::MarketplaceListings)
        .is_some_and(|root| model.is_within(dest, root))
}

/// Whether deleting `targets` deletes a listing, or something of a listed one.
pub(crate) fn delete_involves_listings(
    model: &InventoryModel,
    worn: &WornAttachments,
    data: &MarketplaceData,
    targets: &[MenuTarget],
) -> bool {
    delete_confirmation(&snapshot(model, worn, &[]), data, targets).is_some()
}

/// What a confirmation is about to let through.
#[derive(Debug, Clone)]
enum Confirmed {
    /// A drop or a paste.
    Drop(MarketplaceDrop),
    /// A delete.
    Delete(Vec<MenuTarget>),
    /// An association replacing a listed listing's.
    Associate {
        /// The folder associated.
        folder: InventoryFolderKey,
        /// The listing id.
        listing_id: ListingId,
    },
    /// Copying folders that hold no-copy items to the listings.
    CopyFolders(Vec<InventoryFolderKey>),
}

/// The confirmation a marketplace action waits for.
#[derive(Resource, Debug, Default)]
struct PendingMarketConfirm {
    /// The template asked, and what its OK lets through.
    confirm: Option<(&'static str, Confirmed)>,
    /// The listing folder an Associate Listing prompt is for.
    associate: Option<InventoryFolderKey>,
}

/// The confirmation a move of `node` into (or out of, `into` unset) the
/// listings needs, the reference's `LLFolderBridge::dragItemIntoFolder` /
/// `dragCategoryIntoFolder` and `LLInvFVBridge::callback_*` choices.
fn move_confirmation(
    tree: &MarketTree,
    data: &MarketplaceData,
    node: MarketNode,
    dest: InventoryFolderKey,
    from_paste: bool,
) -> Option<&'static str> {
    let from_listings = tree.depth(node).is_some();
    let into_listings = tree.depth(MarketNode::Folder(dest)).is_some();
    let active_source = from_listings && in_active_listing(tree, data, node);
    let into_active = into_listings && data.is_in_active_folder(tree, MarketNode::Folder(dest));
    if from_paste {
        // A paste asks only when it changes a listed listing, and not when
        // it lands right under the listing folder (`pasteFromClipboard`).
        let under_listing = data.is_listed(dest);
        return (active_source || (into_active && !under_listing))
            .then(|| CONFIRM_ACTIVE_CHANGE.name());
    }
    match node {
        MarketNode::Folder(folder) => {
            if active_source {
                return Some(
                    if data.is_listed(folder) || data.is_version_folder(folder) {
                        CONFIRM_UNLIST.name()
                    } else {
                        CONFIRM_ACTIVE_CHANGE.name()
                    },
                );
            }
            if from_listings && data.is_version_folder(folder) {
                return Some(CONFIRM_CLEAR_VERSION.name());
            }
            if into_active {
                return Some(CONFIRM_ACTIVE_CHANGE.name());
            }
            if from_listings && data.is_listed(folder) {
                return Some(CONFIRM_CUT_OR_DELETE.name());
            }
        }
        MarketNode::Item(_) => {
            if active_source || into_active {
                return Some(CONFIRM_ACTIVE_CHANGE.name());
            }
        }
    }
    (into_listings && !from_listings).then(|| CONFIRM_MOVE_INVENTORY.name())
}

/// Whether `node` is in a listed listing's version folder, or is a listed
/// listing (the reference's `isInActiveFolder || isListedAndActive`).
fn in_active_listing(tree: &MarketTree, data: &MarketplaceData, node: MarketNode) -> bool {
    data.is_in_active_folder(tree, node)
        || matches!(node, MarketNode::Folder(folder) if data.is_listed_and_active(folder))
}

/// The confirmation a delete needs, read off the first selected row inside
/// the listings (the reference's `LLInventoryAction::doToSelected`): a listed
/// listing, or its version folder, going unlists it
/// (`ConfirmMerchantUnlist`); anything else of a listed listing changes it
/// (`ConfirmMerchantActiveChange`); an unlisted listing going archives it
/// (`ConfirmListingCutOrDelete`).
fn delete_confirmation(
    tree: &MarketTree,
    data: &MarketplaceData,
    targets: &[MenuTarget],
) -> Option<&'static str> {
    let node = targets
        .iter()
        .map(|target| match target {
            MenuTarget::Folder(folder) => MarketNode::Folder(folder.folder_id),
            MenuTarget::Item(item) => MarketNode::Item(item.item_id),
        })
        .find(|&node| tree.depth(node).is_some())?;
    let folder = match node {
        MarketNode::Folder(folder) => Some(folder),
        MarketNode::Item(_) => None,
    };
    if in_active_listing(tree, data, node) {
        let unlists =
            folder.is_some_and(|folder| data.is_listed(folder) || data.is_version_folder(folder));
        return Some(if unlists {
            CONFIRM_UNLIST.name()
        } else {
            CONFIRM_ACTIVE_CHANGE.name()
        });
    }
    folder
        .filter(|&folder| data.is_listed(folder))
        .map(|_folder| CONFIRM_CUT_OR_DELETE.name())
}

/// The state every marketplace action reads and writes, as one
/// [`SystemParam`].
#[derive(SystemParam)]
struct MarketActionCx<'w> {
    /// The inventory.
    model: Res<'w, InventoryModel>,
    /// The worn attachments, for what may be sold.
    worn: Res<'w, WornAttachments>,
    /// The menu's rows.
    target: Res<'w, InventoryMenuTarget>,
    /// The clipboard a paste reads.
    clipboard: ResMut<'w, InventoryClipboard>,
    /// What waits for an answer.
    pending: ResMut<'w, PendingMarketConfirm>,
    /// The listings, the plans, the notifications and the commands.
    out: MarketOut<'w>,
    /// Edit Listing's page.
    browser: MessageWriter<'w, crate::intents::OpenWebBrowser>,
}

/// Answer the marketplace entries of the inventory's context menus, and the
/// paste and delete entries where they involve the listings.
fn handle_marketplace_menu_actions(
    mut actions: MessageReader<UiAction>,
    tr: Translator,
    mut cx: MarketActionCx,
) {
    for action in actions.read() {
        if action.element != INVENTORY_MENU_ELEMENT {
            continue;
        }
        let targets = cx.target.targets.clone();
        let Some(first) = targets.first().cloned() else {
            continue;
        };
        let folder = match &first {
            MenuTarget::Folder(folder) => Some(folder.folder_id),
            MenuTarget::Item(_) => None,
        };
        match (action.action, folder) {
            ("marketplace-create-listing", Some(folder)) => create_listing(folder, &tr, &mut cx),
            ("marketplace-associate-listing", Some(folder)) => {
                cx.pending.associate = Some(folder);
                cx.out
                    .show
                    .write(ShowNotification::new(ASSOCIATE_LISTING.name()));
            }
            ("marketplace-get-listing", Some(folder)) => {
                if let Some(listing_id) = cx.out.data.listing_id(folder) {
                    let command = cx.out.data.read_listing(listing_id);
                    cx.out.commands.write(SlCommand(command));
                }
            }
            ("marketplace-check-listing", Some(folder)) => {
                let mut tree = snapshot(&cx.model, &cx.worn, &[]);
                let validation = validate(&mut tree, folder, false, &mut mint_folder_key);
                cx.out.show.write(
                    ShowNotification::new(VALIDATION_REPORT)
                        .with_body(report_text(&validation, &tr)),
                );
            }
            ("marketplace-list", Some(folder)) => list_listing(folder, &tr, &mut cx),
            ("marketplace-unlist", Some(folder)) => {
                let tree = snapshot(&cx.model, &cx.worn, &[]);
                let count = tree.stock_count(folder, false, &cx.out.data);
                cx.out.ops.enqueue([PlanStep::ActivateListing {
                    listing: folder,
                    activate: false,
                    count,
                }]);
            }
            ("marketplace-activate", Some(folder)) => activate_version(folder, &tr, &mut cx),
            ("marketplace-deactivate", Some(folder)) => {
                if let Some(listing) = cx.model.folder_info(folder).and_then(|info| info.parent_id)
                {
                    cx.out.ops.enqueue([PlanStep::SetVersionFolder {
                        listing,
                        version: None,
                        count: StockCount::Infinite,
                    }]);
                }
            }
            ("marketplace-edit-listing", _folder) => {
                let tree = snapshot(&cx.model, &cx.worn, &[]);
                let node = match &first {
                    MenuTarget::Folder(folder) => MarketNode::Folder(folder.folder_id),
                    MenuTarget::Item(item) => MarketNode::Item(item.item_id),
                };
                if let Some(url) = cx.out.data.edit_url(&tree, node) {
                    cx.browser
                        .write(crate::intents::OpenWebBrowser::new_window(Some(
                            url.to_owned(),
                        )));
                }
            }
            ("marketplace-copy", _folder) => send_to_listings(&targets, true, &tr, &mut cx),
            ("marketplace-move", _folder) => send_to_listings(&targets, false, &tr, &mut cx),
            ("paste", _folder) => paste_into(&first, &tr, &mut cx),
            ("paste-link", _folder) => {
                let dest = match &first {
                    MenuTarget::Folder(folder) => folder.folder_id,
                    MenuTarget::Item(item) => item.folder_id,
                };
                if cx.clipboard.entry.is_some() && dest_in_listings(&cx.model, dest) {
                    cx.out.show.write(
                        ShowNotification::new("MerchantPasteFailed")
                            .arg("ERROR_CODE", paste_error(Refusal::Linked, &tr)),
                    );
                }
            }
            ("delete", _folder) => {
                let tree = snapshot(&cx.model, &cx.worn, &[]);
                if let Some(template) = delete_confirmation(&tree, &cx.out.data, &targets) {
                    cx.pending.confirm = Some((template, Confirmed::Delete(targets.clone())));
                    cx.out.show.write(ShowNotification::new(template));
                }
            }
            _other => {}
        }
    }
}

/// Create Listing (the reference's `marketplace_create_listing`): a listing
/// that checks out is created as it is; one that does not is fixed first, and
/// created after the fix (`MerchantForceValidateListing`) if the fix makes it
/// check out, refused (`MerchantListingFailed`) if not.
fn create_listing(folder: InventoryFolderKey, tr: &Translator, cx: &mut MarketActionCx) {
    let mut tree = snapshot(&cx.model, &cx.worn, &[]);
    let checked = validate(&mut tree.clone(), folder, false, &mut mint_folder_key);
    let mut plan = Vec::new();
    if !checked.ok {
        let fixed = validate(&mut tree, folder, true, &mut mint_folder_key);
        if !fixed.ok {
            cx.out.show.write(
                ShowNotification::new("MerchantListingFailed")
                    .arg("ERROR_CODE", first_error(&fixed, tr)),
            );
            return;
        }
        if fixed.stock_split {
            cx.out
                .show
                .write(ShowNotification::new("AlertMerchantStockFolderSplit"));
        }
        cx.out
            .show
            .write(ShowNotification::new("MerchantForceValidateListing"));
        plan = fixed.plan;
    }
    let name = tree
        .folder(folder)
        .map_or_else(String::new, |info| info.name.clone());
    let version = tree.unique_version_folder(folder);
    if version.is_none() {
        cx.out.show.write(ShowNotification::new(
            "AlertMerchantListingActivateRequired",
        ));
    }
    let count = version.map_or(StockCount::Infinite, |version| {
        tree.stock_count(version, true, &cx.out.data)
    });
    plan.push(PlanStep::CreateListing {
        folder,
        name,
        version,
        count,
    });
    cx.out.ops.enqueue(plan);
}

/// List (the reference's `marketplace_list`): the version folder is checked
/// and fixed, then the listing is listed, or refused with the first error.
fn list_listing(folder: InventoryFolderKey, tr: &Translator, cx: &mut MarketActionCx) {
    let Some(version) = cx.out.data.version_folder(folder) else {
        return;
    };
    let mut tree = snapshot(&cx.model, &cx.worn, &[]);
    let validation = validate(&mut tree, version, true, &mut mint_folder_key);
    if !validation.ok {
        cx.out.show.write(
            ShowNotification::new("MerchantListingFailed")
                .arg("ERROR_CODE", first_error(&validation, tr)),
        );
        return;
    }
    if validation.stock_split {
        cx.out
            .show
            .write(ShowNotification::new("AlertMerchantStockFolderSplit"));
    }
    let count = tree.stock_count(folder, false, &cx.out.data);
    let mut plan = validation.plan;
    plan.push(PlanStep::ActivateListing {
        listing: folder,
        activate: true,
        count,
    });
    cx.out.ops.enqueue(plan);
}

/// Activate (the reference's `marketplace_activate`): a version folder that
/// checks out becomes its listing's, else the first error is named
/// (`MerchantFolderActivationFailed`).
fn activate_version(folder: InventoryFolderKey, tr: &Translator, cx: &mut MarketActionCx) {
    let mut tree = snapshot(&cx.model, &cx.worn, &[]);
    let Some(listing) = tree.parent(MarketNode::Folder(folder)) else {
        return;
    };
    let validation = validate(&mut tree, folder, false, &mut mint_folder_key);
    if !validation.ok {
        cx.out.show.write(
            ShowNotification::new("MerchantFolderActivationFailed")
                .arg("ERROR_CODE", first_error(&validation, tr)),
        );
        return;
    }
    let count = tree.stock_count(folder, true, &cx.out.data);
    cx.out.ops.enqueue([PlanStep::SetVersionFolder {
        listing,
        version: Some(folder),
        count,
    }]);
}

/// Copy / Move to Marketplace Listings: each row into the Marketplace
/// Listings folder; copying folders that hold no-copy items asks whether to
/// move those along first (`ConfirmCopyToMarketplace`).
fn send_to_listings(targets: &[MenuTarget], copy: bool, tr: &Translator, cx: &mut MarketActionCx) {
    let Some(root) = cx.model.folder_by_type(FolderType::MarketplaceListings) else {
        cx.out.show.write(
            ShowNotification::new("MerchantPasteFailed")
                .arg("ERROR_CODE", paste_error(Refusal::NotMerchant, tr)),
        );
        return;
    };
    let folders: Vec<InventoryFolderKey> = targets
        .iter()
        .filter_map(|target| match target {
            MenuTarget::Folder(folder) => Some(folder.folder_id),
            MenuTarget::Item(_) => None,
        })
        .collect();
    if copy {
        let tree = snapshot(&cx.model, &cx.worn, &folders);
        let holds_no_copy = folders
            .iter()
            .any(|&folder| tree.contains_no_copy(MarketNode::Folder(folder)));
        if holds_no_copy {
            cx.pending.confirm = Some((CONFIRM_COPY.name(), Confirmed::CopyFolders(folders)));
            cx.out
                .show
                .write(ShowNotification::new(CONFIRM_COPY.name()));
            // The items go now; the folders wait for the answer.
            let items: Vec<MenuTarget> = targets
                .iter()
                .filter(|target| matches!(target, MenuTarget::Item(_)))
                .cloned()
                .collect();
            carry_out_drop(
                &MarketplaceDrop {
                    sources: items,
                    dest: root,
                    copy,
                    from_paste: false,
                },
                false,
                tr,
                cx,
            );
            return;
        }
    }
    carry_out_drop(
        &MarketplaceDrop {
            sources: targets.to_vec(),
            dest: root,
            copy,
            from_paste: false,
        },
        false,
        tr,
        cx,
    );
}

/// A paste into, or out of, the listings.
fn paste_into(first: &MenuTarget, tr: &Translator, cx: &mut MarketActionCx) {
    let dest = match first {
        MenuTarget::Folder(folder) => folder.folder_id,
        MenuTarget::Item(item) => item.folder_id,
    };
    let Some((mode, entries)) = cx.clipboard.entry.clone() else {
        return;
    };
    if !drop_involves_listings(&cx.model, &entries, dest) {
        return;
    }
    let copy = mode == crate::inventory_actions::ClipboardMode::Copy;
    if !copy {
        cx.clipboard.entry = None;
    }
    request_drop(
        MarketplaceDrop {
            sources: entries,
            dest,
            copy,
            from_paste: true,
        },
        tr,
        cx,
    );
}

/// Ask for the confirmation a drop needs, or carry it out at once.
fn request_drop(drop: MarketplaceDrop, tr: &Translator, cx: &mut MarketActionCx) {
    let extra: Vec<InventoryFolderKey> = drop
        .sources
        .iter()
        .filter_map(|source| match source {
            MenuTarget::Folder(folder) => Some(folder.folder_id),
            MenuTarget::Item(_) => None,
        })
        .collect();
    let mut tree = snapshot(&cx.model, &cx.worn, &extra);
    let confirmation = drop.sources.iter().find_map(|source| {
        let node = match source {
            MenuTarget::Folder(folder) => MarketNode::Folder(folder.folder_id),
            MenuTarget::Item(item) => {
                take_item(&mut tree, &cx.model, &cx.worn, item);
                MarketNode::Item(item.item_id)
            }
        };
        move_confirmation(&tree, &cx.out.data, node, drop.dest, drop.from_paste)
    });
    match confirmation {
        Some(template) => {
            cx.pending.confirm = Some((template, Confirmed::Drop(drop)));
            cx.out.show.write(ShowNotification::new(template));
        }
        None => carry_out_drop(&drop, false, tr, cx),
    }
}

/// Carry a drop out: into the listings through the marketplace's planning
/// (each row checked, refused rows named in `MerchantPasteFailed`), out of
/// them as a plain move. `move_no_copy` lets copied folders take their
/// no-copy items along.
fn carry_out_drop(
    drop: &MarketplaceDrop,
    move_no_copy: bool,
    tr: &Translator,
    cx: &mut MarketActionCx,
) {
    let extra: Vec<InventoryFolderKey> = drop
        .sources
        .iter()
        .filter_map(|source| match source {
            MenuTarget::Folder(folder) => Some(folder.folder_id),
            MenuTarget::Item(_) => None,
        })
        .collect();
    let mut tree = snapshot(&cx.model, &cx.worn, &extra);
    let into_listings = tree.depth(MarketNode::Folder(drop.dest)).is_some();
    let bundle = drop.sources.len();
    for source in &drop.sources {
        if !into_listings {
            cx.out.ops.enqueue([match source {
                MenuTarget::Folder(folder) => PlanStep::MoveFolder {
                    folder: folder.folder_id,
                    to: drop.dest,
                },
                MenuTarget::Item(item) => PlanStep::MoveItem {
                    item: item.item_id,
                    to: drop.dest,
                },
            }]);
            continue;
        }
        let planned = match resolve_link(source, &cx.model) {
            Resolved::Item(item) => {
                take_item(&mut tree, &cx.model, &cx.worn, &item);
                can_drop(
                    &tree,
                    MarketNode::Item(item.item_id),
                    drop.dest,
                    bundle,
                    drop.from_paste,
                )
                .and_then(|()| {
                    plan_item(
                        &mut tree,
                        item.item_id,
                        drop.dest,
                        drop.copy,
                        &mut mint_folder_key,
                    )
                })
            }
            Resolved::Folder(folder) => {
                if !tree.folders.contains_key(&folder) {
                    let mut grown = snapshot(&cx.model, &cx.worn, &[folder]);
                    std::mem::swap(&mut tree, &mut grown);
                }
                if tree.fully_loaded(folder) {
                    can_drop(
                        &tree,
                        MarketNode::Folder(folder),
                        drop.dest,
                        bundle,
                        drop.from_paste,
                    )
                    .and_then(|()| {
                        plan_folder(
                            &mut tree,
                            folder,
                            drop.dest,
                            drop.copy,
                            move_no_copy,
                            &mut mint_folder_key,
                        )
                    })
                } else {
                    Err(Refusal::NotAccepted)
                }
            }
            Resolved::Broken => Err(Refusal::Linked),
        };
        match planned {
            Ok(moved) => {
                if moved.stock_split {
                    cx.out
                        .show
                        .write(ShowNotification::new("AlertMerchantStockFolderSplit"));
                }
                cx.out.ops.enqueue(moved.plan);
            }
            Err(refusal) => {
                cx.out.show.write(
                    ShowNotification::new("MerchantPasteFailed")
                        .arg("ERROR_CODE", paste_error(refusal, tr)),
                );
            }
        }
    }
}

/// What a dragged row stands for in the listings: a link collapses into what
/// it points at (the reference's `getLinkedItem` / `getLinkedCategory`).
enum Resolved {
    /// An item (boxed: an item record dwarfs a folder key).
    Item(Box<ItemInfo>),
    /// A folder.
    Folder(InventoryFolderKey),
    /// A link to something the inventory does not hold.
    Broken,
}

/// Resolve a dragged row's link.
fn resolve_link(source: &MenuTarget, model: &InventoryModel) -> Resolved {
    match source {
        MenuTarget::Folder(folder) => Resolved::Folder(folder.folder_id),
        MenuTarget::Item(item) => {
            let facts = tree::MarketItem::from_info(item, false, true);
            match facts.link {
                None => Resolved::Item(Box::new(item.clone())),
                Some(LinkTarget::Item(target)) => {
                    model.find_item(target).map_or(Resolved::Broken, |found| {
                        Resolved::Item(Box::new(found.clone()))
                    })
                }
                Some(LinkTarget::Folder(target)) => {
                    if model.folder_info(target).is_some() {
                        Resolved::Folder(target)
                    } else {
                        Resolved::Broken
                    }
                }
            }
        }
    }
}

/// A delete of rows of the listings that needs the merchant's confirmation,
/// handed over by the Delete hotkey.
#[derive(Message, Debug, Clone)]
pub(crate) struct MarketplaceDelete {
    /// The rows to delete.
    pub(crate) targets: Vec<MenuTarget>,
}

/// Take the drops the drag path, and the deletes the hotkey, hand over.
fn take_market_drops(
    mut drops: MessageReader<MarketplaceDrop>,
    mut deletes: MessageReader<MarketplaceDelete>,
    tr: Translator,
    mut cx: MarketActionCx,
) {
    for drop in drops.read() {
        request_drop(drop.clone(), &tr, &mut cx);
    }
    for delete in deletes.read() {
        let tree = snapshot(&cx.model, &cx.worn, &[]);
        match delete_confirmation(&tree, &cx.out.data, &delete.targets) {
            Some(template) => {
                cx.pending.confirm = Some((template, Confirmed::Delete(delete.targets.clone())));
                cx.out.show.write(ShowNotification::new(template));
            }
            None => delete_rows(&delete.targets, &mut cx),
        }
    }
}

/// Answer the marketplace confirmations and the Associate Listing prompt.
fn answer_market_confirmations(
    mut responses: MessageReader<NotificationResponse>,
    tr: Translator,
    mut cx: MarketActionCx,
) {
    for response in responses.read() {
        if response.is_for(ASSOCIATE_LISTING) {
            let Some(folder) = cx.pending.associate.take() else {
                continue;
            };
            if response.answer(ASSOCIATE_LISTING) == Some(OkCancel::Ok) {
                associate(folder, response.input.as_deref().unwrap_or(""), &mut cx);
            }
            continue;
        }
        let Some((template, _confirmed)) = &cx.pending.confirm else {
            continue;
        };
        if response.template != *template {
            continue;
        }
        let Some((template, confirmed)) = cx.pending.confirm.take() else {
            continue;
        };
        if template == CONFIRM_COPY.name() {
            let move_no_copy = match response.answer(CONFIRM_COPY) {
                Some(YesNoCancel::Yes) => true,
                Some(YesNoCancel::No) => false,
                Some(YesNoCancel::Cancel) | None => continue,
            };
            if let (Confirmed::CopyFolders(folders), Some(root)) = (
                confirmed,
                cx.model.folder_by_type(FolderType::MarketplaceListings),
            ) {
                let sources = folders
                    .iter()
                    .filter_map(|&folder| cx.model.folder_info(folder).cloned())
                    .map(MenuTarget::Folder)
                    .collect();
                carry_out_drop(
                    &MarketplaceDrop {
                        sources,
                        dest: root,
                        copy: true,
                        from_paste: false,
                    },
                    move_no_copy,
                    &tr,
                    &mut cx,
                );
            }
            continue;
        }
        if response.button.as_deref() != Some(OkCancel::Ok.name()) {
            continue;
        }
        match confirmed {
            Confirmed::Drop(drop) => carry_out_drop(&drop, false, &tr, &mut cx),
            Confirmed::Delete(targets) => delete_rows(&targets, &mut cx),
            Confirmed::Associate { folder, listing_id } => {
                let tree = snapshot(&cx.model, &cx.worn, &[]);
                let version = tree.unique_version_folder(folder);
                if let Some(command) = cx.out.data.associate_listing(folder, listing_id, version) {
                    cx.out.commands.write(SlCommand(command));
                }
            }
            Confirmed::CopyFolders(_folders) => {}
        }
    }
}

/// Associate a folder with the listing id typed into the prompt (the
/// reference's `LLFloaterAssociateListing::apply`).
fn associate(folder: InventoryFolderKey, input: &str, cx: &mut MarketActionCx) {
    let Some(listing_id) = input
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|&id| id > 0)
        .map(ListingId)
    else {
        cx.out
            .show
            .write(ShowNotification::new("AlertMerchantListingInvalidID"));
        return;
    };
    let tree = snapshot(&cx.model, &cx.worn, &[]);
    let version = tree.unique_version_folder(folder);
    let replaces_listed = cx
        .out
        .data
        .listing_folder_of(listing_id)
        .is_some_and(|listed| cx.out.data.activation_state(listed));
    if replaces_listed && version.is_none() {
        cx.pending.confirm = Some((
            CONFIRM_UNLIST.name(),
            Confirmed::Associate { folder, listing_id },
        ));
        cx.out
            .show
            .write(ShowNotification::new(CONFIRM_UNLIST.name()));
        return;
    }
    if let Some(command) = cx.out.data.associate_listing(folder, listing_id, version) {
        cx.out.commands.write(SlCommand(command));
    }
}

/// Put confirmed rows in the Trash.
fn delete_rows(targets: &[MenuTarget], cx: &mut MarketActionCx) {
    let Some(trash) = cx.model.folder_by_type(FolderType::Trash) else {
        return;
    };
    let plan: Vec<PlanStep> = targets
        .iter()
        .map(|target| match target {
            MenuTarget::Folder(folder) => PlanStep::MoveFolder {
                folder: folder.folder_id,
                to: trash,
            },
            MenuTarget::Item(item) => PlanStep::MoveItem {
                item: item.item_id,
                to: trash,
            },
        })
        .collect();
    cx.out.ops.enqueue(plan);
}

/// Refuse Wear and the like inside the listings (the reference's
/// `AlertMerchantListingCannotWear`): whether `item` sits in them.
pub(crate) fn item_in_listings(model: &InventoryModel, item: &ItemInfo) -> bool {
    model
        .folder_by_type(FolderType::MarketplaceListings)
        .is_some_and(|root| model.is_within(item.folder_id, root))
}

/// The plugin: the marketplace state, the service, the plans, the menu and
/// drop answers, the labels, and the Received Items bar.
#[derive(Debug, Clone, Copy, Default)]
pub struct MarketplacePlugin;

impl Plugin for MarketplacePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MarketplaceData>()
            .init_resource::<MarketOps>()
            .init_resource::<PendingMarketConfirm>()
            .add_message::<MarketplaceDrop>()
            .add_message::<MarketplaceDelete>()
            .add_message::<NotificationResponse>()
            .add_message::<crate::intents::OpenWebBrowser>()
            .add_systems(
                Update,
                (
                    probe_merchant,
                    apply_marketplace_events,
                    keep_listings_fetched,
                    handle_marketplace_menu_actions,
                    take_market_drops,
                    answer_market_confirmations,
                    dispatch_market_ops,
                    enforce_consistency,
                    publish_labels,
                )
                    .chain(),
            )
            .add_plugins(inbox::InboxPlugin);
    }
}
