//! The AO window (World ▸ Animation Overrider, the toolbar's AO button): the
//! reference's `FloaterAO` (`ao.cpp`, `floater_ao.xml`, `panel_ao.xml`).
//!
//! It has two forms, switched by **more** / **less** and remembered in
//! `UseFullAOInterface`:
//!
//! - the **small** one: the set combo (picking a set plays it), previous /
//!   next animation of the current state, and **Sits**;
//! - the **full** one: the set combo (picking a set shows it), **Activate**
//!   (play it), **Default**, add (a new empty set or a clone of the current
//!   one, named in `NewAOSet`) and remove (`RemoveAOSet`), **Override Sits**,
//!   **Be smart** and **Disable Stands in Mouselook**, the state combo, the
//!   state's list, move up / down, rename (a group, `RenameAOGroup`) and
//!   delete, the track combo with **+** for a new track, **Cycle**,
//!   **Randomize order** and the cycle time, **Reload**, previous / next.
//!
//! The list shows a state's steps: a single animation, or a group playing
//! together (`[+]` / `[-]`, its members indented below it while expanded),
//! the playing one bold; with a track picked, the track's animations. A
//! double-click plays a row; the context menu expands or collapses a group,
//! renames it, moves a member out, finds an animation's original in the
//! inventory and deletes. Dropping animations on the full window adds them to
//! the list, merges them with the single animation under the pointer into a
//! group or adds them to the group under it, or adds them to the track shown;
//! a folder becomes a group (or pours its animations into the track); a
//! notecard is imported as a new set.
//!
//! Reference (Firestorm, read-only): `ao.cpp`, `floater_ao.xml`,
//! `panel_ao.xml`.

use std::collections::BTreeSet;

use bevy::input_focus::InputFocus;
use bevy::input_focus::tab_navigation::TabIndex;
use bevy::prelude::*;
use bevy::text::{EditableText, FontCx, LayoutCx};
use bevy::ui::Checked;
use bevy::ui_widgets::ValueChange;
use bevy_flair::style::components::ClassList;
use sl_client_bevy::{InventoryFolderKey, InventoryKey, InventoryType, Uuid};
use sl_settings::SettingValue;
use sl_viewer_intents::{ItemsDropTarget, ItemsDropped};
use sl_viewer_inventory::inventory::{InventoryModel, RevealInventoryItem};
use sl_viewer_notifications::{NotificationResponse, OkCancel, ShowNotification, TemplateRef};
use sl_viewer_settings::ViewerSettings;
use sl_viewer_ui_core::double_click::DoubleClickWindow;
use sl_viewer_ui_core::i18n::{Translated, Translator};
use sl_viewer_ui_core::semantic::{Role, Semantic};
use sl_viewer_ui_core::skin::{
    DisabledButtons, LIST_ROW_CLASS, LIST_SURFACE_CLASS, SELECTED_CLASS, TEXT_CLASS,
    set_action_button_enabled,
};
use sl_viewer_ui_core::skin_palette::SkinPalette;
use sl_viewer_ui_core::ui::{UiRoot, UiScaffoldSystems, column, row};
use sl_viewer_ui_core::ui_element::{ElementCx, UiAction};
use sl_viewer_ui_core::ui_font::UiFont;
use sl_viewer_ui_core::ui_spawn::{self, ButtonSpec, UiLabel};
use sl_viewer_ui_core::ui_text::set_editor_text;
use sl_viewer_ui_widgets::floater::{
    DeferredFloaterContent, FloaterCaps, FloaterHandle, FloaterSpec, floater_shown, spawn_floater,
};
use sl_viewer_ui_widgets::menu::{MenuCommand, MenuDef, MenuItemDef, OpenContextMenu};
use sl_viewer_ui_widgets::ui_checkbox::{CheckboxSpec, spawn_checkbox};
use sl_viewer_ui_widgets::ui_combo::{
    ComboChanged, ComboSelection, ComboSpec, SetComboOptions, spawn_combo,
};
use sl_viewer_ui_widgets::ui_spinner::FieldCommits;
use sl_viewer_ui_widgets::ui_text_input::{TextInputKind, TextInputSpec, spawn_text_input};

use crate::engine::CycleMode;
use crate::folders::is_valid_name;
use crate::set::{AoSet, AoState, StateData};
use crate::{AddTarget, AoRequest, AoRuntime, RowRef, SETTING_FULL_INTERFACE, setting_on};

/// The window's stable id (`animation_overrider`).
pub const AO_FLOATER_ID: &str = "animation-overrider";

/// The element the list's context menu reports its actions under.
const LIST_ELEMENT: &str = "ao-list";

/// The element the add menu reports its actions under.
const ADD_ELEMENT: &str = "ao-add";

/// The window's text size, in logical pixels.
const FONT_SIZE: f32 = 13.0;

/// The ordinary text colour.
const LABEL_COLOR: Color = SkinPalette::FALLBACK.text_primary;

/// The muted text colour (the list's comment).
const DIM_LABEL_COLOR: Color = SkinPalette::FALLBACK.text_muted;

/// The buttons' background.
const ACTION_BACKGROUND: Color = Color::srgb(0.24, 0.29, 0.38);

/// The name prompt of a new set.
const NEW_AO_SET: TemplateRef<OkCancel> = TemplateRef::new("NewAOSet");

/// The confirmation of a set's removal.
const REMOVE_AO_SET: TemplateRef<OkCancel> = TemplateRef::new("RemoveAOSet");

/// The name prompt of a group.
const RENAME_AO_GROUP: TemplateRef<OkCancel> = TemplateRef::new("RenameAOGroup");

/// The types the window takes dropped (`handleDragAndDrop`).
const DROPPED_TYPES: &[InventoryType] = &[InventoryType::Animation, InventoryType::Notecard];

/// Condition: the menu's row is a group.
const COND_GROUP: &str = "ao-group";
/// Condition: the menu's group is expanded.
const COND_EXPANDED: &str = "ao-expanded";
/// Condition: the menu's group is collapsed.
const COND_COLLAPSED: &str = "ao-collapsed";
/// Condition: the menu's row is a group member.
const COND_MEMBER: &str = "ao-member";
/// Condition: the menu's row is an animation whose original is in the
/// inventory.
const COND_FINDABLE: &str = "ao-findable";

/// The list's context menu (`onRowRightClick`).
static LIST_MENU: MenuDef = MenuDef {
    label_key: "ao-title",
    items: &[
        MenuItemDef::Command(
            MenuCommand::new("ao-cm-expand", "expand")
                .visible_when(COND_GROUP)
                .visible_when(COND_COLLAPSED),
        ),
        MenuItemDef::Command(
            MenuCommand::new("ao-cm-collapse", "collapse")
                .visible_when(COND_GROUP)
                .visible_when(COND_EXPANDED),
        ),
        MenuItemDef::Command(
            MenuCommand::new("ao-cm-rename-group", "rename-group").visible_when(COND_GROUP),
        ),
        MenuItemDef::Command(
            MenuCommand::new("ao-cm-move-out", "move-out").visible_when(COND_MEMBER),
        ),
        MenuItemDef::Command(
            MenuCommand::new("ao-cm-find-original", "find-original").enabled_when(COND_FINDABLE),
        ),
        MenuItemDef::Separator,
        MenuItemDef::Command(MenuCommand::new("ao-cm-delete", "delete")),
    ],
};

