//! The **Gestures** window (Comm ▸ Gestures, `Ctrl+G`): the reference's
//! `LLFloaterGesture` (`floater_gesture.xml`).
//!
//! It lists the active gestures and, unless **Show active only**
//! (`FSShowOnlyActiveGestures`) is ticked, every other gesture in the
//! Gestures folder outside the Trash (`buildGestureList`): a mark for an
//! active one, its name (with "(Playing)" while it plays), its chat trigger
//! and its key. **My gestures are enabled** is `FSGesturesEnabled`, and the
//! list's buttons are greyed while it is off.
//!
//! The buttons act on the selection (several rows may be selected): **+**
//! makes a "New Gesture" in the Gestures folder and opens it in the editor,
//! **Activate** turns the selected gestures on (all of them when only some
//! are on) or off (`onActivateBtnClick`), **Play** / **Stop** plays or stops
//! the first one (a double-click plays a row too), **Edit** opens the editor
//! and the trash deactivates the selected gestures and moves them to the Trash.
//! A row's context menu is the reference's gear menu: Activate / Deactivate,
//! Rename (`RenameGesture`), Copy, Paste (as "Copy of …" into the Gestures
//! folder), Copy UUID (the asset's), Save to current outfit (a link in the
//! Current Outfit) and Edit.
//!
//! Reference (Firestorm, read-only): `llfloatergesture`,
//! `menu_gesture_gear.xml`.

use std::collections::BTreeSet;

use bevy::input_focus::tab_navigation::TabIndex;
use bevy::input_focus::{FocusCause, InputFocus};
use bevy::prelude::*;
use bevy::text::EditableText;
use bevy_flair::style::components::ClassList;
use sl_client_bevy::{
    AssetKey, AssetType, Command, FolderType, GestureActivation, GestureKey, InventoryKey,
    InventoryType, ItemInfo, NewInventoryItem, Permissions, SlCommand, SlEvent, SlIdentity,
    SlSessionEvent, Uuid,
};
use sl_settings::SettingValue;
use sl_viewer_intents::{NotecardSource, OpenGesture, PlayGesture};
use sl_viewer_inventory::inventory::{InventoryModel, query_folder_page};
use sl_viewer_inventory::inventory_actions::{deactivate_gestures, link_into_current_outfit};
use sl_viewer_notifications::{NotificationResponse, OkCancel, ShowNotification, TemplateRef};
use sl_viewer_settings::ViewerSettings;
use sl_viewer_ui_core::double_click::DoubleClickWindow;
use sl_viewer_ui_core::i18n::{Translated, Translator};
use sl_viewer_ui_core::skin::{
    DisabledButtons, SELECTED_CLASS, TEXT_CLASS, set_action_button_enabled, set_state_class,
};
use sl_viewer_ui_core::skin_palette::SkinPalette;
use sl_viewer_ui_core::ui::{UiRoot, UiScaffoldSystems, column, row};
use sl_viewer_ui_core::ui_element::{ElementCx, UiAction};
use sl_viewer_ui_core::ui_spawn::{self, ButtonSpec, UiLabel};
use sl_viewer_ui_core::virtual_list::{VirtualList, VirtualRow, layout_virtual_lists};
use sl_viewer_ui_widgets::floater::{
    DeferredFloaterContent, FloaterCaps, FloaterHandle, FloaterSpec, floater_shown, spawn_floater,
};
use sl_viewer_ui_widgets::menu::{MenuCommand, MenuDef, MenuItemDef, OpenContextMenu};
use sl_viewer_ui_widgets::settings_binding::{SettingBinding, bound_checkbox};
use sl_viewer_ui_widgets::ui_checkbox::{CheckboxSpec, spawn_checkbox};
use sl_viewer_ui_widgets::ui_search::{SearchFieldSpec, spawn_search_field};
use sl_viewer_ui_widgets::ui_table::{
    SpecimenTable, TableAlign, TableColumn, TableColumnKind, TableColumnWidth, TableRowCells,
    TableSelectionMode, TableSortDefault, TableSpec, TableState, order_by_sort_keys,
    register_table_settings, set_table_cell, spawn_specimen_table_rows, spawn_table,
    spawn_table_row,
};

use crate::keys::chord_label;
use crate::manager::GestureManager;
use crate::{GESTURES_SECTION, SETTING_GESTURES_ENABLED, gestures_enabled};

/// The Gestures window's stable id.
pub const GESTURES_FLOATER_ID: &str = "gestures";

/// Firestorm's `FSShowOnlyActiveGestures`: list the active gestures only.
pub const SETTING_SHOW_ACTIVE_ONLY: &str = "FSShowOnlyActiveGestures";

/// The element the window's actions are attributed to.
const GESTURES_ELEMENT: &str = "gestures";

/// The window's text size, in logical pixels.
const FONT_SIZE: f32 = 13.0;

/// One table row's height, in logical pixels.
const ROW_HEIGHT: f32 = 18.0;

/// The ordinary text colour.
const LABEL_COLOR: Color = SkinPalette::FALLBACK.text_primary;

/// The headers' colour.
const DIM_LABEL_COLOR: Color = SkinPalette::FALLBACK.text_muted;

/// The buttons' background.
const ACTION_BACKGROUND: Color = Color::srgb(0.24, 0.29, 0.38);

/// The name a new gesture is made with (`LLFloaterGesture::onClickNew`).
const NEW_GESTURE_NAME: &str = "New Gesture";

/// The rename prompt (`RenameGesture`).
const RENAME_GESTURE: TemplateRef<OkCancel> = TemplateRef::new("RenameGesture");

/// Column index of the active mark.
const COL_ACTIVE: usize = 0;
/// Column index of the name.
const COL_NAME: usize = 1;
/// Column index of the chat trigger.
const COL_TRIGGER: usize = 2;
/// Column index of the key.
const COL_KEY: usize = 3;

