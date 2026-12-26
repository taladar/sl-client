//! What the Marketplace knows about the agent's listings.
//!
//! The reference's `LLMarketplaceData`: the merchant status the `GET /merchant`
//! probe answered, every listing the service returned, keyed by its **listing
//! folder** (the folder under Marketplace Listings that holds it), the reverse
//! index from a listing's active **version folder** to its listing folder, and
//! which listings wait for a reply (drawn "(updating...)").
//!
//! Everything here is plain data. The requests are built by the methods that
//! change a listing ([`MarketplaceData::create_listing`] and the rest), which
//! mark the listing as updating and remember what they asked for; the replies
//! are folded back in by [`MarketplaceData::apply`], which returns what the
//! window has to do about them (a notification to raise, a listing to ask for
//! again).

use std::collections::{HashMap, HashSet};

use bevy::prelude::*;
use sl_client_bevy::{
    AssociateInventory, Command, CreateListing, InventoryFolderKey, Listing, ListingId,
    MarketplaceApiError, MarketplaceApiErrorKind, MarketplaceAssociateInventoryInfo,
    MarketplaceInventoryInfo, MarketplaceOperation, MerchantStatus, SlSessionEvent, UpdateListing,
    Uuid,
};

use super::tree::{MarketNode, MarketTree, StockCount};

/// Where the merchant probe stands (the reference's `MarketplaceStatusCodes`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum SlmStatus {
    /// Not asked yet (`MARKET_PLACE_NOT_INITIALIZED`).
    #[default]
    NotInitialized,
    /// Asked, no answer yet (`MARKET_PLACE_INITIALIZING`).
    Initializing,
    /// Answered.
    Known(MerchantStatus),
}

/// Whether the listings have been fetched (the reference's
/// `MarketplaceFetchCodes`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum FetchState {
    /// Not asked for yet (`MARKET_FETCH_NOT_DONE`).
    #[default]
    NotFetched,
    /// Asked for (`MARKET_FETCH_LOADING`).
    Loading,
    /// Fetched (`MARKET_FETCH_DONE`).
    Done,
    /// The fetch failed (`MARKET_FETCH_FAILED`).
    Failed,
}

/// One listing, as the service last described it (the reference's
/// `LLMarketplaceTuple`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ListingRecord {
    /// The listing's id on the service.
    pub(crate) listing_id: ListingId,
    /// The listing's active version folder, if one is set.
    pub(crate) version_folder: Option<InventoryFolderKey>,
    /// Whether the listing is listed (shown on the Marketplace).
    pub(crate) is_listed: bool,
    /// The listing's edit page on the Marketplace website.
    pub(crate) edit_url: String,
    /// The stock the service holds for it (-1 when unknown).
    pub(crate) count_on_hand: i32,
}

/// An update asked for, and what it asked for: the reply is compared against
/// it, and a difference is the service refusing without an error
/// (`AlertMerchantListingNotUpdated`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PendingUpdate {
    /// The listing folder the update is for.
    folder: InventoryFolderKey,
    /// The listed state asked for.
    is_listed: bool,
    /// The version folder asked for.
    version_folder: Option<InventoryFolderKey>,
}

/// What a reply asks of the window, returned by [`MarketplaceData::apply`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MarketEffect {
    /// Raise a notification with these `[KEY]` arguments.
    Notify {
        /// The notification's template name.
        template: &'static str,
        /// Its arguments.
        args: Vec<(&'static str, String)>,
    },
    /// The merchant probe answered: ask for the listings if a merchant.
    MerchantKnown,
    /// Ask the service for this listing again: an update answered with no
    /// listing at all (the reference asks again after five seconds).
    Refetch(ListingId),
    /// The stock of this listing changed on the service's side of an
    /// association, so the local count is sent to it.
    RecountStock(InventoryFolderKey),
}