/// The add button's menu (`ao_add`'s flyout).
static ADD_MENU: MenuDef = MenuDef {
    label_key: "ao-title",
    items: &[
        MenuItemDef::Command(MenuCommand::new("ao-add-blank", "new-empty")),
        MenuItemDef::Command(MenuCommand::new("ao-add-clone", "clone")),
    ],
};

// ---------------------------------------------------------------------------
// The rows, pure.
// ---------------------------------------------------------------------------

/// What a list row is (`RowInfo::mKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    /// A step of one animation (`single`).
    Single,
    /// A group step (`group`), expanded or not.
    Group {
        /// Whether its members are shown below it.
        expanded: bool,
    },
    /// A member of an expanded group (`member`).
    Member,
    /// An animation of a track (`trackmember`).
    Track,
}

/// One row of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListRow {
    /// What it is.
    pub kind: RowKind,
    /// The step, member or track animation it shows.
    pub row: RowRef,
    /// Its text, with a group's `[+]` / `[-]` and a member's indent.
    pub text: String,
    /// Whether it plays (bold).
    pub playing: bool,
    /// The inventory item of its animation, for Find Original (a group has
    /// none).
    pub original: Option<InventoryKey>,
}

/// The rows of `state`, or of its track `track` (`updateAnimationList`): a
/// group is collapsed unless its folder is in `expanded`.
#[must_use]
pub fn list_rows(
    state: &StateData,
    track: Option<usize>,
    expanded: &BTreeSet<Uuid>,
) -> Vec<ListRow> {
    if let Some(track) = track {
        let Some(found) = state.tracks.get(track) else {
            return Vec::new();
        };
        return found
            .animations
            .iter()
            .enumerate()
            .map(|(index, animation)| ListRow {
                kind: RowKind::Track,
                row: RowRef::Track(track, index),
                text: animation.name.clone(),
                playing: found.playing.is_some() && found.current == index,
                original: Some(animation.original_id),
            })
            .collect();
    }
    let active = !state.playing.is_empty();
    let mut rows = Vec::new();
    for (index, step) in state.steps.iter().enumerate() {
        let playing = active && state.current == index;
        if step.is_group {
            let open = expanded.contains(&step.inventory_id);
            let mark = if open { "[-] " } else { "[+] " };
            rows.push(ListRow {
                kind: RowKind::Group { expanded: open },
                row: RowRef::Step(index),
                text: format!("{mark}{}", step.name),
                playing,
                original: None,
            });
            if open {
                rows.extend(
                    step.members
                        .iter()
                        .enumerate()
                        .map(|(member, animation)| ListRow {
                            kind: RowKind::Member,
                            row: RowRef::Member(index, member),
                            text: format!("      {}", animation.name),
                            playing,
                            original: Some(animation.original_id),
                        }),
                );
            }
        } else {
            rows.push(ListRow {
                kind: RowKind::Single,
                row: RowRef::Step(index),
                text: step.name.clone(),
                playing,
                original: step.members.first().map(|animation| animation.original_id),
            });
        }
    }
    rows
}

/// What the list's buttons may do with the selection.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the four buttons under the list, each on or off for the selection"
)]
pub struct RowButtons {
    /// Move up.
    pub up: bool,
    /// Move down.
    pub down: bool,
    /// Rename (a group).
    pub rename: bool,
    /// Delete.
    pub delete: bool,
}

/// What the buttons may do with `selected` rows of `rows` in a state of
/// `steps` steps (`updateSmart`'s button half): a single step selected moves
/// within the list, a group selected alone renames, anything deletes.
#[must_use]
pub fn row_buttons(rows: &[ListRow], selected: &BTreeSet<usize>, steps: usize) -> RowButtons {
    let picked: Vec<&ListRow> = selected
        .iter()
        .filter_map(|index| rows.get(*index))
        .collect();
    let mut buttons = RowButtons {
        delete: !picked.is_empty(),
        ..RowButtons::default()
    };
    if let [only] = picked.as_slice() {
        if let RowRef::Step(step) = only.row {
            buttons.up = step > 0;
            buttons.down = step.saturating_add(1) < steps;
        }
        buttons.rename = matches!(only.kind, RowKind::Group { .. });
    }
    buttons
}

/// The notice refusing `name` for a new set among `sets`, if any
/// (`onNewSetConfirm`): it must be a valid folder name and new.
#[must_use]
pub fn refuse_set_name(name: &str, sets: &[AoSet]) -> Option<ShowNotification> {
    if !is_valid_name(name) {
        return Some(ShowNotification::new("NewAOCantContainNonASCII").arg("AO_SET_NAME", name));
    }
    sets.iter()
        .any(|set| set.name == name)
        .then(|| ShowNotification::new("NewAONameCantExist"))
}

/// A cycle time as its field shows it: whole seconds without a fraction.
#[must_use]
pub fn cycle_time_text(seconds: f32) -> String {
    let text = format!("{seconds:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

// ---------------------------------------------------------------------------
// State.
// ---------------------------------------------------------------------------

/// What the window shows and has asked.
#[derive(Resource, Debug, Default)]
struct AoWindow {
    /// The set shown, by index.
    set: Option<usize>,
    /// The state shown.
    state: Option<AoState>,
    /// The track shown, or the list.
    track: Option<usize>,
    /// The selected rows, by index.
    selected: BTreeSet<usize>,
    /// The groups shown expanded, by folder.
    expanded: BTreeSet<Uuid>,
    /// The rows of the state shown.
    rows: Vec<ListRow>,
    /// The rows as last drawn.
    drawn_rows: Vec<ListRow>,
    /// The selection the rows were last drawn with.
    drawn_selection: BTreeSet<usize>,
    /// Whether the rows have been drawn at all.
    drawn: bool,
    /// The combos' labels as last sent: sets, states, tracks.
    labels: [Vec<String>; 4],
    /// The rows the open context menu acts on.
    menu_rows: Vec<usize>,
    /// The last row press, for a double click: the row and when.
    last_press: Option<(usize, f64)>,
    /// A new set waiting on its name: whether it clones.
    pending_new: Option<bool>,
    /// A set waiting on its removal's confirmation.
    pending_remove: Option<usize>,
    /// A group waiting on its new name: set, state, step.
    pending_rename: Option<(usize, AoState, usize)>,
}

/// The window's controls.
#[derive(Resource, Debug, Clone)]
struct AoUi {
    /// The small form.
    small: Entity,
    /// The full form.
    full: Entity,
    /// The small form's set combo.
    set_small: Entity,
    /// The full form's set combo.
    set_full: Entity,
    /// The state combo.
    state: Entity,
    /// The track combo.
    track: Entity,
    /// The list's rows' parent.
    list: Entity,
    /// The list's comment (nothing to show).
    comment: Entity,
    /// The cycle time field.
    cycle_time: Entity,
    /// The cover shown while changes are sent.
    cover: Entity,
    /// The checkboxes, by what they set.
    checks: Vec<(AoCheck, Entity)>,
    /// The buttons, by what they do.
    buttons: Vec<(AoButton, Entity)>,
}

/// What a button does.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum AoButton {
    /// Play the set shown (`ao_activate`).
    Activate,
    /// Open the add menu (`ao_add`).
    Add,
    /// Remove the set shown (`ao_remove`).
    Remove,
    /// Move the selected step up.
    MoveUp,
    /// Move the selected step down.
    MoveDown,
    /// Rename the selected group.
    Rename,
    /// Delete the selected rows.
    Delete,
    /// Add a track to the state.
    AddTrack,
    /// Read the sets again.
    Reload,
    /// The current state's previous animation.
    Previous,
    /// The current state's next animation.
    Next,
    /// Switch to the small form.
    Less,
    /// Switch to the full form.
    More,
}

/// What a checkbox sets.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum AoCheck {
    /// The set shown is the default.
    Default,
    /// Override Sits of the set shown.
    Sits,
    /// The small form's Sits: of the playing set.
    SitsSmall,
    /// Be smart.
    Smart,
    /// Disable Stands in Mouselook.
    MouselookStands,
    /// The list's (or track's) Cycle.
    Cycle,
    /// Randomize order.
    Random,
}

