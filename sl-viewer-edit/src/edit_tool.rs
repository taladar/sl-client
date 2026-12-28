//! The build-tool state and the **Build Tools floater**
//! (`viewer-object-edit-floater-shell` plus the tool-mode half of
//! `viewer-transform-gizmos`): the edit-mode switch, the manipulator mode
//! (move / rotate / stretch), the grid options the gizmos snap with, the
//! numeric position / rotation / size fields mirroring the primary selection,
//! and the tabbed shell the per-aspect editors (object / features / texture /
//! content tabs — their own roadmap tasks) will dock into.
//!
//! # Model
//!
//! - [`EditToolState`] is the resource everything keys off: `active` mirrors
//!   the floater's visibility (open floater = edit mode), `tool` picks the
//!   gizmo ([`crate::gizmos`]), and the toggles / grid values feed selection
//!   ([`crate::edit_selection`]) and gizmo snapping. Opened from the **Build**
//!   menu or `Ctrl+B`.
//! - The **numeric fields** show the primary selection's Second Life
//!   transform ([`crate::objects::ObjectSlMotion`]) live — including during a
//!   gizmo drag — and commit an edit on `Enter` or focus loss, sending the
//!   same `MultipleObjectUpdate` ([`Command::UpdateObject`]) the gizmos send.
//!   Rotations display as the reference viewer's XYZ Euler degrees
//!   ([`crate::edit_math::rotation_to_euler_deg`]).
//! - The **tab strip** hosts the per-aspect editors: the Object and Features
//!   pages carry the parameter editors ([`crate::edit_params`],
//!   `viewer-prim-parameter-editing`); the Texture and Content pages are
//!   placeholders whose contents ship in `viewer-prim-texture-editing` and
//!   `viewer-prim-inventory-editing`.
//!
//! Reference (Firestorm, read-only): `llfloatertools`.

use crate::world_api::{BUILD_TOOLS, DEFAULT_GRID_UNIT, EditTool, EditToolState, GridFrame};
use bevy::input_focus::InputFocus;
use bevy::prelude::*;
use bevy::text::{EditableText, FontCx, LayoutCx};
use bevy::ui::Checked;
use bevy::ui_widgets::ValueChange;
use bevy_flair::style::components::ClassList;
use sl_client_bevy::{Command, ObjectTransform, Permissions, SlCommand, Vector};

use crate::edit_math::{clamp_scale, euler_deg_to_rotation, rotation_to_euler_deg};
use crate::edit_params::set_disabled_class;
use crate::floater::{
    DeferredFloaterContent, Floater, FloaterCaps, FloaterHandle, FloaterSpec, floater_panel,
    spawn_floater,
};
use crate::gizmos::{EditPerm, perm_notice};
use crate::i18n::{TransArgs, Translated, Translator};
use crate::intents::LocalChatNotice;
use crate::objects::{ObjectCategory, ObjectSlMotion, SceneObject};
use crate::ui::{UiPanelShown, UiRoot, UiScaffoldSystems, column, row};
use crate::ui_checkbox::{CheckboxSpec, spawn_checkbox};
use crate::ui_font::UiFont;
use crate::ui_radio::{RadioLayout, RadioSelection, RadioSpec, spawn_radio_group};
use crate::ui_spawn::{self, ButtonKind, ButtonSpec, UiLabel};
use crate::ui_spinner::{
    FieldCommits, SpinStep, SpinnerSpec, ensure_spinner_widget, spawn_spinner,
};
use crate::ui_tab::{
    DEFAULT_ELLIPSIS, TabPlacement, TabSpec, TabStrip, fill_tab_container, spawn_tab_container,
};
use crate::ui_text::set_editor_text;
use crate::ui_text_input::{TextInputKind, TextInputSpec};
use crate::world_api::InputContext;
use crate::world_api::ObjectState;
use crate::world_api::SelectionSet;
use sl_viewer_ui_core::glyph;
use sl_viewer_ui_core::semantic::{LabelledBy, NamePart, Role, Semantic, SpokenLabel};
use sl_viewer_ui_core::skin_palette::SkinPalette;

/// The floater's font size, in logical pixels.
pub(crate) const TOOL_FONT_SIZE: f32 = 13.0;

/// The build-tools floater's stable [`crate::floater::Floater::id`], the key
/// the openers (toolbar, menu bar, object pie) look the panel up by.
pub const BUILD_TOOLS_FLOATER_ID: &str = "build-tools";

/// The width of a numeric transform field, in `"0"`-glyph advances.
const FIELD_WIDTH_GLYPHS: f32 = 8.0;

/// The skin class for the floater's label / summary text
/// (`--text-muted`-driven; see `assets/skins/common.css`).
pub(crate) const LABEL_CLASS: &str = "sk-build-label";

/// The skin class for the floater's value text (`--text-primary`-driven; see
/// `assets/skins/common.css`).
///
/// Every node carrying it also passes `SkinPalette::FALLBACK.text_primary` as
/// its `TextColor`, which is the *same* colour the rule paints — deliberately,
/// not as a "skinless fallback": `common.css` is an embedded asset and the UI
/// root is always `Styled`, so a running viewer never goes without a
/// stylesheet. What the Rust colour still decides is what the **headless
/// harnesses** measure (the testkit builds the layout stack without
/// `FlairPlugin`, so no class resolves there) and what shows in the frame
/// before the sheet finishes loading. Both want the styled answer, not white.
pub(crate) const VALUE_CLASS: &str = "sk-build-value";

/// The skin class for the placeholder tab text (`--text-disabled`-driven).
const PLACEHOLDER_CLASS: &str = "sk-build-placeholder";

/// Fold the held modifiers into [`EditToolState::held_override`] — the
/// reference's in-edit-mode tool chords: `Ctrl` shows the rotate rig,
/// `Ctrl+Shift` the stretch rig, releasing returns to the floater's tool.
/// Suppressed while a text field has focus, so `Ctrl` chords typed into a
/// field never flip the rig.
fn apply_tool_modifier_override(
    keyboard: Res<ButtonInput<KeyCode>>,
    context: Res<InputContext>,
    mut state: ResMut<EditToolState>,
) {
    let want = if !state.active || *context == InputContext::TextEntry {
        None
    } else {
        let ctrl =
            keyboard.pressed(KeyCode::ControlLeft) || keyboard.pressed(KeyCode::ControlRight);
        let shift = keyboard.pressed(KeyCode::ShiftLeft) || keyboard.pressed(KeyCode::ShiftRight);
        match (ctrl, shift) {
            (true, true) => Some(EditTool::Stretch),
            (true, false) => Some(EditTool::Rotate),
            _released => None,
        }
    };
    if state.held_override != want {
        state.held_override = want;
    }
}

/// Which boolean of [`EditToolState`] a toggle row flips.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum BuildToggle {
    /// Grid snapping on / off.
    Snap,
    /// Edit linked parts.
    EditLinked,
    /// Stretch both sides.
    StretchBoth,
    /// Local (vs world) grid frame.
    LocalFrame,
}

impl BuildToggle {
    /// Read the toggle's current value off the state.
    fn get(self, state: &EditToolState) -> bool {
        match self {
            Self::Snap => state.snap,
            Self::EditLinked => state.edit_linked,
            Self::StretchBoth => state.stretch_both,
            Self::LocalFrame => state.frame == GridFrame::Local,
        }
    }

    /// Flip the toggle on the state.
    fn flip(self, state: &mut EditToolState) {
        match self {
            Self::Snap => state.snap = !state.snap,
            Self::EditLinked => state.edit_linked = !state.edit_linked,
            Self::StretchBoth => state.stretch_both = !state.stretch_both,
            Self::LocalFrame => {
                state.frame = if state.frame == GridFrame::Local {
                    GridFrame::World
                } else {
                    GridFrame::Local
                };
            }
        }
    }
}

/// The transform row a numeric field belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FieldGroup {
    /// Position, metres (region-local for a root, parent-relative for a
    /// linked part).
    Position,
    /// Rotation, Euler degrees.
    Rotation,
    /// Size, metres.
    Size,
}

impl FieldGroup {
    /// What one arrow step of this row's `axis` field does — the reference
    /// `floater_tools.xml` spinners': a centimetre for position and size, a
    /// degree for rotation. The ranges are the reference's widest (a region's
    /// own bounds are the simulator's to enforce); size is the grid-legal
    /// scale. Three decimals, as [`format_metres`] shows them.
    fn spin_step(self, axis: usize) -> SpinStep {
        match (self, axis) {
            (Self::Position, 2) => SpinStep::new(0.01, -4.0, 4096.0, 3),
            (Self::Position, _horizontal) => SpinStep::new(0.01, -256.0, 512.0, 3),
            (Self::Rotation, _any) => SpinStep::new(1.0, -9999.0, 9999.0, 3),
            (Self::Size, _any) => SpinStep::new(
                0.01,
                f64::from(crate::edit_math::MIN_PRIM_SCALE),
                f64::from(crate::edit_math::MAX_PRIM_SCALE),
                3,
            ),
        }
    }
}

/// What one arrow step of the grid-unit field does: the reference
/// `GridResolution` spinner's default tenth of a metre, within the range the
/// commit clamps the unit to.
const GRID_UNIT_STEP: SpinStep = SpinStep::new(0.1, 0.01, 10.0, 3);

/// Marks one of the nine transform fields with its row and axis.
#[derive(Component, Debug, Clone, Copy)]
struct BuildNumericField {
    /// Which row.
    group: FieldGroup,
    /// Which axis (0 = X, 1 = Y, 2 = Z).
    axis: usize,
}

/// The text the panel itself last left in a numeric field: what the sync
/// wrote there, or what was typed there when it was committed.
///
/// A focused field that still reads it is not being typed into, and follows
/// the object like any other; one that reads something else is, and is left
/// alone until it is committed.
#[derive(Component, Debug, Default)]
struct FieldSynced(String);

/// Marks the grid-unit field.
#[derive(Component, Debug, Clone, Copy)]
struct BuildGridUnitField;

