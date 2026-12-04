//! The **inventory filters** floater and filter model
//! (`viewer-inventory-advanced-filters`): the non-text filters that narrow the
//! inventory tree — by **item type** (the reference's thirteen type
//! checkboxes), by **date** (since login, or newer / older than a given
//! hours + days range), and by **worn** — mirroring the reference viewer's
//! "Show Filters" finder floater (`floater_inventory_view_finder.xml`,
//! driven by `LLFloaterInventoryFinder` / `llinventoryfilter`).
//!
//! # Split: pure filter, thin UI
//!
//! The filter itself is plain data (`ItemFilter`) with a pure predicate
//! (`ItemFilter::passes`) tested in isolation; the floater is a column of
//! toggle rows, two numeric fields and a reset button that edit an
//! `InventoryFilterState` resource. [`crate::inventory`]'s view rebuild
//! reads the resource and — whenever the filter is active — narrows the tree
//! exactly like a text search does (matching items shown inside their
//! expanded ancestor hierarchy).
//!
//! Reference (Firestorm, read-only): `floater_inventory_view_finder.xml`,
//! `llinventoryfilter.{h,cpp}`, `llpanelmaininventory.cpp`
//! (`LLFloaterInventoryFinder`).

use crate::skin_palette::SkinPalette;
use bevy::prelude::*;
use bevy::text::EditableText;
use bevy::ui::Checked;
use bevy::ui_widgets::ValueChange;
use sl_client_bevy::{InventoryType, ItemInfo};
use sl_viewer_ui_core::semantic::LabelledBy;

use crate::floater::{
    DeferredFloaterContent, FloaterCaps, FloaterHandle, FloaterSpec, spawn_floater,
};
use crate::i18n::Translated;
use crate::ui::{UiRoot, UiScaffoldSystems, column, row};
use crate::ui_checkbox::{CheckboxSpec, spawn_checkbox};
use crate::ui_spawn::{self, ButtonSpec, UiLabel};

/// The floater's [`crate::floater::FloaterSpec::id`].
pub(crate) const FILTERS_FLOATER_ID: &str = "inventory-filters";

/// The chrome font size, in logical pixels.
const FILTER_FONT_SIZE: f32 = 14.0;

/// The floater chrome / label colour.
const LABEL_COLOR: Color = SkinPalette::FALLBACK.text_primary;

/// A button's background.
const BUTTON_BACKGROUND: Color = Color::srgb(0.13, 0.15, 0.20);

/// A button's border.
const BUTTON_BORDER: Color = Color::srgb(0.34, 0.40, 0.52);

// ---------------------------------------------------------------------------
// The pure filter model.
// ---------------------------------------------------------------------------

/// One of the reference finder's item-type checkboxes, in its display order.
/// Each groups the [`InventoryType`]s the reference's matching filter bit
/// covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum TypeFilter {
    /// Animations.
    Animation,
    /// Calling cards.
    CallingCard,
    /// Clothing **and** body parts (the reference's single Clothing box
    /// covers every wearable).
    Clothing,
    /// Gestures.
    Gesture,
    /// Landmarks.
    Landmark,
    /// Materials.
    Material,
    /// Notecards.
    Notecard,
    /// Objects (attachments and mesh included).
    Object,
    /// Scripts.
    Script,
    /// Sounds.
    Sound,
    /// Textures.
    Texture,
    /// Snapshots.
    Snapshot,
    /// Environment settings.
    Settings,
}

impl TypeFilter {
    /// Every type box, in the reference finder's display order.
    pub(crate) const ALL: [Self; 13] = [
        Self::Animation,
        Self::CallingCard,
        Self::Clothing,
        Self::Gesture,
        Self::Landmark,
        Self::Material,
        Self::Notecard,
        Self::Object,
        Self::Script,
        Self::Sound,
        Self::Texture,
        Self::Snapshot,
        Self::Settings,
    ];

    /// This box's bit in a [`TypeFilterSet`].
    const fn bit(self) -> u16 {
        match self {
            Self::Animation => 1 << 0,
            Self::CallingCard => 1 << 1,
            Self::Clothing => 1 << 2,
            Self::Gesture => 1 << 3,
            Self::Landmark => 1 << 4,
            Self::Material => 1 << 5,
            Self::Notecard => 1 << 6,
            Self::Object => 1 << 7,
            Self::Script => 1 << 8,
            Self::Sound => 1 << 9,
            Self::Texture => 1 << 10,
            Self::Snapshot => 1 << 11,
            Self::Settings => 1 << 12,
        }
    }

