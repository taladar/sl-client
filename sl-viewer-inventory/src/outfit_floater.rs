//! The **Appearance** window: the saved outfits, what is worn now, and what
//! can be added to it — the reference's Appearance floater
//! (`LLSidepanelAppearance` with `LLOutfitsList`, `LLPanelWearing` and
//! `LLPanelOutfitEdit`).
//!
//! One list under three tabs:
//!
//! - **Outfits**: the outfit folders under My Outfits. A click opens or closes
//!   an outfit; its menu replaces the current outfit with it, adds it, takes
//!   it off, renames it, saves what is worn into it or deletes it.
//! - **Wearing**: the Current Outfit Folder by category — attachments,
//!   clothing per layer and body parts. The arrows of a clothing layer with
//!   others of its type move it over or under the next one.
//! - **Add More**: the inventory's wearables and objects, by type.
//!
//! A double click on an item takes a worn one off and wears any other; on an
//! empty clothing slot it lists what fits there. Above the tabs stands the
//! saved outfit that is worn and whether it has unsaved changes; the buttons
//! **Save** what is worn back into it, **Save As** a new outfit, and **Undo**
//! the changes by wearing it again.
//!
//! Differences from the reference: its two panels are one window; the options
//! menu is a button's; and there is no outfit gallery, as the inventory
//! carries no thumbnails yet.
//!
//! The lists are [`crate::outfit_rows`], the outfit operations
//! [`crate::outfits`].

use std::collections::HashSet;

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
use sl_viewer_ui_widgets::ui_combo::{ComboSelection, ComboSpec, spawn_combo};
use sl_viewer_ui_widgets::ui_table::{
    SpecimenTable, TableAlign, TableColumn, TableColumnKind, TableColumnWidth, TableRowCells,
    TableSelectionMode, TableSpec, TableState, set_table_cell, spawn_specimen_table_rows,
    spawn_table, spawn_table_row,
};

use crate::floater::{
    DeferredFloaterContent, Floater, FloaterCaps, FloaterHandle, FloaterSpec, floater_shown,
    show_floater, spawn_floater,
};
use crate::i18n::{TransArgs, Translated, Translator};
use crate::intents::{ActivateGesturesOfOutfit, AppearancePage, OpenAppearance};
use crate::inventory::{
    InventoryModel, OpenWearableEditor, RevealInventoryItem, query_folder_page,
    request_all_agent_folders, request_folder,
};
use crate::inventory_actions::{
    ActiveGestures, WornAttachments, cof_links_with_slots, write_cof_commands,
};
use crate::menu::{MenuCommand, MenuDef, MenuItemDef, OpenContextMenu};
use crate::outfit_rows::{
    AddFilter, AppearanceRow, AppearanceRowKey, RowContext, add_rows, clipboard_text,
    outfit_folders, outfit_rows, wearing_rows,
};
use crate::outfits::{
    LayerMove, OutfitWearer, add_to_outfit, base_link_commands, base_outfit, can_take_off,
    is_outfit_dirty, links_resolve, move_layer_commands, remove_from_outfit, save_commands,
};
use crate::settings::ViewerSettings;
use crate::skin_palette::SkinPalette;
use crate::ui::{UiPanelShown, UiRoot, UiScaffoldSystems, column, row};
use crate::ui_element::{ElementCx, UiAction};
use crate::ui_search::{SearchFieldSpec, spawn_search_field};
use crate::ui_spawn::{self, ButtonSpec, UiLabel};
use crate::ui_tab::{DEFAULT_ELLIPSIS, TabPlacement, TabSpec, TabStrip, spawn_tab_strip};
use crate::ui_text::set_text;
use crate::virtual_list::{VirtualList, VirtualRow, layout_virtual_lists};
use crate::wear_outfit_by_name::{OutfitWearMode, WearOutfitFolder};
use crate::world_api::rlv_gate::RlvGate;

/// The Appearance window's stable id.
pub const APPEARANCE_FLOATER_ID: &str = "appearance";

/// Firestorm's `OutfitListFilterFullList`: a filter shows an outfit whole when
/// anything in it matches.
pub const SETTING_FILTER_FULL_LIST: &str = "OutfitListFilterFullList";

/// Firestorm's `FSOutfitListSortOrder`: how the outfits are sorted, as bits.
pub const SETTING_SORT_ORDER: &str = "FSOutfitListSortOrder";

/// The [`SETTING_SORT_ORDER`] bit for newest first instead of by name.
const SORT_NEWEST: i32 = 0x2;

/// The element the window's actions are attributed to.
const APPEARANCE_ELEMENT: &str = "appearance";

/// The window's text size, in logical pixels.
const FONT_SIZE: f32 = 13.0;

/// The ordinary text colour.
const LABEL_COLOR: Color = SkinPalette::FALLBACK.text_primary;

/// The colour of the headings and the empty slots.
const DIM_LABEL_COLOR: Color = SkinPalette::FALLBACK.text_muted;

/// The buttons' background.
const ACTION_BACKGROUND: Color = Color::srgb(0.24, 0.29, 0.38);

/// The prompt of Save As (`SaveOutfitAs`).
const SAVE_OUTFIT_AS: TemplateRef<OkCancel> = TemplateRef::new("SaveOutfitAs");
/// The prompt of a rename (`RenameOutfit`).
const RENAME_OUTFIT: TemplateRef<OkCancel> = TemplateRef::new("RenameOutfit");
/// The question before what is worn is saved into another outfit.
const CONFIRM_OVERWRITE: TemplateRef<OkCancel> = TemplateRef::new("ConfirmOverwriteOutfit");
/// The question before several outfits are deleted.
const DELETE_OUTFITS: TemplateRef<OkCancel> = TemplateRef::new("DeleteOutfits");
/// The question before one outfit is deleted.
const DELETE_OUTFIT: TemplateRef<OkCancel> = TemplateRef::new("DeleteOutfitsWithName");

/// Column index of the name.
const COL_NAME: usize = 0;
/// Column index of a clothing layer's arrows.
const COL_LAYER: usize = 1;

