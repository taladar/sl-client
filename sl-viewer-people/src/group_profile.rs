//! The **group profile floater** (`viewer-social-group-profile`): a separate,
//! subject-bound floater — General / Members & Roles / Notices tabs — reached
//! from the [Groups list](crate::groups)'s **Info** button.
//!
//! # Layout follows the Vintage skin
//!
//! The reference's Vintage skin opens `FSFloaterGroup` /
//! `panel_group_info_sidetray` (not embedded in Contacts). Tabs and controls
//! mirror `llpanelgroup` / `llpanelgroupgeneral` / `llpanelgrouproles` /
//! `llpanelgroupnotices`. Not in scope (as the reference's other tabs): Land /
//! Assets, Money / accounting, Experiences, Banned Residents, and the group
//! create / search / invite dialogs — all filed as `viewer-social-group-extras`.
//!
//! # One window per group
//!
//! Like the [avatar profile](crate::avatar_profile), a group profile is a
//! **keyed floater** ([`FloaterKey`]): opening a second group opens a second
//! window beside the first rather than re-pointing it, and closing one despawns
//! it. Everything a window knows — the group it shows, everything received about
//! it, which sub-panels need repainting, its list projections and where its
//! fields are — lives in components on that window's floater root
//! (`GroupProfileState`, `GroupProfileDirty`, `GroupProfileUi`, and the three
//! view projections), and every system here iterates the open windows.
//!
//! Being subject-keyed also means nothing about the window is persisted: no
//! restored rectangle, no restored "open" (which could only ever restore an
//! empty shell). The *tables* inside it still persist their sort order and
//! column widths, keyed by table name as the reference keys them, so two open
//! windows agree about how a member list is sorted.
//!
//! # Rebuilt per change
//!
//! The **General** tab and the (small) roles list, member/role **details** area,
//! and notice **compose** / **body** sub-panels are torn down and rebuilt from
//! `GroupProfileState` when the floater opens on a group and when a reply
//! arrives — the same picker-list pattern as [`crate::avatar_profile`]. The
//! (potentially large) **member** and **notice** lists are virtualized
//! ([`crate::virtual_list`]) with persistent viewports driven by view resources,
//! like the [groups list](crate::groups).
//!
//! # SL member-list caveat
//!
//! On Second Life the first member fetch deliberately returns only a **limited**
//! set — the group's officers and owners — on the assumption that most people who
//! open a group profile do not scroll the whole roster; a **Refresh** pulls the
//! full list (capped at ~5000). Members therefore accumulate across the multiple
//! [`SlSessionEvent::GroupMembers`] replies (deduplicated by agent id), and the
//! members header shows "loaded N of TOTAL" beside a **Refresh** button that
//! re-issues the fetch to pull the rest.

use std::collections::{HashMap, HashSet};

use crate::skin::{SELECTED_CLASS, set_state_class};
use crate::skin_palette::SkinPalette;
use bevy::input_focus::tab_navigation::TabIndex;
use bevy::input_focus::{FocusCause, InputFocus};
use bevy::prelude::*;
use bevy::text::EditableText;
use bevy::ui::{Checked, InteractionDisabled};
use bevy::ui_widgets::ValueChange;
use bevy_flair::style::components::ClassList;
use sl_viewer_ui_core::semantic::{LabelledBy, Role, Semantic};

use crate::ui_checkbox::{CheckboxSpec, spawn_checkbox};
use sl_client_bevy::{
    AgentKey, Command, GroupKey, GroupMember, GroupNotice, GroupNoticeKey, GroupProfile, GroupRole,
    GroupRoleChange, GroupRoleEdit, GroupRoleKey, GroupRoleMember, GroupRoleMemberChange,
    GroupRoleUpdateType, GroupTitle, ImDialog, LandArea, LindenAmount, MuteList, SlCommand,
    SlEvent, SlSessionEvent, TextureKey, UpdateGroupInfoParams, Uuid, group_powers,
};

use crate::floater::{
    Floater, FloaterCaps, FloaterHandle, FloaterKey, FloaterSpec, FloaterSystems, KeyedFloaterOpen,
    KeyedFloaters, host_floater,
};
use crate::i18n::{TransArgs, Translated, Translator};
use crate::intents::OpenGroupProfile;
use crate::inventory_properties::format_unix_date;
use crate::settings::ViewerSettings;
use crate::social::GroupsModel;
use crate::ui::{column, row};
use crate::ui_font::UiFont;
use crate::ui_spawn::{self, ButtonSpec, LabeledRowSpec, UiLabel};
use crate::ui_spinner::{SpinStep, SpinnerSpec, spawn_spinner};
use crate::ui_tab::{
    DEFAULT_ELLIPSIS, TabContainerHandle, TabPlacement, TabSpec, fill_tab_container,
    spawn_tab_container,
};
use crate::ui_table::{
    SpecimenTable, TableAlign, TableColumn, TableColumnKind, TableColumnWidth, TableRowCells,
    TableSelectionMode, TableSortDefault, TableSpec, TableState, order_by_sort_keys,
    register_table_settings, set_table_cell, spawn_specimen_table_rows, spawn_table,
    spawn_table_row,
};
use crate::ui_text::set_text;
use crate::ui_text_input::{TextInputKind, TextInputSpec, spawn_text_input};
use crate::virtual_list::{VirtualList, VirtualRow, layout_virtual_lists};
use crate::world_api::AvatarState;
use crate::world_api::ui_texture::{PendingUiTexture, UiTexturePlugin};

/// The chrome font size, in logical pixels.
const FONT_SIZE: f32 = 13.0;

/// A list row's uniform height, in logical pixels.
const ROW_HEIGHT: f32 = 22.0;

/// The primary label colour.
const LABEL_COLOR: Color = SkinPalette::FALLBACK.text_primary;

/// A dimmer secondary label.
const DIM_LABEL_COLOR: Color = SkinPalette::FALLBACK.text_muted;

/// An accent for the selected row / active marker.
const ACCENT_COLOR: Color = Color::srgb(0.52, 0.68, 0.95);

/// A button's background.
const BUTTON_BACKGROUND: Color = Color::srgb(0.13, 0.15, 0.20);

/// A button's border colour.
const BUTTON_BORDER: Color = Color::srgb(0.34, 0.40, 0.52);

/// The group insignia's edge, in logical pixels.
const INSIGNIA_EDGE: f32 = 128.0;

/// The members list's "Title" column width, in logical pixels.
const TITLE_COL_WIDTH: f32 = 110.0;

/// The members list's "Contribution" column width, in logical pixels.
const CONTRIB_COL_WIDTH: f32 = 64.0;

/// The members list's "Status" column width, in logical pixels.
const STATUS_COL_WIDTH: f32 = 64.0;

/// The roles list's bounded (scrollable) height below the members list, in logical
/// pixels — a little taller than the old plain list to seat the table's own
/// column-header row.
const ROLES_LIST_HEIGHT: f32 = 150.0;

/// The notices list's "From" / "Date" column width, in logical pixels.
const NOTICE_COL_WIDTH: f32 = 110.0;

/// The `[group_profile]` section the table sort / width settings live under.
const TABLE_SETTINGS_SECTION: &[&str] = &["group_profile"];

/// The persisted-setting name for the members table's sort order.
const MEMBERS_SORT_SETTING: &str = "members_sort";

/// The persisted-setting name for the members table's column widths.
const MEMBERS_WIDTHS_SETTING: &str = "members_widths";

/// The persisted-setting name for the notices table's sort order.
const NOTICES_SORT_SETTING: &str = "notices_sort";

/// The persisted-setting name for the notices table's column widths.
const NOTICES_WIDTHS_SETTING: &str = "notices_widths";

/// The roles list's "Title" column width, in logical pixels.
const ROLE_TITLE_COL_WIDTH: f32 = 110.0;

/// The roles list's "Members" column width, in logical pixels.
const ROLE_MEMBERS_COL_WIDTH: f32 = 56.0;

/// The persisted-setting name for the roles table's sort order.
const ROLES_SORT_SETTING: &str = "roles_sort";

/// The persisted-setting name for the roles table's column widths.
const ROLES_WIDTHS_SETTING: &str = "roles_widths";

/// The members table: a flexible Name over fixed Title / Land / Status columns,
/// all sortable, defaulting to name-ascending. The column tokens are what
/// [`order_members`] orders by.
const MEMBERS_TABLE: TableSpec = TableSpec {
    element: "group-members",
    selection: TableSelectionMode::None,
    columns: &[
        TableColumn {
            header_key: "group-members-name",
            token: "name",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Flex(1.0),
            align: TableAlign::Start,
            sortable: true,
        },
        TableColumn {
            header_key: "group-members-title",
            token: "title",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Fixed {
                default: TITLE_COL_WIDTH,
            },
            align: TableAlign::Start,
            sortable: true,
        },
        TableColumn {
            header_key: "group-members-contribution",
            token: "land",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Fixed {
                default: CONTRIB_COL_WIDTH,
            },
            align: TableAlign::End,
            sortable: true,
        },
        TableColumn {
            header_key: "group-members-status",
            token: "status",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Fixed {
                default: STATUS_COL_WIDTH,
            },
            align: TableAlign::Start,
            sortable: true,
        },
    ],
    default_sort: &[TableSortDefault {
        column: 0,
        ascending: true,
    }],
    builtin_sort: true,
    row_height: ROW_HEIGHT,
    font_size: FONT_SIZE,
    header_color: DIM_LABEL_COLOR,
    cell_color: LABEL_COLOR,
    column_gap: 4.0,
    row_padding: 4.0,
    sort_setting: Some(MEMBERS_SORT_SETTING),
    widths_setting: Some(MEMBERS_WIDTHS_SETTING),
};

/// The notices table: a flexible Subject over fixed From / Date columns, all
/// sortable, defaulting to date-descending (newest first). The column tokens
/// are what [`order_notices`] orders by.
const NOTICES_TABLE: TableSpec = TableSpec {
    element: "group-notices",
    selection: TableSelectionMode::None,
    columns: &[
        TableColumn {
            header_key: "group-notices-subject",
            token: "subject",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Flex(1.0),
            align: TableAlign::Start,
            sortable: true,
        },
        TableColumn {
            header_key: "group-notices-from",
            token: "from",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Fixed {
                default: NOTICE_COL_WIDTH,
            },
            align: TableAlign::Start,
            sortable: true,
        },
        TableColumn {
            header_key: "group-notices-date",
            token: "date",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Fixed {
                default: NOTICE_COL_WIDTH,
            },
            align: TableAlign::Start,
            sortable: true,
        },
    ],
    default_sort: &[TableSortDefault {
        column: 2,
        ascending: false,
    }],
    builtin_sort: true,
    row_height: ROW_HEIGHT,
    font_size: FONT_SIZE,
    header_color: DIM_LABEL_COLOR,
    cell_color: LABEL_COLOR,
    column_gap: 4.0,
    row_padding: 4.0,
    sort_setting: Some(NOTICES_SORT_SETTING),
    widths_setting: Some(NOTICES_WIDTHS_SETTING),
};

/// The roles table: a flexible Name over fixed Title / Members columns, all
/// sortable, defaulting to name-ascending. The column tokens are what
/// [`order_roles`] orders by.
const ROLES_TABLE: TableSpec = TableSpec {
    element: "group-roles",
    selection: TableSelectionMode::None,
    columns: &[
        TableColumn {
            header_key: "group-roles-col-name",
            token: "name",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Flex(1.0),
            align: TableAlign::Start,
            sortable: true,
        },
        TableColumn {
            header_key: "group-roles-col-title",
            token: "title",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Fixed {
                default: ROLE_TITLE_COL_WIDTH,
            },
            align: TableAlign::Start,
            sortable: true,
        },
        TableColumn {
            header_key: "group-roles-col-members",
            token: "members",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Fixed {
                default: ROLE_MEMBERS_COL_WIDTH,
            },
            align: TableAlign::End,
            sortable: true,
        },
    ],
    default_sort: &[TableSortDefault {
        column: 0,
        ascending: true,
    }],
    builtin_sort: true,
    row_height: ROW_HEIGHT,
    font_size: FONT_SIZE,
    header_color: DIM_LABEL_COLOR,
    cell_color: LABEL_COLOR,
    column_gap: 4.0,
    row_padding: 4.0,
    sort_setting: Some(ROLES_SORT_SETTING),
    widths_setting: Some(ROLES_WIDTHS_SETTING),
};

/// The named group powers shown in the abilities viewer, each with the Fluent key
/// for its human-readable label. Only the commonly-set powers from
/// [`group_powers`] are named; the full 64-bit space is not enumerated.
const ABILITIES: [(u64, &str); 14] = [
    (group_powers::MEMBER_INVITE, "group-power-member-invite"),
    (group_powers::MEMBER_EJECT, "group-power-member-eject"),
    (group_powers::MEMBER_OPTIONS, "group-power-member-options"),
    (group_powers::ROLE_CREATE, "group-power-role-create"),
    (group_powers::ROLE_DELETE, "group-power-role-delete"),
    (group_powers::ROLE_PROPERTIES, "group-power-role-properties"),
    (
        group_powers::ROLE_ASSIGN_MEMBER_LIMITED,
        "group-power-role-assign-limited",
    ),
    (group_powers::ROLE_ASSIGN_MEMBER, "group-power-role-assign"),
    (group_powers::ROLE_REMOVE_MEMBER, "group-power-role-remove"),
    (
        group_powers::ROLE_CHANGE_ACTIONS,
        "group-power-role-change-actions",
    ),
    (
        group_powers::GROUP_CHANGE_IDENTITY,
        "group-power-change-identity",
    ),
    (group_powers::LAND_DEED, "group-power-land-deed"),
    (group_powers::NOTICES_SEND, "group-power-notices-send"),
    (group_powers::NOTICES_RECEIVE, "group-power-notices-receive"),
];

// ---------------------------------------------------------------------------
// Message.
// ---------------------------------------------------------------------------

/// The set of group-notice ids the Notices tab has explicitly **requested** (by
/// clicking a notice in the list). OpenSim answers with the requested-notice
/// dialog (`IM_GROUP_NOTICE_REQUESTED`), which raises no popup anyway; a grid
/// that answers with a plain `ImDialog::GroupNotice` IM makes the reply
/// indistinguishable from an unsolicited push, so the group-notice toast host
/// ([`crate::group_notice`]) consults this set to suppress a toast for a notice
/// the user pulled up to read here.
#[derive(Resource, Debug, Default)]
pub(crate) struct RequestedGroupNotices(HashSet<GroupNoticeKey>);

impl RequestedGroupNotices {
    /// Mark `notice` as explicitly requested by the Notices tab.
    pub(crate) fn mark_requested(&mut self, notice: GroupNoticeKey) {
        self.0.insert(notice);
    }

    /// Consume a requested `notice` — returns `true` (and forgets it) when the
    /// notice was one the tab requested, so the toast host can suppress its popup.
    pub(crate) fn take_requested(&mut self, notice: GroupNoticeKey) -> bool {
        self.0.remove(&notice)
    }
}

// ---------------------------------------------------------------------------
// Pure member roster (accumulated, deduplicated).
// ---------------------------------------------------------------------------

/// The accumulating member roster: SL returns the roster over several
/// [`SlSessionEvent::GroupMembers`] replies and caps it, so members are collected
/// across replies and deduplicated by agent id, with the simulator's reported
/// total kept for the "loaded N of TOTAL" line. Pure, so it is unit-testable.
#[derive(Debug, Default)]
struct MemberRoster {
    /// The members collected so far, in arrival order.
    members: Vec<GroupMember>,
    /// The agent ids already collected, to drop duplicate replies.
    seen: HashSet<AgentKey>,
    /// The total member count the simulator last reported (0 until a reply).
    total: usize,
}

impl MemberRoster {
    /// Fold one [`SlSessionEvent::GroupMembers`] reply chunk in, updating the total
    /// and appending only members not already seen.
    fn apply(&mut self, member_count: usize, chunk: &[GroupMember]) {
        self.total = member_count.max(self.total);
        for member in chunk {
            if self.seen.insert(member.agent_id) {
                self.members.push(member.clone());
            }
        }
    }

    /// The number of members collected so far.
    const fn loaded(&self) -> usize {
        self.members.len()
    }
}

/// Fold one [`SlSessionEvent::GroupNotices`] reply into the notice list,
/// appending only notices not already listed, and say whether it grew.
///
/// A grid answers one request with several replies when the list outgrows a
/// packet (OpenSim's UDP layer splits a long `GroupNoticesListReply`), and a
/// repeated request is answered again, so a reply is a share of the list, not
/// the list. The reference adds each reply's rows and skips the ids it knows
/// (`LLPanelGroupNotices::processNotices`). Appending keeps every index into
/// the list, the selected notice's among them, valid.
fn merge_notices(listed: &mut Vec<GroupNotice>, reply: &[GroupNotice]) -> bool {
    let before = listed.len();
    for notice in reply {
        if !listed
            .iter()
            .any(|known| known.notice_id == notice.notice_id)
        {
            listed.push(notice.clone());
        }
    }
    listed.len() != before
}

// ---------------------------------------------------------------------------
// State.
// ---------------------------------------------------------------------------

/// Which detail the Members & Roles tab's lower area shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum DetailsFocus {
    /// Nothing selected — a hint line.
    #[default]
    None,
    /// A member is selected (eject + role-assignment).
    Member(AgentKey),
    /// A role is selected (abilities + edit + delete).
    Role(Option<GroupRoleKey>),
}

/// One open group-profile window's live state: the group it shows and everything
/// received about it so far, plus the transient edit drafts kept outside the
/// rebuilt widgets so a repaint does not lose them.
///
/// A **component on the floater root**, not a resource: group profiles are keyed
/// windows (one per group, [`FloaterKey`]), so there are as many of these as
/// there are open windows, and closing one despawns its window and this with it.
#[derive(Component, Debug, Default)]
pub(crate) struct GroupProfileState {
    /// The group this window shows. Fixed for the window's life: a group profile
    /// is opened *on* a group and closing it ends the window, so this is only
    /// `None` in the [`Default`] the component is built through.
    target: Option<GroupKey>,
    /// The group's profile (general facts). Its `powers` is not read: Second
    /// Life leaves `PowersMask` empty even for the founder, and the reference
    /// never reads it either.
    profile: Option<GroupProfile>,
    /// The agent's powers in the group, from its membership
    /// (`AgentGroupDataUpdate`, kept in [`GroupsModel`]) — the reference's
    /// `LLAgent::hasPowerInGroup`. Kept in step by [`sync_agent_powers`].
    agent_powers: u64,
    /// The accumulated member roster.
    roster: MemberRoster,
    /// The group's roles, once received.
    roles: Vec<GroupRole>,
    /// The group's role↔member pairings, accumulated and deduplicated.
    role_members: Vec<GroupRoleMember>,
    /// The agent's selectable titles in the group, once received.
    titles: Vec<GroupTitle>,
    /// The index into [`titles`](Self::titles) the title cycle currently shows.
    title_index: usize,
    /// The group's notice headers, once received.
    notices: Vec<GroupNotice>,
    /// The selected notice's index into [`notices`](Self::notices).
    selected_notice: Option<usize>,
    /// The notice whose full body was last requested but not yet received.
    pending_notice: Option<GroupNoticeKey>,
    /// Fetched full notice bodies, by notice id.
    notice_bodies: HashMap<GroupNoticeKey, String>,
    /// Which detail the Members & Roles lower area shows.
    focus: DetailsFocus,
    /// The general-tab identity edit draft (open enrollment / mature / show-in-list),
    /// initialised from the profile and flipped by the toggles.
    general_draft: GeneralDraft,
    /// The agent's "receive notices" toggle for this group (local, sent on change).
    accept_notices: bool,
    /// The agent's "list in my profile" toggle for this group (local; the wire
    /// membership does not carry it, so it defaults on — the reference default).
    list_in_profile: bool,
    /// The selected role's powers edit draft, initialised when a role is selected.
    role_power_draft: u64,
    /// Bumped when the member roster changes, so the members view rebuilds.
    members_revision: u64,
    /// Bumped when the notice list changes, so the notices view rebuilds.
    notices_revision: u64,
    /// Bumped when the role list changes, so the roles view rebuilds.
    roles_revision: u64,
}