/// The gesture list (`gesture_list`): the active mark, name, trigger, key.
static GESTURES_TABLE: TableSpec = TableSpec {
    element: GESTURES_ELEMENT,
    selection: TableSelectionMode::Multi,
    columns: &[
        TableColumn {
            header_key: "gestures-col-active",
            token: "active",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Fixed { default: 18.0 },
            align: TableAlign::Center,
            sortable: true,
        },
        TableColumn {
            header_key: "gestures-col-name",
            token: "name",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Flex(1.0),
            align: TableAlign::Start,
            sortable: true,
        },
        TableColumn {
            header_key: "gestures-col-trigger",
            token: "trigger",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Fixed { default: 80.0 },
            align: TableAlign::Start,
            sortable: true,
        },
        TableColumn {
            header_key: "gestures-col-key",
            token: "key",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Fixed { default: 72.0 },
            align: TableAlign::Start,
            sortable: true,
        },
    ],
    default_sort: &[TableSortDefault {
        column: COL_NAME,
        ascending: true,
    }],
    builtin_sort: true,
    row_height: ROW_HEIGHT,
    font_size: FONT_SIZE,
    header_color: DIM_LABEL_COLOR,
    cell_color: LABEL_COLOR,
    column_gap: 4.0,
    row_padding: 4.0,
    sort_setting: Some("GesturesSortOrder"),
    widths_setting: Some("GesturesColumnWidths"),
};

/// Condition: the menu's row may be renamed — one gesture, modifiable.
const COND_RENAMABLE: &str = "gestures-renamable";
/// Condition: something was copied to paste.
const COND_PASTABLE: &str = "gestures-pastable";
/// Condition: exactly one row is selected.
const COND_SINGLE: &str = "gestures-single";

/// The rows' context menu (`menu_gesture_gear.xml`).
static GESTURES_MENU: MenuDef = MenuDef {
    label_key: "gestures-title",
    items: &[
        MenuItemDef::Command(MenuCommand::new("gestures-menu-activate", "activate")),
        MenuItemDef::Command(
            MenuCommand::new("gestures-menu-rename", "rename").enabled_when(COND_RENAMABLE),
        ),
        MenuItemDef::Command(MenuCommand::new("gestures-menu-copy", "copy")),
        MenuItemDef::Command(
            MenuCommand::new("gestures-menu-paste", "paste").enabled_when(COND_PASTABLE),
        ),
        MenuItemDef::Command(
            MenuCommand::new("gestures-menu-copy-uuid", "copy-uuid").enabled_when(COND_SINGLE),
        ),
        MenuItemDef::Command(MenuCommand::new(
            "gestures-menu-save-to-outfit",
            "save-to-outfit",
        )),
        MenuItemDef::Command(MenuCommand::new("gestures-menu-edit", "edit")),
    ],
};

// ---------------------------------------------------------------------------
// The rows, pure.
// ---------------------------------------------------------------------------

/// What the list knows of one gesture before it is a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GestureSource {
    /// The gesture's item.
    pub item_id: InventoryKey,
    /// Its asset.
    pub asset_id: Uuid,
    /// The item's name.
    pub name: String,
    /// Whether it is active.
    pub active: bool,
    /// Whether it plays now.
    pub playing: bool,
    /// Its trigger, key and modifier mask, once its body is loaded.
    pub loaded: Option<(String, GestureKey, u32)>,
    /// Whether the owner may modify it.
    pub modifiable: bool,
}

/// One row as the list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GestureRow {
    /// The gesture's item.
    pub item_id: InventoryKey,
    /// Its asset.
    pub asset_id: Uuid,
    /// The item's name, for the rename and the paste.
    pub item_name: String,
    /// The name cell: the name, with "(Playing)" while it plays.
    pub name: String,
    /// The trigger cell.
    pub trigger: String,
    /// The key cell: the chord, or `---`.
    pub key: String,
    /// What the key column sorts by: the key's own name, no key last
    /// (`~~~`, as the reference alphabetizes it).
    pub key_sort: String,
    /// Whether it is active.
    pub active: bool,
    /// Whether it plays now.
    pub playing: bool,
    /// Whether the owner may modify it.
    pub modifiable: bool,
}

/// The rows the list shows (`buildGestureList` / `addGesture`): `sources`
/// whose name holds `filter` (any case), the active ones only when
/// `active_only`; `playing` is the "(Playing)" suffix.
#[must_use]
pub fn gesture_rows(
    sources: &[GestureSource],
    filter: &str,
    active_only: bool,
    playing: &str,
) -> Vec<GestureRow> {
    let filter = filter.trim().to_lowercase();
    sources
        .iter()
        .filter(|source| source.active || !active_only)
        .filter(|source| filter.is_empty() || source.name.to_lowercase().contains(&filter))
        .map(|source| {
            let (trigger, key, key_sort) = match &source.loaded {
                Some((trigger, key, mask)) if *key != GestureKey::NONE => (
                    trigger.clone(),
                    chord_label(*key, *mask),
                    crate::keys::key_label(*key),
                ),
                Some((trigger, _key, _mask)) => {
                    (trigger.clone(), "---".to_owned(), "~~~".to_owned())
                }
                None => (String::new(), "---".to_owned(), "~~~".to_owned()),
            };
            GestureRow {
                item_id: source.item_id,
                asset_id: source.asset_id,
                item_name: source.name.clone(),
                name: if source.playing {
                    format!("{} {playing}", source.name)
                } else {
                    source.name.clone()
                },
                trigger,
                key,
                key_sort,
                active: source.active,
                playing: source.playing,
                modifiable: source.modifiable,
            }
        })
        .collect()
}

/// Sort `rows` by the table's keys, the name breaking ties.
pub fn sort_gesture_rows(rows: &mut [GestureRow], keys: &[(&str, bool)]) {
    order_by_sort_keys(
        rows,
        keys,
        |token, left, right| match *token {
            "active" => right.active.cmp(&left.active),
            "trigger" => left
                .trigger
                .to_lowercase()
                .cmp(&right.trigger.to_lowercase()),
            "key" => left.key_sort.cmp(&right.key_sort),
            _name => left.name.to_lowercase().cmp(&right.name.to_lowercase()),
        },
        |left, right| left.name.to_lowercase().cmp(&right.name.to_lowercase()),
    );
}

