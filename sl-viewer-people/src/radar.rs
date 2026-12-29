//! The avatar radar floater — the Firestorm-style nearby-avatar presence tool
//! (reference `fsradar` / `fspanelradar` / `fsfloaterradar`, read-only).
//!
//! A standalone floater with a live, sortable, filterable table of nearby
//! avatars: name, in-region / status glyphs, group title, payment info,
//! account age, a first-seen clock, and the distance — the range cell
//! coloured by chat / shout band. Enter / leave / young-account alerts are
//! produced by the pure model ([`crate::radar_model`]) on a 1 s sweep that
//! runs **whether or not the floater is open** (reference behaviour), each
//! gated by its own opt-in setting and reported to Nearby Chat or as a toast
//! per the output preference, with a UI sound
//! ([`crate::ui_sounds::UiSound::RadarAlert`]).
//!
//! Data sources, all shared rather than re-derived: the merged coarse + full
//! avatar list ([`AvatarState::map_avatars`]), the batched name resolution
//! ([`AvatarState::request_name`]), the typing set
//! ([`NameTagStatuses`]), the away animation
//! ([`crate::name_tag_content::AWAY_ANIM`] via [`AnimationPlayback`]), the
//! grid-overridable chat ranges ([`ChatRanges`]), and the minimap's tracking
//! target ([`MapTracking`]) for the Track row action.
//!
//! The list is **multi-select**, as the reference's is: the table widget's
//! [`TableSelectionMode::Multi`] supplies the Ctrl / Shift click algebra, the
//! radar keeps the answer by [`AgentKey`] (`RadarSelection`) so it survives the
//! every-second re-sort, and a right-click opens one of two menus by how many
//! rows are in it — the reference's `menu_fs_radar.xml` and its separate
//! `menu_fs_radar_multiselect.xml`. Both declare over the *same* action arms.
//!
//! Deliberate divergences from the reference radar: no voice / notes columns
//! (no voice or notes support yet), no per-column show / hide bitmask, no
//! LSL-bridge altitude correction, no script-channel (Phoenix) alerts, and no
//! camera-zoom action (no focus-other-avatar camera primitive yet), and no
//! contact-set name colours (no contact sets yet). As the reference draws
//! them, a name is in the list's own text colour, a friend's **bold** and a
//! muted avatar's *italic*, and a range is bold while its avatar is drawn
//! (`set_row_styles`); the range bands are skin roles (`RANGE_CLASS`).
//!
//! Both row menus carry the reference's moderation entries (Freeze, Parcel
//! Eject, Estate Kick / Teleport Home / Ban) while the agent has the right to
//! them over anyone selected: see [`sl_viewer_map::moderation`] for the right
//! and [`crate::moderation`] for what a pick does.

use crate::skin::{ACTION_BUTTON_CLASS, TEXT_CLASS, set_state_class, text_role};
use crate::skin_palette::SkinPalette;
use crate::ui_spawn::{self, ButtonSpec, UiLabel};
use bevy::ecs::system::SystemParam;
use bevy::input_focus::tab_navigation::TabIndex;
use bevy::input_focus::{FocusCause, InputFocus};
use bevy::prelude::*;
use bevy::text::EditableText;
use bevy_flair::style::components::{ClassList, PseudoElementsSupport};
use sl_viewer_ui_core::double_click::DoubleClickWindow;
use sl_viewer_ui_core::glyph;
use sl_viewer_ui_core::semantic::{LabelledBy, Role, Semantic};

use crate::ui_checkbox::{CheckboxSpec, spawn_checkbox};
use sl_client_bevy::{
    AgentKey, Command, FriendKey, GlobalCoordinates, MuteType, SlCommand, SlEvent, SlIdentity,
    SlSessionEvent, Vector,
};
use sl_settings::SettingValue;
use sl_viewer_map::moderation::{AvatarModeration, action_named, menu_command};
use sl_viewer_world_view::avatar_align::{AlignAvatar, MAX_FACE_DISTANCE};

use crate::animations::AnimationPlayback;
use crate::avatar_complexity::RenderOverride;
use crate::avatar_profile::{FLAG_IDENTIFIED, FLAG_TRANSACTED};
use crate::avatar_render_settings::RequestRenderException;
use crate::conversations::NearbyChatNotice;
use crate::derender::RequestDerender;
use crate::floater::{
    DeferredFloaterContent, FloaterCaps, FloaterHandle, FloaterSpec, floater_shown, spawn_floater,
};
use crate::i18n::{TransArgs, Translated, Translator};
use crate::intents::LocalChatNotice;
use crate::intents::OpenAddToContactSet;
use crate::intents::OpenAvatarProfile;
use crate::intents::RequestFriendship;
use crate::intents::StartConference;
use crate::intents::{ConversationKey, OpenConversation};
use crate::intents::{ModerationAction, RequestModeration};
use crate::intents::{RequestBlock, RequestUnblock};
use crate::menu::{
    MenuCommand, MenuDef, MenuDynamicPick, MenuItemDef, OpenContextMenu, SetMenuDynamicLabels,
};
use crate::minimap::{ChatRanges, MARK_COLORS, MinimapMarks, global_from_bevy, origin_global};
use crate::name_tag_content::{AWAY_ANIM, NameTagStatuses};
use crate::notifications::ShowNotification;
use crate::radar_model::{
    PaymentInfo, RadarAlert, RadarAlertKind, RadarModel, RadarRow, RadarSample, RangeBand,
    SortColumn, SweepConfig, counts, elapsed_seconds, format_range, format_seen, matches_filter,
    range_band, sort_rows, within_limit,
};
use crate::session::SETTING_DRAW_DISTANCE;
use crate::settings::ViewerSettings;
use crate::settings_binding::{SettingBinding, bound_checkbox};
use crate::social::FriendsModel;
use crate::social::MuteModel;
use crate::social::{MapTracking, TrackTarget};
use crate::ui::{UiRoot, UiScaffoldSystems, column, row};
use crate::ui_element::UiAction;
use crate::ui_font::UiFont;
use crate::ui_search::{SearchFieldSpec, spawn_search_field};
use crate::ui_sounds::{PlayUiSound, UiSound};
use crate::ui_table::{
    SpecimenTable, TableAlign, TableColumn, TableColumnKind, TableColumnWidth, TableRowCells,
    TableSelectionMode, TableSortDefault, TableSpec, TableState, register_table_settings,
    set_table_cell, spawn_specimen_table_rows, spawn_table, spawn_table_row,
};
use crate::ui_text_input::{TextInputKind, TextInputSpec, spawn_text_input};
use crate::virtual_list::{VirtualList, VirtualRow, layout_virtual_lists};
use crate::world_api::AvatarState;
use crate::world_api::DerenderKind;
use crate::world_api::TerrainState;
use crate::world_api::rlv_display::RlvDisplayFilter;
use crate::world_api::rlv_gate::RlvRefusals;

/// The radar floater's stable id (persistence, `SL_VIEWER_OPEN_FLOATER`).
pub const RADAR_FLOATER_ID: &str = "radar";

/// The `element` the radar's menu / UI actions are attributed to.
const RADAR_ELEMENT: &str = "radar";

/// Seconds between model sweeps (the reference's 1 s radar timer).
const SWEEP_SECONDS: f32 = 1.0;

/// At most this many `RequestAvatarProperties` go out per sweep (age /
/// payment backfill), so a crowded region does not burst the grid.
const PROPERTIES_PER_SWEEP: usize = 5;

// --- Settings ([`RADAR_SECTION`], account scope on write) -----------------

/// The persisted-settings section the radar's knobs live under (`[radar]`).
const RADAR_SECTION: &[&str] = &["radar"];

// Every alert knob is bound by the preferences alerts tab, so the keys live in
// `sl-viewer-settings`; the defaults and the reporting itself stay here.
pub use sl_viewer_settings::keys::radar::{
    SETTING_AGE_ALERT, SETTING_AGE_DAYS, SETTING_ALERT_OUTPUT, SETTING_CHAT_ENTER,
    SETTING_CHAT_LEAVE, SETTING_DRAW_ENTER, SETTING_DRAW_LEAVE, SETTING_SIM_ENTER,
    SETTING_SIM_LEAVE,
};
/// Limit the radar list to [`SETTING_RANGE`] metres.
const SETTING_LIMIT: &str = "RadarLimitByRange";
/// The near-me range limit, metres (the reference's `NearMeRange`).
const SETTING_RANGE: &str = "RadarNearMeRange";

// --- Palette / geometry (the sibling panels' values) ----------------------

/// Header / cell font size, logical px.
const FONT_SIZE: f32 = 13.0;

/// Table row height, logical px.
const ROW_HEIGHT: f32 = 22.0;

/// The default cell / label colour.
const LABEL_COLOR: Color = SkinPalette::FALLBACK.text_primary;

/// The dimmed header / secondary colour.
const DIM_LABEL_COLOR: Color = SkinPalette::FALLBACK.text_muted;

/// The weight and slant of one row's name and range cells, the reference's
/// `name_style` / `range_style` (`FSRadar::updateRadarList`).
///
/// A friend is told apart by a **bold** name and a muted avatar by an
/// *italic* one, never by a colour: the reference draws every name in
/// `AvatarListItemIconDefaultColor`, the list's own text, and only a contact
/// set colours one. The radar used to tint them with the name-tag friend and
/// muted colours instead, tuned for text over the world, and the friend green
/// all but vanished on a light skin's selected row. A range is bold while its
/// avatar is drawn — within draw distance with a body in the scene, which a
/// coarse-only entry is not.
#[derive(Debug, Clone, Copy, PartialEq)]
struct RowStyles {
    /// The name cell's weight and slant.
    name: (FontWeight, FontStyle),
    /// The range cell's weight.
    range: FontWeight,
}

impl RowStyles {
    /// The plain styles of a row that presents nobody.
    const PLAIN: Self = Self {
        name: (FontWeight::NORMAL, FontStyle::Normal),
        range: FontWeight::NORMAL,
    };

    /// The styles of the row presenting `data`.
    fn of(data: &RadarRow) -> Self {
        let weight = |bold: bool| {
            if bold {
                FontWeight::BOLD
            } else {
                FontWeight::NORMAL
            }
        };
        let slant = if data.muted {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        };
        Self {
            name: (weight(data.friend), slant),
            range: weight(data.distance.is_some() && !data.coarse_only),
        }
    }
}

/// Give a row's name and range cells their [`RowStyles`], write-guarded so an
/// unchanged style does not re-measure the text.
fn set_row_styles(fonts: &mut Query<&mut TextFont>, cells: &TableRowCells, styles: RowStyles) {
    if let Some(mut font) = cells
        .cell(COL_NAME)
        .and_then(|cell| fonts.get_mut(cell).ok())
    {
        set_font_style(&mut font, styles.name.0, styles.name.1);
    }
    if let Some(mut font) = cells
        .cell(COL_RANGE)
        .and_then(|cell| fonts.get_mut(cell).ok())
    {
        set_font_style(&mut font, styles.range, FontStyle::Normal);
    }
}

/// Set one cell font's weight and slant where they differ.
fn set_font_style(font: &mut Mut<'_, TextFont>, weight: FontWeight, slant: FontStyle) {
    if font.weight != weight {
        font.weight = weight;
    }
    if font.style != slant {
        font.style = slant;
    }
}

/// The CSS class on a range cell that is in one of the three range bands, worn
/// with the band's own class ([`RANGE_CHAT_CLASS`], [`RANGE_SHOUT_CLASS`],
/// [`RANGE_BEYOND_CLASS`], [`RANGE_UNKNOWN_CLASS`]).
///
/// The bands are skin roles of their own, `--radar-range-chat` / `-shout` /
/// `-beyond` / `-unknown`, the reference's `AvatarListItemChatRange` /
/// `AvatarListItemShoutRange` / `AvatarListItemBeyondShoutRange`: a list
/// colour, read against the list's face, which a light skin has to be able to
/// darken without touching the name tags over the world. Two classes rather
/// than one so `common.css` can write the rule at a specificity that beats a
/// selected row's text, as the reference keeps a cell's own colour on a
/// selected row.
///
/// A range the viewer does not know (the `>draw-distance` form) has a role of
/// its own: the reference paints it in the beyond colour, which the flat skins'
/// muted look for it would lose.
const RANGE_CLASS: &str = "sk-radar-range";

/// The band class of a range within chat range.
const RANGE_CHAT_CLASS: &str = "sk-radar-range-chat";

/// The band class of a range within shout range.
const RANGE_SHOUT_CLASS: &str = "sk-radar-range-shout";

/// The band class of a range beyond shout range.
const RANGE_BEYOND_CLASS: &str = "sk-radar-range-beyond";

/// The band class of a range the viewer does not know.
const RANGE_UNKNOWN_CLASS: &str = "sk-radar-range-unknown";

/// The skinless colour of a range within chat range — the flat skins'
/// `--radar-range-chat`, which is the name-tag palette's chat green.
const RANGE_CHAT_COLOR: Color = Color::srgb(0.0, 1.0, 0.0);

/// The skinless colour of a range within shout range — the flat skins'
/// `--radar-range-shout`, the name-tag palette's shout yellow.
const RANGE_SHOUT_COLOR: Color = Color::srgb(1.0, 1.0, 0.0);

/// The band class a range band wears.
const fn range_band_class(band: RangeBand) -> &'static str {
    match band {
        RangeBand::Chat => RANGE_CHAT_CLASS,
        RangeBand::Shout => RANGE_SHOUT_CLASS,
        RangeBand::Beyond => RANGE_BEYOND_CLASS,
        RangeBand::Unknown => RANGE_UNKNOWN_CLASS,
    }
}

/// Put a range cell's classes in `band`'s state: [`RANGE_CLASS`] and the one
/// band class for a bound row, none of them for an empty one.
fn range_classes(classes: &mut Mut<'_, ClassList>, band: Option<RangeBand>) {
    let wanted = band.map(range_band_class);
    set_state_class(classes, RANGE_CLASS, wanted.is_some());
    for class in [
        RANGE_CHAT_CLASS,
        RANGE_SHOUT_CLASS,
        RANGE_BEYOND_CLASS,
        RANGE_UNKNOWN_CLASS,
    ] {
        set_state_class(classes, class, wanted == Some(class));
    }
}

