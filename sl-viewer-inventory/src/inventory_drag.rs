//! **Inventory drag-and-drop** (`viewer-inventory-context-actions`): dragging a
//! row moves it between folders, and a drag that leaves the window's list gives
//! the item to an avatar (a people-list row, a name tag, or the avatar's body
//! in-world) or rezzes an object where it lands, matching the reference
//! viewer's drag behaviours (`llfolderview` / `llinventorybridge` /
//! `lltooldragdrop`).
//!
//! # The gesture
//!
//! A primary-button drag on a pooled row starts it (`bevy_picking`'s
//! [`PointerDragStart`], which fires only past the drag threshold — a plain
//! click never becomes a drag). A **ghost** — the row's icon and name —
//! follows the pointer, [`Pickable::IGNORE`] so it never occludes the drop
//! target under it. `Escape` cancels. On [`PointerDragEnd`] the drop resolves
//! by where the pointer is, in the reference's occlusion order:
//!
//! 1. **Over the inventory list** — the row under the pointer names the
//!    destination folder (an item row means its containing folder; the empty
//!    space below the rows means the agent root). A move within the own tree, a
//!    **copy** when the source is a Library row (that is how the Library is
//!    used), rejected into the Library or into a folder's own subtree.
//! 2. **Over an avatar in the UI** — a people-list row or the profile floater
//!    ([`AgentDropTarget`]): **give** the item / folder
//!    ([`Command::GiveInventory`]); onto **yourself**: wear it instead, exactly
//!    as the reference treats a self-drop.
//! 3. **Over other blocking UI** — the drag cancels (a floater is not a drop
//!    target).
//! 4. **Over the world** — the mesh-accurate avatar pick resolves a body, or
//!    a floating name tag, under the pointer (give / self-wear); otherwise an
//!    **object** item rezzes at
//!    the world point under the pointer ([`Command::RezObjectFromInventory`]),
//!    the reference's drag-rez.
//!
//! # Links
//!
//! Over the list a link is moved as **itself** — that is what reorganising
//! links means. Everywhere past the list (steps 2 and 4, and the contents /
//! notecard drops) a link acts for **what it points at**: a link to an object
//! rezzes or wears that object, a folder link gives that folder, and so on
//! (`resolve_drop_source`). This deliberately goes further than the
//! reference, whose tree drags a link as `DAD_LINK`, a type with no in-world
//! drop handler at all; sending the link's own id instead, as this path used
//! to, names an item the grid cannot rez and is silently ignored. A link whose
//! target is not in the mirror is refused with a [`LocalChatNotice`] rather
//! than dropped without a word.
//!
//! # While dragging over the list
//!
//! The pointer near the viewport's top / bottom edge **auto-scrolls** the
//! virtualized list, and lingering over a collapsed folder **auto-expands** it
//! (`crate::inventory::InventoryUiAction::ExpandFolder`) — the two affordances
//! that make a deep tree reachable mid-drag (the reference's `llfolderview`
//! does both). The destination folder's row is highlighted while it is the
//! target.

use bevy::picking::hover::HoverMap;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_flair::style::components::ClassList;
use sl_client_bevy::{
    ASSET_CODE_LINK, ASSET_CODE_LINK_FOLDER, AgentKey, AssetType, Command, InventoryFolderKey,
    InventoryKey, InventoryType, ItemInfo, ObjectKey, Permissions, RestoreItem, RezObjectParams,
    ScopedObjectId, SlCommand, SlIdentity, TransactionId, Uuid, Vector,
};
use sl_viewer_ui_core::skin::{DROP_TARGET_CLASS, set_state_class, text_role};
use sl_viewer_world_api::rlv_gate::RlvGate;

use crate::coords::bevy_to_sl_vec;
use crate::intents::LocalChatNotice;
use crate::intents::{DragPickActive, DragPickHit, DragWorldPick};
use crate::inventory::{
    InventoryModel, InventorySelection, InventoryUi, InventoryUiAction, InventoryView, RowKey,
    query_folder_page,
};
use crate::inventory_actions::{MenuTarget, WornAttachments, wear_commands};
use crate::skin_palette::SkinPalette;
use crate::ui::UiRoot;
use crate::ui_font::UiFont;
use crate::virtual_list::{VirtualList, VirtualRow};
use crate::world_api::ViewerCamera;
use crate::world_api::WorldPhase;
use crate::world_api::pointer_over_blocking_ui;

/// The tracing target of the drag-hover diagnostics: which stage of the chain
/// between "a drag is in flight" and "this object is outlined" the current frame
/// stops at. Off by default; turn it on with
/// `RUST_LOG=info,sl_viewer::drag_hover=debug`.
///
/// The chain crosses three tiers — the inventory panel starts the drag, the world
/// tier picks under the cursor, the build tier draws the outline — and each talks
/// to the next only through a resource, so an outline that never appears has half
/// a dozen equally plausible causes and nothing on screen distinguishes them. One
/// deduplicated line per stage change is what settles it in a single run.
pub const DRAG_HOVER_LOG_TARGET: &str = "sl_viewer::drag_hover";

/// The ghost's offset from the pointer, in logical pixels — clear of the hot
/// pixel so the pointer, not the ghost, decides the drop target.
const GHOST_OFFSET: Vec2 = Vec2::new(14.0, 10.0);

/// The ghost label's font size, in logical pixels.
const GHOST_FONT_SIZE: f32 = 13.0;

/// The drag ghost's label — the primary role.
const GHOST_COLOR: Color = SkinPalette::FALLBACK.text_primary;

/// The ghost's backdrop, so it reads over any scene.
const GHOST_BACKGROUND: Color = Color::srgba(0.10, 0.12, 0.16, 0.85);

/// How close to the viewport's top / bottom edge the pointer auto-scrolls, in
/// logical pixels.
const AUTO_SCROLL_EDGE: f32 = 28.0;

/// The auto-scroll speed at the edge, in logical pixels per second.
const AUTO_SCROLL_SPEED: f32 = 420.0;

/// How long the pointer must linger over a collapsed folder before it
/// auto-expands, in seconds (the reference's hover-expand delay).
const AUTO_EXPAND_SECS: f64 = 0.7;

/// An avatar-keyed UI drop target: dropping a dragged inventory row on a node
/// carrying this gives the item to that agent. The people list stamps its rows
/// with it, and the profile floater its root. A floating name tag is no UI
/// node: a drop on one reaches its avatar through the world pick.
#[derive(Component, Debug, Clone, Copy)]
pub struct AgentDropTarget(pub AgentKey);

/// A task-inventory drop target: dropping a dragged inventory item on a node
/// carrying this adds the item to the named object's contents (the Content tab /
/// Object Contents floater lists, `crate::edit_contents`). Kept updated by
/// `crate::edit_contents` with the surface's current target object, or `None`
/// when the surface shows nothing / the agent may not add to it.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct ContentsDropTarget {
    /// The object whose contents accept the drop (region-scoped id + grid-wide
    /// key), or `None` when adding is not currently allowed here.
    pub target: Option<(ScopedObjectId, ObjectKey)>,
}

/// The live drag, while one is in progress.
#[derive(Debug, Clone)]
struct ActiveDrag {
    /// The dragged rows, snapshotted at drag start (the whole selection when
    /// the drag began inside it), each with whether it sits in the read-only
    /// Library (a Library drop becomes a copy).
    sources: Vec<(MenuTarget, bool)>,
    /// The same rows as they act **outside** the list, links resolved to their
    /// targets ([`resolve_drop_source`]) — resolved once here rather than per
    /// frame, since the hover outline reads it every frame and a link costs a
    /// scan of the mirror.
    resolved: Vec<(MenuTarget, bool)>,
    /// The names of the dragged links whose targets resolved to nothing, for
    /// the refusal a drop outside the list posts.
    broken_links: Vec<String>,
    /// The ghost entity following the pointer.
    ghost: Entity,
    /// The destination folder currently hovered, if any.
    hover_folder: Option<InventoryFolderKey>,
    /// When [`hover_folder`](Self::hover_folder) last changed, in
    /// [`Time::elapsed_secs_f64`] terms — drives the auto-expand delay.
    hover_since: f64,
}

/// The drag state resource: `None` when no drag is in progress.
#[derive(Resource, Debug, Default)]
pub(crate) struct InventoryDragState {
    /// The in-progress drag.
    active: Option<ActiveDrag>,
}

// ---------------------------------------------------------------------------
// Pure drop arithmetic, tested in isolation.
// ---------------------------------------------------------------------------

/// What a drop onto a destination folder should do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FolderDrop {
    /// Move the item / folder into the destination.
    Move,
    /// Copy the item into the destination (a Library source).
    Copy,
    /// Nothing legal to do.
    Reject,
}

/// Classify a drop of a dragged row onto a destination folder.
///
/// - into the **Library** — rejected (it is read-only);
/// - a **Library** source — a copy (an item copies singly, a folder deep-
///   copies recursively);
/// - into the **same folder** it is already in — rejected (a no-op move);
/// - a folder into its **own subtree** — rejected (the server would orphan it);
/// - otherwise — a move.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "the five independent yes/no facts of a drop are exactly what the classification \
              consumes; a builder or enum wrapper around a pure five-flag truth table would \
              obscure the table the tests pin"
)]
pub(crate) const fn classify_folder_drop(
    source_is_folder: bool,
    source_from_library: bool,
    dest_in_library: bool,
    same_folder: bool,
    dest_in_source_subtree: bool,
) -> FolderDrop {
    if dest_in_library || same_folder {
        return FolderDrop::Reject;
    }
    if source_from_library {
        return FolderDrop::Copy;
    }
    if source_is_folder && dest_in_source_subtree {
        return FolderDrop::Reject;
    }
    FolderDrop::Move
}