    /// The box an item's inventory type belongs under, or `None` for a type
    /// outside the reference's thirteen groups (a category / unknown), which
    /// only an un-narrowed filter shows.
    pub(crate) const fn of(inv_type: InventoryType) -> Option<Self> {
        match inv_type {
            InventoryType::Animation => Some(Self::Animation),
            InventoryType::CallingCard => Some(Self::CallingCard),
            InventoryType::Wearable => Some(Self::Clothing),
            InventoryType::Gesture => Some(Self::Gesture),
            InventoryType::Landmark => Some(Self::Landmark),
            InventoryType::Material => Some(Self::Material),
            InventoryType::Notecard => Some(Self::Notecard),
            InventoryType::Object | InventoryType::Attachment | InventoryType::Mesh => {
                Some(Self::Object)
            }
            InventoryType::Script => Some(Self::Script),
            InventoryType::Sound => Some(Self::Sound),
            InventoryType::Texture => Some(Self::Texture),
            InventoryType::Snapshot => Some(Self::Snapshot),
            InventoryType::Settings => Some(Self::Settings),
            _other => None,
        }
    }

    /// This box's label as a Fluent key.
    pub(crate) const fn label_key(self) -> &'static str {
        match self {
            Self::Animation => "inventory-filter-animations",
            Self::CallingCard => "inventory-filter-calling-cards",
            Self::Clothing => "inventory-filter-clothing",
            Self::Gesture => "inventory-filter-gestures",
            Self::Landmark => "inventory-filter-landmarks",
            Self::Material => "inventory-filter-materials",
            Self::Notecard => "inventory-filter-notecards",
            Self::Object => "inventory-filter-objects",
            Self::Script => "inventory-filter-scripts",
            Self::Sound => "inventory-filter-sounds",
            Self::Texture => "inventory-filter-textures",
            Self::Snapshot => "inventory-filter-snapshots",
            Self::Settings => "inventory-filter-settings",
        }
    }
}

/// The set of type boxes currently ticked, as a bitmask over
/// [`TypeFilter::bit`]. Defaults to all ticked (no narrowing).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TypeFilterSet(u16);

impl TypeFilterSet {
    /// The mask with every box ticked (the thirteen bits of
    /// [`TypeFilter::ALL`]).
    const FULL: u16 = TypeFilter::Animation.bit()
        | TypeFilter::CallingCard.bit()
        | TypeFilter::Clothing.bit()
        | TypeFilter::Gesture.bit()
        | TypeFilter::Landmark.bit()
        | TypeFilter::Material.bit()
        | TypeFilter::Notecard.bit()
        | TypeFilter::Object.bit()
        | TypeFilter::Script.bit()
        | TypeFilter::Sound.bit()
        | TypeFilter::Texture.bit()
        | TypeFilter::Snapshot.bit()
        | TypeFilter::Settings.bit();

    /// Every box ticked — the default, which narrows nothing.
    pub(crate) const fn all() -> Self {
        Self(Self::FULL)
    }

    /// No box ticked.
    pub(crate) const fn none() -> Self {
        Self(0)
    }

    /// Whether `filter`'s box is ticked.
    pub(crate) const fn contains(self, filter: TypeFilter) -> bool {
        self.0 & filter.bit() != 0
    }

    /// Put one box in the state the checkbox now shows — what a widget that
    /// announces a **value** hands over, where flipping would disagree with it
    /// the first time the two ever got out of step.
    pub(crate) const fn set(&mut self, filter: TypeFilter, on: bool) {
        if on {
            self.0 |= filter.bit();
        } else {
            self.0 &= !filter.bit();
        }
    }

    /// Whether every box is ticked (the un-narrowed state).
    pub(crate) const fn is_full(self) -> bool {
        self.0 == Self::FULL
    }
}

impl Default for TypeFilterSet {
    fn default() -> Self {
        Self::all()
    }
}

/// Which way the hours / days range cuts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum DateDirection {
    /// Keep items **newer** than the cutoff.
    #[default]
    Newer,
    /// Keep items **older** than the cutoff.
    Older,
}

