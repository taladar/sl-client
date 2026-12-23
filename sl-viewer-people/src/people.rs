//! The **People / Contacts surface** (`viewer-social-people-panel`), hosted as a
//! single pinned tab inside the [Conversations floater](crate::conversations).
//!
//! # Why it lives in the Conversations floater
//!
//! The reference viewer's default skin keeps People (`floater_people`) and
//! Conversations (`llfloaterimcontainer`) as two windows, but the **Vintage**
//! skin folds them into one: its Conversations floater is a `multi_floater` with a
//! left-positioned tab strip, and the "Contacts" floater is *hosted* as one left
//! tab whose content is a horizontal `tab_container` (Friends / Groups / Contact
//! Sets). This module reproduces that arrangement — a pinned **People** tab in the
//! conversations vertical strip whose pane carries a horizontal sub-tab strip.
//!
//! # Scope of this task
//!
//! Only the **Friends** list is wired here; the **Groups**, **Recent**,
//! **Blocked** and **Contact Sets** sub-tabs' content slots are spawned here
//! but filled by [`crate::groups`] (the `viewer-social-groups` task),
//! [`crate::recent`] (`viewer-recent-people`), [`crate::blocked`] (the
//! `viewer-block-list` task) and [`crate::contact_sets_panel`]. The
//! nearby-avatars-with-distances list is the separate **radar**
//! (`viewer-avatar-radar`).
//!
//! # Model + ECS mirror
//!
//! [`FriendsModel`] is a plain, unit-tested resource fed **only** from the
//! [`SlEvent`] stream — the buddy list ([`SlSessionEvent::FriendList`] /
//! [`SlSessionEvent::FriendsSnapshot`]), presence
//! ([`SlSessionEvent::FriendsOnline`] / [`SlSessionEvent::FriendsOffline`]),
//! rights changes, termination, and name replies — mirroring
//! [`crate::conversations`]'s pure model. `FriendsView` is the ordered,
//! render-ready projection the virtualized list ([`crate::virtual_list`]) binds
//! its recycled rows to.
//!
//! # Sharing the strip with conversations
//!
//! The People tab and pane are added into the conversations floater's own strip /
//! panel area (via `crate::conversations::ConversationsUi`); which of the two
//! surfaces is front is arbitrated by `crate::conversations::StripFocus` so
//! exactly one pane ever shows. Selecting the People tab takes the strip; the
//! Friends "IM" action hands it back by opening a one-to-one conversation
//! ([`crate::intents::OpenConversation`]).
//!
//! Reference (Firestorm, read-only): `llpanelpeople`, `llavatarlist`,
//! Vintage `floater_fs_contacts` / `panel_fs_contacts_friends`.
//!
//! `viewer-social-groups`: the separate ready roadmap task for the group list.

use std::cmp::Ordering;
use std::collections::BTreeSet;

use crate::skin::{
    ACCENT_TEXT_CLASS, ACTION_BUTTON_CLASS, DisabledButtons, PRESENCE_OFFLINE_CLASS,
    PRESENCE_ONLINE_CLASS, TEXT_CLASS, set_action_button_enabled, set_state_class_on, text_role,
};
use crate::skin_palette::SkinPalette;
use bevy::asset::RenderAssetUsages;
use bevy::input_focus::tab_navigation::TabIndex;
use bevy::input_focus::{FocusCause, InputFocus};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::ui::Checked;
use bevy_flair::style::components::{ClassList, PseudoElementsSupport};
use sl_client_bevy::{
    AgentKey, Command, FriendKey, FriendRights, ImDialog, MuteType, SlCommand, SlEvent,
    SlSessionEvent,
};
use sl_viewer_ui_core::semantic::{Role, Semantic};

use sl_settings::SettingValue;

use crate::conversations::{ConversationsUi, ExternalStripTab, StripFocus, select_strip_tab};
use crate::i18n::{TransArgs, Translated, Translator};
use crate::intents::OpenAvatarProfile;
use crate::intents::RequestBlock;
use crate::intents::StartConference;
use crate::intents::{ConversationKey, OpenConversation};
use crate::settings::{ViewerSettings, load_account_settings};
use crate::social::{FriendRow, FriendsModel, short_id};
use crate::ui::{UiRoot, UiScaffoldSystems, column, row};
use crate::ui_font::UiFont;
use crate::ui_spawn::{self, ButtonSpec, UiLabel};
use crate::ui_tab::{
    DEFAULT_ELLIPSIS, DynamicTabStrip, TabButton, TabCaption, TabPlacement, TabSpec, TabStrip,
    spawn_tab_strip,
};
use crate::ui_table::{
    MultiSort, TableAlign, TableColumn, TableColumnKind, TableColumnWidth, TableSelectionMode,
    TableSpec, TableState, register_table_settings, spawn_table, spawn_table_row,
};
use crate::ui_text::set_text;
use crate::virtual_list::{VirtualList, VirtualRow, layout_virtual_lists};
use sl_viewer_ui_core::double_click::DoubleClickWindow;
use sl_viewer_ui_core::glyph;

/// A friend-list row's uniform height, in logical pixels — matched to the
/// conversation-transcript density so the whole floater reads as one surface.
const ROW_HEIGHT: f32 = 22.0;

/// The chrome / label font size, in logical pixels (tabs, buttons).
const CHROME_FONT_SIZE: f32 = 13.0;

/// A friend row's font size, in logical pixels.
const ROW_FONT_SIZE: f32 = 13.0;

/// The width of the trailing status column (the presence dot), in logical
/// pixels — wide enough to sit its "Status" header above it.
const STATUS_COL_WIDTH: f32 = 56.0;

/// The width of the trailing action-button column, in logical pixels — enough for
/// the longest label ("Offer Teleport") at the chrome font size.
const ACTION_COL_WIDTH: f32 = 128.0;

/// The width of one permission column (a single rights icon), in logical pixels.
const RIGHT_COL_WIDTH: f32 = 22.0;

/// The on-screen size of a generated icon (header icon / row checkbox), in logical
/// pixels.
const ICON_DISPLAY: f32 = 15.0;

/// A label's text colour.
const LABEL_COLOR: Color = SkinPalette::FALLBACK.text_primary;

/// An action button's background.
const ACTION_BACKGROUND: Color = Color::srgb(0.24, 0.29, 0.38);

/// The table header row's background — a recessed strip above the list.
const HEADER_BACKGROUND: Color = Color::srgb(0.14, 0.17, 0.22);

/// The table header text colour — dim, so the headers read as chrome.
const HEADER_TEXT_COLOR: Color = SkinPalette::FALLBACK.text_muted;

/// The skin class on a permission checkbox in the friends list.
///
/// Its three looks are the skin's, and none of them needs a marker: a ticked
/// permission carries `Checked` and a read-only ("You can …") one carries
/// `InteractionDisabled`, so the rules are `.sk-rights-cell`,
/// `…:checked` and `…:checked:disabled`. Both components state something true
/// of the cell — it *is* a checkbox, and a received cell really cannot be
/// changed (only the granted cells carry the toggle observer) — so this also
/// puts into the accessibility tree what was previously only a tint.
const RIGHTS_CELL_CLASS: &str = "sk-rights-cell";

/// The Fluent key for the People strip tab's label.
const PEOPLE_TAB_KEY: &str = "people-tab";

/// The Fluent key for the Friends sub-tab's label.
const FRIENDS_TAB_KEY: &str = "people-friends-tab";

/// The Fluent key for the Groups sub-tab's label.
const GROUPS_TAB_KEY: &str = "people-groups-tab";

/// The Fluent key for the Recent sub-tab's label.
const RECENT_TAB_KEY: &str = "people-recent-tab";

/// The Fluent key for the Blocked sub-tab's label.
const BLOCKED_TAB_KEY: &str = "people-blocked-tab";

/// The Fluent key for the Contact Sets sub-tab's label.
const CONTACT_SETS_TAB_KEY: &str = "people-contact-sets-tab";

/// The Fluent key for the friends-table "Name" column header.
const HEADER_NAME_KEY: &str = "people-header-name";

/// The Fluent key for the friends-table "Status" column header.
const HEADER_STATUS_KEY: &str = "people-header-status";

/// The Fluent key for the "They can …" permission-group header (rights this agent
/// grants the friend).
const GROUP_THEY_KEY: &str = "people-rights-they";

/// The Fluent key for the "You can …" permission-group header (rights the friend
/// grants this agent).
const GROUP_YOU_KEY: &str = "people-rights-you";

/// The Fluent key for the "IM" action button.
const ACTION_IM_KEY: &str = "people-action-im";

/// The Fluent key for the "Profile" action button.
const ACTION_PROFILE_KEY: &str = "people-action-profile";

/// The Fluent key for the "Offer Teleport" action button.
const ACTION_TELEPORT_KEY: &str = "people-action-teleport";

/// The Fluent key for the "Remove Friend" action button.
const ACTION_REMOVE_KEY: &str = "people-action-remove";

/// The Fluent key for the "Block" action button.
const ACTION_BLOCK_KEY: &str = "people-action-block";

/// The Fluent key for the grant-edit-objects confirmation prompt (arg `name`).
const GRANT_CONFIRM_PROMPT_KEY: &str = "people-grant-confirm-prompt";

/// The Fluent key for the confirm dialog's Grant button.
const GRANT_CONFIRM_YES_KEY: &str = "people-grant-confirm-yes";

/// The Fluent key for the confirm dialog's Cancel button.
const GRANT_CONFIRM_NO_KEY: &str = "people-grant-confirm-no";

/// The modal dim behind the confirm dialog.
const CONFIRM_SCRIM: Color = Color::srgba(0.0, 0.0, 0.0, 0.55);

/// The confirm dialog box's background.
const CONFIRM_BOX_BACKGROUND: Color = Color::srgb(0.16, 0.19, 0.25);

/// The confirm dialog box's border — a warning accent, since it gates a dangerous
/// grant.
const CONFIRM_BOX_BORDER: Color = Color::srgb(0.62, 0.44, 0.20);

/// The confirm dialog's Grant button background (a muted, cautionary amber).
const CONFIRM_GRANT_BACKGROUND: Color = Color::srgb(0.52, 0.38, 0.16);

/// The confirm dialog's Cancel button background.
const CONFIRM_CANCEL_BACKGROUND: Color = Color::srgb(0.24, 0.29, 0.38);

/// The z-order of the confirm modal — far above the floaters' monotonically-
/// climbing bring-to-front counter (which starts at 1), so it is never occluded.
const CONFIRM_Z: i32 = 1_000_000;

/// The sub-tab strip element id (its selection is not persisted per host — a
/// light strip, distinct from the divider the floater persists).
const SUB_STRIP_ELEMENT: &str = "people-sub-tabs";

/// The Friends sub-tab's index in the sub-strip.
const FRIENDS_TAB_INDEX: usize = 0;

/// The Groups sub-tab's index in the sub-strip.
const GROUPS_TAB_INDEX: usize = 1;

/// The Recent sub-tab's index in the sub-strip — after Groups, where the
/// reference's People floater keeps it.
const RECENT_TAB_INDEX: usize = 2;

/// The Blocked sub-tab's index in the sub-strip.
const BLOCKED_TAB_INDEX: usize = 3;

/// The Contact Sets sub-tab's index in the sub-strip.
const CONTACT_SETS_TAB_INDEX: usize = 4;

/// The persisted-setting name for the friends-table sort order.
const FRIENDS_SORT_SETTING: &str = "friends_sort";

/// The `[people]` section the friends-sort setting lives under in the account
/// settings file.
const PEOPLE_SETTINGS_SECTION: &[&str] = &["people"];

/// The persisted-setting name for the friends-table column widths (the widget's
/// draggable columns).
const FRIENDS_WIDTHS_SETTING: &str = "friends_widths";

// Bound by the preferences alerts tab, so the keys live in
// `sl-viewer-settings`; `notify_friend_presence` below is what reads them.
pub use sl_viewer_settings::keys::people::{SETTING_CONTACT_SET_NOTIFY, SETTING_FRIEND_NOTIFY};

/// The friends list, expressed for the reusable table widget. The Name and Status
/// columns are widget-owned **text** cells (Name gains the locale ellipsis); the
/// two permission groups are widget **custom** columns the People code fills with
/// its rights icon grid and grouped sub-headers. The widget's built-in sort is
/// **off**: a header click here can name any of *eight* columns — the six
/// permission icons inside those two grouped cells included — so the list keeps
/// its own [`SortState`] (the widget's [`MultiSort`] machinery, keyed by
/// [`SortColumn`] instead of a column index) and wires its own header clicks.
/// The widget still owns the header alignment, column widths (draggable +
/// persisted), scroll, row pool and selection.
const FRIENDS_TABLE: TableSpec = TableSpec {
    element: "people-friends",
    selection: TableSelectionMode::Multi,
    columns: &[
        TableColumn {
            header_key: HEADER_NAME_KEY,
            token: "name",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Flex(1.0),
            align: TableAlign::Start,
            sortable: false,
        },
        TableColumn {
            header_key: HEADER_STATUS_KEY,
            token: "status",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Fixed {
                default: STATUS_COL_WIDTH,
            },
            align: TableAlign::Center,
            sortable: false,
        },
        TableColumn {
            header_key: "",
            token: "they",
            kind: TableColumnKind::Custom,
            width: TableColumnWidth::Fixed {
                default: RIGHT_COL_WIDTH * 3.0,
            },
            align: TableAlign::Start,
            sortable: false,
        },
        TableColumn {
            header_key: "",
            token: "you",
            kind: TableColumnKind::Custom,
            width: TableColumnWidth::Fixed {
                default: group_width(true),
            },
            align: TableAlign::Start,
            sortable: false,
        },
    ],
    default_sort: &[],
    builtin_sort: false,
    row_height: ROW_HEIGHT,
    font_size: ROW_FONT_SIZE,
    header_color: HEADER_TEXT_COLOR,
    cell_color: LABEL_COLOR,
    column_gap: 4.0,
    row_padding: 4.0,
    sort_setting: None,
    widths_setting: Some(FRIENDS_WIDTHS_SETTING),
};

// ---------------------------------------------------------------------------
// Pure model
// ---------------------------------------------------------------------------

/// The rights bitfield with `kind`'s bit flipped.
const fn toggled_rights(rights: FriendRights, kind: RightKind) -> FriendRights {
    let bit = match kind {
        RightKind::SeeOnline => FriendRights::CAN_SEE_ONLINE,
        RightKind::Map => FriendRights::CAN_SEE_ON_MAP,
        RightKind::Edit => FriendRights::CAN_MODIFY_OBJECTS,
    };
    FriendRights(rights.0 ^ bit)
}

// ---------------------------------------------------------------------------
// Generated icons
// ---------------------------------------------------------------------------

