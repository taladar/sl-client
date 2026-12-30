//! The **Places** window: the agent's landmarks and where it has been — the
//! reference's Places floater (`floater_places.xml`, `panel_landmarks.xml`,
//! `panel_teleport_history.xml`).
//!
//! Three pages share one list. *Favorites* and *Landmarks* show those inventory
//! folders as a tree (`landmark_rows`), *Teleport History* the places
//! of [`crate::teleport_history`] by how long ago they were visited. A double
//! click teleports, after asking. The buttons and menus act on the selection:
//! teleport, show it on the map or in a window of its own, copy its SLurl, make
//! a pick of it, and rename, move or delete landmarks and their folders.

use std::collections::HashSet;

use bevy::input_focus::tab_navigation::TabIndex;
use bevy::input_focus::{FocusCause, InputFocus};
use bevy::prelude::*;
use bevy::text::EditableText;
use bevy_flair::style::components::ClassList;
use sl_client_bevy::{
    AssetKey, Command, FolderType, InventoryFolderKey, InventoryKey, ItemInfo, SlCommand, SlEvent,
    SlSessionEvent,
};
use sl_l10n::{DateTimeLength, DateTimeStyle};
use sl_settings::{Scope, SettingValue};
use sl_viewer_inventory::outfits::is_item_link;
use sl_viewer_kit::slt::now_unix;
use sl_viewer_notifications::{NotificationResponse, OkCancel, ShowNotification, TemplateRef};
use sl_viewer_platform::local_time::LocalTimeZone;
use sl_viewer_settings::ViewerSettings;
use sl_viewer_ui_core::double_click::DoubleClickWindow;
use sl_viewer_ui_core::skin::{
    DisabledButtons, SELECTED_CLASS, TEXT_CLASS, set_action_button_enabled, set_state_class,
};

use crate::about_landmark::{OpenPlaceInfo, teleport_to_place};
use crate::create_landmark::{
    AgentPlace, FolderAsker, LandmarkFolderMade, NewLandmarkFolder, folder_choices,
};
use crate::floater::{
    DeferredFloaterContent, Floater, FloaterCaps, FloaterCommand, FloaterHandle, FloaterOp,
    FloaterSpec, floater_panel, floater_shown, show_floater, spawn_floater,
};
use crate::i18n::{Translated, Translator};
use crate::intents::{BeginTeleportFlow, CreateLandmarkHere, OpenPlaces, OpenWorldMap, PlacesPage};
use crate::inventory::{
    InventoryModel, LandmarkAction, LandmarkRequest, OpenAboutLandmark, query_folder_page,
};
use crate::landmark_place::{LandmarkBodies, PickPlace, tell_copied_slurl};
use crate::landmark_rows::{LandmarkRowKey, LandmarkView, landmark_of, landmark_rows};
use crate::menu::{
    MenuCommand, MenuDef, MenuDynamicPick, MenuItemDef, OpenContextMenu, SetMenuDynamicLabels,
};
use crate::skin_palette::SkinPalette;
use crate::specimen::spawn_sample_table_rows;
use crate::teleport_history::{
    AgeGroup, HistoryEntry, HistoryRow, HistoryView, HistoryZone, TeleportHistory, history_rows,
};
use crate::ui::{UiPanelShown, UiRoot, UiScaffoldSystems, column, row};
use crate::ui_element::{ElementCx, UiAction};
use crate::ui_search::{SearchFieldSpec, spawn_search_field};
use crate::ui_spawn::{self, ButtonSpec, UiLabel};
use crate::ui_tab::{DEFAULT_ELLIPSIS, TabPlacement, TabSpec, TabStrip, spawn_tab_strip};
use crate::ui_table::{
    SpecimenTable, TableAlign, TableColumn, TableColumnCell, TableColumnKind, TableColumnWidth,
    TableRowCells, TableSelectionMode, TableSpec, TableState, set_table_cell, spawn_table,
    spawn_table_row,
};
use crate::ui_text::set_text;
use crate::virtual_list::{VirtualList, VirtualRow, layout_virtual_lists};
use crate::world_api::rlv::RlvDisplayRules;
use crate::world_api::rlv_gate::RlvGate;

/// The Places window's stable id.
pub const PLACES_FLOATER_ID: &str = "places";

/// Landmarks are listed newest first, rather than by name.
pub const SETTING_SORT_BY_DATE: &str = "LandmarksSortedByDate";
/// The time zone of the history: `utc`, `slt` or `local`.
pub const SETTING_HISTORY_ZONE: &str = "FSTPHistoryTZ";
/// The history shows the position in the region.
pub const SETTING_SHOW_POSITION: &str = "FSTeleportHistoryShowPosition";
/// The history shows when each place was visited.
pub const SETTING_SHOW_DATE: &str = "FSTeleportHistoryShowDate";

/// The element the window's actions are attributed to.
const PLACES_ELEMENT: &str = "places";

/// The menu slot holding the folders *Move to Folder* offers.
const SLOT_FOLDERS: &str = "places-folders";

/// The window's text size, in logical pixels.
const FONT_SIZE: f32 = 13.0;

/// The ordinary text colour.
const LABEL_COLOR: Color = SkinPalette::FALLBACK.text_primary;

/// The colour of the hint shown in place of an empty list.
const DIM_LABEL_COLOR: Color = SkinPalette::FALLBACK.text_muted;

/// The buttons' background.
const ACTION_BACKGROUND: Color = Color::srgb(0.24, 0.29, 0.38);

/// The indent of a place under its heading: two em spaces.
const INDENT: &str = "\u{2003}\u{2003}";

/// The question before a teleport to a landmark.
const TELEPORT_LANDMARK: TemplateRef<OkCancel> = TemplateRef::new("TeleportFromLandmark");
/// The question before a teleport to a place of the history.
const TELEPORT_VISIT: TemplateRef<OkCancel> = TemplateRef::new("TeleportToHistoryEntry");
/// The question before the history is cleared.
const CLEAR_HISTORY: TemplateRef<OkCancel> = TemplateRef::new("ConfirmClearTeleportHistory");
/// The prompt for the new name of a landmark or a folder.
const RENAME: TemplateRef<OkCancel> = TemplateRef::new("RenameLandmark");

/// Column index of the name.
const COL_NAME: usize = 0;
/// Column index of the position in the region.
const COL_POSITION: usize = 1;
/// Column index of the visit's date.
const COL_DATE: usize = 2;

/// The list.
static PLACES_TABLE: TableSpec = TableSpec {
    element: PLACES_ELEMENT,
    selection: TableSelectionMode::Multi,
    columns: &[
        TableColumn {
            header_key: "places-col-name",
            token: "name",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Flex(1.0),
            align: TableAlign::Start,
            sortable: false,
        },
        TableColumn {
            header_key: "places-col-position",
            token: "position",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Fixed { default: 90.0 },
            align: TableAlign::Start,
            sortable: false,
        },
        TableColumn {
            header_key: "places-col-date",
            token: "date",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Fixed { default: 150.0 },
            align: TableAlign::Start,
            sortable: false,
        },
    ],
    default_sort: &[],
    builtin_sort: false,
    row_height: 18.0,
    font_size: FONT_SIZE,
    header_color: DIM_LABEL_COLOR,
    cell_color: LABEL_COLOR,
    column_gap: 4.0,
    row_padding: 4.0,
    sort_setting: None,
    widths_setting: None,
};

/// Condition: the selection is one place, and a teleport there is allowed.
const COND_TELEPORT: &str = "places-teleport";
/// Condition: the selection is one place, and the map may be shown.
const COND_MAP: &str = "places-map";
/// Condition: the selection is one landmark or folder that can be renamed.
const COND_RENAME: &str = "places-rename";
/// Condition: the selection can be deleted.
const COND_DELETE: &str = "places-delete";
/// Condition: a landmark can be made here.
const COND_HERE: &str = "places-here";
/// Condition: a folder can be made.
const COND_NEW_FOLDER: &str = "places-new-folder";
/// Condition: landmarks are listed newest first.
const COND_BY_DATE: &str = "places-by-date";
/// Condition: the history is in Coordinated Universal Time.
const COND_UTC: &str = "places-utc";
/// Condition: the history is in Second Life Time.
const COND_SLT: &str = "places-slt";
/// Condition: the history is in the computer's own time.
const COND_LOCAL: &str = "places-local";
/// Condition: the history shows positions.
const COND_POSITION: &str = "places-position";
/// Condition: the history shows dates.
const COND_DATE: &str = "places-date";
/// Condition: there is a history to clear.
const COND_VISITS: &str = "places-visits";