/// The row index under a pointer `local_y` logical pixels below the viewport's
/// top, given the list scroll and row height. `None` for a degenerate row
/// height.
pub(crate) fn row_index_at(local_y: f32, scroll: f32, row_height: f32) -> Option<usize> {
    if row_height <= 0.0 {
        return None;
    }
    let offset = local_y + scroll;
    if !offset.is_finite() || offset < 0.0 {
        return None;
    }
    let index = (offset / row_height).floor().min(4_294_967_040.0);
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "guarded finite, non-negative and bounded, so the truncation is exact"
    )]
    let index = index as usize;
    Some(index)
}

/// The give command for a dropped row offered to `to`: an item or a whole
/// folder, `None` for a Library source (not ours to give).
pub(crate) fn give_command(
    source: &MenuTarget,
    from_library: bool,
    to: AgentKey,
) -> Option<Command> {
    if from_library {
        return None;
    }
    match source {
        MenuTarget::Item(item) => Some(Command::GiveInventory {
            to_agent_id: to,
            item_id: item.item_id,
            asset_type: item.asset_type,
            item_name: item.name.clone(),
            transaction_id: TransactionId::from(Uuid::new_v4()),
        }),
        MenuTarget::Folder(folder) => Some(Command::GiveInventoryFolder {
            to_agent_id: to,
            folder_id: folder.folder_id,
            folder_name: folder.name.clone(),
            transaction_id: TransactionId::from(Uuid::new_v4()),
        }),
    }
}

/// The rez command for an object item dropped at a world point: the reference's
/// drag-rez. `ray_start` is the camera; `ray_end` the struck point (region
/// coordinates). A no-copy item is **moved** to the world (`remove_item`), a
/// copyable one leaves the inventory copy behind — the reference's rule.
///
/// `rez_selected` asks the simulator to hand the new object back flagged
/// `FLAGS_CREATE_SELECTED`, which the build tools answer by selecting it — the
/// reference sets it exactly while a build tool is active
/// (`LLToolMgr::inEdit`).
pub(crate) fn rez_object_command(
    item: &ItemInfo,
    ray_start: Vector,
    ray_end: Vector,
    rez_selected: bool,
) -> Command {
    let copyable = item.permissions.owner.contains(Permissions::COPY);
    Command::RezObjectFromInventory {
        params: Box::new(RezObjectParams {
            group_id: None,
            from_task_id: None,
            bypass_raycast: true,
            ray_start,
            ray_end,
            ray_target_id: None,
            ray_end_is_intersection: true,
            rez_selected,
            remove_item: !copyable,
            item_flags: item.flags,
            group_mask: item.permissions.group,
            everyone_mask: item.permissions.everyone,
            next_owner_mask: item.permissions.next_owner,
            item: restore_item(item),
        }),
    }
}

/// An inventory item as a rez message carries it (`InventoryData` —
/// `LLViewerInventoryItem::packMessage`), for a drag-rez and for Restore to
/// Last Position alike.
pub(crate) fn restore_item(item: &ItemInfo) -> RestoreItem {
    // A rez carries the item's sale terms as they stand; an unoffered item
    // still has a price on record (`SaleInfo`), which the wire slot holds.
    RestoreItem {
        item_id: item.item_id,
        folder_id: item.folder_id,
        creator_id: item.creator_id,
        owner: item.owner,
        group: item.group,
        permissions: item.permissions,
        transaction_id: Uuid::new_v4(),
        asset_type: i8::try_from(item.asset_type.to_code()).unwrap_or(-1),
        inv_type: i8::try_from(item.inv_type.to_code()).unwrap_or(-1),
        flags: item.flags,
        sale_type: item.sale.sale_type,
        sale_price: Some(item.sale.price.clone()),
        name: item.name.clone(),
        description: item.description.clone(),
        creation_date: item.creation_date,
        crc: 0,
    }
}

/// What a dragged row acts as once the drop lands **outside** the inventory list,
/// with whether that row sits in the Library: a link resolves to its target (an
/// item link to the item, a folder link to the folder), anything else to itself.
///
/// The Library flag is the *target*'s — it is the target that gets rezzed,
/// given or copied, so it is the target's provenance that decides whether that
/// is allowed.
///
/// # Errors
///
/// The link's name, when its target is not in the mirror (deleted, or in a
/// folder not fetched yet), or is itself a link: the reference's
/// `getLinkedItem()` refuses a link to a link too, and there is no item there
/// to act on.
pub(crate) fn resolve_drop_source(
    source: &MenuTarget,
    from_library: bool,
    model: &InventoryModel,
) -> Result<(MenuTarget, bool), String> {
    let MenuTarget::Item(item) = source else {
        return Ok((source.clone(), from_library));
    };
    match item.asset_type {
        AssetType::Other(ASSET_CODE_LINK) => model
            .find_item(InventoryKey::from(item.asset_id))
            .filter(|target| !is_link(target))
            .map(|target| {
                (
                    MenuTarget::Item(target.clone()),
                    model.is_library(target.folder_id),
                )
            })
            .ok_or_else(|| item.name.clone()),
        AssetType::Other(ASSET_CODE_LINK_FOLDER) => model
            .folder_info(InventoryFolderKey::from(item.asset_id))
            .map(|folder| {
                (
                    MenuTarget::Folder(folder.clone()),
                    model.is_library(folder.folder_id),
                )
            })
            .ok_or_else(|| item.name.clone()),
        _other => Ok((source.clone(), from_library)),
    }
}

/// Whether an item is an inventory link, to an item or to a folder.
pub(crate) const fn is_link(item: &ItemInfo) -> bool {
    matches!(
        item.asset_type,
        AssetType::Other(ASSET_CODE_LINK | ASSET_CODE_LINK_FOLDER)
    )
}

/// The drag's sources as they act outside the list ([`resolve_drop_source`]),
/// and the names of the links among them that resolve to nothing.
fn resolve_drop_sources(
    sources: &[(MenuTarget, bool)],
    model: &InventoryModel,
) -> (Vec<(MenuTarget, bool)>, Vec<String>) {
    let mut resolved = Vec::with_capacity(sources.len());
    let mut broken = Vec::new();
    for (source, from_library) in sources {
        match resolve_drop_source(source, *from_library, model) {
            Ok(target) => resolved.push(target),
            Err(name) => broken.push(name),
        }
    }
    (resolved, broken)
}

/// The notice for a dropped link that points at nothing the viewer holds.
pub(crate) fn broken_link_notice(name: &str) -> String {
    format!(
        "Inventory: the link \u{201c}{name}\u{201d} points at an item that is not loaded or no \
         longer exists, so there is nothing to drop."
    )
}

/// Post one [`broken_link_notice`] per link a drop had to refuse.
fn report_broken_links(broken: &[String], notices: &mut MessageWriter<LocalChatNotice>) {
    for name in broken {
        notices.write(LocalChatNotice::new(broken_link_notice(name)));
    }
}

// ---------------------------------------------------------------------------
// Observers: drag start / end on the pooled rows.
// ---------------------------------------------------------------------------

/// What a drag start resolves the dragged rows from, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the row pool the press
/// landed on, the view and model the row resolves through, the selection a
/// multi-row drag carries, the UI root the ghost is parented under, and the
/// clock the drag is stamped with.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct DragStartFacts<'w, 's> {
    /// The pooled rows, for the one the press landed on.
    rows: Query<'w, 's, &'static VirtualRow>,
    /// The built rows, for what that row presents.
    view: Res<'w, InventoryView>,
    /// The inventory model the dragged keys resolve through.
    model: Res<'w, InventoryModel>,
    /// The selection a multi-row drag carries.
    selection: Res<'w, InventorySelection>,
    /// The UI root the drag ghost is parented under.
    root: Res<'w, UiRoot>,
    /// The clock the drag is stamped with.
    time: Res<'w, Time>,
}

/// The window and list geometry a live drag is tracked against, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the pointer's window, the
/// modifier keys, the viewport and list the auto-scroll reads, the pooled rows
/// the hover highlight paints, and the ghost node it moves.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct DragHover<'w, 's> {
    /// The window the pointer position is read from.
    windows: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
    /// The modifier keys (`Escape` cancels, `Ctrl` copies).
    keyboard: Res<'w, ButtonInput<KeyCode>>,
    /// The viewport's laid-out box, for the hit test and the auto-scroll edges.
    viewports: Query<'w, 's, (&'static ComputedNode, &'static UiGlobalTransform)>,
    /// The virtual list the auto-scroll drives.
    lists: Query<'w, 's, &'static mut VirtualList>,
    /// The pooled rows, whose class lists carry the drop highlight.
    rows: Query<
        'w,
        's,
        (
            &'static VirtualRow,
            &'static ChildOf,
            &'static mut ClassList,
        ),
    >,
    /// The ghost node the drag drags around.
    nodes: Query<'w, 's, &'static mut Node>,
}

/// The inventory window and its two models, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct DragModel<'w> {
    /// The window's handles, absent before it is built.
    ui: Option<Res<'w, InventoryUi>>,
    /// The built rows, for what is under the cursor.
    view: Res<'w, InventoryView>,
    /// The inventory model the hit row resolves through.
    model: Res<'w, InventoryModel>,
}

/// The dragging session's own state, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the window, the two models
/// the dropped keys resolve through, our own agent, and the worn set a
/// drag-to-wear updates.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct DragSession<'w> {
    /// The window's handles, absent before it is built.
    ui: Option<Res<'w, InventoryUi>>,
    /// The built rows, for the row a drop landed on.
    view: Res<'w, InventoryView>,
    /// The inventory model the dropped keys resolve through.
    model: Res<'w, InventoryModel>,
    /// Our own agent, the giver of anything handed over.
    identity: Res<'w, SlIdentity>,
    /// The attachments on our avatar: a worn one does not rez.
    worn: Res<'w, WornAttachments>,
}

/// The list geometry a drop is resolved against, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub(crate) struct DragGeometry<'w, 's> {
    /// Laid-out boxes, for the viewport hit test.
    viewports: Query<'w, 's, (&'static ComputedNode, &'static UiGlobalTransform)>,
    /// The virtual list, for the row under the pointer.
    lists: Query<'w, 's, &'static VirtualList>,
    /// The pooled rows, whose drop highlights are cleared.
    rows: Query<
        'w,
        's,
        (
            &'static VirtualRow,
            &'static ChildOf,
            &'static mut ClassList,
        ),
    >,
}

