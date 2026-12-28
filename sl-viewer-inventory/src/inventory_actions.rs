//! The **inventory context menu** and its actions
//! (`viewer-inventory-context-actions`): the right-click menu on an inventory
//! row — rename, cut / copy / paste / paste-as-link, delete / purge / empty
//! trash, create (folder / script / notecard / gesture), wear / add / take off,
//! attach / detach, landmark teleport, gesture activate / deactivate — plus the
//! rename dialog and the inventory clipboard the menu drives.
//!
//! # One menu per row kind, entries gated like the reference
//!
//! The reference viewer builds every inventory context menu from **one** shared
//! `menu_inventory.xml`; each bridge type (`LL*Bridge::buildContextMenu`) then
//! shows / hides / disables the entries that apply to it. This module mirrors
//! that: one `INVENTORY_ITEM_MENU` whose type-specific entries carry
//! `visible_when` conditions (`is-landmark`, `is-object`, …) and one
//! `INVENTORY_FOLDER_MENU` likewise — so a landmark shows Teleport, an object
//! shows Wear / Detach, the Trash shows Empty Trash, exactly as the reference
//! decides per bridge. Entries whose feature this viewer does not have yet are
//! declared in their reference order but gated on
//! [`UNIMPLEMENTED`] — visible, greyed, and
//! one deliberate edit away from going live (the same pattern as the avatar
//! pies).
//!
//! # The Library is read-only
//!
//! `InventoryModel` flags the shared Library subtree; every mutating capability
//! condition (`can-rename`, `can-cut`, `can-delete`, `can-paste`, …) is simply
//! never pushed for a Library row, so the whole mutation surface reads greyed
//! there. Copying **out** of the Library is allowed (that is what it is for).
//!
//! # Dispatch
//!
//! The widget ([`crate::menu`]) emits a [`UiAction`] tagged
//! `INVENTORY_MENU_ELEMENT`; `handle_inventory_menu_actions` routes it. The
//! acted-on row is snapshotted into `InventoryMenuTarget` when the menu opens
//! (action strings are `&'static` and cannot carry a key — the same out-of-band
//! shape as `crate::avatar_menu::AvatarMenuTarget`). Mutations go through the
//! session commands, whose cache applies them optimistically; the affected
//! folder pages are re-queried immediately after, so the tree reflects the
//! change without waiting for a server round-trip.
//!
//! Reference (Firestorm, read-only): `menu_inventory.xml` (the entry set),
//! `llinventorybridge.cpp` (`buildContextMenu` per bridge, the per-type
//! show / hide / disable), `llinventoryfunctions.cpp` (the operations).

use bevy::input_focus::InputFocus;
use bevy::prelude::*;
use sl_client_bevy::{
    ASSET_CODE_LINK, AgentKey, AssetKey, AssetType, AssetUpdateLocation, AttachmentMode,
    AttachmentPoint, CAP_UPDATE_SETTINGS_AGENT_INVENTORY, CAP_UPDATE_SETTINGS_TASK_INVENTORY,
    Command, DetachOrder, FolderInfo, FolderState, FolderType, GestureActivation,
    InventoryFolderKey, InventoryItemOrFolderKey, InventoryKey, InventoryType, ItemInfo,
    NewInventoryItem, NewInventoryLink, Permissions, RezAttachment, ScopedObjectId, ScriptLanguage,
    SettingsKind, SlCapabilities, SlCommand, SlEvent, SlIdentity, SlSessionEvent, TransactionId,
    UpdatableAssetType, Uuid, VisualParams, Wearable, WearableType,
};
use std::collections::{HashMap, HashSet};

use crate::intents::StartConference;
use crate::intents::{ConversationKey, OpenConversation};
use crate::intents::{ItemCreationFinished, PendingItemCreations, new_wearable_command};
use crate::intents::{PendingSettingsCreations, SettingsItemCreated};
use crate::inventory::{
    InlineRename, InventoryModel, InventorySelection, InventoryUi, InventoryView, MAX_FOLDER_DEPTH,
    RowKey, query_folder_page,
};
use crate::menu::UNIMPLEMENTED;
use crate::menu::{MenuCommand, MenuDef, MenuItemDef, OpenContextMenu};
use crate::ui::focus_within;
use crate::ui_element::UiAction;
use crate::virtual_list::VirtualRow;
use crate::world_api::InputContext;
use crate::world_api::rlv_gate::RlvGate;

/// The `element` the inventory context menus attribute their [`UiAction`]s to.
pub(crate) const INVENTORY_MENU_ELEMENT: &str = "inventory-menu";

// ---------------------------------------------------------------------------
// The condition vocabulary. Visibility keys select the per-type entries (the
// reference's per-bridge show/hide); capability keys enable the mutations (the
// reference's on_enable). All are computed at open time from the model.
// ---------------------------------------------------------------------------

/// The row is shown on a flat membership tab (Worn / Recent) — offers "Show in
/// Main view", the jump back to the item's real place in the folder tree.
pub(crate) const CAN_SHOW_IN_MAIN: &str = "can-show-in-main";

/// The target is a landmark — shows the Teleport / map block.
pub(crate) const IS_LANDMARK: &str = "is-landmark";

/// The target is a gesture — shows Play / Activate / Deactivate.
pub(crate) const IS_GESTURE: &str = "is-gesture";

/// The target is an object / attachment — shows Wear / Add / Detach.
pub(crate) const IS_OBJECT: &str = "is-object";

/// The target is a body wearable (clothing **or** body part) — shows Wear.
pub(crate) const IS_WEARABLE: &str = "is-wearable";

/// The target is a GLTF (PBR) material asset — shows the material editor's Edit.
pub(crate) const IS_MATERIAL: &str = "is-material";

/// The target is a clothing **layer** (not a body part) — shows Add / Take Off,
/// which a body part cannot do (an avatar always wears exactly one of each
/// part).
pub(crate) const IS_CLOTHING: &str = "is-clothing";

/// The target is a calling card — shows the IM / teleport-offer block.
pub(crate) const IS_CALLING_CARD: &str = "is-calling-card";

/// The target is a sound — shows Play.
pub(crate) const IS_SOUND: &str = "is-sound";

/// The target is an animation — shows Play Inworld / Play Locally.
pub(crate) const IS_ANIMATION: &str = "is-animation";

/// The target is a texture / snapshot — shows Save As.
pub(crate) const IS_TEXTURE: &str = "is-texture";

/// The target is an environment-settings item — shows the Apply entries.
pub(crate) const IS_SETTINGS: &str = "is-settings";

/// The target row sits inside the Trash — Purge / Restore replace Delete.
pub(crate) const IN_TRASH: &str = "in-trash";

/// The target row is not in the Trash — Delete is offered.
pub(crate) const NOT_IN_TRASH: &str = "not-in-trash";

/// The target folder **is** the Trash — offers Empty Trash.
pub(crate) const IS_TRASH_FOLDER: &str = "is-trash-folder";

/// The target folder **is** Lost And Found — offers Empty Lost And Found.
pub(crate) const IS_LOST_FOUND_FOLDER: &str = "is-lost-found-folder";

/// The target folder **is** the animation overrider's `#AO` — offers Cleanup
/// broken Links.
pub(crate) const IS_AO_FOLDER: &str = "is-ao-folder";

/// Remove the links under `folder` whose animation is gone: the folder
/// menu's Cleanup broken Links on the `#AO` folder, which the animation
/// overrider (`sl-viewer-ao`) answers, knowing which targets it asked the
/// grid for in vain.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct CleanupBrokenLinks {
    /// The folder.
    pub folder: InventoryFolderKey,
}

/// The target can be renamed (own inventory, and for a folder a plain user
/// folder rather than a system one).
pub(crate) const CAN_RENAME: &str = "can-rename";

/// The target can be cut (moved on the next paste).
pub(crate) const CAN_CUT: &str = "can-cut";

/// The target can be copied (the item grants copy, or it is a Library item —
/// copying out of the Library is what the Library is for).
pub(crate) const CAN_COPY: &str = "can-copy";

/// The clipboard holds an entry and the paste destination is writable.
pub(crate) const CAN_PASTE: &str = "can-paste";

/// As [`CAN_PASTE`], for Paste As Link.
pub(crate) const CAN_PASTE_LINK: &str = "can-paste-link";

/// The target can be deleted (moved to the Trash).
pub(crate) const CAN_DELETE: &str = "can-delete";

/// The target can be shared (given to another avatar via the picker): own
/// inventory, and for an item one the owner may transfer.
pub(crate) const CAN_SHARE: &str = "can-share";

/// The target item's type has an Open preview in this viewer.
pub(crate) const CAN_OPEN: &str = "can-open";

/// The target item's asset id may be copied (full owner permissions — the
/// reference's `canCopyAssetID` gate, sans the creator-override).
pub(crate) const CAN_COPY_UUID: &str = "can-copy-uuid";

/// The target item may be made the **autoresponse item**
/// ([`crate::world_api::SETTING_AUTORESPONSE_ITEM`]) — it must be copyable and
/// transferable, since the autoresponse gives it away again and again (the
/// reference's preferences drop target accepts copy+transfer items only).
pub(crate) const CAN_AUTORESPOND_WITH: &str = "can-autorespond-with";

/// New-item entries (New Folder / Script / Notecard / Gesture) apply — the
/// target folder is writable.
pub(crate) const CAN_CREATE: &str = "can-create";

/// The **grid** can hold a settings asset at all, so the New Sky / New Water /
/// New Day Cycle entries may be pressed — [`SettingsInventorySupport`]. Orthogonal
/// to `CAN_CREATE`, which is about the folder rather than the region.
pub const CAN_CREATE_SETTINGS: &str = "can-create-settings";

/// The target object may be put back in-world where it was last rezzed —
/// Restore to Last Position (the reference offers it for an object that is not
/// worn, not in the Trash, not a link and not in the Library).
pub(crate) const CAN_RESTORE_TO_WORLD: &str = "can-restore-to-world";

/// The target wearable / attachment is currently worn — enables Take Off /
/// Detach.
pub(crate) const WORN: &str = "worn";

/// The target wearable / attachment is worn and may come off — enables Take Off
/// / Detach. Held beside [`WORN`] and withdrawn where an RLV lock holds the
/// item on (`enable_detach`, `RlvWearableLocks::canRemove`).
pub(crate) const REMOVABLE: &str = "removable";

/// The target wearable / attachment is not currently worn — enables Wear / Add.
pub(crate) const NOT_WORN: &str = "not-worn";

/// The target is a worn attachment whose object is in the scene and handles
/// touch — enables Touch, the reference's `enable_attachment_touch` (the worn
/// object found through its `AttachItemID`, and its `FLAGS_HANDLE_TOUCH` set).
/// Withheld on a multi-selection, as the reference disables Touch on every row
/// but the first.
pub(crate) const ATTACHMENT_TOUCHABLE: &str = "attachment-touchable";

/// The target gesture is active this session — enables Deactivate.
pub(crate) const GESTURE_ACTIVE: &str = "gesture-active";

/// The target gesture is not active — enables Activate.
pub(crate) const GESTURE_INACTIVE: &str = "gesture-inactive";

/// The target folder's (loaded) subtree holds something wearable — a body
/// wearable or an attachable object — enabling Add To Current Outfit.
pub(crate) const FOLDER_HAS_WEARABLES: &str = "folder-has-wearables";

/// The target folder's (loaded) subtree holds something currently worn —
/// enabling Remove From Current Outfit.
pub(crate) const FOLDER_HAS_WORN: &str = "folder-has-worn";

/// The target folder's (loaded) subtree holds calling cards — showing Start
/// Conference Chat, the reference's `Inventory.BeginIMSession` on a folder
/// ("everyone" in it).
pub(crate) const FOLDER_HAS_CALLING_CARDS: &str = "folder-has-calling-cards";

// ---------------------------------------------------------------------------
// The menus. Reference order (menu_inventory.xml); Firestorm's upload-defaults
// block is gated to folders we never surface and is omitted entirely, like the
// reference hides it outside those folders. The marketplace block heads the
// menus inside the Marketplace Listings folder ([`crate::marketplace`]).
// ---------------------------------------------------------------------------

/// The "New Clothes >" submenu — every layer is a placeholder until wearable
/// creation lands (creating a wearable needs a default asset to be authored).
static NEW_CLOTHES_MENU: MenuDef = MenuDef {
    label_key: "menu-inv-new-clothes",
    items: &[
        MenuItemDef::Command(MenuCommand::new("menu-inv-new-shirt", "new-shirt")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-new-pants", "new-pants")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-new-shoes", "new-shoes")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-new-socks", "new-socks")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-new-jacket", "new-jacket")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-new-skirt", "new-skirt")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-new-gloves", "new-gloves")),
        MenuItemDef::Command(MenuCommand::new(
            "menu-inv-new-undershirt",
            "new-undershirt",
        )),
        MenuItemDef::Command(MenuCommand::new(
            "menu-inv-new-underpants",
            "new-underpants",
        )),
        MenuItemDef::Command(MenuCommand::new("menu-inv-new-alpha-mask", "new-alpha")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-new-tattoo", "new-tattoo")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-new-universal", "new-universal")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-new-physics", "new-physics")),
    ],
};

/// The "New Body Parts >" submenu — placeholders, as [`NEW_CLOTHES_MENU`].
static NEW_BODY_PARTS_MENU: MenuDef = MenuDef {
    label_key: "menu-inv-new-body-parts",
    items: &[
        MenuItemDef::Command(MenuCommand::new("menu-inv-new-shape", "new-shape")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-new-skin", "new-skin")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-new-hair", "new-hair")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-new-eyes", "new-eyes")),
    ],
};

/// The `element` the inventory **+ (create)** menu attributes its picks to.
pub(crate) const INVENTORY_ADD_ELEMENT: &str = "inventory-add";

/// The + menu's Upload submenu — every uploader is a future task
/// (`viewer-image-upload`, `viewer-mesh-*`), kept greyed in reference order.
static UPLOAD_MENU: MenuDef = MenuDef {
    label_key: "menu-inv-upload",
    items: &[
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-image", "upload-image")
                .accel("Ctrl+U")
                .enabled_when(UNIMPLEMENTED),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-sound", "upload-sound").enabled_when(UNIMPLEMENTED),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-animation", "upload-animation").enabled_when(UNIMPLEMENTED),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-model", "upload-model").enabled_when(UNIMPLEMENTED),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-material", "upload-material").enabled_when(UNIMPLEMENTED),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-bulk", "upload-bulk").enabled_when(UNIMPLEMENTED),
        ),
    ],
};

/// The + menu's New Settings submenu — the three settings creators, greyed on a
/// grid that cannot store a settings asset ([`SettingsInventorySupport`], the
/// reference's `MyEnvironments.EnvironmentEnabled` / `LLPanelMainInventory`'s
/// `isInventoryEnabled` enable callback).
static NEW_SETTINGS_MENU: MenuDef = MenuDef {
    label_key: "menu-inv-new-settings",
    items: &[
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-new-sky", "new-sky").enabled_when(CAN_CREATE_SETTINGS),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-new-water", "new-water").enabled_when(CAN_CREATE_SETTINGS),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-new-day-cycle", "new-daycycle")
                .enabled_when(CAN_CREATE_SETTINGS),
        ),
    ],
};

/// The inventory window's **+ (create)** menu — the reference's
/// `menu_inventory_add.xml` in its order: the Upload submenu, the New …
/// creators, the wearable submenus, then Shop. Creation targets the selected
/// folder (or the root); [`handle_inventory_add_actions`] routes the picks.
pub(crate) static INVENTORY_ADD_MENU: MenuDef = MenuDef {
    label_key: "menu-inv-add-button",
    items: &[
        MenuItemDef::Submenu(&UPLOAD_MENU),
        MenuItemDef::Separator,
        MenuItemDef::Command(MenuCommand::new("menu-inv-new-folder", "new-folder")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-new-script", "new-script")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-new-notecard", "new-notecard")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-new-gesture", "new-gesture")),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-new-material", "new-material").enabled_when(UNIMPLEMENTED),
        ),
        MenuItemDef::Submenu(&NEW_CLOTHES_MENU),
        MenuItemDef::Submenu(&NEW_BODY_PARTS_MENU),
        MenuItemDef::Submenu(&NEW_SETTINGS_MENU),
        MenuItemDef::Separator,
        MenuItemDef::Command(MenuCommand::new("menu-inv-shop", "shop").enabled_when(UNIMPLEMENTED)),
    ],
};

/// The **"Attach To"** submenu: every named body attachment point, in wire-id
/// order (the reference iterates `mAttachmentPoints`, a map keyed by id, and
/// labels each point "Name (id)"; HUD points 31–38 live in the separate
/// [`ATTACH_TO_HUD_MENU`]). Actions carry the wire id (`attach-point-<id>`),
/// which the dispatcher parses back into an [`AttachmentPoint`].
static ATTACH_TO_MENU: MenuDef = MenuDef {
    label_key: "menu-inv-attach-to",
    items: &[
        MenuItemDef::Command(MenuCommand::new("menu-inv-chest-1", "attach-point-1")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-skull-2", "attach-point-2")),
        MenuItemDef::Command(MenuCommand::new(
            "menu-inv-left-shoulder-3",
            "attach-point-3",
        )),
        MenuItemDef::Command(MenuCommand::new(
            "menu-inv-right-shoulder-4",
            "attach-point-4",
        )),
        MenuItemDef::Command(MenuCommand::new("menu-inv-left-hand-5", "attach-point-5")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-right-hand-6", "attach-point-6")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-left-foot-7", "attach-point-7")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-right-foot-8", "attach-point-8")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-spine-9", "attach-point-9")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-pelvis-10", "attach-point-10")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-mouth-11", "attach-point-11")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-chin-12", "attach-point-12")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-left-ear-13", "attach-point-13")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-right-ear-14", "attach-point-14")),
        MenuItemDef::Command(MenuCommand::new(
            "menu-inv-left-eyeball-15",
            "attach-point-15",
        )),
        MenuItemDef::Command(MenuCommand::new(
            "menu-inv-right-eyeball-16",
            "attach-point-16",
        )),
        MenuItemDef::Command(MenuCommand::new("menu-inv-nose-17", "attach-point-17")),
        MenuItemDef::Command(MenuCommand::new(
            "menu-inv-r-upper-arm-18",
            "attach-point-18",
        )),
        MenuItemDef::Command(MenuCommand::new("menu-inv-r-forearm-19", "attach-point-19")),
        MenuItemDef::Command(MenuCommand::new(
            "menu-inv-l-upper-arm-20",
            "attach-point-20",
        )),
        MenuItemDef::Command(MenuCommand::new("menu-inv-l-forearm-21", "attach-point-21")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-right-hip-22", "attach-point-22")),
        MenuItemDef::Command(MenuCommand::new(
            "menu-inv-r-upper-leg-23",
            "attach-point-23",
        )),
        MenuItemDef::Command(MenuCommand::new(
            "menu-inv-r-lower-leg-24",
            "attach-point-24",
        )),
        MenuItemDef::Command(MenuCommand::new("menu-inv-left-hip-25", "attach-point-25")),
        MenuItemDef::Command(MenuCommand::new(
            "menu-inv-l-upper-leg-26",
            "attach-point-26",
        )),
        MenuItemDef::Command(MenuCommand::new(
            "menu-inv-l-lower-leg-27",
            "attach-point-27",
        )),
        MenuItemDef::Command(MenuCommand::new("menu-inv-stomach-28", "attach-point-28")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-left-pec-29", "attach-point-29")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-right-pec-30", "attach-point-30")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-neck-39", "attach-point-39")),
        MenuItemDef::Command(MenuCommand::new(
            "menu-inv-avatar-center-40",
            "attach-point-40",
        )),
        MenuItemDef::Command(MenuCommand::new(
            "menu-inv-left-ring-finger-41",
            "attach-point-41",
        )),
        MenuItemDef::Command(MenuCommand::new(
            "menu-inv-right-ring-finger-42",
            "attach-point-42",
        )),
        MenuItemDef::Command(MenuCommand::new("menu-inv-tail-base-43", "attach-point-43")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-tail-tip-44", "attach-point-44")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-left-wing-45", "attach-point-45")),
        MenuItemDef::Command(MenuCommand::new(
            "menu-inv-right-wing-46",
            "attach-point-46",
        )),
        MenuItemDef::Command(MenuCommand::new("menu-inv-jaw-47", "attach-point-47")),
        MenuItemDef::Command(MenuCommand::new(
            "menu-inv-alt-left-ear-48",
            "attach-point-48",
        )),
        MenuItemDef::Command(MenuCommand::new(
            "menu-inv-alt-right-ear-49",
            "attach-point-49",
        )),
        MenuItemDef::Command(MenuCommand::new(
            "menu-inv-alt-left-eye-50",
            "attach-point-50",
        )),
        MenuItemDef::Command(MenuCommand::new(
            "menu-inv-alt-right-eye-51",
            "attach-point-51",
        )),
        MenuItemDef::Command(MenuCommand::new("menu-inv-tongue-52", "attach-point-52")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-groin-53", "attach-point-53")),
        MenuItemDef::Command(MenuCommand::new(
            "menu-inv-left-hind-foot-54",
            "attach-point-54",
        )),
        MenuItemDef::Command(MenuCommand::new(
            "menu-inv-right-hind-foot-55",
            "attach-point-55",
        )),
    ],
};

/// The **"Attach To HUD"** submenu: the eight HUD slots (wire ids 31–38). The
/// reference labels HUD points without the id suffix.
static ATTACH_TO_HUD_MENU: MenuDef = MenuDef {
    label_key: "menu-inv-attach-to-hud",
    items: &[
        MenuItemDef::Command(MenuCommand::new("menu-inv-center-2", "attach-point-31")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-top-right", "attach-point-32")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-top", "attach-point-33")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-top-left", "attach-point-34")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-center", "attach-point-35")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-bottom-left", "attach-point-36")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-bottom", "attach-point-37")),
        MenuItemDef::Command(MenuCommand::new("menu-inv-bottom-right", "attach-point-38")),
    ],
};

/// The context menu for a **folder** row. Reference order: the marketplace
/// block (shown inside the Marketplace Listings folder only, the reference's
/// `addMarketplaceContextMenuOptions`), the trash / lost-and-found emptiers,
/// the New … creators, the outfit block, the shared rename / clipboard /
/// delete tail, then Copy / Move to Marketplace Listings for a merchant.
pub(crate) static INVENTORY_FOLDER_MENU: MenuDef = MenuDef {
    label_key: "menu-inv-folder",
    items: &[
        MenuItemDef::Command(
            MenuCommand::new(
                "menu-inv-marketplace-create-listing",
                "marketplace-create-listing",
            )
            .visible_when(crate::marketplace::MARKET_LISTING)
            .enabled_when(crate::marketplace::MARKET_CAN_CREATE),
        ),
        MenuItemDef::Command(
            MenuCommand::new(
                "menu-inv-marketplace-associate-listing",
                "marketplace-associate-listing",
            )
            .visible_when(crate::marketplace::MARKET_LISTING)
            .enabled_when(crate::marketplace::MARKET_CAN_ASSOCIATE),
        ),
        MenuItemDef::Command(
            MenuCommand::new(
                "menu-inv-marketplace-get-listing",
                "marketplace-get-listing",
            )
            .visible_when(crate::marketplace::MARKET_SHOW_GET)
            .enabled_when(crate::marketplace::MARKET_CAN_GET),
        ),
        MenuItemDef::Command(
            MenuCommand::new(
                "menu-inv-marketplace-check-listing",
                "marketplace-check-listing",
            )
            .visible_when(crate::marketplace::MARKET_LISTING)
            .enabled_when(crate::marketplace::MARKET_CAN_CHECK),
        ),
        MenuItemDef::Command(
            MenuCommand::new(
                "menu-inv-marketplace-edit-listing",
                "marketplace-edit-listing",
            )
            .visible_when(crate::marketplace::MARKET_INSIDE)
            .enabled_when(crate::marketplace::MARKET_CAN_EDIT),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-marketplace-list", "marketplace-list")
                .visible_when(crate::marketplace::MARKET_LISTING)
                .enabled_when(crate::marketplace::MARKET_CAN_LIST),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-marketplace-unlist", "marketplace-unlist")
                .visible_when(crate::marketplace::MARKET_LISTING)
                .enabled_when(crate::marketplace::MARKET_CAN_UNLIST),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-marketplace-activate", "marketplace-activate")
                .visible_when(crate::marketplace::MARKET_VERSION)
                .enabled_when(crate::marketplace::MARKET_CAN_ACTIVATE),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-marketplace-deactivate", "marketplace-deactivate")
                .visible_when(crate::marketplace::MARKET_VERSION)
                .enabled_when(crate::marketplace::MARKET_CAN_DEACTIVATE),
        ),
        MenuItemDef::Separator,
        MenuItemDef::Command(MenuCommand::new("menu-inv-share", "share").enabled_when(CAN_SHARE)),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-empty-trash", "empty-trash").visible_when(IS_TRASH_FOLDER),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-empty-lost-and-found", "empty-lost-and-found")
                .visible_when(IS_LOST_FOUND_FOLDER),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-cleanup-broken-links", "cleanup-broken-links")
                .visible_when(IS_AO_FOLDER),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-new-folder", "new-folder").enabled_when(CAN_CREATE),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-new-script", "new-script").enabled_when(CAN_CREATE),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-new-notecard", "new-notecard").enabled_when(CAN_CREATE),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-new-gesture", "new-gesture").enabled_when(CAN_CREATE),
        ),
        MenuItemDef::Submenu(&NEW_CLOTHES_MENU),
        MenuItemDef::Submenu(&NEW_BODY_PARTS_MENU),
        MenuItemDef::Separator,
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-replace-current-outfit", "replace-outfit")
                .enabled_when(FOLDER_HAS_WEARABLES),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-add-to-current-outfit", "add-to-outfit")
                .enabled_when(FOLDER_HAS_WEARABLES),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-remove-from-current-outfit", "remove-from-outfit")
                .enabled_when(FOLDER_HAS_WORN),
        ),
        MenuItemDef::Separator,
        // A folder of calling cards is a ready-made guest list — the
        // reference's "Conference Chat Folder" entry (parameter "everyone").
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-start-conference-chat", "start-conference")
                .visible_when(FOLDER_HAS_CALLING_CARDS),
        ),
        MenuItemDef::Separator,
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-rename", "rename").enabled_when(CAN_RENAME),
        ),
        MenuItemDef::Command(MenuCommand::new("menu-inv-cut", "cut").enabled_when(CAN_CUT)),
        MenuItemDef::Command(MenuCommand::new("menu-inv-copy", "copy").enabled_when(CAN_COPY)),
        MenuItemDef::Command(MenuCommand::new("menu-inv-paste", "paste").enabled_when(CAN_PASTE)),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-paste-as-link", "paste-link").enabled_when(CAN_PASTE_LINK),
        ),
        MenuItemDef::Separator,
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-delete", "delete")
                .visible_when(NOT_IN_TRASH)
                .enabled_when(CAN_DELETE),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-purge-item", "purge").visible_when(IN_TRASH),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-restore-item", "restore").visible_when(IN_TRASH),
        ),
        MenuItemDef::Separator,
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-marketplace-copy", "marketplace-copy")
                .visible_when(crate::marketplace::MARKET_CAN_SEND)
                .enabled_when(crate::marketplace::MARKET_CAN_SEND_NOW),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-marketplace-move", "marketplace-move")
                .visible_when(crate::marketplace::MARKET_CAN_SEND)
                .enabled_when(crate::marketplace::MARKET_CAN_SEND_NOW),
        ),
    ],
};

/// The context menu for an **item** row. Reference order: the open / properties
/// head, the clipboard block, the delete block, then the per-type tail (each
/// entry visible only for its type, the reference's per-bridge selection).
pub(crate) static INVENTORY_ITEM_MENU: MenuDef = MenuDef {
    label_key: "menu-inv-item",
    items: &[
        MenuItemDef::Command(MenuCommand::new("menu-inv-share", "share").enabled_when(CAN_SHARE)),
        MenuItemDef::Command(MenuCommand::new("menu-inv-open", "open").enabled_when(CAN_OPEN)),
        MenuItemDef::Command(MenuCommand::new("menu-inv-properties", "properties")),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-show-in-main-view", "show-in-main")
                .visible_when(CAN_SHOW_IN_MAIN),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-rename", "rename").enabled_when(CAN_RENAME),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-copy-asset-uuid", "copy-asset-uuid")
                .enabled_when(CAN_COPY_UUID),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-send-with-autoresponses", "set-autoresponse-item")
                .enabled_when(CAN_AUTORESPOND_WITH),
        ),
        MenuItemDef::Separator,
        MenuItemDef::Command(MenuCommand::new("menu-inv-copy", "copy").enabled_when(CAN_COPY)),
        MenuItemDef::Command(MenuCommand::new("menu-inv-cut", "cut").enabled_when(CAN_CUT)),
        MenuItemDef::Command(MenuCommand::new("menu-inv-paste", "paste").enabled_when(CAN_PASTE)),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-paste-as-link", "paste-link").enabled_when(CAN_PASTE_LINK),
        ),
        MenuItemDef::Separator,
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-delete", "delete")
                .visible_when(NOT_IN_TRASH)
                .enabled_when(CAN_DELETE),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-purge-item", "purge").visible_when(IN_TRASH),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-restore-item", "restore").visible_when(IN_TRASH),
        ),
        MenuItemDef::Separator,
        // Landmark.
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-teleport", "teleport").visible_when(IS_LANDMARK),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-about-landmark", "about-landmark").visible_when(IS_LANDMARK),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-show-on-map", "show-on-map")
                .visible_when(IS_LANDMARK)
                .enabled_when(UNIMPLEMENTED),
        ),
        // Sound.
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-play", "play-sound")
                .visible_when(IS_SOUND)
                .enabled_when(UNIMPLEMENTED),
        ),
        // Animation.
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-play-inworld", "play-inworld")
                .visible_when(IS_ANIMATION)
                .enabled_when(UNIMPLEMENTED),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-play-locally", "play-locally")
                .visible_when(IS_ANIMATION)
                .enabled_when(UNIMPLEMENTED),
        ),
        // Calling card: IM the person it names (the card's creator).
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-send-instant-message", "send-im")
                .visible_when(IS_CALLING_CARD),
        ),
        // …or, on several cards, one ad-hoc conference with all of them (the
        // reference's "Start Conference Chat", parameter "selected").
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-start-conference-chat", "start-conference")
                .visible_when(IS_CALLING_CARD),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-offer-teleport", "offer-teleport")
                .visible_when(IS_CALLING_CARD)
                .enabled_when(UNIMPLEMENTED),
        ),
        // Gesture.
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-play", "play-gesture").visible_when(IS_GESTURE),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-activate", "activate-gesture")
                .visible_when(IS_GESTURE)
                .enabled_when(GESTURE_INACTIVE),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-deactivate", "deactivate-gesture")
                .visible_when(IS_GESTURE)
                .enabled_when(GESTURE_ACTIVE),
        ),
        // Texture.
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-save-as", "save-as")
                .visible_when(IS_TEXTURE)
                .enabled_when(UNIMPLEMENTED),
        ),
        // Wearable (clothing and body parts).
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-wear", "wear-wearable")
                .visible_when(IS_WEARABLE)
                .enabled_when(NOT_WORN),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-add", "add-wearable")
                .visible_when(IS_CLOTHING)
                .enabled_when(NOT_WORN),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-take-off", "take-off")
                .visible_when(IS_CLOTHING)
                .enabled_when(REMOVABLE),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-edit", "edit-wearable")
                .visible_when(IS_WEARABLE)
                .enabled_when(WORN),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-edit", "edit-material").visible_when(IS_MATERIAL),
        ),
        // Object / attachment.
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-wear", "attach")
                .visible_when(IS_OBJECT)
                .enabled_when(NOT_WORN),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-add", "attach-add")
                .visible_when(IS_OBJECT)
                .enabled_when(NOT_WORN),
        ),
        MenuItemDef::SubmenuWhen(&ATTACH_TO_MENU, IS_OBJECT),
        MenuItemDef::SubmenuWhen(&ATTACH_TO_HUD_MENU, IS_OBJECT),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-restore-to-last-position", "restore-to-world")
                .visible_when(IS_OBJECT)
                .enabled_when(CAN_RESTORE_TO_WORLD),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-touch", "touch")
                .visible_when(IS_OBJECT)
                .enabled_when(ATTACHMENT_TOUCHABLE),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-detach-from-yourself", "detach")
                .visible_when(IS_OBJECT)
                .enabled_when(REMOVABLE),
        ),
        // Settings.
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-edit", "edit-settings").visible_when(IS_SETTINGS),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-apply-only-to-myself", "settings-apply-local")
                .visible_when(IS_SETTINGS)
                .enabled_when(UNIMPLEMENTED),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-apply-to-parcel", "settings-apply-parcel")
                .visible_when(IS_SETTINGS)
                .enabled_when(UNIMPLEMENTED),
        ),
        // The marketplace (the reference's "Marketplace Edit Listing" inside
        // the listings, "Marketplace Copy" / "Marketplace Move" outside).
        MenuItemDef::Separator,
        MenuItemDef::Command(
            MenuCommand::new(
                "menu-inv-marketplace-edit-listing",
                "marketplace-edit-listing",
            )
            .visible_when(crate::marketplace::MARKET_INSIDE)
            .enabled_when(crate::marketplace::MARKET_CAN_EDIT),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-marketplace-copy", "marketplace-copy")
                .visible_when(crate::marketplace::MARKET_CAN_SEND)
                .enabled_when(crate::marketplace::MARKET_CAN_SEND_NOW),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-inv-marketplace-move", "marketplace-move")
                .visible_when(crate::marketplace::MARKET_CAN_SEND)
                .enabled_when(crate::marketplace::MARKET_CAN_SEND_NOW),
        ),
    ],
};