/// Marks a transform-row label (Position / Rotation / Size), carrying its row so
/// it greys with that row's permission — the label counterpart to the nine gated
/// [`BuildNumericField`]s.
#[derive(Component, Debug, Clone, Copy)]
struct BuildTransformLabel(FieldGroup);

/// Marks the tool-mode radio group, so the sync systems can find it to mirror
/// its selection into [`EditToolState::tool`] and back.
#[derive(Component, Debug, Clone, Copy)]
struct BuildToolRadio;

/// The build floater's entities.
#[derive(Resource, Debug)]
pub(crate) struct BuildToolsUi {
    /// The floater root (carries `UiPanelShown`).
    panel: Entity,
    /// The nine transform fields, position / rotation / size × X / Y / Z.
    fields: [Entity; 9],
    /// The grid-unit field.
    grid_field: Entity,
    /// The selection-summary text.
    summary_text: Entity,
    /// The tab strip.
    tab_strip: Entity,
    /// The five tab pages, in tab order (General / Object / Features /
    /// Texture / Content).
    tab_pages: [Entity; 5],
}

/// The tab-page container entities the per-aspect editors dock into, published
/// by [`spawn_build_floater`] for the parameter-tab module
/// ([`crate::edit_params`]) to populate.
#[derive(Resource, Debug, Clone, Copy)]
pub(crate) struct BuildTabPages {
    /// The **General** tab page (name / description; the reference's
    /// `llpanelpermissions` — its permission / sale surfaces are their own
    /// tasks).
    pub(crate) general: Entity,
    /// The **Object** tab page (also hosts the transform rows).
    pub(crate) object: Entity,
    /// The **Features** tab page.
    pub(crate) features: Entity,
    /// The **Texture** tab page (the per-face texture / colour editor,
    /// [`crate::edit_texture`]).
    pub(crate) texture: Entity,
    /// The **Content** tab page (the prim's task-inventory list / editor,
    /// [`crate::edit_contents`]).
    pub(crate) content: Entity,
}

/// The plugin wiring the build tool into the viewer.
#[derive(Debug, Clone, Copy, Default)]
pub struct EditToolPlugin;

impl Plugin for EditToolPlugin {
    /// Register the tool state, spawn the floater, and run the sync systems.
    fn build(&self, app: &mut App) {
        // The transform rows and the grid unit are spinners, and the commit
        // below reads their steps.
        ensure_spinner_widget(app);
        // A numeric edit of a selected avatar is reported to `edit_avatar`
        // rather than sent.
        app.add_message::<crate::edit_avatar::AvatarPoseEdited>();
        app.init_resource::<EditToolState>()
            .add_systems(
                Startup,
                spawn_build_floater.after(UiScaffoldSystems::SpawnRoot),
            )
            // The parameter tabs fill the Build floater's pages once the
            // lazily-built content publishes them ([`BuildTabPages`] appears on
            // the floater's first open — `DeferredFloaterContent`); the texture
            // / contents tabs order after this in their own plugins.
            .add_systems(
                Update,
                crate::edit_params::spawn_param_tabs.run_if(resource_added::<BuildTabPages>),
            )
            // The activation driver stays ungated: `mirror_floater_into_state`
            // turns the floater's shown/hidden state into
            // [`EditToolState::active`] (clearing the selection on the close
            // edge), and the floater is opened from the Build menu — by pick or
            // by the `Ctrl+B` accelerator drawn against it
            // (`sl_viewer_ui_widgets::menu_accel`). Everything else is gated on
            // build mode being active — see the second `add_systems` call.
            .add_systems(Update, mirror_floater_into_state)
            // The rest of the floater sync / commit systems only do work while
            // the tool is active (each already bailed on `!active`), so gating
            // them here hoists that check out of every system body into the
            // scheduler. Ordered after `mirror_floater_into_state` so the resting
            // tool / fields track the state it just mirrored, exactly as the
            // original single chain did.
            .add_systems(
                Update,
                (
                    apply_tool_modifier_override,
                    sync_build_tool_from_radio,
                    sync_radio_from_build_tool,
                    sync_tab_visibility,
                    sync_toggle_ticks,
                    promote_selection_when_whole_linkset,
                    sync_link_part_nav,
                    sync_tab_pages,
                    update_selection_summary,
                    sync_numeric_fields,
                    commit_numeric_fields,
                )
                    .chain()
                    .after(mirror_floater_into_state)
                    .run_if(edit_tool_active_or_settling),
            );
    }
}

/// Marks the Build Tools tab container, so [`sync_tab_visibility`] can hide the
/// per-aspect tabs while a tool's own panel stands in for them. Inserted by
/// [`spawn_build_floater`].
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct BuildTabContainer;

/// Whether `tool` brings a panel of its own that stands in for the per-aspect
/// tabs — the Create tool's base-type picker ([`crate::edit_create`]) and the
/// Land tool's brush / parcel panel ([`crate::edit_land`]).
///
/// The one place this is decided. Each panel used to hide the tabs itself,
/// which meant that with either tool picked the *other* panel's sync was busy
/// showing them again, and which won came down to system order.
const fn tool_replaces_tabs(tool: EditTool) -> bool {
    matches!(tool, EditTool::Create | EditTool::SelectLand)
}

/// Hide the per-aspect tabs while the active tool has a panel of its own, and
/// show them again otherwise.
fn sync_tab_visibility(
    state: Res<EditToolState>,
    mut tabs: Query<&mut Node, With<BuildTabContainer>>,
) {
    let display = if state.active && tool_replaces_tabs(state.tool) {
        Display::None
    } else {
        Display::Flex
    };
    for mut node in &mut tabs {
        if node.display != display {
            node.display = display;
        }
    }
}

/// The build tools floater's [`FloaterSpec`] — shared with the `FLOATERS`
/// registry, so the swept window is the one the viewer spawns.
#[must_use]
pub fn build_tools_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: BUILD_TOOLS_FLOATER_ID,
        title: String::from("Build Tools"),
        position: Vec2::new(60.0, 80.0),
        // A definite, resizable content area (like the profile floater):
        // the tab bar and pages track the window and the pages scroll
        // their overflow, so the parameter editors stay reachable at any
        // size. Wide enough that the five tab labels fit their strip
        // without scrolling it at the default font.
        default_size: Some(Vec2::new(510.0, 640.0)),
        min_size: Some(Vec2::new(340.0, 400.0)),
        dock_host: None,
        caps: FloaterCaps {
            resizable: true,
            minimizable: true,
            closable: true,
            dockable: false,
        },
    }
}

/// The three surfaces the Build Tools floater is opened through, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the floaters it is found
/// among, the panels its show switch lives on, and the edit-tool state its tab
/// is set in.
///
/// The injected form of [`open_build_tools_with`], which the context menus'
/// Create / Edit slices all want together.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub struct BuildToolsSurfaces<'w, 's> {
    /// The open floaters, for the Build Tools one.
    floaters: Query<'w, 's, (Entity, &'static Floater)>,
    /// The panels its show switch lives on.
    panels: Query<'w, 's, &'static mut UiPanelShown>,
    /// The edit-tool state whose tab the open sets.
    state: ResMut<'w, EditToolState>,
}

impl BuildToolsSurfaces<'_, '_> {
    /// Open the Build Tools floater on `tool` — see [`open_build_tools_with`].
    pub fn open_with(&mut self, tool: EditTool) {
        open_build_tools_with(tool, &self.floaters, &mut self.panels, &mut self.state);
    }

    /// The edit-tool state, for a caller that also reads or writes it directly.
    pub fn state(&mut self) -> &mut EditToolState {
        &mut self.state
    }
}

/// Open the Build Tools floater **on `tool`** — the body every entry point that
/// opens the window with a manipulator already in mind shares (the object and
/// land pies' **Create** slices, the object and attachment pies' **Edit**
/// slice).
///
/// The reference's equivalents each do exactly this pair: `LLObjectBuild` /
/// `LLLandBuild` show the build floater and `selectTool(LLToolCompCreate)`,
/// `handle_object_edit` shows it and `setEditTool(LLToolCompTranslate)`. A plain
/// open — `Ctrl+B`, the Build menu, the toolbar button — goes through neither,
/// and the window's own open edge answers it instead: with nothing selected it
/// lands on [`EditTool::Create`].
///
/// The panel is resolved by stable id ([`BUILD_TOOLS_FLOATER_ID`]), never
/// through this module's `BuildToolsUi` resource: a lazily-built floater has no
/// such resource until this very open.
pub fn open_build_tools_with(
    tool: EditTool,
    floaters: &Query<(Entity, &Floater)>,
    panels: &mut Query<&mut UiPanelShown>,
    state: &mut EditToolState,
) {
    if let Some(panel) = floater_panel(floaters, BUILD_TOOLS_FLOATER_ID)
        && let Ok(mut shown) = panels.get_mut(panel)
    {
        shown.0 = true;
    }
    state.tool = tool;
}

/// Spawn the Build Tools floater: tool buttons, toggles, grid unit, the
/// selection summary, the nine transform fields, and the placeholder tab
/// shell.
fn spawn_build_floater(mut commands: Commands, root: Option<Res<UiRoot>>) {
    let Some(root) = root.map(|root| root.0) else {
        return;
    };
    let handle = spawn_floater(&mut commands, root, build_tools_floater_spec());
    commands
        .entity(handle.title_text)
        .insert(Translated::new("build-tools-floater-title"));
    let builder = commands.register_system(build_build_tools_content);
    commands
        .entity(handle.root)
        .insert(DeferredFloaterContent { builder, handle });
}

/// First-open content build for the Build Tools floater (see
/// [`spawn_build_floater`] and
/// [`DeferredFloaterContent`]): fill the content slot and insert
/// [`BuildToolsUi`], whose appearance wakes its `Option<Res<BuildToolsUi>>`
/// consumers, and [`BuildTabPages`], whose appearance has the per-aspect
/// editors ([`crate::edit_params`], [`crate::edit_texture`],
/// [`crate::edit_contents`]) fill the tab pages.
fn build_build_tools_content(
    In(handle): In<FloaterHandle>,
    mut commands: Commands,
    state: Res<EditToolState>,
) {
    let parts =
        spawn_build_tools_content(&mut commands, handle.content, TOOL_FONT_SIZE, state.tool);
    commands.insert_resource(parts.create_ui);
    commands.insert_resource(parts.land_ui);
    commands.insert_resource(parts.pages);
    commands.insert_resource(BuildToolsUi {
        panel: handle.root,
        fields: parts.fields,
        grid_field: parts.grid_field,
        summary_text: parts.summary_text,
        tab_strip: parts.tab_strip,
        tab_pages: parts.tab_pages,
    });
}