/// A row of the list, by index.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
struct AoListRow(usize);

/// What the observers saw, for the input system.
#[derive(Debug, Clone, Copy)]
enum AoInput {
    /// A button.
    Button(AoButton, Vec2),
    /// A checkbox toggled.
    Check(AoCheck, bool),
    /// A row pressed.
    Row(usize, PointerButton, Vec2),
}

/// The observers' queue.
#[derive(Resource, Debug, Default)]
struct AoInputs(Vec<AoInput>);

// ---------------------------------------------------------------------------
// Plugin.
// ---------------------------------------------------------------------------

/// The AO window.
#[derive(Debug, Default)]
pub struct AoFloaterPlugin;

impl Plugin for AoFloaterPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<AoWindow>()
            .init_resource::<AoInputs>()
            .init_resource::<AoRuntime>()
            .add_message::<AoRequest>()
            .add_message::<UiAction>()
            .add_message::<OpenContextMenu>()
            .add_message::<ShowNotification>()
            .add_message::<NotificationResponse>()
            .add_message::<ItemsDropped>()
            .add_message::<RevealInventoryItem>()
            .add_message::<ComboChanged>()
            .add_message::<SetComboOptions>()
            .add_systems(
                Startup,
                spawn_ao_floater.after(UiScaffoldSystems::SpawnRoot),
            )
            .add_systems(
                Update,
                (sync_ao_window, draw_ao_rows)
                    .chain()
                    .run_if(floater_shown(AO_FLOATER_ID)),
            )
            .add_systems(Update, (handle_ao_inputs, answer_ao_prompts).chain());
    }
}

/// The window's [`FloaterSpec`] (`floater_ao.xml`: 200 × 396, at least
/// 200 × 364, resizable).
#[must_use]
pub fn ao_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: AO_FLOATER_ID,
        title: "Animation Overrider".to_owned(),
        position: Vec2::new(420.0, 160.0),
        default_size: Some(Vec2::new(200.0, 396.0)),
        min_size: Some(Vec2::new(200.0, 364.0)),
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
fn spawn_ao_floater(mut commands: Commands, root: Res<UiRoot>) {
    let handle = spawn_floater(&mut commands, root.0, ao_floater_spec());
    commands
        .entity(handle.title_text)
        .insert(Translated::new("ao-title"));
    let builder = commands.register_system(build_ao_content);
    commands
        .entity(handle.root)
        .insert(DeferredFloaterContent { builder, handle });
}

/// First-open content build.
fn build_ao_content(In(handle): In<FloaterHandle>, mut commands: Commands) {
    let ui = spawn_ao_content(&mut commands, handle.content, FONT_SIZE, true);
    commands.insert_resource(ui);
}

/// A label: a Fluent key, or the literal itself where `translate` is off.
fn label(translate: bool, key: &str, literal: &str) -> UiLabel {
    if translate {
        UiLabel::key(key.to_owned())
    } else {
        UiLabel::literal(literal)
    }
}

/// The builder's state: where it spawns and the next focus stop.
struct Builder<'a, 'w, 's> {
    /// The commands.
    commands: &'a mut Commands<'w, 's>,
    /// The font size.
    font_size: f32,
    /// Whether labels are Fluent keys.
    translate: bool,
    /// The next focus stop.
    tab: i32,
    /// The buttons made.
    buttons: Vec<(AoButton, Entity)>,
    /// The checkboxes made.
    checks: Vec<(AoCheck, Entity)>,
}

impl Builder<'_, '_, '_> {
    /// The next focus stop.
    const fn next_tab(&mut self) -> i32 {
        let tab = self.tab;
        self.tab = self.tab.saturating_add(1);
        tab
    }

    /// A row of controls under `parent`.
    fn row(&mut self, parent: Entity, name: &str) -> Entity {
        self.commands
            .spawn((
                Node {
                    flex_shrink: 0.0,
                    flex_wrap: FlexWrap::Wrap,
                    row_gap: Val::Px(2.0),
                    align_items: AlignItems::Center,
                    ..row(Val::Px(4.0))
                },
                Name::new(format!("ao-{name}:row")),
                ChildOf(parent),
            ))
            .id()
    }

    /// A button.
    fn button(&mut self, parent: Entity, button: AoButton, key: &str, literal: &str) -> Entity {
        let tab = self.next_tab();
        let spawned = ui_spawn::spawn_button(
            self.commands,
            parent,
            ButtonSpec::flat(label(self.translate, key, literal), format!("{key}:button"))
                .tab_index(tab)
                .colors(ACTION_BACKGROUND, ACTION_BACKGROUND)
                .label_color(LABEL_COLOR)
                .font_size(self.font_size)
                .label_class(TEXT_CLASS)
                .no_wrap(),
        );
        self.commands
            .entity(spawned.button)
            .insert(button)
            .observe(on_ao_button);
        // A glyph says nothing read aloud: name it by the reference's tooltip.
        if !literal.chars().any(char::is_alphanumeric) {
            self.commands
                .entity(spawned.button)
                .insert(Semantic::new(Role::Button).name_key(format!("{key}-name")));
        }
        self.buttons.push((button, spawned.button));
        spawned.button
    }

    /// A checkbox.
    fn check(&mut self, parent: Entity, check: AoCheck, key: &'static str, literal: &str) {
        let tab = self.next_tab();
        let spawned = spawn_checkbox(
            self.commands,
            parent,
            &CheckboxSpec {
                element: key,
                label: if self.translate { key } else { literal }.to_owned(),
                tab_index: tab,
                font_size: self.font_size,
                translate_label: self.translate,
            },
        );
        self.commands
            .entity(spawned.checkbox)
            .insert(check)
            .observe(on_ao_check);
        self.checks.push((check, spawned.checkbox));
    }

    /// A combo of `labels`.
    fn combo(&mut self, parent: Entity, element: &'static str, labels: &[String]) -> Entity {
        let tab = self.next_tab();
        let combo = spawn_combo(
            self.commands,
            parent,
            &ComboSpec {
                element,
                labels,
                active: 0,
                tab_index: tab,
                font_size: self.font_size,
                translate_labels: false,
            },
        );
        self.commands.entity(combo).insert(Node {
            flex_grow: 1.0,
            ..default()
        });
        combo
    }
}