/// The entries a landmark and a place of the history have in common.
macro_rules! place_entries {
    ($about:literal) => {
        [
            MenuItemDef::Command(
                MenuCommand::new("places-menu-teleport", "teleport").enabled_when(COND_TELEPORT),
            ),
            MenuItemDef::Command(MenuCommand::new($about, "about")),
            MenuItemDef::Command(
                MenuCommand::new("places-menu-show-on-map", "show-on-map").enabled_when(COND_MAP),
            ),
            MenuItemDef::Command(MenuCommand::new("places-menu-copy-slurl", "copy-slurl")),
            MenuItemDef::Command(MenuCommand::new("places-menu-create-pick", "create-pick")),
            MenuItemDef::Separator,
        ]
    };
}

/// A landmark's own entries, before what changes it.
static LANDMARK_ENTRIES: [MenuItemDef; 6] = place_entries!("places-menu-about");
/// Those of a place of the history.
static VISIT_ENTRIES: [MenuItemDef; 6] = place_entries!("places-menu-view");

/// One landmark's menu (`menu_places_gear_landmark.xml`).
static LANDMARK_MENU: MenuDef = MenuDef {
    label_key: "places-title",
    items: &[
        LANDMARK_ENTRIES[0],
        LANDMARK_ENTRIES[1],
        LANDMARK_ENTRIES[2],
        LANDMARK_ENTRIES[3],
        LANDMARK_ENTRIES[4],
        LANDMARK_ENTRIES[5],
        MenuItemDef::Command(
            MenuCommand::new("places-menu-rename", "rename").enabled_when(COND_RENAME),
        ),
        MenuItemDef::DynamicSubmenu {
            label_key: "places-menu-move",
            slot: SLOT_FOLDERS,
        },
        MenuItemDef::Command(
            MenuCommand::new("places-menu-delete", "delete").enabled_when(COND_DELETE),
        ),
    ],
};

/// The menu of several landmarks and folders.
static SEVERAL_MENU: MenuDef = MenuDef {
    label_key: "places-title",
    items: &[
        MenuItemDef::DynamicSubmenu {
            label_key: "places-menu-move",
            slot: SLOT_FOLDERS,
        },
        MenuItemDef::Command(
            MenuCommand::new("places-menu-delete", "delete").enabled_when(COND_DELETE),
        ),
    ],
};

/// A folder's menu (`menu_places_gear_folder.xml`).
static FOLDER_MENU: MenuDef = MenuDef {
    label_key: "places-title",
    items: &[
        MenuItemDef::Command(
            MenuCommand::new("places-menu-landmark-here", "landmark-here").enabled_when(COND_HERE),
        ),
        MenuItemDef::Command(
            MenuCommand::new("places-menu-new-folder", "new-folder").enabled_when(COND_NEW_FOLDER),
        ),
        MenuItemDef::Separator,
        MenuItemDef::Command(
            MenuCommand::new("places-menu-rename", "rename").enabled_when(COND_RENAME),
        ),
        MenuItemDef::Command(
            MenuCommand::new("places-menu-delete", "delete").enabled_when(COND_DELETE),
        ),
    ],
};

/// The menu of one place of the history (`menu_teleport_history_item.xml`).
static VISIT_MENU: MenuDef = MenuDef {
    label_key: "places-title",
    items: &[
        VISIT_ENTRIES[0],
        VISIT_ENTRIES[1],
        VISIT_ENTRIES[2],
        VISIT_ENTRIES[3],
        VISIT_ENTRIES[4],
        VISIT_ENTRIES[5],
        MenuItemDef::Command(MenuCommand::new("places-menu-forget", "delete")),
    ],
};

/// The menu of several places of the history.
static VISITS_MENU: MenuDef = MenuDef {
    label_key: "places-title",
    items: &[MenuItemDef::Command(MenuCommand::new(
        "places-menu-forget",
        "delete",
    ))],
};

/// The add button's menu (`menu_place_add_button.xml`).
static ADD_MENU: MenuDef = MenuDef {
    label_key: "places-title",
    items: &[
        MenuItemDef::Command(
            MenuCommand::new("places-menu-landmark-here", "landmark-here").enabled_when(COND_HERE),
        ),
        MenuItemDef::Command(
            MenuCommand::new("places-menu-new-folder", "new-folder").enabled_when(COND_NEW_FOLDER),
        ),
    ],
};

/// The options of the landmark pages.
static LANDMARK_OPTIONS: MenuDef = MenuDef {
    label_key: "places-title",
    items: &[
        MenuItemDef::Command(MenuCommand::new("places-menu-expand-all", "expand-all")),
        MenuItemDef::Command(MenuCommand::new("places-menu-collapse-all", "collapse-all")),
        MenuItemDef::Separator,
        MenuItemDef::Command(
            MenuCommand::new("places-menu-sort-date", "sort-date").checked_when(COND_BY_DATE),
        ),
    ],
};

/// The history's time zones.
static ZONE_MENU: MenuDef = MenuDef {
    label_key: "places-menu-zone",
    items: &[
        MenuItemDef::Command(
            MenuCommand::new("places-menu-zone-utc", "zone-utc").checked_when(COND_UTC),
        ),
        MenuItemDef::Command(
            MenuCommand::new("places-menu-zone-slt", "zone-slt").checked_when(COND_SLT),
        ),
        MenuItemDef::Command(
            MenuCommand::new("places-menu-zone-local", "zone-local").checked_when(COND_LOCAL),
        ),
    ],
};

/// The options of the history (`menu_teleport_history_gear.xml`).
static HISTORY_OPTIONS: MenuDef = MenuDef {
    label_key: "places-title",
    items: &[
        MenuItemDef::Command(MenuCommand::new("places-menu-expand-all", "expand-all")),
        MenuItemDef::Command(MenuCommand::new("places-menu-collapse-all", "collapse-all")),
        MenuItemDef::Separator,
        MenuItemDef::Submenu(&ZONE_MENU),
        MenuItemDef::Command(
            MenuCommand::new("places-menu-show-position", "show-position")
                .checked_when(COND_POSITION),
        ),
        MenuItemDef::Command(
            MenuCommand::new("places-menu-show-date", "show-date").checked_when(COND_DATE),
        ),
        MenuItemDef::Separator,
        MenuItemDef::Command(
            MenuCommand::new("places-menu-clear-history", "clear-history")
                .enabled_when(COND_VISITS),
        ),
    ],
};

// ---------------------------------------------------------------------------
// State.
// ---------------------------------------------------------------------------

/// The pages, in the order of their tabs.
const PAGES: [PlacesPage; 3] = [
    PlacesPage::Favorites,
    PlacesPage::Landmarks,
    PlacesPage::History,
];

/// The Fluent key of a page's tab.
const fn page_key(page: PlacesPage) -> &'static str {
    match page {
        PlacesPage::Favorites => "places-tab-favorites",
        PlacesPage::Landmarks => "places-tab-landmarks",
        PlacesPage::History => "places-tab-history",
    }
}

/// The folder a page lists, or `None` for the history.
fn page_folder(model: &InventoryModel, page: PlacesPage) -> Option<InventoryFolderKey> {
    match page {
        PlacesPage::Favorites => model.folder_by_type(FolderType::Favorite),
        PlacesPage::Landmarks => model.folder_by_type(FolderType::Landmark),
        PlacesPage::History => None,
    }
}

/// What a row stands for; it keeps the selection across a rebuild.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum PlaceKey {
    /// A landmark or a folder of them.
    Landmark(LandmarkRowKey),
    /// A heading of the history.
    Group(AgeGroup),
    /// A place of the history.
    Visit(u32),
}

/// One row of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PlaceRow {
    /// What it stands for.
    key: PlaceKey,
    /// Its cells, in the table's column order.
    cells: [String; 3],
}

/// What the list was built from beside the inventory and the history, which
/// say themselves when they changed.
#[derive(Debug, Clone, PartialEq)]
struct ViewStamp {
    /// The page.
    page: PlacesPage,
    /// The filter.
    filter: String,
    /// The settings.
    options: PlacesOptions,
    /// The hour, as the headings move on at midnight.
    hour: i64,
}

/// The list as the table shows it.
#[derive(Resource, Debug, Default)]
struct PlacesList {
    /// The rows, in table order.
    rows: Vec<PlaceRow>,
    /// What they were built from.
    built: Option<ViewStamp>,
}

impl PlacesList {
    /// The page listed.
    fn page(&self) -> PlacesPage {
        self.built
            .as_ref()
            .map_or_else(PlacesPage::default, |built| built.page)
    }
}

/// The selected rows, so that a rebuild keeps them.
#[derive(Resource, Debug, Default)]
struct SelectedPlaces {
    /// What they stand for.
    keys: Vec<PlaceKey>,
    /// A row to select instead as soon as it is listed: a folder just made.
    next: Option<PlaceKey>,
}

/// The page to turn to once the window's content is built.
#[derive(Resource, Debug, Default)]
struct WantedPage(Option<PlacesPage>);

/// What is open in the trees.
#[derive(Resource, Debug)]
struct OpenRows {
    /// The folders.
    folders: HashSet<InventoryFolderKey>,
    /// The history's headings.
    groups: HashSet<AgeGroup>,
}

