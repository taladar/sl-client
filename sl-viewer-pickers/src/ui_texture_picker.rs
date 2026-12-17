//! The **texture-picker floater + swatch widget** (`viewer-ui-texture-picker`):
//! a reusable texture swatch any panel can host, and a shared picker floater it
//! opens — the reference's `LLTextureCtrl` + `LLFloaterTexturePicker`.
//!
//! # Model
//!
//! - [`spawn_texture_swatch`] drops a bordered button showing the current
//!   texture's thumbnail ([`TextureSwatchValue`]); clicking it emits
//!   [`OpenTexturePicker`] tagged with the swatch entity as the **requester**. A
//!   consumer keeps the swatch's value current (this module paints the
//!   thumbnail) and reads [`TexturePicked`] filtered to its own swatch.
//! - The floater is the reference's shape: a **lazy inventory folder tree** on
//!   the left (folders fetch their contents only when opened, so it scales to any
//!   inventory size — never a bulk fetch) filtered to texture / snapshot items,
//!   a **single preview pane** of the selected texture, the **None / Blank /
//!   Default** quick choices, and **OK / Cancel**. A name **search** collapses
//!   the tree to a flat match list. The tree keeps its **own** expansion state,
//!   so browsing here does not disturb the main inventory floater.
//! - The picker has a [`PickerKind`] (the reference's `LLTextureCtrl`
//!   `EPickInventoryType`): opened in **material** mode (via a
//!   [`spawn_material_swatch`] swatch) it browses GLTF render-material items
//!   instead of textures, retitles to *Pick: Material*, hides the texture-only
//!   Blank / Default quick choices, and returns the chosen material id in the
//!   same [`TexturePicked`] reply. In material mode the preview pane previews the
//!   *selected* material on a lit sphere ([`crate::material_preview`],
//!   `viewer-material-swatch-sphere-preview`) via a [`MaterialPreview`] component,
//!   the same way it previews a texture.
//! - Selecting a texture emits a **non-final** [`TexturePicked`] so the consumer
//!   can live-preview it on the object; **OK** emits the final choice and
//!   **Cancel** emits the original (revert), mirroring the colour picker.
//!
//! # One window per field, of the window that opened it
//!
//! The picker is a **keyed floater** ([`picker_identity`]), keyed by the field
//! being picked for — a swatch's element id, or a name the opener chooses
//! ([`OpenTexturePicker::field`]) — **and by the window that field lives in**.
//! Picking a normal map therefore does not close the diffuse picker you were
//! comparing it against, which is the reference's shape too (every
//! `LLTextureCtrl` owns its picker); and the same swatch in two instances of
//! one window — About Land is one per parcel — gets two pickers rather than
//! one they fight over. Two swatches declared with the same element id *in one
//! window* share a picker: they are the same field as far as the UI is
//! concerned.
//!
//! A keyed instance persists nothing, so a window does not come back where the
//! last session left it, and closing one ends it — the next pick of that field
//! builds a fresh one, which is why the state below is per window rather than
//! a resource. It closes with the window that opened it too
//! ([`FloaterOwner`]).
//!
//! Reference (Firestorm, read-only): `llfloatertexturepicker.cpp`,
//! `lltexturectrl.cpp`, `llinventorypanel.cpp`.

use bevy::input::mouse::{AccumulatedMouseScroll, MouseScrollUnit};
use bevy::input_focus::tab_navigation::TabIndex;
use bevy::picking::hover::HoverMap;
use bevy::platform::collections::{HashMap, HashSet};
use bevy::prelude::*;
use bevy::text::EditableText;
use bevy::ui_widgets::Button;
use bevy_flair::style::components::ClassList;
use sl_client_bevy::{
    AgentKey, AssetKey, AssetType, FolderInfo, FolderState, FolderType, InventoryFolderKey,
    InventoryKey, InventoryType, ItemInfo, OwnerKey, Permissions, Permissions5, SaleInfo,
    TextureKey, Uuid,
};
use sl_viewer_ui_core::glyph;
use sl_viewer_ui_core::scrollbar::{ScrollTarget, spawn_scrollbar};
use sl_viewer_ui_core::semantic::{Expanded, LabelledBy, Role, Semantic};
use sl_viewer_ui_core::skin::{SELECTED_CLASS, TEXT_CLASS, set_state_class, text_role};
use std::hash::{Hash, Hasher as _};

use crate::floater::{
    Floater, FloaterCaps, FloaterCommand, FloaterHandle, FloaterOp, FloaterOwner, FloaterSpec,
    FloaterSystems, KeyedFloaterOpen, KeyedFloaters, host_floater, picker_identity,
};
use crate::i18n::{TransArgs, Translated, Translator};
use crate::intents::{OpenTexturePicker, PickerKind, TexturePicked};
use crate::inventory::{InventoryModel, MAX_FOLDER_DEPTH, item_icon, query_folder_page};
use crate::material_preview::MaterialPreview;
use crate::skin_palette::SkinPalette;
use crate::ui::{column, row};
use crate::ui_font::UiFont;
use crate::ui_spawn::{self, ButtonSpec, UiLabel};
use crate::ui_text_input::{TextInputKind, TextInputSpec, spawn_text_input};
use crate::world_api::ui_texture::{PendingUiTexture, UiTexturePlugin};
use sl_client_bevy::SlCommand;

/// The blank / white texture (`IMG_WHITE`) the **Blank** quick choice picks.
const IMG_BLANK: Uuid = Uuid::from_u128(0x5748_decc_f629_461c_9a36_a35a_221f_e21f);

/// A tree row's height floor, in logical pixels — the height at the live font
/// size; a larger font or a name that wraps grows the row past it.
const ROW_HEIGHT: f32 = 20.0;

/// The indent added per tree depth, in logical pixels.
const INDENT_PER_DEPTH: f32 = 14.0;

/// The tree viewport width / height.
const TREE_WIDTH: f32 = 300.0;

/// The tree viewport height.
const TREE_HEIGHT: f32 = 280.0;

/// The preview swatch side.
const PREVIEW_SIZE: f32 = 128.0;

/// The reusable swatch's side.
const SWATCH_SIZE: f32 = 40.0;

/// The picker font size.
const PICKER_FONT: f32 = 13.0;

/// Pixels scrolled per wheel line.
const LINE_SCROLL_PIXELS: f32 = 40.0;

/// The most tree rows rendered at once; the search filter narrows past this, and
/// the count read-out shows when it is capping.
const MAX_ROWS: usize = 400;

/// A bordered control's border colour.
const CONTROL_BORDER: Color = Color::srgba(0.4, 0.4, 0.45, 1.0);

/// The skin class on a texture swatch. Its dimmed rim is `.sk-swatch:disabled`
/// over the [`InteractionDisabled`](bevy::ui::InteractionDisabled) the consumer
/// already sets, so nothing here paints it.
const SWATCH_CLASS: &str = "sk-swatch";

/// The skin class on one row of the picker's tree: the shared resting look,
/// selection and pointer hover (`.sk-list-row`, `.sk-selected`,
/// `.sk-list-row:hover`).
///
/// It used to carry a second `sk-picker-row` for the hover alone, because this
/// was the only list in the viewer that lit a row under the pointer.
/// `viewer-skin-list-row-striping` gave every list that hover, so the class had
/// nothing left to say.
const ROW_CLASS: &str = "sk-list-row";

/// A tile / swatch's empty fill.
const EMPTY_FILL: Color = Color::srgba(0.1, 0.1, 0.12, 1.0);

/// A button's background.
const BUTTON_BACKGROUND: Color = Color::srgba(0.18, 0.18, 0.2, 1.0);

/// The text colour.
const TEXT_COLOR: Color = SkinPalette::FALLBACK.text_primary;

/// The skin class for value text.
const VALUE_CLASS: &str = "sk-build-value";

/// A reusable texture swatch's current value; this module paints the swatch's
/// thumbnail from it, and a consumer reads / writes it.
#[derive(Component, Debug, Clone, Copy)]
pub struct TextureSwatchValue(pub TextureKey);

/// Which **field** a swatch stands for — its element id, carried as a component
/// so the press that opens the picker can name the window it wants
/// ([`OpenTexturePicker::field`]). Previously the element id only reached the
/// swatch's `Name`, which is not something a system should be parsing.
#[derive(Component, Debug, Clone)]
pub struct TextureSwatchField(pub Box<str>);

/// Marks a swatch as a **material** picker and carries its current material
/// asset id. A swatch with this component opens the picker in
/// [`PickerKind::Material`] seeded with the id (rather than in texture mode from
/// its [`TextureSwatchValue`], which for a material swatch paints the material's
/// base-colour stand-in thumbnail).
#[derive(Component, Debug, Clone, Copy)]
pub struct MaterialSwatchValue(pub Uuid);