/// The list: the name, and the arrows a clothing layer moves by.
static APPEARANCE_TABLE: TableSpec = TableSpec {
    element: APPEARANCE_ELEMENT,
    selection: TableSelectionMode::Multi,
    columns: &[
        TableColumn {
            header_key: "appearance-col-name",
            token: "name",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Flex(1.0),
            align: TableAlign::Start,
            sortable: false,
        },
        TableColumn {
            header_key: "",
            token: "layer",
            kind: TableColumnKind::Custom,
            // Two arrows from the start, and room after them for the scrollbar,
            // which lies over the rows' end.
            width: TableColumnWidth::Fixed { default: 66.0 },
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

/// Condition: exactly one outfit is selected.
const COND_ONE_OUTFIT: &str = "appearance-one-outfit";
/// Condition: none of the selected outfits is the one worn.
const COND_DELETABLE: &str = "appearance-deletable";
/// Condition: RLV leaves the current outfit replaceable.
const COND_REPLACEABLE: &str = "appearance-replaceable";
/// Condition: something not worn is selected.
const COND_WEARABLE: &str = "appearance-wearable";
/// Condition: something that can be taken off is selected.
const COND_REMOVABLE: &str = "appearance-removable";
/// Condition: one worn, modifiable wearable is selected.
const COND_EDITABLE: &str = "appearance-editable";
/// Condition: one item the inventory holds is selected.
const COND_SHOWABLE: &str = "appearance-showable";
/// Condition: the outfits are sorted by name.
const COND_BY_NAME: &str = "appearance-by-name";
/// Condition: the outfits are sorted newest first.
const COND_NEWEST: &str = "appearance-newest";
/// Condition: a filter shows outfits whole.
const COND_WHOLE: &str = "appearance-whole";

/// An outfit's menu (`menu_outfit_tab.xml`).
static OUTFIT_MENU: MenuDef = MenuDef {
    label_key: "appearance-title",
    items: &[
        MenuItemDef::Command(
            MenuCommand::new("appearance-menu-replace", "replace").enabled_when(COND_REPLACEABLE),
        ),
        MenuItemDef::Command(
            MenuCommand::new("appearance-menu-add", "add").enabled_when(COND_ONE_OUTFIT),
        ),
        MenuItemDef::Command(
            MenuCommand::new("appearance-menu-remove", "remove").enabled_when(COND_ONE_OUTFIT),
        ),
        MenuItemDef::Separator,
        MenuItemDef::Command(
            MenuCommand::new("appearance-menu-rename", "rename").enabled_when(COND_ONE_OUTFIT),
        ),
        MenuItemDef::Command(
            MenuCommand::new("appearance-menu-overwrite", "overwrite")
                .enabled_when(COND_ONE_OUTFIT),
        ),
        MenuItemDef::Command(
            MenuCommand::new("appearance-menu-delete", "delete").enabled_when(COND_DELETABLE),
        ),
    ],
};

/// An item's menu (`menu_wearable_list_item.xml`).
static ITEM_MENU: MenuDef = MenuDef {
    label_key: "appearance-title",
    items: &[
        MenuItemDef::Command(
            MenuCommand::new("appearance-menu-wear", "wear").enabled_when(COND_WEARABLE),
        ),
        MenuItemDef::Command(
            MenuCommand::new("appearance-menu-take-off", "take-off").enabled_when(COND_REMOVABLE),
        ),
        MenuItemDef::Command(
            MenuCommand::new("appearance-menu-edit", "edit").enabled_when(COND_EDITABLE),
        ),
        MenuItemDef::Command(
            MenuCommand::new("appearance-menu-show-original", "show-original")
                .enabled_when(COND_SHOWABLE),
        ),
    ],
};

/// The Options button's menu (`menu_outfit_gear.xml`,
/// `menu_outfit_list_sort.xml` and `menu_wearing_gear.xml`).
static OPTIONS_MENU: MenuDef = MenuDef {
    label_key: "appearance-title",
    items: &[
        MenuItemDef::Command(MenuCommand::new("appearance-menu-expand-all", "expand-all")),
        MenuItemDef::Command(MenuCommand::new(
            "appearance-menu-collapse-all",
            "collapse-all",
        )),
        MenuItemDef::Separator,
        MenuItemDef::Command(
            MenuCommand::new("appearance-menu-sort-name", "sort-name").checked_when(COND_BY_NAME),
        ),
        MenuItemDef::Command(
            MenuCommand::new("appearance-menu-sort-newest", "sort-newest")
                .checked_when(COND_NEWEST),
        ),
        MenuItemDef::Command(
            MenuCommand::new("appearance-menu-whole-outfit", "whole-outfit")
                .checked_when(COND_WHOLE),
        ),
        MenuItemDef::Separator,
        MenuItemDef::Command(MenuCommand::new("appearance-menu-copy-list", "copy-list")),
    ],
};

// ---------------------------------------------------------------------------
// State.
// ---------------------------------------------------------------------------

/// The window's tabs, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Page {
    /// The saved outfits.
    #[default]
    Outfits,
    /// What is worn.
    Wearing,
    /// What can be added.
    AddMore,
}

impl Page {
    /// Every tab, in the strip's order.
    const ALL: [Self; 3] = [Self::Outfits, Self::Wearing, Self::AddMore];

    /// The tab's Fluent key.
    const fn label_key(self) -> &'static str {
        match self {
            Self::Outfits => "appearance-tab-outfits",
            Self::Wearing => "appearance-tab-wearing",
            Self::AddMore => "appearance-tab-add-more",
        }
    }

    /// The tab's place in the strip.
    fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|page| *page == self)
            .unwrap_or_default()
    }
}

/// What the list was built from beside the inventory and the worn set, which
/// say themselves when they changed.
#[derive(Debug, Clone, Default, PartialEq)]
struct ViewStamp {
    /// The tab.
    page: Page,
    /// The filter.
    filter: String,
    /// The type *Add More* lists, by its place in the combo.
    choice: usize,
    /// [`SETTING_SORT_ORDER`].
    sort: i32,
    /// [`SETTING_FILTER_FULL_LIST`].
    whole: bool,
    /// The expanded outfits.
    expanded: HashSet<InventoryFolderKey>,
}

/// The list as the table shows it.
#[derive(Resource, Debug, Default)]
struct AppearanceView {
    /// The rows, in table order.
    rows: Vec<AppearanceRow>,
    /// What they were built from.
    built: Option<ViewStamp>,
}

/// The selected rows, so a rebuild keeps them.
#[derive(Resource, Debug, Default)]
struct SelectedRows(Vec<AppearanceRowKey>);

/// The outfits shown with their contents.
#[derive(Resource, Debug, Default)]
struct ExpandedOutfits(HashSet<InventoryFolderKey>);

/// The tab to show, and the type *Add More* is to list, once the window is
/// built.
#[derive(Resource, Debug, Default)]
struct WantedPage(Option<(Page, Option<AddFilter>)>);

/// What an open prompt is about.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Prompt {
    /// The outfit to rename.
    Rename(InventoryFolderKey),
    /// The outfit to save what is worn into.
    Overwrite(InventoryFolderKey),
    /// The outfits to delete.
    Delete(Vec<InventoryFolderKey>),
}

/// What waits on an answer: one prompt at a time, so that an answer can only
/// be about the outfits it was asked about.
#[derive(Resource, Debug, Default)]
struct OutfitPrompts {
    /// The open prompt.
    open: Option<Prompt>,
    /// The folder asked for by Save As, under the id its create named.
    saving_as: Option<InventoryFolderKey>,
}

/// The last row press, for a double click.
#[derive(Resource, Debug, Default)]
struct RowClickTracker {
    /// The row pressed.
    row: Option<AppearanceRowKey>,
    /// When.
    at: f64,
}

/// The window's controls.
#[derive(Resource, Debug, Clone)]
struct AppearanceUi {
    /// The line naming the outfit worn.
    status: Entity,
    /// The tab strip.
    tabs: Entity,
    /// The filter field.
    filter: Entity,
    /// The type *Add More* lists.
    choice: Entity,
    /// The table root.
    table: Entity,
    /// Its viewport.
    viewport: Entity,
    /// The buttons, by what they do.
    buttons: Vec<(AppearanceButton, Entity)>,
}

