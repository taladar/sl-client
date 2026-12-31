//! The **inventory window** — the folder tree, the Everything / Recent / Worn
//! tabs, and the search bar (`viewer-inventory-folder-tree`,
//! `viewer-inventory-outfit-tab`, `viewer-inventory-search-filter`).
//!
//! A floating panel, toggled with `Ctrl+I`, that presents the agent's inventory
//! the way the reference viewer (Firestorm) does:
//!
//! - **Everything** — the folder **tree**: expand / collapse folders (per row,
//!   or all at once with the toolbar buttons), each item drawn with an **icon by
//!   its inventory type**. Folders come from the login-seeded skeleton, so the
//!   whole tree structure is known immediately; a folder's **items** are fetched
//!   lazily the first time it is expanded.
//! - **Recent** — items received since login (an inventory offer accepted, a
//!   copy, a give), newest first.
//! - **Worn** — the Current Outfit Folder's contents (the modern authoritative
//!   worn set on Second Life), falling back to the legacy `AgentWearables` set
//!   on a grid that does not populate the COF.
//! - **Search** — a text field that narrows the shown rows to items (and
//!   folders) whose name matches. Type-and-date filters are a follow-up
//!   (`viewer-inventory-search-filter`); this is the name filter.
//!
//! # It talks to the model, never the wire
//!
//! The whole window sits on the **high-level inventory bridge** in
//! `sl-client-bevy`: it sends [`Command::QueryInventoryFolders`] /
//! [`Command::QueryInventoryFolder`] and reads
//! [`SlSessionEvent::InventoryFolders`] / [`SlSessionEvent::InventoryFolderPage`]
//! and the push events. `QueryInventoryFolder` **auto-schedules a fetch through
//! the session's own background fetcher / disk cache** when a folder is not yet
//! loaded — so this module never touches a UDP message or a CAPS request itself,
//! and reuses the caching the session already does.
//!
//! # Virtualized, so size does not matter
//!
//! The tree is flattened to a linear list of visible rows and drawn through the
//! recycling [`crate::virtual_list`], so a 10 000-item inventory scrolls at the
//! cost of the viewport, not the item count. The flattening
//! (`InventoryModel::build_rows`) is a pure function tested in isolation; the
//! Bevy half only turns its output into pooled row entities.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use crate::skin_palette::SkinPalette;
use bevy::input_focus::tab_navigation::TabIndex;
use bevy::input_focus::{FocusCause, InputFocus};
use bevy::prelude::*;
use bevy::text::EditableText;
use sl_client_bevy::{
    AssetType, Command, FolderInfo, FolderState, FolderType, InventoryFolder, InventoryFolderKey,
    InventoryKey, InventoryType, ItemInfo, Permissions, SlCommand, SlEvent, SlSessionEvent, Uuid,
    Wearable, WearableType,
};

use crate::floater::{
    DeferredFloaterContent, FloaterCaps, FloaterHandle, FloaterSpec, spawn_floater,
};
use crate::i18n::Translated;
use crate::menu::{MenuCommand, MenuConditions, MenuDef, MenuItemDef};
use crate::ui::{UiPanelShown, UiRoot, UiScaffoldSystems, row};
use crate::ui_element::{ContentMayOverflow, ElementCx, TextMayClip, UiAction};
use crate::ui_font::UiFont;
use crate::ui_spawn::{self, ButtonSpec, UiLabel};
use crate::ui_tab::{DEFAULT_ELLIPSIS, TabPlacement, TabSpec, TabStrip, spawn_tab_strip};
use crate::ui_text::set_text;
use crate::virtual_list::{
    VirtualList, VirtualRow, VirtualViewport, amend_row_node, index_to_f32, layout_virtual_lists,
    spawn_specimen_row, spawn_virtual_scrollbar,
};
use bevy_flair::style::components::{ClassList, PseudoElementsSupport};
use sl_viewer_ui_core::double_click::DoubleClickWindow;
use sl_viewer_ui_core::glyph;
use sl_viewer_ui_core::semantic::{Busy, Expanded, Role, Semantic, sync_expanded};
use sl_viewer_ui_core::skin::{
    FOLDER_LABEL_CLASS, LIST_ROW_CLASS, LIST_SURFACE_CLASS, SELECTED_CLASS, TEXT_CLASS, role_class,
    set_state_class, set_state_class_on, text_role,
};
use sl_viewer_ui_core::ui_ellipsis::{RevealEllipsis, spawn_ellipsis_marker};

/// The uniform height of a tree row, in logical pixels. Drives the virtualized
/// list's windowing.
const ROW_HEIGHT: f32 = 22.0;

/// The height of a tree row whose parts are drawn at `font_size`: [`ROW_HEIGHT`]
/// at [`ROW_FONT_SIZE`], and in proportion above it, so a larger font's line
/// (and a tall emoji icon) stays inside its fixed-height row instead of
/// spilling into the rows above and below. Never less than [`ROW_HEIGHT`]: a
/// smaller font keeps the row a comfortable click target.
fn row_height(font_size: f32) -> f32 {
    ROW_HEIGHT.max((font_size * ROW_HEIGHT / ROW_FONT_SIZE).ceil())
}

/// Why a row's label clip may slice the name it holds: it is the row's
/// ellipsis cell, and the `…` marker beside it says the tail is hidden.
const LABEL_CLIP_REASON: &str =
    "an inventory row's name clips at the row's end behind its revealed `…` marker";

/// How far each tree depth level indents a row, in logical pixels.
const INDENT_PER_DEPTH: f32 = 16.0;

/// The minimum width of a row's expand-arrow column, in logical pixels. A
/// `min_width` (not a fixed width) so a folder's arrow and a leaf's blank align
/// the icons below them in the common case, while a wider glyph at a large font
/// grows the column rather than being clipped.
const ARROW_COL_WIDTH: f32 = 12.0;

/// The minimum width of a row's type-icon column, in logical pixels — a
/// `min_width`, so labels line up in the common case but a wide emoji glyph
/// grows the column instead of clipping.
const ICON_COL_WIDTH: f32 = 20.0;

/// The window's bounded width, in logical pixels — a bound, not a fixed size.
const PANEL_WIDTH: f32 = 340.0;

/// The scrolling viewport's height, in logical pixels. A **definite** height is
/// correct here — a scroll viewport is exactly the case the content-sizing
/// convention carves out, the way a text editor bounds its `visible_lines`.
const VIEWPORT_HEIGHT: f32 = 420.0;

/// The narrowest the floater's content area may be resized to, in logical pixels
/// — enough for the Everything / Recent / Worn tab row and the expand / collapse
/// toolbar to sit without being clipped.
const INVENTORY_MIN_WIDTH: f32 = 260.0;

/// The list viewport width, in logical pixels, below which a row's permission
/// decoration is drawn as initials rather than words ([`SuffixStyle`]).
///
/// **Where the number comes from.** At [`ROW_FONT_SIZE`] the widest decoration
/// — `(no copy) (no modify) (no transfer)`, every owner permission withheld —
/// shapes to about 231 logical px, and the fixed parts before the name (one
/// level of indent, the arrow and icon columns, the gaps between them and the
/// `…` marker) take another 83. A panel is therefore this wide before the words
/// leave the name the ~100 px that makes an item recognisable — which is well
/// past the window's own default width, so the common case is the initials and
/// the words are what a *widened* panel buys back.
///
/// Measured, not asserted: `the_threshold_is_where_the_words_stop_leaving_a_name`
/// shapes the real strings in the layout harness and fails if this drifts from
/// the boundary it names, so a changed row font moves the threshold loudly
/// rather than quietly.
const SUFFIX_ABBREVIATION_WIDTH: f32 = 420.0;

/// How much wider than [`SUFFIX_ABBREVIATION_WIDTH`] the panel must be dragged
/// before the words come back, in logical pixels.
///
/// A band rather than a single width, so a drag that rests on the threshold and
/// jitters by a pixel does not respell every row back and forth.
const SUFFIX_ABBREVIATION_HYSTERESIS: f32 = 8.0;

/// The shortest the floater's content area may be resized to, in logical pixels —
/// enough for the tabs, toolbar and search plus a few list rows.
const INVENTORY_MIN_HEIGHT: f32 = 200.0;

/// The most recent-tab entries to keep. Firestorm's Recent tab is likewise a
/// bounded running list of what arrived this session.
const RECENT_LIMIT: usize = 200;

/// The default page size requested for a folder's contents — large enough that a
/// normal folder arrives in one page (pagination past this is a follow-up).
const FOLDER_PAGE_LIMIT: usize = 4096;

/// How deep a folder walk may go before it gives up — the bound both the
/// upward parent chain (`InventoryModel::is_within`) and the downward tree
/// walks carry.
///
/// Real inventories nest nowhere near this deep (the reference viewer refuses
/// to move a folder past a far shallower limit), so the cap is a backstop for
/// data that should not exist rather than a display rule: the index itself
/// refuses a cycle-closing parent edge (`InventoryModel::link`), and this is
/// what keeps a walk finite even if a cycle longer than the bound slipped past
/// that refusal.
///
/// `pub` because the tree is walked outside this module too — the texture
/// picker draws its own folder tree from the same model and carries the same
/// bound.
pub const MAX_FOLDER_DEPTH: usize = 64;

/// A folder's sort key within its sibling list: its lowercased name, or the
/// empty string when the folder is not (yet) known.
fn sort_name(
    folders: &HashMap<InventoryFolderKey, FolderInfo>,
    folder: InventoryFolderKey,
) -> String {
    folders
        .get(&folder)
        .map(|info| info.name.to_lowercase())
        .unwrap_or_default()
}

/// The tree's own chrome text: ordinary body text, the primary role.
const CHROME_COLOR: Color = SkinPalette::FALLBACK.text_primary;

/// A row label's colour.
const LABEL_COLOR: Color = SkinPalette::FALLBACK.text_primary;

/// A row's trailing suffix colour (the permission / worn decorations) — dimmer
/// than the label, so the name stays the thing the eye reads first.
const SUFFIX_COLOR: Color = SkinPalette::FALLBACK.text_muted;

/// An inactive toolbar button background.
const BUTTON_BACKGROUND: Color = Color::srgb(0.13, 0.15, 0.20);

/// A button's border.
const BUTTON_BORDER: Color = Color::srgb(0.34, 0.40, 0.52);

/// The chrome font size, in logical pixels.
const CHROME_FONT_SIZE: f32 = 14.0;

/// A tree row's font size, in logical pixels.
const ROW_FONT_SIZE: f32 = 14.0;

/// The ellipsis shown on a truncated row label before any locale bundle has
/// resolved `i18n`'s `ui-ellipsis` — the Latin single ellipsis, matching the
/// table cells' and tab strips' default.
const FALLBACK_ELLIPSIS: &str = "\u{2026}";

/// The system that folds the inventory's events into [`InventoryModel`].
/// Whoever puts a folder just made into the model runs after it, because a
/// complete page of the parent removes the subfolders it does not list.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct InventoryIngest;

/// The plugin that owns the inventory window.
#[derive(Debug)]
pub struct InventoryPlugin;

impl Plugin for InventoryPlugin {
    /// Wire up the window: its resources, its spawn (after the scaffold root
    /// exists), and the systems that fold events into the model, react to the
    /// toolbar / search, rebuild the flattened view, and bind the pooled rows.
    fn build(&self, app: &mut App) {
        app.init_resource::<InventoryModel>()
            .init_resource::<InventoryState>()
            .init_resource::<InventoryView>()
            .init_resource::<PendingSkeletonMerge>()
            .init_resource::<SkeletonMergeBudget>()
            .init_resource::<InventorySelection>()
            .init_resource::<InlineRename>()
            .init_resource::<crate::inventory_actions::PendingFolderCopies>()
            .init_resource::<PendingReveal>()
            .init_resource::<SuffixStyle>()
            .add_message::<InventoryUiAction>()
            .add_message::<RevealInventoryItem>()
            .add_systems(
                Startup,
                spawn_inventory_panel.after(UiScaffoldSystems::SpawnRoot),
            )
            // The model half runs before the generic list recycles its pool (so a
            // rebuilt view / new item count is in place first); the row populate
            // and bind run after (so freshly-recycled rows exist to fill this
            // frame, no flicker).
            .add_systems(
                Update,
                (
                    refresh_inventory_on_show,
                    ingest_inventory.in_set(InventoryIngest),
                    crate::inventory_actions::follow_created_folders.after(ingest_inventory),
                    drain_skeleton_merge,
                    bridge_tab_selection,
                    route_gear_menu,
                    update_gear_conditions
                        .run_if(crate::floater::floater_shown(INVENTORY_FLOATER_ID)),
                    update_add_conditions
                        .run_if(crate::floater::floater_shown(INVENTORY_FLOATER_ID)),
                    apply_ui_actions,
                    read_search_field,
                    fetch_everything_while_searching,
                    rebuild_view.run_if(crate::floater::floater_shown(INVENTORY_FLOATER_ID)),
                    open_revealed_items,
                    apply_pending_reveal,
                )
                    .chain()
                    .before(layout_virtual_lists),
            )
            .add_systems(
                Update,
                (
                    populate_new_rows,
                    choose_suffix_style,
                    bind_rows,
                    paint_selection,
                    start_inline_rename,
                    drive_inline_rename,
                )
                    .chain()
                    .after(layout_virtual_lists),
            );
    }
}

// ---------------------------------------------------------------------------
// Model
// ---------------------------------------------------------------------------

/// The held inventory read-model that backs the window: the folder tree (from
/// the login skeleton), each expanded folder's fetched items, the recent and
/// worn sets, and the expand state.
///
/// Everything here is fed by the high-level bridge events; nothing here reaches
/// for the wire.
#[derive(Debug, Resource, Default)]
pub struct InventoryModel {
    /// Every known folder, by key.
    folders: HashMap<InventoryFolderKey, FolderInfo>,
    /// Child folder keys per parent, kept sorted by name.
    child_folders: HashMap<InventoryFolderKey, Vec<InventoryFolderKey>>,
    /// The tree roots (folders with no parent): the agent's "My Inventory" first,
    /// then the read-only "Library".
    roots: Vec<InventoryFolderKey>,
    /// Folders belonging to the read-only shared Library tree, distinct from the
    /// agent's own — the read-only flag a future context menu must honour (there
    /// are no mutation actions yet, so nothing is gated on it today).
    library_folders: HashSet<InventoryFolderKey>,
    /// The fetched items of each folder, by folder key.
    items: HashMap<InventoryFolderKey, Vec<ItemInfo>>,
    /// Folders whose contents have already been requested, so a re-expand does
    /// not re-request.
    requested: HashSet<InventoryFolderKey>,
    /// The currently expanded folders (Everything tab).
    expanded: HashSet<InventoryFolderKey>,
    /// Items received since login (Recent tab), newest first.
    recent: Vec<RecentItem>,
    /// Keys of items already in [`recent`](Self::recent), to dedupe re-pushes.
    recent_seen: HashSet<InventoryKey>,
    /// The Current Outfit Folder, once located in the skeleton.
    cof: Option<InventoryFolderKey>,
    /// The legacy worn-wearables set, a fallback for the Worn tab on grids that
    /// do not populate the COF.
    wearables: Vec<Wearable>,
    /// Whether the folder skeleton snapshot has arrived at least once.
    folders_loaded: bool,
    /// What the folders of the Marketplace Listings folder draw after their
    /// names ([`crate::marketplace`]).
    market_labels: HashMap<InventoryFolderKey, crate::marketplace::MarketLabel>,
    /// A folder left out of the tree: the Received Items folder while it is
    /// not shown there ([`crate::marketplace::inbox`]).
    hidden_folder: Option<InventoryFolderKey>,
    /// The animation overrider's `#AO` folder, told by `sl-viewer-ao`, and
    /// whether its subtree is locked against the inventory's own changes
    /// (`LockAOFolders`, the reference's `isLockedFolder`).
    ao_folder: Option<(InventoryFolderKey, bool)>,
    /// The wearable favorites' folder ([`crate::favorites_floater`]), and
    /// whether its subtree is locked likewise (`LockWearableFavoritesFolders`).
    favorites_folder: Option<(InventoryFolderKey, bool)>,
}

/// A Recent-tab entry: enough to draw the row, resolved from the pushed item.
#[derive(Debug, Clone)]
struct RecentItem {
    /// The item key, for dedupe.
    key: InventoryKey,
    /// The item name.
    name: String,
    /// The inventory type, for the icon.
    inv_type: InventoryType,
    /// The item flags, whose low byte carries a wearable's sub-type for the
    /// per-`WearableType` icon.
    flags: u32,
}

impl InventoryModel {
    /// The animation overrider's `#AO` folder and whether it is locked.
    #[must_use]
    pub const fn ao_folder(&self) -> Option<(InventoryFolderKey, bool)> {
        self.ao_folder
    }

    /// Name the overrider's `#AO` folder, and lock its subtree against the
    /// inventory's own moves, renames, cuts, pastes and deletes or not.
    pub const fn set_ao_folder(&mut self, folder: Option<(InventoryFolderKey, bool)>) {
        self.ao_folder = folder;
    }

    /// The wearable favorites' folder and whether it is locked.
    #[must_use]
    pub const fn favorites_folder(&self) -> Option<(InventoryFolderKey, bool)> {
        self.favorites_folder
    }

    /// Name the wearable favorites' folder, and lock its subtree or not, as
    /// [`Self::set_ao_folder`] does.
    pub const fn set_favorites_folder(&mut self, folder: Option<(InventoryFolderKey, bool)>) {
        self.favorites_folder = folder;
    }

    /// Whether `folder` is a locked folder (`#AO` or the wearable favorites')
    /// or sits below one.
    #[must_use]
    pub fn is_locked(&self, folder: InventoryFolderKey) -> bool {
        [self.ao_folder, self.favorites_folder]
            .into_iter()
            .flatten()
            .any(|(top, locked)| locked && self.is_within(folder, top))
    }

    /// The child folders of `parent`, or an empty slice when it has none.
    fn children_of(&self, parent: InventoryFolderKey) -> &[InventoryFolderKey] {
        self.child_folders.get(&parent).map_or(&[], Vec::as_slice)
    }

    /// The held info of a folder, if known.
    #[must_use]
    pub fn folder_info(&self, folder: InventoryFolderKey) -> Option<&FolderInfo> {
        self.folders.get(&folder)
    }

    /// Find a loaded item anywhere in the tree by its key. A linear scan over
    /// the fetched folders — run on a click, not per frame, where the largest
    /// real inventory is cheap.
    #[must_use]
    pub fn find_item(&self, item: InventoryKey) -> Option<&ItemInfo> {
        self.items
            .values()
            .flat_map(|items| items.iter())
            .find(|info| info.item_id == item)
    }

    /// Point a loaded item at a **newly uploaded asset**, returning the folder
    /// it lives in (or `None` when the item is not loaded).
    ///
    /// Saving an edited asset writes a *new* asset and rebinds the item to it —
    /// the `Update*Inventory` capabilities answer with the new asset id, and so
    /// does a script upload. Until the model follows, every re-open of that
    /// item fetches the **old** asset: on Second Life the previous revision, and
    /// on OpenSim the one-byte placeholder a new notecard is created with, so a
    /// saved notecard reads back blank.
    ///
    /// Two callers, because grids differ about what a save answers with: this
    /// module rebinds when the upload reply names the item, and an **editor**
    /// rebinds from the item it saved when the reply does not (OpenSim's
    /// `UpdateNotecardAgentInventory` returns the new asset alone).
    pub fn rebind_asset(
        &mut self,
        item: InventoryKey,
        asset_id: Uuid,
    ) -> Option<InventoryFolderKey> {
        self.items.iter_mut().find_map(|(folder, items)| {
            items
                .iter_mut()
                .find(|info| info.item_id == item)
                .map(|info| {
                    info.asset_id = asset_id;
                    *folder
                })
        })
    }

    /// Whether a folder belongs to the read-only shared Library tree.
    #[must_use]
    pub fn is_library(&self, folder: InventoryFolderKey) -> bool {
        self.library_folders.contains(&folder)
    }

    /// The first folder of a given system type in the **agent's** tree (the
    /// Library may carry same-typed folders; those never win), e.g. the Trash
    /// or Lost And Found.
    #[must_use]
    pub fn folder_by_type(&self, folder_type: FolderType) -> Option<InventoryFolderKey> {
        self.folders
            .values()
            .filter(|info| !self.library_folders.contains(&info.folder_id))
            .find(|info| info.folder_type == folder_type)
            .map(|info| info.folder_id)
    }

    /// Whether `folder` is `ancestor` or sits anywhere below it — the check that
    /// stops a folder being moved into its own subtree, and that classifies a
    /// row as "inside the Trash". Walks the parent chain upward, bounded
    /// ([`MAX_FOLDER_DEPTH`]) against a (server-side impossible) parent cycle —
    /// which is also what lets the model's own linking call it to decide
    /// whether a parent edge would close one.
    #[must_use]
    pub fn is_within(&self, folder: InventoryFolderKey, ancestor: InventoryFolderKey) -> bool {
        let mut current = Some(folder);
        for _step in 0..MAX_FOLDER_DEPTH {
            let Some(key) = current else {
                return false;
            };
            if key == ancestor {
                return true;
            }
            current = self.folders.get(&key).and_then(|info| info.parent_id);
        }
        false
    }

    /// The agent's own root folder ("My Inventory") — the first non-Library
    /// root, the target of a right-click on the window's empty background.
    #[must_use]
    pub fn agent_root(&self) -> Option<InventoryFolderKey> {
        self.roots
            .iter()
            .copied()
            .find(|root| !self.library_folders.contains(root))
    }

    /// Every root folder — the agent's "My Inventory" first, then the Library
    /// root(s) — for a view that shows the whole tree (the texture picker's
    /// folder tree, `crate::ui_texture_picker`).
    #[must_use]
    pub fn roots(&self) -> &[InventoryFolderKey] {
        &self.roots
    }

    /// The read-only shared Library's root folder — the scope
    /// `rlvGetLibraryEnvironmentsFolder` searches, and the half of the tree the
    /// agent does not own.
    #[must_use]
    pub fn library_root(&self) -> Option<InventoryFolderKey> {
        self.roots
            .iter()
            .copied()
            .find(|root| self.library_folders.contains(root))
    }

    /// The first folder named `name` (exactly, case-sensitively) anywhere under
    /// `root`, breadth-first — `LLNameCategoryCollector`'s rule, which is how
    /// the library's `Environments` folder is found.
    ///
    /// Breadth-first rather than the reference's traversal order because ours has
    /// to be reproducible: `collectDescendentsIf` walks a hash map, so two runs
    /// can disagree about which of two same-named folders is `cats.front()`.
    #[must_use]
    pub fn folder_by_name_under(
        &self,
        root: InventoryFolderKey,
        name: &str,
    ) -> Option<InventoryFolderKey> {
        self.folder_by_name_outside(root, name, None)
    }

    /// [`folder_by_name_under`](Self::folder_by_name_under), never looking
    /// inside `excluded`'s subtree — `collectDescendentsIf` with
    /// `EXCLUDE_TRASH`, given the Trash.
    #[must_use]
    pub fn folder_by_name_outside(
        &self,
        root: InventoryFolderKey,
        name: &str,
        excluded: Option<InventoryFolderKey>,
    ) -> Option<InventoryFolderKey> {
        let mut queue = vec![root];
        let mut cursor = 0;
        while let Some(&current) = queue.get(cursor) {
            // `collectDescendentsIf` collects *descendants*: the root it is
            // given is never itself a candidate, however it is named.
            if cursor != 0
                && self
                    .folders
                    .get(&current)
                    .is_some_and(|info| info.name == name)
            {
                return Some(current);
            }
            queue.extend(
                self.children_of(current)
                    .iter()
                    .copied()
                    .filter(|child| Some(*child) != excluded),
            );
            cursor = cursor.saturating_add(1);
        }
        None
    }

    /// Every held folder named `name`, wherever it is.
    pub(crate) fn folders_named(&self, name: &str) -> HashSet<InventoryFolderKey> {
        self.folders
            .iter()
            .filter(|(_, info)| info.name == name)
            .map(|(key, _)| *key)
            .collect()
    }

    /// The legacy worn-wearables set, for the wear / take-off wiring.
    pub(crate) fn worn_wearables(&self) -> &[Wearable] {
        &self.wearables
    }

    /// State the legacy worn-wearables set, for a test's inventory.
    #[cfg(test)]
    pub(crate) fn set_worn(&mut self, wearables: Vec<Wearable>) {
        self.wearables = wearables;
    }

    /// The Current Outfit Folder's fetched contents (empty when unknown or not
    /// yet fetched) — the modern worn set, whose links mark items as worn.
    pub(crate) fn cof_items(&self) -> &[ItemInfo] {
        self.cof.map_or(&[], |cof| self.items_of(cof))
    }

    /// The Current Outfit Folder's key, once located in the skeleton — the
    /// folder the COF-link maintenance writes into.
    pub(crate) const fn cof_key(&self) -> Option<InventoryFolderKey> {
        self.cof
    }

    /// Whether a folder is currently expanded in the Everything tab.
    pub(crate) fn is_expanded(&self, folder: InventoryFolderKey) -> bool {
        self.expanded.contains(&folder)
    }

    /// Every **loaded** item in `folder`'s subtree (an unfetched folder's
    /// contents are unknown and simply absent). Drives the outfit-folder
    /// conditions and actions.
    pub(crate) fn subtree_items(&self, folder: InventoryFolderKey) -> Vec<&ItemInfo> {
        let mut out = Vec::new();
        self.collect_subtree_items(folder, 0, &mut out);
        out
    }