/// Everything a drop can land **on**, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the UI-occlusion guard (the
/// hover map, the pickables and their sizes, and the hierarchy walked up from a
/// hit), and the four kinds of drop target a drag can be released over.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub(crate) struct DropTargets<'w, 's> {
    /// What the pointer is over this frame.
    hover_map: Res<'w, HoverMap>,
    /// Which of those are pickable.
    pickables: Query<'w, 's, &'static Pickable>,
    /// Their sizes, for the hit test.
    node_sizes: Query<'w, 's, &'static ComputedNode>,
    /// Parent links, walked up from a hit node to its target.
    child_of: Query<'w, 's, &'static ChildOf>,
    /// An avatar row / profile: give the item to that resident.
    agent_targets: Query<'w, 's, &'static AgentDropTarget>,
    /// An object's Contents tab: copy the item into the prim.
    contents_targets: Query<'w, 's, &'static ContentsDropTarget>,
    /// A notecard's body: embed the item in it.
    notecard_targets: Query<'w, 's, &'static crate::intents::NotecardDropTarget>,
    /// A panel that takes one item of a type (the estate covenant's notecard).
    item_targets: Query<'w, 's, &'static crate::intents::ItemDropTarget>,
    /// A panel that takes several items and folders (the AO window's list).
    items_targets: Query<'w, 's, &'static crate::intents::ItemsDropTarget>,
}

/// What a drop into the **world** is resolved through, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the world camera, the latest
/// GPU pick, the modifier keys, and the scene identity plus object model the hit
/// prim is looked up in.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub(crate) struct WorldDrop<'w, 's> {
    /// The world camera the drop ray is cast from.
    camera: Query<'w, 's, (&'static Camera, &'static GlobalTransform), With<ViewerCamera>>,
    /// The latest GPU pick under the cursor.
    world_pick: Res<'w, DragWorldPick>,
    /// The modifier keys (`Ctrl` copies rather than moves).
    keyboard: Res<'w, ButtonInput<KeyCode>>,
    /// The scene identity of the hit prim.
    scene: Query<'w, 's, &'static crate::world_api::SceneObject>,
    /// The object model, for the permission check.
    objects: Res<'w, crate::world_api::ObjectState>,
    /// The build tools, whose being open makes a rez come back selected.
    edit: Option<Res<'w, crate::world_api::EditToolState>>,
    /// What RLV leaves of rezzing and giving.
    rlv: RlvGate<'w, 's>,
}

/// Everything a resolved drop raises, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct DragOutputs<'w, 's> {
    /// The window's own UI actions.
    actions: MessageWriter<'w, InventoryUiAction>,
    /// The wire.
    commands: MessageWriter<'w, SlCommand>,
    /// A prim's Contents changed.
    contents_mutations: MessageWriter<'w, crate::intents::ContentsMutated>,
    /// What despawns the drag ghost.
    commands_bevy: Commands<'w, 's>,
    /// An item embedded into an open notecard.
    add_embedded: MessageWriter<'w, crate::inventory::AddEmbeddedItem>,
    /// An item handed to a panel that takes one.
    item_drops: MessageWriter<'w, crate::intents::ItemDropped>,
    /// Items and folders handed to a panel that takes several.
    items_drops: MessageWriter<'w, crate::intents::ItemsDropped>,
    /// The local-chat line a refused drop explains itself with.
    notices: MessageWriter<'w, LocalChatNotice>,
    /// The deep copies waiting for their folders to exist.
    folder_copies: ResMut<'w, crate::inventory_actions::PendingFolderCopies>,
    /// A drop into or out of the Marketplace Listings, handed over.
    market_drops: MessageWriter<'w, crate::marketplace::MarketplaceDrop>,
}

/// The UI-occlusion guard, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): what the pointer is over,
/// which of those are pickable, and their laid-out sizes.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub(crate) struct PointerOcclusion<'w, 's> {
    /// What the pointer is over this frame.
    hover_map: Res<'w, HoverMap>,
    /// Which of those are pickable.
    pickables: Query<'w, 's, &'static Pickable>,
    /// Their laid-out sizes.
    node_sizes: Query<'w, 's, &'static ComputedNode>,
}

/// A primary-button drag began on a row: snapshot it, spawn the ghost, and —
/// for a folder row — revert the expand-toggle its press already fired (a drag
/// is not a click, but the press arrived first).
pub(crate) fn on_row_drag_start(
    drag: On<PointerDragStart>,
    facts: DragStartFacts,
    mut state: ResMut<InventoryDragState>,
    mut actions: MessageWriter<InventoryUiAction>,
    mut commands: Commands,
) {
    let DragStartFacts {
        rows,
        view,
        model,
        selection,
        root,
        time,
    } = facts;
    debug!(
        "inventory drag: start on {:?}, button {:?}, one already active: {}",
        drag.entity,
        drag.button,
        state.active.is_some()
    );
    if drag.button != PointerButton::Primary || state.active.is_some() {
        return;
    }
    let Ok(row) = rows.get(drag.entity) else {
        debug!("inventory drag: {:?} is not a row", drag.entity);
        return;
    };
    let Some(display) = row.index.and_then(|index| view.rows().get(index)) else {
        debug!(
            "inventory drag: the row shows nothing (index {:?})",
            row.index
        );
        return;
    };
    // Dragging a selected row drags the whole selection, in view order.
    let keys = if selection.contains(display.key()) && selection.count() > 1 {
        selection.keys_in_view_order(view.rows())
    } else {
        vec![display.key()]
    };
    let mut sources: Vec<(MenuTarget, bool)> = Vec::new();
    for key in keys {
        match key {
            RowKey::Folder(folder_key) => {
                if let Some(info) = model.folder_info(folder_key).cloned() {
                    sources.push((MenuTarget::Folder(info), model.is_library(folder_key)));
                }
            }
            RowKey::Item(item_key) => {
                if let Some(info) = model.find_item(item_key).cloned() {
                    let library = model.is_library(info.folder_id);
                    sources.push((MenuTarget::Item(info), library));
                }
            }
        }
    }
    if sources.is_empty() {
        let key = display.key();
        debug!("inventory drag: the model knows none of the dragged rows ({key:?})");
        return;
    }
    debug!("inventory drag: began with {} source(s)", sources.len());
    // The press that began this gesture already toggled the dragged folder
    // row; a drag is not a click, so put the expand state back.
    if let RowKey::Folder(key) = display.key() {
        actions.write(InventoryUiAction::ToggleFolder(key));
    }
    // Component-wise: whole-`Vec2` `+` is a `glam` operator the workspace
    // `arithmetic_side_effects` lint trips on.
    let pointer = drag.pointer.position;
    let at = Vec2::new(pointer.x + GHOST_OFFSET.x, pointer.y + GHOST_OFFSET.y);
    // A multi-row drag's ghost shows the count instead of one row's label.
    let (ghost_icon, ghost_label) = if sources.len() > 1 {
        (String::new(), format!("{} items", sources.len()))
    } else {
        (display.icon().to_owned(), display.name().to_owned())
    };
    let ghost = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(at.x),
                top: Val::Px(at.y),
                padding: UiRect::axes(Val::Px(6.0), Val::Px(2.0)),
                column_gap: Val::Px(4.0),
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(GHOST_BACKGROUND),
            GlobalZIndex(i32::MAX - 8),
            Pickable::IGNORE,
            Name::new("inventory-drag-ghost"),
            ChildOf(root.0),
        ))
        .with_child((
            Text::new(ghost_icon),
            UiFont::Sans.at(GHOST_FONT_SIZE),
            text_role(GHOST_COLOR),
            Pickable::IGNORE,
        ))
        .with_child((
            Text::new(ghost_label),
            UiFont::Sans.at(GHOST_FONT_SIZE),
            text_role(GHOST_COLOR),
            Pickable::IGNORE,
        ))
        .id();
    let (resolved, broken_links) = resolve_drop_sources(&sources, &model);
    state.active = Some(ActiveDrag {
        sources,
        resolved,
        broken_links,
        ghost,
        hover_folder: None,
        hover_since: time.elapsed_secs_f64(),
    });
}

/// The logical-pixel rectangle of the inventory viewport: `(top_left, size)`.
/// Component-wise f32 maths, per the workspace `arithmetic_side_effects`
/// convention on `glam` operators.
fn viewport_rect(computed: &ComputedNode, transform: &UiGlobalTransform) -> (Vec2, Vec2) {
    let scale = computed.inverse_scale_factor();
    let physical = computed.size();
    let size = Vec2::new(physical.x * scale, physical.y * scale);
    let centre = transform.translation;
    (
        Vec2::new(
            centre.x * scale - size.x / 2.0,
            centre.y * scale - size.y / 2.0,
        ),
        size,
    )
}

/// The destination folder a pointer over the list names: the folder row under
/// it, the containing folder of an item row, or the agent root over the empty
/// tail. `None` when the pointer is outside the viewport.
fn drop_folder_at(
    cursor: Vec2,
    rect: (Vec2, Vec2),
    list: &VirtualList,
    view: &InventoryView,
    model: &InventoryModel,
) -> Option<InventoryFolderKey> {
    let (top_left, size) = rect;
    if cursor.x < top_left.x
        || cursor.y < top_left.y
        || cursor.x > top_left.x + size.x
        || cursor.y > top_left.y + size.y
    {
        return None;
    }
    let index = row_index_at(cursor.y - top_left.y, list.scroll_offset(), list.row_height)?;
    match view
        .rows()
        .get(index)
        .map(crate::inventory::DisplayRow::key)
    {
        Some(RowKey::Folder(folder)) => Some(folder),
        Some(RowKey::Item(item)) => model.find_item(item).map(|info| info.folder_id),
        // The empty space below the last row: the agent root.
        None => model.agent_root(),
    }
}

