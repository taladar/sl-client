//! The **Favorite Wearables** window: a short list of hand-picked clothing,
//! body parts and objects to put on and take off quickly — Firestorm's
//! `FSFloaterWearableFavorites` (`floater_fs_wearable_favorites.xml`).
//!
//! The favorites are links in `#Firestorm/#Wearable Favorites`, found or made
//! once the inventory is known ([`crate::firestorm_folder`]), and in its
//! subfolders, which the window makes, renames and deletes. The list shows one
//! subfolder's favorites or all of them, with what is worn marked. A double
//! click takes a worn favorite off and wears any other: a body part in its
//! slot's place, the rest beside what is worn.
//!
//! Items come in by *Add to Wearable Favorites* in the inventory's item menu,
//! or dropped onto the list. The inventory's own changes to the folder are
//! refused while `LockWearableFavoritesFolders` is on
//! ([`InventoryModel::is_locked`]); this window's are not.
//!
//! The rows are the crate's `favorites` module.

use bevy::input_focus::tab_navigation::TabIndex;
use bevy::input_focus::{FocusCause, InputFocus};
use bevy::prelude::*;
use bevy::text::EditableText;
use bevy_flair::style::components::ClassList;
use sl_client_bevy::{
    Command, FolderType, InventoryFolderKey, InventoryKey, InventoryType, ItemInfo, Permissions,
    SlCommand, SlEvent, SlIdentity, SlSessionEvent, Uuid,
};
use sl_settings::{Scope, SettingValue};
use sl_viewer_notifications::{NotificationResponse, OkCancel, ShowNotification, TemplateRef};
use sl_viewer_ui_core::double_click::DoubleClickWindow;
use sl_viewer_ui_core::skin::{
    DisabledButtons, SELECTED_CLASS, TEXT_CLASS, set_action_button_enabled, set_state_class,
};
use sl_viewer_ui_widgets::ui_combo::{
    ComboChanged, ComboSelection, ComboSpec, SetComboOptions, spawn_combo,
};
use sl_viewer_ui_widgets::ui_table::{
    SpecimenTable, TableAlign, TableColumn, TableColumnKind, TableColumnWidth, TableRowCells,
    TableSelectionMode, TableSpec, TableState, set_table_cell, spawn_specimen_table_rows,
    spawn_table, spawn_table_row,
};

use crate::favorites::{
    FAVORITES_FOLDER, FavoriteRow, FavoritesOrder, FavoritesView, favorite_commands,
    favorite_folders, favorite_rows,
};
use crate::firestorm_folder::{
    FirestormFolderSet, FirestormFolders, add_firestorm_folders, merge_created_folder,
};
use crate::floater::{
    DeferredFloaterContent, FloaterCaps, FloaterHandle, FloaterSpec, floater_shown, spawn_floater,
};
use crate::i18n::{Translated, Translator};
use crate::intents::{ActivateGesturesOfOutfit, ItemsDropTarget, ItemsDropped};
use crate::inventory::{
    InventoryModel, OpenWearableEditor, RevealInventoryItem, query_folder_page,
    request_all_agent_folders, request_folder,
};
use crate::inventory_actions::{ActiveGestures, WornAttachments, is_worn};
use crate::menu::{
    MenuCommand, MenuDef, MenuDynamicPick, MenuItemDef, OpenContextMenu, SetMenuDynamicLabels,
};
use crate::outfits::{
    OutfitWearer, add_to_outfit, can_take_off, links_resolve, remove_from_outfit, resolve_pieces,
};
use crate::settings::ViewerSettings;
use crate::skin_palette::SkinPalette;
use crate::ui::{UiRoot, UiScaffoldSystems, column, row};
use crate::ui_element::{ElementCx, UiAction};
use crate::ui_search::{SearchFieldSpec, spawn_search_field};
use crate::ui_spawn::{self, ButtonSpec, UiLabel};
use crate::ui_text::set_text;
use crate::virtual_list::{VirtualList, VirtualRow, layout_virtual_lists};
use crate::world_api::rlv_gate::RlvGate;

/// The Favorite Wearables window's stable id.
pub const FAVORITES_FLOATER_ID: &str = "wearable-favorites";

/// Firestorm's `FSWearableFavoritesSortOrder`: how the list is sorted.
pub const SETTING_SORT_ORDER: &str = "FSWearableFavoritesSortOrder";

/// Firestorm's `LockWearableFavoritesFolders`: the inventory leaves the
/// favorites' folder alone.
pub const SETTING_LOCK_FOLDERS: &str = "LockWearableFavoritesFolders";

/// The element the window's actions are attributed to.
const FAVORITES_ELEMENT: &str = "wearable-favorites";

/// The menu slot holding the folders *Assign to Folder* offers.
const SLOT_FOLDERS: &str = "wearable-favorites-folders";

/// The window's text size, in logical pixels.
const FONT_SIZE: f32 = 13.0;

/// The ordinary text colour.
const LABEL_COLOR: Color = SkinPalette::FALLBACK.text_primary;

/// The colour of the hint shown in place of an empty list.
const DIM_LABEL_COLOR: Color = SkinPalette::FALLBACK.text_muted;

/// The buttons' background.
const ACTION_BACKGROUND: Color = Color::srgb(0.24, 0.29, 0.38);

/// The prompt for a new folder's name.
const NEW_FOLDER: TemplateRef<OkCancel> = TemplateRef::new("FSWearableFavoritesNewFolder");
/// The prompt for a folder's new name.
const RENAME_FOLDER: TemplateRef<OkCancel> = TemplateRef::new("FSWearableFavoritesRenameFolder");
/// The question before a folder is deleted.
const DELETE_FOLDER: TemplateRef<OkCancel> = TemplateRef::new("FSWearableFavoritesDeleteFolder");
/// The refusal of a name with a slash in it.
const INVALID_NAME: &str = "FSWearableFavoritesFolderInvalidName";

/// The item types the list takes from a drag.
const DROPPABLE: &[InventoryType] = &[
    InventoryType::Wearable,
    InventoryType::Object,
    InventoryType::Attachment,
];

/// Column index of the name.
const COL_NAME: usize = 0;

