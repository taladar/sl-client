//! The **reusable combo / dropdown widget** (`viewer-ui-combo-widget`): a button
//! showing the current selection that, when activated, opens a popover list of
//! named options and emits the chosen one — the reference's third `control_name`
//! control (`LLComboBox`), after the checkbox and the radio group.
//!
//! # The single source of truth
//!
//! [`ComboSelection`] on the anchor button carries the selected index and is the
//! only thing that decides the selection; the closed value text is derived from
//! it by `apply_combo_selection` (keyed off `Changed<ComboSelection>`), so an
//! external write — a panel syncing the combo to its own state — drives the same
//! visual path as a user pick, exactly as the [radio widget](crate::ui_radio)
//! does. A **user** pick additionally emits a [`ComboChanged`] message
//! (programmatic writes do not), so a consumer distinguishes "the user chose
//! this" from "we set the display".
//!
//! # Self-managed popover
//!
//! Built like the [menu](crate::menu) popups: a `bevy_ui_widgets` [`Popover`]
//! list spawned as a child of the anchor, lifted above the floaters with
//! [`GlobalZIndex`] and escaping any clipping ancestor with `OverrideClip`, its
//! rows consuming their press so an outside press falls through to the root
//! dismiss observer (`dismiss_combos_on_press`).
//!
//! Reference (Firestorm, read-only): `llcombobox`, `llfloater` popup handling.

use bevy::input_focus::tab_navigation::TabIndex;
use bevy::prelude::*;
use bevy::ui_widgets::Button;
use bevy::ui_widgets::popover::{Popover, PopoverAlign, PopoverPlacement, PopoverSide};
use bevy_flair::style::components::ClassList;

use sl_viewer_ui_core::glyph;
use sl_viewer_ui_core::i18n::Translated;
use sl_viewer_ui_core::scrollbar::{ScrollTarget, ensure_scrollbar_widget, spawn_scrollbar};
use sl_viewer_ui_core::semantic::{Expanded, Role, Semantic, sync_expanded};
use sl_viewer_ui_core::skin::COMBO_OPTION_CLASS;
use sl_viewer_ui_core::skin_palette::SkinPalette;
use sl_viewer_ui_core::ui::{UiRoot, UiScaffoldSystems, row};
use sl_viewer_ui_core::ui_font::UiFont;

/// The combo popover's z-index — above the floaters, just below the menu popups
/// ([`crate::menu`]'s `10_000`) so a menu opened over a combo still wins.
const COMBO_Z_INDEX: i32 = 9_500;

/// The skin class on the open popover.
///
/// Its **own** class, not the menu's it used to share
/// (`viewer-skin-light-surface-roles`): a drop-down list is a data surface —
/// the reference names it separately, `ComboListBgColor` against
/// `MenuDefaultBgColor` — so it takes `--list-bg` and its rows take the field
/// family's text, where a menu takes `--menu-bg` and chrome text. The flat
/// skins still make the two look alike; a skin that puts data on a light face
/// no longer has to choose between them.
const POPOVER_CLASS: &str = "sk-combo-list";

/// The skin class on a [separator](ComboRow::Separator) row's rule — the menu
/// popups' divider, which a combo popover keeps even though its *face* is a
/// list's: the shape of a drop-down is a menu's, only the colours are not.
const SEPARATOR_CLASS: &str = "sk-menu-separator";

/// The skin class for the value / option text.
///
/// One class, two surfaces: on the **anchor** it is chrome text
/// (`--text-primary`), and inside the popover
/// `.sk-combo-option .sk-build-value` re-roots it to `--field-text`, because
/// there it is sitting on a list's face rather than on a control's.
const VALUE_CLASS: &str = "sk-build-value";

/// The skin class on the combo's anchor box. Its greyed look is the skin's
/// `:disabled` rule over the `InteractionDisabled` a consumer already sets
/// (the debug-settings scope combo is one), so there is no state to mirror.
const ANCHOR_CLASS: &str = "sk-combo";

/// The skin class on one popover row. Its hover is `:hover` — a pointer hover
/// is the one state a selector reaches with no code at all, once
/// `skin::stamp_hover_state` has given the row the component that pseudo-class
/// is read from — and a row that cannot be picked carries
/// `InteractionDisabled`, which is both true and what `:disabled` selects on.
///
/// Named in `sl_viewer_ui_core::skin` rather than here because that stamp is
/// driven by the list of classes with a `:hover` rule, and a copy of the string
/// here would be a class the stamp does not know.
const OPTION_CLASS: &str = COMBO_OPTION_CLASS;

/// Everything a combo is built from — a struct so the knobs read at the call
/// site, mirroring [`crate::ui_radio::RadioSpec`].
#[derive(Debug, Clone)]
pub struct ComboSpec<'labels> {
    /// The element id the combo reports in [`ComboChanged`] and the prefix of its
    /// nodes' [`Name`]s.
    pub element: &'static str,
    /// The option labels, in order; their count is the number of options.
    pub labels: &'labels [String],
    /// The initially-selected option, clamped into range.
    pub active: usize,
    /// The combo's focus stop.
    pub tab_index: i32,
    /// The label font size, in logical pixels.
    pub font_size: f32,
    /// Whether [`labels`](Self::labels) are Fluent **keys** to translate (real
    /// UI) rather than literal display text (the gallery / tests).
    pub translate_labels: bool,
}

impl ComboSpec<'_> {
    /// The clamped active index, so a combo is never spawned with nothing shown.
    fn resolved_active(&self) -> usize {
        self.active.min(self.labels.len().saturating_sub(1))
    }
}

/// What one row of a combo's list *is* — the reference's per-item enabled flag
/// (`LLScrollListItem::setEnabled`, driven by
/// `FloaterQuickPrefs::setDefaultPresetsEnabled`) and its separator rows
/// (`LLComboBox::addSeparator`).
///
/// A [`Disabled`](Self::Disabled) row is the one that makes this worth a type
/// rather than a filter: the environment combos *show* "Region default" as the
/// current selection while refusing to let the user pick it, so a row that
/// cannot be chosen still has to be able to be displayed. Dropping such rows
/// from the list instead would leave the combo with nothing to show for a state
/// it is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ComboRow {
    /// An ordinary option: hoverable, and picking it moves the selection.
    #[default]
    Selectable,
    /// Shown (and selectable *programmatically*, so it can display a state) but
    /// greyed and inert under the pointer.
    Disabled,
    /// A divider between groups of options. Draws a rule, shows no label, and
    /// takes an index like any other row so a selection index means the same
    /// thing whether or not separators are present.
    Separator,
}