/// The generated icon edge length, in texels — drawn once, displayed small and
/// tinted, so a crisp source keeps the down-scaled glyph clean.
const ICON_TEXELS: u32 = 32;

/// The procedurally-drawn, white-on-transparent table icons, generated once at
/// startup and tinted per use via [`ImageNode::color`] (the reference viewer ships
/// these as art assets; we draw them so the crate carries no binary art).
#[derive(Debug, Clone)]
struct PeopleIcons {
    /// The see-online column icon (an eye).
    online: Handle<Image>,
    /// The see-on-map column icon (a location pin).
    map: Handle<Image>,
    /// The edit-objects column icon (a pencil).
    edit: Handle<Image>,
    /// A ticked checkbox (a granted right).
    check_on: Handle<Image>,
    /// An empty checkbox (a withheld right).
    check_off: Handle<Image>,
}

impl PeopleIcons {
    /// Handles to no image at all, for a specimen host with no image store:
    /// the icons' boxes are sized by their nodes, so the layout is the same.
    fn unloaded() -> Self {
        Self {
            online: Handle::default(),
            map: Handle::default(),
            edit: Handle::default(),
            check_on: Handle::default(),
            check_off: Handle::default(),
        }
    }

    /// Generate every icon and register it in the image assets.
    fn generate(images: &mut Assets<Image>) -> Self {
        Self {
            online: images.add(build_icon(&icon_eye)),
            map: images.add(build_icon(&icon_pin)),
            edit: images.add(build_icon(&icon_pencil)),
            check_on: images.add(build_icon(&icon_check_on)),
            check_off: images.add(build_icon(&icon_check_off)),
        }
    }

    /// The column-header icon for a right kind.
    fn kind_icon(&self, kind: RightKind) -> Handle<Image> {
        match kind {
            RightKind::SeeOnline => self.online.clone(),
            RightKind::Map => self.map.clone(),
            RightKind::Edit => self.edit.clone(),
        }
    }

    /// The checkbox icon for a set / withheld right.
    fn checkbox(&self, set: bool) -> Handle<Image> {
        if set {
            self.check_on.clone()
        } else {
            self.check_off.clone()
        }
    }
}

/// Rasterise a coverage function into a white-on-transparent RGBA icon.
///
/// `shape(nx, ny)` returns a signed coverage in normalised `[0, 1]` icon space
/// (positive inside the shape), which is anti-aliased to an alpha over roughly one
/// texel. The RGB stays white so [`ImageNode::color`] can tint the glyph.
fn build_icon(shape: &dyn Fn(f32, f32) -> f32) -> Image {
    let extent = f32::from(u16::try_from(ICON_TEXELS).unwrap_or(u16::MAX));
    let mut data: Vec<u8> = Vec::new();
    for y in 0..ICON_TEXELS {
        for x in 0..ICON_TEXELS {
            let nx = (texel_to_f32(x) + 0.5) / extent;
            let ny = (texel_to_f32(y) + 0.5) / extent;
            let coverage = (shape(nx, ny) * extent + 0.5).clamp(0.0, 1.0);
            data.extend_from_slice(&[255, 255, 255, alpha_byte(coverage)]);
        }
    }
    Image::new(
        Extent3d {
            width: ICON_TEXELS,
            height: ICON_TEXELS,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    )
}

/// Widen a small texel coordinate to `f32` without an `as` cast.
fn texel_to_f32(value: u32) -> f32 {
    f32::from(u16::try_from(value).unwrap_or(u16::MAX))
}

/// Quantise a `0.0..=1.0` coverage to an alpha byte.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "coverage is clamped to 0.0..=1.0, so the scaled, rounded value is in 0..=255"
)]
fn alpha_byte(coverage: f32) -> u8 {
    (coverage.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Euclidean distance between two points.
fn distance(px: f32, py: f32, qx: f32, qy: f32) -> f32 {
    let dx = px - qx;
    let dy = py - qy;
    (dx * dx + dy * dy).sqrt()
}

/// Signed coverage of a stroked circle (ring) — positive within `half` of the
/// circle of radius `r` centred at `(cx, cy)`.
fn ring(px: f32, py: f32, cx: f32, cy: f32, r: f32, half: f32) -> f32 {
    half - (distance(px, py, cx, cy) - r).abs()
}

/// Signed coverage of a filled disc.
fn disc(px: f32, py: f32, cx: f32, cy: f32, r: f32) -> f32 {
    r - distance(px, py, cx, cy)
}

/// Signed coverage of a thick line segment `(ax, ay)`–`(bx, by)` with half-width
/// `half` (a capsule).
fn segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32, half: f32) -> f32 {
    let dx = bx - ax;
    let dy = by - ay;
    let len_sq = dx * dx + dy * dy;
    let t = if len_sq <= f32::EPSILON {
        0.0
    } else {
        (((px - ax) * dx + (py - ay) * dy) / len_sq).clamp(0.0, 1.0)
    };
    half - distance(px, py, ax + t * dx, ay + t * dy)
}

/// The larger (union) of two signed coverages.
const fn union(a: f32, b: f32) -> f32 {
    a.max(b)
}

/// Subtract `hole` from `shape` (a signed-coverage set difference).
fn cut(shape: f32, hole: f32) -> f32 {
    shape.min(-hole)
}

/// The see-online icon: an eye — a lens ring with a filled pupil.
fn icon_eye(nx: f32, ny: f32) -> f32 {
    // A wide, short lens ring plus a central pupil, both centred.
    let outer = ring(nx, ny, 0.5, 0.5, 0.30, 0.045);
    // Squash the vertical so the ring reads as a lens, not a circle.
    let squashed = ring(nx, (ny - 0.5) * 1.7 + 0.5, 0.5, 0.5, 0.26, 0.05);
    let pupil = disc(nx, ny, 0.5, 0.5, 0.085);
    union(union(outer.min(squashed), squashed), pupil)
}

/// The see-on-map icon: a location pin — a disc over a triangle, with a hole.
fn icon_pin(nx: f32, ny: f32) -> f32 {
    let head = disc(nx, ny, 0.5, 0.4, 0.24);
    let tip = triangle(nx, ny, [(0.5, 0.86), (0.3, 0.5), (0.7, 0.5)]);
    let hole = disc(nx, ny, 0.5, 0.4, 0.10);
    cut(union(head, tip), hole)
}

/// The edit icon: a pencil — a thick body segment tapering to a thin tip.
fn icon_pencil(nx: f32, ny: f32) -> f32 {
    let body = segment(nx, ny, 0.70, 0.24, 0.36, 0.58, 0.075);
    let tip = segment(nx, ny, 0.36, 0.58, 0.20, 0.80, 0.035);
    union(body, tip)
}

/// A ticked checkbox: a square outline with a check mark.
fn icon_check_on(nx: f32, ny: f32) -> f32 {
    let check = union(
        segment(nx, ny, 0.28, 0.52, 0.44, 0.68, 0.06),
        segment(nx, ny, 0.44, 0.68, 0.74, 0.30, 0.06),
    );
    union(square_ring(nx, ny), check)
}

/// An empty checkbox: just the square outline.
fn icon_check_off(nx: f32, ny: f32) -> f32 {
    square_ring(nx, ny)
}

/// Signed coverage of the checkbox's square outline (a stroked, centred square).
fn square_ring(nx: f32, ny: f32) -> f32 {
    let half = 0.32;
    let stroke = 0.055;
    let chebyshev = (nx - 0.5).abs().max((ny - 0.5).abs());
    stroke - (chebyshev - half).abs()
}

/// Signed coverage (inside-positive) of a filled triangle at `(px, py)`, via the
/// sign of the three edge half-planes (assumes the `vertices` wind
/// consistently).
fn triangle(px: f32, py: f32, vertices: [(f32, f32); 3]) -> f32 {
    let [(ax, ay), (bx, by), (cx, cy)] = vertices;
    let e0 = edge(px, py, ax, ay, bx, by);
    let e1 = edge(px, py, bx, by, cx, cy);
    let e2 = edge(px, py, cx, cy, ax, ay);
    let inside = (e0 >= 0.0 && e1 >= 0.0 && e2 >= 0.0) || (e0 <= 0.0 && e1 <= 0.0 && e2 <= 0.0);
    let margin = e0.abs().min(e1.abs()).min(e2.abs());
    if inside { margin } else { -margin }
}

/// The signed area (cross product) of the edge `(ax, ay)`–`(bx, by)` against `p`.
fn edge(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    (bx - ax) * (py - ay) - (by - ay) * (px - ax)
}

/// One of the three friendship rights a permission column can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RightKind {
    /// See the other party's online status (`CAN_SEE_ONLINE`).
    SeeOnline,
    /// Locate the other party on the world map (`CAN_SEE_ON_MAP`).
    Map,
    /// Edit / delete / take the other party's objects (`CAN_MODIFY_OBJECTS`).
    Edit,
}

impl RightKind {
    /// The Fluent key naming this right's checkbox: one this agent grants
    /// (`received == false`) or one the friend grants it.
    const fn name_key(self, received: bool) -> &'static str {
        match (received, self) {
            (false, Self::SeeOnline) => "people-right-granted-online",
            (false, Self::Map) => "people-right-granted-map",
            (false, Self::Edit) => "people-right-granted-edit",
            (true, Self::SeeOnline) => "people-right-received-online",
            (true, Self::Map) => "people-right-received-map",
            (true, Self::Edit) => "people-right-received-edit",
        }
    }

    /// Whether this right's bit is set in `rights`.
    const fn is_set(self, rights: FriendRights) -> bool {
        match self {
            Self::SeeOnline => rights.can_see_online(),
            Self::Map => rights.can_see_on_map(),
            Self::Edit => rights.can_modify_objects(),
        }
    }
}

/// The five permission columns, in display order: the three rights this agent
/// grants the friend ("They can …"), then the two the friend grants this agent
/// that it can observe ("You can …"). `received` selects which rights field a
/// column reads.
///
/// There is no "you can see them online" column, as in the reference: Second
/// Life never tells a grantee it may see the grantor online (a full grant
/// reaches the grantee as 6, not 7 — `book/src/gridspec/friends.md`), and a
/// friend who hides from you simply looks offline, which the presence dot
/// already shows.
const RIGHT_COLUMNS: [(bool, RightKind); 5] = [
    (false, RightKind::SeeOnline),
    (false, RightKind::Map),
    (false, RightKind::Edit),
    (true, RightKind::Map),
    (true, RightKind::Edit),
];

/// The rights one permission group shows: all three that this agent grants,
/// the two received ones it can observe.
const fn group_kinds(received: bool) -> &'static [RightKind] {
    if received {
        &[RightKind::Map, RightKind::Edit]
    } else {
        &[RightKind::SeeOnline, RightKind::Map, RightKind::Edit]
    }
}

/// How wide one permission group is: a column a right.
const fn group_width(received: bool) -> f32 {
    if received {
        RIGHT_COL_WIDTH * 2.0
    } else {
        RIGHT_COL_WIDTH * 3.0
    }
}

/// Whether a friend row's column `column` (a `(received, kind)` pair) is set.
const fn column_is_set(row: &FriendRow, column: (bool, RightKind)) -> bool {
    let (received, kind) = column;
    let rights = if received {
        row.rights_received
    } else {
        row.rights_granted
    };
    kind.is_set(rights)
}

// ---------------------------------------------------------------------------
// Sorting
// ---------------------------------------------------------------------------

/// A column the friends table can be sorted by (every clickable header).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SortColumn {
    /// The display name.
    Name,
    /// Online presence.
    Online,
    /// A permission column: `(received, kind)`, matching a [`RIGHT_COLUMNS`] entry.
    Right(bool, RightKind),
}

/// The ordered, render-ready row list: the model's rows put into the table's
/// current sort order (online first, then case-folded name, by default). An
/// unresolved name sorts by its short-id placeholder.
fn ordered(model: &FriendsModel, sort: &SortState) -> Vec<FriendRow> {
    let mut rows = model.rows();
    sort.0.order_by(
        &mut rows,
        |column, left, right| column_ordering(*column, left, right),
        |left, right| {
            left.name
                .to_lowercase()
                .cmp(&right.name.to_lowercase())
                .then_with(|| left.friend.uuid().cmp(&right.friend.uuid()))
        },
    );
    rows
}

/// The friends list's ordered multi-column sort, persisted per avatar
/// ([`FRIENDS_SORT_SETTING`]).
///
/// The machinery is the table widget's [`MultiSort`] — the same click stack,
/// encode and parse every other table uses. What is bespoke is only the *column*
/// it is keyed by: the six permission columns live inside the two grouped custom
/// columns of [`FRIENDS_TABLE`], so the eight columns a header click can name do
/// not line up one-for-one with the table's four, and the list drives its own
/// clicks (`builtin_sort: false`) over its own [`SortColumn`].
#[derive(Resource, Debug, Clone)]
struct SortState(MultiSort<SortColumn>);

impl Default for SortState {
    fn default() -> Self {
        // The viewer's original order, expressed as a two-level sort: online first
        // (descending, so online precedes offline), then name ascending.
        Self(MultiSort::new([
            (SortColumn::Online, false),
            (SortColumn::Name, true),
        ]))
    }
}

impl SortState {
    /// Apply a header click: toggle the front column's direction if it is already
    /// primary, else promote `column` to the front (demoting the rest), in the
    /// direction that column starts in.
    fn click(&mut self, column: SortColumn) {
        self.0.click(column, default_ascending(column));
    }

    /// The primary (most-significant) sort key, if any.
    fn primary(&self) -> Option<(SortColumn, bool)> {
        self.0.primary()
    }

    /// Encode the sort as a compact `col:dir,col:dir` string for persistence.
    fn encode(&self) -> String {
        self.0.encode_with(|column| Some(column_token(column)))
    }

    /// Parse a persisted sort string, falling back to [`Self::default`] when it is
    /// empty or wholly unrecognised (dropping duplicate / unknown columns).
    fn parse(text: &str) -> Self {
        let parsed = MultiSort::parse_with(text, parse_column_token);
        if parsed.is_empty() {
            Self::default()
        } else {
            Self(parsed)
        }
    }
}

/// The default direction for a freshly-clicked column: online descending
/// (online-first, the natural expectation), everything else ascending.
const fn default_ascending(column: SortColumn) -> bool {
    !matches!(column, SortColumn::Online)
}

/// Order two rows by a single column (before the direction is applied).
fn column_ordering(column: SortColumn, left: &FriendRow, right: &FriendRow) -> Ordering {
    match column {
        SortColumn::Name => left.name.to_lowercase().cmp(&right.name.to_lowercase()),
        SortColumn::Online => left.online.cmp(&right.online),
        SortColumn::Right(received, kind) => {
            column_is_set(left, (received, kind)).cmp(&column_is_set(right, (received, kind)))
        }
    }
}

