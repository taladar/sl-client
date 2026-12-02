//! The **My Environments** library (`viewer-environment-my-environments`):
//! every settings asset in inventory, filterable, with the actions that apply
//! one, edit it, rename it or throw it away.
//!
//! The reference's `LLFloaterMyEnvironment`: a filter row of three kind
//! checkboxes over a name filter, the list, and a bottom row with the creators
//! and the trash. Its per-row actions live in `menu_settings_gear.xml`, which is
//! the context menu here.
//!
//! # The list is flat, and that is the collector's shape
//!
//! The reference embeds an `asset_filtered_inv_panel` — the inventory *tree*,
//! filtered to settings items — so its rows sit under their folders and it has a
//! **Show All Folders** toggle for the empty ones. This window lists
//! [`SettingsIndex`] instead, which is the reference's *other* settings
//! collector (`FSSettingsCollector`, the one Quick Preferences' three combos are
//! filled from): every settings item in the whole inventory, agent tree and
//! Library both, outside the Trash and Marketplace Listings, de-duplicated by
//! **asset** id and kept in name order.
//!
//! That is a deliberate divergence, and it costs one thing and buys another. It
//! costs the folder hierarchy — so each row carries a **Where** cell naming the
//! folder it came from, prefixed *Library* for a Library item, which is the
//! context the tree would have given by position. It buys the de-duplication:
//! two items of one asset are one row, which is what a library of environments
//! is actually for, and it buys one collector for the whole viewer rather than a
//! second walk that could disagree with the combos about what exists.
//!
//! # What a row's actions do
//!
//! - **Edit** opens the settings editor for the row's kind — the same
//!   [`OpenSettingsEditor`] the inventory's Open sends, so there is one route
//!   into those windows, and one for each of the three kinds: a sky or water
//!   frame in the fixed editors, a day cycle in its own.
//! - **Apply Only To Myself** is the reference's `PARAMETER_LOCAL`: a
//!   [`LocalEnvironmentPick`], which fetches the asset and installs it in the
//!   **local** environment layer once it decodes. The window never touches the
//!   asset store itself, and two surfaces asking for the same asset is one fetch.
//!   This is the only entry an object holding `@setenv` takes away, which is why
//!   the restriction is on the *action* rather than on the window: renaming a
//!   sky you own is not something a collar holding the sky has a say in.
//! - **Rename** and **Delete** are the inventory operations, spelled the way the
//!   inventory floater spells them: a rename is a `MoveInventoryItem` into the
//!   same folder under a new name, and a delete is a `MoveInventoryItem` into the
//!   Trash — after the reference's `DeleteItems` confirmation.
//! - **New Sky** / **New Water** / **New Day Cycle** mint an item through
//!   [`new_settings_item`], the same function the inventory's create menus call.
//!
//! # Not here
//!
//! - **Apply To Parcel / Apply To Region.** Publishing an environment to land is
//!   the region / parcel environment panel's job
//!   ([[viewer-region-environment-panel]]), which owns the permission tests the
//!   reference guards those two entries with (`canAgentUpdateRegionEnvironment`
//!   / `canAgentUpdateParcelEnvironment`) and the altitude-track scoping that
//!   goes with them. Offering the verb here without those tests would be an
//!   entry that fails on most land.
//! - **Copy / Paste.** The reference's gear menu forwards them to the inventory
//!   panel's own clipboard, which this window is not hosting one of.
//!
//! Reference (Firestorm, read-only): `llfloatermyenvironment.cpp`,
//! `floater_my_environments.xml`, `menu_settings_gear.xml`,
//! `menu_settings_add.xml`.

use bevy::ecs::system::RunSystemOnce as _;
use bevy::input_focus::tab_navigation::TabIndex;
use bevy::input_focus::{FocusCause, InputFocus};
use bevy::prelude::*;
use bevy::text::EditableText;
use bevy::ui::Checked;
use bevy::ui_widgets::ValueChange;
use sl_client_bevy::{
    AssetKey, Command, FolderType, InventoryKey, Permissions, SettingsKind, SlCommand,
};
use sl_viewer_intents::{OpenSettingsEditor, PendingSettingsCreations, SettingsItemCreated};
use sl_viewer_inventory::inventory::{InventoryModel, query_folder_page};
use sl_viewer_inventory::inventory_actions::{SettingsInventorySupport, new_settings_item};
use sl_viewer_inventory::settings_index::SettingsIndex;
use sl_viewer_notifications::{NotificationResponse, ShowNotification, TemplateRef, YesNo};
use sl_viewer_settings::ViewerSettings;
use sl_viewer_ui_core::i18n::{TransArgs, Translated, Translator};
use sl_viewer_ui_core::semantic::LabelledBy;
use sl_viewer_ui_core::ui::{UiRoot, UiScaffoldSystems, column, row};
use sl_viewer_ui_core::ui_element::UiAction;
use sl_viewer_ui_core::ui_font::UiFont;
use sl_viewer_ui_core::ui_spawn::{self, ButtonSpec, UiLabel};
use sl_viewer_ui_core::virtual_list::{VirtualList, VirtualRow, layout_virtual_lists};
use sl_viewer_ui_widgets::floater::{
    DeferredFloaterContent, FloaterCaps, FloaterHandle, FloaterSpec, floater_shown, spawn_floater,
};
use sl_viewer_ui_widgets::menu::{MenuCommand, MenuDef, MenuItemDef, OpenContextMenu};
use sl_viewer_ui_widgets::ui_checkbox::{CheckboxSpec, spawn_checkbox};
use sl_viewer_ui_widgets::ui_search::{SearchFieldSpec, spawn_search_field};
use sl_viewer_ui_widgets::ui_table::{
    SpecimenTable, TableAlign, TableColumn, TableColumnKind, TableColumnWidth, TableRowCells,
    TableSelectionMode, TableSortDefault, TableSpec, TableState, register_table_settings,
    set_table_cell, spawn_specimen_table_rows, spawn_table, spawn_table_row,
};
use sl_viewer_ui_widgets::ui_text_input::{TextInputKind, TextInputSpec, spawn_text_input};
use sl_viewer_world_api::rlv::{RlvSession, can_change_environment};
use sl_viewer_world_scene::environment::LocalEnvironmentPick;

use crate::settings_list::{
    FILTER_KINDS, SettingsListFilters, SettingsListRow, kind_element, kind_key, location_text,
    project, sort_rows, total,
};
use crate::style::{ACTION_BACKGROUND, DIM_LABEL_COLOR, FONT_SIZE, LABEL_COLOR, ROW_HEIGHT};
use bevy_flair::style::components::ClassList;
use sl_viewer_ui_core::skin::{
    DisabledButtons, SELECTED_CLASS, TEXT_CLASS, set_action_button_enabled, set_state_class,
    set_state_class_on, text_role,
};

/// The floater's stable id.
pub const MY_ENVIRONMENTS_FLOATER_ID: &str = "my-environments";

/// The `element` this window's menu actions are attributed to.
const MY_ENVIRONMENTS_ELEMENT: &str = "my-environments";

/// The settings section the table's sort and column widths persist under.
const MY_ENVIRONMENTS_SECTION: &[&str] = &["ui", "my-environments"];

/// Column index of the settings kind.
const COL_KIND: usize = 0;

/// Column index of the item's name.
const COL_NAME: usize = 1;

/// Column index of where the item lives.
const COL_WHERE: usize = 2;

/// The kinds this viewer can mint from nothing, in the add row's order — all
/// three, since the day-cycle editor exists to open the third with.
const CREATABLE_KINDS: [SettingsKind; 3] = [
    SettingsKind::Sky,
    SettingsKind::Water,
    SettingsKind::DayCycle,
];