impl GroupProfileState {
    /// Whether the requesting agent holds `power` in this group.
    const fn has_power(&self, power: u64) -> bool {
        self.profile.is_some() && has_power(self.agent_powers, power)
    }

    /// The roles a member holds, from the accumulated role↔member pairs (the
    /// "Everyone" role, id `None`, is implicit for every member and not listed
    /// here).
    fn member_roles(&self, member: AgentKey) -> HashSet<Option<GroupRoleKey>> {
        self.role_members
            .iter()
            .filter(|pair| pair.member_id == member)
            .map(|pair| pair.role_id)
            .collect()
    }
}

/// The general-tab identity edit draft — the toggled booleans, kept live across a
/// repaint (the text fields carry their own values).
#[derive(Debug, Clone, Copy, Default)]
struct GeneralDraft {
    /// Whether enrollment is open (no invitation needed).
    open_enrollment: bool,
    /// Whether the group is flagged mature.
    mature: bool,
    /// Whether the group is shown in search / the group list.
    show_in_list: bool,
}

impl GeneralDraft {
    /// The draft matching a profile's stored flags.
    const fn from_profile(profile: &GroupProfile) -> Self {
        Self {
            open_enrollment: profile.open_enrollment,
            mature: profile.mature_publish,
            show_in_list: profile.show_in_list,
        }
    }
}

// ---------------------------------------------------------------------------
// Views (virtualized-list projections).
// ---------------------------------------------------------------------------

/// The ordered, render-ready member projection the virtualized members list binds
/// its recycled rows to. One per window, beside its `GroupProfileState`.
#[derive(Component, Debug, Default)]
struct MembersView {
    /// The rows in display order.
    rows: Vec<MemberRow>,
    /// The state revision this view was last built from.
    built_revision: u64,
    /// The table sort revision this view was last ordered at, so a header-click
    /// re-sort rebuilds the order without a data change.
    built_sort_revision: u64,
}

/// One member row's render-ready fields.
#[derive(Debug, Clone)]
struct MemberRow {
    /// The member's agent id.
    agent: AgentKey,
    /// The member's group title.
    title: String,
    /// The member's land contribution, formatted (e.g. "512 m²").
    contribution: String,
    /// The member's online status string.
    status: String,
    /// Whether the member is a group owner.
    is_owner: bool,
}

/// The ordered notice projection the virtualized notices list binds to. One per
/// window.
#[derive(Component, Debug, Default)]
struct NoticesView {
    /// The rows in display order (newest first by default).
    rows: Vec<NoticeRow>,
    /// The state revision this view was last built from.
    built_revision: u64,
    /// The table sort revision this view was last ordered at.
    built_sort_revision: u64,
}

/// The ordered role projection the virtualized roles list binds to. One per
/// window.
#[derive(Component, Debug, Default)]
struct RolesView {
    /// The rows in display order.
    rows: Vec<RoleRowData>,
    /// The state revision this view was last built from.
    built_revision: u64,
    /// The table sort revision this view was last ordered at.
    built_sort_revision: u64,
}

/// One role row's render-ready fields.
#[derive(Debug, Clone)]
struct RoleRowData {
    /// The role id (`None` = the "Everyone" default role).
    role_id: Option<GroupRoleKey>,
    /// The role name.
    name: String,
    /// The role title (worn over members holding it).
    title: String,
    /// The number of members holding the role.
    members: u32,
}

/// One notice row's render-ready fields.
#[derive(Debug, Clone)]
struct NoticeRow {
    /// The notice's index into [`GroupProfileState::notices`].
    index: usize,
    /// The notice subject.
    subject: String,
    /// The poster's name.
    from_name: String,
    /// The posted date, formatted.
    date: String,
    /// The raw posted timestamp, for sorting the Date column.
    timestamp: u32,
    /// Whether the notice carries an inventory attachment.
    has_attachment: bool,
}

// ---------------------------------------------------------------------------
// Dirty flags for the rebuilt sub-panels.
// ---------------------------------------------------------------------------

/// Which of **one window's** rebuilt sub-panels need repainting from its
/// `GroupProfileState`.
#[expect(
    clippy::struct_excessive_bools,
    reason = "one independent repaint flag per rebuilt sub-panel; a bitflags newtype \
              would only obscure the field-per-panel intent"
)]
#[derive(Component, Debug, Default)]
struct GroupProfileDirty {
    /// The General tab's **structure** — set only when the layout could change
    /// (profile powers / membership); the tab is despawned+rebuilt only then, never
    /// on a value update.
    general: bool,
    /// The General tab's **values** — set when a displayed value changes (founder
    /// name, counts, fee, a toggled flag, the active title); handled in place by
    /// [`update_general_values`] with no respawn.
    general_values: bool,
    /// The Members & Roles lower details area.
    details: bool,
    /// The notice compose area.
    compose: bool,
    /// The notice body view.
    notice_body: bool,
}

impl GroupProfileDirty {
    /// Mark everything dirty (a fresh open, or a profile reply that feeds every
    /// sub-panel).
    const fn mark_all(&mut self) {
        self.general = true;
        self.general_values = true;
        self.details = true;
        self.compose = true;
        self.notice_body = true;
    }
}

// ---------------------------------------------------------------------------
// UI handles.
// ---------------------------------------------------------------------------

/// The General tab's **structure** signature: its layout (which controls exist)
/// depends only on these, so the tab is despawned+rebuilt only when one changes
/// (rare — powers / membership), never on a value update.
#[expect(
    clippy::struct_excessive_bools,
    reason = "four independent layout predicates; a bitflags newtype would only obscure \
              the one-predicate-per-branch intent"
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct GeneralSig {
    /// Whether the agent is a member (drives the membership controls vs Join).
    is_member: bool,
    /// Whether the agent can edit the group's identity (charter/mature/list).
    can_edit_identity: bool,
    /// Whether the agent can edit membership options (open enrollment / fee).
    can_edit_options: bool,
    /// Whether a Join button is shown (non-member + open enrollment).
    join_shown: bool,
}

impl GeneralSig {
    /// The structure `profile` calls for, for an agent who is (`is_member`) or
    /// is not a member of the group and holds `powers` in it.
    const fn for_profile(profile: &GroupProfile, is_member: bool, powers: u64) -> Self {
        Self {
            is_member,
            can_edit_identity: has_power(powers, group_powers::GROUP_CHANGE_IDENTITY),
            can_edit_options: has_power(powers, group_powers::MEMBER_OPTIONS),
            join_shown: !is_member && profile.open_enrollment,
        }
    }
}

/// Retained handles to the General tab's value nodes, so a reply updates values in
/// place ([`update_general_values`]) instead of respawning the tab. `None` for a
/// node this structure variant does not show.
#[derive(Debug, Default)]
struct GeneralHandles {
    /// The founder name value node.
    founder: Option<Entity>,
    /// The "members / roles" counts value node.
    counts: Option<Entity>,
    /// The join-fee display value node.
    fee_display: Option<Entity>,
    /// The open-enrollment flag glyph.
    open_enrollment_glyph: Option<Entity>,
    /// The mature flag glyph.
    mature_glyph: Option<Entity>,
    /// The show-in-list flag glyph.
    show_in_list_glyph: Option<Entity>,
    /// The receive-notices flag glyph (members only).
    accept_notices_glyph: Option<Entity>,
    /// The list-in-profile flag glyph (members only).
    list_in_profile_glyph: Option<Entity>,
    /// The active-title text node (members only).
    title_text: Option<Entity>,
}

/// Entity handles for **one** group-profile window: its persistent list
/// viewports, the rebuild-target containers, and the per-rebuild field entities
/// that window's action handlers read.
///
/// A component on the floater root beside [`GroupProfileState`], so two open
/// windows keep their own tables, details area and fields.
#[derive(Component)]
pub(crate) struct GroupProfileUi {
    /// The title text node (set to the group's name once known).
    title_text: Entity,
    /// The font size the window was built at, in logical pixels — what every
    /// rebuild draws its rows at, whenever it runs.
    font_size: f32,
    /// The General tab panel (rebuilt on `general`).
    general_panel: Entity,
    /// The members table root (carries the widget's [`TableState`] — read for the
    /// current sort order).
    members_table: Entity,
    /// The virtualized members list viewport.
    members_viewport: Entity,
    /// The members header line ("loaded N of TOTAL").
    members_count_text: Entity,
    /// The roles table root (carries the widget's [`TableState`]).
    roles_table: Entity,
    /// The virtualized roles list viewport.
    roles_viewport: Entity,
    /// The persistent container below the roles table holding the New Role button
    /// (built once, so it never disturbs the pooled rows).
    roles_new_container: Entity,
    /// Whether the New Role button has been built (once, when the create power is
    /// known).
    roles_new_built: bool,
    /// The Members & Roles lower details area (rebuilt on `details`).
    details_area: Entity,
    /// The focus the details area was last built for — the hint (focus `None`) is
    /// built once and not respawned during the reply burst; a member/role selection
    /// (user-paced) rebuilds it.
    details_built: Option<DetailsFocus>,
    /// Whether the compose area was last built for a notices-send-capable agent
    /// (`None` = not built) — built once when the power is known, so the reply burst
    /// never respawns it.
    compose_can_send: Option<bool>,
    /// The `(selected notice, body-present)` the notice-body view was last built
    /// for — built once for the hint and rebuilt only on a user-paced selection /
    /// its body arriving.
    notice_body_built: Option<(Option<usize>, bool)>,
    /// The notices table root (carries the widget's [`TableState`]).
    notices_table: Entity,
    /// The virtualized notices list viewport.
    notices_viewport: Entity,
    /// The notice body view container (rebuilt on `notice_body`).
    notice_body_area: Entity,
    /// The notice compose area (rebuilt on `compose`).
    compose_area: Entity,
    /// The General tab's current structure signature — its layout is rebuilt only
    /// when this changes, never on a value update.
    general_sig: Option<GeneralSig>,
    /// Retained handles to the General tab's value nodes (in-place updates).
    general_handles: GeneralHandles,
    /// The General tab's charter field (identity editors only).
    charter_field: Option<Entity>,
    /// The General tab's membership-fee field (identity editors only).
    fee_field: Option<Entity>,
    /// The selected role's name field (role-properties editors only).
    role_name_field: Option<Entity>,
    /// The selected role's title field (role-properties editors only).
    role_title_field: Option<Entity>,
    /// The selected role's description field (role-properties editors only).
    role_desc_field: Option<Entity>,
    /// The notice compose subject field.
    notice_subject_field: Option<Entity>,
    /// The notice compose message field.
    notice_message_field: Option<Entity>,
}

/// A button in the group profile floater, naming what it does. One observer
/// ([`on_group_profile_action`]) dispatches on this.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum GroupProfileAction {
    /// Join this open-enrollment group.
    Join,
    /// Copy the group's SLURL (`secondlife:///app/group/<id>/about`) to the OS
    /// clipboard, for pasting into chat / a notecard (the reference group
    /// profile's "Copy" → group SLURL).
    CopySlurl,
    /// Save the General tab's identity edits (`UpdateGroupInfo`).
    SaveGeneral,
    /// Toggle "receive notices" for the agent's membership.
    ToggleAcceptNotices,
    /// Toggle "list this group in my profile".
    ToggleListInProfile,
    /// Toggle the identity draft's "open enrollment".
    ToggleOpenEnrollment,
    /// Toggle the identity draft's "mature".
    ToggleMature,
    /// Toggle the identity draft's "show in list / search".
    ToggleShowInList,
    /// Cycle the agent's active title.
    CycleTitle,
    /// Re-fetch the member roster (top up a partial / capped first load).
    RefreshMembers,
    /// Clear the member/role selection, returning the details area to its hint.
    CloseDetails,
    /// Eject the selected member.
    EjectMember,
    /// Add the selected member to, or remove them from, `role` (the toggle knows
    /// the member from [`DetailsFocus::Member`]).
    ToggleMemberRole(Option<GroupRoleKey>),
    /// Create a new role.
    NewRole,
    /// Delete the selected role.
    DeleteRole,
    /// Save the selected role's name / title / description.
    SaveRoleData,
    /// Toggle a power bit in the selected role's powers draft.
    ToggleRolePower(u64),
    /// Save the selected role's powers draft.
    SaveRolePowers,
    /// Send the composed notice.
    SendNotice,
}

// ---------------------------------------------------------------------------
// Plugin.
// ---------------------------------------------------------------------------

/// The plugin owning the group profile floater.
#[derive(Debug)]
pub struct GroupProfilePlugin;

impl Plugin for GroupProfilePlugin {
    /// Register the open message, the requested-notice set, the table settings,
    /// and the open / ingest / rebuild systems (the insignia is filled in by the
    /// shared UI-texture poll).
    ///
    /// Nothing spawns at `Startup`: a group-profile window exists only while a
    /// group's profile is open, so `open_group_profile` both spawns the
    /// instance and builds its content. The per-window systems are gated on
    /// there being a window at all, so a session with none costs no dispatch.
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<UiTexturePlugin>() {
            app.add_plugins(UiTexturePlugin);
        }
        app.init_resource::<RequestedGroupNotices>()
            .add_message::<OpenGroupProfile>()
            .add_systems(Startup, register_group_profile_settings)
            .add_systems(
                Update,
                (
                    // After the manager's command pass — see `FloaterSystems`:
                    // the Info button (or a group row in a resident's profile)
                    // raises its own window in the same frame, and the later
                    // raise wins.
                    open_group_profile.after(FloaterSystems::Commands),
                    (
                        ingest_group_profile_events,
                        sync_agent_powers,
                        sync_members_view,
                        sync_notices_view,
                        sync_roles_view,
                        build_general_tab,
                        build_roles_new_button,
                        rebuild_details_area,
                        rebuild_compose_area,
                        rebuild_notice_body,
                    )
                        .chain()
                        .run_if(any_with_component::<GroupProfileState>),
                )
                    .chain()
                    .before(layout_virtual_lists),
            )
            .add_systems(
                Update,
                (
                    populate_member_rows,
                    bind_member_rows,
                    populate_notice_rows,
                    bind_notice_rows,
                    populate_role_rows,
                    bind_role_rows,
                )
                    .chain()
                    .run_if(any_with_component::<GroupProfileState>)
                    .after(layout_virtual_lists),
            );
    }
}

// ---------------------------------------------------------------------------
// Spawn.
// ---------------------------------------------------------------------------

/// Register the members / notices tables' persisted sort-order and column-width
/// settings, so the account file that loads at login is coerced to the right
/// types (the widget's seed / persist systems then drive them).
fn register_group_profile_settings(settings: Option<ResMut<ViewerSettings>>) {
    let Some(mut settings) = settings else {
        return;
    };
    register_table_settings(&mut settings, TABLE_SETTINGS_SECTION, &MEMBERS_TABLE);
    register_table_settings(&mut settings, TABLE_SETTINGS_SECTION, &NOTICES_TABLE);
    register_table_settings(&mut settings, TABLE_SETTINGS_SECTION, &ROLES_TABLE);
}

/// The group-profile floater's stable [`crate::floater::Floater::id`] — the
/// **kind**; which group an instance shows is its [`FloaterKey`].
const GROUP_PROFILE_FLOATER_ID: &str = "group-profile";

/// The [`FloaterKey`] of the window showing `group`'s profile.
///
/// A [`FloaterKey`]: instances are told apart by the group
/// id, and none of them persists geometry (a settings entry per group ever
/// opened is what that variant exists to avoid).
fn group_profile_key(group: GroupKey) -> FloaterKey {
    FloaterKey::subject(&group)
}

/// The group profile floater's [`FloaterSpec`] — shared with the `FLOATERS`
/// registry, so the swept window is the one the viewer spawns.
#[must_use]
pub fn group_profile_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: GROUP_PROFILE_FLOATER_ID,
        title: "Group".to_owned(),
        position: Vec2::new(340.0, 90.0),
        default_size: Some(Vec2::new(520.0, 620.0)),
        min_size: Some(Vec2::new(420.0, 440.0)),
        dock_host: None,
        caps: FloaterCaps {
            resizable: true,
            minimizable: true,
            closable: true,
            dockable: false,
        },
    }
}

/// Build one group-profile window's content into the chrome `handle`, and hang
/// this window's model off its root: the three-tab container, the list
/// scaffolds, a `GroupProfileState` on `target`, its dirty flags, its three view
/// projections and its `GroupProfileUi` handles.
///
/// Called by [`open_group_profile`] the moment an instance is spawned — a keyed
/// window is only ever created because someone opened *this* group, so there is
/// nothing to defer.
fn build_group_profile_content(
    commands: &mut Commands,
    handle: FloaterHandle,
    target: GroupKey,
    accept_notices: bool,
) {
    let scaffold = spawn_group_profile_scaffold(commands, handle.content, FONT_SIZE);

    // This window's whole model, on the window. Every sub-panel starts dirty —
    // nothing has been drawn yet — and the membership toggle is seeded from the
    // groups model the caller read.
    let mut dirty = GroupProfileDirty::default();
    dirty.mark_all();
    let state = GroupProfileState {
        target: Some(target),
        accept_notices,
        list_in_profile: true,
        ..GroupProfileState::default()
    };
    commands.entity(handle.root).insert((
        state,
        dirty,
        MembersView::default(),
        NoticesView::default(),
        RolesView::default(),
        GroupProfileUi::new(handle.title_text, scaffold, FONT_SIZE),
    ));
}