impl ComboRow {
    /// Whether a **user** may pick this row.
    #[must_use]
    pub const fn is_selectable(self) -> bool {
        matches!(self, Self::Selectable)
    }
}

/// Per-row states for a combo's options, in option order — absent, or shorter
/// than the label list, means [`ComboRow::Selectable`] for the rows it does not
/// cover.
///
/// Held on the anchor beside the option labels, and replaced wholesale by
/// [`SetComboOptions`] so the labels and the states can never disagree about
/// which row index is a separator.
#[derive(Component, Debug, Clone, Default, PartialEq, Eq)]
pub struct ComboRowStates(pub Vec<ComboRow>);

impl ComboRowStates {
    /// The state of row `index` — [`ComboRow::Selectable`] past the end.
    #[must_use]
    pub fn get(&self, index: usize) -> ComboRow {
        self.0.get(index).copied().unwrap_or_default()
    }
}

/// A combo's state: which option is selected. The **single source of truth**;
/// the closed value text is derived from it.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct ComboSelection {
    /// The element id this combo reports in [`ComboChanged`].
    pub element: &'static str,
    /// The index of the selected option.
    pub active: usize,
}

/// The combo's option labels, held on the anchor so the popover can be built (and
/// the value text resolved) from the one place.
#[derive(Component, Debug, Clone)]
struct ComboOptions {
    /// The option labels (Fluent keys when `translate`).
    labels: Vec<String>,
    /// Whether the labels are Fluent keys.
    translate: bool,
    /// The option font size.
    font_size: f32,
}

/// The anchor button's value-text node, rewritten by `apply_combo_selection`.
#[derive(Component, Debug, Clone, Copy)]
struct ComboValueText;

/// An open popover, naming the combo it belongs to so it can be found and closed.
#[derive(Component, Debug, Clone, Copy)]
struct ComboPopover {
    /// The anchor combo.
    combo: Entity,
}

/// One popover row, naming its combo and option index.
#[derive(Component, Debug, Clone, Copy)]
struct ComboOption {
    /// The anchor combo.
    combo: Entity,
    /// This row's option index.
    index: usize,
}

/// Ask a combo to replace its option labels in place — for a list that
/// re-enumerates while visible (the preferences audio tab's output-device
/// list). Applied by `apply_set_combo_options`: an equal list is a no-op,
/// the closed value text re-resolves, an out-of-range selection clamps, and
/// the update is **deferred while that combo's popover is open** so the rows
/// are never yanked out from under the pointer — it is re-queued each frame
/// until the list closes, rather than dropped, so a sender that publishes only
/// on a change does not lose its one update. The anchor itself is never
/// respawned (the build-once rule); the popover always rebuilds from
/// `ComboOptions` on open, so the next open shows the new list.
#[derive(Message, Debug, Clone)]
pub struct SetComboOptions {
    /// The anchor combo entity.
    pub combo: Entity,
    /// The new option labels, in order (Fluent keys where the combo
    /// translates; a key no bundle defines renders as itself).
    pub labels: Vec<String>,
    /// The new per-row states, in order — empty for a list of ordinary options.
    /// Carried in the same message as the labels on purpose: a separator whose
    /// index no longer matches its label is a row the user can click by mistake.
    pub rows: Vec<ComboRow>,
}

impl SetComboOptions {
    /// A plain list of ordinary selectable options — every combo but the
    /// environment ones.
    #[must_use]
    pub const fn new(combo: Entity, labels: Vec<String>) -> Self {
        Self {
            combo,
            labels,
            rows: Vec::new(),
        }
    }
}

/// Emitted when the **user** picks a different option (not on a programmatic
/// [`ComboSelection`] write) — the consumer's signal that a choice was made.
#[derive(Message, Debug, Clone, Copy)]
pub struct ComboChanged {
    /// The anchor combo entity, so a consumer that hosts several combos tells
    /// them apart (and can read its [`ComboSelection`] for the element id).
    pub combo: Entity,
    /// The newly-selected option index.
    pub active: usize,
}

/// The plugin the viewer (and the gallery) adds for the combo widget: the
/// selection reconcile, the [`ComboChanged`] message, and the root dismiss
/// observer. A no-op where nothing matches, so adding it is always safe.
#[derive(Debug, Clone, Copy, Default)]
pub struct ComboWidgetPlugin;

impl Plugin for ComboWidgetPlugin {
    /// Register the reconcile system, the change message, and the outside-press
    /// dismiss observer.
    fn build(&self, app: &mut App) {
        // So the widget crate stands alone in its own tests; idempotent, and
        // the viewer's scaffold installs the same thing.
        sl_viewer_ui_core::ui::install_ui_pointer_claim(app);
        // A long list's bar stays hidden without it.
        ensure_scrollbar_widget(app);
        app.add_message::<ComboChanged>()
            .add_message::<SetComboOptions>()
            .add_systems(
                Update,
                (apply_set_combo_options, apply_combo_selection)
                    .chain()
                    .in_set(ComboSystems::Apply),
            )
            .add_systems(PostUpdate, mark_open_combos)
            .add_systems(
                Startup,
                attach_combo_dismiss.after(UiScaffoldSystems::SpawnRoot),
            );
    }
}

/// Keep [`Expanded`] on each combo exactly while its list is open.
///
/// Does nothing on a frame where no list opened or closed, which is nearly
/// every frame.
fn mark_open_combos(
    opened: Query<(), Added<ComboPopover>>,
    mut closed: RemovedComponents<ComboPopover>,
    popovers: Query<&ComboPopover>,
    combos: Query<(Entity, Has<Expanded>), With<ComboSelection>>,
    mut commands: Commands,
) {
    let closed_any = closed.read().count() > 0;
    if opened.is_empty() && !closed_any {
        return;
    }
    for (combo, expanded) in &combos {
        let open = popovers.iter().any(|popover| popover.combo == combo);
        sync_expanded(&mut commands, combo, open, expanded);
    }
}

/// Spawn a combo under `parent`: a bordered value button that opens a popover
/// list of options. Returns the anchor button entity, which carries
/// [`ComboSelection`] (the source of truth a consumer reads / writes) and a
/// [`ComboChanged`] on each user pick.
pub fn spawn_combo(commands: &mut Commands, parent: Entity, spec: &ComboSpec) -> Entity {
    spawn_combo_named(commands, parent, spec, None)
}