/// The list.
static FAVORITES_TABLE: TableSpec = TableSpec {
    element: FAVORITES_ELEMENT,
    selection: TableSelectionMode::Multi,
    columns: &[TableColumn {
        header_key: "favorites-col-name",
        token: "name",
        kind: TableColumnKind::Text,
        width: TableColumnWidth::Flex(1.0),
        align: TableAlign::Start,
        sortable: false,
    }],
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

/// Condition: something not worn is selected.
const COND_WEARABLE: &str = "favorites-wearable";
/// Condition: something that can be taken off is selected.
const COND_REMOVABLE: &str = "favorites-removable";
/// Condition: one worn, modifiable wearable is selected.
const COND_EDITABLE: &str = "favorites-editable";
/// Condition: one item the inventory holds is selected.
const COND_SHOWABLE: &str = "favorites-showable";
/// Condition: the list is sorted by name.
const COND_BY_NAME: &str = "favorites-by-name";
/// Condition: the list is sorted newest first.
const COND_NEWEST: &str = "favorites-newest";
/// Condition: the list is sorted by type.
const COND_BY_TYPE: &str = "favorites-by-type";

/// A favorite's menu (`menu_wearable_list_item.xml`).
static ITEM_MENU: MenuDef = MenuDef {
    label_key: "favorites-title",
    items: &[
        MenuItemDef::Command(
            MenuCommand::new("favorites-menu-wear", "wear").enabled_when(COND_WEARABLE),
        ),
        MenuItemDef::Command(
            MenuCommand::new("favorites-menu-take-off", "take-off").enabled_when(COND_REMOVABLE),
        ),
        MenuItemDef::Command(
            MenuCommand::new("favorites-menu-edit", "edit").enabled_when(COND_EDITABLE),
        ),
        MenuItemDef::Command(
            MenuCommand::new("favorites-menu-show-original", "show-original")
                .enabled_when(COND_SHOWABLE),
        ),
        MenuItemDef::Separator,
        MenuItemDef::DynamicSubmenu {
            label_key: "favorites-menu-assign",
            slot: SLOT_FOLDERS,
        },
        MenuItemDef::Command(MenuCommand::new("favorites-menu-remove", "remove")),
    ],
};

/// The options button's menu (`menu_fs_wearable_favorites.xml`).
static OPTIONS_MENU: MenuDef = MenuDef {
    label_key: "favorites-title",
    items: &[
        MenuItemDef::Command(
            MenuCommand::new("favorites-menu-sort-name", "sort-name").checked_when(COND_BY_NAME),
        ),
        MenuItemDef::Command(
            MenuCommand::new("favorites-menu-sort-newest", "sort-newest").checked_when(COND_NEWEST),
        ),
        MenuItemDef::Command(
            MenuCommand::new("favorites-menu-sort-type", "sort-type").checked_when(COND_BY_TYPE),
        ),
    ],
};

// ---------------------------------------------------------------------------
// State.
// ---------------------------------------------------------------------------

/// What the list was built from beside the inventory and the worn set, which
/// say themselves when they changed.
#[derive(Debug, Clone, Default, PartialEq)]
struct ViewStamp {
    /// The subfolder shown, or `None` for all favorites.
    shown: Option<InventoryFolderKey>,
    /// The filter.
    filter: String,
    /// The order.
    order: FavoritesOrder,
}

/// The list as the table shows it.
#[derive(Resource, Debug, Default)]
struct FavoritesList {
    /// The rows, in table order.
    rows: Vec<FavoriteRow>,
    /// The subfolders, in the order the combo offers them after *All
    /// Favorites*.
    folders: Vec<InventoryFolderKey>,
    /// The combo's labels as last written.
    labels: Vec<String>,
    /// What the rows were built from.
    built: Option<ViewStamp>,
}

/// The selected favorites, by their links, so a rebuild keeps them.
#[derive(Resource, Debug, Default)]
struct SelectedFavorites(Vec<InventoryKey>);

/// The subfolder the window shows, or `None` for all favorites.
#[derive(Resource, Debug, Default)]
struct ShownFolder(Option<InventoryFolderKey>);

/// The folders the open menu's *Assign to Folder* offers, in its order.
#[derive(Resource, Debug, Default)]
struct AssignFolders(Vec<InventoryFolderKey>);

/// What an open prompt is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Prompt {
    /// A new folder's name.
    New,
    /// The folder to rename.
    Rename(InventoryFolderKey),
    /// The folder to delete.
    Delete(InventoryFolderKey),
}

/// What waits on an answer: one prompt at a time, so that an answer can only
/// be about the folder it was asked about.
#[derive(Resource, Debug, Default)]
struct FolderPrompts {
    /// The open prompt.
    open: Option<Prompt>,
    /// The folder asked for and not made yet, under the id its create named.
    creating: Option<InventoryFolderKey>,
}

/// The last row press, for a double click.
#[derive(Resource, Debug, Default)]
struct RowClickTracker {
    /// The favorite pressed.
    row: Option<InventoryKey>,
    /// When.
    at: f64,
}

/// The window's controls.
#[derive(Resource, Debug, Clone)]
struct FavoritesUi {
    /// The folder combo.
    folders: Entity,
    /// The filter field.
    filter: Entity,
    /// The hint shown while the list is empty.
    hint: Entity,
    /// The table root.
    table: Entity,
    /// Its viewport.
    viewport: Entity,
    /// The buttons, by what they do.
    buttons: Vec<(FavoritesButton, Entity)>,
}

/// What a button does.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum FavoritesButton {
    /// Make a folder.
    NewFolder,
    /// Rename the folder shown.
    RenameFolder,
    /// Delete the folder shown.
    DeleteFolder,
    /// Open the options menu.
    Options,
    /// Take the selection out of the favorites.
    Remove,
}

impl FavoritesButton {
    /// The buttons beside the folder combo.
    const FOLDER_ROW: [Self; 3] = [Self::NewFolder, Self::RenameFolder, Self::DeleteFolder];
    /// The buttons beside the filter.
    const FILTER_ROW: [Self; 2] = [Self::Options, Self::Remove];

