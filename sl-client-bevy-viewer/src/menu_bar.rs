//! The viewer's **live top menu bar** (`viewer-ui-menu-bar`): the actual strip
//! of pull-down menus at the top of the screen, built on the reusable line-menu
//! widget ([`crate::menu`]).
//!
//! # Names now, entries as they land
//!
//! This is the *bar*, not the hundreds of entries the reference viewer's menus
//! hold. It stands up the **top-level menu names** — Avatar, Comm, World, Build,
//! Content, Help — in their reference arrangement, so every future UI task has a
//! home to hang its command in (an inventory toggle under Avatar, a mini-map
//! toggle under World, and so on), and wires only the entries that already have
//! something to do: **Quit**, and the **Inventory** window that already exists.
//! A menu with nothing wired yet shows a single disabled placeholder, so it is a
//! real (openable) menu that visibly reads as "not populated yet" rather than a
//! dead button — exactly the way the pie shipped its mechanism with a fixture
//! and left the per-domain entries to their own tasks.
//!
//! The same shape is why the widget lives in [`crate::menu`] and this module is
//! thin: a future task adds a [`MenuItemDef`] to one of the `static` menus here
//! (or a whole new domain menu) and wires its `action` string in
//! [`handle_top_menu_actions`]; nothing about the bar itself has to change.
//!
//! # Wiring is by action string, testably
//!
//! The bar emits a [`UiAction`] per pick, exactly like every other widget, and
//! [`handle_top_menu_actions`] routes the ones with a live target. So the bar is
//! still constructible with no session (the registry rule), and what a pick
//! *does* is a separate, readable dispatch rather than a callback buried in the
//! menu declaration.
//!
//! Deliberately **not** here yet: the reference's **status area** (the region /
//! parcel name, agent position, L$ balance, time, FPS and the parcel-permission
//! icons that share the menu bar's row) — a substantial, separate concern with
//! its own data sources, split out to its own `viewer-ui-status-bar` task as the
//! menu-bar roadmap note anticipated.

mod travel;

use bevy::prelude::*;

use self::travel::{
    CAN_GO_HOME, CAN_LANDMARK_HERE, CAN_SET_HOME, PLACES_OPEN, TravelMenuFacts,
    handle_travel_menu_actions,
};
use crate::avatar_menu::{SELF_SITTING, SELF_STANDING, self_sitting, sit_down, stand_up};
use crate::floater::toggle_floater;
use crate::menu::{
    MenuBarDef, MenuCommand, MenuConditions, MenuDef, MenuItemDef, PrimaryMenuBar,
    TOP_MENU_ELEMENT, spawn_menu_bar,
};
use crate::ui::{UiPanelShown, UiRoot, UiScaffoldSystems};
use crate::ui_element::{ElementCx, UiAction};
use crate::world_api::rlv::{
    COND_CAN_OOC, COND_DEBUG, COND_DEBUG_HIDE_UNSET_DUPLICATE, COND_ENABLE_LEGACY_NAMING,
    COND_ENABLE_SHARED_WEAR, COND_ENABLE_TEMP_ATTACH, COND_FORBID_GIVE_TO_RLV,
    COND_HIDE_LOCKED_ATTACHMENTS, COND_HIDE_LOCKED_INVENTORY, COND_HIDE_LOCKED_LAYERS,
    COND_SHARED_INV_AUTO_RENAME, COND_SHOW_ASSERTION_FAILURES, COND_SHOW_ELLIPSIS,
    COND_SHOW_REDIRECT_CHAT_TYPING, COND_SPLIT_REDIRECT_CHAT, COND_WEAR_REPLACE_UNLOCKED,
    RLV_BOOL_SETTINGS, RLV_ENABLED, SETTING_CAN_OOC, SETTING_DEBUG,
    SETTING_DEBUG_HIDE_UNSET_DUPLICATE, SETTING_ENABLE_LEGACY_NAMING, SETTING_ENABLE_SHARED_WEAR,
    SETTING_ENABLE_TEMP_ATTACH, SETTING_FORBID_GIVE_TO_RLV, SETTING_HIDE_LOCKED_ATTACHMENTS,
    SETTING_HIDE_LOCKED_INVENTORY, SETTING_HIDE_LOCKED_LAYERS, SETTING_MAIN,
    SETTING_SHARED_INV_AUTO_RENAME, SETTING_SHOW_ASSERTION_FAILURES, SETTING_SHOW_ELLIPSIS,
    SETTING_SHOW_REDIRECT_CHAT_TYPING, SETTING_SPLIT_REDIRECT_CHAT, SETTING_WEAR_REPLACE_UNLOCKED,
    can_change_environment, rlv_flag,
};
use crate::world_api::rlv_gate::RlvGate;
use sl_viewer_inventory::detach_attachments::DetachAttachments;
use sl_viewer_world_avatar::resync_animations::ResyncAnimations;
use sl_viewer_world_avatar::stop_animations::StopOwnAnimations;

/// The z-index the bar renders at — above the floaters (so a window never covers
/// the menu bar), below an open menu's popup (`crate::menu`'s `MENU_Z_INDEX`).
const TOP_BAR_Z: i32 = 9_000;

/// The condition key that holds while the inventory window is open — drives the
/// check mark on the Avatar ▸ Inventory entry.
const INVENTORY_OPEN: &str = "inventory-open";

/// Condition: the Preferences floater is open (drives its check mark).
const PREFERENCES_OPEN: &str = "preferences-open";

/// Condition: the debug-settings editor is open (drives its check mark).
const DEBUG_SETTINGS_OPEN: &str = "debug-settings-open";

/// Condition: the About floater is open (drives its check mark).
const ABOUT_OPEN: &str = "about-open";

/// The condition key that holds while the Conversations floater is open — drives
/// the check mark on the Comm ▸ Conversations entry.
const CONVERSATIONS_OPEN: &str = "conversations-open";

/// The condition keys that hold while each presence mode is on — they drive the
/// check marks on Comm ▸ Online Status ([`crate::presence`]).
const PRESENCE_AWAY: &str = "presence-away-on";
/// See [`PRESENCE_AWAY`].
const PRESENCE_DO_NOT_DISTURB: &str = "presence-do-not-disturb-on";
/// See [`PRESENCE_AWAY`].
const PRESENCE_AUTORESPOND: &str = "presence-autorespond-on";
/// See [`PRESENCE_AWAY`].
const PRESENCE_AUTORESPOND_NON_FRIENDS: &str = "presence-autorespond-non-friends-on";

/// The condition keys that hold while each auto-reject mode is on — they drive
/// the check marks on the same submenu ([`crate::auto_reject`]).
const REJECT_TELEPORT_OFFERS: &str = "reject-teleport-offers-on";
/// See [`REJECT_TELEPORT_OFFERS`].
const REJECT_GROUP_INVITES: &str = "reject-group-invites-on";
/// See [`REJECT_TELEPORT_OFFERS`].
const REJECT_FRIENDSHIP_REQUESTS: &str = "reject-friendship-requests-on";

/// The condition key that holds while the Experiences floater is open — drives the
/// check mark on the Avatar ▸ Experiences entry.
const EXPERIENCES_OPEN: &str = "experiences-open";

/// The condition key that holds while the Search floater is open — drives the
/// check mark on the Content ▸ Search entry.
const SEARCH_OPEN: &str = "search-open";

/// The condition key that holds while the minimap floater is open — drives the
/// check mark on the World ▸ Mini-Map entry.
const MINIMAP_OPEN: &str = "minimap-open";

/// The condition key that holds while the world-map floater is open — drives
/// the check mark on the World ▸ World Map entry.
const WORLD_MAP_OPEN: &str = "world-map-open";

/// The condition key that holds while the avatar radar floater is open —
/// drives the check mark on the World ▸ Radar entry.
const RADAR_OPEN: &str = "radar-open";

/// The condition key that holds while the friends-only render filter is on —
/// drives the check mark on the World ▸ Show Friends Only entry.
const FRIENDS_ONLY_ON: &str = "render-friends-only-on";

/// The condition key that holds while the Asset Blacklist floater is open —
/// drives the check mark on the World ▸ Asset Blacklist entry.
const BLACKLIST_OPEN: &str = "asset-blacklist-open";

/// The condition key that holds while the Animation Explorer is open — drives
/// the check mark on the World ▸ Animation Explorer entry.
const ANIMATION_EXPLORER_OPEN: &str = "animation-explorer-open";

/// The condition key that holds while the Compass is open in either form —
/// drives the check mark on the Avatar ▸ Movement ▸ Avatar alignment entry.
const AVATAR_ALIGN_OPEN: &str = "avatar-align-open";

/// The condition key that holds while the Money Tracker is open — drives the
/// check mark on the Avatar ▸ Money Tracker entry.
const MONEY_TRACKER_OPEN: &str = "money-tracker-open";

/// The condition key that holds while the Favorite Wearables window is open —
/// drives the check mark on the Avatar ▸ Favorite Wearables entry.
const WEARABLE_FAVORITES_OPEN: &str = "wearable-favorites-open";

/// The condition key that holds while the Gestures window is open — drives the
/// check mark on the Comm ▸ Gestures entry.
const GESTURES_OPEN: &str = "gestures-open";

/// The condition key that holds while the Phototools window is open — drives
/// the check mark on the World ▸ Photo and Video ▸ Phototools entry.
const PHOTOTOOLS_OPEN: &str = "phototools-open";

/// The condition key that holds while the camera is in the flycam — drives the
/// check mark on the Advanced ▸ Shortcuts ▸ Joystick Flycam entry, which is the
/// one place the viewer *shows* which mode the movement keys are driving.
const FLYCAM_ON: &str = "flycam-on";

/// The condition key that holds while the Avatar Render Settings floater is
/// open — drives the check mark on the World ▸ Avatar Render Settings entry.
const AVATAR_RENDER_SETTINGS_OPEN: &str = "avatar-render-settings-open";

/// The condition key that holds while the in-world property lines are shown —
/// drives the check mark on the World ▸ Property Lines entry.
const PROPERTY_LINES_ON: &str = "property-lines-on";

/// The condition name set while the in-world **Land Owners** ground tint is on,
/// so the World menu's check mark follows the setting.
const LAND_OWNERS_ON: &str = "land-owners-on";

/// Condition key: protocol-diagnostic collection is on — drives the check mark
/// on the Advanced ▸ Collect Protocol Diagnostics entry.
const COLLECT_DIAGNOSTICS_ON: &str = "collect-diagnostics-on";

/// Condition key: the Build Tools floater (`crate::edit_tool`) is open.
const BUILD_TOOLS_OPEN: &str = "build-tools-open";

/// Condition key: the Build Tools entry may be used — RLV's `canBuild` holds,
/// or the floater is open and the entry would close it (`LLToolMgr::canEdit`
/// and `Build.Enabled`).
const CAN_TOGGLE_BUILD_TOOLS: &str = "can-toggle-build-tools";

/// Condition key: RLV lets the agent sit on the ground (`canGroundSit`) —
/// enables Avatar ▸ Movement ▸ Sit Down.
const CAN_SIT_DOWN: &str = "can-sit-down";

/// Condition key: RLV lets the agent stand up (`canStand`) — enables Avatar ▸
/// Movement ▸ Stand Up.
const CAN_STAND_UP: &str = "can-stand-up";

/// Condition key: the current selection can be **linked** (`crate::edit_link`).
const CAN_LINK: &str = "can-link";

/// Condition key: the current selection can be **unlinked** (`crate::edit_link`).
const CAN_UNLINK: &str = "can-unlink";

/// Condition key: the current selection has an object whose last edit can be
/// **undone** (`crate::edit_undo`).
const CAN_UNDO: &str = "can-undo";

/// Condition key: the current selection has an object whose last undone edit can
/// be **redone** (`crate::edit_undo`).
const CAN_REDO: &str = "can-redo";

/// Condition key: the user may still change their own environment — false while
/// an object holds `@setenv`, which hands one object the sky and takes the
/// menu (and, in the reference, the environment editors) away from the user.
const CAN_CHANGE_ENVIRONMENT: &str = "can-change-environment";

/// The Bulk Import request for one preset kind — named once so the three menu
/// arms below read as the one action they are.
const fn start_bulk_import(
    kind: sl_client_bevy::SettingsKind,
) -> crate::bulk_import::StartWindlightBulkImport {
    crate::bulk_import::StartWindlightBulkImport { kind }
}

/// Condition key: no WindLight bulk import is running, so the World ▸
/// Environment ▸ Bulk Import entries may be pressed (the reference's
/// `File.EnableImportWindlightBulk`, which is `!bulk_windlight_import_active`).
const BULK_IMPORT_IDLE: &str = "bulk-import-idle";

/// The condition keys that hold while the matching World ▸ Environment fixed
/// environment is pinned — one per group × time (Day Cycle / Legacy / Modern ×
/// Sunrise / Midday / Sunset / Midnight), plus the shared-environment default.
/// Each drives the check mark on its entry; exactly one holds at a time.
const ENV_DAYCYCLE_SUNRISE_ACTIVE: &str = "env-daycycle-sunrise-active";
/// See [`ENV_DAYCYCLE_SUNRISE_ACTIVE`].
const ENV_DAYCYCLE_MIDDAY_ACTIVE: &str = "env-daycycle-midday-active";
/// See [`ENV_DAYCYCLE_SUNRISE_ACTIVE`].
const ENV_DAYCYCLE_SUNSET_ACTIVE: &str = "env-daycycle-sunset-active";
/// See [`ENV_DAYCYCLE_SUNRISE_ACTIVE`].
const ENV_DAYCYCLE_MIDNIGHT_ACTIVE: &str = "env-daycycle-midnight-active";
/// See [`ENV_DAYCYCLE_SUNRISE_ACTIVE`].
const ENV_LEGACY_SUNRISE_ACTIVE: &str = "env-legacy-sunrise-active";
/// See [`ENV_DAYCYCLE_SUNRISE_ACTIVE`].
const ENV_LEGACY_MIDDAY_ACTIVE: &str = "env-legacy-midday-active";
/// See [`ENV_DAYCYCLE_SUNRISE_ACTIVE`].
const ENV_LEGACY_SUNSET_ACTIVE: &str = "env-legacy-sunset-active";
/// See [`ENV_DAYCYCLE_SUNRISE_ACTIVE`].
const ENV_LEGACY_MIDNIGHT_ACTIVE: &str = "env-legacy-midnight-active";
/// See [`ENV_DAYCYCLE_SUNRISE_ACTIVE`].
const ENV_MODERN_SUNRISE_ACTIVE: &str = "env-modern-sunrise-active";
/// See [`ENV_DAYCYCLE_SUNRISE_ACTIVE`].
const ENV_MODERN_MIDDAY_ACTIVE: &str = "env-modern-midday-active";
/// See [`ENV_DAYCYCLE_SUNRISE_ACTIVE`].
const ENV_MODERN_SUNSET_ACTIVE: &str = "env-modern-sunset-active";
/// See [`ENV_DAYCYCLE_SUNRISE_ACTIVE`].
const ENV_MODERN_MIDNIGHT_ACTIVE: &str = "env-modern-midnight-active";
/// See [`ENV_DAYCYCLE_SUNRISE_ACTIVE`].
const ENV_SHARED_ACTIVE: &str = "env-shared-active";
/// The condition key that holds while the clouds are paused — the check mark
/// on World ▸ Environment ▸ Pause Clouds.
const CLOUDS_PAUSED: &str = "clouds-paused";

/// The condition key that holds while the Script Errors window is open — the
/// check mark on its Advanced menu entry.
const SCRIPT_ERRORS_OPEN: &str = "script-errors-open";

/// The condition keys that hold while each of the own avatar's bakes may be
/// grabbed — Advanced ▸ Avatar ▸ Grab Baked Texture's enable gates.
const CAN_GRAB_IRIS: &str = "can-grab-iris";
/// See [`CAN_GRAB_IRIS`].
const CAN_GRAB_HEAD: &str = "can-grab-head";
/// See [`CAN_GRAB_IRIS`].
const CAN_GRAB_UPPER: &str = "can-grab-upper";
/// See [`CAN_GRAB_IRIS`].
const CAN_GRAB_LOWER: &str = "can-grab-lower";
/// See [`CAN_GRAB_IRIS`].
const CAN_GRAB_SKIRT: &str = "can-grab-skirt";
/// The condition key that holds while we are a god (`isGodlike`).
const GOD: &str = "god";
/// The condition key that holds while our god level is at least the
/// reference's `GOD_CUSTOMER_SERVICE` (`IsGodCustomerService`).
const GOD_CUSTOMER_SERVICE: &str = "god-customer-service";
/// The condition key that holds while the own avatar plays in slow motion.
const SLOW_MOTION_ON: &str = "slow-motion-on";
/// The condition key that holds while name tags list avatars' animations.
const ANIMATION_INFO_ON: &str = "animation-info-on";
/// The condition key that holds while `AllowSelectAvatar` lets the build tools
/// select avatars.
const ALLOW_SELECT_AVATAR_ON: &str = "allow-select-avatar-on";