/// [`range_classes`] for the range cell of a pooled row.
fn set_range_classes(
    texts: &mut Query<(&mut Text, &mut TextColor, Option<&mut ClassList>)>,
    cells: &TableRowCells,
    band: Option<RangeBand>,
) {
    let Some(cell) = cells.cell(COL_RANGE) else {
        return;
    };
    if let Ok((_, _, Some(mut classes))) = texts.get_mut(cell) {
        range_classes(&mut classes, band);
    }
}

/// An action button's background.
const ACTION_BACKGROUND: Color = Color::srgb(0.24, 0.29, 0.38);

// --- Table ----------------------------------------------------------------

/// Column index of the name cell.
const COL_NAME: usize = 0;
/// Column index of the in-region dot cell.
const COL_REGION: usize = 1;
/// Column index of the typing / sitting / away glyph cell.
const COL_STATUS: usize = 2;
/// Column index of the group-title cell.
const COL_TITLE: usize = 3;
/// Column index of the payment cell.
const COL_PAYMENT: usize = 4;
/// Column index of the account-age cell.
const COL_AGE: usize = 5;
/// Column index of the first-seen clock cell.
const COL_SEEN: usize = 6;
/// Column index of the range cell.
const COL_RANGE: usize = 7;
/// Column index of the render-cost (ARC) cell.
const COL_COMPLEXITY: usize = 8;
/// Column index of the region's stated complexity cell.
const COL_REPORTED: usize = 9;

/// The radar table: a flexible name over the status / info columns, default
/// sort range-ascending (the reference default).
///
/// Selection is the widget's [`TableSelectionMode::Multi`] — the reference radar
/// is multi-select and ships a whole second menu for it — but the *identities*
/// stay radar-owned (`RadarSelection`): the widget addresses rows by data
/// index, and this list re-sorts every sweep, so the radar re-projects its agents
/// onto the new indices after each rebuild.
static RADAR_TABLE: TableSpec = TableSpec {
    element: "radar",
    selection: TableSelectionMode::Multi,
    columns: &[
        TableColumn {
            header_key: "radar-col-name",
            token: "name",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Flex(1.0),
            align: TableAlign::Start,
            sortable: true,
        },
        TableColumn {
            header_key: "radar-col-region",
            token: "region",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Fixed { default: 22.0 },
            align: TableAlign::Center,
            sortable: false,
        },
        TableColumn {
            header_key: "radar-col-status",
            token: "status",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Fixed { default: 44.0 },
            align: TableAlign::Center,
            sortable: false,
        },
        TableColumn {
            header_key: "radar-col-title",
            token: "title",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Fixed { default: 90.0 },
            align: TableAlign::Start,
            sortable: true,
        },
        TableColumn {
            header_key: "radar-col-payment",
            token: "payment",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Fixed { default: 34.0 },
            align: TableAlign::Center,
            sortable: true,
        },
        TableColumn {
            header_key: "radar-col-age",
            token: "age",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Fixed { default: 48.0 },
            align: TableAlign::End,
            sortable: true,
        },
        TableColumn {
            header_key: "radar-col-seen",
            token: "seen",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Fixed { default: 64.0 },
            align: TableAlign::End,
            sortable: true,
        },
        TableColumn {
            header_key: "radar-col-range",
            token: "range",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Fixed { default: 64.0 },
            align: TableAlign::End,
            sortable: true,
        },
        // The render cost (ARC) each avatar is drawn at
        // (viewer-avatar-complexity-limit) — the reference radar's Complexity
        // column. Sortable, because "who is making this region unusable" is the
        // question it exists to answer.
        TableColumn {
            header_key: "radar-col-complexity",
            token: "complexity",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Fixed { default: 64.0 },
            align: TableAlign::End,
            sortable: true,
        },
        // The complexity the region states for each avatar from every
        // viewer's reports (Second Life's `AvatarRenderInfo`,
        // `protocol-avatar-render-info`), beside our own measurement. Empty on
        // a grid that states none.
        TableColumn {
            header_key: "radar-col-reported",
            token: "reported",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Fixed { default: 64.0 },
            align: TableAlign::End,
            sortable: true,
        },
    ],
    default_sort: &[TableSortDefault {
        column: COL_RANGE,
        ascending: true,
    }],
    builtin_sort: true,
    row_height: ROW_HEIGHT,
    font_size: FONT_SIZE,
    header_color: DIM_LABEL_COLOR,
    cell_color: LABEL_COLOR,
    column_gap: 4.0,
    row_padding: 4.0,
    sort_setting: Some("RadarSortOrder"),
    widths_setting: Some("RadarColumnWidths"),
};

// --- Context menu ---------------------------------------------------------

/// Condition: the pressed avatar is the current tracking target.
const COND_TRACKING: &str = "radar-tracking";
/// Condition: the pressed avatar's full position is known (teleport-to).
const COND_POSITION: &str = "radar-position-known";
/// Condition: the pressed avatar is drawn and near enough to turn towards.
const COND_FACEABLE: &str = "radar-faceable";
/// Condition: at least one selected avatar is muted.
const COND_MUTED: &str = "radar-muted";
/// Condition: at least one selected avatar is not muted.
const COND_NOT_MUTED: &str = "radar-not-muted";
/// Condition: at least one selected avatar is not already a friend.
const COND_NOT_FRIEND: &str = "radar-not-friend";
/// Condition: at least one selected avatar already is a friend.
const COND_FRIEND: &str = "radar-friend";

/// The dynamic slot the multi-selection **View Profiles** lines come from — one
/// per selected avatar, in [`RadarMenuTarget::agents`] order.
const SLOT_PROFILES: &str = "radar-profiles";

/// The *Mark…* submenu — the reference's five colours plus the two clears,
/// writing the shared [`MinimapMarks`] the minimap's own Mark submenu writes.
/// Present in both menu shapes, because marking is exactly as useful for one
/// avatar as for ten.
static RADAR_MARK_MENU: MenuDef = MenuDef {
    label_key: "menu-radar-mark",
    items: &[
        MenuItemDef::Command(MenuCommand::new("menu-radar-mark-red", "mark-red")),
        MenuItemDef::Command(MenuCommand::new("menu-radar-mark-green", "mark-green")),
        MenuItemDef::Command(MenuCommand::new("menu-radar-mark-blue", "mark-blue")),
        MenuItemDef::Command(MenuCommand::new("menu-radar-mark-purple", "mark-purple")),
        MenuItemDef::Command(MenuCommand::new(
            "menu-radar-mark-light-yellow",
            "mark-yellow",
        )),
        MenuItemDef::Separator,
        MenuItemDef::Command(MenuCommand::new("menu-radar-clear-mark", "mark-clear")),
        MenuItemDef::Command(MenuCommand::new(
            "menu-radar-clear-all-marks",
            "mark-clear-all",
        )),
    ],
};

/// The *Render Settings* submenu — the standing per-avatar render exception
/// ([`crate::avatar_render_settings`]), the reference's own radar entries.
/// *Render Normally* is the absence of a decision, so it clears the entry.
static RADAR_RENDER_MENU: MenuDef = MenuDef {
    label_key: "menu-radar-render-settings",
    items: &[
        MenuItemDef::Command(MenuCommand::new(
            "menu-radar-render-normally",
            "render-normally",
        )),
        MenuItemDef::Command(MenuCommand::new("menu-radar-do-not-render", "render-never")),
        MenuItemDef::Command(MenuCommand::new("menu-radar-render-fully", "render-fully")),
    ],
};

/// The radar row context menu with **one** row selected — every action our
/// client supports of the reference's `menu_fs_radar.xml` (see the module docs
/// for what is deliberately absent).
static RADAR_MENU: MenuDef = MenuDef {
    label_key: "menu-radar-radar",
    items: &[
        MenuItemDef::Command(MenuCommand::new("menu-radar-view-profile", "profile")),
        MenuItemDef::Command(MenuCommand::new("menu-radar-im", "im")),
        MenuItemDef::Separator,
        MenuItemDef::Command(
            MenuCommand::new("menu-radar-start-tracking", "start-tracking")
                .visible_when(COND_NOT_MUTED),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-radar-stop-tracking", "stop-tracking")
                .visible_when(COND_TRACKING),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-radar-face-towards", "face-towards").enabled_when(COND_FACEABLE),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-radar-teleport-to", "teleport-to").enabled_when(COND_POSITION),
        ),
        MenuItemDef::Command(MenuCommand::new(
            "menu-radar-offer-teleport",
            "offer-teleport",
        )),
        MenuItemDef::Separator,
        MenuItemDef::Command(
            MenuCommand::new("menu-radar-add-friend", "add-friend").visible_when(COND_NOT_FRIEND),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-radar-remove-friend", "remove-friend").visible_when(COND_FRIEND),
        ),
        MenuItemDef::Command(MenuCommand::new("menu-radar-add-to-set", "add-to-set")),
        MenuItemDef::Submenu(&RADAR_MARK_MENU),
        MenuItemDef::Command(
            MenuCommand::new("menu-radar-block", "block").visible_when(COND_NOT_MUTED),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-radar-unblock", "unblock").visible_when(COND_MUTED),
        ),
        MenuItemDef::Command(menu_command(ModerationAction::Freeze)),
        MenuItemDef::Command(menu_command(ModerationAction::Eject)),
        MenuItemDef::Command(menu_command(ModerationAction::EstateKick)),
        MenuItemDef::Command(menu_command(ModerationAction::EstateTeleportHome)),
        MenuItemDef::Command(menu_command(ModerationAction::EstateBan)),
        MenuItemDef::Separator,
        // Client-side derender (`viewer-derender-blacklist`), the reference
        // radar's own Derender / Derender + blacklist pair: the radar is where
        // a griefer is spotted, so it is where they are unrendered from.
        MenuItemDef::Command(MenuCommand::new("menu-radar-derender", "derender")),
        MenuItemDef::Command(MenuCommand::new(
            "menu-radar-derender-blacklist",
            "derender-blacklist",
        )),
        MenuItemDef::Submenu(&RADAR_RENDER_MENU),
    ],
};

/// The radar row context menu with **several** rows selected — the reference's
/// separate `menu_fs_radar_multiselect.xml`, and a separate menu here for the
/// same reason: the entries that only make sense pointed at one avatar (Teleport
/// To, tracking) are absent rather than greyed, and the ones that read as plural
/// say so.
///
/// Every entry routes to the same action arm the single-avatar menu writes; the
/// arms take the whole selection, so "act on each of them" is not a second
/// implementation of anything.
static RADAR_MULTI_MENU: MenuDef = MenuDef {
    label_key: "menu-radar-radar",
    items: &[
        // The one thing a `&'static` menu cannot spell: a line per selected
        // avatar, labelled with the name as it arrives (the machinery
        // `viewer-minimap-menu-multi-avatar` built).
        MenuItemDef::DynamicSubmenu {
            label_key: "menu-radar-view-profiles",
            slot: SLOT_PROFILES,
        },
        MenuItemDef::Command(MenuCommand::new("menu-radar-im", "im")),
        MenuItemDef::Separator,
        MenuItemDef::Command(MenuCommand::new(
            "menu-radar-offer-teleport",
            "offer-teleport",
        )),
        MenuItemDef::Separator,
        MenuItemDef::Command(
            MenuCommand::new("menu-radar-add-friends", "add-friend").visible_when(COND_NOT_FRIEND),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-radar-remove-friends", "remove-friend")
                .visible_when(COND_FRIEND),
        ),
        MenuItemDef::Command(MenuCommand::new("menu-radar-add-to-set", "add-to-set")),
        MenuItemDef::Submenu(&RADAR_MARK_MENU),
        MenuItemDef::Command(
            MenuCommand::new("menu-radar-block", "block").visible_when(COND_NOT_MUTED),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-radar-unblock", "unblock").visible_when(COND_MUTED),
        ),
        MenuItemDef::Command(menu_command(ModerationAction::Freeze)),
        MenuItemDef::Command(menu_command(ModerationAction::Eject)),
        MenuItemDef::Command(menu_command(ModerationAction::EstateKick)),
        MenuItemDef::Command(menu_command(ModerationAction::EstateTeleportHome)),
        MenuItemDef::Command(menu_command(ModerationAction::EstateBan)),
        MenuItemDef::Separator,
        MenuItemDef::Command(MenuCommand::new("menu-radar-derender", "derender")),
        MenuItemDef::Command(MenuCommand::new(
            "menu-radar-derender-blacklist",
            "derender-blacklist",
        )),
        MenuItemDef::Submenu(&RADAR_RENDER_MENU),
    ],
};

// --- Resources ------------------------------------------------------------

/// The always-live radar state: the pure model, the sweep timer, and the
/// sweep-time context snapshot the view projection reuses.
#[derive(Resource)]
pub(crate) struct RadarState {
    /// The pure sweep / alert model.
    model: RadarModel,
    /// The 1 s sweep timer.
    timer: Timer,
    /// The floater's live name filter (lowercased by the match helper).
    filter: String,
    /// The chat (say) range used by the last sweep, metres.
    chat_range: f32,
    /// The shout range at the last sweep, metres (range-cell colouring only).
    shout_range: f32,
    /// The draw distance at the last sweep, metres.
    draw_distance: f32,
}

impl Default for RadarState {
    fn default() -> Self {
        Self {
            model: RadarModel::default(),
            timer: Timer::from_seconds(SWEEP_SECONDS, TimerMode::Repeating),
            filter: String::new(),
            chat_range: 20.0,
            shout_range: 100.0,
            draw_distance: 128.0,
        }
    }
}

/// The floater's view projection: the sorted, filtered rows the virtual list
/// binds, plus the stamps it was built against.
#[derive(Resource, Default)]
struct RadarView {
    /// The display rows, in table order.
    rows: Vec<RadarRow>,
    /// The `(total, in region, in chat range)` counts (unfiltered).
    counts: (usize, usize, usize),
    /// The model revision the rows were built at.
    built_revision: u64,
    /// The table sort revision the rows were ordered at.
    built_sort_revision: u64,
    /// The name filter the rows were filtered by.
    built_filter: String,
    /// The range limit the rows were filtered by (`None` = unlimited).
    built_limit: Option<f32>,
    /// The avatar render-cost revision the rows were built at, so a re-scored
    /// (or newly jellied) avatar refreshes its Complexity cell.
    built_complexity_revision: u64,
    /// The region's render-info revision the rows were built at, so a newly
    /// stated complexity refreshes its Reported cell.
    built_reported_revision: u64,
    /// What RLV left the radar when the rows were built (`None` before the
    /// first build).
    built_rlv: Option<RadarRlv>,
}