/// The whole filter, plain data — the reference's `LLInventoryFilter`
/// dimensions this viewer supports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct ItemFilter {
    /// The ticked type boxes.
    pub(crate) types: TypeFilterSet,
    /// Keep only currently worn items.
    pub(crate) worn_only: bool,
    /// Keep only items received since this session's login (the reference's
    /// "Since Logoff" box, against the login timestamp this viewer holds).
    pub(crate) since_login: bool,
    /// Which way the hours/days cutoff cuts.
    pub(crate) direction: DateDirection,
    /// The cutoff distance from now, in whole hours (the finder's Hours +
    /// Days spinners combined). `0` disables the range filter.
    pub(crate) cutoff_hours: u32,
}

impl ItemFilter {
    /// Whether the filter narrows anything at all — when it does, the tree is
    /// drawn in the search-style narrowed form.
    pub(crate) const fn is_active(&self) -> bool {
        !self.types.is_full() || self.worn_only || self.since_login || self.cutoff_hours > 0
    }

    /// Whether `item` passes the filter. `worn` is whether the item is
    /// currently worn; `now_unix` the current time and `login_unix` the
    /// session's login time, both unix seconds (the item's `creation_date`
    /// scale).
    pub(crate) fn passes(
        &self,
        item: &ItemInfo,
        worn: bool,
        now_unix: i64,
        login_unix: i64,
    ) -> bool {
        if !self.types.is_full() {
            match TypeFilter::of(item.inv_type) {
                Some(group) => {
                    if !self.types.contains(group) {
                        return false;
                    }
                }
                // A type outside the thirteen groups only shows un-narrowed.
                None => return false,
            }
        }
        if self.worn_only && !worn {
            return false;
        }
        let created = i64::from(item.creation_date);
        if self.since_login && created < login_unix {
            return false;
        }
        if self.cutoff_hours > 0 {
            let cutoff = now_unix.saturating_sub(i64::from(self.cutoff_hours).saturating_mul(3600));
            let keep = match self.direction {
                DateDirection::Newer => created >= cutoff,
                DateDirection::Older => created < cutoff,
            };
            if !keep {
                return false;
            }
        }
        true
    }
}

/// The unix time this session started (captured at plugin init, right around
/// login) — the since-login filter's reference point.
#[derive(Resource, Debug)]
pub(crate) struct SessionLoginTime(pub(crate) i64);

impl Default for SessionLoginTime {
    fn default() -> Self {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs());
        Self(i64::try_from(now).unwrap_or(0))
    }
}

/// The live filter state resource the floater edits and the inventory view
/// reads.
#[derive(Resource, Debug, Default)]
pub(crate) struct InventoryFilterState {
    /// The filter as currently configured.
    pub(crate) filter: ItemFilter,
    /// The days part of the range spinner (kept separate so the two fields
    /// round-trip what the user typed; `filter.cutoff_hours` is the sum).
    days: u32,
    /// The hours part of the range spinner.
    hours: u32,
}

impl InventoryFilterState {
    /// Reset every dimension to its default (the gear menu's Reset Filters).
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    /// Recompute the combined cutoff from the two spinner parts.
    fn recompute_cutoff(&mut self) {
        self.filter.cutoff_hours = self
            .days
            .saturating_mul(24)
            .saturating_add(self.hours)
            .min(1_000_000);
    }
}

// ---------------------------------------------------------------------------
// The floater.
// ---------------------------------------------------------------------------

/// Entity handles for the floater's parts.
#[derive(Resource)]
pub(crate) struct InventoryFiltersUi {
    /// The hours numeric field.
    hours_field: Entity,
    /// The days numeric field.
    days_field: Entity,
}

/// A type toggle row, tagged with the box it flips.
#[derive(Component, Debug, Clone, Copy)]
struct TypeToggle(TypeFilter);

/// The worn-only toggle row marker.
#[derive(Component)]
struct WornToggle;

/// The since-login toggle row marker.
#[derive(Component)]
struct SinceLoginToggle;

/// A date-direction radio row, tagged with the direction it selects.
#[derive(Component, Debug, Clone, Copy)]
struct DirectionToggle(DateDirection);

/// The plugin that owns the filters floater and its state.
#[derive(Debug)]
pub struct InventoryFiltersPlugin;