/// The condition keys that hold while each RLVa floater is open — they drive
/// the check marks on the RLVa menu's four window entries.
const RLV_CONSOLE_OPEN: &str = "rlv-console-open";
/// See [`RLV_CONSOLE_OPEN`].
const RLV_BEHAVIOURS_OPEN: &str = "rlv-behaviours-open";
/// See [`RLV_CONSOLE_OPEN`].
const RLV_LOCKS_OPEN: &str = "rlv-locks-open";
/// See [`RLV_CONSOLE_OPEN`].
const RLV_STRINGS_OPEN: &str = "rlv-strings-open";

/// One RLVa toggle entry, by setting name.
///
/// **The action string is the setting name itself.** That is deliberate: the
/// dispatch then looks the action up in the settings roster rather than
/// matching twenty hand-written arms, so a toggle cannot be wired to a name the
/// roster does not have — the failure mode of twenty arms is a menu line that
/// silently does nothing. The check mark comes from the roster's own condition
/// key for the same reason.
const fn rlv_toggle(
    label: &'static str,
    setting: &'static str,
    condition: &'static str,
) -> MenuItemDef {
    MenuItemDef::Command(
        MenuCommand::new(label, setting)
            .checked_when(condition)
            .enabled_when(RLV_ENABLED),
    )
}

/// The master switch's entry: the same shape, but never disabled — it is the
/// only line that has to work while RLV is off, because it is what turns it on.
const fn rlv_master_toggle(label: &'static str) -> MenuItemDef {
    MenuItemDef::Command(MenuCommand::new(label, SETTING_MAIN).checked_when(RLV_ENABLED))
}

/// The Avatar ▸ **Movement** submenu — the reference's `Movement` under its
/// avatar menu, with the entries that have a live target today: **Sit Down**
/// (on the ground) and **Stand Up**. They share the reference's `Alt+Shift+S`
/// and only one is ever drawn — Sit Down while standing, Stand Up while
/// sitting (`Self.ShowSitDown` / `Self.ShowStandUp`) — so the chord is a
/// sit/stand toggle, as the reference's is. Below them, turning the avatar:
/// **Face nearest avatar** and the **Avatar alignment** compass
/// ([`crate::avatar_align`]).
static MOVEMENT_MENU: MenuDef = MenuDef {
    label_key: "menu-bar-movement",
    items: &[
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-sit-down", "sit-ground")
                .accel("Alt+Shift+S")
                .visible_when(SELF_STANDING)
                .enabled_when(CAN_SIT_DOWN),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-stand-up", "stand")
                .accel("Alt+Shift+S")
                .visible_when(SELF_SITTING)
                .enabled_when(CAN_STAND_UP),
        ),
        MenuItemDef::Separator,
        MenuItemDef::Command(MenuCommand::new(
            "menu-bar-face-nearest-avatar",
            "face-nearest-avatar",
        )),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-avatar-alignment", "toggle-avatar-align")
                .checked_when(AVATAR_ALIGN_OPEN),
        ),
    ],
};

/// The Avatar ▸ **Avatar Health** submenu — the reference's `avhealth`, with
/// its two ways out of an animation nobody will stop
/// ([`sl_viewer_world_avatar::stop_animations`]): *Stop Avatar Animations*
/// (`Tools.StopAllAnimations` with `stop`, on the reference's `Alt+Shift+A`)
/// and *Stop Avatar Animations & Revoke Permissions* (with `stoprevoke`);
/// then the skeleton recovery entries
/// ([`sl_viewer_world_avatar::skeleton_reset`]) and the appearance refreshes.
/// Its render-cost tools wait for their own tasks.
static AVATAR_HEALTH_MENU: MenuDef = MenuDef {
    label_key: "menu-bar-avatar-health",
    items: &[
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-stop-animations", "stop-animations").accel("Alt+Shift+A"),
        ),
        MenuItemDef::Command(MenuCommand::new(
            "menu-bar-stop-animations-revoke",
            "stop-animations-revoke",
        )),
        // Undeform Avatar, Reset skeleton, Reset skeleton and animations
        // (`Tools.Undeform`, `Avatar.ResetSkeleton`,
        // `Avatar.ResetSelfSkeletonAndAnimations`): the ways out of a broken
        // rig, `sl_viewer_world_avatar::skeleton_reset`.
        MenuItemDef::Command(MenuCommand::new(
            "menu-bar-undeform-avatar",
            "undeform-avatar",
        )),
        MenuItemDef::Command(MenuCommand::new(
            "menu-bar-reset-skeleton",
            "reset-skeleton",
        )),
        MenuItemDef::Command(MenuCommand::new(
            "menu-bar-reset-skeleton-animations",
            "reset-skeleton-animations",
        )),
        // Force Appearance Update (Rebake): bake the own avatar again from
        // scratch (`Advanced.RebakeTextures`).
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-rebake", "rebake-own-avatar").accel("Ctrl+Alt+R"),
        ),
        // Refresh Attachments: wear every worn attachment again
        // (`Advanced.RefreshAttachments`).
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-refresh-attachments", "refresh-attachments")
                .accel("Alt+Shift+R"),
        ),
    ],
};

/// The Avatar (Me) menu — the entries with a live target today.
static AVATAR_MENU: MenuDef = MenuDef {
    label_key: "menu-bar-avatar",
    items: &[
        // Buying L$ (viewer-money-economy-ui), routed to the packs page or the
        // economy helper's window as the reference's BuyCurrency routes it.
        MenuItemDef::Command(MenuCommand::new("menu-bar-buy-currency", "buy-currency")),
        MenuItemDef::Separator,
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-preferences", "toggle-preferences")
                .accel("Ctrl+P")
                .checked_when(PREFERENCES_OPEN),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-inventory", "toggle-inventory")
                .accel("Ctrl+I")
                .checked_when(INVENTORY_OPEN),
        ),
        // The Appearance window on what is worn and on the saved outfits.
        MenuItemDef::Command(MenuCommand::new("menu-bar-now-wearing", "now-wearing")),
        MenuItemDef::Command(MenuCommand::new("menu-bar-outfits", "outfits")),
        MenuItemDef::Submenu(&crate::take_off_menu::TAKE_OFF_MENU),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-favorite-wearables", "toggle-wearable-favorites")
                .checked_when(WEARABLE_FAVORITES_OPEN),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-experiences", "toggle-experiences")
                .checked_when(EXPERIENCES_OPEN),
        ),
        MenuItemDef::Submenu(&MOVEMENT_MENU),
        MenuItemDef::Separator,
        MenuItemDef::Submenu(&AVATAR_HEALTH_MENU),
        // The Money Tracker (viewer-money-economy-ui), where the reference
        // keeps it, after the snapshot entries below Avatar Health.
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-money-tracker", "toggle-money-tracker")
                .checked_when(MONEY_TRACKER_OPEN),
        ),
        MenuItemDef::Separator,
        MenuItemDef::Command(MenuCommand::new("menu-bar-quit", "quit").accel("Ctrl+Q")),
    ],
};

/// The Comm ▸ **Online Status** submenu — the presence modes
/// ([`crate::presence`]), in the reference's order and with its labels (Do Not
/// Disturb shows as *Unavailable*, the name other residents see on the tag),
/// followed by the three standing auto-reject modes ([`crate::auto_reject`]).
static ONLINE_STATUS_MENU: MenuDef = MenuDef {
    label_key: "menu-bar-online-status",
    items: &[
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-away", "presence-away").checked_when(PRESENCE_AWAY),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-unavailable", "presence-do-not-disturb")
                .checked_when(PRESENCE_DO_NOT_DISTURB),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-autorespond", "presence-autorespond")
                .checked_when(PRESENCE_AUTORESPOND),
        ),
        MenuItemDef::Command(
            MenuCommand::new(
                "menu-bar-autorespond-to-non-friends",
                "presence-autorespond-non-friends",
            )
            .checked_when(PRESENCE_AUTORESPOND_NON_FRIENDS),
        ),
        MenuItemDef::Command(
            MenuCommand::new(
                "menu-bar-reject-teleport-offers-and-requests",
                "reject-teleport-offers",
            )
            .checked_when(REJECT_TELEPORT_OFFERS),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-reject-all-group-invites", "reject-group-invites")
                .checked_when(REJECT_GROUP_INVITES),
        ),
        MenuItemDef::Command(
            MenuCommand::new(
                "menu-bar-reject-all-friendship-requests",
                "reject-friendship-requests",
            )
            .checked_when(REJECT_FRIENDSHIP_REQUESTS),
        ),
    ],
};

/// The Comm menu — the reference viewer's Communicate menu. Its Conversations
/// entry opens the [`crate::conversations`] floater (the reference's
/// `Comm > Conversations…`); friends / groups and the rest are future entries.
static COMM_MENU: MenuDef = MenuDef {
    label_key: "menu-bar-comm",
    items: &[
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-conversations", "toggle-conversations")
                .accel("Ctrl+T")
                .checked_when(CONVERSATIONS_OPEN),
        ),
        MenuItemDef::Separator,
        MenuItemDef::Submenu(&ONLINE_STATUS_MENU),
        MenuItemDef::Separator,
        // The reference's `Comm > Contacts / Groups / Block List`. All three
        // lists live in sub-tabs of the People pane inside the conversations
        // window, so each entry opens that window and fronts its sub-tab rather
        // than opening a floater of its own.
        MenuItemDef::Command(MenuCommand::new("menu-bar-friends", "open-friends-list")),
        MenuItemDef::Command(MenuCommand::new("menu-bar-groups", "open-groups-list")),
        MenuItemDef::Command(MenuCommand::new("menu-bar-block-list", "open-block-list")),
        MenuItemDef::Separator,
        // The reference's `Comm > Gestures` (viewer-gesture-management-ui).
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-gestures", "toggle-gestures")
                .accel("Ctrl+G")
                .checked_when(GESTURES_OPEN),
        ),
    ],
};

/// The World ▸ Environment ▸ **Day Cycle** submenu — the region's / parcel's own
/// EEP day cycle frozen at each of the four times (fixed sun, the region's
/// palette).
static ENV_DAYCYCLE_MENU: MenuDef = MenuDef {
    label_key: "menu-bar-day-cycle",
    items: &[
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-sunrise", "env-daycycle-sunrise")
                .checked_when(ENV_DAYCYCLE_SUNRISE_ACTIVE)
                .enabled_when(CAN_CHANGE_ENVIRONMENT),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-midday", "env-daycycle-midday")
                .checked_when(ENV_DAYCYCLE_MIDDAY_ACTIVE)
                .enabled_when(CAN_CHANGE_ENVIRONMENT),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-sunset", "env-daycycle-sunset")
                .checked_when(ENV_DAYCYCLE_SUNSET_ACTIVE)
                .enabled_when(CAN_CHANGE_ENVIRONMENT),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-midnight", "env-daycycle-midnight")
                .checked_when(ENV_DAYCYCLE_MIDNIGHT_ACTIVE)
                .enabled_when(CAN_CHANGE_ENVIRONMENT),
        ),
    ],
};

/// The World ▸ Environment ▸ **Legacy** submenu — the ported Linden `A-*`
/// WindLight presets (`reflection_probe_ambiance = 0`, the classic-mode path).
static ENV_LEGACY_MENU: MenuDef = MenuDef {
    label_key: "menu-bar-legacy",
    items: &[
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-sunrise", "env-legacy-sunrise")
                .checked_when(ENV_LEGACY_SUNRISE_ACTIVE)
                .enabled_when(CAN_CHANGE_ENVIRONMENT),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-midday", "env-legacy-midday")
                .checked_when(ENV_LEGACY_MIDDAY_ACTIVE)
                .enabled_when(CAN_CHANGE_ENVIRONMENT),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-sunset", "env-legacy-sunset")
                .checked_when(ENV_LEGACY_SUNSET_ACTIVE)
                .enabled_when(CAN_CHANGE_ENVIRONMENT),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-midnight", "env-legacy-midnight")
                .checked_when(ENV_LEGACY_MIDNIGHT_ACTIVE)
                .enabled_when(CAN_CHANGE_ENVIRONMENT),
        ),
    ],
};

/// The World ▸ Environment ▸ **Modern** submenu — the reference viewer's
/// `KNOWN_SKY_*` library EEP skies, fetched by UUID so they render byte-identical
/// input to Firestorm's matching presets.
static ENV_MODERN_MENU: MenuDef = MenuDef {
    label_key: "menu-bar-modern",
    items: &[
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-sunrise", "env-modern-sunrise")
                .checked_when(ENV_MODERN_SUNRISE_ACTIVE)
                .enabled_when(CAN_CHANGE_ENVIRONMENT),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-midday", "env-modern-midday")
                .checked_when(ENV_MODERN_MIDDAY_ACTIVE)
                .enabled_when(CAN_CHANGE_ENVIRONMENT),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-sunset", "env-modern-sunset")
                .checked_when(ENV_MODERN_SUNSET_ACTIVE)
                .enabled_when(CAN_CHANGE_ENVIRONMENT),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-midnight", "env-modern-midnight")
                .checked_when(ENV_MODERN_MIDNIGHT_ACTIVE)
                .enabled_when(CAN_CHANGE_ENVIRONMENT),
        ),
    ],
};

/// The World ▸ Environment ▸ **Bulk Import** submenu — a whole folder of
/// pre-EEP WindLight presets converted into settings assets in inventory, one
/// entry per kind because a legacy preset file does not say which kind it is
/// (the reference's `File.ImportWindlightBulk`, whose `parameter` is the
/// `LLSettingsType` the folder is read as).
///
/// Every entry is greyed while a run is going, as the reference's
/// `File.EnableImportWindlightBulk` greys them: there is one ordered reply queue
/// behind the item creations, so two runs could not tell their items apart.
static ENV_BULK_IMPORT_MENU: MenuDef = MenuDef {
    label_key: "menu-bar-bulk-import",
    items: &[
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-days", "bulk-import-days").enabled_when(BULK_IMPORT_IDLE),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-skies", "bulk-import-skies").enabled_when(BULK_IMPORT_IDLE),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-water", "bulk-import-water").enabled_when(BULK_IMPORT_IDLE),
        ),
    ],
};

/// The World ▸ Environment submenu — three groups of the four fixed times of day
/// (**Day Cycle** the region's own EEP frozen per time, **Legacy** the Linden
/// `A-*` presets, **Modern** the fetched `KNOWN_SKY_*` EEP library skies) plus the
/// return to the region's shared environment. The three groups let a legacy sky,
/// a modern EEP sky, and the region's own be compared at the same time of day.
static ENVIRONMENT_MENU: MenuDef = MenuDef {
    label_key: "menu-bar-environment",
    items: &[
        MenuItemDef::Submenu(&ENV_DAYCYCLE_MENU),
        MenuItemDef::Submenu(&ENV_LEGACY_MENU),
        MenuItemDef::Submenu(&ENV_MODERN_MENU),
        MenuItemDef::Separator,
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-use-shared-environment", "env-shared")
                .checked_when(ENV_SHARED_ACTIVE)
                .enabled_when(CAN_CHANGE_ENVIRONMENT),
        ),
        MenuItemDef::Separator,
        // The window that edits the same local layer the presets above pin, so
        // it is gated on the same `@setenv` restriction they are.
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-personal-lighting", "toggle-personal-lighting")
                .enabled_when(CAN_CHANGE_ENVIRONMENT),
        ),
        // Holding the clouds still for a shot — the reference's Pause Clouds,
        // which it gates on `@setenv` like the presets.
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-pause-clouds", "env-pause-clouds")
                .checked_when(CLOUDS_PAUSED)
                .enabled_when(CAN_CHANGE_ENVIRONMENT),
        ),
        // The settings-asset library. Deliberately *not* gated on `@setenv`:
        // most of what it does is inventory work — rename, delete, open the
        // editor — and a collar holding the sky has nothing to say about those.
        // The one entry that does change the environment, Apply Only To Myself,
        // carries the restriction itself, so the window stays usable while the
        // sky stays taken.
        MenuItemDef::Command(MenuCommand::new(
            "menu-bar-my-environments",
            "toggle-my-environments",
        )),
        MenuItemDef::Separator,
        // Reading presets off disk and filing them in inventory: inventory work
        // like the library window's, so not gated on `@setenv` either.
        MenuItemDef::Submenu(&ENV_BULK_IMPORT_MENU),
    ],
};