impl Default for OpenRows {
    fn default() -> Self {
        Self {
            folders: HashSet::new(),
            groups: AgeGroup::first_open(),
        }
    }
}

impl OpenRows {
    /// Open what `key` names, or close it. Whether it is something that opens.
    fn toggle(&mut self, key: PlaceKey) -> bool {
        match key {
            PlaceKey::Landmark(LandmarkRowKey::Folder(folder)) => {
                if !self.folders.remove(&folder) {
                    self.folders.insert(folder);
                }
                true
            }
            PlaceKey::Group(group) => {
                if !self.groups.remove(&group) {
                    self.groups.insert(group);
                }
                true
            }
            PlaceKey::Landmark(LandmarkRowKey::Item(_)) | PlaceKey::Visit(_) => false,
        }
    }
}

/// The folders the open menu's *Move to Folder* offers, in its order.
#[derive(Resource, Debug, Default)]
struct MoveFolders(Vec<InventoryFolderKey>);

/// What an open question is about: one at a time, so that an answer can only
/// be about what was asked.
#[derive(Debug, Clone, PartialEq)]
enum Question {
    /// Teleport to the landmark of this asset.
    Landmark(AssetKey),
    /// Teleport to this place.
    Visit(HistoryEntry),
    /// Clear the history.
    Clear,
    /// Rename this landmark or folder.
    Rename(LandmarkRowKey),
}

/// The open question.
#[derive(Resource, Debug, Default)]
struct OpenQuestion(Option<Question>);

/// The last row press, for a double click.
#[derive(Resource, Debug, Default)]
struct RowClickTracker {
    /// The row pressed.
    row: Option<PlaceKey>,
    /// When.
    at: f64,
}

/// The window's controls.
#[derive(Resource, Debug, Clone)]
struct PlacesUi {
    /// The tab strip.
    tabs: Entity,
    /// The filter field.
    filter: Entity,
    /// The hint shown while the list is empty.
    hint: Entity,
    /// The table root.
    table: Entity,
    /// Its viewport.
    viewport: Entity,
    /// The buttons, by what they do.
    buttons: Vec<(PlacesButton, Entity)>,
}

/// What a button does.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum PlacesButton {
    /// Open the add menu.
    Add,
    /// Delete the selection.
    Delete,
    /// Open the options menu.
    Options,
    /// Teleport there.
    Teleport,
    /// Show it on the map.
    ShowOnMap,
    /// Open its own window.
    About,
}

impl PlacesButton {
    /// The buttons beside the filter.
    const FILTER_ROW: [Self; 3] = [Self::Add, Self::Delete, Self::Options];
    /// The buttons below the list.
    const BOTTOM_ROW: [Self; 3] = [Self::Teleport, Self::ShowOnMap, Self::About];

    /// Its caption where it is a glyph.
    const fn glyph(self) -> Option<&'static str> {
        match self {
            Self::Add => Some("+"),
            Self::Delete => Some("\u{2715}"),
            Self::Options => Some("\u{2699}"),
            Self::Teleport | Self::ShowOnMap | Self::About => None,
        }
    }

    /// The Fluent key of its caption, or for a glyph of its spoken name.
    const fn label_key(self) -> &'static str {
        match self {
            Self::Add => "places-add-name",
            Self::Delete => "places-delete-name",
            Self::Options => "places-options-name",
            Self::Teleport => "places-teleport",
            Self::ShowOnMap => "places-show-on-map",
            Self::About => "places-about",
        }
    }

    /// The action it writes, which is also its node-name tail.
    const fn action(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Delete => "delete",
            Self::Options => "options",
            Self::Teleport => "teleport",
            Self::ShowOnMap => "show-on-map",
            Self::About => "about",
        }
    }
}

/// What a pooled table row stands for.
#[derive(Component, Debug, Clone, Copy, Default)]
struct BoundRow(Option<PlaceKey>);

// ---------------------------------------------------------------------------
// Plugin.
// ---------------------------------------------------------------------------

/// The Places window.
#[derive(Debug, Clone, Copy, Default)]
pub struct PlacesPlugin;

impl Plugin for PlacesPlugin {
    fn build(&self, app: &mut App) {
        // The channels it speaks over and the state it reads, all idempotent,
        // so the window stands up in a host that brought only some of their
        // owners.
        app.init_resource::<PlacesList>()
            .init_resource::<SelectedPlaces>()
            .init_resource::<WantedPage>()
            .init_resource::<OpenRows>()
            .init_resource::<MoveFolders>()
            .init_resource::<OpenQuestion>()
            .init_resource::<RowClickTracker>()
            .init_resource::<InventoryModel>()
            .init_resource::<TeleportHistory>()
            .init_resource::<LandmarkBodies>()
            .init_resource::<NewLandmarkFolder>()
            .add_message::<OpenPlaces>()
            .add_message::<FloaterCommand>()
            .add_message::<OpenPlaceInfo>()
            .add_message::<OpenAboutLandmark>()
            .add_message::<OpenWorldMap>()
            .add_message::<LandmarkRequest>()
            .add_message::<PickPlace>()
            .add_message::<CreateLandmarkHere>()
            .add_message::<LandmarkFolderMade>()
            .add_message::<BeginTeleportFlow>()
            .add_message::<UiAction>()
            .add_message::<OpenContextMenu>()
            .add_message::<SetMenuDynamicLabels>()
            .add_message::<MenuDynamicPick>()
            .add_message::<SlCommand>()
            .add_message::<SlEvent>()
            .add_message::<ShowNotification>()
            .add_message::<NotificationResponse>()
            .add_systems(
                Startup,
                spawn_places_floater.after(UiScaffoldSystems::SpawnRoot),
            )
            .add_systems(
                Update,
                (
                    forget_question,
                    open_places,
                    apply_wanted_page,
                    show_made_folder,
                    (rebuild_places, sync_places_buttons)
                        .chain()
                        .run_if(floater_shown(PLACES_FLOATER_ID)),
                )
                    .chain()
                    .before(layout_virtual_lists),
            )
            .add_systems(
                Update,
                (populate_rows, bind_rows, sync_columns)
                    .chain()
                    .after(layout_virtual_lists)
                    .run_if(floater_shown(PLACES_FLOATER_ID)),
            )
            .add_systems(
                Update,
                (
                    teleport_on_enter.run_if(floater_shown(PLACES_FLOATER_ID)),
                    handle_places_actions,
                    answer_questions,
                    move_to_folder,
                )
                    .chain(),
            );
    }
}

/// Declare the window's settings.
pub fn register_settings(settings: &mut ViewerSettings) {
    settings.register_in(
        &["world"],
        SETTING_SORT_BY_DATE,
        SettingValue::Bool(true),
        "setting-desc-LandmarksSortedByDate",
    );
    settings.register_in(
        &["world"],
        SETTING_HISTORY_ZONE,
        SettingValue::String(HistoryZone::default().setting().to_owned()),
        "setting-desc-FSTPHistoryTZ",
    );
    settings.register_in(
        &["world"],
        SETTING_SHOW_POSITION,
        SettingValue::Bool(false),
        "setting-desc-FSTeleportHistoryShowPosition",
    );
    settings.register_in(
        &["world"],
        SETTING_SHOW_DATE,
        SettingValue::Bool(false),
        "setting-desc-FSTeleportHistoryShowDate",
    );
}

/// The window's settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PlacesOptions {
    /// Landmarks newest first.
    by_date: bool,
    /// The history's time zone.
    zone: HistoryZone,
    /// The history's positions.
    position: bool,
    /// The history's dates.
    date: bool,
}

impl PlacesOptions {
    /// The options as they are set.
    fn read(settings: Option<&ViewerSettings>) -> Self {
        let flag = |name: &str, default: bool| {
            settings
                .and_then(|settings| settings.store().get_bool(name).ok())
                .unwrap_or(default)
        };
        Self {
            by_date: flag(SETTING_SORT_BY_DATE, true),
            zone: settings
                .and_then(|settings| settings.store().get_str(SETTING_HISTORY_ZONE).ok())
                .map(HistoryZone::from_setting)
                .unwrap_or_default(),
            position: flag(SETTING_SHOW_POSITION, false),
            date: flag(SETTING_SHOW_DATE, false),
        }
    }

    /// Whether the table's column `index` shows on `page`.
    const fn shows_column(self, page: PlacesPage, index: usize) -> bool {
        match index {
            COL_POSITION => self.position && matches!(page, PlacesPage::History),
            COL_DATE => self.date && matches!(page, PlacesPage::History),
            _name => true,
        }
    }
}

// ---------------------------------------------------------------------------
// The window.
// ---------------------------------------------------------------------------