    /// Its caption.
    const fn glyph(self) -> &'static str {
        match self {
            Self::NewFolder => "+",
            Self::RenameFolder => "\u{270e}",
            Self::DeleteFolder => "\u{2212}",
            Self::Options => "\u{2699}",
            Self::Remove => "\u{2715}",
        }
    }

    /// The Fluent key of its spoken name, the reference's tooltip.
    const fn name_key(self) -> &'static str {
        match self {
            Self::NewFolder => "favorites-new-folder-name",
            Self::RenameFolder => "favorites-rename-folder-name",
            Self::DeleteFolder => "favorites-delete-folder-name",
            Self::Options => "favorites-options-name",
            Self::Remove => "favorites-remove-name",
        }
    }

    /// The action it writes, which is also its node-name tail.
    const fn action(self) -> &'static str {
        match self {
            Self::NewFolder => "new-folder",
            Self::RenameFolder => "rename-folder",
            Self::DeleteFolder => "delete-folder",
            Self::Options => "options",
            Self::Remove => "remove",
        }
    }
}

/// Which favorite a pooled table row shows.
#[derive(Component, Debug, Clone, Copy, Default)]
struct BoundRow(Option<InventoryKey>);

// ---------------------------------------------------------------------------
// Plugin.
// ---------------------------------------------------------------------------

/// The Favorite Wearables window and the folder it keeps.
#[derive(Debug, Clone, Copy, Default)]
pub struct WearableFavoritesPlugin;

impl Plugin for WearableFavoritesPlugin {
    fn build(&self, app: &mut App) {
        add_firestorm_folders(app);
        // The channels it speaks over and the state it reads, all idempotent,
        // so the window stands up in a host that brought only some of their
        // owners.
        app.init_resource::<FavoritesList>()
            .init_resource::<SelectedFavorites>()
            .init_resource::<ShownFolder>()
            .init_resource::<AssignFolders>()
            .init_resource::<FolderPrompts>()
            .init_resource::<RowClickTracker>()
            .init_resource::<InventoryModel>()
            .init_resource::<WornAttachments>()
            .init_resource::<ActiveGestures>()
            .add_message::<UiAction>()
            .add_message::<OpenContextMenu>()
            .add_message::<SetMenuDynamicLabels>()
            .add_message::<MenuDynamicPick>()
            .add_message::<ComboChanged>()
            .add_message::<SetComboOptions>()
            .add_message::<ItemsDropped>()
            .add_message::<ActivateGesturesOfOutfit>()
            .add_message::<OpenWearableEditor>()
            .add_message::<RevealInventoryItem>()
            .add_message::<SlCommand>()
            .add_message::<SlEvent>()
            .add_message::<ShowNotification>()
            .add_message::<NotificationResponse>()
            .add_systems(
                Startup,
                spawn_favorites_floater.after(UiScaffoldSystems::SpawnRoot),
            )
            .add_systems(
                Update,
                (
                    locate_favorites.after(FirestormFolderSet),
                    select_created_folder,
                    pick_folder,
                    (fetch_favorites, rebuild_favorites, sync_favorites_controls)
                        .chain()
                        .run_if(floater_shown(FAVORITES_FLOATER_ID)),
                )
                    .chain()
                    .before(layout_virtual_lists),
            )
            .add_systems(
                Update,
                (populate_rows, bind_rows)
                    .chain()
                    .after(layout_virtual_lists)
                    .run_if(floater_shown(FAVORITES_FLOATER_ID)),
            )
            .add_systems(
                Update,
                (
                    (handle_favorites_actions, answer_folder_prompts).chain(),
                    add_dropped_favorites,
                    assign_to_folder,
                ),
            );
    }
}

/// Declare the window's settings.
pub fn register_settings(settings: &mut ViewerSettings) {
    settings.register_in(
        &["appearance"],
        SETTING_SORT_ORDER,
        SettingValue::U32(FavoritesOrder::TypeName.setting()),
        "setting-desc-FSWearableFavoritesSortOrder",
    );
    settings.register_in(
        &["appearance"],
        SETTING_LOCK_FOLDERS,
        SettingValue::Bool(true),
        "setting-desc-LockWearableFavoritesFolders",
    );
}

/// The list's order.
fn list_order(settings: Option<&ViewerSettings>) -> FavoritesOrder {
    settings
        .and_then(|settings| settings.store().get_u32(SETTING_SORT_ORDER).ok())
        .map_or_else(FavoritesOrder::default, FavoritesOrder::from_setting)
}

// ---------------------------------------------------------------------------
// The window.
// ---------------------------------------------------------------------------

/// The window's [`FloaterSpec`] (`floater_fs_wearable_favorites.xml`).
#[must_use]
pub fn favorites_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: FAVORITES_FLOATER_ID,
        title: "Favorite Wearables".to_owned(),
        position: Vec2::new(300.0, 120.0),
        default_size: Some(Vec2::new(330.0, 390.0)),
        min_size: Some(Vec2::new(230.0, 190.0)),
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
fn spawn_favorites_floater(mut commands: Commands, root: Res<UiRoot>) {
    let handle = spawn_floater(&mut commands, root.0, favorites_floater_spec());
    commands
        .entity(handle.title_text)
        .insert(Translated::new("favorites-title"));
    let builder = commands.register_system(build_favorites_content);
    commands
        .entity(handle.root)
        .insert(DeferredFloaterContent { builder, handle });
}

/// First-open content build.
fn build_favorites_content(In(handle): In<FloaterHandle>, mut commands: Commands) {
    let ui = spawn_favorites_content(&mut commands, handle.content, FONT_SIZE, true);
    // The list takes a drop anywhere on it, the hint in its place included.
    commands.entity(handle.content).insert(ItemsDropTarget {
        accepts: DROPPABLE,
        folders: false,
        enabled: true,
    });
    commands.insert_resource(ui);
}