impl RadarView {
    /// Where `agent` sits in the current row order, if they are shown at all —
    /// the translation between the radar's identity-keyed selection and the
    /// table widget's index-keyed one.
    fn index_of(&self, agent: AgentKey) -> Option<usize> {
        self.rows.iter().position(|row| row.agent == agent)
    }
}

/// The radar's row selection, keyed by **agent** so it survives the every-sweep
/// re-sort, a filter change and the virtualized row recycling.
///
/// The click algebra itself is the table widget's
/// ([`TableSelectionMode::Multi`] — Ctrl toggles, Shift ranges): this is the
/// mirror of it in the only terms that stay meaningful across a rebuild, kept in
/// step by [`mirror_radar_selection`] one way and by [`rebuild_radar_view`]'s
/// re-projection the other.
#[derive(Resource, Debug, Default)]
struct RadarSelection {
    /// The selected agents, in the table order they were read at.
    agents: Vec<AgentKey>,
    /// The range anchor — whom a `Shift`+click ranges from.
    anchor: Option<AgentKey>,
    /// The table selection revision the agents were last read at.
    read_revision: u64,
}

impl RadarSelection {
    /// The row a single-avatar surface (the trailing action buttons) acts on:
    /// the first of the selection, as the widget's own `primary_selected` is.
    fn primary(&self) -> Option<AgentKey> {
        self.agents.first().copied()
    }

    /// Re-key the selection onto a freshly built row order, returning the
    /// `(indices, anchor index)` to hand back to the table widget.
    ///
    /// Anyone whose row went away — they left the region, or the filter now
    /// excludes them — drops out of the selection: a selection is what the user
    /// can see and act on, and a hidden member would act invisibly from the
    /// menu. Everyone else keeps their place in the set, whatever index the sort
    /// just moved them to. Pure, so the rule is unit-testable without a table.
    fn reproject(&mut self, view: &RadarView) -> (Vec<usize>, Option<usize>) {
        self.agents.retain(|agent| view.index_of(*agent).is_some());
        self.anchor = self
            .anchor
            .filter(|anchor| view.index_of(*anchor).is_some());
        let indices = self
            .agents
            .iter()
            .filter_map(|agent| view.index_of(*agent))
            .collect();
        (
            indices,
            self.anchor.and_then(|anchor| view.index_of(anchor)),
        )
    }
}

/// Double-click bookkeeping, by agent (rows are recycled).
#[derive(Resource, Debug, Default)]
struct RadarClickTracker {
    /// The agent the last press selected.
    agent: Option<AgentKey>,
    /// When that press landed, seconds since startup.
    time: f32,
}

/// The avatars the open context menu targets — the snapshot taken when the
/// right-click opened it, exactly as the minimap keeps the pick radius it opened
/// on, so a sweep that re-sorts (or empties) the rows underneath does not move
/// what the menu is about to act on.
#[derive(Resource, Debug, Default)]
struct RadarMenuTarget {
    /// The targeted agents, in the selection's order.
    agents: Vec<AgentKey>,
    /// Whether any **View Profiles** line is still the loading placeholder, so
    /// [`refresh_radar_menu_names`] runs only until the answers land.
    names_pending: bool,
}

/// The radar floater's retained entities (inserted by the deferred content
/// build; consumers take `Option<Res<RadarUi>>` until then).
#[derive(Resource)]
struct RadarUi {
    /// The table root (carries [`TableState`]).
    table: Entity,
    /// The virtualized viewport (carries [`VirtualList`]).
    viewport: Entity,
    /// The counts line text.
    counts_text: Entity,
    /// The filter box's [`EditableText`] entity.
    filter_field: Entity,
    /// The range-limit numeric field's [`EditableText`] entity.
    range_field: Entity,
}

/// The agent a pooled radar row currently presents.
#[derive(Component, Debug, Clone, Copy)]
struct BoundRadar(Option<AgentKey>);

/// One alert produced by a sweep, for the reporter.
#[derive(Message, Debug, Clone, Copy)]
struct RadarAlertMessage(RadarAlert);

/// The per-avatar fact sources a radar row is projected from, bundled as one
/// [`SystemParam`] to stay inside Bevy's system-parameter limit.
///
/// Every one of them is a *shared* model rather than a radar-local mirror: the
/// same name / seat records the name tags read, the same typing set, the same
/// friend roster the People panel shows, the same mute list, the same render-cost
/// scores the jellydoll decides by.
#[derive(SystemParam)]
struct RadarRowFacts<'w> {
    /// Names, usernames, group titles, seated state.
    avatars: Res<'w, AvatarState>,
    /// The typing set behind the `T` glyph.
    statuses: Res<'w, NameTagStatuses>,
    /// Playing animations, for the away (`A`) glyph.
    playback: Res<'w, AnimationPlayback>,
    /// The friend roster, for the friend name colour (absent before login).
    friends: Option<Res<'w, FriendsModel>>,
    /// The mute list, for the muted name colour.
    mutes: Res<'w, MuteModel>,
    /// The render-cost scores behind the Complexity cell.
    complexity: Res<'w, crate::avatar_complexity::AvatarComplexityModel>,
    /// The region's statement of each avatar's complexity, behind the Reported
    /// cell.
    reported: Res<'w, sl_viewer_world_avatar::avatar_render_info::ReportedComplexity>,
    /// Our own agent, whose region the Region cell is stated relative to.
    identity: Res<'w, SlIdentity>,
    /// What RLV's `@shownames` and `@shownearby` hide.
    rlv: Option<Res<'w, crate::world_api::rlv::RlvDisplayRules>>,
}

/// What RLV leaves the radar: everything, rows under anonym names
/// (`@shownames`), or no rows at all (`@shownearby`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RadarRlv {
    /// Nothing hidden.
    Open,
    /// `@shownames`: every row reads as its anonym, without the username,
    /// title, age or friend colour that would say who it is
    /// (`FSRadarEntry::getRadarName`, `FSRadar::updateRadarList`).
    Anonymous,
    /// `@shownearby`: nobody is listed and no alert is raised
    /// (`FSRadar::updateRadarList`'s `canShowNearbyAgents`).
    Blind,
}

impl RadarRlv {
    /// What `rules` (absent without an RLV layer) leave the radar.
    fn of(rules: Option<&crate::world_api::rlv::RlvDisplayRules>) -> Self {
        match rules {
            Some(rules) if !rules.can_show_nearby_agents() => Self::Blind,
            // The reference asks whether `@shownames` is held at all, not
            // whether this one resident is excepted.
            Some(rules) if rules.names_hidden() => Self::Anonymous,
            _ => Self::Open,
        }
    }
}

/// The facts a radar row menu's conditions are read from, bundled as one
/// [`SystemParam`] for the same reason.
#[derive(SystemParam)]
struct RadarMenuFacts<'w, 's> {
    /// The current row order, to place a right-clicked agent.
    view: Res<'w, RadarView>,
    /// The map tracking target (Start / Stop Tracking).
    tracking: Res<'w, MapTracking>,
    /// The friend roster (Add / Remove Friend).
    friends: Option<Res<'w, FriendsModel>>,
    /// The mute list (Block / Unblock).
    mutes: Res<'w, MuteModel>,
    /// The model, for whether a full position is known (Teleport To).
    state: Res<'w, RadarState>,
    /// What RLV hides: under `@shownames` a row opens neither its menu nor
    /// its profile (`FSRadarListCtrl::handleRightMouseDown`).
    rlv: Option<Res<'w, crate::world_api::rlv::RlvDisplayRules>>,
    /// Whom the agent may moderate (Freeze, Eject and the Estate entries).
    moderation: AvatarModeration<'w, 's>,
}

/// The per-agent labels a multi-select radar menu carries, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the avatar mirror the names
/// come from (and are requested through), and the translator that renders a
/// name still on its way.
#[derive(bevy::ecs::system::SystemParam)]
struct RadarNames<'w> {
    /// The avatar mirror, which also requests a name it has not seen.
    avatars: ResMut<'w, AvatarState>,
    /// The translator, for a placeholder while a name resolves.
    translator: Translator<'w>,
}

impl RadarNames<'_> {
    /// The labels the per-agent menu entries carry, and whether any of them is
    /// still waiting on a name — see [`crate::minimap::menu_agent_labels`].
    fn labels(&mut self, agents: &[AgentKey]) -> (Vec<String>, bool) {
        crate::minimap::menu_agent_labels(agents, &mut self.avatars, &self.translator)
    }
}

/// What a press on a radar row moves, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the double-click clock and
/// stash, the keyboard focus the viewport takes, the radar's own selection and
/// the table selection it is expressed against, and the menu target a
/// right-click leaves for [`handle_radar_actions`].
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct RadarClick<'w, 's> {
    /// The clock the double-click window is measured on.
    time: Res<'w, Time>,
    /// The app's double-click window.
    double_click: DoubleClickWindow<'w>,
    /// The keyboard focus, which the clicked viewport takes.
    focus: ResMut<'w, InputFocus>,
    /// The radar's own selection.
    selection: ResMut<'w, RadarSelection>,
    /// The last primary click, for the double-click test.
    clicks: ResMut<'w, RadarClickTracker>,
    /// What a right-click leaves for the menu actions.
    target: ResMut<'w, RadarMenuTarget>,
    /// The table's selection, which the radar's is expressed against.
    tables: Query<'w, 's, &'static mut TableState>,
}

/// What a radar row press raises, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the context menu, the
/// per-agent labels its multi-select entries carry, and the profile a
/// double-click opens.
#[derive(bevy::ecs::system::SystemParam)]
struct RadarMenuOut<'w> {
    /// The context menu a right-click opens.
    menus: MessageWriter<'w, OpenContextMenu>,
    /// The dynamic labels its per-agent entries carry.
    labels: MessageWriter<'w, SetMenuDynamicLabels>,
    /// The profile a double-click opens.
    profiles: MessageWriter<'w, OpenAvatarProfile>,
}

/// What the radar's model and view are, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the scanned model the rows
/// are folded from, the built rows themselves, and the selection projected
/// across a rebuild.
#[derive(bevy::ecs::system::SystemParam)]
struct RadarViewState<'w> {
    /// The scanned model, its filter and its chat ranges.
    state: Res<'w, RadarState>,
    /// The built rows and the counts line.
    view: ResMut<'w, RadarView>,
    /// The selection, re-projected onto the rebuilt rows.
    selection: ResMut<'w, RadarSelection>,
}

/// The radar's row widgets, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the sortable header, the
/// virtualized viewport and the counts line.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct RadarWidgets<'w, 's> {
    /// The table header, for the sort and the selection.
    tables: Query<'w, 's, &'static mut TableState>,
    /// The virtualized viewport, whose item count the rows drive.
    lists: Query<'w, 's, &'static mut VirtualList>,
    /// The counts line.
    texts: Query<'w, 's, &'static mut Text>,
}

/// Where the radar's sweep reads the world, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the avatar mirror it scans
/// and requests names through, our own agent, the terrain that gives the region
/// origin, and the transforms the positions come from.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct RadarSweepWorld<'w, 's> {
    /// The avatar mirror the sweep scans and requests names through.
    avatars: ResMut<'w, AvatarState>,
    /// Our own agent, which the ranges are measured from.
    identity: Res<'w, SlIdentity>,
    /// The terrain, for the scene's region origin.
    terrain: Res<'w, TerrainState>,
    /// The world transforms each avatar's position is read from.
    transforms: Query<'w, 's, &'static GlobalTransform>,
}

/// What one sweep raises, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the alert stream
/// [`report_radar_alerts`] renders, and the wire requests for a name the mirror
/// has never seen.
#[derive(bevy::ecs::system::SystemParam)]
struct RadarSweepOut<'w> {
    /// The alerts one sweep raised.
    alerts: MessageWriter<'w, RadarAlertMessage>,
    /// The wire, for an unknown resident's properties.
    sl_commands: MessageWriter<'w, SlCommand>,
}

/// The four ways a radar alert is told, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): local chat, the nearby-chat
/// transcript, a toast, and the alert sound.
#[derive(bevy::ecs::system::SystemParam)]
struct RadarAlertChannels<'w> {
    /// The local-chat line.
    notices: MessageWriter<'w, LocalChatNotice>,
    /// The nearby-chat transcript.
    transcript: MessageWriter<'w, NearbyChatNotice>,
    /// The toast.
    toasts: MessageWriter<'w, ShowNotification>,
    /// The alert sound.
    sounds: MessageWriter<'w, PlayUiSound>,
}

/// What a radar menu action reads, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the scanned model, the
/// avatar mirror the names come from, the mute list a Block / Unblock keys off,
/// and the friend roster.
#[derive(bevy::ecs::system::SystemParam)]
struct RadarActionModel<'w> {
    /// The scanned model, for a target's known position.
    state: Res<'w, RadarState>,
    /// The avatar mirror, for the names an action carries.
    avatars: Res<'w, AvatarState>,
    /// The mute list, which Block and Unblock split on.
    mutes: Res<'w, MuteModel>,
    /// The friend roster, which Add / Remove Friend splits on.
    friends: Option<Res<'w, FriendsModel>>,
}

/// Everything a radar menu action raises, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the wire, the block /
/// friendship / derender / render-exception requests, the conference, the
/// profile, and the add-to-set floater.
#[derive(bevy::ecs::system::SystemParam)]
struct RadarActionOut<'w> {
    /// The wire (teleport, offer teleport, terminate friendship).
    sl_commands: MessageWriter<'w, SlCommand>,
    /// A Block.
    blocks: MessageWriter<'w, RequestBlock>,
    /// An Unblock: removed under the name the entry is filed under.
    unblocks: MessageWriter<'w, RequestUnblock>,
    /// An Add Friend.
    friendships: MessageWriter<'w, RequestFriendship>,
    /// A Derender.
    derenders: MessageWriter<'w, RequestDerender>,
    /// A conference IM over the selection.
    conferences: MessageWriter<'w, StartConference>,
    /// The profile floater.
    profiles: MessageWriter<'w, OpenAvatarProfile>,
    /// The add-to-set floater.
    contact_sets: MessageWriter<'w, OpenAddToContactSet>,
    /// A per-avatar render exception.
    exceptions: MessageWriter<'w, RequestRenderException>,
    /// A turn of the own avatar towards the row's.
    turns: MessageWriter<'w, AlignAvatar>,
    /// A Freeze, an Eject or one of the Estate entries.
    moderations: MessageWriter<'w, RequestModeration>,
}