    /// The recursive half of [`subtree_items`](Self::subtree_items), bounded by
    /// [`MAX_FOLDER_DEPTH`] like every other downward walk.
    fn collect_subtree_items<'model>(
        &'model self,
        folder: InventoryFolderKey,
        depth: usize,
        out: &mut Vec<&'model ItemInfo>,
    ) {
        if depth >= MAX_FOLDER_DEPTH {
            return;
        }
        let child_depth = depth.saturating_add(1);
        for &child in self.children_of(folder) {
            self.collect_subtree_items(child, child_depth, out);
        }
        out.extend(self.items_of(folder));
    }

    /// The fetched items of `folder`, or an empty slice when none are loaded.
    fn items_of(&self, folder: InventoryFolderKey) -> &[ItemInfo] {
        self.items.get(&folder).map_or(&[], Vec::as_slice)
    }

    /// The fetched items of `folder` (empty when unfetched) — the crate-facing
    /// face of `items_of`, for the folder deep-copy walk.
    #[must_use]
    pub fn loaded_items_of(&self, folder: InventoryFolderKey) -> &[ItemInfo] {
        self.items_of(folder)
    }

    /// Every **loaded** item across the whole inventory — agent **and** library,
    /// every fetched folder — for a picker that lists items regardless of where
    /// they sit (the texture picker's grid).
    pub fn all_loaded_items(&self) -> impl Iterator<Item = &ItemInfo> {
        self.items.values().flatten()
    }

    /// The child folders of `folder` — the crate-facing face of
    /// `children_of`, for the folder deep-copy walk.
    #[must_use]
    pub fn child_folders_of(&self, folder: InventoryFolderKey) -> &[InventoryFolderKey] {
        self.children_of(folder)
    }

    /// Every folder of `folder`'s subtree (itself included), depth-first —
    /// the set a folder Copy prefetches so the eventual paste has contents to
    /// copy. A folder is enqueued once: this walk has no depth to bound, and a
    /// repeat would otherwise grow the queue forever.
    #[must_use]
    pub fn subtree_folders(&self, folder: InventoryFolderKey) -> Vec<InventoryFolderKey> {
        let mut out = vec![folder];
        let mut seen: HashSet<InventoryFolderKey> = HashSet::from([folder]);
        let mut cursor = 0;
        while let Some(&current) = out.get(cursor) {
            for &child in self.children_of(current) {
                if seen.insert(child) {
                    out.push(child);
                }
            }
            cursor = cursor.saturating_add(1);
        }
        out
    }

    /// Merge a batch of folders into the tree, updating the index **for the
    /// batch alone**.
    ///
    /// Merging rather than replacing is what lets the agent tree (from
    /// [`SlSessionEvent::InventoryFolders`]) and the Library tree (from
    /// [`SlSessionEvent::LibraryInventory`]) — which arrive from different
    /// events — coexist, and lets a fetched page fill in a Library subtree the
    /// login skeleton did not carry. `library` tags the batch as read-only shared
    /// Library folders. Also locates the Current Outfit Folder.
    ///
    /// Incremental on purpose: the login skeleton lands one budgeted chunk per
    /// frame (`drain_skeleton_merge`), and a merge that rebuilt the whole
    /// parent→children index would re-sort every sibling list in the inventory
    /// once per chunk — the chunking would buy nothing but repeats. Only the
    /// sibling lists this batch actually pushed into (or whose sort key it
    /// changed) are re-sorted, once, at the end.
    ///
    /// Public because the model outlives its floater: a headless fixture world
    /// carries this resource without the inventory window's plugin (which is
    /// what folds the skeleton events in), and the folder resolution the object
    /// pie's Take / Delete depend on has to be seedable there.
    pub fn merge_folders(&mut self, infos: &[FolderInfo], library: bool) {
        // `None` stands for the root list; `Some(parent)` for that parent's
        // child list.
        let mut touched: HashSet<Option<InventoryFolderKey>> = HashSet::new();
        for info in infos {
            let folder = info.folder_id;
            let previous = self.folders.insert(folder, info.clone());
            let newly_library = library && self.library_folders.insert(folder);
            if info.folder_type == FolderType::CurrentOutfit {
                self.cof = Some(folder);
            }
            match &previous {
                // Already linked under the same parent: only a changed sort key
                // (its name, or its newly read-only Library standing among the
                // roots) moves it within its list.
                Some(prev) if prev.parent_id == info.parent_id => {
                    if prev.name != info.name || newly_library {
                        touched.insert(self.list_of(folder));
                    }
                }
                // New, or re-parented: unlink from wherever it sat (a removal
                // leaves the list sorted) and push into its new one.
                previous => {
                    if let Some(prev) = previous {
                        self.unlink(folder, prev.parent_id);
                    }
                    touched.insert(self.link(folder, info.parent_id));
                }
            }
        }
        for list in touched {
            self.sort_list(list);
        }
    }

    /// Which list `folder` is linked into — `None` for the root list, which is
    /// where a folder whose parent edge was refused (see [`link`](Self::link))
    /// sits as well.
    fn list_of(&self, folder: InventoryFolderKey) -> Option<InventoryFolderKey> {
        let parent = self.folders.get(&folder).and_then(|info| info.parent_id)?;
        if self.children_of(parent).contains(&folder) {
            Some(parent)
        } else {
            None
        }
    }

    /// Remove `folder` from the list it was linked into. Both halves are tried:
    /// a folder whose parent edge was refused sits among the roots, not under
    /// the parent it names.
    fn unlink(&mut self, folder: InventoryFolderKey, previous_parent: Option<InventoryFolderKey>) {
        if let Some(parent) = previous_parent
            && let Some(list) = self.child_folders.get_mut(&parent)
        {
            list.retain(|key| *key != folder);
        }
        self.roots.retain(|key| *key != folder);
    }

    /// Push `folder` into the list its parent names, returning the list it
    /// landed in (unsorted — the caller re-sorts once per batch).
    ///
    /// **A parent edge that would close a cycle is refused**: the folder is
    /// lifted to a root instead. This is the one place the tree grows an edge,
    /// so refusing here is what keeps every downward walk — the row emitters,
    /// the search marker, the subtree collectors — free of the cycle the
    /// upward walk ([`is_within`](Self::is_within)) has always had to be
    /// bounded against.
    fn link(
        &mut self,
        folder: InventoryFolderKey,
        parent: Option<InventoryFolderKey>,
    ) -> Option<InventoryFolderKey> {
        match parent {
            Some(parent) if !self.is_within(parent, folder) => {
                self.child_folders.entry(parent).or_default().push(folder);
                Some(parent)
            }
            _ => {
                self.roots.push(folder);
                None
            }
        }
    }

    /// Re-sort one sibling list: the roots order agent-tree first (so "My
    /// Inventory" sits above the read-only "Library"), then by name; a child
    /// list by name alone. Cached keys, because the key is a fresh lowercased
    /// `String` and a comparison sort would rebuild it on every comparison.
    fn sort_list(&mut self, list: Option<InventoryFolderKey>) {
        let names = &self.folders;
        match list {
            None => {
                let library = &self.library_folders;
                self.roots
                    .sort_by_cached_key(|key| (library.contains(key), sort_name(names, *key)));
            }
            Some(parent) => {
                if let Some(children) = self.child_folders.get_mut(&parent) {
                    children.sort_by_cached_key(|key| sort_name(names, *key));
                }
            }
        }
    }

    /// Merge a raw-wire folder batch (the Library login skeleton), resolving each
    /// folder's type from its wire byte, as read-only Library folders.
    fn merge_library_folders(&mut self, folders: &[InventoryFolder]) {
        let infos: Vec<FolderInfo> = folders
            .iter()
            .map(|folder| FolderInfo {
                folder_id: folder.folder_id,
                parent_id: folder.parent_id,
                name: folder.name.clone(),
                folder_type: FolderType::from_code(folder.folder_type),
                version: folder.version,
                state: FolderState::Unknown,
            })
            .collect();
        self.merge_folders(&infos, true);
    }

    /// Store a fetched page of a folder's items (replacing any earlier page),
    /// sorted by name.
    ///
    /// `pub` beside [`merge_folders`](Self::merge_folders) for the same reason:
    /// a surface that projects the mirror (the My Environments library, the
    /// settings index) is tested against a model stood up by hand, and the two
    /// halves of standing one up should not have different visibility.
    pub fn set_items(&mut self, folder: InventoryFolderKey, items: &[ItemInfo]) {
        let mut owned: Vec<ItemInfo> = items.to_vec();
        owned.sort_by_cached_key(|item| item.name.to_lowercase());
        self.items.insert(folder, owned);
    }

    /// Record a folder's **own** contents state, as a page of that folder
    /// reports it.
    ///
    /// A folder's [`FolderInfo`] otherwise only ever arrives as a child — in its
    /// parent's page or the login skeleton — carrying the state it had then. So
    /// a root (which has no parent page) never read as loaded, and nor did a
    /// folder whose parent was paged before its own fetch finished, which is
    /// exactly what the settings index's eager fetch of the Library
    /// `Environments` subtree does. A `Loaded` state brings its version along.
    /// A folder the mirror does not hold is left alone: the page's sub-folder
    /// merge is what introduces folders.
    pub fn set_folder_state(&mut self, folder: InventoryFolderKey, state: FolderState) {
        if let Some(info) = self.folders.get_mut(&folder) {
            if let FolderState::Loaded { version } = state {
                info.version = version;
            }
            info.state = state;
        }
    }

    /// Forget every sub-folder of `folder` that a **complete** page of it no
    /// longer lists, with everything beneath it — its own sub-folders and every
    /// item filed in any of them.
    ///
    /// [`merge_folders`](Self::merge_folders) only ever adds and re-parents, so
    /// without this a folder the grid removed stayed in the mirror for the
    /// session: Empty Trash left the Trash's sub-folders drawn, and an item
    /// purged inside one still answered [`find_item`](Self::find_item), so a
    /// link to it resolved to an object the grid no longer has.
    ///
    /// Only a complete page may prune — a partial one does not list the
    /// children past its cursor. The page is the session's own listing, and the
    /// session holds every folder this mirror was ever told about (the Library
    /// skeleton included), so a child missing from it is gone rather than
    /// merely unfetched.
    pub fn prune_unlisted_children(&mut self, folder: InventoryFolderKey, listed: &[FolderInfo]) {
        let listed: HashSet<InventoryFolderKey> =
            listed.iter().map(|info| info.folder_id).collect();
        let gone: Vec<InventoryFolderKey> = self
            .children_of(folder)
            .iter()
            .copied()
            .filter(|child| !listed.contains(child))
            .collect();
        if gone.is_empty() {
            return;
        }
        if let Some(children) = self.child_folders.get_mut(&folder) {
            children.retain(|child| listed.contains(child));
        }
        for child in gone {
            for removed in self.subtree_folders(child) {
                self.folders.remove(&removed);
                self.child_folders.remove(&removed);
                self.items.remove(&removed);
                self.library_folders.remove(&removed);
                self.requested.remove(&removed);
                self.expanded.remove(&removed);
                self.roots.retain(|root| *root != removed);
                if self.cof == Some(removed) {
                    self.cof = None;
                }
            }
        }
    }

    /// Record an item as recently received, newest first, deduped and bounded.
    fn push_recent(
        &mut self,
        key: InventoryKey,
        name: String,
        inv_type: InventoryType,
        flags: u32,
    ) {
        if self.recent_seen.contains(&key) {
            return;
        }
        self.recent_seen.insert(key);
        self.recent.insert(
            0,
            RecentItem {
                key,
                name,
                inv_type,
                flags,
            },
        );
        self.recent.truncate(RECENT_LIMIT);
    }

    /// The Marketplace Listings folders' labels.
    pub(crate) const fn market_labels(
        &self,
    ) -> &HashMap<InventoryFolderKey, crate::marketplace::MarketLabel> {
        &self.market_labels
    }

    /// Replace the Marketplace Listings folders' labels.
    pub(crate) fn set_market_labels(
        &mut self,
        labels: HashMap<InventoryFolderKey, crate::marketplace::MarketLabel>,
    ) {
        self.market_labels = labels;
    }

    /// Whether `folder` sits two levels into the Marketplace Listings folder,
    /// where a plain folder is a listing's version folder.
    fn is_version_level(&self, folder: InventoryFolderKey) -> bool {
        let parent_of = |key: InventoryFolderKey| self.folders.get(&key).and_then(|f| f.parent_id);
        parent_of(folder)
            .and_then(parent_of)
            .and_then(|grandparent| self.folders.get(&grandparent))
            .is_some_and(|info| info.folder_type == FolderType::MarketplaceListings)
    }

    /// The folder left out of the tree, if any.
    pub(crate) const fn hidden_folder(&self) -> Option<InventoryFolderKey> {
        self.hidden_folder
    }

    /// Leave a folder out of the tree, or none.
    pub(crate) const fn set_hidden_folder(&mut self, folder: Option<InventoryFolderKey>) {
        self.hidden_folder = folder;
    }

    /// Open or close a folder in the tree.
    pub(crate) fn set_expanded(&mut self, folder: InventoryFolderKey, expanded: bool) {
        if expanded {
            self.expanded.insert(folder);
        } else {
            self.expanded.remove(&folder);
        }
    }

    /// Whether a folder's contents are held: a page of them has arrived (it
    /// may hold nothing).
    pub(crate) fn contents_known(&self, folder: InventoryFolderKey) -> bool {
        self.items.contains_key(&folder)
    }

    /// Whether a folder's contents still need requesting (never asked, and not
    /// already held).
    #[must_use]
    pub fn needs_fetch(&self, folder: InventoryFolderKey) -> bool {
        !self.requested.contains(&folder) && !self.items.contains_key(&folder)
    }

    /// Claim the **one-shot** eager fetch of the Current Outfit Folder's
    /// contents — the source of the `(worn)` / bold markers.
    ///
    /// Returns the COF key the first time it is known and unfetched, after
    /// marking it `requested`: this both makes the guard a genuine one-shot (a
    /// re-bake's repeated [`SlSessionEvent::InventoryFolders`] will not re-fire
    /// it) and opts the COF into the [`SlSessionEvent::InventoryDescendents`]
    /// re-query path that adopts the arriving page. Returns `None` when the COF
    /// is unknown or already requested / held.
    ///
    /// The caller issues [`Command::RequestFolderContents`] for the returned key
    /// — a *direct* server descendents fetch. A paged
    /// [`query_folder_page`] would instead synchronously write an **empty** cache
    /// page into `items[cof]` before the real contents land, which — interacting
    /// with the COF re-fetch churn ([[viewer-ais3-inventory-mutations-and-cof-reconverge]])
    /// — could leave that empty page stuck; the direct fetch skips the empty page
    /// entirely.
    fn claim_cof_prefetch(&mut self) -> Option<InventoryFolderKey> {
        let cof = self.cof?;
        self.needs_fetch(cof).then(|| {
            self.requested.insert(cof);
            cof
        })
    }

    /// Flatten the model into the linear row list for a tab and a view spec.
    ///
    /// The pure heart of the window: given the tab, the (possibly empty)
    /// query, the sort order, the advanced filter and the expand state,
    /// produce exactly the rows to draw, in order, each resolved to its
    /// label, icon, decorations and arrow. Tested directly; the Bevy side
    /// only renders the result.
    pub(crate) fn build_rows(&self, tab: InventoryTab, spec: &ViewSpec<'_>) -> Vec<DisplayRow> {
        let needle = spec.query.trim().to_lowercase();
        let worn = self.worn_set(spec.tracked_attachments);
        let filter_active = spec.filter.is_active();
        let passes = |item: &ItemInfo| {
            spec.filter.passes(
                item,
                worn.contains(&item.item_id),
                spec.now_unix,
                spec.login_unix,
            )
        };
        match tab {
            InventoryTab::Everything if needle.is_empty() && !filter_active => {
                self.tree_rows(&worn, spec.sort)
            }
            // A text search and an active filter narrow the tree the same
            // way: matching items shown inside their expanded ancestors.
            InventoryTab::Everything => {
                self.filtered_rows(&needle, &worn, spec.sort, filter_active, &passes)
            }
            InventoryTab::Recent => {
                self.recent_rows(&needle, &worn, spec.sort, filter_active, &passes)
            }
            InventoryTab::Worn => self.worn_rows(&needle, &worn, spec.sort, &passes),
        }
    }

    /// Every currently worn item key — the COF links' targets (an attachment's
    /// only while it is on our avatar), the legacy wearables fallback, and the
    /// attachments on our avatar (`tracked`) — the set the row decorations
    /// (bold + `(worn)`) read.
    pub(crate) fn worn_set(&self, tracked: &HashSet<InventoryKey>) -> HashSet<InventoryKey> {
        let mut set: HashSet<InventoryKey> = self
            .worn_item_keys(tracked)
            .into_iter()
            .map(|(key, _name, _ty)| key)
            .collect();
        set.extend(tracked.iter().copied());
        set
    }

    /// The Everything tab's tree, depth-first from the roots.
    fn tree_rows(&self, worn: &HashSet<InventoryKey>, sort: SortSpec) -> Vec<DisplayRow> {
        let mut rows = Vec::new();
        for &root in &self.roots {
            self.emit_folder(root, 0, worn, sort, &mut rows);
        }
        rows
    }

    /// A folder's child folders in display order: name order from the index,
    /// with the system folders stably lifted to the top when the sort asks
    /// for it (the reference's `SO_SYSTEM_FOLDERS_TO_TOP`).
    fn ordered_children(
        &self,
        folder: InventoryFolderKey,
        sort: SortSpec,
    ) -> Vec<InventoryFolderKey> {
        let mut children: Vec<InventoryFolderKey> = self.children_of(folder).to_vec();
        if let Some(hidden) = self.hidden_folder {
            children.retain(|&child| child != hidden);
        }
        if sort.system_folders_to_top {
            children.sort_by_key(|key| {
                self.folders
                    .get(key)
                    .is_none_or(|info| info.folder_type == FolderType::None)
            });
        }
        children
    }

    /// A folder's items in display order: the held name order, or newest
    /// first under the date sort (the reference's `SO_DATE`, ties by name).
    fn ordered_items(&self, folder: InventoryFolderKey, sort: SortSpec) -> Vec<&ItemInfo> {
        let mut items: Vec<&ItemInfo> = self.items_of(folder).iter().collect();
        if sort.by_date {
            items.sort_by(|a, b| {
                b.creation_date
                    .cmp(&a.creation_date)
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
        }
        items
    }

    /// Emit `folder`'s row, then — if expanded — its child folders and items,
    /// indented one level deeper. Bounded by [`MAX_FOLDER_DEPTH`], the backstop
    /// every downward walk carries.
    fn emit_folder(
        &self,
        folder: InventoryFolderKey,
        depth: usize,
        worn: &HashSet<InventoryKey>,
        sort: SortSpec,
        rows: &mut Vec<DisplayRow>,
    ) {
        if depth >= MAX_FOLDER_DEPTH {
            return;
        }
        let expanded = self.expanded.contains(&folder);
        let arrow = if expanded {
            RowArrow::Expanded
        } else {
            RowArrow::Collapsed
        };
        rows.push(self.folder_row(folder, depth, arrow));
        if !expanded {
            return;
        }
        let child_depth = depth.saturating_add(1);
        for child in self.ordered_children(folder, sort) {
            self.emit_folder(child, child_depth, worn, sort, rows);
        }
        for item in self.ordered_items(folder, sort) {
            rows.push(decorated_item_row(item, child_depth, worn));
        }
    }

    /// Build a folder's display row.
    fn folder_row(&self, folder: InventoryFolderKey, depth: usize, arrow: RowArrow) -> DisplayRow {
        let info = self.folders.get(&folder);
        let name = info.map_or_else(|| "(folder)".to_owned(), |info| info.name.clone());
        let mut folder_type = info.map_or(FolderType::None, |info| info.folder_type);
        if folder_type == FolderType::None && self.is_version_level(folder) {
            folder_type = FolderType::MarketplaceVersion;
        }
        let market = self.market_labels.get(&folder).copied();
        DisplayRow {
            key: RowKey::Folder(folder),
            depth,
            name,
            icon: folder_icon(folder_type, !matches!(arrow, RowArrow::Collapsed)),
            arrow,
            decorations: RowDecorations {
                market,
                ..RowDecorations::default()
            },
            bold: market.is_some_and(crate::marketplace::MarketLabel::bold),
            italic: false,
        }
    }

    /// The Everything tab under an active search **or filter**: the folder
    /// **hierarchy** narrowed to the branches that lead to a match — every
    /// ancestor folder of a matching item (or, for a pure text search, a
    /// matching folder name) is kept and shown expanded — the way the
    /// reference viewer filters its tree. Only loaded folders' items are
    /// searchable (an unfetched folder's contents are not held).
    fn filtered_rows(
        &self,
        needle: &str,
        worn: &HashSet<InventoryKey>,
        sort: SortSpec,
        filter_active: bool,
        passes: &dyn Fn(&ItemInfo) -> bool,
    ) -> Vec<DisplayRow> {
        // A folder-name hit keeps its branch only under a pure text search:
        // with a filter active the reference shows only folders that still
        // hold passing content (the non-empty-folders rule).
        let folder_names_match = !needle.is_empty() && !filter_active;
        let mut keep = HashSet::new();
        for &root in &self.roots {
            self.mark_matching_subtree(root, 0, needle, folder_names_match, passes, &mut keep);
        }
        let mut rows = Vec::new();
        for &root in &self.roots {
            if keep.contains(&root) {
                self.emit_filtered_folder(
                    root,
                    0,
                    EmitFiltered {
                        needle,
                        keep: &keep,
                        worn,
                        sort,
                        passes,
                    },
                    &mut rows,
                );
            }
        }
        rows
    }

    /// Whether `folder`'s name matches the query.
    fn folder_name_matches(&self, folder: InventoryFolderKey, needle: &str) -> bool {
        self.folders
            .get(&folder)
            .is_some_and(|info| info.name.to_lowercase().contains(needle))
    }

    /// Mark `folder` in `keep` if it, or anything in its subtree, matches,
    /// and return whether it did — so an ancestor of a match is retained.
    /// Bounded by [`MAX_FOLDER_DEPTH`]: unlike the row emitters this walk runs
    /// over the **whole** tree (not just the expanded part) the moment a query
    /// is typed.
    fn mark_matching_subtree(
        &self,
        folder: InventoryFolderKey,
        depth: usize,
        needle: &str,
        folder_names_match: bool,
        passes: &dyn Fn(&ItemInfo) -> bool,
        keep: &mut HashSet<InventoryFolderKey>,
    ) -> bool {
        if depth >= MAX_FOLDER_DEPTH {
            return false;
        }
        let mut any = folder_names_match && self.folder_name_matches(folder, needle);
        let child_depth = depth.saturating_add(1);
        for &child in self.children_of(folder) {
            if self.mark_matching_subtree(
                child,
                child_depth,
                needle,
                folder_names_match,
                passes,
                keep,
            ) {
                any = true;
            }
        }
        for item in self.items_of(folder) {
            if item_matches(item, needle, passes) {
                any = true;
            }
        }
        if any {
            keep.insert(folder);
        }
        any
    }

    /// Emit a kept folder (shown expanded) and, recursively, its kept child
    /// folders and its matching items, indented one level deeper.
    fn emit_filtered_folder(
        &self,
        folder: InventoryFolderKey,
        depth: usize,
        cx: EmitFiltered<'_>,
        rows: &mut Vec<DisplayRow>,
    ) {
        let EmitFiltered {
            needle,
            keep,
            worn,
            sort,
            passes,
        } = cx;
        if depth >= MAX_FOLDER_DEPTH {
            return;
        }
        rows.push(self.folder_row(folder, depth, RowArrow::Expanded));
        let child_depth = depth.saturating_add(1);
        for child in self.ordered_children(folder, sort) {
            if keep.contains(&child) {
                self.emit_filtered_folder(child, child_depth, cx, rows);
            }
        }
        for item in self.ordered_items(folder, sort) {
            if item_matches(item, needle, passes) {
                rows.push(decorated_item_row(item, child_depth, worn));
            }
        }
    }

    /// The Recent tab: the received-since-login items, each shown **inside
    /// its folder hierarchy** — the ancestor folders that lead to it,
    /// expanded, exactly like the Worn tab — narrowed by the query and the
    /// filter. A recent item whose containing folder is not loaded yet is
    /// appended as a flat row (newest first) so nothing recent is hidden;
    /// an active filter hides those flat rows, whose dimensions it cannot
    /// answer.
    fn recent_rows(
        &self,
        needle: &str,
        worn: &HashSet<InventoryKey>,
        sort: SortSpec,
        filter_active: bool,
        passes: &dyn Fn(&ItemInfo) -> bool,
    ) -> Vec<DisplayRow> {
        let members: HashSet<InventoryKey> = self.recent.iter().map(|item| item.key).collect();
        // The hierarchy half: folders on the path to a loaded recent item.
        let mut keep = HashSet::new();
        for &root in &self.roots {
            self.mark_member_subtree(root, 0, &members, &mut keep);
        }
        let mut rows = Vec::new();
        let mut placed: HashSet<InventoryKey> = HashSet::new();
        for &root in &self.roots {
            if keep.contains(&root) {
                self.emit_member_folder(
                    root,
                    0,
                    EmitMembers {
                        members: &members,
                        worn,
                        keep: &keep,
                        needle,
                        sort,
                        passes,
                    },
                    &mut placed,
                    &mut rows,
                );
            }
        }
        // The flat tail: recent items not yet placeable in the tree, newest
        // first (the held list's order).
        for item in &self.recent {
            if !placed.contains(&item.key)
                && (needle.is_empty() || item.name.to_lowercase().contains(needle))
                && !filter_active
            {
                rows.push(item_row(
                    item.key,
                    &item.name,
                    item_glyph(item.inv_type, item.flags),
                    0,
                ));
            }
        }
        rows
    }

    /// The worn set: each worn item's key with a display-name / type hint.
    ///
    /// The Current Outfit Folder is **authoritative** whenever it exists: its
    /// links name every currently worn item, so it is used **alone**. The legacy
    /// `AgentWearables` set is only a **fallback** for a grid that has no COF at
    /// all — it additionally carries the built-in *system-default* shape / skin
    /// / hair / eyes that back every avatar but are not real inventory items, so
    /// mixing it in would list those defaults as worn: folderless phantoms the
    /// reference viewer never shows. Hence fallback, not union.
    ///
    /// The fallback keys off the COF's **existence** (`self.cof`), not its
    /// loaded contents, on purpose. The COF folder is in the login skeleton, so
    /// `self.cof` is set well before its links are fetched — and its page can
    /// even arrive momentarily empty (a cache-empty read) before repopulating.
    /// Keying off contents would flash the legacy system defaults on the Worn
    /// tab during either window; keying off existence shows an empty Worn tab
    /// for that instant instead, then the real outfit — never the phantoms.
    ///
    /// An **attachment**'s COF link is not evidence on its own: the link can
    /// outlive a detach the COF was never told about, or name an attach the
    /// simulator refused. It counts only while the attachment is on our avatar
    /// (`attachments`, [`crate::inventory_actions::WornAttachments`]) — the
    /// reference's `isWearingAttachment`.
    fn worn_item_keys(
        &self,
        attachments: &HashSet<InventoryKey>,
    ) -> Vec<(InventoryKey, String, &'static str)> {
        let mut keys: Vec<(InventoryKey, String, &'static str)> = Vec::new();
        let mut seen: HashSet<InventoryKey> = HashSet::new();
        if let Some(cof) = self.cof {
            for entry in self.items_of(cof) {
                // A COF entry is normally a link (`AT_LINK`, asset id = the
                // linked item); take the target so the row names the original.
                let target = if entry.asset_type == AssetType::Other(24) {
                    InventoryKey::from(entry.asset_id)
                } else {
                    entry.item_id
                };
                let is_attachment = matches!(
                    entry.inv_type,
                    InventoryType::Object | InventoryType::Attachment
                );
                if is_attachment && !attachments.contains(&target) {
                    continue;
                }
                if seen.insert(target) {
                    // Prefer the target item's own flags for the wearable
                    // sub-type icon; fall back to the link entry's when the
                    // target is not loaded (this is the unplaced-tail path).
                    let icon = self.find_item(target).map_or_else(
                        || item_glyph(entry.inv_type, entry.flags),
                        |info| item_glyph(info.inv_type, info.flags),
                    );
                    keys.push((target, entry.name.clone(), icon));
                }
            }
            return keys;
        }
        // No COF at all (a grid that does not use the Current Outfit Folder):
        // fall back to the legacy `AgentWearables` set, whose entries carry the
        // wearable type directly.
        for worn in &self.wearables {
            if seen.insert(worn.item_id) {
                keys.push((
                    worn.item_id,
                    wearable_label(worn.wearable_type).to_owned(),
                    wearable_icon(worn.wearable_type),
                ));
            }
        }
        keys
    }

    /// Mark in `keep` every folder whose subtree holds a member item (a worn
    /// item for the Worn tab, a recent one for the Recent tab), so the tab
    /// can show each member **inside its folder hierarchy**; returns whether
    /// this subtree held one.
    fn mark_member_subtree(
        &self,
        folder: InventoryFolderKey,
        depth: usize,
        members: &HashSet<InventoryKey>,
        keep: &mut HashSet<InventoryFolderKey>,
    ) -> bool {
        if depth >= MAX_FOLDER_DEPTH {
            return false;
        }
        let mut any = false;
        let child_depth = depth.saturating_add(1);
        for &child in self.children_of(folder) {
            if self.mark_member_subtree(child, child_depth, members, keep) {
                any = true;
            }
        }
        if self
            .items_of(folder)
            .iter()
            .any(|item| members.contains(&item.item_id))
        {
            any = true;
        }
        if any {
            keep.insert(folder);
        }
        any
    }

    /// Emit a kept folder of a membership tab (Worn / Recent), shown
    /// expanded, and, recursively, its kept child folders and its member
    /// items, narrowed by the query and the filter. `members` selects the
    /// items shown; `worn` only decorates.
    fn emit_member_folder(
        &self,
        folder: InventoryFolderKey,
        depth: usize,
        cx: EmitMembers<'_>,
        placed: &mut HashSet<InventoryKey>,
        rows: &mut Vec<DisplayRow>,
    ) {
        let EmitMembers {
            members,
            worn,
            keep,
            needle,
            sort,
            passes,
        } = cx;
        if depth >= MAX_FOLDER_DEPTH {
            return;
        }
        rows.push(self.folder_row(folder, depth, RowArrow::Expanded));
        let child_depth = depth.saturating_add(1);
        for child in self.ordered_children(folder, sort) {
            if keep.contains(&child) {
                self.emit_member_folder(child, child_depth, cx, placed, rows);
            }
        }
        for item in self.ordered_items(folder, sort) {
            if members.contains(&item.item_id) && item_matches(item, needle, passes) {
                placed.insert(item.item_id);
                rows.push(decorated_item_row(item, child_depth, worn));
            }
        }
    }

    /// The Worn tab: the worn set (COF links falling back to the legacy
    /// `AgentWearables`), each item shown **inside its folder hierarchy** —
    /// the ancestor folders that lead to it, expanded, the way the Everything
    /// search narrows the tree. A worn item whose containing folder is not yet
    /// fetched cannot be placed and is appended as a flat row instead, so
    /// nothing worn is ever hidden. Narrowed by the query and the filter.
    fn worn_rows(
        &self,
        needle: &str,
        worn: &HashSet<InventoryKey>,
        sort: SortSpec,
        passes: &dyn Fn(&ItemInfo) -> bool,
    ) -> Vec<DisplayRow> {
        let matches = |name: &str| needle.is_empty() || name.to_lowercase().contains(needle);
        let worn_keys = self.worn_item_keys(worn);
        // The hierarchy half: folders on the path to a loaded worn item.
        let mut keep = HashSet::new();
        for &root in &self.roots {
            self.mark_member_subtree(root, 0, worn, &mut keep);
        }
        let mut rows = Vec::new();
        let mut placed: HashSet<InventoryKey> = HashSet::new();
        for &root in &self.roots {
            if keep.contains(&root) {
                self.emit_member_folder(
                    root,
                    0,
                    EmitMembers {
                        members: worn,
                        worn,
                        keep: &keep,
                        needle,
                        sort,
                        passes,
                    },
                    &mut placed,
                    &mut rows,
                );
            }
        }
        // The flat tail: worn items whose place in the tree is not loaded yet.
        for (key, name, icon) in worn_keys {
            if !placed.contains(&key) && matches(&name) {
                rows.push(item_row(key, &name, icon, 0));
            }
        }
        rows
    }
}

/// The fixed context a **filtered** tree emit threads through every level: the
/// query, the folders the filter kept, the worn set the decorations read, the
/// sort, and the filter predicate itself.
#[derive(Clone, Copy)]
struct EmitFiltered<'a> {
    /// The lower-cased search query.
    needle: &'a str,
    /// The folders the filter pass decided to keep.
    keep: &'a HashSet<InventoryFolderKey>,
    /// The worn set, for the row decorations.
    worn: &'a HashSet<InventoryKey>,
    /// The item sort order.
    sort: SortSpec,
    /// The filter predicate an item has to pass.
    passes: &'a dyn Fn(&ItemInfo) -> bool,
}

/// The same for a **membership** tree emit (the Worn and Recent tabs): which
/// items are members, plus the query / kept-folder / sort / filter context.
#[derive(Clone, Copy)]
struct EmitMembers<'a> {
    /// The items this tab is a view of.
    members: &'a HashSet<InventoryKey>,
    /// The worn set, for the row decorations.
    worn: &'a HashSet<InventoryKey>,
    /// The folders on a path to a member.
    keep: &'a HashSet<InventoryFolderKey>,
    /// The lower-cased search query.
    needle: &'a str,
    /// The item sort order.
    sort: SortSpec,
    /// The filter predicate an item has to pass.
    passes: &'a dyn Fn(&ItemInfo) -> bool,
}

/// The item sort order the gear menu drives — the reference's
/// `LLInventoryFilter::ESortOrder` bits this viewer supports. Folders are
/// always name-sorted (the wire carries no folder dates), so the reference's
/// `SO_FOLDERS_BY_NAME` is permanently on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SortSpec {
    /// Items newest-first (`SO_DATE`) instead of by name.
    pub(crate) by_date: bool,
    /// System folders stably lifted above user folders
    /// (`SO_SYSTEM_FOLDERS_TO_TOP`).
    pub(crate) system_folders_to_top: bool,
}

impl Default for SortSpec {
    /// The reference default (`InventorySortOrder` = 7): most-recent items
    /// first, folders by name, system folders on top.
    fn default() -> Self {
        Self {
            by_date: true,
            system_folders_to_top: true,
        }
    }
}

/// Everything the row flattening reads beyond the model itself — the query,
/// the tracked-attachment worn source, the sort order, the advanced filter
/// and the two timestamps its date dimensions compare against.
pub(crate) struct ViewSpec<'a> {
    /// The search query (empty for none).
    pub(crate) query: &'a str,
    /// The attachments on our avatar
    /// ([`crate::inventory_actions::WornAttachments`]).
    pub(crate) tracked_attachments: &'a HashSet<InventoryKey>,
    /// The sort order.
    pub(crate) sort: SortSpec,
    /// The advanced filter ([`crate::inventory_filters`]).
    pub(crate) filter: &'a crate::inventory_filters::ItemFilter,
    /// The current unix time, for the filter's hours/days cutoff.
    pub(crate) now_unix: i64,
    /// The session's login unix time, for the filter's since-login switch.
    pub(crate) login_unix: i64,
}

/// Whether an item matches the query **and** the filter predicate.
fn item_matches(item: &ItemInfo, needle: &str, passes: &dyn Fn(&ItemInfo) -> bool) -> bool {
    (needle.is_empty() || item.name.to_lowercase().contains(needle)) && passes(item)
}

/// Build an item's display row at a given depth, undecorated (used where no
/// [`ItemInfo`] is held — a Recent entry or an unplaced worn item). The icon
/// glyph is precomputed by the caller (via [`item_glyph`]) since the type-only
/// icon cannot refine a wearable to its sub-type.
fn item_row(key: InventoryKey, name: &str, icon: &'static str, depth: usize) -> DisplayRow {
    DisplayRow {
        key: RowKey::Item(key),
        depth,
        name: name.to_owned(),
        icon,
        arrow: RowArrow::Leaf,
        decorations: RowDecorations::default(),
        bold: false,
        italic: false,
    }
}

/// Build a loaded item's display row, decorated with the permission / link
/// suffixes and the worn emphasis (`viewer-inventory-row-decorations`).
fn decorated_item_row(item: &ItemInfo, depth: usize, worn: &HashSet<InventoryKey>) -> DisplayRow {
    let is_worn = worn.contains(&item.item_id);
    DisplayRow {
        key: RowKey::Item(item.item_id),
        depth,
        name: item.name.clone(),
        icon: item_glyph(item.inv_type, item.flags),
        arrow: RowArrow::Leaf,
        decorations: item_decorations(item, is_worn),
        bold: is_worn,
        // The reference draws an unworn link italic (worn wins over link).
        italic: !is_worn && is_link_asset(item.asset_type),
    }
}

/// Whether an asset type is one of the two inventory-link types.
const fn is_link_asset(asset_type: AssetType) -> bool {
    matches!(
        asset_type,
        AssetType::Other(ASSET_TYPE_LINK | ASSET_TYPE_LINK_FOLDER)
    )
}

/// The `AT_LINK` asset-type wire code: an inventory link to an item.
const ASSET_TYPE_LINK: i32 = 24;

/// The `AT_LINK_FOLDER` asset-type wire code: an inventory link to a folder.
const ASSET_TYPE_LINK_FOLDER: i32 = 25;

/// The trailing decorations the reference viewer draws after an item's label
/// (`LLItemBridge::getLabelSuffix`): a link is marked `(link)` (its
/// permissions are the target's, not its own); otherwise each withheld owner
/// permission is named; and a worn item is marked `(worn)`.
///
/// Held as the **facts** rather than the finished string, because how wide the
/// row is decides how they are spelled — see [`SuffixStyle`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct RowDecorations {
    /// An inventory link, drawn `(link)`. Its permissions are the target's, so
    /// [`Self::withheld`] is not drawn for one.
    link: bool,
    /// The owner permissions the item **withholds** — the ones the decoration
    /// names, since the reference spells out what you may *not* do.
    withheld: Permissions,
    /// A currently worn item, drawn `(worn)`.
    worn: bool,
    /// A folder of the Marketplace Listings folder: its listing state and
    /// stock ([`crate::marketplace::MarketLabel`]).
    market: Option<crate::marketplace::MarketLabel>,
}