impl Plugin for InventoryFiltersPlugin {
    /// Register the state, spawn the floater, and keep the toggle glyphs and
    /// numeric fields folded into the state.
    fn build(&self, app: &mut App) {
        app.init_resource::<InventoryFilterState>()
            .init_resource::<SessionLoginTime>()
            .add_systems(
                Startup,
                spawn_filters_floater.after(UiScaffoldSystems::SpawnRoot),
            )
            .add_systems(Update, (read_range_fields, sync_toggle_ticks).chain());
    }
}

/// The inventory filters floater's [`FloaterSpec`] — shared with the `FLOATERS`
/// registry, so the swept window is the one the viewer spawns.
#[must_use]
pub fn inventory_filters_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: FILTERS_FLOATER_ID,
        title: "Inventory Filters".to_owned(),
        position: Vec2::new(380.0, 80.0),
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

/// Spawn the filters floater (hidden until the gear menu opens it): the
/// thirteen type toggles with All / None buttons, the worn and since-login
/// toggles, the newer / older direction pair, and the hours / days fields.
fn spawn_filters_floater(mut commands: Commands, root: Res<UiRoot>) {
    let handle = spawn_floater(&mut commands, root.0, inventory_filters_floater_spec());
    commands
        .entity(handle.title_text)
        .insert(Translated::new("inventory-filters-title"));
    let builder = commands.register_system(build_filters_content);
    commands
        .entity(handle.root)
        .insert(DeferredFloaterContent { builder, handle });
}

/// First-open content build (see the chrome spawn above): the type boxes and
/// date controls, ending with the [`InventoryFiltersUi`] insert.
fn build_filters_content(In(handle): In<FloaterHandle>, mut commands: Commands) {
    let ui = spawn_filters_content(&mut commands, handle.content, FILTER_FONT_SIZE);
    commands.insert_resource(ui);
}

// ---------------------------------------------------------------------------
// Gallery specimen.
// ---------------------------------------------------------------------------

/// The filters floater's gallery / `ui_test` specimen: the live content, built
/// by the same `spawn_filters_content` the viewer's floater is, at the cell's
/// font size, with a sample filter ticked into its boxes by the live
/// `sync_toggle_ticks` — Textures and Sounds unticked, worn-only on.
///
/// The sample goes in as the `InventoryFilterState` resource, which is also
/// what the boxes' own observers write: a click in the gallery then edits the
/// sample rather than failing on a missing resource.
pub fn spawn_inventory_filters_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: crate::ui_element::ElementCx,
) -> Entity {
    let ui = spawn_filters_content(commands, parent, cx.font_size);
    let mut state = InventoryFilterState::default();
    state.filter.types.set(TypeFilter::Texture, false);
    state.filter.types.set(TypeFilter::Sound, false);
    state.filter.worn_only = true;
    commands.insert_resource(state);
    commands.insert_resource(ui);
    commands.run_system_cached(sync_toggle_ticks);
    parent
}

/// What one arrow step of the "hours ago" field does — the reference
/// `spin_hours_ago`: an hour, up to 240 000.
const HOURS_AGO_STEP: crate::ui_spinner::SpinStep =
    crate::ui_spinner::SpinStep::new(1.0, 0.0, 240_000.0, 0);

/// What one arrow step of the "days ago" field does — the reference
/// `spin_days_ago`: a day, up to 10 000.
const DAYS_AGO_STEP: crate::ui_spinner::SpinStep =
    crate::ui_spinner::SpinStep::new(1.0, 0.0, 10_000.0, 0);

