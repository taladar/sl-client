//! The **Experiences floater** (`viewer-experiences-floater`): the surface that
//! manages every experience the agent has a relationship with — the ones they
//! have allowed or blocked, the ones they administer, contribute to or own, the
//! grid-wide search for more, and the log of what the joined ones have actually
//! done.
//!
//! # Seven tabs, mirroring `LLFloaterExperiences`
//!
//! The reference builds one tab container holding a search panel
//! (`LLPanelExperiencePicker`), five identical experience lists
//! (`LLPanelExperiences`: Allowed, Blocked, Admin, Contrib, Owned) and the event
//! log (`LLPanelExperienceLog`). This window is the same seven, in the same
//! order. Each list is one capability's reply:
//!
//! | Tab | Command | Reply |
//! | --- | --- | --- |
//! | Allowed / Blocked | [`Command::RequestExperiencePermissions`] | [`SlSessionEvent::ExperiencePermissions`] |
//! | Admin | [`Command::RequestAdminExperiences`] | [`SlSessionEvent::AdminExperiences`] |
//! | Contributor | [`Command::RequestCreatorExperiences`] | [`SlSessionEvent::CreatorExperiences`] |
//! | Owned | [`Command::RequestOwnedExperiences`] | [`SlSessionEvent::OwnedExperiences`] |
//! | Search | [`Command::FindExperiences`] | [`SlSessionEvent::ExperienceSearchResults`] |
//!
//! Every one of those replies is a list of **ids**; the names, ratings and
//! owners the rows show come from [`Command::RequestExperienceInfo`], asked once
//! per id this window has not seen before and folded in as
//! [`SlSessionEvent::ExperienceInfo`] arrives — the same request-if-unknown
//! shape the group-name cache uses.
//!
//! # One list mechanism, not three
//!
//! All seven lists are the shared
//! [table widget](sl_viewer_ui_widgets::ui_table) over
//! [virtualized, recycled rows](sl_viewer_ui_core::virtual_list): the rows are
//! pooled and *bound* to whatever the list currently holds, never despawned and
//! respawned when the data moves. That is the rule — a floater builds its
//! content once and updates it in place — that the previous two-list version of
//! this window broke, and the events list, which grows with time rather than
//! with anything bounded, is the one that made it matter.
//!
//! It also moves the per-row **Forget** button out of the rows and into the
//! tab's action row, which is where the reference has it
//! (`LLPanelExperiences`'s `button_panel`, and the picker's `profile_btn`):
//! a pooled row is a *view* of an item, so an action bound into one would have
//! to be rebound on every scroll. Select a row, then act on it.
//!
//! # A forget is a fire-and-forget
//!
//! Opening the window (or **Refresh**) issues the five list GETs. The
//! permissions GET's reply is the authoritative full allowed / blocked pair —
//! but so, on the wire, is the reply to a **mutation**: the
//! `ExperiencePreferences` PUT / DELETE answers with only the single edited
//! experience, which `sl-proto` collapses into the *same*
//! [`SlSessionEvent::ExperiencePermissions`] event with empty lists. So a
//! permissions event is taken as a full list **only** while a GET this window
//! issued is outstanding (`pending_full_list`); a mutation reply, arriving with
//! no GET pending, is ignored and the optimistic update stands.
//!
//! # Search paging
//!
//! `FindExperiences` is paged, and the Next / Prev arrows are enabled from the
//! grid's own `next_page_url` / `previous_page_url` markers, carried through as
//! [`sl_client_bevy::ExperienceSearchPage::has_next_page`] / `has_previous_page` — the same two
//! bits the reference reads (`LLPanelExperiencePicker::processResponse`). Only
//! the grid can answer "is there another page": it counted the matches this
//! page was cut from, and the page itself cannot say.
//!
//! A grid that sends neither marker therefore offers no paging at all, which is
//! what the reference does with such a reply — and better than guessing from
//! the row count, which offers a Next onto nothing whenever the result set is
//! an exact multiple of the page size.
//!
//! # Refusals and divergences
//!
//! - The Owned tab's **acquire** button (the reference's `sendPurchaseRequest`)
//!   is not built: there is no purchase command in our protocol surface, and a
//!   button that could only fail is worse than no button.
//! - The rating filter on the search tab persists the **rating code**, not the
//!   combo index the reference's `ExperienceSearchMaturity` stores, so
//!   reordering the list cannot silently change a saved filter.
//!
//! The in-the-moment grant prompt — the toast a script pops to *join* an
//! experience — is [`crate::experience_permission`]; one experience's own page
//! is [`crate::experience_profile`].
//!
//! Reference (Firestorm, read-only): `llfloaterexperiences`,
//! `llpanelexperiences`, `llpanelexperiencepicker`, `llpanelexperiencelog`,
//! `panel_experience_search.xml`, `panel_experience_log.xml`.

use bevy::ecs::system::RunSystemOnce as _;
use bevy::input_focus::InputFocus;
use bevy::prelude::*;

use crate::ui_spawn::{self, ButtonKind, ButtonSpec, UiLabel};
use bevy::text::EditableText;
use bevy::ui_widgets::Activate;
use bevy_flair::style::components::ClassList;
use sl_viewer_ui_core::skin::{DISABLED_TEXT_CLASS, TEXT_CLASS, set_state_class, text_role};
use std::collections::BTreeSet;

use sl_client_bevy::{
    AgentKey, CAP_GET_EXPERIENCES, Command, ExperienceInfo, ExperienceKey, ExperiencePermission,
    SlCommand, SlEvent, SlGrantedCapabilities, SlSessionEvent, Uuid,
};
use sl_l10n::{DateTimeLength, DateTimeStyle};
use sl_settings::{Scope, SettingValue};

use crate::experience_log::{
    ExperienceLog, LoggedExperienceEvent, SETTING_NOTIFY_ALL, permission_short,
};
use crate::experience_profile::{
    MATURITY_ADULT, MATURITY_GENERAL, MATURITY_KEYS, MATURITY_MODERATE, OpenExperienceProfile,
    maturity_from_index, maturity_index, maturity_key,
};
use crate::experience_search::{
    COL_SEARCH_NAME, COL_SEARCH_OWNER, COL_SEARCH_RATING, EXPERIENCES_UNAVAILABLE, ExperienceInfos,
    ExperienceRow, SEARCH_COLUMNS, SearchProgress, compare_ci, experience_label, render_rows,
    sort_experience_rows,
};
use crate::floater::{FloaterCaps, FloaterSpec, spawn_floater};
use crate::i18n::{TransArgs, Translated, Translator};
use crate::notifications::ShowNotification;
use crate::settings::ViewerSettings;
use crate::settings_binding::{SettingBinding, bound_checkbox};
use crate::skin_palette::SkinPalette;
use crate::ui::{UiPanelShown, UiRoot, UiScaffoldSystems, column, row};
use crate::ui_checkbox::{CheckboxSpec, spawn_checkbox};
use crate::ui_combo::{ComboChanged, ComboSelection, ComboSpec, spawn_combo};
use crate::ui_element::ElementCx;
use crate::ui_font::UiFont;
use crate::ui_search::{SearchFieldSpec, spawn_search_field};
use crate::ui_tab::{
    DEFAULT_ELLIPSIS, TabPlacement, TabSpec, fill_tab_container, spawn_tab_container,
};
use crate::ui_table::{
    SpecimenTable, TableAlign, TableColumn, TableColumnKind, TableColumnWidth, TableRowCells,
    TableSelectionMode, TableSortDefault, TableSpec, TableState, keep_order, order_by_sort_keys,
    register_table_settings, set_table_cell, spawn_specimen_table_rows, spawn_table,
    spawn_table_row,
};
use crate::virtual_list::{VirtualList, VirtualRow, layout_virtual_lists};
use crate::world_api::AvatarState;

/// The floater's id (its geometry-persistence key and menu target).
pub const EXPERIENCES_FLOATER_ID: &str = "experiences";

/// The persisted-settings section this window's knobs live under — the same one
/// [`crate::experience_log`] uses, because they are one feature's settings.
pub(crate) const EXPERIENCES_SECTION: &[&str] = &["experiences"];

/// The search tab's max-content-rating filter, stored as a `sim_access` **rating
/// code** (see the module docs' divergence note).
pub const SETTING_SEARCH_MATURITY: &str = "ExperienceSearchMaturity";

/// The list / body text size, in logical pixels.
const FONT_SIZE: f32 = 13.0;

/// A table row's height, in logical pixels.
const ROW_HEIGHT: f32 = 18.0;

/// The least height a pane's table takes, in logical pixels — see
/// [`spawn_pane_table`] for why a floor is needed at all.
const LIST_MIN_HEIGHT: f32 = 160.0;

/// The floater content's size, in logical pixels.
const CONTENT_SIZE: Vec2 = Vec2::new(620.0, 400.0);

/// The floater's least content size, in logical pixels.
const MIN_CONTENT_SIZE: Vec2 = Vec2::new(440.0, 280.0);