// ---------------------------------------------------------------------------
// The target / clipboard / worn-state resources.
// ---------------------------------------------------------------------------

/// What an inventory context action (or drag) acts on: a snapshot of the row's
/// resolved info, taken when the menu opened (or the drag began), so the acted-
/// on data cannot be recycled out from under the action.
#[derive(Debug, Clone)]
pub(crate) enum MenuTarget {
    /// An item row.
    Item(ItemInfo),
    /// A folder row.
    Folder(FolderInfo),
}

/// The rows the currently-open inventory context menu acts on — one snapshot
/// per selected row (view order), a single entry for a plain right-click.
/// Set on every open; a stale value between opens is harmless because the
/// menu's element is only emitted while a menu is open.
#[derive(Resource, Debug, Default)]
pub(crate) struct InventoryMenuTarget {
    /// The snapshotted rows, empty before any menu has opened.
    pub(crate) targets: Vec<MenuTarget>,
}

/// Whether a clipboard entry pastes as a copy or a move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClipboardMode {
    /// Copy on paste (the source stays).
    Copy,
    /// Move on paste (the source goes).
    Cut,
}

/// The inventory clipboard: the copied / cut rows of one Copy / Cut action
/// (the whole selection). Paste consumes a Cut entry; a Copy entry can be
/// pasted repeatedly, matching the reference.
#[derive(Resource, Debug, Default)]
pub(crate) struct InventoryClipboard {
    /// The held entries, or `None` when the clipboard is empty.
    pub(crate) entry: Option<(ClipboardMode, Vec<MenuTarget>)>,
}

/// The attachments actually on our avatar, by inventory item id — the
/// reference's `isWearingAttachment`, which asks the avatar and not what was
/// requested of it.
///
/// Derived, never written by an action: [`sync_worn_attachments`] rebuilds it
/// from the attachment objects hanging off our own avatar object
/// ([`crate::world_api::ObjectState::inventory_attachments_worn_by`]). So an
/// attach the simulator refuses never reads as worn, and a detach from
/// anywhere — the attachment pie, a script, RLV, the simulator — stops reading
/// as worn the moment the object leaves.
#[derive(Resource, Debug, Default)]
pub(crate) struct WornAttachments {
    /// The inventory item ids of the attachments on our avatar.
    pub(crate) items: HashSet<InventoryKey>,
}

/// How long an attachment must stay gone before its Current Outfit Folder link
/// is dropped, in seconds. A teleport or region crossing also takes the
/// attachments away, together with the avatar object they hang off, and this
/// is the window in which that avatar object's own removal must land for the
/// departure to read as a move rather than a detach.
const DETACH_SETTLE_SECS: f32 = 5.0;

/// How long the set of attachments on our avatar must hold still after login
/// before whatever the Current Outfit Folder lists and the avatar lacks is
/// attached, in seconds. The simulator re-sends a returning avatar's attachments
/// over the first seconds of a session, and asking for one still on its way
/// would be a request for something already worn.
const OUTFIT_RESTORE_SETTLE_SECS: f32 = 10.0;

/// The Current Outfit Folder half of the reference's attachment bookkeeping
/// (`LLAttachmentsMgr` / `LLAppearanceMgr::unregisterAttachment`): an
/// attachment's COF link is written when its object **arrives** on our avatar,
/// and removed when it **leaves** by a detach — never on the request, which the
/// simulator may refuse.
///
/// A departure counts as a detach only when the avatar object it hung off is
/// still ours [`DETACH_SETTLE_SECS`] later. A teleport, a region crossing or a
/// logout removes that avatar object too, and must not unwear anything.
#[derive(Resource, Debug, Default)]
pub(crate) struct AttachmentCofSync {
    /// The avatar object each worn attachment hangs off, as of the last step.
    worn_on: HashMap<InventoryKey, ScopedObjectId>,
    /// Attachments that left: the avatar object they hung off, and when.
    departed: HashMap<InventoryKey, (ScopedObjectId, f32)>,
    /// Attachments whose COF link has been asked for and not yet seen, so a
    /// link is requested once rather than every frame until it lands.
    linking: HashSet<InventoryKey>,
    /// The session whose outfit has been restored, so it happens once per login.
    restored_session: Option<Uuid>,
    /// The attachment count being watched for the restore to settle, and when
    /// it last changed.
    restore_watch: Option<(usize, f32)>,
}

/// What one [`AttachmentCofSync::step`] asks of the Current Outfit Folder.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct CofSyncActions {
    /// Attachments that arrived without a COF link: link them.
    pub(crate) link: Vec<InventoryKey>,
    /// Attachments that were detached: drop their COF links.
    pub(crate) unlink: Vec<InventoryKey>,
}

impl AttachmentCofSync {
    /// Advance by one observation of what is on our avatar (`current`, each
    /// item with the avatar object it hangs off) at `now` seconds.
    ///
    /// `is_ours` says whether an avatar object is still our own avatar;
    /// `is_linked` whether an item has a COF link. `cof_loaded` holds back
    /// every COF write until the folder's contents are known, since a link
    /// that is merely not fetched yet would otherwise be written twice.
    pub(crate) fn step(
        &mut self,
        current: &HashMap<InventoryKey, ScopedObjectId>,
        now: f32,
        cof_loaded: bool,
        is_ours: impl Fn(ScopedObjectId) -> bool,
        is_linked: impl Fn(InventoryKey) -> bool,
    ) -> CofSyncActions {
        let mut actions = CofSyncActions::default();
        for (item, avatar) in &self.worn_on {
            if !current.contains_key(item) {
                let _previous = self.departed.insert(*item, (*avatar, now));
            }
        }
        for item in current.keys() {
            let _returned = self.departed.remove(item);
        }
        self.worn_on.clone_from(current);
        self.linking
            .retain(|item| current.contains_key(item) && !is_linked(*item));
        if !cof_loaded {
            return actions;
        }
        for item in current.keys() {
            if !is_linked(*item) && self.linking.insert(*item) {
                actions.link.push(*item);
            }
        }
        self.departed.retain(|item, (avatar, since)| {
            if now - *since < DETACH_SETTLE_SECS {
                return true;
            }
            if is_ours(*avatar) && is_linked(*item) {
                actions.unlink.push(*item);
            }
            false
        });
        actions.link.sort_unstable_by_key(|item| item.uuid());
        actions.unlink.sort_unstable_by_key(|item| item.uuid());
        actions
    }

    /// Asks for `item`'s link again at the next step: its link could not be
    /// written, because the item itself is not in the inventory yet. Worn
    /// from the world, an object arrives on the avatar before the item the
    /// grid files for it (Second Life, `wear_live` 2026-12-19).
    pub(crate) fn retry_link(&mut self, item: InventoryKey) {
        let _was_linking = self.linking.remove(&item);
    }

    /// The outfit's attachments to put back on after a login: what the Current
    /// Outfit Folder lists (`outfit`) and the avatar does not wear (`current`),
    /// once per `session` and only after the worn set has held still for
    /// [`OUTFIT_RESTORE_SETTLE_SECS`] — the attach half of the reference's
    /// `LLAgentWearables::findAttachmentsAddRemoveInfo`. `ready` holds it back
    /// until the COF's contents and our own avatar are known.
    pub(crate) fn restore_missing(
        &mut self,
        session: Option<Uuid>,
        current: &HashMap<InventoryKey, ScopedObjectId>,
        outfit: &[InventoryKey],
        now: f32,
        ready: bool,
    ) -> Vec<InventoryKey> {
        if session.is_none() || self.restored_session == session {
            return Vec::new();
        }
        if !ready {
            self.restore_watch = None;
            return Vec::new();
        }
        let since = match self.restore_watch {
            Some((count, since)) if count == current.len() => since,
            _changed => {
                self.restore_watch = Some((current.len(), now));
                now
            }
        };
        if now - since < OUTFIT_RESTORE_SETTLE_SECS {
            return Vec::new();
        }
        self.restored_session = session;
        self.restore_watch = None;
        let mut missing: Vec<InventoryKey> = outfit
            .iter()
            .copied()
            .filter(|item| !current.contains_key(item))
            .collect();
        missing.sort_unstable_by_key(|item| item.uuid());
        missing.dedup();
        missing
    }
}

/// Rebuild [`WornAttachments`] from the attachments on our avatar, and keep
/// the Current Outfit Folder's attachment links in step with it
/// ([`AttachmentCofSync`]).
fn sync_worn_attachments(
    context: AttachmentSyncContext,
    time: Res<Time>,
    mut worn: ResMut<WornAttachments>,
    mut sync: ResMut<AttachmentCofSync>,
    mut commands: MessageWriter<SlCommand>,
) {
    let AttachmentSyncContext {
        objects,
        avatars,
        identity,
        model,
    } = context;
    let current: HashMap<InventoryKey, ScopedObjectId> = identity
        .agent_id
        .map(|agent| {
            objects
                .inventory_attachments_worn_by(&avatars, agent)
                .map(|(item, avatar)| (InventoryKey::from(item), avatar))
                .collect()
        })
        .unwrap_or_default();
    let items: HashSet<InventoryKey> = current.keys().copied().collect();
    // Written only on a real change: the inventory view rebuilds on this
    // resource's change tick.
    if worn.items != items {
        debug!(
            arrived = ?items.difference(&worn.items).collect::<Vec<_>>(),
            left = ?worn.items.difference(&items).collect::<Vec<_>>(),
            "the attachments on our avatar changed"
        );
        worn.items = items;
    }
    let cof_loaded = model
        .cof_key()
        .and_then(|cof| model.folder_info(cof))
        .is_some_and(|cof| matches!(cof.state, FolderState::Loaded { .. }));
    let cof_links = cof_links_with_slots(&model);
    let is_linked = |item: InventoryKey| {
        cof_links
            .iter()
            .any(|(link, _slot)| link.asset_id == item.uuid())
    };
    let actions = sync.step(
        &current,
        time.elapsed_secs(),
        cof_loaded,
        |avatar| identity.agent_id.is_some() && avatars.agent_of(avatar) == identity.agent_id,
        is_linked,
    );
    if !actions.link.is_empty() || !actions.unlink.is_empty() {
        debug!(link = ?actions.link, unlink = ?actions.unlink, "attachment COF links");
    }
    let mut batch = cof_remove_link_commands(&cof_links, &actions.unlink);
    for item_id in actions.link {
        if let Some(item) = model.find_item(item_id) {
            batch.extend(cof_wear_link_commands(
                model.cof_key(),
                &cof_links,
                item,
                &[],
            ));
        } else {
            sync.retry_link(item_id);
        }
    }
    write_cof_commands(&model, batch, &mut commands);

    let outfit: Vec<InventoryKey> = cof_links
        .iter()
        .filter(|(link, _slot)| is_attachment_item(link))
        .map(|(link, _slot)| InventoryKey::from(link.asset_id))
        .collect();
    let own_avatar_known = identity
        .agent_id
        .is_some_and(|agent| avatars.root_entity_of(agent).is_some());
    let missing = sync.restore_missing(
        identity.session_id,
        &current,
        &outfit,
        time.elapsed_secs(),
        cof_loaded && own_avatar_known,
    );
    let attachments: Vec<RezAttachment> = missing
        .iter()
        .filter_map(|item| {
            let (link, _slot) = cof_links
                .iter()
                .find(|(link, _slot)| link.asset_id == item.uuid())?;
            Some(RezAttachment {
                item_id: *item,
                owner_id: identity
                    .agent_id
                    .map_or_else(Uuid::nil, |agent| agent.uuid()),
                attachment_point: AttachmentPoint::Default,
                mode: AttachmentMode::Add,
                name: link.name.clone(),
                description: link.description.clone(),
            })
        })
        .collect();
    if !attachments.is_empty() {
        let named: Vec<String> = attachments
            .iter()
            .map(|attachment| format!("{:?} ({})", attachment.name, attachment.item_id))
            .collect();
        info!(
            "outfit: attaching {} Current Outfit item(s) missing from the avatar: {}",
            attachments.len(),
            named.join(", ")
        );
        commands.write(SlCommand(Command::RezAttachments {
            compound_id: TransactionId::from(Uuid::new_v4()),
            detach: DetachOrder::Keep,
            attachments,
        }));
    }
}

/// The read-only sources [`sync_worn_attachments`] observes, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the scene's objects and
/// avatars, which avatar is ours, and the inventory whose COF it maintains.
#[derive(bevy::ecs::system::SystemParam)]
struct AttachmentSyncContext<'w> {
    /// The scene's objects.
    objects: Res<'w, crate::world_api::ObjectState>,
    /// The avatars, which say whose avatar an attachment hangs off.
    avatars: Res<'w, crate::world_api::AvatarState>,
    /// Our own agent.
    identity: Res<'w, SlIdentity>,
    /// The inventory model and its Current Outfit Folder.
    model: Res<'w, InventoryModel>,
}

/// Whether an item is worn on the body as an **attachment** (an object) rather
/// than as a wearable layer — the items whose worn state and COF link follow
/// the attachment objects ([`WornAttachments`]) instead of the request.
pub(crate) const fn is_attachment_item(item: &ItemInfo) -> bool {
    matches!(
        item.inv_type,
        InventoryType::Object | InventoryType::Attachment
    )
}

/// Whether the current region is an OpenSim one — read from its simulator
/// features, which only OpenSim fills `OpenSimExtras` in. Restore to Last
/// Position refuses a no-copy item on Second Life only, where the restore can
/// lose it (the reference's `CantRestoreToWorldNoCopy`, guarded by
/// `isInSecondLife`); it defaults to Second Life, the safe answer.
#[derive(Resource, Debug, Default)]
pub(crate) struct RegionIsOpenSim(bool);

/// Whether Restore to Last Position must refuse `item`: a no-copy item on
/// Second Life, where the simulator can destroy it rather than rez it.
pub(crate) const fn restore_refused(item: &ItemInfo, on_opensim: bool) -> bool {
    !on_opensim && !item.permissions.owner.contains(Permissions::COPY)
}

/// Follow the region's simulator features into [`RegionIsOpenSim`].
fn ingest_region_grid_kind(mut events: MessageReader<SlEvent>, mut grid: ResMut<RegionIsOpenSim>) {
    for event in events.read() {
        if let SlSessionEvent::SimulatorFeatures(features) = &event.0 {
            let on_opensim = features.open_sim_extras.is_some();
            if grid.0 != on_opensim {
                grid.0 = on_opensim;
            }
        }
    }
}

/// The account's active gestures, by inventory item id: the login answer's
/// `gestures` array ([`SlSessionEvent::ActiveGestures`]), then every toggle
/// this session makes. The login array is the one statement of the set either
/// grid makes — Second Life keeps no item flag for it, and neither grid
/// restates it later in the session (`book/src/gridspec/inventory.md`
/// § Notecards and gestures) — which is also where the reference starts its
/// gesture manager from.
#[derive(Resource, Debug, Default)]
pub(crate) struct ActiveGestures {
    /// The inventory item ids of the active gestures.
    pub(crate) items: HashSet<InventoryKey>,
}

/// Seeds [`ActiveGestures`] from the login answer's array, and follows every
/// `ActivateGestures` / `DeactivateGestures` anyone sends — this window's
/// entries, the gestures window, the editor's Active, an outfit, or the
/// gesture runtime turning off the ones an outfit's gestures replace. A new
/// login states the whole set, so it replaces what the last session held.
fn ingest_active_gestures(
    mut events: MessageReader<SlEvent>,
    mut sent: MessageReader<SlCommand>,
    mut gestures: ResMut<ActiveGestures>,
) {
    for event in events.read() {
        if let SlSessionEvent::ActiveGestures(active) = &event.0 {
            gestures.items = active.iter().map(|gesture| gesture.item_id).collect();
        }
    }
    for command in sent.read() {
        match &command.0 {
            Command::ActivateGestures {
                gestures: activated,
            } => {
                gestures
                    .items
                    .extend(activated.iter().map(|gesture| gesture.item_id));
            }
            Command::DeactivateGestures { item_ids } => {
                for item_id in item_ids {
                    let _was_active = gestures.items.remove(item_id);
                }
            }
            _other => {}
        }
    }
}

// ---------------------------------------------------------------------------
// Pure condition / wear-set helpers, tested in isolation.
// ---------------------------------------------------------------------------

/// The wearable slot an inventory wearable occupies, from the item's low flag
/// byte (`LLInventoryItemFlags::II_FLAGS_SUBTYPE_MASK`).
#[must_use]
pub fn wearable_type_of(item: &ItemInfo) -> WearableType {
    WearableType::from_code(u8::try_from(item.flags & 0xFF).unwrap_or(0))
}

/// Whether `item` is currently worn. An attachment is worn exactly when its
/// object is on our avatar ([`WornAttachments`]) — a COF link does not make it
/// so, since the link can outlive a detach nobody told the COF about. A
/// wearable is worn as a legacy wearable (the `AgentWearables` set) or as a
/// Current Outfit Folder link (the modern worn set — a COF link's asset id
/// names the linked item).
pub(crate) fn is_worn(
    item: &ItemInfo,
    wearables: &[Wearable],
    cof_items: &[ItemInfo],
    worn_attachments: &HashSet<InventoryKey>,
) -> bool {
    if is_attachment_item(item) {
        return worn_attachments.contains(&item.item_id);
    }
    wearables.iter().any(|worn| worn.item_id == item.item_id)
        || cof_items
            .iter()
            .any(|link| link.item_id == item.item_id || link.asset_id == item.item_id.uuid())
}

/// The object an inventory row put on our own body, when it is worn, streamed
/// in and handles touch: the attachment **root**, which is what the reference
/// touches from an inventory row (`handle_attachment_touch` →
/// `getWornAttachment`). A link row stands for the item it links to, as the
/// reference's `getLinkedItemID` has it.
///
/// Asked twice — once for the menu's enable gate and again when Touch is
/// picked — so an attachment that went away while the menu was open is not
/// touched.
pub(crate) fn touchable_worn_attachment(
    lookup: &AttachmentLookup,
    item: &ItemInfo,
) -> Option<ScopedObjectId> {
    let (root, tracked) = lookup.objects.worn_attachment_of_item(
        lookup.avatars,
        lookup.agent?,
        worn_item_id(item),
    )?;
    (tracked.update_flags & crate::world_api::FLAGS_HANDLE_TOUCH != 0).then_some(root)
}

/// What finding one of our own worn attachments takes: the scene's objects, the
/// avatars they hang off, and which agent is us (`None` before login).
#[derive(Debug, Clone, Copy)]
pub(crate) struct AttachmentLookup<'a> {
    /// The scene's objects.
    pub(crate) objects: &'a crate::world_api::ObjectState,
    /// The avatars, which say whose avatar object an attachment hangs off.
    pub(crate) avatars: &'a crate::world_api::AvatarState,
    /// Our own agent.
    pub(crate) agent: Option<AgentKey>,
}

/// The item id an attachment worn from `item` carries as its `AttachItemID`:
/// a link's target (its asset id names the linked item), else the item itself.
pub(crate) const fn worn_item_id(item: &ItemInfo) -> Uuid {
    if crate::inventory_drag::is_link(item) {
        item.asset_id
    } else {
        item.item_id.uuid()
    }
}

/// The facts about an item row the condition computation needs beyond the item
/// itself — resolved from the model / clipboard by the opener, plain data so
/// the computation is testable without a Bevy world.
#[expect(
    clippy::struct_excessive_bools,
    reason = "eight independent yes/no facts about one row; they are consumed together by one \
              pure function and a state machine would invent couplings that do not exist"
)]
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ItemMenuFacts {
    /// The item sits in the read-only Library tree.
    pub(crate) in_library: bool,
    /// The item sits inside the Trash.
    pub(crate) in_trash: bool,
    /// The clipboard holds an entry (paste has a source).
    pub(crate) clipboard_has_entry: bool,
    /// The item is currently worn (wearable or attachment).
    pub(crate) worn: bool,
    /// The item's worn attachment is in the scene and handles touch
    /// ([`touchable_worn_attachment`]).
    pub(crate) touchable_attachment: bool,
    /// The gesture is active this session (meaningful only for gestures).
    pub(crate) gesture_active: bool,
    /// The row is shown on a flat membership tab (Worn / Recent) — offers the
    /// "Show in Main view" jump back to its place in the folder tree.
    pub(crate) in_membership_tab: bool,
    /// The item sits in the locked folder (`LockAOFolders`), which nothing
    /// may rename, cut, paste into or delete.
    pub(crate) locked: bool,
}

/// Whether an **item** row may be deleted — moved to the Trash.
///
/// The one definition both delete paths ask: the context menu builds
/// [`CAN_DELETE`] from it, and the Delete / Backspace shortcut re-checks it
/// before sending (the discipline `edit_undo.rs` states). A row already in the
/// Trash is not deletable — the menu deliberately offers **Purge** there, and a
/// second move into the Trash would be a no-op the grid still has to answer.
pub(crate) const fn item_can_delete(facts: ItemMenuFacts) -> bool {
    // A Library row is read-only; a trashed row is purged, not re-trashed; a
    // locked row stays.
    !facts.in_library && !facts.in_trash && !facts.locked
}

/// Whether a **folder** row may be deleted — moved to the Trash. The folder
/// half of [`item_can_delete`], with the two extra guards a folder needs: a
/// system folder (its preferred type set) keeps its role, and the root has no
/// parent to be moved out of.
pub(crate) fn folder_can_delete(folder: &FolderInfo, facts: FolderMenuFacts) -> bool {
    !facts.in_library
        && !facts.in_trash
        && !facts.locked
        && folder.folder_type == FolderType::None
        && folder.parent_id.is_some()
}

/// Whether a folder is the agent's Trash or sits anywhere below it.
///
/// Shared so that the context menu and the keyboard shortcut classify a row the
/// same way; see [`item_can_delete`].
pub(crate) fn within_trash(model: &InventoryModel, folder: InventoryFolderKey) -> bool {
    model
        .folder_by_type(FolderType::Trash)
        .is_some_and(|trash| model.is_within(folder, trash))
}

/// The delete-relevant facts of an **item** row, read from the model. Every
/// other fact stays at its default, so a caller that needs the full set spreads
/// this and fills the rest in.
pub(crate) fn item_delete_facts(model: &InventoryModel, item: &ItemInfo) -> ItemMenuFacts {
    ItemMenuFacts {
        in_library: model.is_library(item.folder_id),
        in_trash: within_trash(model, item.folder_id),
        locked: model.is_locked(item.folder_id),
        ..ItemMenuFacts::default()
    }
}

/// The delete-relevant facts of a **folder** row, as [`item_delete_facts`].
pub(crate) fn folder_delete_facts(model: &InventoryModel, folder: &FolderInfo) -> FolderMenuFacts {
    FolderMenuFacts {
        in_library: model.is_library(folder.folder_id),
        // "In the trash" for Delete-vs-Purge means *below* the Trash; the Trash
        // folder itself is emptied, not purged.
        in_trash: folder
            .parent_id
            .is_some_and(|parent| within_trash(model, parent)),
        locked: model.is_locked(folder.folder_id),
        is_ao_folder: model
            .ao_folder()
            .is_some_and(|(ao, _locked)| ao == folder.folder_id),
        ..FolderMenuFacts::default()
    }
}

/// Whether one selected row may be deleted, resolved straight from the model —
/// the form the **keyboard** shortcut asks, which has no menu conditions to
/// consult. A row that does not resolve (a Recent entry whose folder is not
/// loaded) is not deletable.
pub(crate) fn can_delete_row(model: &InventoryModel, key: RowKey) -> bool {
    match key {
        RowKey::Item(item) => model
            .find_item(item)
            .is_some_and(|info| item_can_delete(item_delete_facts(model, info))),
        RowKey::Folder(folder) => model
            .folder_info(folder)
            .is_some_and(|info| folder_can_delete(info, folder_delete_facts(model, info))),
    }
}

/// The conditions that hold for an **item** row's context menu.
pub(crate) fn item_conditions(item: &ItemInfo, facts: ItemMenuFacts) -> Vec<&'static str> {
    let mut held = Vec::new();
    // Type visibility.
    match item.inv_type {
        InventoryType::Landmark => held.push(IS_LANDMARK),
        InventoryType::Gesture => held.push(IS_GESTURE),
        InventoryType::Object | InventoryType::Attachment => held.push(IS_OBJECT),
        InventoryType::Wearable => {
            held.push(IS_WEARABLE);
            if item.asset_type == AssetType::Clothing {
                held.push(IS_CLOTHING);
            }
        }
        InventoryType::CallingCard => held.push(IS_CALLING_CARD),
        InventoryType::Sound => held.push(IS_SOUND),
        InventoryType::Animation => held.push(IS_ANIMATION),
        InventoryType::Texture | InventoryType::Snapshot => held.push(IS_TEXTURE),
        InventoryType::Settings => held.push(IS_SETTINGS),
        InventoryType::Material => held.push(IS_MATERIAL),
        _other => {}
    }
    held.push(if facts.in_trash {
        IN_TRASH
    } else {
        NOT_IN_TRASH
    });
    // Capabilities. Everything mutating is withheld for a Library row and a
    // locked one.
    let mutable = !facts.in_library && !facts.locked;
    if mutable {
        held.push(CAN_RENAME);
        held.push(CAN_CUT);
    }
    if item_can_delete(facts) {
        held.push(CAN_DELETE);
    }
    if facts.in_library || item.permissions.owner.contains(Permissions::COPY) {
        held.push(CAN_COPY);
    }
    if mutable && item.permissions.owner.contains(Permissions::TRANSFER) {
        held.push(CAN_SHARE);
    }
    if crate::inventory_properties::previewable(item.inv_type) {
        held.push(CAN_OPEN);
    }
    if item
        .permissions
        .owner
        .contains(Permissions::MODIFY | Permissions::COPY | Permissions::TRANSFER)
    {
        held.push(CAN_COPY_UUID);
    }
    // An autoresponse hands the item out again and again, so only a
    // copy-and-transfer item may be chosen for it.
    if item
        .permissions
        .owner
        .contains(Permissions::COPY | Permissions::TRANSFER)
    {
        held.push(CAN_AUTORESPOND_WITH);
    }
    if facts.clipboard_has_entry && mutable {
        held.push(CAN_PASTE);
        held.push(CAN_PASTE_LINK);
    }
    held.push(if facts.worn { WORN } else { NOT_WORN });
    if facts.worn {
        held.push(REMOVABLE);
    }
    if facts.worn && facts.touchable_attachment {
        held.push(ATTACHMENT_TOUCHABLE);
    }
    if matches!(
        item.inv_type,
        InventoryType::Object | InventoryType::Attachment
    ) && !facts.worn
        && !facts.in_trash
        && !facts.in_library
        && !crate::inventory_drag::is_link(item)
    {
        held.push(CAN_RESTORE_TO_WORLD);
    }
    if item.inv_type == InventoryType::Gesture {
        held.push(if facts.gesture_active {
            GESTURE_ACTIVE
        } else {
            GESTURE_INACTIVE
        });
    }
    if facts.in_membership_tab {
        held.push(CAN_SHOW_IN_MAIN);
    }
    held
}

/// The facts about a folder row the condition computation needs, as
/// [`ItemMenuFacts`].
#[expect(
    clippy::struct_excessive_bools,
    reason = "eight independent yes/no facts about one folder; they are consumed together by \
              one pure function and a state machine would invent couplings that do not exist"
)]
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct FolderMenuFacts {
    /// The folder sits in the read-only Library tree.
    pub(crate) in_library: bool,
    /// The folder sits **inside** the Trash (not: is the Trash).
    pub(crate) in_trash: bool,
    /// The clipboard holds an entry.
    pub(crate) clipboard_has_entry: bool,
    /// The folder's loaded subtree holds something wearable.
    pub(crate) has_wearables: bool,
    /// The folder's loaded subtree holds something currently worn.
    pub(crate) has_worn: bool,
    /// The folder's loaded subtree holds at least one calling card.
    pub(crate) has_calling_cards: bool,
    /// The folder is the locked folder or sits in it (`LockAOFolders`).
    pub(crate) locked: bool,
    /// The folder is the animation overrider's `#AO`.
    pub(crate) is_ao_folder: bool,
}

/// The conditions that hold for a **folder** row's context menu.
pub(crate) fn folder_conditions(folder: &FolderInfo, facts: FolderMenuFacts) -> Vec<&'static str> {
    let mut held = Vec::new();
    match folder.folder_type {
        FolderType::Trash => held.push(IS_TRASH_FOLDER),
        FolderType::LostAndFound => held.push(IS_LOST_FOUND_FOLDER),
        _other => {}
    }
    if facts.is_ao_folder {
        held.push(IS_AO_FOLDER);
    }
    // A plain user folder (or an outfit) deep-copies — Library ones included,
    // which is what lets a Library folder be copied out.
    if matches!(folder.folder_type, FolderType::None | FolderType::Outfit) {
        held.push(CAN_COPY);
    }
    held.push(if facts.in_trash {
        IN_TRASH
    } else {
        NOT_IN_TRASH
    });
    let mutable = !facts.in_library && !facts.locked;
    if mutable {
        held.push(CAN_CREATE);
        held.push(CAN_SHARE);
        // Only a plain user folder may be renamed / cut; the system folders
        // (Trash, Clothing, the root, …) keep their role.
        if folder.folder_type == FolderType::None {
            held.push(CAN_RENAME);
            held.push(CAN_CUT);
        }
    }
    if folder_can_delete(folder, facts) {
        held.push(CAN_DELETE);
    }
    if facts.clipboard_has_entry && mutable {
        held.push(CAN_PASTE);
        held.push(CAN_PASTE_LINK);
    }
    if facts.has_wearables {
        held.push(FOLDER_HAS_WEARABLES);
    }
    if facts.has_worn {
        held.push(FOLDER_HAS_WORN);
    }
    if facts.has_calling_cards {
        held.push(FOLDER_HAS_CALLING_CARDS);
    }
    held
}