/// The World ▸ **Photo and Video** submenu, where the reference keeps the
/// photographer's windows. Phototools is the first entry and takes the
/// reference's own `alt|P`; the camera / joystick window
/// (`viewer-camera-controls-window`) and the depth-of-field focus toggles join
/// it here once they exist.
static PHOTO_MENU: MenuDef = MenuDef {
    label_key: "menu-bar-photo-and-video",
    items: &[
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-phototools", "toggle-phototools")
                .accel("Alt+P")
                .checked_when(PHOTOTOOLS_OPEN),
        ),
        // The 360-degree panorama capture (viewer-360-snapshot), which is a
        // capture renderer of its own rather than a snapshot option — the
        // reference keeps its entry beside Snapshot in the World menu for the
        // same reason.
        MenuItemDef::Command(MenuCommand::new(
            "menu-bar-360-snapshot",
            "toggle-360-snapshot",
        )),
    ],
};

/// The World menu — the minimap, world map, and environment today; teleport is
/// a future entry.
static WORLD_MENU: MenuDef = MenuDef {
    label_key: "menu-bar-world",
    items: &[
        // Resync Animations (viewer-resync-animations): restart every
        // animation in view at once, so looped dances drifted apart line up
        // again ([`sl_viewer_world_avatar::resync_animations`]). The
        // reference's first World entry, on its own `control|S`.
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-resync-animations", "resync-animations").accel("Ctrl+S"),
        ),
        MenuItemDef::Separator,
        // The Places window (viewer-places-landmarks): the first entry opens it
        // at the Teleport History tab, on the reference's own `alt|H`.
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-teleport-history", "teleport-history").accel("Alt+H"),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-places", "toggle-places").checked_when(PLACES_OPEN),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-mini-map", "toggle-minimap").checked_when(MINIMAP_OPEN),
        ),
        // The nearby-avatar radar (viewer-avatar-radar).
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-radar", "toggle-radar").checked_when(RADAR_OPEN),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-world-map", "toggle-world-map")
                .accel("Ctrl+M")
                .checked_when(WORLD_MAP_OPEN),
        ),
        // The in-world parcel property lines (viewer-parcel-borders-render),
        // colour-coded by ownership; the reference's World ▸ Property Lines.
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-property-lines", "toggle-property-lines")
                .checked_when(PROPERTY_LINES_ON),
        ),
        // The in-world ownership tint on the ground itself
        // (viewer-parcel-owners-terrain-overlay); the reference's
        // World ▸ Show More ▸ Land Owners, also reachable from the Land tool's
        // "Show owners" checkbox.
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-land-owners", "toggle-land-owners")
                .checked_when(LAND_OWNERS_ON),
        ),
        MenuItemDef::Separator,
        // Landmarks and home (viewer-places-landmarks).
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-landmark-here", "landmark-here")
                .enabled_when(CAN_LANDMARK_HERE),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-set-home", "set-home").enabled_when(CAN_SET_HOME),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-teleport-home", "teleport-home")
                .accel("Ctrl+Shift+H")
                .enabled_when(CAN_GO_HOME),
        ),
        MenuItemDef::Separator,
        // The About Land floater (viewer-parcel-options-general) on the agent's
        // current parcel, and its read-only "About this location" variant.
        MenuItemDef::Command(MenuCommand::new("menu-bar-about-land", "about-land")),
        MenuItemDef::Command(MenuCommand::new("menu-bar-place-profile", "place-profile")),
        // The Region / Estate floater (viewer-region-options-*) on the agent's
        // current region.
        MenuItemDef::Command(MenuCommand::new("menu-bar-region-estate", "about-region")),
        // Buy This Land (viewer-money-economy-ui): the Buy Land window on the
        // agent's own parcel, the reference's World ▸ Buy This Land.
        MenuItemDef::Command(MenuCommand::new("menu-bar-buy-land", "buy-land")),
        MenuItemDef::Separator,
        // The Animation Explorer (viewer-animation-explorer): what was started
        // on the own avatar, by whom. The reference keeps it in the World menu,
        // just above the Asset Blacklist its Blacklist action fills.
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-animation-explorer", "toggle-animation-explorer")
                .checked_when(ANIMATION_EXPLORER_OPEN),
        ),
        // The derender / asset blacklist (viewer-derender-blacklist), where the
        // reference keeps it: World ▸ Asset Blacklist.
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-asset-blacklist", "toggle-asset-blacklist")
                .checked_when(BLACKLIST_OPEN),
        ),
        // The standing per-avatar render exceptions
        // (viewer-avatar-render-settings-manager), where the reference keeps
        // them: World ▸ Avatar Render Settings.
        MenuItemDef::Command(
            MenuCommand::new(
                "menu-bar-avatar-render-settings",
                "toggle-avatar-render-settings",
            )
            .checked_when(AVATAR_RENDER_SETTINGS_OPEN),
        ),
        // Draw only friends' avatars (viewer-render-friends-only) — the
        // crowded-event performance escape hatch, at the reference's own World
        // ▸ Show Friends only.
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-show-friends-only", "toggle-friends-only")
                .checked_when(FRIENDS_ONLY_ON),
        ),
        MenuItemDef::Separator,
        MenuItemDef::Submenu(&ENVIRONMENT_MENU),
        MenuItemDef::Submenu(&PHOTO_MENU),
    ],
};

/// The Build menu — the build tool (`crate::edit_tool`), object undo / redo
/// (`crate::edit_undo`), and prim linking / unlinking (`crate::edit_link`); the
/// grid options / selection-filter entries are future tasks.
static BUILD_MENU: MenuDef = MenuDef {
    label_key: "menu-bar-build",
    items: &[
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-build-tools", "toggle-build-tools")
                .accel("Ctrl+B")
                .checked_when(BUILD_TOOLS_OPEN)
                .enabled_when(CAN_TOGGLE_BUILD_TOOLS),
        ),
        MenuItemDef::Separator,
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-undo", crate::edit_undo::UNDO_ACTION)
                .accel("Ctrl+Z")
                .enabled_when(CAN_UNDO),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-redo", crate::edit_undo::REDO_ACTION)
                .accel("Ctrl+Y")
                .enabled_when(CAN_REDO),
        ),
        MenuItemDef::Separator,
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-link", crate::edit_link::LINK_ACTION)
                .accel("Ctrl+L")
                .enabled_when(CAN_LINK),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-unlink", crate::edit_link::UNLINK_ACTION)
                .accel("Ctrl+Shift+L")
                .enabled_when(CAN_UNLINK),
        ),
    ],
};

/// The Content menu — the directory search and the in-viewer web browser today;
/// marketplace is a future entry.
static CONTENT_MENU: MenuDef = MenuDef {
    label_key: "menu-bar-content",
    items: &[
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-search", "toggle-search")
                .accel("Ctrl+F")
                .checked_when(SEARCH_OPEN),
        ),
        MenuItemDef::Separator,
        MenuItemDef::Command(
            // Not a toggle: every press opens a browser window of its own on
            // the home page, as the reference's does (`web_floater`).
            MenuCommand::new("menu-bar-web-browser", "open-web-browser"),
        ),
    ],
};

/// The Help menu — the About window today; future help entries join it.
static HELP_MENU: MenuDef = MenuDef {
    label_key: "menu-bar-help",
    items: &[MenuItemDef::Command(
        MenuCommand::new("menu-bar-about", "toggle-about").checked_when(ABOUT_OPEN),
    )],
};

/// The Advanced ▸ **Shortcuts** submenu — where the reference keeps the
/// keyboard-reachable camera and view commands that the Linden viewer files
/// under a *View* menu. Firestorm has no View menu at all: `Mouselook`,
/// `Joystick Flycam`, `Reset View`, `Reset Camera Angles`, `Look at Last
/// Chatter` and the three `Zoom` steps all live here, alongside a
/// shortcut-index copy of commands whose home is elsewhere in the bar (Search,
/// Always Run, Fly, Snapshot to Disk, the window-closing group).
///
/// **Joystick Flycam** is the first entry to land, on the reference's own
/// `alt|shift|F`, because it is what makes the flycam reachable and *visible*
/// from the keyboard (viewer-wasd-moves-flycam-in-world): until it existed the
/// only way into the flycam was the 6-DOF device's first button, so a stray
/// press silently reassigned the whole movement cluster from the avatar to the
/// camera with nothing on screen saying so. The check mark here is that
/// statement, and the entry is the way back out.
///
/// The rest of the submenu is [[viewer-menu-advanced-shortcuts]]: the entries
/// that duplicate a command already in the bar need the bar's
/// one-action-one-entry invariant relaxed first (see
/// `no_two_entries_in_the_bar_share_an_action`), which is a decision about the
/// whole bar rather than about the flycam.
static SHORTCUTS_MENU: MenuDef = MenuDef {
    label_key: "menu-bar-shortcuts",
    items: &[MenuItemDef::Command(
        MenuCommand::new("menu-bar-joystick-flycam", "toggle-flycam")
            .accel("Alt+Shift+F")
            .checked_when(FLYCAM_ON),
    )],
};

/// Advanced ▸ Avatar ▸ **Grab Baked Texture** — one of the own avatar's bakes
/// saved as a PNG, each entry enabled while its bake may be grabbed
/// (`Advanced.EnableGrabBakedTexture`).
static GRAB_BAKED_MENU: MenuDef = MenuDef {
    label_key: "menu-bar-grab-baked",
    items: &[
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-grab-iris", "grab-baked-iris").enabled_when(CAN_GRAB_IRIS),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-grab-head", "grab-baked-head").enabled_when(CAN_GRAB_HEAD),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-grab-upper", "grab-baked-upper")
                .enabled_when(CAN_GRAB_UPPER),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-grab-lower", "grab-baked-lower")
                .enabled_when(CAN_GRAB_LOWER),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-grab-skirt", "grab-baked-skirt")
                .enabled_when(CAN_GRAB_SKIRT),
        ),
    ],
};

/// Advanced ▸ Avatar ▸ **Character Tests**: the own avatar's shape as an
/// archetype file, the god's switch of every avatar in the region between
/// the male and female bodies (`avatar toggle`, for customer-service gods),
/// Test Male / Test Female, which wear the `Male Shape & Outfit` /
/// `Female Shape & Outfit` folder in place of the current outfit
/// ([`sl_viewer_inventory::wear_outfit_by_name`]), and Allow Select Avatar,
/// the session-only switch that lets the build tools take, move and turn
/// avatars ([`sl_viewer_edit::edit_avatar`]).
static CHARACTER_TESTS_MENU: MenuDef = MenuDef {
    label_key: "menu-bar-character-tests",
    items: &[
        MenuItemDef::Command(MenuCommand::new(
            "menu-bar-appearance-to-xml",
            "appearance-to-xml",
        )),
        MenuItemDef::Command(
            MenuCommand::new(
                "menu-bar-toggle-character-geometry",
                "toggle-character-geometry",
            )
            .enabled_when(GOD_CUSTOMER_SERVICE),
        ),
        MenuItemDef::Command(MenuCommand::new("menu-bar-test-male", "test-male")),
        MenuItemDef::Command(MenuCommand::new("menu-bar-test-female", "test-female")),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-allow-select-avatar", "toggle-allow-select-avatar")
                .checked_when(ALLOW_SELECT_AVATAR_ON),
        ),
    ],
};

/// Advanced ▸ Avatar ▸ **Animation Speed**: every avatar's animations 10 %
/// faster or slower, back to normal, and the own avatar's slow motion.
static ANIMATION_SPEED_MENU: MenuDef = MenuDef {
    label_key: "menu-bar-animation-speed",
    items: &[
        MenuItemDef::Command(MenuCommand::new(
            "menu-bar-animations-faster",
            "animations-faster",
        )),
        MenuItemDef::Command(MenuCommand::new(
            "menu-bar-animations-slower",
            "animations-slower",
        )),
        MenuItemDef::Command(MenuCommand::new(
            "menu-bar-animations-reset-speed",
            "animations-reset-speed",
        )),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-slow-motion", "toggle-slow-motion")
                .checked_when(SLOW_MOTION_ON),
        ),
    ],
};

/// Advanced ▸ **Avatar** — the reference's Develop ▸ Avatar debugging tools.
static AVATAR_DEBUG_MENU: MenuDef = MenuDef {
    label_key: "menu-bar-avatar-debug",
    items: &[
        MenuItemDef::Submenu(&GRAB_BAKED_MENU),
        MenuItemDef::Submenu(&CHARACTER_TESTS_MENU),
        MenuItemDef::Submenu(&ANIMATION_SPEED_MENU),
        MenuItemDef::Command(MenuCommand::new(
            "menu-bar-force-params-default",
            "force-params-default",
        )),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-animation-info", "toggle-animation-info")
                .checked_when(ANIMATION_INFO_ON),
        ),
        MenuItemDef::Separator,
        // The window is a god's tool here; the avatar pies' Textures opens it
        // for anyone, as in the reference.
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-debug-avatar-textures", "debug-avatar-textures")
                .enabled_when(GOD),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-dump-local-textures", "dump-local-textures")
                .accel("Alt+Shift+M"),
        ),
    ],
};

/// The Advanced menu — the reference viewer's power-user menu, after Help as
/// in the reference's bar order. The debug-settings editor today; future
/// developer / diagnostic commands join here.
///
/// The order follows the reference's own: the submenu block — [`SHORTCUTS_MENU`]
/// is the last of them there — comes before the tail that ends in *Show Debug
/// Settings*, so this viewer's Shortcuts sits above its debug-settings entry for
/// the same reason.
static ADVANCED_MENU: MenuDef = MenuDef {
    label_key: "menu-bar-advanced",
    items: &[
        MenuItemDef::Submenu(&AVATAR_DEBUG_MENU),
        MenuItemDef::Submenu(&SHORTCUTS_MENU),
        MenuItemDef::Separator,
        // The Script Errors window (`script_errors`): what scripts said on
        // `DEBUG_CHANNEL`. It opens itself when a line arrives; this is the
        // way back to it after closing it.
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-script-errors", "toggle-script-errors")
                .checked_when(SCRIPT_ERRORS_OPEN),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-debug-settings", "toggle-debug-settings")
                .accel("Ctrl+Alt+Shift+S")
                .checked_when(DEBUG_SETTINGS_OPEN),
        ),
        // Protocol-diagnostic collection (`notification_host`): the session
        // records the anomalies it would otherwise silently drop, and the
        // viewer reports them to the log. Reachable from the debug-settings
        // editor too; here because it costs something to leave on.
        MenuItemDef::Command(
            MenuCommand::new(
                "menu-bar-collect-protocol-diagnostics",
                "toggle-collect-diagnostics",
            )
            .checked_when(COLLECT_DIAGNOSTICS_ON),
        ),
    ],
};

/// The RLVa ▸ **Debug** submenu — the reference's own Debug submenu: the
/// developer-facing flags, the three "hide what is locked" display flags, the
/// three shared-`#RLV` flags, and the Locks inspector.
static RLVA_DEBUG_MENU: MenuDef = MenuDef {
    label_key: "menu-bar-debug",
    items: &[
        rlv_toggle("menu-bar-show-debug-messages", SETTING_DEBUG, COND_DEBUG),
        rlv_toggle(
            "menu-bar-hide-unset-or-duplicate-messages",
            SETTING_DEBUG_HIDE_UNSET_DUPLICATE,
            COND_DEBUG_HIDE_UNSET_DUPLICATE,
        ),
        rlv_toggle(
            "menu-bar-show-assertion-failures",
            SETTING_SHOW_ASSERTION_FAILURES,
            COND_SHOW_ASSERTION_FAILURES,
        ),
        MenuItemDef::Separator,
        rlv_toggle(
            "menu-bar-hide-locked-layers",
            SETTING_HIDE_LOCKED_LAYERS,
            COND_HIDE_LOCKED_LAYERS,
        ),
        rlv_toggle(
            "menu-bar-hide-locked-attachments",
            SETTING_HIDE_LOCKED_ATTACHMENTS,
            COND_HIDE_LOCKED_ATTACHMENTS,
        ),
        rlv_toggle(
            "menu-bar-hide-locked-inventory",
            SETTING_HIDE_LOCKED_INVENTORY,
            COND_HIDE_LOCKED_INVENTORY,
        ),
        MenuItemDef::Separator,
        rlv_toggle(
            "menu-bar-enable-legacy-naming",
            SETTING_ENABLE_LEGACY_NAMING,
            COND_ENABLE_LEGACY_NAMING,
        ),
        rlv_toggle(
            "menu-bar-enable-shared-wear",
            SETTING_ENABLE_SHARED_WEAR,
            COND_ENABLE_SHARED_WEAR,
        ),
        rlv_toggle(
            "menu-bar-rename-shared-items-on-wear",
            SETTING_SHARED_INV_AUTO_RENAME,
            COND_SHARED_INV_AUTO_RENAME,
        ),
        MenuItemDef::Separator,
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-locks", "toggle-rlv-locks")
                .checked_when(RLV_LOCKS_OPEN)
                .enabled_when(RLV_ENABLED),
        ),
    ],
};