/// The window's [`FloaterSpec`] (`floater_places.xml`), wider than the
/// reference's 333 so that the three tabs' names fit.
#[must_use]
pub fn places_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: PLACES_FLOATER_ID,
        title: "Places".to_owned(),
        position: Vec2::new(320.0, 110.0),
        default_size: Some(Vec2::new(373.0, 588.0)),
        min_size: Some(Vec2::new(260.0, 230.0)),
        dock_host: None,
        caps: FloaterCaps {
            resizable: true,
            minimizable: true,
            closable: true,
            dockable: false,
        },
    }
}

/// Startup: the chrome only; the content is built on the first open.
fn spawn_places_floater(mut commands: Commands, root: Res<UiRoot>) {
    let handle = spawn_floater(&mut commands, root.0, places_floater_spec());
    commands
        .entity(handle.title_text)
        .insert(Translated::new("places-title"));
    let builder = commands.register_system(build_places_content);
    commands
        .entity(handle.root)
        .insert(DeferredFloaterContent { builder, handle });
}

/// First-open content build.
fn build_places_content(In(handle): In<FloaterHandle>, mut commands: Commands) {
    let ui = spawn_places_content(
        &mut commands,
        handle.content,
        FONT_SIZE,
        PlacesPage::default(),
    );
    commands.insert_resource(ui);
}

/// Build the content: the tabs, the filter row, the hint, the list and the
/// buttons below it. Shared with the specimen.
fn spawn_places_content(
    commands: &mut Commands,
    parent: Entity,
    font_size: f32,
    page: PlacesPage,
) -> PlacesUi {
    let body = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                min_height: Val::Px(0.0),
                padding: UiRect::all(Val::Px(6.0)),
                ..column(Val::Px(4.0))
            },
            Name::new("places:content"),
            ChildOf(parent),
        ))
        .id();
    let labels = PAGES.map(|page| page_key(page).to_owned());
    let tabs = spawn_tab_strip(
        commands,
        body,
        &TabSpec {
            element: "places-tabs",
            placement: TabPlacement::BlockStart,
            labels: &labels,
            active: page_index(page),
            tab_index: 0,
            font_size,
            strip_width: None,
            ellipsis: DEFAULT_ELLIPSIS,
            translate_labels: true,
            names: &[],
        },
    );
    let mut buttons = Vec::new();
    let filter_row = spawn_control_row(commands, body, "places-filter:row");
    let search = spawn_search_field(
        commands,
        filter_row,
        &SearchFieldSpec {
            tab_index: 1,
            font_size,
            min_width: 100.0,
            placeholder: "Filter My Places".to_owned(),
            search_glyph: true,
            ..SearchFieldSpec::new("places-filter")
        },
    );
    if let Some(placeholder) = search.placeholder {
        commands
            .entity(placeholder)
            .insert(Translated::new("places-filter-placeholder"));
    }
    spawn_buttons(
        commands,
        filter_row,
        &PlacesButton::FILTER_ROW,
        2,
        font_size,
        &mut buttons,
    );
    let hint = commands
        .spawn((
            Text::default(),
            TextFont {
                font_size: FontSize::Px(font_size),
                ..Default::default()
            },
            TextColor(DIM_LABEL_COLOR),
            ClassList::new(TEXT_CLASS),
            Node {
                flex_shrink: 0.0,
                display: Display::None,
                ..Default::default()
            },
            Name::new("places:hint"),
            ChildOf(body),
        ))
        .id();
    let table = spawn_table(commands, body, &PLACES_TABLE, font_size);
    commands.entity(table.viewport).insert(TabIndex(5));
    commands.entity(table.root).insert(Node {
        flex_grow: 1.0,
        min_height: Val::Px(0.0),
        ..column(Val::Px(0.0))
    });
    let bottom = spawn_control_row(commands, body, "places-buttons:row");
    spawn_buttons(
        commands,
        bottom,
        &PlacesButton::BOTTOM_ROW,
        6,
        font_size,
        &mut buttons,
    );
    PlacesUi {
        tabs,
        filter: search.field,
        hint,
        table: table.root,
        viewport: table.viewport,
        buttons,
    }
}

/// A page's tab.
fn page_index(page: PlacesPage) -> usize {
    PAGES
        .iter()
        .position(|known| *known == page)
        .unwrap_or_default()
}

/// A wrapping row of controls.
fn spawn_control_row(commands: &mut Commands, parent: Entity, name: &'static str) -> Entity {
    commands
        .spawn((
            Node {
                flex_shrink: 0.0,
                flex_wrap: FlexWrap::Wrap,
                align_items: AlignItems::Center,
                ..row(Val::Px(4.0))
            },
            Name::new(name),
            ChildOf(parent),
        ))
        .id()
}

/// Spawn `which` into `parent`, the first at focus stop `tab`.
fn spawn_buttons(
    commands: &mut Commands,
    parent: Entity,
    which: &[PlacesButton],
    tab: i32,
    font_size: f32,
    buttons: &mut Vec<(PlacesButton, Entity)>,
) {
    let mut tab = tab;
    for button in which {
        let name = format!("places-{}:button", button.action());
        let spec = match button.glyph() {
            Some(glyph) => {
                ButtonSpec::flat(UiLabel::literal(glyph), name).name_key(button.label_key())
            }
            None => ButtonSpec::flat(UiLabel::key(button.label_key()), name),
        };
        let spawned = ui_spawn::spawn_button(
            commands,
            parent,
            spec.tab_index(tab)
                .colors(ACTION_BACKGROUND, ACTION_BACKGROUND)
                .label_color(LABEL_COLOR)
                .font_size(font_size)
                .label_class(TEXT_CLASS)
                .no_wrap(),
        );
        tab = tab.saturating_add(1);
        commands
            .entity(spawned.button)
            .insert(*button)
            .observe(on_places_button);
        buttons.push((*button, spawned.button));
    }
}

/// The window as the gallery shows it: the history with all its columns, one
/// place selected.
pub fn spawn_places_specimen(commands: &mut Commands, parent: Entity, cx: ElementCx) -> Entity {
    let ui = spawn_places_content(commands, parent, cx.font_size, PlacesPage::History);
    let table = SpecimenTable {
        root: ui.table,
        viewport: ui.viewport,
    };
    let place = |name: &str, position: &str, date: &str| {
        vec![
            format!("{INDENT}{}", cx.text(name)),
            position.to_owned(),
            date.to_owned(),
        ]
    };
    let heading = |mark: char, name: &str| {
        vec![
            format!("{mark} {}", cx.text(name)),
            String::new(),
            String::new(),
        ]
    };
    let rows = [
        heading('\u{25be}', "Today"),
        place("Sample Beach House", "128, 96, 23", "7/15/26, 5:00 AM SLT"),
        place("Test Parcel", "40, 200, 31", "7/15/26, 4:12 AM SLT"),
        heading('\u{25b8}', "Yesterday"),
    ];
    let _bound = spawn_sample_table_rows(commands, table, &PLACES_TABLE, &rows, &[1]);
    parent
}

/// Open the window on the page a request names, in front of the others also
/// where it was open already.
fn open_places(
    mut requests: MessageReader<OpenPlaces>,
    mut wanted: ResMut<WantedPage>,
    floaters: Query<(Entity, &Floater)>,
    mut panels: Query<&mut UiPanelShown>,
    mut raises: MessageWriter<FloaterCommand>,
) {
    if let Some(request) = requests.read().last() {
        wanted.0 = Some(request.page);
        show_floater(&floaters, &mut panels, PLACES_FLOATER_ID);
        if let Some(floater) = floater_panel(&floaters, PLACES_FLOATER_ID) {
            raises.write(FloaterCommand {
                floater,
                op: FloaterOp::BringToFront,
            });
        }
    }
}

/// Turn to the page asked for, once the window's content is built.
fn apply_wanted_page(
    mut wanted: ResMut<WantedPage>,
    ui: Option<Res<PlacesUi>>,
    mut strips: Query<&mut TabStrip>,
) {
    if let (Some(page), Some(ui)) = (wanted.0, ui)
        && let Ok(mut strip) = strips.get_mut(ui.tabs)
    {
        wanted.0 = None;
        strip.active = page_index(page);
    }
}

/// Open the way to a folder made here, and select it.
fn show_made_folder(
    mut made: MessageReader<LandmarkFolderMade>,
    model: Res<InventoryModel>,
    mut open: ResMut<OpenRows>,
    mut selected: ResMut<SelectedPlaces>,
) {
    for folder in made.read() {
        if folder.asker != FolderAsker::Places {
            continue;
        }
        if let Some(parent) = model
            .folder_info(folder.folder)
            .and_then(|info| info.parent_id)
        {
            open.folders.insert(parent);
        }
        selected.next = Some(PlaceKey::Landmark(LandmarkRowKey::Folder(folder.folder)));
    }
}

// ---------------------------------------------------------------------------
// The list.
// ---------------------------------------------------------------------------