/// What a button does.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum AppearanceButton {
    /// Wear the selected outfit or items.
    Wear,
    /// Take the selected items off.
    TakeOff,
    /// Save what is worn into the outfit it came from.
    Save,
    /// Save what is worn as a new outfit.
    SaveAs,
    /// Wear the saved outfit again.
    Undo,
    /// Open the options menu.
    Options,
}

impl AppearanceButton {
    /// Every button, in the row's order.
    const ALL: [Self; 6] = [
        Self::Wear,
        Self::TakeOff,
        Self::Save,
        Self::SaveAs,
        Self::Undo,
        Self::Options,
    ];

    /// The Fluent key of its caption.
    const fn label_key(self) -> &'static str {
        match self {
            Self::Wear => "appearance-wear",
            Self::TakeOff => "appearance-take-off",
            Self::Save => "appearance-save",
            Self::SaveAs => "appearance-save-as",
            Self::Undo => "appearance-undo",
            Self::Options => "appearance-options",
        }
    }

    /// The action it writes, which is also its node-name tail.
    const fn action(self) -> &'static str {
        match self {
            Self::Wear => "wear",
            Self::TakeOff => "take-off",
            Self::Save => "save",
            Self::SaveAs => "save-as",
            Self::Undo => "undo",
            Self::Options => "options",
        }
    }
}

/// Which row a pooled table row shows.
#[derive(Component, Debug, Clone, Copy, Default)]
struct BoundRow(Option<AppearanceRowKey>);

/// An arrow of a pooled table row, shown while the row is a clothing layer
/// that can move its way.
#[derive(Component, Debug, Clone, Copy)]
struct LayerArrow {
    /// The table row it is in.
    row: Entity,
    /// The way it moves the layer.
    direction: LayerMove,
}

/// A press on a clothing layer's arrow.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
struct MoveLayer {
    /// The layer's link in the Current Outfit Folder.
    link: InventoryKey,
    /// The way it moves.
    direction: LayerMove,
}

// ---------------------------------------------------------------------------
// Plugin.
// ---------------------------------------------------------------------------

/// The Appearance window.
#[derive(Debug, Clone, Copy, Default)]
pub struct AppearanceFloaterPlugin;

impl Plugin for AppearanceFloaterPlugin {
    fn build(&self, app: &mut App) {
        // The channels it speaks over and the state it reads, all idempotent,
        // so the window stands up in a host that brought only some of their
        // owners.
        app.init_resource::<AppearanceView>()
            .init_resource::<SelectedRows>()
            .init_resource::<ExpandedOutfits>()
            .init_resource::<WantedPage>()
            .init_resource::<OutfitPrompts>()
            .init_resource::<RowClickTracker>()
            .init_resource::<InventoryModel>()
            .init_resource::<WornAttachments>()
            .init_resource::<ActiveGestures>()
            .add_message::<UiAction>()
            .add_message::<OpenContextMenu>()
            .add_message::<OpenAppearance>()
            .add_message::<WearOutfitFolder>()
            .add_message::<ActivateGesturesOfOutfit>()
            .add_message::<OpenWearableEditor>()
            .add_message::<RevealInventoryItem>()
            .add_message::<SlCommand>()
            .add_message::<SlEvent>()
            .add_message::<ShowNotification>()
            .add_message::<NotificationResponse>()
            .add_message::<MoveLayer>()
            .add_systems(
                Startup,
                spawn_appearance_floater.after(UiScaffoldSystems::SpawnRoot),
            )
            .add_systems(
                Update,
                (
                    open_appearance,
                    (
                        apply_wanted_page,
                        fetch_outfits,
                        rebuild_appearance_view,
                        sync_appearance_controls,
                    )
                        .chain()
                        .run_if(floater_shown(APPEARANCE_FLOATER_ID)),
                )
                    .chain()
                    .before(layout_virtual_lists),
            )
            .add_systems(
                Update,
                (populate_rows, bind_rows)
                    .chain()
                    .after(layout_virtual_lists)
                    .run_if(floater_shown(APPEARANCE_FLOATER_ID)),
            )
            .add_systems(
                Update,
                (
                    handle_appearance_actions,
                    answer_outfit_prompts,
                    fill_saved_outfit,
                )
                    .chain(),
            )
            .add_systems(Update, (copy_outfit_list, move_layers));
    }
}

/// Declare the window's settings.
pub fn register_settings(settings: &mut ViewerSettings) {
    settings.register_in(
        &["appearance"],
        SETTING_FILTER_FULL_LIST,
        SettingValue::Bool(true),
        "setting-desc-OutfitListFilterFullList",
    );
    settings.register_in(
        &["appearance"],
        SETTING_SORT_ORDER,
        SettingValue::I32(0),
        "setting-desc-FSOutfitListSortOrder",
    );
}

/// The outfits' sort order and whether a filter shows them whole.
fn list_settings(settings: Option<&ViewerSettings>) -> (i32, bool) {
    settings.map_or((0, true), |settings| {
        let store = settings.store();
        (
            store.get_i32(SETTING_SORT_ORDER).unwrap_or(0),
            store.get_bool(SETTING_FILTER_FULL_LIST).unwrap_or(true),
        )
    })
}

// ---------------------------------------------------------------------------
// The window.
// ---------------------------------------------------------------------------

/// The window's [`FloaterSpec`] (`floater_my_appearance.xml`).
#[must_use]
pub fn appearance_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: APPEARANCE_FLOATER_ID,
        title: "Appearance".to_owned(),
        position: Vec2::new(260.0, 100.0),
        default_size: Some(Vec2::new(400.0, 560.0)),
        min_size: Some(Vec2::new(333.0, 300.0)),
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
fn spawn_appearance_floater(mut commands: Commands, root: Res<UiRoot>) {
    let handle = spawn_floater(&mut commands, root.0, appearance_floater_spec());
    commands
        .entity(handle.title_text)
        .insert(Translated::new("appearance-title"));
    let builder = commands.register_system(build_appearance_content);
    commands
        .entity(handle.root)
        .insert(DeferredFloaterContent { builder, handle });
}

/// First-open content build.
fn build_appearance_content(In(handle): In<FloaterHandle>, mut commands: Commands) {
    let ui = spawn_appearance_content(&mut commands, handle.content, FONT_SIZE, true);
    commands.insert_resource(ui);
}