// --- Plugin ---------------------------------------------------------------

/// Registers the radar model, sweep systems, floater and settings.
#[derive(Debug)]
pub struct RadarPlugin;

impl Plugin for RadarPlugin {
    fn build(&self, app: &mut App) {
        // The radar's arrival / departure announcements go to local chat, so
        // the channel is registered by the crate that writes them.
        app.add_message::<LocalChatNotice>()
            .add_message::<AlignAvatar>()
            .init_resource::<RadarState>()
            .init_resource::<RadarView>()
            .init_resource::<RadarSelection>()
            .init_resource::<RadarClickTracker>()
            .init_resource::<RadarMenuTarget>()
            .add_message::<RadarAlertMessage>()
            .add_systems(
                Startup,
                (
                    register_radar_settings,
                    spawn_radar_floater.after(UiScaffoldSystems::SpawnRoot),
                ),
            )
            .add_systems(
                Update,
                (
                    sweep_radar,
                    ingest_radar_properties,
                    report_radar_alerts,
                    // Read the widget's click through into agents *before* the
                    // actions consume it and before the view rebuild re-sorts
                    // the indices it was expressed in.
                    mirror_radar_selection,
                    handle_radar_actions,
                    handle_radar_profile_picks,
                    refresh_radar_menu_names,
                    (
                        mirror_radar_filter,
                        apply_radar_range_field,
                        rebuild_radar_view,
                    )
                        .run_if(floater_shown(RADAR_FLOATER_ID)),
                )
                    .chain()
                    .before(layout_virtual_lists),
            )
            .add_systems(
                Update,
                (populate_radar_rows, bind_radar_rows)
                    .chain()
                    .after(layout_virtual_lists)
                    .run_if(floater_shown(RADAR_FLOATER_ID)),
            );
    }
}

/// Register the radar's persisted settings (alert toggles, output channel,
/// age alert, range limit) and the table's sort / width persistence.
fn register_radar_settings(settings: Option<ResMut<ViewerSettings>>) {
    let Some(mut settings) = settings else {
        return;
    };
    for (name, description_key) in [
        (SETTING_CHAT_ENTER, "setting-desc-RadarReportChatRangeEnter"),
        (SETTING_CHAT_LEAVE, "setting-desc-RadarReportChatRangeLeave"),
        (SETTING_DRAW_ENTER, "setting-desc-RadarReportDrawRangeEnter"),
        (SETTING_DRAW_LEAVE, "setting-desc-RadarReportDrawRangeLeave"),
        (SETTING_SIM_ENTER, "setting-desc-RadarReportSimRangeEnter"),
        (SETTING_SIM_LEAVE, "setting-desc-RadarReportSimRangeLeave"),
        (SETTING_AGE_ALERT, "setting-desc-RadarAgeAlert"),
    ] {
        settings.register_in(
            RADAR_SECTION,
            name,
            SettingValue::Bool(false),
            description_key,
        );
    }
    settings.register_in(
        RADAR_SECTION,
        SETTING_ALERT_OUTPUT,
        SettingValue::String("chat".to_owned()),
        "setting-desc-RadarAlertOutput",
    );
    settings.register_in(
        RADAR_SECTION,
        SETTING_AGE_DAYS,
        SettingValue::I32(7),
        "setting-desc-RadarAgeAlertDays",
    );
    settings.register_in(
        RADAR_SECTION,
        SETTING_LIMIT,
        SettingValue::Bool(false),
        "setting-desc-RadarLimitByRange",
    );
    settings.register_in(
        RADAR_SECTION,
        SETTING_RANGE,
        SettingValue::F32(162.0),
        "setting-desc-RadarNearMeRange",
    );
    register_table_settings(&mut settings, RADAR_SECTION, &RADAR_TABLE);
}

// --- Floater --------------------------------------------------------------

/// The radar floater's [`FloaterSpec`] — shared with the `FLOATERS`
/// registry, so the swept window is the one the viewer spawns.
#[must_use]
pub fn radar_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: RADAR_FLOATER_ID,
        title: "Radar".to_owned(),
        position: Vec2::new(320.0, 120.0),
        // Wide enough for the name beside ten columns, the Reported one last.
        default_size: Some(Vec2::new(760.0, 380.0)),
        min_size: Some(Vec2::new(480.0, 220.0)),
        dock_host: None,
        caps: FloaterCaps {
            resizable: true,
            minimizable: true,
            closable: true,
            dockable: false,
        },
    }
}

/// Startup: spawn the radar floater chrome; the content builds on first open.
fn spawn_radar_floater(mut commands: Commands, root: Res<UiRoot>) {
    let handle = spawn_floater(&mut commands, root.0, radar_floater_spec());
    commands
        .entity(handle.title_text)
        .insert(Translated::new("radar-title"));
    let builder = commands.register_system(build_radar_content);
    commands
        .entity(handle.root)
        .insert(DeferredFloaterContent { builder, handle });
}

/// First-open content build: the filter / limit row, the counts line, the
/// table, and the trailing action buttons. Ends with the [`RadarUi`] insert
/// that wakes the `Option<Res<RadarUi>>` consumers.
fn build_radar_content(
    In(handle): In<FloaterHandle>,
    mut commands: Commands,
    settings: Option<Res<ViewerSettings>>,
) {
    let initial_range = settings
        .as_deref()
        .and_then(|settings| settings.store().get_f32(SETTING_RANGE).ok())
        .unwrap_or(162.0);
    let ui = spawn_radar_content(&mut commands, handle.content, FONT_SIZE, initial_range);
    commands.insert_resource(ui);
}

/// Build the radar's content into `parent` at `font_size`: the filter / limit
/// row (the range field showing `initial_range`), the counts line, the table,
/// and the trailing action buttons. Shared by the live first-open build and the
/// gallery specimen.
fn spawn_radar_content(
    commands: &mut Commands,
    parent: Entity,
    font_size: f32,
    initial_range: f32,
) -> RadarUi {
    let content = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                min_height: Val::Px(0.0),
                ..column(Val::Px(4.0))
            },
            Name::new("radar-content"),
            ChildOf(parent),
        ))
        .id();

    // Filter box + range limit controls.
    let controls = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                ..row(Val::Px(6.0))
            },
            Name::new("radar-controls"),
            ChildOf(content),
        ))
        .id();
    let search = spawn_search_field(
        commands,
        controls,
        &SearchFieldSpec {
            tab_index: 0,
            font_size,
            min_width: 140.0,
            placeholder: "Filter by name".to_owned(),
            search_glyph: true,
            ..SearchFieldSpec::new("radar-filter")
        },
    );
    if let Some(placeholder) = search.placeholder {
        commands
            .entity(placeholder)
            .insert(Translated::new("radar-filter-placeholder"));
    }
    // The range limit: the shared widget, carrying its own caption so a click on
    // the words toggles it too, bound to the setting the projection reads.
    let limit = spawn_checkbox(
        commands,
        controls,
        &CheckboxSpec {
            element: "radar-limit",
            label: "radar-limit-range".to_owned(),
            tab_index: 0,
            font_size,
            translate_label: true,
        },
    );
    commands
        .entity(limit.checkbox)
        .insert(bound_checkbox(SettingBinding::account(SETTING_LIMIT)));
    let range_field = spawn_text_input(
        commands,
        controls,
        &TextInputSpec {
            initial: format!("{initial_range}"),
            font_size,
            width_glyphs: 6.0,
            ..TextInputSpec::new("radar-range", TextInputKind::Float)
        },
    );
    // The limit checkbox's caption, "Limit range (m)", is the field's label.
    commands.entity(range_field).insert(LabelledBy(limit.label));

    // The counts line.
    let counts_text = commands
        .spawn((
            Text::default(),
            UiFont::Sans.at(font_size),
            text_role(DIM_LABEL_COLOR),
            Node {
                flex_shrink: 0.0,
                ..default()
            },
            Pickable::IGNORE,
            Name::new("radar-counts"),
            ChildOf(content),
        ))
        .id();

    // The table over its trailing action column.
    let body = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                ..row(Val::Px(6.0))
            },
            Name::new("radar-body"),
            ChildOf(content),
        ))
        .id();
    let table_column = commands
        .spawn((
            Node {
                flex_grow: 1.0,
                min_width: Val::Px(0.0),
                min_height: Val::Px(0.0),
                ..column(Val::Px(2.0))
            },
            ChildOf(body),
        ))
        .id();
    let table = spawn_table(commands, table_column, &RADAR_TABLE, font_size);
    commands.entity(table.viewport).insert(TabIndex(1));

    // The trailing action buttons, acting on the selection.
    let actions = commands
        .spawn((
            Node {
                // A floor, not a width: the column grows to its longest label,
                // which a translation can make wider than 92 px.
                min_width: Val::Px(92.0),
                flex_shrink: 0.0,
                align_items: AlignItems::Stretch,
                ..column(Val::Px(4.0))
            },
            Name::new("radar-actions"),
            ChildOf(body),
        ))
        .id();
    spawn_radar_action_button(
        commands,
        actions,
        "radar-action-profile",
        font_size,
        RadarButtonAction::Profile,
    );
    spawn_radar_action_button(
        commands,
        actions,
        "radar-action-im",
        font_size,
        RadarButtonAction::Im,
    );

    RadarUi {
        table: table.root,
        viewport: table.viewport,
        counts_text,
        filter_field: search.field,
        range_field,
    }
}

/// What a trailing action button does with the selected agent.
#[derive(Debug, Clone, Copy)]
enum RadarButtonAction {
    /// Open the avatar's profile floater.
    Profile(AgentKey),
    /// Open a one-to-one IM conversation.
    Im(AgentKey),
}

/// Spawn one trailing action button that maps the current selection through
/// `action` on press.
///
/// These stay **single-avatar** even though the table is multi-select: a button
/// on the row strip belongs to a row, and the reference's own radar buttons act
/// on the focused one. Acting on many is the context menu's job.
fn spawn_radar_action_button(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    font_size: f32,
    action: fn(AgentKey) -> RadarButtonAction,
) {
    // The shared flat action button, as the People and Groups columns use: its
    // `.sk-action-button` class is what lets a skin dress it — this used to be
    // a hand-painted box no stylesheet could reach, and stayed a flat rectangle
    // in a skin whose buttons are bevelled.
    let spawned = ui_spawn::spawn_button(
        commands,
        parent,
        ButtonSpec::flat(UiLabel::key(label_key), "radar-action")
            .colors(ACTION_BACKGROUND, ACTION_BACKGROUND)
            .label_color(LABEL_COLOR)
            .class(ACTION_BUTTON_CLASS)
            .label_class(TEXT_CLASS)
            .font_size(font_size),
    );
    commands.entity(spawned.label).insert(Pickable::IGNORE);
    commands
        .entity(spawned.button)
        .insert(Pickable {
            should_block_lower: true,
            is_hoverable: true,
        })
        .observe(
            // Each optional so a press in a host with no radar state (the
            // gallery's specimen) is a no-op rather than a failed observer.
            move |mut press: On<PointerPress>,
                  selected: Option<Res<RadarSelection>>,
                  profiles: Option<MessageWriter<OpenAvatarProfile>>,
                  conversations: Option<MessageWriter<OpenConversation>>| {
                press.propagate(false);
                if press.button != PointerButton::Primary {
                    return;
                }
                let (Some(selected), Some(mut profiles), Some(mut conversations)) =
                    (selected, profiles, conversations)
                else {
                    return;
                };
                let Some(agent) = selected.primary() else {
                    return;
                };
                match action(agent) {
                    RadarButtonAction::Profile(agent) => {
                        profiles.write(OpenAvatarProfile { agent });
                    }
                    RadarButtonAction::Im(agent) => {
                        conversations.write(OpenConversation {
                            key: ConversationKey::Direct(agent),
                        });
                    }
                }
            },
        );
}

// --- Sweep / model systems ------------------------------------------------

/// Tick the sweep timer; on each fire, sample the merged nearby-avatar list,
/// run the pure model sweep, emit its alerts, and backfill names / profile
/// properties for tracked avatars. Runs whether or not the floater is open.
fn sweep_radar(
    time: Res<Time>,
    mut state: ResMut<RadarState>,
    mut world: RadarSweepWorld,
    ranges: Res<ChatRanges>,
    settings: Option<Res<ViewerSettings>>,
    mut out: RadarSweepOut,
    rlv: Option<Res<crate::world_api::rlv::RlvDisplayRules>>,
) {
    if !state.timer.tick(time.delta()).just_finished() {
        return;
    }
    // `@shownearby` sweeps nobody and raises nothing — not even the "left"
    // alerts an emptied sweep would otherwise read as everyone leaving.
    let blind = RadarRlv::of(rlv.as_deref()) == RadarRlv::Blind;
    let Some(own_agent) = world.identity.agent_id else {
        return;
    };
    let origin = origin_global(world.terrain.origin().or(world.identity.region_handle));
    let Some((own_east, own_north, own_up)) = world
        .avatars
        .root_entity_of(own_agent)
        .and_then(|entity| world.transforms.get(entity).ok())
        .map(|transform| global_from_bevy(origin, transform.translation()))
    else {
        return;
    };
    let own_region = crate::minimap::region_handle_at(own_east, own_north);
    let draw_distance = settings
        .as_deref()
        .and_then(|settings| settings.store().get_f32(SETTING_DRAW_DISTANCE).ok())
        .unwrap_or(128.0);
    let age_alert_days = settings.as_deref().and_then(|settings| {
        let store = settings.store();
        if store.get_bool(SETTING_AGE_ALERT).ok()? {
            u32::try_from(store.get_i32(SETTING_AGE_DAYS).ok()?).ok()
        } else {
            None
        }
    });
    state.chat_range = ranges.say;
    state.shout_range = ranges.shout;
    state.draw_distance = draw_distance;

    let mut samples: Vec<RadarSample> = Vec::new();
    for avatar in world.avatars.map_avatars() {
        if avatar.agent == own_agent {
            continue;
        }
        let Ok(transform) = world.transforms.get(avatar.anchor) else {
            continue;
        };
        let (east, north, up) = global_from_bevy(origin, transform.translation());
        let altitude_unknown = avatar
            .coarse_z
            .is_some_and(crate::minimap_math::coarse_altitude_unknown);
        let distance = if altitude_unknown {
            None
        } else {
            let de = crate::minimap::narrow(east - own_east);
            let dn = crate::minimap::narrow(north - own_north);
            let du = up - own_up;
            Some((de * de + dn * dn + du * du).sqrt())
        };
        samples.push(RadarSample {
            agent: avatar.agent,
            distance,
            region: crate::minimap::region_handle_at(east, north),
            coarse_only: avatar.coarse_z.is_some(),
            position: (!altitude_unknown).then_some((east, north, up)),
        });
    }
    let cfg = SweepConfig {
        chat_range: state.chat_range,
        draw_distance,
        own_region,
        now_seconds: time.elapsed_secs_f64(),
        age_alert_days,
    };
    if blind {
        samples.clear();
    }
    for alert in state.model.sweep(&samples, &cfg) {
        if !blind {
            out.alerts.write(RadarAlertMessage(alert));
        }
    }
    // Backfill: names for unresolved rows (batched by the avatar module) and
    // a throttled trickle of profile-properties requests (age / payment).
    let pending_names: Vec<AgentKey> = state
        .model
        .entries()
        .filter(|(agent, _entry)| world.avatars.name_record(**agent).is_none())
        .map(|(agent, _entry)| *agent)
        .collect();
    for agent in pending_names {
        world.avatars.request_name(agent);
    }
    for agent in state.model.take_property_requests(PROPERTIES_PER_SWEEP) {
        out.sl_commands
            .write(SlCommand(Command::RequestAvatarProperties(agent)));
    }
}