/// The tab strip's width, in logical pixels — a fixed width is what turns on
/// the strip's label truncation, which is the whole reason the strip is
/// vertical (see [`spawn_experiences_floater`]).
const STRIP_WIDTH: f32 = 124.0;

/// The primary body text colour.
const TEXT_COLOR: Color = SkinPalette::FALLBACK.text_primary;

/// A dimmer secondary text colour (table headers, the short-id fallback).
const DIM_TEXT_COLOR: Color = SkinPalette::FALLBACK.text_muted;

/// A button's fallback background — the skin's `.sk-button` overrides it.
const BUTTON_BACKGROUND: Color = Color::srgb(0.16, 0.19, 0.25);

/// A button's fallback border — the skin's `.sk-button` overrides it.
const BUTTON_BORDER: Color = Color::srgb(0.40, 0.50, 0.62);

// ---------------------------------------------------------------------------
// Tables.
// ---------------------------------------------------------------------------

/// The name column of an experience list.
const COL_LIST_NAME: usize = 0;

/// The rating column of an experience list.
const COL_LIST_RATING: usize = 1;

/// The time column of the event log.
const COL_EVENT_TIME: usize = 0;

/// The kind column of the event log.
const COL_EVENT_KIND: usize = 1;

/// The experience column of the event log.
const COL_EVENT_EXPERIENCE: usize = 2;

/// The object column of the event log.
const COL_EVENT_OBJECT: usize = 3;

/// The two columns every experience list shows.
static LIST_COLUMNS: [TableColumn; 2] = [
    TableColumn {
        header_key: "experiences-col-name",
        token: "name",
        kind: TableColumnKind::Text,
        width: TableColumnWidth::Flex(1.0),
        align: TableAlign::Start,
        sortable: true,
    },
    TableColumn {
        header_key: "experiences-col-rating",
        token: "rating",
        kind: TableColumnKind::Text,
        width: TableColumnWidth::Fixed { default: 84.0 },
        align: TableAlign::Start,
        sortable: true,
    },
];

/// Every list sorts by name ascending until the person says otherwise — the
/// reference's `LLExperienceItemComparator`.
static LIST_SORT: [TableSortDefault; 1] = [TableSortDefault {
    column: COL_LIST_NAME,
    ascending: true,
}];

/// One experience list's table spec. A `const fn` rather than five hand-copied
/// literals, because the five differ only in where they persist.
const fn list_table(
    element: &'static str,
    sort_setting: &'static str,
    widths_setting: &'static str,
) -> TableSpec {
    TableSpec {
        element,
        columns: &LIST_COLUMNS,
        selection: TableSelectionMode::Single,
        default_sort: &LIST_SORT,
        builtin_sort: true,
        row_height: ROW_HEIGHT,
        font_size: FONT_SIZE,
        header_color: DIM_TEXT_COLOR,
        cell_color: TEXT_COLOR,
        column_gap: 4.0,
        row_padding: 4.0,
        sort_setting: Some(sort_setting),
        widths_setting: Some(widths_setting),
    }
}

/// The Allowed tab's table.
static ALLOWED_TABLE: TableSpec = list_table(
    "experiences-allowed",
    "ExperiencesAllowedSort",
    "ExperiencesAllowedWidths",
);

/// The Blocked tab's table.
static BLOCKED_TABLE: TableSpec = list_table(
    "experiences-blocked",
    "ExperiencesBlockedSort",
    "ExperiencesBlockedWidths",
);

/// The Admin tab's table.
static ADMIN_TABLE: TableSpec = list_table(
    "experiences-admin",
    "ExperiencesAdminSort",
    "ExperiencesAdminWidths",
);

/// The Contributor tab's table.
static CONTRIBUTOR_TABLE: TableSpec = list_table(
    "experiences-contributor",
    "ExperiencesContributorSort",
    "ExperiencesContributorWidths",
);

/// The Owned tab's table.
static OWNED_TABLE: TableSpec = list_table(
    "experiences-owned",
    "ExperiencesOwnedSort",
    "ExperiencesOwnedWidths",
);

/// The search results sort by name, like the reference's
/// `sortByColumnIndex(1, true)`.
static SEARCH_SORT: [TableSortDefault; 1] = [TableSortDefault {
    column: COL_SEARCH_NAME,
    ascending: true,
}];

/// The search tab's table.
static SEARCH_TABLE: TableSpec = TableSpec {
    element: "experiences-search",
    columns: &SEARCH_COLUMNS,
    selection: TableSelectionMode::Single,
    default_sort: &SEARCH_SORT,
    builtin_sort: true,
    row_height: ROW_HEIGHT,
    font_size: FONT_SIZE,
    header_color: DIM_TEXT_COLOR,
    cell_color: TEXT_COLOR,
    column_gap: 4.0,
    row_padding: 4.0,
    sort_setting: Some("ExperiencesSearchSort"),
    widths_setting: Some("ExperiencesSearchWidths"),
};

/// The event log's four columns — the reference's `experience_log_list`.
static EVENT_COLUMNS: [TableColumn; 4] = [
    TableColumn {
        header_key: "experiences-col-time",
        token: "time",
        kind: TableColumnKind::Text,
        width: TableColumnWidth::Fixed { default: 112.0 },
        align: TableAlign::Start,
        sortable: true,
    },
    TableColumn {
        header_key: "experiences-col-event",
        token: "event",
        kind: TableColumnKind::Text,
        width: TableColumnWidth::Fixed { default: 92.0 },
        align: TableAlign::Start,
        sortable: true,
    },
    TableColumn {
        header_key: "experiences-col-experience",
        token: "experience",
        kind: TableColumnKind::Text,
        width: TableColumnWidth::Flex(1.0),
        align: TableAlign::Start,
        sortable: true,
    },
    TableColumn {
        header_key: "experiences-col-object",
        token: "object",
        kind: TableColumnKind::Text,
        width: TableColumnWidth::Flex(1.0),
        align: TableAlign::Start,
        sortable: true,
    },
];

/// The log opens newest-first — what "recent events" means.
static EVENT_SORT: [TableSortDefault; 1] = [TableSortDefault {
    column: COL_EVENT_TIME,
    ascending: false,
}];

/// The events tab's table.
static EVENTS_TABLE: TableSpec = TableSpec {
    element: "experiences-events",
    columns: &EVENT_COLUMNS,
    selection: TableSelectionMode::None,
    default_sort: &EVENT_SORT,
    builtin_sort: true,
    row_height: ROW_HEIGHT,
    font_size: FONT_SIZE,
    header_color: DIM_TEXT_COLOR,
    cell_color: TEXT_COLOR,
    column_gap: 4.0,
    row_padding: 4.0,
    sort_setting: Some("ExperiencesEventsSort"),
    widths_setting: Some("ExperiencesEventsWidths"),
};

// ---------------------------------------------------------------------------
// Panes.
// ---------------------------------------------------------------------------

/// Which of the five id-list tabs a pane is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListTab {
    /// Experiences the agent has allowed.
    Allowed,
    /// Experiences the agent has blocked.
    Blocked,
    /// Experiences the agent administers.
    Admin,
    /// Experiences the agent created (the reference's "Contrib").
    Contributor,
    /// Experiences the agent owns.
    Owned,
}

impl ListTab {
    /// The five tabs, in the reference's order.
    const ALL: [Self; 5] = [
        Self::Allowed,
        Self::Blocked,
        Self::Admin,
        Self::Contributor,
        Self::Owned,
    ];

    /// The tab's Fluent label key.
    const fn label_key(self) -> &'static str {
        match self {
            Self::Allowed => "experiences-tab-allowed",
            Self::Blocked => "experiences-tab-blocked",
            Self::Admin => "experiences-tab-admin",
            Self::Contributor => "experiences-tab-contributor",
            Self::Owned => "experiences-tab-owned",
        }
    }

    /// The tab's table spec.
    const fn spec(self) -> &'static TableSpec {
        match self {
            Self::Allowed => &ALLOWED_TABLE,
            Self::Blocked => &BLOCKED_TABLE,
            Self::Admin => &ADMIN_TABLE,
            Self::Contributor => &CONTRIBUTOR_TABLE,
            Self::Owned => &OWNED_TABLE,
        }
    }

    /// Whether a row in this tab can be forgotten — only the two tabs that are
    /// *preferences* rather than *relationships*.
    const fn forgettable(self) -> bool {
        matches!(self, Self::Allowed | Self::Blocked)
    }
}

/// Which pane of the window a table belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    /// One of the five id lists.
    List(ListTab),
    /// The search results.
    Search,
    /// The event log.
    Events,
}

impl Pane {
    /// The pane's table spec.
    const fn spec(self) -> &'static TableSpec {
        match self {
            Self::List(tab) => tab.spec(),
            Self::Search => &SEARCH_TABLE,
            Self::Events => &EVENTS_TABLE,
        }
    }
}