/// The list's inputs, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct ListSources<'w, 's> {
    /// The inventory.
    model: Res<'w, InventoryModel>,
    /// The history.
    history: Res<'w, TeleportHistory>,
    /// What is open.
    open: Res<'w, OpenRows>,
    /// The settings.
    settings: Option<Res<'w, ViewerSettings>>,
    /// The computer's time zone.
    local: Option<Res<'w, LocalTimeZone>>,
    /// The list's own words.
    translator: Translator<'w>,
    /// The filter field.
    fields: Query<'w, 's, &'static EditableText>,
    /// The tab strip.
    strips: Query<'w, 's, &'static TabStrip>,
}

/// The nodes a rebuild writes, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct ListNodes<'w, 's> {
    /// The table, for the selection.
    tables: Query<'w, 's, &'static mut TableState>,
    /// The viewport's row count.
    lists: Query<'w, 's, &'static mut VirtualList>,
    /// The hint's text and whether it shows.
    hints: Query<'w, 's, (&'static mut Text, &'static mut Node)>,
}

/// The rows of the page `stamp` is of.
fn page_rows(sources: &ListSources, stamp: &ViewStamp) -> Vec<PlaceRow> {
    if let Some(root) = page_folder(&sources.model, stamp.page) {
        return landmark_rows(
            &sources.model,
            &LandmarkView {
                root,
                filter: &stamp.filter,
                open: &sources.open.folders,
                by_date: stamp.options.by_date,
            },
        )
        .into_iter()
        .map(|row| PlaceRow {
            key: PlaceKey::Landmark(row.key),
            cells: [row.text, String::new(), String::new()],
        })
        .collect();
    }
    if stamp.page != PlacesPage::History {
        return Vec::new();
    }
    let utc = jiff::tz::TimeZone::UTC;
    let local = sources.local.as_deref().map_or(&utc, LocalTimeZone::zone);
    let zone = stamp.options.zone;
    let translator = &sources.translator;
    history_rows(
        sources.history.entries(),
        &HistoryView {
            filter: &stamp.filter,
            open: &sources.open.groups,
            zone,
            local,
            now: now_unix(),
        },
    )
    .into_iter()
    .filter_map(|row| match row {
        HistoryRow::Group(group, open) => {
            let mark = if open { '\u{25be}' } else { '\u{25b8}' };
            Some(PlaceRow {
                key: PlaceKey::Group(group),
                cells: [
                    format!("{mark} {}", translator.get(group.label_key())),
                    String::new(),
                    String::new(),
                ],
            })
        }
        HistoryRow::Entry(id) => {
            let entry = sources.history.entry(id)?;
            let when = translator.datetime(
                zone.civil(entry.visited, local),
                DateTimeStyle::DateTime,
                DateTimeLength::Short,
            );
            Some(PlaceRow {
                key: PlaceKey::Visit(id),
                cells: [
                    format!("{INDENT}{}", entry.title),
                    entry.position_text(),
                    format!("{when}{}", zone.suffix()),
                ],
            })
        }
    })
    .collect()
}

/// The Fluent key of what an empty list says.
fn hint_key(page: PlacesPage, filter: &str) -> &'static str {
    if !filter.trim().is_empty() {
        return "places-no-match";
    }
    match page {
        PlacesPage::Favorites => "places-empty-favorites",
        PlacesPage::Landmarks => "places-empty-landmarks",
        PlacesPage::History => "places-empty-history",
    }
}

/// Rebuild the rows when anything they show moved, keeping the selection.
fn rebuild_places(
    sources: ListSources,
    ui: Option<Res<PlacesUi>>,
    mut list: ResMut<PlacesList>,
    mut selected: ResMut<SelectedPlaces>,
    mut nodes: ListNodes,
) {
    let Some(ui) = ui else {
        return;
    };
    let (Ok(mut table), Ok(strip)) = (nodes.tables.get_mut(ui.table), sources.strips.get(ui.tabs))
    else {
        return;
    };
    let picked: Vec<PlaceKey> = table
        .selected()
        .iter()
        .filter_map(|index| list.rows.get(*index).map(|row| row.key))
        .collect();
    if picked != selected.keys {
        selected.keys = picked;
    }
    let stamp = ViewStamp {
        page: PAGES.get(strip.active).copied().unwrap_or_default(),
        filter: sources
            .fields
            .get(ui.filter)
            .map(|field| field.value().to_string())
            .unwrap_or_default(),
        options: PlacesOptions::read(sources.settings.as_deref()),
        hour: now_unix().div_euclid(3_600),
    };
    if list.built.as_ref() == Some(&stamp)
        && !sources.model.is_changed()
        && !sources.history.is_changed()
        && !sources.open.is_changed()
        && !sources.translator.changed()
        && selected.next.is_none()
    {
        return;
    }
    let rows = page_rows(&sources, &stamp);
    if let Some(next) = selected.next
        && rows.iter().any(|row| row.key == next)
    {
        selected.next = None;
        selected.keys = vec![next];
    }
    if let Ok((mut text, mut node)) = nodes.hints.get_mut(ui.hint) {
        let key = hint_key(stamp.page, &stamp.filter);
        set_text(&mut text, &sources.translator.get(key));
        let display = if rows.is_empty() {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != display {
            node.display = display;
        }
    }
    let indices: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter(|(_index, row)| selected.keys.contains(&row.key))
        .map(|(index, _row)| index)
        .collect();
    let anchor = indices.first().copied();
    table.set_selection(indices, anchor);
    if let Ok(mut viewport) = nodes.lists.get_mut(ui.viewport) {
        viewport.item_count = rows.len();
    }
    list.rows = rows;
    list.built = Some(stamp);
}

/// One place, resolved.
#[derive(Debug, Clone, Copy)]
enum Place<'a> {
    /// A landmark.
    Landmark(&'a ItemInfo),
    /// A place of the history.
    Visit(&'a HistoryEntry),
}

/// What decides whether a control applies, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct ControlFacts<'w, 's> {
    /// The rows.
    list: Res<'w, PlacesList>,
    /// The selected ones.
    selected: Res<'w, SelectedPlaces>,
    /// The inventory.
    model: Res<'w, InventoryModel>,
    /// The history.
    history: Res<'w, TeleportHistory>,
    /// What RLV leaves of teleporting.
    rlv: RlvGate<'w, 's>,
    /// What RLV hides.
    rules: Option<Res<'w, RlvDisplayRules>>,
}

impl ControlFacts<'_, '_> {
    /// The one place `keys` are, or `None` for a folder, a heading, or several.
    fn one_place(&self, keys: &[PlaceKey]) -> Option<Place<'_>> {
        match keys {
            [PlaceKey::Landmark(LandmarkRowKey::Item(item))] => self
                .model
                .find_item(*item)
                .and_then(|entry| landmark_of(&self.model, entry))
                .map(Place::Landmark),
            [PlaceKey::Visit(id)] => self.history.entry(*id).map(Place::Visit),
            _several => None,
        }
    }

    /// Whether RLV lets the agent teleport to `place`.
    fn allows_teleport(&self, place: Place<'_>) -> bool {
        match place {
            Place::Landmark(_) => self.rlv.allows_landmark_teleport(),
            Place::Visit(entry) => self
                .rlv
                .allows_teleport_to(entry.region_handle(), &entry.local()),
        }
    }

    /// Whether RLV lets the world map be shown.
    fn allows_map(&self) -> bool {
        self.rules
            .as_ref()
            .is_none_or(|rules| rules.can_show_world_map())
    }

    /// Whether `key` can be deleted. A folder only on its own page, and none
    /// the grid itself uses.
    fn deletable(&self, key: PlaceKey) -> bool {
        match key {
            PlaceKey::Landmark(LandmarkRowKey::Item(_)) | PlaceKey::Visit(_) => true,
            PlaceKey::Landmark(LandmarkRowKey::Folder(folder)) => {
                self.list.page() == PlacesPage::Landmarks
                    && self
                        .model
                        .folder_info(folder)
                        .is_some_and(|info| info.folder_type == FolderType::None)
            }
            PlaceKey::Group(_) => false,
        }
    }

    /// The folder something new goes into: the one selected, the selected
    /// landmark's, or the page's own.
    fn target_folder(&self, keys: &[PlaceKey]) -> Option<InventoryFolderKey> {
        match keys {
            [PlaceKey::Landmark(LandmarkRowKey::Folder(folder))] => Some(*folder),
            [PlaceKey::Landmark(LandmarkRowKey::Item(item))] => {
                self.model.find_item(*item).map(|entry| entry.folder_id)
            }
            _other => None,
        }
        .or_else(|| page_folder(&self.model, self.list.page()))
    }

    /// The conditions that hold for the menus over the rows `keys`; `here`
    /// says whether a landmark can be made where the agent stands.
    fn conditions(&self, keys: &[PlaceKey], here: bool) -> Vec<&'static str> {
        let place = self.one_place(keys);
        let page = self.list.page();
        [
            (
                COND_TELEPORT,
                place.is_some_and(|place| self.allows_teleport(place)),
            ),
            (COND_MAP, place.is_some() && self.allows_map()),
            (
                COND_RENAME,
                matches!(keys, [key @ PlaceKey::Landmark(_)] if self.deletable(*key)),
            ),
            (
                COND_DELETE,
                !keys.is_empty() && keys.iter().all(|key| self.deletable(*key)),
            ),
            (COND_HERE, here && page != PlacesPage::History),
            (COND_NEW_FOLDER, page == PlacesPage::Landmarks),
        ]
        .into_iter()
        .filter(|(_condition, holds)| *holds)
        .map(|(condition, _holds)| condition)
        .collect()
    }
}