/// The persistence token for a sort column (the inverse of [`parse_column_token`]).
const fn column_token(column: SortColumn) -> &'static str {
    match column {
        SortColumn::Name => "name",
        SortColumn::Online => "online",
        SortColumn::Right(false, RightKind::SeeOnline) => "g_o",
        SortColumn::Right(false, RightKind::Map) => "g_m",
        SortColumn::Right(false, RightKind::Edit) => "g_e",
        // No column sorts by it any more; the token stays its own.
        SortColumn::Right(true, RightKind::SeeOnline) => "r_o",
        SortColumn::Right(true, RightKind::Map) => "r_m",
        SortColumn::Right(true, RightKind::Edit) => "r_e",
    }
}

/// Parse a persisted sort column token, or `None` if unrecognised.
fn parse_column_token(token: &str) -> Option<SortColumn> {
    Some(match token {
        "name" => SortColumn::Name,
        "online" => SortColumn::Online,
        "g_o" => SortColumn::Right(false, RightKind::SeeOnline),
        "g_m" => SortColumn::Right(false, RightKind::Map),
        "g_e" => SortColumn::Right(false, RightKind::Edit),
        "r_m" => SortColumn::Right(true, RightKind::Map),
        "r_e" => SortColumn::Right(true, RightKind::Edit),
        _other => return None,
    })
}

// ---------------------------------------------------------------------------
// Row actions
// ---------------------------------------------------------------------------

/// A per-friend action offered by the action bar under the Friends list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FriendAction {
    /// Open a one-to-one IM tab for the friend (via
    /// [`OpenConversation`], not a wire command).
    Im,
    /// Open the friend's profile floater (via
    /// [`OpenAvatarProfile`], not a wire command).
    Profile,
    /// Offer the friend a teleport to us.
    OfferTeleport,
    /// Remove the friendship.
    RemoveFriend,
    /// Block (mute) the friend.
    Block,
}

impl FriendAction {
    /// The Fluent key for this action's button label.
    const fn label_key(self) -> &'static str {
        match self {
            Self::Im => ACTION_IM_KEY,
            Self::Profile => ACTION_PROFILE_KEY,
            Self::OfferTeleport => ACTION_TELEPORT_KEY,
            Self::RemoveFriend => ACTION_REMOVE_KEY,
            Self::Block => ACTION_BLOCK_KEY,
        }
    }
}

/// Every action the column offers, in the order it stacks them.
const FRIEND_ACTIONS: [FriendAction; 5] = [
    FriendAction::Im,
    FriendAction::Profile,
    FriendAction::OfferTeleport,
    FriendAction::RemoveFriend,
    FriendAction::Block,
];

/// The most teleport offers one `OfferTeleport` may name — the reference's own
/// cap (`LLAvatarActions::canOfferTeleport`), above which it refuses the button
/// rather than sending a message the grid would truncate.
const MAX_TELEPORT_OFFERS: usize = 250;

/// Whether a teleport offer can reach `friend` — the reference's
/// `LLAvatarActions::canOfferTeleport` for a buddy, which is simply whether they
/// are online. An offer to an offline friend is a message nobody receives.
///
/// Both the enablement and the send read this, so the offer names exactly the
/// friends the button was enabled for.
fn can_offer_teleport(friend: FriendKey, view: &FriendsView) -> bool {
    view.rows
        .iter()
        .any(|row| row.friend == friend && row.online)
}

/// Whether `action` can do anything for the current `selection` — the single
/// predicate both the button's greying and its press refusal read, so a greyed
/// button is exactly an inert one (Bevy's own disabled marker is advisory, and
/// would not stop the observer). The same arrangement
/// [`crate::groups::action_enabled`] uses for the Groups column beside this one.
///
/// Mirrors the reference's `PeopleContextMenu::enableContextMenuItem`: an empty
/// selection disables everything, and **Offer Teleport** additionally needs
/// somebody who [can receive one](can_offer_teleport). IM, Profile and Remove
/// Friend need only a selection — `can_delete`'s "all are friends" is already
/// true of every row of a *friends* list.
///
/// **Block** is deliberately not gated here even though the reference's
/// `can_block` greys it for yourself and for Lindens. Its own authoritative
/// refusal is in `LLMuteList::add`, and ours is in the same place —
/// [`crate::mutes::check_block`], which refuses both and raises the matching
/// notification. Repeating it here would only add a *second* answer that
/// disagrees: `canBlock` reads the **cached** display name, so the reference's
/// own greying flickers as names resolve, and the guard that actually holds is
/// the one on the block path.
fn friend_action_enabled(
    action: FriendAction,
    selection: &[FriendKey],
    view: &FriendsView,
) -> bool {
    if selection.is_empty() {
        return false;
    }
    match action {
        FriendAction::Im
        | FriendAction::Profile
        | FriendAction::RemoveFriend
        | FriendAction::Block => true,
        FriendAction::OfferTeleport => {
            let offerable = selection
                .iter()
                .filter(|friend| can_offer_teleport(**friend, view))
                .count();
            offerable > 0 && offerable <= MAX_TELEPORT_OFFERS
        }
    }
}

/// The wire [`Command`] an action produces for `friend`, or `None` for the
/// actions that are not a plain command: [`FriendAction::Im`] and
/// [`FriendAction::Profile`] open a conversation tab / the profile floater, and
/// [`FriendAction::Block`] goes out as a guarded
/// [`RequestBlock`] instead of a `Command::Mute`
/// (see [`crate::mutes`]). Pure so the routing is unit-testable.
fn friend_command(action: FriendAction, friend: FriendKey) -> Option<Command> {
    let agent = AgentKey::from(friend);
    match action {
        FriendAction::Im | FriendAction::Profile | FriendAction::Block => None,
        FriendAction::OfferTeleport => Some(Command::OfferTeleport {
            targets: vec![agent],
            message: String::new(),
        }),
        FriendAction::RemoveFriend => Some(Command::TerminateFriendship(friend)),
    }
}

// ---------------------------------------------------------------------------
// ECS side
// ---------------------------------------------------------------------------

/// One spawned action button: which action it fires, the button node to recolour
/// and the label node to dim with it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FriendActionButton {
    /// The action this button fires.
    action: FriendAction,
    /// The button node. It carries `InteractionDisabled` when the selection
    /// cannot support the action; everything the refusal looks like is the
    /// skin's (`.sk-action-button:disabled`).
    button: Entity,
}

/// The People tab / pane entities — the ECS mirror of [`FriendsModel`].
#[derive(Resource, Debug)]
pub(crate) struct PeopleUi {
    /// The People tab's button on the conversations strip, made the strip's
    /// active tab while the People pane is front.
    tab_button: Entity,
    /// The People pane, displayed only while the strip focus is external.
    pane: Entity,
    /// The Friends / Groups sub-tab strip (its [`TabStrip::active`] switches the
    /// pane contents).
    sub_strip: Entity,
    /// The Friends content column (list + action bar), shown for the Friends tab.
    friends_content: Entity,
    /// The friends table root (carries the widget's `TableState` — its column
    /// widths persist; its built-in sort is off, People drives ordering).
    friends_table: Entity,
    /// The virtualized friends-list viewport (carries [`VirtualList`]).
    friends_viewport: Entity,
    /// The Friends action column's buttons, each with the label node to dim
    /// alongside it — read by [`refresh_friend_actions`] to grey the ones the
    /// current selection cannot support.
    friend_actions: Vec<FriendActionButton>,
    /// The Groups sub-tab content container, shown for the Groups tab. It is
    /// spawned here (so the sub-tab switch in [`refresh_people`] can toggle it) but
    /// filled by [`crate::groups`], which owns the group list — the same
    /// deferred-into-another-plugin arrangement this pane itself uses with the
    /// `ConversationsUi` strip.
    groups_content: Entity,
    /// The Recent sub-tab content container, shown for the Recent tab. Like
    /// [`Self::groups_content`] it is spawned here but filled by
    /// [`crate::recent`], which owns the recent-people list.
    recent_content: Entity,
    /// The Blocked sub-tab content container, shown for the Blocked tab. Like
    /// [`Self::groups_content`] it is spawned here (so the sub-tab switch owns
    /// its visibility) but filled by [`crate::blocked`], which owns the mute
    /// list.
    blocked_content: Entity,
    /// The Contact Sets sub-tab content container, shown for the Contact Sets
    /// tab. Like [`Self::groups_content`] it is spawned here (so the sub-tab
    /// switch owns its visibility) but filled by
    /// [`crate::contact_sets_panel`], which owns the contact-set UI.
    contact_sets_content: Entity,
    /// The Name header's sort-direction arrow node (updated from the primary sort).
    name_arrow: Entity,
    /// The Status header's sort-direction arrow node.
    status_arrow: Entity,
    /// The generated table icons, for the row checkboxes' bind-time swap.
    icons: PeopleIcons,
    /// The edit-objects grant-confirm modal overlay (shown while a grant is
    /// pending).
    confirm_overlay: Entity,
    /// The confirm modal's prompt text node (rewritten with the friend's name).
    confirm_text: Entity,
}

impl PeopleUi {
    /// The Groups sub-tab content container, so [`crate::groups`] can build the
    /// group list into the same pane the People surface owns (this pane still
    /// toggles its visibility from the Friends / Groups sub-tab in
    /// [`refresh_people`]).
    pub(crate) const fn groups_content(&self) -> Entity {
        self.groups_content
    }

    /// The Recent sub-tab content container, so [`crate::recent`] can build
    /// the recent-people list into the same pane (see
    /// [`Self::groups_content`]).
    pub(crate) const fn recent_content(&self) -> Entity {
        self.recent_content
    }

    /// The Blocked sub-tab content container, so [`crate::blocked`] can build
    /// the mute list into the same pane (see [`Self::groups_content`]).
    pub(crate) const fn blocked_content(&self) -> Entity {
        self.blocked_content
    }

    /// The Contact Sets sub-tab content container, so
    /// [`crate::contact_sets_panel`] can build the set list into the same pane
    /// (see [`Self::groups_content`]).
    pub(crate) const fn contact_sets_content(&self) -> Entity {
        self.contact_sets_content
    }
}

/// The ordered, render-ready friends projection the virtualized list binds to.
#[derive(Resource, Debug, Default)]
pub(crate) struct FriendsView {
    /// The rows in display order.
    rows: Vec<FriendRow>,
    /// The model revision this view was last built from.
    built_revision: u64,
}

impl FriendsView {
    /// The display index of `friend`'s row, or `None` when it is not shown.
    fn index_of(&self, friend: FriendKey) -> Option<usize> {
        self.rows.iter().position(|row| row.friend == friend)
    }
}

/// The currently-selected friends, which the action bar acts on — **several**,
/// as the reference's friends list is (`llpanelpeople.cpp:1514`, whose IM button
/// starts a conference when more than one row is picked).
///
/// The click algebra is the table widget's ([`TableSelectionMode::Multi`] —
/// Ctrl toggles, Shift ranges); this is the mirror of it by [`FriendKey`], the
/// only terms that survive the list re-sorting and re-filtering under the user.
/// [`mirror_friend_selection`] reads the widget's answer in, and
/// [`rebuild_friends_view`] re-projects it back out onto the new row order —
/// exactly the two-way arrangement the radar uses ([`crate::radar`]).
#[derive(Resource, Debug, Default)]
pub(crate) struct SelectedFriend {
    /// The selected friends, in the table order they were read at.
    friends: Vec<FriendKey>,
    /// The range anchor — whom a `Shift`+click ranges from.
    anchor: Option<FriendKey>,
    /// The table selection revision the friends were last read at.
    read_revision: u64,
}

impl SelectedFriend {
    /// The friend a single-friend action means: the first of the selection.
    fn primary(&self) -> Option<FriendKey> {
        self.friends.first().copied()
    }

    /// The whole selection, in table order.
    fn all(&self) -> &[FriendKey] {
        &self.friends
    }

    /// Re-key the selection onto a freshly built row order, returning the
    /// `(indices, anchor index)` to hand back to the table widget. A friend
    /// whose row went away drops out — a selection is what the user can see.
    fn reproject(&mut self, view: &FriendsView) -> (Vec<usize>, Option<usize>) {
        self.friends
            .retain(|friend| view.index_of(*friend).is_some());
        self.anchor = self
            .anchor
            .filter(|anchor| view.index_of(*anchor).is_some());
        let indices = self
            .friends
            .iter()
            .filter_map(|friend| view.index_of(*friend))
            .collect();
        (
            indices,
            self.anchor.and_then(|anchor| view.index_of(anchor)),
        )
    }
}

/// The last friend-row click, for detecting a double-click (two presses on the
/// same friend within the app's double-click window ([`DoubleClickWindow`]) open a one-to-one IM, like the IM
/// button). Tracked by friend id, not row entity, since the virtualized rows are
/// recycled.
#[derive(Resource, Debug, Default)]
pub(crate) struct FriendClickTracker {
    /// The friend the last press selected, if any.
    friend: Option<FriendKey>,
    /// When that press landed, in seconds since startup
    /// ([`DoubleClickWindow::now_secs`]).
    time: f64,
}

/// A pending, not-yet-confirmed grant of the **edit-my-objects** right — the one
/// right dangerous enough to gate behind a confirm dialog (the reference does the
/// same). `None` when no confirm is open. The see-online / see-on-map grants and
/// every revoke are immediate, so they never set this.
#[derive(Resource, Debug, Default)]
pub(crate) struct PendingGrantConfirm(Option<PendingGrant>);

/// The friend and full rights bitfield a confirmed grant would apply.
#[derive(Debug, Clone, Copy)]
struct PendingGrant {
    /// The friend whose granted rights would change.
    friend: FriendKey,
    /// The full rights bitfield to send on confirm (the current rights with the
    /// edit-objects bit set).
    rights: FriendRights,
}

/// Which of the People pane's sub-tabs a request wants fronted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeopleSubTab {
    /// The Friends list.
    Friends,
    /// The Groups list ([`crate::groups`]).
    Groups,
    /// The Blocked Residents & Objects list ([`crate::blocked`]).
    Blocked,
}

impl PeopleSubTab {
    /// This sub-tab's index in the sub-strip.
    const fn index(self) -> usize {
        match self {
            Self::Friends => FRIENDS_TAB_INDEX,
            Self::Groups => GROUPS_TAB_INDEX,
            Self::Blocked => BLOCKED_TAB_INDEX,
        }
    }
}

/// Bring the People pane to the front of the conversations strip with a given
/// sub-tab selected — how a menu entry reaches a list that lives two levels
/// inside the conversations floater (the menu bar's Comm ▸ Block List). The
/// request is **held** until the pane exists, since both it and the floater
/// hosting it are built by deferred commands.
#[derive(Message, Debug, Clone, Copy)]
pub struct OpenPeopleSubTab(pub PeopleSubTab);