// --- Table ----------------------------------------------------------------

/// The library table: the kind beside the name and where it came from, sorted
/// by name ascending — which is the order [`SettingsIndex`] already keeps, and
/// the reference's own default.
static MY_ENVIRONMENTS_TABLE: TableSpec = TableSpec {
    element: MY_ENVIRONMENTS_ELEMENT,
    // Module-owned: the selection keys on the *item*, so it survives a re-sort
    // and the virtualized row recycling.
    selection: TableSelectionMode::None,
    columns: &[
        TableColumn {
            header_key: "my-environments-col-kind",
            token: "kind",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Fixed { default: 84.0 },
            align: TableAlign::Start,
            sortable: true,
        },
        TableColumn {
            header_key: "my-environments-col-name",
            token: "name",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Flex(1.0),
            align: TableAlign::Start,
            sortable: true,
        },
        TableColumn {
            header_key: "my-environments-col-where",
            token: "where",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Flex(1.0),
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
    sort_setting: Some("MyEnvironmentsSortOrder"),
    widths_setting: Some("MyEnvironmentsColumnWidths"),
};

// --- Context menu ---------------------------------------------------------

/// Condition: the pressed row's item may be written to — the owner modify bit,
/// and not the read-only Library.
const COND_MODIFIABLE: &str = "my-environments-modifiable";

/// The confirmation before moving the selected settings item into the Trash —
/// the reference's `DeleteItems`, whose buttons really are named `Yes` / `No`.
const DELETE_ITEMS: TemplateRef<YesNo> = TemplateRef::new("DeleteItems");

/// The per-row menu — the reference's `menu_settings_gear`.
static MY_ENVIRONMENTS_MENU: MenuDef = MenuDef {
    label_key: "menu-my-env-environment",
    items: &[
        MenuItemDef::Command(MenuCommand::new("menu-my-env-edit", "edit")),
        MenuItemDef::Separator,
        MenuItemDef::Command(MenuCommand::new(
            "menu-my-env-apply-only-to-myself",
            "apply-local",
        )),
        MenuItemDef::Separator,
        MenuItemDef::Command(MenuCommand::new("menu-my-env-copy-uuid", "copy-uuid")),
        MenuItemDef::Command(
            MenuCommand::new("menu-my-env-delete", "delete").enabled_when(COND_MODIFIABLE),
        ),
    ],
};

// --- Resources ------------------------------------------------------------

/// The list's live view state.
#[derive(Resource, Debug, Default)]
struct MyEnvironmentsView {
    /// The rows, in table order.
    rows: Vec<SettingsListRow>,
    /// How many settings assets exist at all, for the count line.
    total: usize,
    /// The filters the rows were built with.
    built_filters: Option<SettingsListFilters>,
    /// The index the rows were built from.
    built_index: Option<SettingsIndex>,
    /// The table sort revision they were ordered at.
    built_sort_revision: u64,
    /// Whether anything has been projected yet.
    built: bool,
}

/// The selected row, keyed by item so it survives a re-sort and the row pool.
#[derive(Resource, Debug, Default)]
struct SelectedEnvironment(Option<InventoryKey>);

/// The row the open context menu targets.
#[derive(Resource, Debug, Default)]
struct MyEnvironmentsMenuTarget(Option<InventoryKey>);

/// How many creations this window has asked for and not yet seen land.
///
/// The kind and the item come back on [`SettingsItemCreated`], which the
/// inventory publishes in the order the creations were asked for — so a count is
/// enough here, and "the next one is mine" is true because there is exactly one
/// queue behind it.
#[derive(Resource, Debug, Default)]
struct PendingEnvironmentCreations(usize);

/// Set when the selection was moved by something other than a click, so the
/// list has to be scrolled to it once a row for it exists.
///
/// A separate flag rather than scrolling where the selection is set, because at
/// that moment there is no row: the item was created a frame ago and the index
/// has not been rebuilt around it yet.
#[derive(Resource, Debug, Default)]
struct ScrollToSelection(bool);

/// The delete waiting on the reference's `DeleteItems` confirmation.
///
/// Only one at a time, and the response is only acted on while one is
/// outstanding — the notification reply carries the template name rather than
/// the raise's own id, so this is what tells our confirmation from anybody
/// else's.
#[derive(Resource, Debug, Default)]
struct PendingEnvironmentDelete(Option<InventoryKey>);

/// The window's retained entities.
#[derive(Resource, Debug)]
struct MyEnvironmentsUi {
    /// The table root, carrying its [`TableState`].
    table: Entity,
    /// The virtualized viewport.
    viewport: Entity,
    /// The name-filter field's [`EditableText`].
    filter_field: Entity,
    /// The rename field's [`EditableText`].
    rename_field: Entity,
    /// The count / status line.
    status_text: Entity,
}

/// The row a pooled list row currently presents.
#[derive(Component, Debug, Clone, Copy, Default)]
struct BoundEnvironment(Option<InventoryKey>);

/// A kind checkbox, naming which of [`FILTER_KINDS`] it toggles.
#[derive(Component, Debug, Clone, Copy)]
struct KindFilterCheckbox(usize);

/// What a bottom-row button does.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum MyEnvironmentsButton {
    /// Mint a fresh settings item of this kind.
    New(SettingsKind),
    /// Rename the selected item to whatever the rename field holds.
    Rename,
    /// Throw the selected item away, after the confirmation.
    Delete,
}

impl MyEnvironmentsButton {
    /// The Fluent key for this button's label.
    const fn label_key(self) -> &'static str {
        match self {
            Self::New(SettingsKind::Sky) => "my-environments-new-sky",
            Self::New(SettingsKind::Water) => "my-environments-new-water",
            Self::New(SettingsKind::DayCycle) => "my-environments-new-day-cycle",
            Self::Rename => "my-environments-rename",
            Self::Delete => "my-environments-delete",
        }
    }

    /// The button's element-id tail.
    const fn slug(self) -> &'static str {
        match self {
            Self::New(SettingsKind::Sky) => "new-sky",
            Self::New(SettingsKind::Water) => "new-water",
            Self::New(SettingsKind::DayCycle) => "new-day-cycle",
            Self::Rename => "rename",
            Self::Delete => "delete",
        }
    }
}

// --- Plugin ---------------------------------------------------------------

/// The My Environments window: its view state, its deferred content and the
/// action wiring.
#[derive(Debug, Clone, Copy, Default)]
pub struct MyEnvironmentsPlugin;

