//! The **Preferences floater shell** (`viewer-preferences-floater`): the tabbed
//! settings window and the wiring that connects its controls to the persistent
//! typed settings store ([`crate::settings`]) — the root of the preferences
//! cluster the per-tab tasks plug into.
//!
//! # What the shell owns
//!
//! - **The window**: a resizable floater hosting a search box, a **leading**
//!   ([`TabPlacement::InlineStart`], so it mirrors under RTL) tab strip, one
//!   panel per registered tab, and an OK / Cancel footer.
//! - **The tab registry** (`PREF_TABS`): a static list in the pattern of
//!   `crate::menu_bar`'s menus and [`crate::ui_element`]'s `ELEMENTS` — a
//!   sibling tab task appends one `PreferencesTabDef` and provides its build
//!   `fn`; the shell lays the tab out, fills it on first open, and gives its
//!   controls snapshot / revert, search and the account guard for free.
//! - **Commit semantics**, faithful to the reference viewer: controls edit the
//!   store **live** (through [`crate::settings_binding`]), the shell snapshots
//!   every bound setting's override state when the window opens, **Cancel and
//!   closing the window revert** to that snapshot, and **OK** re-snapshots
//!   (so the close-revert becomes a no-op), saves both scopes to disk and
//!   closes. A tab whose settings need a non-live side effect on OK listens for
//!   `PreferencesApplied`.
//! - **The search / filter box**: typing filters every tab's labelled rows
//!   (`spawn_pref_checkbox` / `spawn_pref_slider` tag them), hides the
//!   misses, highlights
//!   the hits, dims the tabs left empty and jumps to the first tab that still
//!   has a match. Matching is against the **resolved translated** label text,
//!   so it works in any locale.
//! - **The account guard**: a control bound to a per-avatar
//!   ([`Scope::Account`]) setting is disabled until the account scope has
//!   loaded at login, since before that an edit could not be persisted.
//! - **Restart-scoped rows**: a row whose setting is only read at start-up is
//!   marked with `require_restart` rather than saying so in its label. It gets
//!   the one shared "takes effect after a restart" note (which the filter
//!   matches too), and OK raises the row's catalogue notice
//!   (`ChangeProxySettings`, `CacheWillBeMoved` or the generic
//!   `ChangeDeferredDebugSetting`) when it commits a change to that setting.
//!
//! Deliberate deviation from the reference: a tab left empty by the filter is
//! **dimmed**, not hidden — hiding strip buttons would shift the tab indices
//! under the selection state. The floater always opens on the first tab (no
//! remembered last tab); within a session the strip keeps its selection across
//! close / reopen because content is built once and only hidden.
//!
//! Reference (Firestorm, read-only): `llfloaterpreference.{h,cpp}`,
//! `floater_preferences.xml`, `llpanelpreference` (the generic
//! `saveSettings` / `cancel` snapshot), `fssearchablecontrol.h` (the filter).

use std::collections::{HashMap, HashSet};

use crate::skin_palette::SkinPalette;
use bevy::input_focus::tab_navigation::TabIndex;
use bevy::prelude::*;
use bevy::text::EditableText;
use bevy::ui::InteractionDisabled;
use bevy::ui_widgets::{Activate, Button, SliderRange, SliderStep};
use bevy_flair::style::components::ClassList;
use sl_settings::{Scope, SettingValue, SettingsStore};
use sl_viewer_settings::env_pins::{EnvPinnedSettings, PinKind, log_active_env_knobs};

use crate::floater::{
    DeferredFloaterContent, Floater, FloaterCaps, FloaterCommand, FloaterHandle, FloaterOp,
    FloaterSpec, show_floater, spawn_floater,
};
use crate::i18n::Translated;
use crate::notifications::{OkOnly, ShowNotification, TemplateRef};
use crate::settings::ViewerSettings;
use crate::settings_binding::{ComboBindingValues, SettingBinding, bound_checkbox, bound_slider};
use crate::skin::BUTTON_CLASS;
use crate::skin::{
    MATCH_CLASS, NO_MATCH_CLASS, NOTE_TEXT_CLASS, TEXT_CLASS, set_state_class, set_state_class_on,
    text_meaning, text_role,
};
use crate::ui::{UiPanelShown, UiRoot, UiScaffoldSystems, column, row};
use crate::ui_checkbox::{CheckboxSpec, spawn_checkbox};
use crate::ui_color_picker::spawn_color_swatch;
use crate::ui_combo::{ComboSpec, spawn_combo};
use crate::ui_element::ElementCx;
use crate::ui_font::UiFont;
use crate::ui_search::{SearchFieldSpec, spawn_search_field};
use crate::ui_slider::{SliderFormat, SliderLabels, SliderStyle, spawn_slider};
use crate::ui_spinner::{SpinStep, SpinnerSpec, spawn_spinner};
use crate::ui_tab::{
    DEFAULT_ELLIPSIS, TabButton, TabPanel, TabPlacement, TabSpec, TabStrip, fill_tab_container,
    spawn_tab_container,
};
use crate::ui_text_input::{TextInputKind, TextInputSpec, spawn_text_input};
use sl_viewer_ui_core::semantic::LabelledBy;

/// The floater's stable id (geometry persistence, menu toggle, tests).
pub const PREFERENCES_FLOATER_ID: &str = "preferences";

/// The shell's body font size, in logical pixels.
pub const FONT: f32 = 13.0;

/// A section heading's font size, a step up from the rows it heads.
const SECTION_FONT: f32 = 14.0;

/// A row label's resting colour (the shared panel label tone).
pub const LABEL_COLOR: Color = SkinPalette::FALLBACK.text_primary;

/// A section label — the heading role.
const SECTION_COLOR: Color = SkinPalette::FALLBACK.text_heading;

/// A note's colour — the warm accent a filter hit uses, because a note is shown
/// exactly when something wants the reader's eye.
const NOTE_COLOR: Color = Color::srgb(0.98, 0.82, 0.40);

/// A note's maximum width, in logical pixels: prose wraps rather than stretching
/// the tab's content column to the width of a sentence.
const NOTE_MAX_WIDTH: f32 = 420.0;

/// The Fluent key of the notice on a row whose setting an environment knob
/// holds for the whole session (the control is disabled beside it).
const ENV_PIN_LIVE_KEY: &str = "preferences-env-pin-live";

/// The Fluent key of the notice on a row whose setting an environment knob only
/// **seeded** at start-up (the control still works).
const ENV_PIN_SEED_KEY: &str = "preferences-env-pin-seed";

/// A control's border tone (the settings-binding demo's, kept for continuity).
pub const CONTROL_BORDER: Color = Color::srgb(0.40, 0.50, 0.62);

/// A slider track's fill.
const TRACK_FILL: Color = Color::srgb(0.16, 0.19, 0.25);

/// A slider thumb's fill.
const THUMB_FILL: Color = Color::srgb(0.62, 0.72, 0.86);

/// A footer button's background.
const BUTTON_BACKGROUND: Color = Color::srgb(0.16, 0.19, 0.25);

/// How this panel's sliders are drawn, their readouts at `font_size`.
const fn slider_style(font_size: f32) -> SliderStyle {
    SliderStyle {
        track_width: 180.0,
        track_height: 16.0,
        border: 2.0,
        border_color: CONTROL_BORDER,
        track_fill: TRACK_FILL,
        thumb_width: 14.0,
        thumb_fill: THUMB_FILL,
        font_size,
    }
}

/// The section heading size that goes with body text at `font_size`: the step
/// [`SECTION_FONT`] is above [`FONT`], kept at every size.
fn section_font(font_size: f32) -> f32 {
    font_size + (SECTION_FONT - FONT)
}

/// The leading tab strip's fixed width, in logical pixels — near the
/// reference's 114 px tab column, with room for the divider. Resizable by its
/// divider and persisted per user by [`crate::floater_persist`].
const STRIP_WIDTH: f32 = 140.0;

/// The gap between a row's control and its label, in logical pixels.
const ROW_GAP: f32 = 8.0;

// ---------------------------------------------------------------------------
// The tab registry.
// ---------------------------------------------------------------------------

/// One tab of the preferences floater.
///
/// A sibling tab task appends an entry to `PREF_TABS` and provides the two
/// pieces in its own module; the shell does the rest (layout, deferred build,
/// snapshot / revert, search, the account guard).
pub(crate) struct PreferencesTabDef {
    /// A stable id, naming the tab in node [`Name`]s and tests.
    pub(crate) id: &'static str,
    /// The Fluent key of the tab's strip label.
    pub(crate) label_key: &'static str,
    /// Build this tab's content into its (empty) panel entity. A plain `fn` so
    /// the registry stays a `const` (the `ELEMENTS` rationale); a tab needing
    /// runtime data at build time spawns placeholders and populates from its
    /// own module's systems.
    pub(crate) build: fn(&mut Commands, Entity, f32),
}

/// The registered preference tabs, in strip order.
pub(crate) const PREF_TABS: &[PreferencesTabDef] = &[
    PreferencesTabDef {
        id: "general",
        label_key: "preferences-tab-general",
        build: crate::preferences_general::build_general_tab,
    },
    PreferencesTabDef {
        id: crate::preferences_graphics::TAB_ID,
        label_key: "preferences-tab-graphics",
        build: crate::preferences_graphics::build_graphics_tab,
    },
    PreferencesTabDef {
        id: crate::preferences_audio::TAB_ID,
        label_key: "preferences-tab-audio",
        build: crate::preferences_audio::build_audio_tab,
    },
    PreferencesTabDef {
        id: crate::preferences_chat::TAB_ID,
        label_key: "preferences-tab-chat",
        build: crate::preferences_chat::build_chat_tab,
    },
    PreferencesTabDef {
        id: crate::preferences_camera_move::TAB_ID,
        label_key: "preferences-tab-camera-move",
        build: crate::preferences_camera_move::build_camera_move_tab,
    },
    PreferencesTabDef {
        id: crate::preferences_colors_skins::TAB_ID,
        label_key: "preferences-tab-colors-skins",
        build: crate::preferences_colors_skins::build_colors_skins_tab,
    },
    PreferencesTabDef {
        id: crate::preferences_network_cache::TAB_ID,
        label_key: "preferences-tab-network-cache",
        build: crate::preferences_network_cache::build_network_cache_tab,
    },
    PreferencesTabDef {
        id: "world-ui",
        label_key: "preferences-tab-world-ui",
        build: build_world_ui_tab,
    },
    PreferencesTabDef {
        id: "alerts",
        label_key: "preferences-tab-alerts",
        build: crate::preferences_alerts::build_alerts_tab,
    },
];

// ---------------------------------------------------------------------------
// State.
// ---------------------------------------------------------------------------

/// The retained entities of the built preferences floater, inserted by
/// [`build_preferences_content`] on first open (the `XUi` idiom — consumers
/// tolerate the pre-build `None`).
#[derive(Resource, Debug, Clone, Copy)]
pub(crate) struct PreferencesUi {
    /// The floater root (carries [`UiPanelShown`]).
    pub(crate) root: Entity,
    /// The tab strip; its [`TabStrip::active`] is the current tab.
    pub(crate) tab_strip: Entity,
    /// The filter field's [`EditableText`] entity.
    pub(crate) search_field: Entity,
}

/// The shell's open / close and snapshot state.
#[derive(Resource, Debug, Default)]
pub(crate) struct PreferencesState {
    /// Whether the floater was open last frame (edge detection).
    open: bool,
    /// Whether the account scope was already loaded when the snapshot was
    /// taken — if it loads *while* the floater is open, the snapshot's account
    /// entries are refreshed so a later Cancel cannot wipe the just-loaded
    /// per-avatar overrides.
    account_was_loaded: bool,
    /// Per bound `(scope, name)`: the override that scope held when the
    /// floater was opened (or when OK last re-snapshotted). `None` means no
    /// override existed, so the revert *resets* instead of setting.
    snapshot: HashMap<(Scope, String), Option<SettingValue>>,
    /// The lowercased active filter term; empty = no filter.
    filter: String,
}

impl PreferencesState {
    /// The lowercased active filter term (empty = no filter) — read by tab
    /// modules with their own searchable surface (the alerts list) so they
    /// match against the same term as the [`PrefSearchRow`]s.
    pub(crate) fn filter(&self) -> &str {
        &self.filter
    }
}