/// Build the content: the folder row, the filter row, the hint and the list.
/// Shared with the specimen; `translate` is false there.
fn spawn_favorites_content(
    commands: &mut Commands,
    parent: Entity,
    font_size: f32,
    translate: bool,
) -> FavoritesUi {
    let body = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                min_height: Val::Px(0.0),
                padding: UiRect::all(Val::Px(6.0)),
                ..column(Val::Px(4.0))
            },
            Name::new("wearable-favorites:content"),
            ChildOf(parent),
        ))
        .id();
    let mut buttons = Vec::new();
    let folder_row = spawn_control_row(commands, body, "wearable-favorites-folders:row");
    let folders = spawn_combo(
        commands,
        folder_row,
        &ComboSpec {
            element: "wearable-favorites-folder",
            // Folder names, which the sync writes: not Fluent keys.
            labels: &["All Favorites".to_owned()],
            active: 0,
            tab_index: 0,
            font_size,
            translate_labels: false,
        },
    );
    spawn_glyph_buttons(
        commands,
        folder_row,
        &FavoritesButton::FOLDER_ROW,
        1,
        font_size,
        &mut buttons,
    );
    let filter_row = spawn_control_row(commands, body, "wearable-favorites-filter:row");
    let search = spawn_search_field(
        commands,
        filter_row,
        &SearchFieldSpec {
            tab_index: 4,
            font_size,
            min_width: 100.0,
            placeholder: "Filter Wearables".to_owned(),
            search_glyph: true,
            ..SearchFieldSpec::new("wearable-favorites-filter")
        },
    );
    if translate && let Some(placeholder) = search.placeholder {
        commands
            .entity(placeholder)
            .insert(Translated::new("favorites-filter-placeholder"));
    }
    spawn_glyph_buttons(
        commands,
        filter_row,
        &FavoritesButton::FILTER_ROW,
        5,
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
            Name::new("wearable-favorites:hint"),
            ChildOf(body),
        ))
        .id();
    let table = spawn_table(commands, body, &FAVORITES_TABLE, font_size);
    commands.entity(table.viewport).insert(TabIndex(7));
    commands.entity(table.root).insert(Node {
        flex_grow: 1.0,
        min_height: Val::Px(0.0),
        ..column(Val::Px(0.0))
    });
    FavoritesUi {
        folders,
        filter: search.field,
        hint,
        table: table.root,
        viewport: table.viewport,
        buttons,
    }
}

/// A row of controls above the list.
fn spawn_control_row(commands: &mut Commands, parent: Entity, name: &'static str) -> Entity {
    commands
        .spawn((
            Node {
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                ..row(Val::Px(4.0))
            },
            Name::new(name),
            ChildOf(parent),
        ))
        .id()
}