/// A not-yet-applied [`OpenPeopleSubTab`], kept while the People pane is still
/// being built.
#[derive(Resource, Debug, Default)]
pub(crate) struct PendingPeopleSubTab(Option<PeopleSubTab>);

/// A request to sort the friends table by a column — written by a header click.
#[derive(Message, Debug, Clone, Copy)]
struct SortByColumn {
    /// The clicked column.
    column: SortColumn,
}

/// The persistent inner parts of a pooled friend row, updated in place on bind.
#[derive(Component)]
struct FriendRowParts {
    /// The presence-dot glyph node.
    presence: Entity,
    /// The name label node.
    label: Entity,
    /// The five permission-icon glyph nodes, in [`RIGHT_COLUMNS`] order (the
    /// three "They can …" columns, then the two "You can …").
    rights: Vec<Entity>,
}

/// The friend a pooled row currently presents (so a press knows who to select),
/// or `None` when the row is parked.
#[derive(Component, Debug, Clone, Copy)]
struct BoundFriend(Option<FriendKey>);

/// Which permission an **editable** (granted) rights checkbox toggles — only the
/// "They can …" cells carry the toggle observer that reads this.
#[derive(Component, Debug, Clone, Copy)]
struct RightCell {
    /// Which of the three rights this cell shows.
    kind: RightKind,
}

/// The friend a rights checkbox cell currently applies to (updated on bind), so a
/// toggle click acts on the right row without walking the hierarchy.
#[derive(Component, Debug, Clone, Copy)]
struct CellFriend(Option<FriendKey>);

/// The People plugin: the model + view + selection resources, the deferred tab
/// spawn, event ingest, name requests, selection, refresh, and row binding.
#[derive(Debug, Clone, Copy, Default)]
pub struct PeoplePlugin;

impl Plugin for PeoplePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<FriendsModel>()
            .init_resource::<SortState>()
            .init_resource::<FriendsView>()
            .init_resource::<SelectedFriend>()
            .init_resource::<FriendClickTracker>()
            .init_resource::<PendingGrantConfirm>()
            .init_resource::<PendingPeopleSubTab>()
            .add_message::<OpenPeopleSubTab>()
            .add_message::<SortByColumn>()
            .add_systems(Startup, register_people_settings)
            .add_systems(
                Update,
                (
                    spawn_people_tab.after(UiScaffoldSystems::SpawnRoot),
                    ingest_friend_events,
                    notify_friend_presence,
                    request_friend_names,
                    seed_friends_on_first_show,
                    refresh_friends_on_acceptance,
                    apply_people_sub_tab,
                    mirror_friend_selection,
                    seed_sort_from_settings.after(load_account_settings),
                    apply_sort,
                    rebuild_friends_view.run_if(crate::floater::floater_shown(
                        crate::conversations::CONVERSATIONS_FLOATER_ID,
                    )),
                    refresh_people.run_if(crate::floater::floater_shown(
                        crate::conversations::CONVERSATIONS_FLOATER_ID,
                    )),
                    // Deliberately *not* gated on the floater being shown: the gate
                    // would skip the frame a selection changed behind a hidden
                    // window, and the change flag it was waiting on is gone by the
                    // time the window comes back — the buttons would reopen greyed
                    // wrongly. Five colour comparisons behind change detection cost
                    // nothing to run either way.
                    refresh_friend_actions,
                    drive_grant_confirm,
                )
                    .chain()
                    .before(layout_virtual_lists),
            )
            .add_systems(
                Update,
                (populate_friend_rows, bind_friend_rows)
                    .chain()
                    .after(layout_virtual_lists),
            );
    }
}

// ---------------------------------------------------------------------------
// Spawn (deferred until the conversations floater exists)
// ---------------------------------------------------------------------------

/// Spawn the People tab and pane into the conversations floater's strip / panel
/// area, once ([`PeopleUi`] absent) and only after that floater exists
/// (`ConversationsUi` present). Runs each frame until it succeeds, then no-ops —
/// the robust alternative to Startup ordering across two plugins whose resources
/// are inserted by deferred commands.
fn spawn_people_tab(
    mut commands: Commands,
    conversations: Option<Res<ConversationsUi>>,
    people: Option<Res<PeopleUi>>,
    root: Res<UiRoot>,
    mut images: ResMut<Assets<Image>>,
) {
    if people.is_some() {
        return;
    }
    let Some(conversations) = conversations else {
        return;
    };
    let icons = PeopleIcons::generate(&mut images);
    let parts = spawn_people_pane(
        &mut commands,
        conversations.strip(),
        conversations.panel_area(),
        &icons,
        CHROME_FONT_SIZE,
    );
    let (confirm_overlay, confirm_text) = spawn_grant_confirm_modal(&mut commands, root.0);

    commands.insert_resource(PeopleUi {
        tab_button: parts.tab_button,
        pane: parts.pane,
        sub_strip: parts.sub_strip,
        friends_content: parts.friends_content,
        friends_table: parts.friends_table,
        friends_viewport: parts.friends_viewport,
        friend_actions: parts.friend_actions,
        groups_content: parts.groups_content,
        recent_content: parts.recent_content,
        blocked_content: parts.blocked_content,
        contact_sets_content: parts.contact_sets_content,
        name_arrow: parts.name_arrow,
        status_arrow: parts.status_arrow,
        icons,
        confirm_overlay,
        confirm_text,
    });
}

/// The People tab and pane as built into the conversations strip: everything
/// [`PeopleUi`] keeps of them bar the icons and the confirm modal, which live
/// outside the window.
struct PeoplePaneParts {
    /// The People tab's button on the conversations strip.
    tab_button: Entity,
    /// The People pane.
    pane: Entity,
    /// The Friends / Groups / Blocked / Contact Sets sub-tab strip.
    sub_strip: Entity,
    /// The Friends content column.
    friends_content: Entity,
    /// The friends table root.
    friends_table: Entity,
    /// The virtualized friends-list viewport.
    friends_viewport: Entity,
    /// The Friends action column's buttons.
    friend_actions: Vec<FriendActionButton>,
    /// The Groups sub-tab's (empty) content slot.
    groups_content: Entity,
    /// The Recent sub-tab's (empty) content slot.
    recent_content: Entity,
    /// The Blocked sub-tab's (empty) content slot.
    blocked_content: Entity,
    /// The Contact Sets sub-tab's (empty) content slot.
    contact_sets_content: Entity,
    /// The Name header's sort-direction arrow.
    name_arrow: Entity,
    /// The Status header's sort-direction arrow.
    status_arrow: Entity,
}

/// Build the People tab into `strip` (pinned first) and its pane into
/// `panel_area` at `font_size`: the sub-tab strip, the Friends content and the
/// three sub-tabs' empty slots. Shared by the live deferred spawn and the
/// Conversations floater's specimen ([`spawn_people_specimen`]).
fn spawn_people_pane(
    commands: &mut Commands,
    strip: DynamicTabStrip,
    panel_area: Entity,
    icons: &PeopleIcons,
    font_size: f32,
) -> PeoplePaneParts {
    // The pinned People tab — the strip's own widget tab, un-closable like
    // Nearby Chat, and **first**, above it, so every chat tab (nearby + IMs +
    // groups) stays grouped below. Its marker is what tells the conversations
    // strip that selecting it fronts this pane rather than a conversation.
    let tab_button = strip
        .add_tab(commands, TabCaption::Key(PEOPLE_TAB_KEY), Some(0))
        .button;
    commands.entity(tab_button).insert(ExternalStripTab);

    // The pane — hidden unless the People tab owns the strip.
    let pane = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                display: Display::None,
                padding: UiRect::all(Val::Px(6.0)),
                ..column(Val::Px(6.0))
            },
            Name::new("people-pane"),
            ChildOf(panel_area),
        ))
        .id();

    // The horizontal Friends / Groups / Blocked sub-tab strip.
    let sub_strip = spawn_tab_strip(
        commands,
        pane,
        &TabSpec {
            element: SUB_STRIP_ELEMENT,
            placement: TabPlacement::BlockStart,
            labels: &[
                FRIENDS_TAB_KEY.to_owned(),
                GROUPS_TAB_KEY.to_owned(),
                RECENT_TAB_KEY.to_owned(),
                BLOCKED_TAB_KEY.to_owned(),
                CONTACT_SETS_TAB_KEY.to_owned(),
            ],
            active: FRIENDS_TAB_INDEX,
            tab_index: 1,
            font_size,
            strip_width: None,
            ellipsis: DEFAULT_ELLIPSIS,
            translate_labels: true,
            names: &[],
        },
    );

    let (
        friends_content,
        friends_table,
        friends_viewport,
        name_arrow,
        status_arrow,
        friend_actions,
    ) = spawn_friends_content(commands, pane, icons, font_size);
    let groups_content = spawn_groups_content(commands, pane);
    let recent_content = spawn_recent_content(commands, pane);
    let blocked_content = spawn_blocked_content(commands, pane);
    let contact_sets_content = spawn_contact_sets_content(commands, pane);

    PeoplePaneParts {
        tab_button,
        pane,
        sub_strip,
        friends_content,
        friends_table,
        friends_viewport,
        friend_actions,
        groups_content,
        recent_content,
        blocked_content,
        contact_sets_content,
        name_arrow,
        status_arrow,
    }
}

// ---------------------------------------------------------------------------
// Gallery specimen (composed into the Conversations floater's)
// ---------------------------------------------------------------------------

/// Compose the People surface into a Conversations floater **specimen**'s strip
/// and panel area, as the live viewer composes it into the real window: the
/// pinned People tab and its pane ([`spawn_people_pane`]), then the three
/// sub-tabs' contents each module fills its slot with — the group list
/// ([`crate::groups::spawn_groups_list`]), the block list
/// ([`crate::blocked::spawn_blocked_list`]) and the contact-set panel
/// ([`crate::contact_sets_panel::spawn_contact_sets_list`]).
///
/// Live, those are four deferred systems that each wait for the one before to
/// insert its resource; a specimen host runs none of them, so this runs their
/// builders in one queued step. It is queued because the table icons are image
/// assets, which only a world can add: a host without an image store (the
/// layout sweep) gets unloaded icon handles, whose boxes are sized all the same.
/// The pane stays hidden, as it is live until the People tab is picked.
pub(crate) fn spawn_people_specimen(
    commands: &mut Commands,
    strip: DynamicTabStrip,
    panel_area: Entity,
    font_size: f32,
) {
    commands.queue(move |world: &mut World| {
        if let Err(error) =
            world.run_system_cached_with(compose_people_specimen, (strip, panel_area, font_size))
        {
            warn!("conversations specimen: the People pane was not composed: {error}");
        }
    });
}

/// The queued half of [`spawn_people_specimen`]: generate the icons where an
/// image store exists, then build the pane and fill its sub-tab slots.
fn compose_people_specimen(
    In((strip, panel_area, font_size)): In<(DynamicTabStrip, Entity, f32)>,
    mut commands: Commands,
    images: Option<ResMut<Assets<Image>>>,
) {
    let icons = images.map_or_else(PeopleIcons::unloaded, |mut images| {
        PeopleIcons::generate(&mut images)
    });
    let parts = spawn_people_pane(&mut commands, strip, panel_area, &icons, font_size);
    crate::groups::spawn_groups_list(&mut commands, parts.groups_content, font_size);
    crate::recent::spawn_recent_list(&mut commands, parts.recent_content, font_size);
    crate::blocked::spawn_blocked_list(&mut commands, parts.blocked_content, font_size);
    crate::contact_sets_panel::spawn_contact_sets_list(
        &mut commands,
        parts.contact_sets_content,
        font_size,
    );
}

/// Spawn the edit-objects grant-confirm modal: a full-window scrim (blocking
/// clicks behind it) centred on a warning box with the prompt and Cancel / Grant
/// buttons. Hidden until a grant is pending. Returns `(overlay, prompt_text)`.
fn spawn_grant_confirm_modal(commands: &mut Commands, root: Entity) -> (Entity, Entity) {
    let overlay = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(0.0),
                left: Val::Px(0.0),
                right: Val::Px(0.0),
                bottom: Val::Px(0.0),
                display: Display::None,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(CONFIRM_SCRIM),
            GlobalZIndex(CONFIRM_Z),
            // Block clicks (and the checkbox behind) while the modal is up.
            Pickable {
                should_block_lower: true,
                is_hoverable: true,
            },
            Name::new("people-grant-confirm-overlay"),
            ChildOf(root),
        ))
        .id();
    let box_node = commands
        .spawn((
            Node {
                max_width: Val::Px(360.0),
                padding: UiRect::all(Val::Px(14.0)),
                border: UiRect::all(Val::Px(1.0)),
                align_items: AlignItems::Stretch,
                ..column(Val::Px(12.0))
            },
            BorderColor::all(CONFIRM_BOX_BORDER),
            BackgroundColor(CONFIRM_BOX_BACKGROUND),
            Pickable {
                should_block_lower: true,
                is_hoverable: true,
            },
            Name::new("people-grant-confirm-box"),
            ChildOf(overlay),
        ))
        .id();
    let confirm_text = commands
        .spawn((
            Text::new(String::new()),
            UiFont::Sans.at(CHROME_FONT_SIZE),
            text_role(LABEL_COLOR),
            Pickable::IGNORE,
            Name::new("people-grant-confirm-text"),
            ChildOf(box_node),
        ))
        .id();
    let buttons = commands
        .spawn((
            Node {
                justify_content: JustifyContent::FlexEnd,
                ..row(Val::Px(8.0))
            },
            Name::new("people-grant-confirm-buttons"),
            ChildOf(box_node),
        ))
        .id();
    spawn_confirm_button(
        commands,
        buttons,
        GRANT_CONFIRM_NO_KEY,
        CONFIRM_CANCEL_BACKGROUND,
        false,
    );
    spawn_confirm_button(
        commands,
        buttons,
        GRANT_CONFIRM_YES_KEY,
        CONFIRM_GRANT_BACKGROUND,
        true,
    );
    (overlay, confirm_text)
}