/// Build the content: the status line, the tabs, the filter and type, the
/// list and the buttons. Shared with the specimen; `translate` is false there.
fn spawn_appearance_content(
    commands: &mut Commands,
    parent: Entity,
    font_size: f32,
    translate: bool,
) -> AppearanceUi {
    let label = |key: &'static str, literal: &str| {
        if translate {
            key.to_owned()
        } else {
            literal.to_owned()
        }
    };
    let body = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                min_height: Val::Px(0.0),
                padding: UiRect::all(Val::Px(6.0)),
                ..column(Val::Px(4.0))
            },
            Name::new("appearance:content"),
            ChildOf(parent),
        ))
        .id();
    let status = commands
        .spawn((
            Text::default(),
            TextFont {
                font_size: FontSize::Px(font_size),
                ..Default::default()
            },
            TextColor(LABEL_COLOR),
            ClassList::new(TEXT_CLASS),
            Node {
                flex_shrink: 0.0,
                ..Default::default()
            },
            Name::new("appearance:status"),
            ChildOf(body),
        ))
        .id();
    let labels: Vec<String> = Page::ALL
        .into_iter()
        .map(|page| {
            label(
                page.label_key(),
                match page {
                    Page::Outfits => "Outfits",
                    Page::Wearing => "Wearing",
                    Page::AddMore => "Add More",
                },
            )
        })
        .collect();
    let tabs = spawn_tab_strip(
        commands,
        body,
        &TabSpec {
            element: "appearance-tabs",
            placement: TabPlacement::BlockStart,
            labels: &labels,
            active: 0,
            tab_index: 0,
            font_size,
            strip_width: None,
            ellipsis: DEFAULT_ELLIPSIS,
            translate_labels: translate,
            names: &[],
        },
    );
    let search = spawn_search_field(
        commands,
        body,
        &SearchFieldSpec {
            tab_index: 1,
            font_size,
            min_width: 160.0,
            placeholder: "Filter outfits and items".to_owned(),
            search_glyph: true,
            ..SearchFieldSpec::new("appearance-filter")
        },
    );
    if translate && let Some(placeholder) = search.placeholder {
        commands
            .entity(placeholder)
            .insert(Translated::new("appearance-filter-placeholder"));
    }
    let choices: Vec<String> = AddFilter::all()
        .into_iter()
        .map(|choice| label(choice.label_key(), "All"))
        .collect();
    let choice = spawn_combo(
        commands,
        body,
        &ComboSpec {
            element: "appearance-add-type",
            labels: &choices,
            active: 0,
            tab_index: 2,
            font_size,
            translate_labels: translate,
        },
    );
    let table = spawn_table(commands, body, &APPEARANCE_TABLE, font_size);
    commands.entity(table.viewport).insert(TabIndex(3));
    commands.entity(table.root).insert(Node {
        flex_grow: 1.0,
        min_height: Val::Px(0.0),
        ..column(Val::Px(0.0))
    });
    let actions = commands
        .spawn((
            Node {
                flex_shrink: 0.0,
                flex_wrap: FlexWrap::Wrap,
                row_gap: Val::Px(4.0),
                align_items: AlignItems::Center,
                ..row(Val::Px(6.0))
            },
            Name::new("appearance-actions:row"),
            ChildOf(body),
        ))
        .id();
    let mut buttons = Vec::new();
    let mut tab = 4;
    for button in AppearanceButton::ALL {
        let caption = if translate {
            UiLabel::key(button.label_key())
        } else {
            UiLabel::literal(button.action())
        };
        let spawned = ui_spawn::spawn_button(
            commands,
            actions,
            ButtonSpec::flat(caption, format!("appearance-{}:button", button.action()))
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
            .observe(on_appearance_button);
        buttons.push((button, spawned.button));
    }
    AppearanceUi {
        status,
        tabs,
        filter: search.field,
        choice,
        table: table.root,
        viewport: table.viewport,
        buttons,
    }
}

/// The window as the gallery shows it: two outfits, one worn and open.
pub fn spawn_appearance_specimen(commands: &mut Commands, parent: Entity, cx: ElementCx) -> Entity {
    let ui = spawn_appearance_content(commands, parent, cx.font_size, false);
    commands
        .entity(ui.status)
        .insert(Text::new(cx.text("Now wearing: Summer")));
    commands.entity(ui.choice).insert(Node {
        display: Display::None,
        ..Default::default()
    });
    let table = SpecimenTable {
        root: ui.table,
        viewport: ui.viewport,
    };
    let values: Vec<Vec<(String, Color)>> = [
        "\u{25b8} Office",
        "\u{25be} Summer (worn)",
        "\u{2003}\u{2003}Linen shirt (worn)",
        "\u{2003}\u{2003}Straw hat (worn)",
    ]
    .into_iter()
    .map(|name| vec![(cx.text(name), LABEL_COLOR)])
    .collect();
    let _bound = spawn_specimen_table_rows(commands, table, &APPEARANCE_TABLE, &values);
    parent
}

// ---------------------------------------------------------------------------
// The list.
// ---------------------------------------------------------------------------

/// Open the window on the page a request names.
fn open_appearance(
    mut requests: MessageReader<OpenAppearance>,
    mut wanted: ResMut<WantedPage>,
    floaters: Query<(Entity, &Floater)>,
    mut panels: Query<&mut UiPanelShown>,
) {
    let Some(request) = requests.read().last() else {
        return;
    };
    let page = match request.page {
        AppearancePage::Outfits => Page::Outfits,
        AppearancePage::Wearing => Page::Wearing,
    };
    wanted.0 = Some((page, None));
    show_floater(&floaters, &mut panels, APPEARANCE_FLOATER_ID);
}

/// Turn to the page asked for, once the window's content is built.
fn apply_wanted_page(
    mut wanted: ResMut<WantedPage>,
    ui: Option<Res<AppearanceUi>>,
    mut strips: Query<&mut TabStrip>,
    mut combos: Query<&mut ComboSelection>,
) {
    let (Some((page, choice)), Some(ui)) = (wanted.0, ui) else {
        return;
    };
    let Ok(mut strip) = strips.get_mut(ui.tabs) else {
        return;
    };
    wanted.0 = None;
    strip.active = page.index();
    if let Some(choice) = choice
        && let Some(index) = AddFilter::all().iter().position(|known| *known == choice)
        && let Ok(mut combo) = combos.get_mut(ui.choice)
    {
        combo.active = index;
    }
}

/// Fetch what the lists show: the outfits' contents and the Current Outfit
/// Folder always, and the rest of the inventory for *Add More* or while
/// something worn names an item that is not at hand.
fn fetch_outfits(
    mut model: ResMut<InventoryModel>,
    ui: Option<Res<AppearanceUi>>,
    strips: Query<Ref<TabStrip>>,
    mut commands: MessageWriter<SlCommand>,
) {
    let Some(strip) = ui.and_then(|ui| strips.get(ui.tabs).ok()) else {
        return;
    };
    if !model.is_changed() && !strip.is_changed() {
        return;
    }
    let wanted: Vec<InventoryFolderKey> = outfit_folders(&model)
        .into_iter()
        .map(|info| info.folder_id)
        .chain(model.cof_key())
        .filter(|folder| model.needs_fetch(*folder))
        .collect();
    for folder in wanted {
        request_folder(&mut model, folder, &mut commands);
    }
    let everything = strip.active == Page::AddMore.index()
        || model
            .cof_key()
            .is_some_and(|cof| !links_resolve(&model, cof));
    let missing = everything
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

/// The list's inputs, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct ListSources<'w, 's> {
    /// The inventory.
    model: Res<'w, InventoryModel>,
    /// The attachments worn now.
    worn: Res<'w, WornAttachments>,
    /// The settings, for the sort order and the filter's reach.
    settings: Option<Res<'w, ViewerSettings>>,
    /// The expanded outfits.
    expanded: Res<'w, ExpandedOutfits>,
    /// The lists' own words.
    translator: Translator<'w>,
    /// The filter field.
    fields: Query<'w, 's, &'static EditableText>,
    /// The tab strip.
    strips: Query<'w, 's, &'static TabStrip>,
    /// The type *Add More* lists.
    combos: Query<'w, 's, &'static ComboSelection>,
}