/// Grey the buttons that have nothing to act on.
fn sync_places_buttons(
    ui: Option<Res<PlacesUi>>,
    facts: ControlFacts,
    disabled: DisabledButtons,
    mut commands: Commands,
) {
    let Some(ui) = ui else {
        return;
    };
    let keys = &facts.selected.keys;
    let place = facts.one_place(keys);
    for (button, entity) in &ui.buttons {
        let on = match button {
            PlacesButton::Add => facts.list.page() != PlacesPage::History,
            PlacesButton::Delete => {
                !keys.is_empty() && keys.iter().all(|key| facts.deletable(*key))
            }
            PlacesButton::Options => true,
            PlacesButton::Teleport => place.is_some_and(|place| facts.allows_teleport(place)),
            PlacesButton::ShowOnMap => place.is_some() && facts.allows_map(),
            PlacesButton::About => place.is_some(),
        };
        set_action_button_enabled(&mut commands, &disabled, *entity, on);
    }
}

/// Build the cells of each freshly pooled row and attach its press observer.
fn populate_rows(
    mut commands: Commands,
    ui: Option<Res<PlacesUi>>,
    new_rows: Query<(Entity, &ChildOf), Added<VirtualRow>>,
) {
    let Some(ui) = ui else {
        return;
    };
    for (row_entity, child_of) in &new_rows {
        if child_of.parent() != ui.viewport {
            continue;
        }
        let _cells = spawn_table_row(&mut commands, row_entity, ui.table, &PLACES_TABLE);
        commands
            .entity(row_entity)
            .insert(BoundRow(None))
            .observe(on_row_press);
    }
}

/// The cells a table row is painted into, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct RowCells<'w, 's> {
    /// The pooled rows and what each shows.
    rows: Query<
        'w,
        's,
        (
            Entity,
            Ref<'static, VirtualRow>,
            &'static ChildOf,
            &'static TableRowCells,
            &'static mut BoundRow,
        ),
    >,
    /// Each row's selection class (`Without<Text>`: disjoint from the cells').
    classes: Query<'w, 's, &'static mut ClassList, Without<Text>>,
    /// The cell texts.
    texts: Query<
        'w,
        's,
        (
            &'static mut Text,
            &'static mut TextColor,
            Option<&'static mut ClassList>,
        ),
    >,
}

/// Bind each pooled row to what it now shows.
fn bind_rows(
    list: Res<PlacesList>,
    ui: Option<Res<PlacesUi>>,
    tables: Query<Ref<TableState>>,
    mut cells: RowCells,
) {
    let Some(ui) = ui else {
        return;
    };
    let Ok(table) = tables.get(ui.table) else {
        return;
    };
    let refresh_all = list.is_changed() || table.is_changed();
    for (row_entity, row, child_of, row_cells, mut bound) in &mut cells.rows {
        if child_of.parent() != ui.viewport || (!refresh_all && !row.is_changed()) {
            continue;
        }
        let data = row.index.and_then(|index| list.rows.get(index));
        bound.0 = data.map(|data| data.key);
        for column in [COL_NAME, COL_POSITION, COL_DATE] {
            if let Some(cell) = row_cells.cell(column) {
                let text = data
                    .and_then(|data| data.cells.get(column))
                    .map_or("", String::as_str);
                set_table_cell(&mut cells.texts, cell, text, LABEL_COLOR);
            }
        }
        if let (Some(index), Ok(mut classes)) = (row.index, cells.classes.get_mut(row_entity)) {
            set_state_class(
                &mut classes,
                SELECTED_CLASS,
                table.selected().contains(&index),
            );
        }
    }
}

/// Show the columns the page and the options ask for.
fn sync_columns(
    ui: Option<Res<PlacesUi>>,
    list: Res<PlacesList>,
    mut cells: Query<(&TableColumnCell, &mut Node)>,
) {
    let (Some(ui), Some(built)) = (ui, list.built.as_ref()) else {
        return;
    };
    for (cell, mut node) in &mut cells {
        if cell.table != ui.table {
            continue;
        }
        let display = if built.options.shows_column(built.page, cell.column) {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != display {
            node.display = display;
        }
    }
}

// ---------------------------------------------------------------------------
// Presses.
// ---------------------------------------------------------------------------

/// What a press writes, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam). Optional throughout: a
/// press may land in a host without them (the gallery).
#[derive(bevy::ecs::system::SystemParam)]
struct PressCx<'w> {
    /// The window's controls.
    ui: Option<Res<'w, PlacesUi>>,
    /// The double click.
    tracker: Option<ResMut<'w, RowClickTracker>>,
    /// What is open.
    open: Option<ResMut<'w, OpenRows>>,
    /// The keyboard focus.
    focus: Option<ResMut<'w, InputFocus>>,
    /// The keys held, which make a press a change to the selection only.
    keys: Option<Res<'w, ButtonInput<KeyCode>>>,
    /// The menu a secondary press opens.
    menus: Option<ResMut<'w, Messages<OpenContextMenu>>>,
    /// The names of the folders the menu offers.
    labels: Option<ResMut<'w, Messages<SetMenuDynamicLabels>>>,
    /// Those folders.
    offered: Option<ResMut<'w, MoveFolders>>,
    /// The window's actions.
    actions: Option<ResMut<'w, Messages<UiAction>>>,
}

/// What the menus ask beside the selection, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam). Optional, as [`PressCx`].
#[derive(bevy::ecs::system::SystemParam)]
struct MenuCx<'w, 's> {
    /// Where the agent stands.
    place: AgentPlace<'w, 's>,
    /// The landmarks' bodies.
    bodies: Option<Res<'w, LandmarkBodies>>,
    /// The inventory.
    model: Option<Res<'w, InventoryModel>>,
    /// The settings.
    settings: Option<Res<'w, ViewerSettings>>,
    /// The folders' names.
    translator: Translator<'w>,
}

impl MenuCx<'_, '_> {
    /// Whether a landmark can be made where the agent stands.
    fn takes_landmark(&self) -> bool {
        match (&self.model, &self.bodies) {
            (Some(model), Some(bodies)) => self.place.takes_landmark(model, bodies),
            _absent => false,
        }
    }
}

/// The menu over the rows `keys`, or `None` for headings.
fn rows_menu(keys: &[PlaceKey]) -> Option<&'static MenuDef> {
    match keys {
        [PlaceKey::Landmark(LandmarkRowKey::Item(_))] => Some(&LANDMARK_MENU),
        [PlaceKey::Landmark(LandmarkRowKey::Folder(_))] => Some(&FOLDER_MENU),
        [PlaceKey::Visit(_)] => Some(&VISIT_MENU),
        [PlaceKey::Landmark(_), ..] => Some(&SEVERAL_MENU),
        [] | [PlaceKey::Group(_)] => None,
        [PlaceKey::Visit(_) | PlaceKey::Group(_), ..] => Some(&VISITS_MENU),
    }
}