impl Plugin for MyEnvironmentsPlugin {
    fn build(&self, app: &mut App) {
        // The shared filter type is *this* window's resource: it is the only
        // surface whose filters the user drives. The picker fixes its own kind
        // and keeps its filters inside its per-window state, so the two cannot
        // collide over it.
        app.init_resource::<SettingsListFilters>()
            .init_resource::<MyEnvironmentsView>()
            .init_resource::<SelectedEnvironment>()
            .init_resource::<MyEnvironmentsMenuTarget>()
            .init_resource::<PendingEnvironmentDelete>()
            .init_resource::<PendingEnvironmentCreations>()
            .init_resource::<ScrollToSelection>()
            .init_resource::<PendingSettingsCreations>()
            .add_message::<SettingsItemCreated>()
            // Idempotent: the viewer's own plugins init both, but this window
            // must still stand up in a host that has neither (the gallery).
            .init_resource::<LocalEnvironmentPick>()
            .init_resource::<SettingsIndex>()
            // Idempotent likewise: the inventory's actions plugin owns it and
            // keeps it current from the capability map, but this window reads
            // it every frame and must stand up in a host that brought neither
            // (the gallery, where it reads "no settings grid" and the creators
            // are greyed — a true rendering of "no session").
            .init_resource::<SettingsInventorySupport>()
            .add_message::<CreateSettingsItem>()
            // The channels this window speaks over. Every one of them is
            // registered by whichever plugin *owns* it as well; registering them
            // here too (all idempotent) is what lets the window stand up in a
            // host that brought only some of them — and is the difference
            // between a dead button and a working one, since a `MessageWriter`
            // for an unregistered message is a system that never runs.
            .add_message::<UiAction>()
            .add_message::<OpenContextMenu>()
            .add_message::<OpenSettingsEditor>()
            .add_message::<ShowNotification>()
            .add_message::<NotificationResponse>()
            .add_systems(
                Startup,
                (
                    register_my_environments_settings,
                    spawn_my_environments_floater.after(UiScaffoldSystems::SpawnRoot),
                ),
            )
            .add_systems(
                Update,
                (
                    mirror_my_environments_filter,
                    rebuild_my_environments_view,
                    scroll_to_selected_environment,
                    seed_rename_field,
                    sync_my_environments_buttons,
                )
                    .chain()
                    .before(layout_virtual_lists)
                    .run_if(floater_shown(MY_ENVIRONMENTS_FLOATER_ID)),
            )
            .add_systems(
                Update,
                (populate_environment_rows, bind_environment_rows)
                    .chain()
                    .after(layout_virtual_lists)
                    .run_if(floater_shown(MY_ENVIRONMENTS_FLOATER_ID)),
            )
            // The two dispatchers run whether or not the window is on screen: a
            // delete confirmation can be answered after it has been closed.
            .add_systems(
                Update,
                (
                    handle_my_environments_actions,
                    confirm_environment_delete,
                    select_created_environment,
                    sync_kind_checkboxes,
                )
                    .chain(),
            );
    }
}

/// Register the table's sort / width persistence.
fn register_my_environments_settings(settings: Option<ResMut<ViewerSettings>>) {
    let Some(mut settings) = settings else {
        return;
    };
    register_table_settings(
        &mut settings,
        MY_ENVIRONMENTS_SECTION,
        &MY_ENVIRONMENTS_TABLE,
    );
}

// --- Floater --------------------------------------------------------------

/// The My Environments floater's [`FloaterSpec`] — shared with the `FLOATERS`
/// registry, so the swept window is the one the viewer spawns.
#[must_use]
pub fn my_environments_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: MY_ENVIRONMENTS_FLOATER_ID,
        title: "My Environments".to_owned(),
        position: Vec2::new(220.0, 160.0),
        default_size: Some(Vec2::new(520.0, 420.0)),
        min_size: Some(Vec2::new(340.0, 240.0)),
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
fn spawn_my_environments_floater(mut commands: Commands, root: Res<UiRoot>) {
    let handle = spawn_floater(&mut commands, root.0, my_environments_floater_spec());
    commands
        .entity(handle.title_text)
        .insert(Translated::new("my-environments-title"));
    let builder = commands.register_system(build_my_environments_content);
    commands
        .entity(handle.root)
        .insert(DeferredFloaterContent { builder, handle });
}

/// First-open content build: the filter row, the list, the rename row and the
/// bottom actions.
fn build_my_environments_content(In(handle): In<FloaterHandle>, mut commands: Commands) {
    let (_content, ui) = spawn_my_environments_content(&mut commands, handle.content, FONT_SIZE);
    commands.insert_resource(ui);
}

/// Build the window's content into `slot` with its text at `font_size` (the
/// list's own rows are the table spec's). Returns the content root and the
/// handles the window keeps. Shared by the live floater and its specimen.
fn spawn_my_environments_content(
    commands: &mut Commands,
    slot: Entity,
    font_size: f32,
) -> (Entity, MyEnvironmentsUi) {
    let content = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                min_height: Val::Px(0.0),
                padding: UiRect::all(Val::Px(6.0)),
                ..column(Val::Px(4.0))
            },
            Name::new("my-environments:content"),
            ChildOf(slot),
        ))
        .id();

    let filter_field = spawn_filter_row(commands, content, font_size);

    let table = spawn_table(commands, content, &MY_ENVIRONMENTS_TABLE, font_size);
    commands.entity(table.viewport).insert(TabIndex(4));

    let status_text = commands
        .spawn((
            Text::default(),
            UiFont::Sans.at(font_size),
            text_role(DIM_LABEL_COLOR),
            Node {
                flex_shrink: 0.0,
                padding: UiRect::axes(Val::Px(4.0), Val::Px(2.0)),
                ..default()
            },
            Pickable::IGNORE,
            Name::new("my-environments-status"),
            ChildOf(content),
        ))
        .id();

    let rename_field = spawn_rename_row(commands, content, font_size);
    spawn_action_row(commands, content, font_size);

    (
        content,
        MyEnvironmentsUi {
            table: table.root,
            viewport: table.viewport,
            filter_field,
            rename_field,
            status_text,
        },
    )
}

/// The filter row: the three kind checkboxes and the name filter under them, at
/// `font_size`. Returns the filter field's [`EditableText`] entity.
fn spawn_filter_row(commands: &mut Commands, parent: Entity, font_size: f32) -> Entity {
    let checks = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                ..row(Val::Px(10.0))
            },
            Name::new("my-environments-filters:row"),
            ChildOf(parent),
        ))
        .id();
    for (index, kind) in FILTER_KINDS.into_iter().enumerate() {
        spawn_kind_checkbox(commands, checks, index, kind, font_size);
    }

    let search = spawn_search_field(
        commands,
        parent,
        &SearchFieldSpec {
            tab_index: 3,
            font_size,
            min_width: 160.0,
            placeholder: "Filter Environments".to_owned(),
            search_glyph: true,
            ..SearchFieldSpec::new("my-environments-filter")
        },
    );
    if let Some(placeholder) = search.placeholder {
        commands
            .entity(placeholder)
            .insert(Translated::new("my-environments-filter-placeholder"));
    }
    search.field
}

/// One kind checkbox with its caption at `font_size`, ticked to start (all three
/// kinds show).
fn spawn_kind_checkbox(
    commands: &mut Commands,
    parent: Entity,
    index: usize,
    kind: SettingsKind,
    font_size: f32,
) {
    let checkbox = spawn_checkbox(
        commands,
        parent,
        &CheckboxSpec {
            element: kind_element(kind),
            label: kind_key(kind).to_owned(),
            tab_index: i32::try_from(index).unwrap_or(0),
            font_size,
            translate_label: true,
        },
    );
    commands
        .entity(checkbox.checkbox)
        .insert((Checked, KindFilterCheckbox(index)))
        .observe(on_kind_filter_toggle);
}

/// The rename row: a label, the field seeded from the selection, and the button
/// that commits it, at `font_size`. Returns the field's [`EditableText`] entity.
fn spawn_rename_row(commands: &mut Commands, parent: Entity, font_size: f32) -> Entity {
    let holder = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                ..row(Val::Px(6.0))
            },
            Name::new("my-environments-rename:row"),
            ChildOf(parent),
        ))
        .id();
    let label = commands
        .spawn((
            Text::default(),
            Translated::new("my-environments-name"),
            UiFont::Sans.at(font_size),
            text_role(LABEL_COLOR),
            Pickable::IGNORE,
            ChildOf(holder),
        ))
        .id();
    let field = spawn_text_input(
        commands,
        holder,
        &TextInputSpec {
            tab_index: 5,
            font_size,
            fill: true,
            max_characters: Some(63),
            ..TextInputSpec::new("my-environments-rename", TextInputKind::Line)
        },
    );
    // Named by the caption beside it.
    commands.entity(field).insert(LabelledBy(label));
    spawn_action_button(
        commands,
        holder,
        MyEnvironmentsButton::Rename,
        6,
        false,
        font_size,
    );
    field
}