/// Spawn a texture swatch under `parent`: a bordered button showing `initial`'s
/// thumbnail that opens the picker on click. The returned entity is the
/// **requester** a [`TexturePicked`] reply is matched by.
pub fn spawn_texture_swatch(
    commands: &mut Commands,
    parent: Entity,
    element: &str,
    tab_index: i32,
    initial: TextureKey,
) -> Entity {
    commands
        .spawn((
            Button,
            TabIndex(tab_index),
            Node {
                width: Val::Px(SWATCH_SIZE),
                height: Val::Px(SWATCH_SIZE),
                border: UiRect::all(Val::Px(1.0)),
                ..Default::default()
            },
            ClassList::new(SWATCH_CLASS),
            BackgroundColor(EMPTY_FILL),
            TextureSwatchValue(initial),
            TextureSwatchField(Box::from(element)),
            Pickable::default(),
            Name::new(format!("{element}:texture-swatch")),
            ChildOf(parent),
        ))
        .observe(open_picker_from_swatch)
        .id()
}

/// Spawn a **material** swatch under `parent`: visually identical to a
/// [`spawn_texture_swatch`] swatch (it paints a texture thumbnail — a material's
/// base-colour stand-in), but clicking it opens the picker in
/// [`PickerKind::Material`] seeded with `initial_material`. Carries both a
/// [`TextureSwatchValue`] (the thumbnail the consumer keeps current) and a
/// [`MaterialSwatchValue`] (the material asset id the pick opens on / returns).
pub fn spawn_material_swatch(
    commands: &mut Commands,
    parent: Entity,
    element: &str,
    tab_index: i32,
    initial_texture: TextureKey,
    initial_material: Uuid,
) -> Entity {
    let swatch = spawn_texture_swatch(commands, parent, element, tab_index, initial_texture);
    commands
        .entity(swatch)
        .insert(MaterialSwatchValue(initial_material));
    swatch
}

/// Request the picker for the clicked swatch — in material mode (seeded with the
/// current material id) when the swatch carries a [`MaterialSwatchValue`], else
/// in texture mode from its [`TextureSwatchValue`].
fn open_picker_from_swatch(
    press: On<PointerPress>,
    swatches: Query<(
        &TextureSwatchValue,
        &TextureSwatchField,
        Option<&MaterialSwatchValue>,
    )>,
    disabled: Query<(), With<bevy::ui::InteractionDisabled>>,
    mut opens: MessageWriter<OpenTexturePicker>,
) {
    if press.button != PointerButton::Primary {
        return;
    }
    // A disabled swatch does not open the picker (scroll past it still works).
    if disabled.contains(press.entity) {
        return;
    }
    if let Ok((texture, field, material)) = swatches.get(press.entity) {
        let (kind, current) = match material {
            Some(material) => (PickerKind::Material, TextureKey::from(material.0)),
            None => (PickerKind::Texture, texture.0),
        };
        opens.write(OpenTexturePicker {
            requester: press.entity,
            field: field.0.clone(),
            current,
            kind,
        });
    }
}

/// One open picker window's live state — a **component on the window**, since
/// the picker opens per field ([`OpenTexturePicker::field`]).
#[derive(Component, Debug)]
struct TexturePickerState {
    /// The widget that opened it, and that its replies are tagged back to.
    /// `None` once OK / Cancel has answered, which is what tells a close it has
    /// nothing left to revert.
    requester: Option<Entity>,
    /// What this open browses (textures or materials).
    kind: PickerKind,
    /// The texture (or material id) it opened on (for Cancel's revert).
    original: TextureKey,
    /// The currently-selected texture (or material id).
    selected: TextureKey,
    /// The active search filter (lower-cased); when non-empty the tree collapses
    /// to a flat match list.
    filter: String,
    /// The folders expanded **in this picker** (kept separate from the main
    /// inventory floater's expansion).
    expanded: HashSet<InventoryFolderKey>,
    /// Folders this picker has already asked the session to fetch.
    requested: HashSet<InventoryFolderKey>,
    /// Set when the tree needs rebuilding (open / expand / filter / inventory
    /// change).
    dirty: bool,
    /// A hash of the last-rendered rows (+ selection), so a rebuild that would
    /// produce the identical tree despawns nothing — the lazy fetch marks the
    /// tree dirty every frame while it lands, and respawning the rows each frame
    /// would leave a just-clicked row un-laid-out (zero size) so the click falls
    /// through to the world and deselects.
    last_rows_sig: u64,
}

impl Default for TexturePickerState {
    /// [`TextureKey`] has no `Default`; start on the null texture.
    fn default() -> Self {
        Self {
            requester: None,
            kind: PickerKind::Texture,
            original: TextureKey::from(Uuid::nil()),
            selected: TextureKey::from(Uuid::nil()),
            filter: String::new(),
            expanded: HashSet::new(),
            requested: HashSet::new(),
            dirty: false,
            last_rows_sig: 0,
        }
    }
}

/// One picker window's entities — a component beside its [`TexturePickerState`],
/// so two open pickers keep their own tree, preview and quick choices.
#[derive(Component, Debug)]
struct TexturePickerUi {
    /// The floater title text (retitled per [`PickerKind`] on open).
    title_text: Entity,
    /// The search text field.
    search: Entity,
    /// The scrolling tree container.
    tree: Entity,
    /// The selected-texture preview.
    preview: Entity,
    /// The shown / total count read-out.
    count: Entity,
    /// The **Blank** quick choice (a texture UUID; hidden in material mode).
    blank_button: Entity,
    /// The **Default** quick choice (a texture UUID; hidden in material mode).
    default_button: Entity,
}

/// A tree row for a folder (click toggles expansion + lazy-fetches).
#[derive(Component, Debug, Clone, Copy)]
struct TreeFolderRow(InventoryFolderKey);

/// A tree row for a texture item (click selects it).
#[derive(Component, Debug, Clone, Copy)]
struct TreeItemRow(TextureKey);

/// A quick-choice / action button.
#[derive(Component, Debug, Clone, Copy)]
enum PickerButton {
    /// The transparent "None" choice.
    None,
    /// The blank/white texture.
    Blank,
    /// The default (plywood) texture.
    Default,
    /// Accept the selected texture.
    Ok,
    /// Discard and close.
    Cancel,
}

/// One flattened tree row, produced by [`build_tree_rows`]. Hashed (excluding
/// the transient selection highlight) to detect when a rebuild would change the
/// tree's **structure** and so needs to respawn rows.
#[derive(Debug, Clone, Hash)]
enum TreeRow {
    /// A folder at `depth`, with its key, expanded flag, and display name.
    Folder {
        /// The folder key.
        key: InventoryFolderKey,
        /// The nesting depth.
        depth: usize,
        /// Whether this picker has the folder expanded.
        expanded: bool,
        /// The display name.
        name: String,
    },
    /// A texture item at `depth`, with its texture key and display name.
    Item {
        /// The texture asset key.
        key: TextureKey,
        /// The nesting depth.
        depth: usize,
        /// The display name.
        name: String,
    },
}

/// The plugin wiring the texture picker into the viewer.
#[derive(Debug, Clone, Copy, Default)]
pub struct TexturePickerPlugin;

impl Plugin for TexturePickerPlugin {
    /// Register the messages and the systems (the preview pane and the swatches
    /// are filled in by the shared UI-texture poll).
    ///
    /// Nothing spawns at `Startup`: a picker window exists only while a field
    /// is being picked for, so `handle_open_texture_picker` spawns the instance
    /// and builds its content.
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<UiTexturePlugin>() {
            app.add_plugins(UiTexturePlugin);
        }
        app.add_message::<OpenTexturePicker>()
            .add_message::<TexturePicked>()
            .add_systems(
                Update,
                (
                    // Before the manager's command pass, so a window still
                    // exists to read when its close is being carried out.
                    revert_on_close.before(FloaterSystems::Commands),
                    // After it, so the raise this open performs is the frame's
                    // last (see `FloaterSystems`): the swatch press that opens a
                    // picker also raises the panel the swatch sits in.
                    handle_open_texture_picker.after(FloaterSystems::Commands),
                    (
                        refresh_tree_on_inventory,
                        watch_search_filter,
                        rebuild_tree,
                        label_tree_counts,
                        paint_tree_selection,
                        request_preview_texture,
                        sync_material_preview_pane,
                        scroll_tree,
                    )
                        .chain()
                        .run_if(any_with_component::<TexturePickerState>),
                    // Swatch thumbnails are the consumers' business, not a
                    // window's: they paint whether or not a picker is open.
                    apply_texture_swatch_thumbnail,
                )
                    .chain(),
            );
    }
}

/// The texture picker floater's [`FloaterSpec`] — shared with the `FLOATERS`
/// registry, so the swept window is the one the viewer spawns.
#[must_use]
pub fn texture_picker_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: "texture-picker",
        title: String::from("Pick: Texture"),
        // Clear of the Build Tools floater (which spans the upper-left).
        position: Vec2::new(520.0, 90.0),
        default_size: None,
        min_size: None,
        dock_host: None,
        caps: FloaterCaps {
            resizable: false,
            minimizable: false,
            closable: true,
            dockable: false,
        },
    }
}