// ---------------------------------------------------------------------------
// State.
// ---------------------------------------------------------------------------

/// The floater's data: the five id lists, the resolved-metadata cache, the
/// search's own state, the outstanding-GET count that disambiguates a full-list
/// reply from a single-edit reply, and a revision the rebuild watches.
#[derive(Resource, Debug, Default)]
struct ExperiencesState {
    /// The experiences the agent has allowed (accepted).
    allowed: Vec<ExperienceKey>,
    /// The experiences the agent has blocked.
    blocked: Vec<ExperienceKey>,
    /// The experiences the agent administers.
    admin: Vec<ExperienceKey>,
    /// The experiences the agent created.
    contributor: Vec<ExperienceKey>,
    /// The experiences the agent owns.
    owned: Vec<ExperienceKey>,
    /// The current search results, in reply order.
    search: Vec<ExperienceKey>,
    /// The search's progress.
    progress: SearchProgress,
    /// The page the last search asked for (one-based, as the cap numbers them).
    page: i32,
    /// The query the last search asked for, so a Next re-asks the same words.
    query: String,
    /// Resolved experience metadata, folded in as
    /// [`SlSessionEvent::ExperienceInfo`] arrives.
    infos: ExperienceInfos,
    /// The number of [`Command::RequestExperiencePermissions`] GETs whose reply
    /// is still outstanding. A permissions event is treated as an authoritative
    /// full list only while this is non-zero (see the module docs).
    pending_full_list: u32,
    /// Bumped on any change the view rebuild must react to.
    revision: u64,
}

impl ExperiencesState {
    /// Bump the revision so the view rebuild reacts.
    const fn touch(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    /// One list tab's ids.
    fn ids(&self, tab: ListTab) -> &[ExperienceKey] {
        match tab {
            ListTab::Allowed => &self.allowed,
            ListTab::Blocked => &self.blocked,
            ListTab::Admin => &self.admin,
            ListTab::Contributor => &self.contributor,
            ListTab::Owned => &self.owned,
        }
    }

    /// Replace both preference lists from an authoritative GET reply.
    fn set_permissions(&mut self, allowed: Vec<ExperienceKey>, blocked: Vec<ExperienceKey>) {
        self.allowed = allowed;
        self.blocked = blocked;
        self.touch();
    }

    /// Fold a resolved metadata record into the cache.
    fn note_info(&mut self, info: ExperienceInfo) {
        let _previous = self.infos.insert(info.public_id, info);
        self.touch();
    }

    /// Optimistically drop an experience from both preference lists (a forget),
    /// so its row leaves at once.
    fn forget(&mut self, id: ExperienceKey) {
        self.allowed.retain(|other| *other != id);
        self.blocked.retain(|other| *other != id);
        self.touch();
    }

    /// Every id any pane mentions — what the metadata fetch asks about.
    fn mentioned_ids(&self, log: &ExperienceLog) -> Vec<ExperienceKey> {
        let mut ids: Vec<ExperienceKey> = ListTab::ALL
            .iter()
            .flat_map(|tab| self.ids(*tab).iter().copied())
            .chain(self.search.iter().copied())
            .chain(log.entries().iter().map(|entry| entry.experience_id))
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }
}

/// One event-log row, rendered the same way.
#[derive(Debug, Clone, PartialEq, Eq)]
struct EventRow {
    /// When it happened.
    time: String,
    /// What was done (with the repeat count folded in).
    kind: String,
    /// Which experience did it.
    experience: String,
    /// The object it did it with.
    object: String,
}

/// The rendered rows of every pane, rebuilt when anything they are derived from
/// moves.
#[derive(Resource, Debug, Default)]
struct ExperiencesView {
    /// The five id lists' rows, in [`ListTab::ALL`] order.
    lists: [Vec<ExperienceRow>; 5],
    /// The search results' rows.
    search: Vec<ExperienceRow>,
    /// The event log's rows.
    events: Vec<EventRow>,
    /// The state revision these rows were built from.
    built_revision: Option<u64>,
    /// The log revision these rows were built from.
    built_log_revision: Option<u64>,
    /// The sort revisions these rows were built from, one per pane.
    built_sorts: [u64; 7],
}

impl ExperiencesView {
    /// One list tab's rendered rows.
    fn list(&self, tab: ListTab) -> &[ExperienceRow] {
        self.lists.get(list_index(tab)).map_or(&[], Vec::as_slice)
    }

    /// One pane's rendered experience rows (the events pane has none).
    fn rows(&self, pane: Pane) -> &[ExperienceRow] {
        match pane {
            Pane::List(tab) => self.list(tab),
            Pane::Search => &self.search,
            Pane::Events => &[],
        }
    }
}

/// A list tab's index into [`ExperiencesView::lists`].
const fn list_index(tab: ListTab) -> usize {
    match tab {
        ListTab::Allowed => 0,
        ListTab::Blocked => 1,
        ListTab::Admin => 2,
        ListTab::Contributor => 3,
        ListTab::Owned => 4,
    }
}

/// A pane's index into [`ExperiencesView::built_sorts`].
const fn pane_index(pane: Pane) -> usize {
    match pane {
        Pane::List(tab) => list_index(tab),
        Pane::Search => 5,
        Pane::Events => 6,
    }
}

/// The floater's entities the systems act on.
#[derive(Resource, Debug)]
pub(crate) struct ExperiencesUi {
    /// The floater root entity (carries [`UiPanelShown`]).
    pub(crate) panel: Entity,
    /// Each pane's table root and viewport, in [`pane_index`] order.
    panes: [PaneHandles; 7],
    /// The search field.
    search_field: Entity,
    /// The search status / paging line.
    search_status: Entity,
    /// The search tab's rating filter combo.
    maturity_combo: Entity,
}

/// One pane's table entities.
#[derive(Debug, Clone, Copy)]
struct PaneHandles {
    /// The table root (carries [`TableState`]).
    table: Entity,
    /// The virtualized viewport (carries [`VirtualList`]).
    viewport: Entity,
}

/// On a pane's viewport, so the shared row pool systems know which list a
/// freshly-recycled row belongs to without a system per pane.
#[derive(Component, Debug, Clone, Copy)]
struct PaneViewport {
    /// Which pane this viewport shows.
    pane: Pane,
    /// The table root the rows take their column widths from.
    table: Entity,
}

/// Which of the window's non-row buttons a node is.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum ExperiencesButton {
    /// Re-read every list.
    Refresh,
    /// Open the selected row's profile.
    Profile(Pane),
    /// Forget the selected experience.
    Forget(ListTab),
    /// Run the search from page one.
    Find,
    /// Step the search page (`true` forward).
    Page(bool),
    /// Empty the event log.
    ClearEvents,
}

impl ExperiencesButton {
    /// The button's name suffix: what it does, not which pane it sits in — a
    /// window shows one pane at a time.
    const fn slug(self) -> &'static str {
        match self {
            Self::Refresh => "refresh",
            Self::Profile(_) => "profile",
            Self::Forget(_) => "forget",
            Self::Find => "find",
            Self::Page(true) => "next",
            Self::Page(false) => "previous",
            Self::ClearEvents => "clear-events",
        }
    }
}

// ---------------------------------------------------------------------------
// Plugin.
// ---------------------------------------------------------------------------

/// Register the experiences-search setting.
pub fn register_settings(settings: &mut ViewerSettings) {
    settings.register_in(
        EXPERIENCES_SECTION,
        SETTING_SEARCH_MATURITY,
        SettingValue::I32(MATURITY_GENERAL),
        "setting-desc-ExperienceSearchMaturity",
    );
}

/// The plugin owning the Experiences floater.
#[derive(Debug)]
pub struct ExperiencesPlugin;

impl Plugin for ExperiencesPlugin {
    /// Register the state and systems, and spawn the (hidden) floater.
    fn build(&self, app: &mut App) {
        app.init_resource::<ExperiencesState>()
            .init_resource::<ExperiencesView>()
            .init_resource::<SlGrantedCapabilities>()
            .add_message::<ShowNotification>()
            .add_systems(
                Startup,
                spawn_experiences_floater.after(UiScaffoldSystems::SpawnRoot),
            )
            .add_systems(
                Update,
                (
                    register_experience_tables,
                    request_lists_on_show,
                    ingest_experience_events,
                    request_unknown_experience_infos,
                    find_experiences_on_enter,
                    track_maturity_filter,
                    rebuild_experience_views,
                    paint_experience_actions,
                )
                    .chain()
                    .before(layout_virtual_lists),
            )
            // The row pool is filled by `layout_virtual_lists`, so the two
            // passes that build and bind those rows have to follow it — the
            // ordering every other table consumer uses. Before it, a row
            // spawned this frame would only be populated on the next.
            .add_systems(
                Update,
                (populate_experience_rows, bind_experience_rows)
                    .chain()
                    .after(layout_virtual_lists),
            );
    }
}