/// The persistent skeleton of one group-profile window's content: the General
/// tab's panel, and the tables and rebuild-target containers of the other two.
#[derive(Debug, Clone, Copy)]
struct GroupProfileScaffold {
    /// The General tab panel.
    general_panel: Entity,
    /// The members table root.
    members_table: Entity,
    /// The virtualized members list viewport.
    members_viewport: Entity,
    /// The members header line.
    members_count_text: Entity,
    /// The roles table root.
    roles_table: Entity,
    /// The virtualized roles list viewport.
    roles_viewport: Entity,
    /// The container below the roles table holding the New Role button.
    roles_new_container: Entity,
    /// The Members & Roles lower details area.
    details_area: Entity,
    /// The notices table root.
    notices_table: Entity,
    /// The virtualized notices list viewport.
    notices_viewport: Entity,
    /// The notice body view container.
    notice_body_area: Entity,
    /// The notice compose area.
    compose_area: Entity,
}

impl GroupProfileUi {
    /// The handles of a window freshly built on `scaffold` at `font_size`,
    /// whose title node is `title_text`: nothing rebuilt yet, so every
    /// per-rebuild field is empty.
    fn new(title_text: Entity, scaffold: GroupProfileScaffold, font_size: f32) -> Self {
        Self {
            title_text,
            font_size,
            general_panel: scaffold.general_panel,
            members_table: scaffold.members_table,
            members_viewport: scaffold.members_viewport,
            members_count_text: scaffold.members_count_text,
            roles_table: scaffold.roles_table,
            roles_viewport: scaffold.roles_viewport,
            roles_new_container: scaffold.roles_new_container,
            roles_new_built: false,
            details_area: scaffold.details_area,
            details_built: None,
            compose_can_send: None,
            notice_body_built: None,
            notices_table: scaffold.notices_table,
            notices_viewport: scaffold.notices_viewport,
            notice_body_area: scaffold.notice_body_area,
            compose_area: scaffold.compose_area,
            general_sig: None,
            general_handles: GeneralHandles::default(),
            charter_field: None,
            fee_field: None,
            role_name_field: None,
            role_title_field: None,
            role_desc_field: None,
            notice_subject_field: None,
            notice_message_field: None,
        }
    }
}

/// Build a group-profile window's persistent content into `content` at
/// `font_size`: the General / Members & Roles / Notices tab container and the
/// latter two tabs' list scaffolds. Shared by the live window and its specimen.
fn spawn_group_profile_scaffold(
    commands: &mut Commands,
    content: Entity,
    font_size: f32,
) -> GroupProfileScaffold {
    let labels: Vec<String> = [
        "group-profile-tab-general",
        "group-profile-tab-members",
        "group-profile-tab-notices",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    let tabs: TabContainerHandle = spawn_tab_container(
        commands,
        content,
        &TabSpec {
            element: "group-profile-tabs",
            placement: TabPlacement::BlockStart,
            labels: &labels,
            active: 0,
            tab_index: 1,
            font_size,
            strip_width: None,
            ellipsis: DEFAULT_ELLIPSIS,
            translate_labels: true,
            names: &[],
        },
    );
    fill_tab_container(commands, TabPlacement::BlockStart, &tabs);
    let general_panel = tabs.panels.first().copied().unwrap_or(content);
    let members_panel = tabs.panels.get(1).copied().unwrap_or(content);
    let notices_panel = tabs.panels.get(2).copied().unwrap_or(content);

    let (
        members_table,
        members_viewport,
        members_count_text,
        roles_table,
        roles_viewport,
        roles_new_container,
        details_area,
    ) = build_members_scaffold(commands, members_panel, font_size);
    let (notices_table, notices_viewport, notice_body_area, compose_area) =
        build_notices_scaffold(commands, notices_panel, font_size);
    GroupProfileScaffold {
        general_panel,
        members_table,
        members_viewport,
        members_count_text,
        roles_table,
        roles_viewport,
        roles_new_container,
        details_area,
        notices_table,
        notices_viewport,
        notice_body_area,
        compose_area,
    }
}

/// The group-profile floater's gallery / `ui_test` specimen: the live content,
/// built by the same `spawn_group_profile_scaffold` at the cell's font size,
/// with the General tab — the one a window opens on — built by
/// `build_general_structure` for a sample group as its owner sees it (the
/// charter and fee editable, every flag live, a title to cycle) and filled
/// through `general_value_texts`.
///
/// The Members & Roles and Notices tabs are built too, as the live window builds
/// them eagerly: their tables are given sample rows through the same
/// projections and cell lists the live bind systems draw
/// (`member_row_cells`, `role_row_cells`, `notice_row_cells`), in each
/// table's default order, by the table widget's shared specimen path; and the
/// parts the per-window rebuild systems draw are drawn by the builders those
/// systems call — the New Role button (`spawn_new_role_button`), the details
/// area (`spawn_details_area`), the notice body (`spawn_notice_body`) and
/// the compose area (`spawn_compose_area`).
pub fn spawn_group_profile_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: crate::ui_element::ElementCx,
) -> Entity {
    let scaffold = spawn_group_profile_scaffold(commands, parent, cx.font_size);
    // Only the build below reads these handles, and nothing inserts them: a
    // specimen is not a window, so it has no title node of its own either.
    let mut ui = GroupProfileUi::new(Entity::PLACEHOLDER, scaffold, cx.font_size);
    let target = GroupKey::from(Uuid::from_u128(0x5a11_e000_0000_4000_8000_0000_0000_0010));
    let founder = AgentKey::from(Uuid::from_u128(0x5a11_e000_0000_4000_8000_0000_0000_0011));
    let profile = GroupProfile {
        group_id: target,
        name: cx.text("Example Group"),
        charter: cx.text(
            "A friendly group for builders and scripters. Ask questions, share what you \
             made, and keep the sandbox tidy.",
        ),
        show_in_list: true,
        member_title: cx.text("Owner"),
        // Its owner's powers, which the specimen hands the window as the
        // agent's own (a live window reads them from the membership): the
        // identity and options edits of the General tab, and the role and
        // notice powers that put a New Role button and the notice compose
        // area in the other two.
        powers: group_powers::GROUP_CHANGE_IDENTITY
            | group_powers::MEMBER_OPTIONS
            | group_powers::ROLE_CREATE
            | group_powers::NOTICES_SEND,
        insignia_id: None,
        founder_id: founder,
        membership_fee: LindenAmount(10),
        open_enrollment: true,
        money: 0,
        member_count: 128,
        role_count: 4,
        allow_publish: true,
        mature_publish: false,
        owner_role: GroupRoleKey::from(Uuid::nil()),
    };
    let mut avatars = AvatarState::default();
    avatars.note_legacy_name(founder, &cx.text("Sample Resident"));
    let mut roster = MemberRoster::default();
    let members = [
        (founder, "Owner", 2048, "Online", true),
        (
            AgentKey::from(Uuid::from_u128(0x5a11_e000_0000_4000_8000_0000_0000_0012)),
            "Builder",
            512,
            "Yesterday",
            false,
        ),
        (
            AgentKey::from(Uuid::from_u128(0x5a11_e000_0000_4000_8000_0000_0000_0013)),
            "Member",
            0,
            "Online",
            false,
        ),
    ];
    for ((agent, _title, _land, _status, _owner), name) in
        members
            .iter()
            .zip(["Sample Resident", "Example Neighbour", "Test Visitor"])
    {
        avatars.note_legacy_name(*agent, &cx.text(name));
    }
    let chunk: Vec<GroupMember> = members
        .iter()
        .map(|(agent, title, land, status, owner)| GroupMember {
            agent_id: *agent,
            contribution: LandArea(*land),
            online_status: cx.text(status),
            agent_powers: 0,
            title: cx.text(title),
            is_owner: *owner,
        })
        .collect();
    roster.apply(128, &chunk);
    // The "Everyone" role has no id of its own (`None`); the others do.
    let roles = [
        (None, "Everyone", "Member", 128),
        (
            Some(0x5a11_e000_0000_4000_8000_0000_0000_0031),
            "Owners",
            "Owner",
            1,
        ),
        (
            Some(0x5a11_e000_0000_4000_8000_0000_0000_0032),
            "Builders",
            "Builder",
            12,
        ),
    ]
    .into_iter()
    .map(|(id, name, title, members)| GroupRole {
        role_id: id.map(|id| GroupRoleKey::from(Uuid::from_u128(id))),
        name: cx.text(name),
        title: cx.text(title),
        description: String::new(),
        powers: 0,
        members,
    })
    .collect();
    let notices = [
        (
            0x5a11_e000_0000_4000_8000_0000_0000_0040,
            "Build meeting on Sunday",
            1_758_000_000,
            true,
        ),
        (
            0x5a11_e000_0000_4000_8000_0000_0000_0041,
            "Sandbox cleanup this week",
            1_757_400_000,
            false,
        ),
    ]
    .into_iter()
    .map(|(id, subject, timestamp, has_attachment)| GroupNotice {
        notice_id: GroupNoticeKey::from(Uuid::from_u128(id)),
        timestamp,
        from_name: cx.text("Sample Resident"),
        subject: cx.text(subject),
        has_attachment,
        asset_type: 0,
    })
    .collect();
    let state = GroupProfileState {
        target: Some(target),
        profile: Some(profile.clone()),
        roster,
        roles,
        notices,
        general_draft: GeneralDraft::from_profile(&profile),
        agent_powers: profile.powers,
        titles: vec![GroupTitle {
            title: cx.text("Owner"),
            role_id: None,
            selected: true,
        }],
        accept_notices: true,
        list_in_profile: true,
        ..GroupProfileState::default()
    };
    build_general_structure(
        commands,
        scaffold.general_panel,
        target,
        &profile,
        GeneralSig::for_profile(&profile, true, state.agent_powers),
        &state,
        &mut ui,
    );
    for (node, value) in general_value_texts(&ui.general_handles, &profile, &state, &avatars) {
        if let Some(node) = node {
            commands.entity(node).insert(Text::new(value));
        }
    }

    let mut members = member_rows(&state);
    order_members(&mut members, &default_sort_keys(&MEMBERS_TABLE), &avatars);
    spawn_specimen_rows(
        commands,
        SpecimenTable {
            root: scaffold.members_table,
            viewport: scaffold.members_viewport,
        },
        &MEMBERS_TABLE,
        members
            .iter()
            .map(|row| member_row_cells(row, avatars.label_text(row.agent)))
            .collect(),
    );
    // The live line is `group-members-count` formatted with the two counts; a
    // specimen has no translator, so it writes the English sentence that key
    // produces.
    commands
        .entity(scaffold.members_count_text)
        .insert(Text::new(cx.text(&format!(
            "{} of {} loaded",
            state.roster.loaded(),
            state.roster.total
        ))));
    let mut roles = role_rows(&state);
    order_roles(&mut roles, &default_sort_keys(&ROLES_TABLE));
    spawn_specimen_rows(
        commands,
        SpecimenTable {
            root: scaffold.roles_table,
            viewport: scaffold.roles_viewport,
        },
        &ROLES_TABLE,
        roles.iter().map(|row| role_row_cells(row, false)).collect(),
    );
    let mut notices = notice_rows(&state);
    order_notices(&mut notices, &default_sort_keys(&NOTICES_TABLE));
    spawn_specimen_rows(
        commands,
        SpecimenTable {
            root: scaffold.notices_table,
            viewport: scaffold.notices_viewport,
        },
        &NOTICES_TABLE,
        notices.iter().map(notice_row_cells).collect(),
    );
    // What the per-window rebuild systems draw into the rest of a window that
    // has just opened, run here as the builders they call: the New Role button,
    // the details area's hint, the notice body's hint and the compose area.
    if state.has_power(group_powers::ROLE_CREATE) {
        spawn_new_role_button(commands, &mut ui);
    }
    spawn_details_area(commands, &state, &avatars, &mut ui);
    spawn_notice_body(commands, ui.notice_body_area, &state, ui.font_size);
    spawn_compose_area(
        commands,
        state.has_power(group_powers::NOTICES_SEND),
        &mut ui,
    );
    parent
}

/// Build the persistent Members & Roles tab skeleton: a members column (the table
/// widget's header + virtualized viewport) over a roles table, over a details
/// area. Returns the `(members_table, members_viewport, members_count_text,
/// roles_table, roles_viewport, roles_new_container, details_area)`.
fn build_members_scaffold(
    commands: &mut Commands,
    panel: Entity,
    font_size: f32,
) -> (Entity, Entity, Entity, Entity, Entity, Entity, Entity) {
    // Vertical stack: members list (grows) over the roles list over the details
    // area — the reference lays the roles list below the members, not beside.
    let members_column = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                min_width: Val::Px(0.0),
                min_height: Val::Px(0.0),
                ..column(Val::Px(2.0))
            },
            ChildOf(panel),
        ))
        .id();
    // The count line ("loaded N of TOTAL") beside a Refresh button — the first SL
    // fetch is just officers / owners, so Refresh pulls the full roster.
    let count_row = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::SpaceBetween,
                ..default()
            },
            ChildOf(members_column),
        ))
        .id();
    let members_count_text = commands
        .spawn((
            Text::new(String::new()),
            UiFont::Sans.at(font_size),
            TextColor(DIM_LABEL_COLOR),
            Node {
                flex_grow: 1.0,
                min_width: Val::Px(0.0),
                ..default()
            },
            Pickable::IGNORE,
            ChildOf(count_row),
        ))
        .id();
    spawn_action_button(
        commands,
        count_row,
        "group-members-refresh",
        GroupProfileAction::RefreshMembers,
        0,
        font_size,
    );
    // The members table (widget-owned header + virtualized, sortable, resizable
    // columns) fills the space below the count line.
    let members_table = spawn_table(commands, members_column, &MEMBERS_TABLE, font_size);
    let members_viewport = members_table.viewport;
    commands.entity(members_viewport).insert(TabIndex(2));

    // The roles column below the members: the roles table (widget-owned header +
    // virtualized, sortable, resizable columns), bounded so it scrolls rather than
    // pushing the details area away.
    let roles_column = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_shrink: 0.0,
                // A *definite* height, not just a max: the roles table's virtualized
                // rows are absolute-positioned and contribute no content height, so a
                // content-sized container would collapse its viewport to nothing.
                height: Val::Px(ROLES_LIST_HEIGHT),
                min_height: Val::Px(0.0),
                ..column(Val::Px(2.0))
            },
            ChildOf(panel),
        ))
        .id();
    commands.spawn((
        Text::default(),
        Translated::new("group-roles-header"),
        UiFont::Sans.at(font_size),
        TextColor(DIM_LABEL_COLOR),
        Pickable::IGNORE,
        ChildOf(roles_column),
    ));
    let roles_table = spawn_table(commands, roles_column, &ROLES_TABLE, font_size);
    let roles_viewport = roles_table.viewport;
    commands.entity(roles_viewport).insert(TabIndex(2));
    // The New Role button lives in its own persistent container below the roles
    // table, so it is built once and never disturbs the pooled rows.
    let roles_new_container = commands
        .spawn((
            Node {
                flex_shrink: 0.0,
                ..column(Val::Px(2.0))
            },
            Name::new("group-roles-new"),
            ChildOf(roles_column),
        ))
        .id();

    // The lower details area, rebuilt on selection.
    let details_area = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_shrink: 0.0,
                border: UiRect::top(Val::Px(1.0)),
                padding: UiRect::top(Val::Px(6.0)),
                ..column(Val::Px(4.0))
            },
            BorderColor::all(BUTTON_BORDER),
            Name::new("group-details-area"),
            ChildOf(panel),
        ))
        .id();

    (
        members_table.root,
        members_viewport,
        members_count_text,
        roles_table.root,
        roles_viewport,
        roles_new_container,
        details_area,
    )
}

/// Build the persistent Notices tab skeleton: the notices table (widget-owned
/// header + virtualized, sortable, resizable columns), a body view, and a compose
/// area. Returns `(notices_table, notices_viewport, notice_body_area,
/// compose_area)`.
fn build_notices_scaffold(
    commands: &mut Commands,
    panel: Entity,
    font_size: f32,
) -> (Entity, Entity, Entity, Entity) {
    let notices_table = spawn_table(commands, panel, &NOTICES_TABLE, font_size);
    let notices_viewport = notices_table.viewport;
    commands.entity(notices_viewport).insert(TabIndex(2));
    let notice_body_area = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_shrink: 0.0,
                min_height: Val::Px(60.0),
                border: UiRect::top(Val::Px(1.0)),
                padding: UiRect::top(Val::Px(6.0)),
                ..column(Val::Px(4.0))
            },
            BorderColor::all(BUTTON_BORDER),
            Name::new("group-notice-body"),
            ChildOf(panel),
        ))
        .id();
    let compose_area = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_shrink: 0.0,
                border: UiRect::top(Val::Px(1.0)),
                padding: UiRect::top(Val::Px(6.0)),
                ..column(Val::Px(4.0))
            },
            BorderColor::all(BUTTON_BORDER),
            Name::new("group-notice-compose"),
            ChildOf(panel),
        ))
        .id();
    (
        notices_table.root,
        notices_viewport,
        notice_body_area,
        compose_area,
    )
}

// ---------------------------------------------------------------------------
// Open / ingest.
// ---------------------------------------------------------------------------

/// Open a group profile **per group** (`viewer-keyed-floater-audit`): raise this
/// group's window when it is already up, and otherwise spawn one, build its
/// content and fire the profile requests behind it.
///
/// Every open in the frame is honoured, not just the last: two Info buttons hit
/// in the same frame are two groups, and each gets a window. Only a *new* window
/// fetches — re-opening a group already on screen brings its window forward with
/// everything it has already received (and its unsaved charter / notice drafts)
/// intact.
fn open_group_profile(
    mut opens: MessageReader<OpenGroupProfile>,
    mut floaters: KeyedFloaters,
    groups: Res<GroupsModel>,
    mut dirty: Query<&mut GroupProfileDirty>,
    mut sl_commands: MessageWriter<SlCommand>,
    mut commands: Commands,
) {
    for open in opens.read().copied() {
        let group = open.group;
        let opened = floaters.open(group_profile_floater_spec(), group_profile_key(group));
        let KeyedFloaterOpen::Spawned(handle) = opened else {
            // Already up: repaint it from what it has, so an open after an edit
            // shows the edit. Each sub-panel still skips itself when its own
            // guard says nothing changed.
            if let Ok(mut dirty) = dirty.get_mut(opened.root()) {
                dirty.mark_all();
            }
            continue;
        };
        commands
            .entity(handle.title_text)
            .insert(Translated::new("group-profile-title"));
        // The membership toggle is a login-time push the model already holds.
        let accept_notices = groups.accepts_notices(group).unwrap_or(true);
        build_group_profile_content(&mut commands, handle, group, accept_notices);
        fetch_group(group, &mut sl_commands);
    }
}

