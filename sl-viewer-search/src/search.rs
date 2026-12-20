//! The **Search floater** (`viewer-search-floater`): the in-viewer directory
//! search, reproducing Firestorm's legacy `fsfloatersearch` layout — a tab strip
//! of result lists on the left plus a **shared details pane** on the right that
//! shows the selected result and its actions.
//!
//! # Tabs
//!
//! **Web** (an embedded browser to the grid's search site), then six
//! protocol-backed directory tabs — **People**, **Groups**, **Places**, **Land**,
//! **Events**, **Classifieds** — over the four `Dir*Query` wire calls
//! (`api-g4`). Each directory tab is a [results **table**](crate::ui_table)
//! (single-select) with the reference's columns, its own `query_start` paging and
//! result count, plus per-tab filters (Places / Classifieds category, Land
//! sale-type + sort, Events date-mode + category). A shared **maturity** control
//! (General / Moderate / Adult → the `INC_*` bits) gates every query.
//!
//! # The shared details pane
//!
//! Selecting a row fills the right-hand pane and fires a **secondary detail
//! request** for the categories that need one: `RequestParcelInfo` for
//! Places / Land (→ [`ParcelDetails`](SlSessionEvent::ParcelDetails), the source
//! of the teleport position), `EventInfoRequest` for Events, and
//! `RequestClassifiedInfo` for Classifieds. People / Groups need none (the reply
//! already carries the name). The pane's actions are **Open Profile** (People /
//! Groups → the profile floaters), **Teleport** and **Show on Map**
//! ([`OpenWorldMap`]) for the located categories, and **Remind me** for Events
//! (`EventNotification` add / remove, tracked locally since the protocol has no
//! read-back). The pane and the tables are built once and updated in place.
//!
//! Reference (Firestorm, read-only): `fsfloatersearch.cpp` (legacy search),
//! `floater_fs_search.xml` + `panel_fs_search_legacy_*.xml`.

use crate::skin_palette::SkinPalette;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use bevy::input_focus::InputFocus;
use bevy::prelude::*;
use bevy::text::EditableText;
use bevy::ui::{Checked, InteractionDisabled};
use bevy_flair::style::components::ClassList;
use sl_client_bevy::{
    AgentKey, AvatarProperties, ClassifiedCategory, ClassifiedInfo, ClassifiedKey,
    ClassifiedQueryFlags, Command, DirClassifiedResult, DirEventResult, DirFindFlags,
    DirGroupResult, DirLandResult, DirPeopleResult, DirPlaceResult, EventId, EventInfo,
    GlobalCoordinates, GroupKey, GroupProfile, Maturity, ParcelCategory, ParcelDetails, ParcelKey,
    QueryId, RegionCoordinates, RegionHandle, SlCommand, SlEvent, SlIdentity, SlSessionEvent,
    TextureKey, Uuid, Vector,
};
use sl_settings::SettingValue;

use crate::browser_widget::{
    BrowserView, BrowserViewSpec, SurfaceTrust, ValidatedMediaUrl, spawn_browser_view,
};
use crate::floater::{
    DeferredFloaterContent, FloaterCaps, FloaterHandle, FloaterSpec, spawn_floater,
};
use crate::i18n::{TransArgs, Translated, Translator, UiLocale};
use crate::intents::OpenAvatarProfile;
use crate::intents::OpenGroupProfile;
use crate::intents::OpenWorldMap;
use crate::intents::RequestFriendship;
use crate::intents::{ConversationKey, OpenConversation};
use crate::media_engine::MediaSurfaces;
use crate::settings::ViewerSettings;
use crate::settings_binding::{SettingBinding, bound_checkbox};
use crate::ui::{UiRoot, UiScaffoldSystems, column, row};
use crate::ui_checkbox::{CheckboxSpec, spawn_checkbox};
use crate::ui_combo::{ComboChanged, ComboSpec, spawn_combo};
use crate::ui_font::UiFont;
use crate::ui_radio::{RadioLayout, RadioSelection, RadioSpec, spawn_radio_group};
use crate::ui_spawn::{self, ButtonKind, ButtonSpec, UiLabel};
use crate::ui_tab::{
    DEFAULT_ELLIPSIS, TabContainerHandle, TabPlacement, TabSpec, TabStrip, fill_tab_container,
    spawn_tab_container,
};
use crate::ui_table::{
    SpecimenTable, TableAlign, TableColumn, TableColumnKind, TableColumnWidth, TableRowCells,
    TableSelectionMode, TableSpec, TableState, set_table_cell, spawn_specimen_table_rows,
    spawn_table, spawn_table_row,
};
use crate::ui_text_input::{TextInputKind, TextInputSpec, spawn_text_input};
use crate::virtual_list::{VirtualList, VirtualRow};
use crate::world_api::rlv_gate::RlvRefusals;
use crate::world_api::ui_texture::{PendingUiTexture, UiTexturePlugin};
use crate::world_api::{MaturityCeiling, highest_shown_maturity};
use sl_viewer_ui_core::glyph;
use sl_viewer_ui_core::scrollbar::{ScrollTarget, spawn_scrollbar};
use sl_viewer_ui_core::semantic::{LabelledBy, Role, Semantic};
use sl_viewer_ui_core::skin::{SELECTED_CLASS, set_state_class, text_role};

// ---------------------------------------------------------------------------
// Constants.
// ---------------------------------------------------------------------------

/// The floater's [`FloaterSpec::id`].
pub const SEARCH_FLOATER_ID: &str = "search";

/// The `[search]` settings section.
const SEARCH_SECTION: &[&str] = &["search"];

/// Restrict a People search to online avatars.
const SETTING_ONLINE_ONLY: &str = "SearchPeopleOnlineOnly";

/// Sort Land results ascending (else descending, the default).
const SETTING_LAND_ASCENDING: &str = "SearchLandAscending";

/// The base UI font size, in logical pixels.
const FONT: f32 = 13.0;

/// A results table row height, in logical pixels.
const ROW_HEIGHT: f32 = 20.0;

/// How many results one page requests.
const PAGE_SIZE: i32 = 100;

/// [`PAGE_SIZE`] as a `usize`.
const PAGE_SIZE_USIZE: usize = 100;

/// The details pane's fixed width, in logical pixels.
const DETAIL_WIDTH: f32 = 300.0;

/// The SL grid search website (used for the Web tab; OpenSim overrides it from
/// `SimulatorFeatures` when present).
const SL_SEARCH_URL: &str = "https://search.secondlife.com/";

/// A label colour.
const LABEL_COLOR: Color = SkinPalette::FALLBACK.text_primary;

/// A filter label and a secondary result column: the muted role.
const SECONDARY_COLOR: Color = SkinPalette::FALLBACK.text_muted;

/// A results table's column header — the heading role.
const HEADER_COLOR: Color = SkinPalette::FALLBACK.text_heading;

/// A button's background.
const BUTTON_BACKGROUND: Color = Color::srgb(0.16, 0.19, 0.25);

/// A button's border.
const BUTTON_BORDER: Color = Color::srgb(0.34, 0.40, 0.52);

/// A link value's colour.
const LINK_COLOR: Color = Color::srgb(0.52, 0.68, 0.95);

// ---------------------------------------------------------------------------
// Tabs & categories.
// ---------------------------------------------------------------------------

/// A floater tab. **Web** is the embedded browser; the rest are the directory
/// categories. The variant order is the tab-strip order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum SearchTab {
    /// The embedded web search.
    #[default]
    Web,
    /// People (`DirFindQuery` / [`DirFindFlags::PEOPLE`]).
    People,
    /// Groups (`DirFindQuery` / [`DirFindFlags::GROUPS`]).
    Groups,
    /// Places (`DirPlacesQuery`).
    Places,
    /// Land for sale (`DirLandQuery`).
    Land,
    /// Events (`DirFindQuery` / [`DirFindFlags::EVENTS`]).
    Events,
    /// Classifieds (`DirClassifiedQuery`).
    Classifieds,
}

/// The tab order, matching the spawned strip and the panel slots.
const TAB_ORDER: [SearchTab; 7] = [
    SearchTab::Web,
    SearchTab::People,
    SearchTab::Groups,
    SearchTab::Places,
    SearchTab::Land,
    SearchTab::Events,
    SearchTab::Classifieds,
];

/// A directory category (a tab that runs a wire query — every tab but Web).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum SearchCategory {
    /// People.
    People,
    /// Groups.
    Groups,
    /// Places.
    Places,
    /// Land.
    Land,
    /// Events.
    Events,
    /// Classifieds.
    Classifieds,
}

/// The six directory categories, in tab order (for iterating the panels).
const CATEGORY_ORDER: [SearchCategory; 6] = [
    SearchCategory::People,
    SearchCategory::Groups,
    SearchCategory::Places,
    SearchCategory::Land,
    SearchCategory::Events,
    SearchCategory::Classifieds,
];

impl SearchTab {
    /// The directory category this tab queries, or `None` for the Web tab.
    const fn category(self) -> Option<SearchCategory> {
        match self {
            Self::Web => None,
            Self::People => Some(SearchCategory::People),
            Self::Groups => Some(SearchCategory::Groups),
            Self::Places => Some(SearchCategory::Places),
            Self::Land => Some(SearchCategory::Land),
            Self::Events => Some(SearchCategory::Events),
            Self::Classifieds => Some(SearchCategory::Classifieds),
        }
    }
}

// ---------------------------------------------------------------------------
// Land / events filter enums.
// ---------------------------------------------------------------------------

/// The Land tab's sale-type filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum LandSaleFilter {
    /// Every sale type.
    #[default]
    All,
    /// Auctioned land only.
    Auction,
    /// Mainland parcels only.
    Mainland,
    /// Estate parcels only.
    Estate,
}

/// The Land sale-type options, in combo order.
const LAND_SALE_ORDER: [LandSaleFilter; 4] = [
    LandSaleFilter::All,
    LandSaleFilter::Auction,
    LandSaleFilter::Mainland,
    LandSaleFilter::Estate,
];

/// The Land sale-type option labels' Fluent keys.
const LAND_SALE_LABELS: [&str; 4] = [
    "search-land-sale-all",
    "search-land-sale-auction",
    "search-land-sale-mainland",
    "search-land-sale-estate",
];

impl LandSaleFilter {
    /// The wire sale-type mask this filter selects.
    const fn to_search_type(self) -> sl_client_bevy::LandSearchType {
        use sl_client_bevy::LandSearchType;
        match self {
            Self::All => LandSearchType::ALL,
            Self::Auction => LandSearchType::AUCTION,
            Self::Mainland => LandSearchType::MAINLAND,
            Self::Estate => LandSearchType::ESTATE,
        }
    }
}

/// The Land sort order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum LandSort {
    /// By asking price (the reference default).
    #[default]
    Price,
    /// By parcel name.
    Name,
    /// By area.
    Area,
    /// By price per square metre.
    PerMeter,
}

/// The Land sort options, in combo order.
const LAND_SORT_ORDER: [LandSort; 4] = [
    LandSort::Price,
    LandSort::Name,
    LandSort::Area,
    LandSort::PerMeter,
];

/// The Land sort option labels' Fluent keys.
const LAND_SORT_LABELS: [&str; 4] = [
    "search-land-sort-price",
    "search-land-sort-name",
    "search-land-sort-area",
    "search-land-sort-ppm",
];

impl LandSort {
    /// The wire sort flag this order selects.
    const fn to_flag(self) -> DirFindFlags {
        match self {
            Self::Name => DirFindFlags::NAME_SORT,
            Self::Price => DirFindFlags::PRICE_SORT,
            Self::Area => DirFindFlags::AREA_SORT,
            Self::PerMeter => DirFindFlags::PER_METER_SORT,
        }
    }
}

/// The Events tab's date mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum EventsMode {
    /// Ongoing and upcoming events (the wire `"u"` day token).
    #[default]
    Current,
    /// Events on a specific day offset from today.
    ByDate,
}

/// The Places category options, in combo order.
const PLACES_CATEGORIES: [ParcelCategory; 8] = [
    // "Any" is the reference's `C_ANY`; `None` would ask for the parcels
    // without a category.
    ParcelCategory::Any,
    ParcelCategory::Linden,
    ParcelCategory::Residential,
    ParcelCategory::Commercial,
    ParcelCategory::Industrial,
    ParcelCategory::ParkAndRecreation,
    ParcelCategory::Other,
    ParcelCategory::Adult,
];

/// The Places category labels' Fluent keys.
const PLACES_CATEGORY_LABELS: [&str; 8] = [
    "search-places-category-any",
    "search-places-category-linden",
    "search-places-category-residential",
    "search-places-category-commercial",
    "search-places-category-industrial",
    "search-places-category-parks",
    "search-places-category-other",
    "search-places-category-adult",
];

/// The Classifieds category options, in combo order.
const CLASSIFIED_CATEGORIES: [ClassifiedCategory; 10] = [
    ClassifiedCategory::AnyCategory,
    ClassifiedCategory::Shopping,
    ClassifiedCategory::LandRental,
    ClassifiedCategory::PropertyRental,
    ClassifiedCategory::SpecialAttraction,
    ClassifiedCategory::NewProducts,
    ClassifiedCategory::Employment,
    ClassifiedCategory::Wanted,
    ClassifiedCategory::Service,
    ClassifiedCategory::Personal,
];

/// The Classifieds category labels' Fluent keys, also what a classified's
/// details pane names its category with.
const CLASSIFIED_CATEGORY_LABELS: [&str; 10] = [
    "search-classified-category-any",
    "search-classified-category-shopping",
    "search-classified-category-land-rental",
    "search-classified-category-property-rental",
    "search-classified-category-attraction",
    "search-classified-category-new-products",
    "search-classified-category-employment",
    "search-classified-category-wanted",
    "search-classified-category-service",
    "search-classified-category-personal",
];

/// The Events category options: the wire category number paired with its
/// label's Fluent key.
const EVENT_CATEGORIES: [(u32, &str); 13] = [
    (0, "search-event-category-any"),
    (18, "search-event-category-discussion"),
    (19, "search-event-category-sports"),
    (30, "search-event-category-live-dj"),
    (20, "search-event-category-live-music"),
    (22, "search-event-category-commercial"),
    (23, "search-event-category-nightlife"),
    (24, "search-event-category-games"),
    (25, "search-event-category-pageants"),
    (26, "search-event-category-education"),
    (27, "search-event-category-arts"),
    (28, "search-event-category-charity"),
    (29, "search-event-category-miscellaneous"),
];

// ---------------------------------------------------------------------------
// Table specs (one per category).
// ---------------------------------------------------------------------------

/// One widget-owned text column of a results table: a translated header, the
/// row token its cell reads, a width and an alignment. Every column of every
/// directory table is built through this — the tables carry no icon or custom
/// columns.
const fn text_column(
    header_key: &'static str,
    token: &'static str,
    width: TableColumnWidth,
    align: TableAlign,
) -> TableColumn {
    TableColumn {
        header_key,
        token,
        kind: TableColumnKind::Text,
        width,
        align,
        sortable: false,
    }
}

/// The People results table (name only).
static PEOPLE_TABLE: TableSpec = TableSpec {
    element: "search-people",
    selection: TableSelectionMode::Single,
    columns: &[text_column(
        "search-col-name",
        "name",
        TableColumnWidth::Flex(1.0),
        TableAlign::Start,
    )],
    default_sort: &[],
    builtin_sort: false,
    row_height: ROW_HEIGHT,
    font_size: FONT,
    header_color: HEADER_COLOR,
    cell_color: LABEL_COLOR,
    column_gap: 6.0,
    row_padding: 4.0,
    sort_setting: None,
    widths_setting: None,
};

/// The Groups results table (name + members).
static GROUPS_TABLE: TableSpec = TableSpec {
    element: "search-groups",
    selection: TableSelectionMode::Single,
    columns: &[
        text_column(
            "search-col-name",
            "name",
            TableColumnWidth::Flex(1.0),
            TableAlign::Start,
        ),
        text_column(
            "search-col-members",
            "members",
            TableColumnWidth::Fixed { default: 70.0 },
            TableAlign::End,
        ),
    ],
    default_sort: &[],
    builtin_sort: false,
    row_height: ROW_HEIGHT,
    font_size: FONT,
    header_color: HEADER_COLOR,
    cell_color: LABEL_COLOR,
    column_gap: 6.0,
    row_padding: 4.0,
    sort_setting: None,
    widths_setting: None,
};

/// The Places results table (name + traffic).
static PLACES_TABLE: TableSpec = TableSpec {
    element: "search-places",
    selection: TableSelectionMode::Single,
    columns: &[
        text_column(
            "search-col-name",
            "name",
            TableColumnWidth::Flex(1.0),
            TableAlign::Start,
        ),
        text_column(
            "search-col-traffic",
            "traffic",
            TableColumnWidth::Fixed { default: 70.0 },
            TableAlign::End,
        ),
    ],
    default_sort: &[],
    builtin_sort: false,
    row_height: ROW_HEIGHT,
    font_size: FONT,
    header_color: HEADER_COLOR,
    cell_color: LABEL_COLOR,
    column_gap: 6.0,
    row_padding: 4.0,
    sort_setting: None,
    widths_setting: None,
};

/// The Land results table (name + price + area + L$/m + type).
static LAND_TABLE: TableSpec = TableSpec {
    element: "search-land",
    selection: TableSelectionMode::Single,
    columns: &[
        text_column(
            "search-col-name",
            "name",
            TableColumnWidth::Flex(1.0),
            TableAlign::Start,
        ),
        text_column(
            "search-col-price",
            "price",
            TableColumnWidth::Fixed { default: 60.0 },
            TableAlign::End,
        ),
        text_column(
            "search-col-area",
            "area",
            TableColumnWidth::Fixed { default: 60.0 },
            TableAlign::End,
        ),
        text_column(
            "search-col-ppm",
            "ppm",
            TableColumnWidth::Fixed { default: 60.0 },
            TableAlign::End,
        ),
        text_column(
            "search-col-type",
            "type",
            TableColumnWidth::Fixed { default: 64.0 },
            TableAlign::Start,
        ),
    ],
    default_sort: &[],
    builtin_sort: false,
    row_height: ROW_HEIGHT,
    font_size: FONT,
    header_color: HEADER_COLOR,
    cell_color: LABEL_COLOR,
    column_gap: 6.0,
    row_padding: 4.0,
    sort_setting: None,
    widths_setting: None,
};

/// The Events results table (name + date).
static EVENTS_TABLE: TableSpec = TableSpec {
    element: "search-events",
    selection: TableSelectionMode::Single,
    columns: &[
        text_column(
            "search-col-name",
            "name",
            TableColumnWidth::Flex(1.0),
            TableAlign::Start,
        ),
        text_column(
            "search-col-date",
            "date",
            TableColumnWidth::Fixed { default: 120.0 },
            TableAlign::Start,
        ),
    ],
    default_sort: &[],
    builtin_sort: false,
    row_height: ROW_HEIGHT,
    font_size: FONT,
    header_color: HEADER_COLOR,
    cell_color: LABEL_COLOR,
    column_gap: 6.0,
    row_padding: 4.0,
    sort_setting: None,
    widths_setting: None,
};

/// The Classifieds results table (name + price).
static CLASSIFIEDS_TABLE: TableSpec = TableSpec {
    element: "search-classifieds",
    selection: TableSelectionMode::Single,
    columns: &[
        text_column(
            "search-col-name",
            "name",
            TableColumnWidth::Flex(1.0),
            TableAlign::Start,
        ),
        text_column(
            "search-col-price",
            "price",
            TableColumnWidth::Fixed { default: 80.0 },
            TableAlign::End,
        ),
    ],
    default_sort: &[],
    builtin_sort: false,
    row_height: ROW_HEIGHT,
    font_size: FONT,
    header_color: HEADER_COLOR,
    cell_color: LABEL_COLOR,
    column_gap: 6.0,
    row_padding: 4.0,
    sort_setting: None,
    widths_setting: None,
};