/// The Build Tools content's entities, what [`spawn_build_tools_content`]
/// hands back for the live window to publish (and the specimen to fill).
#[derive(Debug)]
struct BuildToolsParts {
    /// The nine transform fields, position / rotation / size × X / Y / Z.
    fields: [Entity; 9],
    /// The grid-unit field.
    grid_field: Entity,
    /// The selection-summary text.
    summary_text: Entity,
    /// The tab strip.
    tab_strip: Entity,
    /// The five tab pages, in tab order.
    tab_pages: [Entity; 5],
    /// The same five pages, as the per-aspect editors address them.
    pages: BuildTabPages,
    /// The Create tool's panel.
    create_ui: crate::edit_create::CreatePanelUi,
    /// The Land tool's panel.
    land_ui: crate::edit_land::LandPanelUi,
}

/// Build the Build Tools content into `slot` (the floater's content slot) at
/// `font_size`, with the tool row on `tool`: the tool radio, the toggle rows,
/// the linked-part row, the grid unit, the selection summary, the Create and
/// Land panels and the five-tab shell with the transform rows in its Object
/// page. The pages' editors are the per-aspect modules', built once the pages
/// are published. Shared by the live floater and its specimen.
fn spawn_build_tools_content(
    commands: &mut Commands,
    slot: Entity,
    font_size: f32,
    tool: EditTool,
) -> BuildToolsParts {
    let content = commands
        .spawn((
            Node {
                padding: UiRect::all(Val::Px(8.0)),
                // Fill the floater's definite content slot: the fixed rows
                // above the tabs keep their content height and the tab
                // container grows into the rest.
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                ..column(Val::Px(6.0))
            },
            ChildOf(slot),
        ))
        .id();

    // Tool row: Move / Rotate / Stretch, as the reference's `move_radio_group` —
    // one focus stop, arrow keys move the selection. The labels are the existing
    // `build-tool-*` Fluent keys; the selection is mirrored to and from
    // `EditToolState::tool` by the two sync systems.
    //
    // The dot starts on the tool the *state* is in, not on `EditTool::default()`:
    // this content is built on the floater's first open, by which time that open
    // may already have chosen Create (`mirror_floater_into_state`), and a group
    // spawned on the default would show a dot the world is not in.
    let tool_labels: [String; 6] = [
        "build-tool-create".to_owned(),
        "build-tool-move".to_owned(),
        "build-tool-rotate".to_owned(),
        "build-tool-stretch".to_owned(),
        "build-tool-select-face".to_owned(),
        "build-tool-select-land".to_owned(),
    ];
    let tool_radio = spawn_radio_group(
        commands,
        content,
        &RadioSpec {
            element: "build-tool",
            labels: &tool_labels,
            active: tool.radio_index(),
            tab_index: 1,
            font_size,
            layout: RadioLayout::Row,
            translate_labels: true,
        },
    );
    commands.entity(tool_radio).insert(BuildToolRadio);

    // Toggle rows.
    for (toggle, key, tab_index) in [
        (BuildToggle::Snap, "build-toggle-snap", 4),
        (BuildToggle::LocalFrame, "build-toggle-local-frame", 5),
        (BuildToggle::EditLinked, "build-toggle-edit-linked", 6),
        (BuildToggle::StretchBoth, "build-toggle-stretch-both", 7),
    ] {
        spawn_toggle_row(commands, content, toggle, key, tab_index, font_size);
    }

    // Linked-part navigation row (the reference's prev_part_btn / next_part_btn):
    // shown only in edit-linked-parts mode ([`sync_link_part_nav`]), it cycles
    // the selection through the linkset's prims.
    spawn_link_part_nav(commands, content, font_size);

    // Grid unit row.
    let grid_row = commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                ..row(Val::Px(6.0))
            },
            ChildOf(content),
        ))
        .id();
    let grid_label = spawn_row_label(commands, grid_row, "build-grid-unit-label", font_size);
    let grid_field = spawn_spinner(
        commands,
        grid_row,
        &SpinnerSpec {
            input: TextInputSpec {
                initial: format_metres(DEFAULT_GRID_UNIT),
                font_size,
                width_glyphs: 6.0,
                tab_index: 8,
                ..TextInputSpec::new("build-grid-unit", TextInputKind::Float)
            },
            step: GRID_UNIT_STEP,
        },
    )
    .field;
    // Named by the caption beside it.
    commands.entity(grid_field).insert((
        BuildGridUnitField,
        FieldSynced::default(),
        LabelledBy(grid_label),
    ));

    // Selection summary.
    let summary_text = commands
        .spawn((
            Text::default(),
            UiFont::Sans.at(font_size),
            TextColor(Color::srgba(0.85, 0.85, 0.85, 1.0)),
            ClassList::new_with_classes([LABEL_CLASS]),
            Name::new("build-tools:summary"),
            ChildOf(content),
        ))
        .id();

    // The Create-tool panel (viewer-prim-creation): the base-type picker shown
    // only while the Create tool is active, in place of the per-aspect tabs. It
    // sits above the tab shell so, when shown, it reads as the floater's body.
    let create_ui = crate::edit_create::spawn_create_panel(commands, content, font_size);

    // The Land-tool panel (viewer-terrain-edit-brushes / viewer-parcel-join-split):
    // the brush picker, the bulldozer sliders and the parcel actions, shown only
    // while the Land tool is active and standing in for the per-aspect tabs the
    // same way the Create panel does.
    let land_ui = crate::edit_land::spawn_land_panel(commands, content, font_size);

    // The tab shell: the reference's per-aspect editor tabs, in its order —
    // General (name / description; permissions are their own tasks), Object
    // (the transform fields, as the reference's `llpanelobject` places them,
    // plus the shape editors), Features, and the placeholder Texture /
    // Content pages whose contents are their own roadmap tasks.
    let tab_labels: [String; 5] = [
        "build-tab-general".to_owned(),
        "build-tab-object".to_owned(),
        "build-tab-features".to_owned(),
        "build-tab-texture".to_owned(),
        "build-tab-content".to_owned(),
    ];
    let tabs = spawn_tab_container(
        commands,
        content,
        &TabSpec {
            element: "build-tabs",
            placement: TabPlacement::BlockStart,
            labels: &tab_labels,
            active: 0,
            tab_index: 20,
            font_size,
            strip_width: None,
            ellipsis: DEFAULT_ELLIPSIS,
            translate_labels: true,
            names: &[],
        },
    );
    // The floater is resizable (a definite content area), so the widget must
    // track it rather than content-size — the bar widens with the window and
    // the panels grow and scroll (the profile floater's arrangement).
    fill_tab_container(commands, TabPlacement::BlockStart, &tabs);
    // Mark the tab container so [`sync_tab_visibility`] can hide the tabs while
    // a tool's own panel (Create's, Land's) stands in for them.
    commands.entity(tabs.container).insert(BuildTabContainer);
    // Inside each container panel, a page wrapper carrying `UiPanelShown`:
    // the container toggles panels with `Visibility` (they stay laid out),
    // which alone would leave a hidden page's fields Tab-reachable — the
    // wrapper's `UiPanelShown` parks their `TabIndex` stops and drops focus
    // ([`sync_tab_pages`] mirrors the strip's active tab into it).
    let mut tab_pages = [Entity::PLACEHOLDER; 5];
    for (index, panel) in tabs.panels.iter().enumerate() {
        // The Content page (index 4) hosts a virtualized list that must **fill**
        // the panel's height (it scrolls its own overflow), so its page grows
        // into the panel like the inventory floater's content column. The other
        // pages are content-sized stacks of rows that the panel itself scrolls,
        // so they must *not* grow (growing would cap them at the panel height and
        // clip their overflow instead of letting the panel scroll it).
        let fills = index == 4;
        let page_node = if fills {
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                ..column(Val::Px(4.0))
            }
        } else {
            Node {
                width: Val::Percent(100.0),
                ..column(Val::Px(4.0))
            }
        };
        let page = commands
            .spawn((
                page_node,
                UiPanelShown(index == 0),
                Name::new(format!("build-tab-page:{index}")),
                ChildOf(*panel),
            ))
            .id();
        // The not-yet-implemented tabs carry a placeholder line; the General /
        // Object / Features pages get their editors from the parameter-tab module
        // ([`crate::edit_params`]), the Texture page from [`crate::edit_texture`],
        // and the Content page from [`crate::edit_contents`]. All five are now
        // populated, so nothing here gets a placeholder (guard kept for any tab
        // added ahead of its editor).
        if index >= 5 {
            commands.spawn((
                Text::default(),
                Translated::new("build-tab-placeholder"),
                UiFont::Sans.at(font_size),
                TextColor(Color::srgba(0.6, 0.6, 0.6, 1.0)),
                ClassList::new_with_classes([PLACEHOLDER_CLASS]),
                ChildOf(page),
            ));
        }
        if let Some(slot) = tab_pages.get_mut(index) {
            *slot = page;
        }
    }
    let tab_strip = tabs.strip;

    // The three transform rows, inside the Object tab (the reference's
    // `llpanelobject` position / rotation / size spinners).
    let object_page = tab_pages.get(1).copied().unwrap_or(content);
    let mut fields = [Entity::PLACEHOLDER; 9];
    for (group_index, (group, key)) in [
        (FieldGroup::Position, "build-position-label"),
        (FieldGroup::Rotation, "build-rotation-label"),
        (FieldGroup::Size, "build-size-label"),
    ]
    .into_iter()
    .enumerate()
    {
        let transform_row = commands
            .spawn((
                Node {
                    align_items: AlignItems::Center,
                    flex_wrap: FlexWrap::Wrap,
                    row_gap: Val::Px(4.0),
                    ..row(Val::Px(4.0))
                },
                ChildOf(object_page),
            ))
            .id();
        let label = spawn_row_label(commands, transform_row, key, font_size);
        commands.entity(label).insert(BuildTransformLabel(group));
        for axis in 0_usize..3_usize {
            // One element name per *axis*, not per row: the name is the node's
            // address (`{element}:field`), and three fields sharing one would be
            // three nodes a lookup cannot tell apart — the gallery would show
            // one, and a test aiming at Z would drive X.
            let element = match (group, axis) {
                (FieldGroup::Position, 0) => "build-pos-x",
                (FieldGroup::Position, 1) => "build-pos-y",
                (FieldGroup::Position, _z) => "build-pos-z",
                (FieldGroup::Rotation, 0) => "build-rot-x",
                (FieldGroup::Rotation, 1) => "build-rot-y",
                (FieldGroup::Rotation, _z) => "build-rot-z",
                (FieldGroup::Size, 0) => "build-size-x",
                (FieldGroup::Size, 1) => "build-size-y",
                (FieldGroup::Size, _z) => "build-size-z",
            };
            let slot_index = group_index.saturating_mul(3).saturating_add(axis);
            let field = spawn_spinner(
                commands,
                transform_row,
                &SpinnerSpec {
                    input: TextInputSpec {
                        font_size,
                        width_glyphs: FIELD_WIDTH_GLYPHS,
                        tab_index: i32::try_from(slot_index.saturating_add(21)).unwrap_or(21),
                        ..TextInputSpec::new(element, TextInputKind::Float)
                    },
                    step: group.spin_step(axis),
                },
            )
            .field;
            // "Position X", not the row's "Position" three times over.
            commands.entity(field).insert((
                BuildNumericField { group, axis },
                FieldSynced::default(),
                Semantic::new(Role::SpinButton).name_key(format!("{element}-name")),
            ));
            if let Some(slot) = fields.get_mut(slot_index) {
                *slot = field;
            }
        }
    }

    let pages = BuildTabPages {
        general: tab_pages.first().copied().unwrap_or(content),
        object: tab_pages.get(1).copied().unwrap_or(content),
        features: tab_pages.get(2).copied().unwrap_or(content),
        texture: tab_pages.get(3).copied().unwrap_or(content),
        content: tab_pages.get(4).copied().unwrap_or(content),
    };
    BuildToolsParts {
        fields,
        grid_field,
        summary_text,
        tab_strip,
        tab_pages,
        pages,
        create_ui,
        land_ui,
    }
}