/// Spawn one confirm-modal button (`grant` = the Grant button, else Cancel).
fn spawn_confirm_button(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    background: Color,
    grant: bool,
) {
    commands
        .spawn((
            Node {
                padding: UiRect::axes(Val::Px(12.0), Val::Px(5.0)),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(background),
            Pickable {
                should_block_lower: true,
                is_hoverable: true,
            },
            // A plain node, not a `Button`: the model learns its role here, and
            // its name from the caption it shows.
            Semantic::new(Role::Button).name_key(label_key),
            Name::new("people-grant-confirm-button"),
            ChildOf(parent),
        ))
        .with_child((
            Text::new(String::new()),
            UiFont::Sans.at(CHROME_FONT_SIZE),
            text_role(LABEL_COLOR),
            Translated::new(label_key),
            Pickable::IGNORE,
        ))
        .observe(
            move |mut press: On<PointerPress>,
                  mut pending: ResMut<PendingGrantConfirm>,
                  mut model: ResMut<FriendsModel>,
                  mut sl: MessageWriter<SlCommand>| {
                press.propagate(false);
                if press.button != PointerButton::Primary {
                    return;
                }
                let taken = pending.0.take();
                if grant && let Some(grant) = taken {
                    model.set_granted(grant.friend, grant.rights);
                    sl.write(SlCommand(Command::GrantUserRights {
                        target: grant.friend,
                        rights: grant.rights,
                    }));
                }
            },
        );
}

/// Spawn the Friends sub-tab content: a list column (a persistent, sortable table
/// header above the virtualized avatar list) beside a **trailing** column of
/// per-friend action buttons. Returns
/// `(content, table, viewport, name_arrow, status_arrow, action_buttons)`.
fn spawn_friends_content(
    commands: &mut Commands,
    pane: Entity,
    icons: &PeopleIcons,
    font_size: f32,
) -> (
    Entity,
    Entity,
    Entity,
    Entity,
    Entity,
    Vec<FriendActionButton>,
) {
    // The content is a row: the list column takes the width, the action column
    // sits at its trailing edge.
    let content = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                ..row(Val::Px(6.0))
            },
            Name::new("people-friends-content"),
            ChildOf(pane),
        ))
        .id();

    // The list column hosts the table widget (header + scrolling, resizable
    // columns) and flex-fills beside the action column.
    let list_column = commands
        .spawn((
            Node {
                flex_grow: 1.0,
                min_width: Val::Px(0.0),
                min_height: Val::Px(0.0),
                ..column(Val::ZERO)
            },
            Name::new("people-friends-list-column"),
            ChildOf(content),
        ))
        .id();
    let table = spawn_table(commands, list_column, &FRIENDS_TABLE, font_size);
    let table_root = table.root;
    let viewport = table.viewport;
    commands.entity(viewport).insert(TabIndex(2));
    commands
        .entity(table.header)
        .insert(BackgroundColor(HEADER_BACKGROUND));
    // The widget owns the Name / Status header cells (labels) — People adds its own
    // sort arrow + click that drives its bespoke 8-way sort — and hands over the two
    // rights groups as empty custom cells for the grouped icon sub-headers.
    let name_arrow =
        augment_sortable_header(commands, table.header_cell(0), SortColumn::Name, font_size);
    let status_arrow = augment_sortable_header(
        commands,
        table.header_cell(1),
        SortColumn::Online,
        font_size,
    );
    if let Some(cell) = table.header_cell(2) {
        fill_rights_group_header(commands, cell, GROUP_THEY_KEY, false, icons, font_size);
    }
    if let Some(cell) = table.header_cell(3) {
        fill_rights_group_header(commands, cell, GROUP_YOU_KEY, true, icons, font_size);
    }

    // The trailing action column — one button per [`FriendAction`], stacked and
    // acting on the current selection.
    let actions = commands
        .spawn((
            Node {
                width: Val::Px(ACTION_COL_WIDTH),
                flex_shrink: 0.0,
                align_items: AlignItems::Stretch,
                ..column(Val::Px(4.0))
            },
            Name::new("people-friends-actions"),
            ChildOf(content),
        ))
        .id();
    let friend_actions = FRIEND_ACTIONS
        .into_iter()
        .map(|action| spawn_action_button(commands, actions, action, font_size))
        .collect();

    (
        content,
        table_root,
        viewport,
        name_arrow,
        status_arrow,
        friend_actions,
    )
}

/// Add People's own sort control to a widget-built header cell: a click observer
/// that drives the bespoke [`SortState`] and a trailing sort-direction arrow node
/// (returned, updated by [`refresh_people`]). Used for the Name / Status columns,
/// whose ordering the friends list drives itself.
fn augment_sortable_header(
    commands: &mut Commands,
    cell: Option<Entity>,
    column: SortColumn,
    font_size: f32,
) -> Entity {
    let Some(cell) = cell else {
        return Entity::PLACEHOLDER;
    };
    commands.entity(cell).observe(sort_on_press(column));
    // The skin's `glyph::SORT` mark, in the accent `ACCENT_TEXT_CLASS` paints.
    commands
        .spawn((
            glyph::glyph_host(
                glyph::SORT,
                UiFont::Sans.at(font_size),
                [TEXT_CLASS, ACCENT_TEXT_CLASS],
            ),
            TextColor(SkinPalette::FALLBACK.accent),
            Node {
                flex_shrink: 0.0,
                margin: UiRect::left(Val::Px(2.0)),
                ..default()
            },
            Name::new("people-header-arrow"),
            ChildOf(cell),
        ))
        .id()
}

/// An observer that sorts by `column` on a primary-button press.
fn sort_on_press(column: SortColumn) -> impl Fn(On<PointerPress>, MessageWriter<SortByColumn>) {
    move |mut press: On<PointerPress>, mut sort: MessageWriter<SortByColumn>| {
        press.propagate(false);
        if press.button == PointerButton::Primary {
            sort.write(SortByColumn { column });
        }
    }
}

/// Fill a widget custom header cell with one permission-group header — a group
/// label above a row of one-letter, clickable column headers (online / map /
/// edit for the granted group, map / edit for the received one), sized to sit
/// over the row's matching rights cells. `received` selects the
/// granted-vs-received sort column each letter maps to.
fn fill_rights_group_header(
    commands: &mut Commands,
    parent: Entity,
    group_key: &'static str,
    received: bool,
    icons: &PeopleIcons,
    font_size: f32,
) {
    let group = commands
        .spawn((
            Node {
                width: Val::Px(group_width(received)),
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                ..column(Val::Px(1.0))
            },
            Pickable::IGNORE,
            ChildOf(parent),
        ))
        .id();
    commands.spawn((
        Text::new(String::new()),
        UiFont::Sans.at(font_size),
        text_role(HEADER_TEXT_COLOR),
        Translated::new(group_key),
        Pickable::IGNORE,
        ChildOf(group),
    ));
    let letters = commands
        .spawn((
            Node {
                flex_shrink: 0.0,
                ..default()
            },
            Pickable::IGNORE,
            ChildOf(group),
        ))
        .id();
    for &kind in group_kinds(received) {
        let cell = commands
            .spawn((
                Node {
                    width: Val::Px(RIGHT_COL_WIDTH),
                    flex_shrink: 0.0,
                    justify_content: JustifyContent::Center,
                    ..default()
                },
                Pickable {
                    should_block_lower: true,
                    is_hoverable: true,
                },
                ChildOf(letters),
            ))
            .observe(sort_on_press(SortColumn::Right(received, kind)))
            .id();
        commands.spawn((
            ImageNode {
                color: HEADER_TEXT_COLOR,
                ..ImageNode::new(icons.kind_icon(kind))
            },
            Node {
                width: Val::Px(ICON_DISPLAY),
                height: Val::Px(ICON_DISPLAY),
                ..default()
            },
            Pickable::IGNORE,
            ChildOf(cell),
        ));
    }
}

/// Spawn one action-column button wired to `action`.
fn spawn_action_button(
    commands: &mut Commands,
    actions: Entity,
    action: FriendAction,
    font_size: f32,
) -> FriendActionButton {
    let spawned = ui_spawn::spawn_button(
        commands,
        actions,
        ButtonSpec::flat(UiLabel::key(action.label_key()), "people-friends-action")
            .colors(ACTION_BACKGROUND, ACTION_BACKGROUND)
            .label_color(LABEL_COLOR)
            .class(ACTION_BUTTON_CLASS)
            .label_class(TEXT_CLASS)
            .font_size(font_size),
    );
    let button = spawned.button;
    commands.entity(button).observe(
        move |mut press: On<PointerPress>,
              selected: Res<SelectedFriend>,
              view: Res<FriendsView>,
              model: Res<FriendsModel>,
              mut sl: MessageWriter<SlCommand>,
              mut blocks: MessageWriter<RequestBlock>,
              mut conferences: MessageWriter<StartConference>,
              mut profiles: MessageWriter<OpenAvatarProfile>| {
            press.propagate(false);
            if press.button != PointerButton::Primary {
                return;
            }
            let friends = selected.all();
            let Some(primary) = selected.primary() else {
                return;
            };
            // A greyed button must really be inert: Bevy's disabled marker is
            // advisory, so the refusal lives here and the greying in
            // `refresh_friend_actions` reads the same predicate.
            if !friend_action_enabled(action, friends, &view) {
                return;
            }
            match action {
                // One row is an IM, several are one ad-hoc conference —
                // the reference's own count branch, made by the shared
                // verb rather than here.
                FriendAction::Im => {
                    conferences.write(StartConference::with(
                        friends.iter().copied().map(AgentKey::from).collect(),
                    ));
                }
                // A profile is one avatar's window, so it opens for the
                // row the selection leads with.
                FriendAction::Profile => {
                    profiles.write(OpenAvatarProfile {
                        agent: AgentKey::from(primary),
                    });
                }
                // Blocking is per resident, and each goes through the
                // guarded request (which confirms before muting).
                FriendAction::Block => {
                    for friend in friends {
                        let agent = AgentKey::from(*friend);
                        let name = model.name_of(agent).unwrap_or_default().to_owned();
                        blocks.write(RequestBlock::new(agent.uuid(), name, MuteType::Agent));
                    }
                }
                // One offer names everyone it can reach — the message's
                // target is already a list, and the reference filters that
                // list to whoever can receive an offer rather than naming
                // offline friends the grid will drop.
                FriendAction::OfferTeleport => {
                    sl.write(SlCommand(Command::OfferTeleport {
                        targets: friends
                            .iter()
                            .copied()
                            .filter(|friend| can_offer_teleport(*friend, &view))
                            .map(AgentKey::from)
                            .collect(),
                        message: String::new(),
                    }));
                }
                FriendAction::RemoveFriend => {
                    for friend in friends {
                        if let Some(command) = friend_command(action, *friend) {
                            sl.write(SlCommand(command));
                        }
                    }
                }
            }
        },
    );
    FriendActionButton { action, button }
}

/// Spawn the Groups sub-tab content container — an empty column, hidden until the
/// Groups sub-tab is selected. The group **list** that fills it is
/// [`crate::groups`]'s job (the `viewer-social-groups` task); this pane only owns
/// the slot and its Friends / Groups visibility toggle, exactly as the People pane
/// itself is a slot hosted in the `ConversationsUi` strip.
fn spawn_groups_content(commands: &mut Commands, pane: Entity) -> Entity {
    commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                display: Display::None,
                ..column(Val::ZERO)
            },
            Name::new("people-groups-content"),
            ChildOf(pane),
        ))
        .id()
}

/// Spawn the Recent sub-tab content container — the same empty, hidden slot
/// arrangement as [`spawn_groups_content`]; the recent-people list that fills
/// it is [`crate::recent`]'s job (the `viewer-recent-people` task).
fn spawn_recent_content(commands: &mut Commands, pane: Entity) -> Entity {
    commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                display: Display::None,
                ..column(Val::ZERO)
            },
            Name::new("people-recent-content"),
            ChildOf(pane),
        ))
        .id()
}

/// Spawn the Contact Sets sub-tab content container — the same empty, hidden
/// slot arrangement as [`spawn_groups_content`]; the contact-set UI that fills
/// it is [`crate::contact_sets_panel`]'s job (the `viewer-contact-sets` task).
fn spawn_contact_sets_content(commands: &mut Commands, pane: Entity) -> Entity {
    commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                display: Display::None,
                ..column(Val::ZERO)
            },
            Name::new("people-contact-sets-content"),
            ChildOf(pane),
        ))
        .id()
}

/// Spawn the Blocked sub-tab content container — the same empty, hidden slot
/// arrangement as [`spawn_groups_content`]; the block list that fills it is
/// [`crate::blocked`]'s job (the `viewer-block-list` task).
fn spawn_blocked_content(commands: &mut Commands, pane: Entity) -> Entity {
    commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                display: Display::None,
                ..column(Val::ZERO)
            },
            Name::new("people-blocked-content"),
            ChildOf(pane),
        ))
        .id()
}

// ---------------------------------------------------------------------------
// Ingest / names
// ---------------------------------------------------------------------------

/// Fold every friend-relevant inbound event into [`FriendsModel`].
fn ingest_friend_events(mut events: MessageReader<SlEvent>, mut model: ResMut<FriendsModel>) {
    for event in events.read() {
        match &event.0 {
            SlSessionEvent::FriendList(friends) => model.note_friends(friends),
            SlSessionEvent::FriendsSnapshot(presence) => model.apply_snapshot(presence),
            SlSessionEvent::FriendsOnline(friends) => model.set_online(friends, true),
            SlSessionEvent::FriendsOffline(friends) => model.set_online(friends, false),
            SlSessionEvent::FriendRightsChanged {
                friend_id,
                rights,
                granted_to_us,
            } => model.update_rights(*friend_id, *rights, *granted_to_us),
            SlSessionEvent::FriendshipTerminated { other } => model.remove(*other),
            SlSessionEvent::AvatarNames(names) => {
                for name in names {
                    model.note_name(name.id, &name.legacy_name());
                }
            }
            _other => {}
        }
    }
}

/// Request legacy names for any friend whose name is not yet resolved, once each
/// (the `requested` guard mirrors [`crate::avatars`]'s name-request pattern).
fn request_friend_names(
    model: Res<FriendsModel>,
    mut requested: Local<BTreeSet<AgentKey>>,
    mut commands: MessageWriter<SlCommand>,
) {
    if !model.is_changed() {
        return;
    }
    let wanted: Vec<AgentKey> = model
        .unnamed()
        .into_iter()
        .filter(|agent| !requested.contains(agent))
        .collect();
    if wanted.is_empty() {
        return;
    }
    for agent in &wanted {
        requested.insert(*agent);
    }
    commands.write(SlCommand(Command::RequestAvatarNames(wanted)));
}

// ---------------------------------------------------------------------------
// Selection / view / refresh
// ---------------------------------------------------------------------------

/// Seed the buddy list with a [`Command::QueryFriends`] the first time the
/// People pane is fronted — by its tab on the strip or by a menu asking for one
/// of its sub-tabs — after which the granular friend events keep it live.
fn seed_friends_on_first_show(
    focus: Res<StripFocus>,
    mut seeded: Local<bool>,
    mut commands: MessageWriter<SlCommand>,
) {
    if *seeded || !focus.is_external() {
        return;
    }
    *seeded = true;
    commands.write(SlCommand(Command::QueryFriends));
}