/// Build the filters floater's content into `content` at `font_size`: the
/// thirteen type boxes with All / None, the worn and since-login boxes, the
/// newer / older pair, the hours / days fields and Reset. Returns the handles
/// the window keeps. Shared by the live floater and its specimen.
fn spawn_filters_content(
    commands: &mut Commands,
    content: Entity,
    font_size: f32,
) -> InventoryFiltersUi {
    // The thirteen type boxes, in the reference finder's order.
    let types_column = commands
        .spawn((
            Node {
                ..column(Val::Px(2.0))
            },
            ChildOf(content),
        ))
        .id();
    for (index, filter) in TypeFilter::ALL.into_iter().enumerate() {
        let toggle = spawn_toggle_row(
            commands,
            types_column,
            filter.label_key(),
            i32::try_from(index).unwrap_or(0).saturating_add(1),
            font_size,
        );
        commands.entity(toggle).insert(TypeToggle(filter)).observe(
            move |change: On<ValueChange<bool>>, mut state: ResMut<InventoryFilterState>| {
                state.filter.types.set(filter, change.value);
            },
        );
    }

    // All / None.
    let all_none_row = commands
        .spawn((
            Node {
                ..row(Val::Px(6.0))
            },
            ChildOf(content),
        ))
        .id();
    let all_button = spawn_text_button(
        commands,
        all_none_row,
        "inventory-filter-all",
        20,
        font_size,
    );
    commands.entity(all_button).observe(
        |press: On<PointerPress>, mut state: ResMut<InventoryFilterState>| {
            if press.button == PointerButton::Primary {
                state.filter.types = TypeFilterSet::all();
            }
        },
    );
    let none_button = spawn_text_button(
        commands,
        all_none_row,
        "inventory-filter-none",
        21,
        font_size,
    );
    commands.entity(none_button).observe(
        |press: On<PointerPress>, mut state: ResMut<InventoryFilterState>| {
            if press.button == PointerButton::Primary {
                state.filter.types = TypeFilterSet::none();
            }
        },
    );

    // Worn / since-login.
    let worn = spawn_toggle_row(commands, content, "inventory-filter-worn", 22, font_size);
    commands.entity(worn).insert(WornToggle).observe(
        |change: On<ValueChange<bool>>, mut state: ResMut<InventoryFilterState>| {
            state.filter.worn_only = change.value;
        },
    );
    let since = spawn_toggle_row(
        commands,
        content,
        "inventory-filter-since-login",
        23,
        font_size,
    );
    commands.entity(since).insert(SinceLoginToggle).observe(
        |change: On<ValueChange<bool>>, mut state: ResMut<InventoryFilterState>| {
            state.filter.since_login = change.value;
        },
    );

    // Newer-than / older-than direction (a two-way radio).
    let newer = spawn_toggle_row(
        commands,
        content,
        "inventory-filter-newer-than",
        24,
        font_size,
    );
    commands
        .entity(newer)
        .insert(DirectionToggle(DateDirection::Newer))
        .observe(
            |_change: On<ValueChange<bool>>, mut state: ResMut<InventoryFilterState>| {
                // A two-way radio: picking this one *is* the direction, and
                // unticking it means nothing — `sync_toggle_ticks` puts the
                // tick back where the filter says.
                state.filter.direction = DateDirection::Newer;
            },
        );
    let older = spawn_toggle_row(
        commands,
        content,
        "inventory-filter-older-than",
        25,
        font_size,
    );
    commands
        .entity(older)
        .insert(DirectionToggle(DateDirection::Older))
        .observe(
            |_change: On<ValueChange<bool>>, mut state: ResMut<InventoryFilterState>| {
                state.filter.direction = DateDirection::Older;
            },
        );

    // Hours / days range fields.
    let range_row = commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                ..row(Val::Px(6.0))
            },
            ChildOf(content),
        ))
        .id();
    let hours_field = crate::ui_spinner::spawn_spinner(
        commands,
        range_row,
        &crate::ui_spinner::SpinnerSpec {
            input: crate::ui_text_input::TextInputSpec {
                initial: "0".to_owned(),
                font_size,
                width_glyphs: 6.0,
                tab_index: 26,
                ..crate::ui_text_input::TextInputSpec::new(
                    "inventory-filter-hours",
                    crate::ui_text_input::TextInputKind::NonNegativeInteger,
                )
            },
            step: HOURS_AGO_STEP,
        },
    )
    .field;
    // Each unit after its field is the field's caption.
    let hours_label = spawn_label(
        commands,
        range_row,
        "inventory-filter-hours-label",
        font_size,
    );
    commands.entity(hours_field).insert(LabelledBy(hours_label));
    let days_field = crate::ui_spinner::spawn_spinner(
        commands,
        range_row,
        &crate::ui_spinner::SpinnerSpec {
            input: crate::ui_text_input::TextInputSpec {
                initial: "0".to_owned(),
                font_size,
                width_glyphs: 6.0,
                tab_index: 27,
                ..crate::ui_text_input::TextInputSpec::new(
                    "inventory-filter-days",
                    crate::ui_text_input::TextInputKind::NonNegativeInteger,
                )
            },
            step: DAYS_AGO_STEP,
        },
    )
    .field;
    let days_label = spawn_label(
        commands,
        range_row,
        "inventory-filter-days-label",
        font_size,
    );
    commands.entity(days_field).insert(LabelledBy(days_label));

    // Reset.
    let reset_row = commands
        .spawn((
            Node {
                ..row(Val::Px(6.0))
            },
            ChildOf(content),
        ))
        .id();
    let reset = spawn_text_button(commands, reset_row, "inventory-filter-reset", 28, font_size);
    commands.entity(reset).observe(
        |press: On<PointerPress>,
         mut state: ResMut<InventoryFilterState>,
         ui: Option<Res<InventoryFiltersUi>>,
         mut fields: Query<&mut EditableText>| {
            if press.button != PointerButton::Primary {
                return;
            }
            apply_reset(&mut state, ui.as_deref(), &mut fields);
        },
    );

    InventoryFiltersUi {
        hours_field,
        days_field,
    }
}