/// What the Marketplace knows about the agent's listings (see the module
/// documentation).
#[derive(Resource, Debug, Default)]
pub struct MarketplaceData {
    /// The merchant probe's answer.
    pub(crate) status: SlmStatus,
    /// Whether the listings have been fetched.
    pub(crate) fetch: FetchState,
    /// Every listing, by listing folder.
    listings: HashMap<InventoryFolderKey, ListingRecord>,
    /// Every active version folder, to its listing folder.
    version_folders: HashMap<InventoryFolderKey, InventoryFolderKey>,
    /// The listing folders waiting for a reply; the Marketplace Listings
    /// folder itself while the whole list is fetched.
    updating: HashSet<InventoryFolderKey>,
    /// The Marketplace Listings folder whose fetch is waiting.
    fetching_root: Option<InventoryFolderKey>,
    /// The folders a `POST /listings` waits for, oldest first.
    pending_creates: Vec<InventoryFolderKey>,
    /// The updates waiting, by listing id.
    pending_updates: HashMap<ListingId, PendingUpdate>,
    /// The associations waiting, by listing id: the folder associated and the
    /// folder the listing id was associated with before.
    pending_associations: HashMap<ListingId, (InventoryFolderKey, Option<InventoryFolderKey>)>,
    /// The single-listing reads waiting, by listing id.
    pending_reads: HashMap<ListingId, InventoryFolderKey>,
    /// The deletions waiting, by listing id.
    pending_deletes: HashMap<ListingId, InventoryFolderKey>,
}

/// A version folder as the service spells it: the null key for none.
fn wire_folder(folder: Option<InventoryFolderKey>) -> InventoryFolderKey {
    folder.unwrap_or_else(|| InventoryFolderKey::from(Uuid::nil()))
}

/// A version folder as the service spelled it: the null key is none.
fn read_folder(folder: InventoryFolderKey) -> Option<InventoryFolderKey> {
    (!folder.uuid().is_nil()).then_some(folder)
}

impl MarketplaceData {
    // -----------------------------------------------------------------------
    // Reading
    // -----------------------------------------------------------------------

    /// Whether the probe said the agent is a merchant (migrated or not, the
    /// reference's `MARKET_PLACE_MERCHANT` / `MARKET_PLACE_MIGRATED_MERCHANT`).
    pub(crate) const fn is_merchant(&self) -> bool {
        matches!(self.status, SlmStatus::Known(MerchantStatus::Merchant))
    }

    /// Whether `folder` is a listing folder the service knows.
    pub(crate) fn is_listed(&self, folder: InventoryFolderKey) -> bool {
        self.listings.contains_key(&folder)
    }

    /// Every listing folder the service knows, in no particular order.
    pub(crate) fn listing_folders(&self) -> Vec<InventoryFolderKey> {
        self.listings.keys().copied().collect()
    }

    /// The listing record of a listing folder.
    pub(crate) fn listing(&self, folder: InventoryFolderKey) -> Option<&ListingRecord> {
        self.listings.get(&folder)
    }

    /// The listing id of a listing folder.
    pub(crate) fn listing_id(&self, folder: InventoryFolderKey) -> Option<ListingId> {
        self.listing(folder).map(|record| record.listing_id)
    }

    /// The active version folder of a listing folder.
    pub(crate) fn version_folder(&self, folder: InventoryFolderKey) -> Option<InventoryFolderKey> {
        self.listing(folder)
            .and_then(|record| record.version_folder)
    }

    /// Whether `folder` is some listing's active version folder.
    pub(crate) fn is_version_folder(&self, folder: InventoryFolderKey) -> bool {
        self.version_folders.contains_key(&folder)
    }

    /// Whether the listing `folder` is (a listing folder), or whose version
    /// folder it is, is listed (the reference's `getActivationState`).
    pub(crate) fn activation_state(&self, folder: InventoryFolderKey) -> bool {
        let listing = self.version_folders.get(&folder).copied().unwrap_or(folder);
        self.listing(listing).is_some_and(|record| record.is_listed)
    }

    /// Whether `folder` is a listing folder that is listed.
    pub(crate) fn is_listed_and_active(&self, folder: InventoryFolderKey) -> bool {
        self.is_listed(folder) && self.activation_state(folder)
    }

    /// The stock the service holds for a listing folder (-1 when unknown).
    pub(crate) fn count_on_hand(&self, folder: InventoryFolderKey) -> i32 {
        self.listing(folder)
            .map_or(-1, |record| record.count_on_hand)
    }

    /// The listing folder of a listing id (the reference's
    /// `getListingFolder`).
    pub(crate) fn listing_folder_of(&self, id: ListingId) -> Option<InventoryFolderKey> {
        self.listings
            .iter()
            .find(|(_, record)| record.listing_id == id)
            .map(|(&folder, _)| folder)
    }