/// What Activate does to a selection (`onActivateBtnClick`): turn them all on
/// when any is off, and off when all are on.
#[must_use]
pub fn activates(rows: &[&GestureRow]) -> bool {
    rows.iter().any(|row| !row.active)
}

/// The gestures the list draws from: the active ones, then every gesture in
/// the Gestures folder outside the Trash.
fn gesture_sources(model: &InventoryModel, manager: Option<&GestureManager>) -> Vec<GestureSource> {
    let source_of = |item: &ItemInfo, active: bool| GestureSource {
        item_id: item.item_id,
        asset_id: item.asset_id,
        name: item.name.clone(),
        active,
        playing: manager.is_some_and(|manager| manager.is_playing(item.item_id)),
        loaded: manager
            .and_then(|manager| manager.gesture(item.item_id))
            .map(|gesture| (gesture.trigger.clone(), gesture.key, gesture.mask)),
        modifiable: item.permissions.owner.contains(Permissions::MODIFY),
    };
    let mut seen = BTreeSet::new();
    let mut sources = Vec::new();
    if let Some(manager) = manager {
        for item_id in manager.active_items() {
            if let Some(item) = model.find_item(item_id) {
                seen.insert(item_id);
                sources.push(source_of(item, true));
            }
        }
    }
    let trash = model.folder_by_type(FolderType::Trash);
    if let Some(folder) = model.folder_by_type(FolderType::Gesture) {
        for item in model.all_loaded_items() {
            if item.inv_type != InventoryType::Gesture
                || item.asset_type != AssetType::Gesture
                || seen.contains(&item.item_id)
                || !model.is_within(item.folder_id, folder)
                || trash.is_some_and(|trash| model.is_within(item.folder_id, trash))
            {
                continue;
            }
            seen.insert(item.item_id);
            sources.push(source_of(item, false));
        }
    }
    sources
}

// ---------------------------------------------------------------------------
// State.
// ---------------------------------------------------------------------------

/// The list as the table shows it.
#[derive(Resource, Debug, Default)]
struct GesturesView {
    /// The rows, in table order.
    rows: Vec<GestureRow>,
    /// What they were built from, to build again only on a change.
    built: Option<(Vec<GestureSource>, String, bool, u64)>,
}

/// The selected gestures, by item, so a rebuild keeps them.
#[derive(Resource, Debug, Default)]
struct SelectedGestures(Vec<InventoryKey>);

/// The gestures Copy put aside for Paste.
#[derive(Resource, Debug, Default)]
struct CopiedGestures(Vec<InventoryKey>);

/// The rename waiting on its prompt.
#[derive(Resource, Debug, Default)]
struct PendingRename(Option<InventoryKey>);

/// How many gestures + asked the grid for, not yet made.
#[derive(Resource, Debug, Default)]
struct PendingNewGestures(usize);

/// The last row press, for a double click.
#[derive(Resource, Debug, Default)]
struct RowClickTracker {
    /// The gesture pressed.
    item: Option<InventoryKey>,
    /// When.
    at: f64,
}

/// The window's controls.
#[derive(Resource, Debug, Clone)]
struct GesturesUi {
    /// The table root.
    table: Entity,
    /// Its viewport.
    viewport: Entity,
    /// The filter field.
    filter: Entity,
    /// The bottom buttons, by what they do.
    buttons: Vec<(GesturesButton, Entity)>,
    /// Play / Stop's caption.
    play_label: Entity,
    /// Activate / Deactivate's caption.
    activate_label: Entity,
}

/// A press on one of the bottom buttons, queued for the action system.
#[derive(Resource, Debug, Default)]
struct GesturesPresses(Vec<GesturesButton>);

/// What a bottom button does.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum GesturesButton {
    /// Make a new gesture.
    New,
    /// Turn the selection on or off.
    Activate,
    /// Play or stop the first selected.
    Play,
    /// Open the selection in the editor.
    Edit,
    /// Deactivate the selection and move it to the Trash.
    Delete,
}

impl GesturesButton {
    /// Every button, in the row's order.
    const ALL: [Self; 5] = [
        Self::New,
        Self::Activate,
        Self::Play,
        Self::Edit,
        Self::Delete,
    ];

    /// The Fluent key of its caption.
    const fn label_key(self) -> &'static str {
        match self {
            Self::New => "gestures-new",
            Self::Activate => "gestures-activate",
            Self::Play => "gestures-play",
            Self::Edit => "gestures-edit",
            Self::Delete => "gestures-delete",
        }
    }

    /// Its node-name tail.
    const fn slug(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Activate => "activate",
            Self::Play => "play",
            Self::Edit => "edit",
            Self::Delete => "delete",
        }
    }

    /// The action it writes.
    const fn action(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Activate => "activate",
            Self::Play => "play",
            Self::Edit => "edit",
            Self::Delete => "delete",
        }
    }
}

/// Which gesture a pooled table row shows.
#[derive(Component, Debug, Clone, Copy, Default)]
struct BoundGesture(Option<InventoryKey>);

// ---------------------------------------------------------------------------
// Plugin.
// ---------------------------------------------------------------------------

/// The Gestures window.
#[derive(Debug, Clone, Copy, Default)]
pub struct GesturesFloaterPlugin;

impl Plugin for GesturesFloaterPlugin {
    fn build(&self, app: &mut App) {
        // The channels it speaks over, all idempotent, so the window stands
        // up in a host that brought only some of their owners (the gallery).
        app.init_resource::<GesturesView>()
            .init_resource::<SelectedGestures>()
            .init_resource::<CopiedGestures>()
            .init_resource::<PendingRename>()
            .init_resource::<PendingNewGestures>()
            .init_resource::<RowClickTracker>()
            .init_resource::<GesturesPresses>()
            .init_resource::<GestureManager>()
            .add_message::<UiAction>()
            .add_message::<OpenContextMenu>()
            .add_message::<OpenGesture>()
            .add_message::<PlayGesture>()
            .add_message::<SlCommand>()
            .add_message::<SlEvent>()
            .add_message::<ShowNotification>()
            .add_message::<NotificationResponse>()
            .add_systems(
                Startup,
                (
                    register_gestures_table,
                    spawn_gestures_floater.after(UiScaffoldSystems::SpawnRoot),
                ),
            )
            .add_systems(
                Update,
                (rebuild_gestures_view, sync_gestures_buttons)
                    .chain()
                    .before(layout_virtual_lists)
                    .run_if(floater_shown(GESTURES_FLOATER_ID)),
            )
            .add_systems(
                Update,
                (populate_gesture_rows, bind_gesture_rows)
                    .chain()
                    .after(layout_virtual_lists)
                    .run_if(floater_shown(GESTURES_FLOATER_ID)),
            )
            .add_systems(
                Update,
                (
                    handle_gestures_presses,
                    handle_gestures_actions,
                    answer_rename,
                    open_created_gestures,
                )
                    .chain(),
            );
    }
}