/// The rows of `stamp`'s page.
fn page_rows(sources: &ListSources, stamp: &ViewStamp) -> Vec<AppearanceRow> {
    let text = |key: &str| sources.translator.get(key);
    let cx = RowContext {
        filter: &stamp.filter,
        whole_outfit: stamp.whole,
        newest_first: stamp.sort & SORT_NEWEST != 0,
        expanded: &stamp.expanded,
        worn_attachments: &sources.worn.items,
        text: &text,
    };
    match stamp.page {
        Page::Outfits => outfit_rows(&sources.model, &cx),
        Page::Wearing => wearing_rows(&sources.model, &cx),
        Page::AddMore => {
            let choice = AddFilter::all()
                .get(stamp.choice)
                .copied()
                .unwrap_or(AddFilter::All);
            add_rows(&sources.model, choice, &cx)
        }
    }
}

/// Rebuild the rows when anything they show moved, keeping the selection.
fn rebuild_appearance_view(
    sources: ListSources,
    ui: Option<Res<AppearanceUi>>,
    mut view: ResMut<AppearanceView>,
    mut selected: ResMut<SelectedRows>,
    mut tables: Query<&mut TableState>,
    mut lists: Query<&mut VirtualList>,
) {
    let Some(ui) = ui else {
        return;
    };
    let Ok(mut table) = tables.get_mut(ui.table) else {
        return;
    };
    let picked: Vec<AppearanceRowKey> = table
        .selected()
        .iter()
        .filter_map(|index| view.rows.get(*index).map(|row| row.key))
        .collect();
    if picked != selected.0 {
        selected.0 = picked;
    }
    let (sort, whole) = list_settings(sources.settings.as_deref());
    let page = sources
        .strips
        .get(ui.tabs)
        .ok()
        .and_then(|strip| Page::ALL.get(strip.active).copied())
        .unwrap_or_default();
    let stamp = ViewStamp {
        page,
        filter: sources
            .fields
            .get(ui.filter)
            .map(|field| field.value().to_string())
            .unwrap_or_default(),
        choice: sources
            .combos
            .get(ui.choice)
            .map(|combo| combo.active)
            .unwrap_or_default(),
        sort,
        whole,
        expanded: sources.expanded.0.clone(),
    };
    if view.built.as_ref() == Some(&stamp)
        && !sources.model.is_changed()
        && !sources.worn.is_changed()
        && !sources.translator.changed()
    {
        return;
    }
    let rows = page_rows(&sources, &stamp);
    let indices: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter(|(_index, row)| selected.0.contains(&row.key))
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

/// The selection, sorted into what the actions act on.
struct Selection<'a> {
    /// The selected outfits.
    outfits: Vec<InventoryFolderKey>,
    /// The items the other selected rows stand for.
    items: Vec<&'a ItemInfo>,
}

impl<'a> Selection<'a> {
    /// What the rows `keys` of `view` stand for.
    fn of(view: &AppearanceView, model: &'a InventoryModel, keys: &[AppearanceRowKey]) -> Self {
        let mut selection = Self {
            outfits: Vec::new(),
            items: Vec::new(),
        };
        for row in view.rows.iter().filter(|row| keys.contains(&row.key)) {
            match row.key {
                AppearanceRowKey::Outfit(folder) => selection.outfits.push(folder),
                _other => selection
                    .items
                    .extend(row.target.and_then(|target| model.find_item(target))),
            }
        }
        selection
    }

    /// The one selected outfit, with nothing else selected.
    const fn one_outfit(&self) -> Option<InventoryFolderKey> {
        match (self.outfits.as_slice(), self.items.is_empty()) {
            ([outfit], true) => Some(*outfit),
            _other => None,
        }
    }

    /// Whether some selected item is worn and may be taken off.
    fn removable(&self, model: &InventoryModel, worn: &WornAttachments, rlv: &RlvGate) -> bool {
        self.items.iter().any(|item| {
            can_take_off(model, item, &worn.items) && rlv.allows_take_off(item.item_id.uuid())
        })
    }

    /// Whether some selected item is not worn.
    fn wearable(&self, model: &InventoryModel, worn: &WornAttachments) -> bool {
        self.items.iter().any(|item| !is_on(model, item, worn))
    }
}

/// Whether `item` is worn.
fn is_on(model: &InventoryModel, item: &ItemInfo, worn: &WornAttachments) -> bool {
    crate::inventory_actions::is_worn(item, model.worn_wearables(), model.cof_items(), &worn.items)
}

/// What decides whether a control applies, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct ControlFacts<'w, 's> {
    /// The rows.
    view: Res<'w, AppearanceView>,
    /// The selected ones.
    selected: Res<'w, SelectedRows>,
    /// The inventory.
    model: Res<'w, InventoryModel>,
    /// The attachments worn now.
    worn: Res<'w, WornAttachments>,
    /// What RLV leaves of taking off and replacing.
    rlv: RlvGate<'w, 's>,
}

/// Write the status line, show the type choice on its tab only, and grey the
/// buttons that have nothing to act on.
fn sync_appearance_controls(
    ui: Option<Res<AppearanceUi>>,
    facts: ControlFacts,
    translator: Translator,
    disabled: DisabledButtons,
    mut texts: Query<&mut Text>,
    mut nodes: Query<&mut Node>,
    mut commands: Commands,
) {
    let Some(ui) = ui else {
        return;
    };
    if !facts.view.is_changed()
        && !facts.selected.is_changed()
        && !facts.model.is_changed()
        && !ui.is_added()
    {
        return;
    }
    let model = &facts.model;
    let dirty = is_outfit_dirty(model);
    let base = base_outfit(model);
    let status = base.map_or_else(
        || translator.get("appearance-status-none"),
        |info| {
            let key = if dirty {
                "appearance-status-unsaved"
            } else {
                "appearance-status-worn"
            };
            translator.format(key, &TransArgs::new().text("name", &info.name))
        },
    );
    if let Ok(mut text) = texts.get_mut(ui.status) {
        set_text(&mut text, &status);
    }
    let page = facts.view.built.as_ref().map(|stamp| stamp.page);
    let display = if page == Some(Page::AddMore) {
        Display::Flex
    } else {
        Display::None
    };
    if let Ok(mut node) = nodes.get_mut(ui.choice)
        && node.display != display
    {
        node.display = display;
    }
    let selection = Selection::of(&facts.view, model, &facts.selected.0);
    let replaceable = facts.rlv.allows_outfit_replace();
    for (button, entity) in &ui.buttons {
        let on = match button {
            AppearanceButton::Wear => {
                (selection.one_outfit().is_some() && replaceable)
                    || (selection.outfits.is_empty() && selection.wearable(model, &facts.worn))
            }
            AppearanceButton::TakeOff => selection.removable(model, &facts.worn, &facts.rlv),
            AppearanceButton::Save => dirty,
            AppearanceButton::SaveAs => model.cof_key().is_some(),
            AppearanceButton::Undo => dirty && replaceable,
            AppearanceButton::Options => true,
        };
        set_action_button_enabled(&mut commands, &disabled, *entity, on);
    }
}