/// Spawn `which` into `parent`, the first at focus stop `tab`.
fn spawn_glyph_buttons(
    commands: &mut Commands,
    parent: Entity,
    which: &[FavoritesButton],
    tab: i32,
    font_size: f32,
    buttons: &mut Vec<(FavoritesButton, Entity)>,
) {
    let mut tab = tab;
    for button in which {
        let spawned = ui_spawn::spawn_button(
            commands,
            parent,
            ButtonSpec::flat(
                UiLabel::literal(button.glyph()),
                format!("wearable-favorites-{}:button", button.action()),
            )
            .name_key(button.name_key())
            .tab_index(tab)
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
            .observe(on_favorites_button);
        buttons.push((*button, spawned.button));
    }
}

/// The window as the gallery shows it: three favorites, one worn.
pub fn spawn_favorites_specimen(commands: &mut Commands, parent: Entity, cx: ElementCx) -> Entity {
    let ui = spawn_favorites_content(commands, parent, cx.font_size, false);
    let table = SpecimenTable {
        root: ui.table,
        viewport: ui.viewport,
    };
    let values: Vec<Vec<(String, Color)>> = ["Linen shirt", "Straw hat (worn)", "Rain boots"]
        .into_iter()
        .map(|name| vec![(cx.text(name), LABEL_COLOR)])
        .collect();
    let _bound = spawn_specimen_table_rows(commands, table, &FAVORITES_TABLE, &values);
    parent
}

// ---------------------------------------------------------------------------
// The folder.
// ---------------------------------------------------------------------------

/// Find or make the favorites' folder (`initCategory`) and keep the inventory
/// told which it is and whether it is locked.
fn locate_favorites(
    mut model: ResMut<InventoryModel>,
    mut folders: ResMut<FirestormFolders>,
    settings: Option<Res<ViewerSettings>>,
    mut commands: MessageWriter<SlCommand>,
) {
    let locked = settings
        .and_then(|settings| settings.store().get_bool(SETTING_LOCK_FOLDERS).ok())
        .unwrap_or(true);
    let wanted = folders
        .find_or_create(&model, FAVORITES_FOLDER, &mut commands)
        .map(|folder| (folder, locked));
    // Written only when it changes, so the model is not marked changed every
    // frame.
    if model.favorites_folder() != wanted {
        model.set_favorites_folder(wanted);
    }
}

/// Show the folder the window asked for once the grid has made it, which on
/// Second Life is under an id of its own.
fn select_created_folder(
    mut events: MessageReader<SlEvent>,
    mut prompts: ResMut<FolderPrompts>,
    mut shown: ResMut<ShownFolder>,
    mut model: ResMut<InventoryModel>,
    mut commands: MessageWriter<SlCommand>,
) {
    for event in events.read() {
        if let SlSessionEvent::InventoryFolderCreated { requested, folder } = &event.0
            && prompts.creating == Some(*requested)
        {
            prompts.creating = None;
            merge_created_folder(&mut model, folder);
            shown.0 = Some(folder.folder_id);
            commands.write(SlCommand(Command::QueryInventoryFolders));
        }
    }
}

/// Show the folder picked in the combo.
fn pick_folder(
    mut changes: MessageReader<ComboChanged>,
    ui: Option<Res<FavoritesUi>>,
    list: Res<FavoritesList>,
    mut shown: ResMut<ShownFolder>,
) {
    let Some(ui) = ui else {
        return;
    };
    for change in changes.read() {
        if change.combo == ui.folders {
            // The first entry is all favorites.
            shown.0 = change
                .active
                .checked_sub(1)
                .and_then(|index| list.folders.get(index).copied());
        }
    }
}

/// Fetch what the list shows: the favorites' folders, and the rest of the
/// inventory while a favorite names an item that is not at hand.
fn fetch_favorites(mut model: ResMut<InventoryModel>, mut commands: MessageWriter<SlCommand>) {
    if !model.is_changed() {
        return;
    }
    let Some((top, _locked)) = model.favorites_folder() else {
        return;
    };
    let wanted: Vec<InventoryFolderKey> = model
        .subtree_folders(top)
        .into_iter()
        .filter(|folder| model.needs_fetch(*folder))
        .collect();
    for folder in wanted {
        request_folder(&mut model, folder, &mut commands);
    }
    let missing = !links_resolve(&model, top)
        && model.agent_root().is_some_and(|root| {
            model
                .subtree_folders(root)
                .into_iter()
                .any(|folder| model.needs_fetch(folder))
        });
    if missing {
        request_all_agent_folders(&mut model, &mut commands);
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
    /// The attachments worn now.
    worn: Res<'w, WornAttachments>,
    /// The settings, for the order.
    settings: Option<Res<'w, ViewerSettings>>,
    /// The list's own words.
    translator: Translator<'w>,
    /// The filter field.
    fields: Query<'w, 's, &'static EditableText>,
}

/// The nodes a rebuild writes, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct ListNodes<'w, 's> {
    /// The table, for the selection.
    tables: Query<'w, 's, &'static mut TableState>,
    /// The viewport's row count.
    lists: Query<'w, 's, &'static mut VirtualList>,
    /// The combo's selection.
    combos: Query<'w, 's, &'static mut ComboSelection>,
    /// The combo's entries.
    options: MessageWriter<'w, SetComboOptions>,
    /// The hint's text and whether it shows.
    hints: Query<'w, 's, (&'static mut Text, &'static mut Node)>,
}

/// Rebuild the folders and rows when anything they show moved, keeping the
/// selection.
fn rebuild_favorites(
    sources: ListSources,
    ui: Option<Res<FavoritesUi>>,
    mut shown: ResMut<ShownFolder>,
    mut list: ResMut<FavoritesList>,
    mut selected: ResMut<SelectedFavorites>,
    mut nodes: ListNodes,
) {
    let Some(ui) = ui else {
        return;
    };
    let Ok(mut table) = nodes.tables.get_mut(ui.table) else {
        return;
    };
    let picked: Vec<InventoryKey> = table
        .selected()
        .iter()
        .filter_map(|index| list.rows.get(*index).map(|row| row.entry))
        .collect();
    if picked != selected.0 {
        selected.0 = picked;
    }
    let model = &sources.model;
    let top = model.favorites_folder().map(|(top, _locked)| top);
    // A folder deleted elsewhere is no longer shown.
    if let Some(folder) = shown.0
        && !top.is_some_and(|top| model.child_folders_of(top).contains(&folder))
    {
        shown.0 = None;
    }
    let stamp = ViewStamp {
        shown: shown.0,
        filter: sources
            .fields
            .get(ui.filter)
            .map(|field| field.value().to_string())
            .unwrap_or_default(),
        order: list_order(sources.settings.as_deref()),
    };
    if list.built.as_ref() == Some(&stamp)
        && !model.is_changed()
        && !sources.worn.is_changed()
        && !sources.translator.changed()
    {
        return;
    }
    let folders = top.map_or_else(Vec::new, |top| favorite_folders(model, top));
    let labels: Vec<String> = std::iter::once(sources.translator.get("favorites-all"))
        .chain(folders.iter().map(|info| info.name.clone()))
        .collect();
    list.folders = folders.into_iter().map(|info| info.folder_id).collect();
    if list.labels != labels {
        list.labels.clone_from(&labels);
        nodes
            .options
            .write(SetComboOptions::new(ui.folders, labels));
    }
    let active = shown
        .0
        .and_then(|folder| list.folders.iter().position(|known| *known == folder))
        .map_or(0, |index| index.saturating_add(1));
    if let Ok(mut combo) = nodes.combos.get_mut(ui.folders)
        && combo.active != active
    {
        combo.active = active;
    }
    let rows = top.map_or_else(Vec::new, |top| {
        favorite_rows(
            model,
            &FavoritesView {
                top,
                shown: stamp.shown,
                filter: &stamp.filter,
                order: stamp.order,
                worn_attachments: &sources.worn.items,
                worn_mark: &sources.translator.get("favorites-worn"),
            },
        )
    });
    if let Ok((mut text, mut node)) = nodes.hints.get_mut(ui.hint) {
        let key = if stamp.filter.trim().is_empty() {
            "favorites-empty"
        } else {
            "favorites-no-match"
        };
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
        .filter(|(_index, row)| selected.0.contains(&row.entry))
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

/// What decides whether a control applies, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct ControlFacts<'w, 's> {
    /// The rows.
    list: Res<'w, FavoritesList>,
    /// The selected ones.
    selected: Res<'w, SelectedFavorites>,
    /// The inventory.
    model: Res<'w, InventoryModel>,
    /// The attachments worn now.
    worn: Res<'w, WornAttachments>,
    /// What RLV leaves of taking off.
    rlv: RlvGate<'w, 's>,
}

impl ControlFacts<'_, '_> {
    /// The items the favorites `entries` stand for, as far as the inventory
    /// holds them.
    fn items(&self, entries: &[InventoryKey]) -> Vec<&ItemInfo> {
        self.list
            .rows
            .iter()
            .filter(|row| entries.contains(&row.entry))
            .filter_map(|row| self.model.find_item(row.target?))
            .collect()
    }

    /// Whether `item` is worn.
    fn is_on(&self, item: &ItemInfo) -> bool {
        is_worn(
            item,
            self.model.worn_wearables(),
            self.model.cof_items(),
            &self.worn.items,
        )
    }

    /// Whether `item` is worn and may be taken off.
    fn removable(&self, item: &ItemInfo) -> bool {
        can_take_off(&self.model, item, &self.worn.items)
            && self.rlv.allows_take_off(item.item_id.uuid())
    }
}

/// Grey the buttons that have nothing to act on.
fn sync_favorites_controls(
    ui: Option<Res<FavoritesUi>>,
    facts: ControlFacts,
    shown: Res<ShownFolder>,
    disabled: DisabledButtons,
    mut commands: Commands,
) {
    let Some(ui) = ui else {
        return;
    };
    if !facts.list.is_changed()
        && !facts.selected.is_changed()
        && !facts.model.is_changed()
        && !shown.is_changed()
        && !ui.is_added()
    {
        return;
    }
    for (button, entity) in &ui.buttons {
        let on = match button {
            FavoritesButton::NewFolder => facts.model.favorites_folder().is_some(),
            FavoritesButton::RenameFolder | FavoritesButton::DeleteFolder => shown.0.is_some(),
            FavoritesButton::Options => true,
            FavoritesButton::Remove => !facts.selected.0.is_empty(),
        };
        set_action_button_enabled(&mut commands, &disabled, *entity, on);
    }
}

/// Build the cell of each freshly pooled row and attach its press observer.
fn populate_rows(
    mut commands: Commands,
    ui: Option<Res<FavoritesUi>>,
    new_rows: Query<(Entity, &ChildOf), Added<VirtualRow>>,
) {
    let Some(ui) = ui else {
        return;
    };
    for (row_entity, child_of) in &new_rows {
        if child_of.parent() != ui.viewport {
            continue;
        }
        let _cells = spawn_table_row(&mut commands, row_entity, ui.table, &FAVORITES_TABLE);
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

/// Bind each pooled row to the favorite it now shows.
fn bind_rows(
    list: Res<FavoritesList>,
    ui: Option<Res<FavoritesUi>>,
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
        bound.0 = data.map(|data| data.entry);
        if let Some(cell) = row_cells.cell(COL_NAME) {
            let text = data.map_or("", |data| data.text.as_str());
            set_table_cell(&mut cells.texts, cell, text, LABEL_COLOR);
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

// ---------------------------------------------------------------------------
// Presses.
// ---------------------------------------------------------------------------

/// What a press on a row writes, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam). Optional throughout: a
/// press may land in a host without them (the gallery).
#[derive(bevy::ecs::system::SystemParam)]
struct RowPressCx<'w> {
    /// The window's controls.
    ui: Option<Res<'w, FavoritesUi>>,
    /// The folder shown.
    shown: Option<Res<'w, ShownFolder>>,
    /// The double click.
    tracker: Option<ResMut<'w, RowClickTracker>>,
    /// The keyboard focus.
    focus: Option<ResMut<'w, InputFocus>>,
    /// The keys held, which make a press a change to the selection only.
    keys: Option<Res<'w, ButtonInput<KeyCode>>>,
    /// The menu a secondary press opens.
    menus: Option<ResMut<'w, Messages<OpenContextMenu>>>,
    /// The names of the folders the menu offers.
    labels: Option<ResMut<'w, Messages<SetMenuDynamicLabels>>>,
    /// Those folders.
    assign: Option<ResMut<'w, AssignFolders>>,
    /// The window's actions.
    actions: Option<ResMut<'w, Messages<UiAction>>>,
}

/// The conditions that hold for the menu over the favorites `entries`.
fn menu_conditions(facts: &ControlFacts, entries: &[InventoryKey]) -> Vec<&'static str> {
    let items = facts.items(entries);
    let mut held = Vec::new();
    if items.iter().any(|item| !facts.is_on(item)) {
        held.push(COND_WEARABLE);
    }
    if items.iter().any(|item| facts.removable(item)) {
        held.push(COND_REMOVABLE);
    }
    if let [item] = items.as_slice() {
        held.push(COND_SHOWABLE);
        if item.inv_type == InventoryType::Wearable
            && item.permissions.owner.contains(Permissions::MODIFY)
            && facts.is_on(item)
        {
            held.push(COND_EDITABLE);
        }
    }
    held
}

/// A press on a row. A double click takes a worn favorite off or wears
/// another; a worn body part stays, as one of each is always worn. A secondary
/// press opens the menu over the selection (the table's own observer selects
/// the row).
fn on_row_press(
    press: On<PointerPress>,
    rows: Query<&BoundRow>,
    double_click: DoubleClickWindow,
    facts: ControlFacts,
    cx: RowPressCx,
) {
    let Ok(BoundRow(Some(entry))) = rows.get(press.entity).copied() else {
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
            let Some(mut tracker) = cx.tracker else {
                return;
            };
            if selecting {
                return;
            }
            let now = double_click.now_secs();
            if tracker.row != Some(entry) || !double_click.holds(now - tracker.at) {
                tracker.row = Some(entry);
                tracker.at = now;
                return;
            }
            tracker.row = None;
            // The first press selected the row, so the action's selection is
            // the favorite pressed.
            let items = facts.items(&[entry]);
            let Some(item) = items.first() else {
                return;
            };
            let action = if facts.removable(item) {
                "take-off"
            } else if facts.is_on(item) {
                return;
            } else {
                "wear"
            };
            if let Some(mut actions) = cx.actions {
                actions.write(UiAction {
                    element: FAVORITES_ELEMENT,
                    action,
                });
            }
        }
        PointerButton::Secondary => {
            // The press over an unselected row acts on that row: the table
            // selects it this frame, after this observer has run.
            let entries = if facts.selected.0.contains(&entry) {
                facts.selected.0.clone()
            } else {
                vec![entry]
            };
            let current = cx.shown.and_then(|shown| shown.0);
            let folders: Vec<InventoryFolderKey> = facts
                .list
                .folders
                .iter()
                .copied()
                .filter(|folder| Some(*folder) != current)
                .collect();
            if let (Some(mut labels), Some(mut assign)) = (cx.labels, cx.assign) {
                labels.write(SetMenuDynamicLabels {
                    slot: SLOT_FOLDERS,
                    labels: folders
                        .iter()
                        .filter_map(|folder| facts.model.folder_info(*folder))
                        .map(|info| info.name.clone())
                        .collect(),
                });
                assign.0 = folders;
            }
            if let Some(mut menus) = cx.menus {
                menus.write(OpenContextMenu {
                    menu: &ITEM_MENU,
                    at: press.pointer.position,
                    element: FAVORITES_ELEMENT,
                    conditions: menu_conditions(&facts, &entries),
                });
            }
        }
        PointerButton::Middle => {}
    }
}

/// A press on a button: open the options menu, or write the button's action.
fn on_favorites_button(
    mut press: On<PointerPress>,
    buttons: Query<&FavoritesButton>,
    disabled: DisabledButtons,
    settings: Option<Res<ViewerSettings>>,
    menus: Option<ResMut<Messages<OpenContextMenu>>>,
    actions: Option<ResMut<Messages<UiAction>>>,
) {
    if press.button != PointerButton::Primary || disabled.contains(press.entity) {
        return;
    }
    let Ok(button) = buttons.get(press.entity).copied() else {
        return;
    };
    press.propagate(false);
    if button == FavoritesButton::Options {
        let conditions = match list_order(settings.as_deref()) {
            FavoritesOrder::Name => vec![COND_BY_NAME],
            FavoritesOrder::Newest => vec![COND_NEWEST],
            // Not offered, as in the reference; only the setting has it.
            FavoritesOrder::TypeLayer => Vec::new(),
            FavoritesOrder::TypeName => vec![COND_BY_TYPE],
        };
        if let Some(mut menus) = menus {
            menus.write(OpenContextMenu {
                menu: &OPTIONS_MENU,
                at: press.pointer.position,
                element: FAVORITES_ELEMENT,
                conditions,
            });
        }
    } else if let Some(mut actions) = actions {
        actions.write(UiAction {
            element: FAVORITES_ELEMENT,
            action: button.action(),
        });
    }
}

// ---------------------------------------------------------------------------
// Actions.
// ---------------------------------------------------------------------------

/// What the window's actions write, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct FavoritesOut<'w> {
    /// The wire.
    commands: MessageWriter<'w, SlCommand>,
    /// The gestures of what is added, which an outfit wear takes; a favorite
    /// is never one.
    gestures: MessageWriter<'w, ActivateGesturesOfOutfit>,
    /// The editor Edit opens.
    editor: MessageWriter<'w, OpenWearableEditor>,
    /// Show Original.
    reveal: MessageWriter<'w, RevealInventoryItem>,
    /// The prompts.
    notify: MessageWriter<'w, ShowNotification>,
    /// The settings the options menu writes.
    settings: Option<ResMut<'w, ViewerSettings>>,
    /// What waits on an answer.
    prompts: ResMut<'w, FolderPrompts>,
}

impl FavoritesOut<'_> {
    /// Show `notification` about `prompt`, unless one is still open.
    fn ask(&mut self, prompt: Prompt, notification: ShowNotification) {
        if self.prompts.open.is_none() {
            self.prompts.open = Some(prompt);
            self.notify.write(notification);
        }
    }

    /// Sort the list by `order`, for every avatar as the reference does.
    fn sort(&mut self, order: FavoritesOrder) {
        if let Some(settings) = self.settings.as_mut() {
            settings.set(
                Scope::Global,
                SETTING_SORT_ORDER,
                SettingValue::U32(order.setting()),
            );
        }
    }
}

/// Carry out the window's actions — the buttons' and the menus'.
fn handle_favorites_actions(
    mut actions: MessageReader<UiAction>,
    facts: ControlFacts,
    shown: Res<ShownFolder>,
    gestures: Res<ActiveGestures>,
    identity: Option<Res<SlIdentity>>,
    mut out: FavoritesOut,
) {
    let model = &facts.model;
    let wearer = OutfitWearer {
        worn_attachments: &facts.worn.items,
        active_gestures: &gestures.items,
        own_agent: identity.and_then(|identity| identity.agent_id),
    };
    for action in actions.read() {
        if action.element != FAVORITES_ELEMENT {
            continue;
        }
        let items = facts.items(&facts.selected.0);
        let folder = shown.0.and_then(|folder| model.folder_info(folder));
        match action.action {
            "wear" => {
                let pieces = resolve_pieces(model, items);
                add_to_outfit(model, &pieces, wearer, &mut out.commands, &mut out.gestures);
            }
            "take-off" => {
                let mut pieces = resolve_pieces(model, items);
                pieces.retain(|piece| facts.rlv.allows_take_off(piece.item_id.uuid()));
                remove_from_outfit(model, &pieces, wearer, &mut out.commands);
            }
            "edit" => {
                if let [item] = items.as_slice() {
                    out.editor.write(OpenWearableEditor {
                        item: (*item).clone(),
                    });
                }
            }
            "show-original" => {
                if let [item] = items.as_slice() {
                    out.reveal.write(RevealInventoryItem(item.item_id));
                }
            }
            "remove" => remove_favorites(model, &facts.selected.0, &mut out.commands),
            "new-folder" => out.ask(Prompt::New, ShowNotification::new(NEW_FOLDER.name())),
            "rename-folder" => {
                if let Some(folder) = folder {
                    out.ask(
                        Prompt::Rename(folder.folder_id),
                        ShowNotification::new(RENAME_FOLDER.name())
                            .arg("FOLDER_NAME", &folder.name),
                    );
                }
            }
            "delete-folder" => {
                if let Some(folder) = folder {
                    out.ask(
                        Prompt::Delete(folder.folder_id),
                        ShowNotification::new(DELETE_FOLDER.name())
                            .arg("FOLDER_NAME", &folder.name),
                    );
                }
            }
            "sort-name" => out.sort(FavoritesOrder::Name),
            "sort-newest" => out.sort(FavoritesOrder::Newest),
            "sort-type" => out.sort(FavoritesOrder::TypeName),
            _other => {}
        }
    }
}

/// Take the favorites `entries` out of the folders they are in. What they
/// link stays; an entry that is no link is an item someone put there, and is
/// moved to the Trash instead of being deleted.
fn remove_favorites(
    model: &InventoryModel,
    entries: &[InventoryKey],
    commands: &mut MessageWriter<SlCommand>,
) {
    let (links, items): (Vec<&ItemInfo>, Vec<&ItemInfo>) = entries
        .iter()
        .filter_map(|entry| model.find_item(*entry))
        .partition(|entry| crate::outfits::is_item_link(entry));
    if !links.is_empty() {
        commands.write(SlCommand(Command::RemoveInventoryItems(
            links.iter().map(|link| link.item_id).collect(),
        )));
    }
    let trash = model.folder_by_type(FolderType::Trash);
    if let Some(trash) = trash {
        for item in &items {
            commands.write(SlCommand(Command::MoveInventoryItem {
                item_id: item.item_id,
                folder_id: trash,
                new_name: String::new(),
            }));
        }
    }
    let mut touched: Vec<InventoryFolderKey> = links
        .iter()
        .chain(&items)
        .map(|entry| entry.folder_id)
        .collect();
    touched.sort_unstable();
    touched.dedup();
    for folder in touched {
        query_folder_page(folder, commands);
    }
}

/// Link `items` into the favorites folder `folder` and read it again, unless
/// it holds them all.
pub(crate) fn add_favorites<'items>(
    model: &InventoryModel,
    folder: InventoryFolderKey,
    items: impl IntoIterator<Item = &'items ItemInfo>,
    commands: &mut MessageWriter<SlCommand>,
) {
    let batch = favorite_commands(model, folder, items);
    if batch.is_empty() {
        return;
    }
    for command in batch {
        commands.write(SlCommand(command));
    }
    query_folder_page(folder, commands);
}

