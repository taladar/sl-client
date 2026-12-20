//! The held inventory model.
//!
//! Folds the loose folder/item caches that used to live directly on
//! [`Session`](crate::Session) into one value that owns the folder store, the
//! item store, the inventory roots, each folder's contents *fetch state*, and an
//! incrementally-maintained **parent→children index**, so listing a folder's
//! children is O(children) rather than a scan of the whole tree.
//!
//! The model holds **both** trees: the agent's own mutable inventory and the
//! read-only shared Library. Each folder records the [`InventoryOwner`] it
//! belongs to so the two trees share one store but stay queryable (and
//! cacheable) apart. Only structure/metadata lives here — asset bytes (textures,
//! meshes, notecard/script contents) are out of scope.
//!
//! Each folder is one [`FolderEntry`] that owns its payload **and** its
//! bookkeeping (owner, fetch state, child index) in a single value keyed by
//! folder key, so the two can never desync. The payload is an
//! `Option<`[`InventoryFolder`]`>`: a folder may be *known to exist* — named as a
//! child in another folder's listing, or fetched in its own right — before its
//! own metadata has arrived, in which case the entry holds the bookkeeping with a
//! `None` payload until the metadata lands. Items carry no such bookkeeping (no
//! fetch state, no children), so they stay a plain payload map. The stores are
//! keyed by the typed [`InventoryFolderKey`] / [`InventoryKey`] (never a bare
//! `Uuid`).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::Instant;

use sl_types::key::{InventoryFolderKey, InventoryKey, OwnerKey};
use uuid::Uuid;

use crate::bookkeeping_ids::InventoryCallbackId;
use crate::types::{Child, InventoryFolder, InventoryItem, optional_key_from_wire};

/// Which of the two inventory trees an entry belongs to: the agent's own
/// mutable inventory, or the read-only shared Library. The two trees share one
/// held model but stay queryable apart (and are persisted to separate caches).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum InventoryOwner {
    /// The agent's own inventory tree.
    Agent,
    /// The read-only shared Library tree.
    Library,
}

/// One per-item inventory fetch, for the items of one tree: the body of a
/// `FetchInventory2` (agent) or `FetchLib2` (Library) POST, or of the legacy
/// UDP `FetchInventory` a region without those capabilities is asked instead.
///
/// Built by [`Session::item_fetch_requests`](crate::Session::item_fetch_requests),
/// which splits the requested items by the tree the held model files them in,
/// as the reference's `fetchItemsFromServer` splits them between its two
/// capabilities.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemFetchRequest {
    /// The tree every item of this request belongs to.
    pub tree: InventoryOwner,
    /// The requesting agent.
    pub agent_id: Uuid,
    /// The items, each addressed to its tree's owner (the agent, or the
    /// Library owner).
    pub items: Vec<sl_wire::FetchItemRef>,
}

impl ItemFetchRequest {
    /// The capability this request is POSTed to, which is also the tag its
    /// reply is handed back to
    /// [`Session::handle_caps_event`](crate::Session::handle_caps_event) under:
    /// [`CAP_FETCH_INVENTORY_ITEM`](crate::CAP_FETCH_INVENTORY_ITEM) for the
    /// agent's tree, [`CAP_FETCH_LIBRARY_ITEM`](crate::CAP_FETCH_LIBRARY_ITEM)
    /// for the Library.
    #[must_use]
    pub const fn capability(&self) -> &'static str {
        match self.tree {
            InventoryOwner::Agent => crate::CAP_FETCH_INVENTORY_ITEM,
            InventoryOwner::Library => crate::CAP_FETCH_LIBRARY_ITEM,
        }
    }

    /// The LLSD-XML body of the capability POST:
    /// `{ agent_id, items: [ { owner_id, item_id } ] }`.
    #[must_use]
    pub fn body(&self) -> String {
        sl_wire::build_fetch_inventory_items_request(self.agent_id, &self.items)
    }
}

/// The fetch state of a folder's *contents* (its immediate children), tracked
/// separately from [`InventoryFolder::version`] — which records the folder's
/// authoritative version even while its contents are unfetched: a skeleton
/// folder carries a known version but [`Unknown`](Self::Unknown) contents until
/// it is fetched in its own right.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum FolderState {
    /// Known to exist (from the login skeleton, or named as a child in some other
    /// folder's descendents reply) but its own contents have not been fetched.
    Unknown,
    /// A descendents request for this folder is in flight.
    Fetching,
    /// The folder's contents are present, fetched at this version.
    Loaded {
        /// The folder version the contents were fetched at.
        version: i32,
    },
    /// Every descendents request for this folder timed out and its retry budget
    /// is spent — the crawl has given up on it. Terminal for the background
    /// scheduler (which only picks [`Unknown`](Self::Unknown) folders) but not
    /// for the model: an explicit on-demand request
    /// ([`Session::mark_folder_fetching`](crate::Session::mark_folder_fetching))
    /// starts a fresh budget, and a
    /// skeleton reconcile or a successful load clears it. Mirrors Firestorm's
    /// `MAX_FETCH_RETRIES` exhaustion, which drops the folder from the
    /// background queue for good.
    Failed,
}

/// A folder and everything the model tracks about it: the [`InventoryFolder`]
/// payload, the tree it belongs to, its contents' [`FolderState`], and the
/// parent→children index. The payload and bookkeeping live in one value so they
/// cannot desync.
///
/// The payload is optional: a folder can be *known to exist* (linked as some
/// item's or folder's parent, or fetched in its own right) before its own
/// metadata arrives, and the entry then holds the bookkeeping with a `None`
/// payload until the metadata lands. Such a payload-less folder is reported as
/// absent by [`Inventory::folder`] / [`Inventory::folders_iter`] but its state
/// and child index are still tracked.
#[derive(Debug)]
struct FolderEntry {
    /// The folder payload, or `None` while the folder is known to exist but its
    /// metadata has not yet been received.
    folder: Option<InventoryFolder>,
    /// The tree (agent or library) this folder belongs to.
    owner: InventoryOwner,
    /// The fetch state of this folder's contents.
    state: FolderState,
    /// When the in-flight descendents request for this folder is declared
    /// stalled. `Some` only while `state` is [`Fetching`](FolderState::Fetching);
    /// [`Inventory::expire_stalled_fetches`] returns the folder to
    /// [`Unknown`](FolderState::Unknown) (or [`Failed`](FolderState::Failed))
    /// once it passes, so a lost reply cannot hold an in-flight slot for the
    /// session's life.
    fetch_deadline: Option<Instant>,
    /// How many descendents requests for this folder have timed out since it was
    /// last loaded (or explicitly re-requested). Reaching
    /// [`INVENTORY_FETCH_MAX_ATTEMPTS`](crate::INVENTORY_FETCH_MAX_ATTEMPTS)
    /// gives up on the folder ([`Failed`](FolderState::Failed)).
    fetch_failures: u32,
    /// Whether the folder's contents changed while its descendents request was
    /// in flight — an item filed, moved or removed, a sub-folder added or
    /// taken away, or a newer version reported by an AIS3 reply. The reply to
    /// that request may describe the folder from before the change, so it is
    /// not folded ([`Inventory::fold_descendents`]).
    changed_while_fetching: bool,
    /// The version of the last reply refused as stale, until the folder next
    /// loads. A UDP reply comes in several packets; once the first is refused,
    /// the rest of that reply, arriving while no new fetch is in flight, are
    /// refused with it.
    refused_version: Option<i32>,
    /// The keys of this folder's immediate sub-folders.
    child_folders: BTreeSet<InventoryFolderKey>,
    /// The keys of the items filed directly in this folder.
    child_items: BTreeSet<InventoryKey>,
}

impl FolderEntry {
    /// Flips this entry to [`Fetching`](FolderState::Fetching) and arms its
    /// stall deadline at `now + `[`INVENTORY_FETCH_TIMEOUT`](crate::INVENTORY_FETCH_TIMEOUT).
    /// Re-arming an entry that is already `Fetching` (the UDP path's bookkeeping
    /// after the scheduler already picked it) only pushes the deadline forward;
    /// the failure count is left alone so a retry series still converges on
    /// [`Failed`](FolderState::Failed).
    fn start_fetch(&mut self, now: Instant) {
        // A request sent now sees every change made so far; one already in
        // flight does not, so its record of a change stands.
        if !matches!(self.state, FolderState::Fetching) {
            self.changed_while_fetching = false;
        }
        self.state = FolderState::Fetching;
        self.fetch_deadline = Some(
            now.checked_add(crate::INVENTORY_FETCH_TIMEOUT)
                .unwrap_or(now),
        );
    }

    /// Clears the fetch bookkeeping — no deadline armed, a fresh retry budget.
    /// Called wherever the folder reaches a state that ends the current fetch
    /// series: loaded, invalidated, reconciled against the skeleton, or
    /// explicitly re-requested after the crawl gave up.
    const fn clear_fetch(&mut self) {
        self.fetch_deadline = None;
        self.fetch_failures = 0;
        self.changed_while_fetching = false;
        self.refused_version = None;
    }
}