/// How wide a row's decoration is spelled.
///
/// The permissions a decoration can name are a **closed set of three** — copy,
/// modify, transfer — and each starts with a different letter, so `(no c)`,
/// `(no m)` and `(no t)` tell the same three apart that `(no copy)`,
/// `(no modify)` and `(no transfer)` do, in a third of the width. A panel too
/// narrow to hold the words therefore does not have to choose between showing
/// the decoration and showing the name: it spells the decoration short and
/// gives the name back the difference.
///
/// Chosen for the whole panel at once by [`choose_suffix_style`], from the
/// width the list viewport was given — never from the row's own content, which
/// is what would make it a feedback loop (see [`spawn_row_parts`]).
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
enum SuffixStyle {
    /// The words, as the reference viewer draws them.
    #[default]
    Spelled,
    /// The initials, for a panel narrower than [`SUFFIX_ABBREVIATION_WIDTH`].
    Abbreviated,
}

impl RowDecorations {
    /// The decoration text, spelled for `style` — empty when there is nothing
    /// to draw.
    fn text(self, style: SuffixStyle) -> String {
        let mut parts: Vec<&str> = Vec::new();
        if self.link {
            parts.push("(link)");
        } else {
            for (permission, spelled, abbreviated) in [
                (Permissions::COPY, "(no copy)", "(no c)"),
                (Permissions::MODIFY, "(no modify)", "(no m)"),
                (Permissions::TRANSFER, "(no transfer)", "(no t)"),
            ] {
                if self.withheld.contains(permission) {
                    parts.push(match style {
                        SuffixStyle::Spelled => spelled,
                        SuffixStyle::Abbreviated => abbreviated,
                    });
                }
            }
        }
        if self.worn {
            parts.push("(worn)");
        }
        let market = self.market.map(crate::marketplace::MarketLabel::text);
        if let Some(market) = market.as_deref().filter(|text| !text.is_empty()) {
            parts.push(market);
        }
        parts.join(" ")
    }
}

/// What an item's row draws after its label: the link marker, the owner
/// permissions it withholds, and whether it is worn.
fn item_decorations(item: &ItemInfo, worn: bool) -> RowDecorations {
    let owner = item.permissions.owner;
    RowDecorations {
        link: is_link_asset(item.asset_type),
        withheld: (Permissions::COPY | Permissions::MODIFY | Permissions::TRANSFER)
            .difference(owner),
        worn,
        market: None,
    }
}

// ---------------------------------------------------------------------------
// View + UI state
// ---------------------------------------------------------------------------

/// Which tab the window is showing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum InventoryTab {
    /// The full folder tree.
    #[default]
    Everything,
    /// Items received since login.
    Recent,
    /// The current outfit.
    Worn,
}

impl InventoryTab {
    /// This tab's button label as a Fluent key (the strip is spawned with
    /// `translate_labels`, so `crate::i18n` resolves it per locale).
    const fn label_key(self) -> &'static str {
        match self {
            Self::Everything => "inventory-tab-everything",
            Self::Recent => "inventory-tab-recent",
            Self::Worn => "inventory-tab-worn",
        }
    }

    /// Whether this is a **membership** tab — a flat, filtered view (Worn /
    /// Recent) that shows items living elsewhere in the folder tree, as opposed
    /// to the Everything tree itself. The "Show in Main view" context action is
    /// offered only here (there is nowhere else to jump *from* on Everything).
    pub(crate) const fn is_membership(self) -> bool {
        matches!(self, Self::Recent | Self::Worn)
    }
}

/// The window's transient UI state: which tab and the search query.
///
/// Open / closed is **not** tracked here — the floater's
/// [`UiPanelShown`] is the single source of truth, so restoring the window open
/// from saved settings ([`sl_viewer_ui_widgets::floater_persist`]) and toggling
/// it with `Ctrl+I` go through the same flag and can never drift apart.
#[derive(Resource, Default)]
pub(crate) struct InventoryState {
    /// The active tab.
    tab: InventoryTab,
    /// The current search query.
    query: String,
    /// The gear menu's sort order.
    sort: SortSpec,
}

impl InventoryState {
    /// The active tab — read by the context-menu builder so the "Show in Main
    /// view" action shows only on the flat membership tabs (Worn / Recent).
    pub(crate) const fn tab(&self) -> InventoryTab {
        self.tab
    }
}

/// A pending **"Show in Main view"** jump: the item a Worn / Recent context
/// action asked to reveal in the Everything folder tree. Set by the inventory
/// context-menu dispatch ([`crate::inventory_actions`]) and consumed by
/// [`apply_pending_reveal`], which switches to the Everything tab, expands the
/// item's ancestor folders, selects it and scrolls it into view. The reveal is
/// retried for a few frames (the item's folder page may still be loading), then
/// abandoned so a never-loading item cannot pin the resource forever.
#[derive(Resource, Default)]
pub(crate) struct PendingReveal {
    /// The item to reveal, or `None` when there is no pending jump.
    item: Option<InventoryKey>,
    /// Frames spent waiting for the item's row to appear, so a reveal that can
    /// never resolve is dropped instead of retried indefinitely.
    frames: u32,
}

impl PendingReveal {
    /// Ask to reveal `item` in the main folder-tree view (a fresh jump resets
    /// the retry budget).
    pub(crate) const fn request(&mut self, item: InventoryKey) {
        self.item = Some(item);
        self.frames = 0;
    }
}

/// Open the inventory window on an item, revealed in the folder tree as
/// "Show in Main view" reveals it: another window's Find Original (the
/// animation overrider's, say).
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct RevealInventoryItem(pub InventoryKey);

/// Show the inventory window for each [`RevealInventoryItem`] and queue the
/// reveal.
fn open_revealed_items(
    mut reveals: MessageReader<RevealInventoryItem>,
    mut pending: ResMut<PendingReveal>,
    floaters: Query<(Entity, &crate::floater::Floater)>,
    mut panels: Query<&mut UiPanelShown>,
) {
    for reveal in reveals.read() {
        crate::floater::show_floater(&floaters, &mut panels, INVENTORY_FLOATER_ID);
        pending.request(reveal.0);
    }
}

/// How many frames [`apply_pending_reveal`] keeps retrying a jump before giving
/// up — long enough for a folder page fetched on the jump to arrive, short
/// enough that an item that never loads does not hold the tab switched.
const REVEAL_MAX_FRAMES: u32 = 180;

/// The flattened rows the window is currently drawing — recomputed from the
/// model whenever it, the tab or the query changes, and read by the row binder
/// (and by the context-menu / drag modules, which resolve a pointer hit back to
/// the row it landed on).
#[derive(Resource, Default)]
pub(crate) struct InventoryView {
    /// The rows, top to bottom.
    rows: Vec<DisplayRow>,
}

impl InventoryView {
    /// The rows currently shown, top to bottom.
    pub(crate) fn rows(&self) -> &[DisplayRow] {
        &self.rows
    }
}

/// The list's selection — the usual list semantics: click selects one,
/// `Ctrl`-click toggles, `Shift`-click extends from the anchor.
///
/// Keyed by [`RowKey`] (not row index), so the selection survives a view
/// rebuild (expand / collapse, a fetched page); the anchor is an index because
/// a `Shift` range is a *visual* span of the current view.
#[derive(Resource, Debug, Default)]
pub(crate) struct InventorySelection {
    /// The selected row keys.
    selected: HashSet<RowKey>,
    /// The range anchor: the index (in the current view) of the last plain or
    /// `Ctrl` click.
    anchor: Option<usize>,
}

impl InventorySelection {
    /// Whether `key` is selected.
    pub(crate) fn contains(&self, key: RowKey) -> bool {
        self.selected.contains(&key)
    }

    /// The selected row keys, in no particular order.
    pub(crate) fn keys(&self) -> impl Iterator<Item = RowKey> + '_ {
        self.selected.iter().copied()
    }

    /// Select exactly `key` (a plain click), anchoring at `index`.
    pub(crate) fn select_single(&mut self, key: RowKey, index: usize) {
        self.selected.clear();
        self.selected.insert(key);
        self.anchor = Some(index);
    }

    /// Toggle `key` (a `Ctrl`-click), anchoring at `index`.
    fn toggle(&mut self, key: RowKey, index: usize) {
        if !self.selected.remove(&key) {
            self.selected.insert(key);
        }
        self.anchor = Some(index);
    }

    /// Select the visual range between the anchor and `index` (a `Shift`-click)
    /// over the current `rows`, replacing the selection. Without an anchor it
    /// falls back to a single select.
    fn select_range(&mut self, rows: &[DisplayRow], index: usize) {
        let Some(anchor) = self.anchor else {
            if let Some(row) = rows.get(index) {
                self.select_single(row.key(), index);
            }
            return;
        };
        let (first, last) = if anchor <= index {
            (anchor, index)
        } else {
            (index, anchor)
        };
        self.selected.clear();
        for row in rows
            .iter()
            .skip(first)
            .take(last.saturating_sub(first).saturating_add(1))
        {
            self.selected.insert(row.key());
        }
    }

    /// Clear the selection (a click on the list background).
    pub(crate) fn clear(&mut self) {
        self.selected.clear();
        self.anchor = None;
    }

    /// The selection when it is exactly **one** row — the toolbar + menu's
    /// create destination (an ambiguous multi-selection falls back to the
    /// root instead of guessing).
    pub(crate) fn single(&self) -> Option<RowKey> {
        if self.selected.len() == 1 {
            self.selected.iter().copied().next()
        } else {
            None
        }
    }

    /// How many rows are selected.
    pub(crate) fn count(&self) -> usize {
        self.selected.len()
    }

    /// The selected keys in the order `rows` presents them (top to bottom),
    /// so a batch context action or drag runs in view order.
    pub(crate) fn keys_in_view_order(&self, rows: &[DisplayRow]) -> Vec<RowKey> {
        rows.iter()
            .map(DisplayRow::key)
            .filter(|key| self.selected.contains(key))
            .collect()
    }
}

/// The **inline rename** state: the reference edits a row's label in place,
/// and so does this — while active, the row's label node is hidden and a text
/// field sits in the row; `Enter` commits, `Escape` cancels, and scrolling the
/// row away cancels (the pooled row is about to be recycled).
#[derive(Resource, Debug, Default)]
pub(crate) struct InlineRename {
    /// A rename asked for but not yet started — the row may not be on screen
    /// (or, for a freshly created folder, not in the model) yet.
    pub(crate) pending: Option<RowKey>,
    /// The id a New Folder's create asked for, while the grid has not yet
    /// said which id it gave the folder (Second Life's AIS3 mints its own):
    /// the rename starts on the answer
    /// ([`follow_created_folders`](crate::inventory_actions::follow_created_folders)).
    pub(crate) awaiting_folder: Option<InventoryFolderKey>,
    /// The live in-row editor.
    active: Option<ActiveRename>,
}

/// The live inline-rename editor's entities.
#[derive(Debug, Clone, Copy)]
struct ActiveRename {
    /// The row key being renamed.
    key: RowKey,
    /// The key's index in the view when the editor opened.
    index: usize,
    /// The pooled row entity hosting the editor.
    row: Entity,
    /// The text field.
    field: Entity,
}

/// Entity handles for the window's parts, so the systems can find them without
/// re-querying by marker every frame.
#[derive(Resource)]
pub(crate) struct InventoryUi {
    /// The panel root (carries [`UiPanelShown`]).
    panel: Entity,
    /// The scrolling viewport (carries [`VirtualList`]).
    viewport: Entity,
    /// The search text field.
    search: Entity,
    /// The reusable tab strip ([`crate::ui_tab`]) whose active index selects the
    /// list — mapped through [`TAB_ORDER`] by [`bridge_tab_selection`].
    tab_strip: Entity,
}

impl InventoryUi {
    /// The scrolling viewport entity (carries [`VirtualList`]) — the drag-and-
    /// drop module maps pointer positions to rows against it.
    pub(crate) const fn viewport(&self) -> Entity {
        self.viewport
    }
}

/// The inventory list each tab of the strip selects, in the strip's button
/// order. The one place the widget's index and the domain enum are tied
/// together — [`bridge_tab_selection`] reads it, and the labels below are spawned
/// in the same order.
const TAB_ORDER: [InventoryTab; 3] = [
    InventoryTab::Everything,
    InventoryTab::Recent,
    InventoryTab::Worn,
];

/// One row of the flattened inventory view, fully resolved for drawing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DisplayRow {
    /// What this row refers to (for a click).
    key: RowKey,
    /// The tree depth, driving the indent.
    depth: usize,
    /// The label text.
    name: String,
    /// The type icon glyph.
    icon: &'static str,
    /// The expand-arrow state.
    arrow: RowArrow,
    /// What the row draws after its label — the link marker, the withheld
    /// owner permissions, the worn marker. Kept as the facts rather than the
    /// text, because how wide the panel is decides how they are spelled
    /// ([`SuffixStyle`]).
    decorations: RowDecorations,
    /// Whether the label is drawn **bold** — a currently worn item, so the
    /// outfit stands out in the tree (the reference's worn emphasis,
    /// `LLItemBridge::getLabelStyle`).
    bold: bool,
    /// Whether the label is drawn **italic** — an inventory link that is not
    /// worn (the reference's link emphasis; worn wins over link).
    italic: bool,
}

impl DisplayRow {
    /// What this row refers to.
    pub(crate) const fn key(&self) -> RowKey {
        self.key
    }

    /// The row's label text.
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// The row's type-icon glyph.
    pub(crate) const fn icon(&self) -> &'static str {
        self.icon
    }
}

/// What a [`DisplayRow`] points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum RowKey {
    /// A folder, which a click expands or collapses.
    Folder(InventoryFolderKey),
    /// An item (context actions and drag-and-drop resolve it through the
    /// model).
    Item(InventoryKey),
}

/// A row's expand-arrow state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowArrow {
    /// A collapsed folder.
    Collapsed,
    /// An expanded folder.
    Expanded,
    /// A leaf (item, or a folder shown flat in search) — no arrow.
    Leaf,
}

impl RowArrow {
    /// The glyph classes this arrow state wears beside [`glyph::GLYPH_CLASS`]:
    /// the [`glyph::DISCLOSURE`] slot for a folder, with [`glyph::EXPANDED`]
    /// when it is open. Which triangle each is drawn as is the skin's.
    ///
    /// None for a leaf, whose host then matches only the empty baseline — the
    /// arrow sits in a min-width column ([`ARROW_COL_WIDTH`]), so an item's
    /// blank arrow still lines its icon up under a folder's.
    const fn classes(self) -> &'static [&'static str] {
        match self {
            Self::Collapsed => &[glyph::DISCLOSURE],
            Self::Expanded => &[glyph::DISCLOSURE, glyph::EXPANDED],
            Self::Leaf => &[],
        }
    }

    /// Put an arrow host's classes into this state, touching the list only
    /// where it changes.
    fn apply(self, classes: &mut Mut<'_, ClassList>) {
        for class in [glyph::DISCLOSURE, glyph::EXPANDED] {
            set_state_class(classes, class, self.classes().contains(&class));
        }
    }

    /// A host for this arrow, in `font` and the chrome text role.
    fn host(self, font: TextFont) -> impl Bundle {
        (
            Text::default(),
            PseudoElementsSupport,
            font,
            TextColor(CHROME_COLOR),
            ClassList::new_with_classes(
                [glyph::GLYPH_CLASS]
                    .into_iter()
                    .chain(role_class(CHROME_COLOR))
                    .chain(self.classes().iter().copied()),
            ),
        )
    }
}

/// A toolbar action, emitted by a tab or expand/collapse button and applied by
/// [`apply_ui_actions`].
#[derive(Message, Debug, Clone, Copy)]
pub(crate) enum InventoryUiAction {
    /// Switch to a tab.
    SelectTab(InventoryTab),
    /// Expand every folder.
    ExpandAll,
    /// Collapse every folder.
    CollapseAll,
    /// Toggle a folder's expand state (from a row click).
    ToggleFolder(InventoryFolderKey),
    /// Expand one folder (idempotent) — the drag-hover auto-expand
    /// ([`crate::inventory_drag`]), which must never *collapse* the folder a
    /// drag lingers over.
    ExpandFolder(InventoryFolderKey),
}

/// The `element` the inventory gear menu attributes its picks to, so
/// [`route_gear_menu`] routes its own menu and no other.
const INVENTORY_GEAR_ELEMENT: &str = "inventory-gear";

/// The condition key held while items sort by name.
const GEAR_SORT_NAME: &str = "gear-sort-by-name";

/// The condition key held while items sort newest-first.
const GEAR_SORT_DATE: &str = "gear-sort-by-date";

/// The condition key held while system folders sort to the top.
const GEAR_SYSTEM_TOP: &str = "gear-system-folders-top";

/// The condition key for "Sort Folders Always by Name" — always held, since
/// folders are permanently name-sorted (no folder dates on the wire); the
/// entry itself stays greyed.
const GEAR_FOLDERS_BY_NAME: &str = "gear-folders-by-name";

/// The condition key held while the filters floater is open.
const GEAR_FILTERS_OPEN: &str = "gear-filters-open";

/// The condition key held while the gallery floater is open.
const GEAR_GALLERY_OPEN: &str = "gear-gallery-open";

/// The inventory window's gear (options) menu — the reference's
/// `menu_inventory_gear_default` set (minus the Firestorm-only extras, the
/// way the context menus omit the marketplace block), on [`crate::menu`]'s
/// reusable widget. Its label is the gear glyph (U+2699). Entries whose
/// feature does not exist yet keep their reference place greyed on
/// [`UNIMPLEMENTED`](crate::menu::UNIMPLEMENTED).
static INVENTORY_GEAR_MENU: MenuDef = MenuDef {
    label_key: "menu-inventory-gear",
    items: &[
        MenuItemDef::Command(
            MenuCommand::new("menu-inventory-new-inventory-window", "new-window")
                .enabled_when(crate::menu::UNIMPLEMENTED),
        ),
        MenuItemDef::Separator,
        MenuItemDef::Command(
            MenuCommand::new("menu-inventory-gallery-view", "gallery-view")
                .checked_when(GEAR_GALLERY_OPEN),
        ),
        MenuItemDef::Separator,
        MenuItemDef::Command(
            MenuCommand::new("menu-inventory-sort-by-name", "sort-by-name")
                .checked_when(GEAR_SORT_NAME),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inventory-sort-by-most-recent", "sort-by-recent")
                .checked_when(GEAR_SORT_DATE),
        ),
        MenuItemDef::Command(
            MenuCommand::new(
                "menu-inventory-sort-folders-always-by-name",
                "sort-folders-by-name",
            )
            .checked_when(GEAR_FOLDERS_BY_NAME)
            .enabled_when(crate::menu::UNIMPLEMENTED),
        ),
        MenuItemDef::Command(
            MenuCommand::new(
                "menu-inventory-sort-system-folders-to-top",
                "sort-system-folders-to-top",
            )
            .checked_when(GEAR_SYSTEM_TOP),
        ),
        MenuItemDef::Separator,
        MenuItemDef::Command(
            MenuCommand::new("menu-inventory-show-filters", "show-filters")
                .checked_when(GEAR_FILTERS_OPEN),
        ),
        MenuItemDef::Command(MenuCommand::new(
            "menu-inventory-reset-filters",
            "reset-filters",
        )),
        MenuItemDef::Command(MenuCommand::new(
            "menu-inventory-expand-all-folders",
            "expand-all",
        )),
        MenuItemDef::Command(MenuCommand::new(
            "menu-inventory-collapse-all-folders",
            "collapse-all",
        )),
        MenuItemDef::Separator,
        MenuItemDef::Command(MenuCommand::new(
            "menu-inventory-empty-lost-and-found",
            "empty-lost-and-found",
        )),
        MenuItemDef::Separator,
        MenuItemDef::Command(
            MenuCommand::new("menu-inventory-save-texture-as", "save-texture")
                .enabled_when(crate::menu::UNIMPLEMENTED),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inventory-share", "share")
                .enabled_when(crate::menu::UNIMPLEMENTED),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inventory-find-original", "find-original")
                .enabled_when(crate::menu::UNIMPLEMENTED),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inventory-find-all-links", "find-links")
                .enabled_when(crate::menu::UNIMPLEMENTED),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inventory-replace-links", "replace-links")
                .enabled_when(crate::menu::UNIMPLEMENTED),
        ),
        MenuItemDef::Separator,
        MenuItemDef::Command(
            MenuCommand::new("menu-inventory-show-links", "filter-show-links")
                .enabled_when(crate::menu::UNIMPLEMENTED),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inventory-show-only-links", "filter-only-links")
                .enabled_when(crate::menu::UNIMPLEMENTED),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inventory-hide-links", "filter-hide-links")
                .enabled_when(crate::menu::UNIMPLEMENTED),
        ),
        MenuItemDef::Separator,
        MenuItemDef::Command(MenuCommand::new(
            "menu-inventory-empty-trash",
            "empty-trash",
        )),
    ],
};

/// The marker on the gear button's host entity, whose [`MenuConditions`] the
/// sort / filter check marks read.
#[derive(Component)]
struct InventoryGearHost;

/// Keep the gear host's [`MenuConditions`] current: which sort mode is
/// active, and whether the filters floater is open. Gated on the inventory
/// floater being shown (the gear menu is unreachable while it is closed);
/// the condition list is rebuilt into a reused `Local` scratch buffer, so
/// the steady state allocates nothing.
fn update_gear_conditions(
    state: Res<InventoryState>,
    floaters: Query<(Entity, &crate::floater::Floater)>,
    gallery_ui: Option<Res<crate::inventory_gallery::GalleryUi>>,
    panels: Query<&UiPanelShown>,
    mut hosts: Query<&mut MenuConditions, With<InventoryGearHost>>,
    mut wanted: Local<Vec<&'static str>>,
) {
    // By stable id — the lazily-built filters floater has no resource until
    // its first open.
    let filters_open =
        crate::floater::floater_panel(&floaters, crate::inventory_filters::FILTERS_FLOATER_ID)
            .and_then(|panel| panels.get(panel).ok())
            .is_some_and(|shown| shown.0);
    let gallery_open = gallery_ui
        .and_then(|ui| panels.get(ui.panel()).ok().map(|shown| shown.0))
        .unwrap_or(false);
    wanted.clear();
    wanted.push(if state.sort.by_date {
        GEAR_SORT_DATE
    } else {
        GEAR_SORT_NAME
    });
    if state.sort.system_folders_to_top {
        wanted.push(GEAR_SYSTEM_TOP);
    }
    wanted.push(GEAR_FOLDERS_BY_NAME);
    if filters_open {
        wanted.push(GEAR_FILTERS_OPEN);
    }
    if gallery_open {
        wanted.push(GEAR_GALLERY_OPEN);
    }
    for mut conditions in &mut hosts {
        if conditions.0 != *wanted {
            conditions.0.clone_from(&wanted);
        }
    }
}

/// The marker on the **+** (create) button's host entity, whose
/// [`MenuConditions`] the New Settings entries read.
#[derive(Component)]
struct InventoryAddHost;

/// Keep the **+** menu host's [`MenuConditions`] current: whether the grid can
/// hold a settings asset at all, which is what greys the New Settings entries —
/// the reference's `LLPanelMainInventory::isSettingsFolder`-adjacent enable
/// callback, which is `LLEnvironment::isInventoryEnabled`.
fn update_add_conditions(
    support: Res<crate::inventory_actions::SettingsInventorySupport>,
    mut hosts: Query<&mut MenuConditions, With<InventoryAddHost>>,
) {
    let wanted: &[&'static str] = if support.supported() {
        &[crate::inventory_actions::CAN_CREATE_SETTINGS]
    } else {
        &[]
    };
    for mut conditions in &mut hosts {
        if conditions.0 != wanted {
            conditions.0 = wanted.to_vec();
        }
    }
}

/// The gear menu's widgets, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the floaters an item opens,
/// the filters floater's own handles, the panels it shows, and the fields a
/// reset clears.
#[derive(bevy::ecs::system::SystemParam)]
struct GearWidgets<'w, 's> {
    /// The open floaters, for the one an entry opens or toggles.
    floaters: Query<'w, 's, (Entity, &'static crate::floater::Floater)>,
    /// The filters floater's handles; the field reset needs its content built.
    filters_ui: Option<Res<'w, crate::inventory_filters::InventoryFiltersUi>>,
    /// The panels a toggle shows or hides.
    panels: Query<'w, 's, &'static mut UiPanelShown>,
    /// The filter fields a reset clears.
    fields: Query<'w, 's, &'static mut EditableText>,
}

/// Route the gear menu's picks (a [`UiAction`]): the expand / collapse and
/// sort toggles act on the window state, Show / Reset Filters drive the
/// filters floater ([`crate::inventory_filters`]), and the two emptiers issue
/// the same purge the context menu does.
fn route_gear_menu(
    mut picks: MessageReader<UiAction>,
    mut actions: MessageWriter<InventoryUiAction>,
    mut state: ResMut<InventoryState>,
    mut filter_state: ResMut<crate::inventory_filters::InventoryFilterState>,
    widgets: GearWidgets,
    model: Res<InventoryModel>,
    mut commands: MessageWriter<SlCommand>,
) {
    let GearWidgets {
        floaters,
        // Still wanted alongside the by-id toggle: the field-text reset below
        // only has fields to clear once the filters content is built.
        filters_ui,
        mut panels,
        mut fields,
    } = widgets;
    for pick in picks.read() {
        if pick.element != INVENTORY_GEAR_ELEMENT {
            continue;
        }
        match pick.action {
            "expand-all" => {
                actions.write(InventoryUiAction::ExpandAll);
            }
            "collapse-all" => {
                actions.write(InventoryUiAction::CollapseAll);
            }
            "sort-by-name" => {
                state.sort.by_date = false;
            }
            "sort-by-recent" => {
                state.sort.by_date = true;
            }
            "sort-system-folders-to-top" => {
                state.sort.system_folders_to_top = !state.sort.system_folders_to_top;
            }
            "show-filters" => {
                crate::floater::toggle_floater(
                    &floaters,
                    &mut panels,
                    crate::inventory_filters::FILTERS_FLOATER_ID,
                );
            }
            "reset-filters" => {
                crate::inventory_filters::apply_reset(
                    &mut filter_state,
                    filters_ui.as_deref(),
                    &mut fields,
                );
            }
            "empty-trash" => {
                if let Some(trash) = model.folder_by_type(FolderType::Trash) {
                    commands.write(SlCommand(Command::PurgeInventoryDescendents(trash)));
                    commands.write(SlCommand(Command::QueryInventoryFolders));
                    query_folder_page(trash, &mut commands);
                }
            }
            "empty-lost-and-found" => {
                if let Some(lost) = model.folder_by_type(FolderType::LostAndFound) {
                    commands.write(SlCommand(Command::PurgeInventoryDescendents(lost)));
                    commands.write(SlCommand(Command::QueryInventoryFolders));
                    query_folder_page(lost, &mut commands);
                }
            }
            _other => {}
        }
    }
}

// ---------------------------------------------------------------------------
// Icons
// ---------------------------------------------------------------------------

/// The emoji glyph for an inventory item's type — the viewer's font stack paints
/// colour emoji, so a glyph stands in for the reference viewer's icon textures
/// (which are not among the assets we ship).
#[must_use]
pub const fn item_icon(inv_type: InventoryType) -> &'static str {
    match inv_type {
        InventoryType::Texture => "\u{1f5bc}\u{fe0f}",
        InventoryType::Sound => "\u{1f50a}",
        InventoryType::CallingCard => "\u{1f4c7}",
        InventoryType::Landmark => "\u{1f4cd}",
        InventoryType::Object | InventoryType::Attachment => "\u{1f4e6}",
        InventoryType::Notecard => "\u{1f4c4}",
        InventoryType::Category => "\u{1f4c1}",
        InventoryType::Script => "\u{1f4dc}",
        InventoryType::Snapshot => "\u{1f4f7}",
        InventoryType::Wearable => "\u{1f455}",
        InventoryType::Animation => "\u{1f3c3}",
        InventoryType::Gesture => "\u{1f44b}",
        InventoryType::Mesh => "\u{1f4d0}",
        InventoryType::Settings => "\u{2699}\u{fe0f}",
        InventoryType::Material => "\u{1f3a8}",
        _other => "\u{2753}",
    }
}

/// The glyph for an inventory item, refining a clothing / body-part wearable to
/// its per-[`WearableType`] icon. The reference viewer keys a wearable's icon on
/// its type (`LLInventoryIcon`'s clothing / body-part sub-tables), which for an
/// inventory item lives in the low byte of the item flags (LL's
/// `II_FLAGS_SUBTYPE_MASK`). Non-wearable items key on the inventory type alone.
pub(crate) fn item_glyph(inv_type: InventoryType, flags: u32) -> &'static str {
    if matches!(inv_type, InventoryType::Wearable) {
        let subtype = u8::try_from(flags & 0xff).unwrap_or_default();
        wearable_icon(WearableType::from_code(subtype))
    } else {
        item_icon(inv_type)
    }
}

/// A distinct emoji glyph per wearable slot, standing in for the reference
/// viewer's per-type clothing / body-part icon textures (which we do not ship).
/// Body parts (shape / skin / hair / eyes) and every clothing layer each read at
/// a glance rather than collapsing to a single shirt.
const fn wearable_icon(wearable_type: WearableType) -> &'static str {
    match wearable_type {
        // Body parts.
        WearableType::Shape => "\u{1f9cd}", // 🧍 person standing
        WearableType::Skin => "\u{1f9d1}",  // 🧑 person
        WearableType::Hair => "\u{1f487}",  // 💇 haircut
        WearableType::Eyes => "\u{1f440}",  // 👀 eyes
        // Clothing layers.
        WearableType::Shirt => "\u{1f455}",          // 👕 t-shirt
        WearableType::Pants => "\u{1f456}",          // 👖 jeans
        WearableType::Shoes => "\u{1f45f}",          // 👟 running shoe
        WearableType::Socks => "\u{1f9e6}",          // 🧦 socks
        WearableType::Jacket => "\u{1f9e5}",         // 🧥 coat
        WearableType::Gloves => "\u{1f9e4}",         // 🧤 gloves
        WearableType::Undershirt => "\u{1f3bd}",     // 🎽 running shirt
        WearableType::Underpants => "\u{1fa72}",     // 🩲 briefs
        WearableType::Skirt => "\u{1f457}",          // 👗 dress
        WearableType::Alpha => "\u{1fae5}",          // 🫥 dotted-line face
        WearableType::Tattoo => "\u{1f58b}\u{fe0f}", // 🖋️ fountain pen
        WearableType::Physics => "\u{269b}\u{fe0f}", // ⚛️ atom
        WearableType::Universal => "\u{1f310}",      // 🌐 globe
        // An unknown / future wearable slot.
        _ => "\u{1f9f5}", // 🧵 spool of thread
    }
}

/// The emoji glyph for a folder, keyed on its type (with a distinct open glyph
/// when expanded) — trash, current outfit, favourites and the rest read at a
/// glance; a plain folder is the default.
pub(crate) const fn folder_icon(folder_type: FolderType, expanded: bool) -> &'static str {
    match folder_type {
        FolderType::Trash => "\u{1f5d1}\u{fe0f}",
        FolderType::CurrentOutfit | FolderType::Outfit => "\u{1f454}",
        FolderType::MyOutfits => "\u{1f45a}",
        FolderType::Favorite => "\u{2b50}",
        FolderType::LostAndFound => "\u{1f4ca}",
        FolderType::Inbox | FolderType::Outbox => "\u{1f4ec}",
        FolderType::MarketplaceListings | FolderType::MarketplaceStock => "\u{1f6d2}",
        // A listing's version folder (the reference's FT_MARKETPLACE_VERSION
        // icon, which it draws for any plain folder two levels into the
        // Marketplace Listings folder).
        FolderType::MarketplaceVersion => "\u{1f4e6}",
        _other => {
            if expanded {
                "\u{1f4c2}"
            } else {
                "\u{1f4c1}"
            }
        }
    }
}