/// [`spawn_combo`] for a combo whose entries cannot name it — a jump list
/// whose prompt is a placeholder, whose entries are the document's own words:
/// a screen reader says the Fluent key `name_key`'s text, then the entry.
pub fn spawn_named_combo(
    commands: &mut Commands,
    parent: Entity,
    spec: &ComboSpec,
    name_key: &'static str,
) -> Entity {
    spawn_combo_named(commands, parent, spec, Some(name_key))
}

/// The combo [`spawn_combo`] and [`spawn_named_combo`] build, named by its
/// entry or by `name_key`.
fn spawn_combo_named(
    commands: &mut Commands,
    parent: Entity,
    spec: &ComboSpec,
    name_key: Option<&'static str>,
) -> Entity {
    let active = spec.resolved_active();
    let anchor = commands
        .spawn((
            Button,
            TabIndex(spec.tab_index),
            Node {
                align_items: AlignItems::Center,
                justify_content: JustifyContent::SpaceBetween,
                padding: UiRect::axes(Val::Px(8.0), Val::Px(2.0)),
                border: UiRect::all(Val::Px(1.0)),
                min_width: Val::Px(96.0),
                column_gap: Val::Px(8.0),
                ..row(Val::ZERO)
            },
            ClassList::new_with_classes([ANCHOR_CLASS]),
            ComboSelection {
                element: spec.element,
                active,
            },
            ComboOptions {
                labels: spec.labels.to_vec(),
                translate: spec.translate_labels,
                font_size: spec.font_size,
            },
            Pickable::default(),
            Name::new(format!("{}:combo", spec.element)),
            ChildOf(parent),
        ))
        .observe(toggle_combo_popover)
        .id();

    // The value text; its content is reconciled from the selection.
    let value = commands
        .spawn((
            Text::default(),
            UiFont::Sans.at(spec.font_size),
            ClassList::new_with_classes([VALUE_CLASS]),
            ComboValueText,
            Pickable::IGNORE,
            Name::new(format!("{}:combo-value", spec.element)),
            ChildOf(anchor),
        ))
        .id();
    seed_value_text(commands, value, spec, active);
    // Named by what it shows — a combo has no caption of its own; the label
    // beside it in a form row is a separate node.
    let semantic = Semantic::new(Role::Combobox).value_from(value);
    commands.entity(anchor).insert(match name_key {
        Some(key) => semantic.name_key(key),
        None => semantic,
    });

    commands.spawn((
        // The arrow is the skin's `glyph::DROP_DOWN` mark. It wears the same
        // class as the value text, so it greys with the anchor through
        // `.sk-combo:disabled .sk-build-value` — the mark inherits its host's
        // colour.
        glyph::glyph_host(
            glyph::DROP_DOWN,
            UiFont::Sans.at(spec.font_size),
            [VALUE_CLASS],
        ),
        Name::new(format!("{}:combo-arrow", spec.element)),
        ChildOf(anchor),
    ));

    anchor
}

/// Seed a value-text node to the active option — a `Translated` for a translated
/// combo, the literal label otherwise.
fn seed_value_text(commands: &mut Commands, value: Entity, spec: &ComboSpec, active: usize) {
    if let Some(label) = spec.labels.get(active) {
        if spec.translate_labels {
            commands
                .entity(value)
                .insert(Translated::new(label.clone()));
        } else {
            commands.entity(value).insert(Text::new(label.clone()));
        }
    }
}

/// Toggle the combo's popover: close it if open, else open a fresh one. Consumes
/// the press so opening does not immediately trip the root dismiss observer.
fn toggle_combo_popover(
    mut press: On<PointerPress>,
    anchors: Query<(&ComboOptions, Option<&ComboRowStates>)>,
    disabled: Query<(), With<bevy::ui::InteractionDisabled>>,
    popovers: Query<(Entity, &ComboPopover)>,
    mut claim: ResMut<sl_viewer_ui_core::ui::UiPointerClaim>,
    mut commands: Commands,
) {
    if press.button != PointerButton::Primary {
        return;
    }
    // The open/close decision, logged for `viewer-combo-stops-opening` — a combo
    // that stops dropping down has exactly four possible causes, and this line
    // says which: it is disabled, one of its popovers is still open (so the
    // press closes rather than opens), it has no options to list, or none of
    // those and the popover is being built but not seen. Absent the line
    // entirely, the press never reached the combo at all. `debug!`, so it costs
    // nothing until asked for with
    // `RUST_LOG=sl_viewer_ui_widgets::ui_combo=debug`.
    tracing::debug!(
        anchor = ?press.entity,
        disabled = disabled.contains(press.entity),
        open_popovers = popovers.iter().count(),
        mine_open = popovers.iter().any(|(_entity, marker)| marker.combo == press.entity),
        options = anchors.get(press.entity).map(|(options, _rows)| options.labels.len()).ok(),
        "combo press"
    );
    // A disabled combo does not open — it consumes the press so the click lands
    // nowhere, but changes nothing (the reference's disabled-control behaviour).
    if disabled.contains(press.entity) {
        press.propagate(false);
        return;
    }
    press.propagate(false);
    claim.claim();
    let anchor = press.entity;
    // Close any popover already open (for this or any other combo).
    let mut had_open = false;
    for (popover, marker) in &popovers {
        if marker.combo == anchor {
            had_open = true;
        }
        commands.entity(popover).despawn();
    }
    if had_open {
        return;
    }
    let Ok((options, states)) = anchors.get(anchor) else {
        return;
    };
    tracing::debug!(rows = options.labels.len(), "building a combo popover");
    build_combo_popover(&mut commands, anchor, options, states);
}