/// Register every table's persisted sort / widths and seed the rating filter
/// from the store, once both the settings store and the window's widgets exist
/// (the store is built after this plugin's `Startup`).
fn register_experience_tables(
    ui: Option<Res<ExperiencesUi>>,
    settings: Option<ResMut<ViewerSettings>>,
    mut combos: Query<&mut ComboSelection>,
    mut done: Local<bool>,
) {
    if *done {
        return;
    }
    let (Some(ui), Some(mut settings)) = (ui, settings) else {
        return;
    };
    *done = true;
    for pane in every_pane() {
        register_table_settings(&mut settings, EXPERIENCES_SECTION, pane.spec());
    }
    let wanted = maturity_index(search_ceiling(Some(&settings)));
    if let Ok(mut combo) = combos.get_mut(ui.maturity_combo)
        && combo.active != wanted
    {
        combo.active = wanted;
    }
}

/// Every pane, in [`pane_index`] order.
const fn every_pane() -> [Pane; 7] {
    [
        Pane::List(ListTab::Allowed),
        Pane::List(ListTab::Blocked),
        Pane::List(ListTab::Admin),
        Pane::List(ListTab::Contributor),
        Pane::List(ListTab::Owned),
        Pane::Search,
        Pane::Events,
    ]
}

// ---------------------------------------------------------------------------
// Spawn.
// ---------------------------------------------------------------------------

/// The experiences floater's [`FloaterSpec`] — shared with the `FLOATERS`
/// registry, so the swept window is the one the viewer spawns.
#[must_use]
pub fn experiences_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: EXPERIENCES_FLOATER_ID,
        title: "Experiences".to_owned(),
        position: Vec2::new(360.0, 140.0),
        default_size: Some(CONTENT_SIZE),
        min_size: Some(MIN_CONTENT_SIZE),
        dock_host: None,
        caps: FloaterCaps {
            resizable: true,
            minimizable: true,
            closable: true,
            dockable: false,
        },
    }
}

/// Spawn the Experiences floater (hidden): a Refresh row over the seven-tab
/// container, each tab holding its table and its actions.
fn spawn_experiences_floater(mut commands: Commands, root: Res<UiRoot>) {
    let handle = spawn_floater(&mut commands, root.0, experiences_floater_spec());
    commands
        .entity(handle.title_text)
        .insert(Translated::new("experiences-title"));
    let content = spawn_experiences_content(&mut commands, handle.content, FONT_SIZE);
    commands.insert_resource(ExperiencesUi {
        panel: handle.root,
        panes: content.panes,
        search_field: content.search_field,
        search_status: content.search_status,
        maturity_combo: content.maturity_combo,
    });
}

/// The window's content as built: everything [`ExperiencesUi`] keeps of it bar
/// the floater root.
struct ExperiencesContent {
    /// Each pane's table root and viewport, in [`pane_index`] order.
    panes: [PaneHandles; 7],
    /// The search field.
    search_field: Entity,
    /// The search status / paging line.
    search_status: Entity,
    /// The search tab's rating filter combo.
    maturity_combo: Entity,
}

/// Build the window's content into its content slot at `font_size` (the tables
/// keep their static specs' font): the Refresh row over the seven-tab
/// container, each tab holding its table and its actions. Shared by the live
/// floater and the gallery specimen.
fn spawn_experiences_content(
    commands: &mut Commands,
    slot: Entity,
    font_size: f32,
) -> ExperiencesContent {
    // Straight into the floater's own content slot, with no wrapper of its own:
    // the slot is already a gapped column, and a child given `width: 100%`
    // there resolves that percentage against the slot's *border* box while
    // sitting inside its *content* box — so it overflows by exactly the slot's
    // padding, every time. Stretch and `flex_grow` are what fill a slot.
    let content = slot;

    // The Refresh row above the tabs: the reference refreshes every list at
    // once (`refreshContents`), so the control belongs to the window, not to a
    // tab.
    let refresh_row = commands
        .spawn((
            Node {
                justify_content: JustifyContent::End,
                flex_shrink: 0.0,
                ..row(Val::Px(6.0))
            },
            ChildOf(content),
        ))
        .id();
    let _refresh = spawn_action(
        commands,
        refresh_row,
        ("experiences-refresh", ExperiencesButton::Refresh),
        1,
        font_size,
    );

    let mut labels: Vec<String> = vec!["experiences-tab-search".to_owned()];
    labels.extend(ListTab::ALL.iter().map(|tab| tab.label_key().to_owned()));
    labels.push("experiences-tab-events".to_owned());
    // **A vertical strip, where the reference's is horizontal.** Seven labels
    // in a row do not fit a window this wide — not in Latin at scale 1 (they
    // overflow by 16 logical px), and not at all once a translation or a UI
    // scale lengthens them; a horizontal strip answers that by clipping, which
    // slices a label mid-glyph. The reference sidesteps it by *widening the
    // window to the tabs* (`LLFloaterExperiences::resizeToTabs`), which cannot
    // work across scripts. A fixed-width vertical strip truncates each label
    // with the locale's ellipsis instead, and gives the divider that lets the
    // strip be widened by hand — the same answer Preferences already uses for
    // the same reason.
    let tabs = spawn_tab_container(
        commands,
        content,
        &TabSpec {
            element: "experiences-tabs",
            placement: TabPlacement::InlineStart,
            labels: &labels,
            active: 1,
            tab_index: 2,
            font_size,
            strip_width: Some(STRIP_WIDTH),
            ellipsis: DEFAULT_ELLIPSIS,
            translate_labels: true,
            names: &[],
        },
    );
    fill_tab_container(commands, TabPlacement::InlineStart, &tabs);

    let mut panels = tabs.panels.iter().copied();
    let search_panel = panels.next().unwrap_or(content);
    let search = build_search_tab(commands, search_panel, font_size);
    let mut list_handles: Vec<PaneHandles> = Vec::with_capacity(ListTab::ALL.len());
    for tab in ListTab::ALL {
        let panel = panels.next().unwrap_or(content);
        list_handles.push(build_list_tab(commands, panel, tab, font_size));
    }
    let events_panel = panels.next().unwrap_or(content);
    let events = build_events_tab(commands, events_panel, font_size);

    ExperiencesContent {
        panes: [
            pane_at(&list_handles, 0),
            pane_at(&list_handles, 1),
            pane_at(&list_handles, 2),
            pane_at(&list_handles, 3),
            pane_at(&list_handles, 4),
            search.handles,
            events,
        ],
        search_field: search.field,
        search_status: search.status,
        maturity_combo: search.maturity_combo,
    }
}

/// One built list tab's handles, or a duplicate of the first when the tab
/// container came back short (it cannot, but indexing must not be able to
/// panic).
fn pane_at(handles: &[PaneHandles], index: usize) -> PaneHandles {
    handles.get(index).copied().unwrap_or(PaneHandles {
        table: Entity::PLACEHOLDER,
        viewport: Entity::PLACEHOLDER,
    })
}

/// Build one id-list tab: the table over its action row.
fn build_list_tab(
    commands: &mut Commands,
    panel: Entity,
    tab: ListTab,
    font_size: f32,
) -> PaneHandles {
    let pane = Pane::List(tab);
    let handles = spawn_pane_table(commands, panel, pane, font_size);
    let actions = commands
        .spawn((
            Node {
                flex_shrink: 0.0,
                ..row(Val::Px(6.0))
            },
            ChildOf(panel),
        ))
        .id();
    let _profile = spawn_action(
        commands,
        actions,
        ("experiences-profile", ExperiencesButton::Profile(pane)),
        3,
        font_size,
    );
    if tab.forgettable() {
        let _forget = spawn_action(
            commands,
            actions,
            ("experiences-forget", ExperiencesButton::Forget(tab)),
            4,
            font_size,
        );
    }
    handles
}

/// The search tab's handles, returned by [`build_search_tab`].
struct SearchTab {
    /// The results table.
    handles: PaneHandles,
    /// The query field.
    field: Entity,
    /// The status / paging line.
    status: Entity,
    /// The rating filter combo.
    maturity_combo: Entity,
}