/// Per tab index: whether a tab-owned searchable surface that is *not* made of
/// [`PrefSearchRow`]s (the alerts tab's virtualized list) currently has filter
/// hits. [`apply_preferences_filter`] ORs these into its per-tab hit counts,
/// so such a tab is dimmed / jumped-to like any other; an entry is only
/// meaningful while a filter term is active. Written by the owning tab's
/// module (the alerts view refresh), keyed by the tab's `PREF_TABS` index.
#[derive(Resource, Debug, Default)]
pub(crate) struct PreferencesExtraHits(pub(crate) HashMap<usize, bool>);

/// Debug: the `PREF_TABS` id to select once the floater's content builds —
/// for the offline screenshot harness, which cannot click the tab strip (the
/// gallery demo panels' `SL_VIEWER_*_DEMO` idiom). Combine with the persisted open state
/// (`preferences_visible`) to land a headless run on a chosen tab.
const PREFERENCES_TAB_ENV: &str = "SL_VIEWER_PREFERENCES_TAB";

/// The tab [`PREFERENCES_TAB_ENV`] names, read when the App is built.
#[derive(Resource, Debug, Clone)]
struct EnvPreferencesTab(String);

/// Select the [`EnvPreferencesTab`] once the shell's content exists; no
/// such resource, or an unknown tab, does nothing. One-shot.
fn select_env_preferences_tab(
    wanted: Option<Res<EnvPreferencesTab>>,
    ui: Option<Res<PreferencesUi>>,
    mut strips: Query<&mut TabStrip>,
    mut done: Local<bool>,
) {
    if *done {
        return;
    }
    let Some(wanted) = wanted else {
        *done = true;
        return;
    };
    let Some(ui) = ui else {
        return;
    };
    let Some(index) = PREF_TABS.iter().position(|tab| tab.id == wanted.0) else {
        *done = true;
        return;
    };
    if let Ok(mut strip) = strips.get_mut(ui.tab_strip) {
        strip.active = index;
        *done = true;
    }
}

/// A tab something outside the floater asked it to open on, applied once the
/// content exists (the first open builds it a frame later).
#[derive(Resource, Debug, Default)]
struct PendingPreferencesTab(Option<&'static str>);

/// The Nearby Media window's gear: open the preferences on the audio tab, where
/// the media and music autoplay switches live — the reference's
/// `MediaListCtrl.GoMediaPrefs`.
fn open_media_preferences(
    mut requests: MessageReader<crate::nearby_media::OpenMediaPreferences>,
    floaters: Query<(Entity, &Floater)>,
    mut panels: Query<&mut UiPanelShown>,
    mut pending: ResMut<PendingPreferencesTab>,
) {
    if requests.read().count() == 0 {
        return;
    }
    show_floater(&floaters, &mut panels, PREFERENCES_FLOATER_ID);
    pending.0 = Some(crate::preferences_audio::TAB_ID);
}

/// Select the [`PendingPreferencesTab`] as soon as the tab strip exists.
fn select_pending_preferences_tab(
    ui: Option<Res<PreferencesUi>>,
    mut strips: Query<&mut TabStrip>,
    mut pending: ResMut<PendingPreferencesTab>,
) {
    let (Some(wanted), Some(ui)) = (pending.0, ui) else {
        return;
    };
    let Ok(mut strip) = strips.get_mut(ui.tab_strip) else {
        return;
    };
    if let Some(index) = PREF_TABS.iter().position(|tab| tab.id == wanted)
        && strip.active != index
    {
        strip.active = index;
    }
    pending.0 = None;
}

/// Written once per OK press, after the settings have been saved — the per-tab
/// **apply hook**: a tab whose settings need a non-live side effect on commit
/// (the reference's `LLPanelPreference::apply`) reads this from its own module
/// instead of registering anything with the shell.
#[derive(Message, Debug, Clone, Copy)]
pub(crate) struct PreferencesApplied;

// ---------------------------------------------------------------------------
// Searchable rows — the helpers tab builders use.
// ---------------------------------------------------------------------------

/// Tags a row the preferences filter matches against, naming its label node.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct PrefSearchRow {
    /// The row's [`Translated`] label — the text matched and highlighted.
    pub(crate) label: Entity,
}

/// Marks a [`PrefSearchRow`]'s label node, so the filter re-runs when a locale
/// switch (or the bundle first loading) rewrites the resolved label text.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct PrefRowLabel;

/// The bare row node every preference row starts from.
fn pref_row_node() -> Node {
    Node {
        align_items: AlignItems::Center,
        // A label, its control and a reset button share a line while they
        // fit; at a large UI font or in a long language the control drops
        // under the label rather than running out of the panel.
        flex_wrap: FlexWrap::Wrap,
        row_gap: Val::Px(4.0),
        ..row(Val::Px(ROW_GAP))
    }
}

/// Spawn a row's translated label, tagged for the filter.
fn spawn_row_label(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    font_size: f32,
) -> Entity {
    commands
        .spawn((
            Text::default(),
            Translated::new(label_key),
            UiFont::Sans.at(font_size),
            ClassList::new_with_classes([TEXT_CLASS]),
            PrefRowLabel,
            Pickable::IGNORE,
            ChildOf(parent),
        ))
        .id()
}

/// Spawn a searchable row holding a settings-bound **checkbox** and its
/// translated label, returning the row node (the filter's hide / show target;
/// a tab builder may parent further controls into it).
pub(crate) fn spawn_pref_checkbox(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    binding: SettingBinding,
    font_size: f32,
) -> Entity {
    let row = commands
        .spawn((
            pref_row_node(),
            Name::new(format!("preferences:row:{label_key}")),
            ChildOf(parent),
        ))
        .id();
    // The shared widget draws the box, the tick and the caption; this adds the
    // binding that makes it a *setting*, and the two markers the search needs.
    let checkbox = spawn_checkbox(
        commands,
        row,
        &CheckboxSpec {
            // The row's own key, as a combo row's is: one element id for every
            // row would give every checkbox in the window the same name.
            element: label_key,
            label: label_key.to_owned(),
            tab_index: 0,
            font_size,
            translate_label: true,
        },
    );
    commands
        .entity(checkbox.checkbox)
        .insert(bound_checkbox(binding));
    commands.entity(checkbox.label).insert(PrefRowLabel);
    commands.entity(row).insert(PrefSearchRow {
        label: checkbox.label,
    });
    row
}

/// Spawn a searchable row holding a translated label and a settings-bound
/// **slider**, returning the row node (see `spawn_pref_checkbox`). Its numbers
/// are written at the precision of its step ([`SliderFormat::for_step`]).
pub(crate) fn spawn_pref_slider(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    binding: SettingBinding,
    range: SliderRange,
    step: SliderStep,
    font_size: f32,
) -> Entity {
    let labels = SliderLabels::beside(SliderFormat::for_step(step.0));
    spawn_pref_slider_as(
        commands,
        parent,
        label_key,
        binding,
        (range, step),
        labels,
        font_size,
    )
}

/// [`spawn_pref_slider`] with the numbers `labels` asks for — a volume as a
/// bare percentage, say, rather than a fraction between its bounds.
pub(crate) fn spawn_pref_slider_as(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    binding: SettingBinding,
    (range, step): (SliderRange, SliderStep),
    labels: SliderLabels,
    font_size: f32,
) -> Entity {
    let row = commands
        .spawn((
            pref_row_node(),
            Name::new(format!("preferences:row:{label_key}")),
            ChildOf(parent),
        ))
        .id();
    let label = spawn_row_label(commands, row, label_key, font_size);
    spawn_slider(
        commands,
        row,
        slider_style(font_size),
        0,
        0.0,
        labels,
        bound_slider(binding, range, step),
    );
    // The slider draws no caption: the row's label names it.
    commands
        .entity(row)
        .insert((PrefSearchRow { label }, LabelledBy(label)));
    row
}

/// Spawn a searchable row holding a translated label and a settings-bound
/// **spinner** — a number field with step arrows, the reference's
/// `LLSpinCtrl` with a `control_name`: typing, the arrow keys and the arrows
/// all write the setting, and the field follows it. Returns the row node (see
/// `spawn_pref_checkbox`).
pub(crate) fn spawn_pref_spinner(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    binding: SettingBinding,
    kind: TextInputKind,
    step: SpinStep,
    font_size: f32,
) -> Entity {
    let row = commands
        .spawn((
            pref_row_node(),
            Name::new(format!("preferences:row:{label_key}")),
            ChildOf(parent),
        ))
        .id();
    let label = spawn_row_label(commands, row, label_key, font_size);
    let field = spawn_spinner(
        commands,
        row,
        &SpinnerSpec {
            input: TextInputSpec {
                font_size,
                width_glyphs: PREF_SPINNER_GLYPHS,
                ..TextInputSpec::new(label_key, kind)
            },
            step,
        },
    )
    .field;
    // Seeded empty; the binding's sync pass writes the stored value in.
    commands.entity(field).insert(binding);
    // The spinner draws no caption: the row's label names it.
    commands
        .entity(row)
        .insert((PrefSearchRow { label }, LabelledBy(label)));
    row
}

/// A preference spinner's field width, in `"0"`-glyph advances.
const PREF_SPINNER_GLYPHS: f32 = 8.0;

/// Spawn a searchable row holding a translated label and a settings-bound
/// **combo**: each `(label_key, value)` option pair maps one translated option
/// label to the [`SettingValue`] it writes / matches. Returns the row node
/// (see `spawn_pref_checkbox`).
pub(crate) fn spawn_pref_combo(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    binding: SettingBinding,
    options: &[(&str, SettingValue)],
    font_size: f32,
) -> Entity {
    let (row, _anchor) =
        spawn_pref_combo_with_anchor(commands, parent, label_key, binding, options, font_size);
    row
}

/// [`spawn_pref_combo`], also returning the combo **anchor** entity (the one
/// carrying the [`SettingBinding`] and emitting `ComboChanged`), for a tab that
/// must mark the anchor with its own component — e.g. the graphics tab's
/// quality-tier driver.
pub(crate) fn spawn_pref_combo_with_anchor(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    binding: SettingBinding,
    options: &[(&str, SettingValue)],
    font_size: f32,
) -> (Entity, Entity) {
    let row = commands
        .spawn((
            pref_row_node(),
            Name::new(format!("preferences:row:{label_key}")),
            ChildOf(parent),
        ))
        .id();
    let label = spawn_row_label(commands, row, label_key, font_size);
    let option_labels: Vec<String> = options.iter().map(|(key, _)| String::from(*key)).collect();
    let anchor = spawn_combo(
        commands,
        row,
        &ComboSpec {
            element: label_key,
            labels: &option_labels,
            active: 0,
            tab_index: 0,
            font_size,
            translate_labels: true,
        },
    );
    commands.entity(anchor).insert((
        binding,
        ComboBindingValues(options.iter().map(|(_, value)| value.clone()).collect()),
    ));
    // A control that draws no caption of its own is called what the row says.
    commands
        .entity(row)
        .insert((PrefSearchRow { label }, LabelledBy(label)));
    (row, anchor)
}

/// Spawn a searchable **text-field** row: a translated label above a
/// settings-bound text input (single-line or multiline per `kind` /
/// `visible_lines`). Returns the outer node the filter hides / shows (see
/// `spawn_pref_checkbox`).
pub(crate) fn spawn_pref_text(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    binding: SettingBinding,
    kind: TextInputKind,
    visible_lines: f32,
    font_size: f32,
) -> Entity {
    let row = commands
        .spawn((
            Node {
                align_items: AlignItems::Start,
                ..column(Val::Px(ROW_GAP / 2.0))
            },
            Name::new(format!("preferences:row:{label_key}")),
            ChildOf(parent),
        ))
        .id();
    let label = spawn_row_label(commands, row, label_key, font_size);
    let field = spawn_text_input(
        commands,
        row,
        &TextInputSpec {
            visible_lines,
            fill: true,
            ..TextInputSpec::new(label_key, kind)
        },
    );
    commands.entity(field).insert(binding);
    // A control that draws no caption of its own is called what the row says.
    commands
        .entity(row)
        .insert((PrefSearchRow { label }, LabelledBy(label)));
    row
}