/// Fire every group-profile request for `group` (both the CAPS and UDP member
/// fetches, so both grids answer — duplicates are deduplicated).
fn fetch_group(group: GroupKey, sl_commands: &mut MessageWriter<SlCommand>) {
    sl_commands.write(SlCommand(Command::RequestGroupProfile(group)));
    sl_commands.write(SlCommand(Command::FetchGroupMembers(group)));
    sl_commands.write(SlCommand(Command::RequestGroupMembers(group)));
    sl_commands.write(SlCommand(Command::RequestGroupRoles(group)));
    sl_commands.write(SlCommand(Command::RequestGroupRoleMembers(group)));
    sl_commands.write(SlCommand(Command::RequestGroupTitles(group)));
    sl_commands.write(SlCommand(Command::RequestGroupNotices(group)));
}

/// Fold group-related session events into **every** open window whose group they
/// are about, marking that window's affected sub-panels dirty and bumping its
/// list revisions.
///
/// The frame's events are collected once and replayed per window: a reader is
/// consumed by the first pass over it, so with two group profiles open the
/// second would otherwise see nothing.
fn ingest_group_profile_events(
    mut events: MessageReader<SlEvent>,
    mut windows: Query<(&mut GroupProfileState, &mut GroupProfileDirty)>,
    mutes: Option<Res<crate::social::MuteModel>>,
    mut sl_commands: MessageWriter<SlCommand>,
) {
    let frame: Vec<&SlEvent> = events.read().collect();
    if frame.is_empty() {
        return;
    }
    let mutes = mutes.as_deref().map(crate::social::MuteModel::list);
    for (mut state, mut dirty) in &mut windows {
        let Some(target) = state.target else {
            continue;
        };
        ingest_for_window(
            &frame,
            target,
            mutes,
            &mut state,
            &mut dirty,
            &mut sl_commands,
        );
    }
}

/// Keep each window's [`GroupProfileState::agent_powers`] at the agent's
/// powers in its group, as its membership states them, and re-lay out every
/// sub-panel the powers gate when they change: on open, and when a role
/// change re-sends the membership.
fn sync_agent_powers(
    groups: Res<GroupsModel>,
    mut windows: Query<(&mut GroupProfileState, &mut GroupProfileDirty)>,
) {
    for (mut state, mut dirty) in &mut windows {
        let Some(target) = state.target else {
            continue;
        };
        let powers = groups.powers_in(target);
        if state.agent_powers != powers {
            state.agent_powers = powers;
            dirty.mark_all();
        }
    }
}

/// Fold this frame's events into one window's state (see
/// [`ingest_group_profile_events`]).
fn ingest_for_window(
    frame: &[&SlEvent],
    target: GroupKey,
    mutes: Option<&MuteList>,
    state: &mut GroupProfileState,
    dirty: &mut GroupProfileDirty,
    sl_commands: &mut MessageWriter<SlCommand>,
) {
    for event in frame {
        match &event.0 {
            SlSessionEvent::GroupProfileReceived(profile) if profile.group_id == target => {
                state.general_draft = GeneralDraft::from_profile(profile);
                state.profile = Some((**profile).clone());
                // Structure may change (powers/membership) + values need a refresh.
                dirty.general = true;
                dirty.general_values = true;
                dirty.compose = true;
                dirty.details = true;
            }
            SlSessionEvent::GroupMembers {
                group_id,
                member_count,
                members,
                ..
            } if *group_id == target => {
                let total = usize::try_from(*member_count).unwrap_or(0);
                state.roster.apply(total, members);
                // Resolve the newly-loaded members' names.
                let ids: Vec<AgentKey> = members.iter().map(|member| member.agent_id).collect();
                if !ids.is_empty() {
                    sl_commands.write(SlCommand(Command::RequestAvatarNames(ids)));
                }
                state.members_revision = state.members_revision.wrapping_add(1);
            }
            SlSessionEvent::GroupRoleData {
                group_id, roles, ..
            } if *group_id == target => {
                state.roles.clone_from(roles);
                state.roles_revision = state.roles_revision.wrapping_add(1);
                dirty.details = true;
            }
            SlSessionEvent::GroupRoleMembers {
                group_id, pairs, ..
            } if *group_id == target => {
                for pair in pairs {
                    if !state.role_members.contains(pair) {
                        state.role_members.push(*pair);
                    }
                }
                dirty.details = true;
            }
            SlSessionEvent::GroupTitles {
                group_id, titles, ..
            } if *group_id == target => {
                state.title_index = titles.iter().position(|title| title.selected).unwrap_or(0);
                state.titles.clone_from(titles);
                // The title text updates in place — no structure change.
                dirty.general_values = true;
            }
            SlSessionEvent::GroupNotices {
                group_id, notices, ..
            } if *group_id == target => {
                if merge_notices(&mut state.notices, notices) {
                    state.notices_revision = state.notices_revision.wrapping_add(1);
                }
            }
            SlSessionEvent::InstantMessageReceived(im)
                if matches!(
                    im.dialog,
                    ImDialog::GroupNotice | ImDialog::GroupNoticeRequested
                ) && state.pending_notice.is_some() =>
            {
                if let Some(notice_id) = state.pending_notice.take() {
                    // A notice a blocked resident posted is not shown, even
                    // asked for: the reference drops the requested notice as
                    // it drops the pushed one (`processNewMessage`).
                    if mutes.is_some_and(|mutes| {
                        crate::group_notice::notice_sender_muted(im, target, mutes)
                    }) {
                        info!("group notice from muted {} not shown", im.from_agent_name);
                        continue;
                    }
                    let body = split_notice(&im.message).1.to_owned();
                    state.notice_bodies.insert(notice_id, body);
                    dirty.notice_body = true;
                }
            }
            // A notice posted to the group while its window is open: the list
            // is asked for again, as the reference's notice toast does
            // (`LLGroupActions::refresh_notices`), so a member the notice was
            // sent to lists it, and so does its poster, who is sent it too.
            SlSessionEvent::InstantMessageReceived(im)
                if matches!(im.dialog, ImDialog::GroupNotice)
                    && im
                        .group_notice()
                        .is_some_and(|notice| notice.group_id == target) =>
            {
                sl_commands.write(SlCommand(Command::RequestGroupNotices(target)));
            }
            _other => {}
        }
    }
}

// ---------------------------------------------------------------------------
// View sync (virtualized lists).
// ---------------------------------------------------------------------------

/// Rebuild [`MembersView`] when the roster **or the table sort** advances,
/// keeping the viewport's item count and the header count in step, and ordering
/// by the table widget's current (persisted / clicked) sort.
fn sync_members_view(
    mut windows: Query<(&GroupProfileState, &mut MembersView, &GroupProfileUi)>,
    avatars: Res<AvatarState>,
    translator: Translator,
    tables: Query<&TableState>,
    mut lists: Query<&mut VirtualList>,
    mut texts: Query<&mut Text>,
) {
    for (state, mut view, ui) in &mut windows {
        // The current sort (revision + keys) from the widget; an empty default before
        // the table exists just leaves the roster in arrival order.
        let (sort_revision, keys) = tables
            .get(ui.members_table)
            .map(TableState::sort_stamp)
            .unwrap_or_default();
        if view.built_revision == state.members_revision
            && view.built_sort_revision == sort_revision
        {
            continue;
        }
        view.built_revision = state.members_revision;
        view.built_sort_revision = sort_revision;
        view.rows = member_rows(state);
        order_members(&mut view.rows, &keys, &avatars);
        if let Ok(mut list) = lists.get_mut(ui.members_viewport) {
            list.item_count = view.rows.len();
            list.scroll_to_top();
        }
        let loaded = i64::try_from(state.roster.loaded()).unwrap_or(i64::MAX);
        let total = i64::try_from(state.roster.total).unwrap_or(i64::MAX);
        let label = translator.format(
            "group-members-count",
            &TransArgs::new().int("loaded", loaded).int("total", total),
        );
        if let Ok(mut text) = texts.get_mut(ui.members_count_text)
            && text.0 != label
        {
            text.0 = label;
        }
    }
}

/// The roster as unordered member rows — the projection the members table
/// binds, before [`order_members`] sorts it.
fn member_rows(state: &GroupProfileState) -> Vec<MemberRow> {
    state
        .roster
        .members
        .iter()
        .map(|member| MemberRow {
            agent: member.agent_id,
            title: member.title.clone(),
            contribution: member.contribution.to_string(),
            status: member.online_status.clone(),
            is_owner: member.is_owner,
        })
        .collect()
}

/// A member row's cells, in column order, as `(value, accented)`: the name the
/// row shows (accented for an owner), the title, the land contribution and the
/// online status.
fn member_row_cells(row: &MemberRow, name: String) -> [(String, bool); 4] {
    [
        (name, row.is_owner),
        (row.title.clone(), false),
        (row.contribution.clone(), false),
        (row.status.clone(), false),
    ]
}

/// Order member rows by the table's sort keys, breaking ties by resolved name
/// then agent id so the order is stable across rebinds. Each column orders
/// name / title / status case-folded, contribution numerically.
fn order_members(rows: &mut [MemberRow], keys: &[(&str, bool)], avatars: &AvatarState) {
    order_by_sort_keys(
        rows,
        keys,
        |token, left, right| match *token {
            "title" => left.title.to_lowercase().cmp(&right.title.to_lowercase()),
            "land" => {
                contribution_value(&left.contribution).cmp(&contribution_value(&right.contribution))
            }
            "status" => left.status.to_lowercase().cmp(&right.status.to_lowercase()),
            _name => {
                member_sort_key(left.agent, avatars).cmp(&member_sort_key(right.agent, avatars))
            }
        },
        |left, right| {
            member_sort_key(left.agent, avatars)
                .cmp(&member_sort_key(right.agent, avatars))
                .then_with(|| left.agent.to_string().cmp(&right.agent.to_string()))
        },
    );
}

/// The numeric value of a contribution cell (the leading integer), for sorting
/// the Land column numerically rather than lexically.
fn contribution_value(text: &str) -> i64 {
    text.split_whitespace()
        .next()
        .and_then(|number| number.parse::<i64>().ok())
        .unwrap_or(0)
}

/// A member row's sort key: the name the row **shows**, lower-cased — so the
/// roster sorts the way it reads, alias and display name included.
fn member_sort_key(agent: AgentKey, avatars: &AvatarState) -> String {
    avatars.label_text(agent).to_lowercase()
}

/// Rebuild [`NoticesView`] when the notice revision **or the table sort**
/// advances, keeping the viewport's item count in step and ordering by the table
/// widget's current sort (default: newest first).
fn sync_notices_view(
    mut windows: Query<(&GroupProfileState, &mut NoticesView, &GroupProfileUi)>,
    tables: Query<&TableState>,
    mut lists: Query<&mut VirtualList>,
) {
    for (state, mut view, ui) in &mut windows {
        let (sort_revision, keys) = tables
            .get(ui.notices_table)
            .map(TableState::sort_stamp)
            .unwrap_or_default();
        if view.built_revision == state.notices_revision
            && view.built_sort_revision == sort_revision
        {
            continue;
        }
        view.built_revision = state.notices_revision;
        view.built_sort_revision = sort_revision;
        let mut rows = notice_rows(state);
        order_notices(&mut rows, &keys);
        view.rows = rows;
        if let Ok(mut list) = lists.get_mut(ui.notices_viewport) {
            list.item_count = view.rows.len();
            list.scroll_to_top();
        }
    }
}

/// The notice headers as unordered notice rows — the projection the notices
/// table binds, before [`order_notices`] sorts it.
fn notice_rows(state: &GroupProfileState) -> Vec<NoticeRow> {
    state
        .notices
        .iter()
        .enumerate()
        .map(|(index, notice)| NoticeRow {
            index,
            subject: notice.subject.clone(),
            from_name: notice.from_name.clone(),
            date: format_unix_date(i64::from(notice.timestamp)),
            timestamp: notice.timestamp,
            has_attachment: notice.has_attachment,
        })
        .collect()
}

/// A notice row's cells, in column order, as `(value, accented)`: the subject
/// (marked when the notice carries an attachment), the sender and the date.
fn notice_row_cells(row: &NoticeRow) -> [(String, bool); 3] {
    let subject = if row.has_attachment {
        format!("\u{1F4CE} {}", row.subject)
    } else {
        row.subject.clone()
    };
    [
        (subject, false),
        (row.from_name.clone(), false),
        (row.date.clone(), false),
    ]
}

/// Order notice rows by the table's sort keys, breaking ties by the timestamp
/// (newest first) so the order is stable. Subject / from order case-folded, the
/// date column by the timestamp behind the rendered date.
fn order_notices(rows: &mut [NoticeRow], keys: &[(&str, bool)]) {
    order_by_sort_keys(
        rows,
        keys,
        |token, left, right| match *token {
            "subject" => left
                .subject
                .to_lowercase()
                .cmp(&right.subject.to_lowercase()),
            "from" => left
                .from_name
                .to_lowercase()
                .cmp(&right.from_name.to_lowercase()),
            _date => left.timestamp.cmp(&right.timestamp),
        },
        |left, right| right.timestamp.cmp(&left.timestamp),
    );
}

// ---------------------------------------------------------------------------
// Rebuild: General tab.
// ---------------------------------------------------------------------------

/// Drive the General tab: build its **structure once** (per subject / signature)
/// and update its **values in place** — never respawning the tab on a value
/// reply, so no node is spawned and despawned in the same frame.
fn build_general_tab(
    mut windows: Query<(
        &GroupProfileState,
        &mut GroupProfileDirty,
        &mut GroupProfileUi,
    )>,
    avatars: Res<AvatarState>,
    groups: Res<GroupsModel>,
    mut texts: Query<(&mut Text, &mut TextColor)>,
    mut checks: GeneralChecks,
    mut commands: Commands,
) {
    for (state, mut dirty, mut ui) in &mut windows {
        if !dirty.general && !dirty.general_values {
            continue;
        }
        let structure_dirty = dirty.general;
        dirty.general = false;
        dirty.general_values = false;
        let Some(target) = state.target else {
            continue;
        };
        // Title: the group name once known (a plain string, not the Fluent key).
        if let Some(profile) = state.profile.as_ref()
            && !profile.name.is_empty()
            && let Ok((mut text, _)) = texts.get_mut(ui.title_text)
        {
            profile.name.clone_into(&mut text.0);
            commands.entity(ui.title_text).remove::<Translated>();
        }
        let panel = ui.general_panel;
        let Some(profile) = state.profile.clone() else {
            // No profile yet: a loading placeholder, built once on the fresh open (the
            // open teardown cleared the panel and the signature). Not respawned on a
            // value-only tick.
            if structure_dirty && ui.general_sig.is_none() {
                spawn_key_label(
                    &mut commands,
                    panel,
                    "group-profile-loading",
                    DIM_LABEL_COLOR,
                    ui.font_size,
                );
            }
            continue;
        };
        let sig = GeneralSig::for_profile(&profile, groups.is_member(target), state.agent_powers);
        // (Re)build the structure only when the layout could differ — first profile,
        // or a powers/membership change on a re-fetch (both rare and user-paced).
        if ui.general_sig != Some(sig) {
            commands.entity(panel).despawn_related::<Children>();
            ui.charter_field = None;
            ui.fee_field = None;
            ui.general_handles = GeneralHandles::default();
            build_general_structure(&mut commands, panel, target, &profile, sig, state, &mut ui);
            ui.general_sig = Some(sig);
        }
        update_general_values(&ui, &profile, state, &avatars, &mut texts, &mut checks);
    }
}

/// Spawn the General tab's fixed skeleton for `sig`, storing handles to every
/// value node in [`GroupProfileUi::general_handles`]. Called once per structure.
fn build_general_structure(
    commands: &mut Commands,
    panel: Entity,
    target: GroupKey,
    profile: &GroupProfile,
    sig: GeneralSig,
    state: &GroupProfileState,
    ui: &mut GroupProfileUi,
) {
    let font_size = ui.font_size;
    // Insignia beside the identity facts — or above them, once a large UI
    // font makes the facts (a group key is one unbreakable word) wider than
    // what the insignia leaves.
    let top = commands
        .spawn((
            Node {
                align_items: AlignItems::FlexStart,
                flex_wrap: FlexWrap::Wrap,
                row_gap: Val::Px(8.0),
                ..row(Val::Px(8.0))
            },
            ChildOf(panel),
        ))
        .id();
    spawn_insignia(commands, top, profile.insignia_id, font_size);
    let facts = commands
        .spawn((
            Node {
                ..column(Val::Px(4.0))
            },
            ChildOf(top),
        ))
        .id();
    let name_row = spawn_labeled_row(commands, facts, "group-profile-name", font_size);
    spawn_value_label(
        commands,
        name_row,
        profile.name.clone(),
        LABEL_COLOR,
        font_size,
    );
    let key_row = spawn_labeled_row(commands, facts, "group-profile-key", font_size);
    spawn_value_label(
        commands,
        key_row,
        target.to_string(),
        DIM_LABEL_COLOR,
        font_size,
    );
    let founder_row = spawn_labeled_row(commands, facts, "group-profile-founder", font_size);
    ui.general_handles.founder = Some(spawn_value_node(commands, founder_row, font_size));
    let counts_row = spawn_labeled_row(commands, facts, "group-profile-members-roles", font_size);
    ui.general_handles.counts = Some(spawn_value_node(commands, counts_row, font_size));
    let fee_row = spawn_labeled_row(commands, facts, "group-profile-join-fee", font_size);
    ui.general_handles.fee_display = Some(spawn_value_node(commands, fee_row, font_size));

    // Charter — a build-once editor for identity-holders (its value is never
    // overwritten so edits survive), a read block otherwise.
    let charter_label = spawn_section_label(commands, panel, "group-profile-charter", font_size);
    if sig.can_edit_identity {
        let charter = spawn_text_input(
            commands,
            panel,
            &TextInputSpec {
                initial: profile.charter.clone(),
                font_size,
                visible_lines: 4.0,
                tab_index: 2,
                max_characters: Some(511),
                ..TextInputSpec::new("group-charter", TextInputKind::Multiline)
            },
        );
        // The section caption above the editor is its label.
        commands.entity(charter).insert(LabelledBy(charter_label));
        ui.charter_field = Some(charter);
    } else {
        spawn_text_block(commands, panel, profile.charter.clone(), font_size);
    }

    // Identity flags — editable toggles for identity-holders, read-only glyphs
    // otherwise. "Open enrollment" and the fee are gated on member-options.
    ui.general_handles.open_enrollment_glyph = Some(spawn_flag_row(
        commands,
        panel,
        "group-profile-open-enrollment",
        state.general_draft.open_enrollment,
        sig.can_edit_options
            .then_some(GroupProfileAction::ToggleOpenEnrollment),
        font_size,
    ));
    ui.general_handles.mature_glyph = Some(spawn_flag_row(
        commands,
        panel,
        "group-profile-mature",
        state.general_draft.mature,
        sig.can_edit_identity
            .then_some(GroupProfileAction::ToggleMature),
        font_size,
    ));
    ui.general_handles.show_in_list_glyph = Some(spawn_flag_row(
        commands,
        panel,
        "group-profile-show-in-list",
        state.general_draft.show_in_list,
        sig.can_edit_identity
            .then_some(GroupProfileAction::ToggleShowInList),
        font_size,
    ));
    if sig.can_edit_options {
        let fee_edit = spawn_labeled_row(commands, panel, "group-profile-join-fee", font_size);
        // The reference's `spin_enrollment_fee`: a Linden dollar a step, up
        // to L$99 999.
        ui.fee_field = Some(
            spawn_spinner(
                commands,
                fee_edit,
                &SpinnerSpec {
                    input: TextInputSpec {
                        initial: profile.membership_fee.0.to_string(),
                        font_size,
                        width_glyphs: 8.0,
                        tab_index: 3,
                        ..TextInputSpec::new("group-fee", TextInputKind::NonNegativeInteger)
                    },
                    step: SpinStep::new(1.0, 0.0, 99_999.0, 0),
                },
            )
            .field,
        );
    }
    if sig.can_edit_identity || sig.can_edit_options {
        let save_row = spawn_button_row(commands, panel);
        spawn_action_button(
            commands,
            save_row,
            "group-profile-save",
            GroupProfileAction::SaveGeneral,
            4,
            font_size,
        );
    }

    // The agent's own membership controls.
    spawn_section_label(commands, panel, "group-profile-my-membership", font_size);
    if sig.is_member {
        ui.general_handles.accept_notices_glyph = Some(spawn_flag_row(
            commands,
            panel,
            "group-profile-receive-notices",
            state.accept_notices,
            Some(GroupProfileAction::ToggleAcceptNotices),
            font_size,
        ));
        ui.general_handles.list_in_profile_glyph = Some(spawn_flag_row(
            commands,
            panel,
            "group-profile-list-in-profile",
            state.list_in_profile,
            Some(GroupProfileAction::ToggleListInProfile),
            font_size,
        ));
        let title_row = spawn_labeled_row(commands, panel, "group-profile-active-title", font_size);
        ui.general_handles.title_text = Some(spawn_cycle_button(
            commands,
            title_row,
            GroupProfileAction::CycleTitle,
            5,
            font_size,
        ));
    } else {
        let join_row = spawn_button_row(commands, panel);
        if sig.join_shown {
            spawn_action_button(
                commands,
                join_row,
                "group-profile-join",
                GroupProfileAction::Join,
                5,
                font_size,
            );
        } else {
            spawn_key_label(
                commands,
                join_row,
                "group-profile-invite-only",
                DIM_LABEL_COLOR,
                font_size,
            );
        }
    }

    // Always available: copy the group's SLURL for pasting into chat.
    let copy_row = spawn_button_row(commands, panel);
    spawn_action_button(
        commands,
        copy_row,
        "group-profile-copy-slurl",
        GroupProfileAction::CopySlurl,
        6,
        font_size,
    );
}