/// Build both forms of the window. Shared with the specimen; `translate` is
/// false there.
#[expect(
    clippy::too_many_lines,
    reason = "the window's two forms, laid out top to bottom as panel_ao.xml lays them out"
)]
fn spawn_ao_content(
    commands: &mut Commands,
    parent: Entity,
    font_size: f32,
    translate: bool,
) -> AoUi {
    let body = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                min_height: Val::Px(0.0),
                padding: UiRect::all(Val::Px(4.0)),
                ..column(Val::Px(0.0))
            },
            Name::new("ao:content"),
            ChildOf(parent),
        ))
        .id();
    let mut builder = Builder {
        commands,
        font_size,
        translate,
        tab: 0,
        buttons: Vec::new(),
        checks: Vec::new(),
    };
    let none = vec![if translate {
        String::new()
    } else {
        "Default".to_owned()
    }];

    // The small form.
    let small = builder
        .commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                ..column(Val::Px(4.0))
            },
            Name::new("ao-small:panel"),
            ChildOf(body),
        ))
        .id();
    let first = builder.row(small, "small-set");
    let set_small = builder.combo(first, "ao-set-small", &none);
    builder.button(first, AoButton::More, "ao-more", "more");
    let second = builder.row(small, "small-cycle");
    builder.button(second, AoButton::Previous, "ao-previous", "<");
    builder.button(second, AoButton::Next, "ao-next", ">");
    builder.check(second, AoCheck::SitsSmall, "ao-sits-small", "Sits");

    // The full form, a drop target.
    let full = builder
        .commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                ..column(Val::Px(4.0))
            },
            ItemsDropTarget {
                accepts: DROPPED_TYPES,
                folders: true,
                enabled: true,
            },
            Name::new("ao-full:panel"),
            ChildOf(body),
        ))
        .id();
    let sets = builder.row(full, "set");
    let set_full = builder.combo(sets, "ao-set", &none);
    builder.button(sets, AoButton::Activate, "ao-activate", "\u{2713}");
    let options = builder.row(full, "set-options");
    builder.check(options, AoCheck::Default, "ao-default", "Default");
    builder.button(options, AoButton::Add, "ao-add", "+");
    builder.button(options, AoButton::Remove, "ao-remove", "-");
    let sits = builder.row(full, "sits");
    builder.check(sits, AoCheck::Sits, "ao-sit-override", "Override Sits");
    builder.check(sits, AoCheck::Smart, "ao-smart", "Be smart");
    let mouselook = builder.row(full, "mouselook");
    builder.check(
        mouselook,
        AoCheck::MouselookStands,
        "ao-disable-stands-in-mouselook",
        "Disable Stands in Mouselook",
    );
    let states = builder.row(full, "state");
    let state = builder.combo(states, "ao-state", &none);

    let list_box = builder
        .commands
        .spawn((
            Node {
                flex_grow: 1.0,
                min_height: Val::Px(60.0),
                overflow: Overflow::scroll_y(),
                padding: UiRect::all(Val::Px(2.0)),
                ..column(Val::Px(0.0))
            },
            ClassList::new_with_classes([LIST_SURFACE_CLASS]),
            Semantic::new(Role::List).name_key("ao-list-name"),
            Name::new("ao-list:viewport"),
            ChildOf(full),
        ))
        .id();
    let tab = builder.next_tab();
    builder.commands.entity(list_box).insert(TabIndex(tab));
    let comment = builder
        .commands
        .spawn((
            if translate {
                Text::default()
            } else {
                Text::new("No Animations Loaded")
            },
            UiFont::Sans.at(font_size),
            TextColor(DIM_LABEL_COLOR),
            Pickable::IGNORE,
            Name::new("ao-list:comment"),
            ChildOf(list_box),
        ))
        .id();
    if translate {
        builder
            .commands
            .entity(comment)
            .insert(Translated::new("ao-no-animations-loaded"));
    }
    let list = builder
        .commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                ..column(Val::Px(0.0))
            },
            Name::new("ao-list:rows"),
            ChildOf(list_box),
        ))
        .id();

    let moves = builder.row(full, "list-buttons");
    builder.button(moves, AoButton::MoveUp, "ao-move-up", "\u{25b2}");
    builder.button(moves, AoButton::MoveDown, "ao-move-down", "\u{25bc}");
    builder.button(moves, AoButton::Rename, "ao-rename", "Rename");
    builder.button(moves, AoButton::Delete, "ao-trash", "Delete");
    let tracks = builder.row(full, "track");
    let track = builder.combo(tracks, "ao-track", &none);
    builder.button(tracks, AoButton::AddTrack, "ao-track-add", "+");
    let cycle = builder.row(full, "cycle");
    builder.check(cycle, AoCheck::Cycle, "ao-cycle", "Cycle");
    builder.check(cycle, AoCheck::Random, "ao-randomize", "Randomize order");
    let time = builder.row(full, "cycle-time");
    let caption = ui_spawn::spawn_label(
        builder.commands,
        time,
        label(translate, "ao-cycle-time-label", "Cycle time (secs):"),
        LABEL_COLOR,
        font_size,
    );
    builder
        .commands
        .entity(caption)
        .insert(ClassList::new_with_classes([TEXT_CLASS]));
    let tab = builder.next_tab();
    let cycle_time = spawn_text_input(
        builder.commands,
        time,
        &TextInputSpec {
            font_size,
            width_glyphs: 5.0,
            tab_index: tab,
            initial: "0".to_owned(),
            name_key: Some("ao-cycle-time-label"),
            ..TextInputSpec::new("ao-cycle-time", TextInputKind::Float)
        },
    );
    let bottom = builder.row(full, "bottom");
    builder.button(bottom, AoButton::Reload, "ao-reload", "Reload");
    builder.button(bottom, AoButton::Previous, "ao-previous", "<");
    builder.button(bottom, AoButton::Next, "ao-next", ">");
    builder.button(bottom, AoButton::Less, "ao-less", "less");

    // The cover over both while changes are sent (`ao_reload_cover`).
    let cover = builder
        .commands
        .spawn((
            Node {
                display: Display::None,
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                right: Val::Px(0.0),
                top: Val::Px(0.0),
                bottom: Val::Px(0.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..column(Val::Px(2.0))
            },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.5)),
            Name::new("ao-reload:cover"),
            ChildOf(body),
        ))
        .id();
    for (key, literal) in [
        ("ao-reloading", "Reloading Config"),
        ("ao-please-wait", "Please Wait"),
    ] {
        let text = ui_spawn::spawn_label(
            builder.commands,
            cover,
            label(translate, key, literal),
            LABEL_COLOR,
            font_size,
        );
        builder
            .commands
            .entity(text)
            .insert(ClassList::new_with_classes([TEXT_CLASS]));
    }

    AoUi {
        small,
        full,
        set_small,
        set_full,
        state,
        track,
        list,
        comment,
        cycle_time,
        cover,
        checks: builder.checks,
        buttons: builder.buttons,
    }
}

/// The window as the gallery shows it: the full form, a walk state of two
/// animations and a group, the first playing.
pub fn spawn_ao_specimen(commands: &mut Commands, parent: Entity, cx: ElementCx) -> Entity {
    let ui = spawn_ao_content(commands, parent, cx.font_size, false);
    commands.entity(ui.small).insert(Node {
        display: Display::None,
        ..default()
    });
    commands.entity(ui.comment).insert(Node {
        display: Display::None,
        ..default()
    });
    for (index, (text, playing)) in [
        ("Strut", true),
        ("Saunter", false),
        ("[+] Walk group", false),
    ]
    .into_iter()
    .enumerate()
    {
        let _row = spawn_row(
            commands,
            ui.list,
            index,
            &cx.text(text),
            playing,
            false,
            cx.font_size,
        );
    }
    parent
}