/// Whether an item can be part of an outfit: a body wearable or an attachable
/// object.
pub(crate) const fn is_outfit_item(item: &ItemInfo) -> bool {
    matches!(
        item.inv_type,
        InventoryType::Wearable | InventoryType::Object | InventoryType::Attachment
    )
}

/// The commands that **add** a folder's items to the current outfit: one
/// `AgentIsNowWearing` folding every body wearable in (a body part replaces
/// its slot, a clothing layer stacks), and one compound
/// `RezMultipleAttachmentsFromInv` adding the objects alongside what is worn.
/// Returns the commands and the attachment item ids now known worn.
pub(crate) fn outfit_add_commands(
    items: &[ItemInfo],
    current: &[Wearable],
    own_agent: Option<AgentKey>,
) -> (Vec<Command>, Vec<InventoryKey>) {
    let mut set: Vec<Wearable> = current.to_vec();
    let mut wearables_changed = false;
    let mut attachments = Vec::new();
    let mut tracked = Vec::new();
    for item in items {
        match item.inv_type {
            InventoryType::Wearable => {
                if set.iter().any(|worn| worn.item_id == item.item_id) {
                    continue;
                }
                let slot = wearable_type_of(item);
                if slot.is_body_part() {
                    set.retain(|worn| worn.wearable_type != slot);
                }
                set.push(Wearable {
                    item_id: item.item_id,
                    asset_id: None,
                    wearable_type: slot,
                });
                wearables_changed = true;
            }
            InventoryType::Object | InventoryType::Attachment => {
                attachments.push(RezAttachment {
                    item_id: item.item_id,
                    owner_id: own_agent.map_or_else(Uuid::nil, |agent| agent.uuid()),
                    attachment_point: AttachmentPoint::Default,
                    mode: AttachmentMode::Add,
                    name: item.name.clone(),
                    description: item.description.clone(),
                });
                tracked.push(item.item_id);
            }
            _other => {}
        }
    }
    let mut commands = Vec::new();
    if wearables_changed {
        commands.push(Command::SetWearing(set));
        commands.push(Command::RequestWearables);
    }
    if !attachments.is_empty() {
        commands.push(Command::RezAttachments {
            compound_id: TransactionId::from(Uuid::new_v4()),
            detach: DetachOrder::Keep,
            attachments,
        });
    }
    (commands, tracked)
}

/// The commands that **remove** a folder's worn items from the current outfit:
/// one `AgentIsNowWearing` without its worn clothing layers (body parts stay —
/// an avatar always wears each part), and a detach per worn attachment.
/// Returns the commands and the attachment item ids no longer worn.
pub(crate) fn outfit_remove_commands(
    items: &[ItemInfo],
    current: &[Wearable],
    cof_items: &[ItemInfo],
    tracked_attachments: &HashSet<InventoryKey>,
) -> (Vec<Command>, Vec<InventoryKey>) {
    let mut set: Vec<Wearable> = current.to_vec();
    let mut wearables_changed = false;
    let mut commands = Vec::new();
    let mut untracked = Vec::new();
    for item in items {
        if !is_worn(item, current, cof_items, tracked_attachments) {
            continue;
        }
        match item.inv_type {
            InventoryType::Wearable => {
                if wearable_type_of(item).is_body_part() {
                    continue;
                }
                let before = set.len();
                set.retain(|worn| worn.item_id != item.item_id);
                if set.len() != before {
                    wearables_changed = true;
                }
            }
            InventoryType::Object | InventoryType::Attachment => {
                commands.push(Command::DetachAttachmentIntoInventory {
                    item_id: item.item_id,
                });
                untracked.push(item.item_id);
            }
            _other => {}
        }
    }
    if wearables_changed {
        commands.push(Command::SetWearing(set));
        commands.push(Command::RequestWearables);
    }
    (commands, untracked)
}

/// The commands that **replace** the current outfit with a folder's contents
/// (the reference's `wearInventoryCategory` with `append == false`): body
/// parts are kept unless the folder supplies a replacement of that slot,
/// clothing is replaced wholesale by the folder's layers, worn attachments
/// not in the folder are detached and the folder's objects are added
/// alongside. Returns the commands, the attachment ids now worn, and the
/// item ids no longer worn (clothing and attachments).
pub(crate) fn outfit_replace_commands(
    items: &[ItemInfo],
    current: &[Wearable],
    cof_items: &[ItemInfo],
    tracked_attachments: &HashSet<InventoryKey>,
    own_agent: Option<AgentKey>,
) -> (Vec<Command>, Vec<InventoryKey>, Vec<InventoryKey>) {
    let mut commands = Vec::new();
    let mut no_longer_worn = Vec::new();

    // The new legacy wear-set: the folder's wearables, with each body-part
    // slot falling back to what is currently worn there.
    let folder_wearables: Vec<(&ItemInfo, WearableType)> = items
        .iter()
        .filter(|item| item.inv_type == InventoryType::Wearable)
        .map(|item| (item, wearable_type_of(item)))
        .collect();
    let mut set: Vec<Wearable> = Vec::new();
    for (item, slot) in &folder_wearables {
        if set.iter().any(|worn| worn.item_id == item.item_id) {
            continue;
        }
        if slot.is_body_part() && set.iter().any(|worn| worn.wearable_type == *slot) {
            continue;
        }
        set.push(Wearable {
            item_id: item.item_id,
            asset_id: None,
            wearable_type: *slot,
        });
    }
    for worn in current {
        if worn.wearable_type.is_body_part()
            && !set
                .iter()
                .any(|new| new.wearable_type == worn.wearable_type)
        {
            // A body part the folder does not replace stays on — the avatar
            // is never left without one.
            set.push(*worn);
        } else if !set.iter().any(|new| new.item_id == worn.item_id) {
            // Everything else (a clothing layer not re-worn) comes off.
            no_longer_worn.push(worn.item_id);
        }
    }
    commands.push(Command::SetWearing(set));
    commands.push(Command::RequestWearables);

    // Attachments: the currently worn set is the viewer-tracked ids plus the
    // COF's object links.
    let mut worn_attachments: HashSet<InventoryKey> = tracked_attachments.clone();
    for link in cof_items {
        if matches!(
            link.inv_type,
            InventoryType::Object | InventoryType::Attachment
        ) {
            worn_attachments.insert(InventoryKey::from(link.asset_id));
        }
    }
    let folder_attachments: Vec<&ItemInfo> = items
        .iter()
        .filter(|item| {
            matches!(
                item.inv_type,
                InventoryType::Object | InventoryType::Attachment
            )
        })
        .collect();
    let keep: HashSet<InventoryKey> = folder_attachments.iter().map(|item| item.item_id).collect();
    for worn in &worn_attachments {
        if !keep.contains(worn) {
            commands.push(Command::DetachAttachmentIntoInventory { item_id: *worn });
            no_longer_worn.push(*worn);
        }
    }
    let mut now_worn = Vec::new();
    let to_attach: Vec<RezAttachment> = folder_attachments
        .iter()
        .filter(|item| !worn_attachments.contains(&item.item_id))
        .map(|item| {
            now_worn.push(item.item_id);
            RezAttachment {
                item_id: item.item_id,
                owner_id: own_agent.map_or_else(Uuid::nil, |agent| agent.uuid()),
                attachment_point: AttachmentPoint::Default,
                mode: AttachmentMode::Add,
                name: item.name.clone(),
                description: item.description.clone(),
            }
        })
        .collect();
    if !to_attach.is_empty() {
        commands.push(Command::RezAttachments {
            compound_id: TransactionId::from(Uuid::new_v4()),
            detach: DetachOrder::Keep,
            attachments: to_attach,
        });
    }
    (commands, now_worn, no_longer_worn)
}

/// The item ids a legacy Wear of `item` replaces (the same slot's current
/// wearables) — the links the COF must drop when the wear commits.
pub(crate) fn replaced_by_wear(current: &[Wearable], item: &ItemInfo) -> Vec<InventoryKey> {
    if item.inv_type != InventoryType::Wearable {
        return Vec::new();
    }
    let slot = wearable_type_of(item);
    current
        .iter()
        .filter(|worn| worn.wearable_type == slot && worn.item_id != item.item_id)
        .map(|worn| worn.item_id)
        .collect()
}

/// The reference's clothing layer-ordering token for a COF link description:
/// `"@" + (wearable_type * 100 + layer_index)` (`build_order_string`). The
/// same-type sort every COF reader — the SL bake service included — applies
/// to stack clothing layers.
pub(crate) fn cof_order_description(slot: WearableType, index: u32) -> String {
    let token = u32::from(slot.to_code())
        .saturating_mul(100)
        .saturating_add(index);
    format!("@{token}")
}

/// Parse a COF link description's ordering token back into its
/// `(wearable-type code, layer index)`. `None` for a token-less description.
pub(crate) fn parse_order_token(description: &str) -> Option<(u8, u32)> {
    let token: u32 = description.trim().strip_prefix('@')?.parse().ok()?;
    let code = u8::try_from(token / 100).ok()?;
    Some((code, token % 100))
}

/// A COF link paired with the **clothing slot** it orders under: the resolved
/// target's slot, or `None` for body parts, attachments and gestures (which
/// the reference does not order by description). Built by
/// [`cof_links_with_slots`]; a plain-data pair so the ordering arithmetic
/// stays pure and testable.
pub(crate) type CofLink = (ItemInfo, Option<WearableType>);

/// The COF's links, each resolved to its clothing slot: through the model
/// when the link's target is loaded, else through the link's own ordering
/// token; `None` when neither names a clothing layer.
pub(crate) fn cof_links_with_slots(model: &InventoryModel) -> Vec<CofLink> {
    model
        .cof_items()
        .iter()
        .map(|link| {
            let resolved = model
                .find_item(InventoryKey::from(link.asset_id))
                .filter(|target| {
                    target.inv_type == InventoryType::Wearable
                        && target.asset_type == AssetType::Clothing
                })
                .map(wearable_type_of);
            let from_token = parse_order_token(&link.description)
                .map(|(code, _index)| WearableType::from_code(code))
                .filter(|slot| !slot.is_body_part());
            (link.clone(), resolved.or(from_token))
        })
        .collect()
}

/// The dense renumbering updates for the given clothing `slots` over the
/// surviving links: each slot's links sorted by their current token
/// (token-less last, otherwise stable), renumbered `0..`, and every link
/// whose token changed re-written via `UpdateInventoryItem` — the
/// reference's `getWearableOrderingDescUpdates`.
fn renumber_slot_updates(surviving: &[CofLink], slot_codes: &HashSet<u8>) -> Vec<Command> {
    let mut out = Vec::new();
    for &code in slot_codes {
        let slot = WearableType::from_code(code);
        let mut layer_links: Vec<&ItemInfo> = surviving
            .iter()
            .filter(|(_link, link_slot)| *link_slot == Some(slot))
            .map(|(link, _slot)| link)
            .collect();
        layer_links.sort_by_key(|link| {
            parse_order_token(&link.description).map_or(u32::MAX, |(_code, index)| index)
        });
        for (index, link) in layer_links.iter().enumerate() {
            let wanted = cof_order_description(slot, u32::try_from(index).unwrap_or(u32::MAX));
            if link.description != wanted {
                let mut updated = (*link).clone();
                updated.description = wanted;
                out.push(Command::UpdateInventoryItem {
                    item: Box::new(crate::inventory_properties::to_wire_item(&updated)),
                    transaction_id: TransactionId::from(Uuid::nil()),
                });
            }
        }
    }
    out
}

/// The COF-link commands after wearing `item`: drop the `replaced` items'
/// links, renumber the affected clothing slots dense, then link the item
/// into the COF with the slot's next ordering token (skipped when already
/// linked) — the reference's `addCOFItemLink` + `build_order_string`.
/// No-ops on a grid without a located COF.
pub(crate) fn cof_wear_link_commands(
    cof: Option<InventoryFolderKey>,
    cof_links: &[CofLink],
    item: &ItemInfo,
    replaced: &[InventoryKey],
) -> Vec<Command> {
    let Some(cof) = cof else {
        return Vec::new();
    };
    let mut out = cof_remove_link_commands(cof_links, replaced);
    let already_linked = cof_links
        .iter()
        .any(|(link, _slot)| link.asset_id == item.item_id.uuid());
    if !already_linked {
        // A clothing layer's link carries the slot's next dense ordering
        // token (counted over the links that survive the removals above).
        let description =
            if item.inv_type == InventoryType::Wearable && item.asset_type == AssetType::Clothing {
                let slot = wearable_type_of(item);
                let surviving = cof_links
                    .iter()
                    .filter(|(link, link_slot)| {
                        *link_slot == Some(slot)
                            && !replaced.iter().any(|target| link.asset_id == target.uuid())
                    })
                    .count();
                cof_order_description(slot, u32::try_from(surviving).unwrap_or(u32::MAX))
            } else {
                String::new()
            };
        out.push(Command::LinkInventoryItem(NewInventoryLink {
            folder_id: cof,
            linked_id: InventoryItemOrFolderKey::Item(item.item_id),
            // `AT_LINK` (24): an item link.
            link_type: AssetType::Other(24),
            inv_type: item.inv_type,
            name: item.name.clone(),
            description,
        }));
    }
    out
}

/// The COF-link removals for taken-off / detached items: one batch
/// `RemoveInventoryItems` of every COF link whose target is in `removed` —
/// the reference's `removeCOFItemLinks` — followed by a dense renumbering of
/// each affected clothing slot's surviving links.
pub(crate) fn cof_remove_link_commands(
    cof_links: &[CofLink],
    removed: &[InventoryKey],
) -> Vec<Command> {
    let is_removed = |link: &ItemInfo| removed.iter().any(|target| link.asset_id == target.uuid());
    let links: Vec<InventoryKey> = cof_links
        .iter()
        .filter(|(link, _slot)| is_removed(link))
        .map(|(link, _slot)| link.item_id)
        .collect();
    if links.is_empty() {
        return Vec::new();
    }
    let affected: HashSet<u8> = cof_links
        .iter()
        .filter(|(link, _slot)| is_removed(link))
        .filter_map(|(_link, slot)| slot.map(WearableType::to_code))
        .collect();
    let surviving: Vec<CofLink> = cof_links
        .iter()
        .filter(|(link, _slot)| !is_removed(link))
        .cloned()
        .collect();
    let mut out = vec![Command::RemoveInventoryItems(links)];
    out.extend(renumber_slot_updates(&surviving, &affected));
    out
}

/// The wear-set the legacy `AgentIsNowWearing` should carry after wearing
/// `item`: the current set with the same slot **replaced** (`add == false`, the
/// Wear action and any body part) or with the item **added alongside**
/// (`add == true`, the clothing Add action).
pub(crate) fn wear_set(current: &[Wearable], item: &ItemInfo, add: bool) -> Vec<Wearable> {
    let slot = wearable_type_of(item);
    let mut set: Vec<Wearable> = current.to_vec();
    if !add {
        set.retain(|worn| worn.wearable_type != slot);
    }
    set.push(Wearable {
        item_id: item.item_id,
        asset_id: None,
        wearable_type: slot,
    });
    set
}

/// The wear-set after taking `item` off: the current set without it.
pub(crate) fn take_off_set(current: &[Wearable], item: InventoryKey) -> Vec<Wearable> {
    current
        .iter()
        .copied()
        .filter(|worn| worn.item_id != item)
        .collect()
}

/// The commands that wear `item` (an object → attach; a wearable → the legacy
/// wear-set update plus a re-read). `add` keeps what is already worn alongside.
/// Shared by the context menu and a drag-drop onto the own avatar.
pub(crate) fn wear_commands(
    item: &ItemInfo,
    own_agent: Option<AgentKey>,
    current_wearables: &[Wearable],
    add: bool,
) -> Vec<Command> {
    match item.inv_type {
        InventoryType::Object | InventoryType::Attachment => {
            vec![Command::RezAttachment(sl_client_bevy::RezAttachment {
                item_id: item.item_id,
                owner_id: own_agent.map_or_else(Uuid::nil, |agent| agent.uuid()),
                attachment_point: sl_client_bevy::AttachmentPoint::Default,
                mode: if add {
                    sl_client_bevy::AttachmentMode::Add
                } else {
                    sl_client_bevy::AttachmentMode::Replace
                },
                name: item.name.clone(),
                description: item.description.clone(),
            })]
        }
        InventoryType::Wearable => vec![
            Command::SetWearing(wear_set(current_wearables, item, add)),
            Command::RequestWearables,
        ],
        _other => Vec::new(),
    }
}

// ---------------------------------------------------------------------------
// Opening: right-click on a row / the list background.
// ---------------------------------------------------------------------------

/// The conditions common to **every** selected row: the intersection, in
/// the first row's order — the reference's multi-select gating (Delete only
/// when everything is deletable, the type blocks only on a uniform
/// selection). A multi-selection additionally withholds the single-row
/// affordances (rename).
pub(crate) fn intersect_conditions(sets: &[Vec<&'static str>]) -> Vec<&'static str> {
    let Some(first) = sets.first() else {
        return Vec::new();
    };
    let multi = sets.len() > 1;
    first
        .iter()
        .copied()
        .filter(|condition| sets.iter().all(|set| set.contains(condition)))
        .filter(|condition| !(multi && matches!(*condition, CAN_RENAME | ATTACHMENT_TOUCHABLE)))
        .collect()
}

/// Whether RLV leaves the item menu's `condition` standing for `item`: worn
/// Touch answers to `canTouch` on the attachment (`enable_attachment_touch`),
/// Restore to World to placing in the world (`@rez`, `@interact`), Take Off
/// and Detach to the locks holding the item on; every other entry is the
/// item's own business.
fn rlv_leaves_item_entry(
    condition: &str,
    item: &ItemInfo,
    attachments: &AttachmentLookup,
    rlv: &RlvGate,
) -> bool {
    match condition {
        ATTACHMENT_TOUCHABLE => worn_touch_allowed(item, attachments, rlv),
        CAN_RESTORE_TO_WORLD => rlv.allows(|rlv| rlv.can_rez_in_world()),
        REMOVABLE => rlv.allows_take_off(worn_item_id(item)),
        _other => true,
    }
}

/// Whether RLV lets a worn `item`'s attachment be touched from its row — no
/// surface under a cursor, so the pick offset is the object's centre.
fn worn_touch_allowed(item: &ItemInfo, attachments: &AttachmentLookup, rlv: &RlvGate) -> bool {
    let Some(root) = touchable_worn_attachment(attachments, item) else {
        return false;
    };
    rlv.allows(|actions| {
        rlv.object(root)
            .is_some_and(|object| actions.can_touch(&object, [0.0; 3]))
    })
}

/// Resolve one row key to its snapshot and condition set. `None` when the
/// key cannot be resolved in the model (e.g. a Recent entry whose folder is
/// not loaded).
fn resolve_row_target(
    key: RowKey,
    model: &InventoryModel,
    clipboard: &InventoryClipboard,
    worn: &WornAttachments,
    gestures: &ActiveGestures,
    attachments: &AttachmentLookup,
    in_membership_tab: bool,
) -> Option<(MenuTarget, Vec<&'static str>)> {
    let clipboard_has_entry = clipboard.entry.is_some();
    match key {
        RowKey::Folder(key) => {
            let info = model.folder_info(key)?.clone();
            let subtree = model.subtree_items(key);
            let facts = FolderMenuFacts {
                clipboard_has_entry,
                has_wearables: subtree.iter().any(|item| is_outfit_item(item)),
                has_worn: subtree.iter().any(|item| {
                    is_worn(item, model.worn_wearables(), model.cof_items(), &worn.items)
                }),
                has_calling_cards: subtree
                    .iter()
                    .any(|item| item.inv_type == InventoryType::CallingCard),
                // Library / Trash placement: the same reading the keyboard
                // shortcut takes, so both delete paths agree.
                ..folder_delete_facts(model, &info)
            };
            let conditions = folder_conditions(&info, facts);
            Some((MenuTarget::Folder(info), conditions))
        }
        RowKey::Item(key) => {
            let info = model.find_item(key)?.clone();
            let facts = ItemMenuFacts {
                clipboard_has_entry,
                worn: is_worn(
                    &info,
                    model.worn_wearables(),
                    model.cof_items(),
                    &worn.items,
                ),
                touchable_attachment: touchable_worn_attachment(attachments, &info).is_some(),
                gesture_active: gestures.items.contains(&info.item_id),
                in_membership_tab,
                ..item_delete_facts(model, &info)
            };
            let conditions = item_conditions(&info, facts);
            Some((MenuTarget::Item(info), conditions))
        }
    }
}

/// Every fact a context menu's conditions are drawn from, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the model the rows resolve
/// through, the cut / copy clipboard, the tracked worn set, the gestures
/// currently active, and the scene objects plus our own agent that say whether
/// a worn attachment can be touched.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub(crate) struct InventoryMenuFacts<'w, 's> {
    /// The inventory model every row resolves through.
    pub(crate) model: Res<'w, InventoryModel>,
    /// The cut / copy clipboard, for the Paste conditions.
    pub(crate) clipboard: Res<'w, InventoryClipboard>,
    /// The tracked worn set, for Wear / Take Off.
    pub(crate) worn: Res<'w, WornAttachments>,
    /// The gestures currently active, for Activate / Deactivate.
    pub(crate) gestures: Res<'w, ActiveGestures>,
    /// The scene's objects, for Touch on a worn attachment.
    pub(crate) objects: Res<'w, crate::world_api::ObjectState>,
    /// The avatars, which say whose avatar an attachment hangs off.
    pub(crate) avatars: Res<'w, crate::world_api::AvatarState>,
    /// Our own agent, the wearer Touch looks the attachment up on.
    pub(crate) identity: Res<'w, SlIdentity>,
    /// What RLV leaves of Touch and Restore to World.
    pub(crate) rlv: RlvGate<'w, 's>,
    /// The listings, for the marketplace entries.
    pub(crate) market: crate::marketplace::MarketMenuFacts<'w>,
}

/// What a right-click leaves behind, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the selection the click may
/// have moved, and the target stash the menu actions read.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub(crate) struct InventoryMenuPick<'w> {
    /// The selection, which an out-of-selection right-click replaces.
    pub(crate) selection: ResMut<'w, InventorySelection>,
    /// What the opened menu will act on.
    pub(crate) target: ResMut<'w, InventoryMenuTarget>,
}

/// Resolve a set of row keys (the clicked row, or the whole selection) to
/// snapshots + intersected conditions and open the matching context menu —
/// shared by the tree rows and the gallery tiles. An all-folder selection
/// opens the folder menu; anything else the item menu. Returns `None` when
/// nothing resolved.
pub(crate) fn open_inventory_context_menu(
    keys: &[RowKey],
    at: Vec2,
    facts: &InventoryMenuFacts,
    in_membership_tab: bool,
    pick: &mut InventoryMenuPick,
    menus: &mut MessageWriter<OpenContextMenu>,
) -> Option<()> {
    let mut snapshots = Vec::new();
    let mut condition_sets = Vec::new();
    let attachments = AttachmentLookup {
        objects: &facts.objects,
        avatars: &facts.avatars,
        agent: facts.identity.agent_id,
    };
    for &key in keys {
        if let Some((snapshot, mut conditions)) = resolve_row_target(
            key,
            &facts.model,
            &facts.clipboard,
            &facts.worn,
            &facts.gestures,
            &attachments,
            in_membership_tab,
        ) {
            if let MenuTarget::Item(item) = &snapshot {
                conditions.retain(|condition| {
                    rlv_leaves_item_entry(condition, item, &attachments, &facts.rlv)
                });
            }
            if let Some(data) = facts.market.data.as_deref() {
                let market = crate::marketplace::menu_conditions(
                    key,
                    &facts.model,
                    &facts.worn,
                    data,
                    facts.market.logging(),
                );
                if market.block_new_folder {
                    conditions.retain(|&condition| condition != CAN_CREATE);
                }
                // The listing entries act on one row (the reference greys
                // them for a multiple selection); Copy / Move take many.
                conditions.extend(market.add.into_iter().filter(|&condition| {
                    keys.len() == 1
                        || matches!(
                            condition,
                            crate::marketplace::MARKET_CAN_SEND
                                | crate::marketplace::MARKET_CAN_SEND_NOW
                        )
                }));
            }
            snapshots.push(snapshot);
            condition_sets.push(conditions);
        }
    }
    if snapshots.is_empty() {
        return None;
    }
    let all_folders = snapshots
        .iter()
        .all(|snapshot| matches!(snapshot, MenuTarget::Folder(_)));
    let menu = if all_folders {
        &INVENTORY_FOLDER_MENU
    } else {
        &INVENTORY_ITEM_MENU
    };
    let conditions = intersect_conditions(&condition_sets);
    pick.target.targets = snapshots;
    menus.write(OpenContextMenu {
        menu,
        at,
        element: INVENTORY_MENU_ELEMENT,
        conditions,
    });
    Some(())
}

/// A right-click on a pooled inventory row: resolve the row it currently
/// presents and open the matching context menu at the pointer.
pub(crate) fn on_row_context(
    mut press: On<PointerPress>,
    rows: Query<&VirtualRow>,
    view: Res<InventoryView>,
    state: Res<crate::inventory::InventoryState>,
    facts: InventoryMenuFacts,
    mut pick: InventoryMenuPick,
    mut menus: MessageWriter<OpenContextMenu>,
) {
    if press.button != PointerButton::Secondary {
        return;
    }
    let Ok(row) = rows.get(press.entity) else {
        return;
    };
    let Some(index) = row.index else {
        return;
    };
    let Some(display) = view.rows().get(index) else {
        return;
    };
    // Consume the press so the viewport's background handler does not also open
    // the root menu underneath this row's.
    press.propagate(false);
    // The usual list semantics: a right-click on an unselected row selects it;
    // a right-click **inside** the selection keeps it, and the menu acts on
    // the whole selection.
    if !pick.selection.contains(display.key()) {
        pick.selection.select_single(display.key(), index);
    }
    let keys = if pick.selection.count() > 1 {
        pick.selection.keys_in_view_order(view.rows())
    } else {
        vec![display.key()]
    };
    let _opened = open_inventory_context_menu(
        &keys,
        press.pointer.position,
        &facts,
        state.tab().is_membership(),
        &mut pick,
        &mut menus,
    );
}

/// A right-click on the list's empty background: target the agent's root
/// folder ("My Inventory"), the reference's top-level New Folder / Paste menu.
pub(crate) fn on_viewport_context(
    press: On<PointerPress>,
    model: Res<InventoryModel>,
    clipboard: Res<InventoryClipboard>,
    mut target: ResMut<InventoryMenuTarget>,
    mut menus: MessageWriter<OpenContextMenu>,
) {
    if press.button != PointerButton::Secondary {
        return;
    }
    let Some(root) = model.agent_root() else {
        return;
    };
    let Some(info) = model.folder_info(root).cloned() else {
        return;
    };
    let conditions = folder_conditions(
        &info,
        FolderMenuFacts {
            clipboard_has_entry: clipboard.entry.is_some(),
            ..FolderMenuFacts::default()
        },
    );
    target.targets = vec![MenuTarget::Folder(info)];
    menus.write(OpenContextMenu {
        menu: &INVENTORY_FOLDER_MENU,
        at: press.pointer.position,
        element: INVENTORY_MENU_ELEMENT,
        conditions,
    });
}

// ---------------------------------------------------------------------------
// Dispatch: a picked entry → session commands.
// ---------------------------------------------------------------------------

/// The folder a paste / create targets for a given menu target: the folder row
/// itself, or the containing folder of an item row.
const fn destination_folder(target: &MenuTarget) -> InventoryFolderKey {
    match target {
        MenuTarget::Folder(info) => info.folder_id,
        MenuTarget::Item(info) => info.folder_id,
    }
}

/// The commands a **paste** issues for the clipboard entry into `dest`, plus
/// the folders to re-query afterwards. A Copy entry copies (`CopyInventoryItem`
/// — the reply's bulk update refreshes the destination); a Cut entry moves.
/// Pure, so the copy-vs-move and refresh choices are testable.
pub(crate) fn paste_commands(
    mode: ClipboardMode,
    entry: &MenuTarget,
    dest: InventoryFolderKey,
    own_agent: Option<AgentKey>,
) -> (Vec<Command>, Vec<InventoryFolderKey>) {
    match (mode, entry) {
        (ClipboardMode::Copy, MenuTarget::Item(item)) => {
            let owner = match item.owner {
                sl_client_bevy::OwnerKey::Agent(agent) => agent,
                _other => own_agent.unwrap_or_else(|| AgentKey::from(Uuid::nil())),
            };
            (
                vec![Command::CopyInventoryItem {
                    old_agent_id: owner,
                    old_item_id: item.item_id,
                    new_folder_id: dest,
                    new_name: String::new(),
                }],
                // The new item arrives via the bulk-update reply, which the
                // ingest already re-queries; nothing to refresh eagerly.
                Vec::new(),
            )
        }
        (ClipboardMode::Cut, MenuTarget::Item(item)) => (
            vec![Command::MoveInventoryItem {
                item_id: item.item_id,
                folder_id: dest,
                new_name: String::new(),
            }],
            vec![item.folder_id, dest],
        ),
        (ClipboardMode::Cut, MenuTarget::Folder(folder)) => (
            vec![
                Command::MoveInventoryFolder {
                    folder_id: folder.folder_id,
                    parent_id: dest,
                },
                Command::QueryInventoryFolders,
            ],
            Vec::new(),
        ),
        // A folder deep-copy is not wired (its menu entry is a placeholder), so
        // a copied folder can never be in the clipboard.
        (ClipboardMode::Copy, MenuTarget::Folder(_folder)) => (Vec::new(), Vec::new()),
    }
}

/// Write a COF-link batch and refresh the COF page (a no-op for an empty
/// batch or a grid without a located COF).
pub(crate) fn write_cof_commands(
    model: &InventoryModel,
    batch: Vec<Command>,
    commands: &mut MessageWriter<SlCommand>,
) {
    if batch.is_empty() {
        return;
    }
    for command in batch {
        commands.write(SlCommand(command));
    }
    if let Some(cof) = model.cof_key() {
        query_folder_page(cof, commands);
    }
}

/// `item` itself, or the item a link names when the mirror has it loaded
/// (`getLinkedItem`); `None` for a link whose target is not loaded.
fn linked_item<'model>(
    model: &'model InventoryModel,
    item: &'model ItemInfo,
) -> Option<&'model ItemInfo> {
    if item.asset_type == AssetType::Other(ASSET_CODE_LINK) {
        model.find_item(InventoryKey::from(item.asset_id))
    } else {
        Some(item)
    }
}