/// The bottom action row: the creators, then the trash at the trailing edge —
/// the reference's `pnl_bottom` (its add menu flattened to its three entries,
/// and its gear menu moved onto the rows). Captions at `font_size`.
fn spawn_action_row(commands: &mut Commands, parent: Entity, font_size: f32) {
    let holder = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                // Long captions (or a large font) put the buttons on a second
                // line rather than past the window's edge.
                flex_wrap: FlexWrap::Wrap,
                row_gap: Val::Px(4.0),
                ..row(Val::Px(6.0))
            },
            Name::new("my-environments-actions:row"),
            ChildOf(parent),
        ))
        .id();
    let mut tab = 7;
    for kind in CREATABLE_KINDS {
        spawn_action_button(
            commands,
            holder,
            MyEnvironmentsButton::New(kind),
            tab,
            false,
            font_size,
        );
        tab = tab.saturating_add(1);
    }

    commands.spawn((
        Node {
            flex_grow: 1.0,
            ..default()
        },
        Pickable::IGNORE,
        ChildOf(holder),
    ));
    spawn_action_button(
        commands,
        holder,
        MyEnvironmentsButton::Delete,
        tab,
        false,
        font_size,
    );
}

/// One bottom-row button, its caption at `font_size`.
fn spawn_action_button(
    commands: &mut Commands,
    parent: Entity,
    button: MyEnvironmentsButton,
    tab: i32,
    disabled: bool,
    font_size: f32,
) -> Entity {
    let spawned = ui_spawn::spawn_button(
        commands,
        parent,
        ButtonSpec::flat(
            UiLabel::key(button.label_key()),
            format!("my-environments-{}:button", button.slug()),
        )
        .tab_index(tab)
        .colors(ACTION_BACKGROUND, ACTION_BACKGROUND)
        .label_color(LABEL_COLOR)
        .font_size(font_size)
        // The action-button class every environment window's buttons wear, and
        // the caption half of `.sk-action-button:disabled .sk-text`. The
        // marker itself goes on below when the button is born refused, so it
        // reads right on its first frame rather than waiting for the first
        // sync.
        .label_class(TEXT_CLASS)
        .no_wrap(),
    );
    if disabled {
        commands
            .entity(spawned.button)
            .insert(bevy::ui::InteractionDisabled);
    }
    commands
        .entity(spawned.button)
        .insert(button)
        .observe(on_my_environments_button);
    spawned.button
}

/// Grey the window's action buttons on a grid that cannot store a settings
/// asset — the reference's `refreshButtonStates`, whose `settings_ok` is
/// [`SettingsInventorySupport`] and gates the creators and the trash alike (a
/// delete rewrites the library the same grid holds).
///
/// The colours are written here because Bevy's `InteractionDisabled` is
/// advisory: it stops [`on_my_environments_button`] and paints nothing. Only
/// what changed is written, so a steady state costs nothing downstream.
fn sync_my_environments_buttons(
    mut commands: Commands,
    support: Res<SettingsInventorySupport>,
    buttons: Query<Entity, With<MyEnvironmentsButton>>,
    disabled: DisabledButtons,
) {
    let enabled = support.supported();
    for entity in &buttons {
        set_action_button_enabled(&mut commands, &disabled, entity, enabled);
    }
}

// --- View systems ---------------------------------------------------------

/// Keep the filter term in step with the search field.
fn mirror_my_environments_filter(
    ui: Option<Res<MyEnvironmentsUi>>,
    fields: Query<&EditableText>,
    mut filters: ResMut<SettingsListFilters>,
) {
    let Some(ui) = ui else {
        return;
    };
    let Ok(field) = fields.get(ui.filter_field) else {
        return;
    };
    let term = field.value().to_string();
    if filters.search != term {
        filters.search = term;
    }
}

/// The environment list's widgets, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the sortable header, the
/// virtualized viewport and the count line.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct EnvListWidgets<'w, 's> {
    /// The table header, for the sort the rows are ordered by.
    tables: Query<'w, 's, &'static TableState>,
    /// The virtualized viewport, whose item count the rows drive.
    lists: Query<'w, 's, &'static mut VirtualList>,
    /// The count line.
    texts: Query<'w, 's, &'static mut Text>,
}

/// What a press on an environment row moves, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the keyboard focus, the
/// selected row, and the menu target a right-click leaves behind.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct EnvRowPick<'w> {
    /// The keyboard focus, which the clicked viewport takes.
    focus: ResMut<'w, InputFocus>,
    /// The selected row.
    selected: ResMut<'w, SelectedEnvironment>,
    /// What a right-click leaves for the menu actions.
    target: ResMut<'w, MyEnvironmentsMenuTarget>,
}

/// What an environment action resolves against, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the built rows, the
/// inventory the items live in, the window's handles and its edit fields.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct EnvActionContext<'w, 's> {
    /// The built rows the target resolves in.
    view: Res<'w, MyEnvironmentsView>,
    /// The inventory model the items live in.
    model: Option<Res<'w, InventoryModel>>,
    /// The window's handles, absent before it is built.
    ui: Option<Res<'w, MyEnvironmentsUi>>,
    /// The window's edit fields, read on commit.
    fields: Query<'w, 's, &'static EditableText>,
}

/// What a freshly created environment lands in, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the creations still in
/// flight, the selection it becomes, the filters that have to admit it, and the
/// scroll that brings it into view.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct EnvSelectState<'w> {
    /// The creations still awaiting their item.
    pending: ResMut<'w, PendingEnvironmentCreations>,
    /// The selection the new row becomes.
    selected: ResMut<'w, SelectedEnvironment>,
    /// The filters, relaxed so the new row is admitted.
    filters: ResMut<'w, SettingsListFilters>,
    /// The scroll that brings it into view.
    scroll: ResMut<'w, ScrollToSelection>,
}

/// Reproject when the index, the filters or the sort moved, and refresh the
/// count line if it has something new to say.
///
/// The count shares its line with the results of the actions ("Applied to
/// you."), and any reply about the inventory triggers a rebuild, also one
/// that changes no row. Writing the count on every rebuild would wipe an
/// action's result as soon as such a reply arrives, so it is written only when
/// a number changed or the user changed the filters.
fn rebuild_my_environments_view(
    index: Res<SettingsIndex>,
    model: Option<Res<InventoryModel>>,
    filters: Res<SettingsListFilters>,
    ui: Option<Res<MyEnvironmentsUi>>,
    translator: Translator,
    mut view: ResMut<MyEnvironmentsView>,
    widgets: EnvListWidgets,
) {
    let EnvListWidgets {
        tables,
        mut lists,
        mut texts,
    } = widgets;
    let (Some(ui), Some(model)) = (ui, model) else {
        return;
    };
    let (sort_revision, keys) = tables
        .get(ui.table)
        .map(TableState::sort_stamp)
        .unwrap_or_default();
    if view.built
        && view.built_sort_revision == sort_revision
        && view.built_filters.as_ref() == Some(&*filters)
        && view.built_index.as_ref() == Some(&*index)
        && !model.is_changed()
    {
        return;
    }
    let filters_changed = !view.built || view.built_filters.as_ref() != Some(&*filters);
    let previous = (view.rows.len(), view.total);
    view.built = true;
    view.built_sort_revision = sort_revision;
    view.built_filters = Some(filters.clone());
    view.built_index = Some(index.clone());

    let mut rows = project(&index, &model, &filters);
    sort_rows(&mut rows, &keys);
    view.rows = rows;
    view.total = total(&index);

    if let Ok(mut list) = lists.get_mut(ui.viewport) {
        list.item_count = view.rows.len();
    }
    if filters_changed || previous != (view.rows.len(), view.total) {
        let label = count_label(&translator, view.rows.len(), view.total);
        set_status(&mut texts, Some(ui.status_text), &label);
    }
}