/// The General tab's checkbox state and the queue its ticks are moved through,
/// bundled so the update function stays inside Bevy's parameter count.
#[derive(bevy::ecs::system::SystemParam)]
struct GeneralChecks<'w, 's> {
    /// Which flag checkboxes carry their tick.
    ticked: Query<'w, 's, Has<Checked>>,
    /// The queue a tick is moved through.
    commands: Commands<'w, 's>,
}

/// Update the General tab's value nodes in place from the current state — the
/// founder name (resolves async), the counts / fee (a re-fetch), the flag glyphs
/// (toggled), and the active title (cycled). No respawn.
fn update_general_values(
    ui: &GroupProfileUi,
    profile: &GroupProfile,
    state: &GroupProfileState,
    avatars: &AvatarState,
    texts: &mut Query<(&mut Text, &mut TextColor)>,
    checks: &mut GeneralChecks<'_, '_>,
) {
    let handles = &ui.general_handles;
    for (node, value) in general_value_texts(handles, profile, state, avatars) {
        set_value_node(texts, node, &value);
    }
    for (checkbox, on) in [
        (
            handles.open_enrollment_glyph,
            state.general_draft.open_enrollment,
        ),
        (handles.mature_glyph, state.general_draft.mature),
        (handles.show_in_list_glyph, state.general_draft.show_in_list),
        (handles.accept_notices_glyph, state.accept_notices),
        (handles.list_in_profile_glyph, state.list_in_profile),
    ] {
        if let Some(checkbox) = checkbox {
            set_toggle_marker(&mut checks.commands, &checks.ticked, checkbox, on);
        }
    }
}

/// The General tab's in-place value texts, each paired with the node that shows
/// it (`None` for a node this structure variant does not have): the founder's
/// name, the member / role counts, the join fee and the active title. What
/// [`update_general_values`] writes on every value change, and what the specimen
/// fills its freshly built tab with.
fn general_value_texts(
    handles: &GeneralHandles,
    profile: &GroupProfile,
    state: &GroupProfileState,
    avatars: &AvatarState,
) -> [(Option<Entity>, String); 4] {
    let title = state
        .titles
        .get(state.title_index)
        .map_or("", |title| title.title.as_str());
    [
        (handles.founder, avatars.label_text(profile.founder_id)),
        (
            handles.counts,
            format!("{} / {}", profile.member_count, profile.role_count),
        ),
        (
            handles.fee_display,
            format!("L$ {}", profile.membership_fee.0),
        ),
        (handles.title_text, title.to_owned()),
    ]
}

// ---------------------------------------------------------------------------
// Rebuild: roles list.
// ---------------------------------------------------------------------------

/// Rebuild [`RolesView`] when the role list **or the table sort** advances,
/// keeping the viewport's item count in step and ordering by the roles table's
/// current sort (default: name ascending).
fn sync_roles_view(
    mut windows: Query<(&GroupProfileState, &mut RolesView, &GroupProfileUi)>,
    tables: Query<&TableState>,
    mut lists: Query<&mut VirtualList>,
) {
    for (state, mut view, ui) in &mut windows {
        let (sort_revision, keys) = tables
            .get(ui.roles_table)
            .map(TableState::sort_stamp)
            .unwrap_or_default();
        if view.built_revision == state.roles_revision && view.built_sort_revision == sort_revision
        {
            continue;
        }
        view.built_revision = state.roles_revision;
        view.built_sort_revision = sort_revision;
        view.rows = role_rows(state);
        order_roles(&mut view.rows, &keys);
        if let Ok(mut list) = lists.get_mut(ui.roles_viewport) {
            list.item_count = view.rows.len();
            list.scroll_to_top();
        }
    }
}

/// The roles as unordered role rows — the projection the roles table binds,
/// before [`order_roles`] sorts it.
fn role_rows(state: &GroupProfileState) -> Vec<RoleRowData> {
    state
        .roles
        .iter()
        .map(|role| RoleRowData {
            role_id: role.role_id,
            name: role.name.clone(),
            title: role.title.clone(),
            members: role.members,
        })
        .collect()
}

/// A role row's cells, in column order, as `(value, accented)`: the name
/// (accented while `selected`), the title and the member count.
fn role_row_cells(row: &RoleRowData, selected: bool) -> [(String, bool); 3] {
    [
        (row.name.clone(), selected),
        (row.title.clone(), false),
        (row.members.to_string(), false),
    ]
}

/// Order role rows by the table's sort keys, breaking ties by name (case-folded)
/// so the order is stable. Name / title order case-folded, members numerically.
fn order_roles(rows: &mut [RoleRowData], keys: &[(&str, bool)]) {
    order_by_sort_keys(
        rows,
        keys,
        |token, left, right| match *token {
            "title" => left.title.to_lowercase().cmp(&right.title.to_lowercase()),
            "members" => left.members.cmp(&right.members),
            _name => left.name.to_lowercase().cmp(&right.name.to_lowercase()),
        },
        |left, right| left.name.to_lowercase().cmp(&right.name.to_lowercase()),
    );
}

/// Build the New Role button once, when the create power is known — its own
/// build-once system now the roles list is a widget-owned table.
fn build_roles_new_button(
    mut windows: Query<(&GroupProfileState, &mut GroupProfileUi)>,
    mut commands: Commands,
) {
    for (state, mut ui) in &mut windows {
        if ui.roles_new_built || !state.has_power(group_powers::ROLE_CREATE) {
            continue;
        }
        spawn_new_role_button(&mut commands, &mut ui);
    }
}

/// Build the New Role button into its container below the roles table — the
/// build [`build_roles_new_button`] runs once the create power is known, and the
/// specimen runs for its owner's-eye sample group.
fn spawn_new_role_button(commands: &mut Commands, ui: &mut GroupProfileUi) {
    let font_size = ui.font_size;
    let row = spawn_button_row(commands, ui.roles_new_container);
    spawn_action_button(
        commands,
        row,
        "group-role-new",
        GroupProfileAction::NewRole,
        0,
        font_size,
    );
    ui.roles_new_built = true;
}

/// The role a pooled row currently presents (its id, `None` = the "Everyone"
/// default role), or [`Parked`](BoundRole::Parked) when the pool row is hidden.
#[derive(Component, Debug, Clone, Copy)]
enum BoundRole {
    /// The row is hidden (the pool has more rows than the window needs).
    Parked,
    /// The row shows the role with this id (`None` = "Everyone").
    Bound(Option<GroupRoleKey>),
}

/// Build each newly-pooled role row's cells once, attaching the selection state
/// and press observer.
fn populate_role_rows(
    mut commands: Commands,
    windows: Query<&GroupProfileUi>,
    new_rows: Query<(Entity, &ChildOf), Added<VirtualRow>>,
) {
    for (row_entity, child_of) in &new_rows {
        // Which window's list this row belongs to: every open window pools its
        // own rows under its own viewport.
        let Some(ui) = windows
            .iter()
            .find(|ui| ui.roles_viewport == child_of.parent())
        else {
            continue;
        };
        spawn_table_row(&mut commands, row_entity, ui.roles_table, &ROLES_TABLE);
        commands
            .entity(row_entity)
            .insert(BoundRole::Parked)
            .observe(on_role_row_press);
    }
}

/// Bind each pooled role row to the [`RoleRowData`] it now points at.
fn bind_role_rows(
    windows: Query<(Ref<GroupProfileState>, Ref<RolesView>, &GroupProfileUi)>,
    mut rows: Query<(
        Entity,
        Ref<VirtualRow>,
        &ChildOf,
        &TableRowCells,
        &mut BoundRole,
    )>,
    mut classes: Query<&mut ClassList, Without<Text>>,
    mut texts: Query<(&mut Text, &mut TextColor, Option<&mut ClassList>)>,
) {
    for (state, view, ui) in &windows {
        let refresh_all = view.is_changed() || state.is_changed();
        for (row_entity, row, child_of, cells, mut bound) in &mut rows {
            if child_of.parent() != ui.roles_viewport {
                continue;
            }
            if !refresh_all && !row.is_changed() {
                continue;
            }
            let Some(index) = row.index else {
                continue;
            };
            let Some(role_row) = view.rows.get(index) else {
                continue;
            };
            *bound = BoundRole::Bound(role_row.role_id);
            let selected = state.focus == DetailsFocus::Role(role_row.role_id);
            for (column, (value, accent)) in role_row_cells(role_row, selected).iter().enumerate() {
                set_row_cell(&mut texts, cells, column, value, *accent);
            }
            if let Ok(mut classes) = classes.get_mut(row_entity) {
                set_state_class(&mut classes, SELECTED_CLASS, selected);
            }
        }
    }
}

/// Select a role on press, showing its details and seeding its powers draft.
fn on_role_row_press(
    press: On<PointerPress>,
    rows: Query<&BoundRole>,
    parents: Query<&ChildOf>,
    floaters: Query<(Entity, &Floater)>,
    mut windows: Query<(
        &mut GroupProfileState,
        &mut GroupProfileDirty,
        &GroupProfileUi,
    )>,
    mut focus: ResMut<InputFocus>,
) {
    if press.button != PointerButton::Primary {
        return;
    }
    let Some(window) = host_floater(press.entity, &parents, &floaters) else {
        return;
    };
    let Ok((mut state, mut dirty, ui)) = windows.get_mut(window) else {
        return;
    };
    focus.set(ui.roles_viewport, FocusCause::Navigated);
    let Ok(bound) = rows.get(press.entity) else {
        return;
    };
    let BoundRole::Bound(role_id) = *bound else {
        return;
    };
    state.focus = DetailsFocus::Role(role_id);
    state.role_power_draft = state
        .roles
        .iter()
        .find(|role| role.role_id == role_id)
        .map_or(0, |role| role.powers);
    dirty.details = true;
}

// ---------------------------------------------------------------------------
// Rebuild: details area.
// ---------------------------------------------------------------------------

/// Rebuild the Members & Roles details area when it is dirty, from the current
/// selection focus (a member, a role, or nothing).
fn rebuild_details_area(
    mut windows: Query<(
        &GroupProfileState,
        &mut GroupProfileDirty,
        &mut GroupProfileUi,
    )>,
    avatars: Res<AvatarState>,
    mut commands: Commands,
) {
    for (state, mut dirty, mut ui) in &mut windows {
        if !dirty.details {
            continue;
        }
        dirty.details = false;
        // The hint (nothing selected) is built once and left alone through the reply
        // burst; a member/role selection (user-paced) is what rebuilds the area.
        if state.focus == DetailsFocus::None && ui.details_built == Some(DetailsFocus::None) {
            continue;
        }
        commands
            .entity(ui.details_area)
            .despawn_related::<Children>();
        spawn_details_area(&mut commands, state, &avatars, &mut ui);
    }
}

/// Build the Members & Roles details area for the current selection focus into
/// its (empty) container: the hint for nothing selected, else the member's or
/// the role's details under a Close header. The build [`rebuild_details_area`]
/// runs, and the specimen runs for a window that has just opened.
fn spawn_details_area(
    commands: &mut Commands,
    state: &GroupProfileState,
    avatars: &AvatarState,
    ui: &mut GroupProfileUi,
) {
    let font_size = ui.font_size;
    ui.details_built = Some(state.focus);
    let area = ui.details_area;
    ui.role_name_field = None;
    ui.role_title_field = None;
    ui.role_desc_field = None;
    match state.focus {
        DetailsFocus::None => {
            spawn_key_label(
                commands,
                area,
                "group-details-hint",
                DIM_LABEL_COLOR,
                font_size,
            );
        }
        DetailsFocus::Member(member) => {
            spawn_details_header(commands, area, font_size);
            build_member_details(commands, area, member, state, avatars, font_size);
        }
        DetailsFocus::Role(role_id) => {
            spawn_details_header(commands, area, font_size);
            build_role_details(commands, area, role_id, state, ui);
        }
    }
}

/// A details-area header: a Close button that clears the selection (returning the
/// area to its hint), so the user is never stranded in a member/role detail.
fn spawn_details_header(commands: &mut Commands, area: Entity, font_size: f32) {
    let row = spawn_button_row(commands, area);
    spawn_action_button(
        commands,
        row,
        "group-details-close",
        GroupProfileAction::CloseDetails,
        0,
        font_size,
    );
}

/// Build the selected member's details: name, an Eject button (power-gated), and a
/// role-assignment checklist.
fn build_member_details(
    commands: &mut Commands,
    area: Entity,
    member: AgentKey,
    state: &GroupProfileState,
    avatars: &AvatarState,
    font_size: f32,
) {
    let name_row = spawn_labeled_row(commands, area, "group-details-member", font_size);
    spawn_value_label(
        commands,
        name_row,
        avatars.label_text(member),
        LABEL_COLOR,
        font_size,
    );
    if state.has_power(group_powers::MEMBER_EJECT) {
        let row = spawn_button_row(commands, area);
        spawn_action_button(
            commands,
            row,
            "group-member-eject",
            GroupProfileAction::EjectMember,
            0,
            font_size,
        );
    }
    spawn_section_label(commands, area, "group-details-roles-of-member", font_size);
    let held = state.member_roles(member);
    let can_assign = state.has_power(group_powers::ROLE_ASSIGN_MEMBER);
    let can_remove = state.has_power(group_powers::ROLE_REMOVE_MEMBER);
    for role in &state.roles {
        // Everyone (id None) is implicit and cannot be assigned or removed.
        let everyone = role.role_id.is_none();
        let on = everyone || held.contains(&role.role_id);
        let action = if everyone {
            None
        } else if on {
            can_remove.then_some(GroupProfileAction::ToggleMemberRole(role.role_id))
        } else {
            can_assign.then_some(GroupProfileAction::ToggleMemberRole(role.role_id))
        };
        spawn_toggle_row(commands, area, &role.name, on, action, font_size);
    }
}

/// Build the selected role's details: name / title / description editors
/// (power-gated), the abilities checklist, Save Powers, and Delete.
fn build_role_details(
    commands: &mut Commands,
    area: Entity,
    role_id: Option<GroupRoleKey>,
    state: &GroupProfileState,
    ui: &mut GroupProfileUi,
) {
    let font_size = ui.font_size;
    let Some(role) = state.roles.iter().find(|role| role.role_id == role_id) else {
        return;
    };
    let can_props = state.has_power(group_powers::ROLE_PROPERTIES) && role_id.is_some();
    let can_actions = state.has_power(group_powers::ROLE_CHANGE_ACTIONS) && role_id.is_some();
    let can_delete = state.has_power(group_powers::ROLE_DELETE) && role_id.is_some();

    let name_row = spawn_labeled_row(commands, area, "group-role-name-label", font_size);
    if can_props {
        ui.role_name_field = Some(spawn_text_input(
            commands,
            name_row,
            &TextInputSpec {
                initial: role.name.clone(),
                font_size,
                width_glyphs: 16.0,
                tab_index: 0,
                max_characters: Some(63),
                ..TextInputSpec::new("group-role-name", TextInputKind::Line)
            },
        ));
        let title_row = spawn_labeled_row(commands, area, "group-role-title-label", font_size);
        ui.role_title_field = Some(spawn_text_input(
            commands,
            title_row,
            &TextInputSpec {
                initial: role.title.clone(),
                font_size,
                width_glyphs: 16.0,
                tab_index: 0,
                max_characters: Some(63),
                ..TextInputSpec::new("group-role-title", TextInputKind::Line)
            },
        ));
        spawn_section_label(commands, area, "group-role-desc-label", font_size);
        ui.role_desc_field = Some(spawn_text_input(
            commands,
            area,
            &TextInputSpec {
                initial: role.description.clone(),
                font_size,
                visible_lines: 2.0,
                tab_index: 0,
                max_characters: Some(255),
                ..TextInputSpec::new("group-role-desc", TextInputKind::Multiline)
            },
        ));
        let row = spawn_button_row(commands, area);
        spawn_action_button(
            commands,
            row,
            "group-role-save",
            GroupProfileAction::SaveRoleData,
            0,
            font_size,
        );
    } else {
        spawn_value_label(
            commands,
            name_row,
            role.name.clone(),
            LABEL_COLOR,
            font_size,
        );
        if !role.title.is_empty() {
            let title_row = spawn_labeled_row(commands, area, "group-role-title-label", font_size);
            spawn_value_label(
                commands,
                title_row,
                role.title.clone(),
                LABEL_COLOR,
                font_size,
            );
        }
        if !role.description.is_empty() {
            spawn_text_block(commands, area, role.description.clone(), font_size);
        }
    }

    // Abilities checklist — driven by the powers draft when editable, else the
    // role's stored powers.
    spawn_section_label(commands, area, "group-role-abilities", font_size);
    let powers = if can_actions {
        state.role_power_draft
    } else {
        role.powers
    };
    for (bit, key) in ABILITIES {
        let on = has_power(powers, bit);
        let action = can_actions.then_some(GroupProfileAction::ToggleRolePower(bit));
        spawn_toggle_key_row(commands, area, key, on, action, font_size);
    }
    if can_actions {
        let row = spawn_button_row(commands, area);
        spawn_action_button(
            commands,
            row,
            "group-role-save-powers",
            GroupProfileAction::SaveRolePowers,
            0,
            font_size,
        );
    }
    if can_delete {
        let row = spawn_button_row(commands, area);
        spawn_action_button(
            commands,
            row,
            "group-role-delete",
            GroupProfileAction::DeleteRole,
            0,
            font_size,
        );
    }
}