/// The gestures among an outfit folder's `items`, links resolved to the
/// gestures they name, each once (`getDescendentsOfAssetType(…, AT_GESTURE)`
/// with `getLinkedUUID`).
fn outfit_gestures(model: &InventoryModel, items: &[ItemInfo]) -> Vec<ItemInfo> {
    let mut out: Vec<ItemInfo> = Vec::new();
    for item in items {
        if let Some(target) = linked_item(model, item)
            && target.inv_type == InventoryType::Gesture
            && !out.iter().any(|known| known.item_id == target.item_id)
        {
            out.push(target.clone());
        }
    }
    out
}

/// The gestures the Current Outfit Folder links.
fn cof_gestures(model: &InventoryModel) -> Vec<InventoryKey> {
    outfit_gestures(model, model.cof_items())
        .into_iter()
        .map(|gesture| gesture.item_id)
        .collect()
}

/// Ask the gesture runtime to activate an outfit's `gestures` together.
fn activate_outfit_gestures(
    gestures: &[ItemInfo],
    outfits: &mut MessageWriter<crate::intents::ActivateGesturesOfOutfit>,
) {
    if gestures.is_empty() {
        return;
    }
    outfits.write(crate::intents::ActivateGesturesOfOutfit {
        gestures: gestures
            .iter()
            .map(|gesture| (gesture.item_id, AssetKey::from(gesture.asset_id)))
            .collect(),
    });
}

/// Turn the gestures `item_ids` off (`LLGestureMgr::deactivateGesture`): tell
/// the grid, and drop their links from the Current Outfit Folder, as the
/// reference does for a gesture an outfit brought.
pub fn deactivate_gestures(
    model: &InventoryModel,
    item_ids: Vec<InventoryKey>,
    commands: &mut MessageWriter<SlCommand>,
) {
    if item_ids.is_empty() {
        return;
    }
    let unlink = cof_remove_link_commands(&cof_links_with_slots(model), &item_ids);
    commands.write(SlCommand(Command::DeactivateGestures { item_ids }));
    write_cof_commands(model, unlink, commands);
}

/// What a whole-outfit wear needs to know about the wearer beside the
/// inventory: the attachments and gestures it has on now, and who it is.
#[derive(Debug, Clone, Copy)]
pub(crate) struct OutfitWearer<'a> {
    /// The inventory item ids of the attachments worn now.
    pub(crate) worn_attachments: &'a HashSet<InventoryKey>,
    /// The inventory item ids of the gestures active now.
    pub(crate) active_gestures: &'a HashSet<InventoryKey>,
    /// Our own agent, the owner the attachment requests name.
    pub(crate) own_agent: Option<AgentKey>,
}

/// **Replace the current outfit** with the folder `folder`'s loaded subtree
/// (the reference's `wearInventoryCategoryOnAvatar(…, append = false)`): the
/// wear-set and attachment commands of [`outfit_replace_commands`], the old
/// outfit's gestures turned off, and the Current Outfit Folder rewritten to
/// the new outfit, whose gestures are then activated together. Shared by the
/// inventory's Replace Current Outfit and the Character Tests' outfit wears
/// ([`crate::wear_outfit_by_name`]).
pub(crate) fn replace_outfit(
    model: &InventoryModel,
    folder: InventoryFolderKey,
    wearer: OutfitWearer<'_>,
    commands: &mut MessageWriter<SlCommand>,
    gesture_outfits: &mut MessageWriter<crate::intents::ActivateGesturesOfOutfit>,
) {
    let items: Vec<ItemInfo> = model.subtree_items(folder).into_iter().cloned().collect();
    let (batch, _now_worn, no_longer_worn) = outfit_replace_commands(
        &items,
        model.worn_wearables(),
        model.cof_items(),
        wearer.worn_attachments,
        wearer.own_agent,
    );
    for command in batch {
        commands.write(SlCommand(command));
    }
    // The outfit's gestures replace the ones the COF links: those not in the
    // new outfit are turned off, and their links go with the rest
    // (`LLAppearanceMgr::updateCOF`).
    let new_gestures = outfit_gestures(model, &items);
    let old_gestures: Vec<InventoryKey> = cof_gestures(model)
        .into_iter()
        .filter(|old| !new_gestures.iter().any(|new| new.item_id == *old))
        .collect();
    let mut removed_links = no_longer_worn;
    removed_links.extend(old_gestures.iter().copied());
    let active_old: Vec<InventoryKey> = old_gestures
        .into_iter()
        .filter(|old| wearer.active_gestures.contains(old))
        .collect();
    if !active_old.is_empty() {
        commands.write(SlCommand(Command::DeactivateGestures {
            item_ids: active_old,
        }));
    }
    // Rewrite the COF: removed links out, the folder's outfit wearables and
    // gestures linked in (its attachments link as their objects arrive).
    let mut cof_batch = cof_remove_link_commands(&cof_links_with_slots(model), &removed_links);
    for item in items
        .iter()
        .filter(|item| is_outfit_item(item) && !is_attachment_item(item))
        .chain(new_gestures.iter())
    {
        cof_batch.extend(cof_wear_link_commands(
            model.cof_key(),
            &cof_links_with_slots(model),
            item,
            &[],
        ));
    }
    write_cof_commands(model, cof_batch, commands);
    activate_outfit_gestures(&new_gestures, gesture_outfits);
}

/// Link `item` into the Current Outfit Folder unless it is linked already
/// (the gestures window's Save to Current Outfit, `LLAppearanceMgr::addCOFItemLink`).
pub fn link_into_current_outfit(
    model: &InventoryModel,
    item: &ItemInfo,
    commands: &mut MessageWriter<SlCommand>,
) {
    let batch = cof_wear_link_commands(model.cof_key(), &cof_links_with_slots(model), item, &[]);
    write_cof_commands(model, batch, commands);
}

/// The eight stashes a menu action mutates, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the cut / copy clipboard,
/// the worn set and active gestures a Wear / Activate updates, the inline
/// rename a New Folder starts, and the four pending-operation stashes the
/// asynchronous actions leave their state in.
#[derive(bevy::ecs::system::SystemParam)]
struct InventoryStashes<'w> {
    /// The cut / copy clipboard.
    clipboard: ResMut<'w, InventoryClipboard>,
    /// The attachments on our avatar, which the outfit actions read.
    worn: Res<'w, WornAttachments>,
    /// The active gestures.
    gestures: ResMut<'w, ActiveGestures>,
    /// The inline rename a freshly created item starts in.
    rename: ResMut<'w, crate::inventory::InlineRename>,
    /// Who a share is waiting on a picker for.
    pending_share: ResMut<'w, PendingShare>,
    /// The item creations waiting on their `UpdateCreateInventoryItem`.
    pending_creations: ResMut<'w, PendingItemCreations>,
    /// The settings creations, likewise.
    settings_creations: ResMut<'w, PendingSettingsCreations>,
    /// The reveal a "Show in Main view" is waiting to perform.
    pending_reveal: ResMut<'w, crate::inventory::PendingReveal>,
    /// The deep copies waiting for their folders to exist.
    folder_copies: ResMut<'w, PendingFolderCopies>,
}

/// Everything a menu action raises or writes, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the ten message channels its
/// arms write, plus the two stores an action edits directly (the viewer settings
/// a toggle flips, and the system clipboard a Copy UUID fills).
#[derive(bevy::ecs::system::SystemParam)]
struct InventoryMenuOut<'w, 's> {
    /// Where a refusal's notice is raised.
    world: Commands<'w, 's>,
    /// The window's own UI actions (refresh, scroll-to, …).
    ui_actions: MessageWriter<'w, crate::inventory::InventoryUiAction>,
    /// An IM conversation.
    conversations: MessageWriter<'w, OpenConversation>,
    /// An ad-hoc conference.
    conferences: MessageWriter<'w, StartConference>,
    /// The shared avatar picker, for Share.
    picker_opens: MessageWriter<'w, crate::intents::OpenAvatarPicker>,
    /// The item preview floater.
    previews: MessageWriter<'w, crate::inventory_properties::OpenItemPreview>,
    /// The item properties floater.
    properties: MessageWriter<'w, crate::inventory_properties::OpenItemProperties>,
    /// The wire.
    commands: MessageWriter<'w, SlCommand>,
    /// The wearable editor.
    wearable_editor: MessageWriter<'w, crate::inventory::OpenWearableEditor>,
    /// The material editor.
    material_editor: MessageWriter<'w, crate::inventory::OpenMaterialEditor>,
    /// The landmark's About Land floater.
    landmark_opens: MessageWriter<'w, crate::inventory::OpenAboutLandmark>,
    /// A gesture's Play.
    gesture_plays: MessageWriter<'w, crate::intents::PlayGesture>,
    /// An outfit's gestures, activated together.
    gesture_outfits: MessageWriter<'w, crate::intents::ActivateGesturesOfOutfit>,
    /// The `#AO` folder's Cleanup broken Links.
    ao_cleanups: MessageWriter<'w, CleanupBrokenLinks>,
    /// The viewer settings a menu toggle flips.
    settings: ResMut<'w, crate::settings::ViewerSettings>,
    /// The system clipboard a Copy UUID fills, absent on a headless host.
    system_clipboard: Option<ResMut<'w, bevy::clipboard::Clipboard>>,
    /// Alerts from the notification catalogue.
    notify: MessageWriter<'w, sl_viewer_notifications::ShowNotification>,
}

/// The read-only sources a menu action resolves against, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the inventory model, our own
/// agent, the avatar asset library a new wearable's defaults come from, and
/// which settings asset types this grid supports.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct MenuActionContext<'w, 's> {
    /// What RLV leaves of teleporting, touching and rezzing.
    rlv: RlvGate<'w, 's>,
    /// The inventory model every target resolves through.
    model: Res<'w, InventoryModel>,
    /// Our own agent, the owner of anything created.
    identity: Res<'w, SlIdentity>,
    /// The avatar asset library a new wearable's default params come from.
    library: Option<Res<'w, crate::avatar_assets::AvatarAssetLibrary>>,
    /// Which settings asset types this grid supports.
    settings_support: Res<'w, SettingsInventorySupport>,
    /// Whether this region is OpenSim, for Restore to Last Position's guard.
    region_grid: Res<'w, RegionIsOpenSim>,
    /// The scene's objects, where Touch finds a worn attachment.
    objects: Res<'w, crate::world_api::ObjectState>,
    /// The avatars, which say whose avatar an attachment hangs off.
    avatars: Res<'w, crate::world_api::AvatarState>,
    /// The listings, whose deletes the marketplace confirms first.
    market: Option<Res<'w, crate::marketplace::MarketplaceData>>,
}

/// What Purge sends for `targets`, rows in the Trash: one batch removal for
/// the whole selection, and the folders to read again once the session has
/// dropped what it removes — the folder of each purged item and the parent
/// of each purged folder, each once. A complete page of a purged folder's
/// parent is what prunes the folder from the tree, as a refreshed folder
/// list only ever adds.
fn purge_commands(targets: &[MenuTarget]) -> (Vec<Command>, Vec<InventoryFolderKey>) {
    let mut item_ids = Vec::new();
    let mut folder_ids = Vec::new();
    let mut refresh = Vec::new();
    for target_row in targets {
        match target_row {
            MenuTarget::Item(item) => {
                item_ids.push(item.item_id);
                refresh.push(item.folder_id);
            }
            MenuTarget::Folder(folder) => {
                folder_ids.push(folder.folder_id);
                refresh.extend(folder.parent_id);
            }
        }
    }
    refresh.sort_unstable();
    refresh.dedup();
    let removal = match (item_ids.is_empty(), folder_ids.is_empty()) {
        (true, true) => Vec::new(),
        (false, true) => vec![Command::RemoveInventoryItems(item_ids)],
        (true, false) => vec![
            Command::RemoveInventoryFolders(folder_ids),
            Command::QueryInventoryFolders,
        ],
        (false, false) => vec![
            Command::RemoveInventoryObjects {
                folder_ids,
                item_ids,
            },
            Command::QueryInventoryFolders,
        ],
    };
    (removal, refresh)
}

/// Handle a picked inventory context-menu entry.
fn handle_inventory_menu_actions(
    mut actions: MessageReader<UiAction>,
    target: Res<InventoryMenuTarget>,
    context: MenuActionContext,
    stashes: InventoryStashes,
    floaters: Query<(Entity, &crate::floater::Floater)>,
    outputs: InventoryMenuOut,
) {
    let MenuActionContext {
        model,
        identity,
        library,
        settings_support,
        region_grid,
        objects,
        avatars,
        rlv,
        market,
    } = context;
    let InventoryStashes {
        mut clipboard,
        worn,
        mut gestures,
        mut rename,
        mut pending_share,
        mut pending_creations,
        mut settings_creations,
        mut pending_reveal,
        mut folder_copies,
    } = stashes;
    let InventoryMenuOut {
        mut ui_actions,
        mut conversations,
        mut conferences,
        mut picker_opens,
        mut previews,
        mut properties,
        mut commands,
        mut wearable_editor,
        mut material_editor,
        mut landmark_opens,
        mut gesture_plays,
        mut gesture_outfits,
        mut ao_cleanups,
        mut settings,
        mut system_clipboard,
        mut notify,
        mut world,
    } = outputs;
    for action in actions.read() {
        if action.element != INVENTORY_MENU_ELEMENT {
            continue;
        }
        let targets = target.targets.clone();
        let Some(menu_target) = targets.first().cloned() else {
            continue;
        };
        let dest = destination_folder(&menu_target);
        // Nothing in the Marketplace Listings is worn from there, listed or
        // not (the reference's AlertMerchantListingCannotWear).
        let wears = matches!(
            action.action,
            "wear-wearable"
                | "add-wearable"
                | "attach"
                | "attach-add"
                | "replace-outfit"
                | "add-to-outfit"
        );
        if wears
            && targets.iter().any(|target_row| match target_row {
                MenuTarget::Item(item) => crate::marketplace::item_in_listings(&model, item),
                MenuTarget::Folder(folder) => {
                    crate::marketplace::dest_in_listings(&model, folder.folder_id)
                }
            })
        {
            notify.write(sl_viewer_notifications::ShowNotification::new(
                "AlertMerchantListingCannotWear",
            ));
            continue;
        }
        match action.action {
            "share" => {
                // Share is a **menu** action, so there is no button entity to
                // name: the inventory window itself is the requester, which is
                // also the window the picker belongs to and closes with.
                let Some(window) = crate::floater::floater_panel(
                    &floaters,
                    crate::inventory::INVENTORY_FLOATER_ID,
                ) else {
                    continue;
                };
                pending_share.targets.clone_from(&targets);
                // The reference shares with several residents at once
                // (`give_inventory` opens the picker with `allow_multiple`).
                picker_opens.write(crate::intents::OpenAvatarPicker::many(
                    window,
                    SHARE_REQUESTER,
                ));
            }
            "open" => {
                for target_row in &targets {
                    if let MenuTarget::Item(item) = target_row {
                        previews.write(crate::inventory_properties::OpenItemPreview {
                            item: item.clone(),
                        });
                    }
                }
            }
            "properties" => {
                if let MenuTarget::Item(item) = &menu_target {
                    properties.write(crate::inventory_properties::OpenItemProperties {
                        item: item.clone(),
                    });
                }
            }
            "about-landmark" => {
                if let MenuTarget::Item(item) = &menu_target
                    && item.inv_type == InventoryType::Landmark
                {
                    landmark_opens.write(crate::inventory::OpenAboutLandmark {
                        item: item.clone(),
                        notecard: None,
                    });
                }
            }
            "show-in-main" => {
                // From the flat Worn / Recent tab: reveal the item where it
                // really lives. The inventory module switches to the Everything
                // tree, expands the item's ancestor folders and scrolls it into
                // view ([`crate::inventory::apply_pending_reveal`]).
                if let MenuTarget::Item(item) = &menu_target {
                    pending_reveal.request(item.item_id);
                }
            }
            "edit-wearable" => {
                if let MenuTarget::Item(item) = &menu_target {
                    wearable_editor
                        .write(crate::inventory::OpenWearableEditor { item: item.clone() });
                }
            }
            "edit-settings" => {
                // The same route the Open action takes for a settings item —
                // the editor is the preview.
                if let MenuTarget::Item(item) = &menu_target {
                    previews
                        .write(crate::inventory_properties::OpenItemPreview { item: item.clone() });
                }
            }
            "edit-material" => {
                if let MenuTarget::Item(item) = &menu_target {
                    material_editor.write(crate::inventory::OpenMaterialEditor {
                        item: item.clone(),
                        notecard: None,
                    });
                }
            }
            "copy-asset-uuid" => {
                if let MenuTarget::Item(item) = &menu_target
                    && let Some(clipboard) = system_clipboard.as_deref_mut()
                {
                    // A failed clipboard write (headless run) is dropped.
                    let _set = clipboard.set_text(item.asset_id.to_string());
                }
            }
            "set-autoresponse-item" => {
                // Make this the item every autoresponse carries
                // ([`crate::world_api::SETTING_AUTORESPONSE_ITEM`]); the chat
                // preferences tab shows and clears it.
                if let MenuTarget::Item(item) = &menu_target {
                    settings.set_account(
                        crate::world_api::SETTING_AUTORESPONSE_ITEM,
                        sl_settings::SettingValue::String(item.item_id.to_string()),
                    );
                    settings.save_async();
                }
            }
            "rename" => {
                // The tree edits the label in place ([`crate::inventory`]'s
                // inline rename).
                rename.pending = Some(match &menu_target {
                    MenuTarget::Item(item) => RowKey::Item(item.item_id),
                    MenuTarget::Folder(folder) => RowKey::Folder(folder.folder_id),
                });
            }
            "cut" => {
                clipboard.entry = Some((ClipboardMode::Cut, targets.clone()));
            }
            "copy" => {
                clipboard.entry = Some((ClipboardMode::Copy, targets.clone()));
                // A copied folder prefetches its subtree, so the deep copy a
                // later paste plans over sees the contents (the session's
                // fetcher dedupes and serves repeats from its cache).
                for target_row in &targets {
                    if let MenuTarget::Folder(folder) = target_row {
                        for sub in model.subtree_folders(folder.folder_id) {
                            query_folder_page(sub, &mut commands);
                        }
                    }
                }
            }
            "paste" => {
                if let Some((mode, entries)) = clipboard.entry.clone().filter(|(_mode, entries)| {
                    // A paste into or out of the Marketplace Listings is
                    // the marketplace's ([`crate::marketplace`]).
                    !crate::marketplace::drop_involves_listings(&model, entries, dest)
                }) {
                    for entry in &entries {
                        if let (ClipboardMode::Copy, MenuTarget::Folder(folder)) = (mode, entry) {
                            // A copied folder pastes as a recursive deep copy.
                            commands.write(SlCommand(begin_deep_copy(
                                folder.folder_id,
                                &folder.name,
                                dest,
                                identity.agent_id,
                                &mut folder_copies,
                            )));
                            commands.write(SlCommand(Command::QueryInventoryFolders));
                            query_folder_page(dest, &mut commands);
                        } else {
                            let (paste, refresh) =
                                paste_commands(mode, entry, dest, identity.agent_id);
                            for command in paste {
                                commands.write(SlCommand(command));
                            }
                            for folder in refresh {
                                query_folder_page(folder, &mut commands);
                            }
                        }
                    }
                    if mode == ClipboardMode::Cut {
                        clipboard.entry = None;
                    }
                }
            }
            "paste-link" => {
                // No link goes into the Marketplace Listings; the marketplace
                // says why.
                if let Some((_mode, entries)) = clipboard
                    .entry
                    .clone()
                    .filter(|_entry| !crate::marketplace::dest_in_listings(&model, dest))
                {
                    for entry in &entries {
                        let link = match entry {
                            MenuTarget::Item(item) => NewInventoryLink {
                                folder_id: dest,
                                linked_id: InventoryItemOrFolderKey::Item(item.item_id),
                                // `AT_LINK` (24): an item link.
                                link_type: AssetType::Other(24),
                                inv_type: item.inv_type,
                                name: item.name.clone(),
                                description: String::new(),
                            },
                            MenuTarget::Folder(folder) => NewInventoryLink {
                                folder_id: dest,
                                linked_id: InventoryItemOrFolderKey::Folder(folder.folder_id),
                                // `AT_LINK_FOLDER` (25): a folder link.
                                link_type: AssetType::Other(25),
                                inv_type: InventoryType::Category,
                                name: folder.name.clone(),
                                description: String::new(),
                            },
                        };
                        commands.write(SlCommand(Command::LinkInventoryItem(link)));
                    }
                }
            }
            "delete" => {
                // Deleting a listing, or something of a listed one, waits for
                // the marketplace's confirmation.
                let confirmed_by_market = market.as_deref().is_some_and(|data| {
                    crate::marketplace::delete_involves_listings(&model, &worn, data, &targets)
                });
                if let Some(trash) = model
                    .folder_by_type(FolderType::Trash)
                    .filter(|_trash| !confirmed_by_market)
                {
                    for target_row in &targets {
                        match target_row {
                            MenuTarget::Item(item) => {
                                commands.write(SlCommand(Command::MoveInventoryItem {
                                    item_id: item.item_id,
                                    folder_id: trash,
                                    new_name: String::new(),
                                }));
                                query_folder_page(item.folder_id, &mut commands);
                            }
                            MenuTarget::Folder(folder) => {
                                commands.write(SlCommand(Command::MoveInventoryFolder {
                                    folder_id: folder.folder_id,
                                    parent_id: trash,
                                }));
                                commands.write(SlCommand(Command::QueryInventoryFolders));
                            }
                        }
                    }
                    query_folder_page(trash, &mut commands);
                }
            }
            "purge" => {
                let (removal, refresh) = purge_commands(&targets);
                for command in removal {
                    commands.write(SlCommand(command));
                }
                for folder in refresh {
                    query_folder_page(folder, &mut commands);
                }
            }
            "restore" => {
                // The wire does not record where a trashed row came from; the
                // reference restores to the type's system folder
                // (`LLItemBridge::restoreItem` via `findCategoryUUIDForType`),
                // falling back to the agent root.
                for target_row in &targets {
                    match target_row {
                        MenuTarget::Item(item) => {
                            // A snapshot restores to the Photo Album, not Textures
                            // (the reference's `IT_SNAPSHOT` special case).
                            let wanted = if item.inv_type == InventoryType::Snapshot {
                                FolderType::SnapshotCategory
                            } else {
                                // Restore Item (`LLItemBridge::restoreItem`):
                                // the wire does not record where a trashed
                                // item used to live.
                                FolderType::default_for(item.asset_type)
                            };
                            let dest = if wanted == FolderType::None {
                                model.agent_root()
                            } else {
                                model.folder_by_type(wanted).or_else(|| model.agent_root())
                            };
                            if let Some(dest) = dest {
                                commands.write(SlCommand(Command::MoveInventoryItem {
                                    item_id: item.item_id,
                                    folder_id: dest,
                                    new_name: String::new(),
                                }));
                                query_folder_page(item.folder_id, &mut commands);
                                query_folder_page(dest, &mut commands);
                            }
                        }
                        MenuTarget::Folder(folder) => {
                            // A folder has no typed home; it restores to the root.
                            if let Some(root) = model.agent_root() {
                                commands.write(SlCommand(Command::MoveInventoryFolder {
                                    folder_id: folder.folder_id,
                                    parent_id: root,
                                }));
                                commands.write(SlCommand(Command::QueryInventoryFolders));
                            }
                        }
                    }
                }
            }
            "empty-trash" => {
                if let Some(trash) = model.folder_by_type(FolderType::Trash) {
                    commands.write(SlCommand(Command::PurgeInventoryDescendents(trash)));
                    commands.write(SlCommand(Command::QueryInventoryFolders));
                    query_folder_page(trash, &mut commands);
                }
            }
            "cleanup-broken-links" => {
                if let MenuTarget::Folder(folder) = &menu_target {
                    ao_cleanups.write(CleanupBrokenLinks {
                        folder: folder.folder_id,
                    });
                }
            }
            "empty-lost-and-found" => {
                if let Some(lost) = model.folder_by_type(FolderType::LostAndFound) {
                    commands.write(SlCommand(Command::PurgeInventoryDescendents(lost)));
                    commands.write(SlCommand(Command::QueryInventoryFolders));
                    query_folder_page(lost, &mut commands);
                }
            }
            "new-folder" | "new-script" | "new-notecard" | "new-gesture" | "new-shirt"
            | "new-pants" | "new-shoes" | "new-socks" | "new-jacket" | "new-skirt"
            | "new-gloves" | "new-undershirt" | "new-underpants" | "new-alpha" | "new-tattoo"
            | "new-universal" | "new-physics" | "new-shape" | "new-skin" | "new-hair"
            | "new-eyes" | "new-sky" | "new-water" | "new-daycycle" => {
                dispatch_create(
                    action.action,
                    dest,
                    identity.agent_id,
                    library.as_ref().map(|library| library.params()),
                    *settings_support,
                    CreateSinks {
                        pending_creations: &mut pending_creations,
                        settings_creations: &mut settings_creations,
                        commands: &mut commands,
                        ui_actions: &mut ui_actions,
                        rename: &mut rename,
                    },
                );
            }
            "restore-to-world" => {
                // The reference's `LLItemBridge::restoreToWorld`: the object
                // goes back where it was last rezzed, the simulator deciding
                // the rest (a no-copy one leaves the inventory).
                if !rlv.allows(|rlv| rlv.can_rez_in_world()) {
                    info!("inventory: RLV forbids rezzing");
                    continue;
                }
                for target_row in &targets {
                    if let MenuTarget::Item(item) = target_row {
                        if restore_refused(item, region_grid.0) {
                            notify.write(sl_viewer_notifications::ShowNotification::new(
                                "CantRestoreToWorldNoCopy",
                            ));
                            continue;
                        }
                        commands.write(SlCommand(Command::RezRestoreToWorld {
                            item: crate::inventory_drag::restore_item(item),
                        }));
                        query_folder_page(item.folder_id, &mut commands);
                    }
                }
            }
            "teleport" => {
                if let MenuTarget::Item(item) = &menu_target
                    && rlv.check_landmark_teleport(&mut world)
                {
                    commands.write(SlCommand(Command::TeleportViaLandmark {
                        landmark: Some(AssetKey::from(item.asset_id)),
                    }));
                }
            }
            "send-im" => {
                if let MenuTarget::Item(item) = &menu_target {
                    // A calling card names its person as the item's creator.
                    conversations.write(OpenConversation {
                        key: ConversationKey::Direct(item.creator_id),
                    });
                }
            }
            "start-conference" => {
                // The selected calling cards, or every calling card in the
                // selected folder's loaded subtree — the reference's two
                // `Inventory.BeginIMSession` parameters ("selected" and
                // "everyone"), which are the same verb over a different set.
                let mut guests: Vec<AgentKey> = Vec::new();
                for target_row in &targets {
                    match target_row {
                        MenuTarget::Item(item) if item.inv_type == InventoryType::CallingCard => {
                            guests.push(item.creator_id);
                        }
                        MenuTarget::Folder(folder) => guests.extend(
                            model
                                .subtree_items(folder.folder_id)
                                .iter()
                                .filter(|item| item.inv_type == InventoryType::CallingCard)
                                .map(|item| item.creator_id),
                        ),
                        MenuTarget::Item(_other) => {}
                    }
                }
                conferences.write(StartConference::with(guests));
            }
            "play-gesture" => {
                // The reference's Play: an inactive gesture is activated
                // first (and told to the grid, as LLPreviewGesture does), then
                // played once loaded; a playing one stops.
                if let MenuTarget::Item(item) = &menu_target {
                    if gestures.items.insert(item.item_id) {
                        commands.write(SlCommand(Command::ActivateGestures {
                            gestures: vec![GestureActivation {
                                item_id: item.item_id,
                                asset_id: item.asset_id,
                            }],
                        }));
                    }
                    gesture_plays.write(crate::intents::PlayGesture {
                        item_id: item.item_id,
                        asset_id: item.asset_id.into(),
                    });
                }
            }
            "activate-gesture" => {
                let batch: Vec<GestureActivation> = targets
                    .iter()
                    .filter_map(|target_row| match target_row {
                        MenuTarget::Item(item) => Some(GestureActivation {
                            item_id: item.item_id,
                            asset_id: item.asset_id,
                        }),
                        MenuTarget::Folder(_folder) => None,
                    })
                    .collect();
                if !batch.is_empty() {
                    for activation in &batch {
                        gestures.items.insert(activation.item_id);
                    }
                    commands.write(SlCommand(Command::ActivateGestures { gestures: batch }));
                }
            }
            "deactivate-gesture" => {
                let item_ids: Vec<InventoryKey> = targets
                    .iter()
                    .filter_map(|target_row| match target_row {
                        MenuTarget::Item(item) => Some(item.item_id),
                        MenuTarget::Folder(_folder) => None,
                    })
                    .collect();
                if !item_ids.is_empty() {
                    for item_id in &item_ids {
                        gestures.items.remove(item_id);
                    }
                    deactivate_gestures(&model, item_ids, &mut commands);
                }
            }
            "wear-wearable" | "attach" => {
                for target_row in &targets {
                    if let MenuTarget::Item(item) = target_row {
                        for command in
                            wear_commands(item, identity.agent_id, model.worn_wearables(), false)
                        {
                            commands.write(SlCommand(command));
                        }
                        // Keep the COF authoritative: replace the slot's
                        // links with this item's. An attachment is linked when
                        // its object arrives instead ([`AttachmentCofSync`]).
                        if !is_attachment_item(item) {
                            let replaced = replaced_by_wear(model.worn_wearables(), item);
                            write_cof_commands(
                                &model,
                                cof_wear_link_commands(
                                    model.cof_key(),
                                    &cof_links_with_slots(&model),
                                    item,
                                    &replaced,
                                ),
                                &mut commands,
                            );
                        }
                    }
                }
            }
            "add-wearable" | "attach-add" => {
                for target_row in &targets {
                    if let MenuTarget::Item(item) = target_row {
                        for command in
                            wear_commands(item, identity.agent_id, model.worn_wearables(), true)
                        {
                            commands.write(SlCommand(command));
                        }
                        // An attachment is linked when its object arrives.
                        if !is_attachment_item(item) {
                            write_cof_commands(
                                &model,
                                cof_wear_link_commands(
                                    model.cof_key(),
                                    &cof_links_with_slots(&model),
                                    item,
                                    &[],
                                ),
                                &mut commands,
                            );
                        }
                    }
                }
            }
            "take-off" => {
                // One SetWearing without every taken-off layer.
                let mut set: Vec<Wearable> = model.worn_wearables().to_vec();
                let before = set.len();
                let mut removed = Vec::new();
                for target_row in &targets {
                    if let MenuTarget::Item(item) = target_row
                        && rlv.allows_take_off(worn_item_id(item))
                    {
                        set = take_off_set(&set, item.item_id);
                        removed.push(item.item_id);
                    }
                }
                if set.len() != before {
                    commands.write(SlCommand(Command::SetWearing(set)));
                    commands.write(SlCommand(Command::RequestWearables));
                }
                write_cof_commands(
                    &model,
                    cof_remove_link_commands(&cof_links_with_slots(&model), &removed),
                    &mut commands,
                );
            }
            "touch" => {
                // The reference's `handle_attachment_touch`: a touch aimed from
                // a row has no surface under a cursor, so it goes without one
                // (the object-centre form) to the attachment root.
                let attachments = AttachmentLookup {
                    objects: &objects,
                    avatars: &avatars,
                    agent: identity.agent_id,
                };
                if let MenuTarget::Item(item) = &menu_target
                    && let Some(local_id) = touchable_worn_attachment(&attachments, item)
                    && worn_touch_allowed(item, &attachments, &rlv)
                {
                    commands.write(SlCommand(Command::TouchObject {
                        local_id,
                        surface: None,
                    }));
                }
            }
            "detach" => {
                let mut removed = Vec::new();
                for target_row in &targets {
                    if let MenuTarget::Item(item) = target_row
                        && rlv.allows_take_off(worn_item_id(item))
                    {
                        commands.write(SlCommand(Command::DetachAttachmentIntoInventory {
                            item_id: item.item_id,
                        }));
                        removed.push(item.item_id);
                    }
                }
                write_cof_commands(
                    &model,
                    cof_remove_link_commands(&cof_links_with_slots(&model), &removed),
                    &mut commands,
                );
            }
            "replace-outfit" => {
                if let MenuTarget::Folder(folder) = &menu_target {
                    replace_outfit(
                        &model,
                        folder.folder_id,
                        OutfitWearer {
                            worn_attachments: &worn.items,
                            active_gestures: &gestures.items,
                            own_agent: identity.agent_id,
                        },
                        &mut commands,
                        &mut gesture_outfits,
                    );
                }
            }
            "add-to-outfit" => {
                if let MenuTarget::Folder(folder) = &menu_target {
                    let items: Vec<ItemInfo> = model
                        .subtree_items(folder.folder_id)
                        .into_iter()
                        .cloned()
                        .collect();
                    let (batch, _now_worn) =
                        outfit_add_commands(&items, model.worn_wearables(), identity.agent_id);
                    for command in batch {
                        commands.write(SlCommand(command));
                    }
                    // COF links: a replaced body part's link drops, every
                    // added outfit wearable links in (an attachment links as
                    // its object arrives).
                    let mut cof_batch = Vec::new();
                    for item in items
                        .iter()
                        .filter(|item| is_outfit_item(item) && !is_attachment_item(item))
                    {
                        let replaced = replaced_by_wear(model.worn_wearables(), item);
                        cof_batch.extend(cof_wear_link_commands(
                            model.cof_key(),
                            &cof_links_with_slots(&model),
                            item,
                            &replaced,
                        ));
                    }
                    // The folder's gestures link in and are activated
                    // together, turning off the similar ones.
                    let new_gestures = outfit_gestures(&model, &items);
                    for gesture in &new_gestures {
                        cof_batch.extend(cof_wear_link_commands(
                            model.cof_key(),
                            &cof_links_with_slots(&model),
                            gesture,
                            &[],
                        ));
                    }
                    write_cof_commands(&model, cof_batch, &mut commands);
                    activate_outfit_gestures(&new_gestures, &mut gesture_outfits);
                }
            }
            "remove-from-outfit" => {
                if let MenuTarget::Folder(folder) = &menu_target {
                    let items: Vec<ItemInfo> = model
                        .subtree_items(folder.folder_id)
                        .into_iter()
                        .cloned()
                        .collect();
                    let (batch, no_longer_worn) = outfit_remove_commands(
                        &items,
                        model.worn_wearables(),
                        model.cof_items(),
                        &worn.items,
                    );
                    for command in batch {
                        commands.write(SlCommand(command));
                    }
                    // Every removed item's COF link drops: the detached
                    // attachments plus the taken-off clothing layers.
                    let mut removed: Vec<InventoryKey> = no_longer_worn.clone();
                    for item in &items {
                        if item.inv_type == InventoryType::Wearable
                            && !wearable_type_of(item).is_body_part()
                            && is_worn(item, model.worn_wearables(), model.cof_items(), &worn.items)
                        {
                            removed.push(item.item_id);
                        }
                    }
                    // The folder's gestures are turned off and unlinked too
                    // (`LLAppearanceMgr::removeCOFItemLinks`' caller).
                    let folder_gestures: Vec<InventoryKey> = outfit_gestures(&model, &items)
                        .into_iter()
                        .map(|gesture| gesture.item_id)
                        .collect();
                    removed.extend(folder_gestures.iter().copied());
                    let active: Vec<InventoryKey> = folder_gestures
                        .into_iter()
                        .filter(|gesture| gestures.items.contains(gesture))
                        .collect();
                    if !active.is_empty() {
                        commands.write(SlCommand(Command::DeactivateGestures { item_ids: active }));
                    }
                    write_cof_commands(
                        &model,
                        cof_remove_link_commands(&cof_links_with_slots(&model), &removed),
                        &mut commands,
                    );
                }
            }
            // The Attach To ▸ / Attach To HUD ▸ submenus: the action names the
            // chosen point's wire id, and the attach **replaces** what is on
            // that point (the reference's bare-point-id semantics; Add-along
            // is the plain "Add" entry on the default point).
            other => {
                if let Some(point) = attach_point_of(other) {
                    // The first selected object replaces the point; any
                    // further selected objects add alongside it there.
                    let mut first = true;
                    for target_row in &targets {
                        if let MenuTarget::Item(item) = target_row {
                            commands.write(SlCommand(Command::RezAttachment(RezAttachment {
                                item_id: item.item_id,
                                owner_id: identity
                                    .agent_id
                                    .map_or_else(Uuid::nil, |agent| agent.uuid()),
                                attachment_point: point,
                                mode: if first {
                                    AttachmentMode::Replace
                                } else {
                                    AttachmentMode::Add
                                },
                                name: item.name.clone(),
                                description: item.description.clone(),
                            })));
                            // Linked into the COF when the object arrives.
                            first = false;
                        }
                    }
                }
                // Every other entry is a disabled placeholder that never emits.
            }
        }
    }
}