/// Spawn one toggle: the shared checkbox widget, carrying its own translated
/// caption so a click on the words toggles too. The caller attaches the marker
/// component and the `ValueChange` observer.
fn spawn_toggle_row(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    tab_index: i32,
    font_size: f32,
) -> Entity {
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
    checkbox.checkbox
}

/// Spawn a bordered text button with a translated label.
fn spawn_text_button(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    tab_index: i32,
    font_size: f32,
) -> Entity {
    ui_spawn::spawn_button(
        commands,
        parent,
        ButtonSpec::bordered(
            UiLabel::key(label_key),
            format!("inventory-filter-button:{label_key}"),
        )
        .tab_index(tab_index)
        .colors(BUTTON_BACKGROUND, BUTTON_BORDER)
        .label_color(LABEL_COLOR)
        .font_size(font_size),
    )
    .button
}

/// Spawn a plain translated label, and return it.
fn spawn_label(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    font_size: f32,
) -> Entity {
    ui_spawn::spawn_label(
        commands,
        parent,
        UiLabel::key(label_key),
        LABEL_COLOR,
        font_size,
    )
}

/// Fold the hours / days numeric fields into the state when they change.
fn read_range_fields(
    ui: Option<Res<InventoryFiltersUi>>,
    fields: Query<&EditableText>,
    mut state: ResMut<InventoryFilterState>,
) {
    let Some(ui) = ui else {
        return;
    };
    let read = |entity: Entity| -> Option<u32> {
        fields
            .get(entity)
            .ok()
            .and_then(|field| field.value().to_string().trim().parse::<u32>().ok())
    };
    let hours = read(ui.hours_field).unwrap_or(0);
    let days = read(ui.days_field).unwrap_or(0);
    if hours != state.hours || days != state.days {
        state.hours = hours;
        state.days = days;
        state.recompute_cutoff();
    }
}

/// Reset the filter to its defaults and blank the two range fields so the
/// display matches (an empty field reads back as zero). Shared by the
/// floater's Reset button and the gear menu's Reset Filters entry.
pub(crate) fn apply_reset(
    state: &mut InventoryFilterState,
    ui: Option<&InventoryFiltersUi>,
    fields: &mut Query<&mut EditableText>,
) {
    state.reset();
    if let Some(ui) = ui {
        for field in [ui.hours_field, ui.days_field] {
            if let Ok(mut text) = fields.get_mut(field) {
                text.clear();
            }
        }
    }
}

/// Move every toggle's `Checked` to what the filter says (write-guarded, so a
/// quiet frame costs comparisons only).
///
/// The marker is the whole of it — `.sk-checkbox:checked` draws the mark — which
/// is what lets a filter changed from anywhere (the All / None buttons, a reset)
/// reach the boxes without a second paint path.
fn sync_toggle_ticks(
    state: Res<InventoryFilterState>,
    types: Query<(Entity, &TypeToggle, Has<Checked>)>,
    worn: Query<(Entity, Has<Checked>), With<WornToggle>>,
    since: Query<(Entity, Has<Checked>), With<SinceLoginToggle>>,
    directions: Query<(Entity, &DirectionToggle, Has<Checked>)>,
    mut commands: Commands,
) {
    if !state.is_changed() {
        return;
    }
    let mut set = |entity: Entity, ticked: bool, on: bool| {
        if on && !ticked {
            commands.entity(entity).insert(Checked);
        } else if !on && ticked {
            commands.entity(entity).remove::<Checked>();
        }
    };
    for (entity, toggle, ticked) in &types {
        set(entity, ticked, state.filter.types.contains(toggle.0));
    }
    for (entity, ticked) in &worn {
        set(entity, ticked, state.filter.worn_only);
    }
    for (entity, ticked) in &since {
        set(entity, ticked, state.filter.since_login);
    }
    for (entity, toggle, ticked) in &directions {
        set(entity, ticked, state.filter.direction == toggle.0);
    }
}