/// Build one picker window's content into the chrome `handle`, and hang its
/// state off the window: the search row, the lazy tree, the preview pane, the
/// quick choices and the reply row.
///
/// Called by [`handle_open_texture_picker`] the moment an instance is spawned —
/// a keyed window exists only because a field is being picked for.
///
/// The window is adapted to the open's [`PickerKind`] here, as it is spawned:
/// the title, and the texture-only quick choices hidden in material mode. The
/// re-pointing pass in [`handle_open_texture_picker`] cannot reach a window
/// spawned in the same pass (its state is only queued), so a first open of a
/// material picker used to read *Pick: Texture* and offer Blank / Default.
fn build_picker_content(commands: &mut Commands, handle: FloaterHandle, open: &OpenTexturePicker) {
    commands
        .entity(handle.title_text)
        .insert(Translated::new(title_key(open.kind)));
    let parts = spawn_picker_content(commands, handle.content, PICKER_FONT);
    let quick_display = quick_choice_display(open.kind);
    for button in [parts.blank_button, parts.default_button] {
        commands
            .entity(button)
            .entry::<Node>()
            .and_modify(move |mut node| node.display = quick_display);
    }
    commands.entity(handle.root).insert((
        TexturePickerState {
            requester: Some(open.requester),
            kind: open.kind,
            original: open.current,
            selected: open.current,
            filter: String::new(),
            expanded: HashSet::new(),
            requested: HashSet::new(),
            dirty: true,
            last_rows_sig: 0,
        },
        TexturePickerUi {
            title_text: handle.title_text,
            search: parts.search,
            tree: parts.tree,
            preview: parts.preview,
            count: parts.count,
            blank_button: parts.blank_button,
            default_button: parts.default_button,
        },
    ));
}

/// The entities of one picker window's content that its systems address —
/// everything of [`TexturePickerUi`] but the chrome's title, which the content
/// builder does not own.
struct TexturePickerParts {
    /// The search text field.
    search: Entity,
    /// The scrolling tree container.
    tree: Entity,
    /// The selected-texture preview.
    preview: Entity,
    /// The shown / total count read-out.
    count: Entity,
    /// The **Blank** quick choice.
    blank_button: Entity,
    /// The **Default** quick choice.
    default_button: Entity,
}

/// Build one picker window's content into `slot` at `font_size`: the search
/// row, the (empty) tree, the preview pane, the quick choices and the reply
/// row. Shared by the live window and its gallery specimen.
fn spawn_picker_content(
    commands: &mut Commands,
    slot: Entity,
    font_size: f32,
) -> TexturePickerParts {
    let content = commands
        .spawn((
            Node {
                padding: UiRect::all(Val::Px(8.0)),
                ..column(Val::Px(8.0))
            },
            ChildOf(slot),
        ))
        .id();

    // Search row.
    let search_row = commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                ..row(Val::Px(6.0))
            },
            ChildOf(content),
        ))
        .id();
    let search_label = commands
        .spawn((
            Text::default(),
            Translated::new("texture-picker-search"),
            UiFont::Sans.at(font_size),
            text_role(TEXT_COLOR),
            ChildOf(search_row),
        ))
        .id();
    // The caption beside the field names it.
    commands.entity(search_row).insert(LabelledBy(search_label));
    let search = spawn_text_input(
        commands,
        search_row,
        &TextInputSpec {
            font_size,
            width_glyphs: 18.0,
            tab_index: 1,
            ..TextInputSpec::new("texture-picker-search", TextInputKind::Line)
        },
    );
    let count = commands
        .spawn((
            Text::new("0"),
            UiFont::Sans.at(font_size),
            TextColor(TEXT_COLOR),
            ClassList::new_with_classes([VALUE_CLASS]),
            Name::new("texture-picker-count"),
            ChildOf(search_row),
        ))
        .id();

    // Tree + preview row.
    let middle = commands
        .spawn((
            Node {
                align_items: AlignItems::Start,
                ..row(Val::Px(8.0))
            },
            ChildOf(content),
        ))
        .id();
    // The tree and its scrollbar share a row of the tree's size.
    let tree_row = commands
        .spawn((
            Node {
                width: Val::Px(TREE_WIDTH),
                height: Val::Px(TREE_HEIGHT),
                ..row(Val::ZERO)
            },
            BackgroundColor(EMPTY_FILL),
            Name::new("texture-picker-tree-row"),
            ChildOf(middle),
        ))
        .id();
    let tree = commands
        .spawn((
            Node {
                flex_grow: 1.0,
                min_width: Val::Px(0.0),
                min_height: Val::Px(0.0),
                flex_direction: FlexDirection::Column,
                overflow: Overflow::scroll_y(),
                ..Default::default()
            },
            ScrollPosition::default(),
            Pickable::default(),
            Name::new("texture-picker-tree"),
            ChildOf(tree_row),
        ))
        .id();
    spawn_scrollbar(
        commands,
        tree_row,
        ScrollTarget::Container(tree),
        Node::default(),
        "texture-picker-tree-scrollbar",
    );
    let preview = commands
        .spawn((
            Node {
                width: Val::Px(PREVIEW_SIZE),
                height: Val::Px(PREVIEW_SIZE),
                border: UiRect::all(Val::Px(1.0)),
                ..Default::default()
            },
            BorderColor::all(CONTROL_BORDER),
            BackgroundColor(EMPTY_FILL),
            Name::new("texture-picker-preview"),
            ChildOf(middle),
        ))
        .id();

    // Quick-choice row (None / Blank / Default).
    let quick = commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                ..row(Val::Px(6.0))
            },
            ChildOf(content),
        ))
        .id();
    spawn_picker_button(
        commands,
        quick,
        PickerButton::None,
        "texture-picker-none",
        font_size,
    );
    let blank_button = spawn_picker_button(
        commands,
        quick,
        PickerButton::Blank,
        "texture-picker-blank",
        font_size,
    );
    let default_button = spawn_picker_button(
        commands,
        quick,
        PickerButton::Default,
        "texture-picker-default",
        font_size,
    );

    // OK / Cancel row.
    let buttons = commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                justify_content: JustifyContent::FlexEnd,
                ..row(Val::Px(8.0))
            },
            ChildOf(content),
        ))
        .id();
    spawn_picker_button(
        commands,
        buttons,
        PickerButton::Ok,
        "texture-picker-ok",
        font_size,
    );
    spawn_picker_button(
        commands,
        buttons,
        PickerButton::Cancel,
        "texture-picker-cancel",
        font_size,
    );

    TexturePickerParts {
        search,
        tree,
        preview,
        count,
        blank_button,
        default_button,
    }
}

// --- Gallery specimen -------------------------------------------------------

/// The texture picker's gallery / `ui_test` specimen: the live content, built by
/// the same `spawn_picker_content` the viewer's window is, at the cell's font
/// size, composed the way a texture-kind open composes it.
///
/// A sample [`InventoryModel`] (My Inventory ▸ Textures with three textures and
/// a collapsed Sample Photos, an Objects folder holding no texture, and the
/// Trash) is flattened by the live `build_tree_rows` under a
/// `TexturePickerState` that has My Inventory and Textures expanded, drawn by
/// the rebuild's own `spawn_tree_rows` (which also gives the count read-out),
/// and the selected texture's row is marked the way `paint_tree_selection`
/// marks it. The quick choices take the display `handle_open_texture_picker`
/// gives them for the kind.
///
/// The preview pane stays empty: its thumbnail is a texture fetch
/// ([`PendingUiTexture`]) and a specimen has no grid to fetch from. The state is
/// not inserted on the window, so the live systems leave the specimen alone.
pub fn spawn_texture_picker_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: crate::ui_element::ElementCx,
) -> Entity {
    let parts = spawn_picker_content(commands, parent, cx.font_size);
    let (inventory, state) = sample_texture_inventory(cx);
    let rows = build_tree_rows(&inventory, &state);
    let (count, spawned) = spawn_tree_rows(commands, parts.tree, &rows, state.kind, cx.font_size);
    for (row_data, row_entity) in rows.iter().zip(spawned) {
        let selected = matches!(row_data, TreeRow::Item { key, .. } if *key == state.selected);
        commands
            .entity(row_entity)
            .entry::<ClassList>()
            .and_modify(move |mut classes| set_state_class(&mut classes, SELECTED_CLASS, selected));
    }
    // The read-out is worded by the bundle, which takes the translator — so it
    // is written in a queued step, by the pass the live window uses.
    commands.entity(parts.count).insert(count);
    commands.queue(|world: &mut World| {
        if let Err(error) = world.run_system_cached(label_tree_counts) {
            warn!("texture picker specimen: the count read-out was not written: {error}");
        }
    });
    let quick_display = quick_choice_display(state.kind);
    for button in [parts.blank_button, parts.default_button] {
        commands
            .entity(button)
            .entry::<Node>()
            .and_modify(move |mut node| node.display = quick_display);
    }
    parent
}