/// Spawn one list row.
fn spawn_row(
    commands: &mut Commands,
    list: Entity,
    index: usize,
    text: &str,
    playing: bool,
    selected: bool,
    font_size: f32,
) -> Entity {
    let mut classes = ClassList::new_with_classes([LIST_ROW_CLASS]);
    if selected {
        classes.add(SELECTED_CLASS);
    }
    let row_entity = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                padding: UiRect::axes(Val::Px(4.0), Val::Px(1.0)),
                ..default()
            },
            classes,
            AoListRow(index),
            Name::new(format!("ao-row-{index}:row")),
            ChildOf(list),
        ))
        .observe(on_ao_row_press)
        .id();
    let mut font = UiFont::Sans.at(font_size);
    if playing {
        font.weight = FontWeight::BOLD;
    }
    commands.spawn((
        Text::new(text),
        font,
        TextColor(LABEL_COLOR),
        ClassList::new_with_classes([TEXT_CLASS]),
        Pickable::IGNORE,
        ChildOf(row_entity),
    ));
    row_entity
}

// ---------------------------------------------------------------------------
// Keeping the window in step.
// ---------------------------------------------------------------------------

/// What the window's sync reads, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct SyncCx<'w, 's> {
    /// The overrider.
    runtime: Res<'w, AoRuntime>,
    /// The settings, for the form.
    settings: Option<Res<'w, ViewerSettings>>,
    /// The combos' state names, and the "Main" track and placeholders.
    translator: Translator<'w>,
    /// The combos' selections.
    combos: Query<'w, 's, &'static mut ComboSelection>,
    /// The forms' and the cover's layout.
    nodes: Query<'w, 's, &'static mut Node>,
    /// The checkboxes' ticks.
    checked: Query<'w, 's, (), With<Checked>>,
    /// The greyed buttons.
    disabled: DisabledButtons<'w, 's>,
    /// The cycle time field.
    fields: Query<'w, 's, &'static mut EditableText>,
    /// The focus, so a field being typed in is not rewritten.
    focus: Option<Res<'w, InputFocus>>,
    /// The text layout, for the field.
    font_cx: Option<ResMut<'w, FontCx>>,
    /// The text layout, for the field.
    layout_cx: Option<ResMut<'w, LayoutCx>>,
    /// Combo option updates.
    options: MessageWriter<'w, SetComboOptions>,
}

/// Keep the window showing the overrider: the form, the combos, the
/// checkboxes, the rows, the field and the buttons.
#[expect(
    clippy::too_many_lines,
    reason = "one pass over the window's controls, in their order"
)]
fn sync_ao_window(
    ui: Option<Res<AoUi>>,
    mut window: ResMut<AoWindow>,
    mut cx: SyncCx,
    mut commands: Commands,
) {
    let Some(ui) = ui else {
        return;
    };
    let window = window.as_mut();
    let engine = &cx.runtime.engine;
    let full = setting_on(cx.settings.as_deref(), SETTING_FULL_INTERFACE, false);
    for (entity, shown) in [
        (ui.full, full),
        (ui.small, !full),
        (ui.cover, cx.runtime.is_busy()),
    ] {
        let display = if shown { Display::Flex } else { Display::None };
        if let Ok(mut node) = cx.nodes.get_mut(entity)
            && node.display != display
        {
            node.display = display;
        }
    }

    // The set shown: kept while it exists, else the playing one.
    let count = engine.sets.len();
    if window.set.is_none_or(|set| set >= count) {
        window.set = engine.current_index().or_else(|| (count > 0).then_some(0));
    }
    let set = window.set.and_then(|index| engine.sets.get(index));
    let state = set.and_then(|set| {
        window
            .state
            .and_then(|state| set.state(state))
            .or_else(|| set.states.first())
    });
    window.state = state.map(|state| state.state);
    if window
        .track
        .is_some_and(|track| state.is_none_or(|state| track >= state.tracks.len()))
    {
        window.track = None;
    }

    // The combos.
    let no_sets = cx.translator.get("ao-no-sets-loaded");
    let set_labels: Vec<String> = if engine.sets.is_empty() {
        vec![no_sets]
    } else {
        engine.sets.iter().map(|set| set.name.clone()).collect()
    };
    let state_labels: Vec<String> = set.map_or_else(
        || vec![cx.translator.get("ao-no-animations-loaded")],
        |set| {
            set.states
                .iter()
                .map(|state| state.state.name().to_owned())
                .collect()
        },
    );
    let mut track_labels = vec![cx.translator.get("ao-track-main")];
    if let Some(state) = state {
        track_labels.extend(state.tracks.iter().map(|track| track.name.clone()));
    }
    let set_active = window.set.unwrap_or(0);
    let small_active = engine.current_index().unwrap_or(set_active);
    let state_active = state
        .and_then(|state| {
            set.and_then(|set| {
                set.states
                    .iter()
                    .position(|found| found.state == state.state)
            })
        })
        .unwrap_or(0);
    let track_active = window.track.map_or(0, |track| track.saturating_add(1));
    for (slot, combo, labels, active) in [
        (0, ui.set_small, &set_labels, small_active),
        (1, ui.set_full, &set_labels, set_active),
        (2, ui.state, &state_labels, state_active),
        (3, ui.track, &track_labels, track_active),
    ] {
        if let Some(sent) = window.labels.get_mut(slot)
            && sent != labels
        {
            sent.clone_from(labels);
            cx.options
                .write(SetComboOptions::new(combo, labels.clone()));
        }
        if let Ok(mut selection) = cx.combos.get_mut(combo)
            && selection.active != active
        {
            selection.active = active;
        }
    }

    // The checkboxes.
    let track = state.and_then(|state| window.track.and_then(|track| state.tracks.get(track)));
    for (check, entity) in &ui.checks {
        let on = match check {
            AoCheck::Default => window.set.is_some() && window.set == engine.default_index(),
            AoCheck::Sits => set.is_some_and(|set| set.sit_override),
            AoCheck::SitsSmall => engine.current_set().is_some_and(|set| set.sit_override),
            AoCheck::Smart => set.is_some_and(|set| set.smart),
            AoCheck::MouselookStands => set.is_some_and(|set| set.mouselook_stand_disable),
            AoCheck::Cycle => track.map_or_else(
                || state.is_some_and(|state| state.cycle),
                |track| track.cycle,
            ),
            AoCheck::Random => track.map_or_else(
                || state.is_some_and(|state| state.random),
                |track| track.random,
            ),
        };
        if cx.checked.contains(*entity) != on {
            if on {
                commands.entity(*entity).insert(Checked);
            } else {
                commands.entity(*entity).remove::<Checked>();
            }
        }
    }

    // The cycle time, while it is not being typed in.
    let seconds = track.map_or_else(
        || state.map_or(0.0, |state| state.cycle_time),
        |track| track.cycle_time,
    );
    let focused = cx.focus.as_deref().and_then(InputFocus::get) == Some(ui.cycle_time);
    if !focused
        && let Ok(mut field) = cx.fields.get_mut(ui.cycle_time)
        && let (Some(font_cx), Some(layout_cx)) =
            (cx.font_cx.as_deref_mut(), cx.layout_cx.as_deref_mut())
    {
        let text = cycle_time_text(seconds);
        if field.value().to_string() != text {
            set_editor_text(&mut field, &text, font_cx, layout_cx);
        }
    }

    // The rows.
    let rows = state.map_or_else(Vec::new, |state| {
        list_rows(state, window.track, &window.expanded)
    });
    if rows != window.rows {
        let len = rows.len();
        window.selected.retain(|index| *index < len);
        window.rows = rows;
    }

    // The buttons.
    let steps = state.map_or(0, |state| state.steps.len());
    let row_state = row_buttons(&window.rows, &window.selected, steps);
    let busy = cx.runtime.is_busy();
    let has_set = set.is_some();
    for (button, entity) in &ui.buttons {
        let on = match button {
            AoButton::Activate => has_set && window.set != engine.current_index(),
            AoButton::Add | AoButton::Less | AoButton::More => true,
            AoButton::Remove => has_set && !busy,
            AoButton::MoveUp => row_state.up && window.track.is_none() && !busy,
            AoButton::MoveDown => row_state.down && window.track.is_none() && !busy,
            AoButton::Rename => row_state.rename && window.track.is_none() && !busy,
            AoButton::Delete => row_state.delete && !busy,
            AoButton::AddTrack => state.is_some_and(|state| state.folder_id.is_some()) && !busy,
            AoButton::Reload => !busy,
            AoButton::Previous | AoButton::Next => engine.current_state().is_some(),
        };
        set_action_button_enabled(&mut commands, &cx.disabled, *entity, on);
    }
}