#[cfg(test)]
mod tests {
    use super::{DateDirection, InventoryFilterState, ItemFilter, TypeFilter, TypeFilterSet};
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{
        AgentKey, AssetType, InventoryFolderKey, InventoryKey, InventoryType, ItemInfo,
        Permissions5, Uuid,
    };

    /// A minimal item of a type, created at a unix time.
    fn item(inv_type: InventoryType, created: i32) -> ItemInfo {
        ItemInfo {
            item_id: InventoryKey::from(Uuid::from_u128(1)),
            folder_id: InventoryFolderKey::from(Uuid::from_u128(2)),
            name: "Thing".to_owned(),
            description: String::new(),
            asset_id: Uuid::from_u128(3),
            asset_type: AssetType::Object,
            inv_type,
            flags: 0,
            sale: sl_client_bevy::SaleInfo::default(),
            creation_date: created,
            owner: sl_client_bevy::OwnerKey::Agent(AgentKey::from(Uuid::from_u128(4))),
            last_owner_id: Uuid::nil(),
            creator_id: AgentKey::from(Uuid::from_u128(4)),
            group: None,
            permissions: Permissions5::default(),
        }
    }

    /// The default filter narrows nothing and passes everything.
    #[test]
    fn default_filter_is_inactive_and_passes() {
        let filter = ItemFilter::default();
        assert!(!filter.is_active());
        assert!(filter.passes(&item(InventoryType::Texture, 100), false, 1_000, 500));
        // Even a type outside the thirteen groups passes un-narrowed.
        assert!(filter.passes(&item(InventoryType::Category, 100), false, 1_000, 500));
    }

    /// Unticking a type box hides that group (and the outside-group types),
    /// keeps the rest.
    #[test]
    fn type_boxes_narrow_by_group() {
        let mut filter = ItemFilter::default();
        filter.types.set(TypeFilter::Texture, false);
        assert!(filter.is_active());
        assert!(!filter.passes(&item(InventoryType::Texture, 0), false, 0, 0));
        assert!(filter.passes(&item(InventoryType::Sound, 0), false, 0, 0));
        // Attachments and mesh ride under the Objects box.
        assert!(filter.passes(&item(InventoryType::Attachment, 0), false, 0, 0));
        // Outside the groups: hidden once narrowed.
        assert!(!filter.passes(&item(InventoryType::Category, 0), false, 0, 0));
        // The None mask hides every group.
        filter.types = TypeFilterSet::none();
        assert!(!filter.passes(&item(InventoryType::Sound, 0), false, 0, 0));
    }

    /// The worn and since-login switches gate on the caller-provided facts.
    #[test]
    fn worn_and_since_login_gate() {
        let filter = ItemFilter {
            worn_only: true,
            ..ItemFilter::default()
        };
        assert!(filter.passes(&item(InventoryType::Wearable, 0), true, 0, 0));
        assert!(!filter.passes(&item(InventoryType::Wearable, 0), false, 0, 0));

        let filter = ItemFilter {
            since_login: true,
            ..ItemFilter::default()
        };
        assert!(filter.passes(&item(InventoryType::Texture, 900), false, 1_000, 800));
        assert!(!filter.passes(&item(InventoryType::Texture, 700), false, 1_000, 800));
    }

    /// The hours/days cutoff keeps newer or older items by direction.
    #[test]
    fn date_range_cuts_both_ways() {
        // Cutoff two hours ago; now = 10_000.
        let newer = ItemFilter {
            cutoff_hours: 2,
            direction: DateDirection::Newer,
            ..ItemFilter::default()
        };
        let old_item = item(InventoryType::Texture, 10_000 - 3 * 3600);
        let new_item = item(InventoryType::Texture, 10_000 - 3600);
        assert!(newer.passes(&new_item, false, 10_000, 0));
        assert!(!newer.passes(&old_item, false, 10_000, 0));

        let older = ItemFilter {
            cutoff_hours: 2,
            direction: DateDirection::Older,
            ..ItemFilter::default()
        };
        assert!(older.passes(&old_item, false, 10_000, 0));
        assert!(!older.passes(&new_item, false, 10_000, 0));
    }