/// Spawn one toggle row — the shared checkbox widget, at `font_size` — flipping
/// a [`BuildToggle`].
///
/// The Fluent key is the widget's element id, so each toggle is addressable by
/// its own name (`build-toggle-snap:checkbox`).
fn spawn_toggle_row(
    commands: &mut Commands,
    parent: Entity,
    toggle: BuildToggle,
    label_key: &'static str,
    tab_index: i32,
    font_size: f32,
) {
    let checkbox = spawn_checkbox(
        commands,
        parent,
        &CheckboxSpec {
            element: label_key,
            label: label_key.to_owned(),
            tab_index,
            font_size,
            translate_label: true,
        },
    );
    // The state is read optionally: absent only in the gallery / `ui_test`
    // hosts, whose specimen has no edit tool behind it.
    commands.entity(checkbox.checkbox).insert(toggle).observe(
        move |change: On<ValueChange<bool>>, state: Option<ResMut<EditToolState>>| {
            let Some(mut state) = state else {
                return;
            };
            // The widget has already moved its own tick; `sync_toggle_ticks`
            // agrees with it on the next frame, from the state this writes.
            if toggle.get(&state) != change.value {
                toggle.flip(&mut state);
            }
        },
    );
}

/// The direction a linked-part navigation button cycles the selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LinkPartDir {
    /// Select the previous prim in the linkset's member order.
    Prev,
    /// Select the next prim in the linkset's member order.
    Next,
}

/// Marks the linked-part navigation row, so [`sync_link_part_nav`] shows it only
/// in edit-linked-parts mode.
#[derive(Component, Debug, Clone, Copy)]
struct LinkPartNavRow;

/// Spawn the linked-part navigation row — a label and prev / next buttons that
/// cycle the selection through the current linkset's prims (the reference's
/// `prev_part_btn` / `next_part_btn`). Hidden by default; [`sync_link_part_nav`]
/// reveals it in edit-linked-parts mode.
fn spawn_link_part_nav(commands: &mut Commands, parent: Entity, font_size: f32) {
    let nav_row = commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                // Hidden until edit-linked-parts mode (sync_link_part_nav).
                display: Display::None,
                ..row(Val::Px(6.0))
            },
            LinkPartNavRow,
            Name::new("build-tools:link-part-nav"),
            ChildOf(parent),
        ))
        .id();
    spawn_row_label(commands, nav_row, "build-link-part-label", font_size);
    for (dir, slot, name, name_key, tab_index) in [
        (
            LinkPartDir::Prev,
            glyph::BACK,
            "prev",
            "build-link-part-prev-name",
            9_i32,
        ),
        (
            LinkPartDir::Next,
            glyph::FORWARD,
            "next",
            "build-link-part-next-name",
            10_i32,
        ),
    ] {
        // Flat rather than bordered: these two carry no box of their own, and
        // `.sk-action-button` is the class that adds a state without imposing a
        // resting look.
        let button = ui_spawn::spawn_button(
            commands,
            nav_row,
            ButtonSpec::flat(
                UiLabel::glyph(slot, name_key),
                format!("build-tools:link-part-{name}"),
            )
            .kind(ButtonKind::Headless)
            .tab_index(tab_index)
            .padding(8.0, 2.0)
            .colors(Color::NONE, Color::NONE)
            // The colour `.sk-build-value` paints — see [`VALUE_CLASS`].
            .label_color(SkinPalette::FALLBACK.text_primary)
            .label_class(VALUE_CLASS)
            .font_size(font_size),
        )
        .button;
        commands.entity(button).observe(
            move |press: On<PointerPress>,
                  session: Option<(ResMut<SelectionSet>, Res<EditToolState>, Res<ObjectState>)>| {
                // Absent only in the gallery / `ui_test` hosts.
                if let Some((mut selection, tool, objects)) = session
                    && press.button == PointerButton::Primary
                {
                    cycle_link_part(dir, &mut selection, &tool, &objects);
                }
            },
        );
    }
}

/// Cycle the selection to the previous / next prim of the current linkset.
///
/// Only in edit-linked-parts mode and only for a single-part selection: resolve
/// the selected part's linkset, step one place in its stable member order
/// (wrapping), and replace the selection with that one part — the reference's
/// linked-part cycling (`LLToolsSelectNextPartFace`). A no-op outside
/// edit-linked mode, for a lone prim (no other parts), or an untracked target.
fn cycle_link_part(
    dir: LinkPartDir,
    selection: &mut SelectionSet,
    tool: &EditToolState,
    objects: &ObjectState,
) {
    if !tool.edit_linked {
        return;
    }
    let Some(current) = selection.primary().map(|node| node.scoped) else {
        return;
    };
    let Some(root) = objects.linkset_root_of(&current) else {
        return;
    };
    let members = objects.linkset_members(&root);
    let len = members.len();
    if len < 2 {
        return;
    }
    let Some(index) = members.iter().position(|member| *member == current) else {
        return;
    };
    let next = match dir {
        LinkPartDir::Next => {
            let stepped = index.saturating_add(1);
            if stepped >= len { 0 } else { stepped }
        }
        LinkPartDir::Prev => {
            if index == 0 {
                len.saturating_sub(1)
            } else {
                index.saturating_sub(1)
            }
        }
    };
    let Some(target) = members.get(next).copied() else {
        return;
    };
    let (Some(full), Some(entity)) = (objects.full_key(&target), objects.entity_by_scoped(&target))
    else {
        return;
    };
    selection.clear();
    selection.insert(target, full, entity);
}

/// When *Edit Linked Parts* is switched off (whole-linkset mode), promote any
/// selected linked part up to its linkset root — the reference's
/// `promoteSelectionToRoot`. Runs whenever the tool state changes; a no-op when
/// the selection already holds only roots, so the frequent edit-state churn
/// (held modifiers, snap, grid) costs nothing.
fn promote_selection_when_whole_linkset(
    tool: Res<EditToolState>,
    objects: Res<ObjectState>,
    mut selection: ResMut<SelectionSet>,
) {
    // Never in Select Face mode: it selects individual prim faces, so promoting
    // to whole linkset roots would throw the per-face selection away.
    if !tool.is_changed()
        || tool.edit_linked
        || tool.tool == EditTool::SelectFace
        || selection.is_empty()
    {
        return;
    }
    crate::edit_selection::promote_selection_to_roots(&mut selection, &objects);
}

/// Show the linked-part navigation row only in edit-linked-parts mode.
fn sync_link_part_nav(
    tool: Res<EditToolState>,
    rows: Query<Entity, With<LinkPartNavRow>>,
    mut nodes: Query<&mut Node>,
) {
    if !tool.is_changed() {
        return;
    }
    let display = if tool.edit_linked {
        Display::Flex
    } else {
        Display::None
    };
    for row in &rows {
        if let Ok(mut node) = nodes.get_mut(row)
            && node.display != display
        {
            node.display = display;
        }
    }
}

/// Spawn a translated row label at `font_size`.
pub(crate) fn spawn_row_label(
    commands: &mut Commands,
    parent: Entity,
    key: &'static str,
    font_size: f32,
) -> Entity {
    let label = commands
        .spawn((
            Text::default(),
            Translated::new(key),
            UiFont::Sans.at(font_size),
            // Keep the label on one line: as a flex item it would otherwise shrink
            // below its content width and wrap, and the text measure then computes
            // the wrong row height so it overlaps the row below (a longer label
            // like "Material type" made this visible). `flex_shrink: 0` holds its
            // width — the value widget wraps to the next line instead (the rows
            // are `flex_wrap: Wrap`).
            TextLayout {
                linebreak: LineBreak::NoWrap,
                ..Default::default()
            },
            TextColor(Color::srgba(0.85, 0.85, 0.85, 1.0)),
            ClassList::new_with_classes([LABEL_CLASS]),
            Node {
                min_width: Val::Px(64.0),
                flex_shrink: 0.0,
                ..Default::default()
            },
            ChildOf(parent),
        ))
        .id();
    if let Some(spoken) = spoken_label(key) {
        commands.entity(label).insert(spoken);
    }
    label
}