/// Draw the rows again when they or the selection changed.
fn draw_ao_rows(
    ui: Option<Res<AoUi>>,
    mut window: ResMut<AoWindow>,
    mut nodes: Query<&mut Node>,
    mut commands: Commands,
) {
    let Some(ui) = ui else {
        return;
    };
    let window = window.as_mut();
    if window.drawn && window.drawn_selection == window.selected && window.drawn_rows == window.rows
    {
        return;
    }
    window.drawn = true;
    window.drawn_selection.clone_from(&window.selected);
    window.drawn_rows.clone_from(&window.rows);
    commands.entity(ui.list).despawn_related::<Children>();
    for (index, data) in window.rows.iter().enumerate() {
        let _row = spawn_row(
            &mut commands,
            ui.list,
            index,
            &data.text,
            data.playing,
            window.selected.contains(&index),
            FONT_SIZE,
        );
    }
    let display = if window.rows.is_empty() {
        Display::Flex
    } else {
        Display::None
    };
    if let Ok(mut node) = nodes.get_mut(ui.comment)
        && node.display != display
    {
        node.display = display;
    }
}

// ---------------------------------------------------------------------------
// Input.
// ---------------------------------------------------------------------------

/// A press on a button: queue it.
fn on_ao_button(
    mut press: On<PointerPress>,
    buttons: Query<&AoButton>,
    disabled: DisabledButtons,
    inputs: Option<ResMut<AoInputs>>,
) {
    if press.button != PointerButton::Primary || disabled.contains(press.entity) {
        return;
    }
    let Ok(button) = buttons.get(press.entity).copied() else {
        return;
    };
    press.propagate(false);
    if let Some(mut inputs) = inputs {
        inputs
            .0
            .push(AoInput::Button(button, press.pointer.position));
    }
}

/// A checkbox toggled: queue it.
fn on_ao_check(
    change: On<ValueChange<bool>>,
    checks: Query<&AoCheck>,
    inputs: Option<ResMut<AoInputs>>,
) {
    let Ok(check) = checks.get(change.source).copied() else {
        return;
    };
    if let Some(mut inputs) = inputs {
        inputs.0.push(AoInput::Check(check, change.value));
    }
}

/// A press on a row: queue it.
fn on_ao_row_press(
    mut press: On<PointerPress>,
    rows: Query<&AoListRow>,
    inputs: Option<ResMut<AoInputs>>,
) {
    let Ok(AoListRow(index)) = rows.get(press.entity).copied() else {
        return;
    };
    press.propagate(false);
    if let Some(mut inputs) = inputs {
        inputs
            .0
            .push(AoInput::Row(index, press.button, press.pointer.position));
    }
}

/// What the input system writes, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct InputOut<'w> {
    /// The overrider.
    requests: MessageWriter<'w, AoRequest>,
    /// Prompts and refusals.
    notices: MessageWriter<'w, ShowNotification>,
    /// The menus.
    menus: MessageWriter<'w, OpenContextMenu>,
    /// Find Original.
    reveals: MessageWriter<'w, RevealInventoryItem>,
    /// The form switch.
    settings: Option<ResMut<'w, ViewerSettings>>,
}

/// What the input system reads, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct InputCx<'w, 's> {
    /// The overrider.
    runtime: Res<'w, AoRuntime>,
    /// The inventory, for dropped folders.
    model: Option<Res<'w, InventoryModel>>,
    /// The window's controls.
    ui: Option<Res<'w, AoUi>>,
    /// Ctrl and Shift, for the selection.
    keys: Option<Res<'w, ButtonInput<KeyCode>>>,
    /// The double click.
    double_click: DoubleClickWindow<'w>,
    /// The combos' picks.
    combos: MessageReader<'w, 's, ComboChanged>,
    /// The menus' picks.
    actions: MessageReader<'w, 's, UiAction>,
    /// Drops.
    drops: MessageReader<'w, 's, ItemsDropped>,
    /// The cycle time's commits.
    commits: FieldCommits<'w, 's>,
    /// The cycle time's text.
    fields: Query<'w, 's, &'static EditableText>,
    /// Parent links, from a dropped-on node to its row.
    parents: Query<'w, 's, &'static ChildOf>,
    /// The rows.
    rows: Query<'w, 's, &'static AoListRow>,
}