/// Drive the in-progress drag each frame: move the ghost with the pointer,
/// highlight the hovered destination folder, auto-scroll at the list's edges,
/// auto-expand a collapsed folder lingered over, and cancel on `Escape`.
pub(crate) fn drive_inventory_drag(
    mut state: ResMut<InventoryDragState>,
    time: Res<Time>,
    hover: DragHover,
    inventory: DragModel,
    mut actions: MessageWriter<InventoryUiAction>,
    mut commands: Commands,
) {
    let DragHover {
        windows,
        keyboard,
        viewports,
        mut lists,
        mut rows,
        mut nodes,
    } = hover;
    let DragModel { ui, view, model } = inventory;
    let Some(ui) = ui else {
        return;
    };
    let Some(active) = state.active.as_mut() else {
        return;
    };
    if keyboard.just_pressed(KeyCode::Escape) {
        commands.entity(active.ghost).despawn();
        state.active = None;
        clear_row_highlights(ui.viewport(), &mut rows);
        return;
    }
    let Some(cursor) = windows.iter().next().and_then(Window::cursor_position) else {
        return;
    };
    // The ghost follows the pointer.
    if let Ok(mut node) = nodes.get_mut(active.ghost) {
        node.left = Val::Px(cursor.x + GHOST_OFFSET.x);
        node.top = Val::Px(cursor.y + GHOST_OFFSET.y);
    }
    // The hovered destination, viewport geometry permitting.
    let rect = viewports
        .get(ui.viewport())
        .ok()
        .map(|(computed, transform)| viewport_rect(computed, transform));
    let hovered = rect.and_then(|rect| {
        lists
            .get(ui.viewport())
            .ok()
            .and_then(|list| drop_folder_at(cursor, rect, list, &view, &model))
    });
    if hovered != active.hover_folder {
        active.hover_folder = hovered;
        active.hover_since = time.elapsed_secs_f64();
    } else if let Some(folder) = hovered
        && !model.is_expanded(folder)
        && time.elapsed_secs_f64() - active.hover_since >= AUTO_EXPAND_SECS
    {
        actions.write(InventoryUiAction::ExpandFolder(folder));
        // Restart the timer so a still-loading folder is not re-expanded every
        // frame.
        active.hover_since = time.elapsed_secs_f64();
    }
    // Auto-scroll at the edges while the pointer is over the list.
    if let Some((top_left, size)) = rect
        && cursor.x >= top_left.x
        && cursor.x <= top_left.x + size.x
        && let Ok(mut list) = lists.get_mut(ui.viewport())
    {
        let step = AUTO_SCROLL_SPEED * time.delta_secs();
        if cursor.y >= top_left.y && cursor.y <= top_left.y + AUTO_SCROLL_EDGE {
            list.scroll_by(-step);
        } else if cursor.y >= top_left.y + size.y - AUTO_SCROLL_EDGE
            && cursor.y <= top_left.y + size.y
        {
            list.scroll_by(step);
        }
    }
    // Paint the destination folder's row (if visible) and clear the rest.
    let target_index = active.hover_folder.and_then(|folder| {
        view.rows()
            .iter()
            .position(|row| row.key() == RowKey::Folder(folder))
    });
    for (row, child_of, mut classes) in &mut rows {
        if child_of.parent() != ui.viewport() {
            continue;
        }
        let wanted = row.index.is_some() && row.index == target_index;
        set_state_class(&mut classes, DROP_TARGET_CLASS, wanted);
    }
}

/// Reset every pooled row's drop highlight.
fn clear_row_highlights(
    viewport: Entity,
    rows: &mut Query<(&VirtualRow, &ChildOf, &mut ClassList)>,
) {
    for (_row, child_of, mut classes) in rows {
        if child_of.parent() == viewport {
            set_state_class(&mut classes, DROP_TARGET_CLASS, false);
        }
    }
}