/// Fold `AvatarProperties` replies into the model: account age (parsed from
/// `born_on`) and payment-info status. Runs unconditionally so the age alert
/// works with the floater closed.
fn ingest_radar_properties(mut events: MessageReader<SlEvent>, mut state: ResMut<RadarState>) {
    for event in events.read() {
        let SlSessionEvent::AvatarProperties(props) = &event.0 else {
            continue;
        };
        let today = jiff::ZonedDateTime::now().date();
        let age_days = crate::radar_model::parse_born_on(&props.born_on, today);
        let payment = if props.flags & FLAG_TRANSACTED != 0 {
            PaymentInfo::Transacted
        } else if props.flags & FLAG_IDENTIFIED != 0 {
            PaymentInfo::Identified
        } else {
            PaymentInfo::None
        };
        state
            .model
            .set_properties(props.avatar_id, age_days, payment);
    }
}

/// Report sweep alerts per the notification settings: each kind has its own
/// opt-in toggle; the output preference picks a Nearby Chat line (overlay +
/// transcript, clickable name) or a `RadarAlert` toast. Any reported alert
/// also raises the radar UI sound (its own enable lives with the UI sounds).
fn report_radar_alerts(
    mut alerts: MessageReader<RadarAlertMessage>,
    state: Res<RadarState>,
    settings: Option<Res<ViewerSettings>>,
    avatars: Res<AvatarState>,
    translator: Translator,
    mut channels: RadarAlertChannels,
    rlv: Option<Res<crate::world_api::rlv::RlvDisplayRules>>,
) {
    let anonymous = RadarRlv::of(rlv.as_deref()) == RadarRlv::Anonymous;
    let Some(settings) = settings.as_deref() else {
        // No settings store (the gallery): drop the alerts unreported.
        alerts.clear();
        return;
    };
    let store = settings.store();
    let enabled = |name: &str| store.get_bool(name).unwrap_or(false);
    let toast_output = store.get_str(SETTING_ALERT_OUTPUT).unwrap_or("chat") == "toast";
    let mut reported = false;
    for RadarAlertMessage(alert) in alerts.read() {
        let setting = match alert.kind {
            RadarAlertKind::ChatEnter => SETTING_CHAT_ENTER,
            RadarAlertKind::ChatLeave => SETTING_CHAT_LEAVE,
            RadarAlertKind::DrawEnter => SETTING_DRAW_ENTER,
            RadarAlertKind::DrawLeave => SETTING_DRAW_LEAVE,
            RadarAlertKind::SimEnter => SETTING_SIM_ENTER,
            RadarAlertKind::SimLeave => SETTING_SIM_LEAVE,
            RadarAlertKind::Age => SETTING_AGE_ALERT,
        };
        // The age alert tells how old an account is, which `@shownames`
        // keeps from the user with the age column.
        if !enabled(setting) || (anonymous && alert.kind == RadarAlertKind::Age) {
            continue;
        }
        let message = alert_message(&translator, &state, alert);
        let name = avatars.label_text(alert.agent);
        let name = if anonymous {
            RlvDisplayFilter::anonym_of(&avatars, alert.agent, &name).to_owned()
        } else {
            name
        };
        if toast_output {
            channels.toasts.write(
                ShowNotification::new("RadarAlert")
                    .arg("NAME", name)
                    .arg("MESSAGE", message)
                    .with_context(alert.agent.uuid().to_string()),
            );
        } else {
            channels
                .notices
                .write(LocalChatNotice::new(format!("{name} {message}")));
            channels.transcript.write(NearbyChatNotice {
                speaker: name,
                speaker_agent: Some(alert.agent),
                body: message,
            });
        }
        reported = true;
    }
    if reported {
        channels.sounds.write(PlayUiSound(UiSound::RadarAlert));
    }
}

/// Compose one alert's localized message body (without the leading name).
fn alert_message(translator: &Translator, state: &RadarState, alert: &RadarAlert) -> String {
    let with_distance = |key: &str, unknown_key: &str| match alert.distance {
        Some(distance) => translator.format(
            key,
            &TransArgs::new().text("distance", &format!("{distance:.2}")),
        ),
        None => translator.get(unknown_key),
    };
    match alert.kind {
        RadarAlertKind::ChatEnter => {
            with_distance("radar-alert-chat-enter", "radar-alert-chat-enter-unknown")
        }
        RadarAlertKind::ChatLeave => translator.get("radar-alert-chat-leave"),
        RadarAlertKind::DrawEnter => {
            with_distance("radar-alert-draw-enter", "radar-alert-draw-enter-unknown")
        }
        RadarAlertKind::DrawLeave => translator.get("radar-alert-draw-leave"),
        RadarAlertKind::SimEnter => {
            with_distance("radar-alert-sim-enter", "radar-alert-sim-enter-unknown")
        }
        RadarAlertKind::SimLeave => translator.get("radar-alert-sim-leave"),
        RadarAlertKind::Age => {
            let days = state
                .model
                .entry(alert.agent)
                .and_then(|entry| entry.age_days)
                .unwrap_or(0);
            translator.format(
                "radar-alert-age",
                &TransArgs::new().int("days", i64::from(days)),
            )
        }
    }
}

// --- View systems (floater open) ------------------------------------------

/// Mirror the filter field's live text into [`RadarState::filter`].
fn mirror_radar_filter(
    ui: Option<Res<RadarUi>>,
    fields: Query<&EditableText>,
    mut state: ResMut<RadarState>,
) {
    let Some(ui) = ui else {
        return;
    };
    let Ok(field) = fields.get(ui.filter_field) else {
        return;
    };
    let term = field.value().to_string();
    if state.filter != term {
        state.filter = term;
    }
}

/// Write a committed range-field value through to the [`SETTING_RANGE`]
/// setting (per avatar), so the limit persists like the reference's
/// `NearMeRange`.
fn apply_radar_range_field(
    ui: Option<Res<RadarUi>>,
    fields: Query<&EditableText>,
    settings: Option<ResMut<ViewerSettings>>,
) {
    let (Some(ui), Some(mut settings)) = (ui, settings) else {
        return;
    };
    let Ok(field) = fields.get(ui.range_field) else {
        return;
    };
    let Some(crate::ui_text_input::TextInputValue::Float(value)) =
        TextInputKind::Float.parse(field.value().to_string().trim())
    else {
        return;
    };
    let value = crate::minimap::narrow(value).max(0.0);
    let current = settings.store().get_f32(SETTING_RANGE).unwrap_or(162.0);
    if (current - value).abs() > f32::EPSILON {
        settings.set_account(SETTING_RANGE, SettingValue::F32(value));
        settings.save_async();
    }
}

/// Rebuild the view projection when the model revision, the table sort, the
/// filter, or the range limit moved: project every tracked avatar plus its
/// live statuses into display rows, filter, sort by the widget's key stack,
/// and keep the counts line and the virtual list's item count in step.
fn rebuild_radar_view(
    mut radar: RadarViewState,
    ui: Option<Res<RadarUi>>,
    settings: Option<Res<ViewerSettings>>,
    facts: RadarRowFacts,
    time: Res<Time>,
    translator: Translator,
    mut widgets: RadarWidgets,
) {
    let Some(ui) = ui else {
        return;
    };
    let (sort_revision, sort_keys) = widgets
        .tables
        .get(ui.table)
        .map(TableState::sort_stamp)
        .unwrap_or_default();
    let limit = settings.as_deref().and_then(|settings| {
        let store = settings.store();
        if store.get_bool(SETTING_LIMIT).ok()? {
            store.get_f32(SETTING_RANGE).ok()
        } else {
            None
        }
    });
    if radar.view.built_revision == radar.state.model.revision()
        && radar.view.built_sort_revision == sort_revision
        && radar.view.built_filter == radar.state.filter
        && radar.view.built_limit == limit
        && radar.view.built_complexity_revision == facts.complexity.revision()
        && radar.view.built_reported_revision == facts.reported.revision()
        && radar.view.built_rlv == Some(RadarRlv::of(facts.rlv.as_deref()))
    {
        return;
    }
    let rlv = RadarRlv::of(facts.rlv.as_deref());
    radar.view.built_rlv = Some(rlv);
    radar.view.built_revision = radar.state.model.revision();
    radar.view.built_sort_revision = sort_revision;
    radar.view.built_filter.clone_from(&radar.state.filter);
    radar.view.built_limit = limit;
    radar.view.built_complexity_revision = facts.complexity.revision();
    radar.view.built_reported_revision = facts.reported.revision();

    let own_region = facts.identity.region_handle;
    let now = time.elapsed_secs_f64();
    let mut rows: Vec<RadarRow> = radar
        .state
        .model
        .entries()
        .filter(|_| rlv != RadarRlv::Blind)
        .map(|(agent, entry)| {
            let record = facts.avatars.name_record(*agent);
            let username = record
                .and_then(|record| record.username.clone())
                .unwrap_or_default();
            let anonymous = rlv == RadarRlv::Anonymous;
            RadarRow {
                agent: *agent,
                name: if anonymous {
                    RlvDisplayFilter::anonym_of(
                        &facts.avatars,
                        *agent,
                        &facts.avatars.label_text(*agent),
                    )
                    .to_owned()
                } else {
                    facts.avatars.label_text(*agent)
                },
                username: if anonymous { String::new() } else { username },
                title: if anonymous {
                    String::new()
                } else {
                    facts
                        .avatars
                        .title_of(*agent)
                        .unwrap_or_default()
                        .to_owned()
                },
                payment: entry.payment,
                age_days: entry.age_days.filter(|_| !anonymous),
                seen_seconds: elapsed_seconds(now, entry.first_seen),
                distance: entry.last_distance,
                coarse_only: entry.coarse_only,
                in_own_region: own_region.is_some() && entry.last_region == own_region,
                typing: facts.statuses.is_typing(*agent),
                sitting: facts.avatars.is_seated(*agent),
                away: AWAY_ANIM.is_some_and(|away| facts.playback.is_playing(*agent, away)),
                friend: !anonymous
                    && facts
                        .friends
                        .as_deref()
                        .is_some_and(|friends| friends.is_friend(*agent)),
                muted: facts.mutes.is_muted(agent.uuid()),
                complexity: facts.complexity.complexity(*agent).map(|cost| cost.score),
                reported_complexity: facts.reported.reported(*agent),
                jellied: facts.complexity.jelly_reason_for(*agent).is_some(),
            }
        })
        .collect();
    radar.view.counts = counts(&rows, radar.state.chat_range);
    rows.retain(|row| matches_filter(row, &radar.state.filter) && within_limit(row, limit));
    // The radar model names its own columns, so the table's tokens are mapped
    // back onto them (a column the model does not sort by simply drops out).
    let keys: Vec<(SortColumn, bool)> = sort_keys
        .iter()
        .filter_map(|(token, ascending)| {
            SortColumn::from_token(token).map(|column| (column, *ascending))
        })
        .collect();
    sort_rows(&mut rows, &keys);
    radar.view.rows = rows;

    // Re-key the selection onto the order that just replaced the one it was
    // clicked in.
    if let Ok(mut table) = widgets.tables.get_mut(ui.table) {
        let (indices, anchor) = radar.selection.reproject(&radar.view);
        table.set_selection(indices, anchor);
        // The re-projection is not a selection *event* — it is the same people
        // at new indices — so the mirror must not read it back as one.
        radar.selection.read_revision = table.selection_revision();
    }

    if let Ok(mut list) = widgets.lists.get_mut(ui.viewport) {
        list.item_count = radar.view.rows.len();
    }
    // `@shownearby` puts the reason where the counts were (the list's comment
    // text, `blocked_nearby`).
    let label = if rlv == RadarRlv::Blind {
        translator.get("rlv-blocked-nearby")
    } else {
        radar_counts_label(&translator, radar.view.counts)
    };
    if let Ok(mut text) = widgets.texts.get_mut(ui.counts_text)
        && text.0 != label
    {
        text.0 = label;
    }
}

/// The counts line: `radar-counts` formatted with the `(total, in region, in
/// chat range)` counts.
fn radar_counts_label(
    translator: &Translator,
    (total, in_region, in_chat): (usize, usize, usize),
) -> String {
    translator.format(
        "radar-counts",
        &TransArgs::new()
            .int("total", i64::try_from(total).unwrap_or(i64::MAX))
            .int("region", i64::try_from(in_region).unwrap_or(i64::MAX))
            .int("chat", i64::try_from(in_chat).unwrap_or(i64::MAX)),
    )
}

/// Build the widget cells of each freshly-pooled radar row and attach the
/// press observer.
fn populate_radar_rows(
    mut commands: Commands,
    ui: Option<Res<RadarUi>>,
    new_rows: Query<(Entity, &ChildOf), Added<VirtualRow>>,
) {
    let Some(ui) = ui else {
        return;
    };
    for (row_entity, child_of) in &new_rows {
        if child_of.parent() != ui.viewport {
            continue;
        }
        let cells = spawn_table_row(&mut commands, row_entity, ui.table, &RADAR_TABLE);
        // The region column holds no text: it is the skin's `glyph::POSITION`
        // mark, filled under `glyph::PRECISE`. `bind_radar_rows` says which.
        if let Some(cell) = cells.cell(COL_REGION) {
            commands.entity(cell).insert(PseudoElementsSupport);
        }
        commands
            .entity(row_entity)
            .insert(BoundRadar(None))
            .observe(on_radar_row_press);
    }
}