/// What a screen reader calls a caption whose visible text abbreviates the
/// parts of its row — "Path Cut", not "Path Cut (B/E)" — so its fields read
/// "Path Cut Begin" and "Path Cut End" ([`name_part`]).
pub(crate) fn spoken_label(caption_key: &str) -> Option<SpokenLabel> {
    let spoken = match caption_key {
        "build-cut-label" => "build-cut-spoken",
        "build-twist-label" => "build-twist-spoken",
        "build-adv-profile-cut-label" => "build-adv-profile-cut-spoken",
        "build-adv-dimple-label" => "build-adv-dimple-spoken",
        "build-adv-slice-label" => "build-adv-slice-spoken",
        "build-flex-force-label" => "build-flex-force-spoken",
        "build-spot-label" => "build-spot-spoken",
        "build-tex-repeats-label" => "build-tex-repeats-spoken",
        "build-tex-offset-label" => "build-tex-offset-spoken",
        "build-light-color-label" => "build-light-color-spoken",
        _whole => return None,
    };
    Some(SpokenLabel(spoken.into()))
}

/// Which part of its row's caption a field is, read off its element's last
/// segment (`build-tex-offset-u`, `build-cut-begin`): the fields of one row
/// share the caption, and this is what tells a screen reader them apart.
pub(crate) fn name_part(element: &str) -> Option<NamePart> {
    let part = match element.rsplit('-').next()? {
        "x" => "name-part-x",
        "y" => "name-part-y",
        "z" => "name-part-z",
        "u" => "name-part-u",
        "v" => "name-part-v",
        "begin" => "name-part-begin",
        "end" => "name-part-end",
        "fov" => "name-part-fov",
        "focus" => "name-part-focus",
        "ambiance" => "name-part-ambiance",
        "red" => "name-part-red",
        "green" => "name-part-green",
        "blue" => "name-part-blue",
        _whole => return None,
    };
    Some(NamePart(part.into()))
}

/// Mirror the floater's visibility into [`EditToolState::active`] — an open
/// Build Tools window *is* edit mode — clear the selection when it closes
/// (which also deselects on the wire), and open on [`EditTool::Create`] when
/// there is nothing to manipulate.
///
/// The open edge is the reference's `LLToolMgr::enterBuildMode`, which selects
/// `LLToolCompCreate` on every plain entry (the `Ctrl+B` accelerator, the Build
/// menu item, the toolbar button): a build window opened with nothing selected
/// is a build window opened in order to make something, and the Move
/// manipulator it used to land on had no target. A **non-empty** selection
/// leaves the resting tool alone — that is the pie ▸ Edit path
/// (`handle_object_edit`), which shows the window and fills the selection in one
/// system, so whatever runs later sees the two together and never mistakes it
/// for a plain open. That path picks its own manipulator explicitly, exactly as
/// the reference's `setEditTool(LLToolCompTranslate)` does; an unresolvable pick
/// leaves the selection empty and lands here on Create, which is the right
/// answer for a window opened on nothing.
///
/// The close edge already clears the selection, so the next plain open is an
/// empty one and reaches Create without any further state.
fn mirror_floater_into_state(
    ui: Option<Res<BuildToolsUi>>,
    panels: Query<&UiPanelShown>,
    mut state: ResMut<EditToolState>,
    mut selection: ResMut<SelectionSet>,
) {
    let shown = ui
        .and_then(|ui| panels.get(ui.panel).ok().map(|shown| shown.0))
        .unwrap_or(false);
    if state.active != shown {
        state.active = shown;
        if shown {
            if selection.is_empty() && state.tool != EditTool::Create {
                state.tool = EditTool::Create;
            }
        } else if !selection.is_empty() {
            selection.clear();
        }
    }
}

/// Mirror the tool-mode radio group's selection into [`EditToolState::tool`]
/// when the user picks an option (a click or an arrow key). The radio widget
/// owns the visual; this only carries the choice into the resting tool.
///
/// Reflects the *resting* tool, not the effective one: a held `Ctrl` /
/// `Ctrl+Shift` chord is a transient [`EditToolState::held_override`] preview
/// ([`apply_tool_modifier_override`]) and deliberately does not move the radio
/// dot, exactly as the reference's radio stays on the committed tool.
///
/// **A freshly spawned group is not a pick.** The floater's content is built
/// lazily on its first open ([`DeferredFloaterContent`]), and Bevy's
/// [`Changed`] fires when a component is *added* as well as when it is written
/// — so without the `is_added` guard the newborn radio would push its own
/// initial index over whatever that same open just chose ([`EditTool::Create`],
/// for a window opened on nothing). The state is the source of truth at spawn
/// time; [`sync_radio_from_build_tool`] carries it the other way.
fn sync_build_tool_from_radio(
    radios: Query<Ref<RadioSelection>, (With<BuildToolRadio>, Changed<RadioSelection>)>,
    mut state: ResMut<EditToolState>,
) {
    for selection in &radios {
        if selection.is_added() {
            continue;
        }
        if let Some(&tool) = BUILD_TOOLS.get(selection.active)
            && state.tool != tool
        {
            state.tool = tool;
        }
    }
}

/// Mirror [`EditToolState::tool`] back onto the radio group if the resting tool
/// changes from somewhere other than the group (the open edge, a shortcut, a
/// test), keeping the dot in step. The radio widget's own reconcile then follows
/// the selection write. Guarded on a real difference, so the click path — which
/// already moved the selection — does not loop.
///
/// A **newly spawned** group is reconciled too, whether or not the state moved
/// this frame: the lazily-built content can be spawned a frame after the open
/// edge wrote the tool, and the resource's change tick would have gone stale by
/// then, leaving the dot on a tool the world is not in.
fn sync_radio_from_build_tool(
    state: Res<EditToolState>,
    mut radios: Query<&mut RadioSelection, With<BuildToolRadio>>,
) {
    let state_changed = state.is_changed();
    let index = state.tool.radio_index();
    for mut selection in &mut radios {
        if !(state_changed || selection.is_added()) {
            continue;
        }
        if selection.active != index {
            selection.active = index;
        }
    }
}

/// Keep the toggle rows' ticks in step with the state.
///
/// `Checked` is the whole of it: `.sk-checkbox:checked` draws the mark, so a
/// flag changed from anywhere — a keyboard shortcut, another panel — reaches the
/// box through the marker rather than through a glyph this system writes.
fn sync_toggle_ticks(
    state: Res<EditToolState>,
    mut commands: Commands,
    toggles: Query<(Entity, &BuildToggle, Has<Checked>)>,
) {
    if !state.is_changed() {
        return;
    }
    tick_toggles(&state, &mut commands, &toggles);
}

/// Tick each toggle row whose flag `state` has on, and clear the rest — the
/// body of [`sync_toggle_ticks`], which the gallery specimen runs for the state
/// a fresh window opens in.
fn tick_toggles(
    state: &EditToolState,
    commands: &mut Commands<'_, '_>,
    toggles: &Query<(Entity, &BuildToggle, Has<Checked>)>,
) {
    for (entity, toggle, ticked) in toggles {
        let on = toggle.get(state);
        if on && !ticked {
            commands.entity(entity).insert(Checked);
        } else if !on && ticked {
            commands.entity(entity).remove::<Checked>();
        }
    }
}

/// Show the active tab's page (and hide — focus-park — the rest).
fn sync_tab_pages(
    ui: Option<Res<BuildToolsUi>>,
    strips: Query<&TabStrip, Changed<TabStrip>>,
    mut panels: Query<&mut UiPanelShown>,
) {
    let Some(ui) = ui else {
        return;
    };
    let Ok(strip) = strips.get(ui.tab_strip) else {
        return;
    };
    for (index, page) in ui.tab_pages.iter().enumerate() {
        if let Ok(mut shown) = panels.get_mut(*page) {
            let want = index == strip.active;
            if shown.0 != want {
                shown.0 = want;
            }
        }
    }
}

/// Rewrite the selection-summary line: how many objects are selected and how
/// many prims that spans (the reference's `status_selectcount`), the primary's
/// name (from its `ObjectProperties` reply), and — in edit-linked-parts mode
/// with one part selected — that part's position in its linkset (the
/// reference's `link_number` read-out, approximate: the wire carries no true
/// link position, so we number by our stable member order). Closes with a
/// no-modify warning when the primary is not modifiable.
fn update_selection_summary(
    ui: Option<Res<BuildToolsUi>>,
    selection: Res<SelectionSet>,
    tool: Res<EditToolState>,
    objects: Res<ObjectState>,
    translator: Translator,
    mut texts: Query<&mut Text>,
) {
    let Some(ui) = ui else {
        return;
    };
    let Ok(mut text) = texts.get_mut(ui.summary_text) else {
        return;
    };
    let summary = (!selection.is_empty()).then(|| {
        let properties = selection
            .primary()
            .and_then(|primary| primary.properties.as_ref());
        SelectionSummary {
            count: selection.len(),
            // The prim count across the distinct linksets the selection
            // touches — "how many prims are in the selected linkset(s)".
            prims: selection_prim_count(&selection, &objects),
            // Edit-linked-parts, one part selected: that part's Second Life
            // link number (the reference's `link_number` read-out).
            link: if tool.edit_linked && selection.len() == 1 {
                selection
                    .primary()
                    .and_then(|primary| link_number(primary.scoped, &objects))
            } else {
                None
            },
            name: properties.map(|properties| properties.name.as_str()),
            no_modify: properties.is_some_and(|properties| {
                !properties.permissions.owner.contains(Permissions::MODIFY)
            }),
        }
    });
    let want = selection_summary_line(summary.as_ref(), &translator);
    if text.0 != want {
        text.0 = want;
    }
}