/// The drag ended: resolve the drop in the reference's occlusion order (the
/// list, an avatar in the UI, blocking UI, the world) and issue the commands.
pub(crate) fn on_row_drag_end(
    drag: On<PointerDragEnd>,
    mut state: ResMut<InventoryDragState>,
    session: DragSession,
    geometry: DragGeometry,
    drop_targets: DropTargets,
    world: WorldDrop,
    outputs: DragOutputs,
) {
    let DragSession {
        ui,
        view,
        model,
        identity,
        worn,
    } = session;
    let DragGeometry {
        viewports,
        lists,
        mut rows,
    } = geometry;
    let DropTargets {
        hover_map,
        pickables,
        node_sizes,
        child_of,
        agent_targets,
        contents_targets,
        notecard_targets,
        item_targets,
        items_targets,
    } = drop_targets;
    let WorldDrop {
        camera,
        world_pick,
        keyboard,
        scene,
        objects,
        edit,
        rlv,
    } = world;
    let DragOutputs {
        mut actions,
        mut commands,
        mut contents_mutations,
        mut commands_bevy,
        mut add_embedded,
        mut item_drops,
        mut items_drops,
        mut notices,
        mut folder_copies,
        mut market_drops,
    } = outputs;
    let Some(ui) = ui else {
        return;
    };
    let Some(active) = state.active.take() else {
        return;
    };
    commands_bevy.entity(active.ghost).despawn();
    clear_row_highlights(ui.viewport(), &mut rows);
    let cursor = drag.pointer.position;

    // 1. Over the inventory list (and not occluded by another floater — the
    //    hover map only carries the viewport subtree when it is on top).
    let over_list = hover_map
        .values()
        .flat_map(|hits| hits.keys())
        .any(|hovered| {
            let mut node = *hovered;
            loop {
                if node == ui.viewport() {
                    return true;
                }
                match child_of.get(node) {
                    Ok(parent) => node = parent.parent(),
                    Err(_root) => return false,
                }
            }
        });
    debug!("inventory drop: released at {cursor:?}, over the inventory list: {over_list}");
    if over_list {
        let dest = viewports
            .get(ui.viewport())
            .ok()
            .map(|(computed, transform)| viewport_rect(computed, transform))
            .and_then(|rect| {
                lists
                    .get(ui.viewport())
                    .ok()
                    .and_then(|list| drop_folder_at(cursor, rect, list, &view, &model))
            });
        let sources: Vec<MenuTarget> = active
            .sources
            .iter()
            .map(|(source, _from_library)| source.clone())
            .collect();
        if let Some(dest) = dest
            && crate::marketplace::drop_involves_listings(&model, &sources, dest)
        {
            // Into or out of the Marketplace Listings: the marketplace's to
            // check, confirm and carry out.
            market_drops.write(crate::marketplace::MarketplaceDrop {
                sources,
                dest,
                copy: false,
                from_paste: false,
            });
        } else if let Some(dest) = dest {
            drop_into_folder(
                &active,
                dest,
                &model,
                identity.agent_id,
                &mut folder_copies,
                &mut actions,
                &mut commands,
            );
        }
        return;
    }

    // Past the list a link acts for its target (see the module docs). The
    // refusals for links that resolve to nothing are posted only by the
    // branches below that act, so a drop swallowed by other UI, or one with
    // nothing under it in the world, stays silent as it always has.
    let (sources, broken) = (&active.resolved, &active.broken_links);

    // 2. An avatar-keyed UI node under the pointer: a people row or the
    //    profile floater (whose root carries the target — the hovered node is
    //    one of its children, so walk up).
    let ui_agent = hover_map
        .values()
        .flat_map(|hits| hits.keys())
        .find_map(|hovered| agent_target_at(*hovered, &agent_targets, &child_of));
    if let Some(agent) = ui_agent {
        debug!("inventory drop: onto an avatar's UI node");
        report_broken_links(broken, &mut notices);
        drop_onto_agent(
            sources,
            agent,
            (&identity, &model),
            &mut commands,
            &rlv,
            &mut commands_bevy,
        );
        return;
    }

    // 2b. Over a contents list that accepts drops (the Build Content tab / the
    //     Object Contents floater): add each dragged item to that object's task
    //     inventory (the reference's drop-into-Contents). Folders and no-add
    //     targets are skipped; a Library source still works (the sim copies).
    let contents_object = hover_map
        .values()
        .flat_map(|hits| hits.keys())
        .find_map(|hovered| contents_target_at(*hovered, &contents_targets, &child_of));
    if let Some((scoped, object)) = contents_object {
        debug!("inventory drop: onto an object's contents list");
        report_broken_links(broken, &mut notices);
        let mut added = Vec::new();
        for (source, _from_library) in sources {
            if let MenuTarget::Item(item) = source
                && let Some(command) = crate::intents::contents_drop_command(item, scoped, object)
            {
                commands.write(SlCommand(command));
                added.push(crate::intents::PendingAdd {
                    item_id: item.item_id,
                    name: item.name.clone(),
                    icon: crate::inventory::item_icon(item.inv_type),
                });
            }
        }
        // Reconcile the prim's cached contents against the server so the added
        // item shows once the simulator confirms it — with a "…adding" phantom
        // row meanwhile (and not committed before the server confirms).
        if !added.is_empty() {
            contents_mutations.write(crate::intents::ContentsMutated {
                scoped,
                full: object,
                added,
            });
        }
        return;
    }

    // 2c. Over the notecard editor while it shows a modifiable notecard: add
    //     each dragged item to the notecard as an embedded item (the reference's
    //     drag-into-notecard). Folders are skipped; a Library source works (the
    //     notecard embeds a copy of the item).
    let over_editable_notecard = hover_map
        .values()
        .flat_map(|hits| hits.keys())
        .find_map(|hovered| notecard_target_at(*hovered, &notecard_targets, &child_of));
    if let Some(editor) = over_editable_notecard {
        debug!("inventory drop: into a notecard");
        report_broken_links(broken, &mut notices);
        for (source, _from_library) in sources {
            if let MenuTarget::Item(item) = source {
                add_embedded.write(crate::inventory::AddEmbeddedItem {
                    item: item.clone(),
                    editor,
                    at: Some(cursor),
                });
            }
        }
        return;
    }

    // 2d. Over a panel that takes one item of a type (the estate covenant's
    //     notecard): hand it the item when the drag is exactly one of those,
    //     and swallow anything else, as the reference's `ACCEPT_NO` does.
    let panel_target = hover_map
        .values()
        .flat_map(|hits| hits.keys())
        .find_map(|hovered| panel_target_at(*hovered, &item_targets, &items_targets, &child_of));
    if let Some((hovered, target, PanelTarget::Many(accepts))) = panel_target {
        let dragged: Vec<&ItemInfo> = sources
            .iter()
            .filter_map(|(source, _from_library)| match source {
                MenuTarget::Item(item) => Some(item),
                MenuTarget::Folder(_) => None,
            })
            .collect();
        let folders: Vec<InventoryFolderKey> = sources
            .iter()
            .filter_map(|(source, _from_library)| match source {
                MenuTarget::Folder(folder) => Some(folder.folder_id),
                MenuTarget::Item(_) => None,
            })
            .collect();
        if accepts.accepts_drag(&dragged, folders.len()) {
            debug!("inventory drop: onto a panel that takes several");
            report_broken_links(broken, &mut notices);
            items_drops.write(crate::intents::ItemsDropped {
                target,
                hovered,
                items: dragged.into_iter().cloned().collect(),
                folders,
            });
        } else {
            debug!("inventory drop: refused by the panel under the pointer");
        }
        return;
    }
    if let Some((_hovered, target, PanelTarget::One(accepts))) = panel_target {
        let dragged: Vec<&ItemInfo> = sources
            .iter()
            .filter_map(|(source, _from_library)| match source {
                MenuTarget::Item(item) => Some(item),
                MenuTarget::Folder(_) => None,
            })
            .collect();
        let folders = sources.len() != dragged.len();
        match accepts.accepts_drag(&dragged).filter(|_item| !folders) {
            Some(item) => {
                debug!("inventory drop: onto a panel that takes it");
                report_broken_links(broken, &mut notices);
                item_drops.write(crate::intents::ItemDropped {
                    target,
                    item: item.clone(),
                });
            }
            None => debug!("inventory drop: refused by the panel under the pointer"),
        }
        return;
    }

    // 3. Any other blocking UI swallows the drop.
    if pointer_over_blocking_ui(&hover_map, &pickables, &node_sizes) {
        debug!("inventory drop: swallowed by the UI under the pointer");
        return;
    }

    // 4. The world: an avatar body first, then a rez point for an object item.
    // The world resolution is the latest GPU ID-buffer pick kept fresh during
    // the drag by the world tier's drag pick driver (a drop happens with the cursor at
    // rest, so the ≤ ~70 ms staleness is invisible).
    let Ok((_camera, camera_transform)) = camera.single() else {
        return;
    };
    let Some(world_hit) = world_pick.hit else {
        debug!("inventory drop: nothing of the world is under the pointer");
        return;
    };
    report_broken_links(broken, &mut notices);
    if let DragPickHit::Avatar(agent) = world_hit {
        drop_onto_agent(
            sources,
            agent,
            (&identity, &model),
            &mut commands,
            &rlv,
            &mut commands_bevy,
        );
        return;
    }
    let (face_entity, world_point) = match world_hit {
        DragPickHit::Avatar(_agent) => return,
        DragPickHit::Object {
            entity,
            world_point,
        } => (Some(entity), world_point),
        DragPickHit::Ground { world_point } => (None, world_point),
    };
    {
        let start = bevy_to_sl_vec(camera_transform.translation());
        let end = bevy_to_sl_vec(world_point);
        // The in-world object the pick struck, resolved to its task-inventory
        // target when the agent may add to it (modify, or "allow anyone to add
        // inventory") — the reference's drop-into-contents (`dad3dUpdateInventory`).
        let ctrl =
            keyboard.pressed(KeyCode::ControlLeft) || keyboard.pressed(KeyCode::ControlRight);
        let contents_target = face_entity
            .and_then(|entity| hit_scene_object(entity, &scene, &child_of))
            .filter(|scoped| {
                objects.agent_can_modify(scoped) || objects.agent_allows_inventory_drop(scoped)
            })
            .and_then(|scoped| objects.full_key(&scoped).map(|full| (scoped, full)));
        let mut added = Vec::new();
        for (source, from_library) in sources {
            let MenuTarget::Item(item) = source else {
                continue;
            };
            // An **object** item dropped on the ground rezzes; onto an object it
            // rezzes unless Ctrl is held (then it drops into contents, like the
            // reference). Every other type drops straight into an object's
            // contents when the target accepts it.
            let is_object = matches!(
                item.inv_type,
                InventoryType::Object | InventoryType::Attachment
            );
            let drop_into_contents = contents_target.is_some() && (!is_object || ctrl);
            if let Some((scoped, full)) = contents_target
                && drop_into_contents
                && let Some(command) = crate::intents::contents_drop_command(item, scoped, full)
            {
                commands.write(SlCommand(command));
                added.push(crate::intents::PendingAdd {
                    item_id: item.item_id,
                    name: item.name.clone(),
                    icon: crate::inventory::item_icon(item.inv_type),
                });
            } else if is_object && !from_library && !worn.items.contains(&item.item_id) {
                // A worn attachment does not rez: the reference refuses the
                // drop (`isWearingAttachment` → `ACCEPT_NO`) rather than pull
                // the object off the avatar into the world. Nor does anything
                // while RLV forbids placing in the world (`@rez`, `@interact`:
                // `dad3dRezObjectOnLand` / `OnObject`).
                if !rlv.allows(|rlv| rlv.can_rez_in_world()) {
                    info!("inventory drop: RLV forbids rezzing {}", item.item_id);
                    continue;
                }
                let rez_selected = edit.as_ref().is_some_and(|edit| edit.active);
                debug!(
                    "inventory drop: rezzing {} from {start:?} to {end:?}, onto {face_entity:?}",
                    item.item_id
                );
                commands.write(SlCommand(rez_object_command(
                    item,
                    start.clone(),
                    end.clone(),
                    rez_selected,
                )));
                query_folder_page(item.folder_id, &mut commands);
            }
        }
        if !added.is_empty()
            && let Some((scoped, full)) = contents_target
        {
            contents_mutations.write(crate::intents::ContentsMutated {
                scoped,
                full,
                added,
            });
        }
    }
}

/// Issue the commands for a drop onto a destination folder in the list —
/// every dragged row is applied independently (a rejected row is skipped,
/// the rest land).
fn drop_into_folder(
    active: &ActiveDrag,
    dest: InventoryFolderKey,
    model: &InventoryModel,
    own_agent: Option<AgentKey>,
    folder_copies: &mut crate::inventory_actions::PendingFolderCopies,
    actions: &mut MessageWriter<InventoryUiAction>,
    commands: &mut MessageWriter<SlCommand>,
) {
    let mut any_landed = false;
    for (source, from_library) in &active.sources {
        let (source_is_folder, same_folder, dest_in_subtree) = match source {
            MenuTarget::Folder(folder) => (
                true,
                folder.parent_id == Some(dest) || folder.folder_id == dest,
                model.is_within(dest, folder.folder_id),
            ),
            MenuTarget::Item(item) => (false, item.folder_id == dest, false),
        };
        // Nothing moves into or out of a locked folder (`LockAOFolders`:
        // the reference's `changeItemParent` / `changeCategoryParent` and
        // its folder bridge's drop refuse both).
        let source_folder = match source {
            MenuTarget::Folder(folder) => folder.folder_id,
            MenuTarget::Item(item) => item.folder_id,
        };
        let decision = if model.is_locked(dest) || model.is_locked(source_folder) {
            FolderDrop::Reject
        } else {
            classify_folder_drop(
                source_is_folder,
                *from_library,
                model.is_library(dest),
                same_folder,
                dest_in_subtree,
            )
        };
        match (decision, source) {
            (FolderDrop::Move, MenuTarget::Item(item)) => {
                commands.write(SlCommand(Command::MoveInventoryItem {
                    item_id: item.item_id,
                    folder_id: dest,
                    new_name: String::new(),
                }));
                query_folder_page(item.folder_id, commands);
                query_folder_page(dest, commands);
            }
            (FolderDrop::Move, MenuTarget::Folder(folder)) => {
                commands.write(SlCommand(Command::MoveInventoryFolder {
                    folder_id: folder.folder_id,
                    parent_id: dest,
                }));
                commands.write(SlCommand(Command::QueryInventoryFolders));
            }
            (FolderDrop::Copy, MenuTarget::Item(item)) => {
                let owner = match item.owner {
                    sl_client_bevy::OwnerKey::Agent(agent) => agent,
                    _other => own_agent.unwrap_or_else(|| AgentKey::from(Uuid::nil())),
                };
                commands.write(SlCommand(Command::CopyInventoryItem {
                    old_agent_id: owner,
                    old_item_id: item.item_id,
                    new_folder_id: dest,
                    new_name: String::new(),
                }));
            }
            (FolderDrop::Copy, MenuTarget::Folder(folder)) => {
                // A dragged Library folder deep-copies into the drop target.
                commands.write(SlCommand(crate::inventory_actions::begin_deep_copy(
                    folder.folder_id,
                    &folder.name,
                    dest,
                    own_agent,
                    folder_copies,
                )));
                commands.write(SlCommand(Command::QueryInventoryFolders));
                query_folder_page(dest, commands);
            }
            _rejected => continue,
        }
        any_landed = true;
    }
    // Show where it landed.
    if any_landed {
        actions.write(InventoryUiAction::ExpandFolder(dest));
    }
}

/// The agent a hovered UI node drops onto, if any: the node's own (or its
/// nearest ancestor's) [`AgentDropTarget`]. The ancestor walk is what lets a
/// container stamp its **root** — the profile floater does — while the pointer
/// hovers one of its children.
fn agent_target_at(
    hovered: Entity,
    agent_targets: &Query<&AgentDropTarget>,
    child_of: &Query<&ChildOf>,
) -> Option<AgentKey> {
    let mut node = hovered;
    loop {
        if let Ok(target) = agent_targets.get(node) {
            return Some(target.0);
        }
        match child_of.get(node) {
            Ok(parent) => node = parent.parent(),
            Err(_root) => return None,
        }
    }
}