/// What became of a descendents reply offered to
/// [`Inventory::fold_descendents`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DescendentsFold {
    /// Folded in: the folder is [`Loaded`](FolderState::Loaded) at the reply's
    /// version.
    Applied,
    /// Older than what the model holds, so dropped: the folder is back to
    /// [`Unknown`](FolderState::Unknown) and is to be fetched again.
    Stale,
}

/// One folder's descendents as a reply lists them, for
/// [`Inventory::fold_descendents`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct DescendentsReply<'reply> {
    /// The folder the reply describes.
    pub(crate) folder: InventoryFolderKey,
    /// The folder's version as the reply states it.
    pub(crate) version: i32,
    /// The sub-folders the reply lists.
    pub(crate) folders: &'reply [InventoryFolder],
    /// The items the reply lists.
    pub(crate) items: &'reply [InventoryItem],
    /// Whether the reply lists the whole folder. A capability or AIS3 reply
    /// does; a UDP `InventoryDescendents` can be one of several packets, each
    /// with part of the contents.
    pub(crate) complete: bool,
}

/// The held inventory model — both the agent tree and the Library tree.
#[derive(Debug)]
pub(crate) struct Inventory {
    /// The folder entries (payload + bookkeeping), keyed by folder key.
    folders: BTreeMap<InventoryFolderKey, FolderEntry>,
    /// The item payloads, keyed by item key. Items carry no per-item bookkeeping,
    /// so they need no entry wrapper.
    items: BTreeMap<InventoryKey, InventoryItem>,
    /// The agent inventory root ("My Inventory") folder, from the login response,
    /// or `None` before login.
    agent_root: Option<InventoryFolderKey>,
    /// The shared Library root folder, from the login response, or `None`.
    library_root: Option<InventoryFolderKey>,
    /// The owner id of the shared Library tree (the login `inventory-lib-owner`),
    /// or `None` before login. Library fetches are POSTed/sent with this owner
    /// rather than the agent id.
    library_owner: Option<OwnerKey>,
    /// A monotonic counter for the async `CallbackID` of inventory create/update
    /// requests (never zero), echoed back by the simulator so a client can
    /// correlate a reply with its request.
    next_callback: InventoryCallbackId,
    /// Whether the cacheable content has changed since the last disk-cache save.
    /// Set by every fold/mutation that can alter the cacheable snapshot and
    /// cleared by the runtime shell after it persists the cache, so the optional
    /// dirty/idle save can skip a no-op rewrite (see the `B10` cache shells).
    dirty: bool,
}

impl Inventory {
    /// An empty inventory model: no folders, no items, both roots unknown.
    pub(crate) const fn new() -> Self {
        Self {
            folders: BTreeMap::new(),
            items: BTreeMap::new(),
            agent_root: None,
            library_root: None,
            library_owner: None,
            next_callback: InventoryCallbackId(1),
            dirty: false,
        }
    }

    // ---- disk-cache dirty tracking (B10) ------------------------------------

    /// Whether the cacheable content has changed since the last
    /// [`clear_dirty`](Self::clear_dirty) — the gate the runtime shell's
    /// dirty/idle save checks to skip a no-op rewrite.
    pub(crate) const fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Clears the dirty flag, called by the runtime shell once it has persisted
    /// the cache (or right after the post-login load+merge, to reset the
    /// baseline).
    pub(crate) const fn clear_dirty(&mut self) {
        self.dirty = false;
    }

    // ---- roots --------------------------------------------------------------

    /// The agent inventory root folder, if known.
    pub(crate) const fn agent_root(&self) -> Option<InventoryFolderKey> {
        self.agent_root
    }

    /// The shared Library root folder, if known.
    pub(crate) const fn library_root(&self) -> Option<InventoryFolderKey> {
        self.library_root
    }

    /// The owner id of the shared Library tree, if known.
    pub(crate) const fn library_owner(&self) -> Option<OwnerKey> {
        self.library_owner
    }

    /// Records the agent inventory root (from the login response).
    pub(crate) const fn set_agent_root(&mut self, root: Option<InventoryFolderKey>) {
        self.agent_root = root;
    }

    /// Records the shared Library root (from the login response).
    pub(crate) const fn set_library_root(&mut self, root: Option<InventoryFolderKey>) {
        self.library_root = root;
    }

    /// Records the shared Library owner id (from the login response).
    pub(crate) const fn set_library_owner(&mut self, owner: Option<OwnerKey>) {
        self.library_owner = owner;
    }

    // ---- reads --------------------------------------------------------------

    /// All folders whose metadata is present, in key order (payload-less
    /// known-but-unfetched folders are skipped).
    pub(crate) fn folders_iter(&self) -> impl Iterator<Item = &InventoryFolder> {
        self.folders
            .values()
            .filter_map(|entry| entry.folder.as_ref())
    }

    /// All cached item payloads, in key order.
    pub(crate) fn items_iter(&self) -> impl Iterator<Item = &InventoryItem> {
        self.items.values()
    }

    /// A folder payload by key, if its metadata is present.
    pub(crate) fn folder(&self, folder: InventoryFolderKey) -> Option<&InventoryFolder> {
        self.folders
            .get(&folder)
            .and_then(|entry| entry.folder.as_ref())
    }

    /// Where an item of `asset_type` is filed when nothing says where: the
    /// agent root's child folder of the type's system role
    /// ([`FolderType::default_for`](crate::FolderType::default_for)), else the
    /// agent root itself — the reference's `findCategoryUUIDForType`, which
    /// looks among the root's children. `None` before the root is known.
    pub(crate) fn default_agent_folder_for(
        &self,
        asset_type: crate::AssetType,
    ) -> Option<InventoryFolderKey> {
        let root = self.agent_root?;
        let wanted = crate::FolderType::default_for(asset_type);
        if wanted == crate::FolderType::None {
            return Some(root);
        }
        let typed = self
            .folders
            .values()
            .filter(|entry| entry.owner == InventoryOwner::Agent)
            .filter_map(|entry| entry.folder.as_ref())
            .find(|folder| folder.parent_id == Some(root) && folder.folder_type == wanted.to_code())
            .map(|folder| folder.folder_id);
        Some(typed.unwrap_or(root))
    }

    /// An item payload by key, if cached.
    pub(crate) fn item(&self, item: InventoryKey) -> Option<&InventoryItem> {
        self.items.get(&item)
    }

    /// A known folder's contents [`FolderState`], or `None` if the folder is not
    /// in the model at all. A known-but-unfetched folder (no payload yet) still
    /// has a state.
    pub(crate) fn folder_state(&self, folder: InventoryFolderKey) -> Option<FolderState> {
        self.folders.get(&folder).map(|entry| entry.state)
    }

    /// The tree (agent or library) a known folder belongs to, or `None`.
    pub(crate) fn folder_owner(&self, folder: InventoryFolderKey) -> Option<InventoryOwner> {
        self.folders.get(&folder).map(|entry| entry.owner)
    }

    /// The immediate children of `folder` — its sub-folder payloads and the item
    /// payloads filed directly in it — resolved O(children) through the index.
    /// Children whose metadata has not yet arrived are skipped.
    pub(crate) fn children(
        &self,
        folder: InventoryFolderKey,
    ) -> (Vec<&InventoryFolder>, Vec<&InventoryItem>) {
        let Some(entry) = self.folders.get(&folder) else {
            return (Vec::new(), Vec::new());
        };
        let folders = entry
            .child_folders
            .iter()
            .filter_map(|child| {
                self.folders
                    .get(child)
                    .and_then(|child| child.folder.as_ref())
            })
            .collect();
        let items = entry
            .child_items
            .iter()
            .filter_map(|child| self.items.get(child))
            .collect();
        (folders, items)
    }