/// Declare the window's settings (called from [`crate::register_settings`]).
pub(crate) fn register_floater_settings(settings: &mut ViewerSettings) {
    settings.register_in(
        GESTURES_SECTION,
        SETTING_SHOW_ACTIVE_ONLY,
        SettingValue::Bool(false),
        "setting-desc-FSShowOnlyActiveGestures",
    );
}

/// Register the table's sort / width persistence.
fn register_gestures_table(settings: Option<ResMut<ViewerSettings>>) {
    if let Some(mut settings) = settings {
        register_table_settings(&mut settings, &["ui", "gestures"], &GESTURES_TABLE);
    }
}

/// Whether only the active gestures are listed.
fn active_only(settings: Option<&ViewerSettings>) -> bool {
    settings.is_some_and(|settings| {
        settings
            .store()
            .get_bool(SETTING_SHOW_ACTIVE_ONLY)
            .unwrap_or(false)
    })
}

// ---------------------------------------------------------------------------
// The window.
// ---------------------------------------------------------------------------

/// The window's [`FloaterSpec`] (`floater_gesture.xml`: 330 × 485, at least
/// 330 × 200, resizable).
#[must_use]
pub fn gestures_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: GESTURES_FLOATER_ID,
        title: "Gestures".to_owned(),
        position: Vec2::new(300.0, 120.0),
        default_size: Some(Vec2::new(330.0, 485.0)),
        min_size: Some(Vec2::new(330.0, 200.0)),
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
fn spawn_gestures_floater(mut commands: Commands, root: Res<UiRoot>) {
    let handle = spawn_floater(&mut commands, root.0, gestures_floater_spec());
    commands
        .entity(handle.title_text)
        .insert(Translated::new("gestures-title"));
    let builder = commands.register_system(build_gestures_content);
    commands
        .entity(handle.root)
        .insert(DeferredFloaterContent { builder, handle });
}

/// First-open content build.
fn build_gestures_content(In(handle): In<FloaterHandle>, mut commands: Commands) {
    let ui = spawn_gestures_content(&mut commands, handle.content, FONT_SIZE, true);
    commands.insert_resource(ui);
}

/// Build the content: the filter, the list, the two checkboxes and the
/// buttons. Shared with the specimen; `translate` is false there.
fn spawn_gestures_content(
    commands: &mut Commands,
    parent: Entity,
    font_size: f32,
    translate: bool,
) -> GesturesUi {
    let body = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                min_height: Val::Px(0.0),
                padding: UiRect::all(Val::Px(6.0)),
                ..column(Val::Px(4.0))
            },
            Name::new("gestures:content"),
            ChildOf(parent),
        ))
        .id();
    let search = spawn_search_field(
        commands,
        body,
        &SearchFieldSpec {
            tab_index: 0,
            font_size,
            min_width: 160.0,
            placeholder: "Filter gestures".to_owned(),
            search_glyph: true,
            ..SearchFieldSpec::new("gestures-filter")
        },
    );
    if translate && let Some(placeholder) = search.placeholder {
        commands
            .entity(placeholder)
            .insert(Translated::new("gestures-filter-placeholder"));
    }
    let table = spawn_table(commands, body, &GESTURES_TABLE, font_size);
    commands.entity(table.viewport).insert(TabIndex(1));
    commands.entity(table.root).insert(Node {
        flex_grow: 1.0,
        min_height: Val::Px(0.0),
        ..column(Val::Px(0.0))
    });

    let checks = commands
        .spawn((
            Node {
                flex_shrink: 0.0,
                flex_wrap: FlexWrap::Wrap,
                ..row(Val::Px(10.0))
            },
            ChildOf(body),
        ))
        .id();
    // The element doubles as the label's Fluent key. Both are the
    // reference's per-account settings.
    for (tab_index, element, label, setting) in [
        (
            2,
            "gestures-show-active-only",
            "Show active only",
            SETTING_SHOW_ACTIVE_ONLY,
        ),
        (
            3,
            "gestures-enabled",
            "My gestures are enabled",
            SETTING_GESTURES_ENABLED,
        ),
    ] {
        let checkbox = spawn_checkbox(
            commands,
            checks,
            &CheckboxSpec {
                element,
                label: if translate { element } else { label }.to_owned(),
                tab_index,
                font_size,
                translate_label: translate,
            },
        );
        commands
            .entity(checkbox.checkbox)
            .insert(bound_checkbox(SettingBinding::account(setting)));
    }

    let actions = commands
        .spawn((
            Node {
                flex_shrink: 0.0,
                flex_wrap: FlexWrap::Wrap,
                row_gap: Val::Px(4.0),
                align_items: AlignItems::Center,
                ..row(Val::Px(6.0))
            },
            Name::new("gestures-actions:row"),
            ChildOf(body),
        ))
        .id();
    let mut buttons = Vec::new();
    let mut play_label = Entity::PLACEHOLDER;
    let mut activate_label = Entity::PLACEHOLDER;
    let mut tab = 4;
    for button in GesturesButton::ALL {
        let label = if translate {
            UiLabel::key(button.label_key())
        } else {
            UiLabel::literal(button.slug())
        };
        let spawned = ui_spawn::spawn_button(
            commands,
            actions,
            ButtonSpec::flat(label, format!("gestures-{}:button", button.slug()))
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
            .insert(button)
            .observe(on_gestures_button);
        match button {
            GesturesButton::Play => play_label = spawned.label,
            GesturesButton::Activate => activate_label = spawned.label,
            GesturesButton::New | GesturesButton::Edit | GesturesButton::Delete => {}
        }
        buttons.push((button, spawned.button));
    }
    GesturesUi {
        table: table.root,
        viewport: table.viewport,
        filter: search.field,
        buttons,
        play_label,
        activate_label,
    }
}