/// Build the popover list of option rows anchored to `anchor`.
fn build_combo_popover(
    commands: &mut Commands,
    anchor: Entity,
    options: &ComboOptions,
    states: Option<&ComboRowStates>,
) {
    let popup = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                padding: UiRect::all(Val::Px(2.0)),
                border: UiRect::all(Val::Px(1.0)),
                min_width: Val::Px(96.0),
                align_items: AlignItems::Start,
                flex_direction: FlexDirection::Column,
                ..Default::default()
            },
            Popover {
                positions: vec![
                    PopoverPlacement {
                        side: PopoverSide::Bottom,
                        align: PopoverAlign::Start,
                        gap: 0.0,
                    },
                    PopoverPlacement {
                        side: PopoverSide::Top,
                        align: PopoverAlign::Start,
                        gap: 0.0,
                    },
                    // End-aligned fallbacks: a list wider than its combo, on a
                    // combo at a window's trailing edge (the Quick Preferences
                    // panel anchors itself to the bottom-right corner), would
                    // otherwise run past the edge of the screen.
                    PopoverPlacement {
                        side: PopoverSide::Bottom,
                        align: PopoverAlign::End,
                        gap: 0.0,
                    },
                    PopoverPlacement {
                        side: PopoverSide::Top,
                        align: PopoverAlign::End,
                        gap: 0.0,
                    },
                ],
                window_margin: 4.0,
            },
            // No `BackgroundColor`: `--list-bg` is a class-only role with no
            // palette field to pre-load from, and `bevy_flair` inserts the
            // component itself (as it does for the radio's disc). A popover is
            // opened by a click, long after the sheet has loaded.
            BorderColor::all(SkinPalette::default().surface_border),
            ClassList::new_with_classes([POPOVER_CLASS]),
            GlobalZIndex(COMBO_Z_INDEX),
            // Escape a clipping ancestor (the build floater's content slot) so the
            // popover draws and clicks in full past the floater edge — the menu
            // popups' trick.
            OverrideClip,
            ComboPopover { combo: anchor },
            Semantic::new(Role::List),
            Pickable::default(),
            Name::new("combo-popover"),
            ChildOf(anchor),
        ))
        .id();
    let rows = if options.labels.len() > LONG_LIST_ROWS {
        spawn_long_list(commands, popup)
    } else {
        popup
    };
    for (index, label) in options.labels.iter().enumerate() {
        let state = states.map_or(ComboRow::Selectable, |states| states.get(index));
        // Every row keeps its address and consumes its own press, whatever it
        // is: a press that fell through a separator would bubble to the anchor
        // and close the list, which reads as the list dismissing itself when a
        // user's aim lands a pixel off the row they wanted.
        let row_entity = commands
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    padding: UiRect::axes(Val::Px(8.0), Val::Px(3.0)),
                    // A long list scrolls instead of squeezing its rows.
                    flex_shrink: 0.0,
                    ..Default::default()
                },
                ClassList::new_with_classes([OPTION_CLASS]),
                ComboOption {
                    combo: anchor,
                    index,
                },
                Pickable::default(),
                Name::new(format!("combo-option:{index}")),
                ChildOf(rows),
            ))
            .observe(select_combo_option)
            .id();
        if !state.is_selectable() {
            // True of the row, not merely convenient for the skin: a
            // non-selectable row refuses the press. Saying so with the marker
            // gives `:disabled` something to select on *and* tells the
            // accessibility tree, which a colour never did.
            commands
                .entity(row_entity)
                .insert(bevy::ui::InteractionDisabled);
        }
        if state == ComboRow::Separator {
            commands.spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(1.0),
                    ..Default::default()
                },
                ClassList::new_with_classes([SEPARATOR_CLASS]),
                Pickable::IGNORE,
                ChildOf(row_entity),
            ));
            continue;
        }
        // Unconditional now: a row that cannot be picked greys through
        // `.sk-combo-option:disabled .sk-build-value`, so the class no longer
        // has to be withheld to keep the skin from undoing it.
        let text = commands
            .spawn((
                Text::default(),
                UiFont::Sans.at(options.font_size),
                ClassList::new_with_classes([VALUE_CLASS]),
                Pickable::IGNORE,
                ChildOf(row_entity),
            ))
            .id();
        if options.translate {
            commands.entity(text).insert(Translated::new(label.clone()));
        } else {
            commands.entity(text).insert(Text::new(label.clone()));
        }
    }
}

/// The most rows a list shows without scrolling. A longer one — the user's
/// landmarks — would run off the screen.
const LONG_LIST_ROWS: usize = 20;

/// How much of the window's height a scrolling list takes, in per cent: less
/// than half, so that it fits above or below its combo wherever that is.
const LONG_LIST_HEIGHT: f32 = 40.0;

/// Make the open list `popup` a scrolling one: a column for its rows, which is
/// returned, and a scrollbar beside it.
fn spawn_long_list(commands: &mut Commands, popup: Entity) -> Entity {
    commands
        .entity(popup)
        .entry::<Node>()
        .and_modify(|mut node| {
            node.flex_direction = FlexDirection::Row;
            node.align_items = AlignItems::Stretch;
            node.max_height = Val::Vh(LONG_LIST_HEIGHT);
        });
    // A press on the bar is not one on the combo, which would close the list.
    commands.entity(popup).observe(keep_list_open);
    let rows = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                overflow: Overflow::scroll_y(),
                ..Default::default()
            },
            ScrollPosition::default(),
            Pickable::default(),
            Name::new("combo-rows"),
            ChildOf(popup),
        ))
        .observe(scroll_long_list)
        .id();
    spawn_scrollbar(
        commands,
        popup,
        ScrollTarget::Container(rows),
        Node::default(),
        "combo-scrollbar",
    );
    rows
}

/// A press inside an open list that no row took: it is the list's, and leaves
/// it open.
fn keep_list_open(
    mut press: On<PointerPress>,
    mut claim: ResMut<sl_viewer_ui_core::ui::UiPointerClaim>,
) {
    press.propagate(false);
    claim.claim();
}

/// The wheel over a long list scrolls it, and nothing under it.
fn scroll_long_list(
    mut event: On<PointerScroll>,
    mut lists: Query<(&mut ScrollPosition, &ComputedNode)>,
) {
    /// Logical pixels one wheel notch scrolls.
    const LINE_SCROLL_PIXELS: f32 = 24.0;
    if let Ok((mut position, node)) = lists.get_mut(event.entity) {
        let most = (node.content_size.y - node.size.y).max(0.0) * node.inverse_scale_factor;
        position.0.y = (position.0.y - event.y * LINE_SCROLL_PIXELS).clamp(0.0, most);
    }
    event.propagate(false);
}

/// Whether a combo's list is open, for a consumer whose rows stand for things
/// that come and go: while it is, [`SetComboOptions`] is held back, and a pick
/// is of the rows the list was opened with.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub struct OpenCombos<'w, 's> {
    /// The open lists.
    popovers: Query<'w, 's, &'static ComboPopover>,
}

impl OpenCombos<'_, '_> {
    /// Whether the list of `combo` is open.
    #[must_use]
    pub fn is_open(&self, combo: Entity) -> bool {
        self.popovers.iter().any(|popover| popover.combo == combo)
    }
}

/// The widget's own systems, for a consumer to order itself against.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ComboSystems {
    /// Takes in [`SetComboOptions`] and selection writes. A sender ordered
    /// before it has its rows shown in the same frame.
    Apply,
}