/// A short label for a legacy worn wearable's type, for the Worn tab's fallback.
const fn wearable_label(wearable_type: WearableType) -> &'static str {
    match wearable_type {
        WearableType::Shape => "Shape",
        WearableType::Skin => "Skin",
        WearableType::Hair => "Hair",
        WearableType::Eyes => "Eyes",
        WearableType::Shirt => "Shirt",
        WearableType::Pants => "Pants",
        WearableType::Shoes => "Shoes",
        WearableType::Socks => "Socks",
        WearableType::Jacket => "Jacket",
        WearableType::Gloves => "Gloves",
        WearableType::Undershirt => "Undershirt",
        WearableType::Underpants => "Underpants",
        WearableType::Skirt => "Skirt",
        WearableType::Alpha => "Alpha",
        WearableType::Tattoo => "Tattoo",
        WearableType::Physics => "Physics",
        WearableType::Universal => "Universal",
        _other => "Wearable",
    }
}

// ---------------------------------------------------------------------------
// Toggle
// ---------------------------------------------------------------------------

/// The hosting floater's [`crate::floater::FloaterSpec::id`] — it also keys the
/// window's remembered geometry in the settings store
/// ([`sl_viewer_ui_widgets::floater_persist`]).
pub const INVENTORY_FLOATER_ID: &str = "inventory";

/// Refresh the inventory whenever the window becomes visible — whether opened
/// from the menu (by pick or by its `Ctrl+I` accelerator) or **restored open**
/// from saved settings ([`sl_viewer_ui_widgets::floater_persist`]), since both
/// just flip the floater's [`UiPanelShown`].
///
/// A cheap local snapshot each time: the login skeleton may have arrived after a
/// previous open, and folders can be created during the session.
fn refresh_inventory_on_show(
    ui: Option<Res<InventoryUi>>,
    changed: Query<&UiPanelShown, Changed<UiPanelShown>>,
    panels: Query<&UiPanelShown>,
    state: Res<InventoryState>,
    mut model: ResMut<InventoryModel>,
    mut commands: MessageWriter<SlCommand>,
) {
    let Some(ui) = ui else {
        return;
    };
    // `get` on a `Changed` query yields the panel only on the frame its
    // visibility flips (the close transition is filtered below). The **first**
    // open needs the `is_added` arm instead: the lazily-built content inserts
    // `InventoryUi` a frame *after* the flip, so the flip frame alone would
    // miss it and this refresh — which the folder tree relies on, the login
    // skeleton being only the roots — would never fire for a window restored
    // open by the persisted settings.
    let opened = changed.get(ui.panel).is_ok_and(|shown| shown.0)
        || (ui.is_added() && panels.get(ui.panel).is_ok_and(|shown| shown.0));
    if opened {
        commands.write(SlCommand(Command::QueryInventoryFolders));
        // The Worn tab wants the COF contents; harmless if already held.
        request_worn_source(&mut model, &mut commands);
        // The context menu's wear / take-off gating reads the legacy worn set;
        // keep it fresh whenever the window opens.
        commands.write(SlCommand(Command::RequestWearables));
        // Re-opening onto the Worn tab needs the hierarchy sources too.
        if state.tab == InventoryTab::Worn {
            request_all_agent_folders(&mut model, &mut commands);
        }
    }
}

// ---------------------------------------------------------------------------
// Event ingestion
// ---------------------------------------------------------------------------

/// The default for [`SkeletonMergeBudget`]: skeleton folders merged per frame.
const DEFAULT_INVENTORY_MERGE_BUDGET: usize = 1000;

/// The per-frame cap on login-skeleton folders [`drain_skeleton_merge`] folds
/// into the model (env `SL_VIEWER_INVENTORY_MERGE_BUDGET`) — a large
/// inventory's skeleton (thousands of folders) lands over a few frames
/// instead of one allocation-heavy burst.
#[derive(Resource)]
struct SkeletonMergeBudget {
    /// How many folders may merge each frame.
    per_frame: usize,
}

impl Default for SkeletonMergeBudget {
    fn default() -> Self {
        Self {
            per_frame: crate::world_api::env_budget(
                "SL_VIEWER_INVENTORY_MERGE_BUDGET",
                DEFAULT_INVENTORY_MERGE_BUDGET,
            ),
        }
    }
}

/// The parked login-skeleton batches awaiting the budgeted merge: each entry
/// is the event's shared folder slice plus the next-unmerged offset, drained
/// front-first by [`drain_skeleton_merge`]. `finalize_first_load` latches the
/// one-shot first-load work (root expansion) until the whole backlog has
/// merged.
#[derive(Resource, Default)]
struct PendingSkeletonMerge {
    /// Batches not yet fully merged, oldest first.
    batches: VecDeque<(Arc<[FolderInfo]>, usize)>,
    /// Run the first-load finalisation once the backlog empties.
    finalize_first_load: bool,
}

/// Merge up to [`SkeletonMergeBudget`] parked skeleton folders into the model
/// per frame; when the backlog empties, prefetch the COF (one-shot) and, on
/// the first load, expand the agent roots (not the huge read-only Library)
/// and pull their items — exactly the work the unchunked ingest used to do
/// inline after its single monolithic merge.
fn drain_skeleton_merge(
    mut pending: ResMut<PendingSkeletonMerge>,
    budget: Res<SkeletonMergeBudget>,
    mut model: ResMut<InventoryModel>,
    mut commands: MessageWriter<SlCommand>,
) {
    if pending.batches.is_empty() {
        return;
    }
    let mut merged = 0_usize;
    while merged < budget.per_frame {
        let Some((batch, cursor)) = pending.batches.front_mut() else {
            break;
        };
        let take = batch
            .len()
            .saturating_sub(*cursor)
            .min(budget.per_frame.saturating_sub(merged));
        let end = cursor.saturating_add(take);
        if let Some(chunk) = batch.get(*cursor..end) {
            model.merge_folders(chunk, false);
        }
        *cursor = end;
        merged = merged.saturating_add(take);
        if *cursor >= batch.len() {
            let _done = pending.batches.pop_front();
        }
    }
    if !pending.batches.is_empty() {
        return;
    }
    // The whole skeleton is merged. The COF is now (or already) known: fetch
    // its contents once, up front, so the `(worn)` / bold markers appear
    // without the user first opening Current Outfit / the Worn tab (and
    // without waiting on the background crawl). A one-shot, so the repeated
    // `InventoryFolders` a re-bake produces do not re-fire it.
    if let Some(cof) = model.claim_cof_prefetch() {
        commands.write(SlCommand(Command::RequestFolderContents(cof)));
    }
    if pending.finalize_first_load {
        pending.finalize_first_load = false;
        // Show the top level: expand the agent roots (not the huge read-only
        // Library) and pull their items.
        let roots: Vec<InventoryFolderKey> = model
            .roots
            .iter()
            .copied()
            .filter(|root| !model.library_folders.contains(root))
            .collect();
        for root in roots {
            model.expanded.insert(root);
            request_folder(&mut model, root, &mut commands);
        }
    }
}

/// Rebind a saved item to its new asset and refresh the folder it lives in.
///
/// Both halves matter: the in-place rebind fixes the very next open (the
/// editor reads the item's asset id straight out of the model), and the folder
/// re-query brings back whatever else the save changed server-side.
fn rebind_saved_asset(
    model: &mut InventoryModel,
    item: Uuid,
    new_asset: Uuid,
    commands: &mut MessageWriter<SlCommand>,
) {
    let Some(folder) = model.rebind_asset(InventoryKey::from(item), new_asset) else {
        return;
    };
    if model.requested.contains(&folder) {
        query_folder_page(folder, commands);
    }
}

/// Fold the high-level inventory events into [`InventoryModel`], marking the view
/// dirty (via `InventoryModel`'s change tick) whenever something it draws moved.
fn ingest_inventory(
    mut events: MessageReader<SlEvent>,
    mut model: ResMut<InventoryModel>,
    mut pending_merge: ResMut<PendingSkeletonMerge>,
    mut commands: MessageWriter<SlCommand>,
) {
    for event in events.read() {
        match &event.0 {
            SlSessionEvent::InventoryFolders(folders) => {
                // The login skeleton can carry thousands of folders; park the
                // (shared) slice and merge it a budgeted chunk per frame in
                // [`drain_skeleton_merge`] (chained right after this system,
                // so a small skeleton still lands the same frame). The
                // first-load finalisation (COF prefetch, root expansion) runs
                // once the whole backlog has merged.
                if !model.folders_loaded {
                    pending_merge.finalize_first_load = true;
                }
                // Mark the skeleton as known immediately so a repeat
                // `InventoryFolders` during the chunked merge (a re-bake) does
                // not re-queue the first-load work, and the raw
                // `InventorySkeleton` fallback stays suppressed.
                model.folders_loaded = true;
                pending_merge.batches.push_back((Arc::clone(folders), 0));
            }
            SlSessionEvent::LibraryInventory(folders) => {
                model.merge_library_folders(folders);
            }
            SlSessionEvent::InventoryFolderPage {
                folder,
                state,
                folders,
                items,
                prev,
            } => {
                model.requested.insert(*folder);
                if let Some(state) = state {
                    model.set_folder_state(*folder, *state);
                }
                // A page carries the folder's sub-folders too; merging them fills
                // in the Library subtree (whose structure the login skeleton does
                // not fully carry) as it is browsed.
                let library = model.library_folders.contains(folder);
                model.merge_folders(folders, library);
                // A complete page is the whole child list, so a sub-folder it
                // no longer names was removed (an emptied Trash, a purge). The
                // event does not say where a page began, so this leans on
                // `query_folder_page` being the viewer's only query, and it
                // always starts at the first entry: no cursor means all of it.
                if prev.is_none() {
                    model.prune_unlisted_children(*folder, folders);
                }
                model.set_items(*folder, items);
            }
            SlSessionEvent::InventoryDescendents { folder_id, .. } => {
                // The async fetch of a folder finished; re-query to get the page
                // in resolved (`ItemInfo`) form from the now-loaded model.
                if model.requested.contains(folder_id) {
                    query_folder_page(*folder_id, &mut commands);
                }
            }
            SlSessionEvent::InventoryBulkUpdate { folders, items, .. } => {
                // A folder a bulk update brings (a contents purchase, a given
                // folder) is news to its parent's page: re-query the parent so
                // the tree lists it.
                for folder in folders {
                    if let Some(parent) = folder.parent_id
                        && model.requested.contains(&parent)
                    {
                        query_folder_page(parent, &mut commands);
                    }
                }
                for item in items {
                    model.push_recent(
                        item.item_id,
                        item.name.clone(),
                        resolved_inv_type(item.item_type, item.inv_type),
                        item.flags,
                    );
                    // A bulk update is how a paste-copy, a give, or a created
                    // item lands; re-query its folder (if we hold it) so the
                    // tree shows the new item without a manual refresh.
                    if model.requested.contains(&item.folder_id) {
                        query_folder_page(item.folder_id, &mut commands);
                    }
                }
            }
            // The grid removed items or folders (a no-copy object restored to
            // its last position, a delete from another session). The session
            // has already dropped them from its model; re-read the folders
            // that held them, and a removed folder's parent, whose complete
            // page then prunes it.
            SlSessionEvent::InventoryItemsRemoved { items } => {
                refresh_after_removal(&model, &[], items, &mut commands);
            }
            SlSessionEvent::InventoryFoldersRemoved { folders } => {
                refresh_after_removal(&model, folders, &[], &mut commands);
            }
            SlSessionEvent::InventoryObjectsRemoved { folders, items } => {
                refresh_after_removal(&model, folders, items, &mut commands);
            }
            SlSessionEvent::InventoryItemCreated { item, .. } => {
                model.push_recent(
                    item.item_id,
                    item.name.clone(),
                    resolved_inv_type(item.item_type, item.inv_type),
                    item.flags,
                );
                // The session cached the fresh item; re-query its folder so
                // the tree shows it immediately (a New Notecard / Script /
                // Gesture would otherwise only appear after an unrelated
                // refresh).
                request_folder(&mut model, item.folder_id, &mut commands);
            }
            // An upload **created** an item. No grid announces this one — both
            // Second Life and OpenSim were measured silent after a
            // `NewFileAgentInventory` completion — so the item is on the grid
            // and missing from this window until something re-fetches the
            // folder. The runtime has already filed it in the session's model
            // from the completion; re-read its folder, exactly as a created
            // item's announcement does above, and the row appears.
            SlSessionEvent::AssetUploaded {
                created: Some(item),
                ..
            } => {
                model.push_recent(
                    item.item_id,
                    item.name.clone(),
                    resolved_inv_type(item.item_type, item.inv_type),
                    item.flags,
                );
                request_folder(&mut model, item.folder_id, &mut commands);
            }
            // A save wrote a new asset and the grid rebound the item to it.
            // Follow, or the next open of that item fetches the asset it had
            // *before* the save — which is how a saved notecard read back
            // blank on OpenSim, where a fresh notecard's placeholder asset is
            // a single NUL byte.
            SlSessionEvent::AssetUploaded {
                new_asset,
                new_inventory_item: Some(item),
                created: None,
            }
            | SlSessionEvent::ScriptUploaded {
                new_asset: Some(new_asset),
                new_inventory_item: Some(item),
                ..
            } => {
                rebind_saved_asset(&mut model, *item, *new_asset, &mut commands);
            }
            SlSessionEvent::AgentWearables { wearables, .. } => {
                model.wearables.clone_from(wearables);
            }
            // The login inventory skeleton arrived: snapshot it into the model
            // now, at login, so the system folders (Trash, Objects, …) that the
            // object pie's derez needs are known even when the inventory window
            // was never opened. On Second Life the server-bake handshake already
            // queries the folders once its capability appears; OpenSim offers no
            // such capability, so without this the model stayed empty until the
            // window opened and object-menu Delete / Take found no Trash / Objects
            // folder (viewer-opensim-trash-folder-not-resolved). Routing through
            // `QueryInventoryFolders` — rather than merging the raw skeleton here —
            // reuses the one `InventoryFolders` handler above, so the first-load
            // root expansion happens identically on every grid.
            SlSessionEvent::InventorySkeleton(_) if !model.folders_loaded => {
                commands.write(SlCommand(Command::QueryInventoryFolders));
            }
            _other => {}
        }
    }
}

/// An announced item's inventory class from its raw type bytes, as the
/// reference acts on it (`InventoryType::resolved_for`): the asset type wins
/// when the two disagree, as Second Life's do for an object worn from the world.
fn resolved_inv_type(item_type: i8, inv_type: i8) -> InventoryType {
    InventoryType::from_code(i32::from(inv_type))
        .resolved_for(AssetType::from_code(i32::from(item_type)))
}

/// Ensure the Worn tab has a source: request the COF's contents if it is known
/// and not yet held.
fn request_worn_source(model: &mut InventoryModel, commands: &mut MessageWriter<SlCommand>) {
    if let Some(cof) = model.cof
        && model.needs_fetch(cof)
    {
        request_folder(model, cof, commands);
    }
}

/// Request the contents of every not-yet-fetched folder of the **agent** tree
/// (the Library stays lazy) — the Worn tab's way of locating each worn item's
/// place in the hierarchy. Each folder is requested at most once and the
/// session's fetcher serves repeats from its disk cache, so this converges.
pub(crate) fn request_all_agent_folders(
    model: &mut InventoryModel,
    commands: &mut MessageWriter<SlCommand>,
) {
    let wanted: Vec<InventoryFolderKey> = model
        .folders
        .keys()
        .copied()
        .filter(|key| !model.library_folders.contains(key) && model.needs_fetch(*key))
        .collect();
    for folder in wanted {
        request_folder(model, folder, commands);
    }
}

/// The folders whose pages change when the grid removes `folders` and
/// `items`: the folder each loaded item sat in and each removed folder's
/// parent, limited to the folders this window has asked for, each once.
fn folders_touched_by_removal(
    model: &InventoryModel,
    folders: &[InventoryFolderKey],
    items: &[InventoryKey],
) -> Vec<InventoryFolderKey> {
    let mut touched: Vec<InventoryFolderKey> = items
        .iter()
        .filter_map(|item| model.find_item(*item).map(|info| info.folder_id))
        .chain(
            folders
                .iter()
                .filter_map(|folder| model.folder_info(*folder).and_then(|info| info.parent_id)),
        )
        .filter(|folder| model.requested.contains(folder))
        .collect();
    touched.sort_unstable();
    touched.dedup();
    touched
}

/// Re-query the pages a grid removal changed (see
/// [`folders_touched_by_removal`]).
fn refresh_after_removal(
    model: &InventoryModel,
    folders: &[InventoryFolderKey],
    items: &[InventoryKey],
    commands: &mut MessageWriter<SlCommand>,
) {
    for folder in folders_touched_by_removal(model, folders, items) {
        query_folder_page(folder, commands);
    }
}

/// Mark a folder requested and query its page (which auto-schedules the session's
/// own fetch when the folder is not yet loaded).
pub fn request_folder(
    model: &mut InventoryModel,
    folder: InventoryFolderKey,
    commands: &mut MessageWriter<SlCommand>,
) {
    model.requested.insert(folder);
    query_folder_page(folder, commands);
}

/// Send the page query for a folder. Also the **refresh** path after a
/// mutation: the session's cache applies moves / renames / removals
/// optimistically, so re-querying a page immediately reflects them in the
/// model (used by [`crate::inventory_actions`] and [`crate::inventory_drag`]).
pub fn query_folder_page(folder: InventoryFolderKey, commands: &mut MessageWriter<SlCommand>) {
    commands.write(SlCommand(folder_page_query(folder)));
}

/// The page query [`query_folder_page`] sends, for a caller that collects its
/// commands before writing them.
pub(crate) const fn folder_page_query(folder: InventoryFolderKey) -> Command {
    Command::QueryInventoryFolder {
        folder,
        before: None,
        limit: FOLDER_PAGE_LIMIT,
    }
}

// ---------------------------------------------------------------------------
// Toolbar + search
// ---------------------------------------------------------------------------

/// Apply the toolbar actions: switch tab, expand / collapse all, or toggle one
/// folder — fetching contents lazily as folders open.
fn apply_ui_actions(
    mut actions: MessageReader<InventoryUiAction>,
    mut state: ResMut<InventoryState>,
    mut model: ResMut<InventoryModel>,
    mut commands: MessageWriter<SlCommand>,
) {
    for action in actions.read() {
        match *action {
            InventoryUiAction::SelectTab(tab) => {
                if state.tab != tab {
                    state.tab = tab;
                }
                if tab == InventoryTab::Worn {
                    request_worn_source(&mut model, &mut commands);
                    // Placing each worn item in its folder hierarchy needs the
                    // folder that holds it — unknowable until fetched — so the
                    // Worn tab kicks off the background fetch of every agent
                    // folder (the session's fetcher dedupes and disk-caches).
                    request_all_agent_folders(&mut model, &mut commands);
                }
            }
            InventoryUiAction::ExpandAll => {
                let keys: Vec<InventoryFolderKey> = model.folders.keys().copied().collect();
                for key in keys {
                    model.expanded.insert(key);
                    if model.needs_fetch(key) {
                        request_folder(&mut model, key, &mut commands);
                    }
                }
            }
            InventoryUiAction::CollapseAll => {
                model.expanded.clear();
            }
            InventoryUiAction::ToggleFolder(folder) => {
                if model.expanded.remove(&folder) {
                    // just collapsed
                } else {
                    model.expanded.insert(folder);
                    if model.needs_fetch(folder) {
                        request_folder(&mut model, folder, &mut commands);
                    }
                }
            }
            InventoryUiAction::ExpandFolder(folder) => {
                if model.expanded.insert(folder) && model.needs_fetch(folder) {
                    request_folder(&mut model, folder, &mut commands);
                }
            }
        }
    }
}

/// What a reveal moves, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the selection it lands on,
/// the keyboard focus it takes, the tab strip it may switch, and the virtual
/// list it scrolls.
#[derive(bevy::ecs::system::SystemParam)]
struct RevealTargets<'w, 's> {
    /// The selection the revealed row becomes.
    selection: ResMut<'w, InventorySelection>,
    /// The keyboard focus, which the list takes.
    focus: ResMut<'w, InputFocus>,
    /// The tab strip, switched to the tab the row lives in.
    strips: Query<'w, 's, &'static mut TabStrip>,
    /// The virtual list, scrolled to the revealed row.
    lists: Query<'w, 's, &'static mut VirtualList>,
}

/// Carry out a pending **"Show in Main view"** jump ([`PendingReveal`]): switch
/// to the Everything tab, expand the target item's ancestor folders (fetching
/// any whose contents are not held), select it and scroll it into view.
///
/// The jump is retried across frames because the reveal chains through the view
/// rebuild: expanding a folder changes the model, the next frame's
/// [`rebuild_view`] re-flattens it, and only then can the item's row index be
/// found to scroll to. A folder whose page must still be fetched resolves the
/// same way once it arrives; a target that never appears is abandoned after
/// [`REVEAL_MAX_FRAMES`] so it cannot hold the tab switched forever.
fn apply_pending_reveal(
    mut pending: ResMut<PendingReveal>,
    ui: Option<Res<InventoryUi>>,
    state: Res<InventoryState>,
    mut model: ResMut<InventoryModel>,
    view: Res<InventoryView>,
    targets: RevealTargets,
    mut commands: MessageWriter<SlCommand>,
) {
    let RevealTargets {
        mut selection,
        mut focus,
        mut strips,
        mut lists,
    } = targets;
    let Some(item) = pending.item else {
        return;
    };
    let Some(ui) = ui else {
        return;
    };
    // Give up on a reveal that has waited too long (its folder never loaded).
    pending.frames = pending.frames.saturating_add(1);
    if pending.frames > REVEAL_MAX_FRAMES {
        pending.item = None;
        return;
    }
    // Drive the tab strip to Everything; its own bridge turns this into the
    // `SelectTab` that flips `InventoryState`, keeping the highlight in sync.
    let everything = TAB_ORDER
        .iter()
        .position(|tab| *tab == InventoryTab::Everything)
        .unwrap_or(0);
    if let Ok(mut strip) = strips.get_mut(ui.tab_strip)
        && strip.active != everything
    {
        strip.active = everything;
    }
    // The item must live in a loaded folder to be revealed; until it does, keep
    // waiting (the folder page may still be in flight).
    let Some(folder) = model.find_item(item).map(|info| info.folder_id) else {
        return;
    };
    // Expand the item's folder and every ancestor up to the root, fetching any
    // whose contents are not held so the row can actually render.
    let mut current = Some(folder);
    for _step in 0..64 {
        let Some(key) = current else {
            break;
        };
        model.expanded.insert(key);
        if model.needs_fetch(key) {
            request_folder(&mut model, key, &mut commands);
        }
        current = model.folders.get(&key).and_then(|info| info.parent_id);
    }
    // Only once the tab has actually settled on Everything can the item's row
    // exist in the flattened view; find it and scroll it to the top, selecting
    // it. Until then, keep the reveal pending.
    if state.tab != InventoryTab::Everything {
        return;
    }
    if let Some(index) = view
        .rows()
        .iter()
        .position(|row| row.key() == RowKey::Item(item))
    {
        selection.select_single(RowKey::Item(item), index);
        if let Ok(mut list) = lists.get_mut(ui.viewport) {
            list.scroll_to_index(index);
        }
        // Focus the list so the wheel scrolls it immediately, exactly as a row
        // click does — without this the reveal lands but the wheel keeps zooming
        // the world camera until the user clicks a row to focus the list.
        focus.set(ui.viewport, FocusCause::Navigated);
        pending.item = None;
    }
}

/// Read the search field's live text into [`InventoryState::query`] when it
/// changes.
fn read_search_field(
    ui: Option<Res<InventoryUi>>,
    fields: Query<&EditableText>,
    mut state: ResMut<InventoryState>,
) {
    let Some(ui) = ui else {
        return;
    };
    let Ok(field) = fields.get(ui.search) else {
        return;
    };
    let text = field.value().to_string();
    if text != state.query {
        state.query = text;
    }
}

/// While the search field holds a query, ask for the contents of every folder
/// the window has not paged yet — the reference's background fetch on a filter
/// (`LLInventoryModelBackgroundFetch::start` from the filter edit). Folders
/// are paged only as they are opened, so without it a search finds nothing in
/// a folder the resident never opened, whatever the inventory holds. Swept
/// once per set of known folders: again only when the skeleton grows, and
/// afresh after the query is cleared.
fn fetch_everything_while_searching(
    state: Res<InventoryState>,
    mut model: ResMut<InventoryModel>,
    mut commands: MessageWriter<SlCommand>,
    mut swept: Local<Option<usize>>,
) {
    if state.query.trim().is_empty() {
        *swept = None;
        return;
    }
    let known = model.folders.len();
    if *swept == Some(known) {
        return;
    }
    *swept = Some(known);
    let wanted: Vec<InventoryFolderKey> = model
        .folders
        .keys()
        .copied()
        .filter(|folder| model.needs_fetch(*folder))
        .collect();
    for folder in wanted {
        request_folder(&mut model, folder, &mut commands);
    }
}

/// Seconds of typing quiet before a search-query edit re-flattens the view:
/// `InventoryModel::build_rows` walks the **whole** inventory (O(total
/// items)), so re-running it per keystroke on a large inventory is a
/// per-frame CPU burst the debounce collapses to one run per pause. Every
/// other trigger (tab, sort, filter, model change) stays immediate.
const QUERY_DEBOUNCE_SECS: f32 = 0.15;

/// What the row list is rebuilt from, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the inventory model, the
/// window's own tab / query state, the worn set the decorations read, the active
/// filters, and the login clock the Recent tab is measured from.
#[derive(bevy::ecs::system::SystemParam)]
struct RebuildSources<'w> {
    /// The inventory model the rows are folded out of.
    model: Res<'w, InventoryModel>,
    /// The window's tab, query and sort.
    state: Res<'w, InventoryState>,
    /// The worn set, for the row decorations and the Worn tab.
    worn: Res<'w, crate::inventory_actions::WornAttachments>,
    /// The active filters a row has to pass.
    filters: Res<'w, crate::inventory_filters::InventoryFilterState>,
    /// The login time the Recent tab's window starts at.
    login_time: Res<'w, crate::inventory_filters::SessionLoginTime>,
}

/// Recompute the flattened view whenever the model, tab or query changed, keep
/// the list's item count in step, and reset the scroll so a shorter new list is
/// not left scrolled past its end. A query-text edit is debounced by
/// [`QUERY_DEBOUNCE_SECS`]; everything else rebuilds immediately.
///
/// Registered behind [`crate::floater::floater_shown`], so no rebuild runs
/// while the floater is closed (login streaming would otherwise trigger one
/// full O(inventory) flatten per skeleton-merge frame that nobody can see).
/// Change ticks accumulate across the skipped frames, and
/// [`refresh_inventory_on_show`] marks the model on every open transition, so
/// the panel always opens onto exactly one catch-up rebuild.
///
/// While a query edit waits out the debounce the list is [`Busy`]: its rows
/// still show the old query's results, and a row is about to move or go, so a
/// click aimed at one now could land on another, or on the background.
#[expect(
    clippy::too_many_arguments,
    reason = "a Bevy system: each parameter is one resource or query it reads"
)]
fn rebuild_view(
    sources: RebuildSources,
    ui: Option<Res<InventoryUi>>,
    mut view: ResMut<InventoryView>,
    mut lists: Query<&mut VirtualList>,
    busy: Query<Has<Busy>>,
    mut commands: Commands,
    time: Res<Time>,
    mut last_query: Local<String>,
    mut deferred_since: Local<Option<f32>>,
) {
    let RebuildSources {
        model,
        state,
        worn,
        filters,
        login_time,
    } = sources;
    // A state change that ONLY moved the query text defers behind the typing
    // debounce; any other change (or a ripe deferral) rebuilds now.
    let mut due = model.is_changed() || worn.is_changed() || filters.is_changed();
    let mut reset_scroll = filters.is_changed();
    if state.is_changed() {
        let query_only = !due && state.query != *last_query;
        last_query.clone_from(&state.query);
        if query_only {
            *deferred_since = Some(time.elapsed_secs());
        } else {
            due = true;
            reset_scroll = true;
        }
    }
    if let Some(since) = *deferred_since {
        // A deferral ripens after the quiet window — or folds into an
        // immediate rebuild triggered by something else (the rebuild always
        // reads the newest query).
        if due || time.elapsed_secs() - since >= QUERY_DEBOUNCE_SECS {
            *deferred_since = None;
            due = true;
            reset_scroll = true;
        }
    }
    let Some(ui) = ui else {
        return;
    };
    let pending = deferred_since.is_some();
    if busy.get(ui.viewport).is_ok_and(|marked| marked != pending) {
        if pending {
            commands.entity(ui.viewport).insert(Busy);
        } else {
            commands.entity(ui.viewport).remove::<Busy>();
        }
    }
    if !due {
        return;
    }
    // Reset the scroll only when the *content* changes wholesale — a tab switch,
    // a new search, a filter edit, or an open. Expanding or collapsing a folder
    // changes only the model, so the position is kept (the reference viewer
    // keeps it too); the generic list clamps it if the list got shorter.
    let now_unix = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs()),
    )
    .unwrap_or(0);
    view.rows = model.build_rows(
        state.tab,
        &ViewSpec {
            query: &state.query,
            tracked_attachments: &worn.items,
            sort: state.sort,
            filter: &filters.filter,
            now_unix,
            login_unix: login_time.0,
        },
    );
    if let Ok(mut list) = lists.get_mut(ui.viewport) {
        list.item_count = view.rows.len();
        if reset_scroll {
            list.scroll_to_top();
        }
    }
}

/// Bridge the reusable tab strip's selection to the window: when the strip's
/// active tab changes ([`TabStrip::active`]), turn it into a
/// [`InventoryUiAction::SelectTab`] on the list it names via [`TAB_ORDER`].
///
/// The strip owns "exactly one active", the highlight and the keyboard, so this
/// is the whole of the wiring — the widget is not coupled to the inventory, it
/// just exposes its selection and we react. Runs on the strip's own change
/// detection (the query is filtered `Changed<TabStrip>`), so an unchanged tab
/// costs nothing; the first frame it fires with the default tab, which
/// [`apply_ui_actions`] treats as the no-op it is.
fn bridge_tab_selection(
    ui: Option<Res<InventoryUi>>,
    strips: Query<&TabStrip, Changed<TabStrip>>,
    mut actions: MessageWriter<InventoryUiAction>,
) {
    let Some(ui) = ui else {
        return;
    };
    let Ok(strip) = strips.get(ui.tab_strip) else {
        return;
    };
    if let Some(tab) = TAB_ORDER.get(strip.active) {
        actions.write(InventoryUiAction::SelectTab(*tab));
    }
}

// ---------------------------------------------------------------------------
// Row pool: populate + bind
// ---------------------------------------------------------------------------

/// The persistent inner parts of a pooled row, so binding updates them in place
/// rather than respawning (which would re-measure text every scroll frame).
#[derive(Component, Debug, Clone, Copy)]
struct RowParts {
    /// The leading indent spacer, whose width encodes the depth.
    indent: Entity,
    /// The expand-arrow glyph.
    arrow: Entity,
    /// The type-icon glyph.
    icon: Entity,
    /// The label text. The clip box around it and the trailing `…` marker are
    /// not named here: the clip carries a `RevealEllipsis` naming the marker, and
    /// `ui_ellipsis::apply_reveal_ellipsis` drives the pair from that.
    label: Entity,
    /// The trailing decoration text (permissions / link / worn), dimmer than
    /// the label.
    suffix: Entity,
}