/// Re-read the buddy list when a friendship forms mid-session because the other
/// side accepted our offer (an inbound `FriendshipAccepted` IM). The session
/// adds the friend to its cache, but no friend event says so, and the model
/// only folds those — so without this the new friend appeared in the Friends
/// list only after a relog. (Accepting *their* offer asks the same way, from
/// the offer card.)
fn refresh_friends_on_acceptance(
    mut events: MessageReader<SlEvent>,
    mut commands: MessageWriter<SlCommand>,
) {
    let accepted = events.read().any(|event| {
        matches!(&event.0, SlSessionEvent::InstantMessageReceived(im)
            if im.dialog == ImDialog::FriendshipAccepted)
    });
    if accepted {
        commands.write(SlCommand(Command::QueryFriends));
    }
}

/// Front the People pane with the requested sub-tab selected, retrying each
/// frame until the pane exists ([`PeopleUi`] and the sub-strip are spawned by
/// deferred commands, so a menu pick can land a frame or two early).
fn apply_people_sub_tab(
    mut requests: MessageReader<OpenPeopleSubTab>,
    mut pending: ResMut<PendingPeopleSubTab>,
    ui: Option<Res<PeopleUi>>,
    mut focus: ResMut<StripFocus>,
    mut strips: Query<&mut TabStrip>,
) {
    for request in requests.read() {
        pending.0 = Some(request.0);
    }
    let Some(wanted) = pending.0 else {
        return;
    };
    let Some(ui) = ui else {
        return;
    };
    let Ok(mut strip) = strips.get_mut(ui.sub_strip) else {
        return;
    };
    pending.0 = None;
    let index = wanted.index();
    if strip.active != index {
        strip.active = index;
    }
    focus.take_external();
}

/// Register the persisted friends-sort setting (its declared default is the
/// natural order) so the account file that loads at login is coerced to a string.
fn register_people_settings(settings: Option<ResMut<ViewerSettings>>) {
    let Some(mut settings) = settings else {
        return;
    };
    settings.register_in(
        PEOPLE_SETTINGS_SECTION,
        FRIENDS_SORT_SETTING,
        SettingValue::String(SortState::default().encode()),
        "setting-desc-friends_sort",
    );
    // The widget-owned friends column widths (draggable columns).
    register_table_settings(&mut settings, PEOPLE_SETTINGS_SECTION, &FRIENDS_TABLE);
    // The friend online / offline toast gate (the alerts tab's headline row).
    settings.register_in(
        &[crate::notifications::NOTIFICATIONS_SECTION],
        SETTING_FRIEND_NOTIFY,
        SettingValue::Bool(true),
        "setting-desc-ChatOnlineNotification",
    );
    settings.register_in(
        &[crate::notifications::NOTIFICATIONS_SECTION],
        SETTING_CONTACT_SET_NOTIFY,
        SettingValue::Bool(false),
        "setting-desc-ContactSetsNotificationToast",
    );
}

/// Raise a `FriendOnlineOffline` tip as friends come and go — the reference's
/// `ChatOnlineNotification` toasts — gated by [`SETTING_FRIEND_NOTIFY`]. A
/// separate reader so [`ingest_friend_events`] stays a pure model feed; the
/// per-agent context makes the `unique` template replace a stale
/// opposite-state tip for the same friend instead of stacking. The name falls
/// back to the short-id placeholder exactly like the list rows, so the
/// post-login burst (one `OnlineNotification` per online friend) never blocks
/// on name resolution.
///
/// With the global toggle off there is still the **per-set** path
/// (`viewer-contact-set-presence-extras`): a friend in a contact set marked to
/// notify is announced anyway, provided [`SETTING_CONTACT_SET_NOTIFY`] is on —
/// the reference's own two-part gate in `llnotificationtiphandler`, which is why
/// the decision is per friend rather than one early return.
///
/// Each tip raised is also written into an **open** IM with that friend as a
/// system line ([`crate::incoming_im::friend_status_line`]), as the reference's
/// `on_avatar_name_cache_notify` does; it never opens one.
fn notify_friend_presence(
    mut events: MessageReader<SlEvent>,
    model: Res<FriendsModel>,
    sets: Option<Res<crate::contact_sets::ContactSets>>,
    settings: Option<Res<ViewerSettings>>,
    translator: Translator,
    mut show: MessageWriter<crate::notifications::ShowNotification>,
    mut notices: MessageWriter<crate::conversations::ConversationNotice>,
) {
    let enabled = settings
        .as_deref()
        .and_then(|settings| settings.store().get_bool(SETTING_FRIEND_NOTIFY).ok())
        .unwrap_or(true);
    let by_set = settings
        .as_deref()
        .and_then(|settings| settings.store().get_bool(SETTING_CONTACT_SET_NOTIFY).ok())
        .unwrap_or(false);
    for event in events.read() {
        let (friends, online) = match &event.0 {
            SlSessionEvent::FriendsOnline(friends) => (friends, true),
            SlSessionEvent::FriendsOffline(friends) => (friends, false),
            _other => continue,
        };
        if !enabled && !by_set {
            continue;
        }
        let status = translator.get(if online {
            "notification-friend-status-online"
        } else {
            "notification-friend-status-offline"
        });
        for friend in friends {
            let agent = AgentKey::from(*friend);
            if !enabled && !sets.as_deref().is_some_and(|sets| sets.notifies(agent)) {
                continue;
            }
            let name = model
                .shown_name_of(agent)
                .map_or_else(|| short_id(agent.uuid()), ToOwned::to_owned);
            let notification = crate::notifications::ShowNotification::new("FriendOnlineOffline")
                .arg("NAME", name)
                .arg("STATUS", status.clone())
                .with_context(agent.uuid().to_string());
            // The same words go into an open IM with that friend, as a system
            // line (the reference's online / offline notification handler in
            // `LLIMModel`); whether its tab
            // lights up is `FSIMChatFlashOnFriendStatusChange`'s.
            notices.write(crate::incoming_im::friend_status_line(
                agent,
                crate::notifications::substitute(
                    &translator.get("notification-friend-online-offline"),
                    &notification.args,
                ),
                settings.as_deref(),
            ));
            show.write(notification);
        }
    }
}

/// Seed the sort order from the persisted value, once, after the per-avatar
/// account scope is loaded (mirrors [`crate::floater_persist`]'s seed stage).
fn seed_sort_from_settings(
    settings: Option<Res<ViewerSettings>>,
    mut model: ResMut<FriendsModel>,
    mut sort: ResMut<SortState>,
    mut seeded: Local<bool>,
) {
    if *seeded {
        return;
    }
    let Some(settings) = settings else {
        return;
    };
    if !settings.account_loaded() {
        return;
    }
    *seeded = true;
    if let Ok(encoded) = settings.store().get_str(FRIENDS_SORT_SETTING) {
        *sort = SortState::parse(encoded);
        model.touch();
    }
}

/// Apply header-click sort requests to the model and persist the new order to the
/// account settings (saved immediately, since a sort click is a rare action).
fn apply_sort(
    mut events: MessageReader<SortByColumn>,
    mut model: ResMut<FriendsModel>,
    mut sort: ResMut<SortState>,
    settings: Option<ResMut<ViewerSettings>>,
) {
    let mut encoded = None;
    for event in events.read() {
        sort.click(event.column);
        model.touch();
        encoded = Some(sort.encode());
    }
    let Some(encoded) = encoded else {
        return;
    };
    if let Some(mut settings) = settings
        && settings.account_loaded()
    {
        settings.set_account(FRIENDS_SORT_SETTING, SettingValue::String(encoded));
        settings.save_async();
    }
}

/// Rebuild `FriendsView` whenever the model's revision advances, resetting the
/// list scroll to the top so the new order is read from its start.
///
/// The list is **also** re-sized whenever its count disagrees with the view: the
/// buddy list arrives with the login reply, which can be a frame or two before
/// the pane exists (it waits on the conversations strip), and stamping the
/// revision then would leave the widget at zero rows until some *later* model
/// change happened to rebuild it — the same trap
/// [`crate::groups::rebuild_groups_view`] documents, where there is no later
/// change at all.
fn rebuild_friends_view(
    model: Res<FriendsModel>,
    sort: Res<SortState>,
    mut view: ResMut<FriendsView>,
    ui: Option<Res<PeopleUi>>,
    mut selection: ResMut<SelectedFriend>,
    mut lists: Query<&mut VirtualList>,
    mut tables: Query<&mut TableState>,
) {
    let rebuilt = view.built_revision != model.revision();
    if rebuilt {
        view.built_revision = model.revision();
        view.rows = ordered(&model, &sort);
    }
    let Some(ui) = ui else {
        return;
    };
    if let Ok(mut list) = lists.get_mut(ui.friends_viewport) {
        if rebuilt {
            list.item_count = view.rows.len();
            list.scroll_to_top();
        } else if list.item_count != view.rows.len() {
            // A pane that appeared after the buddy list: adopt the rows already
            // built, leaving the scroll where the user put it.
            list.item_count = view.rows.len();
        }
    }
    if !rebuilt {
        return;
    }
    // Put the same people back onto their new row indices. This is deliberately
    // not read back as a selection *event*: nothing was selected, the rows
    // moved.
    if let Ok(mut table) = tables.get_mut(ui.friends_table) {
        let (indices, anchor) = selection.reproject(&view);
        table.set_selection(indices, anchor);
        selection.read_revision = table.selection_revision();
    }
}

/// Mirror the table widget's click-driven selection into the friend-keyed one —
/// the friends list's half of the arrangement [`crate::radar`] documents: the
/// widget answers in data indices, which mean something only against the row
/// order they were clicked in, so they are read through into [`FriendKey`]s
/// before the actions consume them and before the next rebuild re-sorts.
fn mirror_friend_selection(
    view: Res<FriendsView>,
    ui: Option<Res<PeopleUi>>,
    mut selection: ResMut<SelectedFriend>,
    tables: Query<&TableState>,
) {
    let Some(ui) = ui else {
        return;
    };
    let Ok(table) = tables.get(ui.friends_table) else {
        return;
    };
    if table.selection_revision() == selection.read_revision {
        return;
    }
    selection.read_revision = table.selection_revision();
    selection.friends = table
        .selected()
        .iter()
        .filter_map(|index| view.rows.get(*index))
        .map(|row| row.friend)
        .collect();
    selection.anchor = table
        .anchor()
        .and_then(|index| view.rows.get(index))
        .map(|row| row.friend);
}

/// Grey each Friends action button the current selection cannot support, from the
/// same [`friend_action_enabled`] predicate its press refusal uses — so an empty
/// selection stops offering five buttons that do nothing, and Offer Teleport
/// shows as unavailable for a selection nobody in is online to receive it.
fn refresh_friend_actions(
    selected: Res<SelectedFriend>,
    view: Res<FriendsView>,
    ui: Option<Res<PeopleUi>>,
    mut commands: Commands,
    disabled: DisabledButtons,
) {
    let Some(ui) = ui else {
        return;
    };
    if !selected.is_changed() && !view.is_changed() && !ui.is_added() {
        return;
    }
    for entry in &ui.friend_actions {
        let enabled = friend_action_enabled(entry.action, selected.all(), &view);
        set_action_button_enabled(&mut commands, &disabled, entry.button, enabled);
    }
}

/// The People pane's chrome, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the strips (the
/// conversations strip the People tab sits on, and the pane's own sub-strip),
/// the People tab's place on the first, the display flags of the pane and its
/// four sub-tab contents, and the two sort arrows' direction classes.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct PeopleChrome<'w, 's> {
    /// Both strips' selections.
    strips: Query<'w, 's, &'static mut TabStrip>,
    /// The People tab's place on the conversations strip.
    tabs: Query<'w, 's, &'static TabButton>,
    /// The pane's and the sub-tab contents' display flags.
    nodes: Query<'w, 's, &'static mut Node>,
    /// The two sort arrows' direction classes.
    classes: Query<'w, 's, &'static mut ClassList>,
}

/// Keep the People surface in step: the People tab active on the strip while
/// the strip focus is external, the pane visibility, the Friends / Groups sub-content switch, and
/// the Name / Status sort-direction arrows from the primary sort key.
fn refresh_people(
    focus: Res<StripFocus>,
    ui: Option<Res<PeopleUi>>,
    sort: Res<SortState>,
    conversations: Option<Res<ConversationsUi>>,
    mut chrome: PeopleChrome,
) {
    let Some(ui) = ui else {
        return;
    };
    let active = focus.is_external();

    // Sort-direction arrows: only the primary (most-significant) column shows one.
    let primary = sort.primary();
    set_arrow(
        &mut chrome.classes,
        ui.name_arrow,
        sort_arrow(primary, SortColumn::Name),
    );
    set_arrow(
        &mut chrome.classes,
        ui.status_arrow,
        sort_arrow(primary, SortColumn::Online),
    );

    // Fronted by something other than a click on the tab itself (a menu
    // asking for a sub-tab): the strip follows, and its `:checked` is the
    // selected look.
    if active
        && let Some(conversations) = conversations.as_deref()
        && let Ok(tab) = chrome.tabs.get(ui.tab_button)
    {
        select_strip_tab(&mut chrome.strips, conversations.strip().strip, tab.index);
    }

    set_display(&mut chrome.nodes, ui.pane, active);

    // Switch the Friends / Groups / Blocked / Contact Sets content from the
    // sub-strip's active tab (an unreadable strip falls back to Friends, the
    // default tab).
    let sub_tab = chrome
        .strips
        .get(ui.sub_strip)
        .map_or(FRIENDS_TAB_INDEX, |strip| strip.active);
    set_display(
        &mut chrome.nodes,
        ui.friends_content,
        sub_tab == FRIENDS_TAB_INDEX,
    );
    set_display(
        &mut chrome.nodes,
        ui.groups_content,
        sub_tab == GROUPS_TAB_INDEX,
    );
    set_display(
        &mut chrome.nodes,
        ui.recent_content,
        sub_tab == RECENT_TAB_INDEX,
    );
    set_display(
        &mut chrome.nodes,
        ui.blocked_content,
        sub_tab == BLOCKED_TAB_INDEX,
    );
    set_display(
        &mut chrome.nodes,
        ui.contact_sets_content,
        sub_tab == CONTACT_SETS_TAB_INDEX,
    );
}

/// Toggle a node shown / hidden only on a real change.
fn set_display(nodes: &mut Query<&mut Node>, entity: Entity, shown: bool) {
    let wanted = if shown { Display::Flex } else { Display::None };
    if let Ok(mut node) = nodes.get_mut(entity)
        && node.display != wanted
    {
        node.display = wanted;
    }
}

/// The direction a header's arrow shows: ascending (`Some(true)`) or
/// descending when `column` is the primary sort key, else `None` (only the
/// most-significant column is marked).
fn sort_arrow(primary: Option<(SortColumn, bool)>, column: SortColumn) -> Option<bool> {
    match primary {
        Some((key, ascending)) if key == column => Some(ascending),
        _other => None,
    }
}