/// The **RLVa** menu — the reference's whole RLVa top-level menu: the master
/// switch, the Debug submenu, the behaviour toggles, and the three windows onto
/// the live restriction state.
///
/// The master switch is first and always live; everything below it is enabled
/// only while RLV is on, because a toggle that steers a machine that is not
/// running is a lie about what it does. The reference reaches the same place by
/// a different route — its RLVa menu is always pickable and the *commands* stop
/// working — but a greyed line says so before the click rather than after.
///
/// The reference's `RLVaTopLevelMenu` setting, which chooses between this
/// placement and a copy embedded under Advanced, is deliberately absent: there
/// is one placement here, so there is nothing for it to choose.
static RLVA_MENU: MenuDef = MenuDef {
    label_key: "menu-bar-rlva",
    items: &[
        rlv_master_toggle("menu-bar-enable-rlva"),
        MenuItemDef::Separator,
        MenuItemDef::Submenu(&RLVA_DEBUG_MENU),
        MenuItemDef::Separator,
        rlv_toggle("menu-bar-allow-ooc-chat", SETTING_CAN_OOC, COND_CAN_OOC),
        rlv_toggle(
            "menu-bar-show-filtered-chat",
            SETTING_SHOW_ELLIPSIS,
            COND_SHOW_ELLIPSIS,
        ),
        rlv_toggle(
            "menu-bar-show-redirected-chat-typing",
            SETTING_SHOW_REDIRECT_CHAT_TYPING,
            COND_SHOW_REDIRECT_CHAT_TYPING,
        ),
        rlv_toggle(
            "menu-bar-split-long-redirected-chat",
            SETTING_SPLIT_REDIRECT_CHAT,
            COND_SPLIT_REDIRECT_CHAT,
        ),
        MenuItemDef::Separator,
        rlv_toggle(
            "menu-bar-allow-temporary-attachments",
            SETTING_ENABLE_TEMP_ATTACH,
            COND_ENABLE_TEMP_ATTACH,
        ),
        rlv_toggle(
            "menu-bar-forbid-give-to-rlv",
            SETTING_FORBID_GIVE_TO_RLV,
            COND_FORBID_GIVE_TO_RLV,
        ),
        rlv_toggle(
            "menu-bar-wear-replaces-unlocked",
            SETTING_WEAR_REPLACE_UNLOCKED,
            COND_WEAR_REPLACE_UNLOCKED,
        ),
        MenuItemDef::Separator,
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-console", "toggle-rlv-console")
                .checked_when(RLV_CONSOLE_OPEN)
                .enabled_when(RLV_ENABLED),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-restrictions", "toggle-rlv-behaviours")
                .checked_when(RLV_BEHAVIOURS_OPEN)
                .enabled_when(RLV_ENABLED),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-bar-strings", "toggle-rlv-strings")
                .checked_when(RLV_STRINGS_OPEN)
                .enabled_when(RLV_ENABLED),
        ),
    ],
};

/// The top menu bar, in the reference viewer's order. Exposed so menu search
/// ([`crate::menu_search`]) can walk the same tree it draws.
pub(crate) static TOP_MENU_BAR: MenuBarDef = MenuBarDef {
    menus: &[
        &AVATAR_MENU,
        &COMM_MENU,
        &WORLD_MENU,
        &BUILD_MENU,
        &CONTENT_MENU,
        &RLVA_MENU,
        &HELP_MENU,
        &ADVANCED_MENU,
    ],
};

/// The font size of the top bar's text — menu names, the menu search and the
/// status read-outs — in logical pixels: the reference's `SansSerifSmall`, 9 pt
/// at its `FontScreenDPI` of 96, i.e. 12 px.
///
/// Logical, like every size here, so on a scaled output (a Wayland 4K screen at
/// 1.5) the window draws it at 18 physical px. The reference, an X11 client
/// under Xwayland, stays at 12 there; ours following the output is deliberate,
/// and only a capture — which draws into an off-screen image at scale 1 — puts
/// the two side by side pixel for pixel.
pub(crate) const TOP_BAR_FONT: f32 = 12.0;

/// The top bar's least height, in logical pixels: the reference's
/// `menu_bar_holder` (`main_view.xml`), which is one 12 px line (15 px from
/// ascender to descender) plus the menu item's 4 px padding. A floor, not a
/// height, so a larger UI font still grows the bar.
const TOP_BAR_MIN_HEIGHT: f32 = 19.0;

/// A marker on the top menu bar's row, so [`update_top_menu_conditions`] writes
/// the live conditions there — every button under it inherits them by ancestry
/// ([`MenuConditions`]).
#[derive(Component)]
struct TopMenuBar;

/// The top menu bar's runtime: spawn the bar, keep its conditions current, and
/// route its picks.
pub(crate) struct TopMenuBarPlugin;

impl Plugin for TopMenuBarPlugin {
    fn build(&self, app: &mut App) {
        app
            // Registered by the environment plugins as well; registering it
            // here too (idempotent) is what lets a test fold take the bar
            // without them — a `MessageWriter` for an unregistered message is a
            // system that panics on its first frame, not one that quietly does
            // nothing.
            .add_message::<crate::bulk_import::StartWindlightBulkImport>()
            // Likewise the flycam toggle, which the camera plugin registers and a
            // menu-only fold does not mount.
            .add_message::<crate::world_api::ToggleFlycam>()
            // And the wire Sit Down / Stand Up write to, and the ground sit
            // they record (the avatar menu's, which a menu-only fold lacks).
            .add_message::<sl_client_bevy::SlCommand>()
            // And the money windows' openers, which the money plugins
            // register and a menu-only fold does not mount.
            .add_message::<crate::intents::OpenBuyCurrency>()
            .add_message::<crate::intents::OpenBuyLand>()
            .init_resource::<crate::world_api::SelfGroundSit>()
            // And the avatar debugging requests, whose readers a menu-only
            // fold does not mount either.
            .add_message::<sl_viewer_world_avatar::rebake::RebakeOwnAvatar>()
            .add_message::<sl_viewer_inventory::refresh_attachments::RefreshAttachments>()
            .add_message::<DetachAttachments>()
            .add_message::<crate::avatar_debug::grab_baked::GrabBakedTexture>()
            .add_message::<crate::intents::DumpAppearanceXml>()
            .add_message::<sl_viewer_world_avatar::animation_speed::AnimationSpeedRequest>()
            .add_message::<sl_viewer_world_avatar::force_default_params::ForceOwnParamsToDefault>()
            .add_message::<sl_viewer_world_avatar::animation_info::ToggleAnimationInfo>()
            .add_message::<crate::intents::OpenAvatarTextures>()
            .add_message::<crate::intents::OpenAppearance>()
            .add_message::<crate::avatar_debug::textures::DumpLocalTextures>()
            .add_message::<sl_viewer_inventory::wear_outfit_by_name::WearOutfitByName>()
            .add_message::<crate::avatar_align::AlignAvatar>()
            // And what World's entries about places write.
            .add_message::<crate::intents::OpenPlaces>()
            .add_message::<crate::intents::CreateLandmarkHere>()
            .add_systems(
                Startup,
                spawn_top_menu_bar.after(UiScaffoldSystems::SpawnRoot),
            )
            .add_systems(
                Update,
                (
                    update_top_menu_conditions,
                    handle_top_menu_actions,
                    handle_avatar_debug_menu_actions,
                    handle_travel_menu_actions,
                ),
            );
    }
}

/// Spawn the top menu bar under the UI root.
///
/// Spanning the **full window width** and top-aligned: the menu names sit at the
/// leading corner (content-sized) and the status area ([`crate::status_bar`])
/// fills the rest of the row to the trailing edge, so the top row reads as one
/// continuous bar (the reference viewer's arrangement) rather than a
/// content-sized huddle. It reflows on a font-size / locale change.
fn spawn_top_menu_bar(mut commands: Commands, root: Res<UiRoot>, asset_server: Res<AssetServer>) {
    let bar = spawn_menu_bar(
        &mut commands,
        root.0,
        ElementCx {
            font_size: TOP_BAR_FONT,
            ..ElementCx::new()
        },
        &TOP_MENU_BAR,
        TOP_MENU_ELEMENT,
    );
    commands.entity(bar).insert((
        GlobalZIndex(TOP_BAR_Z),
        MenuConditions::default(),
        TopMenuBar,
        // Permanent, opaque, and drawn over the floaters: the floater manager
        // keeps every title bar out from under it (`ScreenChrome`).
        crate::ui::ScreenChrome,
        // A lone `Alt` tap opens this bar into keyboard navigation (see
        // `crate::menu`'s `menu_alt_enter`).
        PrimaryMenuBar,
    ));
    // Stretch the (otherwise content-sized) menu-bar widget across the window so
    // the status area's trailing read-outs reach the right edge. Patched here
    // rather than in `spawn_menu_bar`, which the content-sized inventory gear /
    // view menus share.
    commands.entity(bar).entry::<Node>().and_modify(|mut node| {
        node.width = Val::Percent(100.0);
        node.min_height = Val::Px(TOP_BAR_MIN_HEIGHT);
    });
    // The menu-search field sits in the bar, immediately after the last menu
    // (viewer-ui-menu-search): its text drives `crate::menu`'s `MenuFilter`, so
    // opening a menu while a term is active shows only the matching entries.
    crate::menu_search::spawn_menu_search_field(&mut commands, bar);
    // The status area (viewer-ui-status-bar) fills the rest of the row after the
    // search field, its parcel-name read-out flexing to push the balance / time /
    // FPS to the trailing edge.
    crate::status_bar::spawn_status_area(&mut commands, &asset_server, bar);
}

/// What the top menu bar's conditions are read from, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): everything that can grey an
/// entry — the environment, the build selection and tool, the settings, our
/// presence, the RLV session, a running bulk import, and the camera mode.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct TopMenuFacts<'w> {
    /// The environment, for the Environment entries.
    environment: Option<Res<'w, crate::environment::EnvironmentState>>,
    /// The build selection, which gates the Edit entries.
    selection: Res<'w, crate::world_api::SelectionSet>,
    /// The current build tool.
    edit_tool: Res<'w, crate::world_api::EditToolState>,
    /// The tracked objects, which say which selected prims are linkset roots
    /// (only those count towards a link).
    objects: Res<'w, crate::world_api::ObjectState>,
    /// The Land tool's picked action, which decides whether Undo undoes a
    /// terraform stroke rather than an object edit.
    land_tool: Res<'w, crate::edit_land::LandToolState>,
    /// The settings the toggles reflect.
    settings: Res<'w, crate::settings::ViewerSettings>,
    /// Our presence, for Away / Do Not Disturb.
    presence: Option<Res<'w, crate::social::PresenceState>>,
    /// The RLV session, which can refuse an entry outright.
    rlv_session: Option<Res<'w, crate::world_api::rlv::RlvSession>>,
    /// A running bulk import, which greys its own entry.
    bulk_import: Option<Res<'w, crate::bulk_import::BulkImportRun>>,
    /// The camera mode, for the flycam toggle.
    camera_mode: Option<Res<'w, crate::world_api::CameraMode>>,
    /// Whether the own avatar sits on an object, for Sit Down / Stand Up.
    parcel: Option<Res<'w, sl_client_bevy::SlAgentParcel>>,
    /// Whether it sits on the ground, likewise.
    ground_sit: Res<'w, crate::world_api::SelfGroundSit>,
    /// The attachments on the own avatar, for Take Off's entries.
    worn: Option<Res<'w, sl_viewer_inventory::detach_attachments::WornRoots>>,
    /// What Advanced ▸ Avatar's entries are gated and ticked on.
    avatar_debug: AvatarDebugMenuFacts<'w>,
}

/// Where Avatar Health's rebake and refresh and Advanced ▸ Avatar's entries
/// send their requests, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct AvatarDebugMenuOut<'w> {
    /// Force Appearance Update (Rebake).
    rebake: MessageWriter<'w, sl_viewer_world_avatar::rebake::RebakeOwnAvatar>,
    /// Refresh Attachments.
    refresh: MessageWriter<'w, sl_viewer_inventory::refresh_attachments::RefreshAttachments>,
    /// Take Off's Detach All and per-point Detach.
    detach: MessageWriter<'w, DetachAttachments>,
    /// Grab Baked Texture.
    grab: MessageWriter<'w, crate::avatar_debug::grab_baked::GrabBakedTexture>,
    /// Appearance To XML.
    dump_xml: MessageWriter<'w, crate::intents::DumpAppearanceXml>,
    /// Toggle Character Geometry's god message.
    commands: MessageWriter<'w, sl_client_bevy::SlCommand>,
    /// The animation speed entries.
    speed: MessageWriter<'w, sl_viewer_world_avatar::animation_speed::AnimationSpeedRequest>,
    /// Force Params to Default.
    force_default:
        MessageWriter<'w, sl_viewer_world_avatar::force_default_params::ForceOwnParamsToDefault>,
    /// Animation Info.
    animation_info: MessageWriter<'w, sl_viewer_world_avatar::animation_info::ToggleAnimationInfo>,
    /// Debug Avatar Textures.
    textures: MessageWriter<'w, crate::intents::OpenAvatarTextures>,
    /// Dump Local Textures.
    dump_local: MessageWriter<'w, crate::avatar_debug::textures::DumpLocalTextures>,
    /// Now Wearing and Outfits.
    appearance: MessageWriter<'w, crate::intents::OpenAppearance>,
    /// Test Male / Test Female.
    wear_outfit: MessageWriter<'w, sl_viewer_inventory::wear_outfit_by_name::WearOutfitByName>,
    /// Reset skeleton (and animations).
    reset_skeleton: MessageWriter<'w, sl_viewer_world_avatar::skeleton_reset::ResetSkeleton>,
    /// Undeform Avatar.
    undeform: MessageWriter<'w, sl_viewer_world_avatar::skeleton_reset::UndeformOwnAvatar>,
}