/// The `Node` for a row's label column: a clip box that **shrinks** to the
/// width left over in the row (`min_width: 0`, no `flex_grow`, so a short name
/// still sits at content width with its decorations right after it) and
/// **clips** its overflow. Paired with a [`TextLayout::no_wrap`] label child,
/// this is what keeps a name wider than the row on a single line with its tail
/// hidden — instead of wrapping onto extra lines that, in a fixed-height row,
/// overlap the neighbouring rows (`viewer-inventory-long-names-wrap-overlap`).
/// The clip and the shrink live here, on the container, so the `Text` child
/// stays bare and dodges the text-measure width loss
/// (`viewer-text-node-padding-measure`).
#[must_use]
pub fn label_clip_node() -> Node {
    Node {
        min_width: Val::Px(0.0),
        overflow: Overflow::clip(),
        align_items: AlignItems::Center,
        ..default()
    }
}

/// Build the inner structure of a freshly-pooled row (once), and wire its click.
///
/// The generic list spawns bare positioned row containers; this fills each with
/// the indent / arrow / icon / label it will keep for its lifetime, and installs
/// the press observer that toggles a folder and focuses the window.
fn populate_new_rows(
    mut commands: Commands,
    ui: Option<Res<InventoryUi>>,
    new_rows: Query<(Entity, &ChildOf), Added<VirtualRow>>,
) {
    let Some(ui) = ui else {
        return;
    };
    for (row_entity, child_of) in &new_rows {
        if child_of.parent() != ui.viewport {
            continue;
        }
        dress_tree_row(&mut commands, row_entity, ROW_FONT_SIZE);
    }
}

/// Dress one pooled row container as a tree row at `font_size`: its geometry,
/// its pickability and row class, its lifetime parts and the press / context /
/// drag observers. Returns the parts. Shared by [`populate_new_rows`] and the
/// gallery specimen, which pools its own rows.
fn dress_tree_row(commands: &mut Commands, row_entity: Entity, font_size: f32) -> RowParts {
    amend_tree_row_node(commands, row_entity, font_size);
    commands.entity(row_entity).insert((
        Pickable::default(),
        // The resting look, the selection (`.sk-selected`) and the
        // drag-and-drop target (`.sk-drop-target`,
        // [`crate::inventory_drag`]) are all this one class list's.
        ClassList::new_with_classes([LIST_ROW_CLASS]),
        // A tree row; its level follows the item it is bound to (`bind_row`).
        Semantic::new(Role::TreeItem),
    ));
    let parts = spawn_row_parts(commands, row_entity, font_size);
    commands
        .entity(row_entity)
        .insert(parts)
        .observe(on_row_press)
        .observe(crate::inventory_actions::on_row_context)
        .observe(crate::inventory_drag::on_row_drag_start)
        .observe(crate::inventory_drag::on_row_drag_end);
    parts
}

/// Give a pooled row container the tree row's own geometry: a full-width band
/// of one row's height at `font_size` ([`row_height`]), laying its parts out in
/// a line with a 4 px gap.
///
/// Amended, not inserted: `top` and `display` are the virtual list's, and it
/// spawns the container before this ever sees it.
fn amend_tree_row_node(commands: &mut Commands, row_entity: Entity, font_size: f32) {
    let height = row_height(font_size);
    amend_row_node(commands, row_entity, move |node| {
        node.position_type = PositionType::Absolute;
        node.left = Val::Px(0.0);
        node.right = Val::Px(0.0);
        node.height = Val::Px(height);
        node.align_items = AlignItems::Center;
        node.column_gap = Val::Px(4.0);
    });
}

/// Spawn the parts a tree row keeps for its lifetime — indent, arrow, icon,
/// clipped label with its `…` marker, and the trailing decoration — as children
/// of `row_entity`, and hand back the [`RowParts`] naming them.
///
/// Split out of [`populate_new_rows`] so the row's **live** structure is
/// reachable from a headless layout test and from the gallery specimen
/// ([`spawn_inventory_specimen`]), which dresses its rows through
/// [`dress_tree_row`] rather than a copy of it.
///
/// # What may and may not shrink
///
/// A row is a flex line whose spare width, once it runs out, is taken back from
/// whatever will give it up. Exactly one part is allowed to: the **label's clip
/// container**, which shrinks to nothing and hides the tail of the name behind
/// the `…`. Everything else declares `flex_shrink: 0.0`, and both halves of
/// `viewer-inventory-permission-suffix-layout` were a part that did not:
///
/// - the **indent** is the row's depth. Letting it collapse slid the whole row —
///   arrow, icon and name — leftwards out from under its own indentation as the
///   panel narrowed, which is the tree losing the only thing that shows its
///   shape;
/// - the **suffix** is the permission decoration. Sharing the shrink with the
///   clip made the `…` marker's reveal oscillate: `ui_ellipsis` measures the
///   name against "the clip's width plus whatever the marker occupies", which is
///   only the width the clip would have without the marker while the clip is the
///   sole giver. With the suffix shrinking too, showing the marker took part of
///   its width from the suffix, the clip lost less than the marker's width, the
///   name read as fitting, the marker hid, the suffix grew back — and the row
///   flipped between the two states forever. It also drew on two lines inside a
///   fixed-height row, since shrinking a wrapping `Text` wraps it.
fn spawn_row_parts(commands: &mut Commands, row_entity: Entity, font_size: f32) -> RowParts {
    // The depth indent: a fixed width that must not be given back under
    // pressure, or the row drifts left as the panel narrows.
    let indent = commands
        .spawn((
            Node {
                flex_shrink: 0.0,
                ..default()
            },
            ChildOf(row_entity),
        ))
        .id();
    let arrow = commands
        .spawn((
            RowArrow::Leaf.host(UiFont::Mono.at(font_size)),
            // Never given back either: a shrunk column slices its glyph.
            Node {
                min_width: Val::Px(ARROW_COL_WIDTH),
                flex_shrink: 0.0,
                ..default()
            },
            ChildOf(row_entity),
        ))
        .id();
    let icon = commands
        .spawn((
            Text::new(""),
            UiFont::Sans.at(font_size),
            text_role(LABEL_COLOR),
            Node {
                min_width: Val::Px(ICON_COL_WIDTH),
                flex_shrink: 0.0,
                ..default()
            },
            ChildOf(row_entity),
        ))
        .id();
    // The label sits in a shrink-and-clip container (see `label_clip_node`)
    // with a no-wrap `Text` child, so a name wider than the row draws on a
    // single line with its tail hidden rather than wrapping into the rows
    // above and below.
    // It is the row's one ellipsis cell, so it declares the clip the layout
    // harness would otherwise flag, exactly as a table cell does.
    let label_clip = commands
        .spawn((
            label_clip_node(),
            ContentMayOverflow {
                reason: LABEL_CLIP_REASON,
            },
            TextMayClip {
                reason: LABEL_CLIP_REASON,
            },
            Pickable::IGNORE,
            ChildOf(row_entity),
        ))
        .id();
    let label = commands
        .spawn((
            Text::new(""),
            TextLayout::no_wrap(),
            UiFont::Sans.at(font_size),
            ClassList::new_with_classes([TEXT_CLASS]),
            // The text keeps its full width; the clip container is what
            // shrinks, so an over-long name overflows the clip and reveals
            // the marker below.
            Node {
                flex_shrink: 0.0,
                ..default()
            },
            Pickable::IGNORE,
            ChildOf(label_clip),
        ))
        .id();
    // The trailing `…` marker, between the clipped label and the decoration,
    // hidden until `ui_ellipsis::apply_reveal_ellipsis` reveals it on
    // overflow — the shared marker the table cells and tab labels use, so it
    // carries `LocaleEllipsisMarker` and `i18n` sets its localised glyph.
    let ellipsis = spawn_ellipsis_marker(
        commands,
        row_entity,
        font_size,
        LABEL_COLOR,
        FALLBACK_ELLIPSIS,
    );
    commands
        .entity(label_clip)
        .insert(RevealEllipsis { marker: ellipsis });
    // The decoration keeps its whole width and stays on one line: it is the
    // other part that must not shrink, or the marker's reveal oscillates and
    // the decoration wraps inside a fixed-height row (see the function docs).
    let suffix = commands
        .spawn((
            Text::new(""),
            TextLayout::no_wrap(),
            UiFont::Sans.at(font_size),
            text_role(SUFFIX_COLOR),
            Node {
                flex_shrink: 0.0,
                ..default()
            },
            ChildOf(row_entity),
        ))
        .id();
    RowParts {
        indent,
        arrow,
        icon,
        label,
        suffix,
    }
}

/// Pick the whole panel's [`SuffixStyle`] from the width the list viewport was
/// laid out at: the words while they fit alongside a readable name, the
/// initials once the panel is narrower than that.
///
/// **Read from the viewport, not from the row.** The viewport's width is the
/// floater's, which the user sets by dragging its edge; no row can change it,
/// because a row is absolutely positioned inside it. That is what makes this a
/// decision and not a feedback loop — a rule that measured the decoration
/// against the room left over would respell it, change the room, and flip
/// between the two spellings forever, which is the shape of the bug that
/// [`spawn_row_parts`] documents.
///
/// The switch has a hysteresis band rather than a single width, so a drag that
/// rests on the threshold and jitters by a pixel does not respell every row
/// back and forth.
fn choose_suffix_style(
    ui: Option<Res<InventoryUi>>,
    nodes: Query<&ComputedNode>,
    mut style: ResMut<SuffixStyle>,
) {
    let Some(ui) = ui else {
        return;
    };
    let Ok(computed) = nodes.get(ui.viewport) else {
        return;
    };
    // Logical pixels: the threshold is a width in the units the panel is
    // described in, not in the display's.
    let width = computed.size.x * computed.inverse_scale_factor;
    let wanted = suffix_style_for(width, *style);
    if *style != wanted {
        *style = wanted;
    }
}

/// How a panel `width` logical pixels wide spells its decorations, given how it
/// is spelling them now.
///
/// The `current` argument is the hysteresis and nothing more: the switch down to
/// the initials and the switch back up to the words are
/// [`SUFFIX_ABBREVIATION_HYSTERESIS`] apart, so a drag resting on the threshold
/// does not respell every row on every jittered pixel. It is memory of the
/// user's drag, not of the layout's own output, which is what keeps this a
/// hysteresis rather than the feedback loop [`spawn_row_parts`] documents.
const fn suffix_style_for(width: f32, current: SuffixStyle) -> SuffixStyle {
    match current {
        SuffixStyle::Spelled if width < SUFFIX_ABBREVIATION_WIDTH => SuffixStyle::Abbreviated,
        SuffixStyle::Abbreviated
            if width >= SUFFIX_ABBREVIATION_WIDTH + SUFFIX_ABBREVIATION_HYSTERESIS =>
        {
            SuffixStyle::Spelled
        }
        settled => settled,
    }
}

/// What a row's parts are written through, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam) — the indent's width, the
/// glyph and name text, the worn / link font weight, and the class that says a
/// name is a folder's.
///
/// A bundle because the four of them put [`bind_rows`] over the argument
/// limit, and because they are one idea: everything a bound row rewrites.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct RowPaint<'w, 's> {
    /// The indent spacer, whose width is the row's depth.
    nodes: Query<'w, 's, &'static mut Node>,
    /// The glyph and name texts. Still paired with their colours: the suffix
    /// and icon keep theirs, and this query reaches them too.
    texts: Query<'w, 's, (&'static mut Text, &'static mut TextColor)>,
    /// The name's weight — bold when worn, italic for an unworn link.
    fonts: Query<'w, 's, &'static mut TextFont>,
    /// The name's classes, which say whether it is a folder's.
    classes: Query<'w, 's, &'static mut ClassList>,
    /// The row's tree semantics: its level, and whether it is unfolded.
    semantics: Query<'w, 's, (&'static mut Semantic, Has<Expanded>)>,
    /// For the unfolded marker.
    commands: Commands<'w, 's>,
}

/// Bind each row's parts to the [`DisplayRow`] it now points at — on the frame
/// the view is rebuilt (all rows) or a row's index changed (that row).
fn bind_rows(
    view: Res<InventoryView>,
    style: Res<SuffixStyle>,
    ui: Option<Res<InventoryUi>>,
    rows: Query<(Entity, Ref<VirtualRow>, &ChildOf, &RowParts)>,
    mut paint: RowPaint,
) {
    let Some(ui) = ui else {
        return;
    };
    // A narrowed panel respells every decoration, so a changed style rebinds the
    // whole pool exactly as a rebuilt view does.
    let rebuild_all = view.is_changed() || style.is_changed();
    for (entity, row, child_of, parts) in &rows {
        if child_of.parent() != ui.viewport {
            continue;
        }
        if !rebuild_all && !row.is_changed() {
            continue;
        }
        let Some(index) = row.index else {
            continue;
        };
        let Some(display) = view.rows.get(index) else {
            continue;
        };
        bind_row(&mut paint, entity, parts, display, *style);
    }
}

/// Write one [`DisplayRow`] into a row's parts, with its decoration spelled for
/// `style` — the per-row half of [`bind_rows`], shared with the gallery
/// specimen's sample rows.
fn bind_row(
    paint: &mut RowPaint,
    row: Entity,
    parts: &RowParts,
    display: &DisplayRow,
    style: SuffixStyle,
) {
    let RowPaint {
        nodes,
        texts,
        fonts,
        classes,
        semantics,
        commands,
    } = paint;
    if let Ok((mut semantic, expanded)) = semantics.get_mut(row) {
        let level = u32::try_from(display.depth.saturating_add(1)).unwrap_or(u32::MAX);
        // Called by its name alone: the row also draws the item's type icon
        // (an emoji) and the `…` clip marker, neither of which is its name.
        let wanted = Semantic::new(Role::TreeItem)
            .level(level)
            .labelled_by(parts.label);
        if *semantic != wanted {
            *semantic = wanted;
        }
        let unfolded = matches!(display.arrow, RowArrow::Expanded);
        sync_expanded(commands, row, unfolded, expanded);
    }
    if let Ok(mut indent) = nodes.get_mut(parts.indent) {
        indent.width = Val::Px(depth_indent(display.depth));
    }
    if let Ok(mut arrow) = classes.get_mut(parts.arrow) {
        display.arrow.apply(&mut arrow);
    }
    if let Ok((mut text, _color)) = texts.get_mut(parts.icon) {
        set_text(&mut text, display.icon);
    }
    if let Ok((mut text, _color)) = texts.get_mut(parts.label) {
        set_text(&mut text, &display.name);
    }
    // A folder's name reads gold against an item's plain text — the
    // reference's own distinction, and the skin's to retune.
    set_state_class_on(
        classes,
        parts.label,
        FOLDER_LABEL_CLASS,
        matches!(display.key, RowKey::Folder(_)),
    );
    // A worn item's label draws bold, an unworn link italic (the
    // reference's `getLabelStyle`); write-guarded so an unchanged style
    // does not re-measure the text.
    if let Ok(mut font) = fonts.get_mut(parts.label) {
        let weight = if display.bold {
            FontWeight::BOLD
        } else {
            FontWeight::NORMAL
        };
        if font.weight != weight {
            font.weight = weight;
        }
        let slant = if display.italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        };
        if font.style != slant {
            font.style = slant;
        }
    }
    if let Ok((mut text, _color)) = texts.get_mut(parts.suffix) {
        set_text(&mut text, &display.decorations.text(style));
    }
}

/// A primary press anywhere in the viewport: focus the list (so the wheel
/// scrolls it), and — when the press landed on the empty background below the
/// last row, not on a row — clear the selection, the usual list semantics.
///
/// A press on a row also bubbles here (rows do not consume the primary press,
/// so an open menu's click-away dismissal still sees it); the row-vs-background
/// distinction is therefore made geometrically, not by propagation.
fn on_viewport_press(
    press: On<PointerPress>,
    ui: Res<InventoryUi>,
    view: Res<InventoryView>,
    lists: Query<&VirtualList>,
    geometry: Query<(&ComputedNode, &UiGlobalTransform)>,
    mut selection: ResMut<InventorySelection>,
    mut focus: ResMut<InputFocus>,
) {
    if press.button != PointerButton::Primary {
        return;
    }
    focus.set(ui.viewport, FocusCause::Navigated);
    let Ok(list) = lists.get(ui.viewport) else {
        return;
    };
    let Ok((computed, transform)) = geometry.get(ui.viewport) else {
        return;
    };
    // The row index the press falls on, in list space (top of the viewport plus
    // the scroll offset). Component-wise f32 maths, per the workspace
    // `arithmetic_side_effects` convention on `glam` operators.
    let scale = computed.inverse_scale_factor();
    let top = transform.translation.y * scale - computed.size().y * scale / 2.0;
    let offset = press.pointer.position.y - top + list.scroll_offset();
    if list.row_height > 0.0 && offset >= 0.0 {
        let past_end = offset / list.row_height >= index_to_f32(view.rows.len());
        if past_end {
            selection.clear();
        }
    }
}

/// Whether a logical-pixel point sits inside a UI node's rectangle.
/// Component-wise f32 maths, per the workspace `arithmetic_side_effects`
/// convention on `glam` operators.
fn point_in_node(point: Vec2, computed: &ComputedNode, transform: &UiGlobalTransform) -> bool {
    let scale = computed.inverse_scale_factor();
    let size = computed.size();
    let half_width = size.x * scale / 2.0;
    let half_height = size.y * scale / 2.0;
    let centre_x = transform.translation.x * scale;
    let centre_y = transform.translation.y * scale;
    (point.x - centre_x).abs() <= half_width && (point.y - centre_y).abs() <= half_height
}

/// The row geometry a press is resolved against, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the pooled rows and their
/// parts, and the expand arrows' laid-out boxes for the arrow hit test.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct RowPressGeometry<'w, 's> {
    /// The pooled rows and the parts a press can land on.
    rows: Query<'w, 's, (&'static VirtualRow, &'static RowParts)>,
    /// The arrows' boxes, for "was this press on the arrow?".
    arrows: Query<'w, 's, (&'static ComputedNode, &'static UiGlobalTransform)>,
}

/// What decides and records a click, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the modifier keys and clock
/// the click semantics read, the last click the double-click test compares
/// against, and the selection and focus the press moves.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct RowPressState<'w, 's> {
    /// The modifiers (`Ctrl` toggles, `Shift` extends).
    keyboard: Res<'w, ButtonInput<KeyCode>>,
    /// The clock the double-click window is measured on.
    time: Res<'w, Time>,
    /// The app's double-click window.
    double_click: DoubleClickWindow<'w>,
    /// The last press, for the double-click test.
    last_click: Local<'s, Option<(f64, usize)>>,
    /// The selection the press moves.
    selection: ResMut<'w, InventorySelection>,
    /// The keyboard focus, which the clicked list takes.
    focus: ResMut<'w, InputFocus>,
}

/// A row was clicked: focus the window (so the wheel scrolls the list, not the
/// camera), update the **selection** with the usual list semantics — click
/// selects one, `Ctrl`-click toggles, `Shift`-click extends from the anchor —
/// and toggle a folder on its **arrow** or on a **double-click** (the
/// reference's `llfolderview` behaviour; a plain click no longer toggles, it
/// selects).
fn on_row_press(
    press: On<PointerPress>,
    geometry: RowPressGeometry,
    view: Res<InventoryView>,
    ui: Res<InventoryUi>,
    click: RowPressState,
    mut actions: MessageWriter<InventoryUiAction>,
) {
    let RowPressGeometry { rows, arrows } = geometry;
    let RowPressState {
        keyboard,
        time,
        double_click,
        mut last_click,
        mut selection,
        mut focus,
    } = click;
    if press.button != PointerButton::Primary {
        return;
    }
    focus.set(ui.viewport, FocusCause::Navigated);
    let Ok((row, parts)) = rows.get(press.entity) else {
        return;
    };
    let Some(index) = row.index else {
        return;
    };
    let Some(display) = view.rows.get(index) else {
        return;
    };
    let key = display.key();

    // A folder toggles on its expand arrow, or on a double-click anywhere.
    let now = time.elapsed_secs_f64();
    let double = last_click
        .is_some_and(|(at, last_index)| last_index == index && double_click.holds(now - at));
    *last_click = Some((now, index));
    if let RowKey::Folder(folder) = key {
        let on_arrow = arrows.get(parts.arrow).is_ok_and(|(computed, transform)| {
            point_in_node(press.pointer.position, computed, transform)
        });
        if on_arrow || double {
            actions.write(InventoryUiAction::ToggleFolder(folder));
        }
    }

    let ctrl = keyboard.pressed(KeyCode::ControlLeft) || keyboard.pressed(KeyCode::ControlRight);
    let shift = keyboard.pressed(KeyCode::ShiftLeft) || keyboard.pressed(KeyCode::ShiftRight);
    if shift {
        selection.select_range(&view.rows, index);
    } else if ctrl {
        selection.toggle(key, index);
    } else {
        selection.select_single(key, index);
    }
}

/// Mark each pooled row that is selected. No longer skipped mid-drag: the
/// drop-target highlight is its own class now and `.sk-drop-target` beats
/// `.sk-selected` in the cascade, so the two no longer have to take turns owning
/// one `BackgroundColor`.
fn paint_selection(
    ui: Option<Res<InventoryUi>>,
    selection: Res<InventorySelection>,
    view: Res<InventoryView>,
    mut rows: Query<(&VirtualRow, &ChildOf, &mut ClassList)>,
) {
    let Some(ui) = ui else {
        return;
    };
    for (row, child_of, mut classes) in &mut rows {
        if child_of.parent() != ui.viewport {
            continue;
        }
        let selected = row
            .index
            .and_then(|index| view.rows.get(index))
            .is_some_and(|display| selection.contains(display.key()));
        set_state_class(&mut classes, SELECTED_CLASS, selected);
    }
}

/// Begin a pending inline rename once its row is on screen: hide the row's
/// label, put a pre-filled text field in its place, and focus it. A row in the
/// view but scrolled out of it — a new folder sorted below the fold — is
/// scrolled to first, as the reference scrolls to the item it edits.
#[expect(
    clippy::too_many_arguments,
    reason = "the rename, the view, its rows and list, and the field's focus and nodes"
)]
fn start_inline_rename(
    mut rename: ResMut<InlineRename>,
    view: Res<InventoryView>,
    ui: Option<Res<InventoryUi>>,
    rows: Query<(Entity, &VirtualRow, &RowParts, &ChildOf)>,
    mut lists: Query<&mut VirtualList>,
    mut nodes: Query<&mut Node>,
    mut focus: ResMut<InputFocus>,
    mut commands: Commands,
) {
    if rename.active.is_some() {
        return;
    }
    let Some(key) = rename.pending else {
        return;
    };
    let Some(ui) = ui else {
        return;
    };
    // The row may not be in the view yet (a freshly created folder's skeleton
    // refresh is still in flight); keep the rename pending until it appears.
    let Some(index) = view.rows.iter().position(|row| row.key() == key) else {
        return;
    };
    let Some(name) = view.rows.get(index).map(DisplayRow::name) else {
        return;
    };
    for (entity, row, parts, child_of) in &rows {
        if child_of.parent() != ui.viewport || row.index != Some(index) {
            continue;
        }
        if let Ok(mut label) = nodes.get_mut(parts.label) {
            label.display = Display::None;
        }
        let field = crate::ui_text_input::spawn_text_input(
            &mut commands,
            entity,
            &crate::ui_text_input::TextInputSpec {
                initial: name.to_owned(),
                font_size: ROW_FONT_SIZE,
                width_glyphs: 22.0,
                ..crate::ui_text_input::TextInputSpec::new(
                    "inventory-rename",
                    crate::ui_text_input::TextInputKind::Line,
                )
            },
        );
        focus.set(field, FocusCause::Navigated);
        rename.pending = None;
        rename.active = Some(ActiveRename {
            key,
            index,
            row: entity,
            field,
        });
        return;
    }
    // No pooled row shows it: bring it into view, and the next frame binds it.
    if let Ok(mut list) = lists.get_mut(ui.viewport) {
        list.scroll_to_index(index);
    }
}

/// The widgets an inline rename reads and restores, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the pooled rows and their
/// parts, the field the new name is read from, the nodes the label and field are
/// swapped through, and the commands that tear the field down.
#[derive(bevy::ecs::system::SystemParam)]
struct RenameWidgets<'w, 's> {
    /// The pooled rows, for the one being renamed.
    rows: Query<'w, 's, (&'static VirtualRow, &'static RowParts)>,
    /// The edit field the committed name is read from.
    fields: Query<'w, 's, &'static EditableText>,
    /// The label / field nodes swapped on commit or cancel.
    nodes: Query<'w, 's, &'static mut Node>,
    /// What despawns the field.
    commands_bevy: Commands<'w, 's>,
}

/// Drive the open inline rename: `Enter` commits (an item renames through a
/// same-folder `MoveInventoryItem`, a folder through `UpdateInventoryFolder`),
/// `Escape` cancels, and the row scrolling away / rebinding cancels (its
/// pooled entity is about to show something else).
fn drive_inline_rename(
    keyboard: Res<ButtonInput<KeyCode>>,
    view: Res<InventoryView>,
    model: Res<InventoryModel>,
    widgets: RenameWidgets,
    mut rename: ResMut<InlineRename>,
    mut commands: MessageWriter<SlCommand>,
) {
    let RenameWidgets {
        rows,
        fields,
        mut nodes,
        mut commands_bevy,
    } = widgets;
    if keyboard.just_pressed(KeyCode::Escape) {
        rename.pending = None;
        if let Some(active) = rename.active.take() {
            end_inline_rename(&active, &rows, &mut nodes, &mut commands_bevy);
        }
        return;
    }
    let Some(active) = rename.active else {
        return;
    };
    // Cancel when the hosting row no longer shows the renamed key (scrolled
    // away and recycled, or the view rebuilt underneath it).
    let still_bound = rows
        .get(active.row)
        .is_ok_and(|(row, _parts)| row.index == Some(active.index))
        && view
            .rows
            .get(active.index)
            .is_some_and(|display| display.key() == active.key);
    if !still_bound {
        rename.active = None;
        end_inline_rename(&active, &rows, &mut nodes, &mut commands_bevy);
        return;
    }
    if !keyboard.just_pressed(KeyCode::Enter) {
        return;
    }
    let new_name = fields
        .get(active.field)
        .map(|field| field.value().to_string().trim().to_owned())
        .unwrap_or_default();
    if !new_name.is_empty() {
        match active.key {
            RowKey::Item(item_key) => {
                if let Some(item) = model.find_item(item_key)
                    && new_name != item.name
                {
                    commands.write(SlCommand(Command::MoveInventoryItem {
                        item_id: item.item_id,
                        folder_id: item.folder_id,
                        new_name,
                    }));
                    query_folder_page(item.folder_id, &mut commands);
                }
            }
            RowKey::Folder(folder_key) => {
                if let Some(info) = model.folder_info(folder_key)
                    && new_name != info.name
                    && let Some(parent) = info.parent_id
                {
                    commands.write(SlCommand(Command::UpdateInventoryFolder {
                        folder_id: info.folder_id,
                        parent_id: parent,
                        folder_type: info.folder_type,
                        name: new_name,
                    }));
                    commands.write(SlCommand(Command::QueryInventoryFolders));
                }
            }
        }
    }
    rename.active = None;
    end_inline_rename(&active, &rows, &mut nodes, &mut commands_bevy);
}

/// Tear the inline editor down: despawn the field and restore the row's label.
fn end_inline_rename(
    active: &ActiveRename,
    rows: &Query<(&VirtualRow, &RowParts)>,
    nodes: &mut Query<&mut Node>,
    commands: &mut Commands,
) {
    commands.entity(active.field).despawn();
    if let Ok((_row, parts)) = rows.get(active.row)
        && let Ok(mut label) = nodes.get_mut(parts.label)
    {
        label.display = Display::Flex;
    }
}

/// The indent width, in logical pixels, for a tree depth.
fn depth_indent(depth: usize) -> f32 {
    f32::from(u16::try_from(depth).unwrap_or(u16::MAX)) * INDENT_PER_DEPTH
}

// ---------------------------------------------------------------------------
// Spawn
// ---------------------------------------------------------------------------

/// The inventory floater's [`FloaterSpec`] — shared with the `FLOATERS`
/// registry, so the swept window is the one the viewer spawns.
#[must_use]
pub fn inventory_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: INVENTORY_FLOATER_ID,
        // A fallback shown only until the bundle loads and `Translated`
        // resolves `inventory-title`; the localized title lives on the key.
        title: "Inventory".to_owned(),
        position: Vec2::new(20.0, 60.0),
        // A definite, resizable content area (the reference inventory has a
        // default rect and `can_resize`): the grip grows *and* shrinks it, and
        // the tabs / search / list below fill it.
        default_size: Some(Vec2::new(PANEL_WIDTH, VIEWPORT_HEIGHT)),
        // Don't let the grip shrink it below what the tabs, toolbar and search
        // need plus a few list rows — smaller than this the chrome would be
        // clipped by the window edge with nothing usable left.
        min_size: Some(Vec2::new(INVENTORY_MIN_WIDTH, INVENTORY_MIN_HEIGHT)),
        // Uses the shared top-trailing dock host.
        dock_host: None,
        caps: FloaterCaps {
            resizable: true,
            minimizable: true,
            closable: true,
            dockable: true,
        },
    }
}

/// Spawn the inventory window's **chrome**: a **floater** ([`crate::floater`])
/// with title bar (drag), close / minimize / dock chrome and resize grip.
/// Starts hidden; its content — the tab / expand / collapse toolbar, the
/// search field, and the virtualized viewport — is deferred to the first open
/// ([`DeferredFloaterContent`]), so the closed window costs bevy_ui's
/// per-frame walks only its chrome.
fn spawn_inventory_panel(mut commands: Commands, root: Res<UiRoot>) {
    let handle = spawn_floater(&mut commands, root.0, inventory_floater_spec());
    // Localize the floater's title bar: bind its text node to the Fluent key so
    // it tracks the active locale like the rest of the window.
    commands
        .entity(handle.title_text)
        .insert(Translated::new("inventory-title"));
    let builder = commands.register_system(build_inventory_content);
    commands
        .entity(handle.root)
        .insert(DeferredFloaterContent { builder, handle });
}

/// First-open content build for the inventory window (see
/// [`spawn_inventory_panel`]): fill the floater's content slot and insert
/// [`InventoryUi`] — whose appearance wakes every `Option<Res<InventoryUi>>`
/// consumer, exactly as the old startup build did.
fn build_inventory_content(In(handle): In<FloaterHandle>, mut commands: Commands) {
    let ui = spawn_inventory_content(
        &mut commands,
        handle.root,
        handle.content,
        CHROME_FONT_SIZE,
        ROW_FONT_SIZE,
    );
    commands.insert_resource(ui);
}