/// What the selection-summary line says about a non-empty selection.
#[derive(Debug, Clone, Copy)]
struct SelectionSummary<'a> {
    /// How many objects are selected.
    count: usize,
    /// How many prims the selected linksets hold (none said when zero).
    prims: usize,
    /// The one selected part's link number, in edit-linked-parts mode.
    link: Option<u32>,
    /// The primary's name, once its properties reply landed.
    name: Option<&'a str>,
    /// Whether the primary is known not to be modifiable.
    no_modify: bool,
}

/// The selection-summary line for `summary` (`None` for nothing selected):
/// the count, the prim count, the link number, the name and the no-modify
/// warning, each segment present only when it has something to say. Shared
/// by [`update_selection_summary`] and the gallery specimen.
fn selection_summary_line(
    summary: Option<&SelectionSummary<'_>>,
    translator: &Translator<'_>,
) -> String {
    let Some(summary) = summary else {
        return translator.get("build-selection-none");
    };
    let count = i64::try_from(summary.count).unwrap_or(i64::MAX);
    let mut line = translator.format(
        "build-selection-count",
        &TransArgs::new().int("count", count),
    );
    if summary.prims > 0 {
        let prims = i64::try_from(summary.prims).unwrap_or(i64::MAX);
        line.push_str(" — ");
        line.push_str(&translator.format(
            "build-selection-prims",
            &TransArgs::new().int("count", prims),
        ));
    }
    if let Some(number) = summary.link {
        line.push_str(" — ");
        line.push_str(&translator.format(
            "build-selection-link",
            &TransArgs::new().int("number", i64::from(number)),
        ));
    }
    if let Some(name) = summary.name.filter(|name| !name.is_empty()) {
        line.push_str(" — ");
        line.push_str(name);
    }
    if summary.no_modify {
        line.push_str(" — ");
        line.push_str(&translator.get("build-selection-no-modify"));
    }
    line
}

/// The total prim count across the distinct linksets the selection touches —
/// each selected object resolved to its linkset root, deduplicated, and its
/// prim count summed. This is "how many prims are in the selected linkset(s)"
/// for the build summary, robust to whether the selection holds whole-linkset
/// roots or individual linked parts.
fn selection_prim_count(selection: &SelectionSet, objects: &ObjectState) -> usize {
    let mut roots: Vec<sl_client_bevy::ScopedObjectId> = Vec::new();
    for node in selection.iter() {
        if let Some(root) = objects.linkset_root_of(&node.scoped)
            && !roots.contains(&root)
        {
            roots.push(root);
        }
    }
    roots
        .iter()
        .map(|root| objects.linkset_prim_count(root))
        .sum()
}

/// The Second Life **link number** of the prim `scoped`, or `None` if untracked
/// — matching the reference's `link_number` read-out: an unlinked (childless)
/// prim is **0**, a linkset **root** is **1**, and each child follows in the
/// stable member order (**2**, 3, …). The child numbering is approximate — the
/// wire carries no true link position, so it follows our local-id member order
/// ([`ObjectState::linkset_members`]), the same caveat the reference notes.
fn link_number(scoped: sl_client_bevy::ScopedObjectId, objects: &ObjectState) -> Option<u32> {
    let root = objects.linkset_root_of(&scoped)?;
    let members = objects.linkset_members(&root);
    // A childless / unlinked solo prim is link 0.
    if members.len() <= 1 {
        return Some(0);
    }
    let index = members.iter().position(|member| *member == scoped)?;
    // Root (index 0) → link 1; first child (index 1) → link 2; …
    u32::try_from(index.saturating_add(1)).ok()
}

/// Format a metre / degree value the way the fields display it.
fn format_metres(value: f32) -> String {
    format!("{value:.3}")
}

/// Normalize an angle in degrees into `[0, 360)` for display, the reference
/// build floater's convention.
fn display_degrees(value: f32) -> f32 {
    let wrapped = value.rem_euclid(360.0);
    if wrapped.is_finite() { wrapped } else { 0.0 }
}

/// The primary selection's current row values, in display order X / Y / Z.
fn group_values(motion: &ObjectSlMotion, group: FieldGroup) -> [f32; 3] {
    match group {
        FieldGroup::Position => [motion.position.x, motion.position.y, motion.position.z],
        FieldGroup::Rotation => {
            let euler = rotation_to_euler_deg(&motion.rotation);
            [
                display_degrees(euler[0]),
                display_degrees(euler[1]),
                display_degrees(euler[2]),
            ]
        }
        FieldGroup::Size => [motion.scale.x, motion.scale.y, motion.scale.z],
    }
}

/// What a transform field shows for `motion` (the primary's, or `None` for
/// nothing selected): its row's value on its axis, formatted as the fields
/// display it.
fn transform_field_text(motion: Option<&ObjectSlMotion>, marker: &BuildNumericField) -> String {
    motion.map_or_else(String::new, |motion| {
        let values = group_values(motion, marker.group);
        format_metres(*values.get(marker.axis).unwrap_or(&0.0))
    })
}

/// The transform-field widgets the sync rewrites, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): which field each entity is,
/// its editor, the row labels greyed alongside, the focus a rewrite must leave
/// alone, and the contexts a programmatic rewrite relays through.
#[derive(bevy::ecs::system::SystemParam)]
struct NumericFieldWidgets<'w, 's> {
    /// Which group / axis each field entity is.
    markers: Query<'w, 's, &'static BuildNumericField>,
    /// The field editors.
    editors: Query<'w, 's, &'static mut EditableText>,
    /// The row labels, greyed with their group.
    labels: Query<'w, 's, (&'static BuildTransformLabel, &'static mut ClassList)>,
    /// The focused field, which is not overwritten while it is typed into.
    focus: Res<'w, InputFocus>,
    /// What the panel last left in each field, which is how a field that is
    /// being typed into is told from one that merely has the focus.
    synced: Query<'w, 's, &'static mut FieldSynced>,
    /// The font context a programmatic [`EditableText`] rewrite relays through.
    font_cx: ResMut<'w, FontCx>,
    /// The layout context the same rewrite relays through.
    layout_cx: ResMut<'w, LayoutCx>,
}

/// What a transform edit is resolved against, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct TransformSource<'w, 's> {
    /// The selection whose primary the fields show.
    selection: Res<'w, SelectionSet>,
    /// Object permissions, which gate each row.
    objects: Res<'w, ObjectState>,
    /// The live Second Life motion the fields display.
    motions: Query<'w, 's, &'static ObjectSlMotion>,
}

/// Keep the nine transform fields (and the grid-unit field) displaying the
/// live values — skipping a field the user is typing into, so typing is never
/// clobbered mid-edit.
///
/// Having the focus is not being typed into. `Enter` commits a field and
/// leaves the focus in it, and what the grid then makes of the edit — a size
/// kept within its limits, a move it refuses — has to show there: a field
/// that kept reading the kilometre that was typed, over a prim the grid made
/// 64 m, was the gap `gridspec-object-edit` found. So a focused field is left
/// alone only while its text is not what the panel last left in it
/// ([`FieldSynced`]).
fn sync_numeric_fields(
    ui: Option<Res<BuildToolsUi>>,
    state: Res<EditToolState>,
    source: TransformSource,
    mut widgets: NumericFieldWidgets,
    mut last_enabled: Local<Option<(bool, bool)>>,
    mut commands: Commands,
) {
    let Some(ui) = ui else {
        return;
    };
    if !state.active {
        return;
    }
    let primary_motion = source
        .selection
        .primary()
        .and_then(|node| source.motions.get(node.entity).ok());
    // Gate each transform row by permission: nothing selected greys them all;
    // a no-move object greys position / rotation; a no-modify object greys size
    // (the reference disables the spinners you cannot use). Values still show —
    // only interaction is disabled. Applied only on a transition, so a stable
    // state does not churn archetypes every frame.
    let primary = source.selection.primary();
    let move_enabled =
        primary.is_some_and(|node| EditPerm::Move.granted(&source.objects, &node.scoped));
    let modify_enabled =
        primary.is_some_and(|node| EditPerm::Modify.granted(&source.objects, &node.scoped));
    let enabled_for = |group: FieldGroup| match group {
        FieldGroup::Position | FieldGroup::Rotation => move_enabled,
        FieldGroup::Size => modify_enabled,
    };
    if *last_enabled != Some((move_enabled, modify_enabled)) {
        *last_enabled = Some((move_enabled, modify_enabled));
        for field in ui.fields {
            let enabled = widgets
                .markers
                .get(field)
                .is_ok_and(|marker| enabled_for(marker.group));
            if enabled {
                commands
                    .entity(field)
                    .remove::<bevy::ui::InteractionDisabled>()
                    .insert(Pickable::default());
            } else {
                commands
                    .entity(field)
                    .insert((bevy::ui::InteractionDisabled, Pickable::IGNORE));
            }
        }
        for (label, mut class_list) in &mut widgets.labels {
            set_disabled_class(&mut class_list, !enabled_for(label.0));
        }
    }
    for field in ui.fields {
        let Ok(marker) = widgets.markers.get(field) else {
            continue;
        };
        let want = transform_field_text(primary_motion, marker);
        show_in_field(&mut widgets, field, &want);
    }
    // The grid-unit field mirrors the state (it can be changed by a future
    // grid-options floater too).
    let want = format_metres(state.grid_unit);
    show_in_field(&mut widgets, ui.grid_field, &want);
}

/// Make `field` read `want`, unless the user is typing into it: it has the
/// focus and no longer reads what the panel last left in it.
fn show_in_field(widgets: &mut NumericFieldWidgets, field: Entity, want: &str) {
    let Ok(mut editor) = widgets.editors.get_mut(field) else {
        return;
    };
    let shown = editor.value().to_string();
    let typing = widgets.focus.get() == Some(field)
        && widgets
            .synced
            .get(field)
            .is_ok_and(|synced| synced.0 != shown);
    if typing {
        return;
    }
    if shown != want {
        set_editor_text(
            &mut editor,
            want,
            &mut widgets.font_cx,
            &mut widgets.layout_cx,
        );
    }
    if let Ok(mut synced) = widgets.synced.get_mut(field)
        && synced.0 != want
    {
        want.clone_into(&mut synced.0);
    }
}