/// The table spec for a category.
const fn table_spec(category: SearchCategory) -> &'static TableSpec {
    match category {
        SearchCategory::People => &PEOPLE_TABLE,
        SearchCategory::Groups => &GROUPS_TABLE,
        SearchCategory::Places => &PLACES_TABLE,
        SearchCategory::Land => &LAND_TABLE,
        SearchCategory::Events => &EVENTS_TABLE,
        SearchCategory::Classifieds => &CLASSIFIEDS_TABLE,
    }
}

// ---------------------------------------------------------------------------
// Per-category page state.
// ---------------------------------------------------------------------------

/// A directory reply row that can say whether it is a real result.
///
/// A `Dir*Reply`'s variable block carries entries that are not results: blocks
/// whose subject id is nil (the grid pads a reply with them), which the
/// reference skips per category (`llpaneldirbrowser.cpp` — `agent_id.isNull()`
/// at :459, `parcel_id` at :556 and :945, `owner_id` at :646, `group_id` at
/// :753, `classified_id.notNull()` at :857).
trait DirRow {
    /// Whether this block is a nil-id placeholder rather than a result.
    fn is_placeholder(&self) -> bool;
}

impl DirRow for DirPeopleResult {
    /// A people block with no agent.
    fn is_placeholder(&self) -> bool {
        self.agent_id.uuid().is_nil()
    }
}

impl DirRow for DirGroupResult {
    /// A group block with no group.
    fn is_placeholder(&self) -> bool {
        self.group_id.uuid().is_nil()
    }
}

impl DirRow for DirPlaceResult {
    /// A places block with no parcel.
    fn is_placeholder(&self) -> bool {
        self.parcel_id.uuid().is_nil()
    }
}

impl DirRow for DirLandResult {
    /// A land-for-sale block with no parcel.
    fn is_placeholder(&self) -> bool {
        self.parcel_id.uuid().is_nil()
    }
}

impl DirRow for DirEventResult {
    /// An event block with no owner (the reference's "skipped event due to
    /// owner_id null").
    fn is_placeholder(&self) -> bool {
        self.owner_id.is_nil()
    }
}

impl DirRow for DirClassifiedResult {
    /// A classified block with no classified.
    fn is_placeholder(&self) -> bool {
        self.classified_id.uuid().is_nil()
    }
}

/// One category's live results and paging state.
#[derive(Debug)]
struct Page<T> {
    /// The 0-based paging offset of the current page.
    query_start: i32,
    /// The in-flight query id, so a stale reply is ignored. It stays set until
    /// another query replaces it: one page can arrive as several replies, and
    /// every one of them echoes this id.
    pending: Option<QueryId>,
    /// How many raw blocks the pending query has answered with so far, `None`
    /// until its first reply arrives. This is the reference's
    /// `mResultsReceived`: it counts blocks as sent, padding and sentinel
    /// included, which is what the page trim and the **Next** test are about.
    received: Option<usize>,
    /// The results currently shown.
    results: Vec<T>,
    /// When the pending query was sent, so a grid that never answers it can
    /// be told from one still answering.
    sent_at: Option<Instant>,
    /// The search status the pending query's replies carried
    /// (`STATUS_SEARCH_*`), unioned over the replies.
    status: u32,
    /// Why the viewer did not send the last search, or `None` if it did.
    refused: Option<Refusal>,
    /// Whether the replies so far reached past a whole page (so a Next is
    /// meaningful).
    filled: bool,
    /// Bumped whenever `results` changes, driving the row rebind + count.
    revision: u64,
}

impl<T> Default for Page<T> {
    /// An empty first page (not `#[derive]`d so `T` need not be `Default`).
    fn default() -> Self {
        Self {
            query_start: 0,
            pending: None,
            received: None,
            results: Vec::new(),
            sent_at: None,
            status: 0,
            refused: None,
            filled: false,
            revision: 0,
        }
    }
}

impl<T: DirRow> Page<T> {
    /// Arm the page for a freshly sent query: replies echoing `query_id`
    /// accumulate into it, and the first of them replaces what is shown.
    fn begin_query(&mut self, query_id: QueryId) {
        self.pending = Some(query_id);
        self.received = None;
        self.sent_at = Some(Instant::now());
        self.status = 0;
        self.refused = None;
    }

    /// Show a search the viewer refused to send, and why, in place of any
    /// results.
    fn refuse(&mut self, refusal: Refusal) {
        self.pending = None;
        self.received = None;
        self.results.clear();
        self.sent_at = None;
        self.status = 0;
        self.refused = Some(refusal);
        self.filled = false;
        self.revision = self.revision.wrapping_add(1);
    }

    /// Note the search status one reply of the pending query carried.
    const fn note_status(&mut self, status: u32) {
        self.status |= status;
    }

    /// Where the pending query stands, for the status line.
    const fn progress(&self) -> Progress {
        Progress {
            sent_at: self.sent_at,
            answered: self.received.is_some(),
            status: self.status,
            refused: self.refused,
            shown: self.results.len(),
        }
    }

    /// Fold one reply of the pending query in, dropping the "there is more"
    /// sentinel and the nil-id placeholders.
    ///
    /// A page is not one packet. A `Dir*Reply` carries at most 255 variable
    /// blocks and the grid is free to answer one query with several of them, so
    /// the reference accumulates across the packets of a page
    /// (`llpaneldirbrowser.cpp`, every `process*Reply`): the list is cleared on
    /// the first reply only, `mResultsReceived` runs across all of them, and
    /// `showNextButton` compares that running total against the page size.
    ///
    /// The grid answers a full page with `PAGE_SIZE + 1` entries, the last of
    /// which means only "there is more" — the reference drops it rather than
    /// showing it (`llpaneldirbrowser.cpp:1179` `showNextButton`, `rows -=
    /// (mResultsReceived - mResultsPerPage)`). The trim is by *position* in the
    /// running total of raw blocks, and only then are the nil ids dropped, so a
    /// page can show fewer than `PAGE_SIZE` rows — same as the reference, which
    /// trims the block count first and skips nil ids inside the loop.
    fn append_reply(&mut self, mut results: Vec<T>) {
        let before = match self.received {
            Some(count) => count,
            // The first reply of this query owns the list.
            None => {
                self.results.clear();
                0
            }
        };
        let total = before.saturating_add(results.len());
        self.received = Some(total);
        self.filled = total > PAGE_SIZE_USIZE;
        results.truncate(PAGE_SIZE_USIZE.saturating_sub(before));
        results.retain(|row| !row.is_placeholder());
        self.results.append(&mut results);
        self.revision = self.revision.wrapping_add(1);
    }

    /// Fold one reply of the pending query in and order the page by `compare`.
    ///
    /// The sentinel is positional, so it must be dropped *before* the sort —
    /// sorting first can move it out of last place. The sort then runs over the
    /// whole accumulated page, not over the packet that just arrived.
    fn append_reply_sorted_by(
        &mut self,
        results: Vec<T>,
        compare: impl FnMut(&T, &T) -> core::cmp::Ordering,
    ) {
        self.append_reply(results);
        self.results.sort_by(compare);
    }
}

/// The floater's live state.
#[derive(Resource, Default)]
struct SearchState {
    /// The committed query text (trimmed).
    query: String,
    /// The active tab.
    active: SearchTab,
    /// The grid's search website base, from `SimulatorFeatures` (OpenSim); `None`
    /// falls back to the SL search site.
    web_search_base: Option<String>,
    /// The Places category filter.
    places_category: ParcelCategory,
    /// The Classifieds category filter.
    classified_category: ClassifiedCategory,
    /// The Land sale-type filter.
    land_sale: LandSaleFilter,
    /// The Land sort order.
    land_sort: LandSort,
    /// The Land price limit (0 = no limit), read from the price field on search.
    land_price_limit: i32,
    /// The Land area limit (0 = no limit), read from the area field on search.
    land_area_limit: i32,
    /// The Events date mode.
    events_mode: EventsMode,
    /// The Events day offset from today (used in `ByDate` mode).
    events_day: i32,
    /// The Events category index (into [`EVENT_CATEGORIES`]).
    events_category: usize,
    /// The People page.
    people: Page<DirPeopleResult>,
    /// The Groups page.
    groups: Page<DirGroupResult>,
    /// The Places page.
    places: Page<DirPlaceResult>,
    /// The Land page.
    land: Page<DirLandResult>,
    /// The Events page.
    events: Page<DirEventResult>,
    /// The Classifieds page.
    classifieds: Page<DirClassifiedResult>,
    /// What each land product (`ProductSKU`) is called, from the grid's
    /// `ProductInfoRequest` list; empty until it arrives, and on a grid
    /// without one.
    land_types: HashMap<String, String>,
    /// Whether the land products were asked for: once, before the first land
    /// search, as the reference does.
    land_types_requested: bool,
}

/// Where a category's pending search stands, as its status line tells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Progress {
    /// When the search was sent; `None` before the first.
    sent_at: Option<Instant>,
    /// Whether any reply to it arrived.
    answered: bool,
    /// The search status its replies carried (`STATUS_SEARCH_*`).
    status: u32,
    /// Why the viewer did not send the search, if it did not.
    refused: Option<Refusal>,
    /// How many results are shown.
    shown: usize,
}

/// How long a search waits for its first reply before the status line says
/// the grid did not answer. OpenSim answers no places, land, events or
/// classifieds search at all (`book/src/gridspec/search.md`), and the
/// reference would say "Searching..." for ever.
const SEARCH_ANSWER_TIMEOUT: Duration = Duration::from_secs(20);

/// How long a search waits for its first reply before the status line says
/// the grid did not answer: twenty seconds unless the viewer was told
/// otherwise (`--search-answer-timeout`). A shorter one is for a loopback
/// test grid, which answers at once or, imitating OpenSim, never, where a
/// test of the unanswered line would otherwise wait the whole twenty seconds
/// out.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchAnswerTimeout(pub Duration);

impl Default for SearchAnswerTimeout {
    fn default() -> Self {
        Self(SEARCH_ANSWER_TIMEOUT)
    }
}

/// Why the viewer did not send a search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refusal {
    /// Its text is too short to search for.
    TooShort,
    /// No content rating is left to search: none is ticked that the account
    /// is shown. A query without one is not a narrower search: the `DFQ_INC_*`
    /// bits are also how a viewer says it knows of them.
    NoRating,
}

/// `STATUS_SEARCH_*_BANNEDWORD`: the text holds a word the grid refuses.
const STATUS_BANNED_WORD: u32 = 1 << 0;

/// `STATUS_SEARCH_*_SHORTSTRING`: the text is too short to search for.
const STATUS_SHORT_STRING: u32 = 1 << 1;

/// `STATUS_SEARCH_*_SEARCHDISABLED`: the grid's search is switched off.
const STATUS_SEARCH_DISABLED: u32 = 1 << 3;

impl SearchState {
    /// Show the category's search as one the viewer did not send.
    fn refuse(&mut self, category: SearchCategory, refusal: Refusal) {
        match category {
            SearchCategory::People => self.people.refuse(refusal),
            SearchCategory::Groups => self.groups.refuse(refusal),
            SearchCategory::Places => self.places.refuse(refusal),
            SearchCategory::Land => self.land.refuse(refusal),
            SearchCategory::Events => self.events.refuse(refusal),
            SearchCategory::Classifieds => self.classifieds.refuse(refusal),
        }
    }

    /// Where the category's pending search stands.
    const fn progress(&self, category: SearchCategory) -> Progress {
        match category {
            SearchCategory::People => self.people.progress(),
            SearchCategory::Groups => self.groups.progress(),
            SearchCategory::Places => self.places.progress(),
            SearchCategory::Land => self.land.progress(),
            SearchCategory::Events => self.events.progress(),
            SearchCategory::Classifieds => self.classifieds.progress(),
        }
    }

    /// The category's result count.
    const fn result_count(&self, category: SearchCategory) -> usize {
        match category {
            SearchCategory::People => self.people.results.len(),
            SearchCategory::Groups => self.groups.results.len(),
            SearchCategory::Places => self.places.results.len(),
            SearchCategory::Land => self.land.results.len(),
            SearchCategory::Events => self.events.results.len(),
            SearchCategory::Classifieds => self.classifieds.results.len(),
        }
    }

    /// The category's paging offset.
    const fn query_start(&self, category: SearchCategory) -> i32 {
        match category {
            SearchCategory::People => self.people.query_start,
            SearchCategory::Groups => self.groups.query_start,
            SearchCategory::Places => self.places.query_start,
            SearchCategory::Land => self.land.query_start,
            SearchCategory::Events => self.events.query_start,
            SearchCategory::Classifieds => self.classifieds.query_start,
        }
    }

    /// Set the category's paging offset.
    const fn set_query_start(&mut self, category: SearchCategory, value: i32) {
        match category {
            SearchCategory::People => self.people.query_start = value,
            SearchCategory::Groups => self.groups.query_start = value,
            SearchCategory::Places => self.places.query_start = value,
            SearchCategory::Land => self.land.query_start = value,
            SearchCategory::Events => self.events.query_start = value,
            SearchCategory::Classifieds => self.classifieds.query_start = value,
        }
    }

    /// Whether the category's last page was full.
    const fn filled(&self, category: SearchCategory) -> bool {
        match category {
            SearchCategory::People => self.people.filled,
            SearchCategory::Groups => self.groups.filled,
            SearchCategory::Places => self.places.filled,
            SearchCategory::Land => self.land.filled,
            SearchCategory::Events => self.events.filled,
            SearchCategory::Classifieds => self.classifieds.filled,
        }
    }
}

// ---------------------------------------------------------------------------
// The selected-result detail subject.
// ---------------------------------------------------------------------------

/// What the shared details pane currently shows.
#[derive(Debug, Clone, Default)]
enum DetailSubject {
    /// Nothing selected.
    #[default]
    None,
    /// A person — name from the reply, full detail from an [`AvatarProperties`]
    /// reply.
    Person {
        /// The matched avatar.
        agent: AgentKey,
        /// The avatar's display name.
        name: String,
        /// The full avatar properties, once the reply arrives.
        props: Option<AvatarProperties>,
    },
    /// A group — name + members from the reply, full detail from a
    /// [`GroupProfile`] reply.
    Group {
        /// The matched group.
        group: GroupKey,
        /// The group's name.
        name: String,
        /// The group's member count (from the search reply).
        members: i32,
        /// The full group profile, once the reply arrives.
        profile: Option<GroupProfile>,
    },
    /// A parcel (Places / Land) — filled from a [`ParcelDetails`] reply.
    Parcel {
        /// The parcel to look up.
        parcel_id: ParcelKey,
        /// The parcel name from the result row (shown before the detail arrives).
        name: String,
        /// The full parcel detail, once the reply arrives.
        details: Option<ParcelDetails>,
    },
    /// An event — filled from an [`EventInfo`] reply.
    Event {
        /// The event to look up.
        event_id: EventId,
        /// The event name from the result row.
        name: String,
        /// The full event info, once the reply arrives.
        info: Option<EventInfo>,
    },
    /// A classified — filled from a [`ClassifiedInfo`] reply.
    Classified {
        /// The classified to look up.
        classified_id: ClassifiedKey,
        /// The classified name from the result row.
        name: String,
        /// The full classified info, once the reply arrives.
        info: Option<ClassifiedInfo>,
    },
}

/// The details-pane state: what is selected and the local "notify me" toggle.
#[derive(Resource, Default)]
struct SearchDetail {
    /// The current subject.
    subject: DetailSubject,
    /// Whether the local Events "notify me" toggle is on.
    notify: bool,
    /// Bumped when `subject` changes, so the pane repaints.
    revision: u64,
    /// The snapshot texture last requested, so a stable snapshot is not re-fetched
    /// every frame.
    snapshot_requested: Option<TextureKey>,
}

impl SearchDetail {
    /// Replace the subject and bump the revision.
    fn set(&mut self, subject: DetailSubject) {
        self.subject = subject;
        self.notify = false;
        self.revision = self.revision.wrapping_add(1);
    }
}

// ---------------------------------------------------------------------------
// Entity handles.
// ---------------------------------------------------------------------------

/// The name of a category's status line, which automation finds it by.
const fn status_name(category: SearchCategory) -> &'static str {
    match category {
        SearchCategory::People => "search-status-people",
        SearchCategory::Groups => "search-status-groups",
        SearchCategory::Places => "search-status-places",
        SearchCategory::Land => "search-status-land",
        SearchCategory::Events => "search-status-events",
        SearchCategory::Classifieds => "search-status-classifieds",
    }
}

/// Marks a category's paging + count row, so its label / buttons are found.
#[derive(Component, Clone, Copy)]
struct SearchCount(SearchCategory);

/// Marks a Prev / Next paging button.
#[derive(Component, Clone, Copy)]
struct PagingButton {
    /// The category the button pages.
    category: SearchCategory,
    /// Whether it advances to the next page (else the previous).
    forward: bool,
}

/// Which value node of the details pane a [`Text`] is.
#[derive(Component, Clone, Copy)]
enum DetailField {
    /// The bold title (name).
    Title,
    /// The first aux line.
    Aux1,
    /// The second aux line.
    Aux2,
    /// The location line.
    Location,
    /// The description block.
    Description,
}

/// Which action a details-pane button performs.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum DetailAction {
    /// Open the selected person / group profile.
    Profile,
    /// Open a direct IM with the selected person.
    Message,
    /// Offer friendship to the selected person.
    AddFriend,
    /// Open the selected group's chat.
    JoinChat,
    /// Join the selected group.
    JoinGroup,
    /// Teleport to the selected location.
    Teleport,
    /// Show the selected location on the world map.
    ShowMap,
    /// Toggle the Events reminder.
    Remind,
}

/// The per-category table + paging handles.
#[derive(Clone, Copy)]
struct CatTable {
    /// The table root (carries [`TableState`]).
    root: Entity,
    /// The virtualized viewport (carries [`VirtualList`]).
    viewport: Entity,
    /// The paging row's count read-out (carries [`SearchCount`]).
    count: Entity,
    /// The last selection revision the detail sync acted on.
    last_selection: u64,
    /// The last page revision the row rebind acted on.
    last_page: u64,
}

/// The floater's retained entity handles.
#[derive(Resource)]
pub(crate) struct SearchUi {
    /// The shared query text field.
    search_field: Entity,
    /// The category tab strip.
    tab_strip: Entity,
    /// The embedded web-search browser view.
    web_view: Entity,
    /// The Places category combo.
    places_combo: Entity,
    /// The Classifieds category combo.
    classified_combo: Entity,
    /// The Land sale-type combo.
    land_sale_combo: Entity,
    /// The Land sort combo.
    land_sort_combo: Entity,
    /// The Land price-limit field.
    land_price_field: Entity,
    /// The Land area-limit field.
    land_area_field: Entity,
    /// The Events date-mode radio group.
    events_mode_radio: Entity,
    /// The Events category combo.
    events_category_combo: Entity,
    /// The Events day-offset label.
    events_day_label: Entity,
    /// The details pane root (shown only when a subject is set).
    detail_panel: Entity,
    /// The details pane's snapshot image box.
    detail_snapshot: Entity,
    /// The People table.
    people: CatTable,
    /// The Groups table.
    groups: CatTable,
    /// The Places table.
    places: CatTable,
    /// The Land table.
    land: CatTable,
    /// The Events table.
    events: CatTable,
    /// The Classifieds table.
    classifieds: CatTable,
}

impl SearchUi {
    /// The per-category table handles (mutable, to track last-seen revisions).
    const fn table_mut(&mut self, category: SearchCategory) -> &mut CatTable {
        match category {
            SearchCategory::People => &mut self.people,
            SearchCategory::Groups => &mut self.groups,
            SearchCategory::Places => &mut self.places,
            SearchCategory::Land => &mut self.land,
            SearchCategory::Events => &mut self.events,
            SearchCategory::Classifieds => &mut self.classifieds,
        }
    }
}