/// Build the inventory window's content into `content` at `font_size`: the tab
/// strip, the expand / collapse / gear / add row, the search field and the
/// virtualized viewport with its scrollbar, whose rows are [`row_height`] tall
/// for rows drawn at `row_font_size`. Returns the handles the window keeps
/// (naming `panel` as its root). Shared by the live floater and its gallery
/// specimen.
fn spawn_inventory_content(
    commands: &mut Commands,
    panel: Entity,
    content: Entity,
    font_size: f32,
    row_font_size: f32,
) -> InventoryUi {
    // Tabs — the reusable strip widget ([`crate::ui_tab`]) in its horizontal
    // (top-edge) placement. One focus stop; the arrow keys move between the
    // Everything / Recent / Worn tabs, and the active one drives the shared list
    // via [`bridge_tab_selection`]. The labels are spawned in [`TAB_ORDER`].
    let tab_labels = TAB_ORDER.map(|tab| tab.label_key().to_owned());
    let tab_strip = spawn_tab_strip(
        commands,
        content,
        &TabSpec {
            element: "inventory-tabs",
            placement: TabPlacement::BlockStart,
            labels: &tab_labels,
            active: 0,
            tab_index: 1,
            font_size,
            strip_width: None,
            ellipsis: DEFAULT_ELLIPSIS,
            translate_labels: true,
            names: &[],
        },
    );

    // Expand / collapse all. The row wraps: four buttons at a large font or in
    // a long translation are wider than the window, and a wrapped button still
    // works where one pushed past the window's edge does not.
    let expand_row = commands
        .spawn((
            Node {
                flex_wrap: FlexWrap::Wrap,
                row_gap: Val::Px(4.0),
                ..row(Val::Px(4.0))
            },
            ChildOf(content),
        ))
        .id();
    let expand_all =
        spawn_toolbar_button(commands, expand_row, "inventory-expand-all", 2, font_size);
    commands.entity(expand_all).observe(
        |_press: On<PointerPress>, mut actions: MessageWriter<InventoryUiAction>| {
            actions.write(InventoryUiAction::ExpandAll);
        },
    );
    let collapse_all =
        spawn_toolbar_button(commands, expand_row, "inventory-collapse-all", 3, font_size);
    commands.entity(collapse_all).observe(
        |_press: On<PointerPress>, mut actions: MessageWriter<InventoryUiAction>| {
            actions.write(InventoryUiAction::CollapseAll);
        },
    );
    // The reference viewer's inventory **gear menu** — a drop-down of window
    // options anchored to a button, built on the very same line-menu widget the
    // top menu bar uses (`crate::menu`). This is the shared-widget point: the
    // main bar and the inventory's gear button are two placements of one menu, so
    // the entries a future task adds land in a `MenuDef` here, not a bespoke
    // panel. Wired today to the expand / collapse actions the window already has;
    // the rest of the reference's gear entries (sort, filters, new window) are a
    // placeholder for future tasks.
    let gear_host = crate::menu::spawn_icon_menu_button(
        commands,
        expand_row,
        ElementCx {
            font_size,
            ..ElementCx::new()
        },
        &INVENTORY_GEAR_MENU,
        INVENTORY_GEAR_ELEMENT,
        "inventory-gear-button-name",
    );
    // The gear entries' check marks (sort mode, filters open) read live
    // conditions off the host, the menu-bar pattern.
    commands
        .entity(gear_host)
        .insert((MenuConditions::default(), InventoryGearHost));
    // The reference's **+** (create) menu sits beside the gear: the Upload /
    // New-item entries (`menu_inventory_add.xml`), targeting the selected
    // folder. Its defs and routing live in [`crate::inventory_actions`].
    let add_host = crate::menu::spawn_icon_menu_button(
        commands,
        expand_row,
        ElementCx {
            font_size,
            ..ElementCx::new()
        },
        &crate::inventory_actions::INVENTORY_ADD_MENU,
        crate::inventory_actions::INVENTORY_ADD_ELEMENT,
        "inventory-add-button-name",
    );
    // The New Settings entries are greyed on a grid that cannot store one, the
    // menu-bar pattern again — read off the host by `update_add_conditions`.
    commands
        .entity(add_host)
        .insert((MenuConditions::default(), InventoryAddHost));

    // Search field — the reusable search-field widget (`crate::ui_search`), the
    // same box the menu bar uses. It owns the border, the `×` clear button, the
    // placeholder and clear-on-`Escape`; the inventory owns only what the term
    // *means* (`read_search_field` narrows the shown rows to it). `bevy_ui_widgets`
    // focuses the field on click, so no press observer is needed here.
    let search = crate::ui_search::spawn_search_field(
        commands,
        content,
        &crate::ui_search::SearchFieldSpec {
            tab_index: 4,
            font_size,
            placeholder: "Search inventory".to_owned(),
            search_glyph: true,
            ..crate::ui_search::SearchFieldSpec::new("inventory")
        },
    )
    .field;

    // The virtualized viewport **fills** the floater's resizable content area: its
    // width comes from the content column's stretch and its height from
    // `flex_grow` (it takes whatever the tabs / toolbar / search leave), down to
    // nothing (`min_height: 0`). So dragging the floater's resize grip grows and
    // shrinks the list with the window, and the windowing reads a real measured
    // height either way.
    let viewport = commands
        .spawn((
            Node {
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                overflow: Overflow::clip(),
                position_type: PositionType::Relative,
                ..default()
            },
            // The rows' face, from the skin (`--list-bg`): the scrim this
            // used to paint by hand, plus the field-family text roles the
            // class re-roots for a light list. See `LIST_SURFACE_CLASS`.
            ClassList::new_with_classes([LIST_SURFACE_CLASS]),
            VirtualList::new(row_height(row_font_size)),
            VirtualViewport,
            Semantic::new(Role::Tree),
            Pickable::default(),
            TabIndex(7),
            Name::new("inventory-viewport"),
            ChildOf(content),
        ))
        .observe(on_viewport_press)
        // A right-click on the list's empty background (below the last row)
        // targets the agent root — the reference's "New Folder / Paste at top
        // level" background menu. A row's own context observer consumes its
        // press first, so only true background clicks reach this.
        .observe(crate::inventory_actions::on_viewport_context)
        .id();
    // The list's own scrollbar: the rows stop clear of it while it shows.
    spawn_virtual_scrollbar(commands, viewport);
    // Received Items under the list, shown when the inbox is not in the tree
    // or the setting asks for the button anyway.
    crate::marketplace::inbox::spawn_inbox_bar(commands, content, font_size);

    InventoryUi {
        panel,
        viewport,
        search,
        tab_strip,
    }
}

/// Spawn one toolbar button (a focusable, clickable box with a centred label)
/// and return its entity.
fn spawn_toolbar_button(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    tab_index: i32,
    font_size: f32,
) -> Entity {
    ui_spawn::spawn_button(
        commands,
        parent,
        ButtonSpec::bordered(
            UiLabel::key(label_key),
            format!("inventory-button:{label_key}"),
        )
        .tab_index(tab_index)
        .colors(BUTTON_BACKGROUND, BUTTON_BORDER)
        .label_color(CHROME_COLOR)
        .font_size(font_size),
    )
    .button
}

// ---------------------------------------------------------------------------
// Gallery specimen
// ---------------------------------------------------------------------------

/// A small fixed inventory the gallery / `ui_test` specimens draw from — this
/// window's tree and [`crate::inventory_gallery`]'s grid — so both show the
/// same sample through the live model rather than hand-made rows.
pub(crate) struct SampleInventory {
    /// The model, stood up by hand through [`InventoryModel::merge_folders`] /
    /// [`InventoryModel::set_items`] and expanded down to the Clothing folder.
    pub(crate) model: InventoryModel,
    /// The tracked worn set (the jacket), for the bold `(worn)` decoration.
    pub(crate) worn: HashSet<InventoryKey>,
    /// The Clothing folder, which the gallery view shows.
    pub(crate) clothing: InventoryFolderKey,
    /// The selected row (the jacket).
    pub(crate) selected: RowKey,
}

/// Stand up the [`SampleInventory`]: My Inventory with Clothing (a sub-folder, a
/// worn jacket, a no-copy pair of boots and a link), Objects (a no-modify chair),
/// Textures (collapsed) and the Trash, beside a collapsed Library. Sample names
/// go through `cx.text`, so the sweep's script / pseudolocale cells transform
/// them.
pub(crate) fn sample_inventory(cx: ElementCx) -> SampleInventory {
    let folder_key = |id: u128| InventoryFolderKey::from(Uuid::from_u128(id));
    let folder = |id: u128, parent: Option<u128>, name: &str, folder_type: FolderType| FolderInfo {
        folder_id: folder_key(id),
        parent_id: parent.map(folder_key),
        name: cx.text(name),
        folder_type,
        version: 1,
        state: FolderState::Loaded { version: 1 },
    };
    let owner = sl_client_bevy::AgentKey::from(Uuid::from_u128(0x5A));
    let full = Permissions::MODIFY | Permissions::COPY | Permissions::TRANSFER | Permissions::MOVE;
    let item = |id: u128, folder: u128, name: &str, kind: (InventoryType, AssetType, u32)| {
        let (inv_type, asset_type, flags) = kind;
        ItemInfo {
            item_id: InventoryKey::from(Uuid::from_u128(id)),
            folder_id: folder_key(folder),
            name: cx.text(name),
            description: String::new(),
            asset_id: Uuid::from_u128(id.saturating_add(0x1000)),
            asset_type,
            inv_type,
            flags,
            sale: sl_client_bevy::SaleInfo::default(),
            // Distinct dates, so the default newest-first sort has an order.
            creation_date: 1_710_000_000_i32.saturating_add(i32::try_from(id).unwrap_or(0)),
            owner: sl_client_bevy::OwnerKey::Agent(owner),
            last_owner_id: Uuid::nil(),
            creator_id: owner,
            group: None,
            permissions: sl_client_bevy::Permissions5 {
                base: full,
                owner: full,
                group: Permissions::empty(),
                everyone: Permissions::empty(),
                next_owner: full,
            },
        }
    };
    let wearable = |kind: WearableType| {
        (
            InventoryType::Wearable,
            AssetType::Clothing,
            u32::from(kind.to_code()),
        )
    };

    let mut model = InventoryModel::default();
    model.merge_folders(
        &[
            folder(0x100, None, "My Inventory", FolderType::RootInventory),
            folder(0x101, Some(0x100), "Clothing", FolderType::Clothing),
            folder(0x102, Some(0x100), "Objects", FolderType::Object),
            folder(0x103, Some(0x100), "Textures", FolderType::Texture),
            folder(0x104, Some(0x100), "Trash", FolderType::Trash),
            folder(0x105, Some(0x101), "Sample Outfit", FolderType::None),
        ],
        false,
    );
    model.merge_folders(
        &[folder(0x200, None, "Library", FolderType::RootInventory)],
        true,
    );
    let jacket = item(
        0x301,
        0x101,
        "Sample Denim Jacket",
        wearable(WearableType::Jacket),
    );
    let mut boots = item(
        0x302,
        0x101,
        "Sample Leather Boots",
        wearable(WearableType::Shoes),
    );
    boots.permissions.owner = full.difference(Permissions::COPY);
    let mut link = item(0x303, 0x101, "Sample Shirt", wearable(WearableType::Shirt));
    link.asset_type = AssetType::Other(ASSET_TYPE_LINK);
    let mut chair = item(
        0x304,
        0x102,
        "Sample Wooden Chair",
        (InventoryType::Object, AssetType::Object, 0),
    );
    chair.permissions.owner = full.difference(Permissions::MODIFY);
    let snapshot = item(
        0x305,
        0x103,
        "Sample Snapshot",
        (InventoryType::Snapshot, AssetType::Texture, 0),
    );
    let (jacket_key, clothing) = (jacket.item_id, folder_key(0x101));
    model.set_items(clothing, &[jacket, boots, link]);
    model.set_items(folder_key(0x102), &[chair]);
    model.set_items(folder_key(0x103), &[snapshot]);
    for expanded in [0x100, 0x101, 0x102] {
        model.expanded.insert(folder_key(expanded));
    }
    SampleInventory {
        model,
        worn: HashSet::from([jacket_key]),
        clothing,
        selected: RowKey::Item(jacket_key),
    }
}

/// The inventory window's gallery / `ui_test` specimen: the live content, built
/// by the same `spawn_inventory_content` the viewer's floater is, at the
/// cell's font size, with the `SampleInventory`'s Everything tree in its list.
///
/// The rows are the live rows: the model flattens them ([`InventoryModel::
/// build_rows`]), `dress_tree_row` gives each pooled container its parts and
/// `bind_row` writes them, spelling the decorations the way the live window
/// does at its default width. The gallery and the sweep schedule no
/// `layout_virtual_lists`, so each row is pooled by the list's own
/// [`spawn_specimen_row`], where the list would put it unscrolled.
pub fn spawn_inventory_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: crate::ui_element::ElementCx,
) -> Entity {
    let ui = spawn_inventory_content(commands, parent, parent, cx.font_size, cx.font_size);
    let sample = sample_inventory(cx);
    let rows = sample.model.build_rows(
        InventoryTab::Everything,
        &ViewSpec {
            query: "",
            tracked_attachments: &sample.worn,
            sort: SortSpec::default(),
            filter: &crate::inventory_filters::ItemFilter::default(),
            now_unix: 0,
            login_unix: 0,
        },
    );
    let count = rows.len();
    commands
        .entity(ui.viewport)
        .entry::<VirtualList>()
        .and_modify(move |mut list| list.item_count = count);
    let mut bound = Vec::with_capacity(count);
    for (index, display) in rows.into_iter().enumerate() {
        let row = spawn_specimen_row(commands, ui.viewport, index, row_height(cx.font_size));
        let parts = dress_tree_row(commands, row, cx.font_size);
        if display.key() == sample.selected {
            commands
                .entity(row)
                .entry::<ClassList>()
                .and_modify(|mut classes| set_state_class(&mut classes, SELECTED_CLASS, true));
        }
        bound.push((row, parts, display));
    }
    let style = suffix_style_for(PANEL_WIDTH, SuffixStyle::default());
    commands.run_system_cached_with(bind_sample_rows, (bound, style));
    parent
}

/// One specimen row to bind: the pooled row, its parts, and what it shows.
type SampleRow = (Entity, RowParts, DisplayRow);

/// Bind the specimen's pooled rows through the live [`bind_row`] — run once,
/// after the rows' parts exist.
fn bind_sample_rows(In((rows, style)): In<(Vec<SampleRow>, SuffixStyle)>, mut paint: RowPaint) {
    for (row, parts, display) in &rows {
        bind_row(&mut paint, *row, parts, display, style);
    }
}

// ---------------------------------------------------------------------------
// Requests carrying an inventory item
// ---------------------------------------------------------------------------
//
// Each names a surface that opens *something* for an item: the landmark
// floater, the wearable editor, the material editor, a notecard's embedded
// attachment. The payload is an `ItemInfo`, which this module owns, so the
// request lives here and the surface that answers it reads down rather than
// the inventory reaching up to name a floater it never opens itself.

/// Open the About Landmark floater on a landmark item.
#[derive(Message, Debug, Clone)]
pub struct OpenAboutLandmark {
    /// The landmark item to show.
    pub item: ItemInfo,
    /// The notecard the landmark is **embedded in**, when it is one — an item
    /// that is not in the agent's inventory at all, so it has no title or notes
    /// of the agent's to edit (its item id may even be the id of the original
    /// the notecard was made from, which an edit would rename). `None` for an
    /// inventory landmark.
    pub notecard: Option<crate::intents::NotecardSource>,
}

/// What to do with a landmark's place once it is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LandmarkAction {
    /// Centre the world map on it and track it.
    ShowOnMap,
    /// Track it, if it is still sought (`MapTracking::seek_landmark`): what
    /// the world map asks of a landmark picked from its own list.
    Track,
    /// Copy its SLurl to the clipboard.
    CopySlurl,
    /// Make a pick of it and open the own profile's Picks tab there.
    CreatePick,
}

/// Do something that needs a landmark's **place**, which its item does not
/// say: the landmark asset names a region id and a position, and the region's
/// name and grid position come from the parcel there. The places layer looks
/// those up and then acts.
#[derive(Message, Debug, Clone)]
pub struct LandmarkRequest {
    /// The landmark item.
    pub item: ItemInfo,
    /// What to do with its place.
    pub action: LandmarkAction,
}

/// Open the appearance editor on a worn wearable (the inventory context menu's
/// **Edit**).
#[derive(Message, Debug, Clone)]
pub struct OpenWearableEditor {
    /// The wearable item to edit.
    pub item: ItemInfo,
}

/// Open the material editor on a material inventory item.
#[derive(Message, Debug, Clone)]
pub struct OpenMaterialEditor {
    /// The material item to edit.
    pub item: ItemInfo,
    /// The notecard the material is **embedded in**, when it is one. Such a
    /// material is not an inventory item of the agent's, so there is nothing
    /// for Save to write back onto — the reference opens it with Save
    /// disabled. `None` for an inventory material.
    pub notecard: Option<crate::intents::NotecardSource>,
}

/// Add a dropped inventory item to the open notecard as an **embedded item**.
/// Written by [`crate::inventory_drag`] when an inventory row is dropped onto
/// the notecard editor; consumed by `ingest_added_items`, which adds the item
/// to the baseline item table and inserts its marker into the edit buffer
/// where it was dropped (the reference's drag-into-notecard).
#[derive(Message, Debug, Clone)]
pub struct AddEmbeddedItem {
    /// The inventory item to embed.
    pub item: ItemInfo,
    /// **Which** notecard window the item was dropped on — the floater root
    /// carrying the [`NotecardDropTarget`](crate::intents::NotecardDropTarget)
    /// the pointer was over. A notecard editor opens per notecard, so a drop
    /// names its window; without it the item would land in whichever one a
    /// resource happened to hold.
    pub editor: Entity,
    /// Where the pointer was released, in window logical pixels. Over the body
    /// the item goes in at the character under it, as the reference's drop
    /// puts it; elsewhere on the window (or with no pointer at all) it goes in
    /// at the caret.
    pub at: Option<Vec2>,
}

#[cfg(test)]
mod tests {
    use super::{
        DisplayRow, InventoryModel, InventoryTab, InventoryType, ItemInfo, RowArrow, RowKey,
        SuffixStyle, depth_indent, folder_icon, item_decorations, item_glyph, item_icon,
    };
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{
        FolderInfo, FolderState, FolderType, Permissions, SlCommand, SlEvent, SlSessionEvent,
    };
    use std::collections::HashSet;

    /// Build a folder-info skeleton entry.
    fn folder(id: u128, parent: Option<u128>, name: &str, ty: FolderType) -> FolderInfo {
        FolderInfo {
            folder_id: sl_client_bevy::InventoryFolderKey::from(sl_client_bevy::Uuid::from_u128(
                id,
            )),
            parent_id: parent.map(|p| {
                sl_client_bevy::InventoryFolderKey::from(sl_client_bevy::Uuid::from_u128(p))
            }),
            name: name.to_owned(),
            folder_type: ty,
            version: 1,
            state: FolderState::Loaded { version: 1 },
        }
    }

    /// Build a minimal item-info for a folder's contents.
    fn item(id: u128, folder: u128, name: &str, inv_type: InventoryType) -> ItemInfo {
        ItemInfo {
            item_id: sl_client_bevy::InventoryKey::from(sl_client_bevy::Uuid::from_u128(id)),
            folder_id: sl_client_bevy::InventoryFolderKey::from(sl_client_bevy::Uuid::from_u128(
                folder,
            )),
            name: name.to_owned(),
            description: String::new(),
            asset_id: sl_client_bevy::Uuid::from_u128(0),
            asset_type: sl_client_bevy::AssetType::Object,
            inv_type,
            flags: 0,
            sale: sl_client_bevy::SaleInfo::default(),
            creation_date: 0,
            owner: sl_client_bevy::OwnerKey::Agent(sl_client_bevy::AgentKey::from(
                sl_client_bevy::Uuid::from_u128(0),
            )),
            last_owner_id: sl_client_bevy::Uuid::from_u128(0),
            creator_id: sl_client_bevy::AgentKey::from(sl_client_bevy::Uuid::from_u128(0)),
            group: None,
            permissions: sl_client_bevy::Permissions5::default(),
        }
    }

    /// A model with a root, two child folders, and one item under one child.
    fn sample_model() -> InventoryModel {
        let mut model = InventoryModel::default();
        model.merge_folders(
            &[
                folder(1, None, "My Inventory", FolderType::RootInventory),
                folder(2, Some(1), "Clothing", FolderType::Clothing),
                folder(3, Some(1), "Objects", FolderType::Object),
            ],
            false,
        );
        model.set_items(
            sl_client_bevy::InventoryFolderKey::from(sl_client_bevy::Uuid::from_u128(2)),
            &[item(10, 2, "Blue shirt", InventoryType::Wearable)],
        );
        model
    }

    /// **A grid removal re-reads the pages it changed**: the folder a removed
    /// item sat in and a removed folder's parent, each once, and only among
    /// the folders the window has asked for. An item or folder the model never
    /// loaded touches nothing.
    #[test]
    fn a_grid_removal_touches_the_holding_folders() {
        let key = |id: u128| {
            sl_client_bevy::InventoryFolderKey::from(sl_client_bevy::Uuid::from_u128(id))
        };
        let item_key =
            |id: u128| sl_client_bevy::InventoryKey::from(sl_client_bevy::Uuid::from_u128(id));
        let mut model = sample_model();
        model.set_items(
            key(2),
            &[
                item(10, 2, "Blue shirt", InventoryType::Wearable),
                item(11, 2, "Red shirt", InventoryType::Wearable),
            ],
        );
        let removed_items = [item_key(10), item_key(11), item_key(99)];
        let removed_folders = [key(3), key(98)];
        assert_eq!(
            super::folders_touched_by_removal(&model, &removed_folders, &removed_items),
            Vec::new(),
            "nothing requested yet"
        );
        model.requested.extend([key(1), key(2)]);
        assert_eq!(
            super::folders_touched_by_removal(&model, &removed_folders, &removed_items),
            vec![key(1), key(2)]
        );
    }

    /// **The gallery specimen's sample shows every row state the tree draws**:
    /// an expanded and a collapsed folder, a worn (bold) item, a link (italic),
    /// a withheld-permission decoration, and nothing from a collapsed folder.
    /// The specimen flattens it through the live `build_rows`, so this is what
    /// a skin author sees in the gallery.
    #[test]
    fn specimen_sample_tree_covers_the_row_states() {
        let sample = super::sample_inventory(sl_viewer_ui_core::ui_element::ElementCx::new());
        let rows = sample.model.build_rows(
            InventoryTab::Everything,
            &super::ViewSpec {
                query: "",
                tracked_attachments: &sample.worn,
                sort: super::SortSpec::default(),
                filter: &crate::inventory_filters::ItemFilter::default(),
                now_unix: 0,
                login_unix: 0,
            },
        );
        let row = |name: &str| rows.iter().find(|row| row.name == name);
        let arrow = |name: &str| row(name).map(|row| row.arrow);
        assert_eq!(arrow("My Inventory"), Some(RowArrow::Expanded));
        assert_eq!(arrow("Clothing"), Some(RowArrow::Expanded));
        assert_eq!(arrow("Textures"), Some(RowArrow::Collapsed));
        assert_eq!(arrow("Library"), Some(RowArrow::Collapsed));
        assert!(
            row("Sample Snapshot").is_none(),
            "a collapsed folder's item showed"
        );
        let jacket = row("Sample Denim Jacket");
        assert_eq!(
            jacket.map(|row| (row.bold, row.key)),
            Some((true, sample.selected))
        );
        assert_eq!(row("Sample Shirt").map(|row| row.italic), Some(true));
        assert_eq!(
            row("Sample Leather Boots").map(|row| row.decorations.text(SuffixStyle::Spelled)),
            Some("(no copy)".to_owned())
        );
        assert_eq!(
            row("Sample Wooden Chair").map(|row| row.decorations.text(SuffixStyle::Spelled)),
            Some("(no modify)".to_owned())
        );
    }

    /// **A save rebinds its item to the asset the save wrote.**
    ///
    /// Without this the next open of an edited notecard or script fetches the
    /// asset the item had *before* — on OpenSim the one-byte placeholder a new
    /// notecard is created with, so a notecard that saved successfully read
    /// back blank every time.
    #[test]
    fn a_saved_item_is_rebound_to_its_new_asset() {
        let mut model = sample_model();
        let item = sl_client_bevy::InventoryKey::from(sl_client_bevy::Uuid::from_u128(10));
        let folder = sl_client_bevy::InventoryFolderKey::from(sl_client_bevy::Uuid::from_u128(2));
        let saved = sl_client_bevy::Uuid::from_u128(0x5A5A);

        assert_eq!(model.rebind_asset(item, saved), Some(folder));
        assert_eq!(
            model.find_item(item).map(|info| info.asset_id),
            Some(saved),
            "the item still points at the asset it had before the save"
        );
        // An item the model has never loaded is simply not ours to rebind.
        let stranger = sl_client_bevy::InventoryKey::from(sl_client_bevy::Uuid::from_u128(0xFFFF));
        assert_eq!(model.rebind_asset(stranger, saved), None);
    }

    /// **A complete page forgets the sub-folders it no longer lists**, with
    /// their whole subtree and the items in it — what an emptied Trash looks
    /// like to the mirror. Before, the purged folders stayed drawn and their
    /// items stayed findable (so a link to one resolved to nothing real).
    #[test]
    fn a_complete_page_prunes_removed_sub_folders() {
        let mut model = sample_model();
        let key =
            |id| sl_client_bevy::InventoryFolderKey::from(sl_client_bevy::Uuid::from_u128(id));
        // A nested folder with an item under the doomed `Objects` folder.
        model.merge_folders(&[folder(4, Some(3), "Boxes", FolderType::None)], false);
        model.set_items(key(4), &[item(11, 4, "A box", InventoryType::Object)]);
        let boxed = sl_client_bevy::InventoryKey::from(sl_client_bevy::Uuid::from_u128(11));
        let shirt = sl_client_bevy::InventoryKey::from(sl_client_bevy::Uuid::from_u128(10));
        assert!(model.find_item(boxed).is_some());

        // The root's page now lists only `Clothing`.
        model.prune_unlisted_children(
            key(1),
            &[folder(2, Some(1), "Clothing", FolderType::Clothing)],
        );

        assert_eq!(model.children_of(key(1)), &[key(2)]);
        assert!(
            model.folder_info(key(3)).is_none(),
            "the removed folder is forgotten"
        );
        assert!(model.folder_info(key(4)).is_none(), "and so is its subtree");
        assert!(
            model.find_item(boxed).is_none(),
            "an item filed beneath it is gone"
        );
        assert!(
            model.find_item(shirt).is_some(),
            "a listed folder keeps its items"
        );

        // A page that still lists everything removes nothing.
        model.prune_unlisted_children(
            key(1),
            &[folder(2, Some(1), "Clothing", FolderType::Clothing)],
        );
        assert!(model.folder_info(key(2)).is_some());
    }

    /// The names of a row list, for concise assertions.
    fn names(rows: &[DisplayRow]) -> Vec<&str> {
        rows.iter().map(|row| row.name.as_str()).collect()
    }

    /// An empty tracked-attachment set, shared by the spec helpers.
    static EMPTY_TRACKED: std::sync::LazyLock<HashSet<sl_client_bevy::InventoryKey>> =
        std::sync::LazyLock::new(HashSet::new);

    /// Flatten with a plain spec: the given query / tracked set, name sort
    /// (so the fixtures' alphabetical expectations hold), no filter.
    fn build(
        model: &InventoryModel,
        tab: InventoryTab,
        query: &str,
        tracked: &HashSet<sl_client_bevy::InventoryKey>,
    ) -> Vec<DisplayRow> {
        let filter = crate::inventory_filters::ItemFilter::default();
        model.build_rows(
            tab,
            &super::ViewSpec {
                query,
                tracked_attachments: tracked,
                sort: super::SortSpec {
                    by_date: false,
                    system_folders_to_top: false,
                },
                filter: &filter,
                now_unix: 0,
                login_unix: 0,
            },
        )
    }

    /// A collapsed tree shows only the root.
    #[test]
    fn collapsed_tree_shows_only_roots() {
        let model = sample_model();
        let rows = build(&model, InventoryTab::Everything, "", &HashSet::new());
        assert_eq!(names(&rows), vec!["My Inventory"]);
        assert_eq!(rows.first().map(|row| row.arrow), Some(RowArrow::Collapsed));
    }

    /// Expanding the root reveals its child folders (alphabetical), still
    /// collapsed; expanding a child reveals its item, indented one deeper.
    #[test]
    fn expanding_reveals_children_in_order_and_depth() {
        let mut model = sample_model();
        let root = sl_client_bevy::InventoryFolderKey::from(sl_client_bevy::Uuid::from_u128(1));
        let clothing = sl_client_bevy::InventoryFolderKey::from(sl_client_bevy::Uuid::from_u128(2));
        model.expanded.insert(root);
        let rows = build(&model, InventoryTab::Everything, "", &HashSet::new());
        assert_eq!(names(&rows), vec!["My Inventory", "Clothing", "Objects"]);

        model.expanded.insert(clothing);
        let rows = build(&model, InventoryTab::Everything, "", &HashSet::new());
        assert_eq!(
            names(&rows),
            vec!["My Inventory", "Clothing", "Blue shirt", "Objects"]
        );
        // The item sits one level deeper than its folder.
        let shirt = rows.iter().find(|row| row.name == "Blue shirt");
        let clothing_row = rows.iter().find(|row| row.name == "Clothing");
        assert_eq!(
            shirt.map(|row| row.depth),
            clothing_row.map(|row| row.depth.saturating_add(1))
        );
        assert!(matches!(shirt.map(|row| row.key), Some(RowKey::Item(_))));
    }

    /// Search keeps the hierarchy that leads to a match: an item match pulls in
    /// its ancestor folders, shown expanded, regardless of the expand state.
    #[test]
    fn search_keeps_the_hierarchy_to_a_match() {
        let model = sample_model();
        // Nothing expanded, but the loaded item match pulls in its ancestors.
        let rows = build(&model, InventoryTab::Everything, "shirt", &HashSet::new());
        assert_eq!(names(&rows), vec!["My Inventory", "Clothing", "Blue shirt"]);
        // A folder-name match keeps the folder and its ancestor, but not the
        // sibling folder or the non-matching item.
        let rows = build(&model, InventoryTab::Everything, "cloth", &HashSet::new());
        assert_eq!(names(&rows), vec!["My Inventory", "Clothing"]);
    }

    /// The read-only Library tree merges as a second root, ordered below "My
    /// Inventory", and its folders are flagged as library.
    #[test]
    fn library_is_a_second_root_below_my_inventory() {
        let mut model = sample_model();
        model.merge_library_folders(&[sl_client_bevy::InventoryFolder {
            folder_id: sl_client_bevy::InventoryFolderKey::from(sl_client_bevy::Uuid::from_u128(
                0x50,
            )),
            parent_id: None,
            name: "Library".to_owned(),
            folder_type: FolderType::RootInventory.to_code(),
            version: 1,
        }]);
        let rows = build(&model, InventoryTab::Everything, "", &HashSet::new());
        // "My Inventory" (agent root) comes before "Library", even though L < M.
        assert_eq!(names(&rows), vec!["My Inventory", "Library"]);
        let library_key =
            sl_client_bevy::InventoryFolderKey::from(sl_client_bevy::Uuid::from_u128(0x50));
        assert!(model.library_folders.contains(&library_key));
    }

    /// The Worn tab shows each worn item inside its folder hierarchy, and a
    /// worn item whose folder is not loaded falls back to a flat row — nothing
    /// worn is hidden.
    #[test]
    fn worn_tab_shows_the_folder_hierarchy_with_a_flat_fallback() {
        let mut model = sample_model();
        // The "Blue shirt" (item 10, in Clothing) is worn, plus a second worn
        // item (0x99) that no loaded folder holds.
        model.wearables = vec![
            sl_client_bevy::Wearable {
                item_id: sl_client_bevy::InventoryKey::from(sl_client_bevy::Uuid::from_u128(10)),
                asset_id: None,
                wearable_type: sl_client_bevy::WearableType::Shirt,
            },
            sl_client_bevy::Wearable {
                item_id: sl_client_bevy::InventoryKey::from(sl_client_bevy::Uuid::from_u128(0x99)),
                asset_id: None,
                wearable_type: sl_client_bevy::WearableType::Pants,
            },
        ];
        let rows = build(&model, InventoryTab::Worn, "", &HashSet::new());
        // Hierarchy first — the ancestors of the placed shirt, expanded — then
        // the flat fallback for the unplaced pants.
        assert_eq!(
            names(&rows),
            vec!["My Inventory", "Clothing", "Blue shirt", "Pants"]
        );
        let shirt = rows.iter().find(|row| row.name == "Blue shirt");
        assert_eq!(shirt.map(|row| row.depth), Some(2));
        let pants = rows.iter().find(|row| row.name == "Pants");
        assert_eq!(pants.map(|row| row.depth), Some(0));
        // The sibling "Objects" folder holds nothing worn and is not shown.
        assert!(!names(&rows).contains(&"Objects"));
    }