    /// The immediate children of `folder` as a borrowed [`Child`] iterator — its
    /// sub-folder payloads first (in key order), then the item payloads filed
    /// directly in it — resolved O(children) through the index. Children whose
    /// metadata has not yet arrived are skipped. The zero-copy counterpart of
    /// [`children`](Self::children) for tree-walking without allocating.
    pub(crate) fn children_iter(
        &self,
        folder: InventoryFolderKey,
    ) -> impl Iterator<Item = Child<'_>> {
        let entry = self.folders.get(&folder);
        let folders = entry
            .into_iter()
            .flat_map(|entry| entry.child_folders.iter())
            .filter_map(move |child| self.folder(*child))
            .map(Child::Folder);
        let items = entry
            .into_iter()
            .flat_map(|entry| entry.child_items.iter())
            .filter_map(move |child| self.item(*child))
            .map(Child::Item);
        folders.chain(items)
    }

    /// Whether `folder` is in the model at all — either with its metadata present
    /// or as a known-but-unfetched placeholder. The O(1) "is this a real parent"
    /// guard for a re-parent.
    pub(crate) fn contains_folder(&self, folder: InventoryFolderKey) -> bool {
        self.folders.contains_key(&folder)
    }

    /// Whether `candidate` is `folder` itself or any folder beneath it (walking
    /// the child-folder index downward). The guard a re-parent uses to reject a
    /// move that would make a folder its own ancestor (a cycle).
    pub(crate) fn is_self_or_descendant(
        &self,
        folder: InventoryFolderKey,
        candidate: InventoryFolderKey,
    ) -> bool {
        if folder == candidate {
            return true;
        }
        let mut stack = vec![folder];
        while let Some(current) = stack.pop() {
            if let Some(entry) = self.folders.get(&current) {
                for child in &entry.child_folders {
                    if *child == candidate {
                        return true;
                    }
                    stack.push(*child);
                }
            }
        }
        false
    }

    /// Allocates the next async inventory `CallbackID` (never zero).
    pub(crate) fn next_callback(&mut self) -> InventoryCallbackId {
        let id = self.next_callback;
        self.next_callback = InventoryCallbackId(self.next_callback.get().wrapping_add(1).max(1));
        id
    }

    // ---- folds (index- and state-maintaining) -------------------------------

    /// Ensures an entry exists for `folder`, creating a payload-less `Unknown`
    /// one under `owner` if absent; returns a mutable reference. This is how a
    /// folder becomes *known to exist* before its own metadata arrives — e.g.
    /// when one of its children is folded first, or a descendents reply for it
    /// lands before its skeleton entry.
    fn entry(&mut self, folder: InventoryFolderKey, owner: InventoryOwner) -> &mut FolderEntry {
        self.folders.entry(folder).or_insert_with(|| FolderEntry {
            folder: None,
            owner,
            state: FolderState::Unknown,
            fetch_deadline: None,
            fetch_failures: 0,
            changed_while_fetching: false,
            refused_version: None,
            child_folders: BTreeSet::new(),
            child_items: BTreeSet::new(),
        })
    }

    /// Records that `folder`'s contents changed, which matters only while its
    /// descendents request is in flight: the reply may predate the change.
    fn note_change(&mut self, folder: InventoryFolderKey) {
        if let Some(entry) = self.folders.get_mut(&folder)
            && matches!(entry.state, FolderState::Fetching)
        {
            entry.changed_while_fetching = true;
        }
    }

    /// Inserts or updates a folder's metadata under `owner`, maintaining the
    /// child index (relinking it if its parent changed) and preserving an
    /// existing fetch state. A `version` of `0` (as carried by a descendents
    /// reply's sub-folders, which omit it) does not clobber a known version. A
    /// child folded before its parent links correctly: the parent's entry is
    /// created payload-less and filled when its own metadata arrives.
    pub(crate) fn cache_folder(&mut self, mut folder: InventoryFolder, owner: InventoryOwner) {
        self.dirty = true;
        let key = folder.folder_id;
        let old_parent = self
            .folders
            .get(&key)
            .and_then(|entry| entry.folder.as_ref())
            .and_then(|existing| existing.parent_id);
        let new_parent = folder.parent_id;
        if folder.version == 0
            && let Some(existing) = self
                .folders
                .get(&key)
                .and_then(|entry| entry.folder.as_ref())
        {
            folder.version = existing.version;
        }
        if let Some(old) = old_parent {
            self.note_change(old);
        }
        if let Some(new) = new_parent {
            self.note_change(new);
        }
        if old_parent != new_parent {
            if let Some(old) = old_parent
                && let Some(parent) = self.folders.get_mut(&old)
            {
                parent.child_folders.remove(&key);
            }
            if let Some(new) = new_parent {
                self.entry(new, owner).child_folders.insert(key);
            }
        }
        self.entry(key, owner).folder = Some(folder);
    }

    /// Inserts or updates an item payload under `owner`, maintaining the child
    /// index (relinking it if its containing folder changed). A reference to an
    /// as-yet-unknown containing folder creates that folder's entry payload-less.
    pub(crate) fn cache_item(&mut self, item: InventoryItem, owner: InventoryOwner) {
        self.dirty = true;
        let key = item.item_id;
        let new_folder = item.folder_id;
        let old_folder = self.items.get(&key).map(|existing| existing.folder_id);
        if let Some(old) = old_folder {
            self.note_change(old);
        }
        self.note_change(new_folder);
        if old_folder != Some(new_folder) {
            if let Some(old) = old_folder
                && let Some(folder) = self.folders.get_mut(&old)
            {
                folder.child_items.remove(&key);
            }
            self.entry(new_folder, owner).child_items.insert(key);
        }
        self.items.insert(key, item);
    }

    /// Points a held item at a new asset, leaving everything else about it
    /// alone. Returns whether the item was held at all (an item this model has
    /// never seen cannot be rebound, and inventing one from an id would file a
    /// nameless, typeless row).
    pub(crate) fn rebind_item_asset(&mut self, item: InventoryKey, asset_id: Uuid) -> bool {
        let Some(held) = self.items.get_mut(&item) else {
            return false;
        };
        if held.asset_id == asset_id {
            return true;
        }
        held.asset_id = asset_id;
        let folder = held.folder_id;
        self.note_change(folder);
        self.dirty = true;
        true
    }

    /// Marks a folder's contents as fetched at `version` — the authoritative
    /// version from its own descendents reply — and writes that version into the
    /// folder payload if present. The folder need not have its own metadata yet
    /// (a descendents reply can precede the skeleton entry): the state is recorded
    /// on a payload-less entry, created under `owner` if absent. The sub-folders
    /// carried in that reply stay `Unknown` (their own `version 0` is not
    /// authoritative); only the fetched folder becomes
    /// [`Loaded`](FolderState::Loaded).
    pub(crate) fn mark_folder_loaded(
        &mut self,
        folder: InventoryFolderKey,
        version: i32,
        owner: InventoryOwner,
    ) {
        self.dirty = true;
        let entry = self.entry(folder, owner);
        entry.state = FolderState::Loaded { version };
        entry.clear_fetch();
        if let Some(payload) = entry.folder.as_mut() {
            payload.version = version;
        }
    }

    /// Mark a cached folder's contents stale so the background crawl re-fetches
    /// its descendents, when an AIS3 mutation reply's `_updated_category_versions`
    /// reports the folder advanced past the version we hold. Only a folder we
    /// already track and have [`Loaded`](FolderState::Loaded) at an older version
    /// is flipped to [`Unknown`](FolderState::Unknown); an unknown, unfetched, or
    /// already-current folder is left as is (so this never starts a fetch for a
    /// folder the UI does not care about). Reconverges the model with authoritative
    /// state after a create / move / remove our optimistic cache cannot fully mirror
    /// — chiefly a Current Outfit Folder link removal (its DELETE reply carries no
    /// removed item, so nothing else drops the stale link).
    ///
    /// A folder whose fetch is in flight stays [`Fetching`](FolderState::Fetching)
    /// but has its version advanced and the change recorded, so the reply — which
    /// may describe the folder from before the mutation — is not folded and the
    /// folder is fetched again ([`fold_descendents`](Self::fold_descendents)).
    pub(crate) fn invalidate_folder(&mut self, folder: InventoryFolderKey, version: i32) {
        if let Some(entry) = self.folders.get_mut(&folder)
            && matches!(entry.state, FolderState::Fetching)
            && entry
                .folder
                .as_ref()
                .is_none_or(|payload| version > payload.version)
        {
            entry.changed_while_fetching = true;
            if let Some(payload) = entry.folder.as_mut() {
                payload.version = version;
            }
            self.dirty = true;
            return;
        }
        if let Some(entry) = self.folders.get_mut(&folder)
            && let FolderState::Loaded { version: current } = entry.state
            && version > current
        {
            entry.state = FolderState::Unknown;
            entry.clear_fetch();
            // Advance the recorded version so readers (chiefly the server-bake
            // Current-Outfit-Folder version check) see the mutation immediately —
            // before the re-fetch lands, and even for a DELETE reply that carries no
            // updated folder payload of its own.
            if let Some(payload) = entry.folder.as_mut() {
                payload.version = version;
            }
            self.dirty = true;
        }
    }

    /// Re-parents a known folder under `new_parent`, moving it in the child index
    /// (unlink from the old parent, link under the new if present). Used by the
    /// in-place `MoveInventoryFolder` mutation. A no-op for a folder whose
    /// metadata is not present (nothing to re-parent).
    pub(crate) fn reparent_folder(
        &mut self,
        folder: InventoryFolderKey,
        new_parent: InventoryFolderKey,
    ) {
        self.dirty = true;
        let old_parent = match self
            .folders
            .get_mut(&folder)
            .and_then(|entry| entry.folder.as_mut())
        {
            Some(payload) => {
                let old = payload.parent_id;
                payload.parent_id = optional_key_from_wire(new_parent.uuid());
                old
            }
            None => return,
        };
        if let Some(old) = old_parent {
            self.note_change(old);
        }
        self.note_change(new_parent);
        if old_parent == Some(new_parent) {
            return;
        }
        if let Some(old) = old_parent
            && let Some(parent) = self.folders.get_mut(&old)
        {
            parent.child_folders.remove(&folder);
        }
        if let Some(parent) = self.folders.get_mut(&new_parent) {
            parent.child_folders.insert(folder);
        }
    }

    /// Moves a known item into `new_folder` (optionally renaming it — an empty
    /// `new_name` keeps the current name), updating the child index. Used by the
    /// in-place `MoveInventoryItem` mutation.
    pub(crate) fn move_item(
        &mut self,
        item: InventoryKey,
        new_folder: InventoryFolderKey,
        new_name: &str,
    ) {
        self.dirty = true;
        let old_folder = match self.items.get_mut(&item) {
            Some(payload) => {
                let old = payload.folder_id;
                payload.folder_id = new_folder;
                if !new_name.is_empty() {
                    new_name.clone_into(&mut payload.name);
                }
                old
            }
            None => return,
        };
        self.note_change(old_folder);
        self.note_change(new_folder);
        if old_folder == new_folder {
            return;
        }
        if let Some(folder) = self.folders.get_mut(&old_folder) {
            folder.child_items.remove(&item);
        }
        self.entry(new_folder, InventoryOwner::Agent)
            .child_items
            .insert(item);
    }

    /// Overwrites the flags of a known item (the `ChangeInventoryItemFlags`
    /// mutation), leaving the index untouched (flags do not affect parentage).
    pub(crate) fn set_item_flags(&mut self, item: InventoryKey, flags: u32) {
        self.dirty = true;
        if let Some(payload) = self.items.get_mut(&item) {
            payload.flags = flags;
            let folder = payload.folder_id;
            self.note_change(folder);
        }
    }

    /// Recursively drops a folder's descendents — its items and its sub-folders
    /// (whole subtrees) — leaving the folder's own (now-empty) entry in place.
    pub(crate) fn purge_descendents(&mut self, folder: InventoryFolderKey) {
        self.dirty = true;
        self.note_change(folder);
        let Some((child_folders, child_items)) = self
            .folders
            .get(&folder)
            .map(|entry| (entry.child_folders.clone(), entry.child_items.clone()))
        else {
            return;
        };
        for item in &child_items {
            self.items.remove(item);
        }
        for sub in &child_folders {
            self.purge_descendents(*sub);
            self.folders.remove(sub);
        }
        if let Some(entry) = self.folders.get_mut(&folder) {
            entry.child_items.clear();
            entry.child_folders.clear();
        }
    }

    /// Removes a folder and its descendents, unlinking it from its parent's
    /// child set.
    pub(crate) fn remove_folder(&mut self, folder: InventoryFolderKey) {
        self.dirty = true;
        self.purge_descendents(folder);
        let parent = self
            .folders
            .get(&folder)
            .and_then(|entry| entry.folder.as_ref())
            .and_then(|payload| payload.parent_id);
        self.folders.remove(&folder);
        if let Some(parent) = parent {
            self.note_change(parent);
            if let Some(parent) = self.folders.get_mut(&parent) {
                parent.child_folders.remove(&folder);
            }
        }
    }

    /// Removes an item, unlinking it from its containing folder's child set.
    pub(crate) fn remove_item(&mut self, item: InventoryKey) {
        self.dirty = true;
        if let Some(payload) = self.items.remove(&item) {
            self.note_change(payload.folder_id);
            if let Some(folder) = self.folders.get_mut(&payload.folder_id) {
                folder.child_items.remove(&item);
            }
        }
    }

    /// Folds one folder's descendents reply into the model, unless it is older
    /// than what the model holds.
    ///
    /// A reply is stale when the folder changed while its request was in
    /// flight, or when it states a version below the one held — an AIS3 reply
    /// advanced it in the meantime. Folded, a stale reply would put back what
    /// was removed and move the version backwards, the Current Outfit Folder's
    /// included. It is dropped instead. When it was the answer to the fetch in
    /// flight, the folder returns to [`Unknown`](FolderState::Unknown) to be
    /// fetched again, and the refusal counts against the folder's retry
    /// budget: once that is spent the reply is folded anyway, so a grid whose
    /// versions disagree across channels costs a few fetches, not an endless
    /// loop. The other packets of a refused UDP reply are refused with it.
    ///
    /// A current reply that lists the whole folder
    /// ([`complete`](DescendentsReply::complete)) also drops the items and
    /// sub-folders the model holds there but the reply no longer names: they
    /// were moved or deleted somewhere this model did not hear of.
    pub(crate) fn fold_descendents(
        &mut self,
        reply: DescendentsReply<'_>,
        owner: InventoryOwner,
    ) -> DescendentsFold {
        if let Some(entry) = self.folders.get_mut(&reply.folder) {
            let fetching = matches!(entry.state, FolderState::Fetching);
            let behind = entry
                .folder
                .as_ref()
                .is_some_and(|payload| reply.version < payload.version);
            let rest_of_refused = !fetching && entry.refused_version == Some(reply.version);
            if entry.changed_while_fetching || behind || rest_of_refused {
                if !fetching {
                    return DescendentsFold::Stale;
                }
                let failures = entry.fetch_failures.saturating_add(1);
                if failures < crate::INVENTORY_FETCH_MAX_ATTEMPTS {
                    entry.state = FolderState::Unknown;
                    entry.fetch_deadline = None;
                    entry.fetch_failures = failures;
                    entry.changed_while_fetching = false;
                    entry.refused_version = Some(reply.version);
                    return DescendentsFold::Stale;
                }
            }
        }
        for folder in reply.folders {
            self.cache_folder(folder.clone(), owner);
        }
        for item in reply.items {
            self.cache_item(item.clone(), owner);
        }
        if reply.complete
            && let Some(entry) = self.folders.get(&reply.folder)
        {
            let listed_items: BTreeSet<InventoryKey> =
                reply.items.iter().map(|item| item.item_id).collect();
            let listed_folders: BTreeSet<InventoryFolderKey> = reply
                .folders
                .iter()
                .map(|folder| folder.folder_id)
                .collect();
            let gone_items: Vec<InventoryKey> = entry
                .child_items
                .difference(&listed_items)
                .copied()
                .collect();
            let gone_folders: Vec<InventoryFolderKey> = entry
                .child_folders
                .difference(&listed_folders)
                .copied()
                .collect();
            for item in gone_items {
                self.remove_item(item);
            }
            for folder in gone_folders {
                self.remove_folder(folder);
            }
        }
        self.mark_folder_loaded(reply.folder, reply.version, owner);
        DescendentsFold::Applied
    }

    // ---- background-fetch scheduling (B6) -----------------------------------

    /// The number of folders with a descendents request in flight
    /// ([`Fetching`](FolderState::Fetching)) across both trees — the in-flight
    /// count the background scheduler measures its budget against.
    fn fetching_count(&self) -> usize {
        self.folders
            .values()
            .filter(|entry| matches!(entry.state, FolderState::Fetching))
            .count()
    }

    /// The next batch of [`Unknown`](FolderState::Unknown) folders to fetch: a
    /// breadth-first walk from each root over the child-folder index, taking
    /// unfetched folders up to the in-flight budget (`max_in_flight` minus the
    /// folders already [`Fetching`](FolderState::Fetching)) and flipping each
    /// returned folder to `Fetching`. Returns an empty batch when the budget is
    /// exhausted or nothing is `Unknown`. The walk descends *through*
    /// already-`Fetching`/`Loaded`/`Failed` folders to reach deeper `Unknown`
    /// ones, so a later call — after the issued replies fold in and seed their
    /// children `Unknown` — continues the crawl one level deeper. Mirrors
    /// Firestorm's bounded-in-flight
    /// `LLInventoryModelBackgroundFetch::bulkFetch`.
    ///
    /// Each returned folder's stall deadline is armed at `now`, so a reply that
    /// never arrives releases its in-flight slot again
    /// ([`expire_stalled_fetches`](Self::expire_stalled_fetches)) instead of
    /// pinning the budget at zero for the rest of the session.
    pub(crate) fn next_fetch_batch(
        &mut self,
        max_in_flight: usize,
        now: Instant,
    ) -> Vec<InventoryFolderKey> {
        let slots = max_in_flight.saturating_sub(self.fetching_count());
        if slots == 0 {
            return Vec::new();
        }
        let mut batch = Vec::new();
        let mut queue: VecDeque<InventoryFolderKey> = VecDeque::new();
        let mut seen: BTreeSet<InventoryFolderKey> = BTreeSet::new();
        for root in [self.agent_root, self.library_root].into_iter().flatten() {
            if seen.insert(root) {
                queue.push_back(root);
            }
        }
        while let Some(key) = queue.pop_front() {
            let Some(entry) = self.folders.get(&key) else {
                continue;
            };
            if matches!(entry.state, FolderState::Unknown) {
                batch.push(key);
            }
            for child in &entry.child_folders {
                if seen.insert(*child) {
                    queue.push_back(*child);
                }
            }
            if batch.len() >= slots {
                break;
            }
        }
        for key in &batch {
            if let Some(entry) = self.folders.get_mut(key) {
                entry.start_fetch(now);
            }
        }
        batch
    }

    /// Flips a known folder to [`Fetching`](FolderState::Fetching) — an on-demand
    /// contents request issued for it outside the background crawl (so the
    /// scheduler will not re-pick it and the completion query reflects it) — and
    /// arms its stall deadline at `now`. A no-op for a folder not in the model
    /// (the request still goes out, but there is no entry to track yet).
    ///
    /// A folder the crawl has given up on ([`Failed`](FolderState::Failed)) gets
    /// a **fresh** retry budget here: this path is caller-driven (a user opening
    /// the folder, an explicit
    /// [`Command::FetchInventoryFolders`](crate::Command::FetchInventoryFolders)),
    /// so it is a new decision to fetch rather than a continuation of the series
    /// that failed. Every other state keeps its running failure count.
    pub(crate) fn mark_folder_fetching(&mut self, folder: InventoryFolderKey, now: Instant) {
        if let Some(entry) = self.folders.get_mut(&folder) {
            if matches!(entry.state, FolderState::Failed) {
                entry.clear_fetch();
            }
            entry.start_fetch(now);
        }
    }

    /// Returns every folder whose in-flight descendents request has passed its
    /// stall deadline to a fetchable state, with the state each was moved to:
    /// [`Unknown`](FolderState::Unknown) while its retry budget holds (the crawl
    /// picks it up again on the next sweep), or [`Failed`](FolderState::Failed)
    /// once it has timed out
    /// [`INVENTORY_FETCH_MAX_ATTEMPTS`](crate::INVENTORY_FETCH_MAX_ATTEMPTS)
    /// times.
    ///
    /// Without this a lost or failed reply — a dropped UDP request, a CAPS POST
    /// that errored out, a folder the simulator never answers — would strand its
    /// folder `Fetching` for the rest of the session, and
    /// `max_in_flight` such folders would pin
    /// [`next_fetch_batch`](Self::next_fetch_batch)'s budget at zero, deadlocking
    /// the whole background crawl. Mirrors Firestorm's per-category
    /// `mDescendentsRequested` expiry plus its `MAX_FETCH_RETRIES` give-up.
    pub(crate) fn expire_stalled_fetches(
        &mut self,
        now: Instant,
    ) -> Vec<(InventoryFolderKey, FolderState)> {
        let mut expired = Vec::new();
        for (key, entry) in &mut self.folders {
            if !matches!(entry.state, FolderState::Fetching)
                || !entry.fetch_deadline.is_some_and(|deadline| now >= deadline)
            {
                continue;
            }
            entry.fetch_deadline = None;
            entry.fetch_failures = entry.fetch_failures.saturating_add(1);
            entry.state = if entry.fetch_failures >= crate::INVENTORY_FETCH_MAX_ATTEMPTS {
                FolderState::Failed
            } else {
                FolderState::Unknown
            };
            expired.push((*key, entry.state));
        }
        expired
    }

    /// The earliest armed stall deadline across all in-flight folder fetches, so
    /// a runtime shell's idle sleep wakes in time to expire it.
    pub(crate) fn next_fetch_deadline(&self) -> Option<Instant> {
        self.folders
            .values()
            .filter_map(|entry| entry.fetch_deadline)
            .min()
    }

    /// Whether every folder of `owner` has its contents loaded — none is
    /// [`Unknown`](FolderState::Unknown), [`Fetching`](FolderState::Fetching) or
    /// [`Failed`](FolderState::Failed).
    /// The background-crawl completion signal (mirrors Firestorm
    /// `isEverythingFetched`). Vacuously true before any folder of that owner is
    /// known.
    pub(crate) fn fully_loaded(&self, owner: InventoryOwner) -> bool {
        !self
            .folders
            .values()
            .any(|entry| entry.owner == owner && !matches!(entry.state, FolderState::Loaded { .. }))
    }

    // ---- cache snapshot & skeleton merge (B5) -------------------------------

    /// The cacheable snapshot for one tree: every [`Loaded`](FolderState::Loaded)
    /// folder of `owner` whose metadata is present, together with the item
    /// payloads filed directly in those folders. `Unknown` / `Fetching` folders
    /// (and items under them) are skipped — only fully-fetched contents are worth
    /// persisting, matching Firestorm's `LLCanCache` (cache a folder iff its
    /// version is known, an item iff its parent is cacheable).
    pub(crate) fn cacheable_snapshot(
        &self,
        owner: InventoryOwner,
    ) -> (Vec<&InventoryFolder>, Vec<&InventoryItem>) {
        let mut folders = Vec::new();
        let mut items = Vec::new();
        for entry in self.folders.values() {
            if entry.owner != owner || !matches!(entry.state, FolderState::Loaded { .. }) {
                continue;
            }
            let Some(payload) = entry.folder.as_ref() else {
                continue;
            };
            folders.push(payload);
            for item in &entry.child_items {
                if let Some(item) = self.items.get(item) {
                    items.push(item);
                }
            }
        }
        (folders, items)
    }

    /// Reconciles the held `owner` tree against the authoritative login skeleton,
    /// returning the folders that still need a contents fetch (the
    /// [`Unknown`](FolderState::Unknown) set — the initial background-fetch queue).
    /// Run **once per owner** (the agent skeleton against the agent tree, the
    /// library skeleton against the library tree); only folders of `owner` are
    /// touched, so the other tree is left intact. Mirrors Firestorm
    /// `LLInventoryModel::loadSkeleton`:
    ///
    /// 1. A cached folder present in the skeleton with an **equal** version keeps
    ///    its loaded contents and stays [`Loaded`](FolderState::Loaded).
    /// 2. A version **mismatch** (or a skeleton folder absent from the cache) marks
    ///    the folder [`Unknown`](FolderState::Unknown), dropping any stale cached
    ///    contents beneath it, and queues it for refetch.
    /// 3. A cached folder of `owner` **absent from the skeleton** was deleted
    ///    server-side and is removed (with its subtree).
    ///
    /// Items survive only under a folder that stayed `Loaded` (a now-`Unknown`
    /// folder's items are purged in step 2). Merging against an empty cache marks
    /// every skeleton folder `Unknown` — a full refetch.
    pub(crate) fn merge_skeleton(
        &mut self,
        skeleton: &[InventoryFolder],
        owner: InventoryOwner,
    ) -> Vec<InventoryFolderKey> {
        let skeleton_ids: BTreeSet<InventoryFolderKey> =
            skeleton.iter().map(|folder| folder.folder_id).collect();

        // (3) Drop cached folders of this owner that the skeleton no longer lists.
        let deleted: Vec<InventoryFolderKey> = self
            .folders
            .iter()
            .filter(|(key, entry)| entry.owner == owner && !skeleton_ids.contains(key))
            .map(|(key, _)| *key)
            .collect();
        for folder in deleted {
            self.remove_folder(folder);
        }

        // (1)/(2) Per skeleton folder, keep its contents iff the cached version
        // matches; otherwise mark it `Unknown` and queue it.
        let mut needing_fetch = Vec::new();
        for folder in skeleton {
            let key = folder.folder_id;
            let keep = matches!(
                self.folders.get(&key).map(|entry| entry.state),
                Some(FolderState::Loaded { version }) if version == folder.version
            );
            self.cache_folder(folder.clone(), owner);
            if keep {
                self.mark_folder_loaded(key, folder.version, owner);
            } else {
                self.purge_descendents(key);
                if let Some(entry) = self.folders.get_mut(&key) {
                    entry.state = FolderState::Unknown;
                    entry.clear_fetch();
                }
                needing_fetch.push(key);
            }
        }
        needing_fetch
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use sl_types::key::{AgentKey, InventoryFolderKey, InventoryKey, OwnerKey};
    use sl_wire::Permissions5;
    use uuid::Uuid;

    use super::{
        DescendentsFold, DescendentsReply, FolderState, Instant, Inventory, InventoryOwner,
    };
    use crate::types::{InventoryFolder, InventoryItem};

    /// A folder key from a small constant.
    fn fk(id: u128) -> InventoryFolderKey {
        InventoryFolderKey::from(Uuid::from_u128(id))
    }

    /// `base` advanced by `stalls` whole stall timeouts plus `extra_millis` — the
    /// clock the fetch-expiry tests drive, saturating at `base` on an (impossible)
    /// overflow.
    fn at(base: Instant, stalls: u32, extra_millis: u64) -> Instant {
        let offset = crate::INVENTORY_FETCH_TIMEOUT
            .saturating_mul(stalls)
            .saturating_add(std::time::Duration::from_millis(extra_millis));
        base.checked_add(offset).unwrap_or(base)
    }

    /// An item key from a small constant.
    fn ik(id: u128) -> InventoryKey {
        InventoryKey::from(Uuid::from_u128(id))
    }

    /// A skeleton-style folder under `parent` (`None` ⇒ root) at `version`.
    fn folder(id: u128, parent: Option<u128>, version: i32) -> InventoryFolder {
        InventoryFolder {
            folder_id: fk(id),
            parent_id: parent.map(fk),
            name: format!("folder-{id}"),
            folder_type: -1,
            version,
        }
    }

    /// A minimal item filed in `folder`; only the id, folder, and name carry
    /// meaningful values (the rest are nil/zero — the index logic ignores them).
    fn item(id: u128, folder: u128) -> InventoryItem {
        InventoryItem {
            item_id: ik(id),
            folder_id: fk(folder),
            name: format!("item-{id}"),
            description: String::new(),
            asset_id: Uuid::nil(),
            item_type: 0,
            inv_type: 0,
            flags: 0,
            sale_type: 0,
            sale_price: None,
            creation_date: 0,
            owner: OwnerKey::Agent(AgentKey::from(Uuid::from_u128(1))),
            last_owner_id: Uuid::nil(),
            creator_id: AgentKey::from(Uuid::from_u128(1)),
            group: None,
            permissions: Permissions5::empty(),
        }
    }

    /// The child folder ids of `parent`, as raw `u128`s, for terse assertions.
    fn child_folder_ids(inv: &Inventory, parent: u128) -> Vec<u128> {
        inv.children(fk(parent))
            .0
            .iter()
            .map(|folder| folder.folder_id.uuid().as_u128())
            .collect()
    }

    /// The child item ids of `parent`, as raw `u128`s.
    fn child_item_ids(inv: &Inventory, parent: u128) -> Vec<u128> {
        inv.children(fk(parent))
            .1
            .iter()
            .map(|item| item.item_id.uuid().as_u128())
            .collect()
    }

    /// A freshly-seeded folder is `Unknown`, indexed under its parent, and keeps
    /// the authoritative version it was cached with; a later child fold carrying
    /// `version 0` does not clobber that version or change the `Unknown` state.
    #[test]
    fn seed_marks_unknown_and_preserves_version() {
        let mut inv = Inventory::new();
        inv.cache_folder(folder(0xF0, None, 5), InventoryOwner::Agent);
        inv.cache_folder(folder(0xF1, Some(0xF0), 2), InventoryOwner::Agent);

        assert_eq!(inv.folder_state(fk(0xF0)), Some(FolderState::Unknown));
        assert_eq!(inv.folder_state(fk(0xF1)), Some(FolderState::Unknown));
        assert_eq!(inv.folder_owner(fk(0xF1)), Some(InventoryOwner::Agent));
        assert_eq!(child_folder_ids(&inv, 0xF0), vec![0xF1]);

        // A `version 0` re-fold (as a descendents reply lists sub-folders) keeps
        // both the stored version and the `Unknown` state.
        inv.cache_folder(folder(0xF1, Some(0xF0), 0), InventoryOwner::Agent);
        assert_eq!(inv.folder(fk(0xF1)).map(|f| f.version), Some(2));
        assert_eq!(inv.folder_state(fk(0xF1)), Some(FolderState::Unknown));
    }

    /// A child folded **before** its parent still links correctly: the parent's
    /// entry is created payload-less (reported absent until its metadata lands)
    /// but its child index is already populated.
    #[test]
    fn child_before_parent_links_via_placeholder() {
        let mut inv = Inventory::new();
        // Fold the child first; its parent 0xF0 is unknown so far.
        inv.cache_folder(folder(0xF1, Some(0xF0), 1), InventoryOwner::Agent);
        assert_eq!(inv.folder(fk(0xF0)), None); // parent metadata not here yet…
        assert_eq!(inv.folder_state(fk(0xF0)), Some(FolderState::Unknown)); // …but it's known
        assert_eq!(child_folder_ids(&inv, 0xF0), vec![0xF1]); // …and indexed

        // The parent's own metadata lands; the index is unchanged, payload appears.
        inv.cache_folder(folder(0xF0, None, 1), InventoryOwner::Agent);
        assert!(inv.folder(fk(0xF0)).is_some());
        assert_eq!(child_folder_ids(&inv, 0xF0), vec![0xF1]);
    }

    /// `mark_folder_loaded` flips a folder to `Loaded` at the reply version and
    /// writes that version into the payload, while its children stay `Unknown`.
    /// It works even for a folder whose own metadata has not arrived (a
    /// descendents reply preceding the skeleton entry).
    #[test]
    fn mark_loaded_sets_state_and_version() {
        let mut inv = Inventory::new();
        inv.cache_folder(folder(0xF0, None, 5), InventoryOwner::Agent);
        inv.cache_folder(folder(0xF1, Some(0xF0), 0), InventoryOwner::Agent);
        inv.cache_item(item(0xD1, 0xF0), InventoryOwner::Agent);
        inv.mark_folder_loaded(fk(0xF0), 7, InventoryOwner::Agent);

        assert_eq!(
            inv.folder_state(fk(0xF0)),
            Some(FolderState::Loaded { version: 7 })
        );
        assert_eq!(inv.folder(fk(0xF0)).map(|f| f.version), Some(7));
        assert_eq!(inv.folder_state(fk(0xF1)), Some(FolderState::Unknown));
        assert_eq!(child_folder_ids(&inv, 0xF0), vec![0xF1]);
        assert_eq!(child_item_ids(&inv, 0xF0), vec![0xD1]);

        // Loading a folder we have no metadata for yet records the state on a
        // payload-less entry (the descendents-before-skeleton case).
        inv.mark_folder_loaded(fk(0xBEEF), 3, InventoryOwner::Agent);
        assert_eq!(
            inv.folder_state(fk(0xBEEF)),
            Some(FolderState::Loaded { version: 3 })
        );
        assert_eq!(inv.folder(fk(0xBEEF)), None);
    }

    /// An in-place save rebinds the held item's asset and nothing else — and
    /// the folder's own listing hands the new asset back, because that listing
    /// *is* the held item. An item the model never saw is refused rather than
    /// invented from an id.
    #[test]
    fn rebind_item_asset_follows_a_save() {
        let mut inv = Inventory::new();
        inv.cache_folder(folder(0xF0, None, 1), InventoryOwner::Agent);
        inv.cache_item(item(0xD1, 0xF0), InventoryOwner::Agent);
        inv.clear_dirty();

        let saved = Uuid::from_u128(0x5A7E_D000);
        assert!(inv.rebind_item_asset(ik(0xD1), saved));
        assert!(inv.is_dirty(), "a rebind must reach the disk cache");
        let held = inv.item(ik(0xD1));
        assert_eq!(held.map(|item| item.asset_id), Some(saved));
        // Only the asset moved: the row a viewer draws is otherwise untouched.
        assert_eq!(
            held.map(|item| item.name.clone()),
            Some("item-209".to_owned())
        );
        assert_eq!(held.map(|item| item.folder_id), Some(fk(0xF0)));
        // And the page a folder query is answered from is the same item, so a
        // re-open after the save fetches the asset the save wrote.
        assert_eq!(
            inv.children(fk(0xF0))
                .1
                .iter()
                .map(|item| item.asset_id)
                .collect::<Vec<Uuid>>(),
            vec![saved]
        );

        // A no-op rebind is not a write.
        inv.clear_dirty();
        assert!(inv.rebind_item_asset(ik(0xD1), saved));
        assert!(
            !inv.is_dirty(),
            "rebinding to the same asset dirtied the cache"
        );

        // An unheld item cannot be rebound: there is no row to point anywhere.
        assert!(!inv.rebind_item_asset(ik(0xDEAD), saved));
        assert_eq!(inv.item(ik(0xDEAD)), None);
    }

    /// Re-parenting a folder and moving an item both relink the child index:
    /// the entry leaves its old parent's set and joins the new one.
    #[test]
    fn reparent_and_move_relink_index() {
        let mut inv = Inventory::new();
        inv.cache_folder(folder(0xF0, None, 1), InventoryOwner::Agent);
        inv.cache_folder(folder(0xF1, Some(0xF0), 1), InventoryOwner::Agent);
        inv.cache_folder(folder(0xF2, Some(0xF0), 1), InventoryOwner::Agent);
        inv.cache_item(item(0xD1, 0xF1), InventoryOwner::Agent);

        // Re-parent F2 under F1.
        inv.reparent_folder(fk(0xF2), fk(0xF1));
        assert_eq!(child_folder_ids(&inv, 0xF0), vec![0xF1]);
        assert_eq!(child_folder_ids(&inv, 0xF1), vec![0xF2]);
        assert_eq!(
            inv.folder(fk(0xF2)).and_then(|f| f.parent_id),
            Some(fk(0xF1))
        );

        // Move the item from F1 to F2, renaming it.
        inv.move_item(ik(0xD1), fk(0xF2), "renamed");
        assert!(child_item_ids(&inv, 0xF1).is_empty());
        assert_eq!(child_item_ids(&inv, 0xF2), vec![0xD1]);
        assert_eq!(
            inv.item(ik(0xD1)).map(|i| i.name.clone()),
            Some("renamed".to_owned())
        );
    }

    /// Removing a folder drops it and its whole subtree and unlinks it from its
    /// parent; removing an item unlinks it from its folder.
    #[test]
    fn remove_drops_subtree_and_unlinks() {
        let mut inv = Inventory::new();
        inv.cache_folder(folder(0xF0, None, 1), InventoryOwner::Agent);
        inv.cache_folder(folder(0xF1, Some(0xF0), 1), InventoryOwner::Agent);
        inv.cache_folder(folder(0xF2, Some(0xF1), 1), InventoryOwner::Agent);
        inv.cache_item(item(0xD1, 0xF2), InventoryOwner::Agent);
        inv.cache_item(item(0xD2, 0xF0), InventoryOwner::Agent);

        // Removing F1 takes F2 and the item beneath it with it.
        inv.remove_folder(fk(0xF1));
        assert!(child_folder_ids(&inv, 0xF0).is_empty());
        assert_eq!(inv.folder(fk(0xF2)), None);
        assert_eq!(inv.item(ik(0xD1)), None);
        assert_eq!(inv.folder_state(fk(0xF1)), None);

        // The unrelated item under the root survives, then unlinks on removal.
        assert_eq!(child_item_ids(&inv, 0xF0), vec![0xD2]);
        inv.remove_item(ik(0xD2));
        assert!(child_item_ids(&inv, 0xF0).is_empty());
        assert_eq!(inv.item(ik(0xD2)), None);
    }

    /// The background scheduler drains an all-`Unknown` tree breadth-first over
    /// bounded batches: each batch flips at most `max_in_flight` folders to
    /// `Fetching`, and once the issued folders fold in `Loaded` the next batch
    /// descends a level deeper, until the tree is fully `Loaded`.
    #[test]
    fn background_fetch_drains_over_bounded_batches() {
        let mut inv = Inventory::new();
        inv.set_agent_root(Some(fk(0xF0)));
        inv.cache_folder(folder(0xF0, None, 1), InventoryOwner::Agent);
        inv.cache_folder(folder(0xF1, Some(0xF0), 1), InventoryOwner::Agent);
        inv.cache_folder(folder(0xF2, Some(0xF0), 1), InventoryOwner::Agent);
        inv.cache_folder(folder(0xF3, Some(0xF1), 1), InventoryOwner::Agent);
        assert!(!inv.fully_loaded(InventoryOwner::Agent));

        // First sweep takes the bounded top of the tree (root + first child).
        let now = Instant::now();
        let batch = inv.next_fetch_batch(2, now);
        assert_eq!(
            batch,
            vec![fk(0xF0), fk(0xF1)],
            "BFS from the root, bounded at two in flight"
        );
        assert_eq!(inv.folder_state(fk(0xF0)), Some(FolderState::Fetching));
        assert_eq!(inv.folder_state(fk(0xF1)), Some(FolderState::Fetching));
        // The budget is full, so a second call returns nothing until replies land.
        assert!(inv.next_fetch_batch(2, now).is_empty());

        // The two replies fold in: the fetched folders become `Loaded`.
        inv.mark_folder_loaded(fk(0xF0), 1, InventoryOwner::Agent);
        inv.mark_folder_loaded(fk(0xF1), 1, InventoryOwner::Agent);

        // The next sweep descends past the now-`Loaded` folders to the deeper
        // `Unknown` ones.
        let batch = inv.next_fetch_batch(2, now);
        assert_eq!(batch, vec![fk(0xF2), fk(0xF3)]);
        inv.mark_folder_loaded(fk(0xF2), 1, InventoryOwner::Agent);
        inv.mark_folder_loaded(fk(0xF3), 1, InventoryOwner::Agent);

        assert!(inv.next_fetch_batch(2, now).is_empty());
        assert!(inv.fully_loaded(InventoryOwner::Agent));
    }

    /// Replies that never arrive do **not** deadlock the crawl: once the whole
    /// in-flight budget is handed out and every reply is lost, the stall deadline
    /// returns those folders to `Unknown` and the very next sweep re-issues them.
    /// Before the per-entry deadline existed, `slots` stayed pinned at zero for
    /// the rest of the session and the tree never finished loading.
    #[test]
    fn a_lost_reply_frees_its_in_flight_slot() {
        let mut inv = Inventory::new();
        inv.set_agent_root(Some(fk(0xF0)));
        inv.cache_folder(folder(0xF0, None, 1), InventoryOwner::Agent);
        inv.cache_folder(folder(0xF1, Some(0xF0), 1), InventoryOwner::Agent);
        inv.cache_folder(folder(0xF2, Some(0xF0), 1), InventoryOwner::Agent);

        // The whole budget goes out at once, and nothing ever replies.
        let start = Instant::now();
        assert_eq!(inv.next_fetch_batch(2, start), vec![fk(0xF0), fk(0xF1)]);
        assert_eq!(
            inv.next_fetch_deadline(),
            Some(at(start, 1, 0)),
            "the shell is told when to wake and reclaim the slots"
        );
        assert!(
            inv.next_fetch_batch(2, start).is_empty(),
            "the budget is full while both requests are in flight"
        );

        // A moment before the deadline nothing is reclaimed…
        assert!(inv.expire_stalled_fetches(at(start, 0, 1)).is_empty());
        assert!(inv.next_fetch_batch(2, at(start, 0, 1)).is_empty());

        // …and at the deadline both stalled folders come back as `Unknown`, with
        // their retry budget merely dented.
        assert_eq!(
            inv.expire_stalled_fetches(at(start, 1, 0)),
            vec![
                (fk(0xF0), FolderState::Unknown),
                (fk(0xF1), FolderState::Unknown),
            ]
        );
        assert_eq!(inv.folder_state(fk(0xF0)), Some(FolderState::Unknown));

        // The next sweep re-issues them — the crawl is running again.
        assert_eq!(
            inv.next_fetch_batch(2, at(start, 1, 0)),
            vec![fk(0xF0), fk(0xF1)]
        );

        // A reply that does land clears the folder's stall bookkeeping outright:
        // it is `Loaded`, and a later expiry pass leaves it alone.
        inv.mark_folder_loaded(fk(0xF0), 1, InventoryOwner::Agent);
        assert_eq!(
            inv.expire_stalled_fetches(at(start, 2, 0)),
            vec![(fk(0xF1), FolderState::Unknown)],
            "only the still-in-flight folder expires"
        );
        assert_eq!(inv.next_fetch_deadline(), None, "nothing is in flight now");
    }

    /// A folder the simulator never answers is retried a bounded number of times
    /// and then given up on (`Failed`) rather than re-issued forever — Firestorm's
    /// `MAX_FETCH_RETRIES`. The give-up is terminal for the *scheduler* only: an
    /// explicit on-demand request starts a fresh budget.
    #[test]
    fn a_folder_that_never_answers_is_given_up_on() {
        let mut inv = Inventory::new();
        inv.set_agent_root(Some(fk(0xF0)));
        inv.cache_folder(folder(0xF0, None, 1), InventoryOwner::Agent);

        let start = Instant::now();
        for stall in 0..crate::INVENTORY_FETCH_MAX_ATTEMPTS {
            let issued = at(start, stall, 0);
            assert_eq!(
                inv.next_fetch_batch(4, issued),
                vec![fk(0xF0)],
                "attempt {stall} is issued"
            );
            let expired = at(start, stall.saturating_add(1), 0);
            assert_eq!(inv.expire_stalled_fetches(expired).len(), 1);
        }
        assert_eq!(
            inv.folder_state(fk(0xF0)),
            Some(FolderState::Failed),
            "the retry budget is spent"
        );

        // The scheduler leaves it alone from here — but it is not `Loaded`, so the
        // tree is honestly reported as incomplete.
        let after = at(start, crate::INVENTORY_FETCH_MAX_ATTEMPTS, 0);
        assert!(inv.next_fetch_batch(4, after).is_empty());
        assert!(!inv.fully_loaded(InventoryOwner::Agent));

        // An explicit request (a user opening the folder) tries again with a full
        // budget: one stall puts it back to `Unknown`, not straight to `Failed`.
        inv.mark_folder_fetching(fk(0xF0), after);
        assert_eq!(inv.folder_state(fk(0xF0)), Some(FolderState::Fetching));
        assert_eq!(
            inv.expire_stalled_fetches(at(
                start,
                crate::INVENTORY_FETCH_MAX_ATTEMPTS.saturating_add(1),
                0
            )),
            vec![(fk(0xF0), FolderState::Unknown)]
        );
    }

    /// An on-demand fetch flips exactly its one folder to `Fetching`, leaving the
    /// rest `Unknown`; the background scheduler then skips that in-flight folder
    /// but still picks up the others.
    #[test]
    fn on_demand_fetch_marks_single_folder() {
        let mut inv = Inventory::new();
        inv.set_agent_root(Some(fk(0xF0)));
        inv.cache_folder(folder(0xF0, None, 1), InventoryOwner::Agent);
        inv.cache_folder(folder(0xF1, Some(0xF0), 1), InventoryOwner::Agent);
        inv.cache_folder(folder(0xF2, Some(0xF0), 1), InventoryOwner::Agent);

        let now = Instant::now();
        inv.mark_folder_fetching(fk(0xF1), now);
        assert_eq!(inv.folder_state(fk(0xF1)), Some(FolderState::Fetching));
        assert_eq!(inv.folder_state(fk(0xF0)), Some(FolderState::Unknown));
        assert_eq!(inv.folder_state(fk(0xF2)), Some(FolderState::Unknown));

        // The scheduler skips the in-flight folder but sweeps up the rest.
        let batch = inv.next_fetch_batch(10, now);
        assert_eq!(batch, vec![fk(0xF0), fk(0xF2)]);
        assert!(!batch.contains(&fk(0xF1)));
    }

    /// The agent and Library trees share one store but stay queryable apart: each
    /// root records its own owner, the cacheable snapshot of one owner never
    /// includes the other's folders, and the Library owner id is held for fetches.
    #[test]
    fn agent_and_library_trees_query_apart() {
        let mut inv = Inventory::new();
        inv.set_agent_root(Some(fk(0xA0)));
        inv.set_library_root(Some(fk(0xB0)));
        inv.set_library_owner(Some(OwnerKey::Agent(AgentKey::from(Uuid::from_u128(0xAB)))));
        inv.cache_folder(folder(0xA0, None, 1), InventoryOwner::Agent);
        inv.cache_folder(folder(0xB0, None, 3), InventoryOwner::Library);
        inv.cache_item(item(0xD1, 0xB0), InventoryOwner::Library);
        inv.mark_folder_loaded(fk(0xA0), 1, InventoryOwner::Agent);
        inv.mark_folder_loaded(fk(0xB0), 3, InventoryOwner::Library);

        assert_eq!(inv.folder_owner(fk(0xA0)), Some(InventoryOwner::Agent));
        assert_eq!(inv.folder_owner(fk(0xB0)), Some(InventoryOwner::Library));
        assert_eq!(
            inv.library_owner(),
            Some(OwnerKey::Agent(AgentKey::from(Uuid::from_u128(0xAB))))
        );

        // Each owner's cacheable snapshot is its tree alone.
        let (agent_folders, agent_items) = inv.cacheable_snapshot(InventoryOwner::Agent);
        assert_eq!(agent_folders.len(), 1);
        assert_eq!(agent_folders.first().map(|f| f.folder_id), Some(fk(0xA0)));
        assert!(agent_items.is_empty());
        let (lib_folders, lib_items) = inv.cacheable_snapshot(InventoryOwner::Library);
        assert_eq!(lib_folders.len(), 1);
        assert_eq!(lib_folders.first().map(|f| f.folder_id), Some(fk(0xB0)));
        assert_eq!(lib_items.len(), 1);

        // Completion is tracked per owner.
        assert!(inv.fully_loaded(InventoryOwner::Agent));
        assert!(inv.fully_loaded(InventoryOwner::Library));
    }

    /// Allocated callback ids are monotonic and never zero (wrapping past
    /// `u32::MAX` skips zero).
    #[test]
    fn callback_ids_are_monotonic_nonzero() {
        let mut inv = Inventory::new();
        let first = inv.next_callback();
        let second = inv.next_callback();
        assert_eq!(first.get(), 1);
        assert_eq!(second.get(), 2);
    }

    /// A descendents reply listing `folders` and `items` of folder `id` at
    /// `version`, whole when `complete`.
    fn reply<'reply>(
        id: u128,
        version: i32,
        folders: &'reply [InventoryFolder],
        items: &'reply [InventoryItem],
        complete: bool,
    ) -> DescendentsReply<'reply> {
        DescendentsReply {
            folder: fk(id),
            version,
            folders,
            items,
            complete,
        }
    }

    /// A model holding folder `0xF0` at version 4 with items `0xD1` and `0xD2`,
    /// loaded, and a fetch of it now in flight.
    fn fetching_outfit(now: Instant) -> Inventory {
        let mut inv = Inventory::new();
        inv.cache_folder(folder(0xF0, None, 4), InventoryOwner::Agent);
        let held = [item(0xD1, 0xF0), item(0xD2, 0xF0)];
        let fold = inv.fold_descendents(reply(0xF0, 4, &[], &held, true), InventoryOwner::Agent);
        assert_eq!(fold, DescendentsFold::Applied);
        inv.mark_folder_fetching(fk(0xF0), now);
        inv
    }

    /// The audit's bad order: a link is removed while the folder's fetch is in
    /// flight, and the reply, sent before the removal, lands after it. It is
    /// refused rather than putting the link back, and the folder goes back to
    /// the crawl; the next reply is current and is folded.
    #[test]
    fn a_reply_overtaken_by_a_removal_is_refused() {
        let now = Instant::now();
        let mut inv = fetching_outfit(now);
        inv.remove_item(ik(0xD2));

        let before = [item(0xD1, 0xF0), item(0xD2, 0xF0)];
        let fold = inv.fold_descendents(reply(0xF0, 4, &[], &before, true), InventoryOwner::Agent);
        assert_eq!(fold, DescendentsFold::Stale);
        assert_eq!(child_item_ids(&inv, 0xF0), vec![0xD1], "the link came back");
        assert_eq!(inv.folder_state(fk(0xF0)), Some(FolderState::Unknown));

        inv.mark_folder_fetching(fk(0xF0), now);
        let after = [item(0xD1, 0xF0)];
        let fold = inv.fold_descendents(reply(0xF0, 5, &[], &after, true), InventoryOwner::Agent);
        assert_eq!(fold, DescendentsFold::Applied);
        assert_eq!(
            inv.folder_state(fk(0xF0)),
            Some(FolderState::Loaded { version: 5 })
        );
    }

    /// An AIS3 reply that advances a folder mid-fetch moves its version on at
    /// once; the older fetch reply cannot move it back.
    #[test]
    fn a_reply_older_than_an_ais_update_is_refused() {
        let now = Instant::now();
        let mut inv = fetching_outfit(now);
        inv.invalidate_folder(fk(0xF0), 6);
        assert_eq!(inv.folder(fk(0xF0)).map(|f| f.version), Some(6));

        let old = [item(0xD1, 0xF0), item(0xD2, 0xF0)];
        let fold = inv.fold_descendents(reply(0xF0, 5, &[], &old, true), InventoryOwner::Agent);
        assert_eq!(fold, DescendentsFold::Stale);
        assert_eq!(inv.folder(fk(0xF0)).map(|f| f.version), Some(6));
    }

    /// A current reply that lists the whole folder drops what it no longer
    /// names, items and sub-folders alike; one packet of a UDP reply lists
    /// only part of the folder and drops nothing.
    #[test]
    fn a_complete_reply_prunes_what_it_omits() {
        let now = Instant::now();
        let mut inv = Inventory::new();
        inv.cache_folder(folder(0xF0, None, 4), InventoryOwner::Agent);
        inv.cache_folder(folder(0xF1, Some(0xF0), 1), InventoryOwner::Agent);
        inv.cache_item(item(0xD1, 0xF0), InventoryOwner::Agent);
        inv.cache_item(item(0xD2, 0xF0), InventoryOwner::Agent);
        inv.mark_folder_fetching(fk(0xF0), now);

        let part = [item(0xD1, 0xF0)];
        let fold = inv.fold_descendents(reply(0xF0, 5, &[], &part, false), InventoryOwner::Agent);
        assert_eq!(fold, DescendentsFold::Applied);
        assert_eq!(child_item_ids(&inv, 0xF0), vec![0xD1, 0xD2]);
        assert_eq!(child_folder_ids(&inv, 0xF0), vec![0xF1]);

        inv.mark_folder_fetching(fk(0xF0), now);
        let fold = inv.fold_descendents(reply(0xF0, 6, &[], &part, true), InventoryOwner::Agent);
        assert_eq!(fold, DescendentsFold::Applied);
        assert_eq!(child_item_ids(&inv, 0xF0), vec![0xD1]);
        assert_eq!(child_folder_ids(&inv, 0xF0), Vec::<u128>::new());
        assert!(inv.item(ik(0xD2)).is_none());
    }

    /// The other packets of a refused UDP reply are refused with it, without
    /// spending the folder's retry budget.
    #[test]
    fn the_rest_of_a_refused_reply_is_refused_with_it() {
        let now = Instant::now();
        let mut inv = fetching_outfit(now);
        inv.remove_item(ik(0xD2));
        let first = [item(0xD1, 0xF0)];
        let second = [item(0xD2, 0xF0)];
        assert_eq!(
            inv.fold_descendents(reply(0xF0, 4, &[], &first, false), InventoryOwner::Agent),
            DescendentsFold::Stale
        );
        assert_eq!(
            inv.fold_descendents(reply(0xF0, 4, &[], &second, false), InventoryOwner::Agent),
            DescendentsFold::Stale
        );
        assert!(inv.item(ik(0xD2)).is_none());
        assert_eq!(
            inv.folders.get(&fk(0xF0)).map(|e| e.fetch_failures),
            Some(1)
        );
    }

    /// A grid whose versions disagree across channels must not make the folder
    /// refetch forever: once the retry budget is spent, the reply is folded.
    #[test]
    fn refusals_end_with_the_retry_budget() {
        let now = Instant::now();
        let mut inv = fetching_outfit(now);
        inv.invalidate_folder(fk(0xF0), 9);
        let listed = [item(0xD1, 0xF0)];
        let mut refusals = 0_u32;
        while inv.fold_descendents(reply(0xF0, 5, &[], &listed, true), InventoryOwner::Agent)
            == DescendentsFold::Stale
        {
            refusals = refusals.saturating_add(1);
            assert!(
                refusals < crate::INVENTORY_FETCH_MAX_ATTEMPTS,
                "it never gave in"
            );
            inv.mark_folder_fetching(fk(0xF0), now);
        }
        assert_eq!(
            refusals,
            crate::INVENTORY_FETCH_MAX_ATTEMPTS.saturating_sub(1)
        );
        assert_eq!(
            inv.folder_state(fk(0xF0)),
            Some(FolderState::Loaded { version: 5 })
        );
    }
}