/// Put a header arrow in `direction`'s state class, touching it only on a real
/// change. The mark each direction wears is the skin's.
fn set_arrow(classes: &mut Query<&mut ClassList>, entity: Entity, direction: Option<bool>) {
    set_state_class_on(
        classes,
        entity,
        glyph::SORT_ASCENDING,
        direction == Some(true),
    );
    set_state_class_on(
        classes,
        entity,
        glyph::SORT_DESCENDING,
        direction == Some(false),
    );
}

// ---------------------------------------------------------------------------
// Row pool: populate + bind
// ---------------------------------------------------------------------------

/// Build the inner nodes of each freshly-pooled friend row once (a presence dot
/// and a name label) and wire its click to select the friend.
fn populate_friend_rows(
    mut commands: Commands,
    ui: Option<Res<PeopleUi>>,
    new_rows: Query<(Entity, &ChildOf), Added<VirtualRow>>,
) {
    let Some(ui) = ui else {
        return;
    };
    for (row_entity, child_of) in &new_rows {
        if child_of.parent() != ui.friends_viewport {
            continue;
        }
        // The widget builds the row node + the Name (text, ellipsis) and Status
        // (text, centred) cells, plus the two empty custom cells for the rights
        // groups. People fills the rights cells and binds the two text cells.
        let cells = spawn_table_row(&mut commands, row_entity, ui.friends_table, &FRIENDS_TABLE);
        let (Some(label), Some(presence), Some(they_cell), Some(you_cell)) =
            (cells.cell(0), cells.cell(1), cells.cell(2), cells.cell(3))
        else {
            continue;
        };
        // The two rights groups, in the same order as the header: "They can …"
        // (granted, editable checkboxes) then "You can …" (received, read-only).
        let mut rights = spawn_row_rights_group(&mut commands, they_cell, false, &ui.icons);
        rights.extend(spawn_row_rights_group(
            &mut commands,
            you_cell,
            true,
            &ui.icons,
        ));
        // The dot is always in one of its two presence states, so it spawns in
        // the resting one rather than classless; `bind_friend_rows` settles it
        // on the same frame it takes a friend.
        //
        // The dot is the skin's `glyph::PRESENCE` mark, filled under the
        // online class that also colours it — so the mark and its colour are
        // one state, and cannot disagree.
        commands.entity(presence).insert((
            PseudoElementsSupport,
            ClassList::new_with_classes([
                glyph::GLYPH_CLASS,
                glyph::PRESENCE,
                PRESENCE_OFFLINE_CLASS,
            ]),
        ));
        commands
            .entity(row_entity)
            .insert((
                FriendRowParts {
                    presence,
                    label,
                    rights,
                },
                BoundFriend(None),
            ))
            .observe(on_friend_row_press);
    }
}