    /// Whether `node` sits in the active version folder of a listed listing
    /// (the reference's `isInActiveFolder`).
    pub(crate) fn is_in_active_folder(&self, tree: &MarketTree, node: MarketNode) -> bool {
        let Some(listing) = tree.listing_containing(node) else {
            return false;
        };
        let Some(version) = self.version_folder(listing) else {
            return false;
        };
        self.activation_state(listing) && tree.is_within(node, version)
    }

    /// The edit page of the listing `node` belongs to (the reference's
    /// `getListingURL`).
    pub(crate) fn edit_url(&self, tree: &MarketTree, node: MarketNode) -> Option<&str> {
        let listing = tree.listing_containing(node)?;
        self.listing(listing)
            .map(|record| record.edit_url.as_str())
            .filter(|url| !url.is_empty())
    }

    /// Whether the listing `node` belongs to waits for a reply; only listing
    /// and version folders are ever drawn so (the reference's `isUpdating`).
    pub(crate) fn is_updating(&self, tree: &MarketTree, node: MarketNode) -> bool {
        let Some(depth) = tree.depth(node).filter(|depth| (1..=2).contains(depth)) else {
            return false;
        };
        if tree.root.is_some_and(|root| self.updating.contains(&root)) {
            return true;
        }
        tree.listing_of(node, depth)
            .is_some_and(|listing| self.updating.contains(&listing))
    }

    /// Mark a folder as waiting for a reply, or not.
    fn set_updating(&mut self, folder: InventoryFolderKey, updating: bool) {
        if updating {
            self.updating.insert(folder);
        } else {
            self.updating.remove(&folder);
        }
    }

    // -----------------------------------------------------------------------
    // Asking
    // -----------------------------------------------------------------------

    /// Ask whether the agent is a merchant, once per session.
    pub(crate) fn probe_merchant(&mut self) -> Option<Command> {
        (self.status == SlmStatus::NotInitialized).then(|| {
            self.status = SlmStatus::Initializing;
            Command::MarketplaceMerchantStatus
        })
    }

    /// Ask for every listing, the Marketplace Listings folder `root` drawn
    /// updating until they arrive (the reference's `getSLMListings`).
    pub(crate) fn fetch_listings(&mut self, root: Option<InventoryFolderKey>) -> Option<Command> {
        if matches!(self.fetch, FetchState::Loading | FetchState::Done) {
            return None;
        }
        self.fetch = FetchState::Loading;
        if let Some(root) = root {
            self.set_updating(root, true);
        }
        self.fetching_root = root;
        Some(Command::MarketplaceListings)
    }

    /// Create a listing for `folder` named `name`, with its unique version
    /// folder if it has one and that folder's stock (the reference's
    /// `createListing`). `None` when the folder is already a listing.
    pub(crate) fn create_listing(
        &mut self,
        folder: InventoryFolderKey,
        name: &str,
        version: Option<InventoryFolderKey>,
        count: StockCount,
    ) -> Option<Command> {
        if self.is_listed(folder) {
            return None;
        }
        // An unevaluated count is taken as out of stock at creation; it is
        // sent again once the folder is fetched.
        let count = match (version, count) {
            (None, _) => -1,
            (Some(_), StockCount::NotEvaluated) => 0,
            (Some(_), count) => count.wire(),
        };
        self.set_updating(folder, true);
        self.pending_creates.push(folder);
        Some(Command::MarketplaceCreateListing(CreateListing {
            name: name.to_owned(),
            inventory_info: MarketplaceInventoryInfo {
                listing_folder_id: folder,
                version_folder_id: wire_folder(version),
                count_on_hand: count,
            },
        }))
    }

    /// Send a listing's new state (the reference's `updateSLMListing`).
    fn update_listing(
        &mut self,
        folder: InventoryFolderKey,
        listing_id: ListingId,
        version: Option<InventoryFolderKey>,
        is_listed: bool,
        count: i32,
    ) -> Command {
        self.set_updating(folder, true);
        self.pending_updates.insert(
            listing_id,
            PendingUpdate {
                folder,
                is_listed,
                version_folder: version,
            },
        );
        Command::MarketplaceUpdateListing(UpdateListing {
            id: listing_id,
            is_listed,
            inventory_info: MarketplaceInventoryInfo {
                listing_folder_id: folder,
                version_folder_id: wire_folder(version),
                count_on_hand: count,
            },
        })
    }