/// Turn what the observers queued, the combos, the menus, the field and the
/// drops into the overrider's requests.
#[expect(
    clippy::too_many_lines,
    reason = "one dispatch over every control of the window"
)]
fn handle_ao_inputs(
    mut inputs: ResMut<AoInputs>,
    mut window: ResMut<AoWindow>,
    mut cx: InputCx,
    mut out: InputOut,
) {
    let window = window.as_mut();
    let engine = &cx.runtime.engine;
    let shown = window.set;
    let state = window.state;
    let track = window.track;
    for input in inputs.0.drain(..) {
        match input {
            AoInput::Button(button, at) => match button {
                AoButton::Activate => {
                    if let Some(set) = shown {
                        out.requests.write(AoRequest::SelectSet(set));
                    }
                }
                AoButton::Add => {
                    out.menus.write(OpenContextMenu {
                        menu: &ADD_MENU,
                        at,
                        element: ADD_ELEMENT,
                        conditions: Vec::new(),
                    });
                }
                AoButton::Remove => {
                    if let Some((index, set)) =
                        shown.and_then(|index| engine.sets.get(index).map(|set| (index, set)))
                    {
                        window.pending_remove = Some(index);
                        out.notices.write(
                            ShowNotification::new(REMOVE_AO_SET.name())
                                .arg("AO_SET_NAME", set.name.clone()),
                        );
                    }
                }
                AoButton::MoveUp | AoButton::MoveDown => {
                    let picked = window
                        .selected
                        .iter()
                        .next()
                        .and_then(|index| window.rows.get(*index));
                    if let (
                        Some(set),
                        Some(state),
                        Some(ListRow {
                            row: RowRef::Step(step),
                            ..
                        }),
                    ) = (shown, state, picked)
                    {
                        let up = button == AoButton::MoveUp;
                        out.requests.write(AoRequest::MoveStep {
                            set,
                            state,
                            step: *step,
                            up,
                        });
                        // The selection follows the step.
                        let moved = if up {
                            step.saturating_sub(1)
                        } else {
                            step.saturating_add(1)
                        };
                        window.selected = window
                            .rows
                            .iter()
                            .position(|row| row.row == RowRef::Step(moved))
                            .into_iter()
                            .collect();
                    }
                }
                AoButton::Rename => {
                    let picked = window.selected.iter().next().copied();
                    ask_rename(window, picked, engine.sets.as_slice(), &mut out.notices);
                }
                AoButton::Delete => {
                    let picked: Vec<usize> = window.selected.iter().copied().collect();
                    delete_rows(window, &picked, &mut out.requests);
                }
                AoButton::AddTrack => {
                    if let (Some(set), Some(state)) = (shown, state) {
                        out.requests.write(AoRequest::AddTrack { set, state });
                    }
                }
                AoButton::Reload => {
                    out.requests.write(AoRequest::Reload);
                }
                AoButton::Previous => {
                    out.requests.write(AoRequest::Cycle(CycleMode::Previous));
                }
                AoButton::Next => {
                    out.requests.write(AoRequest::Cycle(CycleMode::Next));
                }
                AoButton::Less | AoButton::More => {
                    if let Some(settings) = out.settings.as_mut() {
                        settings.set_account(
                            SETTING_FULL_INTERFACE,
                            SettingValue::Bool(button == AoButton::More),
                        );
                    }
                }
            },
            AoInput::Check(check, value) => {
                let target = if check == AoCheck::SitsSmall {
                    engine.current_index()
                } else {
                    shown
                };
                let Some(set) = target else {
                    continue;
                };
                let request = match check {
                    AoCheck::Default => AoRequest::SetDefault(value.then_some(set)),
                    AoCheck::Sits | AoCheck::SitsSmall => AoRequest::OverrideSits(set, value),
                    AoCheck::Smart => AoRequest::Smart(set, value),
                    AoCheck::MouselookStands => AoRequest::MouselookStands(set, value),
                    AoCheck::Cycle => {
                        let Some(state) = state else {
                            continue;
                        };
                        AoRequest::StateCycle {
                            set,
                            state,
                            track,
                            value,
                        }
                    }
                    AoCheck::Random => {
                        let Some(state) = state else {
                            continue;
                        };
                        AoRequest::StateRandom {
                            set,
                            state,
                            track,
                            value,
                        }
                    }
                };
                out.requests.write(request);
            }
            AoInput::Row(index, button, at) => {
                let keys = cx.keys.as_deref();
                let ctrl = keys.is_some_and(|keys| {
                    keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight])
                });
                match button {
                    PointerButton::Primary => {
                        let now = cx.double_click.now_secs();
                        let double = window.last_press.is_some_and(|(last, at)| {
                            last == index && cx.double_click.holds(now - at)
                        });
                        window.last_press = if double { None } else { Some((index, now)) };
                        if ctrl {
                            if !window.selected.remove(&index) {
                                let _added = window.selected.insert(index);
                            }
                        } else {
                            window.selected = BTreeSet::from([index]);
                        }
                        if double && let (Some(state), Some(row)) = (state, window.rows.get(index))
                        {
                            out.requests.write(AoRequest::Play {
                                state,
                                row: row.row,
                            });
                        }
                    }
                    PointerButton::Secondary => {
                        if !window.selected.contains(&index) {
                            window.selected = BTreeSet::from([index]);
                        }
                        let Some(row) = window.rows.get(index) else {
                            continue;
                        };
                        let mut conditions = Vec::new();
                        match row.kind {
                            RowKind::Group { expanded } => {
                                conditions.push(COND_GROUP);
                                conditions.push(if expanded {
                                    COND_EXPANDED
                                } else {
                                    COND_COLLAPSED
                                });
                            }
                            RowKind::Member => conditions.push(COND_MEMBER),
                            RowKind::Single | RowKind::Track => {}
                        }
                        if row.original.is_some_and(|item| {
                            cx.model
                                .as_deref()
                                .is_some_and(|model| model.find_item(item).is_some())
                        }) {
                            conditions.push(COND_FINDABLE);
                        }
                        window.menu_rows = vec![index];
                        out.menus.write(OpenContextMenu {
                            menu: &LIST_MENU,
                            at,
                            element: LIST_ELEMENT,
                            conditions,
                        });
                    }
                    PointerButton::Middle => {}
                }
            }
        }
    }

    // The combos.
    if let Some(ui) = cx.ui.as_deref() {
        for change in cx.combos.read() {
            if change.combo == ui.set_small {
                if !engine.sets.is_empty() {
                    out.requests.write(AoRequest::SelectSet(change.active));
                }
            } else if change.combo == ui.set_full {
                if change.active < engine.sets.len() {
                    window.set = Some(change.active);
                    window.track = None;
                    window.selected.clear();
                }
            } else if change.combo == ui.state {
                let picked = window
                    .set
                    .and_then(|set| engine.sets.get(set))
                    .and_then(|set| set.states.get(change.active))
                    .map(|state| state.state);
                if picked.is_some() {
                    window.state = picked;
                    window.track = None;
                    window.selected.clear();
                }
            } else if change.combo == ui.track {
                window.track = change.active.checked_sub(1);
                window.selected.clear();
            }
        }

        // The cycle time.
        let field = ui.cycle_time;
        for commit in cx.commits.take(|entity| entity == field) {
            let Ok(editor) = cx.fields.get(field) else {
                continue;
            };
            let Ok(seconds) = commit.text(editor).trim().parse::<f32>() else {
                continue;
            };
            if let (Some(set), Some(state)) = (window.set, window.state) {
                out.requests.write(AoRequest::StateCycleTime {
                    set,
                    state,
                    track: window.track,
                    seconds: seconds.max(0.0),
                });
            }
        }

        // Drops on the full form.
        for drop in cx.drops.read() {
            if drop.target != ui.full {
                continue;
            }
            take_drop(
                window,
                drop,
                &cx.runtime,
                cx.model.as_deref(),
                &cx.parents,
                &cx.rows,
                &mut out,
            );
        }
    } else {
        cx.combos.clear();
        cx.drops.clear();
        cx.commits.reset();
    }

    // The menus.
    for action in cx.actions.read() {
        if action.element == ADD_ELEMENT {
            let clone = action.action == "clone";
            if clone || action.action == "new-empty" {
                window.pending_new = Some(clone);
                out.notices.write(ShowNotification::new(NEW_AO_SET.name()));
            }
            continue;
        }
        if action.element != LIST_ELEMENT {
            continue;
        }
        let rows = window.menu_rows.clone();
        let first = rows
            .first()
            .and_then(|index| window.rows.get(*index))
            .cloned();
        match action.action {
            "expand" | "collapse" => {
                if let (Some(row), Some(state)) = (first, current_state(engine, window))
                    && let RowRef::Step(step) = row.row
                    && let Some(found) = state.steps.get(step)
                {
                    if action.action == "expand" {
                        let _added = window.expanded.insert(found.inventory_id);
                    } else {
                        let _removed = window.expanded.remove(&found.inventory_id);
                    }
                }
            }
            "rename-group" => ask_rename(
                window,
                rows.first().copied(),
                engine.sets.as_slice(),
                &mut out.notices,
            ),
            "move-out" => {
                if let (
                    Some(set),
                    Some(state),
                    Some(ListRow {
                        row: RowRef::Member(step, member),
                        ..
                    }),
                ) = (window.set, window.state, first)
                {
                    out.requests.write(AoRequest::MoveOutOfGroup {
                        set,
                        state,
                        step,
                        member,
                    });
                }
            }
            "find-original" => {
                if let Some(item) = first.and_then(|row| row.original) {
                    out.reveals.write(RevealInventoryItem(item));
                }
            }
            "delete" => delete_rows(window, &rows, &mut out.requests),
            _other => {}
        }
    }
}