/// Spawn a searchable row holding a translated label and a settings-bound
/// **colour swatch** (a [`SettingValue::Color3`] setting): clicking the swatch
/// opens the shared colour picker, every pick writes through the binding, and
/// the swatch follows the store (see the colour-swatch binding in
/// [`crate::settings_binding`]). Returns the row node (see
/// `spawn_pref_checkbox`).
pub(crate) fn spawn_pref_color(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    binding: SettingBinding,
    font_size: f32,
) -> Entity {
    let row = commands
        .spawn((
            pref_row_node(),
            Name::new(format!("preferences:row:{label_key}")),
            ChildOf(parent),
        ))
        .id();
    // Seeded black; the swatch sync pass paints the stored colour on the next
    // frame (the slider idiom — the initial value is a placeholder).
    let swatch = spawn_color_swatch(commands, row, label_key, 0, Color::BLACK);
    commands.entity(swatch).insert(binding);
    let label = spawn_row_label(commands, row, label_key, font_size);
    // A control that draws no caption of its own is called what the row says.
    commands
        .entity(row)
        .insert((PrefSearchRow { label }, LabelledBy(label)));
    row
}

/// Spawn a searchable **action** row: a translated label plus a button the
/// caller attaches behaviour to (`.observe(On<Activate>)`). Returns the
/// button entity; the row is the button's parent.
pub(crate) fn spawn_pref_action(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    button_key: &'static str,
    font_size: f32,
) -> Entity {
    let row = commands
        .spawn((
            pref_row_node(),
            Name::new(format!("preferences:row:{label_key}")),
            ChildOf(parent),
        ))
        .id();
    let label = spawn_row_label(commands, row, label_key, font_size);
    let button = spawn_footer_button(commands, row, button_key, 0, font_size);
    // A control that draws no caption of its own is called what the row says.
    commands
        .entity(row)
        .insert((PrefSearchRow { label }, LabelledBy(label)));
    button
}

/// Spawn a (non-searchable) section heading over a group of rows.
pub(crate) fn spawn_pref_section(
    commands: &mut Commands,
    parent: Entity,
    key: &'static str,
    font_size: f32,
) {
    commands.spawn((
        Text::default(),
        Translated::new(key),
        UiFont::Sans.at(section_font(font_size)),
        text_role(SECTION_COLOR),
        Name::new(format!("preferences:section:{key}")),
        ChildOf(parent),
    ));
}

/// Spawn a **note** under the row above it: a translated line of prose a tab
/// shows when it has something to say about the state of a control — a device
/// the preference names but that is not actually in use, say. Returns the text
/// entity, so the tab can drive its `Node.display` (a note is usually hidden
/// until it applies).
///
/// Deliberately *not* a [`PrefSearchRow`]: like a section heading, a note
/// annotates the rows around it rather than being a row of its own, so the
/// search filter leaves it alone.
pub(crate) fn spawn_pref_note(
    commands: &mut Commands,
    parent: Entity,
    key: &'static str,
    shown: bool,
    font_size: f32,
) -> Entity {
    commands
        .spawn((
            Node {
                display: if shown { Display::Flex } else { Display::None },
                max_width: Val::Px(NOTE_MAX_WIDTH),
                ..default()
            },
            Text::default(),
            Translated::new(key),
            UiFont::Sans.at(font_size),
            text_meaning(NOTE_COLOR, NOTE_TEXT_CLASS),
            Name::new(format!("preferences:note:{key}")),
            ChildOf(parent),
        ))
        .id()
}

// ---------------------------------------------------------------------------
// Restart-scoped rows.
// ---------------------------------------------------------------------------

/// The Fluent key of the note a restart-scoped row carries beside its control.
const RESTART_NOTE_KEY: &str = "preferences-restart-note";

/// Which catalogue notice a restart-scoped row raises when **OK** commits a
/// change to its setting — the reference's per-setting "takes effect after
/// restart" alerts, each a one-button acknowledgement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum RestartNotice {
    /// The HTTP proxy (`ChangeProxySettings`).
    Proxy,
    /// The cache location (`CacheWillBeMoved`).
    CacheLocation,
    /// Any other restart-scoped setting (`ChangeDeferredDebugSetting`, the
    /// reference's generic one, worded for a setting rather than a debug
    /// setting).
    Setting,
}

impl RestartNotice {
    /// The catalogue template this notice raises.
    pub(crate) const fn template(self) -> TemplateRef<OkOnly> {
        match self {
            Self::Proxy => CHANGE_PROXY_SETTINGS,
            Self::CacheLocation => CACHE_WILL_BE_MOVED,
            Self::Setting => CHANGE_DEFERRED_SETTING,
        }
    }
}

/// The notice a committed proxy change raises.
const CHANGE_PROXY_SETTINGS: TemplateRef<OkOnly> = TemplateRef::new("ChangeProxySettings");

/// The notice a committed cache-location change raises.
const CACHE_WILL_BE_MOVED: TemplateRef<OkOnly> = TemplateRef::new("CacheWillBeMoved");

/// The notice any other committed restart-scoped change raises.
const CHANGE_DEFERRED_SETTING: TemplateRef<OkOnly> = TemplateRef::new("ChangeDeferredDebugSetting");

/// Marks a row whose setting is only read at start-up: a change is stored at
/// once but changes nothing until the viewer restarts. Put on by
/// [`require_restart`], read on **OK** to raise [`RestartNotice`].
#[derive(Component, Debug, Clone)]
pub(crate) struct RestartRequired {
    /// The notice a committed change raises.
    notice: RestartNotice,
    /// The override layer the row's control writes.
    scope: Scope,
    /// The setting the row's control writes.
    name: String,
}

/// Marks the note [`require_restart`] adds to a row, so the filter matches its
/// text as well as the label's: a search for "restart" finds every such row.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct PrefRestartNote;

/// Declare `row` restart-scoped: its setting (`binding`, the one the row's
/// control writes) is only read at start-up. The row gets one consistent note
/// beside its control, and **OK** raises `notice` when it commits a change to
/// the setting — so no label has to carry the phrase itself.
pub(crate) fn require_restart(
    commands: &mut Commands,
    row: Entity,
    binding: &SettingBinding,
    notice: RestartNotice,
    font_size: f32,
) {
    commands.entity(row).insert(RestartRequired {
        notice,
        scope: binding.scope(),
        name: binding.name().to_owned(),
    });
    spawn_restart_note(commands, row, binding.name(), font_size);
}

/// Spawn the shared restart note into `row`, for the restart-scoped `setting`,
/// and return it. [`require_restart`] uses it; a window with no OK to raise a
/// notice on (Phototools) uses it alone, so the note reads the same everywhere.
pub(crate) fn spawn_restart_note(
    commands: &mut Commands,
    row: Entity,
    setting: &str,
    font_size: f32,
) -> Entity {
    commands
        .spawn((
            Text::default(),
            Translated::new(RESTART_NOTE_KEY),
            UiFont::Sans.at(font_size),
            text_meaning(NOTE_COLOR, NOTE_TEXT_CLASS),
            PrefRestartNote,
            Name::new(format!("preferences:restart-note:{setting}")),
            Pickable::IGNORE,
            ChildOf(row),
        ))
        .id()
}

/// The notices a commit owes: one per distinct [`RestartNotice`] among the
/// restart-scoped `rows` whose setting's override differs from the one
/// `snapshot` took when the window opened, in a stable order. A change that
/// was made and then undone before **OK** owes nothing.
fn pending_restart_notices<'a>(
    snapshot: &HashMap<(Scope, String), Option<SettingValue>>,
    store: &SettingsStore,
    rows: impl IntoIterator<Item = &'a RestartRequired>,
) -> Vec<RestartNotice> {
    let mut notices: Vec<RestartNotice> = rows
        .into_iter()
        .filter(|row| {
            let before = snapshot
                .get(&(row.scope, row.name.clone()))
                .and_then(Option::as_ref);
            before != store.get_override(row.scope, &row.name)
        })
        .map(|row| row.notice)
        .collect();
    notices.sort_unstable();
    notices.dedup();
    notices
}

// ---------------------------------------------------------------------------
// The plugin.
// ---------------------------------------------------------------------------

/// Owns the preferences floater: the chrome spawn, the deferred content build,
/// the snapshot / revert lifecycle, the filter, the account guard and the
/// environment-pin report.
#[derive(Debug, Clone, Copy, Default)]
pub struct PreferencesPlugin;

impl Plugin for PreferencesPlugin {
    fn build(&self, app: &mut App) {
        let overrides = app
            .world()
            .get_resource::<crate::render_overrides::RenderOverrides>()
            .cloned()
            .unwrap_or_default();
        if let Some(tab) = std::env::var_os(PREFERENCES_TAB_ENV) {
            app.insert_resource(EnvPreferencesTab(tab.to_string_lossy().into_owned()));
        }
        app.insert_resource(collect_env_pins(&overrides))
            .init_resource::<PreferencesState>()
            .init_resource::<PreferencesExtraHits>()
            .init_resource::<PendingPreferencesTab>()
            .add_message::<PreferencesApplied>()
            .add_message::<crate::nearby_media::OpenMediaPreferences>()
            .add_systems(
                Startup,
                spawn_preferences_floater.after(UiScaffoldSystems::SpawnRoot),
            )
            .add_systems(
                Update,
                (
                    // After the deferred build, so the first open's snapshot
                    // already sees the freshly-built tabs' bindings (the
                    // builder runs, and flushes, inside that system's command
                    // application).
                    track_preferences_open_close
                        .after(crate::floater::build_deferred_floater_content),
                    guard_pref_bindings,
                    annotate_env_pinned_rows,
                    select_env_preferences_tab,
                    open_media_preferences,
                    select_pending_preferences_tab
                        .after(open_media_preferences)
                        .after(crate::floater::build_deferred_floater_content),
                    mirror_preferences_filter,
                    apply_preferences_filter.after(mirror_preferences_filter),
                ),
            );
    }
}

/// Ask every module that owns a `SL_VIEWER_*` knob over a registered setting
/// which of its knobs are set this run, announce the answer, and log the whole
/// active knob set beside it.
///
/// Done here, at plugin build, because this crate is the one place that can see
/// all four owners at once — the render overrides and the shadow, skin and
/// locale preferences live in three different crates below it, each holding one
/// half of the setting-name / variable-name pair.
///
/// The environment is read exactly here; everything afterwards reads the
/// resource, which is also how a test states a pinned setting without touching
/// the process environment.
fn collect_env_pins(overrides: &crate::render_overrides::RenderOverrides) -> EnvPinnedSettings {
    let mut pins = EnvPinnedSettings::default();
    crate::render_overrides::record_env_pins(&mut pins);
    crate::preferences_graphics::record_env_pins(&mut pins, overrides);
    crate::preferences_colors_skins::record_env_pins(&mut pins);
    crate::i18n::record_env_pins(&mut pins);
    log_active_env_knobs();
    pins.announce();
    pins
}

/// The preferences floater's [`FloaterSpec`] — shared with the `FLOATERS`
/// registry, so the swept window is the one the viewer spawns.
#[must_use]
pub fn preferences_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: PREFERENCES_FLOATER_ID,
        title: "Preferences".to_owned(),
        position: Vec2::new(160.0, 80.0),
        // Tall enough for most tabs to show whole; the General tab (and the
        // Audio one) runs longer than a laptop screen and scrolls.
        default_size: Some(Vec2::new(760.0, 620.0)),
        min_size: Some(Vec2::new(560.0, 380.0)),
        dock_host: None,
        caps: FloaterCaps {
            resizable: true,
            minimizable: true,
            closable: true,
            dockable: false,
        },
    }
}

/// Startup: spawn the floater's chrome, hidden; the content is built on first
/// open ([`DeferredFloaterContent`]).
fn spawn_preferences_floater(mut commands: Commands, root: Res<UiRoot>) {
    let handle = spawn_floater(&mut commands, root.0, preferences_floater_spec());
    commands
        .entity(handle.title_text)
        .insert(Translated::new("preferences-title"));
    let builder = commands.register_system(build_preferences_content);
    commands
        .entity(handle.root)
        .insert(DeferredFloaterContent { builder, handle });
}