/// Marks a pooled row of a category's table, so the rebind finds its category.
#[derive(Component, Clone, Copy)]
struct SearchRow(SearchCategory);

// ---------------------------------------------------------------------------
// Settings.
// ---------------------------------------------------------------------------

/// Register the floater's maturity / online settings.
pub fn register_settings(settings: &mut ViewerSettings) {
    settings.register_in(
        SEARCH_SECTION,
        SETTING_ONLINE_ONLY,
        SettingValue::Bool(false),
        "setting-desc-SearchPeopleOnlineOnly",
    );
    settings.register_in(
        SEARCH_SECTION,
        SETTING_LAND_ASCENDING,
        SettingValue::Bool(false),
        "setting-desc-SearchLandAscending",
    );
    // Per-tab maturity: General / Moderate on by default, Adult off (the
    // reference keeps a separate maturity filter per category).
    let [general_on, moderate_on, adult_on] = MATURITY_DEFAULTS;
    for category in CATEGORY_ORDER {
        if let Some([general, moderate, adult]) = maturity_settings(category) {
            settings.register_in(
                SEARCH_SECTION,
                general,
                SettingValue::Bool(general_on),
                "setting-desc-search-include-general",
            );
            settings.register_in(
                SEARCH_SECTION,
                moderate,
                SettingValue::Bool(moderate_on),
                "setting-desc-search-include-moderate",
            );
            settings.register_in(
                SEARCH_SECTION,
                adult,
                SettingValue::Bool(adult_on),
                "setting-desc-search-include-adult",
            );
        }
    }
}

/// Each maturity setting's default, in [`maturity_settings`] order
/// `[General, Moderate, Adult]`: what the settings register, what a missing
/// store reads as, and what a checkbox shows before its binding first syncs.
const MATURITY_DEFAULTS: [bool; 3] = [true, true, false];

/// The per-category maturity settings `[General, Moderate, Adult]`, or `None` for
/// People (which the reference gives no maturity filter).
const fn maturity_settings(category: SearchCategory) -> Option<[&'static str; 3]> {
    match category {
        SearchCategory::People => None,
        SearchCategory::Groups => {
            Some(["SearchGroupsPG", "SearchGroupsMature", "SearchGroupsAdult"])
        }
        SearchCategory::Places => {
            Some(["SearchPlacesPG", "SearchPlacesMature", "SearchPlacesAdult"])
        }
        SearchCategory::Land => Some(["SearchLandPG", "SearchLandMature", "SearchLandAdult"]),
        SearchCategory::Events => {
            Some(["SearchEventsPG", "SearchEventsMature", "SearchEventsAdult"])
        }
        SearchCategory::Classifieds => Some([
            "SearchClassifiedsPG",
            "SearchClassifiedsMature",
            "SearchClassifiedsAdult",
        ]),
    }
}

/// Read a boolean setting's effective value with a default.
fn setting_bool(settings: Option<&ViewerSettings>, name: &str, default: bool) -> bool {
    settings.map_or(default, |viewer| {
        viewer.store().get_bool(name).unwrap_or(default)
    })
}

/// The ratings `[General, Moderate, Adult]` a search covers: those the
/// checkboxes select, less any above `highest`, the highest rating the account
/// is shown. `None` for a category with no rating filter.
fn maturity_choice(
    category: SearchCategory,
    settings: Option<&ViewerSettings>,
    highest: Maturity,
) -> Option<[bool; 3]> {
    let [general, moderate, adult] = maturity_settings(category)?;
    let [general_on, moderate_on, adult_on] = MATURITY_DEFAULTS;
    Some([
        setting_bool(settings, general, general_on),
        setting_bool(settings, moderate, moderate_on) && Maturity::Mature.permitted_by(highest),
        setting_bool(settings, adult, adult_on) && Maturity::Adult.permitted_by(highest),
    ])
}

/// The flags for a [`maturity_choice`], in the `DFQ_*` bit space every query
/// but the classifieds' uses. An account shown General only also sets the older
/// `DFQ_PG_SIMS_ONLY`, as the reference does (`wantsPGOnly`).
fn maturity_flags(choice: Option<[bool; 3]>, highest: Maturity) -> DirFindFlags {
    let Some([general, moderate, adult]) = choice else {
        return DirFindFlags::NONE;
    };
    [
        (general, DirFindFlags::INC_PG),
        (moderate, DirFindFlags::INC_MATURE),
        (adult, DirFindFlags::INC_ADULT),
        (highest == Maturity::Pg, DirFindFlags::PG_SIMS_ONLY),
    ]
    .into_iter()
    .filter(|(on, _flag)| *on)
    .fold(DirFindFlags::NONE, |flags, (_on, flag)| flags.union(flag))
}

/// The flags for a [`maturity_choice`] in the classifieds' own bit space,
/// packed as the reference packs them.
fn classified_flags(choice: Option<[bool; 3]>) -> ClassifiedQueryFlags {
    choice.map_or(ClassifiedQueryFlags::NONE, |[general, moderate, adult]| {
        ClassifiedQueryFlags::for_ratings(general, moderate, adult)
    })
}

/// A rating filter's checkbox, and the rating it stands for.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
struct RatingCheckbox(Maturity);

/// Disable the rating checkboxes above the highest rating the account is
/// shown, following a change of the preference. The tick is left alone: it is
/// the resident's choice, and counts again once the preference allows it.
///
/// Without a settings store (the gallery) there is no account to go by.
fn gate_rating_checkboxes(
    settings: Option<Res<ViewerSettings>>,
    ceiling: Option<Res<MaturityCeiling>>,
    boxes: Query<(Entity, &RatingCheckbox, Has<InteractionDisabled>)>,
    mut commands: Commands,
) {
    let Some(settings) = settings else {
        return;
    };
    let highest = highest_shown_maturity(Some(&settings), ceiling.as_deref());
    for (entity, rating, disabled) in &boxes {
        let allowed = rating.0.permitted_by(highest);
        if allowed && disabled {
            commands.entity(entity).remove::<InteractionDisabled>();
        } else if !allowed && !disabled {
            commands.entity(entity).insert(InteractionDisabled);
        }
    }
}

// ---------------------------------------------------------------------------
// Plugin.
// ---------------------------------------------------------------------------

/// The plugin owning the Search floater.
#[derive(Debug)]
pub struct SearchFloaterPlugin;

impl Plugin for SearchFloaterPlugin {
    /// Register the state and systems, and spawn the (hidden) floater.
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<UiTexturePlugin>() {
            app.add_plugins(UiTexturePlugin);
        }
        app.init_resource::<SearchState>()
            .init_resource::<SearchAnswerTimeout>()
            .init_resource::<SearchDetail>()
            .add_systems(
                Startup,
                spawn_search_floater.after(UiScaffoldSystems::SpawnRoot),
            )
            .add_systems(
                Update,
                (
                    gate_rating_checkboxes,
                    bridge_search_tabs,
                    apply_filter_combos,
                    apply_events_mode,
                    enter_to_search,
                    ingest_search_replies,
                    rebind_search_rows,
                    sync_search_detail,
                    ingest_detail_replies,
                    update_detail_pane,
                    request_detail_snapshot,
                    update_search_counts,
                )
                    .chain(),
            );
    }
}

// ---------------------------------------------------------------------------
// Spawn.
// ---------------------------------------------------------------------------

/// The search floater's [`FloaterSpec`] — shared with the `FLOATERS`
/// registry, so the swept window is the one the viewer spawns.
#[must_use]
pub fn search_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: SEARCH_FLOATER_ID,
        title: "Search".to_owned(),
        position: Vec2::new(200.0, 80.0),
        // Wide enough for the whole seven-tab strip beside the details pane,
        // rather than a strip that scrolls.
        default_size: Some(Vec2::new(930.0, 460.0)),
        min_size: Some(Vec2::new(560.0, 340.0)),
        dock_host: None,
        caps: FloaterCaps {
            resizable: true,
            minimizable: true,
            closable: true,
            dockable: false,
        },
    }
}

/// Spawn the floater's chrome (hidden); the left column (query, maturity,
/// tabs) and the shared details pane are built once, on the first open
/// ([`DeferredFloaterContent`]) — which also defers the embedded web-search
/// browser view (and so its CEF browser) until the window is actually used.
fn spawn_search_floater(mut commands: Commands, root: Res<UiRoot>) {
    let handle = spawn_floater(&mut commands, root.0, search_floater_spec());
    commands
        .entity(handle.title_text)
        .insert(Translated::new("search-title"));
    let builder = commands.register_system(build_search_content);
    commands
        .entity(handle.root)
        .insert(DeferredFloaterContent { builder, handle });
}

/// First-open content build (see the chrome spawn above): the split, the
/// category tabs, the filter panels and the details pane, ending with the
/// [`SearchUi`] insert whose appearance wakes the `Option<Res<SearchUi>>`
/// consumers.
///
/// The Web tab opens on the grid's own search site when the grid has named
/// one, so a window opened on OpenSim never loads Second Life's.
fn build_search_content(
    In(handle): In<FloaterHandle>,
    state: Option<Res<SearchState>>,
    mut commands: Commands,
) {
    let site = state
        .as_deref()
        .and_then(|state| state.web_search_base.as_deref())
        .unwrap_or(SL_SEARCH_URL);
    let parts = spawn_search_content(&mut commands, handle.content, FONT, 0, site);
    commands.insert_resource(parts.ui);
}

/// What [`spawn_search_content`] built: the handles the live systems keep as
/// [`SearchUi`], plus the details pane's value and action nodes, which the
/// live pane finds by their markers and the gallery specimen fills directly.
struct SearchParts {
    /// The retained handles.
    ui: SearchUi,
    /// The details pane's value nodes, by field.
    detail_values: Vec<(DetailField, Entity)>,
    /// The details pane's action buttons, by action.
    detail_actions: Vec<(DetailAction, Entity)>,
}

/// Build the floater's content into `content` at `font_size`, with the tab at
/// `active_tab` shown: the split, the category tabs, the filter panels and the
/// details pane, the Web tab on the search site `site`. Shared by the live
/// window (on the Web tab) and its gallery specimen. The result tables keep their static specs' size: [`spawn_table`]
/// takes a `'static` [`TableSpec`].
#[expect(
    clippy::too_many_lines,
    reason = "one floater built once: the seven tab panels and the shared detail pane are laid \
              out inline so every retained handle is gathered in one place"
)]
fn spawn_search_content(
    commands: &mut Commands,
    content: Entity,
    font_size: f32,
    active_tab: usize,
    site: &str,
) -> SearchParts {
    // The content splits into the left column and the details pane.
    let split = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                min_height: Val::Px(0.0),
                ..row(Val::Px(8.0))
            },
            ChildOf(content),
        ))
        .id();
    let left = commands
        .spawn((
            Node {
                flex_grow: 1.0,
                min_width: Val::Px(0.0),
                min_height: Val::Px(0.0),
                ..column(Val::Px(6.0))
            },
            ChildOf(split),
        ))
        .id();

    // The shared query row.
    let query_row = commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                ..row(Val::Px(6.0))
            },
            ChildOf(left),
        ))
        .id();
    let query_label = spawn_label(
        commands,
        query_row,
        "search-query-label",
        LABEL_COLOR,
        font_size,
    );
    // "Search:" names the query field beside it.
    commands.entity(query_row).insert(LabelledBy(query_label));
    let search_field = spawn_text_input(
        commands,
        query_row,
        &TextInputSpec {
            font_size,
            width_glyphs: 20.0,
            tab_index: 2,
            fill: true,
            ..TextInputSpec::new("search-query", TextInputKind::Line)
        },
    );
    let search_button = spawn_text_button(commands, query_row, "search-button", 3, font_size);
    commands.entity(search_button).observe(on_search_press);

    // Maturity is per-tab (spawned into each category's filter row), matching the
    // reference — so there is no shared maturity row here.

    // The tabs.
    let labels: Vec<String> = [
        "search-tab-web",
        "search-tab-people",
        "search-tab-groups",
        "search-tab-places",
        "search-tab-land",
        "search-tab-events",
        "search-tab-classifieds",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    let tabs: TabContainerHandle = spawn_tab_container(
        commands,
        left,
        &TabSpec {
            element: "search-tabs",
            placement: TabPlacement::BlockStart,
            labels: &labels,
            active: active_tab,
            tab_index: 1,
            font_size,
            strip_width: None,
            ellipsis: DEFAULT_ELLIPSIS,
            translate_labels: true,
            names: &[],
        },
    );
    fill_tab_container(commands, TabPlacement::BlockStart, &tabs);

    // The Web panel: an embedded browser.
    let web_panel = tabs.panels.first().copied().unwrap_or(Entity::PLACEHOLDER);
    let web_view = spawn_browser_view(
        commands,
        web_panel,
        &BrowserViewSpec {
            initial_url: search_site_url(site),
            trust: SurfaceTrust::Viewer,
            tab_index: 0,
            fixed_height: None,
        },
    );

    // The six directory panels.
    let filters = spawn_category_panels(commands, &tabs, font_size);

    // The details pane.
    let detail = spawn_detail_pane(commands, split, font_size);

    let ui = SearchUi {
        search_field,
        tab_strip: tabs.strip,
        web_view,
        places_combo: filters.places_combo,
        classified_combo: filters.classified_combo,
        land_sale_combo: filters.land_sale_combo,
        land_sort_combo: filters.land_sort_combo,
        land_price_field: filters.land_price_field,
        land_area_field: filters.land_area_field,
        events_mode_radio: filters.events_mode_radio,
        events_category_combo: filters.events_category_combo,
        events_day_label: filters.events_day_label,
        detail_panel: detail.panel,
        detail_snapshot: detail.snapshot,
        people: filters.people,
        groups: filters.groups,
        places: filters.places,
        land: filters.land,
        events: filters.events,
        classifieds: filters.classifieds,
    };
    SearchParts {
        ui,
        detail_values: detail.values,
        detail_actions: detail.actions,
    }
}

// ---------------------------------------------------------------------------
// Gallery specimen.
// ---------------------------------------------------------------------------

/// The Search floater's gallery / `ui_test` specimen: the live content, built
/// by the same `spawn_search_content` the viewer's window is, at the cell's
/// font size (the result tables keep their static specs'), opened on the
/// **Groups** tab rather than the live default Web tab — an embedded browser
/// has nothing a specimen can show, and a result table and the details pane
/// are what a skin has to style. Every other tab's panel is built too, hidden.
///
/// A sample page of group results is drawn with the live projections: the cells
/// `result_cells` gives the row bind, pooled into the real table by the table
/// widget's specimen helper, and the count line `count_label` gives the count
/// pass. The first row is selected, and the details pane shows the subject
/// `subject_request` builds for it, through the same `detail_field_value` /
/// `detail_action_visible` the live pane repaints with. The group's profile
/// reply (charter, enrollment, insignia) is a grid round trip, so those lines
/// stay as the live pane shows them before it lands.
pub fn spawn_search_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: crate::ui_element::ElementCx,
) -> Entity {
    let category = SearchCategory::Groups;
    let tab = TAB_ORDER
        .iter()
        .position(|tab| tab.category() == Some(category))
        .unwrap_or(0);
    let parts = spawn_search_content(commands, parent, cx.font_size, tab, SL_SEARCH_URL);
    let mut state = SearchState::default();
    state.groups.results = [
        ("Example Group", 1520),
        ("Sample Builders Guild", 348),
        ("Test Region Residents", 57),
        ("Another Sample Group", 12),
    ]
    .into_iter()
    .zip(1_u128..)
    .map(|((name, members), id)| DirGroupResult {
        group_id: GroupKey::from(Uuid::from_u128(id)),
        group_name: cx.text(name),
        members,
        search_order: 0.0,
    })
    .collect();

    let table = parts.ui.groups;
    // A Groups row has no cell the bundle words, so no translator is needed.
    let words = CellWords::default();
    let rows: Vec<Vec<(String, Color)>> = (0..state.result_count(category))
        .map(|index| result_cells(category, index, &state, &words))
        .collect();
    let bound = spawn_specimen_table_rows(
        commands,
        SpecimenTable {
            root: table.root,
            viewport: table.viewport,
        },
        table_spec(category),
        &rows,
    );
    commands
        .entity(table.root)
        .entry::<TableState>()
        .and_modify(|mut selection| selection.set_selection(vec![0], Some(0)));
    // The selection's look is the row class the table widget paints from its
    // state; a specimen host runs no table plugin to paint it.
    if let Some((first, _cells)) = bound.first() {
        commands
            .entity(*first)
            .entry::<ClassList>()
            .and_modify(|mut classes| set_state_class(&mut classes, SELECTED_CLASS, true));
    }
    let count = count_label(&state, category, Instant::now(), SEARCH_ANSWER_TIMEOUT);
    let subject = subject_request(category, 0, &state)
        .map_or(DetailSubject::None, |(subject, _request)| subject);
    // The count line and the pane's lines are worded by the bundle, which
    // takes the translator — so they are written in a queued step.
    let lines: Vec<(Entity, DetailText)> = parts
        .detail_values
        .iter()
        .map(|(field, entity)| (*entity, detail_field_value(*field, &subject)))
        .collect();
    let count_entity = table.count;
    commands.queue(move |world: &mut World| {
        if let Err(error) =
            world.run_system_cached_with(write_search_specimen_lines, (count_entity, count, lines))
        {
            warn!("search specimen: the count and details lines were not written: {error}");
        }
    });
    for (action, entity) in parts.detail_actions {
        let display = shown_display(detail_action_visible(action, &subject));
        commands
            .entity(entity)
            .entry::<Node>()
            .and_modify(move |mut node| node.display = display);
    }
    let pane = shown_display(!matches!(subject, DetailSubject::None));
    commands
        .entity(parts.ui.detail_panel)
        .entry::<Node>()
        .and_modify(move |mut node| node.display = pane);
    parent
}

/// What the specimen's queued step writes: the count line's node and its
/// line, and each details-pane node with its line.
type SpecimenLines = (Entity, CountLine, Vec<(Entity, DetailText)>);

/// The specimen's count line and details-pane lines, resolved as the live
/// passes resolve them. The sample names inside them already went through the
/// cell's text transform; the bundle's words are the locale's.
fn write_search_specimen_lines(
    In((count_entity, count, lines)): In<SpecimenLines>,
    translator: Translator,
    mut texts: Query<&mut Text>,
) {
    if let Ok(mut text) = texts.get_mut(count_entity) {
        text.0 = count.resolve(&translator);
    }
    for (entity, line) in lines {
        if let Ok(mut text) = texts.get_mut(entity) {
            text.0 = line.resolve(&translator);
        }
    }
}

/// The `display` a shown / hidden node takes.
const fn shown_display(shown: bool) -> Display {
    if shown { Display::Flex } else { Display::None }
}

/// The filter / table handles gathered while building the category panels.
struct PanelHandles {
    /// The Places category combo.
    places_combo: Entity,
    /// The Classifieds category combo.
    classified_combo: Entity,
    /// The Land sale-type combo.
    land_sale_combo: Entity,
    /// The Land sort combo.
    land_sort_combo: Entity,
    /// The Land price-limit field.
    land_price_field: Entity,
    /// The Land area-limit field.
    land_area_field: Entity,
    /// The Events date-mode radio group.
    events_mode_radio: Entity,
    /// The Events category combo.
    events_category_combo: Entity,
    /// The Events day-offset label.
    events_day_label: Entity,
    /// The People table.
    people: CatTable,
    /// The Groups table.
    groups: CatTable,
    /// The Places table.
    places: CatTable,
    /// The Land table.
    land: CatTable,
    /// The Events table.
    events: CatTable,
    /// The Classifieds table.
    classifieds: CatTable,
}