/// A press on a row: a folder or heading opens or closes, and a double click
/// on a place teleports there. A secondary press opens the menu over the
/// selection (the table's own observer selects the row).
fn on_row_press(
    press: On<PointerPress>,
    rows: Query<&BoundRow>,
    double_click: DoubleClickWindow,
    facts: ControlFacts,
    menu_cx: MenuCx,
    cx: PressCx,
) {
    let Ok(BoundRow(Some(key))) = rows.get(press.entity).copied() else {
        return;
    };
    if let (Some(ui), Some(mut focus)) = (cx.ui.as_deref(), cx.focus) {
        focus.set(ui.viewport, FocusCause::Navigated);
    }
    match press.button {
        PointerButton::Primary => {
            let selecting = cx.keys.is_some_and(|keys| {
                keys.any_pressed([
                    KeyCode::ControlLeft,
                    KeyCode::ControlRight,
                    KeyCode::ShiftLeft,
                    KeyCode::ShiftRight,
                ])
            });
            if selecting {
                return;
            }
            if matches!(
                key,
                PlaceKey::Group(_) | PlaceKey::Landmark(LandmarkRowKey::Folder(_))
            ) {
                if let Some(mut open) = cx.open {
                    open.toggle(key);
                }
                return;
            }
            let Some(mut tracker) = cx.tracker else {
                return;
            };
            let now = double_click.now_secs();
            if tracker.row != Some(key) || !double_click.holds(now - tracker.at) {
                tracker.row = Some(key);
                tracker.at = now;
                return;
            }
            tracker.row = None;
            // The first press selected the row, so the action's selection is
            // the place pressed.
            if let Some(mut actions) = cx.actions {
                actions.write(UiAction {
                    element: PLACES_ELEMENT,
                    action: "teleport",
                });
            }
        }
        PointerButton::Secondary => {
            // The press over an unselected row acts on that row: the table
            // selects it this frame, after this observer has run.
            let keys = if facts.selected.keys.contains(&key) {
                facts.selected.keys.clone()
            } else {
                vec![key]
            };
            let Some(menu) = rows_menu(&keys) else {
                return;
            };
            let current = facts.target_folder(&keys);
            let (folders, labels): (Vec<_>, Vec<_>) = {
                let (folders, labels) = folder_choices(&facts.model, &menu_cx.translator);
                folders
                    .into_iter()
                    .zip(labels)
                    .filter(|(folder, _label)| keys.len() > 1 || Some(*folder) != current)
                    .unzip()
            };
            if let (Some(mut slot), Some(mut offered)) = (cx.labels, cx.offered) {
                slot.write(SetMenuDynamicLabels {
                    slot: SLOT_FOLDERS,
                    labels,
                });
                offered.0 = folders;
            }
            if let Some(mut menus) = cx.menus {
                menus.write(OpenContextMenu {
                    menu,
                    at: press.pointer.position,
                    element: PLACES_ELEMENT,
                    conditions: facts.conditions(&keys, menu_cx.takes_landmark()),
                });
            }
        }
        PointerButton::Middle => {}
    }
}

/// The conditions that hold for the options menus.
fn option_conditions(options: PlacesOptions, visits: bool) -> Vec<&'static str> {
    [
        (COND_BY_DATE, options.by_date),
        (COND_UTC, options.zone == HistoryZone::Utc),
        (COND_SLT, options.zone == HistoryZone::Slt),
        (COND_LOCAL, options.zone == HistoryZone::Local),
        (COND_POSITION, options.position),
        (COND_DATE, options.date),
        (COND_VISITS, visits),
    ]
    .into_iter()
    .filter(|(_condition, holds)| *holds)
    .map(|(condition, _holds)| condition)
    .collect()
}

/// A press on a button: open its menu, or write its action.
fn on_places_button(
    mut press: On<PointerPress>,
    buttons: Query<&PlacesButton>,
    disabled: DisabledButtons,
    facts: ControlFacts,
    menu_cx: MenuCx,
    cx: PressCx,
) {
    if press.button != PointerButton::Primary || disabled.contains(press.entity) {
        return;
    }
    let Ok(button) = buttons.get(press.entity).copied() else {
        return;
    };
    press.propagate(false);
    let (menu, conditions) = match button {
        PlacesButton::Add => (
            &ADD_MENU,
            facts.conditions(&facts.selected.keys, menu_cx.takes_landmark()),
        ),
        PlacesButton::Options => (
            if facts.list.page() == PlacesPage::History {
                &HISTORY_OPTIONS
            } else {
                &LANDMARK_OPTIONS
            },
            option_conditions(
                PlacesOptions::read(menu_cx.settings.as_deref()),
                !facts.history.entries().is_empty(),
            ),
        ),
        PlacesButton::Delete
        | PlacesButton::Teleport
        | PlacesButton::ShowOnMap
        | PlacesButton::About => {
            if let Some(mut actions) = cx.actions {
                actions.write(UiAction {
                    element: PLACES_ELEMENT,
                    action: button.action(),
                });
            }
            return;
        }
    };
    if let Some(mut menus) = cx.menus {
        menus.write(OpenContextMenu {
            menu,
            at: press.pointer.position,
            element: PLACES_ELEMENT,
            conditions,
        });
    }
}

/// Enter in the list teleports, as in the reference.
fn teleport_on_enter(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    focus: Option<Res<InputFocus>>,
    ui: Option<Res<PlacesUi>>,
    mut actions: MessageWriter<UiAction>,
) {
    let pressed =
        keys.is_some_and(|keys| keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter]));
    if pressed
        && let (Some(focus), Some(ui)) = (focus, ui)
        && focus.get() == Some(ui.viewport)
    {
        actions.write(UiAction {
            element: PLACES_ELEMENT,
            action: "teleport",
        });
    }
}

// ---------------------------------------------------------------------------
// Actions.
// ---------------------------------------------------------------------------

/// What the window's actions write, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct PlacesOut<'w> {
    /// The wire.
    commands: MessageWriter<'w, SlCommand>,
    /// A landmark's own window.
    about: MessageWriter<'w, OpenAboutLandmark>,
    /// A visited place's own window.
    info: MessageWriter<'w, OpenPlaceInfo>,
    /// The world map.
    map: MessageWriter<'w, OpenWorldMap>,
    /// What needs a landmark's place looked up.
    requests: MessageWriter<'w, LandmarkRequest>,
    /// A pick of a visited place.
    picks: MessageWriter<'w, PickPlace>,
    /// A landmark of where the agent stands.
    here: MessageWriter<'w, CreateLandmarkHere>,
    /// The questions and notices.
    notify: MessageWriter<'w, ShowNotification>,
    /// The open question.
    question: ResMut<'w, OpenQuestion>,
    /// The folder being made.
    new_folder: ResMut<'w, NewLandmarkFolder>,
    /// What is open.
    open: ResMut<'w, OpenRows>,
    /// The settings the options menus write.
    settings: Option<ResMut<'w, ViewerSettings>>,
    /// The clipboard, absent on a headless host.
    clipboard: Option<ResMut<'w, Clipboard>>,
}

impl PlacesOut<'_> {
    /// Show `notification` about `question`, unless one is still open.
    fn ask(&mut self, question: Question, notification: ShowNotification) {
        if self.question.0.is_none() {
            self.question.0 = Some(question);
            self.notify.write(notification);
        }
    }

    /// Set `name`, for every avatar as the reference does.
    fn set(&mut self, name: &'static str, value: SettingValue) {
        if let Some(settings) = self.settings.as_mut() {
            settings.set(Scope::Global, name, value);
        }
    }

    /// The window's settings.
    fn options(&self) -> PlacesOptions {
        PlacesOptions::read(self.settings.as_deref())
    }

    /// Do `action` with one place.
    fn act_on(&mut self, action: &str, place: Place<'_>) {
        match (action, place) {
            ("teleport", Place::Landmark(item)) => self.ask(
                Question::Landmark(AssetKey::from(item.asset_id)),
                ShowNotification::new(TELEPORT_LANDMARK.name()).arg("LOCATION", &item.name),
            ),
            ("teleport", Place::Visit(entry)) => self.ask(
                Question::Visit(entry.clone()),
                ShowNotification::new(TELEPORT_VISIT.name()).arg("HISTORY_ENTRY", &entry.title),
            ),
            ("about", Place::Landmark(item)) => {
                self.about.write(OpenAboutLandmark {
                    item: item.clone(),
                    notecard: None,
                });
            }
            ("about", Place::Visit(entry)) => {
                self.info.write(OpenPlaceInfo(entry.clone()));
            }
            ("show-on-map", Place::Visit(entry)) => {
                let global = entry.global();
                self.map.write(OpenWorldMap {
                    east: global.x(),
                    north: global.y(),
                });
            }
            ("copy-slurl", Place::Visit(entry)) => match entry.slurl() {
                Some(slurl) => {
                    tell_copied_slurl(&slurl, self.clipboard.as_deref_mut(), &mut self.notify);
                }
                None => {
                    self.notify
                        .write(ShowNotification::new("LandmarkLocationUnknown"));
                }
            },
            ("create-pick", Place::Visit(entry)) => {
                self.picks.write(PickPlace {
                    name: entry.title.clone(),
                    region: entry.region_handle(),
                    position: entry.local(),
                });
            }
            (_other, Place::Landmark(item)) => {
                let action = match action {
                    "show-on-map" => LandmarkAction::ShowOnMap,
                    "copy-slurl" => LandmarkAction::CopySlurl,
                    "create-pick" => LandmarkAction::CreatePick,
                    _unknown => return,
                };
                self.requests.write(LandmarkRequest {
                    item: item.clone(),
                    action,
                });
            }
            (_other, Place::Visit(_)) => {}
        }
    }
}