/// First-open content build: the shell's content ([`spawn_preferences_body`]),
/// the OK / Cancel behaviour, and the [`PreferencesUi`] insert.
fn build_preferences_content(In(handle): In<FloaterHandle>, mut commands: Commands) {
    let parts = spawn_preferences_body(&mut commands, handle.content, FONT);
    commands.entity(parts.ok).observe(on_preferences_ok);
    commands.entity(parts.cancel).observe(on_preferences_cancel);
    commands.insert_resource(PreferencesUi {
        root: handle.root,
        tab_strip: parts.tab_strip,
        search_field: parts.search_field,
    });
}

/// The entities of a built preferences shell, what [`spawn_preferences_body`]
/// returns.
#[derive(Debug, Clone, Copy)]
struct PreferencesParts {
    /// The tab strip; its [`TabStrip::active`] is the current tab.
    tab_strip: Entity,
    /// The filter field's [`EditableText`] entity.
    search_field: Entity,
    /// The OK button.
    ok: Entity,
    /// The Cancel button.
    cancel: Entity,
}

/// Build the shell's content into `slot`: the search row, the leading tab
/// container (one panel per `PREF_TABS` entry, each filled by its tab's
/// builder), and the OK / Cancel footer. Shared by the live floater and its
/// specimen; the caller attaches the footer's behaviour.
fn spawn_preferences_body(
    commands: &mut Commands,
    slot: Entity,
    font_size: f32,
) -> PreferencesParts {
    // The content column: search on top, tabs filling the middle, footer last.
    let content = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                min_height: Val::Px(0.0),
                ..column(Val::Px(8.0))
            },
            Name::new("preferences:content"),
            ChildOf(slot),
        ))
        .id();

    // The filter box. The placeholder string must be non-empty for the node to
    // exist; the `Translated` then keeps it locale-resolved.
    let search = spawn_search_field(
        commands,
        content,
        &SearchFieldSpec {
            tab_index: 0,
            font_size,
            min_width: 220.0,
            placeholder: "Search settings".to_owned(),
            search_glyph: true,
            ..SearchFieldSpec::new("preferences-search")
        },
    );
    if let Some(placeholder) = search.placeholder {
        commands
            .entity(placeholder)
            .insert(Translated::new("preferences-search-placeholder"));
    }

    // The leading tab strip and its panels.
    let labels: Vec<String> = PREF_TABS
        .iter()
        .map(|tab| tab.label_key.to_owned())
        .collect();
    let tabs = spawn_tab_container(
        commands,
        content,
        &TabSpec {
            element: "preferences-tabs",
            placement: TabPlacement::InlineStart,
            labels: &labels,
            active: 0,
            tab_index: 1,
            font_size,
            strip_width: Some(STRIP_WIDTH),
            ellipsis: DEFAULT_ELLIPSIS,
            translate_labels: true,
            names: &[],
        },
    );
    fill_tab_container(commands, TabPlacement::InlineStart, &tabs);
    for (tab, panel) in PREF_TABS.iter().zip(tabs.panels.iter().copied()) {
        commands
            .entity(panel)
            .insert(Name::new(format!("preferences:tab:{}", tab.id)));
        (tab.build)(commands, panel, font_size);
    }

    // The footer: OK, then Cancel, trailing-aligned (the reference's order).
    let footer = commands
        .spawn((
            Node {
                justify_content: JustifyContent::FlexEnd,
                ..row(Val::Px(8.0))
            },
            Name::new("preferences:footer"),
            ChildOf(content),
        ))
        .id();
    let ok = spawn_footer_button(commands, footer, "preferences-ok", 2, font_size);
    let cancel = spawn_footer_button(commands, footer, "preferences-cancel", 3, font_size);

    PreferencesParts {
        tab_strip: tabs.strip,
        search_field: search.field,
        ok,
        cancel,
    }
}

/// Spawn a translated-label footer button, returning its clickable box.
pub(crate) fn spawn_footer_button(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    tab: i32,
    font_size: f32,
) -> Entity {
    let button = commands
        .spawn((
            Button,
            TabIndex(tab),
            Node {
                padding: UiRect::axes(Val::Px(14.0), Val::Px(5.0)),
                border: UiRect::all(Val::Px(2.0)),
                ..default()
            },
            BorderColor::all(CONTROL_BORDER),
            BackgroundColor(BUTTON_BACKGROUND),
            ClassList::new_with_classes([BUTTON_CLASS]),
            Name::new(format!("preferences:button:{label_key}")),
            ChildOf(parent),
        ))
        .id();
    commands.spawn((
        Text::default(),
        Translated::new(label_key),
        UiFont::Sans.at(font_size),
        text_role(LABEL_COLOR),
        Pickable::IGNORE,
        ChildOf(button),
    ));
    button
}

// ---------------------------------------------------------------------------
// Snapshot / revert.
// ---------------------------------------------------------------------------

/// Whether `entity` is `ancestor` or sits anywhere below it.
fn is_descendant_of(entity: Entity, ancestor: Entity, parents: &Query<&ChildOf>) -> bool {
    core::iter::successors(Some(entity), |entity| {
        parents.get(*entity).ok().map(ChildOf::parent)
    })
    .any(|entity| entity == ancestor)
}

/// Capture the override every binding under `root` currently has at its own
/// scope — `None` for a setting resting on a lower layer, so the restore can
/// tell "set the old override back" from "reset to default". Two widgets bound
/// to one setting collapse to one entry (same key, same value).
fn snapshot_bindings(
    store: &SettingsStore,
    root: Entity,
    bindings: &Query<(Entity, &SettingBinding)>,
    parents: &Query<&ChildOf>,
) -> HashMap<(Scope, String), Option<SettingValue>> {
    let mut snapshot = HashMap::new();
    for (entity, binding) in bindings {
        if !is_descendant_of(entity, root, parents) {
            continue;
        }
        snapshot.insert(
            (binding.scope(), binding.name().to_owned()),
            store.get_override(binding.scope(), binding.name()).cloned(),
        );
    }
    snapshot
}

/// Put every snapshotted override back: a remembered value is set again, an
/// absent one is reset. The binding sync passes then move the widgets.
fn restore_snapshot(
    settings: &mut ViewerSettings,
    snapshot: &HashMap<(Scope, String), Option<SettingValue>>,
) {
    for ((scope, name), saved) in snapshot {
        match saved {
            Some(value) => settings.set(*scope, name, value.clone()),
            None => {
                settings.reset(*scope, name);
            }
        }
    }
}

/// The open / close lifecycle: snapshot on the open edge, revert on the close
/// edge — which Cancel, the window's close button, `Ctrl+W` and OK all share
/// (after OK's re-snapshot the revert is a no-op). If the account scope loads
/// *while* the floater is open, the snapshot's account entries are refreshed
/// so a later Cancel keeps the just-loaded overrides.
fn track_preferences_open_close(
    ui: Option<Res<PreferencesUi>>,
    mut state: ResMut<PreferencesState>,
    settings: Option<ResMut<ViewerSettings>>,
    panels: Query<&UiPanelShown>,
    bindings: Query<(Entity, &SettingBinding)>,
    parents: Query<&ChildOf>,
) {
    let Some(ui) = ui else {
        return;
    };
    let Some(mut settings) = settings else {
        return;
    };
    let shown = panels.get(ui.root).is_ok_and(|shown| shown.0);
    if shown && !state.open {
        state.snapshot = snapshot_bindings(settings.store(), ui.root, &bindings, &parents);
        state.account_was_loaded = settings.account_loaded();
    } else if !shown && state.open {
        restore_snapshot(&mut settings, &state.snapshot);
    } else if shown && !state.account_was_loaded && settings.account_loaded() {
        for ((scope, name), saved) in &mut state.snapshot {
            if *scope == Scope::Account {
                *saved = settings.store().get_override(Scope::Account, name).cloned();
            }
        }
        state.account_was_loaded = true;
    }
    state.open = shown;
}

/// The walk that finds every bound widget under the shell, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the bindings themselves and
/// the parent links that say which of them belong to this floater.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct BindingWalk<'w, 's> {
    /// Every widget bound to a setting, anywhere in the UI.
    bindings: Query<'w, 's, (Entity, &'static SettingBinding)>,
    /// The parent links the walk climbs to keep only this floater's.
    parents: Query<'w, 's, &'static ChildOf>,
}

/// What closing the shell writes to, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the floater command that
/// shuts it and the applied notice its listeners act on.
#[derive(bevy::ecs::system::SystemParam)]
struct PreferencesOkOut<'w> {
    /// The floater command that closes the shell.
    floater_commands: MessageWriter<'w, FloaterCommand>,
    /// The notice that the settings have been applied.
    applied: MessageWriter<'w, PreferencesApplied>,
    /// The restart notices a commit of a restart-scoped setting raises.
    show: MessageWriter<'w, ShowNotification>,
}

/// Observer: **OK** — raise the restart notice of every restart-scoped row
/// whose setting this commit changes, re-snapshot the current values (so the
/// close-edge revert becomes a no-op and a later Cancel reverts to *these*
/// values), save both scopes to disk, fire the per-tab apply hook, and close.
fn on_preferences_ok(
    _activate: On<Activate>,
    ui: Option<Res<PreferencesUi>>,
    mut state: ResMut<PreferencesState>,
    settings: Option<Res<ViewerSettings>>,
    walk: BindingWalk,
    restart_rows: Query<(Entity, &RestartRequired)>,
    out: PreferencesOkOut,
) {
    let BindingWalk { bindings, parents } = walk;
    let PreferencesOkOut {
        mut floater_commands,
        mut applied,
        mut show,
    } = out;
    let Some(ui) = ui else {
        return;
    };
    let Some(settings) = settings else {
        return;
    };
    let ours = restart_rows
        .iter()
        .filter(|(row, _)| is_descendant_of(*row, ui.root, &parents))
        .map(|(_, restart)| restart);
    for notice in pending_restart_notices(&state.snapshot, settings.store(), ours) {
        show.write(ShowNotification::new(notice.template().name()));
    }
    state.snapshot = snapshot_bindings(settings.store(), ui.root, &bindings, &parents);
    settings.save_async();
    applied.write(PreferencesApplied);
    floater_commands.write(FloaterCommand {
        floater: ui.root,
        op: FloaterOp::Close,
    });
}

/// Observer: **Cancel** — just close; the revert rides the shared close edge
/// ([`track_preferences_open_close`]), exactly like the window's own close
/// button.
fn on_preferences_cancel(
    _activate: On<Activate>,
    ui: Option<Res<PreferencesUi>>,
    mut floater_commands: MessageWriter<FloaterCommand>,
) {
    let Some(ui) = ui else {
        return;
    };
    floater_commands.write(FloaterCommand {
        floater: ui.root,
        op: FloaterOp::Close,
    });
}

// ---------------------------------------------------------------------------
// The control guards: the account scope, and the environment pins.
// ---------------------------------------------------------------------------

/// Settings that only mean something while another switch is on, as `(setting,
/// switch)`: the control of the first is greyed while the second is off — the
/// reference's `enabled_control`.
const DEPENDENT_SETTINGS: &[(&str, &str)] = &[(
    crate::incoming_im::SETTING_FLASH_ON_OBJECT_IM,
    crate::incoming_im::SETTING_FLASH_ON_MESSAGE,
)];

/// Whether `name` depends on a switch ([`DEPENDENT_SETTINGS`]) that is off.
fn switched_off(settings: &ViewerSettings, name: &str) -> bool {
    DEPENDENT_SETTINGS
        .iter()
        .filter(|(dependent, _switch)| *dependent == name)
        .any(|(_dependent, switch)| !settings.store().get_bool(switch).unwrap_or(true))
}