/// The window as the gallery shows it: three gestures, one active and one
/// playing.
pub fn spawn_gestures_specimen(commands: &mut Commands, parent: Entity, cx: ElementCx) -> Entity {
    let ui = spawn_gestures_content(commands, parent, cx.font_size, false);
    let table = SpecimenTable {
        root: ui.table,
        viewport: ui.viewport,
    };
    let values: Vec<Vec<(String, Color)>> = [
        ("\u{2022}", "Wave (Playing)", "/wave", "Ctrl+F2"),
        ("\u{2022}", "Hello", "/hi", "---"),
        ("", "Dance", "", "---"),
    ]
    .into_iter()
    .map(|(active, name, trigger, key)| {
        vec![
            (active.to_owned(), LABEL_COLOR),
            (cx.text(name), LABEL_COLOR),
            (cx.text(trigger), LABEL_COLOR),
            (key.to_owned(), LABEL_COLOR),
        ]
    })
    .collect();
    let _bound = spawn_specimen_table_rows(commands, table, &GESTURES_TABLE, &values);
    parent
}

// ---------------------------------------------------------------------------
// The list.
// ---------------------------------------------------------------------------

/// The view rebuild's inputs, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct GesturesSources<'w, 's> {
    /// The inventory the gestures live in.
    model: Option<Res<'w, InventoryModel>>,
    /// The runtime, for what is active, loaded and playing.
    manager: Option<Res<'w, GestureManager>>,
    /// The settings, for Show active only.
    settings: Option<Res<'w, ViewerSettings>>,
    /// The "(Playing)" suffix.
    translator: Translator<'w>,
    /// The filter field.
    fields: Query<'w, 's, &'static EditableText>,
}

/// Rebuild the rows when anything they show moved, keeping the selection on
/// the gestures it was on.
fn rebuild_gestures_view(
    sources: GesturesSources,
    ui: Option<Res<GesturesUi>>,
    mut view: ResMut<GesturesView>,
    mut selected: ResMut<SelectedGestures>,
    mut tables: Query<&mut TableState>,
    mut lists: Query<&mut VirtualList>,
) {
    let (Some(ui), Some(model)) = (ui, sources.model.as_deref()) else {
        return;
    };
    let Ok(mut table) = tables.get_mut(ui.table) else {
        return;
    };
    // The selection as the table holds it now, by gesture.
    let picked: Vec<InventoryKey> = table
        .selected()
        .iter()
        .filter_map(|index| view.rows.get(*index).map(|row| row.item_id))
        .collect();
    if picked != selected.0 {
        selected.0 = picked;
    }
    let (sort_revision, keys) = table.sort_stamp();
    let gesture_list = gesture_sources(model, sources.manager.as_deref());
    let filter = sources
        .fields
        .get(ui.filter)
        .map(|field| field.value().to_string())
        .unwrap_or_default();
    let only_active = active_only(sources.settings.as_deref());
    let stamp = (gesture_list, filter, only_active, sort_revision);
    if view.built.as_ref() == Some(&stamp) {
        return;
    }
    let playing = sources.translator.get("gestures-playing");
    let mut rows = gesture_rows(&stamp.0, &stamp.1, only_active, &playing);
    sort_gesture_rows(&mut rows, &keys);
    let indices: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter(|(_index, row)| selected.0.contains(&row.item_id))
        .map(|(index, _row)| index)
        .collect();
    let anchor = indices.first().copied();
    table.set_selection(indices, anchor);
    view.rows = rows;
    view.built = Some(stamp);
    if let Ok(mut list) = lists.get_mut(ui.viewport) {
        list.item_count = view.rows.len();
    }
}

/// Grey the buttons that have nothing to act on, and name Play / Stop and
/// Activate / Deactivate after what they would do.
fn sync_gestures_buttons(
    ui: Option<Res<GesturesUi>>,
    view: Res<GesturesView>,
    selected: Res<SelectedGestures>,
    settings: Option<Res<ViewerSettings>>,
    disabled: DisabledButtons,
    mut labels: Query<&mut Translated>,
    mut commands: Commands,
) {
    let Some(ui) = ui else {
        return;
    };
    let enabled = gestures_enabled(settings.as_deref());
    let rows: Vec<&GestureRow> = selected_rows(&view, &selected);
    let any = !rows.is_empty();
    for (button, entity) in &ui.buttons {
        let on = enabled
            && match button {
                GesturesButton::New => true,
                GesturesButton::Activate
                | GesturesButton::Play
                | GesturesButton::Edit
                | GesturesButton::Delete => any,
            };
        set_action_button_enabled(&mut commands, &disabled, *entity, on);
    }
    let play_key = if rows.first().is_some_and(|row| row.playing) {
        "gestures-stop"
    } else {
        "gestures-play"
    };
    let activate_key = if any && !activates(&rows) {
        "gestures-deactivate"
    } else {
        "gestures-activate"
    };
    for (entity, key) in [(ui.play_label, play_key), (ui.activate_label, activate_key)] {
        if let Ok(mut label) = labels.get_mut(entity)
            && label.key() != key
        {
            *label = Translated::new(key);
        }
    }
}

/// The selected rows, in table order.
fn selected_rows<'view>(
    view: &'view GesturesView,
    selected: &SelectedGestures,
) -> Vec<&'view GestureRow> {
    view.rows
        .iter()
        .filter(|row| selected.0.contains(&row.item_id))
        .collect()
}