/// Build the search tab: the query row, the results table, and the action row.
fn build_search_tab(commands: &mut Commands, panel: Entity, font_size: f32) -> SearchTab {
    let query_row = commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                flex_shrink: 0.0,
                ..row(Val::Px(6.0))
            },
            ChildOf(panel),
        ))
        .id();
    let search = spawn_search_field(
        commands,
        query_row,
        &SearchFieldSpec {
            tab_index: 3,
            font_size,
            min_width: 160.0,
            placeholder: String::new(),
            search_glyph: true,
            ..SearchFieldSpec::new("experiences-query")
        },
    );
    if let Some(placeholder) = search.placeholder {
        commands
            .entity(placeholder)
            .insert(Translated::new("experiences-search-placeholder"));
    }
    let _find = spawn_action(
        commands,
        query_row,
        ("experiences-find", ExperiencesButton::Find),
        4,
        font_size,
    );

    let filter_row = commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                flex_shrink: 0.0,
                ..row(Val::Px(6.0))
            },
            ChildOf(panel),
        ))
        .id();
    commands.spawn((
        Text::default(),
        Translated::new("experiences-search-rating"),
        UiFont::Sans.at(font_size),
        text_role(DIM_TEXT_COLOR),
        Pickable::IGNORE,
        ChildOf(filter_row),
    ));
    let labels: Vec<String> = MATURITY_KEYS.iter().map(|key| (*key).to_owned()).collect();
    let maturity_combo = spawn_combo(
        commands,
        filter_row,
        &ComboSpec {
            element: "experiences-search-rating",
            labels: &labels,
            active: 0,
            tab_index: 5,
            font_size,
            translate_labels: true,
        },
    );

    let handles = spawn_pane_table(commands, panel, Pane::Search, font_size);

    let actions = commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                flex_shrink: 0.0,
                // Three buttons and a status line do not fit one line at every
                // width, scale and language; wrapping moves whole buttons down
                // rather than squeezing each label (see `spawn_action`).
                flex_wrap: FlexWrap::Wrap,
                row_gap: Val::Px(4.0),
                ..row(Val::Px(6.0))
            },
            ChildOf(panel),
        ))
        .id();
    let _profile = spawn_action(
        commands,
        actions,
        (
            "experiences-profile",
            ExperiencesButton::Profile(Pane::Search),
        ),
        6,
        font_size,
    );
    let _prev = spawn_action(
        commands,
        actions,
        ("experiences-page-previous", ExperiencesButton::Page(false)),
        7,
        font_size,
    );
    let _next = spawn_action(
        commands,
        actions,
        ("experiences-page-next", ExperiencesButton::Page(true)),
        8,
        font_size,
    );
    let status = commands
        .spawn((
            Text::default(),
            UiFont::Sans.at(font_size),
            text_role(DIM_TEXT_COLOR),
            Pickable::IGNORE,
            Name::new("experiences-search-status"),
            ChildOf(actions),
        ))
        .id();

    SearchTab {
        handles,
        field: search.field,
        status,
        maturity_combo,
    }
}

/// Build the events tab: the log table over its Notify / Clear controls.
fn build_events_tab(commands: &mut Commands, panel: Entity, font_size: f32) -> PaneHandles {
    let handles = spawn_pane_table(commands, panel, Pane::Events, font_size);
    let controls = commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                justify_content: JustifyContent::SpaceBetween,
                flex_shrink: 0.0,
                ..row(Val::Px(6.0))
            },
            ChildOf(panel),
        ))
        .id();
    spawn_notify_checkbox(commands, controls, font_size);
    let _clear = spawn_action(
        commands,
        controls,
        ("experiences-events-clear", ExperiencesButton::ClearEvents),
        9,
        font_size,
    );
    handles
}

/// Spawn one pane's table, tagging its viewport so the shared row pool systems
/// can tell which pane a recycled row belongs to.
fn spawn_pane_table(
    commands: &mut Commands,
    panel: Entity,
    pane: Pane,
    font_size: f32,
) -> PaneHandles {
    // A floor, not a size: the tab panels scroll their overflow, and inside a
    // scrolling column a purely `flex_grow` table resolves to **zero** height —
    // and a layout sweep passes on that, because a zero-height widget is still
    // laid out. The floor is what guarantees rows on screen; the grow is what
    // lets the table take a resized window.
    let wrapper = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                min_height: Val::Px(LIST_MIN_HEIGHT),
                ..column(Val::Px(2.0))
            },
            ChildOf(panel),
        ))
        .id();
    let table = spawn_table(commands, wrapper, pane.spec(), font_size);
    commands.entity(table.viewport).insert(PaneViewport {
        pane,
        table: table.root,
    });
    PaneHandles {
        table: table.root,
        viewport: table.viewport,
    }
}

/// The settings-bound "notify on every event" checkbox and its label — the
/// reference's `notify_all`, which decides whether a recorded event also raises
/// a toast.
fn spawn_notify_checkbox(commands: &mut Commands, parent: Entity, font_size: f32) {
    let checkbox = spawn_checkbox(
        commands,
        parent,
        &CheckboxSpec {
            element: "experiences-events-notify",
            label: "experiences-events-notify".to_owned(),
            tab_index: 9,
            font_size,
            translate_label: true,
        },
    );
    commands
        .entity(checkbox.checkbox)
        .insert(bound_checkbox(SettingBinding::account(SETTING_NOTIFY_ALL)));
}

/// Spawn one of the window's action buttons — its label key and what it does —
/// wired to the shared observer.
fn spawn_action(
    commands: &mut Commands,
    parent: Entity,
    (label_key, button): (&'static str, ExperiencesButton),
    tab: i32,
    font_size: f32,
) -> Entity {
    // Named per action, so a harness (and an entity dump) can tell the
    // window's buttons apart.
    let entity = ui_spawn::spawn_button(
        commands,
        parent,
        ButtonSpec::bordered(
            UiLabel::key(label_key),
            format!("experiences-action:{}", button.slug()),
        )
        .kind(ButtonKind::Headless)
        .tab_index(tab)
        .border(2.0)
        .colors(BUTTON_BACKGROUND, BUTTON_BORDER)
        .label_class(TEXT_CLASS)
        .font_size(font_size)
        // A button yields by moving to the action row's next line, not by
        // squeezing its label: left to shrink, "◀ Previous" comes out as two
        // lines with the arrow alone on the first.
        .layout(|node| node.flex_shrink = 0.0),
    )
    .button;
    commands
        .entity(entity)
        .insert(button)
        .observe(on_experiences_button);
    entity
}

// ---------------------------------------------------------------------------
// Requests.
// ---------------------------------------------------------------------------

/// Issue every list GET, counting the permissions one so its reply is accepted
/// as authoritative (see `ExperiencesState::pending_full_list`).
///
/// A region that grants no `GetExperiences` (a stock OpenSim, which has no
/// experiences) would answer none of them, and the reference then shows five
/// empty lists with nothing to say why: this window sends nothing and raises
/// [`EXPERIENCES_UNAVAILABLE`] instead.
fn request_lists(
    state: &mut ExperiencesState,
    granted: &SlGrantedCapabilities,
    sl: &mut MessageWriter<SlCommand>,
    notices: &mut MessageWriter<ShowNotification>,
) {
    if granted.refuses(CAP_GET_EXPERIENCES) {
        notices.write(ShowNotification::new(EXPERIENCES_UNAVAILABLE));
        return;
    }
    state.pending_full_list = state.pending_full_list.saturating_add(1);
    sl.write(SlCommand(Command::RequestExperiencePermissions));
    sl.write(SlCommand(Command::RequestOwnedExperiences));
    sl.write(SlCommand(Command::RequestAdminExperiences));
    sl.write(SlCommand(Command::RequestCreatorExperiences));
}

/// When the floater becomes visible, re-read every list — so they are fresh
/// each time it is opened. Fires on the hidden→shown **edge** (tracked in a
/// `Local`), not merely while shown, so it issues one round of GETs per open.
fn request_lists_on_show(
    ui: Option<Res<ExperiencesUi>>,
    panels: Query<&UiPanelShown>,
    mut was_shown: Local<bool>,
    mut state: ResMut<ExperiencesState>,
    granted: Res<SlGrantedCapabilities>,
    mut sl: MessageWriter<SlCommand>,
    mut notices: MessageWriter<ShowNotification>,
) {
    let Some(ui) = ui else {
        return;
    };
    let shown = panels.get(ui.panel).is_ok_and(|panel| panel.0);
    if shown && !*was_shown {
        request_lists(&mut state, &granted, &mut sl, &mut notices);
    }
    *was_shown = shown;
}

/// Ask the grid for the metadata of every id any pane mentions that the cache
/// does not hold yet.
///
/// Remembered in a `Local` so a list that keeps naming an id the grid will not
/// resolve does not re-ask every frame; a record that does arrive lands in
/// `infos` and takes the id out of the filter anyway.
fn request_unknown_experience_infos(
    log: Res<ExperienceLog>,
    state: Res<ExperiencesState>,
    mut asked: Local<BTreeSet<ExperienceKey>>,
    mut sl: MessageWriter<SlCommand>,
) {
    if !log.is_changed() && !state.is_changed() {
        return;
    }
    let unknown: Vec<ExperienceKey> = state
        .mentioned_ids(&log)
        .into_iter()
        .filter(|id| !state.infos.contains_key(id) && !asked.contains(id))
        .collect();
    if unknown.is_empty() {
        return;
    }
    asked.extend(unknown.iter().copied());
    sl.write(SlCommand(Command::RequestExperienceInfo {
        experience_ids: unknown,
    }));
}

// ---------------------------------------------------------------------------
// Ingest.
// ---------------------------------------------------------------------------

/// Fold every arriving experience reply into the state.
fn ingest_experience_events(
    mut events: MessageReader<SlEvent>,
    mut state: ResMut<ExperiencesState>,
) {
    for event in events.read() {
        match &event.0 {
            SlSessionEvent::ExperiencePermissions { allowed, blocked } => {
                // A single-edit reply arrives with no GET pending; the
                // optimistic update already stands (see the module docs).
                if state.pending_full_list == 0 {
                    continue;
                }
                state.pending_full_list = state.pending_full_list.saturating_sub(1);
                state.set_permissions(allowed.clone(), blocked.clone());
            }
            SlSessionEvent::OwnedExperiences(ids) => {
                state.owned.clone_from(ids);
                state.touch();
            }
            SlSessionEvent::AdminExperiences(ids) => {
                state.admin.clone_from(ids);
                state.touch();
            }
            SlSessionEvent::CreatorExperiences(ids) => {
                state.contributor.clone_from(ids);
                state.touch();
            }
            SlSessionEvent::ExperienceSearchResults(page) => {
                state.search = page.infos.iter().map(|info| info.public_id).collect();
                state.progress = SearchProgress::from_page(page);
                for info in &page.infos {
                    if !info.missing {
                        state.note_info(info.clone());
                    }
                }
                state.touch();
            }
            SlSessionEvent::ExperienceInfo(list) => {
                for info in list.iter().filter(|info| !info.missing) {
                    state.note_info(info.clone());
                }
            }
            SlSessionEvent::ExperienceUpdated(info) if !info.missing => {
                state.note_info(info.clone());
            }
            _other => {}
        }
    }
}

// ---------------------------------------------------------------------------
// View.
// ---------------------------------------------------------------------------

/// The name sources an experience row is rendered through, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the avatar mirror an owner
/// resolves in, the group roster, and the settings the columns are read from.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct ExperienceNames<'w> {
    /// The avatar mirror, for an experience's owner.
    avatars: Res<'w, AvatarState>,
    /// The settings the shown columns are read from.
    settings: Option<Res<'w, ViewerSettings>>,
}