/// Disable every control under the floater that cannot actually change what it
/// claims to, for any of the three reasons the shell knows about:
///
/// - **the account guard** — a control bound to a per-avatar setting, while the
///   account scope has not loaded (pre-login): an edit then could not be
///   persisted;
/// - **an environment pin** — a control whose setting a `SL_VIEWER_*` knob is
///   holding for the session ([`EnvPinnedSettings`]): the store still records
///   the edit and the per-frame apply pass still reads the environment, so the
///   control would move and change nothing;
/// - **a switch that is off** — a control whose setting only takes effect
///   under another ([`DEPENDENT_SETTINGS`]).
///
/// One system for all three, because they share one piece of state: two
/// systems inserting and removing [`InteractionDisabled`] from the same entity
/// would each undo the other's verdict every frame.
///
/// The widgets natively refuse input under [`InteractionDisabled`]; insert /
/// remove only on a state mismatch to avoid archetype churn.
fn guard_pref_bindings(
    ui: Option<Res<PreferencesUi>>,
    settings: Option<Res<ViewerSettings>>,
    pins: Option<Res<EnvPinnedSettings>>,
    bindings: Query<(Entity, &SettingBinding, Has<InteractionDisabled>)>,
    parents: Query<&ChildOf>,
    mut commands: Commands,
) {
    let Some(ui) = ui else {
        return;
    };
    let Some(settings) = settings else {
        return;
    };
    let account_guarded = !settings.account_loaded();
    for (entity, binding, disabled) in &bindings {
        let pinned = pins
            .as_deref()
            .is_some_and(|pins| pins.disables_control(binding.name()));
        let dependent = DEPENDENT_SETTINGS
            .iter()
            .any(|(setting, _switch)| *setting == binding.name());
        if binding.scope() != Scope::Account && !pinned && !dependent {
            continue;
        }
        if !is_descendant_of(entity, ui.root, &parents) {
            continue;
        }
        let want_disabled = pinned
            || (binding.scope() == Scope::Account && account_guarded)
            || switched_off(&settings, binding.name());
        if want_disabled && !disabled {
            commands.entity(entity).insert(InteractionDisabled);
        } else if !want_disabled && disabled {
            commands.entity(entity).remove::<InteractionDisabled>();
        }
    }
}

/// Marks a row that already carries its environment-pin notice, so
/// [`annotate_env_pinned_rows`] writes one per row and then leaves it alone.
#[derive(Component, Debug, Clone, Copy)]
struct EnvPinNoticeShown;

/// Append, to every row whose setting a `SL_VIEWER_*` knob is holding, a line
/// naming the variable — so the control [`guard_pref_bindings`] just disabled
/// says *why* it is dead instead of merely being dead. A
/// [`Seed`](PinKind::Seed) pin gets the line without the disable: its control
/// still works, it just does not describe what this run started with.
///
/// Runs every frame but does work once per row: the tabs build deferred (a
/// tab's rows appear the first time its panel is opened), so there is no single
/// moment at which every row exists.
fn annotate_env_pinned_rows(
    pins: Option<Res<EnvPinnedSettings>>,
    bindings: Query<(Entity, &SettingBinding)>,
    rows: Query<(), (With<PrefSearchRow>, Without<EnvPinNoticeShown>)>,
    parents: Query<&ChildOf>,
    mut commands: Commands,
) {
    let Some(pins) = pins else {
        return;
    };
    if pins.is_empty() {
        return;
    }
    // The marker below is a deferred command, so a row holding two pinned
    // controls would otherwise be annotated twice in this one run.
    let mut annotated: HashSet<Entity> = HashSet::new();
    for (entity, binding) in &bindings {
        let Some(pin) = pins.get(binding.name()) else {
            continue;
        };
        // The bound widget is a descendant of its row, not the row itself (a
        // combo binds its anchor, a text field its editable node), so climb.
        let Some(row) = ancestor_row(entity, &rows, &parents) else {
            continue;
        };
        if !annotated.insert(row) {
            continue;
        }
        commands.entity(row).insert(EnvPinNoticeShown);
        commands.spawn((
            Text::default(),
            Translated::new(match pin.kind() {
                PinKind::Live => ENV_PIN_LIVE_KEY,
                PinKind::Seed => ENV_PIN_SEED_KEY,
            }),
            UiFont::Sans.at(FONT),
            text_meaning(NOTE_COLOR, NOTE_TEXT_CLASS),
            Pickable::IGNORE,
            ChildOf(row),
        ));
        commands.spawn((
            Text::new(pin.env()),
            UiFont::Mono.at(FONT),
            text_meaning(NOTE_COLOR, NOTE_TEXT_CLASS),
            Name::new(format!("preferences:env-pin:{}", pin.setting())),
            Pickable::IGNORE,
            ChildOf(row),
        ));
    }
}

/// The nearest ancestor of `entity` (itself included) that is a row still
/// wanting its environment-pin notice, or `None` when there is none — the row
/// already has its notice, or the binding is not inside one.
fn ancestor_row(
    entity: Entity,
    rows: &Query<(), (With<PrefSearchRow>, Without<EnvPinNoticeShown>)>,
    parents: &Query<&ChildOf>,
) -> Option<Entity> {
    core::iter::successors(Some(entity), |entity| {
        parents.get(*entity).ok().map(ChildOf::parent)
    })
    .find(|candidate| rows.contains(*candidate))
}

// ---------------------------------------------------------------------------
// The search / filter.
// ---------------------------------------------------------------------------

/// Mirror the filter field's live text into [`PreferencesState::filter`]
/// (lowercased, trimmed), the [`crate::menu_search`] idiom — written only on a
/// real change so the filter pass's change guard works.
pub(crate) fn mirror_preferences_filter(
    ui: Option<Res<PreferencesUi>>,
    fields: Query<&EditableText>,
    mut state: ResMut<PreferencesState>,
) {
    let Some(ui) = ui else {
        return;
    };
    let Ok(field) = fields.get(ui.search_field) else {
        return;
    };
    let term = field.value().to_string().trim().to_lowercase();
    if state.filter != term {
        state.filter = term;
    }
}

/// The filter that finds a changed text the preferences filter matches on: a
/// row label, or a restart note.
type ChangedMatchText = (
    Changed<Text>,
    Or<(With<PrefRowLabel>, With<PrefRestartNote>)>,
);

///
/// Runs when the term changes **or** any row label's resolved text changes (a
/// locale switch, the bundle first loading), so the match set is always
/// against the text the user actually sees.
/// The searchable rows and what the filter does to them, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the change guard that keeps
/// the sweep off an unchanged frame, the rows it shows or hides, and the label
/// text a hit is matched on and the class it is highlighted through.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub(crate) struct PrefFilterRows<'w, 's> {
    /// Whether any row label or restart note changed this frame, which is what
    /// makes a re-run worth doing at all.
    changed_labels: Query<'w, 's, (), ChangedMatchText>,
    /// The searchable rows, shown or hidden by the term.
    rows: Query<'w, 's, (Entity, &'static PrefSearchRow, &'static mut Node)>,
    /// The label texts a row is matched on.
    labels: Query<'w, 's, &'static Text>,
    /// The restart notes, matched on as part of the row they sit in.
    restart_notes: Query<'w, 's, (&'static Text, &'static ChildOf), With<PrefRestartNote>>,
    /// The class lists a hit is highlighted through.
    classes: Query<'w, 's, &'static mut ClassList>,
}

/// The tab tree the filter reports into, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the parent and child links
/// that say which tab a row sits under, and the panels, strip and buttons the
/// per-tab hit counts and the selection jump are written through.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub(crate) struct PrefTabTree<'w, 's> {
    /// The parent links climbed from a row to its tab panel.
    parents: Query<'w, 's, &'static ChildOf>,
    /// The tab panels themselves.
    tab_panels: Query<'w, 's, &'static TabPanel>,
    /// The strip, whose selection jumps to the first tab with a hit.
    strips: Query<'w, 's, &'static mut TabStrip>,
    /// The tab buttons, which carry the per-tab hit counts.
    tab_buttons: Query<'w, 's, (Entity, &'static TabButton)>,
    /// The child links walked down to a button's label.
    children: Query<'w, 's, &'static Children>,
}

/// Apply the filter to every searchable row: a miss collapses
/// (`Display::None`), a hit stays and its label is highlighted; a tab left
/// with no hit is dimmed in the strip, and if the *active* tab has no hit the
/// first tab that does is selected. An empty term restores everything (and the
/// selection stays where the filter left it, like the reference).
pub(crate) fn apply_preferences_filter(
    ui: Option<Res<PreferencesUi>>,
    state: Res<PreferencesState>,
    extra_hits: Res<PreferencesExtraHits>,
    filter_rows: PrefFilterRows,
    tabs: PrefTabTree,
) {
    let PrefFilterRows {
        changed_labels,
        mut rows,
        labels,
        restart_notes,
        mut classes,
    } = filter_rows;
    let PrefTabTree {
        parents,
        tab_panels,
        mut strips,
        tab_buttons,
        children,
    } = tabs;
    let Some(ui) = ui else {
        return;
    };
    if !state.is_changed() && !extra_hits.is_changed() && changed_labels.is_empty() {
        return;
    }
    let filtering = !state.filter.is_empty();
    // The rows whose restart note matches: a note is a direct child of its row.
    let note_hits: HashSet<Entity> = restart_notes
        .iter()
        .filter(|(text, _)| filtering && text.0.to_lowercase().contains(&state.filter))
        .map(|(_, parent)| parent.parent())
        .collect();

    // Pass over the rows: show / hide, highlight, and count hits per tab.
    let mut tab_has_match: HashMap<usize, bool> = HashMap::new();
    let mut first_match: Option<usize> = None;
    for (row_entity, search_row, mut node) in &mut rows {
        let matched = !filtering
            || note_hits.contains(&row_entity)
            || labels
                .get(search_row.label)
                .is_ok_and(|text| text.0.to_lowercase().contains(&state.filter));
        let display = if matched {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != display {
            node.display = display;
        }
        if let Ok(mut classes) = classes.get_mut(search_row.label) {
            set_state_class(&mut classes, MATCH_CLASS, filtering && matched);
        }
        // The tab this row lives on (only rows of *our* strip count).
        let panel_index = core::iter::successors(Some(row_entity), |entity| {
            parents.get(*entity).ok().map(ChildOf::parent)
        })
        .find_map(|entity| tab_panels.get(entity).ok())
        .and_then(|panel| (panel.strip == ui.tab_strip).then_some(panel.index));
        if let Some(index) = panel_index {
            let hit = filtering && matched;
            let entry = tab_has_match.entry(index).or_insert(false);
            *entry = *entry || hit;
            if hit {
                first_match = Some(first_match.map_or(index, |first| first.min(index)));
            }
        }
    }

    // Merge the tab-owned extra surfaces (the alerts list) into the hit set,
    // so their tabs dim and attract the jump like PrefSearchRow tabs.
    if filtering {
        for (&index, &hit) in &extra_hits.0 {
            if hit {
                let entry = tab_has_match.entry(index).or_insert(false);
                *entry = true;
                first_match = Some(first_match.map_or(index, |first| first.min(index)));
            }
        }
    }

    // Jump to the first tab that still has a hit when the active one has none.
    if filtering
        && let Ok(mut strip) = strips.get_mut(ui.tab_strip)
        && !tab_has_match.get(&strip.active).copied().unwrap_or(false)
        && let Some(first) = first_match
        && strip.active != first
    {
        strip.active = first;
    }

    // Dim the strip labels of tabs the filter left empty; restore otherwise.
    for (button_entity, button) in &tab_buttons {
        if button.strip != ui.tab_strip {
            continue;
        }
        let dim = filtering && !tab_has_match.get(&button.index).copied().unwrap_or(false);
        if let Some(label) = first_text_descendant(button_entity, &children, &labels) {
            set_state_class_on(&mut classes, label, NO_MATCH_CLASS, dim);
        }
    }
}

/// The first descendant of `root` (breadth-first) that has a [`Text`] — a tab
/// button's label node.
fn first_text_descendant(
    root: Entity,
    children: &Query<&Children>,
    texts: &Query<&Text>,
) -> Option<Entity> {
    let mut queue: Vec<Entity> = children
        .get(root)
        .map(|direct| direct.iter().collect())
        .unwrap_or_default();
    let mut cursor = 0;
    while let Some(entity) = queue.get(cursor).copied() {
        cursor = cursor.saturating_add(1);
        if texts.get(entity).is_ok() {
            return Some(entity);
        }
        if let Ok(more) = children.get(entity) {
            queue.extend(more.iter());
        }
    }
    None
}

// ---------------------------------------------------------------------------
// The first tab: UI & world display.
// ---------------------------------------------------------------------------

/// The **UI & world display** tab — already-registered, live-consumed global
/// settings no sibling tab task claims: the in-world overlays (property lines,
/// status-bar coordinates) and the mini-map / world-map display toggles.
fn build_world_ui_tab(commands: &mut Commands, panel: Entity, font_size: f32) {
    spawn_pref_section(commands, panel, "preferences-section-world", font_size);
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-property-lines",
        SettingBinding::global(crate::parcel_borders::SETTING_SHOW_PROPERTY_LINES),
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-status-coordinates",
        SettingBinding::global(crate::world_api::SHOW_COORDINATES_KEY),
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-hover-text",
        SettingBinding::global(crate::hover_text::SETTING_SHOW_HOVER_TEXT),
        font_size,
    );

    spawn_pref_section(commands, panel, "preferences-section-maps", font_size);
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-minimap-rotate",
        SettingBinding::global(crate::minimap::SETTING_ROTATE),
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-minimap-auto-center",
        SettingBinding::global(crate::minimap::SETTING_AUTO_CENTER),
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-minimap-objects",
        SettingBinding::global(crate::minimap::SETTING_OBJECTS),
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-minimap-property-lines",
        SettingBinding::global(crate::minimap::SETTING_PROPERTY_LINES),
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-minimap-for-sale",
        SettingBinding::global(crate::minimap::SETTING_FOR_SALE),
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-minimap-chat-ring",
        SettingBinding::global(crate::minimap::SETTING_CHAT_RING),
        font_size,
    );
    spawn_pref_slider(
        commands,
        panel,
        "preferences-row-minimap-scale",
        SettingBinding::global(crate::minimap::SETTING_SCALE),
        SliderRange::new(
            crate::minimap_math::MAP_SCALE_MIN,
            crate::minimap_math::MAP_SCALE_MAX,
        ),
        SliderStep(32.0),
        font_size,
    );
    spawn_pref_slider(
        commands,
        panel,
        "preferences-row-minimap-opacity",
        SettingBinding::global(crate::minimap::SETTING_OPACITY),
        SliderRange::new(0.0, 1.0),
        SliderStep(0.05),
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-worldmap-people",
        SettingBinding::global(crate::world_map::SETTING_PEOPLE),
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-worldmap-infohubs",
        SettingBinding::global(crate::world_map::SETTING_INFOHUBS),
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-worldmap-land-sale",
        SettingBinding::global(crate::world_map::SETTING_LAND_SALE),
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-worldmap-events",
        SettingBinding::global(crate::world_map::SETTING_EVENTS),
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-worldmap-region-names",
        SettingBinding::global(crate::world_map::SETTING_REGION_NAMES),
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-worldmap-keep-open",
        SettingBinding::global(crate::world_map::SETTING_KEEP_OPEN),
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-worldmap-scripts-show",
        SettingBinding::global(crate::world_map::SETTING_SCRIPTS_SHOW),
        font_size,
    );
}