// ---------------------------------------------------------------------------
// Rebuild: notice compose + body.
// ---------------------------------------------------------------------------

/// Rebuild the notice compose area when dirty: a subject + message editor and a
/// Send button, shown only to members who may send notices.
fn rebuild_compose_area(
    mut windows: Query<(
        &GroupProfileState,
        &mut GroupProfileDirty,
        &mut GroupProfileUi,
    )>,
    mut commands: Commands,
) {
    for (state, mut dirty, mut ui) in &mut windows {
        if !dirty.compose {
            continue;
        }
        dirty.compose = false;
        // Built once when the send power is known; the reply burst never respawns it.
        let can_send = state.has_power(group_powers::NOTICES_SEND);
        if ui.compose_can_send == Some(can_send) {
            continue;
        }
        commands
            .entity(ui.compose_area)
            .despawn_related::<Children>();
        spawn_compose_area(&mut commands, can_send, &mut ui);
    }
}

/// Build the notice compose area into its (empty) container: the subject and
/// message editors and the Send button when the member `can_send`, else
/// nothing. The build [`rebuild_compose_area`] runs once the send power is
/// known, and the specimen runs for its owner's-eye sample group.
fn spawn_compose_area(commands: &mut Commands, can_send: bool, ui: &mut GroupProfileUi) {
    let font_size = ui.font_size;
    ui.compose_can_send = Some(can_send);
    let area = ui.compose_area;
    ui.notice_subject_field = None;
    ui.notice_message_field = None;
    if !can_send {
        return;
    }
    spawn_section_label(commands, area, "group-notice-compose", font_size);
    let subject_row = spawn_labeled_row(commands, area, "group-notice-subject", font_size);
    ui.notice_subject_field = Some(spawn_text_input(
        commands,
        subject_row,
        &TextInputSpec {
            font_size,
            width_glyphs: 24.0,
            tab_index: 0,
            max_characters: Some(63),
            ..TextInputSpec::new("group-notice-subject", TextInputKind::Line)
        },
    ));
    let message_field = spawn_text_input(
        commands,
        area,
        &TextInputSpec {
            font_size,
            visible_lines: 3.0,
            tab_index: 0,
            max_characters: Some(511),
            ..TextInputSpec::new("group-notice-message", TextInputKind::Multiline)
        },
    );
    // It has no caption of its own; the subject row above has.
    commands
        .entity(message_field)
        .insert(Semantic::new(Role::Textbox).name_key("group-notice-message-name"));
    ui.notice_message_field = Some(message_field);
    let row = spawn_button_row(commands, area);
    spawn_action_button(
        commands,
        row,
        "group-notice-send",
        GroupProfileAction::SendNotice,
        0,
        font_size,
    );
}

/// Rebuild the notice body view when dirty: the selected notice's subject and full
/// body (or a loading / hint line).
fn rebuild_notice_body(
    mut windows: Query<(
        &GroupProfileState,
        &mut GroupProfileDirty,
        &mut GroupProfileUi,
    )>,
    mut commands: Commands,
) {
    for (state, mut dirty, mut ui) in &mut windows {
        if !dirty.notice_body {
            continue;
        }
        dirty.notice_body = false;
        // Built once for the hint, then rebuilt only when the user-paced selection or
        // its (later-arriving) body changes — never in the reply burst.
        let body_present = state
            .selected_notice
            .and_then(|index| state.notices.get(index))
            .is_some_and(|notice| state.notice_bodies.contains_key(&notice.notice_id));
        let sig = (state.selected_notice, body_present);
        if ui.notice_body_built == Some(sig) {
            continue;
        }
        ui.notice_body_built = Some(sig);
        let area = ui.notice_body_area;
        commands.entity(area).despawn_related::<Children>();
        spawn_notice_body(&mut commands, area, state, ui.font_size);
    }
}

/// Build the notice body view into its (empty) container `area`: the hint while
/// no notice is selected, else the selected notice's subject and body (or the
/// loading line) and its attachment note. The build [`rebuild_notice_body`]
/// runs, and the specimen runs for a window that has just opened.
fn spawn_notice_body(
    commands: &mut Commands,
    area: Entity,
    state: &GroupProfileState,
    font_size: f32,
) {
    let Some(index) = state.selected_notice else {
        spawn_key_label(
            commands,
            area,
            "group-notice-hint",
            DIM_LABEL_COLOR,
            font_size,
        );
        return;
    };
    let Some(notice) = state.notices.get(index) else {
        return;
    };
    let subject_row = spawn_labeled_row(commands, area, "group-notice-subject", font_size);
    spawn_value_label(
        commands,
        subject_row,
        notice.subject.clone(),
        LABEL_COLOR,
        font_size,
    );
    match state.notice_bodies.get(&notice.notice_id) {
        Some(body) => spawn_text_block(commands, area, body.clone(), font_size),
        None => spawn_key_label(
            commands,
            area,
            "group-profile-loading",
            DIM_LABEL_COLOR,
            font_size,
        ),
    }
    if notice.has_attachment {
        spawn_key_label(
            commands,
            area,
            "group-notice-has-attachment",
            DIM_LABEL_COLOR,
            font_size,
        );
    }
}

// ---------------------------------------------------------------------------
// Virtualized row pools.
// ---------------------------------------------------------------------------

/// The member a pooled row currently presents, or `None` when parked.
#[derive(Component, Debug, Clone, Copy)]
struct BoundMember(Option<AgentKey>);

/// Build each newly-pooled member row's cells once (widget-owned columns +
/// clip + locale ellipsis), attaching the selection state and press observer.
fn populate_member_rows(
    mut commands: Commands,
    windows: Query<&GroupProfileUi>,
    new_rows: Query<(Entity, &ChildOf), Added<VirtualRow>>,
) {
    for (row_entity, child_of) in &new_rows {
        // Which window's list this row belongs to: every open window pools its
        // own rows under its own viewport.
        let Some(ui) = windows
            .iter()
            .find(|ui| ui.members_viewport == child_of.parent())
        else {
            continue;
        };
        spawn_table_row(&mut commands, row_entity, ui.members_table, &MEMBERS_TABLE);
        commands
            .entity(row_entity)
            .insert(BoundMember(None))
            .observe(on_member_row_press);
    }
}

/// Bind each pooled member row to the [`MemberRow`] it now points at.
fn bind_member_rows(
    windows: Query<(Ref<GroupProfileState>, Ref<MembersView>, &GroupProfileUi)>,
    avatars: Res<AvatarState>,
    mut rows: Query<(
        Entity,
        Ref<VirtualRow>,
        &ChildOf,
        &TableRowCells,
        &mut BoundMember,
    )>,
    mut classes: Query<&mut ClassList, Without<Text>>,
    mut texts: Query<(&mut Text, &mut TextColor, Option<&mut ClassList>)>,
) {
    for (state, view, ui) in &windows {
        let refresh_all = view.is_changed() || state.is_changed() || avatars.is_changed();
        for (row_entity, row, child_of, cells, mut bound) in &mut rows {
            if child_of.parent() != ui.members_viewport {
                continue;
            }
            if !refresh_all && !row.is_changed() {
                continue;
            }
            let Some(index) = row.index else {
                continue;
            };
            let Some(member_row) = view.rows.get(index) else {
                continue;
            };
            bound.0 = Some(member_row.agent);
            let selected = state.focus == DetailsFocus::Member(member_row.agent);
            let name = avatars.label_text(member_row.agent);
            for (column, (value, accent)) in member_row_cells(member_row, name).iter().enumerate() {
                set_row_cell(&mut texts, cells, column, value, *accent);
            }
            if let Ok(mut classes) = classes.get_mut(row_entity) {
                set_state_class(&mut classes, SELECTED_CLASS, selected);
            }
        }
    }
}

/// Set the `column`-th cell of a pooled table row's value, accenting owners /
/// selection — resolves the cell entity from the row's [`TableRowCells`] and
/// writes it through the widget's [`set_table_cell`].
fn set_row_cell(
    texts: &mut Query<(&mut Text, &mut TextColor, Option<&mut ClassList>)>,
    cells: &TableRowCells,
    column: usize,
    value: &str,
    accent: bool,
) {
    if let Some(cell) = cells.cell(column) {
        set_table_cell(texts, cell, value, cell_color(accent));
    }
}

/// A table cell's colour: the accent for an owner / selection, else the label.
const fn cell_color(accent: bool) -> Color {
    if accent { ACCENT_COLOR } else { LABEL_COLOR }
}

/// A table's default sort as the `(token, ascending)` keys its order functions
/// take — what a table sorts by before any stored or clicked sort.
fn default_sort_keys(spec: &TableSpec) -> Vec<(&'static str, bool)> {
    spec.default_sort
        .iter()
        .filter_map(|key| {
            spec.columns
                .get(key.column)
                .map(|column| (column.token, key.ascending))
        })
        .collect()
}

/// Draw `cells` (as the `…_row_cells` projections give them) into specimen rows
/// of `table`, through the widget's shared specimen path, returning each row.
fn spawn_specimen_rows<const N: usize>(
    commands: &mut Commands,
    table: SpecimenTable,
    spec: &'static TableSpec,
    cells: Vec<[(String, bool); N]>,
) -> Vec<Entity> {
    let values: Vec<Vec<(String, Color)>> = cells
        .into_iter()
        .map(|row| {
            row.into_iter()
                .map(|(value, accent)| (value, cell_color(accent)))
                .collect()
        })
        .collect();
    spawn_specimen_table_rows(commands, table, spec, &values)
        .into_iter()
        .map(|(row, _cells)| row)
        .collect()
}

/// Select a member on press, showing its details.
fn on_member_row_press(
    press: On<PointerPress>,
    rows: Query<&BoundMember>,
    parents: Query<&ChildOf>,
    floaters: Query<(Entity, &Floater)>,
    mut windows: Query<(
        &mut GroupProfileState,
        &mut GroupProfileDirty,
        &GroupProfileUi,
    )>,
    mut focus: ResMut<InputFocus>,
) {
    if press.button != PointerButton::Primary {
        return;
    }
    let Some(window) = host_floater(press.entity, &parents, &floaters) else {
        return;
    };
    let Ok((mut state, mut dirty, ui)) = windows.get_mut(window) else {
        return;
    };
    focus.set(ui.members_viewport, FocusCause::Navigated);
    let Ok(bound) = rows.get(press.entity) else {
        return;
    };
    let Some(member) = bound.0 else {
        return;
    };
    state.focus = DetailsFocus::Member(member);
    dirty.details = true;
}

/// The notice index a pooled row currently presents, or `None` when parked.
#[derive(Component, Debug, Clone, Copy)]
struct BoundNotice(Option<usize>);

/// Build each newly-pooled notice row's cells once (widget-owned columns), and
/// attach the selection state and press observer.
fn populate_notice_rows(
    mut commands: Commands,
    windows: Query<&GroupProfileUi>,
    new_rows: Query<(Entity, &ChildOf), Added<VirtualRow>>,
) {
    for (row_entity, child_of) in &new_rows {
        // Which window's list this row belongs to: every open window pools its
        // own rows under its own viewport.
        let Some(ui) = windows
            .iter()
            .find(|ui| ui.notices_viewport == child_of.parent())
        else {
            continue;
        };
        spawn_table_row(&mut commands, row_entity, ui.notices_table, &NOTICES_TABLE);
        commands
            .entity(row_entity)
            .insert(BoundNotice(None))
            .observe(on_notice_row_press);
    }
}

/// Bind each pooled notice row to the [`NoticeRow`] it now points at.
fn bind_notice_rows(
    windows: Query<(Ref<GroupProfileState>, Ref<NoticesView>, &GroupProfileUi)>,
    mut rows: Query<(
        Entity,
        Ref<VirtualRow>,
        &ChildOf,
        &TableRowCells,
        &mut BoundNotice,
    )>,
    mut classes: Query<&mut ClassList, Without<Text>>,
    mut texts: Query<(&mut Text, &mut TextColor, Option<&mut ClassList>)>,
) {
    for (state, view, ui) in &windows {
        let refresh_all = view.is_changed() || state.is_changed();
        for (row_entity, row, child_of, cells, mut bound) in &mut rows {
            if child_of.parent() != ui.notices_viewport {
                continue;
            }
            if !refresh_all && !row.is_changed() {
                continue;
            }
            let Some(row_index) = row.index else {
                continue;
            };
            let Some(notice_row) = view.rows.get(row_index) else {
                continue;
            };
            bound.0 = Some(notice_row.index);
            for (column, (value, accent)) in notice_row_cells(notice_row).iter().enumerate() {
                set_row_cell(&mut texts, cells, column, value, *accent);
            }
            let selected = state.selected_notice == Some(notice_row.index);
            if let Ok(mut classes) = classes.get_mut(row_entity) {
                set_state_class(&mut classes, SELECTED_CLASS, selected);
            }
        }
    }
}

/// The hierarchy a group-profile press is resolved through, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the parent links walked from
/// the pressed control up to its floater, and the floaters themselves.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct GroupProfileHost<'w, 's> {
    /// Parent links, walked from the control to its window.
    parents: Query<'w, 's, &'static ChildOf>,
    /// The windows, so the walk knows when it has arrived.
    floaters: Query<'w, 's, (Entity, &'static Floater)>,
}

/// Select a notice on press: show it, and request its full body if not cached.
fn on_notice_row_press(
    press: On<PointerPress>,
    rows: Query<&BoundNotice>,
    host: GroupProfileHost,
    mut windows: Query<(
        &mut GroupProfileState,
        &mut GroupProfileDirty,
        &GroupProfileUi,
    )>,
    mut focus: ResMut<InputFocus>,
    mut requested: ResMut<RequestedGroupNotices>,
    mut sl_commands: MessageWriter<SlCommand>,
) {
    if press.button != PointerButton::Primary {
        return;
    }
    let Some(window) = host_floater(press.entity, &host.parents, &host.floaters) else {
        return;
    };
    let Ok((mut state, mut dirty, ui)) = windows.get_mut(window) else {
        return;
    };
    focus.set(ui.notices_viewport, FocusCause::Navigated);
    let Ok(bound) = rows.get(press.entity) else {
        return;
    };
    let Some(index) = bound.0 else {
        return;
    };
    state.selected_notice = Some(index);
    if let Some(notice) = state.notices.get(index) {
        let notice_id = notice.notice_id;
        if !state.notice_bodies.contains_key(&notice_id) {
            state.pending_notice = Some(notice_id);
            // Suppress the toast for a notice we're pulling up to read here.
            requested.mark_requested(notice_id);
            sl_commands.write(SlCommand(Command::RequestGroupNotice(notice_id)));
        }
    }
    dirty.notice_body = true;
}

// ---------------------------------------------------------------------------
// Actions.
// ---------------------------------------------------------------------------

/// A group-profile checkbox was toggled.
///
/// Its own observer, because the widget announces a **value** where a button
/// announces a press. The seven toggles that used to be arms of
/// [`on_group_profile_action`] live here; each still writes its own state and
/// leaves the rebuild to put the tick where the group lands.
fn on_group_profile_check(
    change: On<ValueChange<bool>>,
    actions: Query<&GroupProfileAction>,
    host: GroupProfileHost,
    mut windows: Query<(&mut GroupProfileState, &mut GroupProfileDirty)>,
    mut sl_commands: MessageWriter<SlCommand>,
) {
    let Ok(action) = actions.get(change.source) else {
        return;
    };
    let Some(window) = host_floater(change.source, &host.parents, &host.floaters) else {
        return;
    };
    let Ok((mut state, mut dirty)) = windows.get_mut(window) else {
        return;
    };
    let Some(target) = state.target else {
        return;
    };
    let state = &mut *state;
    let dirty = &mut *dirty;
    match action {
        GroupProfileAction::ToggleAcceptNotices => {
            state.accept_notices = !state.accept_notices;
            send_accept_notices(state, target, &mut sl_commands);
            dirty.general_values = true;
        }
        GroupProfileAction::ToggleListInProfile => {
            state.list_in_profile = !state.list_in_profile;
            send_accept_notices(state, target, &mut sl_commands);
            dirty.general_values = true;
        }
        GroupProfileAction::ToggleOpenEnrollment => {
            state.general_draft.open_enrollment = !state.general_draft.open_enrollment;
            dirty.general_values = true;
        }
        GroupProfileAction::ToggleMature => {
            state.general_draft.mature = !state.general_draft.mature;
            dirty.general_values = true;
        }
        GroupProfileAction::ToggleShowInList => {
            state.general_draft.show_in_list = !state.general_draft.show_in_list;
            dirty.general_values = true;
        }
        GroupProfileAction::ToggleMemberRole(role_id) => {
            let role_id = *role_id;
            let DetailsFocus::Member(member) = state.focus else {
                return;
            };
            let currently = state.member_roles(member).contains(&role_id);
            let change = if currently {
                GroupRoleChange::Remove
            } else {
                GroupRoleChange::Add
            };
            sl_commands.write(SlCommand(Command::ChangeGroupRoleMembers {
                group_id: target,
                changes: vec![GroupRoleMemberChange {
                    role_id,
                    member_id: member,
                    change,
                }],
            }));
            // Reflect locally, then re-request to confirm.
            if currently {
                state
                    .role_members
                    .retain(|pair| !(pair.role_id == role_id && pair.member_id == member));
            } else {
                state.role_members.push(GroupRoleMember {
                    role_id,
                    member_id: member,
                });
            }
            sl_commands.write(SlCommand(Command::RequestGroupRoleMembers(target)));
            dirty.details = true;
        }
        GroupProfileAction::ToggleRolePower(bit) => {
            state.role_power_draft ^= *bit;
            dirty.details = true;
        }
        _not_a_checkbox => {}
    }
}