/// Route Avatar Health's rebake and refresh and Advanced ▸ Avatar's picks to
/// the avatar debugging tools.
fn handle_avatar_debug_menu_actions(
    mut actions: MessageReader<UiAction>,
    identity: Option<Res<sl_client_bevy::SlIdentity>>,
    speed: Option<Res<sl_viewer_world_avatar::animation_speed::AnimationSpeed>>,
    mut out: AvatarDebugMenuOut,
) {
    use crate::avatar_debug::grab_baked::GrabbedBake;
    use sl_viewer_world_avatar::animation_speed::AnimationSpeedRequest;
    let own = identity.and_then(|identity| identity.agent_id);
    for action in actions.read() {
        if action.element != TOP_MENU_ELEMENT {
            continue;
        }
        let grab = match action.action {
            "grab-baked-iris" => Some(GrabbedBake::Iris),
            "grab-baked-head" => Some(GrabbedBake::Head),
            "grab-baked-upper" => Some(GrabbedBake::UpperBody),
            "grab-baked-lower" => Some(GrabbedBake::LowerBody),
            "grab-baked-skirt" => Some(GrabbedBake::Skirt),
            _other => None,
        };
        if let Some(bake) = grab {
            out.grab
                .write(crate::avatar_debug::grab_baked::GrabBakedTexture(bake));
            continue;
        }
        if let Some(detach) = DetachAttachments::of_action(action.action) {
            out.detach.write(detach);
            continue;
        }
        match action.action {
            "rebake-own-avatar" => {
                out.rebake
                    .write(sl_viewer_world_avatar::rebake::RebakeOwnAvatar);
            }
            "refresh-attachments" => {
                out.refresh
                    .write(sl_viewer_inventory::refresh_attachments::RefreshAttachments);
            }
            // The selection's avatar, or the own one with nothing selected.
            "reset-skeleton" | "reset-skeleton-animations" => {
                out.reset_skeleton
                    .write(sl_viewer_world_avatar::skeleton_reset::ResetSkeleton {
                        of: sl_viewer_world_avatar::skeleton_reset::SkeletonOf::SelectedOrOwn,
                        animations: action.action == "reset-skeleton-animations",
                    });
            }
            "undeform-avatar" => {
                out.undeform
                    .write(sl_viewer_world_avatar::skeleton_reset::UndeformOwnAvatar);
            }
            "appearance-to-xml" => {
                if let Some(agent) = own {
                    out.dump_xml
                        .write(crate::intents::DumpAppearanceXml { agent });
                }
            }
            // `handle_god_request_avatar_geometry`: the region switches every
            // avatar between the two bodies.
            "toggle-character-geometry" => {
                out.commands.write(sl_client_bevy::SlCommand(
                    sl_client_bevy::Command::SendGodlikeMessage {
                        method: "avatar toggle".to_owned(),
                        params: Vec::new(),
                    },
                ));
            }
            "animations-faster" => {
                out.speed.write(AnimationSpeedRequest::Faster);
            }
            "animations-slower" => {
                out.speed.write(AnimationSpeedRequest::Slower);
            }
            "animations-reset-speed" => {
                out.speed.write(AnimationSpeedRequest::Reset);
            }
            "toggle-slow-motion" => {
                let on = speed.as_ref().is_some_and(|speed| speed.slow_motion());
                out.speed.write(AnimationSpeedRequest::SetSlowMotion(!on));
            }
            "force-params-default" => {
                out.force_default
                    .write(sl_viewer_world_avatar::force_default_params::ForceOwnParamsToDefault);
            }
            "toggle-animation-info" => {
                out.animation_info
                    .write(sl_viewer_world_avatar::animation_info::ToggleAnimationInfo);
            }
            "debug-avatar-textures" => {
                if let Some(agent) = own {
                    out.textures
                        .write(crate::intents::OpenAvatarTextures { agent });
                }
            }
            "dump-local-textures" => {
                out.dump_local
                    .write(crate::avatar_debug::textures::DumpLocalTextures);
            }
            "now-wearing" => {
                out.appearance.write(crate::intents::OpenAppearance {
                    page: crate::intents::AppearancePage::Wearing,
                });
            }
            "outfits" => {
                out.appearance.write(crate::intents::OpenAppearance {
                    page: crate::intents::AppearancePage::Outfits,
                });
            }
            // `handle_test_male` / `handle_test_female`.
            "test-male" | "test-female" => {
                use sl_viewer_inventory::wear_outfit_by_name::{
                    FEMALE_TEST_OUTFIT, MALE_TEST_OUTFIT, WearOutfitByName,
                };
                let name = if action.action == "test-male" {
                    MALE_TEST_OUTFIT
                } else {
                    FEMALE_TEST_OUTFIT
                };
                out.wear_outfit.write(WearOutfitByName {
                    name: name.to_owned(),
                });
            }
            _other => {}
        }
    }
}

/// The reference's `GOD_CUSTOMER_SERVICE`, the god level Toggle Character
/// Geometry needs.
const GOD_LEVEL_CUSTOMER_SERVICE: u8 = 100;

/// What Advanced ▸ Avatar's conditions are read from. Every part is optional:
/// a menu-only fold mounts the bar without the plugins that own them, and an
/// absent resource reads as "off" / "not allowed".
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct AvatarDebugMenuFacts<'w> {
    /// The bakes that may be grabbed.
    grabbable: Option<Res<'w, crate::avatar_debug::grab_baked::GrabbableBakes>>,
    /// Our god level.
    god_level: Option<Res<'w, crate::social::AgentGodLevel>>,
    /// The animation speed, for Slow Motion's tick.
    speed: Option<Res<'w, sl_viewer_world_avatar::animation_speed::AnimationSpeed>>,
    /// Whether the name tags list animations.
    animation_info: Option<Res<'w, sl_viewer_world_avatar::animation_info::AnimationInfo>>,
}

impl AvatarDebugMenuFacts<'_> {
    /// The conditions that hold now.
    fn conditions(&self, wanted: &mut Vec<&'static str>) {
        use crate::avatar_debug::grab_baked::GrabbedBake;
        if let Some(grabbable) = &self.grabbable {
            for (bake, condition) in [
                (GrabbedBake::Iris, CAN_GRAB_IRIS),
                (GrabbedBake::Head, CAN_GRAB_HEAD),
                (GrabbedBake::UpperBody, CAN_GRAB_UPPER),
                (GrabbedBake::LowerBody, CAN_GRAB_LOWER),
                (GrabbedBake::Skirt, CAN_GRAB_SKIRT),
            ] {
                if grabbable.can_grab(bake) {
                    wanted.push(condition);
                }
            }
        }
        let level = self.god_level.as_deref().copied().unwrap_or_default();
        if level.is_god() {
            wanted.push(GOD);
        }
        if level.0 >= GOD_LEVEL_CUSTOMER_SERVICE {
            wanted.push(GOD_CUSTOMER_SERVICE);
        }
        if self.speed.as_ref().is_some_and(|speed| speed.slow_motion()) {
            wanted.push(SLOW_MOTION_ON);
        }
        if self.animation_info.as_ref().is_some_and(|info| info.shown) {
            wanted.push(ANIMATION_INFO_ON);
        }
    }
}

/// What Avatar ▸ Movement's Sit Down / Stand Up act on, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the tracked ground sit and
/// the wire, and beside them the animation requests of Avatar ▸ Avatar Health
/// and World ▸ Resync Animations.
#[derive(bevy::ecs::system::SystemParam)]
struct TopMenuSit<'w, 's> {
    /// The ground sit the two entries record, as the self pie's do.
    ground_sit: ResMut<'w, crate::world_api::SelfGroundSit>,
    /// The wire.
    commands: MessageWriter<'w, sl_client_bevy::SlCommand>,
    /// Avatar ▸ Avatar Health's stops.
    stop_animations: MessageWriter<'w, StopOwnAnimations>,
    /// World ▸ Resync Animations.
    resync_animations: MessageWriter<'w, ResyncAnimations>,
    /// Avatar ▸ Movement's Face nearest avatar.
    turns: MessageWriter<'w, crate::avatar_align::AlignAvatar>,
    /// What RLV leaves of sitting, standing and building.
    rlv: RlvGate<'w, 's>,
}

/// The mutable state a top-menu action flips, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the environment, the
/// settings, our presence, and the panels an entry shows or hides.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct TopMenuState<'w, 's> {
    /// The environment an entry edits.
    environment: Option<ResMut<'w, crate::environment::EnvironmentState>>,
    /// The settings a toggle flips.
    settings: ResMut<'w, crate::settings::ViewerSettings>,
    /// Our presence, for Away / Do Not Disturb.
    presence: Option<ResMut<'w, crate::social::PresenceState>>,
    /// The panels an entry shows or hides.
    panels: Query<'w, 's, &'static mut UiPanelShown>,
}

/// Everything a top-menu action raises, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct TopMenuOut<'w> {
    /// The About Land floater.
    about_land: MessageWriter<'w, crate::about_land::OpenAboutLand>,
    /// The About Region floater.
    about_region: MessageWriter<'w, crate::about_region::OpenAboutRegion>,
    /// The People pane's sub-tab an entry jumps to.
    people_tabs: MessageWriter<'w, crate::people::OpenPeopleSubTab>,
    /// The toast a refusal reports through.
    notify: MessageWriter<'w, crate::notifications::ShowNotification>,
    /// The quit an Exit raises.
    quit: MessageWriter<'w, crate::session::QuitRequested>,
    /// The Windlight bulk import an entry starts.
    bulk_import: MessageWriter<'w, crate::bulk_import::StartWindlightBulkImport>,
    /// The flycam toggle.
    flycam: MessageWriter<'w, crate::world_api::ToggleFlycam>,
    /// A new web browser window.
    web_browser: MessageWriter<'w, crate::intents::OpenWebBrowser>,
    /// Avatar ▸ Buy L$.
    buy_currency: MessageWriter<'w, crate::intents::OpenBuyCurrency>,
    /// World ▸ Buy This Land.
    buy_land: MessageWriter<'w, crate::intents::OpenBuyLand>,
}

/// Recompute the bar's live conditions each frame from the world.
///
/// Cheap — one small `Vec` and only written on a real change — and read only
/// when a menu opens ([`crate::menu`] rebuilds a popup from the conditions that
/// hold at open time), so nothing here needs to run against an open menu.
fn update_top_menu_conditions(
    floaters: Query<(Entity, &crate::floater::Floater)>,
    facts: TopMenuFacts,
    travel: TravelMenuFacts,
    panels: Query<&UiPanelShown>,
    mut bars: Query<&mut MenuConditions, With<TopMenuBar>>,
    rlv: RlvGate,
) {
    let TopMenuFacts {
        environment,
        selection,
        edit_tool,
        objects,
        land_tool,
        settings,
        presence,
        rlv_session,
        bulk_import,
        camera_mode,
        parcel,
        ground_sit,
        worn,
        avatar_debug,
    } = facts;
    // A floater's open state, resolved by stable id — not through its module's
    // `XUi` resource, which a lazily-built floater only gains on first open.
    let open = |id: &str| {
        crate::floater::floater_panel(&floaters, id)
            .and_then(|panel| panels.get(panel).ok())
            .is_some_and(|shown| shown.0)
    };
    let preferences_open = open(crate::preferences::PREFERENCES_FLOATER_ID);
    let debug_settings_open = open(crate::debug_settings::DEBUG_SETTINGS_FLOATER_ID);
    let about_open = open(crate::about_floater::ABOUT_FLOATER_ID);
    let inventory_open = open(crate::inventory::INVENTORY_FLOATER_ID);
    let conversations_open = open(crate::conversations::CONVERSATIONS_FLOATER_ID);
    let minimap_open = open(crate::minimap::MINIMAP_FLOATER_ID);
    let radar_open = open(crate::radar::RADAR_FLOATER_ID);
    let world_map_open = open(crate::world_map::WORLD_MAP_FLOATER_ID);
    let search_open = open(crate::search::SEARCH_FLOATER_ID);
    let build_tools_open = open(crate::edit_tool::BUILD_TOOLS_FLOATER_ID);
    let experiences_open = open(crate::experiences_floater::EXPERIENCES_FLOATER_ID);
    let blacklist_open = open(crate::asset_blacklist::BLACKLIST_FLOATER_ID);
    let animation_explorer_open = open(crate::animation_explorer::ANIMATION_EXPLORER_FLOATER_ID);
    let avatar_align_open = open(crate::avatar_align::compass::COMPASS_FLOATER_ID)
        || open(crate::avatar_align::compass::COMPASS_MINI_FLOATER_ID);
    let money_tracker_open = open(crate::money_tracker::MONEY_TRACKER_FLOATER_ID);
    let wearable_favorites_open = open(crate::favorites_floater::FAVORITES_FLOATER_ID);
    let gestures_open = open(crate::gestures::floater::GESTURES_FLOATER_ID);
    let phototools_open = open(crate::phototools::PHOTOTOOLS_FLOATER_ID);
    let render_settings_open = open(crate::avatar_render_floater::RENDER_SETTINGS_FLOATER_ID);
    let rlv_console_open = open(crate::rlv_console::CONSOLE_FLOATER_ID);
    let script_errors_open = open(crate::script_errors::SCRIPT_ERRORS_FLOATER_ID);
    let rlv_behaviours_open = open(crate::rlv_behaviours::BEHAVIOURS_FLOATER_ID);
    let rlv_locks_open = open(crate::rlv_locks::LOCKS_FLOATER_ID);
    let rlv_strings_open = open(crate::rlv_strings::STRINGS_FLOATER_ID);
    let mut wanted: Vec<&'static str> = travel.conditions(&rlv);
    if preferences_open {
        wanted.push(PREFERENCES_OPEN);
    }
    if debug_settings_open {
        wanted.push(DEBUG_SETTINGS_OPEN);
    }
    if about_open {
        wanted.push(ABOUT_OPEN);
    }
    if inventory_open {
        wanted.push(INVENTORY_OPEN);
    }
    if conversations_open {
        wanted.push(CONVERSATIONS_OPEN);
    }
    if minimap_open {
        wanted.push(MINIMAP_OPEN);
    }
    if radar_open {
        wanted.push(RADAR_OPEN);
    }
    if world_map_open {
        wanted.push(WORLD_MAP_OPEN);
    }
    if search_open {
        wanted.push(SEARCH_OPEN);
    }
    if build_tools_open {
        wanted.push(BUILD_TOOLS_OPEN);
    }
    if build_tools_open || rlv.allows(|rlv| rlv.can_build()) {
        wanted.push(CAN_TOGGLE_BUILD_TOOLS);
    }
    if experiences_open {
        wanted.push(EXPERIENCES_OPEN);
    }
    if blacklist_open {
        wanted.push(BLACKLIST_OPEN);
    }
    if animation_explorer_open {
        wanted.push(ANIMATION_EXPLORER_OPEN);
    }
    if avatar_align_open {
        wanted.push(AVATAR_ALIGN_OPEN);
    }
    if money_tracker_open {
        wanted.push(MONEY_TRACKER_OPEN);
    }
    if wearable_favorites_open {
        wanted.push(WEARABLE_FAVORITES_OPEN);
    }
    if gestures_open {
        wanted.push(GESTURES_OPEN);
    }
    if phototools_open {
        wanted.push(PHOTOTOOLS_OPEN);
    }
    // The Advanced ▸ Shortcuts ▸ Joystick Flycam check mark. `Option`, because
    // a menu-only fixture mounts the bar without the camera plugin that owns the
    // mode; a missing resource reads as "not in the flycam", which is what an
    // app with no camera is.
    if camera_mode.is_some_and(|mode| *mode == crate::world_api::CameraMode::Flycam) {
        wanted.push(FLYCAM_ON);
    }
    if render_settings_open {
        wanted.push(AVATAR_RENDER_SETTINGS_OPEN);
    }
    // Avatar ▸ Movement draws exactly one of Sit Down / Stand Up. No session
    // reads as standing, which is what a logged-out viewer is.
    let sitting = parcel
        .as_deref()
        .is_some_and(|parcel| self_sitting(parcel, &ground_sit));
    wanted.push(if sitting { SELF_SITTING } else { SELF_STANDING });
    if rlv.allows(|rlv| rlv.can_ground_sit()) {
        wanted.push(CAN_SIT_DOWN);
    }
    if rlv.allows(|rlv| rlv.can_stand()) {
        wanted.push(CAN_STAND_UP);
    }
    if let Some(worn) = &worn {
        wanted.extend(worn.conditions());
    }
    if settings
        .store()
        .get_bool(crate::derender::SETTING_FRIENDS_ONLY)
        .unwrap_or(false)
    {
        wanted.push(FRIENDS_ONLY_ON);
    }
    // The Comm ▸ Online Status check marks: the two session modes from the
    // presence state, the two autorespond modes from their persisted settings.
    if let Some(presence) = &presence {
        if presence.is_away() {
            wanted.push(PRESENCE_AWAY);
        }
        if presence.is_do_not_disturb() {
            wanted.push(PRESENCE_DO_NOT_DISTURB);
        }
    }
    if settings
        .store()
        .get_bool(crate::world_api::SETTING_AUTORESPOND_MODE)
        .unwrap_or(false)
    {
        wanted.push(PRESENCE_AUTORESPOND);
    }
    if settings
        .store()
        .get_bool(crate::world_api::SETTING_AUTORESPOND_NON_FRIENDS_MODE)
        .unwrap_or(false)
    {
        wanted.push(PRESENCE_AUTORESPOND_NON_FRIENDS);
    }
    // The three auto-reject check marks, likewise from their persisted flags.
    for (setting, condition) in [
        (
            crate::auto_reject::SETTING_REJECT_TELEPORT_OFFERS,
            REJECT_TELEPORT_OFFERS,
        ),
        (
            crate::auto_reject::SETTING_REJECT_ALL_GROUP_INVITES,
            REJECT_GROUP_INVITES,
        ),
        (
            crate::auto_reject::SETTING_REJECT_FRIENDSHIP_REQUESTS,
            REJECT_FRIENDSHIP_REQUESTS,
        ),
    ] {
        if settings.store().get_bool(setting).unwrap_or(false) {
            wanted.push(condition);
        }
    }
    // Advanced ▸ Avatar ▸ Character Tests ▸ Allow Select Avatar's check mark.
    if crate::edit_avatar::avatars_selectable(Some(&*settings)) {
        wanted.push(ALLOW_SELECT_AVATAR_ON);
    }
    // The World ▸ Property Lines check mark, from the in-world property-lines
    // setting (default on).
    if settings
        .store()
        .get_bool(crate::parcel_borders::SETTING_SHOW_PROPERTY_LINES)
        .unwrap_or(true)
    {
        wanted.push(PROPERTY_LINES_ON);
    }
    // The World ▸ Land Owners check mark, from the ground ownership tint's
    // setting (default off, as the reference's `ShowParcelOwners` is).
    if settings
        .store()
        .get_bool(crate::parcel_borders::SETTING_SHOW_PARCEL_OWNERS)
        .unwrap_or(false)
    {
        wanted.push(LAND_OWNERS_ON);
    }
    // The Advanced ▸ Collect Protocol Diagnostics check mark (default on).
    if settings
        .store()
        .get_bool(crate::notification_host::SETTING_COLLECT_DIAGNOSTICS)
        .unwrap_or(true)
    {
        wanted.push(COLLECT_DIAGNOSTICS_ON);
    }
    // The Build ▸ Link / Unlink enable gates, from the current selection.
    if crate::edit_link::can_link(&selection, &edit_tool, &objects) {
        wanted.push(CAN_LINK);
    }
    if crate::edit_link::can_unlink(&selection) {
        wanted.push(CAN_UNLINK);
    }
    // The Build ▸ Undo / Redo enable gates, from the current selection's
    // per-object permissions (the reference's `canUndo` / `canRedo`) — or, while
    // a land brush is picked, unconditionally: Undo then sends `UndoLand`, which
    // needs no selection at all (the reference's `gEditMenuHandler` swap).
    if crate::edit_undo::can_undo(&selection, &edit_tool)
        || crate::edit_undo::land_undo_is_active(&edit_tool, &land_tool)
    {
        wanted.push(CAN_UNDO);
    }
    if crate::edit_undo::can_redo(&selection, &edit_tool) {
        wanted.push(CAN_REDO);
    }
    if script_errors_open {
        wanted.push(SCRIPT_ERRORS_OPEN);
    }
    avatar_debug.conditions(&mut wanted);
    // The four RLVa window check marks.
    for (is_open, condition) in [
        (rlv_console_open, RLV_CONSOLE_OPEN),
        (rlv_behaviours_open, RLV_BEHAVIOURS_OPEN),
        (rlv_locks_open, RLV_LOCKS_OPEN),
        (rlv_strings_open, RLV_STRINGS_OPEN),
    ] {
        if is_open {
            wanted.push(condition);
        }
    }
    // Every RLVa toggle's check mark, walked off the settings roster itself —
    // so a toggle added there gets its tick with no second edit here, and none
    // can be gated on a key nothing sets.
    for flag in RLV_BOOL_SETTINGS {
        if rlv_flag(Some(&settings), flag.name) {
            wanted.push(flag.condition);
        }
    }
    // The Environment submenu's check marks: exactly one of the four presets or
    // the shared default holds — unless a script owns the local layer, when none
    // of the entries describes what is being rendered. The gallery has no
    // environment resource, so the submenu simply shows no check there.
    if let Some(environment) = &environment
        && environment.local().is_empty()
    {
        wanted.push(environment_condition(environment.fixed()));
    }
    if environment
        .as_deref()
        .is_some_and(crate::environment::EnvironmentState::cloud_scroll_paused)
    {
        wanted.push(CLOUDS_PAUSED);
    }
    // `@setenv=n` hands one object the sky, and the user's own menu has to stop
    // working while it holds it. No session means no restrictions, so the menu
    // is enabled — which is what the gallery and a logged-out viewer want.
    if rlv_session
        .as_deref()
        .is_none_or(|session| can_change_environment(session.state()))
    {
        wanted.push(CAN_CHANGE_ENVIRONMENT);
    }
    // No resource means no importer scheduled (a smaller host), and an entry
    // that cannot do anything is better enabled than greyed for a reason the
    // user cannot see — the press then says so.
    if bulk_import.is_none_or(|state| !state.is_running()) {
        wanted.push(BULK_IMPORT_IDLE);
    }
    for mut conditions in &mut bars {
        if conditions.0 != wanted {
            conditions.0.clone_from(&wanted);
        }
    }
}