    /// Ticking exactly one box shows exactly the inventory types filed under it:
    /// every box against every type the filter knows how to file.
    #[test]
    fn each_box_alone_shows_exactly_its_own_types() {
        let types = [
            InventoryType::Animation,
            InventoryType::CallingCard,
            InventoryType::Wearable,
            InventoryType::Gesture,
            InventoryType::Landmark,
            InventoryType::Material,
            InventoryType::Notecard,
            InventoryType::Object,
            InventoryType::Attachment,
            InventoryType::Mesh,
            InventoryType::Script,
            InventoryType::Sound,
            InventoryType::Texture,
            InventoryType::Snapshot,
            InventoryType::Settings,
            InventoryType::Category,
        ];
        for only in TypeFilter::ALL {
            let mut filter = ItemFilter {
                types: TypeFilterSet::none(),
                ..ItemFilter::default()
            };
            filter.types.set(only, true);
            for inv_type in types {
                assert_eq!(
                    filter.passes(&item(inv_type, 0), false, 0, 0),
                    TypeFilter::of(inv_type) == Some(only),
                    "{inv_type:?} with only {only:?} ticked"
                );
            }
        }
    }

    /// The cutoff instant itself is "newer", not "older", so the two directions
    /// split the timeline without overlap or gap; and the same goes for the login
    /// instant under since-login.
    #[test]
    fn the_cutoff_instant_belongs_to_newer() {
        let at_cutoff = item(InventoryType::Texture, 10_000 - 2 * 3600);
        let newer = ItemFilter {
            cutoff_hours: 2,
            direction: DateDirection::Newer,
            ..ItemFilter::default()
        };
        let older = ItemFilter {
            direction: DateDirection::Older,
            ..newer
        };
        assert!(newer.passes(&at_cutoff, false, 10_000, 0));
        assert!(!older.passes(&at_cutoff, false, 10_000, 0));

        let since_login = ItemFilter {
            since_login: true,
            ..ItemFilter::default()
        };
        assert!(since_login.passes(&item(InventoryType::Texture, 800), false, 1_000, 800));
    }

    /// The dimensions combine with AND: an item has to clear every one that is
    /// switched on, and failing any single one hides it.
    #[test]
    fn every_switched_on_dimension_must_pass() {
        let mut filter = ItemFilter {
            worn_only: true,
            since_login: true,
            cutoff_hours: 1,
            direction: DateDirection::Newer,
            ..ItemFilter::default()
        };
        filter.types.set(TypeFilter::Texture, false);
        let (now, login) = (100_000_i32, 98_200_i32);
        let (now_unix, login_unix) = (i64::from(now), i64::from(login));
        let fresh_wearable = item(InventoryType::Wearable, now - 60);
        assert!(
            filter.passes(&fresh_wearable, true, now_unix, login_unix),
            "clears all four"
        );
        assert!(
            !filter.passes(&fresh_wearable, false, now_unix, login_unix),
            "not worn"
        );
        assert!(
            !filter.passes(
                &item(InventoryType::Texture, now - 60),
                true,
                now_unix,
                login_unix
            ),
            "an unticked type"
        );
        assert!(
            !filter.passes(
                &item(InventoryType::Wearable, login - 1),
                true,
                now_unix,
                login_unix
            ),
            "before login, though inside the hour"
        );
        let mut wide_login = filter;
        wide_login.since_login = false;
        assert!(
            !wide_login.passes(
                &item(InventoryType::Wearable, now - 7200),
                true,
                now_unix,
                login_unix
            ),
            "outside the hour"
        );
    }

    /// The finder's days and hours spinners add up to one cutoff, which is capped
    /// rather than overflowing, and Reset clears both parts with it.
    #[test]
    fn the_spinners_add_up_to_a_capped_cutoff() {
        let mut state = InventoryFilterState {
            days: 2,
            hours: 5,
            ..InventoryFilterState::default()
        };
        state.recompute_cutoff();
        assert_eq!(state.filter.cutoff_hours, 53);

        state.days = u32::MAX;
        state.recompute_cutoff();
        assert_eq!(state.filter.cutoff_hours, 1_000_000, "capped, not wrapped");

        state.reset();
        assert_eq!(state.filter, ItemFilter::default());
        assert_eq!((state.days, state.hours), (0, 0));
    }
}