/// Build each directory panel (filters + table + paging), returning the handles.
fn spawn_category_panels(
    commands: &mut Commands,
    tabs: &TabContainerHandle,
    font_size: f32,
) -> PanelHandles {
    let mut places_combo = Entity::PLACEHOLDER;
    let mut classified_combo = Entity::PLACEHOLDER;
    let mut land_sale_combo = Entity::PLACEHOLDER;
    let mut land_sort_combo = Entity::PLACEHOLDER;
    let mut land_price_field = Entity::PLACEHOLDER;
    let mut land_area_field = Entity::PLACEHOLDER;
    let mut events_mode_radio = Entity::PLACEHOLDER;
    let mut events_category_combo = Entity::PLACEHOLDER;
    let mut events_day_label = Entity::PLACEHOLDER;
    let mut tables: [Option<CatTable>; 6] = [None; 6];

    for (order_index, category) in CATEGORY_ORDER.into_iter().enumerate() {
        // Panel slot: category order + 1 (Web is slot 0).
        let Some(panel) = tabs.panels.get(order_index.saturating_add(1)).copied() else {
            continue;
        };
        match category {
            SearchCategory::People => {
                let filters = spawn_filter_row(commands, panel);
                spawn_search_checkbox(
                    commands,
                    filters,
                    (SETTING_ONLINE_ONLY, false),
                    "search-online-only",
                    font_size,
                );
            }
            SearchCategory::Places => {
                let filters = spawn_filter_row(commands, panel);
                spawn_label(
                    commands,
                    filters,
                    "search-label-category",
                    SECONDARY_COLOR,
                    font_size,
                );
                places_combo = spawn_category_combo(
                    commands,
                    filters,
                    "search-places-category",
                    &PLACES_CATEGORY_LABELS,
                    font_size,
                );
            }
            SearchCategory::Classifieds => {
                let filters = spawn_filter_row(commands, panel);
                spawn_label(
                    commands,
                    filters,
                    "search-label-category",
                    SECONDARY_COLOR,
                    font_size,
                );
                classified_combo = spawn_category_combo(
                    commands,
                    filters,
                    "search-classified-category",
                    &CLASSIFIED_CATEGORY_LABELS,
                    font_size,
                );
            }
            SearchCategory::Land => {
                let filters = spawn_filter_row(commands, panel);
                spawn_label(
                    commands,
                    filters,
                    "search-label-saletype",
                    SECONDARY_COLOR,
                    font_size,
                );
                land_sale_combo = spawn_category_combo(
                    commands,
                    filters,
                    "search-land-saletype",
                    &LAND_SALE_LABELS,
                    font_size,
                );
                spawn_label(
                    commands,
                    filters,
                    "search-label-sort",
                    SECONDARY_COLOR,
                    font_size,
                );
                land_sort_combo = spawn_category_combo(
                    commands,
                    filters,
                    "search-land-sort",
                    &LAND_SORT_LABELS,
                    font_size,
                );
                spawn_search_checkbox(
                    commands,
                    filters,
                    (SETTING_LAND_ASCENDING, false),
                    "search-land-ascending",
                    font_size,
                );
                // A second row for the numeric price / area limits.
                let limits = spawn_filter_row(commands, panel);
                spawn_label(
                    commands,
                    limits,
                    "search-label-price-max",
                    SECONDARY_COLOR,
                    font_size,
                );
                land_price_field = spawn_limit_field(
                    commands,
                    limits,
                    "search-land-price",
                    "search-label-price-max",
                    font_size,
                );
                spawn_label(
                    commands,
                    limits,
                    "search-label-area-min",
                    SECONDARY_COLOR,
                    font_size,
                );
                land_area_field = spawn_limit_field(
                    commands,
                    limits,
                    "search-land-area",
                    "search-label-area-min",
                    font_size,
                );
            }
            SearchCategory::Events => {
                let events = spawn_events_filters(commands, panel, font_size);
                events_mode_radio = events.0;
                events_category_combo = events.1;
                events_day_label = events.2;
            }
            SearchCategory::Groups => {}
        }
        // Per-tab maturity row (every category but People has one).
        if maturity_settings(category).is_some() {
            let maturity = spawn_filter_row(commands, panel);
            spawn_label(
                commands,
                maturity,
                "search-maturity-label",
                SECONDARY_COLOR,
                font_size,
            );
            spawn_maturity_checkboxes(commands, maturity, category, font_size);
        }
        let count = spawn_paging_row(commands, panel, category, font_size);
        let handle = spawn_table(commands, panel, table_spec(category), font_size);
        if let Some(slot) = tables.get_mut(order_index) {
            *slot = Some(CatTable {
                root: handle.root,
                viewport: handle.viewport,
                count,
                last_selection: 0,
                last_page: 0,
            });
        }
    }

    let take = |index: usize| {
        tables
            .get(index)
            .and_then(|slot| *slot)
            .unwrap_or(CatTable {
                root: Entity::PLACEHOLDER,
                viewport: Entity::PLACEHOLDER,
                count: Entity::PLACEHOLDER,
                last_selection: 0,
                last_page: 0,
            })
    };
    PanelHandles {
        places_combo,
        classified_combo,
        land_sale_combo,
        land_sort_combo,
        land_price_field,
        land_area_field,
        events_mode_radio,
        events_category_combo,
        events_day_label,
        people: take(0),
        groups: take(1),
        places: take(2),
        land: take(3),
        events: take(4),
        classifieds: take(5),
    }
}

/// The details-pane handles.
struct DetailHandles {
    /// The details pane root — what the selection shows and hides, holding
    /// the scrolling column and its bar.
    panel: Entity,
    /// The snapshot image box.
    snapshot: Entity,
    /// The value nodes, by field.
    values: Vec<(DetailField, Entity)>,
    /// The action buttons, by action.
    actions: Vec<(DetailAction, Entity)>,
}

/// The details pane's title size, in logical pixels, at the live body size.
const DETAIL_TITLE_FONT: f32 = 15.0;

/// The details pane's title size for a body text size: the live pane's step
/// above it, kept as a step so a specimen at another size keeps the hierarchy.
const fn detail_title_size(font_size: f32) -> f32 {
    font_size + (DETAIL_TITLE_FONT - FONT)
}

/// Build the shared details pane (title, aux lines, location, description, action
/// buttons), returning its root. Hidden until a subject is selected.
fn spawn_detail_pane(commands: &mut Commands, parent: Entity, font_size: f32) -> DetailHandles {
    // The pane is a row of [scrolling column, scrollbar]; the row is what the
    // selection shows and hides, so the bar goes with it.
    let pane = commands
        .spawn((
            Node {
                width: Val::Px(DETAIL_WIDTH),
                flex_shrink: 0.0,
                display: Display::None,
                ..row(Val::ZERO)
            },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.20)),
            Name::new("search-detail-pane"),
            ChildOf(parent),
        ))
        .id();
    let panel = commands
        .spawn((
            Node {
                flex_grow: 1.0,
                min_width: Val::Px(0.0),
                min_height: Val::Px(0.0),
                overflow: Overflow::scroll_y(),
                padding: UiRect::all(Val::Px(8.0)),
                ..column(Val::Px(6.0))
            },
            ScrollPosition::default(),
            Name::new("search-detail-scroll"),
            ChildOf(pane),
        ))
        .id();
    spawn_scrollbar(
        commands,
        pane,
        ScrollTarget::Container(panel),
        Node::default(),
        "search-detail-scrollbar",
    );
    // The snapshot box: a 4:3 image the poll system fills once decoded. As wide
    // as the column's content box — what the pane leaves beside its scrollbar,
    // less the column's padding — so it never runs under the bar.
    let snapshot = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                aspect_ratio: Some(4.0 / 3.0),
                flex_shrink: 0.0,
                ..default()
            },
            BackgroundColor(Color::srgb(0.08, 0.09, 0.11)),
            ChildOf(panel),
        ))
        .id();
    let values: Vec<(DetailField, Entity)> = [
        (
            DetailField::Title,
            LABEL_COLOR,
            detail_title_size(font_size),
        ),
        (DetailField::Aux1, SECONDARY_COLOR, font_size),
        (DetailField::Aux2, SECONDARY_COLOR, font_size),
        (DetailField::Location, SECONDARY_COLOR, font_size),
        (DetailField::Description, LABEL_COLOR, font_size),
    ]
    .into_iter()
    .map(|(field, color, size)| {
        (
            field,
            spawn_detail_value(commands, panel, field, color, size),
        )
    })
    .collect();
    // The action buttons row.
    let actions_row = commands
        .spawn((
            Node {
                flex_wrap: FlexWrap::Wrap,
                ..row(Val::Px(6.0))
            },
            ChildOf(panel),
        ))
        .id();
    let actions: Vec<(DetailAction, Entity)> = [
        (DetailAction::Profile, "search-detail-profile"),
        (DetailAction::Message, "search-detail-message"),
        (DetailAction::AddFriend, "search-detail-friend"),
        (DetailAction::JoinChat, "search-detail-chat"),
        (DetailAction::JoinGroup, "search-detail-join"),
        (DetailAction::Teleport, "search-detail-teleport"),
        (DetailAction::ShowMap, "search-detail-map"),
        (DetailAction::Remind, "search-detail-remind"),
    ]
    .into_iter()
    .map(|(action, key)| {
        let button = spawn_action_button(commands, actions_row, key, action, font_size);
        commands.entity(button).observe(on_detail_action);
        (action, button)
    })
    .collect();
    DetailHandles {
        panel: pane,
        snapshot,
        values,
        actions,
    }
}

/// Spawn a details-pane value node with the given field marker, returning it.
fn spawn_detail_value(
    commands: &mut Commands,
    parent: Entity,
    field: DetailField,
    color: Color,
    size: f32,
) -> Entity {
    commands
        .spawn((
            Text::new(String::new()),
            UiFont::Sans.at(size),
            text_role(color),
            Node {
                max_width: Val::Percent(100.0),
                ..default()
            },
            field,
            ChildOf(parent),
        ))
        .id()
}

/// The Events filter row: a mode radio, day buttons + label, and a category combo.
/// Returns `(mode radio, category combo, day label)`.
fn spawn_events_filters(
    commands: &mut Commands,
    panel: Entity,
    font_size: f32,
) -> (Entity, Entity, Entity) {
    let filters = spawn_filter_row(commands, panel);
    let mode_labels = [
        "search-events-current".to_owned(),
        "search-events-bydate".to_owned(),
    ];
    let mode_radio = spawn_radio_group(
        commands,
        filters,
        &RadioSpec {
            element: "search-events-mode",
            labels: &mode_labels,
            active: 0,
            tab_index: 0,
            font_size,
            layout: RadioLayout::Row,
            translate_labels: true,
        },
    );
    // Day stepper: ‹ label ›.
    spawn_events_day_button(commands, filters, false, font_size);
    let day_label = commands
        .spawn((
            Text::new(String::new()),
            UiFont::Sans.at(font_size),
            text_role(LABEL_COLOR),
            ChildOf(filters),
        ))
        .id();
    spawn_events_day_button(commands, filters, true, font_size);
    spawn_label(
        commands,
        filters,
        "search-label-category",
        SECONDARY_COLOR,
        font_size,
    );
    let category_combo = spawn_events_category_combo(commands, filters, font_size);
    (mode_radio, category_combo, day_label)
}

/// Spawn an Events day-stepper button — the skin's previous / next marks
/// (`‹` / `›` in the shipped skins, mirrored under right-to-left).
fn spawn_events_day_button(commands: &mut Commands, parent: Entity, forward: bool, font_size: f32) {
    let button = ui_spawn::spawn_button(
        commands,
        parent,
        ButtonSpec::bordered(
            UiLabel::glyph(
                if forward {
                    glyph::NEXT
                } else {
                    glyph::PREVIOUS
                },
                if forward {
                    "search-events-day-next-name"
                } else {
                    "search-events-day-prev-name"
                },
            ),
            format!(
                "search-events-day:{}",
                if forward { "next" } else { "prev" }
            ),
        )
        .compact()
        .colors(BUTTON_BACKGROUND, BUTTON_BORDER)
        .label_color(LABEL_COLOR)
        .font_size(font_size),
    )
    .button;
    commands
        .entity(button)
        .insert(EventsDayButton { forward })
        .observe(on_events_day_press);
}

/// Spawn the Events category combo over the [`EVENT_CATEGORIES`] label keys.
fn spawn_events_category_combo(commands: &mut Commands, parent: Entity, font_size: f32) -> Entity {
    let labels: Vec<String> = EVENT_CATEGORIES
        .iter()
        .map(|(_number, label)| (*label).to_owned())
        .collect();
    spawn_combo(
        commands,
        parent,
        &ComboSpec {
            element: "search-events-category",
            labels: &labels,
            active: 0,
            tab_index: 0,
            font_size,
            translate_labels: true,
        },
    )
}

/// Marks an Events day-stepper button.
#[derive(Component, Clone, Copy)]
struct EventsDayButton {
    /// Whether it steps forward (a later day).
    forward: bool,
}

/// Spawn a filter row inside a category panel.
fn spawn_filter_row(commands: &mut Commands, panel: Entity) -> Entity {
    commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                flex_wrap: FlexWrap::Wrap,
                ..row(Val::Px(6.0))
            },
            ChildOf(panel),
        ))
        .id()
}

/// Spawn a category panel's paging row: Prev, a count read-out, and Next.
/// Returns the count read-out.
fn spawn_paging_row(
    commands: &mut Commands,
    panel: Entity,
    category: SearchCategory,
    font_size: f32,
) -> Entity {
    let paging = commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                ..row(Val::Px(8.0))
            },
            ChildOf(panel),
        ))
        .id();
    spawn_paging_button(commands, paging, category, false, font_size);
    let count = commands
        .spawn((
            Name::new(status_name(category)),
            Text::new(String::new()),
            UiFont::Sans.at(font_size),
            text_role(SECONDARY_COLOR),
            SearchCount(category),
            ChildOf(paging),
        ))
        .id();
    spawn_paging_button(commands, paging, category, true, font_size);
    count
}

/// Spawn one Prev / Next paging button.
fn spawn_paging_button(
    commands: &mut Commands,
    parent: Entity,
    category: SearchCategory,
    forward: bool,
    font_size: f32,
) {
    let key = if forward {
        "search-next"
    } else {
        "search-prev"
    };
    let button = ui_spawn::spawn_button(
        commands,
        parent,
        ButtonSpec::bordered(UiLabel::key(key), format!("search-paging:{key}"))
            .compact()
            .padding(8.0, 2.0)
            .colors(BUTTON_BACKGROUND, BUTTON_BORDER)
            .label_color(LABEL_COLOR)
            .font_size(font_size),
    )
    .button;
    commands
        .entity(button)
        .insert(PagingButton { category, forward })
        .observe(on_paging_press);
}

/// Spawn a translated static label, and return it.
fn spawn_label(
    commands: &mut Commands,
    parent: Entity,
    key: &'static str,
    color: Color,
    font_size: f32,
) -> Entity {
    ui_spawn::spawn_label(commands, parent, UiLabel::key(key), color, font_size)
}

/// Spawn a bordered translated push button; the caller attaches the observer.
fn spawn_text_button(
    commands: &mut Commands,
    parent: Entity,
    key: &'static str,
    tab_index: i32,
    font_size: f32,
) -> Entity {
    ui_spawn::spawn_button(
        commands,
        parent,
        ButtonSpec::bordered(UiLabel::key(key), format!("search-button:{key}"))
            .kind(ButtonKind::Headless)
            .tab_index(tab_index)
            .padding(12.0, 3.0)
            .colors(BUTTON_BACKGROUND, BUTTON_BORDER)
            .label_color(LABEL_COLOR)
            .font_size(font_size),
    )
    .button
}

/// Spawn a details-pane action button with a translated label and its action tag.
fn spawn_action_button(
    commands: &mut Commands,
    parent: Entity,
    key: &'static str,
    action: DetailAction,
    font_size: f32,
) -> Entity {
    let button = ui_spawn::spawn_button(
        commands,
        parent,
        ButtonSpec::bordered(UiLabel::key(key), format!("search-detail-button:{key}"))
            .kind(ButtonKind::Headless)
            .padding(10.0, 3.0)
            .colors(BUTTON_BACKGROUND, BUTTON_BORDER)
            .label_color(LABEL_COLOR)
            .font_size(font_size),
    )
    .button;
    commands.entity(button).insert(action);
    button
}

/// Spawn a category's three maturity checkboxes (General / Moderate / Adult).
fn spawn_maturity_checkboxes(
    commands: &mut Commands,
    parent: Entity,
    category: SearchCategory,
    font_size: f32,
) {
    if let Some(settings) = maturity_settings(category) {
        let ratings = [
            ("search-maturity-general", Maturity::Pg),
            ("search-maturity-moderate", Maturity::Mature),
            ("search-maturity-adult", Maturity::Adult),
        ];
        for ((setting, (label_key, rating)), default) in
            settings.into_iter().zip(ratings).zip(MATURITY_DEFAULTS)
        {
            let checkbox =
                spawn_search_checkbox(commands, parent, (setting, default), label_key, font_size);
            commands.entity(checkbox).insert(RatingCheckbox(rating));
        }
    }
}