/// The inventory and picker state the specimen draws from: the model stood up
/// by hand through [`InventoryModel::merge_folders`] / [`InventoryModel::
/// set_items`], and a texture-kind state with the root and Textures expanded
/// and the wood floor selected. Sample names go through `cx.text`, so the
/// sweep's script / pseudolocale cells transform them.
fn sample_texture_inventory(
    cx: crate::ui_element::ElementCx,
) -> (InventoryModel, TexturePickerState) {
    let folder_key = |id: u128| InventoryFolderKey::from(Uuid::from_u128(id));
    let folder = |id: u128, parent: Option<u128>, name: &str, folder_type: FolderType| FolderInfo {
        folder_id: folder_key(id),
        parent_id: parent.map(folder_key),
        name: cx.text(name),
        folder_type,
        version: 1,
        state: FolderState::Loaded { version: 1 },
    };
    let owner = AgentKey::from(Uuid::from_u128(0x5A));
    let full = Permissions::MODIFY | Permissions::COPY | Permissions::TRANSFER | Permissions::MOVE;
    let item = |id: u128, folder: u128, name: &str, inv_type: InventoryType| ItemInfo {
        item_id: InventoryKey::from(Uuid::from_u128(id)),
        folder_id: folder_key(folder),
        name: cx.text(name),
        description: String::new(),
        asset_id: Uuid::from_u128(id.saturating_add(0x1000)),
        asset_type: match inv_type {
            InventoryType::Object => AssetType::Object,
            _texture => AssetType::Texture,
        },
        inv_type,
        flags: 0,
        sale: SaleInfo::default(),
        creation_date: 1_710_000_000,
        owner: OwnerKey::Agent(owner),
        last_owner_id: Uuid::nil(),
        creator_id: owner,
        group: None,
        permissions: Permissions5 {
            base: full,
            owner: full,
            group: Permissions::empty(),
            everyone: Permissions::empty(),
            next_owner: full,
        },
    };
    let mut inventory = InventoryModel::default();
    inventory.merge_folders(
        &[
            folder(0x100, None, "My Inventory", FolderType::RootInventory),
            folder(0x101, Some(0x100), "Textures", FolderType::Texture),
            folder(0x102, Some(0x100), "Objects", FolderType::Object),
            folder(0x103, Some(0x100), "Trash", FolderType::Trash),
            folder(0x104, Some(0x101), "Sample Photos", FolderType::None),
        ],
        false,
    );
    inventory.set_items(
        folder_key(0x101),
        &[
            item(0x301, 0x101, "Brick Wall", InventoryType::Texture),
            item(0x302, 0x101, "Sample Wood Floor", InventoryType::Texture),
            item(0x303, 0x101, "Test Pattern", InventoryType::Texture),
        ],
    );
    inventory.set_items(
        folder_key(0x102),
        &[item(0x304, 0x102, "Sample Chair", InventoryType::Object)],
    );
    inventory.set_items(
        folder_key(0x104),
        &[item(
            0x305,
            0x104,
            "Sample Snapshot",
            InventoryType::Snapshot,
        )],
    );
    let selected = TextureKey::from(Uuid::from_u128(0x302_u128.saturating_add(0x1000)));
    let state = TexturePickerState {
        kind: PickerKind::Texture,
        original: selected,
        selected,
        expanded: HashSet::from_iter([folder_key(0x100), folder_key(0x101)]),
        ..TexturePickerState::default()
    };
    (inventory, state)
}

/// The display of the texture-only quick choices (**Blank**, **Default**) for a
/// picker `kind`: both are texture UUIDs, meaningless as a material, so they
/// are hidden in material mode. Shared by [`handle_open_texture_picker`] and the
/// specimen.
const fn quick_choice_display(kind: PickerKind) -> Display {
    match kind {
        PickerKind::Texture => Display::Flex,
        PickerKind::Material => Display::None,
    }
}

/// The title a picker of `kind` carries: *Pick: Texture* or *Pick: Material*.
const fn title_key(kind: PickerKind) -> &'static str {
    match kind {
        PickerKind::Texture => "texture-picker-title",
        PickerKind::Material => "texture-picker-title-material",
    }
}

/// Spawn a picker button, returning its entity.
fn spawn_picker_button(
    commands: &mut Commands,
    parent: Entity,
    which: PickerButton,
    label_key: &'static str,
    font_size: f32,
) -> Entity {
    let button = ui_spawn::spawn_button(
        commands,
        parent,
        ButtonSpec::bordered(
            UiLabel::key(label_key),
            format!("texture-picker-button:{label_key}"),
        )
        .tab_index(0)
        .padding(10.0, 3.0)
        .colors(BUTTON_BACKGROUND, CONTROL_BORDER)
        .label_color(TEXT_COLOR)
        .label_class(VALUE_CLASS)
        .font_size(font_size),
    )
    .button;
    commands
        .entity(button)
        .insert(which)
        .observe(on_picker_button);
    button
}

/// Handle an [`OpenTexturePicker`]: seed the state and show the floater, marking
/// the tree for a rebuild, and adapt the floater to the requested [`PickerKind`]
/// — retitle it, hide the texture-only quick choices in material mode, and clear
/// the preview pane (a material is not a texture the preview can decode).
///
/// It deliberately does **not** bulk-fetch the inventory: a real Second Life
/// inventory is hundreds of thousands of items. The tree fetches a folder's
/// contents only when it is opened ([`toggle_folder`]).
fn handle_open_texture_picker(
    mut opens: MessageReader<OpenTexturePicker>,
    mut floaters: KeyedFloaters,
    mut windows: Query<(&mut TexturePickerState, &TexturePickerUi)>,
    mut nodes: Query<&mut Node>,
    parents: Query<&ChildOf>,
    openers: Query<(Entity, &Floater)>,
    mut commands: Commands,
) {
    for open in opens.read().cloned() {
        // The window this picker belongs to, and the key that keeps two
        // instances of it from sharing one picker — see `picker_identity`.
        let (owner, key) = picker_identity(open.requester, &open.field, &parents, &openers);
        let mut spec = texture_picker_floater_spec();
        // Retitle for the active kind. Blank / Default are texture UUIDs —
        // meaningless as a material — so they are hidden in material mode
        // (None still clears).
        let title_key = title_key(open.kind);
        let quick_display = quick_choice_display(open.kind);
        spec.title = String::from(match open.kind {
            PickerKind::Texture => "Pick: Texture",
            PickerKind::Material => "Pick: Material",
        });
        let opened = floaters.open(spec, key);
        let window = opened.root();
        if let KeyedFloaterOpen::Spawned(handle) = opened {
            build_picker_content(&mut commands, handle, &open);
            if let Some(owner) = owner {
                commands.entity(handle.root).insert(FloaterOwner(owner));
            }
        }
        // Re-point an existing window at this open: the same field can be
        // picked for again with a different current value, or in the other
        // kind (a material swatch and a texture swatch never share a field id,
        // but About Land's snapshot button and a swatch could).
        let Ok((mut state, ui)) = windows.get_mut(window) else {
            continue;
        };
        state.requester = Some(open.requester);
        state.kind = open.kind;
        state.original = open.current;
        state.selected = open.current;
        state.dirty = true;
        if let Ok(mut title) = commands.get_entity(ui.title_text) {
            title.insert(Translated::new(title_key));
        }
        for button in [ui.blank_button, ui.default_button] {
            if let Ok(mut node) = nodes.get_mut(button) {
                node.display = quick_display;
            }
        }
        // Clear whatever the pane last showed — a texture thumbnail *or* a
        // material sphere left from a previous open of the other kind — so it
        // never flashes a stale preview. The correct preview then repaints for
        // this open: in material mode [`sync_material_preview_pane`] binds the
        // pane's [`MaterialPreview`] sphere; in texture mode
        // [`request_preview_texture`] loads the opened-on texture's thumbnail
        // (a nil / None swatch just stays empty).
        if let Ok(mut preview) = commands.get_entity(ui.preview) {
            preview.remove::<ImageNode>();
            preview.insert(BackgroundColor(EMPTY_FILL));
        }
    }
}

/// If a picker window is closed by its **X** (title-bar close or `Ctrl+W`)
/// rather than OK / Cancel — which leaves the requester set and the live
/// preview showing an uncommitted texture — revert the preview to the
/// opened-on texture, so closing never leaves the object wrongly textured.
///
/// Reads the manager's close **command**, before the pass that carries it out
/// ([`FloaterSystems::Commands`]) despawns the window: a keyed window ends on
/// close, so afterwards there is no state left to revert from. OK and Cancel
/// clear the requester before asking for the close, which is what keeps this
/// from undoing the choice they just made.
fn revert_on_close(
    mut closes: MessageReader<FloaterCommand>,
    windows: Query<&TexturePickerState>,
    mut picked: MessageWriter<TexturePicked>,
) {
    for command in closes.read() {
        if command.op != FloaterOp::Close {
            continue;
        }
        let Ok(state) = windows.get(command.floater) else {
            continue;
        };
        if let Some(requester) = state.requester {
            picked.write(TexturePicked {
                requester,
                texture: state.original,
                final_pick: false,
            });
        }
    }
}

/// While the picker is open, rebuild the tree as inventory folders arrive (a
/// lazy fetch lands over several frames).
fn refresh_tree_on_inventory(
    inventory: Res<InventoryModel>,
    mut windows: Query<&mut TexturePickerState>,
) {
    if !inventory.is_changed() {
        return;
    }
    for mut state in &mut windows {
        if state.requester.is_some() {
            state.dirty = true;
        }
    }
}

/// Refilter the tree when the search field's text changes.
fn watch_search_filter(
    editors: Query<&EditableText>,
    mut windows: Query<(&mut TexturePickerState, &TexturePickerUi)>,
) {
    for (mut state, ui) in &mut windows {
        let Ok(editor) = editors.get(ui.search) else {
            continue;
        };
        let want = editor.value().to_string().to_lowercase();
        if want != state.filter {
            state.filter = want;
            state.dirty = true;
        }
    }
}