/// The count line: how many rows the filters let through, of how many settings
/// assets there are at all.
fn count_label(translator: &Translator, shown: usize, total: usize) -> String {
    translator.format(
        "my-environments-count",
        &TransArgs::new()
            .int("shown", i64::try_from(shown).unwrap_or(i64::MAX))
            .int("total", i64::try_from(total).unwrap_or(i64::MAX)),
    )
}

/// Keep the rename field showing the selected item's name.
///
/// Seeded from the *selection* rather than typed into by the list: the field is
/// the new name, so it starts as the old one and a rename with nothing changed
/// is a no-op rather than a blank.
fn seed_rename_field(
    ui: Option<Res<MyEnvironmentsUi>>,
    selected: Res<SelectedEnvironment>,
    view: Res<MyEnvironmentsView>,
    mut fields: Query<&mut EditableText>,
) {
    let Some(ui) = ui else {
        return;
    };
    // The view matters as much as the selection: an item created a moment ago is
    // selected before the rebuilt index has a row for it, and the name arrives
    // with the row rather than with the selection.
    if !selected.is_changed() && !view.is_changed() {
        return;
    }
    let wanted = match selected.0 {
        Some(item) => match view.rows.iter().find(|row| row.item == item) {
            Some(row) => row.name.clone(),
            // Selected but not on screen yet — leave the field alone rather than
            // blanking it and then filling it in a frame later.
            None => return,
        },
        None => String::new(),
    };
    if let Ok(mut field) = fields.get_mut(ui.rename_field)
        && field.value().to_string() != wanted
    {
        field.editor.set_text(&wanted);
    }
}

/// Build the cells of each freshly-pooled row and attach its press observer.
fn populate_environment_rows(
    mut commands: Commands,
    ui: Option<Res<MyEnvironmentsUi>>,
    new_rows: Query<(Entity, &ChildOf), Added<VirtualRow>>,
) {
    let Some(ui) = ui else {
        return;
    };
    for (row_entity, child_of) in &new_rows {
        if child_of.parent() != ui.viewport {
            continue;
        }
        spawn_table_row(&mut commands, row_entity, ui.table, &MY_ENVIRONMENTS_TABLE);
        commands
            .entity(row_entity)
            .insert(BoundEnvironment(None))
            .observe(on_environment_row_press);
    }
}

/// Bind each pooled row to the entry it now presents.
fn bind_environment_rows(
    view: Res<MyEnvironmentsView>,
    selected: Res<SelectedEnvironment>,
    ui: Option<Res<MyEnvironmentsUi>>,
    translator: Translator,
    mut rows: Query<(
        Entity,
        Ref<VirtualRow>,
        &ChildOf,
        &TableRowCells,
        &mut BoundEnvironment,
    )>,
    // `Without<Text>` is load-bearing: this writes a *row*'s class and the
    // query below writes a *cell text*'s, and two unfiltered `&mut ClassList`
    // in one system are Bevy's B0001 — a panic on the first run. A row carries
    // no `Text`, so the filter makes them provably disjoint.
    mut classes: Query<&mut ClassList, Without<Text>>,
    mut texts: Query<(&mut Text, &mut TextColor, Option<&mut ClassList>)>,
) {
    let Some(ui) = ui else {
        return;
    };
    let refresh_all = view.is_changed() || selected.is_changed();
    let library_label = translator.get("my-environments-library");
    for (row_entity, row, child_of, cells, mut bound) in &mut rows {
        if child_of.parent() != ui.viewport {
            continue;
        }
        if !refresh_all && !row.is_changed() {
            continue;
        }
        let data = row.index.and_then(|index| view.rows.get(index));
        bound.0 = data.map(|entry| entry.item);
        for (column, value, color) in environment_row_values(&translator, &library_label, data) {
            if let Some(cell) = cells.cell(column) {
                set_table_cell(&mut texts, cell, &value, color);
            }
        }
        // The one selection highlight, not this window's copy of its value:
        // `.sk-selected` over the row class the table widget already spawned.
        set_state_class_on(
            &mut classes,
            row_entity,
            SELECTED_CLASS,
            data.is_some() && selected.0 == bound.0,
        );
    }
}

/// One list row's cells, by column — the kind, the name and where it lives —
/// with the colours the list draws them in. `None` is a parked row: every cell
/// empty.
fn environment_row_values(
    translator: &Translator,
    library_label: &str,
    entry: Option<&SettingsListRow>,
) -> [(usize, String, Color); 3] {
    let (kind, name, location) = entry.map_or_else(
        || (String::new(), String::new(), String::new()),
        |entry| {
            (
                translator.get(kind_key(entry.kind)),
                entry.name.clone(),
                location_text(library_label, entry.library, &entry.folder),
            )
        },
    );
    [
        (COL_KIND, kind, DIM_LABEL_COLOR),
        (COL_NAME, name, LABEL_COLOR),
        (COL_WHERE, location, DIM_LABEL_COLOR),
    ]
}

// --- Interaction ----------------------------------------------------------

/// A kind checkbox was toggled: reflect its `Checked` state and re-filter.
fn on_kind_filter_toggle(
    change: On<ValueChange<bool>>,
    boxes: Query<&KindFilterCheckbox>,
    mut filters: ResMut<SettingsListFilters>,
) {
    let Ok(check) = boxes.get(change.source) else {
        return;
    };
    // The widget moves its own `Checked`, and `.sk-checkbox:checked` draws from
    // it, so the filter is all this has left to write.
    if let Some(slot) = filters.kinds.get_mut(check.0) {
        *slot = change.value;
    }
}

/// A press on a pooled row: primary selects; secondary selects and opens the
/// per-row menu with the open-time condition snapshot.
fn on_environment_row_press(
    mut press: On<PointerPress>,
    rows: Query<&BoundEnvironment>,
    view: Res<MyEnvironmentsView>,
    model: Option<Res<InventoryModel>>,
    ui: Res<MyEnvironmentsUi>,
    pick: EnvRowPick,
    mut menus: MessageWriter<OpenContextMenu>,
) {
    let EnvRowPick {
        mut focus,
        mut selected,
        mut target,
    } = pick;
    let Ok(BoundEnvironment(Some(item))) = rows.get(press.entity).copied() else {
        return;
    };
    press.propagate(false);
    focus.set(ui.viewport, FocusCause::Navigated);
    selected.0 = Some(item);
    // A press is a new selection, and a menu opened earlier is closed by it:
    // its target must not outlive it, or a button pressed after a primary
    // click would act on the row that menu was opened over rather than the
    // one now selected. A secondary press sets it again below.
    target.0 = None;
    if press.button != PointerButton::Secondary {
        return;
    }
    let Some(entry) = view.rows.iter().find(|row| row.item == item) else {
        return;
    };
    // Every settings kind opens in an editor now — a sky or water frame in the
    // fixed editors, a day cycle in its own — so Edit needs no condition.
    let mut conditions: Vec<&'static str> = Vec::new();
    if model
        .as_deref()
        .is_some_and(|model| is_modifiable(model, entry))
    {
        conditions.push(COND_MODIFIABLE);
    }
    target.0 = Some(item);
    menus.write(OpenContextMenu {
        menu: &MY_ENVIRONMENTS_MENU,
        at: press.pointer.position,
        element: MY_ENVIRONMENTS_ELEMENT,
        conditions,
    });
}