/// Spawn a settings-bound checkbox — the shared widget, caption and all —
/// bound to `setting`, the pair's name and its registered default.
///
/// The box starts at that default. The binding's sync pass puts it on the
/// stored value from its first frame, so live this is only ever the first
/// frame's look; but a host without the settings store (the gallery) runs no
/// sync, and there the default is the only truthful thing the box can show.
fn spawn_search_checkbox(
    commands: &mut Commands,
    parent: Entity,
    (setting, default): (&'static str, bool),
    label_key: &'static str,
    font_size: f32,
) -> Entity {
    let checkbox = spawn_checkbox(
        commands,
        parent,
        &CheckboxSpec {
            element: label_key,
            label: label_key.to_owned(),
            tab_index: 0,
            font_size,
            translate_label: true,
        },
    );
    commands
        .entity(checkbox.checkbox)
        .insert(bound_checkbox(SettingBinding::global(setting)));
    if default {
        commands.entity(checkbox.checkbox).insert(Checked);
    }
    checkbox.checkbox
}

/// Spawn a small non-negative-integer limit field (empty = no limit).
fn spawn_limit_field(
    commands: &mut Commands,
    parent: Entity,
    element: &'static str,
    name_key: &'static str,
    font_size: f32,
) -> Entity {
    let field = spawn_text_input(
        commands,
        parent,
        &TextInputSpec {
            font_size,
            width_glyphs: 6.0,
            tab_index: 0,
            ..TextInputSpec::new(element, TextInputKind::NonNegativeInteger)
        },
    );
    // Called what the caption before it says.
    commands
        .entity(field)
        .insert(Semantic::new(Role::Textbox).name_key(name_key));
    field
}

/// Spawn a filter combo over its labels' Fluent keys, returning the anchor.
fn spawn_category_combo(
    commands: &mut Commands,
    parent: Entity,
    element: &'static str,
    labels: &[&str],
    font_size: f32,
) -> Entity {
    let owned: Vec<String> = labels.iter().map(|label| (*label).to_owned()).collect();
    spawn_combo(
        commands,
        parent,
        &ComboSpec {
            element,
            labels: &owned,
            active: 0,
            tab_index: 0,
            font_size,
            translate_labels: true,
        },
    )
}

// ---------------------------------------------------------------------------
// Query dispatch.
// ---------------------------------------------------------------------------

/// The reference events query text: `"<day>|<category>|<text>"`, where day is
/// `"u"` in current mode or the integer day offset in by-date mode, and category
/// is the wire category number.
fn events_query_text(mode: EventsMode, day_offset: i32, category: u32, text: &str) -> String {
    let day = match mode {
        EventsMode::Current => "u".to_owned(),
        EventsMode::ByDate => day_offset.to_string(),
    };
    format!("{day}|{category}|{text}")
}

/// What running a search needs, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the floater's handles and
/// its query fields, the search state, the settings the maturity filter is read
/// from, the Web tab's browser view and surfaces, the login session and UI
/// language the templated SL search URL is built from, and the command writer a
/// directory query goes out on.
///
/// The Search button and the Enter shortcut are the same action behind two
/// triggers, so each takes this rather than repeating the list.
#[derive(bevy::ecs::system::SystemParam)]
struct SearchRun<'w, 's> {
    /// The floater's widget handles, absent until it is built.
    ui: Option<Res<'w, SearchUi>>,
    /// Every editable field, which the query and the two land limits are read
    /// from.
    fields: Query<'w, 's, &'static EditableText>,
    /// The search state the committed query and page are written to.
    state: ResMut<'w, SearchState>,
    /// The settings, for the maturity filter a directory query carries.
    settings: Option<Res<'w, ViewerSettings>>,
    /// The account's entitlement, which that filter is held to.
    ceiling: Option<Res<'w, MaturityCeiling>>,
    /// The Web tab's browser view.
    views: Query<'w, 's, &'static BrowserView>,
    /// The media surfaces that view's page is navigated through.
    surfaces: NonSend<'w, MediaSurfaces>,
    /// Our own agent, for the session id the templated SL search URL carries.
    identity: Res<'w, SlIdentity>,
    /// The UI language that URL is localised to.
    ui_locale: Res<'w, UiLocale>,
    /// Where a directory query is written.
    commands: MessageWriter<'w, SlCommand>,
}

impl SearchRun<'_, '_> {
    /// The query field's entity, or `None` before the floater is built.
    fn search_field(&self) -> Option<Entity> {
        self.ui.as_ref().map(|ui| ui.search_field)
    }

    /// Commit the field's text and run the active tab (a directory query, or a
    /// web navigation for the Web tab).
    fn run(&mut self) {
        let Some(ui) = self.ui.as_ref() else {
            return;
        };
        let text = self
            .fields
            .get(ui.search_field)
            .map(|field| field.value().to_string().trim().to_owned())
            .unwrap_or_default();
        let highest = highest_shown_maturity(self.settings.as_deref(), self.ceiling.as_deref());
        self.state.query = text;
        self.state.land_price_limit = read_limit(&self.fields, ui.land_price_field);
        self.state.land_area_limit = read_limit(&self.fields, ui.land_area_field);
        match self.state.active.category() {
            Some(category) => {
                self.state.set_query_start(category, 0);
                dispatch_query(
                    category,
                    &mut self.state,
                    self.settings.as_deref(),
                    highest,
                    &mut self.commands,
                );
            }
            None => navigate_web(
                ui,
                &self.state,
                &self.views,
                &self.surfaces,
                self.identity.session_id,
                &self.ui_locale.lang.to_string(),
                highest,
            ),
        }
    }
}

/// The search button: run a new search on the active category from page 0.
fn on_search_press(press: On<PointerPress>, mut search: SearchRun) {
    if press.button != PointerButton::Primary {
        return;
    }
    search.run();
}

/// Read a numeric limit field as a non-negative `i32` (0 when empty / invalid).
fn read_limit(fields: &Query<&EditableText>, field: Entity) -> i32 {
    fields
        .get(field)
        .ok()
        .and_then(|editable| editable.value().to_string().trim().parse::<i32>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(0)
}

/// Navigate the embedded web view to the grid's search site for the current
/// query.
///
/// On **OpenSim** (the grid announced a `search-server-url` via
/// `SimulatorFeatures`, kept in [`SearchState::web_search_base`]) this keeps the
/// old behaviour — substitute the query into the base URL. On **Second Life**
/// (no per-grid base) it builds the reference viewer's full templated search
/// URL ([`build_sl_search_url`]) — the `search.[GRID]/viewer/?…&sid=[SESSION_ID]`
/// form the SL search site expects, carrying the login session id so the Web
/// tab opens signed in (paired with the OpenID cookie auto-login,
/// `viewer-web-openid-auth`). Falls back to the bare search site before login.
fn navigate_web(
    ui: &SearchUi,
    state: &SearchState,
    views: &Query<&BrowserView>,
    surfaces: &MediaSurfaces,
    session_id: Option<Uuid>,
    language: &str,
    highest: Maturity,
) {
    let url = match (state.web_search_base.as_deref(), session_id) {
        // OpenSim: substitute the query into the grid-provided base URL.
        (Some(base), _) => {
            if state.query.is_empty() {
                base.to_owned()
            } else {
                let escaped: String =
                    url::form_urlencoded::byte_serialize(state.query.as_bytes()).collect();
                let separator = if base.contains('?') { '&' } else { '?' };
                format!("{base}{separator}q={escaped}")
            }
        }
        // Second Life, logged in: the full templated search URL.
        (None, Some(session_id)) => {
            build_sl_search_url(session_id, &state.query, language, highest)
        }
        // Second Life, not yet logged in: the bare search site.
        (None, None) => SL_SEARCH_URL.to_owned(),
    };
    // On OpenSim the base URL comes from the grid (`SimulatorFeatures`), so
    // it is checked like any other grid-supplied URL before a surface sees it.
    let Ok(url) = ValidatedMediaUrl::parse(&url)
        .inspect_err(|error| warn!("search web tab not navigated: {error}"))
    else {
        return;
    };
    if let Ok(view) = views.get(ui.web_view)
        && let Some(slot) = view.surface.and_then(|id| surfaces.get(id))
    {
        slot.surface.navigate(&url);
    }
}

/// The Web tab's start page: a viewer- or grid-supplied search site, checked
/// against the media scheme allowlist. A refused one leaves the tab on the
/// empty page rather than opening it.
fn search_site_url(text: &str) -> ValidatedMediaUrl {
    ValidatedMediaUrl::parse(text).unwrap_or_else(|error| {
        warn!("search site URL refused: {error}");
        ValidatedMediaUrl::blank()
    })
}

/// The standard-collection query parameters the reference searches by default
/// on the Web tab (people / places / events / groups / destinations), each a
/// repeated `collection_chosen` following `search_type=standard`
/// (`llfloatersearch.cpp`, the `[COLLECTION]` substitution).
const SL_SEARCH_COLLECTIONS: &str = "&collection_chosen=people&collection_chosen=places\
&collection_chosen=events&collection_chosen=groups&collection_chosen=destinations";

/// Build the Second Life search site's templated URL for the Web tab
/// (`SearchURL` in the reference: `https://search.[GRID]/viewer/?query_term=…\
/// &search_type=standard[COLLECTION]&maturity=…&lang=…&sid=[SESSION_ID]`).
///
/// `session_id` is the login session id ([`SlIdentity::session_id`], the
/// reference's `[SESSION_ID]` = `gAgent.getSessionID()`); `language` is the
/// active UI language tag. The Web tab carries no maturity checkboxes, so the
/// maturity is every rating up to `highest`, the highest the account is shown
/// (`g`, `gm` or `gma`).
fn build_sl_search_url(session_id: Uuid, query: &str, language: &str, highest: Maturity) -> String {
    let maturity = match highest {
        Maturity::Adult => "gma",
        Maturity::Mature => "gm",
        _general => "g",
    };
    let escaped: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
    format!(
        "https://search.secondlife.com/viewer/?query_term={escaped}\
&search_type=standard{SL_SEARCH_COLLECTIONS}&maturity={maturity}&lang={language}&sid={session_id}"
    )
}

/// The reference's shortest word worth searching for is one longer than this
/// (`MIN_SEARCH_STRING_SIZE`).
const MIN_SEARCH_TEXT: usize = 2;

/// The text `category` sends for the typed `query`, as the reference's search
/// panels make it — or `None` where the reference refuses to search ("search
/// text too short"). Second Life answers a people search for two letters or
/// an empty text with nothing at all (`book/src/gridspec/search.md`).
///
/// - **People**: the whole text, a `.` read as a space (`first.last`), and
///   refused at [`MIN_SEARCH_TEXT`] characters or fewer.
/// - **Groups, Places, Classifieds, Events**: the words longer than
///   [`MIN_SEARCH_TEXT`] (`filterShortWords`); refused when none is left,
///   except for Events, which search by date.
/// - **Land** has no text.
fn search_text(category: SearchCategory, query: &str) -> Option<String> {
    match category {
        SearchCategory::Land => Some(String::new()),
        SearchCategory::People => {
            let text = query.trim();
            (text.chars().count() > MIN_SEARCH_TEXT).then(|| text.replace('.', " "))
        }
        SearchCategory::Groups
        | SearchCategory::Places
        | SearchCategory::Classifieds
        | SearchCategory::Events => {
            let words: Vec<&str> = query
                .split(' ')
                .filter(|word| word.chars().count() > MIN_SEARCH_TEXT)
                .collect();
            let text = words.join(" ");
            (!text.is_empty() || category == SearchCategory::Events).then_some(text)
        }
    }
}

/// Send the wire query for `category` at its current paging offset.
fn dispatch_query(
    category: SearchCategory,
    state: &mut SearchState,
    settings: Option<&ViewerSettings>,
    highest: Maturity,
    commands: &mut MessageWriter<SlCommand>,
) {
    let Some(query_text) = search_text(category, &state.query) else {
        state.refuse(category, Refusal::TooShort);
        return;
    };
    let choice = maturity_choice(category, settings, highest);
    if choice == Some([false; 3]) {
        state.refuse(category, Refusal::NoRating);
        return;
    }
    let maturity = maturity_flags(choice, highest);
    let query_id = QueryId::from(Uuid::new_v4());
    let query_start = state.query_start(category);
    match category {
        SearchCategory::People => {
            let mut flags = DirFindFlags::PEOPLE.union(maturity);
            if setting_bool(settings, SETTING_ONLINE_ONLY, false) {
                flags = flags.union(DirFindFlags::ONLINE);
            }
            state.people.begin_query(query_id);
            commands.write(SlCommand(Command::DirFindQuery {
                query_id,
                query_text,
                flags,
                query_start,
            }));
        }
        SearchCategory::Groups => {
            state.groups.begin_query(query_id);
            commands.write(SlCommand(Command::DirFindQuery {
                query_id,
                query_text,
                flags: DirFindFlags::GROUPS.union(maturity),
                query_start,
            }));
        }
        SearchCategory::Events => {
            let category_number = EVENT_CATEGORIES
                .get(state.events_category)
                .map_or(0, |(number, _label)| *number);
            let text = events_query_text(
                state.events_mode,
                state.events_day,
                category_number,
                &query_text,
            );
            state.events.begin_query(query_id);
            commands.write(SlCommand(Command::DirFindQuery {
                query_id,
                query_text: text,
                flags: DirFindFlags::DATE_EVENTS.union(maturity),
                query_start,
            }));
        }
        SearchCategory::Places => {
            let places_category = state.places_category;
            state.places.begin_query(query_id);
            commands.write(SlCommand(Command::DirPlacesQuery {
                query_id,
                query_text,
                flags: maturity.union(DirFindFlags::DWELL_SORT),
                category: places_category,
                sim_name: String::new(),
                query_start,
            }));
        }
        SearchCategory::Land => {
            let mut flags = DirFindFlags::FOR_SALE
                .union(maturity)
                .union(state.land_sort.to_flag());
            if setting_bool(settings, SETTING_LAND_ASCENDING, false) {
                flags = flags.union(DirFindFlags::SORT_ASC);
            }
            let price = state.land_price_limit;
            let area = state.land_area_limit;
            if price > 0 {
                flags = flags.union(DirFindFlags::LIMIT_BY_PRICE);
            }
            if area > 0 {
                flags = flags.union(DirFindFlags::LIMIT_BY_AREA);
            }
            let search_type = state.land_sale.to_search_type();
            if !state.land_types_requested {
                state.land_types_requested = true;
                commands.write(SlCommand(Command::RequestLandProducts));
            }
            state.land.begin_query(query_id);
            commands.write(SlCommand(Command::DirLandQuery {
                query_id,
                flags,
                search_type,
                price,
                area,
                query_start,
            }));
        }
        SearchCategory::Classifieds => {
            let classified_category = state.classified_category;
            state.classifieds.begin_query(query_id);
            commands.write(SlCommand(Command::DirClassifiedQuery {
                query_id,
                query_text,
                flags: classified_flags(choice),
                category: classified_category,
                query_start,
            }));
        }
    }
}

// ---------------------------------------------------------------------------
// Systems.
// ---------------------------------------------------------------------------

/// Track the tab strip's active tab into the state and toggle the details pane's
/// visibility (hidden on the Web tab).
fn bridge_search_tabs(
    ui: Option<Res<SearchUi>>,
    strips: Query<&TabStrip, Changed<TabStrip>>,
    mut state: ResMut<SearchState>,
    mut nodes: Query<&mut Node>,
    detail: Res<SearchDetail>,
) {
    let Some(ui) = ui else {
        return;
    };
    let Ok(strip) = strips.get(ui.tab_strip) else {
        return;
    };
    let Some(tab) = TAB_ORDER.get(strip.active).copied() else {
        return;
    };
    if state.active != tab {
        state.active = tab;
    }
    if let Ok(mut node) = nodes.get_mut(ui.detail_panel) {
        let show = tab.category().is_some() && !matches!(detail.subject, DetailSubject::None);
        node.display = if show { Display::Flex } else { Display::None };
    }
}

/// Apply a combo pick to its filter.
fn apply_filter_combos(
    ui: Option<Res<SearchUi>>,
    mut changes: MessageReader<ComboChanged>,
    mut state: ResMut<SearchState>,
) {
    let Some(ui) = ui else {
        changes.clear();
        return;
    };
    for change in changes.read() {
        if change.combo == ui.places_combo {
            state.places_category = PLACES_CATEGORIES
                .get(change.active)
                .copied()
                .unwrap_or_default();
        } else if change.combo == ui.classified_combo {
            state.classified_category = CLASSIFIED_CATEGORIES
                .get(change.active)
                .copied()
                .unwrap_or_default();
        } else if change.combo == ui.land_sale_combo {
            state.land_sale = LAND_SALE_ORDER
                .get(change.active)
                .copied()
                .unwrap_or_default();
        } else if change.combo == ui.land_sort_combo {
            state.land_sort = LAND_SORT_ORDER
                .get(change.active)
                .copied()
                .unwrap_or_default();
        } else if change.combo == ui.events_category_combo {
            state.events_category = change.active;
        }
    }
}

/// Reflect the Events date-mode radio into the state.
fn apply_events_mode(
    ui: Option<Res<SearchUi>>,
    radios: Query<&RadioSelection, Changed<RadioSelection>>,
    mut state: ResMut<SearchState>,
) {
    let Some(ui) = ui else {
        return;
    };
    if let Ok(selection) = radios.get(ui.events_mode_radio) {
        state.events_mode = if selection.active == 0 {
            EventsMode::Current
        } else {
            EventsMode::ByDate
        };
    }
}

/// An Events day-stepper press: shift the day offset (and switch to by-date mode).
fn on_events_day_press(
    press: On<PointerPress>,
    buttons: Query<&EventsDayButton>,
    mut state: ResMut<SearchState>,
) {
    if press.button != PointerButton::Primary {
        return;
    }
    let Ok(button) = buttons.get(press.entity) else {
        return;
    };
    state.events_mode = EventsMode::ByDate;
    state.events_day = if button.forward {
        state.events_day.saturating_add(1)
    } else {
        state.events_day.saturating_sub(1)
    };
}

/// Run a new search when `Enter` is pressed while the query field is focused.
fn enter_to_search(
    mut keyboard: ResMut<ButtonInput<KeyCode>>,
    focus: Res<InputFocus>,
    mut search: SearchRun,
) {
    if !keyboard.just_pressed(KeyCode::Enter) {
        return;
    }
    let Some(field) = search.search_field() else {
        return;
    };
    if focus.get() != Some(field) {
        return;
    }
    search.run();
    keyboard.clear_just_pressed(KeyCode::Enter);
}

/// A Prev / Next press: step the category's page and re-run its query.
fn on_paging_press(
    press: On<PointerPress>,
    buttons: Query<&PagingButton>,
    mut state: ResMut<SearchState>,
    settings: Option<Res<ViewerSettings>>,
    ceiling: Option<Res<MaturityCeiling>>,
    mut commands: MessageWriter<SlCommand>,
) {
    if press.button != PointerButton::Primary {
        return;
    }
    let Ok(button) = buttons.get(press.entity) else {
        return;
    };
    let category = button.category;
    let start = state.query_start(category);
    if button.forward {
        if !state.filled(category) {
            return;
        }
        state.set_query_start(category, start.saturating_add(PAGE_SIZE));
    } else {
        if start <= 0 {
            return;
        }
        state.set_query_start(category, start.saturating_sub(PAGE_SIZE).max(0));
    }
    let highest = highest_shown_maturity(settings.as_deref(), ceiling.as_deref());
    dispatch_query(
        category,
        &mut state,
        settings.as_deref(),
        highest,
        &mut commands,
    );
}

/// Fold a directory reply into its category's page (Places sorted dwell-desc).
///
/// One page can arrive as several replies, so `pending` stays set until another
/// query replaces it and each matching reply appends — see
/// [`Page::append_reply`].
fn ingest_search_replies(mut events: MessageReader<SlEvent>, mut state: ResMut<SearchState>) {
    for event in events.read() {
        match &event.0 {
            SlSessionEvent::SimulatorFeatures(features) => {
                if let Some(url) = features
                    .open_sim_extras
                    .as_ref()
                    .and_then(|extras| extras.search_server_url.as_ref())
                {
                    state.web_search_base = Some(url.to_string());
                }
            }
            SlSessionEvent::DirPeopleReply { query_id, results }
                if pending_matches(state.people.pending, *query_id) =>
            {
                state.people.append_reply(results.clone());
            }
            SlSessionEvent::DirGroupsReply { query_id, results }
                if pending_matches(state.groups.pending, *query_id) =>
            {
                state.groups.append_reply(results.clone());
            }
            SlSessionEvent::DirEventsReply {
                query_id,
                results,
                status,
            } if pending_matches(state.events.pending, *query_id) => {
                state.events.note_status(*status);
                state.events.append_reply(results.clone());
            }
            SlSessionEvent::DirPlacesReply {
                query_id,
                results,
                status,
            } if pending_matches(state.places.pending, *query_id) => {
                state.places.note_status(*status);
                state
                    .places
                    .append_reply_sorted_by(results.clone(), |a, b| b.dwell.total_cmp(&a.dwell));
            }
            SlSessionEvent::DirLandReply { query_id, results }
                if pending_matches(state.land.pending, *query_id) =>
            {
                state.land.append_reply(results.clone());
            }
            SlSessionEvent::DirClassifiedReply {
                query_id,
                results,
                status,
            } if pending_matches(state.classifieds.pending, *query_id) => {
                state.classifieds.note_status(*status);
                state.classifieds.append_reply(results.clone());
            }
            SlSessionEvent::LandProducts(products) => {
                state.land_types = products
                    .iter()
                    .map(|product| (product.sku.clone(), product.description.clone()))
                    .collect();
                // The land rows name their type from the list: rebind them.
                state.land.revision = state.land.revision.wrapping_add(1);
            }
            _other => {}
        }
    }
}

/// Whether an in-flight query id matches a reply's echoed id.
fn pending_matches(pending: Option<QueryId>, reply: Uuid) -> bool {
    pending.is_some_and(|query| query.get() == reply)
}

/// What the per-frame row pump touches, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the parent link and the
/// freshly-pooled rows it adopts, the viewport lists and table states it resets
/// on a new page, and the pooled rows plus the texts it binds their cells from.
#[derive(bevy::ecs::system::SystemParam)]
struct SearchRowWidgets<'w, 's> {
    /// Each row's parent, which says whose viewport a pooled row belongs to.
    child_of: Query<'w, 's, &'static ChildOf>,
    /// The rows pooled since the last run, which still need their cells.
    added: Query<'w, 's, Entity, Added<VirtualRow>>,
    /// The viewport lists, whose item count follows the result count.
    lists: Query<'w, 's, &'static mut VirtualList>,
    /// The table states, whose selection is cleared when the page is replaced.
    tables: Query<'w, 's, &'static mut TableState>,
    /// Every pooled row and the cells it binds into.
    rows: Query<
        'w,
        's,
        (
            &'static VirtualRow,
            &'static SearchRow,
            &'static TableRowCells,
        ),
    >,
    /// The cell texts, their colours, and the role class the colour names.
    texts: Query<
        'w,
        's,
        (
            &'static mut Text,
            &'static mut TextColor,
            Option<&'static mut ClassList>,
        ),
    >,
    /// What spawns an adopted row's cells.
    commands: Commands<'w, 's>,
}

/// Keep each table's item count current and rebind its pooled rows from the
/// results; clear the table's selection when its page is replaced.
fn rebind_search_rows(
    mut ui: Option<ResMut<SearchUi>>,
    state: Res<SearchState>,
    translator: Translator,
    widgets: SearchRowWidgets,
) {
    let SearchRowWidgets {
        child_of,
        added,
        mut lists,
        mut tables,
        rows,
        mut texts,
        mut commands,
    } = widgets;
    let Some(ui) = ui.as_deref_mut() else {
        return;
    };
    for category in CATEGORY_ORDER {
        let handle = *ui.table_mut(category);
        // On a new page, reset the item count + selection.
        let page_rev = state_page_revision(&state, category);
        if handle.last_page != page_rev {
            ui.table_mut(category).last_page = page_rev;
            if let Ok(mut list) = lists.get_mut(handle.viewport) {
                list.item_count = state.result_count(category);
            }
            if let Ok(mut table) = tables.get_mut(handle.root) {
                table.clear_selection();
            }
        }
        // Adopt freshly-pooled rows for this table's viewport.
        for row_entity in &added {
            if child_of
                .get(row_entity)
                .is_ok_and(|parent| parent.parent() == handle.viewport)
            {
                spawn_table_row(&mut commands, row_entity, handle.root, table_spec(category));
                commands.entity(row_entity).insert(SearchRow(category));
            }
        }
    }
    // Bind every pooled row's cells from its result.
    let words = CellWords::new(&translator);
    for (row, tag, cells) in &rows {
        let Some(index) = row.index else {
            continue;
        };
        bind_row(tag.0, index, cells, &state, &words, &mut texts);
    }
}

/// A category's page revision.
const fn state_page_revision(state: &SearchState, category: SearchCategory) -> u64 {
    match category {
        SearchCategory::People => state.people.revision,
        SearchCategory::Groups => state.groups.revision,
        SearchCategory::Places => state.places.revision,
        SearchCategory::Land => state.land.revision,
        SearchCategory::Events => state.events.revision,
        SearchCategory::Classifieds => state.classifieds.revision,
    }
}

/// The words a result cell may show that are not the grid's own, resolved from
/// the bundle once per pass rather than once per cell.
#[derive(Debug, Clone, Default)]
struct CellWords {
    /// A land row's type when the grid's land products do not name it — the
    /// reference's `land_type_unknown`.
    unknown_land_type: String,
}

impl CellWords {
    /// The words in the active locale.
    fn new(translator: &Translator) -> Self {
        Self {
            unknown_land_type: translator.get("search-land-type-unknown"),
        }
    }
}

/// Bind one row's cells from `results[index]` of its category.
fn bind_row(
    category: SearchCategory,
    index: usize,
    cells: &TableRowCells,
    state: &SearchState,
    words: &CellWords,
    texts: &mut Query<(&mut Text, &mut TextColor, Option<&mut ClassList>)>,
) {
    for (column, (value, color)) in result_cells(category, index, state, words)
        .into_iter()
        .enumerate()
    {
        if let Some(cell) = cells.cell(column) {
            set_table_cell(texts, cell, &value, color);
        }
    }
}

/// The cells of `results[index]` of a category, in column order, each with its
/// colour — empty when there is no such result. What a bound row shows, and the
/// specimen's rows with it.
fn result_cells(
    category: SearchCategory,
    index: usize,
    state: &SearchState,
    words: &CellWords,
) -> Vec<(String, Color)> {
    match category {
        SearchCategory::People => state
            .people
            .results
            .get(index)
            .map_or_else(Vec::new, |result| {
                vec![(
                    format!("{} {}", result.first_name, result.last_name),
                    LINK_COLOR,
                )]
            }),
        SearchCategory::Groups => state
            .groups
            .results
            .get(index)
            .map_or_else(Vec::new, |result| {
                vec![
                    (result.group_name.clone(), LINK_COLOR),
                    (result.members.to_string(), SECONDARY_COLOR),
                ]
            }),
        SearchCategory::Places => state
            .places
            .results
            .get(index)
            .map_or_else(Vec::new, |result| {
                vec![
                    (result.name.clone(), LABEL_COLOR),
                    (format!("{:.0}", result.dwell), SECONDARY_COLOR),
                ]
            }),
        SearchCategory::Land => state
            .land
            .results
            .get(index)
            .map_or_else(Vec::new, |result| {
                vec![
                    (result.name.clone(), LABEL_COLOR),
                    (land_price(result), SECONDARY_COLOR),
                    (format!("{}", result.actual_area), SECONDARY_COLOR),
                    (land_ppm(result), SECONDARY_COLOR),
                    (
                        land_type(result, &state.land_types, &words.unknown_land_type),
                        SECONDARY_COLOR,
                    ),
                ]
            }),
        SearchCategory::Events => state
            .events
            .results
            .get(index)
            .map_or_else(Vec::new, |result| {
                vec![
                    (result.name.clone(), LABEL_COLOR),
                    (result.date.clone(), SECONDARY_COLOR),
                ]
            }),
        SearchCategory::Classifieds => {
            state
                .classifieds
                .results
                .get(index)
                .map_or_else(Vec::new, |result| {
                    vec![
                        (result.name.clone(), LABEL_COLOR),
                        (format!("{}", result.price_for_listing), SECONDARY_COLOR),
                    ]
                })
        }
    }
}

/// A land result's type cell: what the grid's land products call its
/// `ProductSKU`, or `unknown` — the reference's `land_type_unknown` — for a
/// row without one (a UDP reply carries none) or one the list does not name.
fn land_type(
    result: &DirLandResult,
    land_types: &HashMap<String, String>,
    unknown: &str,
) -> String {
    result
        .product_sku
        .as_ref()
        .and_then(|sku| land_types.get(sku))
        .filter(|description| !description.is_empty())
        .cloned()
        .unwrap_or_else(|| unknown.to_owned())
}

/// A land result's price cell: its asking price, or a dash when not for sale.
fn land_price(result: &DirLandResult) -> String {
    match &result.sale_price {
        Some(amount) => format!("{amount}"),
        None => "\u{2014}".to_owned(),
    }
}

/// A land result's price-per-square-metre cell (L$/m²), or a dash.
fn land_ppm(result: &DirLandResult) -> String {
    let area = u64::from(result.actual_area.get());
    result
        .sale_price
        .as_ref()
        .and_then(|amount| amount.0.checked_div(area))
        .map_or_else(|| "\u{2014}".to_owned(), |ppm| ppm.to_string())
}

/// When the active category's table selection moves, set the detail subject from
/// the selected result and fire its secondary detail request.
fn sync_search_detail(
    mut ui: Option<ResMut<SearchUi>>,
    state: Res<SearchState>,
    tables: Query<&TableState>,
    mut detail: ResMut<SearchDetail>,
    mut commands: MessageWriter<SlCommand>,
) {
    let Some(ui) = ui.as_deref_mut() else {
        return;
    };
    let Some(category) = state.active.category() else {
        return;
    };
    let handle = *ui.table_mut(category);
    let Ok(table) = tables.get(handle.root) else {
        return;
    };
    let revision = table.selection_revision();
    if handle.last_selection == revision {
        return;
    }
    ui.table_mut(category).last_selection = revision;
    let subject = match table.primary_selected() {
        Some(index) => subject_for(category, index, &state, &mut commands),
        None => DetailSubject::None,
    };
    detail.set(subject);
}

/// Build the detail subject for the selected row, firing any secondary request.
fn subject_for(
    category: SearchCategory,
    index: usize,
    state: &SearchState,
    commands: &mut MessageWriter<SlCommand>,
) -> DetailSubject {
    match subject_request(category, index, state) {
        Some((subject, request)) => {
            commands.write(SlCommand(request));
            subject
        }
        None => DetailSubject::None,
    }
}

/// The detail subject for `results[index]` of a category, and the secondary
/// request that fills it in — `None` when there is no such result. The pure half
/// of [`subject_for`], which the specimen draws its pane from.
fn subject_request(
    category: SearchCategory,
    index: usize,
    state: &SearchState,
) -> Option<(DetailSubject, Command)> {
    match category {
        SearchCategory::People => state.people.results.get(index).map(|result| {
            let request = Command::RequestAvatarProperties(result.agent_id);
            (
                DetailSubject::Person {
                    agent: result.agent_id,
                    name: format!("{} {}", result.first_name, result.last_name),
                    props: None,
                },
                request,
            )
        }),
        SearchCategory::Groups => state.groups.results.get(index).map(|result| {
            let request = Command::RequestGroupProfile(result.group_id);
            (
                DetailSubject::Group {
                    group: result.group_id,
                    name: result.group_name.clone(),
                    members: result.members,
                    profile: None,
                },
                request,
            )
        }),
        SearchCategory::Places => state.places.results.get(index).map(|result| {
            let request = Command::RequestParcelInfo {
                parcel_id: result.parcel_id,
            };
            (
                DetailSubject::Parcel {
                    parcel_id: result.parcel_id,
                    name: result.name.clone(),
                    details: None,
                },
                request,
            )
        }),
        SearchCategory::Land => state.land.results.get(index).map(|result| {
            let request = Command::RequestParcelInfo {
                parcel_id: result.parcel_id,
            };
            (
                DetailSubject::Parcel {
                    parcel_id: result.parcel_id,
                    name: result.name.clone(),
                    details: None,
                },
                request,
            )
        }),
        SearchCategory::Events => state.events.results.get(index).map(|result| {
            let request = Command::EventInfoRequest {
                event_id: result.event_id,
            };
            (
                DetailSubject::Event {
                    event_id: result.event_id,
                    name: result.name.clone(),
                    info: None,
                },
                request,
            )
        }),
        SearchCategory::Classifieds => state.classifieds.results.get(index).map(|result| {
            let request = Command::RequestClassifiedInfo(result.classified_id);
            (
                DetailSubject::Classified {
                    classified_id: result.classified_id,
                    name: result.name.clone(),
                    info: None,
                },
                request,
            )
        }),
    }
}

/// Fold a secondary detail reply into the current subject.
fn ingest_detail_replies(mut events: MessageReader<SlEvent>, mut detail: ResMut<SearchDetail>) {
    for event in events.read() {
        match &event.0 {
            SlSessionEvent::AvatarProperties(properties) => {
                if let DetailSubject::Person {
                    agent, props: slot, ..
                } = &mut detail.subject
                    && *agent == properties.avatar_id
                {
                    *slot = Some((**properties).clone());
                    detail.revision = detail.revision.wrapping_add(1);
                }
            }
            SlSessionEvent::GroupProfileReceived(profile) => {
                if let DetailSubject::Group {
                    group,
                    profile: slot,
                    ..
                } = &mut detail.subject
                    && *group == profile.group_id
                {
                    *slot = Some((**profile).clone());
                    detail.revision = detail.revision.wrapping_add(1);
                }
            }
            SlSessionEvent::ParcelDetails(details) => {
                if let DetailSubject::Parcel {
                    parcel_id,
                    details: slot,
                    ..
                } = &mut detail.subject
                    && *parcel_id == details.parcel_id
                {
                    *slot = Some(details.clone());
                    detail.revision = detail.revision.wrapping_add(1);
                }
            }
            SlSessionEvent::EventInfoReply { info } => {
                if let DetailSubject::Event {
                    event_id,
                    info: slot,
                    ..
                } = &mut detail.subject
                    && *event_id == info.event_id
                {
                    *slot = Some(info.clone());
                    detail.revision = detail.revision.wrapping_add(1);
                }
            }
            SlSessionEvent::ClassifiedInfo(info) => {
                if let DetailSubject::Classified {
                    classified_id,
                    info: slot,
                    ..
                } = &mut detail.subject
                    && *classified_id == info.classified_id
                {
                    *slot = Some((**info).clone());
                    detail.revision = detail.revision.wrapping_add(1);
                }
            }
            _other => {}
        }
    }
}

/// Populate the details pane from the current subject: the value fields, the
/// button visibility, and the pane's own visibility.
fn update_detail_pane(
    detail: Res<SearchDetail>,
    state: Res<SearchState>,
    ui: Option<Res<SearchUi>>,
    translator: Translator,
    mut fields: Query<(&DetailField, &mut Text)>,
    mut buttons: Query<(&DetailAction, &mut Node), Without<DetailField>>,
    mut panels: Query<&mut Node, (Without<DetailField>, Without<DetailAction>)>,
) {
    if !detail.is_changed() && !translator.changed() {
        return;
    }
    let Some(ui) = ui else {
        return;
    };
    for (field, mut text) in &mut fields {
        let value = detail_field_value(*field, &detail.subject).resolve(&translator);
        if text.0 != value {
            text.0 = value;
        }
    }
    for (action, mut node) in &mut buttons {
        node.display = shown_display(detail_action_visible(*action, &detail.subject));
    }
    if let Ok(mut node) = panels.get_mut(ui.detail_panel) {
        let show =
            !matches!(detail.subject, DetailSubject::None) && state.active.category().is_some();
        node.display = shown_display(show);
    }
}

/// What a details-pane value field shows: the grid's own text, or a line of
/// the bundle's built from the subject.
///
/// A value rather than the finished string, so the pane's content is decided
/// by a pure function a test can read, and the words by the bundle at the one
/// place that holds a [`Translator`].
#[derive(Debug, Clone, PartialEq)]
enum DetailText {
    /// Text the grid sent (a name, a description) or a number, drawn as it is.
    Plain(String),
    /// An argument-free line of the bundle.
    Key(&'static str),
    /// A line of the bundle with integer arguments.
    Count(&'static str, Vec<(&'static str, i64)>),
    /// A line of the bundle with text arguments — a date or an amount the grid
    /// formatted.
    Words(&'static str, Vec<(&'static str, String)>),
}

impl DetailText {
    /// The empty field.
    const fn empty() -> Self {
        Self::Plain(String::new())
    }

    /// The finished string in the active locale.
    fn resolve(&self, translator: &Translator) -> String {
        match self {
            Self::Plain(text) => text.clone(),
            Self::Key(key) => translator.get(key),
            Self::Count(key, args) => translator.format(
                key,
                &args
                    .iter()
                    .fold(TransArgs::new(), |acc, (name, value)| acc.int(name, *value)),
            ),
            Self::Words(key, args) => translator.format(
                key,
                &args
                    .iter()
                    .fold(TransArgs::new(), |acc, (name, value)| acc.text(name, value)),
            ),
        }
    }
}

/// What a details-pane value field shows for the subject.
fn detail_field_value(field: DetailField, subject: &DetailSubject) -> DetailText {
    let plain = |text: &str| DetailText::Plain(text.to_owned());
    match subject {
        DetailSubject::None => DetailText::empty(),
        DetailSubject::Person { name, props, .. } => match field {
            DetailField::Title => plain(name),
            DetailField::Aux1 => props.as_ref().map_or_else(DetailText::empty, |p| {
                DetailText::Words("search-detail-born", vec![("date", p.born_on.clone())])
            }),
            DetailField::Aux2 => props
                .as_ref()
                .filter(|p| p.partner_id.is_some())
                .map_or_else(DetailText::empty, |_p| {
                    DetailText::Key("search-detail-partnered")
                }),
            DetailField::Description => props
                .as_ref()
                .map_or_else(DetailText::empty, |p| plain(&p.about_text)),
            DetailField::Location => DetailText::empty(),
        },
        DetailSubject::Group {
            name,
            members,
            profile,
            ..
        } => match field {
            DetailField::Title => plain(name),
            DetailField::Aux1 => {
                let count = profile.as_ref().map_or(*members, |p| p.member_count);
                DetailText::Count("search-detail-members", vec![("count", i64::from(count))])
            }
            DetailField::Aux2 => profile.as_ref().map_or_else(DetailText::empty, |p| {
                DetailText::Key(if p.open_enrollment {
                    "search-detail-open-enrollment"
                } else {
                    "search-detail-invitation-only"
                })
            }),
            DetailField::Description => profile
                .as_ref()
                .map_or_else(DetailText::empty, |p| plain(&p.charter)),
            DetailField::Location => DetailText::empty(),
        },
        DetailSubject::Parcel { name, details, .. } => match field {
            DetailField::Title => plain(name),
            DetailField::Aux1 => details.as_ref().map_or_else(DetailText::empty, |d| {
                DetailText::Words(
                    "search-detail-traffic",
                    vec![("traffic", format!("{:.0}", d.dwell))],
                )
            }),
            DetailField::Aux2 => details
                .as_ref()
                .map_or_else(DetailText::empty, |d| plain(&d.actual_area.to_string())),
            DetailField::Location => details.as_ref().map_or_else(DetailText::empty, |d| {
                DetailText::Plain(location_label(d.sim_name.as_ref(), &d.global_position))
            }),
            DetailField::Description => details
                .as_ref()
                .map_or_else(DetailText::empty, |d| plain(&d.description)),
        },
        DetailSubject::Event { name, info, .. } => match field {
            DetailField::Title => plain(name),
            DetailField::Aux1 => info.as_ref().map_or_else(DetailText::empty, |i| {
                DetailText::Words(
                    "search-detail-event-when",
                    vec![
                        ("date", i.date.clone()),
                        ("minutes", i.duration.to_string()),
                    ],
                )
            }),
            DetailField::Aux2 => info
                .as_ref()
                .map_or_else(DetailText::empty, event_cover_label),
            DetailField::Location => info.as_ref().map_or_else(DetailText::empty, |i| {
                DetailText::Plain(location_label(i.sim_name.as_ref(), &i.global_position))
            }),
            DetailField::Description => info
                .as_ref()
                .map_or_else(DetailText::empty, |i| plain(&i.description)),
        },
        DetailSubject::Classified { name, info, .. } => match field {
            DetailField::Title => plain(name),
            DetailField::Aux1 => info
                .as_ref()
                .map_or_else(DetailText::empty, |i| classified_category_label(i.category)),
            DetailField::Aux2 => info.as_ref().map_or_else(DetailText::empty, |i| {
                DetailText::Words(
                    "search-detail-classified-price",
                    vec![("price", i.price_for_listing.to_string())],
                )
            }),
            DetailField::Location => info.as_ref().map_or_else(DetailText::empty, |i| {
                DetailText::Plain(location_label(i.sim_name.as_ref(), &i.pos_global))
            }),
            DetailField::Description => info
                .as_ref()
                .map_or_else(DetailText::empty, |i| plain(&i.description)),
        },
    }
}

/// A classified's category, named as the Classifieds filter names it, or by
/// its number for one the filter does not list.
fn classified_category_label(category: ClassifiedCategory) -> DetailText {
    CLASSIFIED_CATEGORIES
        .iter()
        .position(|listed| *listed == category)
        .and_then(|index| CLASSIFIED_CATEGORY_LABELS.get(index))
        .map_or_else(
            || {
                DetailText::Words(
                    "search-classified-category-unknown",
                    vec![("number", category.to_string())],
                )
            },
            |key| DetailText::Key(key),
        )
}

/// An event's cover-charge aux line.
fn event_cover_label(info: &EventInfo) -> DetailText {
    match &info.amount {
        Some(amount) => {
            DetailText::Words("search-detail-cover", vec![("amount", amount.to_string())])
        }
        None => DetailText::Key("search-detail-free"),
    }
}

/// Whether a details-pane action button is shown for the subject.
fn detail_action_visible(action: DetailAction, subject: &DetailSubject) -> bool {
    match action {
        DetailAction::Profile => {
            matches!(
                subject,
                DetailSubject::Person { .. } | DetailSubject::Group { .. }
            )
        }
        DetailAction::Message | DetailAction::AddFriend => {
            matches!(subject, DetailSubject::Person { .. })
        }
        DetailAction::JoinChat | DetailAction::JoinGroup => {
            matches!(subject, DetailSubject::Group { .. })
        }
        DetailAction::Teleport | DetailAction::ShowMap => {
            subject_global_position(subject).is_some()
        }
        DetailAction::Remind => matches!(subject, DetailSubject::Event { .. }),
    }
}

/// The selected subject's snapshot texture, once its detail has arrived.
fn subject_snapshot(subject: &DetailSubject) -> Option<TextureKey> {
    match subject {
        DetailSubject::None | DetailSubject::Event { .. } => None,
        DetailSubject::Person { props, .. } => props.as_ref().map(|p| p.image_id),
        DetailSubject::Group { profile, .. } => profile.as_ref().and_then(|p| p.insignia_id),
        DetailSubject::Parcel { details, .. } => details.as_ref().and_then(|d| d.snapshot_id),
        DetailSubject::Classified { info, .. } => info.as_ref().and_then(|i| i.snapshot_id),
    }
}

/// The selected subject's global position, once its detail has arrived.
fn subject_global_position(subject: &DetailSubject) -> Option<GlobalCoordinates> {
    match subject {
        DetailSubject::Parcel { details, .. } => details.as_ref().map(|d| d.global_position),
        DetailSubject::Event { info, .. } => info.as_ref().map(|i| i.global_position),
        DetailSubject::Classified { info, .. } => info.as_ref().map(|i| i.pos_global),
        DetailSubject::None | DetailSubject::Person { .. } | DetailSubject::Group { .. } => None,
    }
}

/// The "region (x, y, z)" location line for a global position.
fn location_label(
    sim_name: Option<&sl_client_bevy::RegionName>,
    pos_global: &GlobalCoordinates,
) -> String {
    let mut label = sim_name.map(ToString::to_string).unwrap_or_default();
    if let Some((_grid, local)) = pos_global.split() {
        let position = format!("({:.0}, {:.0}, {:.0})", local.x(), local.y(), local.z());
        label = if label.is_empty() {
            position
        } else {
            format!("{label} {position}")
        };
    }
    label
}

/// Where a details-pane action lands, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam). The pane's buttons are
/// shared across every subject, so between them they reach every target: the
/// session, the friendship offer, both profile floaters, the conversation and
/// the world map.
#[derive(bevy::ecs::system::SystemParam)]
struct DetailActionOut<'w> {
    /// The session, for teleport / join group / event reminders.
    sl_commands: MessageWriter<'w, SlCommand>,
    /// The friendship offer Add Friend sends.
    friendships: MessageWriter<'w, RequestFriendship>,
    /// The avatar profile floater.
    avatar_profiles: MessageWriter<'w, OpenAvatarProfile>,
    /// The group profile floater.
    group_profiles: MessageWriter<'w, OpenGroupProfile>,
    /// The conversation Message / Join Chat opens.
    conversations: MessageWriter<'w, OpenConversation>,
    /// The world map Show on Map opens.
    world_map: MessageWriter<'w, OpenWorldMap>,
}