/// The name cell's composition: `Display Name (username)` when the username
/// is known and adds anything.
fn name_cell_text(row: &RadarRow) -> String {
    if row.username.is_empty() || row.username == row.name {
        row.name.clone()
    } else {
        format!("{} ({})", row.name, row.username)
    }
}

/// The status cell's glyphs: `T` typing, `S` sitting, `A` away (the
/// reference's letter-box icons).
fn status_cell_text(row: &RadarRow) -> String {
    let mut glyphs: Vec<&str> = Vec::new();
    if row.typing {
        glyphs.push("T");
    }
    if row.sitting {
        glyphs.push("S");
    }
    if row.away {
        glyphs.push("A");
    }
    glyphs.join(" ")
}

/// Bind each pooled radar row to the [`RadarRow`] it now presents: the cell
/// texts, the per-cell colours and the name / range styles ([`RowStyles`]).
///
/// The selection **highlight** is not here: the table is a
/// [`TableSelectionMode::Multi`] one now, so the widget paints its own selected
/// rows and the radar would only be fighting it.
fn bind_radar_rows(
    view: Res<RadarView>,
    state: Res<RadarState>,
    ui: Option<Res<RadarUi>>,
    mut rows: Query<(Ref<VirtualRow>, &ChildOf, &TableRowCells, &mut BoundRadar)>,
    mut texts: Query<(&mut Text, &mut TextColor, Option<&mut ClassList>)>,
    mut fonts: Query<&mut TextFont>,
    mut commands: Commands,
) {
    let Some(ui) = ui else {
        return;
    };
    let refresh_all = view.is_changed();
    for (row, child_of, cells, mut bound) in &mut rows {
        if child_of.parent() != ui.viewport {
            continue;
        }
        if !refresh_all && !row.is_changed() {
            continue;
        }
        let data = row.index.and_then(|index| view.rows.get(index));
        bound.0 = data.map(|data| data.agent);
        let Some(data) = data else {
            for column in 0..RADAR_TABLE.columns.len() {
                if let Some(cell) = cells.cell(column) {
                    set_table_cell(&mut texts, cell, "", LABEL_COLOR);
                }
            }
            set_position_mark(&mut texts, &mut commands, cells, None);
            set_range_classes(&mut texts, cells, None);
            set_row_styles(&mut fonts, cells, RowStyles::PLAIN);
            continue;
        };
        let cell_values = radar_row_values(data, &state);
        for (column, value, color) in cell_values {
            if let Some(cell) = cells.cell(column) {
                set_table_cell(&mut texts, cell, &value, color);
            }
        }
        set_position_mark(&mut texts, &mut commands, cells, Some(!data.coarse_only));
        let band = range_band(data.distance, state.chat_range, state.shout_range);
        set_range_classes(&mut texts, cells, Some(band));
        set_row_styles(&mut fonts, cells, RowStyles::of(data));
    }
}

/// The `(column, value, colour)` cells of one radar row: the name in the list's
/// text colour (its friend / muted look is a style, [`RowStyles`]), the region
/// dot's role colour, the status glyphs, and the range in its band — the projection [`bind_radar_rows`] paints a pooled row
/// with, and the specimen its sample rows.
fn radar_row_values(data: &RadarRow, state: &RadarState) -> [(usize, String, Color); 10] {
    // The skinless fallback of each band; a skin paints the band's class
    // (`range_classes`) over it.
    let range_color = match range_band(data.distance, state.chat_range, state.shout_range) {
        RangeBand::Chat => RANGE_CHAT_COLOR,
        RangeBand::Shout => RANGE_SHOUT_COLOR,
        RangeBand::Beyond => LABEL_COLOR,
        RangeBand::Unknown => DIM_LABEL_COLOR,
    };
    let region_color = if data.in_own_region {
        LABEL_COLOR
    } else {
        DIM_LABEL_COLOR
    };
    // A jellied avatar's cost is the one the viewer refused to pay, so it is
    // dimmed rather than shown as an ordinary measurement.
    // The **muted role**, not the muted-avatar colour: a refused cost is a
    // measurement the viewer declined to make, which has nothing to do with
    // whether its avatar is muted. The two shared a constant.
    let complexity_color = if data.jellied {
        DIM_LABEL_COLOR
    } else {
        LABEL_COLOR
    };
    [
        (COL_NAME, name_cell_text(data), LABEL_COLOR),
        (COL_REGION, String::new(), region_color),
        (COL_STATUS, status_cell_text(data), DIM_LABEL_COLOR),
        (COL_TITLE, data.title.clone(), LABEL_COLOR),
        (
            COL_PAYMENT,
            data.payment.cell_text().to_owned(),
            LABEL_COLOR,
        ),
        (
            COL_AGE,
            data.age_days.map(|age| age.to_string()).unwrap_or_default(),
            LABEL_COLOR,
        ),
        (COL_SEEN, format_seen(data.seen_seconds), DIM_LABEL_COLOR),
        (
            COL_RANGE,
            format_range(data.distance, state.draw_distance),
            range_color,
        ),
        (
            COL_COMPLEXITY,
            data.complexity
                .map(|score| score.to_string())
                .unwrap_or_default(),
            complexity_color,
        ),
        (
            COL_REPORTED,
            data.reported_complexity
                .map(|weight| weight.to_string())
                .unwrap_or_default(),
            LABEL_COLOR,
        ),
    ]
}

/// Put a row's region cell in its [`glyph::POSITION`] state: `Some(precise)`
/// for a bound row, `None` (no mark at all) for an empty one. The cell is
/// always a glyph host, so the mark takes the cell's role colour.
fn set_position_mark(
    texts: &mut Query<(&mut Text, &mut TextColor, Option<&mut ClassList>)>,
    commands: &mut Commands,
    cells: &TableRowCells,
    precise: Option<bool>,
) {
    let Some(cell) = cells.cell(COL_REGION) else {
        return;
    };
    if let Ok((_, _, Some(mut classes))) = texts.get_mut(cell) {
        position_mark_classes(&mut classes, precise);
    }
    match precise {
        Some(precise) => {
            commands
                .entity(cell)
                .insert(position_mark_semantic(precise));
        }
        None => {
            commands.entity(cell).remove::<Semantic>();
        }
    }
}

/// What the region cell's mark says in words: a glyph drawn by the skin names
/// nothing, so a screen reader (and a test) learns "exact" or "approximate"
/// from this.
fn position_mark_semantic(precise: bool) -> Semantic {
    Semantic::new(Role::Image).name_key(if precise {
        "radar-position-exact"
    } else {
        "radar-position-approximate"
    })
}

/// The region cell's classes: always a glyph host, with the
/// [`glyph::POSITION`] slot while a row is bound and [`glyph::PRECISE`] while
/// its avatar is fully streamed.
fn position_mark_classes(classes: &mut Mut<'_, ClassList>, precise: Option<bool>) {
    set_state_class(classes, glyph::GLYPH_CLASS, true);
    set_state_class(classes, glyph::POSITION, precise.is_some());
    set_state_class(classes, glyph::PRECISE, precise == Some(true));
}

// --- Gallery specimen -----------------------------------------------------