/// The state shown, in the set shown.
fn current_state<'engine>(
    engine: &'engine crate::engine::AoEngine,
    window: &AoWindow,
) -> Option<&'engine StateData> {
    let set = engine.sets.get(window.set?)?;
    set.state(window.state?)
}

/// Ask for a group's new name (`onRenameRow`).
fn ask_rename(
    window: &mut AoWindow,
    index: Option<usize>,
    sets: &[AoSet],
    notices: &mut MessageWriter<ShowNotification>,
) {
    let (Some(set), Some(state)) = (window.set, window.state) else {
        return;
    };
    let Some(ListRow {
        kind: RowKind::Group { .. },
        row: RowRef::Step(step),
        ..
    }) = index.and_then(|index| window.rows.get(index))
    else {
        return;
    };
    let name = sets
        .get(set)
        .and_then(|found| found.state(state))
        .and_then(|data| data.steps.get(*step))
        .map(|found| found.name.clone())
        .unwrap_or_default();
    window.pending_rename = Some((set, state, *step));
    notices.write(ShowNotification::new(RENAME_AO_GROUP.name()).arg("AO_GROUP_NAME", name));
}

/// Remove `indices` of the rows (`onRemoveAnim` / `onDeleteRow`).
fn delete_rows(window: &mut AoWindow, indices: &[usize], requests: &mut MessageWriter<AoRequest>) {
    let (Some(set), Some(state)) = (window.set, window.state) else {
        return;
    };
    let rows: Vec<RowRef> = indices
        .iter()
        .filter_map(|index| window.rows.get(*index))
        .map(|row| row.row)
        .collect();
    if rows.is_empty() {
        return;
    }
    window.selected.clear();
    requests.write(AoRequest::RemoveRows { set, state, rows });
}

/// Carry out a drop on the full form (`handleDragAndDrop`).
fn take_drop(
    window: &AoWindow,
    drop: &ItemsDropped,
    runtime: &AoRuntime,
    model: Option<&InventoryModel>,
    parents: &Query<&ChildOf>,
    rows: &Query<&AoListRow>,
    out: &mut InputOut,
) {
    // A notecard is imported, one at a time.
    if let Some(notecard) = drop
        .items
        .iter()
        .find(|item| item.inv_type == InventoryType::Notecard)
    {
        if !runtime.is_importing() {
            out.requests.write(AoRequest::Import(notecard.item_id));
        }
        return;
    }
    let (Some(set), Some(state)) = (window.set, window.state) else {
        return;
    };
    let animations: Vec<InventoryKey> = drop
        .items
        .iter()
        .filter(|item| item.inv_type == InventoryType::Animation)
        .map(|item| item.item_id)
        .collect();
    if !animations.is_empty() {
        let target = match window.track {
            Some(track) => AddTarget::Track(track),
            None => match row_under(drop.hovered, parents, rows)
                .and_then(|index| window.rows.get(index))
            {
                Some(ListRow {
                    kind: RowKind::Single | RowKind::Group { .. },
                    row: RowRef::Step(step),
                    ..
                }) => AddTarget::Step(*step),
                _other => AddTarget::List,
            },
        };
        out.requests.write(AoRequest::AddAnimations {
            set,
            state,
            target,
            items: animations,
        });
    }
    for folder in &drop.folders {
        if folder_has_animations(model, *folder) {
            out.requests.write(AoRequest::AddFolder {
                set,
                state,
                track: window.track,
                folder: *folder,
            });
        } else {
            let name = model
                .and_then(|model| model.folder_info(*folder))
                .map(|info| info.name.clone())
                .unwrap_or_default();
            out.notices
                .write(ShowNotification::new("AOFolderDropNoAnimations").arg("NAME", name));
        }
    }
}

/// Whether `folder`'s own items hold an animation.
fn folder_has_animations(model: Option<&InventoryModel>, folder: InventoryFolderKey) -> bool {
    model.is_some_and(|model| {
        model
            .loaded_items_of(folder)
            .iter()
            .any(|item| item.inv_type == InventoryType::Animation)
    })
}

/// The list row `node` is or sits in.
fn row_under(node: Entity, parents: &Query<&ChildOf>, rows: &Query<&AoListRow>) -> Option<usize> {
    let mut current = node;
    for _step in 0..16 {
        if let Ok(AoListRow(index)) = rows.get(current) {
            return Some(*index);
        }
        current = parents.get(current).ok()?.parent();
    }
    None
}

/// Carry out the answered prompts: a new set's name, a removal, a group's
/// name.
fn answer_ao_prompts(
    mut responses: MessageReader<NotificationResponse>,
    mut window: ResMut<AoWindow>,
    runtime: Res<AoRuntime>,
    mut requests: MessageWriter<AoRequest>,
    mut notices: MessageWriter<ShowNotification>,
) {
    let sets = runtime.engine.sets.as_slice();
    for response in responses.read() {
        if response.is_for(NEW_AO_SET) {
            let Some(clone) = window.pending_new.take() else {
                continue;
            };
            if response.answer(NEW_AO_SET) != Some(OkCancel::Ok) {
                continue;
            }
            let name = response.input.as_deref().map(str::trim).unwrap_or_default();
            if name.is_empty() {
                continue;
            }
            if let Some(refusal) = refuse_set_name(name, sets) {
                notices.write(refusal);
                continue;
            }
            requests.write(AoRequest::NewSet {
                name: name.to_owned(),
                clone,
            });
        } else if response.is_for(REMOVE_AO_SET) {
            let Some(index) = window.pending_remove.take() else {
                continue;
            };
            if response.answer(REMOVE_AO_SET) == Some(OkCancel::Ok) {
                requests.write(AoRequest::RemoveSet(index));
            }
        } else if response.is_for(RENAME_AO_GROUP) {
            let Some((set, state, step)) = window.pending_rename.take() else {
                continue;
            };
            if response.answer(RENAME_AO_GROUP) != Some(OkCancel::Ok) {
                continue;
            }
            let name = response.input.as_deref().map(str::trim).unwrap_or_default();
            if name.is_empty() {
                continue;
            }
            if !is_valid_name(name) {
                notices.write(
                    ShowNotification::new("RenameAOEntryMustBeASCII").arg("AO_SET_NAME", name),
                );
                continue;
            }
            requests.write(AoRequest::RenameGroup {
                set,
                state,
                step,
                name: name.to_owned(),
            });
        }
    }
}

#[cfg(test)]
mod tests;