/// The check-mark condition key for a pinned environment selection (or the shared
/// default) — one per Day Cycle / Legacy / Modern × time of day.
const fn environment_condition(
    fixed: Option<crate::environment::FixedEnvironment>,
) -> &'static str {
    use crate::environment::FixedEnvironment::{DayCycle, Legacy, Modern};
    use crate::sky_presets::FixedSky::{Midday, Midnight, Sunrise, Sunset};
    match fixed {
        None => ENV_SHARED_ACTIVE,
        Some(DayCycle(Sunrise)) => ENV_DAYCYCLE_SUNRISE_ACTIVE,
        Some(DayCycle(Midday)) => ENV_DAYCYCLE_MIDDAY_ACTIVE,
        Some(DayCycle(Sunset)) => ENV_DAYCYCLE_SUNSET_ACTIVE,
        Some(DayCycle(Midnight)) => ENV_DAYCYCLE_MIDNIGHT_ACTIVE,
        Some(Legacy(Sunrise)) => ENV_LEGACY_SUNRISE_ACTIVE,
        Some(Legacy(Midday)) => ENV_LEGACY_MIDDAY_ACTIVE,
        Some(Legacy(Sunset)) => ENV_LEGACY_SUNSET_ACTIVE,
        Some(Legacy(Midnight)) => ENV_LEGACY_MIDNIGHT_ACTIVE,
        Some(Modern(Sunrise)) => ENV_MODERN_SUNRISE_ACTIVE,
        Some(Modern(Midday)) => ENV_MODERN_MIDDAY_ACTIVE,
        Some(Modern(Sunset)) => ENV_MODERN_SUNSET_ACTIVE,
        Some(Modern(Midnight)) => ENV_MODERN_MIDNIGHT_ACTIVE,
    }
}

/// Route the top menu bar's picks to their live targets.
///
/// Only the actions with something to do today are handled; the rest (the
/// placeholder's `noop`, and any future entry whose handler is not written yet)
/// fall through harmlessly, which is exactly what lets a future task add an
/// entry to a `static` menu above and wire it here in one place.
///
/// The avatar debugging entries are [`handle_avatar_debug_menu_actions`]'s.
fn handle_top_menu_actions(
    mut actions: MessageReader<UiAction>,
    floaters: Query<(Entity, &crate::floater::Floater)>,
    agent_parcel: Res<sl_client_bevy::SlAgentParcel>,
    state: TopMenuState,
    out: TopMenuOut,
    mut sit: TopMenuSit,
) {
    use crate::environment::FixedEnvironment;
    use crate::sky_presets::FixedSky;
    let TopMenuState {
        mut environment,
        mut settings,
        mut presence,
        mut panels,
    } = state;
    let TopMenuOut {
        mut about_land,
        mut about_region,
        mut people_tabs,
        mut notify,
        mut quit,
        mut bulk_import,
        mut flycam,
        mut web_browser,
        mut buy_currency,
        mut buy_land,
    } = out;
    // Whether picking the environment already pinned reverts to the shared one
    // (`EnvironmentRepeatedTogglesShared`). Read once, before the loop, because
    // it is the same answer for every action in the batch.
    let toggles_shared = crate::environment::repeated_toggles_shared(Some(&settings));
    // The World ▸ Environment picks share one shape: pin a fixed environment (or
    // restore the shared environment) on the environment state.
    let set_fixed = |environment: &mut Option<ResMut<crate::environment::EnvironmentState>>,
                     fixed: Option<FixedEnvironment>| {
        if let Some(environment) = environment {
            // Picking what is already pinned un-pins it, so each entry — and the
            // shortcut on it — is a toggle rather than a one-way switch. Off by
            // default, as in the reference: a menu that does the opposite of
            // what it says when clicked twice has to be asked for.
            let fixed = if toggles_shared && fixed.is_some() && environment.fixed() == fixed {
                None
            } else {
                fixed
            };
            environment.set_fixed(fixed);
        }
    };
    for action in actions.read() {
        if action.element != TOP_MENU_ELEMENT {
            continue;
        }
        // The Comm ▸ Online Status picks all share one handler (they toggle a
        // mode and raise its notification); it reports whether it claimed the
        // action, so the ordinary dispatch below stays untouched.
        if let Some(presence) = presence.as_deref_mut()
            && crate::presence::toggle_presence_mode(
                action.action,
                presence,
                &mut settings,
                &mut notify,
            )
        {
            continue;
        }
        // The three auto-reject picks on the same submenu — pure settings, so
        // they need no session state at all.
        if crate::auto_reject::toggle_reject_mode(action.action, &mut settings, &mut notify) {
            continue;
        }
        match action.action {
            // Avatar ▸ Movement: the self pie's Sit Down / Stand Up, through
            // the same helpers so the tracked ground sit follows either way.
            "sit-ground" => sit_down(&mut sit.ground_sit, &mut sit.commands, &sit.rlv),
            "stand" => stand_up(&mut sit.ground_sit, &mut sit.commands, &sit.rlv),
            "face-nearest-avatar" => {
                sit.turns
                    .write(crate::avatar_align::AlignAvatar::FaceNearest);
            }
            // The Compass: closed in whichever form is open, else opened in
            // the one last used (`Avatar.AlignToggle`).
            "toggle-avatar-align" => {
                use crate::avatar_align::compass::CompassForm;
                let open = [CompassForm::Full, CompassForm::Mini]
                    .into_iter()
                    .find(|form| {
                        crate::floater::floater_panel(&floaters, form.floater_id())
                            .and_then(|panel| panels.get(panel).ok())
                            .is_some_and(|shown| shown.0)
                    });
                let form = open.unwrap_or_else(|| CompassForm::chosen(&settings));
                toggle_floater(&floaters, &mut panels, form.floater_id());
            }
            // Avatar ▸ Avatar Health: stop the own avatar's animations, the
            // second entry also revoking the animation permissions.
            "stop-animations" | "stop-animations-revoke" => {
                sit.stop_animations.write(StopOwnAnimations {
                    revoke: action.action == "stop-animations-revoke",
                });
            }
            // World ▸ Resync Animations: restart every animation in view.
            "resync-animations" => {
                sit.resync_animations.write(ResyncAnimations);
            }
            "quit" => {
                // Route through a graceful logout, not an abrupt `AppExit`, so
                // the grid session closes cleanly (see `handle_quit_requests`).
                quit.write(crate::session::QuitRequested);
            }
            "toggle-preferences" => {
                toggle_floater(
                    &floaters,
                    &mut panels,
                    crate::preferences::PREFERENCES_FLOATER_ID,
                );
            }
            "toggle-debug-settings" => {
                toggle_floater(
                    &floaters,
                    &mut panels,
                    crate::debug_settings::DEBUG_SETTINGS_FLOATER_ID,
                );
            }
            "toggle-about" => {
                toggle_floater(
                    &floaters,
                    &mut panels,
                    crate::about_floater::ABOUT_FLOATER_ID,
                );
            }
            "toggle-inventory" => {
                toggle_floater(
                    &floaters,
                    &mut panels,
                    crate::inventory::INVENTORY_FLOATER_ID,
                );
            }
            "toggle-conversations" => {
                toggle_floater(
                    &floaters,
                    &mut panels,
                    crate::conversations::CONVERSATIONS_FLOATER_ID,
                );
            }
            "open-friends-list" | "open-groups-list" | "open-block-list" => {
                let sub_tab = match action.action {
                    "open-friends-list" => crate::people::PeopleSubTab::Friends,
                    "open-groups-list" => crate::people::PeopleSubTab::Groups,
                    _blocked => crate::people::PeopleSubTab::Blocked,
                };
                crate::floater::show_floater(
                    &floaters,
                    &mut panels,
                    crate::conversations::CONVERSATIONS_FLOATER_ID,
                );
                people_tabs.write(crate::people::OpenPeopleSubTab(sub_tab));
            }
            "open-web-browser" => {
                web_browser.write(crate::intents::OpenWebBrowser::new_window(None));
            }
            "buy-currency" => {
                buy_currency.write(crate::intents::OpenBuyCurrency::default());
            }
            "buy-land" => {
                buy_land.write(crate::intents::OpenBuyLand {
                    parcel: crate::intents::BuyLandParcel::AgentParcel,
                    for_group: false,
                });
            }
            "toggle-wearable-favorites" => {
                toggle_floater(
                    &floaters,
                    &mut panels,
                    crate::favorites_floater::FAVORITES_FLOATER_ID,
                );
            }
            "toggle-money-tracker" => {
                toggle_floater(
                    &floaters,
                    &mut panels,
                    crate::money_tracker::MONEY_TRACKER_FLOATER_ID,
                );
            }
            "toggle-gestures" => {
                toggle_floater(
                    &floaters,
                    &mut panels,
                    crate::gestures::floater::GESTURES_FLOATER_ID,
                );
            }
            "toggle-minimap" => {
                toggle_floater(&floaters, &mut panels, crate::minimap::MINIMAP_FLOATER_ID);
            }
            "toggle-radar" => {
                toggle_floater(&floaters, &mut panels, crate::radar::RADAR_FLOATER_ID);
            }
            "toggle-world-map" => {
                toggle_floater(
                    &floaters,
                    &mut panels,
                    crate::world_map::WORLD_MAP_FLOATER_ID,
                );
            }
            "toggle-property-lines" => {
                let name = crate::parcel_borders::SETTING_SHOW_PROPERTY_LINES;
                let current = settings.store().get_bool(name).unwrap_or(true);
                settings.set(
                    sl_settings::Scope::Global,
                    name,
                    sl_settings::SettingValue::Bool(!current),
                );
            }
            // `ToggleControl AllowSelectAvatar`: a session-only switch.
            "toggle-allow-select-avatar" => {
                let name = crate::world_api::avatar_pose_override::SETTING_ALLOW_SELECT_AVATAR;
                let current = crate::edit_avatar::avatars_selectable(Some(&*settings));
                settings.set(
                    sl_settings::Scope::Global,
                    name,
                    sl_settings::SettingValue::Bool(!current),
                );
            }
            "toggle-land-owners" => {
                let name = crate::parcel_borders::SETTING_SHOW_PARCEL_OWNERS;
                let current = settings.store().get_bool(name).unwrap_or(false);
                settings.set(
                    sl_settings::Scope::Global,
                    name,
                    sl_settings::SettingValue::Bool(!current),
                );
            }
            "toggle-collect-diagnostics" => {
                let name = crate::notification_host::SETTING_COLLECT_DIAGNOSTICS;
                let current = settings.store().get_bool(name).unwrap_or(true);
                settings.set(
                    sl_settings::Scope::Global,
                    name,
                    sl_settings::SettingValue::Bool(!current),
                );
            }
            "toggle-search" => {
                toggle_floater(&floaters, &mut panels, crate::search::SEARCH_FLOATER_ID);
            }
            "toggle-build-tools" => {
                // RLV's `canBuild` keeps the tools from opening, never from
                // closing (`LLToolMgr::canEdit`, `Build.Enabled`).
                let open = crate::floater::floater_panel(
                    &floaters,
                    crate::edit_tool::BUILD_TOOLS_FLOATER_ID,
                )
                .and_then(|panel| panels.get(panel).ok())
                .is_some_and(|shown| shown.0);
                if !open && !sit.rlv.allows(|rlv| rlv.can_build()) {
                    info!("build tools: RLV forbids building");
                    continue;
                }
                toggle_floater(
                    &floaters,
                    &mut panels,
                    crate::edit_tool::BUILD_TOOLS_FLOATER_ID,
                );
            }
            "toggle-friends-only" => {
                let name = crate::derender::SETTING_FRIENDS_ONLY;
                let current = settings.store().get_bool(name).unwrap_or(false);
                settings.set_account(name, sl_settings::SettingValue::Bool(!current));
                settings.save_async();
            }
            "toggle-animation-explorer" => {
                toggle_floater(
                    &floaters,
                    &mut panels,
                    crate::animation_explorer::ANIMATION_EXPLORER_FLOATER_ID,
                );
            }
            "toggle-asset-blacklist" => {
                toggle_floater(
                    &floaters,
                    &mut panels,
                    crate::asset_blacklist::BLACKLIST_FLOATER_ID,
                );
            }
            "toggle-phototools" => {
                toggle_floater(
                    &floaters,
                    &mut panels,
                    crate::phototools::PHOTOTOOLS_FLOATER_ID,
                );
            }
            "toggle-360-snapshot" => {
                toggle_floater(&floaters, &mut panels, crate::panorama::PANORAMA_FLOATER_ID);
            }
            // Enter or leave the flycam. Asked for as a request rather than
            // written on `CameraMode` here, because the switch is more than the
            // mode: `switch_camera_mode` seeds the rig's aim entering and
            // resnaps the smoothing leaving, so the pose is continuous one way
            // and does not glide through the scene the other.
            "toggle-flycam" => {
                flycam.write(crate::world_api::ToggleFlycam);
            }
            "toggle-avatar-render-settings" => {
                toggle_floater(
                    &floaters,
                    &mut panels,
                    crate::avatar_render_floater::RENDER_SETTINGS_FLOATER_ID,
                );
            }
            "toggle-experiences" => {
                toggle_floater(
                    &floaters,
                    &mut panels,
                    crate::experiences_floater::EXPERIENCES_FLOATER_ID,
                );
            }
            "about-land" | "place-profile" => {
                if let Some(current) = agent_parcel.current.as_ref() {
                    about_land.write(crate::about_land::OpenAboutLand {
                        subject: crate::about_land::AboutLandSubject::CurrentParcel(
                            current.local_id,
                        ),
                        read_only: action.action == "place-profile",
                    });
                }
            }
            "about-region" => {
                about_region.write(crate::about_region::OpenAboutRegion);
            }
            "env-daycycle-sunrise" => {
                set_fixed(
                    &mut environment,
                    Some(FixedEnvironment::DayCycle(FixedSky::Sunrise)),
                );
            }
            "env-daycycle-midday" => {
                set_fixed(
                    &mut environment,
                    Some(FixedEnvironment::DayCycle(FixedSky::Midday)),
                );
            }
            "env-daycycle-sunset" => {
                set_fixed(
                    &mut environment,
                    Some(FixedEnvironment::DayCycle(FixedSky::Sunset)),
                );
            }
            "env-daycycle-midnight" => {
                set_fixed(
                    &mut environment,
                    Some(FixedEnvironment::DayCycle(FixedSky::Midnight)),
                );
            }
            "env-legacy-sunrise" => {
                set_fixed(
                    &mut environment,
                    Some(FixedEnvironment::Legacy(FixedSky::Sunrise)),
                );
            }
            "env-legacy-midday" => {
                set_fixed(
                    &mut environment,
                    Some(FixedEnvironment::Legacy(FixedSky::Midday)),
                );
            }
            "env-legacy-sunset" => {
                set_fixed(
                    &mut environment,
                    Some(FixedEnvironment::Legacy(FixedSky::Sunset)),
                );
            }
            "env-legacy-midnight" => {
                set_fixed(
                    &mut environment,
                    Some(FixedEnvironment::Legacy(FixedSky::Midnight)),
                );
            }
            "env-modern-sunrise" => {
                set_fixed(
                    &mut environment,
                    Some(FixedEnvironment::Modern(FixedSky::Sunrise)),
                );
            }
            "env-modern-midday" => {
                set_fixed(
                    &mut environment,
                    Some(FixedEnvironment::Modern(FixedSky::Midday)),
                );
            }
            "env-modern-sunset" => {
                set_fixed(
                    &mut environment,
                    Some(FixedEnvironment::Modern(FixedSky::Sunset)),
                );
            }
            "env-modern-midnight" => {
                set_fixed(
                    &mut environment,
                    Some(FixedEnvironment::Modern(FixedSky::Midnight)),
                );
            }
            "env-shared" => set_fixed(&mut environment, None),
            "env-pause-clouds" => {
                if let Some(environment) = environment.as_mut() {
                    let paused = environment.cloud_scroll_paused();
                    environment.set_cloud_scroll_paused(!paused);
                }
            }
            "toggle-personal-lighting" => {
                toggle_floater(
                    &floaters,
                    &mut panels,
                    crate::personal_lighting::PERSONAL_LIGHTING_FLOATER_ID,
                );
            }
            "toggle-my-environments" => {
                toggle_floater(
                    &floaters,
                    &mut panels,
                    crate::my_environments::MY_ENVIRONMENTS_FLOATER_ID,
                );
            }
            // World > Environment > Bulk Import. The kind is the entry, because
            // a legacy preset file carries no type tag — which folder it came
            // out of is the only thing that says what it is.
            "bulk-import-days" => {
                bulk_import.write(start_bulk_import(sl_client_bevy::SettingsKind::DayCycle));
            }
            "bulk-import-skies" => {
                bulk_import.write(start_bulk_import(sl_client_bevy::SettingsKind::Sky));
            }
            "bulk-import-water" => {
                bulk_import.write(start_bulk_import(sl_client_bevy::SettingsKind::Water));
            }
            "toggle-script-errors" => {
                toggle_floater(
                    &floaters,
                    &mut panels,
                    crate::script_errors::SCRIPT_ERRORS_FLOATER_ID,
                );
            }
            "toggle-rlv-console" => {
                toggle_floater(
                    &floaters,
                    &mut panels,
                    crate::rlv_console::CONSOLE_FLOATER_ID,
                );
            }
            "toggle-rlv-behaviours" => {
                toggle_floater(
                    &floaters,
                    &mut panels,
                    crate::rlv_behaviours::BEHAVIOURS_FLOATER_ID,
                );
            }
            "toggle-rlv-locks" => {
                toggle_floater(&floaters, &mut panels, crate::rlv_locks::LOCKS_FLOATER_ID);
            }
            "toggle-rlv-strings" => {
                toggle_floater(
                    &floaters,
                    &mut panels,
                    crate::rlv_strings::STRINGS_FLOATER_ID,
                );
            }
            // Every RLVa toggle: the action *is* the setting name, so the arm
            // is a roster lookup rather than twenty arms that could each name a
            // setting the roster does not have. An action that is not a known
            // RLV setting falls through to the catch-all below, exactly as any
            // other unhandled action does.
            action if is_rlv_setting(action) => {
                let current = rlv_flag(Some(&settings), action);
                settings.set(
                    sl_settings::Scope::Global,
                    action,
                    sl_settings::SettingValue::Bool(!current),
                );
            }
            _ => {}
        }
    }
}