/// The radar floater's gallery / `ui_test` specimen, also the `radar` gallery
/// element: the live content, built by the same `spawn_radar_content` at the
/// cell's font size, with the table filled from sample avatars through the live
/// projection — the counts ([`counts`]), the table's default sort
/// ([`sort_rows`]), the cell mapping (`radar_row_values`) and the region mark
/// (`position_mark_classes`) — and the first row selected through the
/// table's own selection, which the widget paints.
///
/// The name tints are the name-tag palette's own fallbacks (a specimen host has
/// no settings store), which is what a fresh viewer draws too; the ranges are
/// banded against the model's default chat / shout ranges. The rows carry no
/// press observer — what it would write lives in resources a specimen host has
/// none of.
pub fn spawn_radar_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: crate::ui_element::ElementCx,
) -> Entity {
    let ui = spawn_radar_content(commands, parent, cx.font_size, 162.0);
    let state = RadarState::default();
    let mut rows = specimen_rows(cx);
    let (total, in_region, in_chat) = counts(&rows, state.chat_range);
    let keys: Vec<(SortColumn, bool)> = RADAR_TABLE
        .default_sort
        .iter()
        .filter_map(|key| {
            RADAR_TABLE
                .columns
                .get(key.column)
                .and_then(|column| SortColumn::from_token(column.token))
                .map(|column| (column, key.ascending))
        })
        .collect();
    sort_rows(&mut rows, &keys);
    let values: Vec<Vec<(String, Color)>> = rows
        .iter()
        .map(|data| {
            let mut cells = vec![(String::new(), LABEL_COLOR); RADAR_TABLE.columns.len()];
            for (column, value, color) in radar_row_values(data, &state) {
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
    let bound = spawn_specimen_table_rows(commands, table, &RADAR_TABLE, &values);
    for (data, (row, cells)) in rows.iter().zip(&bound) {
        if let Some(cell) = cells.cell(COL_REGION) {
            let precise = Some(!data.coarse_only);
            commands
                .entity(cell)
                .insert((
                    PseudoElementsSupport,
                    position_mark_semantic(!data.coarse_only),
                ))
                .entry::<ClassList>()
                .and_modify(move |mut classes| position_mark_classes(&mut classes, precise));
        }
        if let Some(cell) = cells.cell(COL_RANGE) {
            let band = range_band(data.distance, state.chat_range, state.shout_range);
            commands
                .entity(cell)
                .entry::<ClassList>()
                .and_modify(move |mut classes| range_classes(&mut classes, Some(band)));
        }
        let styles = RowStyles::of(data);
        for (column, weight, slant) in [
            (COL_NAME, styles.name.0, styles.name.1),
            (COL_RANGE, styles.range, FontStyle::Normal),
        ] {
            if let Some(cell) = cells.cell(column) {
                commands
                    .entity(cell)
                    .entry::<TextFont>()
                    .and_modify(move |mut font| set_font_style(&mut font, weight, slant));
            }
        }
        commands.entity(*row).insert(BoundRadar(Some(data.agent)));
    }
    commands
        .entity(ui.table)
        .entry::<TableState>()
        .and_modify(|mut table| table.set_selection(vec![0], Some(0)));
    // The live counts line is `radar-counts` formatted with the three counts,
    // which takes the translator — so it is formatted in a queued step.
    let counts_text = ui.counts_text;
    commands.queue(move |world: &mut World| {
        if let Err(error) = world.run_system_cached_with(
            write_radar_specimen_counts,
            (counts_text, (total, in_region, in_chat), cx),
        ) {
            warn!("radar specimen: the counts line was not written: {error}");
        }
    });
    parent
}

/// The specimen's counts line: [`radar_counts_label`], as the live rebuild
/// writes it, then the cell's text transform.
fn write_radar_specimen_counts(
    In((entity, counts, cx)): In<(Entity, (usize, usize, usize), crate::ui_element::ElementCx)>,
    translator: Translator,
    mut texts: Query<&mut Text>,
) {
    if let Ok(mut text) = texts.get_mut(entity) {
        text.0 = cx.text(&radar_counts_label(&translator, counts));
    }
}

/// A fixed sample of nearby avatars spanning the range bands and the row
/// states: a typing, seated friend in chat range, an away resident in shout
/// range, and a muted, coarse-only one out in another region beyond draw
/// distance — no real residents' names.
fn specimen_rows(cx: crate::ui_element::ElementCx) -> Vec<RadarRow> {
    let row = |id: u128, name: &str, username: &str, distance: Option<f32>| RadarRow {
        agent: AgentKey::from(sl_client_bevy::Uuid::from_u128(id)),
        name: cx.text(name),
        username: username.to_owned(),
        title: String::new(),
        payment: PaymentInfo::None,
        age_days: None,
        seen_seconds: 0,
        distance,
        coarse_only: false,
        in_own_region: true,
        typing: false,
        sitting: false,
        away: false,
        friend: false,
        muted: false,
        complexity: None,
        reported_complexity: None,
        jellied: false,
    };
    vec![
        RadarRow {
            title: cx.text("Sample Group Member"),
            payment: PaymentInfo::Transacted,
            age_days: Some(2_150),
            seen_seconds: 754,
            typing: true,
            sitting: true,
            friend: true,
            complexity: Some(48_200),
            reported_complexity: None,
            ..row(
                0x5a11_e000_0000_4000_8000_0000_0000_0011,
                "Nearby Resident",
                "nearby.resident",
                Some(8.51),
            )
        },
        RadarRow {
            payment: PaymentInfo::Identified,
            age_days: Some(412),
            seen_seconds: 95,
            away: true,
            complexity: Some(131_900),
            reported_complexity: None,
            jellied: true,
            ..row(
                0x5a11_e000_0000_4000_8000_0000_0000_0012,
                "Passer-by Resident",
                "",
                Some(54.2),
            )
        },
        RadarRow {
            age_days: Some(3),
            seen_seconds: 12,
            coarse_only: true,
            in_own_region: false,
            muted: true,
            ..row(
                0x5a11_e000_0000_4000_8000_0000_0000_0013,
                "Faraway Resident",
                "",
                None,
            )
        },
    ]
}

/// A press on a pooled radar row.
///
/// The **selection** itself is the table widget's: `spawn_table_row` already
/// attached its Ctrl / Shift click handler, and this row observer only adds what
/// the widget has no business knowing — the focus move, the double-press that
/// opens a profile, and the right-click that opens the menu.
///
/// A secondary press is where the two halves meet. The widget ignores it (a
/// right-click is not a selection gesture), so the radar applies the reference's
/// rule itself: right-clicking **inside** the selection keeps it and acts on all
/// of it, right-clicking **outside** makes that row the selection first. Which
/// menu then opens is a matter of how many rows are in it.
fn on_radar_row_press(
    mut press: On<PointerPress>,
    rows: Query<&BoundRadar>,
    ui: Res<RadarUi>,
    facts: RadarMenuFacts,
    mut names: RadarNames,
    mut click: RadarClick,
    mut out: RadarMenuOut,
) {
    let Ok(BoundRadar(Some(agent))) = rows.get(press.entity).copied() else {
        return;
    };
    press.propagate(false);
    click.focus.set(ui.viewport, FocusCause::Navigated);
    let anonymous = RadarRlv::of(facts.rlv.as_deref()) != RadarRlv::Open;
    match press.button {
        PointerButton::Primary | PointerButton::Secondary if anonymous => {}
        PointerButton::Primary => {
            let now = click.time.elapsed_secs();
            if click.clicks.agent == Some(agent)
                && click.double_click.holds(f64::from(now - click.clicks.time))
            {
                out.profiles.write(OpenAvatarProfile { agent });
                click.clicks.agent = None;
            } else {
                click.clicks.agent = Some(agent);
                click.clicks.time = now;
            }
        }
        PointerButton::Secondary => {
            if !click.selection.agents.contains(&agent) {
                click.selection.agents = vec![agent];
                click.selection.anchor = Some(agent);
                if let Some(index) = facts.view.index_of(agent)
                    && let Ok(mut table) = click.tables.get_mut(ui.table)
                {
                    table.set_selection(vec![index], Some(index));
                    click.selection.read_revision = table.selection_revision();
                }
            }
            let agents = click.selection.agents.clone();
            let (labels, pending) = if agents.len() > 1 {
                names.labels(&agents)
            } else {
                (Vec::new(), false)
            };
            out.labels.write(SetMenuDynamicLabels {
                slot: SLOT_PROFILES,
                labels,
            });
            let mut conditions = radar_menu_conditions(&agents, &facts);
            conditions.extend(facts.moderation.conditions(&names.avatars, &agents));
            let menu = if agents.len() > 1 {
                &RADAR_MULTI_MENU
            } else {
                &RADAR_MENU
            };
            *click.target = RadarMenuTarget {
                agents,
                names_pending: pending,
            };
            out.menus.write(OpenContextMenu {
                menu,
                at: press.pointer.position,
                element: RADAR_ELEMENT,
                conditions,
            });
        }
        _other => {}
    }
}

/// The conditions that hold for a radar menu about `agents`.
///
/// With one selected row these read as the reference's per-avatar `on_enable` /
/// `on_visible` do. With several they are the **any** of them: *Block* is offered
/// while anyone in the selection is unmuted (it blocks those), *Unblock* while
/// anyone is muted — the alternative, hiding an entry unless the whole selection
/// agrees, makes a mixed selection a menu with nothing in it.
fn radar_menu_conditions(agents: &[AgentKey], facts: &RadarMenuFacts) -> Vec<&'static str> {
    let is_friend = |agent: &AgentKey| {
        facts
            .friends
            .as_deref()
            .is_some_and(|friends| friends.is_friend(*agent))
    };
    let is_muted = |agent: &AgentKey| facts.mutes.is_muted(agent.uuid());
    let mut conditions: Vec<&'static str> = Vec::new();
    if agents
        .iter()
        .any(|agent| facts.tracking.target == Some(TrackTarget::Avatar(*agent)))
    {
        conditions.push(COND_TRACKING);
    }
    if agents.iter().any(|agent| {
        facts
            .state
            .model
            .entry(*agent)
            .is_some_and(|entry| entry.position.is_some())
    }) {
        conditions.push(COND_POSITION);
    }
    // An avatar known only coarsely has no body to turn towards.
    if agents.iter().any(|agent| {
        facts.state.model.entry(*agent).is_some_and(|entry| {
            !entry.coarse_only
                && entry
                    .last_distance
                    .is_some_and(|distance| distance <= MAX_FACE_DISTANCE)
        })
    }) {
        conditions.push(COND_FACEABLE);
    }
    if agents.iter().any(is_muted) {
        conditions.push(COND_MUTED);
    }
    if agents.iter().any(|agent| !is_muted(agent)) {
        conditions.push(COND_NOT_MUTED);
    }
    if agents.iter().any(|agent| !is_friend(agent)) {
        conditions.push(COND_NOT_FRIEND);
    }
    if agents.iter().any(is_friend) {
        conditions.push(COND_FRIEND);
    }
    conditions
}

/// Mirror the table widget's click-driven selection into the radar's
/// agent-keyed one.
///
/// The widget owns the algebra (plain / Ctrl / Shift) and expresses its answer
/// in data indices; those indices mean something only against the row order they
/// were clicked in, which the next sweep replaces. Reading them through here —
/// before the actions and before the rebuild — is what makes the selection a set
/// of *people* rather than a set of table positions.
fn mirror_radar_selection(
    view: Res<RadarView>,
    ui: Option<Res<RadarUi>>,
    mut selection: ResMut<RadarSelection>,
    tables: Query<&TableState>,
) {
    let Some(ui) = ui else {
        return;
    };
    let Ok(table) = tables.get(ui.table) else {
        return;
    };
    if table.selection_revision() == selection.read_revision {
        return;
    }
    selection.read_revision = table.selection_revision();
    selection.agents = table
        .selected()
        .iter()
        .filter_map(|index| view.rows.get(*index))
        .map(|row| row.agent)
        .collect();
    selection.anchor = table
        .anchor()
        .and_then(|index| view.rows.get(index))
        .map(|row| row.agent);
}

/// Re-label the open **View Profiles** lines as the names land — the same
/// asynchronous half the minimap's multi-avatar menu has, since a selection of
/// ten strangers is exactly where the name cache is still catching up.
fn refresh_radar_menu_names(
    mut target: ResMut<RadarMenuTarget>,
    mut avatars: ResMut<AvatarState>,
    translator: Translator,
    mut labels: MessageWriter<SetMenuDynamicLabels>,
) {
    if !target.names_pending {
        return;
    }
    let agents = target.agents.clone();
    let (names, pending) = crate::minimap::menu_agent_labels(&agents, &mut avatars, &translator);
    target.names_pending = pending;
    labels.write(SetMenuDynamicLabels {
        slot: SLOT_PROFILES,
        labels: names,
    });
}

/// A pick of one **View Profiles** line: open that avatar's profile.
///
/// The line carries only its index; who it means is the snapshot the right-click
/// kept ([`RadarMenuTarget::agents`]).
fn handle_radar_profile_picks(
    mut picks: MessageReader<MenuDynamicPick>,
    target: Res<RadarMenuTarget>,
    mut profiles: MessageWriter<OpenAvatarProfile>,
) {
    for pick in picks.read() {
        if pick.element != RADAR_ELEMENT || pick.slot != SLOT_PROFILES {
            continue;
        }
        if let Some(agent) = target.agents.get(pick.index) {
            profiles.write(OpenAvatarProfile { agent: *agent });
        }
    }
}

/// Dispatch the radar context menu's picks onto the shared avatar-action
/// channels (profile, IM, tracking, teleports, friendship, contact sets, marks,
/// mutes, derender, render exceptions).
///
/// **One dispatch for both menu shapes.** The target is the whole selection the
/// right-click snapshotted, so the reference's two menus are two *declarations*
/// over one set of arms: an arm that acts per avatar loops, an arm the protocol
/// already takes a list for (a teleport offer) sends one message, and the arms
/// that only make sense pointed at one row read the first — those entries only
/// appear in the single-row menu, which is what makes that safe.
fn handle_radar_actions(
    mut actions: MessageReader<UiAction>,
    target: Res<RadarMenuTarget>,
    model: RadarActionModel,
    (mut tracking, mut marks): (ResMut<MapTracking>, ResMut<MinimapMarks>),
    mut out: RadarActionOut,
    mut rlv: RlvRefusals,
    display: Option<Res<crate::world_api::rlv::RlvDisplayRules>>,
) {
    // A row the user cannot name is one they cannot act on either: the
    // reference disables the action buttons and the menu under `@shownames`.
    let anonymous = RadarRlv::of(display.as_deref()) != RadarRlv::Open;
    for action in actions.read() {
        if action.element != RADAR_ELEMENT || anonymous {
            continue;
        }
        let agents = target.agents.as_slice();
        if agents.is_empty() {
            continue;
        }
        if let Some(moderation) = action_named(action.action) {
            // One request for the selection: `crate::moderation` drops whom
            // the agent has no right over and asks once for the rest.
            out.moderations.write(RequestModeration {
                action: moderation,
                targets: agents.to_vec(),
            });
            continue;
        }
        // The row a single-avatar entry means: those entries are declared only
        // in the one-row menu, so the first of the selection *is* the row.
        let first = agents.first().copied();
        let name_of = |agent: AgentKey| {
            model
                .avatars
                .name_of(agent)
                .map(ToOwned::to_owned)
                .unwrap_or_default()
        };
        match action.action {
            "profile" => {
                if let Some(agent) = first {
                    out.profiles.write(OpenAvatarProfile { agent });
                }
            }
            "im" => {
                // One row is a one-to-one IM, several are one ad-hoc
                // conference — the count branch the reference's `Avatar.IM`
                // makes, and which the shared verb makes for us.
                out.conferences
                    .write(StartConference::with(agents.to_vec()));
            }
            "start-tracking" => {
                if let Some(agent) = first {
                    tracking.target = Some(TrackTarget::Avatar(agent));
                }
            }
            "stop-tracking" => {
                tracking.target = None;
            }
            "face-towards" => {
                if let Some(agent) = first {
                    out.turns.write(AlignAvatar::Face(agent));
                }
            }
            "teleport-to" => {
                let Some((east, north, up)) = first
                    .and_then(|agent| model.state.model.entry(agent))
                    .and_then(|entry| entry.position)
                else {
                    continue;
                };
                let global = GlobalCoordinates::new(east, north, f64::from(up));
                let Some((grid, local)) = global.split() else {
                    continue;
                };
                let region_handle = sl_client_bevy::RegionHandle::from_grid(grid.x(), grid.y());
                if !rlv.check_teleport_to(region_handle, &local) {
                    continue;
                }
                out.sl_commands.write(SlCommand(Command::Teleport {
                    region_handle,
                    position: local,
                    look_at: Vector {
                        x: 1.0,
                        y: 0.0,
                        z: 0.0,
                    },
                }));
            }
            "offer-teleport" => {
                // One offer naming everyone — the message already carries a list.
                out.sl_commands.write(SlCommand(Command::OfferTeleport {
                    targets: agents.to_vec(),
                    message: String::new(),
                }));
            }
            "add-friend" => {
                // One prompt naming the whole selection, the way the teleport
                // offer above is one message naming it: `crate::add_friend`
                // asks for the accompanying message, drops the rows that are
                // already friends, and confirms what it sent.
                out.friendships
                    .write(RequestFriendship::many(agents.to_vec()));
            }
            "remove-friend" => {
                for agent in agents.iter().filter(|agent| {
                    model
                        .friends
                        .as_deref()
                        .is_some_and(|friends| friends.is_friend(**agent))
                }) {
                    out.sl_commands
                        .write(SlCommand(Command::TerminateFriendship(FriendKey::from(
                            agent.uuid(),
                        ))));
                }
            }
            "add-to-set" => {
                // The floater asks for the one set and files the lot under it —
                // one resident or ten, the same request.
                out.contact_sets.write(OpenAddToContactSet::many(
                    agents
                        .iter()
                        .map(|agent| (*agent, name_of(*agent)))
                        .collect(),
                ));
            }
            "mark-clear" => {
                marks.clear(agents);
            }
            "mark-clear-all" => {
                marks.clear_all();
            }
            "block" => {
                for agent in agents
                    .iter()
                    .filter(|agent| !model.mutes.is_muted(agent.uuid()))
                {
                    out.blocks.write(RequestBlock::new(
                        agent.uuid(),
                        name_of(*agent),
                        MuteType::Agent,
                    ));
                }
            }
            "unblock" => {
                for agent in agents
                    .iter()
                    .filter(|agent| model.mutes.is_muted(agent.uuid()))
                {
                    out.unblocks
                        .write(RequestUnblock::new(agent.uuid(), name_of(*agent)));
                }
            }
            action @ ("derender" | "derender-blacklist") => {
                for agent in agents {
                    out.derenders.write(RequestDerender::new(
                        agent.uuid(),
                        name_of(*agent),
                        DerenderKind::Resident,
                        action == "derender-blacklist",
                    ));
                }
            }
            action @ ("render-normally" | "render-never" | "render-fully") => {
                let setting = match action {
                    "render-never" => RenderOverride::Never,
                    "render-fully" => RenderOverride::AlwaysFull,
                    _normally => RenderOverride::Normal,
                };
                for agent in agents {
                    out.exceptions.write(RequestRenderException {
                        agent: *agent,
                        name: name_of(*agent),
                        setting,
                    });
                }
            }
            other => {
                // The five mark colours, one action name each — the same table
                // the minimap's Mark submenu dispatches from.
                if let Some((_action, color)) =
                    MARK_COLORS.iter().find(|(name, _color)| *name == other)
                {
                    marks.mark(agents, *color);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AgentKey, AlignAvatar, AvatarState, MARK_COLORS, MapTracking, MenuCommand, MenuDef,
        MenuDynamicPick, MenuItemDef, MinimapMarks, MuteModel, OpenAddToContactSet,
        OpenAvatarProfile, OpenConversation, PaymentInfo, RADAR_ELEMENT, RADAR_MENU,
        RADAR_MULTI_MENU, RadarMenuTarget, RadarRow, RadarSelection, RadarState, RadarView,
        RequestBlock, RequestDerender, RequestFriendship, RequestRenderException, RequestUnblock,
        SLOT_PROFILES, StartConference, UiAction, handle_radar_actions, handle_radar_profile_picks,
    };
    use bevy::prelude::*;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{Command, SlCommand, Uuid};

    /// An agent id that is only ever compared, never resolved.
    fn agent(id: u128) -> AgentKey {
        AgentKey::from(Uuid::from_u128(id))
    }

    /// A row carrying nothing but its identity — enough for the ordering and
    /// selection rules, which never look at the cells.
    fn row(id: u128) -> RadarRow {
        RadarRow {
            agent: agent(id),
            name: String::new(),
            username: String::new(),
            title: String::new(),
            payment: PaymentInfo::default(),
            age_days: None,
            seen_seconds: 0,
            distance: None,
            coarse_only: false,
            in_own_region: true,
            typing: false,
            sitting: false,
            away: false,
            friend: false,
            muted: false,
            complexity: None,
            reported_complexity: None,
            jellied: false,
        }
    }

    /// A view over the given agents, in that order.
    fn view_of(ids: &[u128]) -> RadarView {
        RadarView {
            rows: ids.iter().copied().map(row).collect(),
            ..RadarView::default()
        }
    }

    /// Every command in a menu tree, with the entries a submenu contributes.
    fn collect_commands(menu: &MenuDef, out: &mut Vec<MenuCommand>) {
        for item in menu.items {
            match item {
                MenuItemDef::Command(command) => out.push(*command),
                MenuItemDef::Submenu(submenu) | MenuItemDef::SubmenuWhen(submenu, _) => {
                    collect_commands(submenu, out);
                }
                MenuItemDef::DynamicSubmenu { .. } | MenuItemDef::Separator => {}
            }
        }
    }

    /// The actions [`handle_radar_actions`] dispatches by name (the mark colours
    /// are matched from [`MARK_COLORS`] instead).
    const HANDLED: &[&str] = &[
        "profile",
        "im",
        "start-tracking",
        "stop-tracking",
        "face-towards",
        "teleport-to",
        "offer-teleport",
        "add-friend",
        "remove-friend",
        "add-to-set",
        "mark-clear",
        "mark-clear-all",
        "block",
        "unblock",
        "derender",
        "derender-blacklist",
        "render-normally",
        "render-never",
        "render-fully",
    ];

    /// Both menu shapes route to arms that exist — a menu line with no handler
    /// is a line that does nothing when picked.
    #[test]
    fn every_menu_action_has_a_handler() {
        let mut commands = Vec::new();
        collect_commands(&RADAR_MENU, &mut commands);
        collect_commands(&RADAR_MULTI_MENU, &mut commands);
        for command in commands {
            let handled = HANDLED.contains(&command.action)
                || super::action_named(command.action).is_some()
                || MARK_COLORS
                    .iter()
                    .any(|(name, _color)| *name == command.action);
            assert!(
                handled,
                "menu action {:?} has no handler arm",
                command.action
            );
        }
    }

    /// The two shapes differ exactly where the reference's two menus do: the
    /// entries that can only mean one avatar (the profile, the tracking pair,
    /// Teleport To) are the single-row menu's alone, and the per-avatar profile
    /// list is the multi-row menu's alone.
    #[test]
    fn the_two_menu_shapes_differ_by_what_only_one_row_can_mean() {
        let mut single = Vec::new();
        collect_commands(&RADAR_MENU, &mut single);
        let mut many = Vec::new();
        collect_commands(&RADAR_MULTI_MENU, &mut many);
        let single_only: Vec<&str> = single
            .iter()
            .map(|command| command.action)
            .filter(|action| !many.iter().any(|command| command.action == *action))
            .collect();
        assert_eq!(
            single_only,
            vec![
                "profile",
                "start-tracking",
                "stop-tracking",
                "face-towards",
                "teleport-to"
            ],
            "only the entries that address one row stand down for a multi-selection"
        );
        assert!(
            many.iter()
                .all(|command| single.iter().any(|other| other.action == command.action)),
            "the multi-row menu adds no action the single-row menu cannot dispatch"
        );
        assert!(
            RADAR_MULTI_MENU.items.iter().any(|item| matches!(
                item,
                MenuItemDef::DynamicSubmenu {
                    slot: SLOT_PROFILES,
                    ..
                }
            )),
            "the per-avatar View Profiles list is the multi-row shape"
        );
    }

    /// A selection is a set of *people*: a re-sort that moves everyone to new
    /// indices keeps it, and only someone whose row is gone drops out.
    #[test]
    fn the_selection_survives_a_re_sort_and_drops_who_left() {
        let mut selection = RadarSelection {
            agents: vec![agent(1), agent(2), agent(3)],
            anchor: Some(agent(2)),
            read_revision: 0,
        };
        // The same three, re-sorted (3, 1, 2).
        let (indices, anchor) = selection.reproject(&view_of(&[3, 1, 2]));
        assert_eq!(selection.agents, vec![agent(1), agent(2), agent(3)]);
        assert_eq!(indices, vec![1, 2, 0]);
        assert_eq!(anchor, Some(2));
        // Avatar 2 leaves the region: they are no longer selected, and the
        // anchor they held goes with them.
        let (indices, anchor) = selection.reproject(&view_of(&[3, 1]));
        assert_eq!(selection.agents, vec![agent(1), agent(3)]);
        assert_eq!(selection.anchor, None);
        assert_eq!(indices, vec![1, 0]);
        assert_eq!(anchor, None);
    }

    /// An app with just the action dispatch and the world it reads / writes.
    fn action_app(agents: Vec<AgentKey>) -> App {
        let mut app = App::new();
        app.add_message::<UiAction>()
            .add_message::<SlCommand>()
            .add_message::<RequestBlock>()
            .add_message::<RequestUnblock>()
            .add_message::<RequestFriendship>()
            .add_message::<RequestDerender>()
            .add_message::<OpenConversation>()
            .add_message::<StartConference>()
            .add_message::<OpenAvatarProfile>()
            .add_message::<OpenAddToContactSet>()
            .add_message::<RequestRenderException>()
            .add_message::<AlignAvatar>()
            .add_message::<crate::intents::RequestModeration>()
            .init_resource::<RadarState>()
            .init_resource::<AvatarState>()
            .init_resource::<MuteModel>()
            .init_resource::<MapTracking>()
            .init_resource::<MinimapMarks>()
            .insert_resource(RadarMenuTarget {
                agents,
                names_pending: false,
            })
            .add_systems(Update, handle_radar_actions);
        app
    }

    /// Run one menu action against a target selection.
    fn pick(app: &mut App, action: &'static str) {
        app.world_mut().write_message(UiAction {
            element: RADAR_ELEMENT,
            action,
        });
        app.update();
    }

    /// Every message of a type an update produced.
    fn drain<M: Message + Clone>(app: &App) -> Vec<M> {
        let messages = app.world().resource::<Messages<M>>();
        let mut cursor = messages.get_cursor();
        cursor.read(messages).cloned().collect()
    }

    /// A multi-selection action acts on **every** selected row, through the same
    /// arm the single-row menu writes — and where the protocol already takes a
    /// list (a teleport offer), it stays one message rather than becoming N.
    #[test]
    fn a_multi_selection_action_reaches_every_selected_row() {
        let selection = vec![agent(1), agent(2), agent(3)];
        let mut app = action_app(selection.clone());

        pick(&mut app, "offer-teleport");
        let offers: Vec<Vec<AgentKey>> = {
            let messages = app.world().resource::<Messages<SlCommand>>();
            let mut cursor = messages.get_cursor();
            cursor
                .read(messages)
                .filter_map(|command| match &command.0 {
                    Command::OfferTeleport { targets, .. } => Some(targets.clone()),
                    _other => None,
                })
                .collect()
        };
        assert_eq!(
            offers,
            vec![selection.clone()],
            "one offer names everyone, as the message's own target list does"
        );

        pick(&mut app, "im");
        let started: Vec<Vec<AgentKey>> = drain::<StartConference>(&app)
            .into_iter()
            .map(|start| start.agents)
            .collect();
        assert_eq!(
            started,
            vec![selection.clone()],
            "several rows are one conference request naming them all"
        );

        pick(&mut app, "estate-kick");
        assert_eq!(
            drain::<crate::intents::RequestModeration>(&app),
            vec![crate::intents::RequestModeration {
                action: crate::intents::ModerationAction::EstateKick,
                targets: selection.clone(),
            }],
            "a moderation asks once, for the whole selection"
        );

        pick(&mut app, "add-to-set");
        let filed: Vec<Vec<AgentKey>> = drain::<OpenAddToContactSet>(&app)
            .into_iter()
            .map(|open| {
                open.agents
                    .into_iter()
                    .map(|(agent, _name)| agent)
                    .collect()
            })
            .collect();
        assert_eq!(
            filed,
            vec![selection.clone()],
            "the add-to-set floater is asked once, for the whole selection"
        );

        pick(&mut app, "add-friend");
        let asked: Vec<Vec<AgentKey>> = drain::<RequestFriendship>(&app)
            .into_iter()
            .map(|request| request.targets)
            .collect();
        assert_eq!(
            asked,
            vec![selection.clone()],
            "several rows are one prompted friendship request naming them all"
        );

        pick(&mut app, "mark-red");
        let marked = app.world().resource::<MinimapMarks>();
        assert!(
            selection
                .iter()
                .all(|agent| marked.color_of(*agent).is_some()),
            "a mark colours every selected row"
        );
        pick(&mut app, "mark-clear");
        let marked = app.world().resource::<MinimapMarks>();
        assert!(
            selection
                .iter()
                .all(|agent| marked.color_of(*agent).is_none()),
            "clearing drops the marks it set"
        );
    }

    /// A single-row entry addresses the row it was opened on, not a list: the
    /// tracking target is one avatar however many the snapshot holds.
    #[test]
    fn a_single_row_action_addresses_the_first_of_the_target() {
        let mut app = action_app(vec![agent(7)]);
        pick(&mut app, "start-tracking");
        assert_eq!(
            app.world().resource::<MapTracking>().target,
            Some(super::TrackTarget::Avatar(agent(7)))
        );
        pick(&mut app, "stop-tracking");
        assert_eq!(app.world().resource::<MapTracking>().target, None);
        pick(&mut app, "face-towards");
        assert_eq!(
            drain::<AlignAvatar>(&app),
            vec![AlignAvatar::Face(agent(7))]
        );
    }

    /// A **View Profiles** pick names its avatar by index into the snapshot the
    /// right-click kept — the line itself carries no key.
    #[test]
    fn a_profile_pick_opens_the_avatar_at_that_index() {
        let mut app = App::new();
        app.add_message::<MenuDynamicPick>()
            .add_message::<OpenAvatarProfile>()
            .insert_resource(RadarMenuTarget {
                agents: vec![agent(1), agent(2), agent(3)],
                names_pending: false,
            })
            .add_systems(Update, handle_radar_profile_picks);
        app.world_mut().write_message(MenuDynamicPick {
            element: RADAR_ELEMENT,
            slot: SLOT_PROFILES,
            index: 2,
        });
        app.update();
        let messages = app.world().resource::<Messages<OpenAvatarProfile>>();
        let mut cursor = messages.get_cursor();
        let opened: Vec<AgentKey> = cursor.read(messages).map(|open| open.agent).collect();
        assert_eq!(opened, vec![agent(3)]);
    }

    /// A friend's name is bold and a muted avatar's italic, in the list's own
    /// text colour rather than a tint, and a range is bold only while its
    /// avatar is drawn — the reference's `name_style` / `range_style`.
    #[test]
    fn a_friend_is_bold_a_muted_avatar_italic_and_a_drawn_range_bold() {
        use super::{COL_NAME, LABEL_COLOR, RowStyles, radar_row_values};

        let plain = (FontWeight::NORMAL, FontStyle::Normal);
        let stranger = row(1);
        assert_eq!(RowStyles::of(&stranger), RowStyles::PLAIN);

        let friend = RadarRow {
            friend: true,
            ..row(2)
        };
        assert_eq!(
            RowStyles::of(&friend).name,
            (FontWeight::BOLD, FontStyle::Normal)
        );
        let muted = RadarRow {
            muted: true,
            ..row(3)
        };
        assert_eq!(
            RowStyles::of(&muted).name,
            (FontWeight::NORMAL, FontStyle::Italic)
        );
        let muted_friend = RadarRow {
            friend: true,
            muted: true,
            ..row(4)
        };
        assert_eq!(
            RowStyles::of(&muted_friend).name,
            (FontWeight::BOLD, FontStyle::Italic)
        );

        let drawn = RadarRow {
            distance: Some(12.0),
            ..row(5)
        };
        assert_eq!(RowStyles::of(&drawn).range, FontWeight::BOLD);
        assert_eq!(RowStyles::of(&drawn).name, plain);
        let coarse = RadarRow {
            distance: Some(300.0),
            coarse_only: true,
            ..row(6)
        };
        assert_eq!(RowStyles::of(&coarse).range, FontWeight::NORMAL);
        assert_eq!(RowStyles::of(&stranger).range, FontWeight::NORMAL);

        let state = RadarState::default();
        for data in [&stranger, &friend, &muted, &muted_friend] {
            let name_color = radar_row_values(data, &state)
                .into_iter()
                .find(|(column, _, _)| *column == COL_NAME)
                .map(|(_, _, color)| color);
            assert_eq!(name_color, Some(LABEL_COLOR), "names are never tinted");
        }
    }

    /// A range cell wears the band its row is in and **only** that one, and
    /// takes it off again when the row moves or empties — which is what lets a
    /// skin colour the bands without the cell keeping a band it has left.
    #[test]
    fn a_range_cell_wears_exactly_its_band() -> Result<(), String> {
        use super::{
            RANGE_BEYOND_CLASS, RANGE_CHAT_CLASS, RANGE_CLASS, RANGE_SHOUT_CLASS,
            RANGE_UNKNOWN_CLASS, RangeBand, range_classes,
        };
        use bevy_flair::style::components::ClassList;

        let mut world = World::new();
        let cell = world.spawn(ClassList::new("sk-text")).id();
        let mut worn = |band: Option<RangeBand>| -> Result<Vec<&'static str>, String> {
            let mut entity = world.entity_mut(cell);
            let mut classes = entity
                .get_mut::<ClassList>()
                .ok_or("the cell lost its ClassList")?;
            range_classes(&mut classes, band);
            Ok([
                "sk-text",
                RANGE_CLASS,
                RANGE_CHAT_CLASS,
                RANGE_SHOUT_CLASS,
                RANGE_BEYOND_CLASS,
                RANGE_UNKNOWN_CLASS,
            ]
            .into_iter()
            .filter(|&class| classes.contains(class))
            .collect())
        };

        assert_eq!(
            worn(Some(RangeBand::Chat))?,
            vec!["sk-text", RANGE_CLASS, RANGE_CHAT_CLASS]
        );
        assert_eq!(
            worn(Some(RangeBand::Shout))?,
            vec!["sk-text", RANGE_CLASS, RANGE_SHOUT_CLASS],
            "moving out of chat range must take the chat band off"
        );
        assert_eq!(
            worn(Some(RangeBand::Beyond))?,
            vec!["sk-text", RANGE_CLASS, RANGE_BEYOND_CLASS]
        );
        assert_eq!(
            worn(Some(RangeBand::Unknown))?,
            vec!["sk-text", RANGE_CLASS, RANGE_UNKNOWN_CLASS]
        );
        assert_eq!(worn(Some(RangeBand::Chat))?.len(), 3);
        assert_eq!(
            worn(None)?,
            vec!["sk-text"],
            "an emptied row's cell must keep no band"
        );
        Ok(())
    }
}