/// Dispatch a clicked group-profile button to the behaviour behind it.
#[expect(
    clippy::too_many_lines,
    reason = "one dispatch over every group-profile button kind, each arm a few lines"
)]
fn on_group_profile_action(
    press: On<PointerPress>,
    actions: Query<&GroupProfileAction>,
    host: GroupProfileHost,
    mut windows: Query<(
        &mut GroupProfileState,
        &mut GroupProfileDirty,
        &mut GroupProfileUi,
    )>,
    fields: Query<&EditableText>,
    mut clipboard: ResMut<bevy::clipboard::Clipboard>,
    mut sl_commands: MessageWriter<SlCommand>,
) {
    if press.button != PointerButton::Primary {
        return;
    }
    let Ok(action) = actions.get(press.entity) else {
        return;
    };
    // Which window this button belongs to — with two group profiles open, Save
    // means save *this* window's group, from *this* window's fields.
    let Some(window) = host_floater(press.entity, &host.parents, &host.floaters) else {
        return;
    };
    let Ok((mut state, mut dirty, mut ui)) = windows.get_mut(window) else {
        return;
    };
    let Some(target) = state.target else {
        return;
    };
    let read = |entity: Option<Entity>| {
        entity
            .and_then(|field| fields.get(field).ok())
            .map(|field| field.value().to_string())
    };
    match *action {
        GroupProfileAction::Join => {
            sl_commands.write(SlCommand(Command::JoinGroup(target)));
        }
        GroupProfileAction::CopySlurl => {
            crate::clipboard::copy_to_clipboard(
                &mut clipboard,
                &format!("secondlife:///app/group/{}/about", target.uuid()),
            );
        }
        GroupProfileAction::SaveGeneral => {
            let Some(profile) = state.profile.as_ref() else {
                return;
            };
            let fee = read(ui.fee_field)
                .and_then(|value| value.trim().parse::<u64>().ok())
                .unwrap_or(profile.membership_fee.0);
            let charter = read(ui.charter_field).unwrap_or_else(|| profile.charter.clone());
            sl_commands.write(SlCommand(Command::UpdateGroupInfo(UpdateGroupInfoParams {
                group_id: target,
                charter,
                show_in_list: state.general_draft.show_in_list,
                insignia_id: profile.insignia_id,
                membership_fee: LindenAmount(fee),
                open_enrollment: state.general_draft.open_enrollment,
                allow_publish: profile.allow_publish,
                mature_publish: state.general_draft.mature,
            })));
            sl_commands.write(SlCommand(Command::RequestGroupProfile(target)));
        }
        // The seven checkbox actions arrive as a `ValueChange` on the checkbox
        // itself (`on_group_profile_check`) rather than as a press on a button,
        // so there is nothing to do for them here.
        GroupProfileAction::ToggleAcceptNotices
        | GroupProfileAction::ToggleListInProfile
        | GroupProfileAction::ToggleOpenEnrollment
        | GroupProfileAction::ToggleMature
        | GroupProfileAction::ToggleShowInList
        | GroupProfileAction::ToggleMemberRole(_)
        | GroupProfileAction::ToggleRolePower(_) => {}
        GroupProfileAction::CycleTitle => {
            if state.titles.is_empty() {
                return;
            }
            state.title_index = next_cycle_index(state.title_index, state.titles.len());
            if let Some(title) = state.titles.get(state.title_index) {
                sl_commands.write(SlCommand(Command::UpdateGroupTitle {
                    group_id: target,
                    title_role_id: role_or_everyone(title.role_id),
                }));
            }
            dirty.general_values = true;
        }
        GroupProfileAction::RefreshMembers => {
            sl_commands.write(SlCommand(Command::FetchGroupMembers(target)));
            sl_commands.write(SlCommand(Command::RequestGroupMembers(target)));
        }
        GroupProfileAction::CloseDetails => {
            state.focus = DetailsFocus::None;
            dirty.details = true;
        }
        GroupProfileAction::EjectMember => {
            if let DetailsFocus::Member(member) = state.focus {
                sl_commands.write(SlCommand(Command::EjectGroupMembers {
                    group_id: target,
                    member_ids: vec![member],
                }));
                sl_commands.write(SlCommand(Command::FetchGroupMembers(target)));
            }
        }
        GroupProfileAction::NewRole => {
            sl_commands.write(SlCommand(Command::UpdateGroupRoles {
                group_id: target,
                roles: vec![GroupRoleEdit {
                    role_id: Some(GroupRoleKey::from(Uuid::new_v4())),
                    name: "New Role".to_owned(),
                    description: String::new(),
                    title: "New Member Title".to_owned(),
                    powers: group_powers::NONE,
                    update_type: GroupRoleUpdateType::Create,
                }],
            }));
            sl_commands.write(SlCommand(Command::RequestGroupRoles(target)));
        }
        GroupProfileAction::DeleteRole => {
            if let DetailsFocus::Role(Some(role_id)) = state.focus {
                sl_commands.write(SlCommand(Command::UpdateGroupRoles {
                    group_id: target,
                    roles: vec![GroupRoleEdit {
                        role_id: Some(role_id),
                        name: String::new(),
                        description: String::new(),
                        title: String::new(),
                        powers: group_powers::NONE,
                        update_type: GroupRoleUpdateType::Delete,
                    }],
                }));
                state.focus = DetailsFocus::None;
                sl_commands.write(SlCommand(Command::RequestGroupRoles(target)));
                dirty.details = true;
            }
        }
        GroupProfileAction::SaveRoleData => {
            let DetailsFocus::Role(Some(role_id)) = state.focus else {
                return;
            };
            let Some(role) = state
                .roles
                .iter()
                .find(|role| role.role_id == Some(role_id))
            else {
                return;
            };
            let name = read(ui.role_name_field).unwrap_or_else(|| role.name.clone());
            let title = read(ui.role_title_field).unwrap_or_else(|| role.title.clone());
            let description = read(ui.role_desc_field).unwrap_or_else(|| role.description.clone());
            sl_commands.write(SlCommand(Command::UpdateGroupRoles {
                group_id: target,
                roles: vec![GroupRoleEdit {
                    role_id: Some(role_id),
                    name,
                    description,
                    title,
                    powers: role.powers,
                    update_type: GroupRoleUpdateType::UpdateData,
                }],
            }));
            sl_commands.write(SlCommand(Command::RequestGroupRoles(target)));
        }
        GroupProfileAction::SaveRolePowers => {
            let DetailsFocus::Role(Some(role_id)) = state.focus else {
                return;
            };
            let Some(role) = state
                .roles
                .iter()
                .find(|role| role.role_id == Some(role_id))
            else {
                return;
            };
            sl_commands.write(SlCommand(Command::UpdateGroupRoles {
                group_id: target,
                roles: vec![GroupRoleEdit {
                    role_id: Some(role_id),
                    name: role.name.clone(),
                    description: role.description.clone(),
                    title: role.title.clone(),
                    powers: state.role_power_draft,
                    update_type: GroupRoleUpdateType::UpdatePowers,
                }],
            }));
            sl_commands.write(SlCommand(Command::RequestGroupRoles(target)));
        }
        GroupProfileAction::SendNotice => {
            let subject = read(ui.notice_subject_field).unwrap_or_default();
            let message = read(ui.notice_message_field).unwrap_or_default();
            if subject.trim().is_empty() {
                return;
            }
            sl_commands.write(SlCommand(Command::SendGroupNotice {
                group_id: target,
                subject,
                message,
                attachment: None,
            }));
            // Re-request the notice list so the new notice appears.
            sl_commands.write(SlCommand(Command::RequestGroupNotices(target)));
            // Rebuilt, so the sent notice leaves empty editors behind, as the
            // reference clears its own (`LLPanelGroupNotices::onClickSendMessage`).
            ui.compose_can_send = None;
            dirty.compose = true;
        }
    }
}

/// Send the current membership notice preferences (`SetGroupAcceptNotices` carries
/// both flags together).
fn send_accept_notices(
    state: &GroupProfileState,
    target: GroupKey,
    sl_commands: &mut MessageWriter<SlCommand>,
) {
    sl_commands.write(SlCommand(Command::SetGroupAcceptNotices {
        group_id: target,
        accept_notices: state.accept_notices,
        list_in_profile: state.list_in_profile,
    }));
}

// ---------------------------------------------------------------------------
// Small spawn helpers.
// ---------------------------------------------------------------------------

/// The group insignia: request the texture and show a placeholder until it
/// decodes.
fn spawn_insignia(
    commands: &mut Commands,
    parent: Entity,
    insignia_id: Option<TextureKey>,
    font_size: f32,
) {
    let node = commands
        .spawn((
            Node {
                width: Val::Px(INSIGNIA_EDGE),
                height: Val::Px(INSIGNIA_EDGE),
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.35)),
            ChildOf(parent),
        ))
        .id();
    let key = insignia_id.filter(|key| *key != TextureKey::from(Uuid::nil()));
    let Some(key) = key else {
        spawn_key_label(
            commands,
            node,
            "group-profile-no-insignia",
            DIM_LABEL_COLOR,
            font_size,
        );
        return;
    };
    spawn_key_label(
        commands,
        node,
        "group-profile-loading",
        DIM_LABEL_COLOR,
        font_size,
    );
    commands
        .entity(node)
        .insert(PendingUiTexture::over_placeholder(key));
}

/// A labelled row: the translated label leading, the caller's content after.
fn spawn_labeled_row(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    font_size: f32,
) -> Entity {
    ui_spawn::spawn_labeled_row(
        commands,
        parent,
        LabeledRowSpec::new(UiLabel::key(label_key))
            .label_color(DIM_LABEL_COLOR)
            .font_size(font_size)
            .wrap(),
    )
    .row
}

/// A translated section label on its own line.
fn spawn_section_label(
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
            TextColor(DIM_LABEL_COLOR),
            Pickable::IGNORE,
            ChildOf(parent),
        ))
        .id()
}

/// A plain value label.
fn spawn_value_label(
    commands: &mut Commands,
    parent: Entity,
    value: String,
    color: Color,
    font_size: f32,
) {
    commands.spawn((
        Text::new(value),
        UiFont::Sans.at(font_size),
        TextColor(color),
        Pickable::IGNORE,
        ChildOf(parent),
    ));
}

/// A translated label.
fn spawn_key_label(
    commands: &mut Commands,
    parent: Entity,
    key: &'static str,
    color: Color,
    font_size: f32,
) {
    ui_spawn::spawn_label(commands, parent, UiLabel::key(key), color, font_size);
}

/// A wrapped read-only text block (charter, descriptions, notice bodies).
fn spawn_text_block(commands: &mut Commands, parent: Entity, text: String, font_size: f32) {
    commands
        .spawn((
            Node {
                max_height: Val::Px(160.0),
                overflow: Overflow::clip(),
                ..column(Val::Px(2.0))
            },
            ChildOf(parent),
        ))
        .with_child((
            Text::new(text),
            UiFont::Sans.at(font_size),
            TextColor(LABEL_COLOR),
            Pickable::IGNORE,
        ));
}

/// A wrapping row for action buttons.
fn spawn_button_row(commands: &mut Commands, parent: Entity) -> Entity {
    commands
        .spawn((
            Node {
                flex_wrap: FlexWrap::Wrap,
                align_items: AlignItems::Center,
                ..row(Val::Px(6.0))
            },
            ChildOf(parent),
        ))
        .id()
}

/// A bordered translated button dispatching `action` via
/// [`on_group_profile_action`].
fn spawn_action_button(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    action: GroupProfileAction,
    tab_index: i32,
    font_size: f32,
) {
    let button = ui_spawn::spawn_button(
        commands,
        parent,
        ButtonSpec::bordered(
            UiLabel::key(label_key),
            format!("group-profile-button:{label_key}"),
        )
        .tab_index(tab_index)
        .colors(BUTTON_BACKGROUND, BUTTON_BORDER)
        .label_color(LABEL_COLOR)
        .font_size(font_size),
    )
    .button;
    commands
        .entity(button)
        .insert(action)
        .observe(on_group_profile_action);
}

/// A cycle button at row scale, returning the caption node the caller rewrites
/// as the value cycles.
fn spawn_cycle_button(
    commands: &mut Commands,
    parent: Entity,
    action: GroupProfileAction,
    tab_index: i32,
    font_size: f32,
) -> Entity {
    let spawned = ui_spawn::spawn_button(
        commands,
        parent,
        // Empty: the caption is a retained value node the sync pass writes.
        ButtonSpec::bordered(
            UiLabel::literal(String::new()),
            format!("group-profile-cycle:{action:?}"),
        )
        .tab_index(tab_index)
        .compact()
        .colors(BUTTON_BACKGROUND, BUTTON_BORDER)
        .label_color(LABEL_COLOR)
        .font_size(font_size),
    );
    commands
        .entity(spawned.button)
        .insert(action)
        .observe(on_group_profile_action);
    spawned.label
}

/// A flag row: a translated label in the leading column and a checkbox after
/// it (read-only — greyed and refusing the pointer — when `action` is `None`).
/// Returns the checkbox so its tick can be moved in place.
///
/// Caption-less on purpose: this floater's rows carry their label in a leading
/// column, so a second caption on the box would say everything twice.
fn spawn_flag_row(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    on: bool,
    action: Option<GroupProfileAction>,
    font_size: f32,
) -> Entity {
    let row_entity = spawn_labeled_row(commands, parent, label_key, font_size);
    spawn_toggle_checkbox(commands, row_entity, label_key, None, on, action, font_size)
}

/// A toggle row whose caption is a **runtime** string — a role's name in the
/// member panel's role list. Returns the checkbox.
fn spawn_toggle_row(
    commands: &mut Commands,
    parent: Entity,
    label: &str,
    on: bool,
    action: Option<GroupProfileAction>,
    font_size: f32,
) -> Entity {
    spawn_toggle_checkbox(
        commands,
        parent,
        "group-role-toggle",
        Some(Caption::Literal(label.to_owned())),
        on,
        action,
        font_size,
    )
}

/// A toggle row whose caption is a translated Fluent key (the abilities
/// checklist). Returns the checkbox.
fn spawn_toggle_key_row(
    commands: &mut Commands,
    parent: Entity,
    key: &'static str,
    on: bool,
    action: Option<GroupProfileAction>,
    font_size: f32,
) -> Entity {
    spawn_toggle_checkbox(
        commands,
        parent,
        key,
        Some(Caption::Key(key)),
        on,
        action,
        font_size,
    )
}

/// What a toggle's caption is, where it has one of its own.
enum Caption {
    /// A Fluent key, re-resolved on a locale change.
    Key(&'static str),
    /// Literal display text (a role's name).
    Literal(String),
}

/// The shared toggle: the checkbox widget, carrying `action` when interactive
/// and `InteractionDisabled` when read-only — which is what greys it, since a
/// read-only flag here is a fact about the group rather than a control.
fn spawn_toggle_checkbox(
    commands: &mut Commands,
    parent: Entity,
    element: &'static str,
    caption: Option<Caption>,
    on: bool,
    action: Option<GroupProfileAction>,
    font_size: f32,
) -> Entity {
    let (label, translate) = match caption {
        Some(Caption::Key(key)) => (key.to_owned(), true),
        Some(Caption::Literal(text)) => (text, false),
        None => (String::new(), false),
    };
    let checkbox = spawn_checkbox(
        commands,
        parent,
        &CheckboxSpec {
            element,
            label,
            tab_index: 0,
            font_size,
            translate_label: translate,
        },
    );
    let entity = checkbox.checkbox;
    if on {
        commands.entity(entity).insert(Checked);
    }
    match action {
        Some(action) => {
            commands
                .entity(entity)
                .insert(action)
                .observe(on_group_profile_check);
        }
        None => {
            commands.entity(entity).insert(InteractionDisabled);
        }
    }
    entity
}

/// Put a toggle's tick where the group says it belongs, in place (no respawn).
///
/// `Checked` is the whole of it: `.sk-checkbox:checked` draws the mark, so this
/// writes no glyph and no colour, and moves the marker only when it disagrees.
fn set_toggle_marker(
    commands: &mut Commands,
    ticked: &Query<Has<Checked>>,
    checkbox: Entity,
    on: bool,
) {
    let Ok(is_ticked) = ticked.get(checkbox) else {
        return;
    };
    if on && !is_ticked {
        commands.entity(checkbox).insert(Checked);
    } else if !on && is_ticked {
        commands.entity(checkbox).remove::<Checked>();
    }
}

/// Spawn an empty value label under `parent`, returning it so a value-update path
/// can set its text in place ([`set_value_node`]).
fn spawn_value_node(commands: &mut Commands, parent: Entity, font_size: f32) -> Entity {
    commands
        .spawn((
            Text::new(String::new()),
            UiFont::Sans.at(font_size),
            TextColor(LABEL_COLOR),
            Pickable::IGNORE,
            ChildOf(parent),
        ))
        .id()
}

/// Set a retained value node's text in place (only on change).
fn set_value_node(
    texts: &mut Query<(&mut Text, &mut TextColor)>,
    node: Option<Entity>,
    value: &str,
) {
    if let Some(node) = node
        && let Ok((mut text, _)) = texts.get_mut(node)
    {
        set_text(&mut text, value);
    }
}

// ---------------------------------------------------------------------------
// Pure helpers.
// ---------------------------------------------------------------------------

/// Whether the `powers` bitfield holds `power` (nonzero intersection).
const fn has_power(powers: u64, power: u64) -> bool {
    powers & power != 0
}

/// Split a group-notice IM `message` into `(subject, body)` on the first `|`, the
/// wire join the simulator sends. A message with no `|` is all subject, empty body.
fn split_notice(message: &str) -> (&str, &str) {
    match message.split_once('|') {
        Some((subject, body)) => (subject, body),
        None => (message, ""),
    }
}

/// The next index when cycling through `len` items (wrapping), avoiding the
/// arithmetic-overflow lint on the increment / modulo.
const fn next_cycle_index(current: usize, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    match current.checked_add(1) {
        Some(next) if next < len => next,
        _ => 0,
    }
}

/// The role id to wear a title from: an explicit role, or the nil "Everyone" role
/// (the wire wants a concrete [`GroupRoleKey`], and "Everyone" is `None`).
fn role_or_everyone(role_id: Option<GroupRoleKey>) -> GroupRoleKey {
    role_id.unwrap_or_else(|| GroupRoleKey::from(Uuid::nil()))
}

#[cfg(test)]
mod tests {
    use super::{
        GroupMember, GroupNotice, MemberRoster, has_power, member_sort_key, merge_notices,
        next_cycle_index, role_or_everyone, split_notice,
    };
    use crate::world_api::{AvatarState, NameAlias};
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{AgentKey, GroupNoticeKey, GroupRoleKey, LandArea, Uuid, group_powers};