/// Carry out the window's actions — the buttons' and the menus'.
fn handle_places_actions(
    mut actions: MessageReader<UiAction>,
    facts: ControlFacts,
    mut out: PlacesOut,
    mut world: Commands,
) {
    let keys = &facts.selected.keys;
    for action in actions.read() {
        if action.element != PLACES_ELEMENT {
            continue;
        }
        match action.action {
            "delete" => delete_places(&facts, &mut out.commands, &mut world),
            "rename" => {
                if let [PlaceKey::Landmark(key)] = keys.as_slice()
                    && let Some(name) = landmark_row_name(&facts.model, *key)
                {
                    out.ask(
                        Question::Rename(*key),
                        ShowNotification::new(RENAME.name()).arg("NAME", name),
                    );
                }
            }
            "landmark-here" => {
                out.here.write(CreateLandmarkHere {
                    folder: facts.target_folder(keys),
                });
            }
            "new-folder" => {
                if let Some(parent) = facts.target_folder(keys) {
                    out.new_folder
                        .ask(FolderAsker::Places, parent, &mut out.notify);
                }
            }
            "expand-all" => {
                if let Some(folder) = page_folder(&facts.model, facts.list.page()) {
                    let folders = facts.model.subtree_folders(folder);
                    out.open.folders.extend(folders);
                } else {
                    out.open.groups.extend(AgeGroup::ALL);
                }
            }
            "collapse-all" => {
                if facts.list.page() == PlacesPage::History {
                    out.open.groups.clear();
                } else {
                    out.open.folders.clear();
                }
            }
            "sort-date" => {
                let on = !out.options().by_date;
                out.set(SETTING_SORT_BY_DATE, SettingValue::Bool(on));
            }
            "show-position" => {
                let on = !out.options().position;
                out.set(SETTING_SHOW_POSITION, SettingValue::Bool(on));
            }
            "show-date" => {
                let on = !out.options().date;
                out.set(SETTING_SHOW_DATE, SettingValue::Bool(on));
            }
            "zone-utc" | "zone-slt" | "zone-local" => {
                let zone = match action.action {
                    "zone-utc" => HistoryZone::Utc,
                    "zone-local" => HistoryZone::Local,
                    _slt => HistoryZone::Slt,
                };
                out.set(
                    SETTING_HISTORY_ZONE,
                    SettingValue::String(zone.setting().to_owned()),
                );
            }
            "clear-history" => {
                out.ask(Question::Clear, ShowNotification::new(CLEAR_HISTORY.name()));
            }
            other => {
                if let Some(place) = facts.one_place(keys) {
                    out.act_on(other, place);
                }
            }
        }
    }
}

/// The name of the landmark or folder `key`.
fn landmark_row_name(model: &InventoryModel, key: LandmarkRowKey) -> Option<&str> {
    match key {
        LandmarkRowKey::Folder(folder) => model.folder_info(folder).map(|info| info.name.as_str()),
        LandmarkRowKey::Item(item) => model.find_item(item).map(|item| item.name.as_str()),
    }
}

/// Delete the selection: landmarks and folders go to the Trash, a link is
/// deleted, and a place of the history is forgotten.
fn delete_places(
    facts: &ControlFacts,
    commands: &mut MessageWriter<SlCommand>,
    world: &mut Commands,
) {
    let model = &facts.model;
    let trash = model.folder_by_type(FolderType::Trash);
    let mut touched: HashSet<InventoryFolderKey> = HashSet::new();
    let mut folders = false;
    for key in &facts.selected.keys {
        if !facts.deletable(*key) {
            continue;
        }
        match key {
            PlaceKey::Visit(id) => {
                let id = *id;
                world.queue(move |world: &mut World| {
                    world.resource_mut::<TeleportHistory>().remove(id);
                });
            }
            PlaceKey::Landmark(LandmarkRowKey::Item(item)) => {
                let Some(entry) = model.find_item(*item) else {
                    continue;
                };
                if is_item_link(entry) {
                    commands.write(SlCommand(Command::RemoveInventoryItems(vec![
                        entry.item_id,
                    ])));
                } else if let Some(trash) = trash {
                    commands.write(SlCommand(Command::MoveInventoryItem {
                        item_id: entry.item_id,
                        folder_id: trash,
                        new_name: String::new(),
                    }));
                    touched.insert(trash);
                }
                touched.insert(entry.folder_id);
            }
            PlaceKey::Landmark(LandmarkRowKey::Folder(folder)) => {
                if let Some(trash) = trash {
                    commands.write(SlCommand(Command::MoveInventoryFolder {
                        folder_id: *folder,
                        parent_id: trash,
                    }));
                    touched.insert(trash);
                    touched.extend(model.folder_info(*folder).and_then(|info| info.parent_id));
                    folders = true;
                }
            }
            PlaceKey::Group(_) => {}
        }
    }
    for folder in touched {
        query_folder_page(folder, commands);
    }
    if folders {
        commands.write(SlCommand(Command::QueryInventoryFolders));
    }
}

/// File the selected landmarks in the folder picked under *Move to Folder*.
fn move_to_folder(
    mut picks: MessageReader<MenuDynamicPick>,
    offered: Res<MoveFolders>,
    facts: ControlFacts,
    mut commands: MessageWriter<SlCommand>,
) {
    for pick in picks.read() {
        if pick.element != PLACES_ELEMENT || pick.slot != SLOT_FOLDERS {
            continue;
        }
        let Some(folder) = offered.0.get(pick.index).copied() else {
            continue;
        };
        let items: Vec<(InventoryKey, InventoryFolderKey)> = facts
            .selected
            .keys
            .iter()
            .filter_map(|key| match key {
                PlaceKey::Landmark(LandmarkRowKey::Item(item)) => facts.model.find_item(*item),
                _other => None,
            })
            .filter(|entry| entry.folder_id != folder)
            .map(|entry| (entry.item_id, entry.folder_id))
            .collect();
        if items.is_empty() {
            continue;
        }
        let mut touched = HashSet::from([folder]);
        for (item_id, from) in items {
            commands.write(SlCommand(Command::MoveInventoryItem {
                item_id,
                folder_id: folder,
                new_name: String::new(),
            }));
            touched.insert(from);
        }
        for folder in touched {
            query_folder_page(folder, &mut commands);
        }
    }
}

/// Rename the landmark or folder `key` to `name`.
fn rename(
    model: &InventoryModel,
    key: LandmarkRowKey,
    name: &str,
    commands: &mut MessageWriter<SlCommand>,
) {
    if name.is_empty() || landmark_row_name(model, key) == Some(name) {
        return;
    }
    match key {
        LandmarkRowKey::Item(item) => {
            if let Some(entry) = model.find_item(item) {
                commands.write(SlCommand(Command::MoveInventoryItem {
                    item_id: item,
                    folder_id: entry.folder_id,
                    new_name: name.to_owned(),
                }));
                query_folder_page(entry.folder_id, commands);
            }
        }
        LandmarkRowKey::Folder(folder) => {
            if let Some(info) = model.folder_info(folder)
                && let Some(parent_id) = info.parent_id
            {
                commands.write(SlCommand(Command::UpdateInventoryFolder {
                    folder_id: folder,
                    parent_id,
                    folder_type: info.folder_type,
                    name: name.to_owned(),
                }));
                commands.write(SlCommand(Command::QueryInventoryFolders));
            }
        }
    }
}

/// Carry out an answered question.
fn answer_questions(
    mut responses: MessageReader<NotificationResponse>,
    mut question: ResMut<OpenQuestion>,
    model: Res<InventoryModel>,
    rlv: RlvGate,
    mut commands: MessageWriter<SlCommand>,
    mut begin: MessageWriter<BeginTeleportFlow>,
    mut world: Commands,
) {
    for response in responses.read() {
        let Some(template) = [TELEPORT_LANDMARK, TELEPORT_VISIT, CLEAR_HISTORY, RENAME]
            .into_iter()
            .find(|template| response.is_for(*template))
        else {
            continue;
        };
        let asked = question.0.take();
        if response.answer(template) != Some(OkCancel::Ok) {
            continue;
        }
        match asked {
            Some(Question::Landmark(asset)) => {
                if rlv.check_landmark_teleport(&mut world) {
                    commands.write(SlCommand(Command::TeleportViaLandmark {
                        landmark: Some(asset),
                    }));
                }
            }
            Some(Question::Visit(entry)) => {
                teleport_to_place(&entry, &rlv, &mut commands, &mut begin, &mut world);
            }
            Some(Question::Clear) => {
                world.queue(|world: &mut World| {
                    world.resource_mut::<TeleportHistory>().clear();
                });
            }
            Some(Question::Rename(key)) => {
                let name = response.input.as_deref().unwrap_or_default().trim();
                rename(&model, key, name, &mut commands);
            }
            None => {}
        }
    }
}

/// Forget the open question when the session ends.
fn forget_question(mut events: MessageReader<SlEvent>, mut question: ResMut<OpenQuestion>) {
    let ended = events.read().any(|event| {
        matches!(
            event.0,
            SlSessionEvent::LoggedOut | SlSessionEvent::Disconnected(_)
        )
    });
    if ended {
        question.0 = None;
    }
}

#[cfg(test)]
mod tests;