/// Fill a row's rights custom cell with one permission group (a checkbox cell
/// for each of [`group_kinds`]) and return the checkbox [`ImageNode`]
/// entities, in that order.
///
/// A granted (`received == false`) cell is an editable checkbox with a toggle
/// observer; a received cell is a read-only indicator. The default image is the
/// empty checkbox — [`bind_friend_rows`] swaps in the ticked one and the tint.
fn spawn_row_rights_group(
    commands: &mut Commands,
    parent: Entity,
    received: bool,
    icons: &PeopleIcons,
) -> Vec<Entity> {
    let group = commands
        .spawn((
            Node {
                width: Val::Px(group_width(received)),
                flex_shrink: 0.0,
                ..default()
            },
            Pickable::IGNORE,
            ChildOf(parent),
        ))
        .id();
    group_kinds(received)
        .iter()
        .map(|&kind| {
            let cell = commands
                .spawn((
                    Node {
                        width: Val::Px(RIGHT_COL_WIDTH),
                        flex_shrink: 0.0,
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    ChildOf(group),
                ))
                .id();
            let checkbox = commands
                .spawn((
                    ImageNode::new(icons.checkbox(false)),
                    ClassList::new_with_classes([RIGHTS_CELL_CLASS]),
                    Node {
                        width: Val::Px(ICON_DISPLAY),
                        height: Val::Px(ICON_DISPLAY),
                        ..default()
                    },
                    RightCell { kind },
                    CellFriend(None),
                    // An icon says nothing in words: the box is named by the right
                    // and its direction, as the column header's icon shows it.
                    Semantic::new(Role::Checkbox).name_key(kind.name_key(received)),
                    // Only granted rights are editable; a received cell is read-only.
                    if received {
                        Pickable::IGNORE
                    } else {
                        Pickable {
                            should_block_lower: true,
                            is_hoverable: true,
                        }
                    },
                    ChildOf(cell),
                ))
                .id();
            if received {
                // Read-only in fact, not merely in styling: a received cell gets no
                // toggle observer below. Saying so with the marker is what
                // `:checked:disabled` selects on, and it tells the accessibility
                // tree what the tint used to say only to the eye.
                commands
                    .entity(checkbox)
                    .insert(bevy::ui::InteractionDisabled);
            } else {
                commands.entity(checkbox).observe(on_toggle_right);
            }
            checkbox
        })
        .collect()
}

/// A granted-rights checkbox was clicked: flip that right and send the update
/// (optimistically flipping the model too, so the box ticks immediately).
///
/// **Granting** the dangerous **edit-my-objects** right instead opens a confirm
/// modal ([`PendingGrantConfirm`]) — nothing is sent until it is confirmed.
/// Revoking edit-objects, and toggling see-online / see-on-map either way, apply
/// immediately.
fn on_toggle_right(
    mut press: On<PointerPress>,
    cells: Query<(&RightCell, &CellFriend)>,
    mut model: ResMut<FriendsModel>,
    mut pending: ResMut<PendingGrantConfirm>,
    mut sl: MessageWriter<SlCommand>,
) {
    if press.button != PointerButton::Primary {
        return;
    }
    // The box's click is the box's: bubbled to the row it would count towards
    // the row's double-click, and ticking then unticking a right quickly
    // opened an IM with the friend.
    press.propagate(false);
    let Ok((cell, friend)) = cells.get(press.entity) else {
        return;
    };
    let Some(friend) = friend.0 else {
        return;
    };
    let Some(current) = model.granted_rights(friend) else {
        return;
    };
    let updated = toggled_rights(current, cell.kind);
    // Granting edit-my-objects (the bit is going from off to on) needs a confirm;
    // everything else applies at once.
    if cell.kind == RightKind::Edit && !current.can_modify_objects() {
        pending.0 = Some(PendingGrant {
            friend,
            rights: updated,
        });
        return;
    }
    model.set_granted(friend, updated);
    sl.write(SlCommand(Command::GrantUserRights {
        target: friend,
        rights: updated,
    }));
}

/// Show / hide the grant-confirm modal from [`PendingGrantConfirm`], filling the
/// prompt with the pending friend's name.
fn drive_grant_confirm(
    pending: Res<PendingGrantConfirm>,
    ui: Option<Res<PeopleUi>>,
    model: Res<FriendsModel>,
    translator: Translator,
    mut nodes: Query<&mut Node>,
    mut texts: Query<&mut Text>,
) {
    let Some(ui) = ui else {
        return;
    };
    set_display(&mut nodes, ui.confirm_overlay, pending.0.is_some());
    if let Some(grant) = &pending.0 {
        let agent = AgentKey::from(grant.friend);
        let name = model
            .shown_name_of(agent)
            .map_or_else(|| short_id(agent.uuid()), ToOwned::to_owned);
        let prompt = translator.format(
            GRANT_CONFIRM_PROMPT_KEY,
            &TransArgs::new().text("name", &name),
        );
        if let Ok(mut text) = texts.get_mut(ui.confirm_text)
            && text.0 != prompt
        {
            text.0 = prompt;
        }
    }
}

/// Bind each pooled friend row to the [`FriendRow`] it now points at — on the
/// frame the view rebuilt or this row's index changed. The row's *selection*
/// tint is not painted here: the table widget owns it
/// ([`crate::ui_table`]'s `apply_table_selection_highlight`), since the list
/// went multi-select.
fn bind_friend_rows(
    view: Res<FriendsView>,
    ui: Option<Res<PeopleUi>>,
    mut rows: Query<(
        Entity,
        Ref<VirtualRow>,
        &ChildOf,
        &FriendRowParts,
        &mut BoundFriend,
    )>,
    mut texts: Query<&mut Text>,
    mut classes: Query<&mut ClassList>,
    mut checkboxes: Query<(&mut ImageNode, &mut CellFriend)>,
    mut commands: Commands,
) {
    let Some(ui) = ui else {
        return;
    };
    let refresh_all = view.is_changed();
    for (row_entity, row, child_of, parts, mut bound) in &mut rows {
        if child_of.parent() != ui.friends_viewport {
            continue;
        }
        if !refresh_all && !row.is_changed() {
            continue;
        }
        let Some(index) = row.index else {
            continue;
        };
        let Some(friend_row) = view.rows.get(index) else {
            continue;
        };
        bound.0 = Some(friend_row.friend);
        // The row doubles as an inventory drag-and-drop give target: dropping
        // an item on a friend's row offers it to them.
        commands
            .entity(row_entity)
            .insert(crate::inventory_drag::AgentDropTarget(friend_row.agent));
        // The dot's colour is the skin's, and the pair is exclusive: there is
        // no third presence, so neither class has a resting rule to fall to.
        set_state_class_on(
            &mut classes,
            parts.presence,
            PRESENCE_ONLINE_CLASS,
            friend_row.online,
        );
        set_state_class_on(
            &mut classes,
            parts.presence,
            PRESENCE_OFFLINE_CLASS,
            !friend_row.online,
        );
        if let Ok(mut text) = texts.get_mut(parts.label) {
            set_text(&mut text, &friend_row.name);
        }
        // The six permission checkboxes — the ticked / empty icon and the tint by
        // set-ness and direction, plus the friend the (editable) cell now acts on.
        for (checkbox, column) in parts.rights.iter().zip(RIGHT_COLUMNS) {
            let set = column_is_set(friend_row, column);
            if let Ok((mut image, mut cell_friend)) = checkboxes.get_mut(*checkbox) {
                // The icon asset is still ours to swap. A skin *could* choose
                // it (`-bevy-image`, as the parcel icons do), but giving these
                // cells skin art is `viewer-skin-icon-set`'s business. The
                // *tint* is the skin's, through `Checked`.
                let wanted = ui.icons.checkbox(set);
                if image.image != wanted {
                    image.image = wanted;
                }
                cell_friend.0 = Some(friend_row.friend);
            }
            if set {
                commands.entity(*checkbox).insert(Checked);
            } else {
                commands.entity(*checkbox).remove::<Checked>();
            }
        }
    }
}

/// A friend row was clicked: focus the list (so the wheel scrolls it) and — on a
/// **double-click** (two presses on the same friend within
/// the app's double-click window ([`DoubleClickWindow`])) — open a one-to-one IM, exactly like the IM button.
///
/// The *selection* is not set here: the table widget's own row observer owns the
/// Ctrl / Shift click algebra now that the list is multi-select, and
/// [`mirror_friend_selection`] reads its answer through.
fn on_friend_row_press(
    press: On<PointerPress>,
    rows: Query<&BoundFriend>,
    ui: Res<PeopleUi>,
    double_click: DoubleClickWindow,
    mut tracker: ResMut<FriendClickTracker>,
    mut focus: ResMut<InputFocus>,
    mut open: MessageWriter<OpenConversation>,
) {
    if press.button != PointerButton::Primary {
        return;
    }
    focus.set(ui.friends_viewport, FocusCause::Navigated);
    let Ok(bound) = rows.get(press.entity) else {
        return;
    };
    let Some(friend) = bound.0 else {
        return;
    };
    let now = double_click.now_secs();
    if tracker.friend == Some(friend) && double_click.holds(now - tracker.time) {
        // Second quick click on the same friend: open the one-to-one IM. Clear the
        // tracker so a third click does not re-fire.
        open.write(OpenConversation {
            key: ConversationKey::Direct(AgentKey::from(friend)),
        });
        tracker.friend = None;
    } else {
        tracker.friend = Some(friend);
        tracker.time = now;
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Command, FRIEND_ACTIONS, FriendAction, FriendRow, FriendsModel, FriendsView, PeopleIcons,
        PeopleUi, ROW_HEIGHT, SelectedFriend, SortState, VirtualList, friend_action_enabled,
        friend_command, ordered, rebuild_friends_view,
    };
    use bevy::prelude::*;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{AgentKey, Friend, FriendKey, FriendPresence, FriendRights, Uuid};

    /// A friend record with the given id and default (no) rights.
    fn friend(id: u128) -> Friend {
        Friend {
            id: FriendKey::from(Uuid::from_u128(id)),
            rights_granted: FriendRights(0),
            rights_received: FriendRights(0),
        }
    }

    /// A view of the given friends, in that order.
    fn view_of(friends: &[FriendKey]) -> FriendsView {
        FriendsView {
            rows: friends
                .iter()
                .map(|friend| FriendRow {
                    friend: *friend,
                    agent: AgentKey::from(*friend),
                    name: String::new(),
                    online: false,
                    rights_granted: FriendRights(0),
                    rights_received: FriendRights(0),
                })
                .collect(),
            built_revision: 0,
        }
    }

    /// An IM saying someone accepted our friendship offer re-reads the buddy
    /// list — the only way the new friend reaches the model — and no other IM
    /// does.
    #[test]
    fn an_accepted_friendship_rereads_the_buddy_list() {
        use sl_client_bevy::{
            ImDialog, InstantMessage, RegionCoordinates, SlCommand, SlEvent, SlSessionEvent,
        };

        let im = |dialog| InstantMessage {
            from_agent_id: AgentKey::from(Uuid::from_u128(0xF1)),
            from_agent_name: "New Friend".to_owned(),
            to_agent_id: AgentKey::from(Uuid::from_u128(0xA1)),
            dialog,
            from_group: false,
            region_id: None,
            position: RegionCoordinates::new(0.0, 0.0, 0.0),
            offline: false,
            timestamp: None,
            id: Uuid::from_u128(0x1D),
            parent_estate_id: 0,
            message: String::new(),
            binary_bucket: Vec::new(),
        };
        let mut app = App::new();
        app.add_message::<SlEvent>()
            .add_systems(Update, super::refresh_friends_on_acceptance);
        sl_viewer_testkit::record::<SlCommand>(&mut app);
        // Two frames: the recorder is not ordered against the system.
        let queries = |app: &mut App| {
            app.update();
            app.update();
            sl_viewer_testkit::drain::<SlCommand>(app)
                .into_iter()
                .filter(|SlCommand(command)| matches!(command, Command::QueryFriends))
                .count()
        };

        app.world_mut()
            .write_message(SlEvent(SlSessionEvent::InstantMessageReceived(Box::new(
                im(ImDialog::Message),
            ))));
        assert_eq!(queries(&mut app), 0, "an ordinary IM");
        app.world_mut()
            .write_message(SlEvent(SlSessionEvent::InstantMessageReceived(Box::new(
                im(ImDialog::FriendshipAccepted),
            ))));
        assert_eq!(queries(&mut app), 1, "the acceptance");
    }

    /// The selection survives the list re-sorting under it — the same people at
    /// their new row indices — and someone whose row went away (they were
    /// filtered out, or the friendship ended) drops out rather than acting
    /// invisibly from the action bar.
    #[test]
    fn the_friend_selection_survives_a_resort() {
        let (a, b, c) = (
            FriendKey::from(Uuid::from_u128(1)),
            FriendKey::from(Uuid::from_u128(2)),
            FriendKey::from(Uuid::from_u128(3)),
        );
        let mut selection = SelectedFriend {
            friends: vec![a, c],
            anchor: Some(c),
            read_revision: 7,
        };

        // The same three friends, re-sorted.
        let (indices, anchor) = selection.reproject(&view_of(&[c, b, a]));
        assert_eq!(indices, vec![2, 0], "the same people, at their new rows");
        assert_eq!(anchor, Some(0));
        assert_eq!(selection.all(), &[a, c]);

        // `c` is no longer in the list at all.
        let (indices, anchor) = selection.reproject(&view_of(&[b, a]));
        assert_eq!(indices, vec![1]);
        assert_eq!(anchor, None, "the anchor went with the row");
        assert_eq!(selection.all(), &[a]);
        assert_eq!(selection.primary(), Some(a));
    }

    /// Every friend surface draws the user's own pseudonym over the grid's
    /// name — the roster the avatar picker lists, the rows this pane draws, the
    /// name an online / offline notification carries — while the wire-facing
    /// accessor keeps the grid's answer, which is what a mute entry has to
    /// name (`viewer-audit-display-name-accessor-sweep`).
    #[test]
    fn every_friend_surface_draws_the_alias() {
        let key = FriendKey::from(Uuid::from_u128(1));
        let agent = AgentKey::from(key);
        let mut model = FriendsModel::default();
        model.note_friends(&[friend(1)]);
        model.note_name(agent, "Ida Vector");
        assert_eq!(model.roster(), vec![(agent, "Ida Vector".to_owned())]);

        model.set_name_aliases([(agent, "Skipper".to_owned())].into_iter().collect());
        assert_eq!(model.roster(), vec![(agent, "Skipper".to_owned())]);
        assert_eq!(model.shown_name_of(agent), Some("Skipper"));
        assert_eq!(
            model.rows().first().map(|row| row.name.clone()),
            Some("Skipper".to_owned())
        );
        assert_eq!(
            model.name_of(agent),
            Some("Ida Vector"),
            "a wire action still carries the grid's name"
        );
    }

    /// A login `FriendList` seeds the buddy cache, offline until presence says
    /// otherwise, and a later online notification flips just that friend.
    #[test]
    fn friend_list_then_presence() {
        let mut model = FriendsModel::default();
        model.note_friends(&[friend(1), friend(2)]);
        assert_eq!(model.rows().len(), 2);
        assert!(model.rows().iter().all(|row| !row.online));
        model.set_online(&[FriendKey::from(Uuid::from_u128(1))], true);
        let rows = ordered(&model, &SortState::default());
        // Online sorts first.
        assert_eq!(rows.first().map(|row| row.online), Some(true));
        assert_eq!(rows.get(1).map(|row| row.online), Some(false));
    }

    /// A snapshot replaces the cache wholesale, carrying its own presence.
    #[test]
    fn snapshot_replaces_and_carries_presence() {
        let mut model = FriendsModel::default();
        model.note_friends(&[friend(1)]);
        model.apply_snapshot(&[FriendPresence {
            friend: friend(9),
            online: true,
        }]);
        assert_eq!(model.rows().len(), 1);
        assert!(
            model
                .rows()
                .iter()
                .any(|row| row.friend == FriendKey::from(Uuid::from_u128(9)))
        );
        assert_eq!(
            ordered(&model, &SortState::default())
                .first()
                .map(|row| row.online),
            Some(true)
        );
    }

    /// The five permission columns read the right rights field per direction:
    /// granted → the "They can …" three, received → the "You can …" two.
    #[test]
    fn rights_columns_map_both_directions() {
        let mut model = FriendsModel::default();
        model.note_friends(&[Friend {
            id: FriendKey::from(Uuid::from_u128(1)),
            // They see me online + on map (bits 0 and 1); not edit.
            rights_granted: FriendRights(0b011),
            // I can edit their objects (bit 2); not see-online / map.
            rights_received: FriendRights(0b100),
        }]);
        let columns = ordered(&model, &SortState::default()).first().map(|row| {
            super::RIGHT_COLUMNS
                .iter()
                .map(|column| super::column_is_set(row, *column))
                .collect::<Vec<bool>>()
        });
        // [they_online, they_map, they_edit, you_map, you_edit]
        assert_eq!(columns, Some(vec![true, true, false, false, true]));
    }

    /// The default sort is online-first, then name ascending; clicking Name makes
    /// it primary (asc), clicking again flips to descending — earlier keys become
    /// tie-breakers.
    #[test]
    fn sort_click_promotes_and_toggles() {
        let mut sort = super::SortState::default();
        // Default primary is Online, descending (online-first).
        assert_eq!(sort.primary(), Some((super::SortColumn::Online, false)));
        // Click Name → Name primary ascending.
        sort.click(super::SortColumn::Name);
        assert_eq!(sort.primary(), Some((super::SortColumn::Name, true)));
        // Click Name again → same column, direction flips to descending.
        sort.click(super::SortColumn::Name);
        assert_eq!(sort.primary(), Some((super::SortColumn::Name, false)));
        // Online is the one column a fresh click starts *descending* on, because
        // a click on it is asking for the online friends first.
        sort.click(super::SortColumn::Online);
        assert_eq!(sort.primary(), Some((super::SortColumn::Online, false)));
    }

    /// The sort round-trips through its persisted string form.
    #[test]
    fn sort_encode_parse_round_trip() {
        let mut sort = super::SortState::default();
        sort.click(super::SortColumn::Name);
        sort.click(super::SortColumn::Right(false, super::RightKind::Edit));
        let encoded = sort.encode();
        let parsed = super::SortState::parse(&encoded);
        assert_eq!(parsed.encode(), encoded);
        // A wholly unknown string falls back to the default order.
        assert_eq!(
            super::SortState::parse("garbage").encode(),
            super::SortState::default().encode()
        );
    }

    /// Toggling a right flips just that bit; toggling twice restores it.
    #[test]
    fn toggling_a_right_flips_one_bit() {
        let none = FriendRights(0);
        let online = super::toggled_rights(none, super::RightKind::SeeOnline);
        assert!(online.can_see_online());
        assert!(!online.can_see_on_map());
        // Toggle a second right on, then the first back off.
        let both = super::toggled_rights(online, super::RightKind::Edit);
        assert!(both.can_see_online() && both.can_modify_objects());
        let off = super::toggled_rights(both, super::RightKind::SeeOnline);
        assert!(!off.can_see_online() && off.can_modify_objects());
    }

    /// Termination drops a friend; an unknown id is a no-op.
    #[test]
    fn termination_removes() {
        let mut model = FriendsModel::default();
        model.note_friends(&[friend(1), friend(2)]);
        model.remove(FriendKey::from(Uuid::from_u128(1)));
        assert_eq!(model.rows().len(), 1);
        model.remove(FriendKey::from(Uuid::from_u128(42)));
        assert_eq!(model.rows().len(), 1);
    }

    /// Names resolve the row label and drop out of the unnamed request set; an
    /// unresolved friend shows a short-id placeholder.
    #[test]
    fn names_resolve_labels_and_unnamed() {
        let mut model = FriendsModel::default();
        model.note_friends(&[friend(0x1234_5678_9abc)]);
        assert_eq!(model.unnamed().len(), 1);
        let placeholder = ordered(&model, &SortState::default())
            .first()
            .map(|row| row.name.clone())
            .unwrap_or_default();
        // The placeholder is the first eight hex digits of the id.
        assert_eq!(placeholder.len(), 8);
        let agent =
            sl_client_bevy::AgentKey::from(FriendKey::from(Uuid::from_u128(0x1234_5678_9abc)));
        model.note_name(agent, "Avatar One");
        assert!(model.unnamed().is_empty());
        assert_eq!(
            ordered(&model, &SortState::default())
                .first()
                .map(|row| row.name.clone()),
            Some("Avatar One".to_owned())
        );
    }

    /// Rows sort online-first, then case-folded by name.
    #[test]
    fn ordering_is_online_then_name() {
        let mut model = FriendsModel::default();
        model.note_friends(&[friend(1), friend(2), friend(3)]);
        let a1 = sl_client_bevy::AgentKey::from(FriendKey::from(Uuid::from_u128(1)));
        let a2 = sl_client_bevy::AgentKey::from(FriendKey::from(Uuid::from_u128(2)));
        let a3 = sl_client_bevy::AgentKey::from(FriendKey::from(Uuid::from_u128(3)));
        model.note_name(a1, "zoe");
        model.note_name(a2, "Bob");
        model.note_name(a3, "amy");
        model.set_online(&[FriendKey::from(Uuid::from_u128(1))], true);
        let names: Vec<String> = ordered(&model, &SortState::default())
            .into_iter()
            .map(|row| row.name)
            .collect();
        // zoe online first; then amy, Bob offline (case-folded ascending).
        assert_eq!(names, vec!["zoe", "amy", "Bob"]);
    }

    /// Each action maps to its command; IM and Profile produce none (they open
    /// a tab / floater), and so does Block — it goes out as a guarded
    /// `RequestBlock` rather than a `Command`.
    #[test]
    fn action_command_mapping() {
        let friend = FriendKey::from(Uuid::from_u128(7));
        assert!(friend_command(FriendAction::Im, friend).is_none());
        assert!(friend_command(FriendAction::Profile, friend).is_none());
        assert!(friend_command(FriendAction::Block, friend).is_none());
        assert!(matches!(
            friend_command(FriendAction::OfferTeleport, friend),
            Some(Command::OfferTeleport { .. })
        ));
        assert!(matches!(
            friend_command(FriendAction::RemoveFriend, friend),
            Some(Command::TerminateFriendship(_))
        ));
    }

    /// What the action column offers, from the same predicate the press refusal
    /// reads. An empty selection offers nothing; Offer Teleport additionally needs
    /// somebody online to receive it (the reference's `canOfferTeleport` is false
    /// for an offline buddy), while the rest need only a friend — a *friends*
    /// list's rows are all friends and none of them is you, which is everything
    /// the reference's remaining gates test for.
    #[test]
    fn only_the_actions_a_selection_supports_are_offered() {
        let offline = FriendKey::from(Uuid::from_u128(1));
        let online = FriendKey::from(Uuid::from_u128(2));
        let mut view = view_of(&[offline, online]);
        if let Some(row) = view.rows.iter_mut().find(|row| row.friend == online) {
            row.online = true;
        }

        // Nothing selected: nothing to do.
        for action in FRIEND_ACTIONS {
            assert!(
                !friend_action_enabled(action, &[], &view),
                "{action:?} with an empty selection"
            );
        }
        // An offline friend: everything but a teleport offer they cannot receive.
        assert!(!friend_action_enabled(
            FriendAction::OfferTeleport,
            &[offline],
            &view
        ));
        for action in [
            FriendAction::Im,
            FriendAction::Profile,
            FriendAction::RemoveFriend,
            FriendAction::Block,
        ] {
            assert!(
                friend_action_enabled(action, &[offline], &view),
                "{action:?} needs only a friend"
            );
        }
        // An online friend can be offered one, and so can a mixed selection: the
        // reference enables the offer when *anyone* in it can receive it.
        assert!(friend_action_enabled(
            FriendAction::OfferTeleport,
            &[online],
            &view
        ));
        assert!(friend_action_enabled(
            FriendAction::OfferTeleport,
            &[offline, online],
            &view
        ));

        // And a mixed selection offers to the online ones only — the same rule
        // the button was enabled by decides who the message names.
        let offered: Vec<FriendKey> = [offline, online]
            .into_iter()
            .filter(|friend| super::can_offer_teleport(*friend, &view))
            .collect();
        assert_eq!(offered, vec![online]);
    }

    /// The buddy list arrives with the login reply, which can land a frame or two
    /// before the pane that shows it exists (it waits on the conversations strip).
    /// A list spawned afterwards must adopt the rows already built rather than sit
    /// empty until some later model change happens to rebuild it — the trap that
    /// left the Groups pane, whose one membership push is all there is, empty for
    /// a whole session.
    #[test]
    fn a_list_spawned_after_the_buddy_list_still_lists_the_friends() {
        let mut app = App::new();
        app.init_resource::<FriendsModel>()
            .init_resource::<FriendsView>()
            .init_resource::<SortState>()
            .init_resource::<SelectedFriend>()
            .add_systems(Update, rebuild_friends_view);

        // The buddy list lands with no pane to put it in.
        app.world_mut()
            .resource_mut::<FriendsModel>()
            .note_friends(&[friend(1), friend(2), friend(3)]);
        app.update();

        // The pane arrives afterwards, its list empty.
        let friends_viewport = app.world_mut().spawn(VirtualList::new(ROW_HEIGHT)).id();
        let friends_table = app.world_mut().spawn_empty().id();
        app.world_mut().insert_resource(PeopleUi {
            tab_button: Entity::PLACEHOLDER,
            pane: Entity::PLACEHOLDER,
            sub_strip: Entity::PLACEHOLDER,
            friends_content: Entity::PLACEHOLDER,
            friends_table,
            friends_viewport,
            friend_actions: Vec::new(),
            groups_content: Entity::PLACEHOLDER,
            recent_content: Entity::PLACEHOLDER,
            blocked_content: Entity::PLACEHOLDER,
            contact_sets_content: Entity::PLACEHOLDER,
            name_arrow: Entity::PLACEHOLDER,
            status_arrow: Entity::PLACEHOLDER,
            icons: PeopleIcons {
                online: Handle::default(),
                map: Handle::default(),
                edit: Handle::default(),
                check_on: Handle::default(),
                check_off: Handle::default(),
            },
            confirm_overlay: Entity::PLACEHOLDER,
            confirm_text: Entity::PLACEHOLDER,
        });
        app.update();

        assert_eq!(
            app.world()
                .entity(friends_viewport)
                .get::<VirtualList>()
                .map(|list| list.item_count),
            Some(3),
            "the list adopts the friends noted before it existed"
        );
    }
}