    /// List or unlist the listing `folder` belongs to, with the stock counted
    /// from `count` (the reference's `activateListing`). `None` when it is
    /// not a listing, or already in that state.
    pub(crate) fn activate_listing(
        &mut self,
        listing: InventoryFolderKey,
        activate: bool,
        count: StockCount,
    ) -> Option<Command> {
        let listing_id = self.listing_id(listing)?;
        if self.activation_state(listing) == activate {
            return None;
        }
        let version = self.version_folder(listing);
        // A count that cannot be evaluated locally leaves the service's.
        let count = match count {
            StockCount::NotEvaluated => self.count_on_hand(listing),
            count => count.wire(),
        };
        Some(self.update_listing(listing, listing_id, version, activate, count))
    }

    /// Point the listing at another version folder, or at none (which
    /// unlists it), with the new version folder's stock (the reference's
    /// `setVersionFolder`). `None` when it is not a listing, or unchanged.
    pub(crate) fn set_version_folder(
        &mut self,
        listing: InventoryFolderKey,
        version: Option<InventoryFolderKey>,
        count: StockCount,
    ) -> Option<Command> {
        let listing_id = self.listing_id(listing)?;
        if self.version_folder(listing) == version {
            return None;
        }
        let is_listed = version.is_some() && self.activation_state(listing);
        let count = match count {
            StockCount::NotEvaluated => 0,
            count => count.wire(),
        };
        Some(self.update_listing(listing, listing_id, version, is_listed, count))
    }

    /// Send the listing's locally counted stock when it differs from the
    /// service's (the reference's `updateCountOnHand`); the local value is
    /// kept at once so a burst of restocking sends it once.
    pub(crate) fn update_count_on_hand(
        &mut self,
        listing: InventoryFolderKey,
        count: StockCount,
    ) -> Option<Command> {
        let listing_id = self.listing_id(listing)?;
        if count == StockCount::NotEvaluated || count.wire() == self.count_on_hand(listing) {
            return None;
        }
        let is_listed = self.activation_state(listing);
        let version = self.version_folder(listing);
        let command = self.update_listing(listing, listing_id, version, is_listed, count.wire());
        if let Some(record) = self.listings.get_mut(&listing) {
            record.count_on_hand = count.wire();
        }
        Some(command)
    }

    /// Associate the folder `folder` with the existing listing `listing_id`,
    /// with its unique version folder if it has one (the reference's
    /// `associateListing`). `None` when the folder is already a listing.
    pub(crate) fn associate_listing(
        &mut self,
        folder: InventoryFolderKey,
        listing_id: ListingId,
        version: Option<InventoryFolderKey>,
    ) -> Option<Command> {
        if self.is_listed(folder) {
            return None;
        }
        let source = self.listing_folder_of(listing_id);
        self.set_updating(folder, true);
        if let Some(source) = source {
            self.set_updating(source, true);
        }
        self.pending_associations
            .insert(listing_id, (folder, source));
        Some(Command::MarketplaceAssociateListing(AssociateInventory {
            id: listing_id,
            inventory_info: MarketplaceAssociateInventoryInfo {
                listing_folder_id: folder,
                version_folder_id: wire_folder(version),
            },
        }))
    }

    /// Archive the listing `listing` is (the reference's `clearListing`).
    pub(crate) fn clear_listing(&mut self, listing: InventoryFolderKey) -> Option<Command> {
        let listing_id = self.listing_id(listing)?;
        self.set_updating(listing, true);
        self.pending_deletes.insert(listing_id, listing);
        Some(Command::MarketplaceDeleteListing(listing_id))
    }

    /// Ask the service for one listing again (the reference's `getListing`).
    pub(crate) fn read_listing(&mut self, listing_id: ListingId) -> Command {
        if let Some(folder) = self.listing_folder_of(listing_id) {
            self.set_updating(folder, true);
            self.pending_reads.insert(listing_id, folder);
        }
        Command::MarketplaceListing(listing_id)
    }

    // -----------------------------------------------------------------------
    // Answers
    // -----------------------------------------------------------------------