/// The experience list's widgets, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the sortable header and the
/// virtualized viewport.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct ExperienceListWidgets<'w, 's> {
    /// The table header, for the sort the rows are ordered by.
    tables: Query<'w, 's, &'static TableState>,
    /// The virtualized viewport, whose item count the rows drive.
    lists: Query<'w, 's, &'static mut VirtualList>,
}

/// What an experiences-floater button reads its target from, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the table's selection and
/// the search field.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct ExperiencesPick<'w, 's> {
    /// The table's selected rows.
    tables: Query<'w, 's, &'static TableState>,
    /// The search field.
    fields: Query<'w, 's, &'static EditableText>,
}

/// The floater's own state, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the fetched experience log
/// and the window's tab / query state.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct ExperiencesButtonState<'w> {
    /// The fetched experiences, keyed by list.
    log: ResMut<'w, ExperienceLog>,
    /// The window's tab and query state.
    state: ResMut<'w, ExperiencesState>,
}

/// What an experiences-floater button raises, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct ExperiencesOut<'w> {
    /// The experience profile a Profile press opens.
    profiles: MessageWriter<'w, OpenExperienceProfile>,
    /// The wire a fetch goes out on.
    sl: MessageWriter<'w, SlCommand>,
    /// What the region grants — whether a fetch has anywhere to go.
    granted: Res<'w, SlGrantedCapabilities>,
    /// The notice a fetch with nowhere to go raises instead.
    notices: MessageWriter<'w, ShowNotification>,
}

/// Rebuild every pane's rendered rows when anything they derive from moved: the
/// state, the log, a table's sort, the name caches or the locale.
fn rebuild_experience_views(
    state: Res<ExperiencesState>,
    log: Res<ExperienceLog>,
    ui: Option<Res<ExperiencesUi>>,
    names: ExperienceNames,
    translator: Translator,
    mut view: ResMut<ExperiencesView>,
    widgets: ExperienceListWidgets,
) {
    let ExperienceNames { avatars, settings } = names;
    let ExperienceListWidgets { tables, mut lists } = widgets;
    let Some(ui) = ui else {
        return;
    };
    let sorts = every_pane().map(|pane| {
        ui.panes
            .get(pane_index(pane))
            .and_then(|handles| tables.get(handles.table).ok())
            .map_or(0, TableState::sort_revision)
    });
    let caches_moved = avatars.is_changed() || translator.changed();
    if !caches_moved
        && view.built_revision == Some(state.revision)
        && view.built_log_revision == Some(log.revision())
        && view.built_sorts == sorts
    {
        return;
    }
    view.built_revision = Some(state.revision);
    view.built_log_revision = Some(log.revision());
    view.built_sorts = sorts;

    for tab in ListTab::ALL {
        let mut rows = render_rows(&state.infos, state.ids(tab), &avatars, &translator);
        sort_experience_rows(&mut rows, &sort_keys(&ui, &tables, Pane::List(tab)));
        if let Some(slot) = view.lists.get_mut(list_index(tab)) {
            *slot = rows;
        }
    }
    // The rating filter hides results rather than re-querying, which is what
    // the reference's `filterContent` does — the cap has no rating parameter.
    let ceiling = search_ceiling(settings.as_deref());
    let visible: Vec<ExperienceKey> = state
        .search
        .iter()
        .copied()
        .filter(|id| {
            state
                .infos
                .get(id)
                .is_none_or(|info| info.maturity <= ceiling)
        })
        .collect();
    let mut search = render_rows(&state.infos, &visible, &avatars, &translator);
    sort_experience_rows(&mut search, &sort_keys(&ui, &tables, Pane::Search));
    view.search = search;

    let mut events: Vec<(i64, EventRow)> = log
        .entries()
        .iter()
        .map(|entry| (entry.unix, render_event(entry, &state, &log, &translator)))
        .collect();
    sort_event_rows(&mut events, &sort_keys(&ui, &tables, Pane::Events));
    view.events = events.into_iter().map(|(_unix, row)| row).collect();

    for pane in every_pane() {
        let count = match pane {
            Pane::Events => view.events.len(),
            _experiences => view.rows(pane).len(),
        };
        if let Some(handles) = ui.panes.get(pane_index(pane))
            && let Ok(mut list) = lists.get_mut(handles.viewport)
            && list.item_count != count
        {
            list.item_count = count;
        }
    }
}

/// One pane's active sort, as `(column token, ascending)` pairs.
fn sort_keys(
    ui: &ExperiencesUi,
    tables: &Query<&TableState>,
    pane: Pane,
) -> Vec<(&'static str, bool)> {
    ui.panes
        .get(pane_index(pane))
        .and_then(|handles| tables.get(handles.table).ok())
        .map(TableState::sort_tokens)
        .unwrap_or_default()
}

/// Render one logged event into its four cells.
fn render_event(
    entry: &LoggedExperienceEvent,
    state: &ExperiencesState,
    log: &ExperienceLog,
    translator: &Translator,
) -> EventRow {
    let time = log
        .civil_local(entry.unix)
        .map_or_else(String::new, |civil| {
            translator.datetime(civil, DateTimeStyle::DateTime, DateTimeLength::Short)
        });
    let short = permission_short(entry.permission, translator);
    let kind = if entry.count > 1 {
        translator.format(
            "experiences-event-kind-repeated",
            &TransArgs::new()
                .text("event", &short)
                .int("count", i64::from(entry.count)),
        )
    } else {
        short
    };
    EventRow {
        time,
        kind,
        experience: experience_label(&state.infos, entry.experience_id),
        object: entry.object_name.clone(),
    }
}