/// Parse an `attach-point-<id>` menu action back into its attachment point.
/// `None` for any other action string. The object pie's Attach slices name
/// their points the same way.
#[must_use]
pub fn attach_point_of(action: &str) -> Option<AttachmentPoint> {
    let code: u8 = action.strip_prefix("attach-point-")?.parse().ok()?;
    Some(AttachmentPoint::from_code(code))
}

// ---------------------------------------------------------------------------
// Folder deep copy (viewer-inventory-folder-deep-copy).
// ---------------------------------------------------------------------------

/// The `AT_LINK` / `AT_LINK_FOLDER` wire codes, for the deep copy's re-link
/// handling.
const LINK_ASSET_CODES: (i32, i32) = (24, 25);

/// One level of a deep copy waiting for its folder to exist on the grid: the
/// folder it copies and how deep below the copy's top it sits.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CopyLevel {
    /// The folder whose contents this level copies.
    source: InventoryFolderKey,
    /// How far below the copied folder it sits.
    depth: usize,
    /// Our own agent, the owner a copy names for an item owned otherwise.
    own_agent: Option<AgentKey>,
    /// Move the no-copy items into the copy instead of leaving them behind
    /// (the reference's `move_no_copy_items`, which only a copy into the
    /// Marketplace Listings folder sets).
    move_no_copy: bool,
}

/// The levels of the **recursive folder copies** in flight, by the id their
/// folder's create asked for — the reference's `copy_inventory_category`,
/// which creates each folder and continues in the create's callback.
///
/// A level waits because the grid may not keep the id the viewer chose:
/// Second Life's AIS3 mints a new folder's id itself, so the items cannot be
/// addressed into it before the grid says what it is
/// ([`SlSessionEvent::InventoryFolderCreated`]).
#[derive(Resource, Debug, Default)]
pub(crate) struct PendingFolderCopies {
    /// The waiting levels, by the id their folder's create asked for.
    levels: HashMap<InventoryFolderKey, CopyLevel>,
}

impl PendingFolderCopies {
    /// The level waiting on the folder whose create asked for `requested`,
    /// taken out of the waiting set.
    pub(crate) fn take(&mut self, requested: InventoryFolderKey) -> Option<CopyLevel> {
        self.levels.remove(&requested)
    }
}

/// Starts a recursive copy of `source` (named `source_name`) into `dest`:
/// the create of the copy's top folder, whose level waits in `pending` until
/// the grid has made it ([`continue_deep_copy`]).
pub(crate) fn begin_deep_copy(
    source: InventoryFolderKey,
    source_name: &str,
    dest: InventoryFolderKey,
    own_agent: Option<AgentKey>,
    pending: &mut PendingFolderCopies,
) -> Command {
    begin_marketplace_copy(source, source_name, dest, own_agent, false, pending)
}

/// [`begin_deep_copy`], moving the no-copy items along with the copy when
/// `move_no_copy` is set (a copy into the Marketplace Listings folder whose
/// owner chose to move them, `ConfirmCopyToMarketplace`).
pub(crate) fn begin_marketplace_copy(
    source: InventoryFolderKey,
    source_name: &str,
    dest: InventoryFolderKey,
    own_agent: Option<AgentKey>,
    move_no_copy: bool,
    pending: &mut PendingFolderCopies,
) -> Command {
    copy_level_create(
        CopyLevel {
            source,
            depth: 0,
            own_agent,
            move_no_copy,
        },
        source_name,
        dest,
        pending,
    )
}

/// The create of one level's folder under `parent`, the level noted in
/// `pending` under the id the create asks for.
fn copy_level_create(
    level: CopyLevel,
    name: &str,
    parent: InventoryFolderKey,
    pending: &mut PendingFolderCopies,
) -> Command {
    let requested = InventoryFolderKey::from(Uuid::new_v4());
    let _previous = pending.levels.insert(requested, level);
    Command::CreateInventoryFolder {
        folder_id: requested,
        parent_id: parent,
        folder_type: FolderType::None,
        name: name.to_owned(),
    }
}

/// The rest of a level once its folder exists as `created`: its loaded items
/// copied in (a link is **re-linked** to its target, a no-copy item is
/// **skipped**, everything else `CopyInventoryItem`s), then the create of
/// each sub-folder, whose own level waits in `pending`. Only **loaded**
/// contents copy — the Copy action prefetches the subtree so a paste normally
/// sees everything. Bounded by [`MAX_FOLDER_DEPTH`] like every other downward
/// walk.
pub(crate) fn continue_deep_copy(
    model: &InventoryModel,
    level: CopyLevel,
    created: InventoryFolderKey,
    pending: &mut PendingFolderCopies,
) -> Vec<Command> {
    let mut out = Vec::new();
    let from_library = model.is_library(level.source);
    for item in model.loaded_items_of(level.source) {
        let (link_code, link_folder_code) = LINK_ASSET_CODES;
        if item.asset_type == AssetType::Other(link_code) {
            // A link re-links to its original target in the copy.
            out.push(Command::LinkInventoryItem(NewInventoryLink {
                folder_id: created,
                linked_id: InventoryItemOrFolderKey::Item(InventoryKey::from(item.asset_id)),
                link_type: AssetType::Other(link_code),
                inv_type: item.inv_type,
                name: item.name.clone(),
                description: item.description.clone(),
            }));
            continue;
        }
        if item.asset_type == AssetType::Other(link_folder_code) {
            // A folder link likewise re-links.
            out.push(Command::LinkInventoryItem(NewInventoryLink {
                folder_id: created,
                linked_id: InventoryItemOrFolderKey::Folder(InventoryFolderKey::from(
                    item.asset_id,
                )),
                link_type: AssetType::Other(link_folder_code),
                inv_type: InventoryType::Category,
                name: item.name.clone(),
                description: item.description.clone(),
            }));
            continue;
        }
        // The reference skips a no-copy item, or moves it along on the
        // marketplace path (`move_no_copy_items`).
        if !from_library && !item.permissions.owner.contains(Permissions::COPY) {
            if level.move_no_copy {
                out.push(Command::MoveInventoryItem {
                    item_id: item.item_id,
                    folder_id: created,
                    new_name: String::new(),
                });
            }
            continue;
        }
        let owner = match item.owner {
            sl_client_bevy::OwnerKey::Agent(agent) => agent,
            _other => level
                .own_agent
                .unwrap_or_else(|| AgentKey::from(Uuid::nil())),
        };
        out.push(Command::CopyInventoryItem {
            old_agent_id: owner,
            old_item_id: item.item_id,
            new_folder_id: created,
            new_name: String::new(),
        });
    }
    let depth = level.depth.saturating_add(1);
    if depth < MAX_FOLDER_DEPTH {
        let children: Vec<InventoryFolderKey> = model.child_folders_of(level.source).to_vec();
        for child in children {
            let child_name = model
                .folder_info(child)
                .map_or_else(String::new, |info| info.name.clone());
            out.push(copy_level_create(
                CopyLevel {
                    source: child,
                    depth,
                    own_agent: level.own_agent,
                    move_no_copy: level.move_no_copy,
                },
                &child_name,
                created,
                pending,
            ));
        }
    }
    out
}

/// Carries on the work that waits for a folder to exist on the grid
/// ([`SlSessionEvent::InventoryFolderCreated`]): the next level of a deep
/// copy, and the inline rename a New Folder starts in — under the id the
/// grid gave the folder, which Second Life's AIS3 mints itself.
pub(crate) fn follow_created_folders(
    mut events: MessageReader<SlEvent>,
    model: Res<InventoryModel>,
    mut pending: ResMut<PendingFolderCopies>,
    mut rename: ResMut<crate::inventory::InlineRename>,
    mut commands: MessageWriter<SlCommand>,
) {
    for event in events.read() {
        let SlSessionEvent::InventoryFolderCreated { requested, folder } = &event.0 else {
            continue;
        };
        let created = folder.folder_id;
        if rename.awaiting_folder == Some(*requested) {
            rename.awaiting_folder = None;
            rename.pending = Some(RowKey::Folder(created));
        }
        if let Some(level) = pending.take(*requested) {
            for command in continue_deep_copy(&model, level, created, &mut pending) {
                commands.write(SlCommand(command));
            }
            commands.write(SlCommand(Command::QueryInventoryFolders));
            query_folder_page(created, &mut commands);
        }
    }
}

// ---------------------------------------------------------------------------
// New-wearable creation (viewer-inventory-new-wearables).
// ---------------------------------------------------------------------------

/// Whether the region the agent is in can **store** a settings asset — the
/// reference's `LLEnvironment::isInventoryEnabled`, which is exactly
///
/// ```cpp
/// !gAgent.getRegionCapability("UpdateSettingsAgentInventory").empty() &&
/// !gAgent.getRegionCapability("UpdateSettingsTaskInventory").empty()
/// ```
///
/// Every surface that mints or rewrites a settings item is gated on it: the
/// inventory's New Settings entries, the My Environments library's creators, the
/// two settings editors' Save / Save As, the day-cycle editor's, and the
/// WindLight bulk import. Without the gate those surfaces would issue a create
/// the grid silently drops.
///
/// `false` until the seed capabilities arrive, and re-read on every capability
/// map — a region cross can move the agent onto a grid half that does not do
/// settings.
///
/// Note what this does **not** catch: OpenSim registers both caps (its
/// `BunchOfCaps` serves them) and so passes this test while still lacking a
/// settings arm in some of its upload paths. This is parity for a grid that
/// genuinely does not do settings, not a guard against one that half does.
#[derive(Resource, Debug, Default, Clone, Copy)]
pub struct SettingsInventorySupport {
    /// Whether the last capability map carried **both** settings caps.
    supported: bool,
}

impl SettingsInventorySupport {
    /// The state a grid that does — or does not — do settings puts this in.
    ///
    /// The live viewer never calls this: the capability-map ingest below folds
    /// every `SlCapabilities` into it instead. It exists for the surfaces *above* this
    /// crate, whose tests have to stand a window up on one grid or the other
    /// without a session to get the caps from.
    #[must_use]
    pub const fn new(supported: bool) -> Self {
        Self { supported }
    }

    /// Whether a settings item may be created or saved here.
    #[must_use]
    pub const fn supported(self) -> bool {
        self.supported
    }
}

/// Whether a capability map carries **both** settings caps — the predicate of
/// the reference's `isInventoryEnabled`, on its own so it can be read (and
/// tested) without an ECS around it.
fn settings_caps_present(map: &HashMap<String, String>) -> bool {
    map.contains_key(CAP_UPDATE_SETTINGS_AGENT_INVENTORY)
        && map.contains_key(CAP_UPDATE_SETTINGS_TASK_INVENTORY)
}

/// Fold each capability map into [`SettingsInventorySupport`] — the ingest half
/// of the reference's `isInventoryEnabled`, which asks the agent's region the
/// same question on every call.
fn ingest_settings_capabilities(
    mut capabilities: MessageReader<SlCapabilities>,
    mut support: ResMut<SettingsInventorySupport>,
) {
    for SlCapabilities(map) in capabilities.read() {
        let supported = settings_caps_present(map);
        if supported != support.supported {
            info!(
                "this region {} store settings assets",
                if supported { "can" } else { "cannot" }
            );
        }
        support.supported = supported;
    }
}

/// The settings kind (and default item name) a create action names.
pub(crate) fn settings_kind_of(action: &str) -> Option<(SettingsKind, &'static str)> {
    match action {
        "new-sky" => Some((SettingsKind::Sky, "New Sky")),
        "new-water" => Some((SettingsKind::Water, "New Water")),
        "new-daycycle" => Some((SettingsKind::DayCycle, "New Day Cycle")),
        _other => None,
    }
}

/// The wearable slot (and default item name) a create action names.
pub(crate) fn wearable_slot_of(action: &str) -> Option<(WearableType, &'static str)> {
    match action {
        "new-shirt" => Some((WearableType::Shirt, "New Shirt")),
        "new-pants" => Some((WearableType::Pants, "New Pants")),
        "new-shoes" => Some((WearableType::Shoes, "New Shoes")),
        "new-socks" => Some((WearableType::Socks, "New Socks")),
        "new-jacket" => Some((WearableType::Jacket, "New Jacket")),
        "new-skirt" => Some((WearableType::Skirt, "New Skirt")),
        "new-gloves" => Some((WearableType::Gloves, "New Gloves")),
        "new-undershirt" => Some((WearableType::Undershirt, "New Undershirt")),
        "new-underpants" => Some((WearableType::Underpants, "New Underpants")),
        "new-alpha" => Some((WearableType::Alpha, "New Alpha")),
        "new-tattoo" => Some((WearableType::Tattoo, "New Tattoo")),
        "new-universal" => Some((WearableType::Universal, "New Universal")),
        "new-physics" => Some((WearableType::Physics, "New Physics")),
        "new-shape" => Some((WearableType::Shape, "New Shape")),
        "new-skin" => Some((WearableType::Skin, "New Skin")),
        "new-hair" => Some((WearableType::Hair, "New Hair")),
        "new-eyes" => Some((WearableType::Eyes, "New Eyes")),
        _other => None,
    }
}

/// The `avatar_lad.xml` `wearable` attribute value naming a slot's visual
/// params (the filter `default_wearable_asset` applies).
#[must_use]
pub const fn wearable_param_group(slot: WearableType) -> &'static str {
    match slot {
        WearableType::Shape => "shape",
        WearableType::Skin => "skin",
        WearableType::Hair => "hair",
        WearableType::Eyes => "eyes",
        WearableType::Shirt => "shirt",
        WearableType::Pants => "pants",
        WearableType::Shoes => "shoes",
        WearableType::Socks => "socks",
        WearableType::Jacket => "jacket",
        WearableType::Gloves => "gloves",
        WearableType::Undershirt => "undershirt",
        WearableType::Underpants => "underpants",
        WearableType::Skirt => "skirt",
        WearableType::Alpha => "alpha",
        WearableType::Tattoo => "tattoo",
        WearableType::Physics => "physics",
        _other => "universal",
    }
}

/// Author the default `.wearable` asset text for a fresh wearable of `slot` —
/// the reference's `LLWearable::exportStream` shape (`LLWearable version 22`,
/// the permissions / sale blocks, `type`, then every visual param of the
/// slot's `avatar_lad` group at its default weight; no layer textures). The
/// param set comes from the loaded avatar definitions; without them
/// (`--viewer-assets` absent) the asset carries no params, which the grid
/// accepts and the reference viewer treats as all-defaults.
pub(crate) fn default_wearable_asset(
    name: &str,
    slot: WearableType,
    own_agent: Option<AgentKey>,
    params: Option<&VisualParams>,
) -> String {
    use std::fmt::Write as _;
    let group = wearable_param_group(slot);
    let defaults: Vec<(i32, f32)> = params.map_or_else(Vec::new, |params| {
        params
            .all()
            .iter()
            .filter(|param| param.wearable.as_deref() == Some(group))
            .map(|param| (param.id, param.default))
            .collect()
    });
    let creator = own_agent.map_or_else(Uuid::nil, |agent| agent.uuid());
    let mut text = String::new();
    let _written = writeln!(text, "LLWearable version 22");
    let _written = writeln!(text, "{name}");
    let _written = writeln!(text);
    let _written = writeln!(text, "\tpermissions 0");
    let _written = writeln!(text, "\t{{");
    let _written = writeln!(text, "\t\tbase_mask\t7fffffff");
    let _written = writeln!(text, "\t\towner_mask\t7fffffff");
    let _written = writeln!(text, "\t\tgroup_mask\t00000000");
    let _written = writeln!(text, "\t\teveryone_mask\t00000000");
    let _written = writeln!(
        text,
        "\t\tnext_owner_mask\t{:08x}",
        Permissions::DEFAULT_NEXT_OWNER.bits()
    );
    let _written = writeln!(text, "\t\tcreator_id\t{creator}");
    let _written = writeln!(text, "\t\towner_id\t{creator}");
    let _written = writeln!(text, "\t\tlast_owner_id\t{}", Uuid::nil());
    let _written = writeln!(text, "\t\tgroup_id\t{}", Uuid::nil());
    let _written = writeln!(text, "\t}}");
    let _written = writeln!(text, "\tsale_info\t0");
    let _written = writeln!(text, "\t{{");
    let _written = writeln!(text, "\t\tsale_type\tnot");
    let _written = writeln!(text, "\t\tsale_price\t10");
    let _written = writeln!(text, "\t}}");
    let _written = writeln!(text, "type {}", slot.to_code());
    let _written = writeln!(text, "parameters {}", defaults.len());
    for (id, weight) in defaults {
        let _written = writeln!(text, "{id} {weight}");
    }
    let _written = writeln!(text, "textures 0");
    text
}

/// Finish an in-flight wearable creation when its item arrives — or say so
/// when its upload is refused, which is the only answer a refused one gets:
/// the simulator then creates nothing. Both answers name the creation's
/// transaction, so each is matched to its own entry in
/// [`PendingItemCreations`] and an item nobody here asked for is left alone.
///
/// The item needs nothing more: the simulator stamped the slot from the
/// create, and the session has filed it in its folder. A refusal raises the
/// reference's `CannotSaveToAssetStore` (`onSaveNewAssetComplete`), whoever
/// started the creation.
///
/// The consumer lives here, in the inventory, because it is the inventory that
/// has to hear about a new item — the producers are wherever the creations are
/// started (the creators below, the appearance editor's Save As).
fn handle_item_creations(
    mut events: MessageReader<SlEvent>,
    mut pending: ResMut<PendingItemCreations>,
    mut finished: MessageWriter<ItemCreationFinished>,
    mut notify: MessageWriter<sl_viewer_notifications::ShowNotification>,
) {
    for event in events.read() {
        match &event.0 {
            SlSessionEvent::InventoryItemCreated {
                transaction_id,
                item,
                ..
            } => {
                let transaction = TransactionId::from(*transaction_id);
                if let Some(creation) = pending.take(transaction) {
                    finished.write(ItemCreationFinished {
                        transaction: creation.transaction,
                        item: Some(item.item_id),
                    });
                }
            }
            SlSessionEvent::InventoryAssetSaved {
                transaction_id: Some(transaction),
                success: false,
                ..
            } => {
                if let Some(creation) = pending.take(*transaction) {
                    warn!(
                        "the upload of the new wearable {:?} was refused",
                        creation.name
                    );
                    notify.write(
                        sl_viewer_notifications::ShowNotification::new("CannotSaveToAssetStore")
                            .arg("NAME", creation.name),
                    );
                    finished.write(ItemCreationFinished {
                        transaction: creation.transaction,
                        item: None,
                    });
                }
            }
            _other => {}
        }
    }
}

/// Finish a **settings** creation when its reply lands: write the body the
/// creator was holding, widen the permissions as the reference does, and
/// publish it.
///
/// The other half of [`new_settings_item`]. The simulator has already authored
/// the default asset for the kind and stamped the subtype, so a New Sky / New
/// Water needs nothing more; a **Save As** has a body to store, and stores it
/// exactly the way an in-place Save does — `UpdateSettingsAgentInventory`,
/// through [`AssetUpdateLocation::AgentInventory`] on the item the reply just
/// named. That two-step is `LLSettingsVOBase::createInventoryItem` →
/// `onInventoryItemCreated` → `updateInventoryItem`.
///
/// The consumer lives here, beside [`handle_item_creations`], for the same
/// reason that one does: it is the inventory that has to hear about a new item.
fn handle_settings_creations(
    mut events: MessageReader<SlEvent>,
    model: Res<InventoryModel>,
    mut pending: ResMut<PendingSettingsCreations>,
    mut commands: MessageWriter<SlCommand>,
    mut created: MessageWriter<SettingsItemCreated>,
) {
    for event in events.read() {
        let SlSessionEvent::InventoryItemCreated { item, .. } = &event.0 else {
            continue;
        };
        // The wire item carries raw type codes, not the typed enums.
        if i32::from(item.item_type) != AssetType::Settings.to_code() {
            continue;
        }
        // **`UpdateCreateInventoryItem` does not only announce creations.**
        // Second Life sends it again when a capability upload *rewrites* an
        // item, which is every settings Save — so on that grid the message that
        // means "here is the item you asked me to make" and the one that means
        // "the item you just saved has a new asset" are the same message. A
        // creation is the one an item did not exist before, so an item the
        // mirror already holds is a rewrite and must not spend a queue entry:
        // the entry belongs to a creation still in flight, and spending it here
        // would write that creation's body onto the item somebody merely saved.
        if model.find_item(item.item_id).is_some() {
            continue;
        }
        let Some(creation) = pending.take_next() else {
            // A settings item the viewer did not ask for — an accepted
            // inventory offer, say. Nothing to finish.
            continue;
        };
        let authored = creation.body.is_some();
        if let Some(data) = creation.body {
            commands.write(SlCommand(Command::UpdateInventoryAsset {
                location: AssetUpdateLocation::AgentInventory {
                    item_id: item.item_id,
                },
                asset_type: UpdatableAssetType::Settings,
                data,
            }));
        }
        // `onInventoryItemCreated` widens the everyone mask to PERM_COPY on
        // every settings item it makes, whatever the creator asked for, and
        // pushes it back with `updateServer`. Guarded the same way, so an item
        // that already carries it costs nothing.
        if !item.permissions.everyone.contains(Permissions::COPY) {
            let mut widened = item.clone();
            widened.permissions.everyone = Permissions::COPY;
            commands.write(SlCommand(Command::UpdateInventoryItem {
                item: Box::new(widened),
                transaction_id: TransactionId::from(Uuid::nil()),
            }));
        }
        created.write(SettingsItemCreated {
            item: item.item_id,
            folder: item.folder_id,
            kind: creation.kind,
            authored,
        });
    }
}

/// The `CreateInventoryItem` that mints a fresh **settings** item of `kind`
/// named `name` in `dest`.
///
/// The **simulator** creates the item and supplies the default asset for the
/// kind. That is the reference's `LLSettingsVOBase::createNewInventoryItem`,
/// which calls `create_inventory_settings` and nothing else; its
/// `onInventoryItemCreated` then says so outright — *"The item was created as
/// new with no settings passed in. Simulator should have given it the default
/// for the type… no need to upload asset."*
///
/// # Why not an upload
///
/// This was an `UploadAsset` (`NewFileAgentInventory`) until it was driven
/// against a grid, and that cap has **no settings arm on either grid**:
///
/// - OpenSim's `UploadCompleteHandler` declares `sbyte assType = 0; sbyte inType
///   = 0;` and then matches the type string against *sound, snapshot, animation,
///   animset, wearable, object* — nothing sets them for `"settings"`, so the
///   item is filed as a **Texture** and no settings surface can see it again.
/// - Second Life creates nothing at all.
///
/// Both failures are silent, which is what made this take a live run to find.
///
/// # The subtype rides the wearable-type field
///
/// `wearable_type` is the wire's generic **subtype byte**, not specifically a
/// wearable slot: `create_inventory_settings` puts `static_cast<U8>(settype)`
/// there. Because the simulator stamps the item's `flags` from it, a settings
/// item needs no follow-up `ChangeInventoryItemFlags`, just as a wearable
/// created by [`new_wearable_command`] does not.
///
/// A function rather than a branch of the private `dispatch_create` because two
/// surfaces mint these — the inventory's create menus and the My Environments
/// library window's add row — and two copies would be two places for the
/// permission mask or the subtype byte to drift.
#[must_use]
pub fn new_settings_item(kind: SettingsKind, name: &str, dest: InventoryFolderKey) -> Command {
    Command::CreateInventoryItem(NewInventoryItem {
        folder_id: dest,
        // Nil: no asset of ours is being associated with the item, which is the
        // whole point — the simulator authors the default one.
        transaction_id: Uuid::nil(),
        next_owner_mask: Permissions::DEFAULT_NEXT_OWNER,
        asset_type: AssetType::Settings,
        inv_type: InventoryType::Settings,
        wearable_type: WearableType::from_code(kind.subtype()),
        name: name.to_owned(),
        description: String::new(),
    })
}

/// Where a creation's pending state and its messages go, bundled as one plain
/// borrow struct: the two pending-creation queues its reply is matched against,
/// the wire and UI channels it writes, and the inline rename the fresh row
/// opens in.
struct CreateSinks<'a, 'wire, 'ui> {
    /// The item creations waiting on their `UpdateCreateInventoryItem`.
    pending_creations: &'a mut PendingItemCreations,
    /// The settings creations, likewise.
    settings_creations: &'a mut PendingSettingsCreations,
    /// The wire the upload / create goes out on.
    commands: &'a mut MessageWriter<'wire, SlCommand>,
    /// The window's own UI actions.
    ui_actions: &'a mut MessageWriter<'ui, crate::inventory::InventoryUiAction>,
    /// The inline rename the fresh row opens in.
    rename: &'a mut crate::inventory::InlineRename,
}