/// Flatten the inventory into the picker's tree rows: the folder hierarchy
/// (expanded folders only) with texture / snapshot items, or — when a search
/// filter is active — a flat list of matching loaded textures.
fn build_tree_rows(inventory: &InventoryModel, state: &TexturePickerState) -> Vec<TreeRow> {
    let mut rows = Vec::new();
    if state.filter.is_empty() {
        for &root in inventory.roots() {
            emit_folder(inventory, state, root, 0, &mut rows);
        }
    } else {
        let mut seen: HashMap<TextureKey, ()> = HashMap::new();
        let mut items: Vec<(String, TextureKey)> = inventory
            .all_loaded_items()
            .filter(|item| item_matches(item.inv_type, state.kind))
            .filter(|item| item.name.to_lowercase().contains(&state.filter))
            .filter_map(|item| {
                let key = TextureKey::from(item.asset_id);
                seen.insert(key, ())
                    .is_none()
                    .then(|| (item.name.clone(), key))
            })
            .collect();
        items.sort_by_cached_key(|(name, _key)| name.to_lowercase());
        for (name, key) in items {
            rows.push(TreeRow::Item {
                key,
                depth: 0,
                name,
            });
        }
    }
    rows
}

/// Emit a folder and (when expanded) its child folders and texture items,
/// bounded by [`MAX_FOLDER_DEPTH`] like the inventory window's own walks.
fn emit_folder(
    inventory: &InventoryModel,
    state: &TexturePickerState,
    folder: InventoryFolderKey,
    depth: usize,
    rows: &mut Vec<TreeRow>,
) {
    if depth >= MAX_FOLDER_DEPTH {
        return;
    }
    let name = inventory
        .folder_info(folder)
        .map_or_else(|| String::from("(folder)"), |info| info.name.clone());
    let expanded = state.expanded.contains(&folder);
    rows.push(TreeRow::Folder {
        key: folder,
        depth,
        expanded,
        name,
    });
    if !expanded {
        return;
    }
    // Child folders, by name.
    let mut children: Vec<InventoryFolderKey> = inventory.child_folders_of(folder).to_vec();
    children.sort_by_cached_key(|child| {
        inventory
            .folder_info(*child)
            .map(|info| info.name.to_lowercase())
            .unwrap_or_default()
    });
    for child in children {
        emit_folder(inventory, state, child, depth.saturating_add(1), rows);
    }
    // Matching items (textures or materials, per the picker kind), by name.
    let mut items: Vec<(String, TextureKey)> = inventory
        .loaded_items_of(folder)
        .iter()
        .filter(|item| item_matches(item.inv_type, state.kind))
        .map(|item| (item.name.clone(), TextureKey::from(item.asset_id)))
        .collect();
    items.sort_by_cached_key(|(name, _key)| name.to_lowercase());
    for (name, key) in items {
        rows.push(TreeRow::Item {
            key,
            depth: depth.saturating_add(1),
            name,
        });
    }
}

/// Whether an inventory type is one the picker lists for the active [`PickerKind`]
/// — texture / snapshot items in texture mode, GLTF render materials in material
/// mode.
const fn item_matches(inv_type: InventoryType, kind: PickerKind) -> bool {
    match kind {
        PickerKind::Texture => {
            matches!(inv_type, InventoryType::Texture | InventoryType::Snapshot)
        }
        PickerKind::Material => matches!(inv_type, InventoryType::Material),
    }
}

/// Rebuild the tree rows when marked dirty **and** the tree's structure actually
/// changed (open / expand / collapse / filter / a fetch landing): despawn the old
/// rows and spawn the flattened set. A dirty tick whose rows hash the same — a
/// mere selection change, or an inventory update that did not alter the visible
/// tree — despawns nothing, so a just-clicked row is never left despawned in the
/// pointer hover-map (which would fail the UI-block test and let the click fall
/// through to the world and deselect the object). The selection highlight is
/// painted separately by [`paint_tree_selection`].
fn rebuild_tree(
    mut windows: Query<(&mut TexturePickerState, &TexturePickerUi)>,
    inventory: Res<InventoryModel>,
    trees: Query<&Children>,
    mut commands: Commands,
) {
    for (mut state, ui) in &mut windows {
        if !state.dirty {
            continue;
        }
        state.dirty = false;
        let rows = build_tree_rows(&inventory, &state);
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        rows.hash(&mut hasher);
        let sig = hasher.finish();
        if sig == state.last_rows_sig {
            // Structure unchanged: keep the existing rows (and their valid hover-map
            // entries); the highlight follows via [`paint_tree_selection`].
            continue;
        }
        state.last_rows_sig = sig;
        debug!(rows = rows.len(), "texture picker: rebuilding its tree");
        if let Ok(children) = trees.get(ui.tree) {
            for child in children.iter() {
                commands.entity(child).despawn();
            }
        }
        let (count, _rows) =
            spawn_tree_rows(&mut commands, ui.tree, &rows, state.kind, PICKER_FONT);
        commands.entity(ui.count).insert(count);
    }
}

/// Word each tree's count read-out from its [`TreeCount`]: when the count
/// changed, and every one of them when the locale did.
fn label_tree_counts(translator: Translator, mut counts: Query<(Ref<TreeCount>, &mut Text)>) {
    let relocalised = translator.changed();
    for (count, mut text) in &mut counts {
        if !relocalised && !count.is_changed() {
            continue;
        }
        let wanted = count.resolve(&translator);
        if text.0 != wanted {
            text.0 = wanted;
        }
    }
}

/// Spawn the first [`MAX_ROWS`] of `rows` into `tree` at `font_size`, and
/// return the count read-out for them with the spawned rows (in `rows`
/// order). What the rebuild draws, and the specimen with it.
fn spawn_tree_rows(
    commands: &mut Commands,
    tree: Entity,
    rows: &[TreeRow],
    kind: PickerKind,
    font_size: f32,
) -> (TreeCount, Vec<Entity>) {
    let count = TreeCount::of(rows.len());
    let shown = count.shown;
    let spawned = rows
        .get(..shown)
        .unwrap_or_default()
        .iter()
        .map(|row_data| spawn_tree_row(commands, tree, row_data, kind, font_size))
        .collect();
    (count, spawned)
}

/// What a tree's count read-out says, on the read-out's node: how many rows
/// the tree has, and how many of them [`MAX_ROWS`] lets it draw.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
struct TreeCount {
    /// The rows drawn.
    shown: usize,
    /// The rows the tree has.
    total: usize,
}

impl TreeCount {
    /// The read-out for a tree of `total` rows.
    fn of(total: usize) -> Self {
        Self {
            shown: total.min(MAX_ROWS),
            total,
        }
    }

    /// The read-out in the active locale: the total, or — when [`MAX_ROWS`]
    /// caps what is drawn — how many of them are shown, and a nudge to narrow
    /// the search.
    fn resolve(self, translator: &Translator) -> String {
        let wide = |value: usize| i64::try_from(value).unwrap_or(i64::MAX);
        if self.total > self.shown {
            translator.format(
                "texture-picker-count-capped",
                &TransArgs::new()
                    .int("shown", wide(self.shown))
                    .int("total", wide(self.total)),
            )
        } else {
            translator.integer(wide(self.total))
        }
    }
}

/// Mark the selected texture item's row on the existing rows (so a selection
/// change never respawns rows). What selected *looks* like is
/// `.sk-list-row.sk-selected`'s — which is also why the hover no longer has to be
/// worked around here: that compound beats `.sk-list-row:hover`, where this
/// used to keep the two apart by comparing colours.
fn paint_tree_selection(
    windows: Query<(&TexturePickerState, &TexturePickerUi)>,
    parents: Query<&ChildOf>,
    mut rows: Query<(Entity, &TreeItemRow, &mut ClassList)>,
) {
    for (state, ui) in &windows {
        for (row_entity, row, mut classes) in &mut rows {
            if parents.get(row_entity).map(ChildOf::parent) != Ok(ui.tree) {
                continue;
            }
            set_state_class(&mut classes, SELECTED_CLASS, row.0 == state.selected);
        }
    }
}