/// A details-pane action button press.
fn on_detail_action(
    press: On<PointerPress>,
    actions: Query<&DetailAction>,
    mut detail: ResMut<SearchDetail>,
    out: DetailActionOut,
    mut rlv: RlvRefusals,
) {
    let DetailActionOut {
        mut sl_commands,
        mut friendships,
        mut avatar_profiles,
        mut group_profiles,
        mut conversations,
        mut world_map,
    } = out;
    if press.button != PointerButton::Primary {
        return;
    }
    let Ok(action) = actions.get(press.entity) else {
        return;
    };
    match action {
        DetailAction::Profile => match &detail.subject {
            DetailSubject::Person { agent, .. } => {
                avatar_profiles.write(OpenAvatarProfile { agent: *agent });
            }
            DetailSubject::Group { group, .. } => {
                group_profiles.write(OpenGroupProfile { group: *group });
            }
            _other => {}
        },
        DetailAction::Message => {
            if let DetailSubject::Person { agent, .. } = &detail.subject {
                conversations.write(OpenConversation {
                    key: ConversationKey::Direct(*agent),
                });
            }
        }
        DetailAction::AddFriend => {
            if let DetailSubject::Person { agent, .. } = &detail.subject {
                // The prompted path (`sl_viewer_people::add_friend`) asks for
                // the offer's message and confirms the send.
                friendships.write(RequestFriendship::one(*agent));
            }
        }
        DetailAction::JoinChat => {
            if let DetailSubject::Group { group, .. } = &detail.subject {
                conversations.write(OpenConversation {
                    key: ConversationKey::Group(*group),
                });
            }
        }
        DetailAction::JoinGroup => {
            if let DetailSubject::Group { group, .. } = &detail.subject {
                sl_commands.write(SlCommand(Command::JoinGroup(*group)));
            }
        }
        DetailAction::Teleport => {
            if let Some(position) = subject_global_position(&detail.subject)
                && let Some((region_handle, local)) = teleport_destination(&position)
                && rlv.check_teleport_to(region_handle, &local)
            {
                sl_commands.write(SlCommand(Command::Teleport {
                    region_handle,
                    position: local,
                    look_at: Vector {
                        x: 1.0,
                        y: 0.0,
                        z: 0.0,
                    },
                }));
            }
        }
        DetailAction::ShowMap => {
            if let Some(position) = subject_global_position(&detail.subject) {
                world_map.write(OpenWorldMap {
                    east: position.x(),
                    north: position.y(),
                });
            }
        }
        DetailAction::Remind => {
            if let DetailSubject::Event { event_id, .. } = detail.subject {
                detail.notify = !detail.notify;
                let command = if detail.notify {
                    Command::EventNotificationAddRequest { event_id }
                } else {
                    Command::EventNotificationRemoveRequest { event_id }
                };
                sl_commands.write(SlCommand(command));
            }
        }
    }
}