/// Build the cell of each freshly pooled row and attach its press observer.
fn populate_rows(
    mut commands: Commands,
    ui: Option<Res<AppearanceUi>>,
    new_rows: Query<(Entity, &ChildOf), Added<VirtualRow>>,
) {
    let Some(ui) = ui else {
        return;
    };
    for (row_entity, child_of) in &new_rows {
        if child_of.parent() != ui.viewport {
            continue;
        }
        let cells = spawn_table_row(&mut commands, row_entity, ui.table, &APPEARANCE_TABLE);
        if let Some(cell) = cells.cell(COL_LAYER) {
            spawn_layer_arrows(&mut commands, cell, row_entity);
        }
        commands
            .entity(row_entity)
            .insert(BoundRow(None))
            .observe(on_row_press);
    }
}

/// The arrows of a pooled row (`panel_clothing_list_item.xml`'s `btn_move_up`
/// and `btn_move_down`), hidden until the row shows a layer that can move.
fn spawn_layer_arrows(commands: &mut Commands, cell: Entity, row: Entity) {
    for (direction, glyph, name) in [
        (LayerMove::Outward, "\u{25b2}", "appearance-move-out"),
        (LayerMove::Inward, "\u{25bc}", "appearance-move-in"),
    ] {
        let spawned = ui_spawn::spawn_button(
            commands,
            cell,
            ButtonSpec::flat(UiLabel::literal(glyph), format!("{name}:button"))
                .name_key(name)
                .padding(3.0, 0.0)
                .compact()
                .colors(ACTION_BACKGROUND, ACTION_BACKGROUND)
                .label_color(LABEL_COLOR)
                .font_size(FONT_SIZE - 3.0)
                .label_class(TEXT_CLASS)
                .no_wrap(),
        );
        commands
            .entity(spawned.button)
            .insert((LayerArrow { row, direction }, Visibility::Hidden))
            .observe(on_layer_arrow);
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
    /// The layers' arrows.
    arrows: Query<'w, 's, (&'static LayerArrow, &'static mut Visibility)>,
}

/// Bind each pooled row to what it now shows.
fn bind_rows(
    view: Res<AppearanceView>,
    ui: Option<Res<AppearanceUi>>,
    tables: Query<Ref<TableState>>,
    mut cells: RowCells,
) {
    let Some(ui) = ui else {
        return;
    };
    let Ok(table) = tables.get(ui.table) else {
        return;
    };
    let refresh_all = view.is_changed() || table.is_changed();
    for (row_entity, row, child_of, row_cells, mut bound) in &mut cells.rows {
        if child_of.parent() != ui.viewport || (!refresh_all && !row.is_changed()) {
            continue;
        }
        let data = row.index.and_then(|index| view.rows.get(index));
        bound.0 = data.map(|data| data.key);
        let color = match bound.0 {
            Some(AppearanceRowKey::Heading(_) | AppearanceRowKey::Empty(_)) => DIM_LABEL_COLOR,
            _other => LABEL_COLOR,
        };
        if let Some(cell) = row_cells.cell(COL_NAME) {
            let text = data.map_or("", |data| data.text.as_str());
            set_table_cell(&mut cells.texts, cell, text, color);
        }
        for (arrow, mut visibility) in &mut cells.arrows {
            if arrow.row != row_entity {
                continue;
            }
            let shown = data.is_some_and(|data| match arrow.direction {
                LayerMove::Outward => data.can_move_out,
                LayerMove::Inward => data.can_move_in,
            });
            visibility.set_if_neq(if shown {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            });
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
    ui: Option<Res<'w, AppearanceUi>>,
    /// The expanded outfits.
    expanded: Option<ResMut<'w, ExpandedOutfits>>,
    /// The page a double click turns to.
    wanted: Option<ResMut<'w, WantedPage>>,
    /// The double click.
    tracker: Option<ResMut<'w, RowClickTracker>>,
    /// The keyboard focus.
    focus: Option<ResMut<'w, InputFocus>>,
    /// The keys held, which make a press a change to the selection only.
    keys: Option<Res<'w, ButtonInput<KeyCode>>>,
    /// The menu a secondary press opens.
    menus: Option<ResMut<'w, Messages<OpenContextMenu>>>,
    /// The window's actions.
    actions: Option<ResMut<'w, Messages<UiAction>>>,
}

/// The menu for a secondary press on the row `key` and the conditions that
/// hold for it; `None` for a row without one.
fn row_menu(
    key: AppearanceRowKey,
    facts: &ControlFacts,
) -> Option<(&'static MenuDef, Vec<&'static str>)> {
    // The press over an unselected row acts on that row: the table selects it
    // this frame, after the press's observer has run.
    let keys = if facts.selected.0.contains(&key) {
        facts.selected.0.clone()
    } else {
        vec![key]
    };
    let model = &facts.model;
    let selection = Selection::of(&facts.view, model, &keys);
    let mut held = Vec::new();
    match key {
        AppearanceRowKey::Outfit(_) => {
            if selection.one_outfit().is_some() {
                held.push(COND_ONE_OUTFIT);
                if facts.rlv.allows_outfit_replace() {
                    held.push(COND_REPLACEABLE);
                }
            }
            let base = base_outfit(model).map(|info| info.folder_id);
            if !selection.outfits.iter().any(|outfit| Some(*outfit) == base) {
                held.push(COND_DELETABLE);
            }
            Some((&OUTFIT_MENU, held))
        }
        AppearanceRowKey::Item(_) => {
            if selection.wearable(model, &facts.worn) {
                held.push(COND_WEARABLE);
            }
            if selection.removable(model, &facts.worn, &facts.rlv) {
                held.push(COND_REMOVABLE);
            }
            if let [item] = selection.items.as_slice() {
                held.push(COND_SHOWABLE);
                if item.inv_type == InventoryType::Wearable
                    && item.permissions.owner.contains(Permissions::MODIFY)
                    && is_on(model, item, &facts.worn)
                {
                    held.push(COND_EDITABLE);
                }
            }
            Some((&ITEM_MENU, held))
        }
        AppearanceRowKey::Heading(_) | AppearanceRowKey::Empty(_) => None,
    }
}

/// A press on a row. A plain primary press opens or closes an outfit; a double
/// click takes a worn item off or wears another, and turns from an empty slot
/// to what fits it. A secondary press opens the menu over the selection (the
/// table's own observer selects the row).
fn on_row_press(
    press: On<PointerPress>,
    rows: Query<&BoundRow>,
    double_click: DoubleClickWindow,
    facts: ControlFacts,
    cx: RowPressCx,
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
            if let AppearanceRowKey::Outfit(folder) = key {
                if let Some(mut expanded) = cx.expanded
                    && !expanded.0.remove(&folder)
                {
                    expanded.0.insert(folder);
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
            if let AppearanceRowKey::Empty(slot) = key {
                if let Some(mut wanted) = cx.wanted {
                    wanted.0 = Some((Page::AddMore, Some(AddFilter::Slot(slot))));
                }
                return;
            }
            // The first press selected the row, so the action's selection is
            // the item pressed.
            let selection = Selection::of(&facts.view, &facts.model, &[key]);
            let action = if selection.removable(&facts.model, &facts.worn, &facts.rlv) {
                "take-off"
            } else if selection.wearable(&facts.model, &facts.worn) {
                "wear"
            } else {
                return;
            };
            if let Some(mut actions) = cx.actions {
                actions.write(UiAction {
                    element: APPEARANCE_ELEMENT,
                    action,
                });
            }
        }
        PointerButton::Secondary => {
            if let Some((menu, conditions)) = row_menu(key, &facts)
                && let Some(mut menus) = cx.menus
            {
                menus.write(OpenContextMenu {
                    menu,
                    at: press.pointer.position,
                    element: APPEARANCE_ELEMENT,
                    conditions,
                });
            }
        }
        PointerButton::Middle => {}
    }
}

/// A press on a layer's arrow: ask for the move, and leave the row alone.
fn on_layer_arrow(
    mut press: On<PointerPress>,
    arrows: Query<&LayerArrow>,
    rows: Query<&BoundRow>,
    moves: Option<ResMut<Messages<MoveLayer>>>,
) {
    if press.button != PointerButton::Primary {
        return;
    }
    let Ok(arrow) = arrows.get(press.entity) else {
        return;
    };
    press.propagate(false);
    if let Ok(BoundRow(Some(AppearanceRowKey::Item(link)))) = rows.get(arrow.row)
        && let Some(mut moves) = moves
    {
        moves.write(MoveLayer {
            link: *link,
            direction: arrow.direction,
        });
    }
}

/// Move the clothing layers whose arrows were pressed, by rewriting the order
/// tokens of their slot's links. The bake follows the folder: the grid's on a
/// new version of it, this viewer's own on the reread of it.
fn move_layers(
    mut moves: MessageReader<MoveLayer>,
    model: Res<InventoryModel>,
    mut commands: MessageWriter<SlCommand>,
) {
    for MoveLayer { link, direction } in moves.read() {
        write_cof_commands(
            &model,
            move_layer_commands(&cof_links_with_slots(&model), *link, *direction),
            &mut commands,
        );
    }
}

/// A press on a button: open the options menu, or write the button's action.
fn on_appearance_button(
    mut press: On<PointerPress>,
    buttons: Query<&AppearanceButton>,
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
    if button == AppearanceButton::Options {
        let (sort, whole) = list_settings(settings.as_deref());
        let mut conditions = vec![if sort & SORT_NEWEST == 0 {
            COND_BY_NAME
        } else {
            COND_NEWEST
        }];
        if whole {
            conditions.push(COND_WHOLE);
        }
        if let Some(mut menus) = menus {
            menus.write(OpenContextMenu {
                menu: &OPTIONS_MENU,
                at: press.pointer.position,
                element: APPEARANCE_ELEMENT,
                conditions,
            });
        }
    } else if let Some(mut actions) = actions {
        actions.write(UiAction {
            element: APPEARANCE_ELEMENT,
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
struct AppearanceOut<'w> {
    /// The wire.
    commands: MessageWriter<'w, SlCommand>,
    /// The whole-outfit wears.
    outfits: MessageWriter<'w, WearOutfitFolder>,
    /// The gestures of what is added.
    gestures: MessageWriter<'w, ActivateGesturesOfOutfit>,
    /// The editor Edit opens.
    editor: MessageWriter<'w, OpenWearableEditor>,
    /// Show Original.
    reveal: MessageWriter<'w, RevealInventoryItem>,
    /// The prompts.
    notify: MessageWriter<'w, ShowNotification>,
    /// The settings the options menu writes.
    settings: Option<ResMut<'w, ViewerSettings>>,
    /// The outfits it expands.
    expanded: ResMut<'w, ExpandedOutfits>,
    /// What waits on an answer.
    prompts: ResMut<'w, OutfitPrompts>,
}

impl AppearanceOut<'_> {
    /// Wear, add or take off the outfit `folder`.
    fn wear(&mut self, folder: InventoryFolderKey, mode: OutfitWearMode) {
        self.outfits.write(WearOutfitFolder { folder, mode });
    }

    /// Show `notification` about `prompt`, unless one is still open.
    fn ask(&mut self, prompt: Prompt, notification: ShowNotification) {
        if self.prompts.open.is_none() {
            self.prompts.open = Some(prompt);
            self.notify.write(notification);
        }
    }

    /// Write a setting, for every avatar as the reference does.
    fn set(&mut self, name: &str, value: SettingValue) {
        if let Some(settings) = self.settings.as_mut() {
            settings.set(Scope::Global, name, value);
        }
    }
}

/// The commands that save what is worn into `folder` and name it as the
/// outfit worn. The folder's links go through the wire, the Current Outfit
/// Folder's own through [`write_cof_commands`].
fn save_worn_into(
    model: &InventoryModel,
    folder: InventoryFolderKey,
    name: &str,
    commands: &mut MessageWriter<SlCommand>,
) {
    let batch = save_commands(
        folder,
        model.loaded_items_of(folder),
        &cof_links_with_slots(model),
    );
    for command in batch {
        commands.write(SlCommand(command));
    }
    query_folder_page(folder, commands);
    write_cof_commands(
        model,
        base_link_commands(model.cof_key(), model.cof_items(), Some((folder, name))),
        commands,
    );
}

/// Carry out the window's actions on the selection — the buttons' and the
/// menus'.
fn handle_appearance_actions(
    mut actions: MessageReader<UiAction>,
    facts: ControlFacts,
    gestures: Res<ActiveGestures>,
    identity: Option<Res<SlIdentity>>,
    translator: Translator,
    mut out: AppearanceOut,
) {
    let model = &facts.model;
    let wearer = OutfitWearer {
        worn_attachments: &facts.worn.items,
        active_gestures: &gestures.items,
        own_agent: identity.and_then(|identity| identity.agent_id),
    };
    for action in actions.read() {
        if action.element != APPEARANCE_ELEMENT {
            continue;
        }
        let selection = Selection::of(&facts.view, model, &facts.selected.0);
        let outfit = selection
            .one_outfit()
            .and_then(|folder| model.folder_info(folder));
        match action.action {
            "wear" if outfit.is_none() => {
                let pieces = crate::outfits::resolve_pieces(model, selection.items);
                add_to_outfit(model, &pieces, wearer, &mut out.commands, &mut out.gestures);
            }
            "take-off" => {
                let mut pieces = crate::outfits::resolve_pieces(model, selection.items);
                pieces.retain(|piece| facts.rlv.allows_take_off(piece.item_id.uuid()));
                remove_from_outfit(model, &pieces, wearer, &mut out.commands);
            }
            "wear" | "replace" => {
                if let Some(outfit) = outfit {
                    out.wear(outfit.folder_id, OutfitWearMode::Replace);
                }
            }
            "add" => {
                if let Some(outfit) = outfit {
                    out.wear(outfit.folder_id, OutfitWearMode::Add);
                }
            }
            "remove" => {
                if let Some(outfit) = outfit {
                    out.wear(outfit.folder_id, OutfitWearMode::Remove);
                }
            }
            "undo" => {
                if let Some(base) = base_outfit(model) {
                    out.wear(base.folder_id, OutfitWearMode::Replace);
                }
            }
            "save" => {
                if let Some(base) = base_outfit(model) {
                    save_worn_into(model, base.folder_id, &base.name, &mut out.commands);
                }
            }
            "save-as" => {
                let name = base_outfit(model).map_or_else(
                    || translator.get("appearance-new-outfit"),
                    |info| info.name.clone(),
                );
                out.notify
                    .write(ShowNotification::new(SAVE_OUTFIT_AS.name()).arg("DESC", name));
            }
            "rename" => {
                if let Some(outfit) = outfit {
                    out.ask(
                        Prompt::Rename(outfit.folder_id),
                        ShowNotification::new(RENAME_OUTFIT.name()).arg("NAME", &outfit.name),
                    );
                }
            }
            "overwrite" => {
                if let Some(outfit) = outfit {
                    out.ask(
                        Prompt::Overwrite(outfit.folder_id),
                        ShowNotification::new(CONFIRM_OVERWRITE.name()),
                    );
                }
            }
            "delete" => {
                let question = outfit.map_or_else(
                    || ShowNotification::new(DELETE_OUTFITS.name()),
                    |outfit| ShowNotification::new(DELETE_OUTFIT.name()).arg("NAME", &outfit.name),
                );
                if !selection.outfits.is_empty() {
                    out.ask(Prompt::Delete(selection.outfits), question);
                }
            }
            "edit" => {
                if let [item] = selection.items.as_slice() {
                    out.editor.write(OpenWearableEditor {
                        item: (*item).clone(),
                    });
                }
            }
            "show-original" => {
                if let [item] = selection.items.as_slice() {
                    out.reveal.write(RevealInventoryItem(item.item_id));
                }
            }
            "expand-all" => {
                out.expanded.0 = outfit_folders(model)
                    .into_iter()
                    .map(|info| info.folder_id)
                    .collect();
            }
            "collapse-all" => out.expanded.0.clear(),
            "sort-name" | "sort-newest" => {
                let (sort, _whole) = list_settings(out.settings.as_deref());
                let sort = if action.action == "sort-newest" {
                    sort | SORT_NEWEST
                } else {
                    sort & !SORT_NEWEST
                };
                out.set(SETTING_SORT_ORDER, SettingValue::I32(sort));
            }
            "whole-outfit" => {
                let (_sort, whole) = list_settings(out.settings.as_deref());
                out.set(SETTING_FILTER_FULL_LIST, SettingValue::Bool(!whole));
            }
            _other => {}
        }
    }
}

/// Copy the names of everything worn to the clipboard, whatever tab or filter
/// is showing. A system of its own: the lists read the settings and the
/// expanded outfits, which [`handle_appearance_actions`] writes.
fn copy_outfit_list(
    mut actions: MessageReader<UiAction>,
    sources: ListSources,
    clipboard: Option<ResMut<bevy::clipboard::Clipboard>>,
) {
    let asked = actions
        .read()
        .any(|action| action.element == APPEARANCE_ELEMENT && action.action == "copy-list");
    if !asked {
        return;
    }
    let rows = page_rows(
        &sources,
        &ViewStamp {
            page: Page::Wearing,
            ..ViewStamp::default()
        },
    );
    if let Some(mut clipboard) = clipboard
        && let Err(error) = clipboard.set_text(clipboard_text(&rows))
    {
        warn!("appearance: could not copy the outfit list: {error}");
    }
}

/// The name an answered prompt gives, if it was accepted with one.
fn answered_name(response: &NotificationResponse, prompt: TemplateRef<OkCancel>) -> Option<String> {
    (response.answer(prompt) == Some(OkCancel::Ok))
        .then(|| response.input.as_deref().map(str::trim))
        .flatten()
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
}

/// Carry out an answered prompt: make the new outfit's folder, rename an
/// outfit, save what is worn into it, or move outfits to the Trash.
fn answer_outfit_prompts(
    mut responses: MessageReader<NotificationResponse>,
    mut prompts: ResMut<OutfitPrompts>,
    model: Res<InventoryModel>,
    mut commands: MessageWriter<SlCommand>,
) {
    for response in responses.read() {
        if let Some(name) = answered_name(response, SAVE_OUTFIT_AS) {
            let Some(parent) = model
                .folder_by_type(FolderType::MyOutfits)
                .or_else(|| model.agent_root())
            else {
                warn!("appearance: no folder to save the outfit in");
                continue;
            };
            let requested = InventoryFolderKey::from(Uuid::new_v4());
            prompts.saving_as = Some(requested);
            commands.write(SlCommand(Command::CreateInventoryFolder {
                folder_id: requested,
                parent_id: parent,
                folder_type: FolderType::Outfit,
                name,
            }));
            continue;
        }
        let ours = [
            RENAME_OUTFIT,
            CONFIRM_OVERWRITE,
            DELETE_OUTFITS,
            DELETE_OUTFIT,
        ]
        .into_iter()
        .any(|template| response.is_for(template));
        if !ours {
            continue;
        }
        match prompts.open.take() {
            Some(Prompt::Rename(folder)) => {
                let info = model.folder_info(folder);
                if let (Some(name), Some(info)) = (answered_name(response, RENAME_OUTFIT), info)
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
            Some(Prompt::Overwrite(folder)) => {
                if response.answer(CONFIRM_OVERWRITE) == Some(OkCancel::Ok)
                    && let Some(info) = model.folder_info(folder)
                {
                    save_worn_into(&model, folder, &info.name, &mut commands);
                }
            }
            Some(Prompt::Delete(folders)) => {
                let accepted = response.answer(DELETE_OUTFITS) == Some(OkCancel::Ok)
                    || response.answer(DELETE_OUTFIT) == Some(OkCancel::Ok);
                let base = base_outfit(&model).map(|info| info.folder_id);
                if accepted && let Some(trash) = model.folder_by_type(FolderType::Trash) {
                    for folder_id in folders.into_iter().filter(|folder| Some(*folder) != base) {
                        commands.write(SlCommand(Command::MoveInventoryFolder {
                            folder_id,
                            parent_id: trash,
                        }));
                    }
                    commands.write(SlCommand(Command::QueryInventoryFolders));
                }
            }
            None => {}
        }
    }
}

/// Fill the folder Save As asked for once the grid has made it, which on
/// Second Life is under an id of its own, and name it as the outfit worn.
fn fill_saved_outfit(
    mut events: MessageReader<SlEvent>,
    mut prompts: ResMut<OutfitPrompts>,
    model: Res<InventoryModel>,
    mut commands: MessageWriter<SlCommand>,
) {
    for event in events.read() {
        if let SlSessionEvent::InventoryFolderCreated { requested, folder } = &event.0
            && prompts.saving_as == Some(*requested)
        {
            prompts.saving_as = None;
            save_worn_into(&model, folder.folder_id, &folder.name, &mut commands);
            commands.write(SlCommand(Command::QueryInventoryFolders));
        }
    }
}

#[cfg(test)]
mod tests;