/// Whether `entry`'s item may be written to: the owner modify bit, and not one
/// of the shared read-only Library's.
fn is_modifiable(model: &InventoryModel, entry: &SettingsListRow) -> bool {
    !entry.library
        && model
            .find_item(entry.item)
            .is_some_and(|item| item.permissions.owner.contains(Permissions::MODIFY))
}

/// A press on one of the bottom-row buttons.
fn on_my_environments_button(
    mut press: On<PointerPress>,
    buttons: Query<&MyEnvironmentsButton>,
    disabled: Query<(), With<bevy::ui::InteractionDisabled>>,
    selected: Res<SelectedEnvironment>,
    mut actions: MessageWriter<UiAction>,
    mut creates: MessageWriter<CreateSettingsItem>,
) {
    if press.button != PointerButton::Primary || disabled.contains(press.entity) {
        return;
    }
    let Ok(button) = buttons.get(press.entity).copied() else {
        return;
    };
    press.propagate(false);
    debug!("my-environments: {} pressed", button.slug());
    match button {
        MyEnvironmentsButton::New(kind) => {
            creates.write(CreateSettingsItem { kind });
        }
        // Routed through the same action channel the menu writes, so the
        // rename and the delete have one implementation each whichever
        // affordance asked for them. They act on the *selection*, which a
        // menu open has just set as well.
        MyEnvironmentsButton::Rename | MyEnvironmentsButton::Delete => {
            if selected.0.is_none() {
                return;
            }
            actions.write(UiAction {
                element: MY_ENVIRONMENTS_ELEMENT,
                action: if button == MyEnvironmentsButton::Rename {
                    "rename"
                } else {
                    "delete"
                },
            });
        }
    }
}

/// A request to mint a fresh settings item of one kind.
///
/// A message rather than a call, because the button's observer cannot hold the
/// inventory model and the command channel at once without pulling half the
/// window's state into it.
#[derive(Message, Debug, Clone, Copy)]
struct CreateSettingsItem {
    /// Which kind to mint.
    kind: SettingsKind,
}

/// What an environment action is driven by, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the two action streams, the
/// menu target and the selected row they act on, the RLV session that can refuse
/// them, and which settings asset types this grid supports.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct EnvActionInputs<'w, 's> {
    /// The window's own UI actions.
    actions: MessageReader<'w, 's, UiAction>,
    /// The creator requests.
    creates: MessageReader<'w, 's, CreateSettingsItem>,
    /// What the per-row menu was opened on.
    target: Res<'w, MyEnvironmentsMenuTarget>,
    /// The selected row the bottom-row actions act on.
    selected: Res<'w, SelectedEnvironment>,
    /// The RLV session, which can refuse an apply.
    rlv: Option<Res<'w, RlvSession>>,
    /// Which settings asset types this grid supports.
    support: Res<'w, SettingsInventorySupport>,
}

/// The pending state an environment action leaves behind, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the delete and the two
/// creations awaiting their replies, the local pick an apply sets, and the
/// system clipboard a copy fills.
#[derive(bevy::ecs::system::SystemParam)]
struct EnvActionStashes<'w> {
    /// The delete awaiting its confirmation.
    pending_delete: ResMut<'w, PendingEnvironmentDelete>,
    /// The environment creations awaiting their items.
    pending_creations: ResMut<'w, PendingEnvironmentCreations>,
    /// The settings creations, likewise.
    settings_creations: ResMut<'w, PendingSettingsCreations>,
    /// The local environment pick an apply sets; absent on a host without one.
    pick: Option<ResMut<'w, LocalEnvironmentPick>>,
    /// The system clipboard a Copy UUID fills, absent on a headless host.
    clipboard: Option<ResMut<'w, bevy::clipboard::Clipboard>>,
}

/// What an environment action raises, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct EnvActionOut<'w> {
    /// The wire the apply / delete goes out on.
    commands: MessageWriter<'w, SlCommand>,
    /// The settings editor an Edit opens.
    editors: MessageWriter<'w, OpenSettingsEditor>,
    /// The toast a refusal reports through.
    notify: MessageWriter<'w, ShowNotification>,
}

/// Dispatch the window's actions — the per-row menu's picks, the bottom row's
/// rename and delete, and the creators.
fn handle_my_environments_actions(
    inputs: EnvActionInputs,
    context: EnvActionContext,
    translator: Translator,
    mut stashes: EnvActionStashes,
    mut outputs: EnvActionOut,
    mut texts: Query<&mut Text>,
) {
    let EnvActionContext {
        view,
        model,
        ui,
        fields,
    } = context;
    let EnvActionInputs {
        mut actions,
        mut creates,
        target,
        selected,
        rlv,
        support,
    } = inputs;
    let EnvActionStashes {
        ref mut pending_delete,
        ref mut pending_creations,
        ref mut settings_creations,
        ref mut pick,
        ref mut clipboard,
    } = stashes;
    let EnvActionOut {
        ref mut commands,
        ref mut editors,
        ref mut notify,
    } = outputs;
    let Some(model) = model else {
        // Every action below reaches the inventory mirror; without one there is
        // nothing to act on. Drain so a click made before login is not replayed
        // against a later session.
        if !actions.is_empty() || !creates.is_empty() {
            warn!("my-environments: no inventory mirror yet; dropping the click");
        }
        actions.clear();
        creates.clear();
        return;
    };
    let status = ui.as_ref().map(|ui| ui.status_text);

    for create in creates.read() {
        if !support.supported() {
            // The buttons are greyed on the same predicate while the window is
            // up, so this is the race (a region cross between the press and
            // this frame) — and the reference answers it in the same place, in
            // `LLSettingsVOBase::createNewInventoryItem`, with this
            // notification.
            warn!("my-environments: the region cannot store settings assets; refusing to create");
            notify.write(ShowNotification::new("SettingsUnsuported"));
            continue;
        }
        let dest = model
            .folder_by_type(FolderType::Settings)
            .or_else(|| model.agent_root());
        let Some(dest) = dest else {
            warn!("my-environments: no Settings folder and no agent root to create in");
            set_message(&mut texts, status, &translator, "my-environments-no-folder");
            continue;
        };
        let name = translator.get(default_name_key(create.kind));
        info!(
            "my-environments: creating a new {:?} named {name:?} in folder {dest}",
            create.kind
        );
        // The simulator mints the item, authors its default asset and stamps its
        // subtype; there is nothing to upload and nothing to stamp afterwards.
        commands.write(SlCommand(new_settings_item(create.kind, &name, dest)));
        query_folder_page(dest, commands);
        // No body: the simulator's default asset is the point. The count is
        // this window's own — the shared queue keeps every settings creation in
        // order, so "the next one published is mine" holds.
        settings_creations.enqueue(create.kind, None);
        pending_creations.0 = pending_creations.0.saturating_add(1);
    }

    for action in actions.read() {
        if action.element != MY_ENVIRONMENTS_ELEMENT {
            continue;
        }
        // A menu pick acts on the row it was opened over; a button acts on the
        // selection. A menu open sets both, so the target is preferred and the
        // selection is what a button falls back to.
        let Some(item) = target.0.or(selected.0) else {
            continue;
        };
        let Some(entry) = view.rows.iter().find(|row| row.item == item) else {
            warn!(
                "my-environments: '{}' has no row for item {item} any more",
                action.action
            );
            continue;
        };
        debug!("my-environments: '{}' on {:?}", action.action, entry.name);
        match action.action {
            "edit" => {
                let Some(info) = model.find_item(item) else {
                    continue;
                };
                editors.write(OpenSettingsEditor {
                    name: entry.name.clone(),
                    asset_id: entry.asset_id,
                    item_id: item,
                    folder_id: info.folder_id,
                    kind: entry.kind,
                    editable: info.permissions.owner.contains(Permissions::MODIFY),
                });
            }
            "apply-local" => {
                // The one action here that changes what the user is standing
                // under, and so the one an object holding `@setenv` takes away.
                // The rest of the window is inventory work and stays usable.
                if rlv
                    .as_deref()
                    .is_some_and(|session| !can_change_environment(session.state()))
                {
                    set_message(&mut texts, status, &translator, "my-environments-setenv");
                    continue;
                }
                if let Some(pick) = pick.as_deref_mut() {
                    pick.request(AssetKey::from(entry.asset_id));
                }
                set_message(&mut texts, status, &translator, "my-environments-applied");
            }
            "copy-uuid" => {
                if let Some(clipboard) = clipboard.as_deref_mut() {
                    // A failed clipboard write (a headless run) is dropped.
                    let _set = clipboard.set_text(entry.asset_id.to_string());
                }
            }
            "rename" => {
                let Some(info) = model.find_item(item) else {
                    continue;
                };
                if !is_modifiable(&model, entry) {
                    set_message(
                        &mut texts,
                        status,
                        &translator,
                        "my-environments-not-modifiable",
                    );
                    continue;
                }
                let wanted = ui
                    .as_ref()
                    .and_then(|ui| fields.get(ui.rename_field).ok())
                    .map(|field| field.value().to_string().trim().to_owned())
                    .unwrap_or_default();
                if wanted.is_empty() || wanted == entry.name {
                    continue;
                }
                commands.write(SlCommand(Command::MoveInventoryItem {
                    item_id: item,
                    folder_id: info.folder_id,
                    new_name: wanted,
                }));
                query_folder_page(info.folder_id, commands);
            }
            "delete" => {
                if !is_modifiable(&model, entry) {
                    set_message(
                        &mut texts,
                        status,
                        &translator,
                        "my-environments-not-modifiable",
                    );
                    continue;
                }
                pending_delete.0 = Some(item);
                notify.write(ShowNotification::new(DELETE_ITEMS.name()).arg(
                    "QUESTION",
                    translator.get("my-environments-delete-question"),
                ));
            }
            _other => {}
        }
    }
}