/// Issue the create commands for a New Folder / Script / Notecard / Gesture
/// action into `dest` — shared by the folder context menu and the toolbar's
/// **+** menu. Returns whether the action was one of the creators.
fn dispatch_create(
    action: &str,
    dest: InventoryFolderKey,
    own_agent: Option<AgentKey>,
    params: Option<&VisualParams>,
    settings: SettingsInventorySupport,
    sinks: CreateSinks<'_, '_, '_>,
) -> bool {
    let CreateSinks {
        pending_creations,
        settings_creations,
        commands,
        ui_actions,
        rename,
    } = sinks;
    // The wearable creators: author the slot's default asset and make the
    // item on it, the reference's `createWearable` (see
    // [`new_wearable_command`]).
    if let Some((slot, name)) = wearable_slot_of(action) {
        let text = default_wearable_asset(name, slot, own_agent, params);
        let transaction = TransactionId::from(Uuid::new_v4());
        commands.write(SlCommand(new_wearable_command(
            dest,
            slot,
            name,
            text.into_bytes(),
            transaction,
        )));
        pending_creations.enqueue(transaction, name);
        return true;
    }
    // The settings creators. Shared with the My Environments library window,
    // which mints the same items from its own add row — see
    // [`new_settings_item`]. No `pending_creations` entry: the simulator stamps
    // a settings item's subtype from the create itself.
    if let Some((kind, name)) = settings_kind_of(action) {
        if !settings.supported() {
            // The entries are greyed on the same predicate, so reaching this is
            // a race (a menu opened before a region cross took the caps away)
            // rather than a misuse. Refuse rather than mint an item the grid
            // will drop — the reference refuses in the same place, inside
            // `LLSettingsVOBase::createNewInventoryItem`.
            warn!("the region cannot store settings assets; refusing to create a {kind:?}");
            return true;
        }
        commands.write(SlCommand(new_settings_item(kind, name, dest)));
        // No body: the point of this path is the default asset the simulator
        // authors. The entry still rides the queue so every settings creation
        // passes through it in order.
        settings_creations.enqueue(kind, None);
        query_folder_page(dest, commands);
        return true;
    }
    match action {
        "new-folder" => {
            // The fresh folder goes into **inline rename** (the reference's
            // new-folder-starts-editing behaviour) once the grid has made it
            // — under the id the grid gave it, which Second Life's AIS3
            // mints itself ([`follow_created_folders`]) — and the refreshed
            // skeleton shows it under its (expanded) parent.
            let folder_id = InventoryFolderKey::from(Uuid::new_v4());
            commands.write(SlCommand(Command::CreateInventoryFolder {
                folder_id,
                parent_id: dest,
                folder_type: FolderType::None,
                name: "New Folder".to_owned(),
            }));
            commands.write(SlCommand(Command::QueryInventoryFolders));
            ui_actions.write(crate::inventory::InventoryUiAction::ExpandFolder(dest));
            rename.awaiting_folder = Some(folder_id);
            true
        }
        "new-script" => {
            commands.write(SlCommand(Command::CreateScript {
                folder_id: dest,
                name: "New Script".to_owned(),
                description: String::new(),
                next_owner_mask: Permissions::DEFAULT_NEXT_OWNER,
                language: ScriptLanguage::Lsl,
            }));
            true
        }
        "new-notecard" => {
            commands.write(SlCommand(Command::CreateInventoryItem(NewInventoryItem {
                folder_id: dest,
                next_owner_mask: Permissions::DEFAULT_NEXT_OWNER,
                asset_type: AssetType::Notecard,
                inv_type: InventoryType::Notecard,
                name: "New Note".to_owned(),
                ..NewInventoryItem::default()
            })));
            true
        }
        "new-gesture" => {
            commands.write(SlCommand(Command::CreateInventoryItem(NewInventoryItem {
                folder_id: dest,
                next_owner_mask: Permissions::DEFAULT_NEXT_OWNER,
                asset_type: AssetType::Gesture,
                inv_type: InventoryType::Gesture,
                name: "New Gesture".to_owned(),
                ..NewInventoryItem::default()
            })));
            true
        }
        _other => false,
    }
}

/// The read-only sources the add menu resolves a destination from, bundled as
/// one [`SystemParam`](bevy::ecs::system::SystemParam): the model, the current
/// selection, our own agent, the avatar asset library and the grid's settings
/// support.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct AddActionFacts<'w> {
    /// The inventory model the destination folder is resolved in.
    model: Res<'w, InventoryModel>,
    /// The current selection, whose containing folder is the default target.
    selection: Res<'w, InventorySelection>,
    /// Our own agent, the owner of anything created.
    identity: Res<'w, SlIdentity>,
    /// The avatar asset library a new wearable's default params come from.
    library: Option<Res<'w, crate::avatar_assets::AvatarAssetLibrary>>,
    /// Which settings asset types this grid supports.
    settings_support: Res<'w, SettingsInventorySupport>,
}

/// The stores a creation leaves its pending state in, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam) — the two pending-creation
/// queues and the inline rename the fresh row opens in.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct CreateStores<'w> {
    /// The item creations waiting on their `UpdateCreateInventoryItem`.
    pending_creations: ResMut<'w, PendingItemCreations>,
    /// The settings creations, likewise.
    settings_creations: ResMut<'w, PendingSettingsCreations>,
    /// The inline rename the fresh row opens in.
    rename: ResMut<'w, crate::inventory::InlineRename>,
}

/// Route the toolbar **+** menu's picks: a create action lands in the
/// **selected** folder — the selected folder row itself, a selected item's
/// containing folder — or the agent root when nothing is selected, the
/// reference's behaviour for the add menu.
fn handle_inventory_add_actions(
    mut actions: MessageReader<UiAction>,
    facts: AddActionFacts,
    mut stores: CreateStores,
    mut ui_actions: MessageWriter<crate::inventory::InventoryUiAction>,
    mut commands: MessageWriter<SlCommand>,
) {
    let AddActionFacts {
        model,
        selection,
        identity,
        library,
        settings_support,
    } = facts;
    for action in actions.read() {
        if action.element != INVENTORY_ADD_ELEMENT {
            continue;
        }
        let dest = selection
            .single()
            .and_then(|key| match key {
                RowKey::Folder(folder) => Some(folder),
                RowKey::Item(item) => model.find_item(item).map(|info| info.folder_id),
            })
            .filter(|folder| !model.is_library(*folder))
            .or_else(|| model.agent_root());
        let Some(dest) = dest else {
            continue;
        };
        dispatch_create(
            action.action,
            dest,
            identity.agent_id,
            library.as_ref().map(|lib| lib.params()),
            *settings_support,
            CreateSinks {
                pending_creations: &mut stores.pending_creations,
                settings_creations: &mut stores.settings_creations,
                commands: &mut commands,
                ui_actions: &mut ui_actions,
                rename: &mut stores.rename,
            },
        );
    }
}

/// The pending Share flow: the rows chosen when Share was picked, awaiting
/// the avatar picker's choice.
#[derive(Resource, Debug, Default)]
pub(crate) struct PendingShare {
    /// The snapshotted share sources; empty when no Share is in flight.
    pub(crate) targets: Vec<MenuTarget>,
}

/// The avatar-picker **field** name the Share flow uses — which of the
/// inventory window's pickers it is (see `OpenAvatarPicker::field`).
const SHARE_REQUESTER: &str = "inventory-share";

/// Complete a Share when the avatar picker confirms: give the stashed item /
/// folder to every chosen avatar (the same wire path as drag-to-give).
fn handle_share_picks(
    mut picks: MessageReader<crate::intents::AvatarPicked>,
    floaters: Query<(Entity, &crate::floater::Floater)>,
    mut pending: ResMut<PendingShare>,
    mut commands: MessageWriter<SlCommand>,
    rlv: RlvGate,
    mut world: Commands,
) {
    let window = crate::floater::floater_panel(&floaters, crate::inventory::INVENTORY_FLOATER_ID);
    for pick in picks.read() {
        // Share names the inventory window as its requester (see the open), so
        // another feature's pick is not this one's.
        if window != Some(pick.requester) {
            continue;
        }
        // Taken once, not once per resident: the same stash is given to each
        // of them.
        let targets: Vec<MenuTarget> = std::mem::take(&mut pending.targets);
        for chosen in &pick.picks {
            if !rlv.check_give_to(chosen.agent, &mut world) {
                continue;
            }
            for target in &targets {
                if let Some(give) = crate::inventory_drag::give_command(target, false, chosen.agent)
                {
                    commands.write(SlCommand(give));
                }
            }
        }
    }
}

/// The plugin wiring the inventory context actions into the viewer.
#[derive(Debug, Clone, Copy, Default)]
pub struct InventoryActionsPlugin;

impl Plugin for InventoryActionsPlugin {
    /// Register the target / clipboard / worn stashes, the rename dialog, and
    /// the dispatch systems. The row observers themselves are installed by
    /// [`crate::inventory`]'s row pool, and the menu widget by
    /// [`crate::menu::MenuWidgetPlugin`].
    fn build(&self, app: &mut App) {
        app.init_resource::<InventoryMenuTarget>()
            .init_resource::<InventoryClipboard>()
            .init_resource::<PendingSettingsCreations>()
            .add_message::<SettingsItemCreated>()
            .init_resource::<WornAttachments>()
            .init_resource::<AttachmentCofSync>()
            .init_resource::<ActiveGestures>()
            .init_resource::<PendingShare>()
            .init_resource::<PendingItemCreations>()
            .add_message::<ItemCreationFinished>()
            .init_resource::<SettingsInventorySupport>()
            .init_resource::<RegionIsOpenSim>()
            .add_message::<sl_viewer_notifications::ShowNotification>()
            .add_message::<crate::intents::PlayGesture>()
            .add_message::<crate::intents::ActivateGesturesOfOutfit>()
            .add_message::<CleanupBrokenLinks>()
            .init_resource::<crate::wear_bought::PendingWearBought>()
            .add_message::<crate::wear_bought::WearBoughtContents>()
            .add_systems(
                Update,
                (
                    crate::wear_bought::arm_wear_bought,
                    crate::wear_bought::wear_bought_contents,
                )
                    .chain(),
            )
            .add_systems(
                Update,
                (
                    // First: every menu and hotkey below reads the worn set as
                    // of this frame's objects.
                    sync_worn_attachments,
                    ingest_region_grid_kind,
                    ingest_active_gestures,
                    // Ahead of the dispatchers: a create pressed on the same
                    // frame a region's caps arrive is answered against that
                    // region, not the one before it.
                    ingest_settings_capabilities,
                    inventory_hotkeys,
                    handle_inventory_menu_actions,
                    handle_inventory_add_actions,
                    handle_share_picks,
                    handle_item_creations,
                    handle_settings_creations,
                )
                    .chain(),
            )
            .add_plugins((
                crate::marketplace::MarketplacePlugin,
                crate::refresh_attachments::RefreshAttachmentsPlugin,
                crate::wear_outfit_by_name::WearOutfitByNamePlugin,
            ));
    }
}

/// The focus gate a hotkey has to pass, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the keys themselves, the
/// input context and focused widget that say the keystroke is the list's, the
/// window handles, and the hierarchy the focused node is walked up.
#[derive(bevy::ecs::system::SystemParam)]
struct HotkeyGate<'w, 's> {
    /// The keys pressed this frame.
    keyboard: Res<'w, ButtonInput<KeyCode>>,
    /// Where input is going, so a typed key never reaches the list.
    context: Res<'w, InputContext>,
    /// The focused widget, walked up to see whether it is inside the list.
    focus: Res<'w, InputFocus>,
    /// The inventory window's handles, absent before it is built.
    ui: Option<Res<'w, InventoryUi>>,
    /// Parent links, for that walk.
    child_of: Query<'w, 's, &'static ChildOf>,
}

/// What the Delete hotkey asks of the marketplace, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam); absent pieces (an app
/// without the marketplace) leave the hotkey to delete as before.
#[derive(bevy::ecs::system::SystemParam)]
struct HotkeyMarket<'w> {
    /// The listings.
    data: Option<Res<'w, crate::marketplace::MarketplaceData>>,
    /// The worn set, for what of a listing is worn.
    worn: Res<'w, WornAttachments>,
    /// Where a delete that needs confirming goes.
    deletes: Option<ResMut<'w, Messages<crate::marketplace::MarketplaceDelete>>>,
}

/// **F2** renames the single selected inventory row and **Delete / Backspace**
/// moves the selection to the Trash — but only while the inventory list is the
/// focused widget (the reference's `LLPanelMainInventory` accelerators), so the
/// same keys over the world (build-mode object delete) or the Content tab hit
/// their own handlers. What may be trashed is [`can_delete_row`], the same
/// predicate the context menu's Delete entry is enabled on: Library rows,
/// system folders and rows *already* in the Trash are never trashed (a trashed
/// row is purged instead, and the menu offers exactly that).
fn inventory_hotkeys(
    gate: HotkeyGate,
    selection: Res<InventorySelection>,
    view: Res<InventoryView>,
    model: Res<InventoryModel>,
    mut rename: ResMut<InlineRename>,
    mut commands: MessageWriter<SlCommand>,
    market: HotkeyMarket,
) {
    let HotkeyGate {
        keyboard,
        context,
        focus,
        ui,
        child_of,
    } = gate;
    if *context == InputContext::TextEntry {
        return;
    }
    let Some(ui) = ui else {
        return;
    };
    let focused_here = focus
        .get()
        .is_some_and(|focused| focus_within(focused, ui.viewport(), &child_of));
    if !focused_here {
        return;
    }
    // F2: rename the one selected row (an ambiguous multi-selection does not
    // rename, exactly as the toolbar's create destination falls back).
    if keyboard.just_pressed(KeyCode::F2)
        && let Some(key) = selection.single()
    {
        rename.pending = Some(key);
    }
    // Delete / Backspace: move the selection to the Trash.
    if keyboard.just_pressed(KeyCode::Delete) || keyboard.just_pressed(KeyCode::Backspace) {
        let Some(trash) = model.folder_by_type(FolderType::Trash) else {
            return;
        };
        // A listing, or something of a listed one, is the marketplace's to
        // confirm, as the menu's Delete is.
        let targets: Vec<MenuTarget> = selection
            .keys_in_view_order(view.rows())
            .into_iter()
            .filter(|&key| can_delete_row(&model, key))
            .filter_map(|key| match key {
                RowKey::Item(item) => model.find_item(item).cloned().map(MenuTarget::Item),
                RowKey::Folder(folder) => {
                    model.folder_info(folder).cloned().map(MenuTarget::Folder)
                }
            })
            .collect();
        if let (Some(data), Some(deletes)) = (market.data.as_deref(), market.deletes)
            && crate::marketplace::delete_involves_listings(&model, &market.worn, data, &targets)
        {
            let mut deletes = deletes;
            deletes.write(crate::marketplace::MarketplaceDelete { targets });
            return;
        }
        let mut trashed = false;
        for key in selection.keys_in_view_order(view.rows()) {
            // The shortcut sends only what the context menu would have offered
            // Delete for. [`can_delete_row`] is that one predicate, so a row
            // already in the Trash is refused here exactly as the menu offers
            // Purge instead of Delete there, and a Library row or a system
            // folder is left alone by both.
            if !can_delete_row(&model, key) {
                continue;
            }
            match key {
                RowKey::Item(item_key) => {
                    // Resolved by the guard; re-read for the folder to refresh.
                    if let Some(item) = model.find_item(item_key) {
                        commands.write(SlCommand(Command::MoveInventoryItem {
                            item_id: item.item_id,
                            folder_id: trash,
                            new_name: String::new(),
                        }));
                        query_folder_page(item.folder_id, &mut commands);
                        trashed = true;
                    }
                }
                RowKey::Folder(folder_key) => {
                    commands.write(SlCommand(Command::MoveInventoryFolder {
                        folder_id: folder_key,
                        parent_id: trash,
                    }));
                    commands.write(SlCommand(Command::QueryInventoryFolders));
                    trashed = true;
                }
            }
        }
        if trashed {
            query_folder_page(trash, &mut commands);
        }
    }
}

#[cfg(test)]
mod active_gesture_tests {
    use super::{ActiveGestures, ingest_active_gestures};
    use bevy::prelude::*;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{
        Command, GestureActivation, InventoryKey, SlCommand, SlEvent, SlSessionEvent, Uuid,
    };

    /// A gesture with item id `item`.
    fn gesture(item: u128) -> GestureActivation {
        GestureActivation {
            item_id: InventoryKey::from(Uuid::from_u128(item)),
            asset_id: Uuid::from_u128(item.wrapping_add(1)),
        }
    }

    /// The login answer's array states the whole set: what it names is
    /// active, and a gesture the last session left active and the new login
    /// does not name is not.
    #[test]
    fn the_login_array_states_the_active_set() {
        let mut app = App::new();
        app.add_message::<SlEvent>()
            .add_message::<SlCommand>()
            .init_resource::<ActiveGestures>()
            .add_systems(Update, ingest_active_gestures);
        app.world_mut()
            .resource_mut::<ActiveGestures>()
            .items
            .insert(InventoryKey::from(Uuid::from_u128(0x99)));
        app.world_mut()
            .write_message(SlEvent(SlSessionEvent::ActiveGestures(vec![
                gesture(0x10),
                gesture(0x20),
            ])));
        app.update();
        let mut active: Vec<InventoryKey> = app
            .world()
            .resource::<ActiveGestures>()
            .items
            .iter()
            .copied()
            .collect();
        active.sort_unstable();
        assert_eq!(
            active,
            vec![
                InventoryKey::from(Uuid::from_u128(0x10)),
                InventoryKey::from(Uuid::from_u128(0x20)),
            ]
        );
    }

    /// Any activation or deactivation sent, whoever sent it, moves the set.
    #[test]
    fn every_activation_sent_moves_the_set() {
        let mut app = App::new();
        app.add_message::<SlEvent>()
            .add_message::<SlCommand>()
            .init_resource::<ActiveGestures>()
            .add_systems(Update, ingest_active_gestures);
        app.world_mut()
            .write_message(SlEvent(SlSessionEvent::ActiveGestures(vec![gesture(0x10)])));
        app.world_mut()
            .write_message(SlCommand(Command::ActivateGestures {
                gestures: vec![gesture(0x20)],
            }));
        app.world_mut()
            .write_message(SlCommand(Command::DeactivateGestures {
                item_ids: vec![InventoryKey::from(Uuid::from_u128(0x10))],
            }));
        app.update();
        let active: Vec<InventoryKey> = app
            .world()
            .resource::<ActiveGestures>()
            .items
            .iter()
            .copied()
            .collect();
        assert_eq!(active, vec![InventoryKey::from(Uuid::from_u128(0x20))]);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ActiveGestures, CAN_COPY, CAN_CREATE, CAN_CREATE_SETTINGS, CAN_CUT, CAN_DELETE, CAN_PASTE,
        CAN_PASTE_LINK, CAN_RENAME, CAN_SHOW_IN_MAIN, ClipboardMode, FOLDER_HAS_CALLING_CARDS,
        FOLDER_HAS_WEARABLES, FOLDER_HAS_WORN, FolderMenuFacts, GESTURE_ACTIVE, GESTURE_INACTIVE,
        IN_TRASH, INVENTORY_FOLDER_MENU, INVENTORY_ITEM_MENU, IS_CLOTHING, IS_LANDMARK, IS_OBJECT,
        IS_TRASH_FOLDER, IS_WEARABLE, InventoryClipboard, ItemMenuFacts, MenuTarget, NOT_IN_TRASH,
        NOT_WORN, RowKey, WORN, WornAttachments, can_delete_row, folder_conditions, is_worn,
        item_conditions, new_settings_item, outfit_add_commands, outfit_remove_commands,
        paste_commands, resolve_row_target, settings_caps_present, take_off_set, wear_set,
    };
    use crate::intents::PendingSettingsCreations;
    use crate::inventory::InventoryModel;
    use crate::menu::{MenuDef, MenuItemDef};
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{
        AgentKey, AssetType, CAP_UPDATE_SETTINGS_AGENT_INVENTORY,
        CAP_UPDATE_SETTINGS_TASK_INVENTORY, Command, FolderInfo, FolderState, FolderType,
        InventoryFolderKey, InventoryKey, InventoryType, ItemInfo, Permissions, Permissions5,
        SettingsKind, Uuid, Wearable, WearableType,
    };
    use std::collections::{HashMap, HashSet};

    /// **A settings item is created by the simulator, and its kind rides the
    /// subtype byte.**
    ///
    /// This is pinned because getting it wrong fails *silently on every grid*:
    /// the previous implementation uploaded through `NewFileAgentInventory`,
    /// which has no settings arm — OpenSim filed the item as a **Texture** (its
    /// `UploadCompleteHandler` leaves `assType`/`inType` at `0`) and Second Life
    /// created nothing at all. Neither said so, and no test noticed, because
    /// nothing here had ever asserted what goes on the wire.
    ///
    /// The subtype byte is the whole of how the simulator learns a settings
    /// item's kind — it stamps the item's `flags` from it — so a wrong byte is a
    /// sky filed as a water, and a `WearableType` that does not round-trip
    /// through `to_code` would be a kind lost on the way to the encoder.
    #[test]
    fn a_new_settings_item_asks_the_simulator_and_carries_its_subtype() {
        let dest = InventoryFolderKey::from(Uuid::from_u128(0x5E));
        for kind in [
            SettingsKind::Sky,
            SettingsKind::Water,
            SettingsKind::DayCycle,
        ] {
            let Command::CreateInventoryItem(new) = new_settings_item(kind, "New Thing", dest)
            else {
                unreachable!("a settings item is minted by CreateInventoryItem");
            };
            assert_eq!(new.folder_id, dest);
            assert_eq!(new.asset_type, AssetType::Settings);
            assert_eq!(new.inv_type, InventoryType::Settings);
            assert_eq!(
                new.wearable_type.to_code(),
                kind.subtype(),
                "{kind:?} lost its subtype byte"
            );
            // Nil: no asset of ours is associated, which is what tells the
            // simulator to author the default one for the kind.
            assert_eq!(new.transaction_id, Uuid::nil());
            assert_eq!(new.name, "New Thing");
        }
    }

    /// **A Save As body is written onto the item the simulator made, not
    /// uploaded.**
    ///
    /// The queue is what carries the body across the gap between asking for the
    /// item and being told its id, and it is *one* queue for the whole viewer
    /// on purpose: the library window's New Sky and an editor's Save As land in
    /// the same untagged reply stream, so two queues would each pop on the
    /// other's creation and a Save As would write its frame onto somebody
    /// else's fresh item. Order is the whole of the correlation, so this pins
    /// it: interleave a bodyless creation with an authored one and each has to
    /// come back out as it went in.
    #[test]
    fn the_settings_creation_queue_keeps_its_bodies_in_order()
    -> Result<(), Box<dyn core::error::Error>> {
        let mut queue = PendingSettingsCreations::default();
        queue.enqueue(SettingsKind::Sky, None);
        queue.enqueue(SettingsKind::Water, Some(b"a water frame".to_vec()));
        queue.enqueue(SettingsKind::DayCycle, None);

        let first = queue.take_next().ok_or("the sky was asked for first")?;
        assert_eq!(first.kind, SettingsKind::Sky);
        assert!(
            first.body.is_none(),
            "New Sky keeps the simulator's default"
        );

        let second = queue.take_next().ok_or("the water was asked for second")?;
        assert_eq!(second.kind, SettingsKind::Water);
        assert_eq!(second.body.as_deref(), Some(b"a water frame".as_slice()));

        let third = queue
            .take_next()
            .ok_or("the day cycle was asked for last")?;
        assert_eq!(third.kind, SettingsKind::DayCycle);
        assert!(third.body.is_none());

        assert!(queue.take_next().is_none(), "nothing else was asked for");
        Ok(())
    }

    /// **A new wearable is made the reference's way, never uploaded.**
    ///
    /// Second Life takes clothing and body parts over `NewFileAgentInventory`
    /// only at L$ 10, so New Shirt / New Shape upload the default asset under a
    /// fresh transaction and create the item naming it, with the slot on the
    /// subtype byte — and register that transaction, which is what the item's
    /// arrival will be matched by.
    #[test]
    fn a_new_wearable_is_created_on_its_upload() -> Result<(), String> {
        use super::{CreateSinks, SettingsInventorySupport, dispatch_create};
        use bevy::ecs::message::{MessageWriter, Messages};
        use bevy::ecs::system::{ResMut, RunSystemOnce as _};
        use bevy::prelude::World;
        use sl_client_bevy::{SlCommand, TransactionId};

        let dest = InventoryFolderKey::from(Uuid::from_u128(0x5E));
        let mut world = World::new();
        world.init_resource::<crate::intents::PendingItemCreations>();
        world.init_resource::<PendingSettingsCreations>();
        world.init_resource::<crate::inventory::InlineRename>();
        world.init_resource::<Messages<SlCommand>>();
        world.init_resource::<Messages<crate::inventory::InventoryUiAction>>();
        for (action, slot, asset_type) in [
            ("new-shirt", WearableType::Shirt, AssetType::Clothing),
            ("new-shape", WearableType::Shape, AssetType::Bodypart),
        ] {
            let handled =
                world
                    .run_system_once(
                        move |mut pending_creations: ResMut<
                            crate::intents::PendingItemCreations,
                        >,
                              mut settings_creations: ResMut<PendingSettingsCreations>,
                              mut rename: ResMut<crate::inventory::InlineRename>,
                              mut commands: MessageWriter<SlCommand>,
                              mut ui_actions: MessageWriter<
                            crate::inventory::InventoryUiAction,
                        >| {
                            dispatch_create(
                                action,
                                dest,
                                None,
                                None,
                                SettingsInventorySupport::new(true),
                                CreateSinks {
                                    pending_creations: &mut pending_creations,
                                    settings_creations: &mut settings_creations,
                                    commands: &mut commands,
                                    ui_actions: &mut ui_actions,
                                    rename: &mut rename,
                                },
                            )
                        },
                    )
                    .map_err(|error| error.to_string())?;
            assert!(handled, "{action} is a creator");
            let sent: Vec<Command> = world
                .resource_mut::<Messages<SlCommand>>()
                .drain()
                .map(|SlCommand(command)| command)
                .collect();
            let [Command::CreateInventoryItemWithAsset { item: new, data }] = sent.as_slice()
            else {
                return Err(format!("{action} sent {sent:?}"));
            };
            assert_eq!(
                (
                    new.folder_id,
                    new.asset_type,
                    new.inv_type,
                    new.wearable_type
                ),
                (dest, asset_type, InventoryType::Wearable, slot),
                "{action}"
            );
            assert!(!new.transaction_id.is_nil(), "{action} bound no upload");
            let asset = sl_client_bevy::WearableAsset::parse(&String::from_utf8_lossy(data))
                .map_err(|error| format!("{action}'s asset does not parse: {error:?}"))?;
            assert_eq!(asset.wearable_type, slot);
            let registered = world
                .resource_mut::<crate::intents::PendingItemCreations>()
                .take(TransactionId::from(new.transaction_id));
            assert_eq!(
                registered.map(|creation| creation.name),
                Some(new.name.clone()),
                "{action}'s transaction was not registered"
            );
        }
        Ok(())
    }

    /// A wearable item announced with transaction `transaction`.
    fn wearable_created(id: u128, transaction: Uuid) -> sl_client_bevy::SlEvent {
        let agent = AgentKey::from(Uuid::from_u128(0xA9));
        sl_client_bevy::SlEvent(sl_client_bevy::SlSessionEvent::InventoryItemCreated {
            sim_approved: true,
            transaction_id: transaction,
            callback_id: None,
            item: sl_client_bevy::InventoryItem {
                item_id: InventoryKey::from(Uuid::from_u128(id)),
                folder_id: InventoryFolderKey::from(Uuid::from_u128(0xF0)),
                name: "New Shirt".to_owned(),
                description: String::new(),
                asset_id: Uuid::from_u128(0xA55E7),
                item_type: i8::try_from(AssetType::Clothing.to_code()).unwrap_or(-1),
                inv_type: i8::try_from(InventoryType::Wearable.to_code()).unwrap_or(-1),
                flags: u32::from(WearableType::Shirt.to_code()),
                sale_type: 0,
                sale_price: None,
                creation_date: 0,
                owner: sl_client_bevy::OwnerKey::Agent(agent),
                last_owner_id: Uuid::nil(),
                creator_id: agent,
                group: None,
                permissions: Permissions5 {
                    base: Permissions::empty(),
                    owner: Permissions::empty(),
                    group: Permissions::empty(),
                    everyone: Permissions::empty(),
                    next_owner: Permissions::empty(),
                },
            },
        })
    }

    /// Feed `events` to the wearable-creation consumer with creations under
    /// `transactions` in flight, returning what it published and the
    /// notifications it raised.
    fn wearable_creations(
        transactions: &[u128],
        events: Vec<sl_client_bevy::SlEvent>,
    ) -> (
        Vec<(Uuid, Option<InventoryKey>)>,
        Vec<sl_viewer_notifications::ShowNotification>,
    ) {
        use crate::intents::{ItemCreationFinished, PendingItemCreations};
        use bevy::prelude::{App, Update};
        use sl_client_bevy::TransactionId;

        let mut app = App::new();
        app.add_message::<sl_client_bevy::SlEvent>()
            .add_message::<ItemCreationFinished>()
            .add_message::<sl_viewer_notifications::ShowNotification>()
            .init_resource::<PendingItemCreations>()
            .add_systems(Update, super::handle_item_creations);
        for transaction in transactions {
            app.world_mut()
                .resource_mut::<PendingItemCreations>()
                .enqueue(
                    TransactionId::from(Uuid::from_u128(*transaction)),
                    "New Shirt",
                );
        }
        for event in events {
            app.world_mut().write_message(event);
        }
        app.update();
        let finished = app
            .world_mut()
            .resource_mut::<bevy::ecs::message::Messages<ItemCreationFinished>>()
            .drain()
            .map(|done| (done.transaction.get(), done.item))
            .collect();
        let notices = app
            .world_mut()
            .resource_mut::<bevy::ecs::message::Messages<sl_viewer_notifications::ShowNotification>>()
            .drain()
            .collect();
        (finished, notices)
    }

    /// **A wearable creation is finished by the item that names its
    /// transaction**, whatever order the items arrive in — and an item nobody
    /// here asked for (a nil transaction: an accepted offer, a New Script) is
    /// left alone.
    #[test]
    fn a_wearable_creation_is_matched_by_its_transaction() {
        let (finished, notices) = wearable_creations(
            &[0x71, 0x72],
            vec![
                wearable_created(0xB1, Uuid::nil()),
                wearable_created(0xB2, Uuid::from_u128(0x72)),
                wearable_created(0xB3, Uuid::from_u128(0x71)),
            ],
        );
        assert_eq!(
            finished,
            vec![
                (
                    Uuid::from_u128(0x72),
                    Some(InventoryKey::from(Uuid::from_u128(0xB2)))
                ),
                (
                    Uuid::from_u128(0x71),
                    Some(InventoryKey::from(Uuid::from_u128(0xB3)))
                ),
            ]
        );
        assert!(notices.is_empty(), "a success raised {notices:?}");
    }

    /// **A refused wearable upload says so** — the reference's
    /// `CannotSaveToAssetStore` — and finishes its creation empty, while a
    /// refused upload that is not a creation (an in-place save) is not this
    /// consumer's to report.
    #[test]
    fn a_refused_wearable_upload_says_so() {
        let refused = |transaction: u128| {
            sl_client_bevy::SlEvent(sl_client_bevy::SlSessionEvent::InventoryAssetSaved {
                transaction_id: Some(sl_client_bevy::TransactionId::from(Uuid::from_u128(
                    transaction,
                ))),
                asset_id: Uuid::from_u128(0xA5),
                success: false,
            })
        };
        let (finished, notices) = wearable_creations(&[0x71], vec![refused(0x99), refused(0x71)]);
        assert_eq!(finished, vec![(Uuid::from_u128(0x71), None)]);
        assert_eq!(
            notices
                .iter()
                .map(|notice| notice.template)
                .collect::<Vec<_>>(),
            vec!["CannotSaveToAssetStore"]
        );
    }