/// Spawn one tree row (a folder or an item). The item glyph follows `kind` (a
/// material icon in material mode). The selection highlight is applied by
/// [`paint_tree_selection`], not here, so a selection change never respawns.
/// Returns the row's entity.
fn spawn_tree_row(
    commands: &mut Commands,
    tree: Entity,
    row_data: &TreeRow,
    kind: PickerKind,
    font_size: f32,
) -> Entity {
    let item_icon_type = match kind {
        PickerKind::Texture => InventoryType::Texture,
        PickerKind::Material => InventoryType::Material,
    };
    // A folder leads with its disclosure arrow — a glyph slot, so which
    // triangle it is (and which way it points under RTL) is the skin's — and
    // then the same folder icon the inventory draws; an item with its type's.
    let (depth, arrow, icon, label) = match row_data {
        TreeRow::Folder {
            depth,
            expanded,
            name,
            ..
        } => (
            *depth,
            Some(*expanded),
            item_icon(InventoryType::Category),
            name.clone(),
        ),
        TreeRow::Item { depth, name, .. } => {
            (*depth, None, item_icon(item_icon_type), name.clone())
        }
    };
    let row_entity = commands
        .spawn((
            Button,
            Node {
                // A floor, not a height: the row holds text, which a larger font
                // or a long (wrapping) name makes taller than the live size.
                min_height: Val::Px(ROW_HEIGHT),
                // The tree scrolls; a row never shrinks below its text to fit.
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                padding: UiRect::left(Val::Px(4.0 + depth_indent(depth))),
                column_gap: Val::Px(4.0),
                ..row(Val::ZERO)
            },
            ClassList::new(ROW_CLASS),
            // Hoverable and clickable, but does NOT block lower: the stable tree
            // container beneath is what the world-pick's UI-block test sees, so a
            // row that despawns on a rebuild can never leave a hole in the block
            // (which would let the click fall through to the world and deselect).
            Pickable {
                should_block_lower: false,
                is_hoverable: true,
            },
            Name::new("texture-picker-row"),
            ChildOf(tree),
        ))
        .id();
    if arrow == Some(true) {
        commands.entity(row_entity).insert(Expanded);
    }
    match row_data {
        TreeRow::Folder { key, .. } => {
            commands.entity(row_entity).insert(TreeFolderRow(*key));
            commands.entity(row_entity).observe(on_folder_row_press);
        }
        TreeRow::Item { key, .. } => {
            commands.entity(row_entity).insert(TreeItemRow(*key));
            commands.entity(row_entity).observe(on_item_row_press);
        }
    }
    if let Some(expanded) = arrow {
        commands.spawn((
            glyph::glyph_host(
                glyph::DISCLOSURE,
                UiFont::Sans.at(font_size),
                // The text role colours the host, and the mark inherits it.
                [TEXT_CLASS]
                    .into_iter()
                    .chain(expanded.then_some(glyph::EXPANDED)),
            ),
            TextColor(TEXT_COLOR),
            ChildOf(row_entity),
        ));
    }
    commands.spawn((
        Text::new(icon),
        UiFont::Sans.at(font_size),
        text_role(TEXT_COLOR),
        Pickable::IGNORE,
        ChildOf(row_entity),
    ));
    let label = commands
        .spawn((
            Text::new(label),
            UiFont::Sans.at(font_size),
            text_role(TEXT_COLOR),
            Pickable::IGNORE,
            ChildOf(row_entity),
        ))
        .id();
    // A tree row, named by its label rather than by everything it draws (the
    // icon is a glyph), so a screen reader — and the automation — reads the
    // item's name.
    commands.entity(row_entity).insert(
        Semantic::new(Role::TreeItem)
            .labelled_by(label)
            .level(u32::try_from(depth).unwrap_or(u32::MAX).saturating_add(1)),
    );
    row_entity
}

/// The left indent for a tree row at `depth`.
fn depth_indent(depth: usize) -> f32 {
    #[expect(
        clippy::as_conversions,
        clippy::cast_precision_loss,
        reason = "tree depth is a small non-negative integer, exact as f32"
    )]
    let depth = depth as f32;
    depth * INDENT_PER_DEPTH
}

/// Toggle a folder row's expansion, lazily fetching its contents the first time.
fn on_folder_row_press(
    press: On<PointerPress>,
    rows: Query<&TreeFolderRow>,
    parents: Query<&ChildOf>,
    floaters: Query<(Entity, &Floater)>,
    mut windows: Query<&mut TexturePickerState>,
    mut commands: MessageWriter<SlCommand>,
) {
    if press.button != PointerButton::Primary {
        return;
    }
    let Ok(&TreeFolderRow(folder)) = rows.get(press.entity) else {
        return;
    };
    // The row belongs to the window it sits in — two open pickers each have
    // their own tree.
    let Some(window) = host_floater(press.entity, &parents, &floaters) else {
        return;
    };
    let Ok(mut state) = windows.get_mut(window) else {
        return;
    };

    if state.expanded.contains(&folder) {
        state.expanded.remove(&folder);
    } else {
        state.expanded.insert(folder);
        // Fetch the folder's contents the first time it is opened here.
        if state.requested.insert(folder) {
            query_folder_page(folder, &mut commands);
        }
    }
    state.dirty = true;
}

/// Select a texture item row: update the selection and live-preview it.
fn on_item_row_press(
    press: On<PointerPress>,
    rows: Query<&TreeItemRow>,
    parents: Query<&ChildOf>,
    floaters: Query<(Entity, &Floater)>,
    mut windows: Query<&mut TexturePickerState>,
    mut picked: MessageWriter<TexturePicked>,
) {
    if press.button != PointerButton::Primary {
        return;
    }
    let Ok(&TreeItemRow(texture)) = rows.get(press.entity) else {
        return;
    };
    // The row belongs to the window it sits in — two open pickers each have
    // their own tree.
    let Some(window) = host_floater(press.entity, &parents, &floaters) else {
        return;
    };
    let Ok(mut state) = windows.get_mut(window) else {
        return;
    };
    select_texture(&mut state, texture, &mut picked);
}

/// Set the picker's selection, mark the tree for a re-paint, and emit a live
/// (non-final) preview for the requester.
fn select_texture(
    state: &mut TexturePickerState,
    texture: TextureKey,
    picked: &mut MessageWriter<TexturePicked>,
) {
    state.selected = texture;
    state.dirty = true;
    if let Some(requester) = state.requester {
        picked.write(TexturePicked {
            requester,
            texture,
            final_pick: false,
        });
    }
}

/// Request the selected texture's decode for the preview pane (once per change).
/// Skipped in material mode: a material id is not a texture, so decoding it would
/// issue a bogus fetch (the preview was cleared on open, pending the sphere task).
fn request_preview_texture(
    windows: Query<(Ref<TexturePickerState>, &TexturePickerUi)>,
    mut commands: Commands,
) {
    for (state, ui) in &windows {
        if !state.is_changed() || state.kind == PickerKind::Material {
            continue;
        }
        commands
            .entity(ui.preview)
            .insert(PendingUiTexture::new(state.selected));
    }
}

/// Keep the preview pane's [`MaterialPreview`] in step with the picker's selection
/// while it is open in **material** mode — so the pane previews the selected
/// material on a lit sphere ([`crate::material_preview`]), the reference's
/// `LLTextureCtrl` material preview. In texture mode or once the picker is closed
/// the component is removed, handing the pane back to the texture-preview path.
fn sync_material_preview_pane(
    windows: Query<(Ref<TexturePickerState>, &TexturePickerUi)>,
    mut previews: Query<&mut MaterialPreview>,
    mut commands: Commands,
) {
    for (state, ui) in &windows {
        if !state.is_changed() {
            continue;
        }
        if state.requester.is_none() || state.kind != PickerKind::Material {
            // Closed, or a texture-mode pick: the pane is not a material preview.
            if let Ok(mut pane) = commands.get_entity(ui.preview) {
                pane.remove::<MaterialPreview>();
            }
            continue;
        }
        let want = if state.selected.uuid().is_nil() {
            MaterialPreview::Empty
        } else {
            MaterialPreview::Asset(AssetKey::from(state.selected.uuid()))
        };
        if let Ok(mut preview) = previews.get_mut(ui.preview) {
            if *preview != want {
                *preview = want;
            }
        } else if let Ok(mut pane) = commands.get_entity(ui.preview) {
            pane.insert(want);
        }
    }
}

/// Keep each texture swatch showing its [`TextureSwatchValue`] thumbnail — or, for
/// a nil (no-texture) value, clear the thumbnail so a deselected swatch does not
/// keep showing the last prim's texture.
fn apply_texture_swatch_thumbnail(
    swatches: Query<(Entity, &TextureSwatchValue), Changed<TextureSwatchValue>>,
    mut commands: Commands,
) {
    for (entity, value) in &swatches {
        if value.0.uuid().is_nil() {
            if let Ok(mut swatch) = commands.get_entity(entity) {
                // Drop the wait as well as the image: a swatch cleared while
                // its last texture was still decoding must not be painted with
                // it when it lands.
                swatch.remove::<ImageNode>();
                swatch.remove::<PendingUiTexture>();
                swatch.insert(BackgroundColor(EMPTY_FILL));
            }
            continue;
        }
        commands
            .entity(entity)
            .insert(PendingUiTexture::new(value.0));
    }
}

/// Scroll the tree with the wheel while the pointer is over it.
fn scroll_tree(
    wheel: Res<AccumulatedMouseScroll>,
    windows: Query<&TexturePickerUi>,
    hover: Res<HoverMap>,
    parents: Query<&ChildOf>,
    mut positions: Query<&mut ScrollPosition>,
) {
    if wheel.delta.y.abs() < f32::EPSILON {
        return;
    }
    for ui in &windows {
        let over = hover.values().flat_map(|hits| hits.keys()).any(|hovered| {
            let mut node = *hovered;
            loop {
                if node == ui.tree {
                    return true;
                }
                match parents.get(node) {
                    Ok(parent) => node = parent.parent(),
                    Err(_root) => return false,
                }
            }
        });
        if !over {
            continue;
        }
        let delta = match wheel.unit {
            MouseScrollUnit::Line => wheel.delta.y * LINE_SCROLL_PIXELS,
            MouseScrollUnit::Pixel => wheel.delta.y,
        };
        if let Ok(mut position) = positions.get_mut(ui.tree) {
            position.0.y = (position.0.y - delta).max(0.0);
        }
    }
}