/// Split a global position into a region handle + local coords for a teleport.
fn teleport_destination(
    pos_global: &GlobalCoordinates,
) -> Option<(RegionHandle, RegionCoordinates)> {
    let (grid, local) = pos_global.split()?;
    Some((RegionHandle::from_grid(grid.x(), grid.y()), local))
}

/// Keep each category's status line current — also while nothing changes, so
/// a search the grid never answers is said to be one — and the Events day
/// label. A line is formatted again only when what it says changed or the
/// locale did.
fn update_search_counts(
    (state, timeout): (Res<SearchState>, Res<SearchAnswerTimeout>),
    ui: Option<Res<SearchUi>>,
    translator: Translator,
    mut shown: Local<HashMap<SearchCategory, CountLine>>,
    mut shown_day: Local<Option<EventsDay>>,
    mut counts: Query<(&SearchCount, &mut Text), Without<DetailField>>,
    mut labels: Query<&mut Text, (Without<SearchCount>, Without<DetailField>)>,
) {
    let now = Instant::now();
    let relocalised = translator.changed();
    for (count, mut text) in &mut counts {
        let line = count_label(&state, count.0, now, timeout.0);
        if !relocalised && shown.get(&count.0) == Some(&line) {
            continue;
        }
        let wanted = line.resolve(&translator);
        if text.0 != wanted {
            text.0 = wanted;
        }
        let _previous = shown.insert(count.0, line);
    }
    if let Some(ui) = ui
        && let Ok(mut text) = labels.get_mut(ui.events_day_label)
    {
        let day = events_day_label(state.events_mode, state.events_day);
        if relocalised || *shown_day != Some(day) {
            let wanted = day.resolve(&translator);
            if text.0 != wanted {
                text.0 = wanted;
            }
            *shown_day = Some(day);
        }
    }
}

/// What a category's status line says: the range of the page shown, or why
/// there is nothing to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CountLine {
    /// Results `first` to `last` (1-based, inclusive) are on the page.
    Showing {
        /// The first result shown.
        first: usize,
        /// The last result shown.
        last: usize,
    },
    /// Nothing has been searched for yet.
    NoResults,
    /// The grid's search is switched off.
    Disabled,
    /// The grid refused a word in the search text.
    BannedWord,
    /// The search text is too short for the grid.
    TooShort,
    /// No content rating the account is shown is ticked.
    NoRating,
    /// The grid answered with nothing.
    NothingFound,
    /// The grid has not answered within the [`SearchAnswerTimeout`].
    NoAnswer,
    /// The search is on its way.
    Searching,
}

impl CountLine {
    /// The line in the active locale.
    fn resolve(self, translator: &Translator) -> String {
        let key = match self {
            Self::Showing { first, last } => {
                let wide = |value: usize| i64::try_from(value).unwrap_or(i64::MAX);
                return translator.format(
                    "search-count-showing",
                    &TransArgs::new()
                        .int("first", wide(first))
                        .int("last", wide(last)),
                );
            }
            Self::NoResults => "search-count-no-results",
            Self::Disabled => "search-count-disabled",
            Self::BannedWord => "search-count-banned-word",
            Self::TooShort => "search-count-too-short",
            Self::NoRating => "search-count-no-rating",
            Self::NothingFound => "search-count-nothing-found",
            Self::NoAnswer => "search-count-no-answer",
            Self::Searching => "search-count-searching",
        };
        translator.get(key)
    }
}

/// A category's status line at `now`: the range of the page shown, or why
/// there is nothing to show — not searched yet, still searching, refused by the
/// grid's status, nothing found, or no answer at all within `timeout`.
fn count_label(
    state: &SearchState,
    category: SearchCategory,
    now: Instant,
    timeout: Duration,
) -> CountLine {
    let progress = state.progress(category);
    if progress.shown > 0 {
        let start = usize::try_from(state.query_start(category)).unwrap_or(0);
        return CountLine::Showing {
            first: start.saturating_add(1),
            last: start.saturating_add(progress.shown),
        };
    }
    match progress.refused {
        Some(Refusal::TooShort) => return CountLine::TooShort,
        Some(Refusal::NoRating) => return CountLine::NoRating,
        None => {}
    }
    let Some(sent_at) = progress.sent_at else {
        return CountLine::NoResults;
    };
    if progress.status & STATUS_SEARCH_DISABLED != 0 {
        CountLine::Disabled
    } else if progress.status & STATUS_BANNED_WORD != 0 {
        CountLine::BannedWord
    } else if progress.status & STATUS_SHORT_STRING != 0 {
        CountLine::TooShort
    } else if progress.answered {
        CountLine::NothingFound
    } else if now.saturating_duration_since(sent_at) >= timeout {
        CountLine::NoAnswer
    } else {
        CountLine::Searching
    }
}

/// What the Events day label says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EventsDay {
    /// Current mode: ongoing and upcoming events.
    Upcoming,
    /// Today's events.
    Today,
    /// Tomorrow's.
    Tomorrow,
    /// Yesterday's.
    Yesterday,
    /// That many days ahead (two or more).
    Ahead(i32),
    /// That many days back (two or more).
    Ago(i32),
}

impl EventsDay {
    /// The label in the active locale.
    fn resolve(self, translator: &Translator) -> String {
        match self {
            Self::Upcoming => translator.get("search-events-current"),
            Self::Today => translator.get("search-events-today"),
            Self::Tomorrow => translator.get("search-events-tomorrow"),
            Self::Yesterday => translator.get("search-events-yesterday"),
            Self::Ahead(days) => translator.format(
                "search-events-days-ahead",
                &TransArgs::new().int("days", i64::from(days)),
            ),
            Self::Ago(days) => translator.format(
                "search-events-days-ago",
                &TransArgs::new().int("days", i64::from(days)),
            ),
        }
    }
}

/// The Events day-offset label ("Today" / "+2 days" / …).
const fn events_day_label(mode: EventsMode, day: i32) -> EventsDay {
    match (mode, day) {
        (EventsMode::Current, _any) => EventsDay::Upcoming,
        (EventsMode::ByDate, 0) => EventsDay::Today,
        (EventsMode::ByDate, 1) => EventsDay::Tomorrow,
        (EventsMode::ByDate, -1) => EventsDay::Yesterday,
        (EventsMode::ByDate, other) if other > 0 => EventsDay::Ahead(other),
        (EventsMode::ByDate, other) => EventsDay::Ago(other.saturating_neg()),
    }
}

/// Request the selected subject's snapshot texture when it changes, clearing the
/// image while a new one loads (skips the nil texture).
fn request_detail_snapshot(
    mut detail: ResMut<SearchDetail>,
    ui: Option<Res<SearchUi>>,
    mut commands: Commands,
) {
    if !detail.is_changed() {
        return;
    }
    let Some(ui) = ui else {
        return;
    };
    let wanted =
        subject_snapshot(&detail.subject).filter(|id| *id != TextureKey::from(Uuid::nil()));
    if wanted == detail.snapshot_requested {
        return;
    }
    detail.snapshot_requested = wanted;
    commands
        .entity(ui.detail_snapshot)
        .remove::<ImageNode>()
        .remove::<PendingUiTexture>();
    if let Some(id) = wanted {
        commands
            .entity(ui.detail_snapshot)
            .insert(PendingUiTexture::new(id));
    }
}

#[cfg(test)]
mod tests {

    use super::{
        AgentKey, CATEGORY_ORDER, Checked, ClassifiedKey, CountLine, DetailField, DetailSubject,
        DetailText, DirClassifiedResult, DirEventResult, DirFindFlags, DirGroupResult,
        DirLandResult, DirPeopleResult, DirPlaceResult, DirRow, EventId, EventsDay, EventsMode,
        GroupKey, InteractionDisabled, LandSaleFilter, LandSort, Maturity, MaturityCeiling,
        PAGE_SIZE_USIZE, Page, ParcelKey, QueryId, RatingCheckbox, Refusal, SEARCH_ANSWER_TIMEOUT,
        STATUS_SHORT_STRING, SearchAnswerTimeout, SearchCategory, SearchState, SearchTab,
        SlCommand, Uuid, ViewerSettings, build_sl_search_url, count_label, detail_field_value,
        dispatch_query, events_day_label, events_query_text, gate_rating_checkboxes, land_type,
        maturity_choice, maturity_flags, maturity_settings,
    };
    use crate::world_api::SETTING_PREFERRED_MATURITY;
    use bevy::ecs::system::RunSystemOnce as _;
    use bevy::prelude::*;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{ClassifiedQueryFlags, LandArea, LindenAmount, ParcelCategory};
    use sl_settings::{SettingValue, SettingsStore};
    use std::collections::HashMap;
    use std::time::{Duration, Instant};

    /// A people result for `id` (`0` is the nil key, i.e. a padding block).
    fn person(id: u32) -> DirPeopleResult {
        DirPeopleResult {
            agent_id: AgentKey::from(Uuid::from_u128(u128::from(id))),
            first_name: "Avatar".to_owned(),
            last_name: "Tester".to_owned(),
            group: String::new(),
            online: false,
            reputation: 0,
        }
    }

    /// A reply of `count` distinct (non-padding) people results.
    fn people(count: usize) -> Vec<DirPeopleResult> {
        let mut reply = Vec::with_capacity(count);
        let mut id = 0_u32;
        while reply.len() < count {
            id = id.saturating_add(1);
            reply.push(person(id));
        }
        reply
    }

    /// A query id, distinct per `n`, for arming a page.
    fn query(n: u128) -> QueryId {
        QueryId::from(Uuid::from_u128(n))
    }

    /// A places result for `id` with the given dwell.
    fn place(id: u32, dwell: f32) -> DirPlaceResult {
        DirPlaceResult {
            parcel_id: ParcelKey::from(Uuid::from_u128(u128::from(id))),
            name: "Parcel".to_owned(),
            for_sale: false,
            auction: false,
            dwell,
        }
    }

    /// The tab order leads with Web, then the six categories.
    #[test]
    fn tab_order_leads_with_web() {
        assert_eq!(super::TAB_ORDER.first().copied(), Some(SearchTab::Web));
        assert_eq!(CATEGORY_ORDER.len(), 6);
        assert_eq!(SearchTab::Web.category(), None);
        assert_eq!(SearchTab::People.category(), Some(SearchCategory::People));
    }

    /// A page is "there is more" only when the reply reaches *past* the page:
    /// the `PAGE_SIZE + 1`th entry is the grid's sentinel, is not displayed,
    /// and exactly one page of real results leaves Next off (which is what
    /// stops a full page from offering an empty next one).
    #[test]
    fn the_sentinel_entry_is_not_a_result() {
        let mut page: Page<DirPeopleResult> = Page::default();

        // A short page: everything shown, no Next.
        page.begin_query(query(1));
        page.append_reply(people(PAGE_SIZE_USIZE - 1));
        assert_eq!(page.results.len(), PAGE_SIZE_USIZE - 1);
        assert!(!page.filled);

        // Exactly one page: everything shown, still no Next.
        page.begin_query(query(2));
        page.append_reply(people(PAGE_SIZE_USIZE));
        assert_eq!(page.results.len(), PAGE_SIZE_USIZE);
        assert!(!page.filled);

        // One past the page: the sentinel is dropped, and Next is offered. The
        // ids run 1..=101, so the last row kept is the 100th.
        page.begin_query(query(3));
        page.append_reply(people(PAGE_SIZE_USIZE + 1));
        assert_eq!(page.results.len(), PAGE_SIZE_USIZE);
        assert!(page.filled);
        assert_eq!(
            page.results.last().map(|last| last.agent_id),
            Some(AgentKey::from(Uuid::from_u128(100)))
        );

        // An empty reply is not a full page either.
        page.begin_query(query(4));
        page.append_reply(Vec::new());
        assert!(page.results.is_empty());
        assert!(!page.filled);
        assert_eq!(page.revision, 4);
    }

    /// A page the grid splits over several replies is accumulated, not
    /// replaced: 60 + 41 blocks are one 101-block page, so 100 rows show and
    /// **Next** is offered.
    #[test]
    fn a_page_split_over_several_replies_accumulates() {
        let mut page: Page<DirPeopleResult> = Page::default();
        page.begin_query(query(1));

        page.append_reply(people(60));
        assert_eq!(page.results.len(), 60);
        // 60 blocks is short of a page, so nothing says there is more *yet*.
        assert!(!page.filled);

        page.append_reply(people(41));
        assert_eq!(page.results.len(), PAGE_SIZE_USIZE);
        assert!(page.filled);

        // A page that lands exactly on the page size still offers no Next.
        let mut exact: Page<DirPeopleResult> = Page::default();
        exact.begin_query(query(2));
        exact.append_reply(people(60));
        exact.append_reply(people(40));
        assert_eq!(exact.results.len(), PAGE_SIZE_USIZE);
        assert!(!exact.filled);
    }

    /// The sentinel is positional in the *running* total, so a reply that
    /// starts past the page contributes nothing — and one that straddles the
    /// boundary contributes only the part inside it.
    #[test]
    fn the_page_trim_runs_over_the_accumulated_total() {
        let mut page: Page<DirPeopleResult> = Page::default();
        page.begin_query(query(1));
        page.append_reply(people(PAGE_SIZE_USIZE - 5));
        // 95 + 10 = 105: five rows fit, the sentinel and the rest do not.
        page.append_reply(people(10));
        assert_eq!(page.results.len(), PAGE_SIZE_USIZE);
        assert!(page.filled);
        // A further packet is entirely past the page.
        page.append_reply(people(7));
        assert_eq!(page.results.len(), PAGE_SIZE_USIZE);
        assert!(page.filled);
    }