/// The in-world object a picked face-mesh `entity` belongs to: walk up its
/// parents to the nearest [`SceneObject`] and return its scoped id. `None` for a
/// hit that is not part of a tracked scene object (terrain, a gizmo, …).
fn hit_scene_object(
    entity: Entity,
    scene: &Query<&crate::world_api::SceneObject>,
    child_of: &Query<&ChildOf>,
) -> Option<ScopedObjectId> {
    let mut node = entity;
    loop {
        if let Ok(object) = scene.get(node) {
            return Some(object.scoped_id);
        }
        match child_of.get(node) {
            Ok(parent) => node = parent.parent(),
            Err(_root) => return None,
        }
    }
}

/// The task-inventory object a hovered UI node drops into, if any: the node's own
/// (or nearest ancestor's) [`ContentsDropTarget`] whose object is set (adding is
/// currently allowed). The ancestor walk lets a pooled list row resolve to its
/// viewport's target.
fn contents_target_at(
    hovered: Entity,
    contents_targets: &Query<&ContentsDropTarget>,
    child_of: &Query<&ChildOf>,
) -> Option<(ScopedObjectId, ObjectKey)> {
    let mut node = hovered;
    loop {
        if let Ok(target) = contents_targets.get(node)
            && let Some(resolved) = target.target
        {
            return Some(resolved);
        }
        match child_of.get(node) {
            Ok(parent) => node = parent.parent(),
            Err(_root) => return None,
        }
    }
}

/// **Which** notecard editor a hovered UI node belongs to, when that editor
/// accepts a dropped item — the node's own or nearest-ancestor
/// [`crate::intents::NotecardDropTarget`] with `editable` set. The
/// ancestor walk lets the floater stamp its root while a child is hovered.
///
/// The entity, not a yes/no: notecard editors open **per notecard**, so the
/// drop has to name the window the pointer was actually over.
fn notecard_target_at(
    hovered: Entity,
    notecard_targets: &Query<&crate::intents::NotecardDropTarget>,
    child_of: &Query<&ChildOf>,
) -> Option<Entity> {
    let mut node = hovered;
    loop {
        if let Ok(target) = notecard_targets.get(node) {
            return target.editable.then_some(node);
        }
        match child_of.get(node) {
            Ok(parent) => node = parent.parent(),
            Err(_root) => return None,
        }
    }
}

/// What a panel drop target takes.
#[derive(Debug, Clone, Copy)]
enum PanelTarget {
    /// One item of a type.
    One(crate::intents::ItemDropTarget),
    /// Several items and folders.
    Many(crate::intents::ItemsDropTarget),
}

/// The node under `hovered` (itself or its nearest ancestor) that takes
/// dropped items ([`crate::intents::ItemDropTarget`] or
/// [`crate::intents::ItemsDropTarget`]), with `hovered` and what it takes.
fn panel_target_at(
    hovered: Entity,
    item_targets: &Query<&crate::intents::ItemDropTarget>,
    items_targets: &Query<&crate::intents::ItemsDropTarget>,
    child_of: &Query<&ChildOf>,
) -> Option<(Entity, Entity, PanelTarget)> {
    let mut node = hovered;
    loop {
        if let Ok(target) = item_targets.get(node) {
            return Some((hovered, node, PanelTarget::One(*target)));
        }
        if let Ok(target) = items_targets.get(node) {
            return Some((hovered, node, PanelTarget::Many(*target)));
        }
        match child_of.get(node) {
            Ok(parent) => node = parent.parent(),
            Err(_root) => return None,
        }
    }
}

/// Issue the commands for a drop onto an avatar: wear it on **yourself**
/// (object → attach, wearable → wear), give it to anyone else. `sources` are
/// the drag's rows as they act outside the list, links already resolved.
///
/// A give is asked of RLV (`@share`) once for the whole drop, as the reference
/// asks `LLGiveInventory` once per drop.
fn drop_onto_agent(
    sources: &[(MenuTarget, bool)],
    agent: AgentKey,
    (identity, model): (&SlIdentity, &InventoryModel),
    commands: &mut MessageWriter<SlCommand>,
    rlv: &RlvGate,
    world: &mut Commands,
) {
    if identity.agent_id != Some(agent) && !rlv.check_give_to(agent, world) {
        return;
    }
    for (source, from_library) in sources {
        if identity.agent_id == Some(agent) {
            if let MenuTarget::Item(item) = source
                && !from_library
            {
                for command in wear_commands(item, identity.agent_id, model.worn_wearables(), false)
                {
                    commands.write(SlCommand(command));
                }
                // Keep the COF authoritative for a drag-wear too. An
                // attachment is linked when its object arrives
                // (`AttachmentCofSync`), not on the request.
                if crate::inventory_actions::is_attachment_item(item) {
                    continue;
                }
                let replaced =
                    crate::inventory_actions::replaced_by_wear(model.worn_wearables(), item);
                let batch = crate::inventory_actions::cof_wear_link_commands(
                    model.cof_key(),
                    &crate::inventory_actions::cof_links_with_slots(model),
                    item,
                    &replaced,
                );
                if !batch.is_empty() {
                    for command in batch {
                        commands.write(SlCommand(command));
                    }
                    if let Some(cof) = model.cof_key() {
                        query_folder_page(cof, commands);
                    }
                }
            }
            continue;
        }
        if let Some(give) = give_command(source, *from_library, agent) {
            commands.write(SlCommand(give));
        }
    }
}

/// The plugin wiring inventory drag-and-drop into the viewer. The row
/// observers themselves are installed by [`crate::inventory`]'s row pool.
#[derive(Debug, Clone, Copy, Default)]
pub struct InventoryDragPlugin;

impl Plugin for InventoryDragPlugin {
    /// Register the drag state and the per-frame drive systems.
    ///
    /// The world half of a drop — keeping a GPU pick alive under the cursor and
    /// folding the answer into [`DragWorldPick`] — runs in the world tier, in
    /// `sl-viewer-world-view`'s `gpu_pick`, because the picker is up there and
    /// this crate must stay below it. `publish_drag_pick_active` is what asks
    /// for it, and [`WorldPhase::DragPickResolved`] is what the readers here
    /// order themselves against.
    fn build(&self, app: &mut App) {
        app.init_resource::<InventoryDragState>()
            // The broken-link refusal a drop posts; idempotent with the chat
            // overlay's own registration, which renders it.
            .add_message::<LocalChatNotice>()
            // The one-item drop a panel takes; idempotent with the taking
            // panel's own registration, which reads it.
            .add_message::<crate::intents::ItemDropped>()
            .add_message::<crate::intents::ItemsDropped>()
            // Idempotent with the world tier's own init: whichever half of the
            // conversation is present alone still finds its side of it.
            .init_resource::<DragPickActive>()
            .init_resource::<DragWorldPick>()
            .add_systems(
                Update,
                (drive_inventory_drag, publish_drag_pick_active)
                    .chain()
                    .before(WorldPhase::DragPickResolved),
            )
            .add_systems(
                Update,
                drive_drag_object_hover.after(WorldPhase::DragPickResolved),
            )
            .add_message::<crate::marketplace::MarketplaceDrop>();
    }
}

/// Mirror "a drag is in flight" into [`DragPickActive`], which the world tier's
/// drag pick driver watches. Unconditional (not folded into
/// [`drive_inventory_drag`], which returns early with no panel or no drag) so
/// the flag also *clears* when a drag ends.
fn publish_drag_pick_active(state: Res<InventoryDragState>, mut active: ResMut<DragPickActive>) {
    let running = state.active.is_some();
    if active.active != running {
        active.active = running;
    }
}

/// While an inventory drag is active, outline the in-world object under the
/// cursor when it would accept the drop — green if you may edit it, **red** if it
/// is foreign but has "allow anyone to add inventory" set (the reference's
/// `highlightObjectAndFamily` during a drag). Publishes the target to
/// [`DragHoverHighlight`], which [`crate::edit_selection`] renders; clears it when
/// no valid target is under the cursor or no drag is in progress.
fn drive_drag_object_hover(
    state: Res<InventoryDragState>,
    world: WorldDrop,
    child_of: Query<&ChildOf>,
    occlusion: PointerOcclusion,
    mut hover_out: ResMut<crate::intents::DragHoverHighlight>,
    mut last_stage: Local<Option<&'static str>>,
) {
    let WorldDrop {
        camera: _camera,
        world_pick,
        keyboard,
        scene,
        objects,
        edit: _edit,
        rlv: _rlv,
    } = world;
    let PointerOcclusion {
        hover_map,
        pickables,
        node_sizes,
    } = occlusion;
    // Where this frame's answer comes from, for [`DRAG_HOVER_LOG_TARGET`]: every
    // bail names itself, so a missing outline is one log line rather than a
    // guess between the drag, the modifier rule, the pick and the draw.
    let mut stage = "outlining the object under the cursor";
    let want = 'decide: {
        let Some(active) = state.active.as_ref() else {
            stage = "no drag in flight";
            break 'decide None;
        };
        // Over a floater / the list itself, the list-drop path owns the drop — no
        // world outline.
        if pointer_over_blocking_ui(&hover_map, &pickables, &node_sizes) {
            stage = "pointer is over blocking UI; the list-drop path owns this drop";
            break 'decide None;
        }
        // Would the current drag drop into an object's contents? Non-object items
        // always do; an object item only with Ctrl held (else it rezzes).
        let ctrl =
            keyboard.pressed(KeyCode::ControlLeft) || keyboard.pressed(KeyCode::ControlRight);
        // Outside the list a link drops as its target, so that is what decides.
        let drops_into_contents = active.resolved.iter().any(|(source, _library)| {
            matches!(source, MenuTarget::Item(item)
                if !matches!(item.inv_type, InventoryType::Object | InventoryType::Attachment)
                    || ctrl)
        });
        if !drops_into_contents {
            stage = "this drag does not drop into contents (an object item needs Ctrl)";
            break 'decide None;
        }
        // The latest resolved GPU pick under the cursor (kept fresh by the world
        // tier's drag pick driver); only an object face can be an outline
        // target.
        let Some(DragPickHit::Object { entity, .. }) = world_pick.hit else {
            stage = match world_pick.hit {
                None => "no drag pick has resolved under the cursor yet",
                Some(DragPickHit::Avatar(_)) => "the cursor is over an avatar",
                Some(DragPickHit::Ground { .. }) => "the cursor is over ground or water",
                Some(DragPickHit::Object { .. }) => unreachable!("matched above"),
            };
            break 'decide None;
        };
        let Some((root, scoped)) = resolve_hover_entity(entity, &scene, &child_of, &objects) else {
            stage = "the object under the cursor accepts no drop (not modifiable, no add flag)";
            break 'decide None;
        };
        Some(crate::intents::DragHover {
            root,
            // Foreign (red) when you cannot modify it — you may only drop via its
            // "allow anyone to add inventory" flag.
            foreign: !objects.agent_can_modify(&scoped),
        })
    };
    if *last_stage != Some(stage) {
        *last_stage = Some(stage);
        debug!(target: DRAG_HOVER_LOG_TARGET, "drag hover: {stage}");
    }
    let changed = match (hover_out.hover, want) {
        (None, None) => false,
        (Some(a), Some(b)) => a.root != b.root || a.foreign != b.foreign,
        _differs => true,
    };
    if changed {
        hover_out.hover = want;
    }
}