/// Pick a popover option: move the combo's selection, emit [`ComboChanged`], and
/// close the popover. Consumes the press so it does not reach the root dismiss.
fn select_combo_option(
    mut press: On<PointerPress>,
    rows: Query<&ComboOption>,
    mut combos: Query<(&mut ComboSelection, Option<&ComboRowStates>)>,
    popovers: Query<(Entity, &ComboPopover)>,
    mut changed: MessageWriter<ComboChanged>,
    mut claim: ResMut<sl_viewer_ui_core::ui::UiPointerClaim>,
    mut commands: Commands,
) {
    if press.button != PointerButton::Primary {
        return;
    }
    press.propagate(false);
    // Claim this press so the world pick ignores it. The popover despawns below,
    // which would otherwise leave a stale hover-map entry the block test misses,
    // leaking the press to the world as an empty-space click that deselects.
    claim.claim();
    let Ok(option) = rows.get(press.entity) else {
        return;
    };
    let Ok((mut selection, states)) = combos.get_mut(option.combo) else {
        return;
    };
    // A separator or a disabled row swallows the press and leaves the list open:
    // the user has not chosen anything yet, and closing on a stray click would
    // make them re-open the list to try again.
    if !states
        .map_or(ComboRow::Selectable, |states| states.get(option.index))
        .is_selectable()
    {
        return;
    }
    if selection.active != option.index {
        selection.active = option.index;
        changed.write(ComboChanged {
            combo: option.combo,
            active: option.index,
        });
    }
    for (popover, marker) in &popovers {
        if marker.combo == option.combo {
            commands.entity(popover).despawn();
        }
    }
}

/// Apply [`SetComboOptions`]: replace the anchor's `ComboOptions` labels in
/// place (see the message doc for the skip rules), clamping the selection and
/// touching it so `apply_combo_selection` re-resolves the closed value text
/// against the new labels the same frame.
fn apply_set_combo_options(
    mut events: MessageReader<SetComboOptions>,
    mut anchors: Query<(
        &mut ComboOptions,
        &mut ComboSelection,
        Option<&mut ComboRowStates>,
    )>,
    popovers: Query<&ComboPopover>,
    mut held_back: Local<Vec<SetComboOptions>>,
    mut commands: Commands,
) {
    // Whatever an open list held back last run, ahead of this run's arrivals, so
    // a newer update for the same combo is the one that ends up applied. A
    // `Local` queue rather than re-queuing onto the message channel: reading and
    // writing one message type in a single system is a parameter conflict Bevy
    // refuses to build.
    let mut queue: Vec<SetComboOptions> = core::mem::take(&mut held_back);
    queue.extend(events.read().cloned());
    for event in queue {
        if event.labels.is_empty() {
            continue;
        }
        if popovers.iter().any(|popover| popover.combo == event.combo) {
            // Held back rather than dropped: a sender that publishes a list only
            // when it *changes* has no second chance, and losing the one update
            // would leave the widget showing rows the sender has already moved
            // on from — and, once row states are in play, a separator at an
            // index that is now an option. One update per combo is kept, and it
            // lands as soon as the list closes.
            held_back.retain(|waiting| waiting.combo != event.combo);
            held_back.push(event);
            continue;
        }
        let Ok((mut options, mut selection, states)) = anchors.get_mut(event.combo) else {
            continue;
        };
        let states_match = match states {
            Some(mut held) => {
                let same = held.0 == event.rows;
                if !same {
                    held.0.clone_from(&event.rows);
                }
                same
            }
            None => {
                let same = event.rows.iter().all(|row| row.is_selectable());
                if !same {
                    commands
                        .entity(event.combo)
                        .insert(ComboRowStates(event.rows.clone()));
                }
                same
            }
        };
        if options.labels == event.labels && states_match {
            continue;
        }
        options.labels.clone_from(&event.labels);
        // An unconditional write: the deref marks the selection changed even
        // when the clamped index is equal, which is exactly what re-resolves
        // the closed text after the label under the index changed.
        selection.active = selection.active.min(options.labels.len().saturating_sub(1));
    }
}

/// Reconcile each combo's closed value text to its [`ComboSelection`] whenever it
/// changes — from a user pick or an external write. The sole writer of the
/// derived value text.
fn apply_combo_selection(
    changed: Query<(&ComboSelection, &ComboOptions, &Children), Changed<ComboSelection>>,
    mut values: Query<Entity, With<ComboValueText>>,
    mut commands: Commands,
) {
    for (selection, options, children) in &changed {
        let Some(label) = options.labels.get(selection.active) else {
            continue;
        };
        for child in children.iter() {
            if values.get_mut(child).is_ok() {
                if options.translate {
                    commands
                        .entity(child)
                        .insert(Translated::new(label.clone()));
                } else {
                    commands
                        .entity(child)
                        .remove::<Translated>()
                        .insert(Text::new(label.clone()));
                }
            }
        }
    }
}

/// Attach the root dismiss observer: any press that reaches the UI root (i.e.
/// outside every popover, whose rows consume their own press) closes all open
/// combo popovers.
fn attach_combo_dismiss(root: Option<Res<UiRoot>>, mut commands: Commands) {
    if let Some(root) = root {
        commands.entity(root.0).observe(dismiss_combos_on_press);
    }
}

/// Close every open combo popover on an outside press.
fn dismiss_combos_on_press(
    _press: On<PointerPress>,
    popovers: Query<Entity, With<ComboPopover>>,
    mut commands: Commands,
) {
    for popover in &popovers {
        commands.entity(popover).despawn();
    }
}

/// Gallery element: a combo with three literal options, the middle selected.
pub fn spawn_combo_element(
    commands: &mut Commands,
    parent: Entity,
    cx: sl_viewer_ui_core::ui_element::ElementCx,
) -> Entity {
    let labels: Vec<String> = ["Low", "Medium", "High"]
        .iter()
        .map(|label| cx.text(label))
        .collect();
    spawn_combo(
        commands,
        parent,
        &ComboSpec {
            element: "combo-demo",
            labels: &labels,
            active: 1,
            tab_index: 1,
            font_size: cx.font_size,
            translate_labels: false,
        },
    )
}

#[cfg(test)]
mod tests {
    use bevy::prelude::*;
    use pretty_assertions::assert_eq;

    use super::{ComboSelection, ComboSpec, spawn_combo};

    /// A boxed error so tests avoid `unwrap` / `expect`.
    type TestError = Box<dyn core::error::Error>;