    /// When the Current Outfit Folder is present, it is authoritative: the worn
    /// set is its links' targets **alone**, and the legacy `AgentWearables` set
    /// (which carries the built-in system-default body parts) is **not** unioned
    /// in — otherwise those folderless defaults would show as worn, which the
    /// reference viewer never lists.
    #[test]
    fn cof_is_authoritative_and_legacy_wearables_are_not_unioned() {
        let mut model = sample_model();
        // A COF holding one link, to the Blue shirt (item 10, in Clothing).
        model.merge_folders(
            &[folder(
                0xC0,
                Some(1),
                "Current Outfit",
                FolderType::CurrentOutfit,
            )],
            false,
        );
        let mut link = item(0x11, 0xC0, "Blue shirt", InventoryType::Wearable);
        // `AT_LINK` (24): the link's asset id names the worn original (item 10).
        link.asset_type = sl_client_bevy::AssetType::Other(24);
        link.asset_id = sl_client_bevy::Uuid::from_u128(10);
        model.set_items(
            sl_client_bevy::InventoryFolderKey::from(sl_client_bevy::Uuid::from_u128(0xC0)),
            &[link],
        );
        // A legacy wearable for a *different* item (0x99), a system default with
        // no folder — the kind that must NOT leak into the worn set now.
        model.wearables = vec![sl_client_bevy::Wearable {
            item_id: sl_client_bevy::InventoryKey::from(sl_client_bevy::Uuid::from_u128(0x99)),
            asset_id: None,
            wearable_type: sl_client_bevy::WearableType::Skin,
        }];
        let worn = model.worn_set(&HashSet::new());
        assert!(
            worn.contains(&sl_client_bevy::InventoryKey::from(
                sl_client_bevy::Uuid::from_u128(10)
            )),
            "the COF link's target is worn"
        );
        assert!(
            !worn.contains(&sl_client_bevy::InventoryKey::from(
                sl_client_bevy::Uuid::from_u128(0x99)
            )),
            "the legacy system-default wearable must not be unioned in when a COF exists"
        );
        // And the phantom default does not surface as a folderless worn row.
        let rows = build(&model, InventoryTab::Worn, "", &HashSet::new());
        assert!(
            !names(&rows).contains(&"Skin"),
            "the system-default Skin wearable must not appear as a folderless worn row"
        );
    }

    /// An attachment's COF link is not worn on its own: a leftover link to an
    /// object that is not on the avatar (a detach the COF never heard of, an
    /// attach the simulator refused) neither bolds the row nor lists it on the
    /// Worn tab. The same link counts once the object is on the avatar.
    #[test]
    fn an_attachment_cof_link_counts_only_while_the_object_is_worn() {
        let mut model = sample_model();
        model.merge_folders(
            &[folder(
                0xC0,
                Some(1),
                "Current Outfit",
                FolderType::CurrentOutfit,
            )],
            false,
        );
        let hud = sl_client_bevy::InventoryKey::from(sl_client_bevy::Uuid::from_u128(0x17E));
        let mut link = item(0x17F, 0xC0, "HUD", InventoryType::Object);
        link.asset_type = sl_client_bevy::AssetType::Other(24);
        link.asset_id = hud.uuid();
        model.set_items(
            sl_client_bevy::InventoryFolderKey::from(sl_client_bevy::Uuid::from_u128(0xC0)),
            &[link],
        );

        assert!(!model.worn_set(&HashSet::new()).contains(&hud));
        assert!(
            !names(&build(&model, InventoryTab::Worn, "", &HashSet::new())).contains(&"HUD"),
            "a stale attachment link is not a worn row"
        );
        let on_avatar = HashSet::from([hud]);
        assert!(model.worn_set(&on_avatar).contains(&hud));
        assert!(
            names(&build(&model, InventoryTab::Worn, "", &on_avatar)).contains(&"HUD"),
            "the attachment on the avatar is listed under its COF name"
        );
    }

    /// The legacy fallback keys off the COF's *existence*, not its loaded
    /// contents: a COF folder in the skeleton suppresses the fallback whether it
    /// is unfetched or has arrived (momentarily) empty — otherwise the
    /// system-default wearables would flash on the Worn tab in the window after
    /// login before the real COF links arrive. Only a grid with **no** COF at
    /// all falls back.
    #[test]
    fn cof_existence_suppresses_the_legacy_flash() {
        let mut model = sample_model();
        model.merge_folders(
            &[folder(
                0xC0,
                Some(1),
                "Current Outfit",
                FolderType::CurrentOutfit,
            )],
            false,
        );
        let skin = sl_client_bevy::InventoryKey::from(sl_client_bevy::Uuid::from_u128(0x99));
        model.wearables = vec![sl_client_bevy::Wearable {
            item_id: skin,
            asset_id: None,
            wearable_type: sl_client_bevy::WearableType::Skin,
        }];
        // COF known but not fetched: no legacy phantoms.
        assert!(model.worn_set(&HashSet::new()).is_empty());
        // COF page arrived empty (a transient cache-empty read): still no
        // legacy phantoms — the COF stays authoritative.
        model.set_items(
            sl_client_bevy::InventoryFolderKey::from(sl_client_bevy::Uuid::from_u128(0xC0)),
            &[],
        );
        assert!(!model.worn_set(&HashSet::new()).contains(&skin));

        // A grid with no COF folder at all does fall back to the legacy set.
        let mut legacy_grid = sample_model();
        legacy_grid.wearables = vec![sl_client_bevy::Wearable {
            item_id: skin,
            asset_id: None,
            wearable_type: sl_client_bevy::WearableType::Skin,
        }];
        assert!(legacy_grid.worn_set(&HashSet::new()).contains(&skin));
    }

    /// The eager COF prefetch is a genuine one-shot: it yields the COF the first
    /// time the folder is known and unfetched (priming `requested`, so a paged
    /// re-query would adopt the arriving descendents), then yields nothing on the
    /// repeated `InventoryFolders` a re-bake produces. This is what makes the
    /// worn markers show early without re-fetching the COF on every re-bake.
    #[test]
    fn cof_prefetch_is_a_one_shot_that_primes_requested() {
        let cof_key =
            sl_client_bevy::InventoryFolderKey::from(sl_client_bevy::Uuid::from_u128(0xC0));
        let mut model = sample_model();
        // No COF in the skeleton yet: nothing to prefetch.
        assert_eq!(model.claim_cof_prefetch(), None);
        // The COF arrives in the folder skeleton.
        model.merge_folders(
            &[folder(
                0xC0,
                Some(1),
                "Current Outfit",
                FolderType::CurrentOutfit,
            )],
            false,
        );
        // First claim: yields the COF and primes it `requested`.
        assert_eq!(model.claim_cof_prefetch(), Some(cof_key));
        assert!(
            !model.needs_fetch(cof_key),
            "the COF is marked requested by the claim"
        );
        // Second claim (a re-bake's repeated `InventoryFolders`): nothing.
        assert_eq!(model.claim_cof_prefetch(), None);
        // An already-held COF is likewise not re-prefetched.
        let mut held = sample_model();
        held.merge_folders(
            &[folder(
                0xC0,
                Some(1),
                "Current Outfit",
                FolderType::CurrentOutfit,
            )],
            false,
        );
        held.set_items(cof_key, &[]);
        assert_eq!(held.claim_cof_prefetch(), None);
    }

    /// A recent item held in a loaded folder shows inside its expanded
    /// folder hierarchy (like the Worn tab); only unplaced ones fall back to
    /// flat rows.
    #[test]
    fn recent_tab_shows_the_folder_hierarchy() {
        let mut model = sample_model();
        // The Blue shirt (item 10, in Clothing) arrives as recent, plus one
        // unplaceable entry.
        model.push_recent(
            sl_client_bevy::InventoryKey::from(sl_client_bevy::Uuid::from_u128(10)),
            "Blue shirt".to_owned(),
            InventoryType::Wearable,
            u32::from(sl_client_bevy::WearableType::Shirt.to_code()),
        );
        model.push_recent(
            sl_client_bevy::InventoryKey::from(sl_client_bevy::Uuid::from_u128(0x99)),
            "Unplaced".to_owned(),
            InventoryType::Object,
            0,
        );
        let rows = build(&model, InventoryTab::Recent, "", &HashSet::new());
        assert_eq!(
            names(&rows),
            vec!["My Inventory", "Clothing", "Blue shirt", "Unplaced"]
        );
        let shirt = rows.iter().find(|row| row.name == "Blue shirt");
        assert_eq!(shirt.map(|row| row.depth), Some(2));
        let unplaced = rows.iter().find(|row| row.name == "Unplaced");
        assert_eq!(unplaced.map(|row| row.depth), Some(0));
        // The sibling Objects folder holds nothing recent and is not shown.
        assert!(!names(&rows).contains(&"Objects"));
    }

    /// The Recent tab lists pushed items newest-first and dedupes re-pushes.
    #[test]
    fn recent_is_newest_first_and_deduped() {
        let mut model = InventoryModel::default();
        let a = sl_client_bevy::InventoryKey::from(sl_client_bevy::Uuid::from_u128(100));
        let b = sl_client_bevy::InventoryKey::from(sl_client_bevy::Uuid::from_u128(101));
        model.push_recent(a, "First".to_owned(), InventoryType::Object, 0);
        model.push_recent(b, "Second".to_owned(), InventoryType::Notecard, 0);
        model.push_recent(a, "First again".to_owned(), InventoryType::Object, 0);
        let rows = build(&model, InventoryTab::Recent, "", &HashSet::new());
        assert_eq!(names(&rows), vec!["Second", "First"]);
    }

    /// Icons resolve distinct glyphs for distinct types, and a folder's open
    /// glyph differs from its closed one.
    #[test]
    fn icons_are_distinct() {
        assert!(item_icon(InventoryType::Texture) != item_icon(InventoryType::Sound));
        assert!(folder_icon(FolderType::Object, false) != folder_icon(FolderType::Object, true));
        // A special folder ignores the open/closed distinction.
        assert_eq!(
            folder_icon(FolderType::Trash, false),
            folder_icon(FolderType::Trash, true)
        );
    }

    /// Every wearable slot resolves a distinct icon (the reference's per-type
    /// clothing / body-part icons), rather than collapsing every clothing layer
    /// to the shirt glyph. Exercised through `item_glyph`, which reads the
    /// sub-type from the low byte of the item flags the way a wire item carries
    /// it.
    #[test]
    fn wearable_icons_are_per_type() {
        use sl_client_bevy::WearableType;
        let types = [
            WearableType::Shape,
            WearableType::Skin,
            WearableType::Hair,
            WearableType::Eyes,
            WearableType::Shirt,
            WearableType::Pants,
            WearableType::Shoes,
            WearableType::Socks,
            WearableType::Jacket,
            WearableType::Gloves,
            WearableType::Undershirt,
            WearableType::Underpants,
            WearableType::Skirt,
            WearableType::Alpha,
            WearableType::Tattoo,
            WearableType::Physics,
            WearableType::Universal,
        ];
        let icons: Vec<&'static str> = types
            .iter()
            .map(|wt| item_glyph(InventoryType::Wearable, u32::from(wt.to_code())))
            .collect();
        // All distinct: no two wearable types share a glyph.
        for (i, a) in icons.iter().enumerate() {
            for b in icons.iter().skip(i.saturating_add(1)) {
                assert!(a != b, "duplicate wearable icon {a}");
            }
        }
        // And in particular pants no longer render as the shirt glyph.
        assert!(
            item_glyph(
                InventoryType::Wearable,
                u32::from(WearableType::Pants.to_code())
            ) != item_glyph(
                InventoryType::Wearable,
                u32::from(WearableType::Shirt.to_code())
            )
        );
    }