/// What a committed transform edit writes: the selection it applies to, the two
/// mirrors it moves at once, and the two outgoing writers. Bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct TransformCommit<'w, 's> {
    /// The selection whose primary is moved.
    selection: Res<'w, SelectionSet>,
    /// Object permissions, which gate the commit.
    objects: Res<'w, ObjectState>,
    /// The Second Life motion state the edit rewrites.
    motions: Query<'w, 's, (&'static mut ObjectSlMotion, &'static SceneObject)>,
    /// The Bevy transforms it rewrites alongside.
    transforms: crate::gizmos::EditTransformQuery<'w, 's>,
    /// Where the `MultipleObjectUpdate` goes.
    commands: MessageWriter<'w, SlCommand>,
    /// Where the permission notice goes.
    notices: MessageWriter<'w, crate::intents::LocalChatNotice>,
    /// Where an avatar's edit goes in place of the wire
    /// ([`crate::edit_avatar`]).
    avatar_edits: MessageWriter<'w, crate::edit_avatar::AvatarPoseEdited>,
}

/// Commit numeric edits: on `Enter` in a focused transform field, when focus
/// leaves one with something typed into it since the panel last wrote it, or
/// when its spinner arrows step it ([`FieldCommits`]), parse its row and send the corresponding `MultipleObjectUpdate` for the
/// primary selection — the exact command the gizmos send. The grid-unit field commits
/// into [`EditToolState`] instead.
fn commit_numeric_fields(
    ui: Option<Res<BuildToolsUi>>,
    mut state: ResMut<EditToolState>,
    mut commits: FieldCommits,
    mut fields: NumericFieldWidgets,
    mut commit_to: TransformCommit,
) {
    let Some(ui) = ui else {
        return;
    };
    let is_field = |entity: Entity| ui.fields.contains(&entity) || entity == ui.grid_field;
    for commit in commits.take(is_field) {
        let Ok(editor) = fields.editors.get(commit.field) else {
            continue;
        };
        let text = commit.text(editor);
        // A field that still reads what the panel last left in it has had
        // nothing typed into it, and there is nothing to commit: a blur is
        // not an edit. Sending the row all the same would be an edit to the
        // grid, which keeps one step of undo for it — so that the Ctrl+Z
        // after clicking out of a field stepped back out of nothing.
        let Ok(mut synced) = fields.synced.get_mut(commit.field) else {
            continue;
        };
        if !commit.is_explicit() && synced.0 == text {
            continue;
        }
        // What was typed is taken: from here the field follows the object
        // again, focused or not, until it is typed into once more.
        synced.0.clone_from(&text);
        if commit.field == ui.grid_field {
            if let Some(value) = parse_field(&text) {
                state.grid_unit = value.clamp(0.01, 10.0);
            }
            continue;
        }
        commit_transform_row(&ui, &state, &fields, &mut commit_to, commit.field, &text);
    }
}

/// Commit the transform row `field` belongs to, its own axis read from
/// `text` (what was typed, or what a step left) and its siblings from their
/// fields — the body of [`commit_numeric_fields`] for one transform field.
fn commit_transform_row(
    ui: &BuildToolsUi,
    state: &EditToolState,
    fields: &NumericFieldWidgets,
    commit_to: &mut TransformCommit,
    field: Entity,
    text: &str,
) {
    let Ok(marker) = fields.markers.get(field) else {
        return;
    };
    let Some(primary) = commit_to.selection.primary() else {
        return;
    };
    // Permission gate (mirrors the gizmo drags): a size edit needs **modify**;
    // a position / rotation edit needs **move** (modify, or "anyone can move").
    // A denied commit changes nothing and posts a local-chat notice; the field
    // re-syncs to the unchanged value next frame.
    let needed = match marker.group {
        FieldGroup::Position | FieldGroup::Rotation => EditPerm::Move,
        FieldGroup::Size => EditPerm::Modify,
    };
    if !needed.granted(&commit_to.objects, &primary.scoped) {
        let name = primary
            .properties
            .as_ref()
            .map_or_else(String::new, |properties| properties.name.clone());
        commit_to
            .notices
            .write(LocalChatNotice::new(perm_notice(needed, &name)));
        return;
    }
    // Parse the whole row (all three axes) so a single-axis edit keeps its
    // siblings' displayed values.
    let mut values = [0.0_f32; 3];
    for axis in 0_usize..3_usize {
        let Some(entity) = ui.fields.iter().copied().find(|entity| {
            fields
                .markers
                .get(*entity)
                .is_ok_and(|m| m.group == marker.group && m.axis == axis)
        }) else {
            return;
        };
        let parsed = if entity == field {
            parse_field(text)
        } else {
            let Ok(editor) = fields.editors.get(entity) else {
                return;
            };
            parse_field(&editor.value().to_string())
        };
        let Some(value) = parsed else {
            return;
        };
        if let Some(slot) = values.get_mut(axis) {
            *slot = value;
        }
    }

    let [x, y, z] = values;
    let transform = match marker.group {
        FieldGroup::Position => ObjectTransform {
            position: Some(Vector { x, y, z }),
            group: !state.edit_linked,
            ..Default::default()
        },
        FieldGroup::Rotation => ObjectTransform {
            rotation: Some(euler_deg_to_rotation(values)),
            group: !state.edit_linked,
            ..Default::default()
        },
        FieldGroup::Size => ObjectTransform {
            scale: Some(Vector {
                x: clamp_scale(x),
                y: clamp_scale(y),
                z: clamp_scale(z),
            }),
            group: !state.edit_linked,
            ..Default::default()
        },
    };
    // A selected avatar (`AllowSelectAvatar`) is moved and turned in this
    // viewer only, and has no size to edit: the reference's scale manipulator
    // and size fields leave avatars alone, and no grid moves an avatar for an
    // object update.
    let avatar = commit_to
        .motions
        .get(primary.entity)
        .is_ok_and(|(_motion, scene)| scene.category == ObjectCategory::Avatar);
    if avatar && marker.group == FieldGroup::Size {
        return;
    }
    // Local echo, so the scene (and the gizmo) follows immediately; the
    // simulator's own update confirms it.
    if let Ok((mut motion, scene)) = commit_to.motions.get_mut(primary.entity) {
        match marker.group {
            FieldGroup::Position => {
                motion.position = Vector { x, y, z };
            }
            FieldGroup::Rotation => motion.rotation = euler_deg_to_rotation(values),
            FieldGroup::Size => {
                motion.scale = Vector {
                    x: clamp_scale(x),
                    y: clamp_scale(y),
                    z: clamp_scale(z),
                };
            }
        }
        crate::gizmos::write_back_motion(
            &motion,
            scene,
            primary.entity,
            commit_to.objects.geometry_of(&primary.scoped),
            &mut commit_to.transforms,
        );
        if avatar {
            commit_to
                .avatar_edits
                .write(crate::edit_avatar::AvatarPoseEdited {
                    scoped: primary.scoped,
                    position: (marker.group == FieldGroup::Position)
                        .then(|| motion.position.clone()),
                    rotation: (marker.group == FieldGroup::Rotation)
                        .then(|| motion.rotation.clone()),
                });
        }
    }
    if avatar {
        debug!(
            "build-tools: numeric {:?} edit of the avatar {:?}, held locally",
            marker.group, primary.scoped
        );
        return;
    }
    debug!(
        "build-tools: numeric {:?} commit on {:?}",
        marker.group, primary.scoped
    );
    commit_to.commands.write(SlCommand(Command::UpdateObject {
        local_id: primary.scoped,
        transform,
    }));
}

// ---------------------------------------------------------------------------
// Gallery specimen
// ---------------------------------------------------------------------------

/// The Build Tools window's gallery / `ui_test` specimen: the whole window as
/// the viewer composes it, with a sample prim selected under the Move tool.
///
/// The content is the live `spawn_build_tools_content` at the cell's font
/// size, and the tab pages are filled by the same builders the per-aspect
/// modules run once the live window publishes its pages — the General /
/// Object / Features editors ([`crate::edit_params`]), the Texture tab with its
/// material channels ([`crate::edit_texture`], [`crate::edit_material`]) and
/// the Content tab ([`crate::edit_contents`]). The Create and Land panels are
/// built too, hidden, as the Move tool leaves them.
///
/// The sample prim — a modifiable wooden box the agent owns, with a small
/// listing — is drawn through each module's own drawing half of its sync: the
/// selection summary, the nine transform fields and the toggle ticks here, the
/// parameter snapshot, the representative face and the contents rows there.
///
/// It publishes none of the live window's resources, so the live systems
/// leave it alone.
pub fn spawn_build_tools_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: crate::ui_element::ElementCx,
) -> Entity {
    let parts = spawn_build_tools_content(commands, parent, cx.font_size, EditTool::Move);
    crate::edit_params::spawn_param_tabs_into(commands, &parts.pages, cx.font_size);
    let texture =
        crate::edit_texture::spawn_texture_tab_into(commands, parts.pages.texture, cx.font_size);
    let contents = crate::edit_contents::spawn_contents_tab_into(
        commands,
        parts.pages.content,
        cx.font_size,
        cx.font_size,
    );

    let sample = BuildToolsSample {
        summary_text: parts.summary_text,
        fields: parts.fields,
        name: cx.text("Sample Box"),
        motion: ObjectSlMotion {
            position: Vector {
                x: 128.0,
                y: 64.5,
                z: 23.125,
            },
            rotation: euler_deg_to_rotation([0.0, 0.0, 45.0]),
            scale: Vector {
                x: 0.5,
                y: 0.5,
                z: 0.5,
            },
            is_root: true,
            attachment: false,
        },
    };
    commands.queue(move |world: &mut World| {
        if let Err(error) = world.run_system_cached_with(show_build_tools_specimen, sample) {
            warn!("build tools specimen: the sample selection was not drawn: {error}");
        }
    });
    crate::edit_params::fill_param_tabs_specimen(commands, cx);
    crate::edit_texture::fill_texture_tab_specimen(commands, texture);
    crate::edit_contents::fill_contents_tab_specimen(commands, contents, cx, cx.font_size);
    parent
}