/// Add what is dropped onto the window to the folder it shows.
fn add_dropped_favorites(
    mut drops: MessageReader<ItemsDropped>,
    ui: Option<Res<FavoritesUi>>,
    parents: Query<&ChildOf>,
    shown: Res<ShownFolder>,
    model: Res<InventoryModel>,
    mut commands: MessageWriter<SlCommand>,
) {
    let Some(ui) = ui else {
        return;
    };
    for drop in drops.read() {
        // The target is the window's content, which the list is below.
        if !parents
            .iter_ancestors(ui.table)
            .any(|ancestor| ancestor == drop.target)
        {
            continue;
        }
        let folder = shown
            .0
            .or_else(|| model.favorites_folder().map(|(top, _locked)| top));
        if let Some(folder) = folder {
            add_favorites(&model, folder, &drop.items, &mut commands);
        }
    }
}

/// Add the selection to the folder picked under *Assign to Folder*. It stays
/// where it is as well.
fn assign_to_folder(
    mut picks: MessageReader<MenuDynamicPick>,
    offered: Res<AssignFolders>,
    facts: ControlFacts,
    mut commands: MessageWriter<SlCommand>,
) {
    for pick in picks.read() {
        if pick.element != FAVORITES_ELEMENT || pick.slot != SLOT_FOLDERS {
            continue;
        }
        if let Some(folder) = offered.0.get(pick.index) {
            // The entries themselves, so that one whose item is not at hand
            // is assigned as well.
            let entries: Vec<&ItemInfo> = facts
                .selected
                .0
                .iter()
                .filter_map(|entry| facts.model.find_item(*entry))
                .collect();
            add_favorites(&facts.model, *folder, entries, &mut commands);
        }
    }
}