/// A quick-choice / OK / Cancel press.
fn on_picker_button(
    press: On<PointerPress>,
    buttons: Query<&PickerButton>,
    parents: Query<&ChildOf>,
    floaters: Query<(Entity, &Floater)>,
    mut windows: Query<&mut TexturePickerState>,
    mut picked: MessageWriter<TexturePicked>,
    mut closes: MessageWriter<FloaterCommand>,
) {
    if press.button != PointerButton::Primary {
        return;
    }
    let Ok(which) = buttons.get(press.entity) else {
        return;
    };
    // OK / Cancel answer for the window the button sits in.
    let Some(window) = host_floater(press.entity, &parents, &floaters) else {
        return;
    };
    let Ok(mut state) = windows.get_mut(window) else {
        return;
    };
    match which {
        PickerButton::None => {
            select_texture(&mut state, TextureKey::from(Uuid::nil()), &mut picked);
        }
        PickerButton::Blank => {
            select_texture(&mut state, TextureKey::from(IMG_BLANK), &mut picked);
        }
        PickerButton::Default => {
            select_texture(
                &mut state,
                TextureKey::from(sl_client_bevy::DEFAULT_PRIM_TEXTURE),
                &mut picked,
            );
        }
        PickerButton::Ok => {
            if let Some(requester) = state.requester {
                picked.write(TexturePicked {
                    requester,
                    texture: state.selected,
                    final_pick: true,
                });
            }
            close_picker(window, &mut state, &mut closes);
        }
        PickerButton::Cancel => {
            // Revert the live preview to the texture the picker opened on.
            if let Some(requester) = state.requester {
                picked.write(TexturePicked {
                    requester,
                    texture: state.original,
                    final_pick: false,
                });
            }
            close_picker(window, &mut state, &mut closes);
        }
    }
}

/// Answer done: clear the requester and ask the manager to close the window.
///
/// Clearing the requester **first** is what tells [`revert_on_close`] this close
/// has already been answered, so an OK is not undone by a revert a moment later.
/// The close itself ends the window (a keyed instance is despawned), so the next
/// pick of this field builds a fresh one.
fn close_picker(
    window: Entity,
    state: &mut TexturePickerState,
    closes: &mut MessageWriter<FloaterCommand>,
) {
    state.requester = None;
    closes.write(FloaterCommand {
        floater: window,
        op: FloaterOp::Close,
    });
}

#[cfg(test)]
mod tests {
    use super::{MAX_ROWS, PickerKind, TreeCount, item_matches};
    use pretty_assertions::assert_eq;
    use sl_client_bevy::InventoryType;

    /// The tree's read-out counts every row, and says how many are drawn only
    /// when the cap holds some back.
    #[test]
    fn the_tree_count_says_when_the_cap_holds_rows_back() {
        assert_eq!(TreeCount::of(3), TreeCount { shown: 3, total: 3 });
        assert_eq!(
            TreeCount::of(MAX_ROWS),
            TreeCount {
                shown: MAX_ROWS,
                total: MAX_ROWS
            }
        );
        assert_eq!(
            TreeCount::of(MAX_ROWS + 5),
            TreeCount {
                shown: MAX_ROWS,
                total: MAX_ROWS + 5
            }
        );
    }

    /// Texture mode lists texture and snapshot items and nothing else — a
    /// material must not leak into a texture pick.
    #[test]
    fn texture_kind_lists_textures_and_snapshots_only() {
        assert!(item_matches(InventoryType::Texture, PickerKind::Texture));
        assert!(item_matches(InventoryType::Snapshot, PickerKind::Texture));
        assert!(!item_matches(InventoryType::Material, PickerKind::Texture));
        assert!(!item_matches(InventoryType::Object, PickerKind::Texture));
        assert!(!item_matches(InventoryType::Notecard, PickerKind::Texture));
    }

    /// Material mode lists only render-material items — not textures, snapshots,
    /// or anything else.
    #[test]
    fn material_kind_lists_materials_only() {
        assert!(item_matches(InventoryType::Material, PickerKind::Material));
        assert!(!item_matches(InventoryType::Texture, PickerKind::Material));
        assert!(!item_matches(InventoryType::Snapshot, PickerKind::Material));
        assert!(!item_matches(InventoryType::Object, PickerKind::Material));
    }

    /// **The picker, driven** (`viewer-ui-widget-interaction-suite`): swatch →
    /// quick choice → OK, through the real pointer.
    ///
    /// The two tests above are about the item filter and touch no widget at
    /// all. What is worth driving here is the **reply protocol** every consumer
    /// of a swatch is written against — a non-final `TexturePicked` while the
    /// user is still choosing, a final one on OK — and the fact that the
    /// gestures producing it land on buttons a pointer can reach. The tree
    /// itself is deliberately out of scope: it is fed by an inventory the
    /// harness has none of, and the quick choices are the picker's own
    /// controls.
    mod scenarios {
        use bevy::prelude::*;
        use pretty_assertions::assert_eq;

        use super::super::{
            IMG_BLANK, TexturePickerPlugin, TexturePickerState, TexturePickerUi,
            spawn_material_swatch, spawn_texture_swatch,
        };
        use crate::floater::Floater;
        use crate::i18n::Translated;
        use crate::intents::{PickerKind, TexturePicked};
        use crate::inventory::InventoryModel;
        use crate::ui::{UiRoot, UiScaffoldSystems};
        use crate::world_api::{BoostTexture, DecodedTextures};
        use sl_client_bevy::{SlCommand, TextureKey, Uuid};
        use sl_viewer_testkit::interact::{self, InteractionTest};
        use sl_viewer_testkit::{drain, record, settle};

        /// A boxed error so the tests use `?` rather than the disallowed
        /// `unwrap` / `expect`.
        type TestError = Box<dyn core::error::Error>;

        /// The swatch's node name.
        const SWATCH: &str = "test:texture-swatch";

        /// A second swatch, for a **different** field — the case the keying
        /// exists for.
        const OTHER_SWATCH: &str = "other:texture-swatch";

        /// The texture the swatch (and so the picker) opens on.
        fn opened_on() -> TextureKey {
            TextureKey::from(Uuid::from_u128(0x1234_5678))
        }

        /// The second swatch's texture, distinct so a window can be told apart
        /// by what it opened on.
        fn other_texture() -> TextureKey {
            TextureKey::from(Uuid::from_u128(0x8765_4321))
        }

        /// A swatch and the picker floater under the real pointer stack.
        ///
        /// The resources and messages below are the picker's *runtime* seams,
        /// stood up empty: the tree reads an inventory, the preview reads the
        /// decoded-texture store and asks for fetches, and a tree row would
        /// send a session command. Each is a system parameter that must exist
        /// for the plugin's systems to run at all — empty is exactly right,
        /// because a picker with no inventory is the state a click on the quick
        /// choices has to work in anyway.
        fn picker_app() -> App {
            let mut app = InteractionTest::new().build();
            // The tree's count read-out is worded through the translator.
            crate::i18n::install_untranslated(&mut app);
            app.init_resource::<InventoryModel>()
                .init_resource::<DecodedTextures>()
                .add_message::<BoostTexture>()
                .add_message::<SlCommand>()
                // The manager itself, not a stand-in: a picker window is
                // spawned, raised and — on OK / Cancel — despawned by it, so
                // without it the fixture would be testing a window nobody
                // opens or closes.
                .add_plugins((crate::floater::FloaterPlugin, TexturePickerPlugin));
            record::<TexturePicked>(&mut app);
            app.add_systems(
                Startup,
                (|mut commands: Commands, root: Res<UiRoot>| {
                    spawn_texture_swatch(&mut commands, root.0, "test", 1, opened_on());
                    spawn_texture_swatch(&mut commands, root.0, "other", 2, other_texture());
                    spawn_material_swatch(
                        &mut commands,
                        root.0,
                        "material",
                        3,
                        other_texture(),
                        Uuid::from_u128(0x3a7e_41a1),
                    );
                })
                .after(UiScaffoldSystems::SpawnRoot),
            );
            settle(&mut app);
            settle(&mut app);
            app
        }

        /// The open picker window, if there is one.
        ///
        /// A picker is a keyed floater now: it exists **because** a field is
        /// being picked for, and closing it ends the window — so "is it open"
        /// is "is there a window", not a flag on a permanent one.
        fn picker_window(app: &mut App) -> Option<Entity> {
            app.world_mut()
                .query_filtered::<Entity, With<TexturePickerState>>()
                .iter(app.world())
                .next()
        }

        /// Whether a picker window is open.
        fn picker_open(app: &mut App) -> bool {
            picker_window(app).is_some()
        }