// ---------------------------------------------------------------------------
// The gallery specimen.
// ---------------------------------------------------------------------------

/// The Preferences floater's gallery / `ui_test` specimen: the live shell,
/// built by the same `spawn_preferences_body` the viewer's first open runs —
/// the search box, every `PREF_TABS` tab built by its own builder with the
/// first one (General) active, and the OK / Cancel footer — then what the tabs'
/// own runtime systems add to it once it exists: the UI-scale readout
/// (General), sample output devices (Audio), the default skin's themes
/// (Colors & Skins) and the popup list's rows (Alerts).
///
/// The bound controls show the widgets' spawn state, not stored values: the
/// specimen's host has no settings store, and the binding layer's sync passes
/// are what would move them. The footer carries no behaviour and no
/// `PreferencesUi` is inserted, so the shell's live systems leave it alone.
pub fn spawn_preferences_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: ElementCx,
) -> Entity {
    spawn_preferences_body(commands, parent, cx.font_size);
    crate::preferences_general::compose_general_specimen(commands);
    crate::preferences_audio::compose_audio_specimen(
        commands,
        vec![
            cx.text("Speakers (Built-in Audio)"),
            cx.text("Headphones (USB Audio)"),
        ],
    );
    crate::preferences_colors_skins::compose_colors_skins_specimen(commands);
    crate::preferences_alerts::compose_alerts_specimen(commands);
    parent
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use bevy::prelude::*;
    use bevy::ui::InteractionDisabled;
    use bevy::ui_widgets::Activate;
    use pretty_assertions::assert_eq;
    use sl_settings::{Scope, SettingValue, SettingsStore};

    use super::{
        ClassList, EnvPinNoticeShown, EnvPinnedSettings, MATCH_CLASS, NO_MATCH_CLASS, PinKind,
        PrefRestartNote, PrefRowLabel, PrefSearchRow, PreferencesApplied, PreferencesExtraHits,
        PreferencesState, PreferencesUi, RestartNotice, RestartRequired, TEXT_CLASS,
        annotate_env_pinned_rows, apply_preferences_filter, guard_pref_bindings,
        on_preferences_cancel, on_preferences_ok, pending_restart_notices,
        track_preferences_open_close,
    };
    use crate::floater::FloaterCommand;
    use crate::notifications::ShowNotification;
    use crate::settings::ViewerSettings;
    use crate::settings_binding::SettingBinding;
    use crate::ui::UiPanelShown;
    use crate::ui_tab::{TAB_LABEL_CLASS, TabButton, TabPanel, TabPlacement, TabStrip};

    /// A boxed error so tests can use `?` instead of the disallowed
    /// `unwrap` / `expect`.
    type TestError = Box<dyn core::error::Error>;

    /// The headless shell fixture: a fake floater root with a two-tab layout,
    /// one searchable bound row per tab. The tests drive open / close by
    /// flipping the root's [`UiPanelShown`] directly — exactly what the real
    /// close command path does — so no floater manager is needed.
    struct Fixture {
        /// The fake floater root (carries [`UiPanelShown`]).
        root: Entity,
        /// The tab strip entity (carries [`TabStrip`]).
        strip: Entity,
        /// Row / label / bound-control entities, one triple per tab.
        rows: [(Entity, Entity, Entity); 2],
        /// Each tab's caption node, which the filter dims when its tab is
        /// left with no hit.
        tab_labels: [Entity; 2],
    }

    /// A headless app with the shell's systems over a store populated by
    /// `register`.
    fn app(register: impl FnOnce(&mut SettingsStore)) -> App {
        let mut store = SettingsStore::new();
        register(&mut store);
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(ViewerSettings::from_store_for_test(store))
            .init_resource::<PreferencesState>()
            .init_resource::<PreferencesExtraHits>()
            .add_message::<PreferencesApplied>()
            .add_message::<FloaterCommand>()
            .add_message::<ShowNotification>()
            .add_systems(
                Update,
                (
                    track_preferences_open_close,
                    guard_pref_bindings,
                    annotate_env_pinned_rows,
                    apply_preferences_filter,
                ),
            );
        app
    }

    /// Build the fixture: root → two [`TabPanel`]s → one labelled, bound row
    /// each, plus the [`PreferencesUi`] resource pointing at it all.
    fn spawn_fixture(app: &mut App, bindings: [SettingBinding; 2], labels: [&str; 2]) -> Fixture {
        let world = app.world_mut();
        let root = world.spawn((Node::default(), UiPanelShown(false))).id();
        let strip = world
            .spawn(TabStrip {
                element: "preferences-tabs",
                active: 0,
            })
            .id();
        let mut rows = [(root, root, root); 2];
        let mut tab_labels = [root; 2];
        for (index, (binding, label_text)) in bindings.into_iter().zip(labels).enumerate() {
            let button = world
                .spawn((
                    Node::default(),
                    TabButton {
                        strip,
                        index,
                        placement: TabPlacement::BlockStart,
                    },
                    ChildOf(root),
                ))
                .id();
            let tab_label = world
                .spawn((
                    Text::new("tab"),
                    ClassList::new_with_classes([TAB_LABEL_CLASS]),
                    ChildOf(button),
                ))
                .id();
            if let Some(slot) = tab_labels.get_mut(index) {
                *slot = tab_label;
            }
            let panel = world
                .spawn((Node::default(), TabPanel { strip, index }, ChildOf(root)))
                .id();
            let row = world.spawn((Node::default(), ChildOf(panel))).id();
            let label = world
                .spawn((
                    Text::new(label_text),
                    ClassList::new_with_classes([TEXT_CLASS]),
                    PrefRowLabel,
                    ChildOf(row),
                ))
                .id();
            let control = world.spawn((binding, ChildOf(row))).id();
            world.entity_mut(row).insert(PrefSearchRow { label });
            if let Some(slot) = rows.get_mut(index) {
                *slot = (row, label, control);
            }
        }
        // A stand-in filter-field entity; the filter tests write the term into
        // the state directly (the mirror system is thin glue over the field).
        let search_field = world.spawn_empty().id();
        world.insert_resource(PreferencesUi {
            root,
            tab_strip: strip,
            search_field,
        });
        Fixture {
            root,
            strip,
            rows,
            tab_labels,
        }
    }

    /// Flip the fixture's floater open or closed and run a frame.
    fn set_open(app: &mut App, root: Entity, open: bool) {
        if let Some(mut shown) = app.world_mut().entity_mut(root).get_mut::<UiPanelShown>() {
            shown.0 = open;
        }
        app.update();
    }

    /// A read-only view of the store under test.
    fn store(app: &App) -> &sl_settings::SettingsStore {
        app.world().resource::<ViewerSettings>().store()
    }

    /// Closing without OK reverts every bound setting to its open-time state:
    /// a pre-existing override is set back, a bare default is reset (not
    /// overridden with the old value).
    #[test]
    fn close_without_ok_reverts_set_back_and_reset() -> Result<(), TestError> {
        let mut app = app(|store| {
            store
                .register("Flag", SettingValue::Bool(false), "a toggle")
                .ok();
            store
                .register("Level", SettingValue::F32(10.0), "a level")
                .ok();
        });
        // "Flag" is already overridden before the floater opens; "Level" rests
        // on its default.
        app.world_mut().resource_mut::<ViewerSettings>().set(
            Scope::Global,
            "Flag",
            SettingValue::Bool(true),
        );
        let fixture = spawn_fixture(
            &mut app,
            [
                SettingBinding::global("Flag"),
                SettingBinding::global("Level"),
            ],
            ["Show property lines", "Mini-map opacity"],
        );
        set_open(&mut app, fixture.root, true);

        // Edit both while open (as the live binding observers would).
        {
            let mut settings = app.world_mut().resource_mut::<ViewerSettings>();
            settings.set(Scope::Global, "Flag", SettingValue::Bool(false));
            settings.set(Scope::Global, "Level", SettingValue::F32(55.0));
        }
        set_open(&mut app, fixture.root, false);

        assert_eq!(
            store(&app).get_override(Scope::Global, "Flag"),
            Some(&SettingValue::Bool(true)),
            "a pre-existing override is set back"
        );
        assert_eq!(
            store(&app).get_override(Scope::Global, "Level"),
            None,
            "a setting that rested on its default is reset, not re-overridden"
        );
        assert!((store(&app).get_f32("Level")? - 10.0).abs() < 1.0e-4);
        Ok(())
    }

    /// A **widgetless** binding marker inside a `Display::None` container —
    /// the alerts tab's snapshot markers for its virtualized popup list —
    /// participates in the open-edge snapshot exactly like a live widget: an
    /// account-scope suppression written while the floater is open is
    /// reverted by a close without OK.
    #[test]
    fn hidden_widgetless_markers_participate_in_the_snapshot() -> Result<(), TestError> {
        let mut app = app(|store| {
            store
                .register("SomePopup", SettingValue::Bool(true), "show")
                .ok();
        });
        app.world_mut()
            .resource_mut::<ViewerSettings>()
            .mark_account_loaded_for_test();
        let fixture = spawn_fixture(
            &mut app,
            [
                SettingBinding::global("SomePopup"),
                SettingBinding::global("SomePopup"),
            ],
            ["row a", "row b"],
        );
        // The alerts-tab shape: a hidden container under the floater holding a
        // bare (Node, SettingBinding) marker — no widget components at all.
        let hidden = app
            .world_mut()
            .spawn((
                Node {
                    display: Display::None,
                    ..Default::default()
                },
                ChildOf(fixture.root),
            ))
            .id();
        app.world_mut().spawn((
            Node::default(),
            SettingBinding::account("SomePopup"),
            ChildOf(hidden),
        ));
        set_open(&mut app, fixture.root, true);
        // The list's checkbox write while open: an account-scope suppression.
        app.world_mut()
            .resource_mut::<ViewerSettings>()
            .set_account("SomePopup", SettingValue::Bool(false));
        set_open(&mut app, fixture.root, false);
        assert_eq!(
            store(&app).get_override(Scope::Account, "SomePopup"),
            None,
            "the close-without-OK revert reaches the marker's setting"
        );
        Ok(())
    }

    /// OK re-snapshots and saves: the close that follows reverts nothing, a
    /// later open + cancel reverts to the OK'd values, and the per-tab apply
    /// hook fires exactly once.
    #[test]
    fn ok_persists_and_resnapshots() -> Result<(), TestError> {
        let mut app = app(|store| {
            store
                .register("Level", SettingValue::F32(10.0), "a level")
                .ok();
            store
                .register("Flag", SettingValue::Bool(false), "a toggle")
                .ok();
        });
        let fixture = spawn_fixture(
            &mut app,
            [
                SettingBinding::global("Level"),
                SettingBinding::global("Flag"),
            ],
            ["Mini-map opacity", "Show property lines"],
        );
        let ok_button = {
            let mut entity = app.world_mut().spawn_empty();
            entity.observe(on_preferences_ok);
            entity.id()
        };
        set_open(&mut app, fixture.root, true);
        app.world_mut().resource_mut::<ViewerSettings>().set(
            Scope::Global,
            "Level",
            SettingValue::F32(55.0),
        );
        app.world_mut().trigger(Activate {
            entity: ok_button,
            button: None,
        });
        app.update();
        assert_eq!(
            app.world()
                .resource::<Messages<PreferencesApplied>>()
                .iter_current_update_messages()
                .count(),
            1,
            "the apply hook fires once per OK"
        );
        // The close that follows OK (here: the manual flip) must not revert.
        set_open(&mut app, fixture.root, false);
        assert!((store(&app).get_f32("Level")? - 55.0).abs() < 1.0e-4);

        // A later open + close without edits is a clean no-op too.
        set_open(&mut app, fixture.root, true);
        set_open(&mut app, fixture.root, false);
        assert!((store(&app).get_f32("Level")? - 55.0).abs() < 1.0e-4);
        Ok(())
    }

    /// Cancel routes through the shared close edge: the observer only writes
    /// the close command, and the revert happens when the panel actually
    /// hides.
    #[test]
    fn cancel_requests_close() -> Result<(), TestError> {
        let mut app = app(|store| {
            store
                .register("Flag", SettingValue::Bool(false), "a toggle")
                .ok();
            store
                .register("Level", SettingValue::F32(1.0), "a level")
                .ok();
        });
        let fixture = spawn_fixture(
            &mut app,
            [
                SettingBinding::global("Flag"),
                SettingBinding::global("Level"),
            ],
            ["a", "b"],
        );
        let cancel_button = {
            let mut entity = app.world_mut().spawn_empty();
            entity.observe(on_preferences_cancel);
            entity.id()
        };
        set_open(&mut app, fixture.root, true);
        app.world_mut().trigger(Activate {
            entity: cancel_button,
            button: None,
        });
        app.update();
        let close_requested = app
            .world()
            .resource::<Messages<FloaterCommand>>()
            .iter_current_update_messages()
            .any(|command| command.floater == fixture.root);
        assert!(close_requested, "cancel asks the floater manager to close");
        Ok(())
    }

    /// A control bound to a per-avatar setting is disabled until the account
    /// scope loads, then enabled.
    #[test]
    fn account_rows_disabled_until_login() -> Result<(), TestError> {
        let mut app = app(|store| {
            store
                .register("PerAvatar", SettingValue::Bool(false), "an account toggle")
                .ok();
            store
                .register("Machine", SettingValue::Bool(false), "a global toggle")
                .ok();
        });
        let fixture = spawn_fixture(
            &mut app,
            [
                SettingBinding::account("PerAvatar"),
                SettingBinding::global("Machine"),
            ],
            ["a", "b"],
        );
        app.update();
        let (_, _, account_control) = fixture.rows[0];
        let (_, _, global_control) = fixture.rows[1];
        assert!(
            app.world()
                .entity(account_control)
                .contains::<InteractionDisabled>(),
            "an account-bound control is guarded pre-login"
        );
        assert!(
            !app.world()
                .entity(global_control)
                .contains::<InteractionDisabled>(),
            "a global-bound control is never guarded"
        );
        app.world_mut()
            .resource_mut::<ViewerSettings>()
            .mark_account_loaded_for_test();
        app.update();
        assert!(
            !app.world()
                .entity(account_control)
                .contains::<InteractionDisabled>(),
            "the guard lifts once the account scope has loaded"
        );
        Ok(())
    }

    /// A control whose setting only acts under another switch is greyed while
    /// that switch is off, and live again once it is on.
    #[test]
    fn a_dependent_row_follows_its_switch() -> Result<(), TestError> {
        use crate::incoming_im::{SETTING_FLASH_ON_MESSAGE, SETTING_FLASH_ON_OBJECT_IM};
        let mut app = app(|store| {
            store
                .register(
                    SETTING_FLASH_ON_MESSAGE,
                    SettingValue::Bool(false),
                    "switch",
                )
                .ok();
            store
                .register(
                    SETTING_FLASH_ON_OBJECT_IM,
                    SettingValue::Bool(true),
                    "dependent",
                )
                .ok();
        });
        let fixture = spawn_fixture(
            &mut app,
            [
                SettingBinding::global(SETTING_FLASH_ON_MESSAGE),
                SettingBinding::global(SETTING_FLASH_ON_OBJECT_IM),
            ],
            ["a", "b"],
        );
        app.update();
        let (_, _, switch_control) = fixture.rows[0];
        let (_, _, dependent_control) = fixture.rows[1];
        let disabled = |app: &App, control: Entity| {
            app.world()
                .entity(control)
                .contains::<InteractionDisabled>()
        };
        assert!(
            disabled(&app, dependent_control),
            "greyed while the switch is off"
        );
        assert!(
            !disabled(&app, switch_control),
            "the switch itself stays live"
        );
        app.world_mut().resource_mut::<ViewerSettings>().set(
            Scope::Global,
            SETTING_FLASH_ON_MESSAGE,
            SettingValue::Bool(true),
        );
        app.update();
        assert!(
            !disabled(&app, dependent_control),
            "live once the switch is on"
        );
        Ok(())
    }

    /// A setting an environment knob holds for the session has its control
    /// disabled — the defect this guards against is a checkbox that moves and
    /// changes nothing — and its row gains a notice naming the variable.
    #[test]
    fn env_pinned_rows_are_disabled_and_say_why() -> Result<(), TestError> {
        let mut app = app(|store| {
            store
                .register("RenderGlow", SettingValue::Bool(true), "the glow pass")
                .ok();
            store
                .register("RenderExposure", SettingValue::F32(1.0), "the exposure")
                .ok();
        });
        let mut pins = EnvPinnedSettings::default();
        pins.pin("RenderGlow", "SL_VIEWER_DISABLE_GLOW", "1", PinKind::Live);
        app.insert_resource(pins);
        let fixture = spawn_fixture(
            &mut app,
            [
                SettingBinding::global("RenderGlow"),
                SettingBinding::global("RenderExposure"),
            ],
            ["glow", "exposure"],
        );
        app.update();
        let (pinned_row, _, pinned_control) = fixture.rows[0];
        let (free_row, _, free_control) = fixture.rows[1];
        assert!(
            app.world()
                .entity(pinned_control)
                .contains::<InteractionDisabled>(),
            "a control an environment knob overrides is disabled",
        );
        assert!(
            !app.world()
                .entity(free_control)
                .contains::<InteractionDisabled>(),
            "a control nothing overrides is untouched",
        );
        assert!(
            app.world()
                .entity(pinned_row)
                .contains::<EnvPinNoticeShown>(),
            "the pinned row carries its notice",
        );
        assert!(
            !app.world().entity(free_row).contains::<EnvPinNoticeShown>(),
            "the unpinned row does not",
        );
        let named = app
            .world()
            .entity(pinned_row)
            .get::<Children>()
            .is_some_and(|children| {
                children.iter().any(|child| {
                    app.world()
                        .entity(child)
                        .get::<Text>()
                        .is_some_and(|text| text.0 == "SL_VIEWER_DISABLE_GLOW")
                })
            });
        assert!(named, "the notice names the variable that took the setting");
        Ok(())
    }

    /// The notice is written once: a second frame does not stack a second copy
    /// onto the row.
    #[test]
    fn the_env_pin_notice_is_written_once() -> Result<(), TestError> {
        let mut app = app(|store| {
            store
                .register("RenderGlow", SettingValue::Bool(true), "the glow pass")
                .ok();
            store
                .register("RenderExposure", SettingValue::F32(1.0), "the exposure")
                .ok();
        });
        let mut pins = EnvPinnedSettings::default();
        pins.pin("RenderGlow", "SL_VIEWER_DISABLE_GLOW", "1", PinKind::Live);
        app.insert_resource(pins);
        let fixture = spawn_fixture(
            &mut app,
            [
                SettingBinding::global("RenderGlow"),
                SettingBinding::global("RenderExposure"),
            ],
            ["glow", "exposure"],
        );
        app.update();
        let after_one = app
            .world()
            .entity(fixture.rows[0].0)
            .get::<Children>()
            .map_or(0, Children::len);
        app.update();
        app.update();
        let after_three = app
            .world()
            .entity(fixture.rows[0].0)
            .get::<Children>()
            .map_or(0, Children::len);
        assert_eq!(after_one, after_three, "the notice is not re-appended");
        Ok(())
    }

    /// A **seed** pin says so without taking the control away: the preference
    /// still works, it simply is not what the run started with.
    #[test]
    fn a_seed_pin_annotates_but_does_not_disable() -> Result<(), TestError> {
        let mut app = app(|store| {
            store
                .register(
                    "UiSkin",
                    SettingValue::String("graphite".to_owned()),
                    "skin",
                )
                .ok();
            store
                .register("RenderExposure", SettingValue::F32(1.0), "the exposure")
                .ok();
        });
        let mut pins = EnvPinnedSettings::default();
        pins.pin("UiSkin", "SL_VIEWER_SKIN", "azure", PinKind::Seed);
        app.insert_resource(pins);
        let fixture = spawn_fixture(
            &mut app,
            [
                SettingBinding::global("UiSkin"),
                SettingBinding::global("RenderExposure"),
            ],
            ["skin", "exposure"],
        );
        app.update();
        let (seeded_row, _, seeded_control) = fixture.rows[0];
        assert!(
            !app.world()
                .entity(seeded_control)
                .contains::<InteractionDisabled>(),
            "a seed only starts the value; the control still works",
        );
        assert!(
            app.world()
                .entity(seeded_row)
                .contains::<EnvPinNoticeShown>(),
            "but the row still says where the run started",
        );
        Ok(())
    }

    /// The account guard and an environment pin do not fight over the same
    /// control: once the account scope loads, a pinned account-bound control
    /// stays disabled rather than being re-enabled by the guard half.
    #[test]
    fn an_env_pin_outlives_the_account_guard() -> Result<(), TestError> {
        let mut app = app(|store| {
            store
                .register("PerAvatar", SettingValue::Bool(false), "an account toggle")
                .ok();
            store
                .register("Machine", SettingValue::Bool(false), "a global toggle")
                .ok();
        });
        let mut pins = EnvPinnedSettings::default();
        pins.pin("PerAvatar", "SL_VIEWER_SOMETHING", "1", PinKind::Live);
        app.insert_resource(pins);
        let fixture = spawn_fixture(
            &mut app,
            [
                SettingBinding::account("PerAvatar"),
                SettingBinding::global("Machine"),
            ],
            ["a", "b"],
        );
        app.update();
        let (_, _, account_control) = fixture.rows[0];
        app.world_mut()
            .resource_mut::<ViewerSettings>()
            .mark_account_loaded_for_test();
        app.update();
        assert!(
            app.world()
                .entity(account_control)
                .contains::<InteractionDisabled>(),
            "the pin keeps the control disabled after the account guard lifts",
        );
        Ok(())
    }

    /// A restart-scoped row of the given kind over `binding`, as
    /// [`super::require_restart`] would mark it.
    fn restart_row(binding: &SettingBinding, notice: RestartNotice) -> RestartRequired {
        RestartRequired {
            notice,
            scope: binding.scope(),
            name: binding.name().to_owned(),
        }
    }

    /// A commit owes one notice per distinct kind among the restart-scoped
    /// settings it changed, sorted: two changed generic rows raise one generic
    /// notice, an untouched row raises none, and a change made and undone
    /// before OK raises none either.
    #[test]
    fn a_commit_owes_one_notice_per_changed_kind() {
        let mut store = SettingsStore::new();
        for name in ["Proxy", "Mirror", "CacheSize", "CacheLocation"] {
            store
                .register(name, SettingValue::U32(0), "a restart-scoped knob")
                .ok();
        }
        let rows = [
            restart_row(&SettingBinding::global("Proxy"), RestartNotice::Proxy),
            restart_row(&SettingBinding::global("Mirror"), RestartNotice::Setting),
            restart_row(&SettingBinding::global("CacheSize"), RestartNotice::Setting),
            restart_row(
                &SettingBinding::global("CacheLocation"),
                RestartNotice::CacheLocation,
            ),
        ];
        // The open-time snapshot: CacheSize already carried an override.
        let snapshot: HashMap<(Scope, String), Option<SettingValue>> = [
            ((Scope::Global, "Proxy".to_owned()), None),
            ((Scope::Global, "Mirror".to_owned()), None),
            (
                (Scope::Global, "CacheSize".to_owned()),
                Some(SettingValue::U32(7)),
            ),
            ((Scope::Global, "CacheLocation".to_owned()), None),
        ]
        .into_iter()
        .collect();
        store
            .set(Scope::Global, "CacheSize", SettingValue::U32(7))
            .ok();
        assert_eq!(
            pending_restart_notices(&snapshot, &store, &rows),
            vec![],
            "nothing changed since the window opened"
        );

        // Change the proxy and both generic rows (the mirror after the cache,
        // so the order of the rows is not the order of the result).
        store.set(Scope::Global, "Proxy", SettingValue::U32(1)).ok();
        store
            .set(Scope::Global, "CacheSize", SettingValue::U32(9))
            .ok();
        store
            .set(Scope::Global, "Mirror", SettingValue::U32(2))
            .ok();
        assert_eq!(
            pending_restart_notices(&snapshot, &store, &rows),
            vec![RestartNotice::Proxy, RestartNotice::Setting],
            "one notice per kind, the location row untouched"
        );

        // Put every one of them back the way it was: nothing is owed.
        assert!(store.reset(Scope::Global, "Proxy"));
        assert!(store.reset(Scope::Global, "Mirror"));
        store
            .set(Scope::Global, "CacheSize", SettingValue::U32(7))
            .ok();
        assert_eq!(
            pending_restart_notices(&snapshot, &store, &rows),
            vec![],
            "a change undone before OK owes no notice"
        );
    }

    /// Every notice names a catalogue template with a one-button form — which
    /// `TemplateRef` checks at compile time; this pins the mapping itself.
    #[test]
    fn restart_notices_raise_the_reference_templates() {
        assert_eq!(
            RestartNotice::Proxy.template().name(),
            "ChangeProxySettings"
        );
        assert_eq!(
            RestartNotice::CacheLocation.template().name(),
            "CacheWillBeMoved"
        );
        assert_eq!(
            RestartNotice::Setting.template().name(),
            "ChangeDeferredDebugSetting"
        );
    }

    /// The templates OK wrote this frame.
    fn shown_templates(app: &App) -> Vec<&'static str> {
        app.world()
            .resource::<Messages<ShowNotification>>()
            .iter_current_update_messages()
            .map(|show| show.template)
            .collect()
    }

    /// OK raises a restart-scoped row's notice when it commits a change to the
    /// row's setting, and only then: an OK that changes only an ordinary row
    /// raises nothing, and neither does a Cancel that throws a change away.
    #[test]
    fn ok_raises_the_notice_of_a_changed_restart_row() {
        let mut app = app(|store| {
            store
                .register("HttpProxy", SettingValue::String(String::new()), "proxy")
                .ok();
            store
                .register("Flag", SettingValue::Bool(false), "a toggle")
                .ok();
        });
        let proxy = SettingBinding::global("HttpProxy");
        let fixture = spawn_fixture(
            &mut app,
            [proxy.clone(), SettingBinding::global("Flag")],
            ["HTTP proxy", "Show property lines"],
        );
        let (proxy_row, _, _) = fixture.rows[0];
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let mut commands = Commands::new(&mut queue, app.world());
        super::require_restart(
            &mut commands,
            proxy_row,
            &proxy,
            RestartNotice::Proxy,
            super::FONT,
        );
        queue.apply(app.world_mut());
        let ok_button = {
            let mut entity = app.world_mut().spawn_empty();
            entity.observe(on_preferences_ok);
            entity.id()
        };
        let press_ok = |app: &mut App| {
            app.world_mut().trigger(Activate {
                entity: ok_button,
                button: None,
            });
            app.update();
        };

        // An OK that changes only the ordinary row.
        set_open(&mut app, fixture.root, true);
        app.world_mut().resource_mut::<ViewerSettings>().set(
            Scope::Global,
            "Flag",
            SettingValue::Bool(true),
        );
        press_ok(&mut app);
        assert_eq!(shown_templates(&app), Vec::<&str>::new());
        set_open(&mut app, fixture.root, false);

        // A Cancel that throws a proxy change away.
        set_open(&mut app, fixture.root, true);
        app.world_mut().resource_mut::<ViewerSettings>().set(
            Scope::Global,
            "HttpProxy",
            SettingValue::String("127.0.0.1:8888".to_owned()),
        );
        set_open(&mut app, fixture.root, false);
        assert_eq!(shown_templates(&app), Vec::<&str>::new());

        // An OK that commits it.
        set_open(&mut app, fixture.root, true);
        app.world_mut().resource_mut::<ViewerSettings>().set(
            Scope::Global,
            "HttpProxy",
            SettingValue::String("127.0.0.1:8888".to_owned()),
        );
        press_ok(&mut app);
        assert_eq!(shown_templates(&app), vec!["ChangeProxySettings"]);
    }

    /// The filter matches a restart-scoped row on its note as well as its
    /// label, so searching for the note's words finds every such row — what
    /// carrying the phrase in the label used to give.
    #[test]
    fn filter_matches_a_restart_note() -> Result<(), TestError> {
        let mut app = app(|store| {
            store
                .register("Flag", SettingValue::Bool(false), "a toggle")
                .ok();
            store
                .register("Mirror", SettingValue::U32(512), "a resolution")
                .ok();
        });
        let mirror = SettingBinding::global("Mirror");
        let fixture = spawn_fixture(
            &mut app,
            [SettingBinding::global("Flag"), mirror.clone()],
            ["Show property lines", "Mirror resolution"],
        );
        let (plain_row, _, _) = fixture.rows[0];
        let (restart_row, _, _) = fixture.rows[1];
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let mut commands = Commands::new(&mut queue, app.world());
        super::require_restart(
            &mut commands,
            restart_row,
            &mirror,
            RestartNotice::Setting,
            super::FONT,
        );
        queue.apply(app.world_mut());
        // No locale bundle in this world: write the note's resolved text the
        // way `Translated` would.
        let note = app
            .world_mut()
            .query_filtered::<Entity, With<PrefRestartNote>>()
            .single(app.world())?;
        app.world_mut()
            .entity_mut(note)
            .insert(Text::new("Takes effect after a restart"));
        set_open(&mut app, fixture.root, true);
        app.world_mut().resource_mut::<PreferencesState>().filter = "restart".to_owned();
        app.update();

        let display = |row: Entity| app.world().entity(row).get::<Node>().map(|n| n.display);
        assert_eq!(
            display(restart_row),
            Some(Display::Flex),
            "the note matches"
        );
        assert_eq!(
            display(plain_row),
            Some(Display::None),
            "a row with neither a matching label nor a note collapses"
        );
        Ok(())
    }

    /// A filter term hides the rows that do not match, highlights the labels
    /// that do, and jumps the strip to the first tab that still has a hit.
    #[test]
    fn filter_hides_highlights_and_selects_matching_tab() -> Result<(), TestError> {
        let mut app = app(|store| {
            store
                .register("Flag", SettingValue::Bool(false), "a toggle")
                .ok();
            store
                .register("Level", SettingValue::F32(1.0), "a level")
                .ok();
        });
        let fixture = spawn_fixture(
            &mut app,
            [
                SettingBinding::global("Flag"),
                SettingBinding::global("Level"),
            ],
            ["Show property lines", "Mini-map opacity"],
        );
        set_open(&mut app, fixture.root, true);
        app.world_mut().resource_mut::<PreferencesState>().filter = "opacity".to_owned();
        app.update();

        let (miss_row, miss_label, _) = fixture.rows[0];
        let (hit_row, hit_label, _) = fixture.rows[1];
        assert_eq!(
            app.world()
                .entity(miss_row)
                .get::<Node>()
                .map(|n| n.display),
            Some(Display::None),
            "a row that does not match collapses"
        );
        assert_eq!(
            app.world().entity(hit_row).get::<Node>().map(|n| n.display),
            Some(Display::Flex),
            "a matching row stays"
        );
        // The highlight itself is the skin's (`.sk-match`); what this world
        // can see — and what the rule selects on — is the class.
        assert!(
            app.world()
                .entity(hit_label)
                .get::<ClassList>()
                .is_some_and(|classes| classes.contains(MATCH_CLASS)),
            "a matching label is highlighted"
        );
        assert!(
            !app.world()
                .entity(miss_label)
                .get::<ClassList>()
                .is_some_and(|classes| classes.contains(MATCH_CLASS)),
            "a missing label keeps the resting colour"
        );
        assert!(
            app.world()
                .entity(fixture.tab_labels[0])
                .get::<ClassList>()
                .is_some_and(|classes| classes.contains(NO_MATCH_CLASS)),
            "the tab the filter emptied is dimmed"
        );
        assert!(
            !app.world()
                .entity(fixture.tab_labels[1])
                .get::<ClassList>()
                .is_some_and(|classes| classes.contains(NO_MATCH_CLASS)),
            "the tab that still has a hit is not"
        );
        assert_eq!(
            app.world()
                .entity(fixture.strip)
                .get::<TabStrip>()
                .map(|s| s.active),
            Some(1),
            "the strip jumps to the first tab with a hit"
        );
        Ok(())
    }

    /// Clearing the term restores every row and colour; the strip stays where
    /// the filter left it (the reference's behaviour).
    #[test]
    fn clearing_filter_restores_rows() -> Result<(), TestError> {
        let mut app = app(|store| {
            store
                .register("Flag", SettingValue::Bool(false), "a toggle")
                .ok();
            store
                .register("Level", SettingValue::F32(1.0), "a level")
                .ok();
        });
        let fixture = spawn_fixture(
            &mut app,
            [
                SettingBinding::global("Flag"),
                SettingBinding::global("Level"),
            ],
            ["Show property lines", "Mini-map opacity"],
        );
        set_open(&mut app, fixture.root, true);
        app.world_mut().resource_mut::<PreferencesState>().filter = "opacity".to_owned();
        app.update();
        app.world_mut().resource_mut::<PreferencesState>().filter = String::new();
        app.update();

        for (row, label, _) in fixture.rows {
            assert_eq!(
                app.world().entity(row).get::<Node>().map(|n| n.display),
                Some(Display::Flex),
                "every row is restored"
            );
            assert!(
                !app.world()
                    .entity(label)
                    .get::<ClassList>()
                    .is_some_and(|classes| classes.contains(MATCH_CLASS)),
                "every label returns to the resting colour"
            );
        }
        for tab_label in fixture.tab_labels {
            assert!(
                !app.world()
                    .entity(tab_label)
                    .get::<ClassList>()
                    .is_some_and(|classes| classes.contains(NO_MATCH_CLASS)),
                "every tab caption is undimmed"
            );
        }
        assert_eq!(
            app.world()
                .entity(fixture.strip)
                .get::<TabStrip>()
                .map(|s| s.active),
            Some(1),
            "the selection stays where the filter left it"
        );
        Ok(())
    }
}