/// Whether `action` names a boolean RLV setting — the guard that turns the
/// RLVa toggles into one dispatch arm. See [`rlv_toggle`].
fn is_rlv_setting(action: &str) -> bool {
    RLV_BOOL_SETTINGS.iter().any(|flag| flag.name == action)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use sl_viewer_inventory::detach_attachments::DETACH_POINTS;
    use sl_viewer_ui_widgets::menu::action_paths;
    use sl_viewer_ui_widgets::menu_accel::{Accelerator, accelerators};

    use super::{CAN_CHANGE_ENVIRONMENT, TOP_MENU_BAR};
    use crate::menu::{MenuCommand, MenuDef, MenuItemDef};

    /// Every command entry in the bar, submenus included, in walk order.
    fn commands() -> Vec<MenuCommand> {
        /// Walk one menu, appending its commands and descending into its static
        /// submenus.
        fn walk(menu: &MenuDef, found: &mut Vec<MenuCommand>) {
            for item in menu.items {
                match *item {
                    MenuItemDef::Command(command) => found.push(command),
                    MenuItemDef::Submenu(sub) | MenuItemDef::SubmenuWhen(sub, _) => {
                        walk(sub, found);
                    }
                    MenuItemDef::DynamicSubmenu { .. } | MenuItemDef::Separator => {}
                }
            }
        }
        let mut found = Vec::new();
        for menu in TOP_MENU_BAR.menus {
            walk(menu, &mut found);
        }
        found
    }

    /// `@setenv=n` hands one object the sky, and the user's own menu has to stop
    /// working while it holds it — so **every** World ▸ Environment entry is
    /// gated on it, the return to the shared environment included. An entry
    /// added to that submenu without the gate would be the one way a user could
    /// still take the sky back from a script.
    #[test]
    fn every_environment_entry_is_gated_on_the_setenv_restriction() {
        let environment: Vec<MenuCommand> = commands()
            .into_iter()
            .filter(|command| command.action.starts_with("env-"))
            .collect();
        assert_eq!(
            environment.len(),
            14,
            "three groups of four times of day, the shared default and Pause Clouds"
        );
        for command in environment {
            assert_eq!(
                command.enabled_when,
                Some(CAN_CHANGE_ENVIRONMENT),
                "{} is not gated",
                command.action
            );
        }
    }

    /// The whole bar's action table: every command, in walk order, under the
    /// `>`-joined path of menu label **keys** that reaches it.
    fn table() -> Vec<(String, &'static str)> {
        let mut walked = Vec::new();
        for menu in TOP_MENU_BAR.menus {
            walked.extend(action_paths(menu));
        }
        walked
    }

    /// **The live bar's action table, pinned** — the line-menu counterpart of
    /// the pies' committed compass-address tables
    /// ([[viewer-world-pie-target-tests]]).
    ///
    /// A pull-down is operated by path and order rather than by direction, so
    /// what moves under a user here is *which menu an entry hangs under* and
    /// *where in the list it falls* — the same muscle memory, spelt in a
    /// different geometry. Reordering entries or moving one between menus is
    /// exactly as free, and as invisible in review, as re-slotting a pie was
    /// before its table existed. So: a moved entry must show up as a
    /// deliberate edit to this list, in the same commit, where a reviewer sees
    /// it — never as a side effect of tidying a `static`.
    ///
    /// Adding an entry is a one-line addition here; that is the point, not an
    /// inconvenience.
    #[test]
    fn the_menu_bar_action_table_is_pinned() {
        let mut expected: Vec<(String, &'static str)> = vec![
            ("menu-bar-avatar".to_owned(), "buy-currency"),
            ("menu-bar-avatar".to_owned(), "toggle-preferences"),
            ("menu-bar-avatar".to_owned(), "toggle-inventory"),
            ("menu-bar-avatar".to_owned(), "now-wearing"),
            ("menu-bar-avatar".to_owned(), "outfits"),
        ];
        // Take Off: each submenu's attachment points, by wire id.
        let take_off: [(&str, &[usize]); 8] = [
            ("menu-bar-detach-hud", &[31, 32, 33, 34, 35, 36, 37, 38]),
            (
                "menu-bar-detach > menu-bar-detach-right-arm",
                &[4, 18, 19, 6],
            ),
            (
                "menu-bar-detach > menu-bar-detach-head",
                &[14, 16, 2, 15, 13, 17, 11, 12],
            ),
            (
                "menu-bar-detach > menu-bar-detach-left-arm",
                &[3, 20, 21, 5],
            ),
            (
                "menu-bar-detach > menu-bar-detach-left-leg",
                &[25, 26, 27, 7],
            ),
            (
                "menu-bar-detach > menu-bar-detach-torso",
                &[40, 30, 1, 29, 39, 28, 10, 9],
            ),
            (
                "menu-bar-detach > menu-bar-detach-right-leg",
                &[22, 23, 24, 8],
            ),
            (
                "menu-bar-detach > menu-bar-detach-enhanced-skeleton",
                &[41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55],
            ),
        ];
        for (submenu, points) in take_off {
            expected.extend(points.iter().filter_map(|point| {
                let action = DETACH_POINTS.get(point.checked_sub(1)?)?;
                Some((
                    format!("menu-bar-avatar > menu-bar-take-off > {submenu}"),
                    *action,
                ))
            }));
        }
        expected.extend([
            (
                "menu-bar-avatar > menu-bar-take-off".to_owned(),
                "detach-all",
            ),
            ("menu-bar-avatar".to_owned(), "toggle-wearable-favorites"),
            ("menu-bar-avatar".to_owned(), "toggle-experiences"),
            (
                "menu-bar-avatar > menu-bar-movement".to_owned(),
                "sit-ground",
            ),
            ("menu-bar-avatar > menu-bar-movement".to_owned(), "stand"),
            (
                "menu-bar-avatar > menu-bar-movement".to_owned(),
                "face-nearest-avatar",
            ),
            (
                "menu-bar-avatar > menu-bar-movement".to_owned(),
                "toggle-avatar-align",
            ),
            (
                "menu-bar-avatar > menu-bar-avatar-health".to_owned(),
                "stop-animations",
            ),
            (
                "menu-bar-avatar > menu-bar-avatar-health".to_owned(),
                "stop-animations-revoke",
            ),
            (
                "menu-bar-avatar > menu-bar-avatar-health".to_owned(),
                "undeform-avatar",
            ),
            (
                "menu-bar-avatar > menu-bar-avatar-health".to_owned(),
                "reset-skeleton",
            ),
            (
                "menu-bar-avatar > menu-bar-avatar-health".to_owned(),
                "reset-skeleton-animations",
            ),
            (
                "menu-bar-avatar > menu-bar-avatar-health".to_owned(),
                "rebake-own-avatar",
            ),
            (
                "menu-bar-avatar > menu-bar-avatar-health".to_owned(),
                "refresh-attachments",
            ),
            ("menu-bar-avatar".to_owned(), "toggle-money-tracker"),
            ("menu-bar-avatar".to_owned(), "quit"),
            ("menu-bar-comm".to_owned(), "toggle-conversations"),
            (
                "menu-bar-comm > menu-bar-online-status".to_owned(),
                "presence-away",
            ),
            (
                "menu-bar-comm > menu-bar-online-status".to_owned(),
                "presence-do-not-disturb",
            ),
            (
                "menu-bar-comm > menu-bar-online-status".to_owned(),
                "presence-autorespond",
            ),
            (
                "menu-bar-comm > menu-bar-online-status".to_owned(),
                "presence-autorespond-non-friends",
            ),
            (
                "menu-bar-comm > menu-bar-online-status".to_owned(),
                "reject-teleport-offers",
            ),
            (
                "menu-bar-comm > menu-bar-online-status".to_owned(),
                "reject-group-invites",
            ),
            (
                "menu-bar-comm > menu-bar-online-status".to_owned(),
                "reject-friendship-requests",
            ),
            ("menu-bar-comm".to_owned(), "open-friends-list"),
            ("menu-bar-comm".to_owned(), "open-groups-list"),
            ("menu-bar-comm".to_owned(), "open-block-list"),
            ("menu-bar-comm".to_owned(), "toggle-gestures"),
            ("menu-bar-world".to_owned(), "resync-animations"),
            ("menu-bar-world".to_owned(), "teleport-history"),
            ("menu-bar-world".to_owned(), "toggle-places"),
            ("menu-bar-world".to_owned(), "toggle-minimap"),
            ("menu-bar-world".to_owned(), "toggle-radar"),
            ("menu-bar-world".to_owned(), "toggle-world-map"),
            ("menu-bar-world".to_owned(), "toggle-property-lines"),
            ("menu-bar-world".to_owned(), "toggle-land-owners"),
            ("menu-bar-world".to_owned(), "landmark-here"),
            ("menu-bar-world".to_owned(), "set-home"),
            ("menu-bar-world".to_owned(), "teleport-home"),
            ("menu-bar-world".to_owned(), "about-land"),
            ("menu-bar-world".to_owned(), "place-profile"),
            ("menu-bar-world".to_owned(), "about-region"),
            ("menu-bar-world".to_owned(), "buy-land"),
            ("menu-bar-world".to_owned(), "toggle-animation-explorer"),
            ("menu-bar-world".to_owned(), "toggle-asset-blacklist"),
            ("menu-bar-world".to_owned(), "toggle-avatar-render-settings"),
            ("menu-bar-world".to_owned(), "toggle-friends-only"),
            (
                "menu-bar-world > menu-bar-environment > menu-bar-day-cycle".to_owned(),
                "env-daycycle-sunrise",
            ),
            (
                "menu-bar-world > menu-bar-environment > menu-bar-day-cycle".to_owned(),
                "env-daycycle-midday",
            ),
            (
                "menu-bar-world > menu-bar-environment > menu-bar-day-cycle".to_owned(),
                "env-daycycle-sunset",
            ),
            (
                "menu-bar-world > menu-bar-environment > menu-bar-day-cycle".to_owned(),
                "env-daycycle-midnight",
            ),
            (
                "menu-bar-world > menu-bar-environment > menu-bar-legacy".to_owned(),
                "env-legacy-sunrise",
            ),
            (
                "menu-bar-world > menu-bar-environment > menu-bar-legacy".to_owned(),
                "env-legacy-midday",
            ),
            (
                "menu-bar-world > menu-bar-environment > menu-bar-legacy".to_owned(),
                "env-legacy-sunset",
            ),
            (
                "menu-bar-world > menu-bar-environment > menu-bar-legacy".to_owned(),
                "env-legacy-midnight",
            ),
            (
                "menu-bar-world > menu-bar-environment > menu-bar-modern".to_owned(),
                "env-modern-sunrise",
            ),
            (
                "menu-bar-world > menu-bar-environment > menu-bar-modern".to_owned(),
                "env-modern-midday",
            ),
            (
                "menu-bar-world > menu-bar-environment > menu-bar-modern".to_owned(),
                "env-modern-sunset",
            ),
            (
                "menu-bar-world > menu-bar-environment > menu-bar-modern".to_owned(),
                "env-modern-midnight",
            ),
            (
                "menu-bar-world > menu-bar-environment".to_owned(),
                "env-shared",
            ),
            (
                "menu-bar-world > menu-bar-environment".to_owned(),
                "toggle-personal-lighting",
            ),
            (
                "menu-bar-world > menu-bar-environment".to_owned(),
                "env-pause-clouds",
            ),
            (
                "menu-bar-world > menu-bar-environment".to_owned(),
                "toggle-my-environments",
            ),
            (
                "menu-bar-world > menu-bar-environment > menu-bar-bulk-import".to_owned(),
                "bulk-import-days",
            ),
            (
                "menu-bar-world > menu-bar-environment > menu-bar-bulk-import".to_owned(),
                "bulk-import-skies",
            ),
            (
                "menu-bar-world > menu-bar-environment > menu-bar-bulk-import".to_owned(),
                "bulk-import-water",
            ),
            (
                "menu-bar-world > menu-bar-photo-and-video".to_owned(),
                "toggle-phototools",
            ),
            (
                "menu-bar-world > menu-bar-photo-and-video".to_owned(),
                "toggle-360-snapshot",
            ),
            ("menu-bar-build".to_owned(), "toggle-build-tools"),
            ("menu-bar-build".to_owned(), "undo-objects"),
            ("menu-bar-build".to_owned(), "redo-objects"),
            ("menu-bar-build".to_owned(), "link-objects"),
            ("menu-bar-build".to_owned(), "unlink-objects"),
            ("menu-bar-content".to_owned(), "toggle-search"),
            ("menu-bar-content".to_owned(), "open-web-browser"),
            // The RLVa menu. Its toggle entries carry the *setting name* as
            // their action, which is what lets one dispatch arm serve all of
            // them (`is_rlv_setting`) — so the pinned names here are the
            // `RlvSettingNames` roster, not `toggle-*` verbs.
            ("menu-bar-rlva".to_owned(), "RestrainedLove"),
            (
                "menu-bar-rlva > menu-bar-debug".to_owned(),
                "RestrainedLoveDebug",
            ),
            (
                "menu-bar-rlva > menu-bar-debug".to_owned(),
                "RLVaDebugHideUnsetDuplicate",
            ),
            (
                "menu-bar-rlva > menu-bar-debug".to_owned(),
                "RLVaShowAssertionFailures",
            ),
            (
                "menu-bar-rlva > menu-bar-debug".to_owned(),
                "RLVaHideLockedLayers",
            ),
            (
                "menu-bar-rlva > menu-bar-debug".to_owned(),
                "RLVaHideLockedAttachments",
            ),
            (
                "menu-bar-rlva > menu-bar-debug".to_owned(),
                "RLVaHideLockedInventory",
            ),
            (
                "menu-bar-rlva > menu-bar-debug".to_owned(),
                "RLVaEnableLegacyNaming",
            ),
            (
                "menu-bar-rlva > menu-bar-debug".to_owned(),
                "RLVaEnableSharedWear",
            ),
            (
                "menu-bar-rlva > menu-bar-debug".to_owned(),
                "RLVaSharedInvAutoRename",
            ),
            (
                "menu-bar-rlva > menu-bar-debug".to_owned(),
                "toggle-rlv-locks",
            ),
            ("menu-bar-rlva".to_owned(), "RestrainedLoveCanOOC"),
            ("menu-bar-rlva".to_owned(), "RestrainedLoveShowEllipsis"),
            ("menu-bar-rlva".to_owned(), "RLVaShowRedirectChatTyping"),
            ("menu-bar-rlva".to_owned(), "RLVaSplitRedirectChat"),
            ("menu-bar-rlva".to_owned(), "RLVaEnableTemporaryAttachments"),
            ("menu-bar-rlva".to_owned(), "RestrainedLoveForbidGiveToRLV"),
            ("menu-bar-rlva".to_owned(), "RLVaWearReplaceUnlocked"),
            ("menu-bar-rlva".to_owned(), "toggle-rlv-console"),
            ("menu-bar-rlva".to_owned(), "toggle-rlv-behaviours"),
            ("menu-bar-rlva".to_owned(), "toggle-rlv-strings"),
            ("menu-bar-help".to_owned(), "toggle-about"),
            (
                "menu-bar-advanced > menu-bar-avatar-debug > menu-bar-grab-baked".to_owned(),
                "grab-baked-iris",
            ),
            (
                "menu-bar-advanced > menu-bar-avatar-debug > menu-bar-grab-baked".to_owned(),
                "grab-baked-head",
            ),
            (
                "menu-bar-advanced > menu-bar-avatar-debug > menu-bar-grab-baked".to_owned(),
                "grab-baked-upper",
            ),
            (
                "menu-bar-advanced > menu-bar-avatar-debug > menu-bar-grab-baked".to_owned(),
                "grab-baked-lower",
            ),
            (
                "menu-bar-advanced > menu-bar-avatar-debug > menu-bar-grab-baked".to_owned(),
                "grab-baked-skirt",
            ),
            (
                "menu-bar-advanced > menu-bar-avatar-debug > menu-bar-character-tests".to_owned(),
                "appearance-to-xml",
            ),
            (
                "menu-bar-advanced > menu-bar-avatar-debug > menu-bar-character-tests".to_owned(),
                "toggle-character-geometry",
            ),
            (
                "menu-bar-advanced > menu-bar-avatar-debug > menu-bar-character-tests".to_owned(),
                "test-male",
            ),
            (
                "menu-bar-advanced > menu-bar-avatar-debug > menu-bar-character-tests".to_owned(),
                "test-female",
            ),
            (
                "menu-bar-advanced > menu-bar-avatar-debug > menu-bar-character-tests".to_owned(),
                "toggle-allow-select-avatar",
            ),
            (
                "menu-bar-advanced > menu-bar-avatar-debug > menu-bar-animation-speed".to_owned(),
                "animations-faster",
            ),
            (
                "menu-bar-advanced > menu-bar-avatar-debug > menu-bar-animation-speed".to_owned(),
                "animations-slower",
            ),
            (
                "menu-bar-advanced > menu-bar-avatar-debug > menu-bar-animation-speed".to_owned(),
                "animations-reset-speed",
            ),
            (
                "menu-bar-advanced > menu-bar-avatar-debug > menu-bar-animation-speed".to_owned(),
                "toggle-slow-motion",
            ),
            (
                "menu-bar-advanced > menu-bar-avatar-debug".to_owned(),
                "force-params-default",
            ),
            (
                "menu-bar-advanced > menu-bar-avatar-debug".to_owned(),
                "toggle-animation-info",
            ),
            (
                "menu-bar-advanced > menu-bar-avatar-debug".to_owned(),
                "debug-avatar-textures",
            ),
            (
                "menu-bar-advanced > menu-bar-avatar-debug".to_owned(),
                "dump-local-textures",
            ),
            (
                "menu-bar-advanced > menu-bar-shortcuts".to_owned(),
                "toggle-flycam",
            ),
            ("menu-bar-advanced".to_owned(), "toggle-script-errors"),
            ("menu-bar-advanced".to_owned(), "toggle-debug-settings"),
            ("menu-bar-advanced".to_owned(), "toggle-collect-diagnostics"),
        ]);
        assert_eq!(
            table(),
            expected,
            "a menu-bar entry moved — if intended, bless it by editing this table"
        );
    }

    /// **No action string appears twice in the whole bar.**
    ///
    /// Stricter than the widget fixture's per-menu check, because the live
    /// dispatch is stricter: [`handle_top_menu_actions`] matches on the action
    /// name alone, with no idea which menu the pick came from, so two entries
    /// sharing a name are one entry with two labels — and menu search
    /// ([`crate::menu_search`]) would offer both.
    #[test]
    fn no_two_entries_in_the_bar_share_an_action() {
        let mut actions: Vec<&str> = table().into_iter().map(|(_path, action)| action).collect();
        let count = actions.len();
        actions.sort_unstable();
        actions.dedup();
        assert_eq!(
            actions.len(),
            count,
            "two menu-bar entries declare the same action string"
        );
    }

    /// **Every accelerator the bar draws is one the keyboard can dispatch, and
    /// no two entries claim the same chord** — but for Sit Down and Stand Up,
    /// which the reference gives one chord on purpose and draws one at a time.
    ///
    /// The accelerator labels are live since `viewer-menu-accelerators-inert`:
    /// [`sl_viewer_ui_widgets::menu_accel`] parses the drawn string and routes
    /// the chord to the entry it is drawn against. A label it cannot parse is
    /// therefore back to the bug that task fixed — a shortcut promised and not
    /// delivered — and two entries claiming one chord would fire both at once.
    /// Both are silent in the running viewer and loud here.
    #[test]
    fn every_drawn_accelerator_is_a_chord_the_keyboard_dispatches() {
        let drawn: Vec<(&'static str, &'static str)> = TOP_MENU_BAR
            .menus
            .iter()
            .flat_map(|menu| accelerators(menu))
            .collect();
        let unparsed: Vec<(&str, &str)> = drawn
            .iter()
            .filter(|(label, _action)| Accelerator::parse(label).is_none())
            .copied()
            .collect();
        assert!(
            unparsed.is_empty(),
            "these drawn accelerators do not parse, so the keyboard cannot dispatch \
             them and the label promises nothing: {unparsed:?}"
        );
        // The one pair that shares a chord: never drawn together (each is
        // `visible_when` one of two conditions exactly one of which holds), so
        // the dispatcher only ever sees one of them.
        let toggle_pair = ["sit-ground", "stand"];
        let mut seen: Vec<(Accelerator, &'static str)> = Vec::new();
        for (label, action) in drawn {
            let Some(chord) = Accelerator::parse(label) else {
                continue;
            };
            assert!(
                !seen.iter().any(|(other, earlier)| *other == chord
                    && !(toggle_pair.contains(earlier) && toggle_pair.contains(&action))),
                "two menu-bar entries claim {label}; {action} is the second"
            );
            seen.push((chord, action));
        }
        assert_eq!(
            seen.into_iter()
                .map(|(_chord, action)| action)
                .collect::<Vec<_>>(),
            vec![
                "toggle-preferences",
                "toggle-inventory",
                // Avatar ▸ Movement ▸ Sit Down / Stand Up, both on the
                // reference's `alt|shift|S`, one drawn at a time.
                "sit-ground",
                "stand",
                // Avatar ▸ Avatar Health ▸ Stop Avatar Animations, on the
                // reference's `alt|shift|A`.
                "stop-animations",
                // Force Appearance Update (Rebake) and Refresh Attachments, on
                // the reference's `control|alt|R` and `alt|shift|R`.
                "rebake-own-avatar",
                "refresh-attachments",
                "quit",
                "toggle-conversations",
                // Comm ▸ Gestures, on the reference's `control|G`.
                "toggle-gestures",
                // World ▸ Resync Animations, on the reference's `control|S`.
                "resync-animations",
                // World ▸ Teleport History, on the reference's `alt|H`.
                "teleport-history",
                "toggle-world-map",
                // World ▸ Teleport Home, on the reference's `control|shift|H`.
                "teleport-home",
                // World ▸ Photo and Video ▸ Phototools, on the reference's own
                // `alt|P`.
                "toggle-phototools",
                "toggle-build-tools",
                crate::edit_undo::UNDO_ACTION,
                crate::edit_undo::REDO_ACTION,
                crate::edit_link::LINK_ACTION,
                crate::edit_link::UNLINK_ACTION,
                "toggle-search",
                // Advanced ▸ Avatar ▸ Dump Local Textures, on the reference's
                // `alt|shift|M`.
                "dump-local-textures",
                // Advanced ▸ Shortcuts ▸ Joystick Flycam, on the reference's own
                // `alt|shift|F` — the keyboard way into and out of the flycam
                // (viewer-wasd-moves-flycam-in-world).
                "toggle-flycam",
                "toggle-debug-settings",
            ],
            "the entries that carry a shortcut, pinned: a drawn accelerator is a \
             promise to the user's fingers, so gaining or losing one is a \
             deliberate edit here"
        );
    }

    /// The top bar lays out at the reference's height — 19 logical px, one 12 px
    /// line plus the item padding — with every child inside it: the menu names,
    /// the search box (18 px) and the status read-outs.
    ///
    /// At two window scale factors, because the height is **logical**: on a 1.5
    /// Wayland output the window draws the bar 28.5 physical px tall, where the
    /// X11-only reference stays at 19. Following the output is ours on purpose;
    /// what must not move is the logical size.
    #[test]
    fn top_bar_is_the_reference_height_at_every_output_scale()
    -> Result<(), crate::ui_test::TestError> {
        use bevy::prelude::*;

        use super::{TOP_BAR_MIN_HEIGHT, TopMenuBar, spawn_top_menu_bar};
        use crate::i18n::Translated;
        use crate::ui::UiScaffoldSystems;
        use crate::ui_search::SearchFieldBox;
        use crate::ui_test::{LayoutTest, settle};

        /// Taffy rounds a box to whole physical pixels, which is up to one
        /// physical pixel on either edge, and a physical pixel is under one
        /// logical pixel at every scale tested.
        const ROUNDING: f32 = 1.0;
        /// The reference's menu-search box height (`search_menu_edit`).
        const SEARCH_BOX_HEIGHT: f32 = 18.0;

        for scale_factor in [1.0_f32, 1.5] {
            let mut app = LayoutTest::new().with_scale_factor(scale_factor).build();
            // The status area's parcel icons are images.
            app.init_asset::<Image>();
            app.add_systems(
                Startup,
                spawn_top_menu_bar.after(UiScaffoldSystems::SpawnRoot),
            );
            settle(&mut app);
            // The menu names are bound to translation keys the harness does not
            // resolve, and an empty label would lay the bar out at its padding
            // alone. The longest English name stands in for all of them.
            let mut labels = app
                .world_mut()
                .query_filtered::<&mut Text, With<Translated>>();
            for mut label in labels.iter_mut(app.world_mut()) {
                "Advanced".clone_into(&mut label.0);
            }
            settle(&mut app);

            let logical_height = |app: &mut App, entity: Entity| -> f32 {
                app.world()
                    .entity(entity)
                    .get::<ComputedNode>()
                    .map(|computed| computed.size.y * computed.inverse_scale_factor)
                    .unwrap_or_default()
            };
            let bar = app
                .world_mut()
                .query_filtered::<Entity, With<TopMenuBar>>()
                .single(app.world())?;
            let bar_height = logical_height(&mut app, bar);
            assert!(
                (bar_height - TOP_BAR_MIN_HEIGHT).abs() <= ROUNDING,
                "at scale factor {scale_factor} the top bar is {bar_height} logical px tall, \
                 not the reference's {TOP_BAR_MIN_HEIGHT}"
            );
            let search = app
                .world_mut()
                .query_filtered::<Entity, With<SearchFieldBox>>()
                .single(app.world())?;
            let search_height = logical_height(&mut app, search);
            assert!(
                (search_height - SEARCH_BOX_HEIGHT).abs() <= ROUNDING,
                "at scale factor {scale_factor} the menu search is {search_height} logical px \
                 tall, not the reference's {SEARCH_BOX_HEIGHT}"
            );
            let mut buttons = app
                .world_mut()
                .query_filtered::<(Entity, &Name), With<bevy::ui_widgets::Button>>();
            let buttons: Vec<Entity> = buttons
                .iter(app.world())
                .filter(|(_, name)| name.as_str().starts_with("menu-button:"))
                .map(|(entity, _)| entity)
                .collect();
            assert!(!buttons.is_empty(), "the top bar spawned no menu buttons");
            for button in buttons {
                let height = logical_height(&mut app, button);
                assert!(
                    height > 0.0 && height <= TOP_BAR_MIN_HEIGHT + ROUNDING,
                    "at scale factor {scale_factor} a menu button is {height} logical px \
                     tall, which the {TOP_BAR_MIN_HEIGHT} px bar cannot hold"
                );
            }
        }
        Ok(())
    }
}