/// The Fluent key of a fresh item's name, per kind.
const fn default_name_key(kind: SettingsKind) -> &'static str {
    match kind {
        SettingsKind::Sky => "my-environments-new-sky",
        SettingsKind::Water => "my-environments-new-water",
        SettingsKind::DayCycle => "my-environments-new-day-cycle",
    }
}

/// Carry out a delete the user confirmed: move the item into the Trash, as the
/// reference's `onItemsRemovalConfirmation` does.
fn confirm_environment_delete(
    mut responses: MessageReader<NotificationResponse>,
    mut pending: ResMut<PendingEnvironmentDelete>,
    model: Option<Res<InventoryModel>>,
    mut commands: MessageWriter<SlCommand>,
) {
    for response in responses.read() {
        if !response.is_for(DELETE_ITEMS) {
            continue;
        }
        // Only ours while one is outstanding; any other answer clears it, so a
        // stale confirmation cannot delete a later selection.
        let Some(item) = pending.0.take() else {
            continue;
        };
        if response.answer(DELETE_ITEMS) != Some(YesNo::Yes) {
            continue;
        }
        let Some(model) = model.as_deref() else {
            continue;
        };
        let (Some(trash), Some(info)) = (
            model.folder_by_type(FolderType::Trash),
            model.find_item(item),
        ) else {
            continue;
        };
        let from = info.folder_id;
        commands.write(SlCommand(Command::MoveInventoryItem {
            item_id: item,
            folder_id: trash,
            new_name: String::new(),
        }));
        query_folder_page(from, &mut commands);
        query_folder_page(trash, &mut commands);
    }
}

/// Keep each kind checkbox showing what the filters actually hold.
///
/// The checkbox observer used to be the only writer, so the widget *was* the
/// state. A creation that reveals a hidden kind is a second writer, and without
/// this the box would still read unticked while its kind was on screen.
fn sync_kind_checkboxes(
    filters: Res<SettingsListFilters>,
    boxes: Query<(Entity, &KindFilterCheckbox, Has<Checked>)>,
    mut commands: Commands,
) {
    if !filters.is_changed() {
        return;
    }
    for (entity, check, checked) in &boxes {
        let wanted = filters.kinds.get(check.0).copied().unwrap_or(false);
        if wanted != checked {
            if wanted {
                commands.entity(entity).insert(Checked);
            } else {
                commands.entity(entity).remove::<Checked>();
            }
        }
    }
}

/// Select a settings item this window asked the simulator to create, the moment
/// its `UpdateCreateInventoryItem` reply names it.
///
/// The reference selects a freshly created item too (its inventory panel puts it
/// straight into inline rename). Selecting it here is what makes the add row
/// usable: the list is name-ordered over the whole inventory, so a new item can
/// land anywhere in it, and hunting for the row you just made is not a thing a
/// person should have to do.
fn select_created_environment(
    mut created: MessageReader<SettingsItemCreated>,
    ui: Option<Res<MyEnvironmentsUi>>,
    view: Res<MyEnvironmentsView>,
    state: EnvSelectState,
    mut fields: Query<&mut EditableText>,
) {
    let EnvSelectState {
        mut pending,
        mut selected,
        mut filters,
        mut scroll,
    } = state;
    for item in created.read() {
        if pending.0 == 0 {
            // Somebody else's creation — the inventory's own create menu, an
            // editor's Save As, or an item the simulator materialised.
            continue;
        }
        pending.0 = pending.0.saturating_sub(1);
        let kind = item.kind;
        // Widen whatever would have hidden it, or the selection below points at
        // a row nothing draws. The name is the one the list will show, which is
        // the row's if it is already known and the default otherwise.
        let name = view
            .rows
            .iter()
            .find(|row| row.item == item.item)
            .map_or_else(String::new, |row| row.name.clone());
        if filters.reveal(kind, &name)
            && let Some(ui) = ui.as_ref()
            && let Ok(mut field) = fields.get_mut(ui.filter_field)
        {
            // The mirror reads the widget every frame, so the *widget* is what
            // has to be cleared — clearing only the resource would be undone on
            // the next pass.
            field.editor.set_text("");
        }
        selected.0 = Some(item.item);
        scroll.0 = true;
    }
}

/// Scroll the list to the selected row once one exists for it — the other half
/// of selecting a freshly created item, since the list is name-ordered over the
/// whole inventory and a new item can land anywhere in it.
fn scroll_to_selected_environment(
    ui: Option<Res<MyEnvironmentsUi>>,
    view: Res<MyEnvironmentsView>,
    selected: Res<SelectedEnvironment>,
    mut scroll: ResMut<ScrollToSelection>,
    mut lists: Query<&mut VirtualList>,
) {
    if !scroll.0 {
        return;
    }
    let Some(ui) = ui else {
        return;
    };
    let Some(item) = selected.0 else {
        scroll.0 = false;
        return;
    };
    // Held, not spent, until the rebuilt view has a row: the create lands a
    // frame or more before the index is walked again.
    let Some(index) = view.rows.iter().position(|row| row.item == item) else {
        return;
    };
    scroll.0 = false;
    if let Ok(mut list) = lists.get_mut(ui.viewport) {
        list.scroll_to_index(index);
    }
}