/// What the specimen's one-shot draws into the window's own rows: the
/// summary line and transform fields it writes, and the sample prim.
#[derive(Debug)]
struct BuildToolsSample {
    /// The selection-summary text.
    summary_text: Entity,
    /// The nine transform fields.
    fields: [Entity; 9],
    /// The sample prim's name.
    name: String,
    /// The sample prim's Second Life transform.
    motion: ObjectSlMotion,
}

/// The specimen's one-shot: the summary line for one selected, modifiable
/// prim, its transform in the nine fields, and the toggle ticks of a fresh
/// window — what [`update_selection_summary`], [`sync_numeric_fields`] and
/// [`sync_toggle_ticks`] draw for a live selection.
fn show_build_tools_specimen(
    In(sample): In<BuildToolsSample>,
    translator: Translator,
    mut widgets: NumericFieldWidgets,
    mut texts: Query<&mut Text>,
    toggles: Query<(Entity, &BuildToggle, Has<Checked>)>,
    mut commands: Commands,
) {
    let summary = SelectionSummary {
        count: 1,
        prims: 1,
        link: None,
        name: Some(&sample.name),
        no_modify: false,
    };
    if let Ok(mut text) = texts.get_mut(sample.summary_text) {
        text.0 = selection_summary_line(Some(&summary), &translator);
    }
    for field in sample.fields {
        let Ok(marker) = widgets.markers.get(field) else {
            continue;
        };
        let want = transform_field_text(Some(&sample.motion), marker);
        if let Ok(mut editor) = widgets.editors.get_mut(field) {
            set_editor_text(
                &mut editor,
                &want,
                &mut widgets.font_cx,
                &mut widgets.layout_cx,
            );
        }
    }
    tick_toggles(&EditToolState::default(), &mut commands, &toggles);
}

/// Run condition: true while the build tool is **inactive** — the gate that
/// hands the left click back to the touch pick
/// ([`sl_viewer_world_view::hud_pick::pick_and_touch`]) outside edit mode.
#[must_use]
pub fn edit_tool_inactive(state: Res<EditToolState>) -> bool {
    !state.active
}

/// How many frames the build systems keep running after the tool deactivates.
/// The gated systems already reach a steady state in one reconcile, but the
/// teardown reconcilers (selection clear + wire deselect, highlight / gizmo
/// despawn, texture-preview revert) depend on `mirror_floater_into_state` having
/// cleared the selection *earlier the same frame*; those systems live in other
/// plugins with no cross-plugin ordering guarantee, so a couple of extra frames
/// let the edge propagate regardless of the order Bevy happened to pick. Three
/// is comfortably below anything observable.
const EDIT_TOOL_SETTLE_FRAMES: u8 = 3;

/// The settling countdown behind [`edit_tool_active_or_settling`], split out as
/// a pure helper so it can be unit-tested without a Bevy world: `true` while
/// `active` (which reloads the counter), then for [`EDIT_TOOL_SETTLE_FRAMES`]
/// further calls, then `false` until the next active call.
const fn settle_tick(active: bool, settle: &mut u8) -> bool {
    if active {
        *settle = EDIT_TOOL_SETTLE_FRAMES;
        true
    } else if *settle > 0 {
        *settle = settle.saturating_sub(1);
        true
    } else {
        false
    }
}

/// Run condition: true while the build tool is **active**, and for a short
/// settling window after it deactivates. This is the gate for the whole
/// build-tool system set — the floater sync / commit systems, the selection /
/// gizmo / create / texture systems — so they are only scheduled while building
/// instead of running (and bailing on `!active`) every frame. The settling
/// window keeps the teardown reconcilers scheduled just long enough to tear
/// their state down on the active→inactive edge; see [`EDIT_TOOL_SETTLE_FRAMES`].
pub(crate) fn edit_tool_active_or_settling(
    state: Res<EditToolState>,
    mut settle: Local<u8>,
) -> bool {
    settle_tick(state.active, &mut settle)
}

/// Parse one numeric field's committed value.
fn parse_field(text: &str) -> Option<f32> {
    match TextInputKind::Float.parse(text.trim()) {
        Some(crate::ui_text_input::TextInputValue::Float(value)) => {
            #[expect(
                clippy::as_conversions,
                clippy::cast_possible_truncation,
                reason = "f64 → f32 narrowing at the field boundary; std has no lossless \
                          From/TryFrom for it, and the value is a bounded metre / degree entry"
            )]
            let value = value as f32;
            value.is_finite().then_some(value)
        }
        _other => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        BuildToggle, EDIT_TOOL_SETTLE_FRAMES, EditTool, EditToolState, GridFrame, display_degrees,
        group_values, settle_tick,
    };
    use crate::objects::ObjectSlMotion;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::Vector;

    /// The build-system gate runs while active, then for exactly
    /// [`EDIT_TOOL_SETTLE_FRAMES`] frames after deactivation (so the teardown
    /// reconcilers get their edge), then stops — and reactivation reloads the
    /// window.
    #[test]
    fn settle_window_runs_after_deactivation() {
        let mut settle = 0_u8;
        // Never activated yet: inactive is inactive.
        assert!(!settle_tick(false, &mut settle));
        // Active frames run and keep the counter loaded.
        assert!(settle_tick(true, &mut settle));
        assert!(settle_tick(true, &mut settle));
        // Deactivate: runs for the settling window, then stops.
        for _frame in 0..EDIT_TOOL_SETTLE_FRAMES {
            assert!(settle_tick(false, &mut settle));
        }
        assert!(!settle_tick(false, &mut settle));
        assert!(!settle_tick(false, &mut settle));
        // Reactivating reloads the full window again.
        assert!(settle_tick(true, &mut settle));
        for _frame in 0..EDIT_TOOL_SETTLE_FRAMES {
            assert!(settle_tick(false, &mut settle));
        }
        assert!(!settle_tick(false, &mut settle));
    }

    /// The defaults are the reference's: move tool, snap on, half-metre grid,
    /// world frame, whole-linkset selection.
    #[test]
    fn reference_defaults() {
        let state = EditToolState::default();
        assert!(!state.active);
        assert_eq!(state.tool, EditTool::Move);
        assert!(state.snap);
        assert!(!state.edit_linked);
        assert!(!state.stretch_both);
        assert_eq!(state.frame, GridFrame::World);
        assert!((state.grid_unit - 0.5).abs() < 1.0e-6);
    }

    /// Each toggle flips its own flag, and the frame toggle round-trips
    /// world ↔ local.
    #[test]
    fn toggles_flip_their_flags() {
        let mut state = EditToolState::default();
        BuildToggle::Snap.flip(&mut state);
        assert!(!state.snap);
        BuildToggle::EditLinked.flip(&mut state);
        assert!(state.edit_linked);
        BuildToggle::StretchBoth.flip(&mut state);
        assert!(state.stretch_both);
        BuildToggle::LocalFrame.flip(&mut state);
        assert_eq!(state.frame, GridFrame::Local);
        assert!(BuildToggle::LocalFrame.get(&state));
        BuildToggle::LocalFrame.flip(&mut state);
        assert_eq!(state.frame, GridFrame::World);
    }

    /// The held-modifier chords override the resting tool while held —
    /// `Ctrl+Shift` (stretch) beats `Ctrl` (rotate) — and release restores
    /// the floater's choice.
    #[test]
    fn modifier_override_precedence() {
        let mut state = EditToolState::default();
        assert_eq!(state.effective_tool(), EditTool::Move);
        state.held_override = Some(EditTool::Rotate);
        assert_eq!(state.effective_tool(), EditTool::Rotate);
        state.held_override = Some(EditTool::Stretch);
        assert_eq!(state.effective_tool(), EditTool::Stretch);
        state.held_override = None;
        assert_eq!(state.effective_tool(), EditTool::Move);
        // The resting tool shows through once released, whatever it was.
        state.tool = EditTool::Rotate;
        assert_eq!(state.effective_tool(), EditTool::Rotate);
    }

    /// The reference-object grid frame is part of the model from the start
    /// (the grid-options task makes it settable); it is its own distinct
    /// frame.
    #[test]
    fn reference_frame_is_modelled() {
        assert!(GridFrame::Reference != GridFrame::World);
        assert!(GridFrame::Reference != GridFrame::Local);
    }

    /// Angles display normalized to `[0, 360)`.
    #[test]
    fn degrees_display_normalized() {
        assert!((display_degrees(-90.0) - 270.0).abs() < 1.0e-4);
        assert!((display_degrees(370.0) - 10.0).abs() < 1.0e-4);
        assert!(display_degrees(0.0).abs() < 1.0e-6);
    }

    /// The row values come off the mirrored Second Life motion, rotations as
    /// display-normalized Euler degrees.
    #[test]
    fn group_values_read_the_motion() {
        let motion = ObjectSlMotion {
            position: Vector {
                x: 1.0,
                y: 2.0,
                z: 3.0,
            },
            rotation: crate::edit_math::euler_deg_to_rotation([0.0, 0.0, -90.0]),
            scale: Vector {
                x: 0.5,
                y: 1.5,
                z: 2.5,
            },
            is_root: true,
            attachment: false,
        };
        let close = |got: [f32; 3], want: [f32; 3]| {
            got.into_iter()
                .zip(want)
                .all(|(a, b)| (a - b).abs() < 1.0e-6)
        };
        assert!(close(
            group_values(&motion, super::FieldGroup::Position),
            [1.0, 2.0, 3.0]
        ));
        assert!(close(
            group_values(&motion, super::FieldGroup::Size),
            [0.5, 1.5, 2.5]
        ));
        let [roll, pitch, yaw] = group_values(&motion, super::FieldGroup::Rotation);
        assert!(roll.abs() < 1.0e-3);
        assert!(pitch.abs() < 1.0e-3);
        assert!((yaw - 270.0).abs() < 1.0e-2);
    }
}