    /// Record a listing (the reference's `addListing`).
    fn add_listing(&mut self, listing: &Listing) {
        let folder = listing.inventory_info.listing_folder_id;
        if folder.uuid().is_nil() {
            return;
        }
        if let Some(old) = self
            .listings
            .get(&folder)
            .and_then(|record| record.version_folder)
        {
            self.version_folders.remove(&old);
        }
        let version = read_folder(listing.inventory_info.version_folder_id);
        if let Some(version) = version {
            self.version_folders.insert(version, folder);
        }
        self.listings.insert(
            folder,
            ListingRecord {
                listing_id: listing.id,
                version_folder: version,
                is_listed: listing.is_listed,
                edit_url: listing.edit_url.clone(),
                count_on_hand: listing.inventory_info.count_on_hand,
            },
        );
    }

    /// Forget the listing of a listing folder (the reference's
    /// `deleteListing`).
    pub(crate) fn delete_listing(&mut self, folder: InventoryFolderKey) {
        if let Some(record) = self.listings.remove(&folder)
            && let Some(version) = record.version_folder
        {
            self.version_folders.remove(&version);
        }
    }

    /// Forget the listing of a listing id.
    pub(crate) fn delete_listing_id(&mut self, listing_id: ListingId) {
        if let Some(folder) = self.listing_folder_of(listing_id) {
            self.delete_listing(folder);
        }
    }

    /// Fold one session event in, returning what the window has to do about
    /// it. Events that are not the Marketplace's return nothing.
    pub(crate) fn apply(&mut self, event: &SlSessionEvent) -> Vec<MarketEffect> {
        let mut effects = Vec::new();
        match event {
            SlSessionEvent::MarketplaceMerchantStatus(status) => {
                self.status = SlmStatus::Known(status.clone());
                effects.push(MarketEffect::MerchantKnown);
            }
            SlSessionEvent::MarketplaceListings(listings) => {
                self.finish_fetch(FetchState::Done);
                for listing in listings {
                    self.add_listing(listing);
                }
            }
            SlSessionEvent::MarketplaceListing(listings) => {
                for listing in listings {
                    if let Some(folder) = self.pending_reads.remove(&listing.id) {
                        self.set_updating(folder, false);
                    }
                    self.add_listing(listing);
                }
            }
            SlSessionEvent::MarketplaceListingGone(listing_id) => {
                if let Some(folder) = self.pending_reads.remove(listing_id) {
                    self.set_updating(folder, false);
                }
                self.delete_listing_id(*listing_id);
            }
            SlSessionEvent::MarketplaceListingCreated(listings) => {
                self.finish_create(listings);
            }
            SlSessionEvent::MarketplaceListingUpdated(listings) => {
                self.finish_update(listings, &mut effects);
            }
            SlSessionEvent::MarketplaceInventoryAssociated(listings) => {
                self.finish_association(listings, &mut effects);
            }
            SlSessionEvent::MarketplaceListingDeleted(ids) => {
                for listing_id in ids {
                    if let Some(folder) = self.pending_deletes.remove(listing_id) {
                        self.set_updating(folder, false);
                    }
                    self.delete_listing_id(*listing_id);
                }
            }
            SlSessionEvent::MarketplaceError { operation, error } => {
                self.fail(*operation, error, &mut effects);
            }
            _other => {}
        }
        effects
    }

    /// The whole-list fetch is over.
    fn finish_fetch(&mut self, state: FetchState) {
        self.fetch = state;
        if let Some(root) = self.fetching_root.take() {
            self.set_updating(root, false);
        }
    }

    /// A `POST /listings` answered.
    fn finish_create(&mut self, listings: &[Listing]) {
        for listing in listings {
            let folder = listing.inventory_info.listing_folder_id;
            self.pending_creates.retain(|&pending| pending != folder);
            self.set_updating(folder, false);
            self.add_listing(listing);
        }
        if listings.is_empty() {
            // An empty answer names no folder: the oldest create is the one.
            if !self.pending_creates.is_empty() {
                let folder = self.pending_creates.remove(0);
                self.set_updating(folder, false);
            }
        }
    }