/// Whether the inventory takes `name` for a favorites folder.
fn is_valid_name(name: &str) -> bool {
    !name.contains(['/', '\\'])
}

/// The name an answered prompt gives: `None` for a cancelled or blank one, and
/// for one that is refused, which is said.
fn answered_name(
    response: &NotificationResponse,
    prompt: TemplateRef<OkCancel>,
    notify: &mut MessageWriter<ShowNotification>,
) -> Option<String> {
    if response.answer(prompt) != Some(OkCancel::Ok) {
        return None;
    }
    let name = response.input.as_deref()?.trim();
    if name.is_empty() {
        return None;
    }
    if !is_valid_name(name) {
        notify.write(ShowNotification::new(INVALID_NAME).arg("FOLDER_NAME", name));
        return None;
    }
    Some(name.to_owned())
}

/// Carry out an answered prompt: make a folder, rename one, or delete one with
/// the links in it.
fn answer_folder_prompts(
    mut responses: MessageReader<NotificationResponse>,
    mut prompts: ResMut<FolderPrompts>,
    model: Res<InventoryModel>,
    mut commands: MessageWriter<SlCommand>,
    mut notify: MessageWriter<ShowNotification>,
) {
    for response in responses.read() {
        let ours = [NEW_FOLDER, RENAME_FOLDER, DELETE_FOLDER]
            .into_iter()
            .any(|template| response.is_for(template));
        if !ours {
            continue;
        }
        match prompts.open.take() {
            Some(Prompt::New) => {
                let top = model.favorites_folder().map(|(top, _locked)| top);
                if let Some(name) = answered_name(response, NEW_FOLDER, &mut notify)
                    && let Some(parent_id) = top
                {
                    let requested = InventoryFolderKey::from(Uuid::new_v4());
                    prompts.creating = Some(requested);
                    commands.write(SlCommand(Command::CreateInventoryFolder {
                        folder_id: requested,
                        parent_id,
                        folder_type: FolderType::None,
                        name,
                    }));
                }
            }
            Some(Prompt::Rename(folder)) => {
                if let Some(name) = answered_name(response, RENAME_FOLDER, &mut notify)
                    && let Some(info) = model.folder_info(folder)
                    && let Some(parent_id) = info.parent_id
                {
                    commands.write(SlCommand(Command::UpdateInventoryFolder {
                        folder_id: folder,
                        parent_id,
                        folder_type: info.folder_type,
                        name,
                    }));
                    commands.write(SlCommand(Command::QueryInventoryFolders));
                }
            }
            Some(Prompt::Delete(folder))
                if response.answer(DELETE_FOLDER) == Some(OkCancel::Ok) =>
            {
                // OpenSim deletes only what is in the Trash.
                if let Some(trash) = model.folder_by_type(FolderType::Trash) {
                    commands.write(SlCommand(Command::MoveInventoryFolder {
                        folder_id: folder,
                        parent_id: trash,
                    }));
                }
                commands.write(SlCommand(Command::RemoveInventoryFolders(vec![folder])));
                // Only its parent's page takes a folder out of the model.
                if let Some(parent) = model.folder_info(folder).and_then(|info| info.parent_id) {
                    query_folder_page(parent, &mut commands);
                }
                commands.write(SlCommand(Command::QueryInventoryFolders));
            }
            Some(Prompt::Delete(_)) | None => {}
        }
    }
}

#[cfg(test)]
mod tests;