    /// The combo entity built by setup.
    #[derive(Resource, Debug, Clone, Copy)]
    struct TestCombo(Entity);

    /// A minimal app that spawns one combo with the given active option.
    fn app(active: usize) -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(Seed(active))
            .add_systems(Startup, setup);
        app.update();
        app
    }

    /// The seed active option.
    #[derive(Resource, Debug, Clone, Copy)]
    struct Seed(usize);

    /// Spawn the combo and publish its handle.
    fn setup(mut commands: Commands, seed: Res<Seed>) {
        let parent = commands.spawn_empty().id();
        let labels = ["Low".to_owned(), "Medium".to_owned(), "High".to_owned()];
        let combo = spawn_combo(
            &mut commands,
            parent,
            &ComboSpec {
                element: "test-combo",
                labels: &labels,
                active: seed.0,
                tab_index: 0,
                font_size: 14.0,
                translate_labels: false,
            },
        );
        commands.insert_resource(TestCombo(combo));
    }

    /// The combo's current selection index.
    fn selection(app: &App) -> usize {
        let combo = app.world().resource::<TestCombo>().0;
        app.world()
            .entity(combo)
            .get::<ComboSelection>()
            .map_or(usize::MAX, |sel| sel.active)
    }

    /// The combo starts on its declared option.
    #[test]
    fn starts_on_the_declared_option() -> Result<(), TestError> {
        let app = app(1);
        assert_eq!(selection(&app), 1);
        Ok(())
    }

    /// An out-of-range active is clamped, so a combo always shows something.
    #[test]
    fn out_of_range_active_is_clamped() -> Result<(), TestError> {
        let app = app(9);
        assert_eq!(selection(&app), 2);
        Ok(())
    }

    /// An app with the in-place options-update system wired.
    fn options_app(active: usize) -> App {
        let mut app = app(active);
        app.add_message::<super::SetComboOptions>()
            .add_systems(Update, super::apply_set_combo_options);
        app
    }

    /// The combo's current option labels.
    fn labels(app: &App) -> Vec<String> {
        let combo = app.world().resource::<TestCombo>().0;
        app.world()
            .entity(combo)
            .get::<super::ComboOptions>()
            .map(|options| options.labels.clone())
            .unwrap_or_default()
    }

    /// Send a [`super::SetComboOptions`] for the test combo.
    fn set_options(app: &mut App, new_labels: &[&str]) {
        let combo = app.world().resource::<TestCombo>().0;
        app.world_mut()
            .resource_mut::<Messages<super::SetComboOptions>>()
            .write(super::SetComboOptions::new(
                combo,
                new_labels.iter().map(|label| (*label).to_owned()).collect(),
            ));
    }

    /// The row states the combo currently holds.
    fn row_states(app: &App) -> Vec<super::ComboRow> {
        let combo = app.world().resource::<TestCombo>().0;
        app.world()
            .entity(combo)
            .get::<super::ComboRowStates>()
            .map(|states| states.0.clone())
            .unwrap_or_default()
    }

    /// [`super::SetComboOptions`] carries the row states with the labels, so a
    /// separator's index can never lag the list it separates: the anchor gains
    /// the states component on the first list that needs one.
    #[test]
    fn set_options_carries_the_row_states() -> Result<(), TestError> {
        let mut app = options_app(0);
        assert!(row_states(&app).is_empty(), "a plain combo holds no states");
        let combo = app.world().resource::<TestCombo>().0;
        app.world_mut()
            .resource_mut::<Messages<super::SetComboOptions>>()
            .write(super::SetComboOptions {
                combo,
                labels: vec!["Default".to_owned(), String::new(), "Mine".to_owned()],
                rows: vec![
                    super::ComboRow::Disabled,
                    super::ComboRow::Separator,
                    super::ComboRow::Selectable,
                ],
            });
        app.update();
        assert_eq!(
            row_states(&app),
            vec![
                super::ComboRow::Disabled,
                super::ComboRow::Separator,
                super::ComboRow::Selectable,
            ]
        );
        Ok(())
    }

    /// A state past the end of the list is [`super::ComboRow::Selectable`], so a
    /// consumer that supplies states for a prefix of the rows does not have to
    /// pad the tail.
    #[test]
    fn row_states_default_past_the_end() {
        let states = super::ComboRowStates(vec![super::ComboRow::Disabled]);
        assert_eq!(states.get(0), super::ComboRow::Disabled);
        assert_eq!(states.get(7), super::ComboRow::Selectable);
    }

    /// [`super::SetComboOptions`] replaces the labels in place and clamps a
    /// selection the shorter list left dangling.
    #[test]
    fn set_options_replaces_labels_and_clamps_selection() -> Result<(), TestError> {
        let mut app = options_app(2);
        set_options(&mut app, &["Only", "Two"]);
        app.update();
        assert_eq!(labels(&app), vec!["Only".to_owned(), "Two".to_owned()]);
        assert_eq!(selection(&app), 1, "selection clamped to the new tail");
        // An empty list is ignored — a combo never loses all its options.
        set_options(&mut app, &[]);
        app.update();
        assert_eq!(labels(&app).len(), 2);
        Ok(())
    }

    /// The update is deferred while the combo's popover is open, so the rows
    /// are never replaced under the pointer — and **deferred, not dropped**: it
    /// lands as soon as the list closes.
    ///
    /// The difference matters because a sender that publishes its list only when
    /// it changes has no second chance. The environment preset combos are one:
    /// the inventory walk finishes once, and losing that one update would leave
    /// the list showing the placeholder for the rest of the session — with a
    /// separator at an index the sender now thinks is a preset.
    #[test]
    fn set_options_deferred_while_popover_open() -> Result<(), TestError> {
        let mut app = options_app(0);
        let combo = app.world().resource::<TestCombo>().0;
        let popover = app.world_mut().spawn(super::ComboPopover { combo }).id();
        set_options(&mut app, &["Other"]);
        app.update();
        assert_eq!(
            labels(&app),
            vec!["Low".to_owned(), "Medium".to_owned(), "High".to_owned()],
            "an open popover holds the update back"
        );

        // Close the list; the held update applies without the sender resending.
        app.world_mut().entity_mut(popover).despawn();
        app.update();
        assert_eq!(
            labels(&app),
            vec!["Other".to_owned()],
            "the deferred update lands once the list closes"
        );
        Ok(())
    }

    /// **The drop-down, driven** (`viewer-ui-widget-interaction-suite`): the
    /// open → pick → dismiss scenarios, through the real pointer.
    ///
    /// The tests above reach the widget by hand — they write a
    /// [`super::ComboSelection`], spawn a bare [`super::ComboPopover`], read a
    /// component back. That is the right shape for the reconcile rules, and it
    /// is blind to the half a user actually meets: whether a press *lands* on
    /// the anchor, whether the popover it builds has a box anyone can hit, and
    /// whether the row under the pointer is the option the list is showing
    /// there. Every test here goes through hit-testing, so it fails if the
    /// popover opens somewhere unreachable — which is the shape
    /// [[viewer-combo-stops-opening]] would take if it were reproducible.
    mod scenarios {
        use bevy::prelude::*;
        use pretty_assertions::assert_eq;

        use super::TestError;
        use crate::ui_combo::{ComboChanged, ComboSpec, ComboWidgetPlugin, spawn_combo};
        use crate::ui_test::interact::{self, InteractionTest};
        use crate::ui_test::{drain, find_by_name, record, settle};
        use sl_viewer_ui_core::ui::{UiRoot, UiScaffoldSystems};

        /// The element id every scenario combo carries, and so the prefix of
        /// its node names.
        const ELEMENT: &str = "test-combo";

        /// The anchor button's node name.
        const ANCHOR: &str = "test-combo:combo";

        /// The closed value text's node name.
        const VALUE: &str = "test-combo:combo-value";

        /// The options the scenario combo lists, in order. Also the
        /// **address space** the pinning test below fixes: option *N* is
        /// `combo-option:N`, and which label sits there is a fact a user's hand
        /// learns.
        const OPTIONS: [&str; 3] = ["Low", "Medium", "High"];

        /// One combo under the real pointer stack, with the widget's own plugin
        /// (the selection reconcile, the change message, the root dismiss
        /// observer) and a [`ComboChanged`] recorder.
        fn combo_app(active: usize) -> App {
            let labels = OPTIONS.iter().map(|label| (*label).to_owned()).collect();
            labelled_combo_app(labels, active)
        }

        /// [`combo_app`] with the options `labels`.
        fn labelled_combo_app(labels: Vec<String>, active: usize) -> App {
            let mut app = InteractionTest::new().build();
            app.add_plugins(ComboWidgetPlugin);
            record::<ComboChanged>(&mut app);
            app.add_systems(
                Startup,
                (move |mut commands: Commands, root: Res<UiRoot>| {
                    spawn_combo(
                        &mut commands,
                        root.0,
                        &ComboSpec {
                            element: ELEMENT,
                            labels: &labels,
                            active,
                            tab_index: 1,
                            font_size: 14.0,
                            translate_labels: false,
                        },
                    );
                })
                .after(UiScaffoldSystems::SpawnRoot),
            );
            settle(&mut app);
            app
        }

        /// Whether a popover is up — the widget despawns it on close, so its
        /// node existing and the list being open are the same thing.
        fn is_open(app: &mut App) -> bool {
            find_by_name(app, "combo-popover").is_some()
        }

        /// The text a node (or its first text child) is showing.
        fn label_at(app: &mut App, name: &str) -> Option<String> {
            let entity = find_by_name(app, name)?;
            if let Some(text) = app.world().get::<Text>(entity) {
                return Some(text.0.clone());
            }
            let children = app.world().get::<Children>(entity)?;
            children
                .iter()
                .find_map(|child| app.world().get::<Text>(child))
                .map(|text| text.0.clone())
        }

        /// The combo's selected index, read off the anchor.
        fn selected(app: &mut App) -> Option<usize> {
            let anchor = find_by_name(app, ANCHOR)?;
            app.world()
                .get::<crate::ui_combo::ComboSelection>(anchor)
                .map(|selection| selection.active)
        }

        /// A click on the anchor opens the list; a second one closes it again.
        ///
        /// Both halves are the same press arriving at the same widget, which is
        /// the toggle's whole contract — and the reason the closing half is
        /// worth a test is that the open popover is a full-size node sitting
        /// directly under the anchor, so a placement that drifted upwards would
        /// eat the second press and the list would never close.
        #[test]
        fn a_click_opens_the_list_and_a_second_click_closes_it() -> Result<(), TestError> {
            let mut app = combo_app(1);
            assert!(!is_open(&mut app), "a combo spawns closed");

            interact::click_node(&mut app, ANCHOR)?;
            settle(&mut app);
            assert!(is_open(&mut app), "a primary click drops the list down");
            let popover = find_by_name(&mut app, "combo-popover").ok_or("the list did not open")?;
            let size = app
                .world()
                .get::<ComputedNode>(popover)
                .ok_or("the open list never laid out")?
                .size;
            assert!(
                size.x > 0.0 && size.y > 0.0,
                "an open list a pointer cannot reach is not open: {size:?}"
            );

            interact::click_node(&mut app, ANCHOR)?;
            settle(&mut app);
            assert!(!is_open(&mut app), "the second click closes the list");
            Ok(())
        }

        /// A list of more rows than fit keeps to a part of the window and
        /// scrolls; its bar does not close it, and its rows can be picked.
        #[test]
        fn a_long_list_scrolls() -> Result<(), TestError> {
            let labels = (0..200).map(|row| format!("Row {row}")).collect();
            let mut app = labelled_combo_app(labels, 0);
            interact::click_node(&mut app, ANCHOR)?;
            settle(&mut app);
            let rows = find_by_name(&mut app, "combo-rows").ok_or("the list does not scroll")?;
            let node = app
                .world()
                .get::<ComputedNode>(rows)
                .ok_or("the rows never laid out")?;
            assert!(
                node.size.y > 0.0 && node.content_size.y > node.size.y * 2.0,
                "{} of {} shown",
                node.size.y,
                node.content_size.y
            );
            interact::click_node(&mut app, "combo-scrollbar:track")?;
            settle(&mut app);
            assert!(is_open(&mut app), "the bar closed the list");
            let scrolled = app
                .world()
                .get::<ScrollPosition>(rows)
                .map_or(0.0, |position| position.0.y);
            assert!(scrolled > 0.0, "the bar did not scroll the list");
            app.world_mut()
                .entity_mut(rows)
                .insert(ScrollPosition::default());
            settle(&mut app);
            interact::click_node(&mut app, "combo-option:3")?;
            settle(&mut app);
            assert_eq!((selected(&mut app), is_open(&mut app)), (Some(3), false));
            Ok(())
        }

        /// Clicking an option moves the selection, announces the pick, rewrites
        /// the closed value, and puts the list away.
        #[test]
        fn clicking_an_option_moves_the_selection_and_closes_the_list() -> Result<(), TestError> {
            let mut app = combo_app(1);
            interact::click_node(&mut app, ANCHOR)?;
            settle(&mut app);
            let _opening = drain::<ComboChanged>(&mut app);

            interact::click_node(&mut app, "combo-option:2")?;
            settle(&mut app);

            let picks = drain::<ComboChanged>(&mut app);
            let pick = picks.first().ok_or("the pick was never announced")?;
            assert_eq!(pick.active, 2, "the announced option is the one clicked");
            assert_eq!(picks.len(), 1, "one pick, one message: {picks:?}");
            assert_eq!(selected(&mut app), Some(2));
            assert_eq!(
                label_at(&mut app, VALUE),
                Some("High".to_owned()),
                "the closed combo shows what was picked"
            );
            assert!(!is_open(&mut app), "picking an option puts the list away");
            Ok(())
        }

        /// Re-picking the option already selected closes the list and announces
        /// nothing — a consumer must not see a change that did not happen.
        #[test]
        fn re_picking_the_active_option_announces_nothing() -> Result<(), TestError> {
            let mut app = combo_app(1);
            interact::click_node(&mut app, ANCHOR)?;
            settle(&mut app);
            let _opening = drain::<ComboChanged>(&mut app);

            interact::click_node(&mut app, "combo-option:1")?;
            settle(&mut app);

            assert_eq!(
                drain::<ComboChanged>(&mut app).len(),
                0,
                "re-picking the active option is not a change"
            );
            assert_eq!(selected(&mut app), Some(1));
            assert!(!is_open(&mut app), "it still closes the list");
            Ok(())
        }

        /// A press anywhere outside the list dismisses it and leaves the
        /// selection alone — the escape route from a list opened by mistake.
        #[test]
        fn a_press_outside_dismisses_the_list() -> Result<(), TestError> {
            let mut app = combo_app(0);
            interact::click_node(&mut app, ANCHOR)?;
            settle(&mut app);
            assert!(is_open(&mut app));

            // Far from the anchor, which sits at the top-left of the root: the
            // press lands on the root, whose dismiss observer closes the list.
            interact::click(&mut app, Vec2::new(900.0, 700.0), MouseButton::Left);
            settle(&mut app);

            assert!(!is_open(&mut app), "an outside press dismisses the list");
            assert_eq!(selected(&mut app), Some(0), "and changes nothing");
            assert_eq!(drain::<ComboChanged>(&mut app).len(), 0);
            Ok(())
        }

        /// **A row the user may not pick stays put and keeps the list open.**
        ///
        /// The two sentinel rows the environment combos prepend are shown as
        /// the current state and refused as a choice, and the separator between
        /// them and the inventory presets is not a choice either. Both are
        /// clickable *boxes* — they lay out like any row — so the only thing
        /// standing between a user's aim and a nonsense selection is this
        /// refusal, and a press that fell through either of them would bubble to
        /// the anchor and shut the list.
        #[test]
        fn a_disabled_row_and_a_separator_refuse_the_pick() -> Result<(), TestError> {
            let mut app = combo_app(2);
            let anchor = find_by_name(&mut app, ANCHOR).ok_or("no anchor")?;
            app.world_mut()
                .entity_mut(anchor)
                .insert(crate::ui_combo::ComboRowStates(vec![
                    crate::ui_combo::ComboRow::Disabled,
                    crate::ui_combo::ComboRow::Separator,
                    crate::ui_combo::ComboRow::Selectable,
                ]));
            interact::click_node(&mut app, ANCHOR)?;
            settle(&mut app);
            let _opening = drain::<ComboChanged>(&mut app);

            interact::click_node(&mut app, "combo-option:0")?;
            settle(&mut app);
            assert_eq!(selected(&mut app), Some(2), "a disabled row is not a pick");
            assert!(is_open(&mut app), "and does not put the list away");

            interact::click_node(&mut app, "combo-option:1")?;
            settle(&mut app);
            assert_eq!(selected(&mut app), Some(2), "nor is a separator");
            assert!(is_open(&mut app));
            assert_eq!(
                drain::<ComboChanged>(&mut app).len(),
                0,
                "neither announced a change"
            );

            // The selectable row beside them still works.
            interact::click_node(&mut app, "combo-option:2")?;
            settle(&mut app);
            assert!(!is_open(&mut app), "an ordinary row still closes the list");
            Ok(())
        }

        /// **The address table**: option *N* is at `combo-option:N`, shows the
        /// label this table names, and the rows run down the list in index
        /// order.
        ///
        /// The same argument as the pie menu's compass addresses: a user picks
        /// the second entry without reading it, so a refactor that reorders the
        /// options — or that renumbers the rows while leaving the labels where
        /// they look — has to say so here, in a diff a reviewer sees.
        #[test]
        fn the_open_list_keeps_its_declared_addresses() -> Result<(), TestError> {
            let mut app = combo_app(0);
            interact::click_node(&mut app, ANCHOR)?;
            settle(&mut app);

            let mut addressed: Vec<(String, String, f32)> = Vec::new();
            for index in 0..OPTIONS.len() {
                let name = format!("combo-option:{index}");
                let row = find_by_name(&mut app, &name)
                    .ok_or_else(|| format!("no row at address `{name}`"))?;
                let label = label_at(&mut app, &name)
                    .ok_or_else(|| format!("the row at `{name}` shows nothing"))?;
                let top = app
                    .world()
                    .get::<UiGlobalTransform>(row)
                    .ok_or_else(|| format!("the row at `{name}` never laid out"))?
                    .translation
                    .y;
                addressed.push((name, label, top));
            }

            let table: Vec<(String, String)> = addressed
                .iter()
                .map(|(name, label, _top)| (name.clone(), label.clone()))
                .collect();
            assert_eq!(
                table,
                vec![
                    ("combo-option:0".to_owned(), "Low".to_owned()),
                    ("combo-option:1".to_owned(), "Medium".to_owned()),
                    ("combo-option:2".to_owned(), "High".to_owned()),
                ]
            );

            let tops: Vec<f32> = addressed.iter().map(|(_name, _label, top)| *top).collect();
            let mut sorted = tops.clone();
            sorted.sort_by(f32::total_cmp);
            assert_eq!(
                tops, sorted,
                "the rows must run down the list in index order, not merely exist"
            );
            Ok(())
        }
    }
}