    /// A `PUT /listing/<id>` answered.
    fn finish_update(&mut self, listings: &[Listing], effects: &mut Vec<MarketEffect>) {
        if listings.is_empty() {
            // The service said nothing: whichever updates are waiting are
            // asked for again directly.
            let waiting: Vec<ListingId> = self.pending_updates.keys().copied().collect();
            for listing_id in waiting {
                if let Some(pending) = self.pending_updates.remove(&listing_id) {
                    self.set_updating(pending.folder, false);
                }
                effects.push(MarketEffect::Refetch(listing_id));
            }
            return;
        }
        for listing in listings {
            let pending = self.pending_updates.remove(&listing.id);
            if let Some(pending) = pending {
                self.set_updating(pending.folder, false);
            }
            self.add_listing(listing);
            let version = read_folder(listing.inventory_info.version_folder_id);
            if let Some(pending) = pending
                && (pending.is_listed != listing.is_listed || pending.version_folder != version)
            {
                effects.push(MarketEffect::Notify {
                    template: "AlertMerchantListingNotUpdated",
                    args: vec![("URL", listing.edit_url.clone())],
                });
            }
        }
    }

    /// A `PUT /associate_inventory/<id>` answered.
    fn finish_association(&mut self, listings: &[Listing], effects: &mut Vec<MarketEffect>) {
        for listing in listings {
            if let Some((folder, source)) = self.pending_associations.remove(&listing.id) {
                self.set_updating(folder, false);
                if let Some(source) = source {
                    self.set_updating(source, false);
                }
            }
            // One listing id has one record: the old association goes.
            if let Some(old) = self.listing_folder_of(listing.id) {
                self.delete_listing(old);
            }
            self.add_listing(listing);
            effects.push(MarketEffect::RecountStock(
                listing.inventory_info.listing_folder_id,
            ));
        }
    }

    /// A request failed.
    fn fail(
        &mut self,
        operation: MarketplaceOperation,
        error: &MarketplaceApiError,
        effects: &mut Vec<MarketEffect>,
    ) {
        match operation {
            MarketplaceOperation::MerchantStatus => {}
            MarketplaceOperation::GetListings => self.finish_fetch(FetchState::Failed),
            MarketplaceOperation::GetListing(listing_id) => {
                if let Some(folder) = self.pending_reads.remove(&listing_id) {
                    self.set_updating(folder, false);
                }
            }
            MarketplaceOperation::CreateListing => {
                // The error names no folder: the oldest create is the one.
                if !self.pending_creates.is_empty() {
                    let folder = self.pending_creates.remove(0);
                    self.set_updating(folder, false);
                }
            }
            MarketplaceOperation::UpdateListing(listing_id) => {
                if let Some(pending) = self.pending_updates.remove(&listing_id) {
                    self.set_updating(pending.folder, false);
                }
            }
            MarketplaceOperation::AssociateInventory(listing_id) => {
                if let Some((folder, source)) = self.pending_associations.remove(&listing_id) {
                    self.set_updating(folder, false);
                    if let Some(source) = source {
                        self.set_updating(source, false);
                    }
                }
            }
            MarketplaceOperation::DeleteListing(listing_id) => {
                if let Some(folder) = self.pending_deletes.remove(&listing_id) {
                    self.set_updating(folder, false);
                }
            }
        }
        if operation != MarketplaceOperation::MerchantStatus {
            effects.push(error_notification(error));
        }
    }
}

/// The notification a failed request raises (the reference's
/// `log_SLM_warning`): an incomplete listing's long refusal has its own, every
/// other failure names its reason and description.
fn error_notification(error: &MarketplaceApiError) -> MarketEffect {
    let (reason, description) = match &error.kind {
        MarketplaceApiErrorKind::UnprocessableListing { .. } => {
            return MarketEffect::Notify {
                template: "MerchantUnprocessableEntity",
                args: Vec::new(),
            };
        }
        MarketplaceApiErrorKind::Api {
            error_code,
            error_description,
            messages,
        } => (
            error_code.clone().unwrap_or_default(),
            error_description
                .clone()
                .unwrap_or_else(|| messages.join("\n")),
        ),
        MarketplaceApiErrorKind::Server => (String::new(), String::new()),
        MarketplaceApiErrorKind::Transport(reason) | MarketplaceApiErrorKind::Decode(reason) => {
            (reason.clone(), String::new())
        }
    };
    let reason = match (reason.is_empty(), error.status) {
        (false, _) => format!("'{reason}'\n"),
        (true, Some(status)) => format!("'HTTP {status}'\n"),
        (true, None) => String::new(),
    };
    MarketEffect::Notify {
        template: "MerchantTransactionFailed",
        args: vec![("ERROR_REASON", reason), ("ERROR_DESCRIPTION", description)],
    }
}