    /// A minimal item of the given types, owned with the given owner mask.
    fn item(id: u128, inv_type: InventoryType, asset_type: AssetType, owner_mask: u32) -> ItemInfo {
        ItemInfo {
            item_id: InventoryKey::from(Uuid::from_u128(id)),
            folder_id: InventoryFolderKey::from(Uuid::from_u128(0xF0)),
            name: "Thing".to_owned(),
            description: String::new(),
            asset_id: Uuid::from_u128(0xA0),
            asset_type,
            inv_type,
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

    /// A folder info of the given type.
    fn folder(id: u128, folder_type: FolderType) -> FolderInfo {
        FolderInfo {
            folder_id: InventoryFolderKey::from(Uuid::from_u128(id)),
            parent_id: Some(InventoryFolderKey::from(Uuid::from_u128(0x01))),
            name: "Folder".to_owned(),
            folder_type,
            version: 1,
            state: FolderState::Unknown,
        }
    }

    /// **Purging a folder reads its parent again**: the folder list a
    /// purge also asks for only ever adds, so it is the parent's complete
    /// page that prunes the purged folder from the tree. Purging only re-read
    /// an item's folder, and a folder purged from the Trash stayed listed
    /// there although the grid had deleted it (found by
    /// `test-e2e-live-object-buy` on OpenSim). Each folder is read once.
    #[test]
    fn a_purge_reads_again_the_folders_its_rows_sat_in() {
        use super::{MenuTarget, purge_commands};
        let trash = InventoryFolderKey::from(Uuid::from_u128(0x01));
        let elsewhere = InventoryFolderKey::from(Uuid::from_u128(0xF0));
        let bought = folder(0x30, FolderType::None);
        let other = folder(0x31, FolderType::None);
        let thing = item(0x40, InventoryType::Object, AssetType::Object, 0);

        let (removal, refresh) = purge_commands(&[
            MenuTarget::Folder(bought.clone()),
            MenuTarget::Folder(other.clone()),
        ]);
        assert!(
            matches!(
                removal.as_slice(),
                [
                    Command::RemoveInventoryFolders(removed),
                    Command::QueryInventoryFolders,
                ] if *removed == [bought.folder_id, other.folder_id]
            ),
            "{removal:?}"
        );
        assert_eq!(refresh, vec![trash]);

        let (removal, refresh) = purge_commands(&[MenuTarget::Item(thing.clone())]);
        assert!(
            matches!(
                removal.as_slice(),
                [Command::RemoveInventoryItems(removed)] if *removed == [thing.item_id]
            ),
            "{removal:?}"
        );
        assert_eq!(refresh, vec![elsewhere]);

        let (removal, refresh) = purge_commands(&[
            MenuTarget::Item(thing.clone()),
            MenuTarget::Folder(bought.clone()),
        ]);
        assert!(
            matches!(
                removal.as_slice(),
                [
                    Command::RemoveInventoryObjects { folder_ids, item_ids },
                    Command::QueryInventoryFolders,
                ] if *folder_ids == [bought.folder_id] && *item_ids == [thing.item_id]
            ),
            "{removal:?}"
        );
        let mut both = vec![trash, elsewhere];
        both.sort_unstable();
        assert_eq!(refresh, both);

        let (removal, refresh) = purge_commands(&[]);
        assert!(removal.is_empty() && refresh.is_empty());
    }

    /// Every (label, action) pair of a menu, in order, submenus flattened.
    fn entries(menu: &'static MenuDef) -> Vec<(&'static str, &'static str)> {
        fn walk(menu: &'static MenuDef, out: &mut Vec<(&'static str, &'static str)>) {
            for entry in menu.items {
                match entry {
                    MenuItemDef::Command(command) => out.push((command.label_key, command.action)),
                    MenuItemDef::Submenu(sub) | MenuItemDef::SubmenuWhen(sub, _) => {
                        walk(sub, out);
                    }
                    // A dynamic submenu has no authored entries to walk.
                    MenuItemDef::DynamicSubmenu { .. } | MenuItemDef::Separator => {}
                }
            }
        }
        let mut out = Vec::new();
        walk(menu, &mut out);
        out
    }

    /// **The item menu's entry table, pinned.** Reordering or renaming an entry
    /// re-teaches every user's muscle memory; an intended move must edit this
    /// table in the same commit (the pie-menu address-test convention).
    #[test]
    fn item_menu_keeps_every_entry() {
        let expected: Vec<(&str, &str)> = vec![
            ("menu-inv-share", "share"),
            ("menu-inv-open", "open"),
            ("menu-inv-properties", "properties"),
            ("menu-inv-show-in-main-view", "show-in-main"),
            ("menu-inv-rename", "rename"),
            ("menu-inv-copy-asset-uuid", "copy-asset-uuid"),
            ("menu-inv-send-with-autoresponses", "set-autoresponse-item"),
            ("menu-inv-copy", "copy"),
            ("menu-inv-cut", "cut"),
            ("menu-inv-paste", "paste"),
            ("menu-inv-paste-as-link", "paste-link"),
            ("menu-inv-delete", "delete"),
            ("menu-inv-purge-item", "purge"),
            ("menu-inv-restore-item", "restore"),
            ("menu-inv-teleport", "teleport"),
            ("menu-inv-about-landmark", "about-landmark"),
            ("menu-inv-show-on-map", "show-on-map"),
            ("menu-inv-play", "play-sound"),
            ("menu-inv-play-inworld", "play-inworld"),
            ("menu-inv-play-locally", "play-locally"),
            ("menu-inv-send-instant-message", "send-im"),
            ("menu-inv-start-conference-chat", "start-conference"),
            ("menu-inv-offer-teleport", "offer-teleport"),
            ("menu-inv-play", "play-gesture"),
            ("menu-inv-activate", "activate-gesture"),
            ("menu-inv-deactivate", "deactivate-gesture"),
            ("menu-inv-save-as", "save-as"),
            ("menu-inv-wear", "wear-wearable"),
            ("menu-inv-add", "add-wearable"),
            ("menu-inv-take-off", "take-off"),
            ("menu-inv-edit", "edit-wearable"),
            ("menu-inv-edit", "edit-material"),
            ("menu-inv-wear", "attach"),
            ("menu-inv-add", "attach-add"),
            ("menu-inv-chest-1", "attach-point-1"),
            ("menu-inv-skull-2", "attach-point-2"),
            ("menu-inv-left-shoulder-3", "attach-point-3"),
            ("menu-inv-right-shoulder-4", "attach-point-4"),
            ("menu-inv-left-hand-5", "attach-point-5"),
            ("menu-inv-right-hand-6", "attach-point-6"),
            ("menu-inv-left-foot-7", "attach-point-7"),
            ("menu-inv-right-foot-8", "attach-point-8"),
            ("menu-inv-spine-9", "attach-point-9"),
            ("menu-inv-pelvis-10", "attach-point-10"),
            ("menu-inv-mouth-11", "attach-point-11"),
            ("menu-inv-chin-12", "attach-point-12"),
            ("menu-inv-left-ear-13", "attach-point-13"),
            ("menu-inv-right-ear-14", "attach-point-14"),
            ("menu-inv-left-eyeball-15", "attach-point-15"),
            ("menu-inv-right-eyeball-16", "attach-point-16"),
            ("menu-inv-nose-17", "attach-point-17"),
            ("menu-inv-r-upper-arm-18", "attach-point-18"),
            ("menu-inv-r-forearm-19", "attach-point-19"),
            ("menu-inv-l-upper-arm-20", "attach-point-20"),
            ("menu-inv-l-forearm-21", "attach-point-21"),
            ("menu-inv-right-hip-22", "attach-point-22"),
            ("menu-inv-r-upper-leg-23", "attach-point-23"),
            ("menu-inv-r-lower-leg-24", "attach-point-24"),
            ("menu-inv-left-hip-25", "attach-point-25"),
            ("menu-inv-l-upper-leg-26", "attach-point-26"),
            ("menu-inv-l-lower-leg-27", "attach-point-27"),
            ("menu-inv-stomach-28", "attach-point-28"),
            ("menu-inv-left-pec-29", "attach-point-29"),
            ("menu-inv-right-pec-30", "attach-point-30"),
            ("menu-inv-neck-39", "attach-point-39"),
            ("menu-inv-avatar-center-40", "attach-point-40"),
            ("menu-inv-left-ring-finger-41", "attach-point-41"),
            ("menu-inv-right-ring-finger-42", "attach-point-42"),
            ("menu-inv-tail-base-43", "attach-point-43"),
            ("menu-inv-tail-tip-44", "attach-point-44"),
            ("menu-inv-left-wing-45", "attach-point-45"),
            ("menu-inv-right-wing-46", "attach-point-46"),
            ("menu-inv-jaw-47", "attach-point-47"),
            ("menu-inv-alt-left-ear-48", "attach-point-48"),
            ("menu-inv-alt-right-ear-49", "attach-point-49"),
            ("menu-inv-alt-left-eye-50", "attach-point-50"),
            ("menu-inv-alt-right-eye-51", "attach-point-51"),
            ("menu-inv-tongue-52", "attach-point-52"),
            ("menu-inv-groin-53", "attach-point-53"),
            ("menu-inv-left-hind-foot-54", "attach-point-54"),
            ("menu-inv-right-hind-foot-55", "attach-point-55"),
            ("menu-inv-center-2", "attach-point-31"),
            ("menu-inv-top-right", "attach-point-32"),
            ("menu-inv-top", "attach-point-33"),
            ("menu-inv-top-left", "attach-point-34"),
            ("menu-inv-center", "attach-point-35"),
            ("menu-inv-bottom-left", "attach-point-36"),
            ("menu-inv-bottom", "attach-point-37"),
            ("menu-inv-bottom-right", "attach-point-38"),
            ("menu-inv-restore-to-last-position", "restore-to-world"),
            ("menu-inv-touch", "touch"),
            ("menu-inv-detach-from-yourself", "detach"),
            ("menu-inv-edit", "edit-settings"),
            ("menu-inv-apply-only-to-myself", "settings-apply-local"),
            ("menu-inv-apply-to-parcel", "settings-apply-parcel"),
            (
                "menu-inv-marketplace-edit-listing",
                "marketplace-edit-listing",
            ),
            ("menu-inv-marketplace-copy", "marketplace-copy"),
            ("menu-inv-marketplace-move", "marketplace-move"),
        ];
        assert_eq!(
            entries(&INVENTORY_ITEM_MENU),
            expected,
            "an item context-menu entry moved — if intended, bless it by editing this table"
        );
    }

    /// **The folder menu's entry table, pinned.** As above.
    #[test]
    fn folder_menu_keeps_every_entry() {
        let expected: Vec<(&str, &str)> = vec![
            (
                "menu-inv-marketplace-create-listing",
                "marketplace-create-listing",
            ),
            (
                "menu-inv-marketplace-associate-listing",
                "marketplace-associate-listing",
            ),
            (
                "menu-inv-marketplace-get-listing",
                "marketplace-get-listing",
            ),
            (
                "menu-inv-marketplace-check-listing",
                "marketplace-check-listing",
            ),
            (
                "menu-inv-marketplace-edit-listing",
                "marketplace-edit-listing",
            ),
            ("menu-inv-marketplace-list", "marketplace-list"),
            ("menu-inv-marketplace-unlist", "marketplace-unlist"),
            ("menu-inv-marketplace-activate", "marketplace-activate"),
            ("menu-inv-marketplace-deactivate", "marketplace-deactivate"),
            ("menu-inv-share", "share"),
            ("menu-inv-empty-trash", "empty-trash"),
            ("menu-inv-empty-lost-and-found", "empty-lost-and-found"),
            ("menu-inv-cleanup-broken-links", "cleanup-broken-links"),
            ("menu-inv-new-folder", "new-folder"),
            ("menu-inv-new-script", "new-script"),
            ("menu-inv-new-notecard", "new-notecard"),
            ("menu-inv-new-gesture", "new-gesture"),
            ("menu-inv-new-shirt", "new-shirt"),
            ("menu-inv-new-pants", "new-pants"),
            ("menu-inv-new-shoes", "new-shoes"),
            ("menu-inv-new-socks", "new-socks"),
            ("menu-inv-new-jacket", "new-jacket"),
            ("menu-inv-new-skirt", "new-skirt"),
            ("menu-inv-new-gloves", "new-gloves"),
            ("menu-inv-new-undershirt", "new-undershirt"),
            ("menu-inv-new-underpants", "new-underpants"),
            ("menu-inv-new-alpha-mask", "new-alpha"),
            ("menu-inv-new-tattoo", "new-tattoo"),
            ("menu-inv-new-universal", "new-universal"),
            ("menu-inv-new-physics", "new-physics"),
            ("menu-inv-new-shape", "new-shape"),
            ("menu-inv-new-skin", "new-skin"),
            ("menu-inv-new-hair", "new-hair"),
            ("menu-inv-new-eyes", "new-eyes"),
            ("menu-inv-replace-current-outfit", "replace-outfit"),
            ("menu-inv-add-to-current-outfit", "add-to-outfit"),
            ("menu-inv-remove-from-current-outfit", "remove-from-outfit"),
            ("menu-inv-start-conference-chat", "start-conference"),
            ("menu-inv-rename", "rename"),
            ("menu-inv-cut", "cut"),
            ("menu-inv-copy", "copy"),
            ("menu-inv-paste", "paste"),
            ("menu-inv-paste-as-link", "paste-link"),
            ("menu-inv-delete", "delete"),
            ("menu-inv-purge-item", "purge"),
            ("menu-inv-restore-item", "restore"),
            ("menu-inv-marketplace-copy", "marketplace-copy"),
            ("menu-inv-marketplace-move", "marketplace-move"),
        ];
        assert_eq!(
            entries(&INVENTORY_FOLDER_MENU),
            expected,
            "a folder context-menu entry moved — if intended, bless it by editing this table"
        );
    }

    /// **The + (create) menu's entry table, pinned.** As the context menus.
    #[test]
    fn add_menu_keeps_every_entry() {
        let expected: Vec<(&str, &str)> = vec![
            ("menu-inv-image", "upload-image"),
            ("menu-inv-sound", "upload-sound"),
            ("menu-inv-animation", "upload-animation"),
            ("menu-inv-model", "upload-model"),
            ("menu-inv-material", "upload-material"),
            ("menu-inv-bulk", "upload-bulk"),
            ("menu-inv-new-folder", "new-folder"),
            ("menu-inv-new-script", "new-script"),
            ("menu-inv-new-notecard", "new-notecard"),
            ("menu-inv-new-gesture", "new-gesture"),
            ("menu-inv-new-material", "new-material"),
            ("menu-inv-new-shirt", "new-shirt"),
            ("menu-inv-new-pants", "new-pants"),
            ("menu-inv-new-shoes", "new-shoes"),
            ("menu-inv-new-socks", "new-socks"),
            ("menu-inv-new-jacket", "new-jacket"),
            ("menu-inv-new-skirt", "new-skirt"),
            ("menu-inv-new-gloves", "new-gloves"),
            ("menu-inv-new-undershirt", "new-undershirt"),
            ("menu-inv-new-underpants", "new-underpants"),
            ("menu-inv-new-alpha-mask", "new-alpha"),
            ("menu-inv-new-tattoo", "new-tattoo"),
            ("menu-inv-new-universal", "new-universal"),
            ("menu-inv-new-physics", "new-physics"),
            ("menu-inv-new-shape", "new-shape"),
            ("menu-inv-new-skin", "new-skin"),
            ("menu-inv-new-hair", "new-hair"),
            ("menu-inv-new-eyes", "new-eyes"),
            ("menu-inv-new-sky", "new-sky"),
            ("menu-inv-new-water", "new-water"),
            ("menu-inv-new-day-cycle", "new-daycycle"),
            ("menu-inv-shop", "shop"),
        ];
        assert_eq!(
            entries(&super::INVENTORY_ADD_MENU),
            expected,
            "a + (create) menu entry moved — if intended, bless it by editing this table"
        );
    }

    /// **Both settings caps, or none of the settings surfaces.**
    ///
    /// The reference's `LLEnvironment::isInventoryEnabled` is an `&&` over two
    /// capability names, and it is the predicate every settings creator and save
    /// in this viewer is gated on. Pinned because an `||` here would be invisible
    /// on the grids that grant both and wrong on the ones that do not: the button
    /// would be live and the create dropped in silence.
    #[test]
    fn settings_support_needs_both_capabilities() {
        let caps = |names: &[&str]| {
            names
                .iter()
                .map(|name| ((*name).to_owned(), "http://example.invalid/".to_owned()))
                .collect::<HashMap<String, String>>()
        };
        assert!(settings_caps_present(&caps(&[
            CAP_UPDATE_SETTINGS_AGENT_INVENTORY,
            CAP_UPDATE_SETTINGS_TASK_INVENTORY,
        ])));
        assert!(!settings_caps_present(&caps(&[
            CAP_UPDATE_SETTINGS_AGENT_INVENTORY
        ])));
        assert!(!settings_caps_present(&caps(&[
            CAP_UPDATE_SETTINGS_TASK_INVENTORY
        ])));
        assert!(!settings_caps_present(&caps(&[])));
    }

    /// **The three settings creators are greyed on a grid that cannot hold one.**
    ///
    /// The gate has two halves — this condition on the entries, and the refusal
    /// inside `dispatch_create` — and the second is unreachable from a menu with
    /// the first in place. Pinned so a later edit to the submenu cannot drop the
    /// condition and leave a live entry over a create the grid discards.
    #[test]
    fn the_settings_creators_are_gated_on_the_grid() {
        let mut seen = 0;
        for entry in super::NEW_SETTINGS_MENU.items {
            let MenuItemDef::Command(command) = entry else {
                continue;
            };
            assert_eq!(
                command.enabled_when,
                Some(CAN_CREATE_SETTINGS),
                "{} must be greyed where settings cannot be stored",
                command.action
            );
            seen += 1;
        }
        assert_eq!(seen, 3, "the sky, the water and the day cycle");
    }

    /// "Show in Main view" is offered only on the flat membership tabs (Worn /
    /// Recent), where `in_membership_tab` is set; the Everything tree, which
    /// already shows the item in place, never holds the condition.
    #[test]
    fn show_in_main_only_on_membership_tabs() {
        let thing = item(1, InventoryType::Notecard, AssetType::Notecard, 0);
        let on_tree = item_conditions(&thing, ItemMenuFacts::default());
        assert!(!on_tree.contains(&CAN_SHOW_IN_MAIN));

        let on_membership = item_conditions(
            &thing,
            ItemMenuFacts {
                in_membership_tab: true,
                ..ItemMenuFacts::default()
            },
        );
        assert!(on_membership.contains(&CAN_SHOW_IN_MAIN));
    }

    /// Share is enabled for own transferable items and own folders, withheld
    /// in the Library and for no-transfer items.
    #[test]
    fn share_follows_transfer_and_library() {
        use super::CAN_SHARE;
        let transferable = item(
            1,
            InventoryType::Notecard,
            AssetType::Notecard,
            Permissions::TRANSFER.bits(),
        );
        let held = item_conditions(&transferable, ItemMenuFacts::default());
        assert!(held.contains(&CAN_SHARE));

        let no_transfer = item(2, InventoryType::Notecard, AssetType::Notecard, 0);
        let held = item_conditions(&no_transfer, ItemMenuFacts::default());
        assert!(!held.contains(&CAN_SHARE));

        let held = item_conditions(
            &transferable,
            ItemMenuFacts {
                in_library: true,
                ..ItemMenuFacts::default()
            },
        );
        assert!(!held.contains(&CAN_SHARE));

        let user_folder = folder(3, FolderType::None);
        let held = folder_conditions(&user_folder, FolderMenuFacts::default());
        assert!(held.contains(&CAN_SHARE));
        let held = folder_conditions(
            &user_folder,
            FolderMenuFacts {
                in_library: true,
                ..FolderMenuFacts::default()
            },
        );
        assert!(!held.contains(&CAN_SHARE));
    }

    /// **Every inventory creator grants the next owner the reference's default:
    /// move, copy, modify and transfer.**
    ///
    /// The reference's `LLFloaterPerms::getNextOwnerPerms` always starts from
    /// `PERM_MOVE`; these creators once sent `0x0000_E000` without it, while a
    /// wearable's Save As sent `0x0008_E000` — three hand-written masks that had
    /// drifted apart.
    #[test]
    fn every_creator_grants_the_default_next_owner_mask() {
        use super::{
            CreateSinks, SettingsInventorySupport, default_wearable_asset, dispatch_create,
        };
        use bevy::ecs::message::{MessageWriter, Messages};
        use bevy::ecs::system::{ResMut, RunSystemOnce as _};
        use bevy::prelude::World;
        use sl_client_bevy::SlCommand;

        let dest = InventoryFolderKey::from(Uuid::from_u128(0x5E));
        let mut world = World::new();
        world.init_resource::<crate::intents::PendingItemCreations>();
        world.init_resource::<PendingSettingsCreations>();
        world.init_resource::<crate::inventory::InlineRename>();
        world.init_resource::<Messages<SlCommand>>();
        world.init_resource::<Messages<crate::inventory::InventoryUiAction>>();
        for action in [
            "new-script",
            "new-notecard",
            "new-gesture",
            "new-shirt",
            "new-shape",
        ] {
            let handled =
                world
                    .run_system_once(
                        move |mut pending_creations: ResMut<
                            crate::intents::PendingItemCreations,
                        >,
                              mut settings_creations: ResMut<PendingSettingsCreations>,
                              mut rename: ResMut<crate::inventory::InlineRename>,
                              mut commands: MessageWriter<SlCommand>,
                              mut ui_actions: MessageWriter<
                            crate::inventory::InventoryUiAction,
                        >| {
                            dispatch_create(
                                action,
                                dest,
                                None,
                                None,
                                SettingsInventorySupport::new(true),
                                CreateSinks {
                                    pending_creations: &mut pending_creations,
                                    settings_creations: &mut settings_creations,
                                    commands: &mut commands,
                                    ui_actions: &mut ui_actions,
                                    rename: &mut rename,
                                },
                            )
                        },
                    )
                    .ok();
            assert_eq!(handled, Some(true), "{action} is a creator");
        }
        let masks: Vec<Permissions> = world
            .resource_mut::<Messages<SlCommand>>()
            .drain()
            .filter_map(|SlCommand(command)| match command {
                Command::CreateScript {
                    next_owner_mask, ..
                } => Some(next_owner_mask),
                Command::CreateInventoryItem(new) => Some(new.next_owner_mask),
                Command::CreateInventoryItemWithAsset { item, .. } => Some(item.next_owner_mask),
                _ => None,
            })
            .collect();
        assert_eq!(masks, vec![Permissions::DEFAULT_NEXT_OWNER; 5]);
        assert!(Permissions::DEFAULT_NEXT_OWNER.contains(Permissions::MOVE));
        // A settings item and the default wearable's own permission block too.
        for kind in [
            SettingsKind::Sky,
            SettingsKind::Water,
            SettingsKind::DayCycle,
        ] {
            let Command::CreateInventoryItem(new) = new_settings_item(kind, "New Thing", dest)
            else {
                unreachable!("a settings item is minted by CreateInventoryItem");
            };
            assert_eq!(new.next_owner_mask, Permissions::DEFAULT_NEXT_OWNER);
        }
        let text = default_wearable_asset("New Shirt", WearableType::Shirt, None, None);
        assert!(
            text.contains("\t\tnext_owner_mask\t0008e000\n"),
            "the default wearable's next-owner line: {text}"
        );
    }

    /// A freshly authored default wearable parses back through the shared
    /// `.wearable` decoder with its version, type and (empty) sections
    /// intact — the byte-level contract with the reference importer.
    #[test]
    fn default_wearable_asset_round_trips() {
        use super::default_wearable_asset;
        let text = default_wearable_asset(
            "New Shirt",
            WearableType::Shirt,
            Some(AgentKey::from(Uuid::from_u128(7))),
            None,
        );
        let parsed = sl_client_bevy::WearableAsset::parse(&text).ok();
        assert_eq!(parsed.as_ref().map(|asset| asset.version), Some(22));
        assert_eq!(
            parsed.as_ref().map(|asset| asset.name.as_str()),
            Some("New Shirt")
        );
        assert_eq!(
            parsed.as_ref().map(|asset| asset.wearable_type),
            Some(WearableType::Shirt)
        );
        assert_eq!(parsed.as_ref().map(|asset| asset.params.len()), Some(0));
        assert_eq!(parsed.as_ref().map(|asset| asset.textures.len()), Some(0));
    }

    /// The wearable create actions map every slot, and asset types split
    /// body parts from clothing.
    #[test]
    fn wearable_slots_cover_every_creator() {
        use super::wearable_slot_of;
        assert_eq!(
            wearable_slot_of("new-shirt"),
            Some((WearableType::Shirt, "New Shirt"))
        );
        assert_eq!(
            wearable_slot_of("new-shape"),
            Some((WearableType::Shape, "New Shape"))
        );
        assert_eq!(wearable_slot_of("new-folder"), None);
        // Every creator entry of the two submenus resolves to a slot.
        for action in [
            "new-shirt",
            "new-pants",
            "new-shoes",
            "new-socks",
            "new-jacket",
            "new-skirt",
            "new-gloves",
            "new-undershirt",
            "new-underpants",
            "new-alpha",
            "new-tattoo",
            "new-universal",
            "new-physics",
            "new-shape",
            "new-skin",
            "new-hair",
            "new-eyes",
        ] {
            assert!(wearable_slot_of(action).is_some(), "unmapped: {action}");
        }
    }

    /// Replace Current Outfit keeps unreplaced body parts, swaps clothing
    /// wholesale, detaches worn attachments the folder lacks and adds the
    /// folder's own.
    #[test]
    fn replace_outfit_swaps_safely() {
        use super::outfit_replace_commands;
        // Currently worn: a shape, a shirt, and a tracked attachment.
        let current = vec![
            Wearable {
                item_id: InventoryKey::from(Uuid::from_u128(0x80)),
                asset_id: None,
                wearable_type: WearableType::Shape,
            },
            Wearable {
                item_id: InventoryKey::from(Uuid::from_u128(0x81)),
                asset_id: None,
                wearable_type: WearableType::Shirt,
            },
        ];
        let mut tracked = HashSet::new();
        let old_attachment = InventoryKey::from(Uuid::from_u128(0x82));
        tracked.insert(old_attachment);
        // The folder: new pants (clothing), and one new attachment. No body
        // parts, so the shape must survive.
        let mut pants = item(0x90, InventoryType::Wearable, AssetType::Clothing, 0);
        pants.flags = u32::from(WearableType::Pants.to_code());
        let new_attachment = item(0x91, InventoryType::Object, AssetType::Object, 0);

        let (commands, now_worn, no_longer) = outfit_replace_commands(
            &[pants.clone(), new_attachment.clone()],
            &current,
            &[],
            &tracked,
            Some(AgentKey::from(Uuid::from_u128(1))),
        );
        let set = commands
            .iter()
            .find_map(|command| match command {
                Command::SetWearing(set) => Some(set.clone()),
                _other => None,
            })
            .unwrap_or_default();
        // Shape kept, shirt gone, pants on.
        assert!(
            set.iter()
                .any(|worn| worn.wearable_type == WearableType::Shape)
        );
        assert!(
            !set.iter()
                .any(|worn| worn.item_id == InventoryKey::from(Uuid::from_u128(0x81)))
        );
        assert!(set.iter().any(|worn| worn.item_id == pants.item_id));
        // The old attachment detaches; the new one attaches alongside.
        assert!(commands.iter().any(|command| matches!(
            command,
            Command::DetachAttachmentIntoInventory { item_id } if *item_id == old_attachment
        )));
        assert!(commands.iter().any(|command| matches!(
            command,
            Command::RezAttachments { attachments, .. }
                if attachments.iter().any(|rez| rez.item_id == new_attachment.item_id)
        )));
        assert_eq!(now_worn, vec![new_attachment.item_id]);
        assert!(no_longer.contains(&old_attachment));
        assert!(no_longer.contains(&InventoryKey::from(Uuid::from_u128(0x81))));
    }

    /// COF link maintenance: wearing links the item in (dropping the
    /// replaced slot's links, never double-linking); removal drops exactly
    /// the targets' links.
    #[test]
    fn cof_links_follow_wear_and_removal() {
        use super::{cof_order_description, cof_remove_link_commands, cof_wear_link_commands};
        let cof = InventoryFolderKey::from(Uuid::from_u128(0xC0));
        let mut shirt = item(0x10, InventoryType::Wearable, AssetType::Clothing, 0);
        shirt.flags = u32::from(WearableType::Shirt.to_code());
        // An existing shirt-slot link to another item (the replaced shirt).
        let mut old_link = item(0x11, InventoryType::Wearable, AssetType::Other(24), 0);
        old_link.asset_id = Uuid::from_u128(0x12);
        old_link.description = cof_order_description(WearableType::Shirt, 0);
        let replaced = vec![InventoryKey::from(Uuid::from_u128(0x12))];
        let links = vec![(old_link.clone(), Some(WearableType::Shirt))];

        let batch = cof_wear_link_commands(Some(cof), &links, &shirt, &replaced);
        assert!(batch.iter().any(|command| matches!(
            command,
            Command::RemoveInventoryItems(removed) if removed.contains(&old_link.item_id)
        )));
        // The fresh link carries the slot's dense token: the replaced link is
        // gone, so the new shirt is layer 0.
        assert!(batch.iter().any(|command| matches!(
            command,
            Command::LinkInventoryItem(link)
                if link.folder_id == cof
                    && link.description == cof_order_description(WearableType::Shirt, 0)
        )));
        // Adding alongside (no replacement): the token continues the stack.
        let batch = cof_wear_link_commands(Some(cof), &links, &shirt, &[]);
        assert!(batch.iter().any(|command| matches!(
            command,
            Command::LinkInventoryItem(link)
                if link.description == cof_order_description(WearableType::Shirt, 1)
        )));
        // Already linked: nothing added.
        let mut own_link = item(0x13, InventoryType::Wearable, AssetType::Other(24), 0);
        own_link.asset_id = shirt.item_id.uuid();
        let batch = cof_wear_link_commands(
            Some(cof),
            &[(own_link, Some(WearableType::Shirt))],
            &shirt,
            &[],
        );
        assert!(batch.is_empty());
        // No COF located: a no-op.
        assert!(cof_wear_link_commands(None, &[], &shirt, &[]).is_empty());
        // Removal drops exactly the matching links.
        let batch = cof_remove_link_commands(&links, &[InventoryKey::from(Uuid::from_u128(0x12))]);
        assert!(matches!(
            batch.first(),
            Some(Command::RemoveInventoryItems(removed)) if removed.contains(&old_link.item_id)
        ));
        assert!(cof_remove_link_commands(&links, &[]).is_empty());
    }

    /// The ordering tokens round-trip, and removing a middle layer
    /// renumbers the survivors dense (via link-description updates).
    #[test]
    fn cof_layer_tokens_renumber_dense() {
        use super::{cof_order_description, cof_remove_link_commands, parse_order_token};
        assert_eq!(
            parse_order_token(&cof_order_description(WearableType::Tattoo, 3)),
            Some((WearableType::Tattoo.to_code(), 3))
        );
        assert_eq!(parse_order_token(""), None);
        assert_eq!(parse_order_token("a note"), None);

        // Three tattoo layers 0/1/2; remove the middle one.
        let make_link = |id: u128, target: u128, index: u32| {
            let mut link = item(id, InventoryType::Wearable, AssetType::Other(24), 0);
            link.asset_id = Uuid::from_u128(target);
            link.description = cof_order_description(WearableType::Tattoo, index);
            (link, Some(WearableType::Tattoo))
        };
        let links = vec![
            make_link(0x20, 0x30, 0),
            make_link(0x21, 0x31, 1),
            make_link(0x22, 0x32, 2),
        ];
        let batch = cof_remove_link_commands(&links, &[InventoryKey::from(Uuid::from_u128(0x31))]);
        // One removal batch, then exactly one renumber: layer 2 -> 1. The
        // untouched layer 0 gets no update.
        assert!(matches!(
            batch.first(),
            Some(Command::RemoveInventoryItems(removed))
                if removed == &vec![InventoryKey::from(Uuid::from_u128(0x21))]
        ));
        let updates: Vec<_> = batch
            .iter()
            .filter_map(|command| match command {
                Command::UpdateInventoryItem { item, .. } => {
                    Some((item.item_id, item.description.clone()))
                }
                _other => None,
            })
            .collect();
        assert_eq!(
            updates,
            vec![(
                InventoryKey::from(Uuid::from_u128(0x22)),
                cof_order_description(WearableType::Tattoo, 1)
            )]
        );
    }

    /// Multi-selection conditions are the intersection of every row's set —
    /// Delete survives only if every row is deletable, a type block only on
    /// a uniform selection — and a multi-selection withholds Rename.
    #[test]
    fn multi_select_conditions_intersect() {
        use super::intersect_conditions;
        let landmark = item(1, InventoryType::Landmark, AssetType::Landmark, 0);
        let object = item(2, InventoryType::Object, AssetType::Object, 0);
        let landmark_set = item_conditions(&landmark, ItemMenuFacts::default());
        let object_set = item_conditions(&object, ItemMenuFacts::default());
        let mixed = intersect_conditions(&[landmark_set.clone(), object_set.clone()]);
        // Mixed types: neither type block survives, the shared mutations do.
        assert!(!mixed.contains(&IS_LANDMARK));
        assert!(!mixed.contains(&IS_OBJECT));
        assert!(mixed.contains(&CAN_DELETE));
        assert!(mixed.contains(&CAN_CUT));
        // A multi-selection cannot rename, even though each row could.
        assert!(landmark_set.contains(&CAN_RENAME));
        assert!(!mixed.contains(&CAN_RENAME));
        // A single-row "intersection" keeps everything, rename included.
        let single = intersect_conditions(std::slice::from_ref(&landmark_set));
        assert_eq!(single, landmark_set);
        // A trashed row's absence of CAN_DELETE wins over the other row.
        let trashed = item_conditions(
            &object,
            ItemMenuFacts {
                in_trash: true,
                ..ItemMenuFacts::default()
            },
        );
        let with_trashed = intersect_conditions(&[object_set, trashed]);
        assert!(!with_trashed.contains(&CAN_DELETE));
    }

    /// Restore to Last Position is offered for an object at rest in the tree —
    /// not worn, not trashed, not a Library item, not a link — and on Second
    /// Life refuses a no-copy one, which the restore can lose; OpenSim takes it.
    #[test]
    fn restore_to_world_is_offered_and_guarded_as_the_reference_does() {
        use super::{CAN_RESTORE_TO_WORLD, restore_refused};
        let copyable = item(
            2,
            InventoryType::Object,
            AssetType::Object,
            Permissions::COPY.bits(),
        );
        assert!(
            item_conditions(&copyable, ItemMenuFacts::default()).contains(&CAN_RESTORE_TO_WORLD)
        );
        for facts in [
            ItemMenuFacts {
                worn: true,
                ..ItemMenuFacts::default()
            },
            ItemMenuFacts {
                in_trash: true,
                ..ItemMenuFacts::default()
            },
            ItemMenuFacts {
                in_library: true,
                ..ItemMenuFacts::default()
            },
        ] {
            assert!(!item_conditions(&copyable, facts).contains(&CAN_RESTORE_TO_WORLD));
        }
        let landmark = item(3, InventoryType::Landmark, AssetType::Landmark, 0);
        assert!(
            !item_conditions(&landmark, ItemMenuFacts::default()).contains(&CAN_RESTORE_TO_WORLD)
        );

        let no_copy = item(4, InventoryType::Object, AssetType::Object, 0);
        assert!(restore_refused(&no_copy, false), "Second Life");
        assert!(!restore_refused(&no_copy, true), "OpenSim");
        assert!(!restore_refused(&copyable, false));
    }

    /// Touch on a worn attachment is offered only while it is worn and its
    /// object handles touch, and never on a multi-selection (the reference
    /// disables it on every row but the first).
    #[test]
    fn touch_is_offered_for_one_worn_touchable_attachment() {
        use super::{ATTACHMENT_TOUCHABLE, intersect_conditions};
        let object = item(2, InventoryType::Object, AssetType::Object, 0);
        let touchable = ItemMenuFacts {
            worn: true,
            touchable_attachment: true,
            ..ItemMenuFacts::default()
        };
        let held = item_conditions(&object, touchable);
        assert!(held.contains(&ATTACHMENT_TOUCHABLE));
        for facts in [
            ItemMenuFacts {
                worn: true,
                ..ItemMenuFacts::default()
            },
            ItemMenuFacts {
                touchable_attachment: true,
                ..ItemMenuFacts::default()
            },
        ] {
            assert!(!item_conditions(&object, facts).contains(&ATTACHMENT_TOUCHABLE));
        }
        assert!(intersect_conditions(std::slice::from_ref(&held)).contains(&ATTACHMENT_TOUCHABLE));
        assert!(
            !intersect_conditions(&[held.clone(), held]).contains(&ATTACHMENT_TOUCHABLE),
            "a multi-selection withholds Touch"
        );
    }

    /// A link row (the Worn tab's, the COF's) touches the attachment of the
    /// item it links to: its asset id is what the object's `AttachItemID` names.
    #[test]
    fn a_link_row_stands_for_the_item_it_links_to() {
        use super::worn_item_id;
        let object = item(2, InventoryType::Object, AssetType::Object, 0);
        assert_eq!(worn_item_id(&object), object.item_id.uuid());
        let mut link = item(
            3,
            InventoryType::Object,
            AssetType::Other(sl_client_bevy::ASSET_CODE_LINK),
            0,
        );
        link.asset_id = object.item_id.uuid();
        assert_eq!(worn_item_id(&link), object.item_id.uuid());
    }

    /// The attach-point action strings parse back to their wire points, and
    /// anything else parses to nothing.
    #[test]
    fn attach_point_actions_round_trip() {
        use super::attach_point_of;
        use sl_client_bevy::AttachmentPoint;
        assert_eq!(
            attach_point_of("attach-point-1"),
            Some(AttachmentPoint::Chest)
        );
        assert_eq!(
            attach_point_of("attach-point-35"),
            Some(AttachmentPoint::HudCenter)
        );
        assert_eq!(
            attach_point_of("attach-point-55"),
            Some(AttachmentPoint::RightHindFoot)
        );
        assert_eq!(attach_point_of("attach"), None);
        assert_eq!(attach_point_of("attach-point-x"), None);
    }

    /// A Library item exposes no mutation capabilities, but stays copyable —
    /// the read-only rule the task pins.
    #[test]
    fn library_item_is_read_only_but_copyable() {
        let info = item(1, InventoryType::Notecard, AssetType::Notecard, 0);
        let held = item_conditions(
            &info,
            ItemMenuFacts {
                in_library: true,
                clipboard_has_entry: true,
                ..ItemMenuFacts::default()
            },
        );
        assert!(!held.contains(&CAN_RENAME));
        assert!(!held.contains(&CAN_CUT));
        assert!(!held.contains(&CAN_DELETE));
        assert!(!held.contains(&CAN_PASTE));
        assert!(!held.contains(&CAN_PASTE_LINK));
        assert!(held.contains(&CAN_COPY), "library items must stay copyable");
    }

    /// An own no-copy item may be renamed / cut / deleted but not copied; with
    /// an empty clipboard nothing is pasteable.
    #[test]
    fn own_item_capabilities_follow_permissions_and_clipboard() {
        let info = item(1, InventoryType::Notecard, AssetType::Notecard, 0);
        let held = item_conditions(&info, ItemMenuFacts::default());
        assert!(held.contains(&CAN_RENAME));
        assert!(held.contains(&CAN_CUT));
        assert!(held.contains(&CAN_DELETE));
        assert!(!held.contains(&CAN_COPY), "no copy permission, no Copy");
        assert!(!held.contains(&CAN_PASTE), "empty clipboard, no Paste");

        let copyable = item(
            2,
            InventoryType::Notecard,
            AssetType::Notecard,
            Permissions::COPY.bits(),
        );
        let held = item_conditions(
            &copyable,
            ItemMenuFacts {
                clipboard_has_entry: true,
                ..ItemMenuFacts::default()
            },
        );
        assert!(held.contains(&CAN_COPY));
        assert!(held.contains(&CAN_PASTE));
    }

    /// The trash / worn / type flags land as visibility conditions.
    #[test]
    fn visibility_conditions_follow_type_and_state() {
        let landmark = item(1, InventoryType::Landmark, AssetType::Landmark, 0);
        let held = item_conditions(&landmark, ItemMenuFacts::default());
        assert!(held.contains(&IS_LANDMARK));
        assert!(held.contains(&NOT_IN_TRASH));
        assert!(held.contains(&NOT_WORN));

        let worn_object = item(2, InventoryType::Object, AssetType::Object, 0);
        let held = item_conditions(
            &worn_object,
            ItemMenuFacts {
                in_trash: true,
                worn: true,
                ..ItemMenuFacts::default()
            },
        );
        assert!(held.contains(&IS_OBJECT));
        assert!(held.contains(&IN_TRASH));
        assert!(held.contains(&WORN));
        assert!(
            !held.contains(&CAN_DELETE),
            "a trashed row offers Purge, not Delete"
        );

        let shirt = item(3, InventoryType::Wearable, AssetType::Clothing, 0);
        let held = item_conditions(&shirt, ItemMenuFacts::default());
        assert!(held.contains(&IS_WEARABLE));
        assert!(held.contains(&IS_CLOTHING));

        let shape = item(4, InventoryType::Wearable, AssetType::Bodypart, 0);
        let held = item_conditions(&shape, ItemMenuFacts::default());
        assert!(held.contains(&IS_WEARABLE));
        assert!(
            !held.contains(&IS_CLOTHING),
            "a body part cannot Add / Take Off"
        );

        let gesture = item(5, InventoryType::Gesture, AssetType::Gesture, 0);
        let held = item_conditions(
            &gesture,
            ItemMenuFacts {
                gesture_active: true,
                ..ItemMenuFacts::default()
            },
        );
        assert!(held.contains(&GESTURE_ACTIVE));
        let held = item_conditions(&gesture, ItemMenuFacts::default());
        assert!(held.contains(&GESTURE_INACTIVE));
    }

    /// **Delete decides the same thing whichever way it is asked.**
    ///
    /// There are two delete paths — the context menu's entry, enabled on
    /// [`CAN_DELETE`], and the Delete / Backspace shortcut, which has no menu to
    /// consult and so re-checks for itself. They used to re-derive *different*
    /// predicates: the shortcut's omitted the in-Trash check, so Delete on an
    /// already-trashed row re-sent a move into the Trash where the menu
    /// deliberately offers **Purge** instead. Both now ask
    /// [`can_delete_row`], and this walks a tree asserting row by row that the
    /// menu's answer and the shortcut's are the same one.
    #[test]
    fn both_delete_paths_agree_on_every_row() {
        /// A folder of the given id, parent and type.
        fn tree_folder(id: u128, parent: Option<u128>, folder_type: FolderType) -> FolderInfo {
            FolderInfo {
                folder_id: InventoryFolderKey::from(Uuid::from_u128(id)),
                parent_id: parent.map(|key| InventoryFolderKey::from(Uuid::from_u128(key))),
                name: "Folder".to_owned(),
                folder_type,
                version: 1,
                state: FolderState::Unknown,
            }
        }
        /// The key of a folder id.
        fn fkey(id: u128) -> InventoryFolderKey {
            InventoryFolderKey::from(Uuid::from_u128(id))
        }

        // My Inventory ├ Objects (holds the loose item, id 0xF0 — where the
        // `item` fixture files its rows) └ Trash ├ junk └ junk/deeper.
        let mut model = InventoryModel::default();
        model.merge_folders(
            &[
                tree_folder(1, None, FolderType::RootInventory),
                tree_folder(0xF0, Some(1), FolderType::None),
                tree_folder(7, Some(1), FolderType::Trash),
                tree_folder(0x20, Some(7), FolderType::None),
                tree_folder(0x21, Some(0x20), FolderType::None),
            ],
            false,
        );
        let live = item(0xA1, InventoryType::Notecard, AssetType::Notecard, 0);
        let mut trashed = item(0xA2, InventoryType::Notecard, AssetType::Notecard, 0);
        trashed.folder_id = fkey(0x20);
        model.set_items(fkey(0xF0), std::slice::from_ref(&live));
        model.set_items(fkey(0x20), std::slice::from_ref(&trashed));

        let expected = [
            (RowKey::Item(live.item_id), true, "a live item is deletable"),
            (
                RowKey::Item(trashed.item_id),
                false,
                "an item already in the Trash is purged, not re-trashed",
            ),
            (
                RowKey::Folder(fkey(0xF0)),
                true,
                "a plain user folder is deletable",
            ),
            (
                RowKey::Folder(fkey(0x20)),
                false,
                "a folder already in the Trash is purged, not re-trashed",
            ),
            (
                RowKey::Folder(fkey(0x21)),
                false,
                "and so is one nested deeper under the Trash",
            ),
            (
                RowKey::Folder(fkey(7)),
                false,
                "the Trash itself is emptied, never trashed",
            ),
            (
                RowKey::Folder(fkey(1)),
                false,
                "the root has no parent to be moved out of",
            ),
            (
                RowKey::Item(InventoryKey::from(Uuid::from_u128(0xDEAD))),
                false,
                "a row that does not resolve is not deletable",
            ),
        ];
        for (key, deletable, why) in expected {
            assert_eq!(can_delete_row(&model, key), deletable, "{why}");
            // The menu half, built the way the opener builds it.
            let offered = resolve_row_target(
                key,
                &model,
                &InventoryClipboard::default(),
                &WornAttachments::default(),
                &ActiveGestures::default(),
                &super::AttachmentLookup {
                    objects: &crate::world_api::ObjectState::default(),
                    avatars: &crate::world_api::AvatarState::default(),
                    agent: None,
                },
                false,
            )
            .is_some_and(|(_target, conditions)| conditions.contains(&CAN_DELETE));
            assert_eq!(
                offered, deletable,
                "the menu and the shortcut must agree: {why}"
            );
        }
    }

    /// System folders refuse rename / cut / delete; user folders allow them;
    /// the Trash advertises Empty Trash.
    #[test]
    fn folder_capabilities_protect_system_folders() {
        let trash = folder(1, FolderType::Trash);
        let held = folder_conditions(&trash, FolderMenuFacts::default());
        assert!(held.contains(&IS_TRASH_FOLDER));
        assert!(held.contains(&CAN_CREATE));
        assert!(!held.contains(&CAN_RENAME), "the Trash keeps its role");
        assert!(!held.contains(&CAN_DELETE));

        let user = folder(2, FolderType::None);
        let held = folder_conditions(&user, FolderMenuFacts::default());
        assert!(held.contains(&CAN_RENAME));
        assert!(held.contains(&CAN_CUT));
        assert!(held.contains(&CAN_DELETE));

        let library = folder(3, FolderType::None);
        let held = folder_conditions(
            &library,
            FolderMenuFacts {
                in_library: true,
                clipboard_has_entry: true,
                ..FolderMenuFacts::default()
            },
        );
        assert!(!held.contains(&CAN_CREATE));
        assert!(!held.contains(&CAN_RENAME));
        assert!(!held.contains(&CAN_PASTE));
    }

    /// The outfit-folder entries follow the subtree facts: Add To Current
    /// Outfit needs something wearable (a wearable **or** an attachment) in
    /// the subtree, Remove needs something worn.
    #[test]
    fn outfit_entries_follow_the_subtree_facts() {
        let user = folder(1, FolderType::None);
        let empty = folder_conditions(&user, FolderMenuFacts::default());
        assert!(!empty.contains(&FOLDER_HAS_WEARABLES));
        assert!(!empty.contains(&FOLDER_HAS_WORN));

        let held = folder_conditions(
            &user,
            FolderMenuFacts {
                has_wearables: true,
                has_worn: true,
                ..FolderMenuFacts::default()
            },
        );
        assert!(held.contains(&FOLDER_HAS_WEARABLES));
        assert!(held.contains(&FOLDER_HAS_WORN));
    }

    /// Start Conference Chat shows on a folder only when its loaded subtree
    /// actually holds calling cards — a folder of shirts is not a guest list.
    #[test]
    fn conference_chat_follows_the_folder_s_calling_cards() {
        let user = folder(0x81, FolderType::None);
        assert!(
            !folder_conditions(&user, FolderMenuFacts::default())
                .contains(&FOLDER_HAS_CALLING_CARDS)
        );
        assert!(
            folder_conditions(
                &user,
                FolderMenuFacts {
                    has_calling_cards: true,
                    ..FolderMenuFacts::default()
                },
            )
            .contains(&FOLDER_HAS_CALLING_CARDS)
        );
    }

    /// Add To Current Outfit folds the body wearables into one wear-set (a
    /// body part replaces its slot, clothing stacks) and batches the
    /// attachments into one compound add.
    #[test]
    fn outfit_add_batches_wearables_and_attachments() {
        let worn_shape = Wearable {
            item_id: InventoryKey::from(Uuid::from_u128(0x60)),
            asset_id: None,
            wearable_type: WearableType::Shape,
        };
        let mut new_shape = item(0x61, InventoryType::Wearable, AssetType::Bodypart, 0);
        new_shape.flags = u32::from(WearableType::Shape.to_code());
        let mut shirt = item(0x62, InventoryType::Wearable, AssetType::Clothing, 0);
        shirt.flags = u32::from(WearableType::Shirt.to_code());
        let attachment = item(0x63, InventoryType::Object, AssetType::Object, 0);

        let (commands, tracked) = outfit_add_commands(
            &[new_shape.clone(), shirt.clone(), attachment.clone()],
            &[worn_shape],
            Some(AgentKey::from(Uuid::from_u128(1))),
        );
        // One SetWearing carrying the replaced shape and the added shirt.
        let set = commands.iter().find_map(|command| match command {
            Command::SetWearing(set) => Some(set.clone()),
            _other => None,
        });
        let set = set.unwrap_or_default();
        assert_eq!(set.len(), 2, "shape replaced, shirt added");
        assert!(set.iter().any(|worn| worn.item_id == new_shape.item_id));
        assert!(!set.iter().any(|worn| worn.item_id == worn_shape.item_id));
        // One compound attachment add, keeping what is worn.
        assert!(commands.iter().any(|command| matches!(
            command,
            Command::RezAttachments {
                detach: sl_client_bevy::DetachOrder::Keep,
                attachments,
                ..
            } if attachments.len() == 1
        )));
        assert_eq!(tracked, vec![attachment.item_id]);
    }

    /// Remove From Current Outfit strips worn clothing (never a body part) and
    /// detaches worn attachments; unworn items are untouched.
    #[test]
    fn outfit_remove_strips_worn_clothing_and_attachments() {
        let mut shirt = item(0x70, InventoryType::Wearable, AssetType::Clothing, 0);
        shirt.flags = u32::from(WearableType::Shirt.to_code());
        let mut shape = item(0x71, InventoryType::Wearable, AssetType::Bodypart, 0);
        shape.flags = u32::from(WearableType::Shape.to_code());
        let attachment = item(0x72, InventoryType::Object, AssetType::Object, 0);
        let unworn = item(0x73, InventoryType::Object, AssetType::Object, 0);

        let current = vec![
            Wearable {
                item_id: shirt.item_id,
                asset_id: None,
                wearable_type: WearableType::Shirt,
            },
            Wearable {
                item_id: shape.item_id,
                asset_id: None,
                wearable_type: WearableType::Shape,
            },
        ];
        let mut tracked = HashSet::new();
        tracked.insert(attachment.item_id);

        let (commands, untracked) = outfit_remove_commands(
            &[shirt.clone(), shape.clone(), attachment.clone(), unworn],
            &current,
            &[],
            &tracked,
        );
        let set = commands.iter().find_map(|command| match command {
            Command::SetWearing(set) => Some(set.clone()),
            _other => None,
        });
        let set = set.unwrap_or_default();
        assert!(
            !set.iter().any(|worn| worn.item_id == shirt.item_id),
            "the worn shirt comes off"
        );
        assert!(
            set.iter().any(|worn| worn.item_id == shape.item_id),
            "a body part is never removed"
        );
        assert!(commands.iter().any(|command| matches!(
            command,
            Command::DetachAttachmentIntoInventory { item_id } if *item_id == attachment.item_id
        )));
        assert_eq!(untracked, vec![attachment.item_id]);
    }

    /// Paste of a copy issues a `CopyInventoryItem`; paste of a cut issues a
    /// move and refreshes both folders.
    #[test]
    fn paste_maps_copy_to_copy_and_cut_to_move() {
        let source = item(
            1,
            InventoryType::Notecard,
            AssetType::Notecard,
            Permissions::COPY.bits(),
        );
        let dest = InventoryFolderKey::from(Uuid::from_u128(0xD0));

        let (commands, refresh) = paste_commands(
            ClipboardMode::Copy,
            &MenuTarget::Item(source.clone()),
            dest,
            Some(AgentKey::from(Uuid::from_u128(1))),
        );
        assert!(matches!(
            commands.first(),
            Some(Command::CopyInventoryItem { new_folder_id, .. }) if *new_folder_id == dest
        ));
        assert_eq!(refresh, Vec::new());

        let (commands, refresh) = paste_commands(
            ClipboardMode::Cut,
            &MenuTarget::Item(source.clone()),
            dest,
            None,
        );
        assert!(matches!(
            commands.first(),
            Some(Command::MoveInventoryItem { folder_id, .. }) if *folder_id == dest
        ));
        assert_eq!(refresh, vec![source.folder_id, dest]);
    }

    /// The wear-set arithmetic: Wear replaces the slot, Add keeps it, Take Off
    /// removes exactly the item.
    #[test]
    fn wear_sets_replace_add_and_remove() {
        let shirt_a = Wearable {
            item_id: InventoryKey::from(Uuid::from_u128(0x10)),
            asset_id: None,
            wearable_type: WearableType::Shirt,
        };
        let pants = Wearable {
            item_id: InventoryKey::from(Uuid::from_u128(0x11)),
            asset_id: None,
            wearable_type: WearableType::Pants,
        };
        let current = vec![shirt_a, pants];
        // A shirt item: flags low byte 4 = Shirt.
        let mut shirt_b = item(0x20, InventoryType::Wearable, AssetType::Clothing, 0);
        shirt_b.flags = u32::from(WearableType::Shirt.to_code());

        let replaced = wear_set(&current, &shirt_b, false);
        assert_eq!(replaced.len(), 2, "Wear replaces the same slot");
        assert!(replaced.iter().any(|worn| worn.item_id == shirt_b.item_id));
        assert!(!replaced.iter().any(|worn| worn.item_id == shirt_a.item_id));

        let added = wear_set(&current, &shirt_b, true);
        assert_eq!(added.len(), 3, "Add keeps the existing layer");

        let stripped = take_off_set(&replaced, shirt_b.item_id);
        assert!(!stripped.iter().any(|worn| worn.item_id == shirt_b.item_id));
        assert_eq!(stripped.len(), 1);
    }

    /// An attachment is worn exactly when its object is on our avatar: a COF
    /// link alone does not make it so (it can outlive a detach), and neither
    /// does the legacy wearables set. A wearable reads the legacy set and the
    /// COF links.
    #[test]
    fn worn_detection_follows_the_avatar_for_attachments_and_the_cof_for_wearables() {
        let object = item(0x30, InventoryType::Object, AssetType::Object, 0);
        let none: HashSet<InventoryKey> = HashSet::new();
        assert!(!is_worn(&object, &[], &[], &none));

        // On the avatar.
        let mut on_avatar = HashSet::new();
        on_avatar.insert(object.item_id);
        assert!(is_worn(&object, &[], &[], &on_avatar));

        // A stale COF link whose asset id names the item is not enough.
        let mut object_link = item(0x31, InventoryType::Object, AssetType::Object, 0);
        object_link.asset_id = object.item_id.uuid();
        assert!(!is_worn(&object, &[], &[object_link], &none));

        // A wearable: the COF link, or the legacy wearables set.
        let shirt = item(0x32, InventoryType::Wearable, AssetType::Clothing, 0);
        let mut shirt_link = item(0x33, InventoryType::Wearable, AssetType::Clothing, 0);
        shirt_link.asset_id = shirt.item_id.uuid();
        assert!(is_worn(&shirt, &[], &[shirt_link], &none));
        let worn = Wearable {
            item_id: shirt.item_id,
            asset_id: None,
            wearable_type: WearableType::Shirt,
        };
        assert!(is_worn(&shirt, &[worn], &[], &none));
        assert!(!is_worn(&shirt, &[], &[], &none));
    }

    /// The scoped id of fixture avatar object `local`.
    fn avatar_object(local: u32) -> sl_client_bevy::ScopedObjectId {
        sl_client_bevy::ScopedObjectId::new(
            sl_client_bevy::CircuitId::new(1),
            sl_client_bevy::RegionLocalObjectId::new(local),
        )
    }

    /// An attachment is linked into the COF when it arrives — once, however
    /// many frames the link takes to land — and only once the COF has loaded.
    #[test]
    fn an_arriving_attachment_is_linked_once_the_cof_has_loaded() {
        use super::{AttachmentCofSync, CofSyncActions};
        let hud = InventoryKey::from(Uuid::from_u128(0x17E));
        let current = HashMap::from([(hud, avatar_object(1))]);
        let mut sync = AttachmentCofSync::default();
        let unlinked = |_item: InventoryKey| false;
        let ours = |_avatar| true;

        assert_eq!(
            sync.step(&current, 0.0, false, ours, unlinked),
            CofSyncActions::default(),
            "nothing is written before the COF's contents are known"
        );
        assert_eq!(
            sync.step(&current, 0.1, true, ours, unlinked).link,
            vec![hud]
        );
        assert_eq!(
            sync.step(&current, 0.2, true, ours, unlinked),
            CofSyncActions::default(),
            "asked for once, not every frame until the link lands"
        );
        let linked = |_item: InventoryKey| true;
        assert_eq!(
            sync.step(&current, 0.3, true, ours, linked),
            CofSyncActions::default()
        );
    }

    /// An attachment whose item is not in the inventory yet — worn from the
    /// world, before the grid's item announcement lands — is asked for again
    /// at the next step, so its link is written once the item is there.
    #[test]
    fn a_link_that_could_not_be_written_is_asked_for_again() {
        use super::AttachmentCofSync;
        let worn = InventoryKey::from(Uuid::from_u128(0xA77));
        let current = HashMap::from([(worn, avatar_object(1))]);
        let mut sync = AttachmentCofSync::default();
        let unlinked = |_item: InventoryKey| false;
        let ours = |_avatar| true;

        assert_eq!(
            sync.step(&current, 0.0, true, ours, unlinked).link,
            vec![worn]
        );
        sync.retry_link(worn);
        assert_eq!(
            sync.step(&current, 0.1, true, ours, unlinked).link,
            vec![worn],
            "asked for again once its item might be there"
        );
        assert!(
            sync.step(&current, 0.2, true, ours, unlinked)
                .link
                .is_empty(),
            "and then once only"
        );
    }

    /// After a login, what the outfit lists and the avatar lacks is attached
    /// once the arriving attachments have settled, and once per session.
    #[test]
    fn a_login_restores_the_outfits_missing_attachments_once() {
        use super::{AttachmentCofSync, OUTFIT_RESTORE_SETTLE_SECS};
        let worn = InventoryKey::from(Uuid::from_u128(0x17E));
        let boots = InventoryKey::from(Uuid::from_u128(0xB007));
        let outfit = [worn, boots];
        let session = Some(Uuid::from_u128(1));
        let empty = HashMap::new();
        let arrived = HashMap::from([(worn, avatar_object(1))]);
        let settle = OUTFIT_RESTORE_SETTLE_SECS;
        let mut sync = AttachmentCofSync::default();

        assert!(
            sync.restore_missing(session, &empty, &outfit, 100.0, false)
                .is_empty(),
            "nothing before the COF and our avatar are known"
        );
        assert!(
            sync.restore_missing(session, &empty, &outfit, 101.0, true)
                .is_empty()
        );
        assert!(
            sync.restore_missing(session, &arrived, &outfit, 101.0 + settle - 1.0, true)
                .is_empty(),
            "an attachment arriving restarts the wait"
        );
        assert!(
            sync.restore_missing(session, &arrived, &outfit, 101.0 + settle, true)
                .is_empty(),
            "the wait counts from the last arrival"
        );
        assert_eq!(
            sync.restore_missing(session, &arrived, &outfit, 100.0 + 2.0 * settle, true),
            vec![boots],
            "only what the avatar lacks"
        );
        assert!(
            sync.restore_missing(session, &arrived, &outfit, 500.0, true)
                .is_empty(),
            "once per session: a later detach is not undone"
        );
        let next = Some(Uuid::from_u128(2));
        let _watching = sync.restore_missing(next, &arrived, &outfit, 600.0, true);
        assert_eq!(
            sync.restore_missing(next, &arrived, &outfit, 600.0 + settle, true),
            vec![boots],
            "a new login restores again"
        );
    }

    /// A detach — the attachment leaves while our avatar stays — drops its COF
    /// link once the departure has settled; an attachment back within the
    /// window (a re-attach) keeps it.
    #[test]
    fn a_detach_drops_the_cof_link_once_it_settles() {
        use super::{AttachmentCofSync, DETACH_SETTLE_SECS};
        let hud = InventoryKey::from(Uuid::from_u128(0x17E));
        let worn = HashMap::from([(hud, avatar_object(1))]);
        let gone = HashMap::new();
        let linked = |_item: InventoryKey| true;
        let ours = |avatar| avatar == avatar_object(1);
        let mut sync = AttachmentCofSync::default();
        let _arrived = sync.step(&worn, 0.0, true, ours, linked);

        assert!(sync.step(&gone, 1.0, true, ours, linked).unlink.is_empty());
        assert!(
            sync.step(&gone, 1.0 + DETACH_SETTLE_SECS - 0.1, true, ours, linked)
                .unlink
                .is_empty(),
            "not before the departure settles"
        );
        assert_eq!(
            sync.step(&gone, 1.0 + DETACH_SETTLE_SECS, true, ours, linked)
                .unlink,
            vec![hud]
        );
        assert!(
            sync.step(&gone, 20.0, true, ours, linked).unlink.is_empty(),
            "dropped once"
        );

        let mut sync = AttachmentCofSync::default();
        let _arrived = sync.step(&worn, 0.0, true, ours, linked);
        let _left = sync.step(&gone, 1.0, true, ours, linked);
        let _back = sync.step(&worn, 2.0, true, ours, linked);
        assert!(
            sync.step(&worn, 10.0, true, ours, linked).unlink.is_empty(),
            "an attachment back within the window was never detached"
        );
    }

    /// A teleport, region crossing or logout takes the avatar object with the
    /// attachments: that departure is a move, and the COF keeps its links.
    #[test]
    fn a_departure_with_the_avatar_is_not_a_detach() {
        use super::{AttachmentCofSync, DETACH_SETTLE_SECS};
        let hud = InventoryKey::from(Uuid::from_u128(0x17E));
        let worn = HashMap::from([(hud, avatar_object(1))]);
        let linked = |_item: InventoryKey| true;
        let mut sync = AttachmentCofSync::default();
        let _arrived = sync.step(&worn, 0.0, true, |_avatar| true, linked);
        let _left = sync.step(&HashMap::new(), 1.0, true, |_avatar| false, linked);
        assert!(
            sync.step(
                &HashMap::new(),
                2.0 + DETACH_SETTLE_SECS,
                true,
                |_avatar| false,
                linked
            )
            .unlink
            .is_empty()
        );
    }
}