        /// Clicking the swatch opens the picker on that swatch's texture; a
        /// quick choice previews without committing; OK commits it and closes.
        #[test]
        fn a_swatch_click_a_quick_choice_and_ok() -> Result<(), TestError> {
            let mut app = picker_app();
            assert!(!picker_open(&mut app), "no field is being picked for yet");

            interact::click_node(&mut app, SWATCH)?;
            settle(&mut app);
            let window = picker_window(&mut app).ok_or("the swatch opened no picker")?;
            let original = app
                .world()
                .get::<TexturePickerState>(window)
                .map(|state| state.original);
            assert_eq!(
                original,
                Some(opened_on()),
                "it opens on the swatch's own texture"
            );
            let _opening = drain::<TexturePicked>(&mut app);

            interact::click_node(&mut app, "texture-picker-button:texture-picker-blank")?;
            settle(&mut app);
            let previews = drain::<TexturePicked>(&mut app);
            let preview = previews.last().ok_or("the quick choice replied nothing")?;
            assert_eq!(preview.texture, TextureKey::from(IMG_BLANK));
            assert!(
                !preview.final_pick,
                "choosing previews on the object; it does not commit: {preview:?}"
            );
            assert!(
                picker_open(&mut app),
                "choosing leaves the picker open to choose again"
            );

            interact::click_node(&mut app, "texture-picker-button:texture-picker-ok")?;
            settle(&mut app);
            let committed = drain::<TexturePicked>(&mut app);
            let commit = committed
                .iter()
                .find(|reply| reply.final_pick)
                .ok_or("OK committed nothing")?;
            assert_eq!(commit.texture, TextureKey::from(IMG_BLANK));
            assert!(!picker_open(&mut app), "OK closes the picker");
            Ok(())
        }

        /// **A material swatch's first open is a material picker**: titled
        /// *Pick: Material*, without the texture-only Blank / Default. The
        /// window is spawned in the pass that handles the open, before its
        /// state lands, so the kind has to be applied as it is built — found
        /// by the live PBR stage, whose picker read *Pick: Texture*.
        #[test]
        fn a_material_swatch_opens_a_material_picker() -> Result<(), TestError> {
            let mut app = picker_app();
            interact::click_node(&mut app, "material:texture-swatch")?;
            settle(&mut app);
            let window = picker_window(&mut app).ok_or("the swatch opened no picker")?;
            let world = app.world();
            let state = world
                .get::<TexturePickerState>(window)
                .ok_or("the picker has no state")?;
            assert_eq!(state.kind, PickerKind::Material);
            let ui = world
                .get::<TexturePickerUi>(window)
                .ok_or("the picker has no parts")?;
            let title = world
                .get::<Translated>(ui.title_text)
                .map(|label| label.key().to_owned());
            assert_eq!(title.as_deref(), Some("texture-picker-title-material"));
            for button in [ui.blank_button, ui.default_button] {
                let display = world.get::<Node>(button).map(|node| node.display);
                assert_eq!(
                    display,
                    Some(Display::None),
                    "a material picker offers no texture quick choice"
                );
            }
            Ok(())
        }

        /// **A material picker lists the material items as tree rows that
        /// stay put**: one row a material item, laid out, a tree item, and the
        /// same entity frame after frame — a row respawned every frame is never
        /// laid out when a click (or the automation) looks for it.
        #[test]
        fn a_material_item_is_a_steady_tree_row() -> Result<(), TestError> {
            use sl_client_bevy::{
                AgentKey, AssetType, FolderInfo, FolderState, FolderType, InventoryFolderKey,
                InventoryKey, InventoryType, ItemInfo, OwnerKey, Permissions5, SaleInfo,
            };
            use sl_viewer_ui_core::semantic::{Role, Semantic, SemanticName};

            let mut app = picker_app();
            let root = InventoryFolderKey::from(Uuid::from_u128(0x100));
            let materials = InventoryFolderKey::from(Uuid::from_u128(0x101));
            let folder = |key, parent, name: &str, folder_type| FolderInfo {
                folder_id: key,
                parent_id: parent,
                name: name.to_owned(),
                folder_type,
                version: 1,
                state: FolderState::Loaded { version: 1 },
            };
            let owner = AgentKey::from(Uuid::from_u128(0x5a));
            {
                let mut inventory = app.world_mut().resource_mut::<InventoryModel>();
                inventory.merge_folders(
                    &[
                        folder(root, None, "My Inventory", FolderType::RootInventory),
                        folder(materials, Some(root), "Materials", FolderType::Material),
                    ],
                    false,
                );
                inventory.set_items(
                    materials,
                    &[ItemInfo {
                        item_id: InventoryKey::from(Uuid::from_u128(0x301)),
                        folder_id: materials,
                        name: "New Material".to_owned(),
                        description: String::new(),
                        asset_id: Uuid::from_u128(0x1301),
                        asset_type: AssetType::Material,
                        inv_type: InventoryType::Material,
                        flags: 0,
                        sale: SaleInfo::default(),
                        creation_date: 1_710_000_000,
                        owner: OwnerKey::Agent(owner),
                        last_owner_id: Uuid::nil(),
                        creator_id: owner,
                        group: None,
                        permissions: Permissions5::default(),
                    }],
                );
            }
            interact::click_node(&mut app, "material:texture-swatch")?;
            settle(&mut app);
            let _window = picker_window(&mut app).ok_or("the swatch opened no picker")?;
            interact::click_node(&mut app, "texture-picker-search:field")?;
            interact::type_str(&mut app, "New Material");
            settle(&mut app);
            let rows = |app: &mut App| -> Vec<(Entity, bool, Option<Role>)> {
                app.world_mut()
                    .query::<(Entity, &Name, Option<&ComputedNode>, Option<&Semantic>)>()
                    .iter(app.world())
                    .filter(|(_entity, name, _computed, _semantic)| {
                        name.as_str() == "texture-picker-row"
                    })
                    .map(|(entity, _name, computed, semantic)| {
                        (
                            entity,
                            computed.is_some_and(|computed| computed.size().y > 0.0),
                            semantic.map(Semantic::role),
                        )
                    })
                    .collect()
            };
            let first = rows(&mut app);
            settle(&mut app);
            settle(&mut app);
            let later = rows(&mut app);
            assert_eq!(first.len(), 1, "one row for the one material: {first:?}");
            assert_eq!(first, later, "the row stays the same laid-out entity");
            assert!(
                first
                    .iter()
                    .all(|(_row, laid_out, role)| *laid_out && *role == Some(Role::TreeItem)),
                "a laid-out tree item: {first:?}"
            );
            // Named by its label alone, not by the icon glyph beside it.
            let (row, _laid_out, _role) = first.first().copied().ok_or("no row")?;
            let world = app.world();
            let label = match world.get::<Semantic>(row).map(Semantic::name) {
                Some(SemanticName::LabelledBy(label)) => *label,
                other => return Err(format!("the row is named by {other:?}").into()),
            };
            assert_eq!(
                world.get::<Text>(label).map(|text| text.0.as_str()),
                Some("New Material")
            );
            Ok(())
        }

        /// **Cancel reverts**: the picker replies with the texture it opened
        /// on, so a consumer that has been live-previewing every choice puts
        /// the object back the way it found it.
        #[test]
        fn cancel_replies_with_the_texture_it_opened_on() -> Result<(), TestError> {
            let mut app = picker_app();
            interact::click_node(&mut app, SWATCH)?;
            settle(&mut app);
            interact::click_node(&mut app, "texture-picker-button:texture-picker-none")?;
            settle(&mut app);
            let _previews = drain::<TexturePicked>(&mut app);

            interact::click_node(&mut app, "texture-picker-button:texture-picker-cancel")?;
            settle(&mut app);

            let replies = drain::<TexturePicked>(&mut app);
            let revert = replies.last().ok_or("Cancel replied nothing")?;
            assert_eq!(
                revert.texture,
                opened_on(),
                "Cancel reverts to the opened-on texture, not to the last choice"
            );
            assert!(!revert.final_pick, "and a revert is not a commit");
            assert!(!picker_open(&mut app), "Cancel closes it too");
            Ok(())
        }

        /// **Two fields are two windows** (`viewer-keyed-floater-audit`), each
        /// opened on its own field's texture — picking a normal map must not
        /// close the diffuse picker you were comparing it against.
        ///
        /// And **neither remembers a rectangle**: a picker is now keyed on the
        /// window that opened it as well as the field
        /// (`viewer-audit-picker-requester-identity`), and such a key cannot be
        /// a settings entry — one per region or parcel ever visited is what
        /// `FloaterKey` exists to avoid. A transient dialog is the wrong thing
        /// to restore anyway.
        #[test]
        fn two_fields_open_two_windows() -> Result<(), TestError> {
            let mut app = picker_app();
            interact::click_node(&mut app, SWATCH)?;
            settle(&mut app);
            interact::click_node(&mut app, OTHER_SWATCH)?;
            settle(&mut app);

            let windows: Vec<(Entity, TextureKey)> = app
                .world_mut()
                .query::<(Entity, &TexturePickerState)>()
                .iter(app.world())
                .map(|(entity, state)| (entity, state.original))
                .collect();
            assert_eq!(windows.len(), 2, "the second field reused the first window");
            let opened: Vec<TextureKey> = windows.iter().map(|(_window, on)| *on).collect();
            assert!(
                opened.contains(&opened_on()) && opened.contains(&other_texture()),
                "each window opens on its own field's texture: {opened:?}"
            );

            let world = app.world();
            let settings: Vec<String> = windows
                .iter()
                .filter_map(|(window, _on)| world.get::<Floater>(*window))
                .filter_map(Floater::persist_id)
                .collect();
            assert!(
                settings.is_empty(),
                "a picker persists no geometry, so neither window has a settings id: {settings:?}"
            );
            Ok(())
        }
    }
}