/// Order rendered event rows. Time orders by the entry's own timestamp rather
/// than its rendered text, because a localized date string does not sort
/// chronologically.
fn sort_event_rows(rows: &mut [(i64, EventRow)], keys: &[(&'static str, bool)]) {
    order_by_sort_keys(
        rows,
        keys,
        |token, left, right| match *token {
            "time" => left.0.cmp(&right.0),
            "event" => compare_ci(&left.1.kind, &right.1.kind),
            "experience" => compare_ci(&left.1.experience, &right.1.experience),
            "object" => compare_ci(&left.1.object, &right.1.object),
            _unknown => core::cmp::Ordering::Equal,
        },
        keep_order,
    );
}

// ---------------------------------------------------------------------------
// Row pool.
// ---------------------------------------------------------------------------

/// Build the table cells of each freshly-pooled row, whichever pane it belongs
/// to. One system for all seven lists: the pane is on the viewport the row was
/// pooled under.
fn populate_experience_rows(
    mut commands: Commands,
    new_rows: Query<(Entity, &ChildOf), Added<VirtualRow>>,
    viewports: Query<&PaneViewport>,
) {
    for (row_entity, child_of) in &new_rows {
        let Ok(viewport) = viewports.get(child_of.parent()) else {
            continue;
        };
        spawn_table_row(
            &mut commands,
            row_entity,
            viewport.table,
            viewport.pane.spec(),
        );
    }
}

/// Bind each pooled row to the item it now presents.
fn bind_experience_rows(
    view: Res<ExperiencesView>,
    viewports: Query<&PaneViewport>,
    rows: Query<(Ref<VirtualRow>, &ChildOf, &TableRowCells)>,
    mut texts: Query<(&mut Text, &mut TextColor, Option<&mut ClassList>)>,
) {
    let refresh_all = view.is_changed();
    for (row, child_of, cells) in &rows {
        let Ok(viewport) = viewports.get(child_of.parent()) else {
            continue;
        };
        if !refresh_all && !row.is_changed() {
            continue;
        }
        match viewport.pane {
            Pane::Events => {
                let data = row.index.and_then(|index| view.events.get(index));
                for (column, value) in [
                    (COL_EVENT_TIME, data.map(|row| row.time.as_str())),
                    (COL_EVENT_KIND, data.map(|row| row.kind.as_str())),
                    (
                        COL_EVENT_EXPERIENCE,
                        data.map(|row| row.experience.as_str()),
                    ),
                    (COL_EVENT_OBJECT, data.map(|row| row.object.as_str())),
                ] {
                    if let Some(cell) = cells.cell(column) {
                        set_table_cell(&mut texts, cell, value.unwrap_or(""), TEXT_COLOR);
                    }
                }
            }
            pane => {
                let data = row.index.and_then(|index| view.rows(pane).get(index));
                let columns = if matches!(pane, Pane::Search) {
                    [COL_SEARCH_NAME, COL_SEARCH_RATING, COL_SEARCH_OWNER]
                } else {
                    [COL_LIST_NAME, COL_LIST_RATING, usize::MAX]
                };
                let values = [
                    data.map(|row| row.name.as_str()),
                    data.map(|row| row.rating.as_str()),
                    data.map(|row| row.owner.as_str()),
                ];
                for (column, value) in columns.into_iter().zip(values) {
                    if let Some(cell) = cells.cell(column) {
                        set_table_cell(&mut texts, cell, value.unwrap_or(""), TEXT_COLOR);
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Actions.
// ---------------------------------------------------------------------------

/// Grey the actions that would do nothing: Profile and Forget without a
/// selection, and the paging arrows at the ends of the result set. Also writes
/// the search tab's status / page line.
fn paint_experience_actions(
    ui: Option<Res<ExperiencesUi>>,
    state: Res<ExperiencesState>,
    tables: Query<&TableState>,
    buttons: Query<(&ExperiencesButton, &Children)>,
    translator: Translator,
    // Narrowed to the text itself: the search-status line below still writes
    // content, but the buttons' greying is `.sk-disabled-text` now.
    mut texts: Query<&mut Text>,
    mut classes: Query<&mut ClassList>,
) {
    let Some(ui) = ui else {
        return;
    };
    for (button, children) in &buttons {
        let enabled = match *button {
            ExperiencesButton::Profile(pane) => selected_row(&ui, &tables, pane).is_some(),
            ExperiencesButton::Forget(tab) => selected_row(&ui, &tables, Pane::List(tab)).is_some(),
            ExperiencesButton::Page(true) => state.progress.offers_next(),
            ExperiencesButton::Page(false) => state.progress.offers_previous(),
            _always => true,
        };
        // A marker, not `:disabled`: these presses are already harmless (a
        // Profile with nothing selected acts on nothing), so the button does
        // not refuse input and must not claim to — the same reading
        // `experience_profile.rs` takes.
        for child in children {
            if let Ok(mut list) = classes.get_mut(*child) {
                set_state_class(&mut list, DISABLED_TEXT_CLASS, !enabled);
            }
        }
    }
    let line = state.progress.status_line(state.page, &translator);
    if let Ok(mut text) = texts.get_mut(ui.search_status)
        && text.0 != line
    {
        text.0 = line;
    }
}

/// The experience a pane's selected row stands for, if any.
fn selected_row(ui: &ExperiencesUi, tables: &Query<&TableState>, pane: Pane) -> Option<usize> {
    ui.panes
        .get(pane_index(pane))
        .and_then(|handles| tables.get(handles.table).ok())
        .and_then(TableState::primary_selected)
}

/// Every action button, resolved by its [`ExperiencesButton`] kind.
fn on_experiences_button(
    activate: On<Activate>,
    buttons: Query<&ExperiencesButton>,
    ui: Option<Res<ExperiencesUi>>,
    view: Option<Res<ExperiencesView>>,
    pick: ExperiencesPick,
    books: Option<ExperiencesButtonState>,
    out: Option<ExperiencesOut>,
) {
    // Each optional so a press in a host that has none of the window's state
    // (the gallery's specimen) is a no-op rather than a failed observer.
    let (Some(ui), Some(view), Some(books), Some(out)) = (ui, view, books, out) else {
        return;
    };
    let ExperiencesPick { tables, fields } = pick;
    let ExperiencesButtonState { mut log, mut state } = books;
    let ExperiencesOut {
        mut profiles,
        mut sl,
        granted,
        mut notices,
    } = out;
    let Ok(button) = buttons.get(activate.entity) else {
        return;
    };
    match *button {
        ExperiencesButton::Refresh => request_lists(&mut state, &granted, &mut sl, &mut notices),
        ExperiencesButton::Profile(pane) => {
            if let Some(index) = selected_row(&ui, &tables, pane)
                && let Some(row) = view.rows(pane).get(index)
            {
                profiles.write(OpenExperienceProfile { experience: row.id });
            }
        }
        ExperiencesButton::Forget(tab) => {
            let pane = Pane::List(tab);
            if let Some(index) = selected_row(&ui, &tables, pane)
                && let Some(row) = view.rows(pane).get(index)
            {
                let id = row.id;
                sl.write(SlCommand(Command::SetExperiencePermission {
                    experience_id: id,
                    permission: ExperiencePermission::Forget,
                }));
                state.forget(id);
            }
        }
        ExperiencesButton::Find => {
            let query = fields
                .get(ui.search_field)
                .map(|field| field.value().to_string())
                .unwrap_or_default();
            run_search(&mut state, query, 1, &granted, &mut sl);
        }
        ExperiencesButton::Page(forward) => {
            let page = if forward {
                state.page.saturating_add(1)
            } else {
                state.page.saturating_sub(1).max(1)
            };
            let query = state.query.clone();
            run_search(&mut state, query, page, &granted, &mut sl);
        }
        ExperiencesButton::ClearEvents => log.clear(),
    }
}

/// Run the search from `page`, remembering the query so a paging step re-asks
/// the same words.
fn run_search(
    state: &mut ExperiencesState,
    query: String,
    page: i32,
    granted: &SlGrantedCapabilities,
    sl: &mut MessageWriter<SlCommand>,
) {
    state.query = query;
    state.page = page.max(1);
    state.progress = SearchProgress::start(granted, &state.query, state.page, sl);
    state.search.clear();
    state.touch();
}

/// `Enter` in the query field runs the search — the reference's default button
/// on its `search_panel`.
fn find_experiences_on_enter(
    mut keyboard: ResMut<ButtonInput<KeyCode>>,
    focus: Res<InputFocus>,
    ui: Option<Res<ExperiencesUi>>,
    fields: Query<&EditableText>,
    mut state: ResMut<ExperiencesState>,
    granted: Res<SlGrantedCapabilities>,
    mut sl: MessageWriter<SlCommand>,
) {
    if !keyboard.just_pressed(KeyCode::Enter) {
        return;
    }
    let Some(ui) = ui else {
        return;
    };
    if focus.get() != Some(ui.search_field) {
        return;
    }
    let query = fields
        .get(ui.search_field)
        .map(|field| field.value().to_string())
        .unwrap_or_default();
    run_search(&mut state, query, 1, &granted, &mut sl);
    keyboard.clear_just_pressed(KeyCode::Enter);
}

/// Persist the rating filter when it changes, and re-filter the current page.
fn track_maturity_filter(
    mut changes: MessageReader<ComboChanged>,
    ui: Option<Res<ExperiencesUi>>,
    mut settings: Option<ResMut<ViewerSettings>>,
    mut state: ResMut<ExperiencesState>,
) {
    let Some(ui) = ui else {
        return;
    };
    for change in changes.read() {
        if change.combo != ui.maturity_combo {
            continue;
        }
        if let Some(settings) = settings.as_mut() {
            settings.set(
                Scope::Account,
                SETTING_SEARCH_MATURITY,
                SettingValue::I32(maturity_from_index(change.active)),
            );
        }
        state.touch();
    }
}

/// The highest rating a search result may carry, from the persisted filter.
pub(crate) fn search_ceiling(settings: Option<&ViewerSettings>) -> i32 {
    settings
        .and_then(|settings| settings.store().get_i32(SETTING_SEARCH_MATURITY).ok())
        .unwrap_or(MATURITY_GENERAL)
}

// ---------------------------------------------------------------------------
// Gallery specimen.
// ---------------------------------------------------------------------------

/// The Experiences floater's gallery / `ui_test` specimen, also the
/// `experiences-floater` gallery element: the live content, built by the same
/// `spawn_experiences_content` at the cell's font size, on its default tab
/// (Allowed) with a sample list.
///
/// The rows are what the live view draws: rendered by the same `render_rows`
/// (the rating through the translator, the owner through the group-name cache,
/// here a local one holding the sample group), sorted in the table's default
/// order by `sort_experience_rows`, and pooled / bound into the real table by
/// the table widget's specimen helper with the cells `bind_experience_rows`
/// writes. The first row is selected. That needs the translator, so it runs as
/// a one-shot once the content exists. The other six tabs are built, empty, as
/// the live window builds them.
pub fn spawn_experiences_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: ElementCx,
) -> Entity {
    let content = spawn_experiences_content(commands, parent, cx.font_size);
    let tab = ListTab::Allowed;
    let pane = pane_at(&content.panes, list_index(tab));
    let owner = AgentKey::from(Uuid::from_u128(0x6c));
    let owner_name = cx.text("Example Resident");
    let infos: ExperienceInfos = [
        ("Sample Race Course", MATURITY_GENERAL),
        ("Test Adventure", MATURITY_MODERATE),
        ("Example Arena", MATURITY_ADULT),
    ]
    .into_iter()
    .zip(0x71_u128..)
    .map(|((name, maturity), id)| {
        let key = ExperienceKey::from(Uuid::from_u128(id));
        let info = ExperienceInfo {
            public_id: key,
            name: cx.text(name),
            owner: Some(owner),
            maturity,
            ..ExperienceInfo::default()
        };
        (key, info)
    })
    .collect();
    let ids: Vec<ExperienceKey> = infos.keys().copied().collect();
    let table = SpecimenTable {
        root: pane.table,
        viewport: pane.viewport,
    };
    let keys: Vec<(&'static str, bool)> = LIST_SORT
        .iter()
        .filter_map(|key| {
            LIST_COLUMNS
                .get(key.column)
                .map(|column| (column.token, key.ascending))
        })
        .collect();
    commands.queue(move |world: &mut World| {
        let drawn = world.run_system_once(move |mut commands: Commands, translator: Translator| {
            let mut avatars = AvatarState::default();
            avatars.note_legacy_name(owner, &owner_name);
            let mut rows = render_rows(&infos, &ids, &avatars, &translator);
            sort_experience_rows(&mut rows, &keys);
            // Each row's rating KEY, beside its (possibly untranslated) text:
            // this runs as the gallery spawns, before the locale bundle has
            // loaded, so the translator hands back the bare key and a cell
            // written from it would show `experience-rating-general` for good.
            let rating_keys: Vec<&'static str> = rows
                .iter()
                .map(|row| {
                    infos
                        .get(&row.id)
                        .map_or("experience-rating-general", |info| {
                            maturity_key(info.maturity)
                        })
                })
                .collect();
            let cells: Vec<Vec<(String, Color)>> = rows
                .into_iter()
                .map(|row| vec![(row.name, TEXT_COLOR), (row.rating, TEXT_COLOR)])
                .collect();
            let bound = spawn_specimen_table_rows(&mut commands, table, tab.spec(), &cells);
            // So the rating cells resolve themselves once it has, and follow a
            // later language switch, as every translated label does.
            for ((_row, row_cells), key) in bound.iter().zip(rating_keys) {
                if let Some(cell) = row_cells.cell(COL_LIST_RATING) {
                    commands.entity(cell).insert(Translated::new(key));
                }
            }
            commands
                .entity(table.root)
                .entry::<TableState>()
                .and_modify(|mut state| state.set_selection(vec![0], Some(0)));
        });
        if let Err(error) = drawn {
            error!("experiences specimen: its sample list could not be drawn: {error}");
        }
    });
    parent
}

#[cfg(test)]
mod tests {
    use super::{
        EXPERIENCES_UNAVAILABLE, ExperiencesState, ListTab, Pane, list_index, pane_index,
        request_lists,
    };
    use bevy::prelude::*;
    use pretty_assertions::{assert_eq, assert_ne};
    use sl_client_bevy::{
        CAP_GET_EXPERIENCES, Command, ExperienceKey, SlCommand, SlGrantedCapabilities, Uuid,
    };

    use crate::notifications::ShowNotification;

    /// Run [`request_lists`] once on a region granting `granted`, returning the
    /// commands it sent, the notices it raised and the permissions GETs it
    /// counted as outstanding.
    fn request_lists_on(granted: SlGrantedCapabilities) -> (Vec<String>, Vec<&'static str>, u32) {
        let mut app = App::new();
        app.add_message::<SlCommand>()
            .add_message::<ShowNotification>()
            .init_resource::<ExperiencesState>()
            .insert_resource(granted)
            .add_systems(
                Update,
                |mut state: ResMut<ExperiencesState>,
                 granted: Res<SlGrantedCapabilities>,
                 mut sl: MessageWriter<SlCommand>,
                 mut notices: MessageWriter<ShowNotification>| {
                    request_lists(&mut state, &granted, &mut sl, &mut notices);
                },
            );
        app.update();
        let world = app.world();
        let sent = world.resource::<Messages<SlCommand>>();
        let sent = sent
            .get_cursor()
            .read(sent)
            .map(|command| command.0.name().to_owned())
            .collect();
        let raised = world.resource::<Messages<ShowNotification>>();
        let raised = raised
            .get_cursor()
            .read(raised)
            .map(|notice| notice.template)
            .collect();
        (
            sent,
            raised,
            world.resource::<ExperiencesState>().pending_full_list,
        )
    }

    /// A region that grants `GetExperiences` is asked for all four lists, and
    /// the permissions GET is counted so its reply is taken as the full pair.
    #[test]
    fn a_region_with_experiences_is_asked_for_every_list() {
        let (sent, raised, pending) =
            request_lists_on(SlGrantedCapabilities::from_names([CAP_GET_EXPERIENCES]));
        assert_eq!(
            sent,
            vec![
                Command::RequestExperiencePermissions.name(),
                Command::RequestOwnedExperiences.name(),
                Command::RequestAdminExperiences.name(),
                Command::RequestCreatorExperiences.name(),
            ]
        );
        assert!(raised.is_empty());
        assert_eq!(pending, 1);
    }

    /// A region that grants none (a stock OpenSim) is asked for nothing — no
    /// list would come back — and the window says experiences are not
    /// available instead of showing five lists waiting.
    #[test]
    fn a_region_without_experiences_says_so_instead_of_asking() {
        let (sent, raised, pending) =
            request_lists_on(SlGrantedCapabilities::from_names(["EventQueueGet"]));
        assert!(sent.is_empty(), "{sent:?}");
        assert_eq!(raised, vec![EXPERIENCES_UNAVAILABLE]);
        assert_eq!(pending, 0);
    }

    /// Before the region's capabilities arrive nothing is known: the lists are
    /// asked for, and the driver reports any it then cannot send.
    #[test]
    fn before_the_capabilities_arrive_every_list_is_asked_for() {
        let (sent, raised, _pending) = request_lists_on(SlGrantedCapabilities::default());
        assert_eq!(sent.len(), 4, "{sent:?}");
        assert!(raised.is_empty());
    }

    /// A forget drops the experience from whichever preference list held it and
    /// bumps the revision so the view rebuild reacts — and leaves the
    /// *relationship* lists alone, which forgetting a preference does not touch.
    #[test]
    fn forget_drops_from_the_preference_lists_only() {
        let allowed = ExperienceKey::from(Uuid::from_u128(0x1));
        let blocked = ExperienceKey::from(Uuid::from_u128(0x2));
        let mut state = ExperiencesState::default();
        state.set_permissions(vec![allowed], vec![blocked]);
        state.owned = vec![allowed];
        let before = state.revision;

        state.forget(allowed);
        assert!(state.allowed.is_empty());
        assert_eq!(state.blocked, vec![blocked]);
        assert_eq!(state.owned, vec![allowed]);
        assert_ne!(state.revision, before);
    }

    /// Every pane has its own index, and the five list tabs' indices agree with
    /// their pane indices — the invariant the row pool and the sort stamps rely
    /// on.
    #[test]
    fn pane_indices_are_distinct() {
        let mut seen: Vec<usize> = super::every_pane().iter().map(|p| pane_index(*p)).collect();
        let count = seen.len();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), count);
        for tab in ListTab::ALL {
            assert_eq!(pane_index(Pane::List(tab)), list_index(tab));
        }
    }

    /// Only the two preference tabs offer a Forget; the three relationship tabs
    /// have nothing to forget.
    #[test]
    fn only_preference_tabs_are_forgettable() {
        assert!(ListTab::Allowed.forgettable());
        assert!(ListTab::Blocked.forgettable());
        assert!(!ListTab::Admin.forgettable());
        assert!(!ListTab::Contributor.forgettable());
        assert!(!ListTab::Owned.forgettable());
    }
}