/// Build the cells of each freshly pooled row and attach its press observer.
fn populate_gesture_rows(
    mut commands: Commands,
    ui: Option<Res<GesturesUi>>,
    new_rows: Query<(Entity, &ChildOf), Added<VirtualRow>>,
) {
    let Some(ui) = ui else {
        return;
    };
    for (row_entity, child_of) in &new_rows {
        if child_of.parent() != ui.viewport {
            continue;
        }
        let _cells = spawn_table_row(&mut commands, row_entity, ui.table, &GESTURES_TABLE);
        commands
            .entity(row_entity)
            .insert(BoundGesture(None))
            .observe(on_gesture_row_press);
    }
}

/// The cells a table row is painted into, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct GestureCells<'w, 's> {
    /// The pooled rows and what each shows.
    rows: Query<
        'w,
        's,
        (
            Entity,
            Ref<'static, VirtualRow>,
            &'static ChildOf,
            &'static TableRowCells,
            &'static mut BoundGesture,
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

/// Bind each pooled row to the gesture it now shows.
fn bind_gesture_rows(
    view: Res<GesturesView>,
    ui: Option<Res<GesturesUi>>,
    tables: Query<Ref<TableState>>,
    translator: Translator,
    mut cells: GestureCells,
) {
    let Some(ui) = ui else {
        return;
    };
    let Ok(table) = tables.get(ui.table) else {
        return;
    };
    let refresh_all = view.is_changed() || table.is_changed();
    let mark = translator.get("gestures-active-mark");
    for (row_entity, row, child_of, row_cells, mut bound) in &mut cells.rows {
        if child_of.parent() != ui.viewport || (!refresh_all && !row.is_changed()) {
            continue;
        }
        let data = row.index.and_then(|index| view.rows.get(index));
        bound.0 = data.map(|data| data.item_id);
        let values: [(usize, String); 4] = data.map_or_else(
            || {
                [
                    (COL_ACTIVE, String::new()),
                    (COL_NAME, String::new()),
                    (COL_TRIGGER, String::new()),
                    (COL_KEY, String::new()),
                ]
            },
            |data| {
                [
                    (
                        COL_ACTIVE,
                        if data.active {
                            mark.clone()
                        } else {
                            String::new()
                        },
                    ),
                    (COL_NAME, data.name.clone()),
                    (COL_TRIGGER, data.trigger.clone()),
                    (COL_KEY, data.key.clone()),
                ]
            },
        );
        for (column, value) in values {
            if let Some(cell) = row_cells.cell(column) {
                set_table_cell(&mut cells.texts, cell, &value, LABEL_COLOR);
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

// ---------------------------------------------------------------------------
// Presses and actions.
// ---------------------------------------------------------------------------

/// What a press on a row reaches, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct RowPressCx<'w> {
    /// The window's controls.
    ui: Option<Res<'w, GesturesUi>>,
    /// The rows.
    view: Option<Res<'w, GesturesView>>,
    /// The selection the menu acts on.
    selected: Option<Res<'w, SelectedGestures>>,
    /// What was copied.
    copied: Option<Res<'w, CopiedGestures>>,
    /// The double click.
    tracker: Option<ResMut<'w, RowClickTracker>>,
    /// The keyboard focus.
    focus: Option<ResMut<'w, InputFocus>>,
    /// The menu a secondary press opens.
    menus: Option<ResMut<'w, Messages<OpenContextMenu>>>,
    /// The play a double click asks for.
    plays: Option<ResMut<'w, Messages<PlayGesture>>>,
}

/// A press on a row: a primary double click plays the gesture; a secondary
/// press opens the gear menu over the selection (the table's own observer
/// selects the row).
fn on_gesture_row_press(
    press: On<PointerPress>,
    rows: Query<&BoundGesture>,
    double_click: DoubleClickWindow,
    cx: RowPressCx,
) {
    let RowPressCx {
        ui,
        view,
        selected,
        copied,
        tracker,
        focus,
        menus,
        plays,
    } = cx;
    let Ok(BoundGesture(Some(item))) = rows.get(press.entity).copied() else {
        return;
    };
    if let (Some(ui), Some(mut focus)) = (ui.as_deref(), focus) {
        focus.set(ui.viewport, FocusCause::Navigated);
    }
    match press.button {
        PointerButton::Primary => {
            let Some(mut tracker) = tracker else {
                return;
            };
            let now = double_click.now_secs();
            if tracker.item == Some(item) && double_click.holds(now - tracker.at) {
                tracker.item = None;
                let asset = view
                    .as_deref()
                    .and_then(|view| view.rows.iter().find(|row| row.item_id == item))
                    .map(|row| row.asset_id);
                if let (Some(mut plays), Some(asset)) = (plays, asset) {
                    plays.write(PlayGesture {
                        item_id: item,
                        asset_id: AssetKey::from(asset),
                    });
                } else {
                    warn!("gestures: nothing plays a gesture here");
                }
            } else {
                tracker.item = Some(item);
                tracker.at = now;
            }
        }
        PointerButton::Secondary => {
            let (Some(view), Some(selected)) = (view, selected) else {
                return;
            };
            // The press over an unselected row acts on that row: the table
            // selects it this frame, after this observer has run.
            let mut rows: Vec<&GestureRow> = selected_rows(&view, &selected);
            if !rows.iter().any(|row| row.item_id == item) {
                rows = view.rows.iter().filter(|row| row.item_id == item).collect();
            }
            let mut conditions = Vec::new();
            if rows.len() == 1 {
                conditions.push(COND_SINGLE);
                if rows.first().is_some_and(|row| row.modifiable) {
                    conditions.push(COND_RENAMABLE);
                }
            }
            if copied.is_some_and(|copied| !copied.0.is_empty()) {
                conditions.push(COND_PASTABLE);
            }
            let Some(mut menus) = menus else {
                warn!("gestures: no context menu here");
                return;
            };
            menus.write(OpenContextMenu {
                menu: &GESTURES_MENU,
                at: press.pointer.position,
                element: GESTURES_ELEMENT,
                conditions,
            });
        }
        PointerButton::Middle => {}
    }
}

/// A press on one of the bottom buttons: queue it.
fn on_gestures_button(
    mut press: On<PointerPress>,
    buttons: Query<&GesturesButton>,
    disabled: DisabledButtons,
    presses: Option<ResMut<GesturesPresses>>,
) {
    if press.button != PointerButton::Primary || disabled.contains(press.entity) {
        return;
    }
    let Ok(button) = buttons.get(press.entity).copied() else {
        return;
    };
    press.propagate(false);
    if let Some(mut presses) = presses {
        presses.0.push(button);
    }
}

/// Turn the queued button presses into the window's actions.
fn handle_gestures_presses(
    mut presses: ResMut<GesturesPresses>,
    mut actions: MessageWriter<UiAction>,
) {
    for button in presses.0.drain(..) {
        actions.write(UiAction {
            element: GESTURES_ELEMENT,
            action: button.action(),
        });
    }
}

/// What the window's actions write, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct GesturesOut<'w> {
    /// The wire.
    commands: MessageWriter<'w, SlCommand>,
    /// The editor an Edit opens.
    opens: MessageWriter<'w, OpenGesture>,
    /// Play / Stop.
    plays: MessageWriter<'w, PlayGesture>,
    /// The rename prompt.
    notify: MessageWriter<'w, ShowNotification>,
    /// The system clipboard Copy UUID fills, absent headless.
    clipboard: Option<ResMut<'w, bevy::clipboard::Clipboard>>,
}

/// What the window's actions keep, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct GesturesStash<'w> {
    /// What Copy put aside.
    copied: ResMut<'w, CopiedGestures>,
    /// The rename on its prompt.
    rename: ResMut<'w, PendingRename>,
    /// The new gestures on their way.
    created: ResMut<'w, PendingNewGestures>,
}

/// Carry out the window's actions on the selection — the buttons' and the
/// gear menu's.
fn handle_gestures_actions(
    mut actions: MessageReader<UiAction>,
    view: Res<GesturesView>,
    selected: Res<SelectedGestures>,
    model: Option<Res<InventoryModel>>,
    identity: Option<Res<SlIdentity>>,
    mut out: GesturesOut,
    mut stash: GesturesStash,
) {
    let Some(model) = model else {
        actions.clear();
        return;
    };
    for action in actions.read() {
        if action.element != GESTURES_ELEMENT {
            continue;
        }
        let rows = selected_rows(&view, &selected);
        match action.action {
            "new" => {
                let Some(folder) = model
                    .folder_by_type(FolderType::Gesture)
                    .or_else(|| model.agent_root())
                else {
                    warn!("gestures: no Gestures folder to make a gesture in");
                    continue;
                };
                out.commands
                    .write(SlCommand(Command::CreateInventoryItem(NewInventoryItem {
                        folder_id: folder,
                        next_owner_mask: Permissions::DEFAULT_NEXT_OWNER,
                        asset_type: AssetType::Gesture,
                        inv_type: InventoryType::Gesture,
                        name: NEW_GESTURE_NAME.to_owned(),
                        ..NewInventoryItem::default()
                    })));
                query_folder_page(folder, &mut out.commands);
                stash.created.0 = stash.created.0.saturating_add(1);
            }
            "activate" => {
                if rows.is_empty() {
                    continue;
                }
                if activates(&rows) {
                    let gestures: Vec<GestureActivation> = rows
                        .iter()
                        .filter(|row| !row.active)
                        .map(|row| GestureActivation {
                            item_id: row.item_id,
                            asset_id: row.asset_id,
                        })
                        .collect();
                    out.commands
                        .write(SlCommand(Command::ActivateGestures { gestures }));
                } else {
                    let item_ids = rows.iter().map(|row| row.item_id).collect();
                    deactivate_gestures(&model, item_ids, &mut out.commands);
                }
            }
            "play" => {
                if let Some(row) = rows.first() {
                    out.plays.write(PlayGesture {
                        item_id: row.item_id,
                        asset_id: AssetKey::from(row.asset_id),
                    });
                }
            }
            "edit" => {
                for row in &rows {
                    out.opens.write(OpenGesture {
                        name: row.item_name.clone(),
                        asset_id: row.asset_id,
                        editable: row.modifiable,
                        source: NotecardSource::Agent {
                            item_id: row.item_id,
                        },
                    });
                }
            }
            "delete" => {
                let Some(trash) = model.folder_by_type(FolderType::Trash) else {
                    warn!("gestures: no Trash to move the gestures to");
                    continue;
                };
                let active: Vec<InventoryKey> = rows
                    .iter()
                    .filter(|row| row.active)
                    .map(|row| row.item_id)
                    .collect();
                if !active.is_empty() {
                    deactivate_gestures(&model, active, &mut out.commands);
                }
                for row in &rows {
                    let Some(item) = model.find_item(row.item_id) else {
                        continue;
                    };
                    out.commands.write(SlCommand(Command::MoveInventoryItem {
                        item_id: row.item_id,
                        folder_id: trash,
                        new_name: String::new(),
                    }));
                    query_folder_page(item.folder_id, &mut out.commands);
                }
                query_folder_page(trash, &mut out.commands);
            }
            "rename" => {
                let [row] = rows.as_slice() else {
                    continue;
                };
                stash.rename.0 = Some(row.item_id);
                out.notify.write(
                    ShowNotification::new(RENAME_GESTURE.name()).arg("NAME", &row.item_name),
                );
            }
            "copy" => {
                stash.copied.0 = rows.iter().map(|row| row.item_id).collect();
            }
            "paste" => {
                let (Some(folder), Some(agent)) = (
                    model.folder_by_type(FolderType::Gesture),
                    identity.as_deref().and_then(|identity| identity.agent_id),
                ) else {
                    continue;
                };
                for item_id in &stash.copied.0 {
                    let Some(item) = model.find_item(*item_id) else {
                        continue;
                    };
                    out.commands.write(SlCommand(Command::CopyInventoryItem {
                        old_agent_id: agent,
                        old_item_id: *item_id,
                        new_folder_id: folder,
                        new_name: copy_name(&item.name),
                    }));
                }
                query_folder_page(folder, &mut out.commands);
            }
            "copy-uuid" => {
                let [row] = rows.as_slice() else {
                    continue;
                };
                if let Some(clipboard) = out.clipboard.as_mut()
                    && let Err(error) = clipboard.set_text(row.asset_id.to_string())
                {
                    warn!("gestures: could not copy the UUID: {error}");
                }
            }
            "save-to-outfit" => {
                for row in &rows {
                    if let Some(item) = model.find_item(row.item_id) {
                        link_into_current_outfit(&model, item, &mut out.commands);
                    }
                }
            }
            _other => {}
        }
    }
}

/// The name Paste gives a copy (`copy_name`: `Copy of [COPY_NAME]`).
#[must_use]
pub fn copy_name(name: &str) -> String {
    format!("Copy of {name}")
}

/// Carry out an answered rename: an OK with a name renames the item.
fn answer_rename(
    mut responses: MessageReader<NotificationResponse>,
    mut pending: ResMut<PendingRename>,
    model: Option<Res<InventoryModel>>,
    mut commands: MessageWriter<SlCommand>,
) {
    for response in responses.read() {
        if !response.is_for(RENAME_GESTURE) {
            continue;
        }
        let Some(item_id) = pending.0.take() else {
            continue;
        };
        if response.answer(RENAME_GESTURE) != Some(OkCancel::Ok) {
            continue;
        }
        let Some(name) = response
            .input
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
        else {
            continue;
        };
        let Some(item) = model.as_deref().and_then(|model| model.find_item(item_id)) else {
            continue;
        };
        commands.write(SlCommand(Command::MoveInventoryItem {
            item_id,
            folder_id: item.folder_id,
            new_name: name.to_owned(),
        }));
        query_folder_page(item.folder_id, &mut commands);
    }
}

/// Open a gesture + made in the editor once the grid names it
/// (`onClickNew`'s callback).
fn open_created_gestures(
    mut events: MessageReader<SlEvent>,
    mut pending: ResMut<PendingNewGestures>,
    mut opens: MessageWriter<OpenGesture>,
) {
    for event in events.read() {
        if pending.0 == 0 {
            events.clear();
            return;
        }
        let SlSessionEvent::InventoryItemCreated { item, .. } = &event.0 else {
            continue;
        };
        if i32::from(item.item_type) != AssetType::Gesture.to_code()
            || item.name != NEW_GESTURE_NAME
        {
            continue;
        }
        pending.0 = pending.0.saturating_sub(1);
        opens.write(OpenGesture {
            name: item.name.clone(),
            asset_id: item.asset_id,
            editable: true,
            source: NotecardSource::Agent {
                item_id: item.item_id,
            },
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{GestureSource, activates, copy_name, gesture_rows, sort_gesture_rows};
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{GestureKey, InventoryKey, Uuid};

    /// A gesture named `name`, active or not, with `loaded` its trigger and key.
    fn source(
        id: u128,
        name: &str,
        active: bool,
        loaded: Option<(&str, u8, u32)>,
    ) -> GestureSource {
        GestureSource {
            item_id: InventoryKey::from(Uuid::from_u128(id)),
            asset_id: Uuid::from_u128(id.saturating_add(100)),
            name: name.to_owned(),
            active,
            playing: false,
            loaded: loaded.map(|(trigger, key, mask)| (trigger.to_owned(), GestureKey(key), mask)),
            modifiable: true,
        }
    }

    /// The rows show the trigger and the chord, `---` for no key, and the
    /// playing suffix.
    #[test]
    fn rows_show_what_the_reference_shows() {
        let mut playing = source(1, "Wave", true, Some(("/wave", 0xA2, 1)));
        playing.playing = true;
        let sources = vec![
            playing,
            source(2, "Hello", true, Some(("/hi", 0xFF, 0))),
            source(3, "Dance", false, None),
        ];
        let rows = gesture_rows(&sources, "", false, "(Playing)");
        let cells: Vec<(&str, &str, &str)> = rows
            .iter()
            .map(|row| (row.name.as_str(), row.trigger.as_str(), row.key.as_str()))
            .collect();
        assert_eq!(
            cells,
            vec![
                ("Wave (Playing)", "/wave", "Ctrl+F2"),
                ("Hello", "/hi", "---"),
                ("Dance", "", "---"),
            ]
        );
    }

    /// Show active only and the filter narrow the list.
    #[test]
    fn the_list_filters() {
        let sources = vec![
            source(1, "Wave", true, None),
            source(2, "Wave Back", false, None),
            source(3, "Dance", false, None),
        ];
        let names = |rows: Vec<super::GestureRow>| -> Vec<String> {
            rows.into_iter().map(|row| row.name).collect()
        };
        assert_eq!(names(gesture_rows(&sources, "", true, "")), vec!["Wave"]);
        assert_eq!(
            names(gesture_rows(&sources, "WAVE", false, "")),
            vec!["Wave", "Wave Back"]
        );
    }

    /// No key sorts last on the key column; the active ones first on the mark.
    #[test]
    fn rows_sort_by_their_columns() {
        let sources = vec![
            source(1, "B", false, None),
            source(2, "A", true, Some(("", 0xA2, 0))),
            source(3, "C", true, Some(("", 0xA1, 0))),
        ];
        let mut rows = gesture_rows(&sources, "", false, "");
        sort_gesture_rows(&mut rows, &[("key", true)]);
        let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, vec!["C", "A", "B"]);
        sort_gesture_rows(&mut rows, &[("active", true)]);
        let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, vec!["A", "C", "B"]);
    }

    /// Activate turns a mixed selection on, an all-active one off.
    #[test]
    fn activate_follows_the_selection() {
        let rows = gesture_rows(
            &[source(1, "A", true, None), source(2, "B", false, None)],
            "",
            false,
            "",
        );
        let all: Vec<&super::GestureRow> = rows.iter().collect();
        assert!(activates(&all));
        let active: Vec<&super::GestureRow> = rows.iter().filter(|row| row.active).collect();
        assert!(!activates(&active));
    }

    /// A pasted gesture is a "Copy of" its name.
    #[test]
    fn a_paste_is_a_copy_of() {
        assert_eq!(copy_name("Wave"), "Copy of Wave");
    }
}