    /// The indent grows one step per depth level.
    #[expect(
        clippy::float_cmp,
        reason = "depth_indent produces exact multiples of a constant, asserted exactly"
    )]
    #[test]
    fn indent_grows_with_depth() {
        assert_eq!(depth_indent(0), 0.0);
        assert_eq!(depth_indent(2), super::INDENT_PER_DEPTH * 2.0);
    }

    /// **The gear menu's entry table, pinned** (the menu-address convention:
    /// moving an entry must be a deliberate edit here).
    #[test]
    fn gear_menu_keeps_every_entry() {
        let mut entries = Vec::new();
        for item in super::INVENTORY_GEAR_MENU.items {
            if let crate::menu::MenuItemDef::Command(command) = item {
                entries.push((command.label_key, command.action));
            }
        }
        let expected = vec![
            ("menu-inventory-new-inventory-window", "new-window"),
            ("menu-inventory-gallery-view", "gallery-view"),
            ("menu-inventory-sort-by-name", "sort-by-name"),
            ("menu-inventory-sort-by-most-recent", "sort-by-recent"),
            (
                "menu-inventory-sort-folders-always-by-name",
                "sort-folders-by-name",
            ),
            (
                "menu-inventory-sort-system-folders-to-top",
                "sort-system-folders-to-top",
            ),
            ("menu-inventory-show-filters", "show-filters"),
            ("menu-inventory-reset-filters", "reset-filters"),
            ("menu-inventory-expand-all-folders", "expand-all"),
            ("menu-inventory-collapse-all-folders", "collapse-all"),
            (
                "menu-inventory-empty-lost-and-found",
                "empty-lost-and-found",
            ),
            ("menu-inventory-save-texture-as", "save-texture"),
            ("menu-inventory-share", "share"),
            ("menu-inventory-find-original", "find-original"),
            ("menu-inventory-find-all-links", "find-links"),
            ("menu-inventory-replace-links", "replace-links"),
            ("menu-inventory-show-links", "filter-show-links"),
            ("menu-inventory-show-only-links", "filter-only-links"),
            ("menu-inventory-hide-links", "filter-hide-links"),
            ("menu-inventory-empty-trash", "empty-trash"),
        ];
        assert_eq!(
            entries, expected,
            "a gear-menu entry moved — if intended, bless it by editing this table"
        );
    }

    /// The date sort puts newer items first (ties by name), and the
    /// system-folders-to-top sort lifts typed folders above user folders
    /// while keeping name order within each group.
    #[test]
    fn sorting_orders_items_and_folders() {
        let mut model = InventoryModel::default();
        model.merge_folders(
            &[
                folder(1, None, "My Inventory", FolderType::RootInventory),
                folder(2, Some(1), "Aardvark", FolderType::None),
                folder(3, Some(1), "Clothing", FolderType::Clothing),
            ],
            false,
        );
        let root = sl_client_bevy::InventoryFolderKey::from(sl_client_bevy::Uuid::from_u128(1));
        let mut old_item = item(10, 1, "Old thing", InventoryType::Object);
        old_item.creation_date = 100;
        let mut new_item = item(11, 1, "New thing", InventoryType::Object);
        new_item.creation_date = 200;
        model.set_items(root, &[old_item, new_item]);
        model.expanded.insert(root);

        // Name sort, no system-top: alphabetical folders, alphabetical items.
        let filter = crate::inventory_filters::ItemFilter::default();
        let spec = |sort: super::SortSpec| super::ViewSpec {
            query: "",
            tracked_attachments: &EMPTY_TRACKED,
            sort,
            filter: &filter,
            now_unix: 0,
            login_unix: 0,
        };
        let rows = model.build_rows(
            InventoryTab::Everything,
            &spec(super::SortSpec {
                by_date: false,
                system_folders_to_top: false,
            }),
        );
        assert_eq!(
            names(&rows),
            vec![
                "My Inventory",
                "Aardvark",
                "Clothing",
                "New thing",
                "Old thing"
            ]
        );
        // Date sort + system folders on top: Clothing lifts above Aardvark,
        // the newer item leads.
        let rows = model.build_rows(
            InventoryTab::Everything,
            &spec(super::SortSpec {
                by_date: true,
                system_folders_to_top: true,
            }),
        );
        assert_eq!(
            names(&rows),
            vec![
                "My Inventory",
                "Clothing",
                "Aardvark",
                "New thing",
                "Old thing"
            ]
        );
    }

    /// The folder deep-copy plan follows the reference's
    /// `copy_inventory_category`: destination folder first, then the loaded
    /// items (copyable copied, no-copy skipped, links re-linked), then the
    /// sub-folders recursively into the fresh parent.
    #[test]
    fn deep_copy_plans_folders_items_and_links() -> Result<(), String> {
        use sl_client_bevy::Command;
        let mut model = sample_model();
        let clothing = sl_client_bevy::InventoryFolderKey::from(sl_client_bevy::Uuid::from_u128(2));
        // Clothing: one copyable item, one no-copy item, one link.
        let mut copyable = item(0x21, 2, "Copyable", InventoryType::Wearable);
        copyable.permissions.owner = sl_client_bevy::Permissions::COPY;
        let no_copy = item(0x22, 2, "No copy", InventoryType::Wearable);
        let mut link = item(0x23, 2, "A link", InventoryType::Wearable);
        link.asset_type = sl_client_bevy::AssetType::Other(24);
        link.asset_id = sl_client_bevy::Uuid::from_u128(0x21);
        model.set_items(clothing, &[copyable.clone(), no_copy, link]);

        let dest = sl_client_bevy::InventoryFolderKey::from(sl_client_bevy::Uuid::from_u128(0xD0));
        let mut pending = crate::inventory_actions::PendingFolderCopies::default();
        let create = crate::inventory_actions::begin_deep_copy(
            clothing,
            "Clothing",
            dest,
            Some(sl_client_bevy::AgentKey::from(
                sl_client_bevy::Uuid::from_u128(1),
            )),
            &mut pending,
        );
        // Create-the-folder first, into the destination; nothing else until
        // the grid has made it.
        let Command::CreateInventoryFolder {
            folder_id: requested,
            parent_id,
            name,
            ..
        } = create
        else {
            return Err(format!("the copy did not begin with a create: {create:?}"));
        };
        assert_eq!((parent_id, name.as_str()), (dest, "Clothing"));
        // The grid may give the folder another id (Second Life's AIS3 mints
        // its own): the rest of the level goes into that one.
        let new_folder =
            sl_client_bevy::InventoryFolderKey::from(sl_client_bevy::Uuid::from_u128(0xE0));
        let level = pending
            .take(requested)
            .ok_or("the copy's level is not waiting on its folder")?;
        let plan =
            crate::inventory_actions::continue_deep_copy(&model, level, new_folder, &mut pending);
        // Exactly one item copy (the copyable one), into the fresh folder.
        let copies: Vec<_> = plan
            .iter()
            .filter_map(|command| match command {
                Command::CopyInventoryItem {
                    old_item_id,
                    new_folder_id,
                    ..
                } => Some((*old_item_id, *new_folder_id)),
                _other => None,
            })
            .collect();
        assert_eq!(copies, vec![(copyable.item_id, new_folder)]);
        // The link re-links to its target inside the fresh folder.
        assert!(plan.iter().any(|command| matches!(
            command,
            Command::LinkInventoryItem(link_command)
                if link_command.folder_id == new_folder
        )));
        Ok(())
    }

    /// An active type filter narrows the tree like a search: passing items
    /// keep their expanded ancestor chain, everything else is hidden.
    #[test]
    fn type_filter_narrows_the_tree() {
        let mut model = sample_model();
        let objects = sl_client_bevy::InventoryFolderKey::from(sl_client_bevy::Uuid::from_u128(3));
        model.set_items(objects, &[item(11, 3, "A box", InventoryType::Object)]);
        // Nothing expanded: the filter still finds the loaded items.
        let mut only_objects = crate::inventory_filters::TypeFilterSet::none();
        only_objects.set(crate::inventory_filters::TypeFilter::Object, true);
        let filter = crate::inventory_filters::ItemFilter {
            types: only_objects,
            ..crate::inventory_filters::ItemFilter::default()
        };
        let spec = super::ViewSpec {
            query: "",
            tracked_attachments: &EMPTY_TRACKED,
            sort: super::SortSpec {
                by_date: false,
                system_folders_to_top: false,
            },
            filter: &filter,
            now_unix: 0,
            login_unix: 0,
        };
        let rows = model.build_rows(InventoryTab::Everything, &spec);
        // The shirt (a wearable) and its Clothing branch are gone; the box
        // and its ancestors remain.
        assert_eq!(names(&rows), vec!["My Inventory", "Objects", "A box"]);
    }

    /// The permission suffixes spell out each withheld owner permission, a
    /// link is marked `(link)` instead (its permissions are the target's),
    /// and `(worn)` trails everything.
    #[test]
    fn suffixes_follow_permissions_link_and_worn() {
        // All permissions withheld: every suffix, in reference order.
        let locked = item(1, 2, "Locked", InventoryType::Object);
        assert_eq!(
            item_decorations(&locked, false).text(SuffixStyle::Spelled),
            "(no copy) (no modify) (no transfer)"
        );
        assert_eq!(
            item_decorations(&locked, true).text(SuffixStyle::Spelled),
            "(no copy) (no modify) (no transfer) (worn)"
        );
        // Full permissions: nothing but the worn marker.
        let mut open = item(2, 2, "Open", InventoryType::Object);
        open.permissions.owner = Permissions::COPY | Permissions::MODIFY | Permissions::TRANSFER;
        assert_eq!(
            item_decorations(&open, false).text(SuffixStyle::Spelled),
            ""
        );
        assert_eq!(
            item_decorations(&open, true).text(SuffixStyle::Spelled),
            "(worn)"
        );
        // A link shows `(link)` in place of the permission suffixes.
        let mut link = item(3, 2, "Linked", InventoryType::Wearable);
        link.asset_type = sl_client_bevy::AssetType::Other(24);
        assert_eq!(
            item_decorations(&link, false).text(SuffixStyle::Spelled),
            "(link)"
        );
    }

    /// **The three permissions are a closed set**, so the abbreviated spelling
    /// is as unambiguous as the words: each initial names exactly one of them,
    /// and no two decorations collide.
    #[test]
    fn the_abbreviated_decoration_still_names_each_permission() {
        let locked = item(1, 2, "Locked", InventoryType::Object);
        assert_eq!(
            item_decorations(&locked, false).text(SuffixStyle::Abbreviated),
            "(no c) (no m) (no t)"
        );
        // Worn and link are already short, and read the same either way.
        assert_eq!(
            item_decorations(&locked, true).text(SuffixStyle::Abbreviated),
            "(no c) (no m) (no t) (worn)"
        );
        let mut link = item(3, 2, "Linked", InventoryType::Wearable);
        link.asset_type = sl_client_bevy::AssetType::Other(24);
        assert_eq!(
            item_decorations(&link, false).text(SuffixStyle::Abbreviated),
            "(link)"
        );
        // Every single-permission case is distinct, which is the whole claim:
        // one withheld permission abbreviates to one unambiguous initial.
        let mut spellings = Vec::new();
        for withheld in [
            Permissions::COPY,
            Permissions::MODIFY,
            Permissions::TRANSFER,
        ] {
            let mut one = item(4, 2, "One", InventoryType::Object);
            one.permissions.owner =
                (Permissions::COPY | Permissions::MODIFY | Permissions::TRANSFER)
                    .difference(withheld);
            spellings.push(item_decorations(&one, false).text(SuffixStyle::Abbreviated));
        }
        assert_eq!(spellings, vec!["(no c)", "(no m)", "(no t)"]);
    }

    /// A worn item's tree row carries the bold emphasis and the `(worn)`
    /// suffix; an unworn sibling does not.
    #[test]
    fn worn_rows_are_bold_and_suffixed() {
        let mut model = sample_model();
        let root = sl_client_bevy::InventoryFolderKey::from(sl_client_bevy::Uuid::from_u128(1));
        let clothing = sl_client_bevy::InventoryFolderKey::from(sl_client_bevy::Uuid::from_u128(2));
        model.expanded.insert(root);
        model.expanded.insert(clothing);
        // The shirt (item 10) is tracked worn (e.g. an attachment we attached).
        let mut tracked = HashSet::new();
        tracked.insert(sl_client_bevy::InventoryKey::from(
            sl_client_bevy::Uuid::from_u128(10),
        ));
        let rows = build(&model, InventoryTab::Everything, "", &tracked);
        let shirt = rows.iter().find(|row| row.name == "Blue shirt");
        assert_eq!(shirt.map(|row| row.bold), Some(true));
        assert_eq!(
            shirt
                .map(|row| row.decorations.text(SuffixStyle::Spelled))
                .as_deref(),
            Some("(no copy) (no modify) (no transfer) (worn)")
        );
        // Folders stay undecorated.
        let folder = rows.iter().find(|row| row.name == "Clothing");
        assert_eq!(folder.map(|row| row.bold), Some(false));
        assert_eq!(
            folder
                .map(|row| row.decorations.text(SuffixStyle::Spelled))
                .as_deref(),
            Some("")
        );
    }

    /// `folder_by_type` resolves the agent's Trash from a merged skeleton and
    /// never returns a same-typed *Library* folder — the resolution the object
    /// pie's Delete relies on.
    #[test]
    fn folder_by_type_finds_the_agent_trash_not_the_library() {
        let mut model = InventoryModel::default();
        model.merge_folders(
            &[
                folder(1, None, "My Inventory", FolderType::RootInventory),
                folder(0x7, Some(1), "Trash", FolderType::Trash),
            ],
            false,
        );
        // A read-only Library tree that also carries a Trash-typed folder.
        model.merge_library_folders(&[sl_client_bevy::InventoryFolder {
            folder_id: sl_client_bevy::InventoryFolderKey::from(sl_client_bevy::Uuid::from_u128(
                0x50,
            )),
            parent_id: None,
            name: "Library".to_owned(),
            folder_type: FolderType::RootInventory.to_code(),
            version: 1,
        }]);
        model.merge_library_folders(&[sl_client_bevy::InventoryFolder {
            folder_id: sl_client_bevy::InventoryFolderKey::from(sl_client_bevy::Uuid::from_u128(
                0x51,
            )),
            parent_id: Some(sl_client_bevy::InventoryFolderKey::from(
                sl_client_bevy::Uuid::from_u128(0x50),
            )),
            name: "Trash".to_owned(),
            folder_type: FolderType::Trash.to_code(),
            version: 1,
        }]);
        let agent_trash =
            sl_client_bevy::InventoryFolderKey::from(sl_client_bevy::Uuid::from_u128(0x7));
        assert_eq!(model.folder_by_type(FolderType::Trash), Some(agent_trash));
    }

    /// Run [`ingest_inventory`] over one fed [`SlEvent`], returning whether it
    /// wrote a [`Command::QueryInventoryFolders`] (`Command` is neither `Clone`
    /// nor `PartialEq`, so it is matched by reference).
    fn query_on_event(model: InventoryModel, event: SlSessionEvent) -> bool {
        use bevy::prelude::*;
        let mut app = App::new();
        app.add_message::<SlEvent>();
        app.add_message::<SlCommand>();
        app.insert_resource(model);
        app.init_resource::<super::PendingSkeletonMerge>();
        app.add_systems(Update, super::ingest_inventory);
        app.world_mut()
            .resource_mut::<Messages<SlEvent>>()
            .write(SlEvent(event));
        app.update();
        let messages = app.world().resource::<Messages<SlCommand>>();
        let mut cursor = messages.get_cursor();
        cursor
            .read(messages)
            .any(|command| matches!(command.0, sl_client_bevy::Command::QueryInventoryFolders))
    }

    /// A folder made for `#Firestorm` stays known, and is not made again, when a
    /// page of the root asked for before it was made arrives in the same frame.
    #[test]
    fn an_older_page_does_not_undo_a_folder_just_made() -> Result<(), Box<dyn core::error::Error>> {
        use crate::firestorm_folder::{
            FirestormFolderSet, FirestormFolders, ROOT_FIRESTORM_FOLDER, add_firestorm_folders,
            child_named,
        };
        use crate::outfits::tests::{folder, folder_key};
        use bevy::prelude::*;
        let root = folder_key(0x100);
        let mut model = InventoryModel::default();
        model.merge_folders(
            &[folder(
                0x100,
                None,
                "My Inventory",
                FolderType::RootInventory,
            )],
            false,
        );
        let mut app = App::new();
        // Before the ingest, which is the order the edge has to turn around.
        add_firestorm_folders(&mut app);
        app.insert_resource(model)
            .init_resource::<super::PendingSkeletonMerge>()
            .add_systems(
                Update,
                (
                    super::ingest_inventory.in_set(super::InventoryIngest),
                    (|model: Res<InventoryModel>,
                      mut folders: ResMut<FirestormFolders>,
                      mut commands: MessageWriter<SlCommand>| {
                        let _found = folders.find_or_create(&model, "#One", &mut commands);
                    })
                    .after(FirestormFolderSet),
                ),
            );
        let made = |app: &mut App| -> Vec<(sl_client_bevy::InventoryFolderKey, String)> {
            app.world_mut()
                .resource_mut::<Messages<SlCommand>>()
                .drain()
                .filter_map(|command| match command.0 {
                    sl_client_bevy::Command::CreateInventoryFolder {
                        folder_id, name, ..
                    } => Some((folder_id, name)),
                    _other => None,
                })
                .collect()
        };
        app.update();
        let (requested, _name) = made(&mut app).pop().ok_or("no folder was asked for")?;
        app.world_mut()
            .write_message(SlEvent(SlSessionEvent::InventoryFolderPage {
                folder: root,
                state: Some(FolderState::Loaded { version: 1 }),
                folders: Vec::new().into(),
                items: Vec::new().into(),
                prev: None,
            }));
        app.world_mut()
            .write_message(SlEvent(SlSessionEvent::InventoryFolderCreated {
                requested,
                folder: sl_client_bevy::InventoryFolder {
                    folder_id: requested,
                    parent_id: Some(root),
                    name: ROOT_FIRESTORM_FOLDER.to_owned(),
                    folder_type: -1,
                    version: 1,
                },
            }));
        app.update();
        app.update();
        assert_eq!(
            child_named(
                app.world().resource::<InventoryModel>(),
                root,
                ROOT_FIRESTORM_FOLDER
            ),
            Some(requested)
        );
        let next: Vec<String> = made(&mut app).into_iter().map(|(_id, name)| name).collect();
        assert_eq!(next, vec!["#One".to_owned()]);
        Ok(())
    }

    /// A query typed into the search field asks for every folder the window
    /// has not paged — once, not again on the next frame — and nothing more
    /// while the field is empty; a folder already paged is not asked again.
    #[test]
    fn a_search_asks_for_every_unpaged_folder_once() {
        use bevy::prelude::*;
        let key = |id: u128| {
            sl_client_bevy::InventoryFolderKey::from(sl_client_bevy::Uuid::from_u128(id))
        };
        let mut app = App::new();
        app.add_message::<SlCommand>();
        app.insert_resource(sample_model());
        app.init_resource::<super::InventoryState>();
        app.add_systems(Update, super::fetch_everything_while_searching);
        let asked = |app: &mut App| -> Vec<sl_client_bevy::InventoryFolderKey> {
            app.update();
            app.world_mut()
                .resource_mut::<Messages<SlCommand>>()
                .drain()
                .filter_map(|command| match command.0 {
                    sl_client_bevy::Command::QueryInventoryFolder { folder, .. } => Some(folder),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(asked(&mut app), Vec::new(), "no query, no fetch");
        app.world_mut()
            .resource_mut::<super::InventoryState>()
            .query = "shirt".to_owned();
        let mut first = asked(&mut app);
        first.sort();
        // Clothing (2) is paged already; the root and Objects are not.
        assert_eq!(first, vec![key(1), key(3)]);
        assert_eq!(asked(&mut app), Vec::new(), "swept once");
    }

    /// **A list waiting out the search debounce is busy**: a query typed into
    /// the field leaves the old rows in place until the debounce has passed,
    /// and the list is [`super::Busy`] for exactly that long, since a click aimed at
    /// one of those rows would land wherever the new results put something
    /// else — or nothing.
    #[test]
    fn the_list_is_busy_while_a_typed_query_waits_out_the_debounce() {
        use bevy::prelude::*;
        let mut app = App::new();
        app.insert_resource(sample_model());
        app.init_resource::<super::InventoryState>();
        app.init_resource::<super::InventoryView>();
        app.init_resource::<crate::inventory_actions::WornAttachments>();
        app.init_resource::<crate::inventory_filters::InventoryFilterState>();
        app.insert_resource(crate::inventory_filters::SessionLoginTime(0));
        // No time plugin: the clock moves only when the test moves it.
        app.init_resource::<Time>();
        let viewport = app.world_mut().spawn(super::VirtualList::new(20.0)).id();
        let elsewhere = app.world_mut().spawn_empty().id();
        app.insert_resource(super::InventoryUi {
            panel: elsewhere,
            viewport,
            search: elsewhere,
            tab_strip: elsewhere,
        });
        app.add_systems(Update, super::rebuild_view);
        let busy = |app: &App| app.world().entity(viewport).contains::<super::Busy>();
        let names = |app: &App| -> Vec<String> {
            app.world()
                .resource::<super::InventoryView>()
                .rows()
                .iter()
                .map(|row| row.name().to_owned())
                .collect()
        };

        app.update();
        assert!(!busy(&app), "nothing typed, the list is ready");
        let unfiltered = names(&app);

        app.world_mut()
            .resource_mut::<super::InventoryState>()
            .query = "shirt".to_owned();
        app.update();
        assert!(busy(&app), "typed, the list waits out the debounce");
        assert_eq!(names(&app), unfiltered, "and shows the old rows meanwhile");
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(core::time::Duration::from_millis(100));
        app.update();
        assert!(busy(&app), "still inside the debounce");

        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(core::time::Duration::from_millis(100));
        app.update();
        assert!(!busy(&app), "the rebuild has landed");
        let filtered = names(&app);
        assert!(
            filtered.iter().any(|name| name == "Blue shirt") && filtered != unfiltered,
            "the rows are the query's: {filtered:?}"
        );
    }

    /// **A rename waiting on a row scrolled out of view scrolls to it**: a
    /// New Folder sorted below the fold would otherwise never be bound to a
    /// pooled row, and its rename never start.
    #[test]
    fn a_pending_rename_scrolls_its_row_into_view() -> Result<(), Box<dyn core::error::Error>> {
        use bevy::input_focus::InputFocus;
        use bevy::prelude::*;
        let mut app = App::new();
        app.insert_resource(sample_model());
        app.init_resource::<super::InventoryState>();
        app.init_resource::<super::InventoryView>();
        app.init_resource::<crate::inventory_actions::WornAttachments>();
        app.init_resource::<crate::inventory_filters::InventoryFilterState>();
        app.insert_resource(crate::inventory_filters::SessionLoginTime(0));
        app.init_resource::<Time>();
        app.init_resource::<InputFocus>();
        app.init_resource::<super::InlineRename>();
        // No pooled rows at all: nothing is on screen.
        let viewport = app.world_mut().spawn(super::VirtualList::new(20.0)).id();
        let elsewhere = app.world_mut().spawn_empty().id();
        app.insert_resource(super::InventoryUi {
            panel: elsewhere,
            viewport,
            search: elsewhere,
            tab_strip: elsewhere,
        });
        app.add_systems(
            Update,
            (super::rebuild_view, super::start_inline_rename).chain(),
        );
        app.update();
        let (index, key) = {
            let rows = app.world().resource::<super::InventoryView>().rows();
            let index = rows.len().checked_sub(1).ok_or("the sample has no rows")?;
            (index, rows.get(index).ok_or("no last row")?.key())
        };
        app.world_mut()
            .resource_mut::<super::InlineRename>()
            .pending = Some(key);
        app.update();
        let list = app
            .world()
            .get::<super::VirtualList>(viewport)
            .ok_or("no list")?;
        // The list as it was, scrolled to the row and nothing else.
        let mut expected = super::VirtualList::new(20.0);
        expected.item_count = list.item_count;
        expected.scroll_to_index(index);
        assert_eq!(format!("{list:?}"), format!("{expected:?}"));
        assert_eq!(
            app.world().resource::<super::InlineRename>().pending,
            Some(key),
            "still waiting for a row to bind"
        );
        Ok(())
    }

    /// The login inventory skeleton triggers a one-shot folder snapshot, so the
    /// system folders (Trash / Objects) the object pie's derez needs are known at
    /// login even when the inventory window was never opened — the OpenSim gap in
    /// `viewer-opensim-trash-folder-not-resolved` (Second Life reaches them via
    /// the server-bake handshake; OpenSim offers no such capability).
    #[test]
    fn login_skeleton_snapshots_the_folders() {
        assert!(query_on_event(
            InventoryModel::default(),
            SlSessionEvent::InventorySkeleton(Vec::new()),
        ));
    }

    /// Once the folders have loaded, a repeated skeleton event does not re-query
    /// (a re-bake / reconnect must not restart the first-load expansion).
    #[test]
    fn a_second_skeleton_after_load_does_not_requery() {
        let model = InventoryModel {
            folders_loaded: true,
            ..Default::default()
        };
        assert!(!query_on_event(
            model,
            SlSessionEvent::InventorySkeleton(Vec::new()),
        ));
    }

    /// Run [`ingest_inventory`] over one fed [`SlEvent`], returning the model it
    /// left behind and the folders it asked to re-read.
    fn ingest_one(
        model: InventoryModel,
        event: SlSessionEvent,
    ) -> Result<(InventoryModel, Vec<sl_client_bevy::InventoryFolderKey>), String> {
        use bevy::prelude::*;
        let mut app = App::new();
        app.add_message::<SlEvent>();
        app.add_message::<SlCommand>();
        app.insert_resource(model);
        app.init_resource::<super::PendingSkeletonMerge>();
        app.add_systems(Update, super::ingest_inventory);
        app.world_mut()
            .resource_mut::<Messages<SlEvent>>()
            .write(SlEvent(event));
        app.update();
        let messages = app.world().resource::<Messages<SlCommand>>();
        let mut cursor = messages.get_cursor();
        let queried = cursor
            .read(messages)
            .filter_map(|command| match &command.0 {
                sl_client_bevy::Command::QueryInventoryFolder { folder, .. } => Some(*folder),
                _other => None,
            })
            .collect();
        let model = app
            .world_mut()
            .remove_resource::<InventoryModel>()
            .ok_or_else(|| "the model resource survives the run".to_owned())?;
        Ok((model, queried))
    }

    /// **A folder a bulk update brings re-reads its parent**: Second Life files
    /// a contents purchase as a `BulkUpdateInventory` naming only the new
    /// folder, so a tree that waited for items never listed it.
    #[test]
    fn a_bulk_updated_folder_requeries_its_parent() -> Result<(), String> {
        let key = |id: u128| {
            sl_client_bevy::InventoryFolderKey::from(sl_client_bevy::Uuid::from_u128(id))
        };
        let bought = |parent: u128| sl_client_bevy::InventoryFolder {
            folder_id: key(0x71),
            parent_id: Some(key(parent)),
            name: "Contents Box".to_owned(),
            folder_type: -1,
            version: 0,
        };
        let bulk = |parent: u128| SlSessionEvent::InventoryBulkUpdate {
            transaction_id: sl_client_bevy::Uuid::nil(),
            folders: vec![bought(parent)],
            items: Vec::new(),
            item_callbacks: Vec::new(),
        };
        let mut model = InventoryModel::default();
        model.requested.insert(key(0x70));
        let (model, queried) = ingest_one(model, bulk(0x70))?;
        assert_eq!(queried, vec![key(0x70)], "the held parent is re-read");
        let (_, queried) = ingest_one(model, bulk(0x7f))?;
        assert_eq!(queried, Vec::new(), "a parent never opened is left alone");
        Ok(())
    }

    /// **A page carries the paged folder's own state into the mirror**: the
    /// Library root, which no parent page ever lists, and a sub-folder its
    /// parent's page reported while it was still unfetched (the settings index's
    /// eager `Environments` fetch) both read as loaded once their own pages
    /// say so. Without it the 32 folders of
    /// `viewer-inventory-settings-subtree-shows-unloaded` stayed unloaded with
    /// their items held.
    #[test]
    fn a_page_reports_its_own_folders_state() -> Result<(), String> {
        let key = |id: u128| {
            sl_client_bevy::InventoryFolderKey::from(sl_client_bevy::Uuid::from_u128(id))
        };
        let state_of = |model: &InventoryModel, id: u128| {
            model
                .folder_info(key(id))
                .map(|info| (info.state, info.version))
        };
        let mut model = InventoryModel::default();
        model.merge_library_folders(&[sl_client_bevy::InventoryFolder {
            folder_id: key(0x50),
            parent_id: None,
            name: "Library".to_owned(),
            folder_type: FolderType::RootInventory.to_code(),
            version: 1,
        }]);
        assert_eq!(state_of(&model, 0x50), Some((FolderState::Unknown, 1)));
        let mut environments = folder(0x51, Some(0x50), "Environments", FolderType::None);
        environments.state = FolderState::Fetching;
        let (model, _) = ingest_one(
            model,
            SlSessionEvent::InventoryFolderPage {
                folder: key(0x50),
                state: Some(FolderState::Loaded { version: 3 }),
                folders: vec![environments].into(),
                items: Vec::new().into(),
                prev: None,
            },
        )?;
        assert_eq!(
            state_of(&model, 0x50),
            Some((FolderState::Loaded { version: 3 }, 3)),
            "the root reads loaded from its own page"
        );
        assert_eq!(
            state_of(&model, 0x51),
            Some((FolderState::Fetching, 1)),
            "the child is as its parent's page listed it"
        );
        let (model, _) = ingest_one(
            model,
            SlSessionEvent::InventoryFolderPage {
                folder: key(0x51),
                state: Some(FolderState::Loaded { version: 5 }),
                folders: Vec::new().into(),
                items: vec![item(0x60, 0x51, "Sunrise", InventoryType::Settings)].into(),
                prev: None,
            },
        )?;
        assert_eq!(
            state_of(&model, 0x51),
            Some((FolderState::Loaded { version: 5 }, 5)),
            "the child reads loaded from its own page, its parent unpaged since"
        );
        // A page of a folder the session does not know changes nothing.
        let (model, _) = ingest_one(
            model,
            SlSessionEvent::InventoryFolderPage {
                folder: key(0x51),
                state: None,
                folders: Vec::new().into(),
                items: Vec::new().into(),
                prev: None,
            },
        )?;
        assert_eq!(
            state_of(&model, 0x51),
            Some((FolderState::Loaded { version: 5 }, 5))
        );
        Ok(())
    }

    /// The item an upload created, as the runtime assembles it from the
    /// completion.
    fn uploaded_item(folder: u128, item: u128, name: &str) -> sl_client_bevy::InventoryItem {
        sl_client_bevy::InventoryItem {
            item_id: sl_client_bevy::InventoryKey::from(sl_client_bevy::Uuid::from_u128(item)),
            folder_id: sl_client_bevy::InventoryFolderKey::from(sl_client_bevy::Uuid::from_u128(
                folder,
            )),
            name: name.to_owned(),
            description: String::new(),
            asset_id: sl_client_bevy::Uuid::from_u128(0x000a_55e7),
            item_type: 0,
            inv_type: 0,
            flags: 0,
            sale_type: 0,
            sale_price: None,
            creation_date: 0,
            owner: sl_client_bevy::OwnerKey::Agent(sl_client_bevy::AgentKey::from(
                sl_client_bevy::Uuid::from_u128(0x000a_9e47),
            )),
            last_owner_id: sl_client_bevy::Uuid::nil(),
            creator_id: sl_client_bevy::AgentKey::from(sl_client_bevy::Uuid::from_u128(
                0x000a_9e47,
            )),
            group: None,
            permissions: sl_client_bevy::Permissions5::empty(),
        }
    }

    /// An upload that created an item files it, against a grid that announces
    /// nothing — which is every grid. The runtime has already put the item in
    /// the session's model, so the window's part is to re-read the folder it
    /// landed in, exactly as an announced creation does.
    #[test]
    fn an_upload_files_the_item_no_grid_announces() -> Result<(), String> {
        let folder = sl_client_bevy::InventoryFolderKey::from(sl_client_bevy::Uuid::from_u128(0x5));
        let (model, queried) = ingest_one(
            InventoryModel::default(),
            SlSessionEvent::AssetUploaded {
                new_asset: sl_client_bevy::Uuid::from_u128(0x000a_55e7),
                new_inventory_item: Some(sl_client_bevy::Uuid::from_u128(0x17e3)),
                created: Some(Box::new(uploaded_item(0x5, 0x17e3, "My Pic"))),
            },
        )?;
        assert_eq!(queried, vec![folder]);
        let filed = model
            .recent
            .first()
            .ok_or_else(|| "the upload's item is in Recent".to_owned())?;
        assert_eq!(model.recent.len(), 1);
        assert_eq!(filed.name, "My Pic");
        Ok(())
    }

    /// A *save* carries no created item — the item already exists and the grid
    /// rebound it — so nothing is filed and the Recent list does not gain a row
    /// for an item it already had.
    #[test]
    fn a_save_files_nothing_new() -> Result<(), String> {
        let (model, queried) = ingest_one(
            InventoryModel::default(),
            SlSessionEvent::AssetUploaded {
                new_asset: sl_client_bevy::Uuid::from_u128(0x000a_55e7),
                new_inventory_item: Some(sl_client_bevy::Uuid::from_u128(0x17e3)),
                created: None,
            },
        )?;
        // The rebind found no such item in this (empty) model, so it asked for
        // nothing; either way it never invents a Recent row.
        assert!(queried.is_empty());
        assert!(model.recent.is_empty());
        Ok(())
    }

    /// A folder key from a small integer, for the index tests.
    fn fkey(id: u128) -> sl_client_bevy::InventoryFolderKey {
        sl_client_bevy::InventoryFolderKey::from(sl_client_bevy::Uuid::from_u128(id))
    }

    /// A skeleton shaped like a real one: a root, system folders under it with
    /// names that only sort right case-insensitively, and a nested branch.
    fn skeleton() -> Vec<FolderInfo> {
        vec![
            folder(1, None, "My Inventory", FolderType::RootInventory),
            folder(2, Some(1), "objects", FolderType::Object),
            folder(3, Some(1), "Clothing", FolderType::Clothing),
            folder(4, Some(1), "Textures", FolderType::Texture),
            folder(5, Some(1), "animations", FolderType::Animation),
            folder(6, Some(3), "Shirts", FolderType::None),
            folder(7, Some(3), "boots", FolderType::None),
            folder(8, Some(6), "Blue", FolderType::None),
            folder(9, Some(6), "aqua", FolderType::None),
        ]
    }

    /// Every folder's child list, flattened to names, for comparing two models.
    fn index_shape(model: &InventoryModel) -> Vec<(Vec<String>, Vec<Vec<String>>)> {
        let names = |keys: &[sl_client_bevy::InventoryFolderKey]| -> Vec<String> {
            keys.iter()
                .map(|key| {
                    model
                        .folders
                        .get(key)
                        .map_or_else(String::new, |info| info.name.clone())
                })
                .collect()
        };
        let mut lists: Vec<Vec<String>> = (1..=9_u128)
            .map(|id| names(model.children_of(fkey(id))))
            .collect();
        lists.sort();
        vec![(names(&model.roots), lists)]
    }

    /// **The chunked skeleton merge indexes the same tree as one big merge.**
    ///
    /// The login skeleton lands a budgeted chunk per frame, so the index is
    /// now maintained per batch instead of rebuilt from scratch. If the
    /// incremental path disagreed with a whole-tree rebuild in *any* order,
    /// the tree a large inventory draws would depend on where the chunk
    /// boundaries happened to fall.
    #[test]
    fn a_chunked_merge_indexes_the_same_tree_as_one_shot() {
        let mut one_shot = InventoryModel::default();
        one_shot.merge_folders(&skeleton(), false);

        // Chunked — and with the children of a folder arriving before it, the
        // way a skeleton page may well be ordered.
        let mut chunked = InventoryModel::default();
        let mut batch = skeleton();
        batch.reverse();
        for chunk in batch.chunks(2) {
            chunked.merge_folders(chunk, false);
        }

        assert_eq!(index_shape(&chunked), index_shape(&one_shot));
        assert_eq!(
            index_shape(&one_shot),
            vec![(
                vec!["My Inventory".to_owned()],
                vec![
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                    vec![],
                    vec![
                        "animations".to_owned(),
                        "Clothing".to_owned(),
                        "objects".to_owned(),
                        "Textures".to_owned(),
                    ],
                    vec!["aqua".to_owned(), "Blue".to_owned()],
                    vec!["boots".to_owned(), "Shirts".to_owned()],
                ],
            )],
            "sibling lists are case-insensitively by name",
        );
    }

    /// **A re-merged folder moves between sibling lists, and never doubles.**
    ///
    /// A folder page re-merges folders the skeleton already carried, and a
    /// move re-merges one under a new parent. With the index maintained
    /// incrementally, the old list has to lose it.
    #[test]
    fn a_re_merged_folder_moves_and_does_not_double() {
        let mut model = InventoryModel::default();
        model.merge_folders(&skeleton(), false);

        // Re-merging the same batch changes nothing.
        model.merge_folders(&skeleton(), false);
        assert_eq!(model.children_of(fkey(3)).len(), 2);
        assert_eq!(model.roots.len(), 1);

        // "boots" moves from Clothing (3) to Objects (2).
        model.merge_folders(&[folder(7, Some(2), "boots", FolderType::None)], false);
        assert_eq!(
            index_shape(&model).first().map(|shape| shape.0.clone()),
            Some(vec!["My Inventory".to_owned()])
        );
        assert_eq!(model.children_of(fkey(2)), &[fkey(7)]);
        assert_eq!(model.children_of(fkey(3)), &[fkey(6)]);

        // A rename re-sorts it within its list.
        model.merge_folders(&[folder(9, Some(6), "zebra", FolderType::None)], false);
        assert_eq!(model.children_of(fkey(6)), &[fkey(8), fkey(9)]);
    }

    /// **A parent edge that would close a cycle never enters the index.**
    ///
    /// The upward walk is bounded, but the downward walks — the row emitters
    /// and, worse, the search marker that runs over the *whole* tree the
    /// moment a query is typed — are plain recursion. A cycle reachable from a
    /// root would be an unconditional stack overflow, so the index refuses the
    /// edge and lifts the folder to a root instead.
    #[test]
    fn a_cycle_closing_parent_is_refused() {
        let mut model = InventoryModel::default();
        model.merge_folders(&skeleton(), false);

        // "Clothing" (3) re-parented under its own grandchild "Blue" (8).
        model.merge_folders(&[folder(3, Some(8), "Clothing", FolderType::None)], false);
        assert!(
            !model.children_of(fkey(8)).contains(&fkey(3)),
            "the edge that would close the cycle is not in the index"
        );
        assert!(model.roots.contains(&fkey(3)), "it is lifted to a root");

        // A folder that names itself as its parent is the same refusal.
        model.merge_folders(&[folder(4, Some(4), "Textures", FolderType::None)], false);
        assert!(model.roots.contains(&fkey(4)));

        // Every walk still terminates, expanded and searched.
        for id in 1..=9_u128 {
            model.expanded.insert(fkey(id));
        }
        let rows = build(&model, InventoryTab::Everything, "", &HashSet::new());
        assert!(names(&rows).contains(&"Blue"));
        let rows = build(&model, InventoryTab::Everything, "blue", &HashSet::new());
        assert_eq!(names(&rows), vec!["Clothing", "Shirts", "Blue"]);
        // "My Inventory" keeps only what still hangs below it: the two lifted
        // branches are roots of their own now, and the walk visits each once.
        let mut subtree = model.subtree_folders(fkey(1));
        subtree.sort();
        let mut expected = vec![fkey(1), fkey(2), fkey(5)];
        expected.sort();
        assert_eq!(subtree, expected);
    }

    /// **A downward walk stops at the depth bound.**
    ///
    /// The refusal above keeps a cycle out of the index in the first place;
    /// this is the backstop behind it — the same bound the upward parent walk
    /// has always carried, so no walk is unbounded even on a tree no server
    /// would serve.
    #[test]
    fn a_downward_walk_stops_at_the_depth_bound() {
        let deeper_than_the_bound = super::MAX_FOLDER_DEPTH.saturating_add(6);
        let chain: Vec<FolderInfo> = (0..deeper_than_the_bound)
            .map(|level| {
                let id = u128::try_from(level).unwrap_or_default().saturating_add(1);
                folder(
                    id,
                    (level > 0).then(|| id.saturating_sub(1)),
                    &format!("level {level}"),
                    FolderType::None,
                )
            })
            .collect();
        let mut model = InventoryModel::default();
        model.merge_folders(&chain, false);
        for info in &chain {
            model.expanded.insert(info.folder_id);
        }

        let rows = build(&model, InventoryTab::Everything, "", &HashSet::new());
        assert_eq!(rows.len(), super::MAX_FOLDER_DEPTH);
        assert_eq!(
            model.subtree_folders(fkey(1)).len(),
            deeper_than_the_bound,
            "the breadth-first collector has no depth to bound — only repeats",
        );
    }
}

#[cfg(test)]
mod row_layout_tests {
    //! How a **live** tree row behaves as the panel around it narrows.
    //!
    //! The gallery's registry once swept a hand-made copy of this row rather
    //! than the live one — content-sized columns, a minimum height — which is
    //! why both halves of `viewer-inventory-permission-suffix-layout` — a row
    //! drifting left out of its own indentation, and a decoration flipping
    //! between two states — went unseen: nothing measured the parts
    //! [`super::spawn_row_parts`] actually spawns. The window specimen now
    //! dresses its rows through the live code, but at one width.
    //!
    //! These build that row directly, at the widths a user drags the inventory
    //! floater through.

    use super::{
        Permissions, ROW_HEIGHT, RevealEllipsis, RowDecorations, RowParts,
        SUFFIX_ABBREVIATION_HYSTERESIS, SUFFIX_ABBREVIATION_WIDTH, SuffixStyle, depth_indent,
        item_icon,
    };
    use crate::ui::{UiRoot, UiScaffoldSystems};
    use crate::virtual_list::amend_row_node;
    use bevy::prelude::*;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::InventoryType;
    use sl_viewer_testkit::{LayoutTest, TestError, border_box, settle, stability_violations};

    /// A name far too long for any of the widths swept below, so the label is
    /// always the part under pressure.
    const LONG_NAME: &str = "A ludicrously long inventory item name";

    /// The widths the inventory floater is dragged through, in logical pixels —
    /// from the panel's own width down to its minimum resizable width and a
    /// little past it.
    const WIDTHS: [f32; 6] = [340.0, 300.0, 280.0, 260.0, 240.0, 200.0];

    /// The room a name needs to be recognisable, in logical pixels — about
    /// thirteen characters at [`ROW_FONT_SIZE`]. What
    /// [`SUFFIX_ABBREVIATION_WIDTH`] is the boundary of.
    const MIN_LABEL_WIDTH: f32 = 100.0;

    /// How far above that boundary the threshold may sit, in logical pixels,
    /// before it is spelling rows short that had room for the words.
    const THRESHOLD_SLACK: f32 = 24.0;

    /// The **widest** decoration a row can carry: every owner permission
    /// withheld, which is the case the report was made against and the one the
    /// threshold is chosen for.
    fn locked() -> RowDecorations {
        RowDecorations {
            link: false,
            withheld: Permissions::COPY | Permissions::MODIFY | Permissions::TRANSFER,
            worn: false,
            market: None,
        }
    }

    /// The room the label is left in a `width` px panel whose decorations are
    /// spelled `style`, in logical pixels — the width of the clip the name is
    /// drawn inside, which is what the `…` cuts it down to.
    ///
    /// Depth 1: an item inside a folder, the ordinary case.
    fn label_room(width: f32, style: SuffixStyle) -> Result<f32, TestError> {
        let mut app = row_app(width, 1, LONG_NAME, &locked().text(style));
        let mut clips = app
            .world_mut()
            .query_filtered::<&ComputedNode, With<RevealEllipsis>>();
        let clip = clips
            .iter(app.world())
            .next()
            .ok_or("the fixture spawned no label clip")?;
        Ok(clip.size.x * clip.inverse_scale_factor)
    }

    /// Build a one-row app: a panel `width` logical px wide holding a single
    /// live tree row, at `depth`, bound to `name` and `suffix`.
    ///
    /// The row is spawned exactly as `populate_new_rows` spawns it (the same
    /// node amendment, the same parts) and bound the way `bind_rows` binds it,
    /// so what is measured here is what the window draws.
    fn row_app(width: f32, depth: usize, name: &str, suffix: &str) -> App {
        let mut app = LayoutTest::new().with_viewport(800, 600).build();
        let (name, suffix) = (name.to_owned(), suffix.to_owned());
        app.add_systems(
            Startup,
            (move |mut commands: Commands, root: Res<UiRoot>| {
                let panel = commands
                    .spawn((
                        Node {
                            width: Val::Px(width),
                            height: Val::Px(ROW_HEIGHT * 3.0),
                            ..default()
                        },
                        Name::new("panel"),
                        ChildOf(root.0),
                    ))
                    .id();
                let row = commands.spawn((Name::new("row"), ChildOf(panel))).id();
                super::amend_tree_row_node(&mut commands, row, super::ROW_FONT_SIZE);
                let parts = super::spawn_row_parts(&mut commands, row, super::ROW_FONT_SIZE);
                // What `bind_rows` writes into the parts, for one row.
                amend_row_node(&mut commands, parts.indent, move |node| {
                    node.width = Val::Px(depth_indent(depth));
                });
                commands
                    .entity(parts.icon)
                    .insert(Text::new(item_icon(InventoryType::Wearable).to_owned()));
                commands.entity(parts.label).insert(Text::new(name.clone()));
                commands
                    .entity(parts.suffix)
                    .insert(Text::new(suffix.clone()));
                commands.entity(row).insert(parts);
            })
            .after(UiScaffoldSystems::SpawnRoot),
        );
        settle(&mut app);
        app
    }

    /// The row's parts, read back out of the settled app.
    fn parts_of(app: &mut App) -> Result<RowParts, TestError> {
        let mut query = app.world_mut().query::<&RowParts>();
        let parts = query
            .iter(app.world())
            .next()
            .ok_or("the fixture spawned no row parts")?;
        Ok(RowParts { ..*parts })
    }

    /// One node's border box, in physical pixels.
    fn box_of(app: &App, entity: Entity) -> Result<Rect, TestError> {
        let node = app
            .world()
            .get::<ComputedNode>(entity)
            .ok_or("the node was never laid out")?;
        let transform = app
            .world()
            .get::<UiGlobalTransform>(entity)
            .ok_or("the node has no transform")?;
        Ok(border_box(node, transform))
    }

    /// **The indent is the tree's shape**, and it must survive the squeeze: a
    /// row at depth 3 keeps its 48 px of indentation at every width, rather
    /// than handing it back and sliding the whole row — arrow, icon and name —
    /// leftwards as the panel narrows.
    #[test]
    fn a_narrowing_panel_never_eats_a_row_s_indent() -> Result<(), TestError> {
        let depth = 3;
        for width in WIDTHS {
            let mut app = row_app(
                width,
                depth,
                LONG_NAME,
                &locked().text(SuffixStyle::Spelled),
            );
            let parts = parts_of(&mut app)?;
            let indent = box_of(&app, parts.indent)?;
            assert!(
                (indent.width() - depth_indent(depth)).abs() < 0.5,
                "at {width} px the indent laid out {} px wide, not the {} px depth 3 asks for — \
                 the row has drifted left out of its own indentation",
                indent.width(),
                depth_indent(depth),
            );
        }
        Ok(())
    }

    /// The decoration is not the part that gives way: it keeps its whole width
    /// and its single line at every width, so the name (which has an `…` to be
    /// cut off with) is what shortens.
    #[test]
    fn the_permission_decoration_is_never_squeezed() -> Result<(), TestError> {
        for width in WIDTHS {
            let mut app = row_app(width, 1, LONG_NAME, &locked().text(SuffixStyle::Spelled));
            let parts = parts_of(&mut app)?;
            let suffix = app
                .world()
                .get::<ComputedNode>(parts.suffix)
                .ok_or("the decoration was never laid out")?;
            assert!(
                suffix.content_size.x <= suffix.size.x + 0.5,
                "at {width} px the decoration was laid out {} px wide for {} px of text — \
                 squeezed, so it wraps inside a fixed-height row",
                suffix.size.x,
                suffix.content_size.x,
            );
            assert!(
                suffix.size.y <= ROW_HEIGHT,
                "at {width} px the decoration is {} px tall, more than the {ROW_HEIGHT} px row — \
                 it has wrapped onto a second line",
                suffix.size.y,
            );
        }
        Ok(())
    }

    /// **A settled row stays settled**, at every width the floater is dragged
    /// through — the harness's own stability check
    /// ([`sl_viewer_testkit::stability_violations`]), asked about the one tree
    /// the element sweep cannot see.
    ///
    /// The `…` marker's reveal is a feedback loop whenever more than one part of
    /// the row can shrink: revealing the marker takes width from the decoration
    /// as well as from the label's clip, so the clip loses less than the
    /// marker's width, the name reads as fitting again, and the marker hides.
    #[test]
    fn a_row_s_layout_does_not_flip_between_two_states() {
        for width in WIDTHS {
            let mut app = row_app(width, 2, LONG_NAME, &locked().text(SuffixStyle::Spelled));
            let violations = stability_violations(&mut app);
            assert!(violations.is_empty(), "at {width} px: {violations:#?}");
        }
    }

    /// **The threshold is where the words stop leaving a name.** Both sides of
    /// it are pinned against text the harness actually shapes, so the constant
    /// cannot drift away from the font it was measured against: at the
    /// threshold the spelled decoration still leaves the name its minimum, and
    /// it only just does — a threshold set far above the boundary would spell
    /// rows short that had room for the words.
    #[test]
    fn the_threshold_is_where_the_words_stop_leaving_a_name() -> Result<(), TestError> {
        let spelled = label_room(SUFFIX_ABBREVIATION_WIDTH, SuffixStyle::Spelled)?;
        assert!(
            spelled >= MIN_LABEL_WIDTH,
            "at the {SUFFIX_ABBREVIATION_WIDTH} px threshold the words leave the name {spelled}              px, less than the {MIN_LABEL_WIDTH} px that makes an item recognisable — the              threshold is too low",
        );
        assert!(
            spelled <= MIN_LABEL_WIDTH + THRESHOLD_SLACK,
            "at the {SUFFIX_ABBREVIATION_WIDTH} px threshold the words leave the name {spelled}              px, well past the {MIN_LABEL_WIDTH} px it needs — the threshold is too high, and              rows are being spelled short while the words would have fitted",
        );
        Ok(())
    }

    /// **What the initials buy.** Just under the threshold — where the words no
    /// longer leave a readable name — spelling the decoration short hands the
    /// name back most of a panel's worth of room.
    #[test]
    fn the_initials_hand_the_name_back_its_room() -> Result<(), TestError> {
        let width = SUFFIX_ABBREVIATION_WIDTH - 1.0;
        let spelled = label_room(width, SuffixStyle::Spelled)?;
        let abbreviated = label_room(width, SuffixStyle::Abbreviated)?;
        assert!(
            abbreviated >= spelled + 80.0,
            "at {width} px the initials left the name {abbreviated} px against the words'              {spelled} px — the abbreviation is not buying the room it exists to buy",
        );
        Ok(())
    }

    /// The panel-wide choice: initials below the threshold, words above it, and
    /// a band in between that a jittering drag cannot flip back and forth.
    #[test]
    fn the_panel_switches_spelling_at_the_threshold_and_stays_switched() {
        use super::{SuffixStyle::Abbreviated, SuffixStyle::Spelled, suffix_style_for};

        // Dragging narrower: the words give way at the threshold.
        assert_eq!(
            suffix_style_for(SUFFIX_ABBREVIATION_WIDTH, Spelled),
            Spelled
        );
        assert_eq!(
            suffix_style_for(SUFFIX_ABBREVIATION_WIDTH - 1.0, Spelled),
            Abbreviated
        );
        // Dragging wider again: not at the same width, but a band past it, so a
        // panel resting on the threshold does not respell on a jittered pixel.
        assert_eq!(
            suffix_style_for(SUFFIX_ABBREVIATION_WIDTH, Abbreviated),
            Abbreviated
        );
        assert_eq!(
            suffix_style_for(
                SUFFIX_ABBREVIATION_WIDTH + SUFFIX_ABBREVIATION_HYSTERESIS,
                Abbreviated
            ),
            Spelled
        );
    }
}