    /// Arming a new query makes its first reply replace the page rather than
    /// append to it — which is what a Prev / Next step and a fresh search both
    /// do.
    #[test]
    fn a_new_query_replaces_the_page() {
        let mut page: Page<DirPeopleResult> = Page::default();
        page.begin_query(query(1));
        page.append_reply(people(60));
        page.append_reply(people(41));
        assert_eq!(page.results.len(), PAGE_SIZE_USIZE);
        assert!(page.filled);

        page.begin_query(query(2));
        page.append_reply(people(3));
        assert_eq!(page.results.len(), 3);
        assert!(!page.filled);
    }

    /// A nil-id block is padding, not a result — in every category.
    #[test]
    fn nil_id_blocks_are_not_results() {
        assert!(person(0).is_placeholder());
        assert!(!person(1).is_placeholder());
        assert!(place(0, 0.0).is_placeholder());
        assert!(!place(1, 0.0).is_placeholder());

        let group = |id: u128| DirGroupResult {
            group_id: GroupKey::from(Uuid::from_u128(id)),
            group_name: "Group".to_owned(),
            members: 0,
            search_order: 0.0,
        };
        assert!(group(0).is_placeholder());
        assert!(!group(1).is_placeholder());

        let land = |id: u128| DirLandResult {
            parcel_id: ParcelKey::from(Uuid::from_u128(id)),
            name: "Parcel".to_owned(),
            auction: false,
            for_sale: true,
            sale_price: Some(LindenAmount(0)),
            actual_area: LandArea(512),
            product_sku: None,
        };
        assert!(land(0).is_placeholder());
        assert!(!land(1).is_placeholder());

        let event = |id: u128| DirEventResult {
            owner_id: Uuid::from_u128(id),
            name: "Event".to_owned(),
            event_id: EventId::new(7),
            date: "01/02 03:00".to_owned(),
            unix_time: 0,
            event_flags: 0,
        };
        assert!(event(0).is_placeholder());
        assert!(!event(1).is_placeholder());

        let classified = |id: u128| DirClassifiedResult {
            classified_id: ClassifiedKey::from(Uuid::from_u128(id)),
            name: "Ad".to_owned(),
            classified_flags: 0,
            creation_date: 0,
            expiration_date: 0,
            price_for_listing: LindenAmount(50),
        };
        assert!(classified(0).is_placeholder());
        assert!(!classified(1).is_placeholder());
    }

    /// Padding inside the page is dropped too, so a full page can show fewer
    /// than `PAGE_SIZE` rows while still offering a Next.
    #[test]
    fn padding_inside_the_page_is_dropped() {
        let mut page: Page<DirPeopleResult> = Page::default();
        // 98 results and 2 padding blocks fill the page; the 101st entry is
        // the sentinel.
        page.begin_query(query(1));
        let mut reply = people(PAGE_SIZE_USIZE - 2);
        reply.push(person(0));
        reply.push(person(0));
        reply.push(person(4242));
        page.append_reply(reply);
        assert_eq!(page.results.len(), PAGE_SIZE_USIZE - 2);
        assert!(page.filled);
        assert!(!page.results.iter().any(DirRow::is_placeholder));
    }

    /// Places are sorted by dwell *after* the sentinel is dropped — the
    /// sentinel is the last entry of the reply, not the least-visited parcel,
    /// so sorting first would keep it and drop a real result instead.
    #[test]
    fn places_drop_the_sentinel_before_sorting_by_dwell() {
        let mut page: Page<DirPlaceResult> = Page::default();
        page.begin_query(query(1));
        let mut reply = Vec::with_capacity(PAGE_SIZE_USIZE + 1);
        let mut id = 0_u32;
        while reply.len() < PAGE_SIZE_USIZE {
            id = id.saturating_add(1);
            reply.push(place(id, 1.0));
        }
        // The sentinel, with the highest dwell in the reply.
        reply.push(place(0xdead, 9999.0));
        page.append_reply_sorted_by(reply, |a, b| b.dwell.total_cmp(&a.dwell));
        assert_eq!(page.results.len(), PAGE_SIZE_USIZE);
        assert!(page.filled);
        assert!(
            !page
                .results
                .iter()
                .any(|row| row.parcel_id == ParcelKey::from(Uuid::from_u128(0xdead)))
        );
    }

    /// The dwell sort itself still orders the page, highest first.
    #[test]
    fn places_are_ordered_by_dwell_descending() {
        let mut page: Page<DirPlaceResult> = Page::default();
        page.begin_query(query(1));
        let reply = vec![place(1, 3.0), place(2, 42.0), place(3, 7.0)];
        page.append_reply_sorted_by(reply, |a, b| b.dwell.total_cmp(&a.dwell));
        assert_eq!(
            page.results
                .iter()
                .map(|row| row.parcel_id)
                .collect::<Vec<_>>(),
            vec![
                ParcelKey::from(Uuid::from_u128(2)),
                ParcelKey::from(Uuid::from_u128(3)),
                ParcelKey::from(Uuid::from_u128(1)),
            ]
        );
        assert!(!page.filled);
    }

    /// The Land sort default (the first combo option) is Price, matching the
    /// reference.
    #[test]
    fn land_sort_default_is_price() {
        assert_eq!(
            super::LAND_SORT_ORDER.first().copied(),
            Some(LandSort::Price)
        );
        assert_eq!(LandSort::default(), LandSort::Price);
    }

    /// The events query text is the reference's `"<day>|<category>|<text>"`.
    #[test]
    fn events_query_text_is_pipe_delimited() {
        // Current mode uses the "u" day token.
        assert_eq!(
            events_query_text(EventsMode::Current, 3, 0, "jazz"),
            "u|0|jazz"
        );
        // By-date mode uses the day offset.
        assert_eq!(
            events_query_text(EventsMode::ByDate, 2, 20, "party"),
            "2|20|party"
        );
    }

    /// The land sale filter maps to the wire sale-type mask.
    #[test]
    fn land_sale_maps() {
        use sl_client_bevy::LandSearchType;
        assert_eq!(LandSaleFilter::All.to_search_type(), LandSearchType::ALL);
        assert_eq!(
            LandSaleFilter::Estate.to_search_type(),
            LandSearchType::ESTATE
        );
    }

    /// The Second Life templated Web-tab URL carries the session id, the
    /// URL-escaped query, the standard collections and the language tag in the
    /// reference's `SearchURL` shape.
    #[test]
    fn sl_search_url_is_templated() {
        // 0x2222… renders as 22222222-2222-2222-2222-222222222222, no fallible
        // parse (the workspace denies `expect`/`unwrap` in tests too).
        let session = super::Uuid::from_u128(0x2222_2222_2222_2222_2222_2222_2222_2222);
        let url = build_sl_search_url(session, "cool stuff", "en", Maturity::Adult);
        assert_eq!(
            url,
            "https://search.secondlife.com/viewer/?query_term=cool+stuff\
&search_type=standard&collection_chosen=people&collection_chosen=places\
&collection_chosen=events&collection_chosen=groups&collection_chosen=destinations\
&maturity=gma&lang=en&sid=22222222-2222-2222-2222-222222222222"
        );
        // The ratings stop at the highest one the account is shown.
        let asks = |highest| build_sl_search_url(session, "", "en", highest);
        assert!(asks(Maturity::Mature).contains("&maturity=gm&"));
        assert!(asks(Maturity::Pg).contains("&maturity=g&"));
    }

    /// The status line tells every state of a search apart: never sent,
    /// searching, a grid that never answered, nothing found, the grid's
    /// refusal, and a page of results.
    #[test]
    fn the_status_line_tells_a_silent_grid_from_an_empty_answer() {
        let now = Instant::now();
        let mut state = SearchState::default();
        let category = SearchCategory::Places;
        let timeout = SearchAnswerTimeout::default().0;
        assert_eq!(
            count_label(&state, category, now, timeout),
            CountLine::NoResults
        );

        state.places.begin_query(query(1));
        let sent = state.places.sent_at.unwrap_or(now);
        assert_eq!(
            count_label(&state, category, sent, timeout),
            CountLine::Searching
        );
        // OpenSim answers no places search: past the timeout, say so.
        let later = sent + SEARCH_ANSWER_TIMEOUT + Duration::from_secs(1);
        assert_eq!(
            count_label(&state, category, later, timeout),
            CountLine::NoAnswer
        );

        // An answer with nothing in it is "nothing found", however late.
        state.places.append_reply(Vec::new());
        assert_eq!(
            count_label(&state, category, later, timeout),
            CountLine::NothingFound
        );

        // The grid's own refusal outranks that.
        state.places.note_status(STATUS_SHORT_STRING);
        assert_eq!(
            count_label(&state, category, later, timeout),
            CountLine::TooShort
        );

        state.people.begin_query(query(2));
        state.people.append_reply(people(3));
        assert_eq!(
            count_label(&state, SearchCategory::People, now, timeout),
            CountLine::Showing { first: 1, last: 3 }
        );
    }

    /// A shorter answer timeout, as a loopback test grid is given, says a
    /// search went unanswered once it has run out and not before.
    #[test]
    fn a_shorter_answer_timeout_says_unanswered_sooner() {
        let mut state = SearchState::default();
        let category = SearchCategory::Places;
        state.places.begin_query(query(1));
        let sent = state.places.sent_at.unwrap_or_else(Instant::now);
        let short = Duration::from_secs(3);
        assert_eq!(
            count_label(&state, category, sent + Duration::from_secs(2), short),
            CountLine::Searching
        );
        assert_eq!(
            count_label(&state, category, sent + short, short),
            CountLine::NoAnswer
        );
        assert_eq!(
            count_label(
                &state,
                category,
                sent + short,
                SearchAnswerTimeout::default().0
            ),
            CountLine::Searching
        );
    }

    /// The Events day label names the near days and counts the far ones in
    /// both directions, always as a positive number of days.
    #[test]
    fn the_events_day_label_counts_days_both_ways() {
        assert_eq!(
            events_day_label(EventsMode::Current, 5),
            EventsDay::Upcoming
        );
        assert_eq!(events_day_label(EventsMode::ByDate, 0), EventsDay::Today);
        assert_eq!(events_day_label(EventsMode::ByDate, 1), EventsDay::Tomorrow);
        assert_eq!(
            events_day_label(EventsMode::ByDate, -1),
            EventsDay::Yesterday
        );
        assert_eq!(events_day_label(EventsMode::ByDate, 3), EventsDay::Ahead(3));
        assert_eq!(events_day_label(EventsMode::ByDate, -4), EventsDay::Ago(4));
    }

    /// The details pane draws the grid's own text as it came, and every word
    /// of its own from the bundle: a group's member count is a plural line
    /// with the profile's count winning over the search row's.
    #[test]
    fn the_details_pane_words_its_lines_from_the_bundle() {
        let group = DetailSubject::Group {
            group: GroupKey::from(Uuid::from_u128(7)),
            name: "A group".to_owned(),
            members: 12,
            profile: None,
        };
        assert_eq!(
            detail_field_value(DetailField::Title, &group),
            DetailText::Plain("A group".to_owned())
        );
        assert_eq!(
            detail_field_value(DetailField::Aux1, &group),
            DetailText::Count("search-detail-members", vec![("count", 12)])
        );
        // Before the profile lands there is no enrollment line at all.
        assert_eq!(
            detail_field_value(DetailField::Aux2, &group),
            DetailText::Plain(String::new())
        );
        assert_eq!(
            detail_field_value(DetailField::Aux1, &DetailSubject::None),
            DetailText::Plain(String::new())
        );
    }

    /// A classified's category is named as the Classifieds filter names it,
    /// and one the filter does not list by its number.
    #[test]
    fn a_classifieds_category_is_named_as_the_filter_names_it() {
        use super::{ClassifiedCategory, classified_category_label};
        assert_eq!(
            classified_category_label(ClassifiedCategory::LandRental),
            DetailText::Key("search-classified-category-land-rental")
        );
        assert_eq!(
            classified_category_label(ClassifiedCategory::Unknown(42)),
            DetailText::Words(
                "search-classified-category-unknown",
                vec![("number", "42".to_owned())]
            )
        );
    }

    /// A land row's type is what the land products call its SKU, and the
    /// reference's "Unknown" (the word it is handed) for a row without one or
    /// one the list lacks.
    #[test]
    fn a_land_rows_type_is_named_by_its_product() {
        let row = |sku: Option<&str>| DirLandResult {
            parcel_id: ParcelKey::from(Uuid::from_u128(1)),
            name: "Parcel".to_owned(),
            auction: false,
            for_sale: true,
            sale_price: Some(LindenAmount(10)),
            actual_area: LandArea(512),
            product_sku: sku.map(str::to_owned),
        };
        let types: HashMap<String, String> =
            [("023".to_owned(), "Mainland / Full Region".to_owned())].into();
        assert_eq!(
            land_type(&row(Some("023")), &types, "Unknown"),
            "Mainland / Full Region"
        );
        assert_eq!(land_type(&row(Some("999")), &types, "Unknown"), "Unknown");
        assert_eq!(land_type(&row(None), &types, "Unknown"), "Unknown");
    }

    /// The classifieds' ratings travel in their own bit space, packed as the
    /// reference packs them, never as the `DFQ_INC_*` bits.
    #[test]
    fn classified_ratings_are_packed_in_their_own_bits() {
        // No settings: the defaults, General and Moderate.
        let flags = |highest| {
            super::classified_flags(maturity_choice(SearchCategory::Classifieds, None, highest))
        };
        assert_eq!(
            flags(Maturity::Adult),
            ClassifiedQueryFlags::for_ratings(true, true, false)
        );
        assert_eq!(flags(Maturity::Adult).bits(), 0x0C);
        // The account is shown General only.
        assert_eq!(
            flags(Maturity::Pg),
            ClassifiedQueryFlags::for_ratings(true, false, false)
        );
    }

    /// Settings with every category's three rating boxes set to `boxes`.
    fn ticking(boxes: [bool; 3]) -> ViewerSettings {
        let mut store = SettingsStore::new();
        for names in CATEGORY_ORDER.into_iter().filter_map(maturity_settings) {
            for (name, on) in names.into_iter().zip(boxes) {
                store.register(name, SettingValue::Bool(on), "rating").ok();
            }
        }
        ViewerSettings::from_store_for_test(store)
    }

    /// The boxes never reach past the highest rating the account is shown, in
    /// any category, and General alone says so in the older bit too.
    #[test]
    fn the_boxes_are_held_to_the_highest_rating_shown() {
        let every = ticking([true; 3]);
        for category in CATEGORY_ORDER {
            let flags =
                |highest| maturity_flags(maturity_choice(category, Some(&every), highest), highest);
            if category == SearchCategory::People {
                assert_eq!(flags(Maturity::Pg), DirFindFlags::NONE);
                continue;
            }
            assert_eq!(
                flags(Maturity::Pg),
                DirFindFlags::INC_PG.union(DirFindFlags::PG_SIMS_ONLY),
                "{category:?}"
            );
            let moderate = DirFindFlags::INC_PG.union(DirFindFlags::INC_MATURE);
            assert_eq!(flags(Maturity::Mature), moderate, "{category:?}");
            assert_eq!(
                flags(Maturity::Adult),
                moderate.union(DirFindFlags::INC_ADULT),
                "{category:?}"
            );
        }
    }

    /// A search with no rating left to cover is refused and says why. Nothing
    /// is sent: a query naming no rating would not be a narrower one.
    #[test]
    fn a_search_with_no_rating_left_is_refused() {
        let mut app = App::new();
        app.add_message::<SlCommand>()
            .insert_resource(ticking([false, true, true]))
            .insert_resource(SearchState {
                query: "castle".to_owned(),
                ..SearchState::default()
            });
        let mut search = |highest: Maturity| {
            let ran = app.world_mut().run_system_once(
                move |mut state: ResMut<SearchState>,
                      settings: Res<ViewerSettings>,
                      mut commands: MessageWriter<SlCommand>| {
                    dispatch_query(
                        SearchCategory::Places,
                        &mut state,
                        Some(&settings),
                        highest,
                        &mut commands,
                    );
                    count_label(
                        &state,
                        SearchCategory::Places,
                        Instant::now(),
                        SEARCH_ANSWER_TIMEOUT,
                    )
                },
            );
            let sent = app
                .world_mut()
                .resource_mut::<Messages<SlCommand>>()
                .drain()
                .count();
            (ran.ok(), sent)
        };
        assert_eq!(search(Maturity::Pg), (Some(CountLine::NoRating), 0));
        // Raising the preference brings the ticked ratings back.
        assert_eq!(search(Maturity::Mature), (Some(CountLine::Searching), 1));
    }

    /// The boxes above the preference are disabled and follow it both ways,
    /// keeping their ticks; the entitlement holds them as the preference does.
    #[test]
    fn the_rating_boxes_follow_the_preference() {
        let mut settings = ticking([true; 3]);
        settings.register_in(
            &["general"],
            SETTING_PREFERRED_MATURITY,
            SettingValue::String("PG".to_owned()),
            "setting-desc-PreferredMaturity",
        );
        settings.mark_account_loaded_for_test();
        let mut app = App::new();
        app.insert_resource(settings)
            .insert_resource(MaturityCeiling(Some(Maturity::Adult)))
            .add_systems(Update, gate_rating_checkboxes);
        let boxes = [Maturity::Pg, Maturity::Mature, Maturity::Adult].map(|rating| {
            app.world_mut()
                .spawn((RatingCheckbox(rating), Checked))
                .id()
        });
        let mut enabled = |preference: &str, ceiling: Maturity| {
            let world = app.world_mut();
            world.resource_mut::<MaturityCeiling>().0 = Some(ceiling);
            world.resource_mut::<ViewerSettings>().set_account(
                SETTING_PREFERRED_MATURITY,
                SettingValue::String(preference.to_owned()),
            );
            app.update();
            boxes.map(|entity| {
                let entity = app.world().entity(entity);
                assert!(entity.contains::<Checked>(), "the tick is the resident's");
                !entity.contains::<InteractionDisabled>()
            })
        };
        assert_eq!(enabled("PG", Maturity::Adult), [true, false, false]);
        assert_eq!(enabled("A", Maturity::Adult), [true, true, true]);
        assert_eq!(enabled("M", Maturity::Adult), [true, true, false]);
        assert_eq!(enabled("A", Maturity::Mature), [true, true, false]);
    }

    /// The text each tab sends is the reference's, and a too-short one is
    /// refused rather than sent to a grid that would not answer it.
    #[test]
    fn short_search_text_is_refused_as_the_reference_does() {
        use super::search_text;
        assert_eq!(search_text(SearchCategory::People, "ab"), None);
        assert_eq!(search_text(SearchCategory::People, ""), None);
        assert_eq!(
            search_text(SearchCategory::People, "first.last").as_deref(),
            Some("first last")
        );
        assert_eq!(
            search_text(SearchCategory::Places, "a big castle").as_deref(),
            Some("big castle")
        );
        assert_eq!(search_text(SearchCategory::Places, "ab cd"), None);
        assert_eq!(search_text(SearchCategory::Groups, ""), None);
        assert_eq!(
            search_text(SearchCategory::Events, "ab").as_deref(),
            Some("")
        );
        assert_eq!(
            search_text(SearchCategory::Land, "anything").as_deref(),
            Some("")
        );

        // A refused search says so on its status line.
        let mut state = SearchState::default();
        state.refuse(SearchCategory::People, Refusal::TooShort);
        assert_eq!(
            count_label(
                &state,
                SearchCategory::People,
                Instant::now(),
                SEARCH_ANSWER_TIMEOUT
            ),
            CountLine::TooShort
        );
    }

    /// "Any" in the Places category combo is the reference's `C_ANY`.
    #[test]
    fn any_places_category_is_c_any() {
        assert_eq!(super::PLACES_CATEGORIES.first(), Some(&ParcelCategory::Any));
        assert_eq!(ParcelCategory::Any.to_u8().cast_signed(), -1);
    }
}