/// Write a translated one-line message into the status readout.
fn set_message(
    texts: &mut Query<&mut Text>,
    status: Option<Entity>,
    translator: &Translator,
    key: &str,
) {
    let message = translator.get(key);
    set_status(texts, status, &message);
}

/// Write a one-line message into the status readout, only when it would change.
fn set_status<F: bevy::ecs::query::QueryFilter>(
    texts: &mut Query<&mut Text, F>,
    status: Option<Entity>,
    message: &str,
) {
    if let Some(status) = status
        && let Ok(mut text) = texts.get_mut(status)
        && text.0 != message
    {
        message.clone_into(&mut text.0);
    }
}

// --- Gallery specimen -----------------------------------------------------

/// The My Environments floater's gallery / `ui_test` specimen: the live
/// content, built by the same `spawn_my_environments_content` the viewer's
/// floater is at the cell's font size, with the list filled from sample rows
/// (`settings_list::sample_rows`) in the
/// default sort order — two of each kind, the user's own and the Library's.
///
/// The rows are pooled by the table widget's specimen helper (no host of a
/// specimen runs the virtual list or this window's populate / bind), and drawn
/// by `draw_my_environments_specimen` through the live window's own cell
/// projection and count line. The first row is selected, and the rename field
/// holds its name, as a click on it would leave them.
pub fn spawn_my_environments_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: sl_viewer_ui_core::ui_element::ElementCx,
) -> Entity {
    let (content, ui) = spawn_my_environments_content(commands, parent, cx.font_size);
    let mut rows = crate::settings_list::sample_rows(cx);
    sort_rows(
        &mut rows,
        &crate::settings_list::default_sort_keys(&MY_ENVIRONMENTS_TABLE),
    );
    commands.queue(move |world: &mut World| {
        // The filters the kind checkboxes' observer writes, so ticking one on
        // the specimen is inert rather than a failed observer.
        world.init_resource::<SettingsListFilters>();
        crate::specimen::report(
            MY_ENVIRONMENTS_FLOATER_ID,
            world.run_system_once_with(draw_my_environments_specimen, (ui, rows)),
        );
    });
    content
}

/// Draw the specimen's sample `rows` into the list, and its count line and
/// rename field — the cells through [`environment_row_values`], the line
/// through [`count_label`], exactly as the live bind and rebuild write them.
fn draw_my_environments_specimen(
    In((ui, rows)): In<(MyEnvironmentsUi, Vec<SettingsListRow>)>,
    translator: Translator,
    mut commands: Commands,
    mut texts: Query<&mut Text>,
    mut fields: Query<&mut EditableText>,
) {
    let library_label = translator.get("my-environments-library");
    let values: Vec<Vec<(String, Color)>> = rows
        .iter()
        .map(|entry| {
            let mut cells = vec![(String::new(), LABEL_COLOR); MY_ENVIRONMENTS_TABLE.columns.len()];
            for (column, value, color) in
                environment_row_values(&translator, &library_label, Some(entry))
            {
                if let Some(cell) = cells.get_mut(column) {
                    *cell = (value, color);
                }
            }
            cells
        })
        .collect();
    let table = SpecimenTable {
        root: ui.table,
        viewport: ui.viewport,
    };
    let bound = spawn_specimen_table_rows(&mut commands, table, &MY_ENVIRONMENTS_TABLE, &values);
    for ((row, _cells), entry) in bound.iter().zip(&rows) {
        commands
            .entity(*row)
            .insert(BoundEnvironment(Some(entry.item)));
    }
    if let Some((row, _cells)) = bound.first() {
        commands
            .entity(*row)
            .entry::<ClassList>()
            .and_modify(|mut classes| set_state_class(&mut classes, SELECTED_CLASS, true));
    }
    let label = count_label(&translator, rows.len(), rows.len());
    set_status(&mut texts, Some(ui.status_text), &label);
    if let Some(first) = rows.first()
        && let Ok(mut field) = fields.get_mut(ui.rename_field)
    {
        field.editor.set_text(&first.name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use sl_viewer_ui_core::i18n::install_untranslated;

    /// An app running only [`rebuild_my_environments_view`], on an empty
    /// inventory, after its first frame. The strings resolve to their own keys.
    fn rebuild_app() -> App {
        let mut app = App::new();
        install_untranslated(&mut app);
        let table = app.world_mut().spawn_empty().id();
        let viewport = app.world_mut().spawn_empty().id();
        let filter_field = app.world_mut().spawn_empty().id();
        let rename_field = app.world_mut().spawn_empty().id();
        let status_text = app.world_mut().spawn(Text::default()).id();
        app.init_resource::<SettingsIndex>()
            .init_resource::<InventoryModel>()
            .init_resource::<SettingsListFilters>()
            .init_resource::<MyEnvironmentsView>()
            .insert_resource(MyEnvironmentsUi {
                table,
                viewport,
                filter_field,
                rename_field,
                status_text,
            })
            .add_systems(Update, rebuild_my_environments_view);
        app.update();
        app
    }

    /// The status line's text.
    fn status(app: &App) -> Option<String> {
        let ui = app.world().get_resource::<MyEnvironmentsUi>()?;
        Some(app.world().get::<Text>(ui.status_text)?.0.clone())
    }

    /// Put an action's result into the status line, as the actions do, and
    /// show that frame.
    fn show_message(app: &mut App) {
        let entity = app.world().resource::<MyEnvironmentsUi>().status_text;
        if let Some(mut text) = app.world_mut().get_mut::<Text>(entity) {
            "my-environments-applied".clone_into(&mut text.0);
        }
        app.update();
        assert_eq!(status(app).as_deref(), Some("my-environments-applied"));
    }

    /// **A late inventory update leaves an action's message alone.** The
    /// inventory model changes with every reply of the grid, also when the
    /// list does not, such as the folder refresh a rename asks for. It used to
    /// put the count back over "Applied to you." within a frame.
    #[test]
    fn an_inventory_change_without_new_rows_keeps_the_message() {
        let mut app = rebuild_app();
        assert_eq!(status(&app).as_deref(), Some("my-environments-count"));
        show_message(&mut app);
        app.world_mut()
            .resource_mut::<InventoryModel>()
            .set_changed();
        app.update();
        assert_eq!(status(&app).as_deref(), Some("my-environments-applied"));
    }

    /// **The count comes back as soon as it says something new**: when the
    /// number of environments changed, or the user changed the filters.
    #[test]
    fn a_new_count_or_filter_replaces_the_message() {
        let mut app = rebuild_app();
        show_message(&mut app);
        // As if one environment had been there before this update.
        app.world_mut().resource_mut::<MyEnvironmentsView>().total = 1;
        app.world_mut()
            .resource_mut::<InventoryModel>()
            .set_changed();
        app.update();
        assert_eq!(status(&app).as_deref(), Some("my-environments-count"));

        show_message(&mut app);
        app.world_mut().resource_mut::<SettingsListFilters>().search = "sky".to_owned();
        app.update();
        assert_eq!(status(&app).as_deref(), Some("my-environments-count"));
    }
}