/// Resolve a picked face-mesh `entity` to its object's **root render entity** and
/// scoped id when the object accepts an inventory drop (you may modify it, or it
/// allows anyone to add inventory). `None` for terrain, a foreign no-drop object,
/// or an untracked hit.
fn resolve_hover_entity(
    entity: Entity,
    scene: &Query<&crate::world_api::SceneObject>,
    child_of: &Query<&ChildOf>,
    objects: &crate::world_api::ObjectState,
) -> Option<(Entity, ScopedObjectId)> {
    let mut node = entity;
    loop {
        if let Ok(object) = scene.get(node) {
            let scoped = object.scoped_id;
            return (objects.agent_can_modify(&scoped)
                || objects.agent_allows_inventory_drop(&scoped))
            .then_some((node, scoped));
        }
        match child_of.get(node) {
            Ok(parent) => node = parent.parent(),
            Err(_root) => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AgentDropTarget, FolderDrop, agent_target_at, broken_link_notice, classify_folder_drop,
        give_command, resolve_drop_source, resolve_drop_sources, rez_object_command, row_index_at,
    };
    use crate::inventory::InventoryModel;
    use crate::inventory_actions::MenuTarget;
    use bevy::ecs::system::SystemState;
    use bevy::prelude::{ChildOf, Query, World};
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{
        ASSET_CODE_LINK, ASSET_CODE_LINK_FOLDER, AgentKey, AssetType, Command, FolderInfo,
        FolderState, FolderType, InventoryFolderKey, InventoryKey, InventoryType, ItemInfo,
        Permissions, Permissions5, Uuid, Vector,
    };

    /// A minimal item with the given owner permission mask.
    fn item(owner_mask: u32) -> ItemInfo {
        ItemInfo {
            item_id: InventoryKey::from(Uuid::from_u128(0x10)),
            folder_id: InventoryFolderKey::from(Uuid::from_u128(0xF0)),
            name: "Box".to_owned(),
            description: String::new(),
            asset_id: Uuid::from_u128(0xA0),
            asset_type: AssetType::Object,
            inv_type: InventoryType::Object,
            flags: 0,
            sale: sl_client_bevy::SaleInfo::default(),
            creation_date: 0,
            owner: sl_client_bevy::OwnerKey::Agent(AgentKey::from(Uuid::from_u128(1))),
            last_owner_id: Uuid::nil(),
            creator_id: AgentKey::from(Uuid::from_u128(1)),
            group: None,
            permissions: Permissions5 {
                base: Permissions::from_bits(owner_mask),
                owner: Permissions::from_bits(owner_mask),
                group: Permissions::empty(),
                everyone: Permissions::empty(),
                next_owner: Permissions::empty(),
            },
        }
    }

    /// A one-item panel takes exactly one item of its type, and only while
    /// enabled: two items, another type, or a disabled panel are refused.
    #[test]
    fn an_item_target_takes_one_item_of_its_type() {
        let mut notecard = item(0);
        notecard.inv_type = InventoryType::Notecard;
        let object = item(0);
        let target = crate::intents::ItemDropTarget {
            accepts: InventoryType::Notecard,
            enabled: true,
        };
        assert_eq!(target.accepts_drag(&[&notecard]), Some(&notecard));
        assert_eq!(target.accepts_drag(&[&object]), None);
        assert_eq!(target.accepts_drag(&[&notecard, &notecard]), None);
        assert_eq!(target.accepts_drag(&[]), None);
        let disabled = crate::intents::ItemDropTarget {
            enabled: false,
            ..target
        };
        assert_eq!(disabled.accepts_drag(&[&notecard]), None);
    }

    /// A many-item target takes several items of its types and, when it says
    /// so, folders; one item it does not take refuses the whole drag.
    #[test]
    fn an_items_target_takes_several_of_its_types() {
        let mut animation = item(0);
        animation.inv_type = InventoryType::Animation;
        let object = item(0);
        let target = crate::intents::ItemsDropTarget {
            accepts: &[InventoryType::Animation, InventoryType::Notecard],
            folders: true,
            enabled: true,
        };
        assert!(target.accepts_drag(&[&animation, &animation], 0));
        assert!(target.accepts_drag(&[], 1));
        assert!(!target.accepts_drag(&[&animation, &object], 0));
        assert!(!target.accepts_drag(&[], 0));
        let no_folders = crate::intents::ItemsDropTarget {
            folders: false,
            ..target
        };
        assert!(!no_folders.accepts_drag(&[&animation], 1));
        let disabled = crate::intents::ItemsDropTarget {
            enabled: false,
            ..target
        };
        assert!(!disabled.accepts_drag(&[&animation], 0));
    }

    /// Nothing moves into or out of the locked `#AO` folder.
    #[test]
    fn the_locked_folder_and_its_subtree_are_locked() {
        let mut model = InventoryModel::default();
        model.merge_folders(
            &[
                folder(1, None, "My Inventory"),
                folder(2, Some(1), "#AO"),
                folder(3, Some(2), "Default"),
            ],
            false,
        );
        let root = InventoryFolderKey::from(Uuid::from_u128(1));
        let ao = InventoryFolderKey::from(Uuid::from_u128(2));
        let set = InventoryFolderKey::from(Uuid::from_u128(3));
        assert!(!model.is_locked(set));
        model.set_ao_folder(Some((ao, true)));
        assert!(model.is_locked(set));
        assert!(model.is_locked(ao));
        assert!(!model.is_locked(root));
        model.set_ao_folder(Some((ao, false)));
        assert!(!model.is_locked(set));
        // The wearable favorites' folder locks beside it.
        model.set_favorites_folder(Some((set, true)));
        assert!(model.is_locked(set));
        assert!(!model.is_locked(ao));
    }

    /// Own rows move; Library items copy; illegal destinations reject.
    #[test]
    fn drop_classification_covers_the_rules() {
        // An own item into another folder: move.
        assert_eq!(
            classify_folder_drop(false, false, false, false, false),
            FolderDrop::Move
        );
        // Into the Library: rejected.
        assert_eq!(
            classify_folder_drop(false, false, true, false, false),
            FolderDrop::Reject
        );
        // Into the folder it is already in: rejected (no-op).
        assert_eq!(
            classify_folder_drop(false, false, false, true, false),
            FolderDrop::Reject
        );
        // A Library item into the own tree: copy.
        assert_eq!(
            classify_folder_drop(false, true, false, false, false),
            FolderDrop::Copy
        );
        // A Library folder: a recursive deep copy.
        assert_eq!(
            classify_folder_drop(true, true, false, false, false),
            FolderDrop::Copy
        );
        // A folder into its own subtree: rejected.
        assert_eq!(
            classify_folder_drop(true, false, false, false, true),
            FolderDrop::Reject
        );
        // A folder elsewhere: move.
        assert_eq!(
            classify_folder_drop(true, false, false, false, false),
            FolderDrop::Move
        );
    }

    /// The pointer→row arithmetic honours the scroll offset and row height.
    #[test]
    fn row_hit_test_maps_scroll_and_height() {
        // 22 px rows, no scroll: y=0 is row 0, y=43.9 is row 1.
        assert_eq!(row_index_at(0.0, 0.0, 22.0), Some(0));
        assert_eq!(row_index_at(43.9, 0.0, 22.0), Some(1));
        // Scrolled 44 px: the top row on screen is row 2.
        assert_eq!(row_index_at(0.0, 44.0, 22.0), Some(2));
        // Degenerate height: no hit.
        assert_eq!(row_index_at(10.0, 0.0, 0.0), None);
    }

    /// A give carries the item's identity; a Library source gives nothing.
    #[test]
    fn give_wraps_the_item_and_refuses_library_sources() {
        let to = AgentKey::from(Uuid::from_u128(0x99));
        let source = MenuTarget::Item(item(0));
        assert!(matches!(
            give_command(&source, false, to),
            Some(Command::GiveInventory {
                to_agent_id,
                item_id,
                asset_type: AssetType::Object,
                ..
            }) if to_agent_id == to && item_id == InventoryKey::from(Uuid::from_u128(0x10))
        ));
        assert!(give_command(&source, true, to).is_none());

        let folder = MenuTarget::Folder(FolderInfo {
            folder_id: InventoryFolderKey::from(Uuid::from_u128(0x50)),
            parent_id: None,
            name: "Stuff".to_owned(),
            folder_type: FolderType::None,
            version: 1,
            state: FolderState::Unknown,
        });
        assert!(matches!(
            give_command(&folder, false, to),
            Some(Command::GiveInventoryFolder { folder_id, .. })
                if folder_id == InventoryFolderKey::from(Uuid::from_u128(0x50))
        ));
    }

    /// A vector literal for the ray fixtures.
    const fn vec3(x: f32, y: f32, z: f32) -> Vector {
        Vector { x, y, z }
    }

    /// The drag-rez keeps a copyable item and moves a no-copy one, and carries
    /// the ray placement.
    #[test]
    fn rez_respects_the_copy_permission() {
        let rezzed = rez_object_command(
            &item(Permissions::COPY.bits()),
            vec3(1.0, 2.0, 3.0),
            vec3(4.0, 5.0, 6.0),
            false,
        );
        assert!(matches!(
            &rezzed,
            Command::RezObjectFromInventory { params }
                if !params.remove_item
                    && !params.rez_selected
                    && params.bypass_raycast
                    && params.ray_end_is_intersection
                    && params.ray_end == vec3(4.0, 5.0, 6.0)
        ));
        let moved = rez_object_command(&item(0), vec3(1.0, 2.0, 3.0), vec3(4.0, 5.0, 6.0), true);
        assert!(matches!(
            &moved,
            Command::RezObjectFromInventory { params } if params.remove_item && params.rez_selected
        ));
    }

    /// The UI drop-target lookup finds a target on the hovered node itself, on
    /// an ancestor (the profile floater stamps its **root** while a child is
    /// hovered — `viewer-inventory-give-via-profile`), and yields nothing on an
    /// untargeted tree.
    #[test]
    fn agent_drop_target_resolves_through_ancestors() {
        let mut world = World::new();
        let floater_agent = AgentKey::from(Uuid::from_u128(0xAA));
        // A floater root carrying the target, with a nested child.
        let root = world.spawn(AgentDropTarget(floater_agent)).id();
        let middle = world.spawn(ChildOf(root)).id();
        let leaf = world.spawn(ChildOf(middle)).id();
        // An unrelated node with no target anywhere above it.
        let bare_parent = world.spawn(()).id();
        let bare = world.spawn(ChildOf(bare_parent)).id();
        let mut queries =
            SystemState::<(Query<&AgentDropTarget>, Query<&ChildOf>)>::new(&mut world);
        // `SystemState::get` is fallible and `expect` is denied workspace-wide,
        // so an unbuildable query set fails the assertion below instead.
        let queries = queries.get(&world).ok();
        assert!(queries.is_some(), "the test queries must build");
        let Some((agent_targets, child_of)) = queries else {
            return;
        };
        assert_eq!(
            agent_target_at(root, &agent_targets, &child_of),
            Some(floater_agent)
        );
        assert_eq!(
            agent_target_at(leaf, &agent_targets, &child_of),
            Some(floater_agent)
        );
        assert_eq!(agent_target_at(bare, &agent_targets, &child_of), None);
    }

    /// A loaded folder of the agent's tree (or the Library's).
    fn folder(id: u128, parent: Option<u128>, name: &str) -> FolderInfo {
        FolderInfo {
            folder_id: InventoryFolderKey::from(Uuid::from_u128(id)),
            parent_id: parent.map(|parent| InventoryFolderKey::from(Uuid::from_u128(parent))),
            name: name.to_owned(),
            folder_type: FolderType::None,
            version: 1,
            state: FolderState::Loaded { version: 1 },
        }
    }

    /// A link row named `name`, of the given link asset code, pointing at
    /// `target` (an item id or a folder id), filed in folder `0xF1`.
    fn link(id: u128, name: &str, code: i32, target: u128) -> ItemInfo {
        let mut link = item(Permissions::COPY.bits());
        link.item_id = InventoryKey::from(Uuid::from_u128(id));
        link.folder_id = InventoryFolderKey::from(Uuid::from_u128(0xF1));
        link.name = name.to_owned();
        link.asset_id = Uuid::from_u128(target);
        link.asset_type = AssetType::Other(code);
        // A link carries its target's inventory type, which is exactly why the
        // old object gate let it through to a rez naming the link.
        link.inv_type = InventoryType::Object;
        link
    }

    /// An agent tree holding the object `Box` (`0x10`, in `0xF0`) and a
    /// `Links` folder (`0xF1`), plus a Library folder (`0xB0`) holding the
    /// object `Crate` (`0x20`).
    fn model_with_links(links: &[ItemInfo]) -> InventoryModel {
        let mut model = InventoryModel::default();
        model.merge_folders(
            &[
                folder(0xE0, None, "My Inventory"),
                folder(0xF0, Some(0xE0), "Objects"),
                folder(0xF1, Some(0xE0), "Links"),
            ],
            false,
        );
        model.merge_folders(&[folder(0xB0, None, "Library")], true);
        model.set_items(
            InventoryFolderKey::from(Uuid::from_u128(0xF0)),
            &[item(Permissions::COPY.bits())],
        );
        let mut library_item = item(Permissions::COPY.bits());
        library_item.item_id = InventoryKey::from(Uuid::from_u128(0x20));
        library_item.folder_id = InventoryFolderKey::from(Uuid::from_u128(0xB0));
        library_item.name = "Crate".to_owned();
        model.set_items(
            InventoryFolderKey::from(Uuid::from_u128(0xB0)),
            &[library_item],
        );
        model.set_items(InventoryFolderKey::from(Uuid::from_u128(0xF1)), links);
        model
    }

    /// **A link dropped outside the list acts for its target**: an item link
    /// becomes the item it points at — so a rez names the object, not the link
    /// the grid silently ignored — and a folder link becomes that folder.
    #[test]
    fn a_link_resolves_to_what_it_points_at() {
        let item_link = link(0x30, "Box link", ASSET_CODE_LINK, 0x10);
        let folder_link = link(0x31, "Objects link", ASSET_CODE_LINK_FOLDER, 0xF0);
        let model = model_with_links(&[item_link.clone(), folder_link.clone()]);

        let box_id = InventoryKey::from(Uuid::from_u128(0x10));
        let resolved = resolve_drop_source(&MenuTarget::Item(item_link), false, &model);
        assert!(
            matches!(&resolved, Ok((MenuTarget::Item(target), false)) if target.item_id == box_id),
            "an item link must resolve to its item, got {resolved:?}"
        );
        let Ok((MenuTarget::Item(target), _from_library)) = resolved else {
            return;
        };
        let object_code = i8::try_from(AssetType::Object.to_code()).ok();
        let rezzed = rez_object_command(&target, vec3(0.0, 0.0, 0.0), vec3(1.0, 1.0, 1.0), false);
        assert!(
            matches!(
                &rezzed,
                Command::RezObjectFromInventory { params }
                    if params.item.item_id == box_id
                        && Some(params.item.asset_type) == object_code
            ),
            "the rez must name the object, not the link: {rezzed:?}"
        );

        let objects = InventoryFolderKey::from(Uuid::from_u128(0xF0));
        let resolved = resolve_drop_source(&MenuTarget::Item(folder_link), false, &model);
        assert!(
            matches!(&resolved, Ok((MenuTarget::Folder(target), false))
                if target.folder_id == objects),
            "a folder link must resolve to its folder, got {resolved:?}"
        );
    }

    /// Anything that is not a link — an item or a folder — acts as itself, and
    /// keeps the Library flag it was dragged with.
    #[test]
    fn a_non_link_resolves_to_itself() {
        let model = model_with_links(&[]);
        let plain = item(Permissions::COPY.bits());
        let resolved = resolve_drop_source(&MenuTarget::Item(plain.clone()), true, &model);
        assert!(
            matches!(&resolved, Ok((MenuTarget::Item(same), true)) if *same == plain),
            "an item must resolve to itself, got {resolved:?}"
        );
        let resolved = resolve_drop_source(
            &MenuTarget::Folder(folder(0xF0, Some(0xE0), "Objects")),
            false,
            &model,
        );
        assert!(matches!(resolved, Ok((MenuTarget::Folder(_), false))));
    }

    /// The Library flag a resolved link carries is its **target**'s: a link in
    /// the own tree to a Library object is not ours to rez.
    #[test]
    fn a_resolved_link_takes_its_targets_library_flag() {
        let library_link = link(0x32, "Crate link", ASSET_CODE_LINK, 0x20);
        let model = model_with_links(std::slice::from_ref(&library_link));
        let resolved = resolve_drop_source(&MenuTarget::Item(library_link), false, &model);
        assert!(
            matches!(resolved, Ok((MenuTarget::Item(_), true))),
            "got {resolved:?}"
        );
    }

    /// **A link that points at nothing is refused, by name** — a missing target,
    /// a missing folder, and a link to a link (which the reference's
    /// `getLinkedItem()` refuses too) — and the resolved list keeps the rest.
    #[test]
    fn a_broken_link_is_refused_by_name() {
        let good = link(0x30, "Box link", ASSET_CODE_LINK, 0x10);
        let dangling = link(0x33, "Gone link", ASSET_CODE_LINK, 0xDEAD);
        let dangling_folder = link(0x34, "Gone folder link", ASSET_CODE_LINK_FOLDER, 0xDEAD);
        let chained = link(0x35, "Link to link", ASSET_CODE_LINK, 0x30);
        let model = model_with_links(&[
            good.clone(),
            dangling.clone(),
            dangling_folder.clone(),
            chained.clone(),
        ]);
        let sources = [good, dangling, dangling_folder, chained]
            .into_iter()
            .map(|link| (MenuTarget::Item(link), false))
            .collect::<Vec<_>>();
        let (resolved, broken) = resolve_drop_sources(&sources, &model);
        assert_eq!(resolved.len(), 1);
        assert_eq!(
            broken,
            vec![
                "Gone link".to_owned(),
                "Gone folder link".to_owned(),
                "Link to link".to_owned(),
            ]
        );
        assert!(broken_link_notice("Gone link").contains("\u{201c}Gone link\u{201d}"));
    }
}