    /// A boxed error so tests can use `?` rather than the disallowed
    /// `unwrap` / `expect`.
    type TestError = Box<dyn core::error::Error>;

    /// The powers a group profile window offers are the agent's membership
    /// powers, not the profile's `PowersMask`, which Second Life leaves empty
    /// even for the group's founder: a window whose profile states none offers
    /// to compose a notice once the membership grants it, re-laid out on the
    /// change, and stops offering when a new membership list takes it away.
    #[test]
    fn a_windows_powers_come_from_the_membership() -> Result<(), TestError> {
        use super::{GroupProfileDirty, GroupProfileState, sync_agent_powers};
        use crate::social::GroupsModel;
        use bevy::prelude::*;
        use sl_client_bevy::{GroupKey, GroupMembership, GroupProfile, LindenAmount, TextureKey};

        let group = GroupKey::from(Uuid::from_u128(0x6E0_7001));
        let membership = |powers: u64| GroupMembership {
            group_id: group,
            group_powers: powers,
            accept_notices: true,
            group_insignia_id: TextureKey::from(Uuid::nil()),
            contribution: LandArea::ZERO,
            group_name: "gs census sample".to_owned(),
        };
        let profile = GroupProfile {
            group_id: group,
            name: "gs census sample".to_owned(),
            charter: String::new(),
            show_in_list: true,
            member_title: String::new(),
            // What Second Life sends its founder.
            powers: group_powers::NONE,
            insignia_id: None,
            founder_id: AgentKey::from(Uuid::from_u128(0x6E0_7002)),
            membership_fee: LindenAmount(0),
            open_enrollment: false,
            money: 0,
            member_count: 2,
            role_count: 2,
            allow_publish: false,
            mature_publish: false,
            owner_role: GroupRoleKey::from(Uuid::from_u128(0x6E0_7003)),
        };
        let mut app = App::new();
        app.init_resource::<GroupsModel>()
            .add_systems(Update, sync_agent_powers);
        app.world_mut()
            .resource_mut::<GroupsModel>()
            .apply_memberships(&[membership(
                group_powers::NOTICES_SEND | group_powers::NOTICES_RECEIVE,
            )]);
        let window = app
            .world_mut()
            .spawn((
                GroupProfileState {
                    target: Some(group),
                    profile: Some(profile),
                    ..GroupProfileState::default()
                },
                GroupProfileDirty::default(),
            ))
            .id();
        app.update();

        let state = app
            .world()
            .get::<GroupProfileState>(window)
            .ok_or("the window has no state")?;
        assert!(
            state.has_power(group_powers::NOTICES_SEND),
            "the membership's send power is not offered"
        );
        let dirty = app
            .world()
            .get::<GroupProfileDirty>(window)
            .ok_or("the window has no dirty flags")?;
        assert!(dirty.compose, "the compose area was not re-laid out");

        app.world_mut()
            .get_mut::<GroupProfileDirty>(window)
            .ok_or("no flags")?
            .compose = false;
        app.world_mut()
            .resource_mut::<GroupsModel>()
            .apply_memberships(&[membership(group_powers::NOTICES_RECEIVE)]);
        app.update();
        let state = app
            .world()
            .get::<GroupProfileState>(window)
            .ok_or("the window has no state")?;
        assert!(
            !state.has_power(group_powers::NOTICES_SEND),
            "a send power the membership took away is still offered"
        );
        let dirty = app
            .world()
            .get::<GroupProfileDirty>(window)
            .ok_or("the window has no dirty flags")?;
        assert!(
            dirty.compose,
            "losing the power did not re-lay out the compose area"
        );
        Ok(())
    }

    /// A notice posted to a group whose window is open asks for that group's
    /// notice list again, so the window lists it; one posted to another group
    /// asks for nothing.
    #[test]
    fn a_notice_to_the_group_asks_for_its_list_again() -> Result<(), TestError> {
        use super::{GroupProfileDirty, GroupProfileState, ingest_group_profile_events};
        use bevy::prelude::*;
        use sl_client_bevy::{
            Command, GroupKey, GroupNoticeReceived, SlCommand, SlEvent, SlSessionEvent,
        };

        let shown = GroupKey::from(Uuid::from_u128(0x6E0_7101));
        let other = GroupKey::from(Uuid::from_u128(0x6E0_7102));
        let me = AgentKey::from(Uuid::from_u128(0x6E0_7103));
        let posted = |group: GroupKey, id: u128| {
            GroupNoticeReceived {
                group_id: group,
                sender_name: "Notice Poster".to_owned(),
                subject: "Meeting".to_owned(),
                body: "At noon.".to_owned(),
                timestamp: Some(1_790_000_000),
                attachment: None,
            }
            .instant_message(Uuid::from_u128(id), me)
        };
        let mut app = App::new();
        app.add_message::<SlEvent>()
            .add_message::<SlCommand>()
            .add_systems(Update, ingest_group_profile_events);
        app.world_mut().spawn((
            GroupProfileState {
                target: Some(shown),
                ..GroupProfileState::default()
            },
            GroupProfileDirty::default(),
        ));
        let asked = |app: &mut App| -> Vec<GroupKey> {
            app.world_mut()
                .resource_mut::<Messages<SlCommand>>()
                .drain()
                .filter_map(|command| match command.0 {
                    Command::RequestGroupNotices(group) => Some(group),
                    _other => None,
                })
                .collect()
        };

        app.world_mut()
            .write_message(SlEvent(SlSessionEvent::InstantMessageReceived(Box::new(
                posted(other, 1)?,
            ))));
        app.update();
        assert_eq!(asked(&mut app), Vec::<GroupKey>::new());

        app.world_mut()
            .write_message(SlEvent(SlSessionEvent::InstantMessageReceived(Box::new(
                posted(shown, 2)?,
            ))));
        app.update();
        assert_eq!(asked(&mut app), vec![shown]);
        Ok(())
    }

    /// A test notice header with the given id and subject.
    fn notice(id: u128, subject: &str) -> GroupNotice {
        GroupNotice {
            notice_id: GroupNoticeKey::from(Uuid::from_u128(id)),
            timestamp: 1_700_000_000,
            from_name: "Avatar Poster".to_owned(),
            subject: subject.to_owned(),
            has_attachment: false,
            asset_type: 0,
        }
    }

    /// A notice list that came over several replies is the union of them, in
    /// arrival order, each notice once: a second share adds to the first rather
    /// than replacing it, and a repeated reply changes nothing.
    #[test]
    fn notice_replies_accumulate_and_dedup() {
        let mut listed = Vec::new();
        assert!(merge_notices(
            &mut listed,
            &[notice(1, "a"), notice(2, "b")]
        ));
        assert!(merge_notices(&mut listed, &[notice(3, "c")]));
        assert!(!merge_notices(
            &mut listed,
            &[notice(1, "a"), notice(2, "b")]
        ));
        assert!(!merge_notices(&mut listed, &[]));
        let subjects: Vec<&str> = listed.iter().map(|n| n.subject.as_str()).collect();
        assert_eq!(subjects, ["a", "b", "c"]);
    }

    /// A test member with the given agent id.
    fn member(id: u128) -> GroupMember {
        GroupMember {
            agent_id: AgentKey::from(Uuid::from_u128(id)),
            contribution: LandArea::ZERO,
            online_status: "Online".to_owned(),
            agent_powers: 0,
            title: "Member".to_owned(),
            is_owner: false,
        }
    }

    /// The member roster sorts by the name it **draws** — the display name, and
    /// the user's own pseudonym over that — not by the grid's legacy name, so a
    /// row never sorts under a name nobody can see (`viewer-audit-display-name-
    /// accessor-sweep`).
    #[test]
    fn members_sort_under_the_name_the_row_shows() {
        let agent = AgentKey::from(Uuid::from_u128(0x9a));
        let mut avatars = AvatarState::default();
        avatars.seed_name_fields(
            agent,
            Some("Zoe".to_owned()),
            Some("Zebra".to_owned()),
            None,
        );
        assert_eq!(member_sort_key(agent, &avatars), "zoe zebra");

        assert!(
            avatars.merge_display_name_record(&sl_client_bevy::DisplayName {
                id: agent,
                username: "zoe.zebra".to_owned(),
                display_name: "Aria".to_owned(),
                legacy_first_name: "Zoe".to_owned(),
                legacy_last_name: "Zebra".to_owned(),
                ..sl_client_bevy::DisplayName::default()
            })
        );
        assert_eq!(member_sort_key(agent, &avatars), "aria");

        avatars.set_name_aliases(
            [(agent, NameAlias::Pseudonym("Bee".to_owned()))]
                .into_iter()
                .collect(),
        );
        assert_eq!(member_sort_key(agent, &avatars), "bee");
    }

    /// The roster accumulates across replies, deduplicating by agent id and keeping
    /// the largest reported total.
    #[test]
    fn roster_accumulates_and_dedups() {
        let mut roster = MemberRoster::default();
        roster.apply(3, &[member(1), member(2)]);
        assert_eq!(roster.loaded(), 2);
        assert_eq!(roster.total, 3);
        // A second (partial) reply adds a new one and ignores the duplicate.
        roster.apply(3, &[member(2), member(3)]);
        assert_eq!(roster.loaded(), 3);
        // A smaller reported total does not shrink the kept total.
        roster.apply(1, &[]);
        assert_eq!(roster.total, 3);
    }

    /// Power gating is a plain bitfield intersection.
    #[test]
    fn power_gating_is_bit_intersection() {
        let powers = group_powers::MEMBER_EJECT | group_powers::NOTICES_SEND;
        assert!(has_power(powers, group_powers::MEMBER_EJECT));
        assert!(has_power(powers, group_powers::NOTICES_SEND));
        assert!(!has_power(powers, group_powers::ROLE_DELETE));
        assert!(!has_power(group_powers::NONE, group_powers::MEMBER_EJECT));
    }

    /// A group notice's `subject|body` wire join splits on the first pipe.
    #[test]
    fn notice_splits_on_first_pipe() {
        assert_eq!(split_notice("Subject|Body text"), ("Subject", "Body text"));
        // A body containing pipes keeps them.
        assert_eq!(split_notice("S|a|b"), ("S", "a|b"));
        // No pipe → all subject, empty body.
        assert_eq!(split_notice("just a subject"), ("just a subject", ""));
    }

    /// The title cycle wraps and is a no-op on an empty list.
    #[test]
    fn title_cycle_wraps() {
        assert_eq!(next_cycle_index(0, 3), 1);
        assert_eq!(next_cycle_index(2, 3), 0);
        assert_eq!(next_cycle_index(0, 0), 0);
        assert_eq!(next_cycle_index(5, 3), 0);
    }

    /// The "Everyone" role (id `None`) maps to the nil role id for wearing a title.
    #[test]
    fn everyone_role_is_nil() {
        assert_eq!(role_or_everyone(None), GroupRoleKey::from(Uuid::nil()));
        let role = GroupRoleKey::from(Uuid::from_u128(7));
        assert_eq!(role_or_everyone(Some(role)), role);
    }

    /// **One window per group** (`viewer-keyed-floater-audit`): the open path
    /// itself, driven by the very message the Groups list's Info button writes.
    ///
    /// The pure helpers above cannot see this one: what the conversion changed
    /// is that there is a state *per window* rather than one for every group.
    mod instances {
        use super::super::{
            GROUP_PROFILE_FLOATER_ID, GroupProfileState, GroupProfileUi, group_profile_key,
            open_group_profile,
        };
        use crate::floater::{
            ActiveFloater, Floater, FloaterCommand, FloaterOp, FloaterPlugin, FloaterZTop,
        };
        use crate::intents::OpenGroupProfile;
        use crate::social::GroupsModel;
        use crate::ui::UiRoot;
        use bevy::prelude::*;
        use pretty_assertions::assert_eq;
        use sl_client_bevy::{GroupKey, SlCommand, Uuid};

        /// A boxed error so tests can use `?` rather than the disallowed
        /// `unwrap` / `expect`.
        type TestError = Box<dyn core::error::Error>;

        /// Two distinct groups to open profiles on.
        fn groups() -> (GroupKey, GroupKey) {
            (
                GroupKey::from(Uuid::from_u128(0x2222_3333_4444_5555_6666_7777_8888_9999)),
                GroupKey::from(Uuid::from_u128(0x9999_8888_7777_6666_5555_4444_3333_2222)),
            )
        }

        /// An app with the floater manager and the **open path** — this module's
        /// own `open_group_profile`, not the whole plugin.
        ///
        /// The window-facing systems beside it each need a slice of a live
        /// session (the avatar names, the texture pipeline, the translator, the
        /// virtual-list layout pass), and standing all of that up would test the
        /// harness rather than the conversion. The bug class this fixes is in
        /// the open: one state for every group.
        fn group_app() -> App {
            let mut app = App::new();
            app.add_message::<SlCommand>()
                .add_message::<OpenGroupProfile>()
                .init_resource::<GroupsModel>()
                // `bevy_ui`'s scale and the keyboard map, which the manager's
                // on-screen clamp and its `Ctrl+W` read; no `UiPlugin` here.
                .init_resource::<UiScale>()
                .init_resource::<ButtonInput<KeyCode>>()
                .add_plugins(FloaterPlugin)
                .add_systems(Update, open_group_profile);
            let root = app.world_mut().spawn(Node::default()).id();
            app.insert_resource(UiRoot(root));
            app.update();
            app
        }

        /// Open `group`'s profile the way every caller does — by writing the
        /// message — and settle a frame.
        fn open(app: &mut App, group: GroupKey) {
            app.world_mut().write_message(OpenGroupProfile { group });
            app.update();
        }

        /// Every live group-profile window, as (entity, subject) pairs.
        fn windows(app: &mut App) -> Vec<(Entity, Option<GroupKey>)> {
            app.world_mut()
                .query::<(Entity, &GroupProfileState)>()
                .iter(app.world())
                .map(|(entity, state)| (entity, state.target))
                .collect()
        }

        /// Two groups are two windows, each with its own subject and its own
        /// tables — and re-opening one raises that window instead of adding a
        /// third.
        #[test]
        fn two_groups_open_two_windows() -> Result<(), TestError> {
            let (first, second) = groups();
            let mut app = group_app();
            open(&mut app, first);
            open(&mut app, second);

            let open_windows = windows(&mut app);
            assert_eq!(
                open_windows.len(),
                2,
                "the second group reused the first window"
            );
            let subjects: Vec<Option<GroupKey>> =
                open_windows.iter().map(|(_entity, group)| *group).collect();
            assert!(subjects.contains(&Some(first)) && subjects.contains(&Some(second)));

            let world = app.world();
            for (window, _group) in &open_windows {
                let ui = world
                    .get::<GroupProfileUi>(*window)
                    .ok_or("a window has no UI handles of its own")?;
                // Each window's lists are its own entities, not a shared pair.
                assert!(ui.members_viewport != ui.notices_viewport);
                let floater = world.get::<Floater>(*window).ok_or("not a floater")?;
                assert_eq!(floater.id, GROUP_PROFILE_FLOATER_ID);
            }
            let members: Vec<Entity> = open_windows
                .iter()
                .filter_map(|(window, _group)| world.get::<GroupProfileUi>(*window))
                .map(|ui| ui.members_viewport)
                .collect();
            assert!(
                members.first() != members.get(1),
                "both windows share one members list"
            );
            let keys: Vec<Option<&crate::floater::FloaterKey>> = open_windows
                .iter()
                .map(|(window, _group)| world.get::<Floater>(*window).and_then(Floater::key))
                .collect();
            assert!(keys.contains(&Some(&group_profile_key(first))));
            assert!(keys.contains(&Some(&group_profile_key(second))));

            open(&mut app, first);
            assert_eq!(
                windows(&mut app).len(),
                2,
                "a reopen spawned a third window"
            );
            let raised = windows(&mut app)
                .into_iter()
                .find_map(|(window, group)| (group == Some(first)).then_some(window))
                .ok_or("the first group's window is gone")?;
            assert_eq!(
                app.world().resource::<ActiveFloater>().front(),
                Some(raised)
            );
            Ok(())
        }

        /// Closing one group profile ends **that** window — its state, its
        /// tables and its unsaved drafts go with it — and leaves the other
        /// group's window open.
        #[test]
        fn closing_one_group_leaves_the_other() -> Result<(), TestError> {
            let (first, second) = groups();
            let mut app = group_app();
            open(&mut app, first);
            open(&mut app, second);
            let target = windows(&mut app)
                .into_iter()
                .find_map(|(window, group)| (group == Some(first)).then_some(window))
                .ok_or("the first group has no window")?;

            app.world_mut()
                .resource_mut::<Messages<FloaterCommand>>()
                .write(FloaterCommand {
                    floater: target,
                    op: FloaterOp::Close,
                });
            app.update();

            let left = windows(&mut app);
            assert_eq!(left.len(), 1, "closing one profile left the wrong count");
            assert_eq!(
                left.first().and_then(|(_window, group)| *group),
                Some(second)
            );

            open(&mut app, first);
            assert_eq!(
                windows(&mut app).len(),
                2,
                "the closed group did not reopen"
            );
            Ok(())
        }

        /// The windows above are the manager's real ones — the fixture adds
        /// [`FloaterPlugin`], so a keyed open, a raise and a close are the
        /// shipped code paths rather than a stand-in.
        #[test]
        fn the_manager_is_wired() {
            let app = group_app();
            assert!(app.world().contains_resource::<FloaterZTop>());
        }
    }

    /// The gallery specimen is the live content, its General tab filled by the
    /// values path the live window's update uses and its tables by the cell
    /// lists the live binds draw.
    mod specimen {
        use super::super::spawn_group_profile_specimen;
        use crate::ui_element::ElementCx;
        use bevy::prelude::*;

        /// The founder's name, the counts and the fee reach their value nodes —
        /// through `general_value_texts`, the list the live update writes — and
        /// the sample members, roles and notices reach their table rows.
        #[test]
        fn the_specimen_is_filled() {
            let mut world = World::new();
            let parent = world.spawn(Node::default()).id();
            spawn_group_profile_specimen(&mut world.commands(), parent, ElementCx::new());
            world.flush();
            let texts: Vec<String> = world
                .query::<&Text>()
                .iter(&world)
                .map(|text| text.0.clone())
                .collect();
            for value in [
                // The General tab's value nodes.
                "Sample Resident",
                "128 / 4",
                "L$ 10",
                "Owner",
                // The three tables' rows and the members count line.
                "Example Neighbour",
                "3 of 128 loaded",
                "Builders",
                "Sandbox cleanup this week",
            ] {
                assert!(
                    texts.iter().any(|text| text == value),
                    "no node shows {value:?}"
                );
            }
        }
    }
}
