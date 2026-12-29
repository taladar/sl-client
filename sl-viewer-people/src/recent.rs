//! The **Recent** sub-tab of the [People pane](crate::people)
//! (`viewer-recent-people`): every resident the agent has just had something
//! to do with, and how long ago, kept in [`RecentPeople`].
//!
//! # What files a resident
//!
//! One system, `record_recent_interactions`, watches the wire for the
//! interactions the reference's `LLRecentPeople::add` callers file, so no
//! feature has to remember to: the guards (the own agent, a muted sender, the
//! RLV name restriction) live in one place, and a surface added later that
//! sends a teleport offer files its target without knowing this list exists.
//!
//! | Reference site | Here |
//! | --- | --- |
//! | `llavataractions.cpp` (the Add Friend dialog) | a [`RequestFriendship`] |
//! | `llviewermessage.cpp` (accepting friendship) | a `Command::AcceptFriendship` |
//! | `LLOfferInfo::sendReceiveResponse` | a `Command::AcceptInventoryOffer` / `DeclineInventoryOffer` of a resident's offer |
//! | `llviewermessage.cpp` (a teleport offer sent) | a `Command::OfferTeleport` |
//! | `llgiveinventory.cpp` | a `Command::GiveInventory` / `GiveInventoryFolder` |
//! | `LLIMModel::sendMessage` | a `Command::InstantMessage`, a `Command::StartConference` |
//! | `LLIMModel::processAddingMessage` | an IM, or an ad-hoc conference line, from a resident |
//! | `llfloaterimnearbychathandler.cpp` | a resident's nearby-chat line |
//!
//! The voice triggers (an incoming call, a voice channel's other party) wait
//! for voice. Group chat files nobody, as in the reference.
//!
//! # RLV
//!
//! The reference files a nearby speaker and a teleport offer's target only
//! where `@shownames` does not hide them, and a give or an answered offer
//! where it does not hide them **or** they are not nearby (someone far away
//! cannot be picked out in the room). The reference also lets an open IM or
//! profile with them through; this viewer does not, as
//! [`RlvDisplayFilter::sender_name`] does not.
//!
//! # The tab
//!
//! A filter box over a sortable, multi-select table — the resident and how
//! long ago (`llavatarlist.cpp`'s last-interaction column, in the reference's
//! `[COUNT]s` / `m` / `h` / `d` / `w` / `mon` / `y` steps) — with an action
//! column and a right-click menu of the per-resident actions the other People
//! lists route. Sorting by the age column (the default) is the reference's
//! *Sort by Most Recent*, by the name column its *Sort by Name*. A
//! double-click opens an IM, as `LLPanelPeople::onAvatarListDoubleClicked`.
//!
//! Reference (Firestorm, read-only): `llrecentpeople.{h,cpp}`,
//! `llpanelpeople.cpp`, `panel_people.xml` (`recent_panel`),
//! `menu_people_recent_view.xml`, `llavatarlist.cpp`, `llavatarlistitem.cpp`.

use core::time::Duration;

use bevy::input_focus::tab_navigation::TabIndex;
use bevy::input_focus::{FocusCause, InputFocus};
use bevy::prelude::*;
use bevy::text::EditableText;
use sl_client_bevy::{
    AgentKey, ChatSource, Command, FriendKey, ImDialog, MuteType, SlCommand, SlEvent,
    SlSessionEvent,
};

use crate::intents::{ModerationAction, RequestModeration};
use crate::intents::{OpenAvatarProfile, RequestBlock, RequestFriendship, StartConference};
use crate::menu::{MenuCommand, MenuDef, MenuItemDef, OpenContextMenu};
use crate::people::PeopleUi;
use crate::settings::ViewerSettings;
use crate::skin::{
    ACTION_BUTTON_CLASS, DisabledButtons, TEXT_CLASS, set_action_button_enabled, text_role,
};
use crate::skin_palette::SkinPalette;
use crate::social::{FriendsModel, MuteModel, RecentPeople};
use crate::ui::{UiScaffoldSystems, column, row};
use crate::ui_element::UiAction;
use crate::ui_font::UiFont;
use crate::ui_search::{SearchFieldSpec, spawn_search_field};
use crate::ui_spawn::{self, ButtonSpec, UiLabel};
use crate::ui_table::{
    TableAlign, TableColumn, TableColumnKind, TableColumnWidth, TableRowCells, TableSelectionMode,
    TableSortDefault, TableSpec, TableState, order_by_sort_keys, register_table_settings,
    set_table_cell, spawn_table, spawn_table_row,
};
use crate::virtual_list::{VirtualList, VirtualRow, layout_virtual_lists};
use crate::world_api::AvatarState;
use crate::world_api::rlv_display::RlvDisplayFilter;
use sl_viewer_map::moderation::{AvatarModeration, action_named, menu_command};
use sl_viewer_ui_core::double_click::DoubleClickWindow;

/// The `element` the Recent list's menu actions are attributed to.
const RECENT_ELEMENT: &str = "recent";

/// The persisted-settings section the Recent table's state lives under.
const RECENT_SECTION: &[&str] = &["recent"];

/// Header / cell font size, logical px.
const FONT_SIZE: f32 = 13.0;

/// Table row height, logical px.
const ROW_HEIGHT: f32 = 20.0;

/// The default cell / label colour.
const LABEL_COLOR: Color = SkinPalette::FALLBACK.text_primary;

/// The dimmed header / secondary colour.
const DIM_LABEL_COLOR: Color = SkinPalette::FALLBACK.text_muted;

/// An action button's background.
const ACTION_BACKGROUND: Color = Color::srgb(0.24, 0.29, 0.38);

/// The trailing action column's width, logical px.
const ACTION_COL_WIDTH: f32 = 128.0;

/// How often the age column is redrawn while the list is up — the reference's
/// `LLAvatarList` refreshes its last-interaction times once a second.
const AGE_REFRESH: Duration = Duration::from_secs(1);

/// Column index of the resident's name.
const COL_NAME: usize = 0;

/// Column index of how long ago the interaction was.
const COL_AGE: usize = 1;

/// The Recent table: a flexible name beside a fixed age, sorted by age
/// ascending — the most recent first — by default (the reference's
/// `E_SORT_BY_MOST_RECENT`).
static RECENT_TABLE: TableSpec = TableSpec {
    element: "recent",
    selection: TableSelectionMode::Multi,
    columns: &[
        TableColumn {
            header_key: "recent-col-name",
            token: "name",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Flex(1.0),
            align: TableAlign::Start,
            sortable: true,
        },
        TableColumn {
            header_key: "recent-col-age",
            token: "age",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Fixed { default: 64.0 },
            align: TableAlign::End,
            sortable: true,
        },
    ],
    default_sort: &[TableSortDefault {
        column: COL_AGE,
        ascending: true,
    }],
    builtin_sort: true,
    row_height: ROW_HEIGHT,
    font_size: FONT_SIZE,
    header_color: DIM_LABEL_COLOR,
    cell_color: LABEL_COLOR,
    column_gap: 4.0,
    row_padding: 4.0,
    sort_setting: Some("RecentSortOrder"),
    widths_setting: Some("RecentColumnWidths"),
};

// --- Recording --------------------------------------------------------------

/// How the RLV name restriction weighs on filing one interaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RlvFiling {
    /// Filed whatever `@shownames` says (an IM, a friendship).
    Always,
    /// Filed only while `@shownames` does not hide the resident (a nearby
    /// speaker, a teleport offer's target).
    NameShown,
    /// Filed while `@shownames` does not hide them or they are not nearby (a
    /// give, an answered inventory offer).
    NameShownOrFar,
}

/// The residents one received event is an interaction with, and how RLV
/// weighs on filing them. Empty for everything that is not one.
fn event_interactions(event: &SlSessionEvent) -> Vec<(AgentKey, RlvFiling, Option<&str>)> {
    match event {
        SlSessionEvent::ChatReceived(chat) => match chat.source {
            ChatSource::Agent(agent) => {
                vec![(agent, RlvFiling::NameShown, Some(chat.from_name.as_str()))]
            }
            _other => Vec::new(),
        },
        SlSessionEvent::InstantMessageReceived(im)
            if im.dialog == ImDialog::Message && !im.from_group =>
        {
            vec![(
                im.from_agent_id,
                RlvFiling::Always,
                Some(im.from_agent_name.as_str()),
            )]
        }
        SlSessionEvent::ConferenceSessionMessage {
            from_agent_id,
            from_name,
            ..
        } => vec![(*from_agent_id, RlvFiling::Always, Some(from_name.as_str()))],
        _other => Vec::new(),
    }
}

/// The residents one sent command is an interaction with, and how RLV weighs
/// on filing them. Empty for everything that is not one.
fn command_interactions(command: &Command) -> Vec<(AgentKey, RlvFiling)> {
    match command {
        Command::InstantMessage { to_agent_id, .. } => vec![(*to_agent_id, RlvFiling::Always)],
        Command::StartConference { invitees, .. } => invitees
            .iter()
            .map(|agent| (*agent, RlvFiling::Always))
            .collect(),
        Command::AcceptFriendship { friend_id, .. } => {
            vec![(AgentKey::from(*friend_id), RlvFiling::Always)]
        }
        Command::OfferTeleport { targets, .. } => targets
            .iter()
            .map(|agent| (*agent, RlvFiling::NameShown))
            .collect(),
        Command::GiveInventory { to_agent_id, .. }
        | Command::GiveInventoryFolder { to_agent_id, .. } => {
            vec![(*to_agent_id, RlvFiling::NameShownOrFar)]
        }
        Command::AcceptInventoryOffer { offer, .. }
        | Command::DeclineInventoryOffer { offer, .. }
            if !offer.from_task =>
        {
            vec![(offer.from_agent_id, RlvFiling::NameShownOrFar)]
        }
        _other => Vec::new(),
    }
}

/// Whether RLV lets an interaction with `agent` be filed under `filing`.
const fn rlv_admits(filing: RlvFiling, name_shown: bool, nearby: bool) -> bool {
    match filing {
        RlvFiling::Always => true,
        RlvFiling::NameShown => name_shown,
        RlvFiling::NameShownOrFar => name_shown || !nearby,
    }
}

/// What the recorder files into and asks, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct RecentRecorder<'w, 's> {
    /// The list.
    recent: ResMut<'w, RecentPeople>,
    /// The clock an interaction is stamped with.
    time: Res<'w, Time<Real>>,
    /// The name cache: who is nearby, and the names the rows will need.
    avatars: ResMut<'w, AvatarState>,
    /// Whose text the user has blocked — their lines never reach a
    /// conversation, so they are not an interaction either.
    mutes: Res<'w, MuteModel>,
    /// The RLV name restriction, and the own id.
    rlv: RlvDisplayFilter<'w, 's>,
}

impl RecentRecorder<'_, '_> {
    /// File one interaction with `agent`, if the guards let it through.
    fn file(&mut self, agent: AgentKey, filing: RlvFiling) {
        let admitted = rlv_admits(
            filing,
            self.rlv.can_show_name(agent.uuid()),
            self.avatars.is_nearby(agent),
        );
        if !admitted {
            return;
        }
        let own = AgentKey::from(self.rlv.own());
        if self.recent.note(agent, own, self.time.elapsed()) {
            self.avatars.request_name(agent);
        }
    }
}

/// File every resident this frame's wire traffic shows the agent dealing
/// with — see the module documentation for which traffic that is.
fn record_recent_interactions(
    mut events: MessageReader<SlEvent>,
    mut commands: MessageReader<SlCommand>,
    mut friendships: MessageReader<RequestFriendship>,
    mut recorder: RecentRecorder,
) {
    for event in events.read() {
        for (agent, filing, name) in event_interactions(&event.0) {
            if recorder
                .mutes
                .text_muted(agent.uuid(), name.unwrap_or_default())
            {
                continue;
            }
            if let Some(name) = name {
                recorder.avatars.note_legacy_name(agent, name);
            }
            recorder.file(agent, filing);
        }
    }
    for SlCommand(command) in commands.read() {
        for (agent, filing) in command_interactions(command) {
            recorder.file(agent, filing);
        }
    }
    for request in friendships.read() {
        for agent in &request.targets {
            recorder.file(*agent, RlvFiling::Always);
        }
    }
}

// --- View -------------------------------------------------------------------

/// One row of the Recent list.
#[derive(Debug, Clone, PartialEq)]
struct RecentRow {
    /// The resident.
    agent: AgentKey,
    /// The name the row shows (an anonym under `@shownames`).
    label: String,
    /// When the agent last dealt with them.
    at: Duration,
}

/// The Fluent key and count of the age column for an interaction `ago` ago —
/// the reference's `LLAvatarListItem::formatSeconds`: the largest whole unit,
/// counted down.
fn age_unit(ago: Duration) -> (&'static str, u64) {
    /// One day, in seconds.
    const DAY: u64 = 86_400;
    let secs = ago.as_secs();
    [
        ("recent-age-years", DAY * 365),
        ("recent-age-months", DAY * 30),
        ("recent-age-weeks", DAY * 7),
        ("recent-age-days", DAY),
        ("recent-age-hours", 3_600),
        ("recent-age-minutes", 60),
    ]
    .into_iter()
    .find(|(_key, unit)| secs >= *unit)
    .map_or(("recent-age-seconds", secs), |(key, unit)| {
        (key, secs.checked_div(unit).unwrap_or_default())
    })
}

/// The age column's text for an interaction `ago` ago ([`age_unit`]).
fn age_text(ago: Duration, translator: &crate::i18n::Translator) -> String {
    let (key, count) = age_unit(ago);
    translator.format(
        key,
        &crate::i18n::TransArgs::new().int("count", i64::try_from(count).unwrap_or(i64::MAX)),
    )
}

/// Whether `row` survives the name filter (a case-insensitive substring of
/// the name it shows, like the reference's `LLAvatarList` name filter).
fn matches_filter(row: &RecentRow, filter: &str) -> bool {
    let filter = filter.trim();
    filter.is_empty() || row.label.to_lowercase().contains(&filter.to_lowercase())
}

/// Order `rows` by the table's sort keys, falling back to the most recent
/// first so the order is total.
fn sort_rows(rows: &mut [RecentRow], keys: &[(&str, bool)]) {
    /// Newest first, then by id.
    fn newest(left: &RecentRow, right: &RecentRow) -> core::cmp::Ordering {
        right.at.cmp(&left.at).then(left.agent.cmp(&right.agent))
    }
    order_by_sort_keys(
        rows,
        keys,
        |token, left, right| match *token {
            // The column shows the age, so ascending is the most recent first.
            "age" => newest(left, right),
            _name => left.label.to_lowercase().cmp(&right.label.to_lowercase()),
        },
        newest,
    );
}

/// The Recent list's live view state.
#[derive(Resource, Debug, Default)]
struct RecentView {
    /// The live name filter.
    filter: String,
    /// The display rows, in table order.
    rows: Vec<RecentRow>,
    /// The list revision the rows were built at.
    built_revision: u64,
    /// The name-cache revision the labels were resolved at.
    built_names: u64,
    /// The table sort revision the rows were ordered at.
    built_sort_revision: u64,
    /// The filter the rows were filtered by.
    built_filter: String,
}

impl RecentView {
    /// The display index of `agent`'s row, or `None` when it is not shown.
    fn index_of(&self, agent: AgentKey) -> Option<usize> {
        self.rows.iter().position(|row| row.agent == agent)
    }
}

/// The selected residents, kept by agent so the selection survives the list
/// re-sorting and re-filtering under the user (the Friends list's idiom).
#[derive(Resource, Debug, Default)]
struct RecentSelection {
    /// The selected residents, in the table order they were read at.
    agents: Vec<AgentKey>,
    /// The range anchor.
    anchor: Option<AgentKey>,
    /// The table selection revision the agents were last read at.
    read_revision: u64,
}

impl RecentSelection {
    /// Re-key the selection onto a freshly built row order, returning the
    /// `(indices, anchor index)` to hand back to the table widget. A resident
    /// whose row went away drops out.
    fn reproject(&mut self, view: &RecentView) -> (Vec<usize>, Option<usize>) {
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

/// The residents the open context menu acts on, snapshotted at the
/// right-click.
#[derive(Resource, Debug, Default)]
struct RecentMenuTarget(Vec<AgentKey>);

/// The last primary click on a row, for the double-click test.
#[derive(Resource, Debug, Default)]
struct RecentClickTracker {
    /// The resident the last press landed on.
    agent: Option<AgentKey>,
    /// When it landed, seconds since startup.
    time: f32,
}

/// The Recent list's retained entities (inserted by the deferred build).
#[derive(Resource, Debug)]
pub(crate) struct RecentUi {
    /// The table root (carries [`TableState`]).
    table: Entity,
    /// The virtualized viewport (carries [`VirtualList`]).
    viewport: Entity,
    /// The filter box's [`EditableText`] entity.
    filter_field: Entity,
    /// The count line, or the empty-list note.
    count_text: Entity,
    /// The action column's buttons.
    buttons: Vec<(RecentAction, Entity)>,
}

/// The resident of a pooled row, or `None` while it is parked.
#[derive(Component, Debug, Clone, Copy, Default)]
struct BoundRecent(Option<AgentKey>);

// --- Actions ----------------------------------------------------------------

/// What the Recent list can do with its selection — the action column and the
/// context menu share it.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum RecentAction {
    /// Open the profile of the one selected resident.
    Profile,
    /// An IM with one, a conference with several.
    Im,
    /// One teleport offer naming everyone selected.
    OfferTeleport,
    /// Offer friendship to the selected non-friends.
    AddFriend,
    /// End the friendship with the selected friends.
    RemoveFriend,
    /// Block the selected residents not blocked yet.
    Block,
}

/// The action column's buttons, in order.
const RECENT_ACTIONS: [RecentAction; 6] = [
    RecentAction::Profile,
    RecentAction::Im,
    RecentAction::OfferTeleport,
    RecentAction::AddFriend,
    RecentAction::RemoveFriend,
    RecentAction::Block,
];

impl RecentAction {
    /// The Fluent key of this action's button and menu entry.
    const fn label_key(self) -> &'static str {
        match self {
            Self::Profile => "recent-action-profile",
            Self::Im => "recent-action-im",
            Self::OfferTeleport => "recent-action-teleport",
            Self::AddFriend => "recent-action-add-friend",
            Self::RemoveFriend => "recent-action-remove-friend",
            Self::Block => "recent-action-block",
        }
    }

    /// The menu action token naming this action.
    const fn token(self) -> &'static str {
        match self {
            Self::Profile => "profile",
            Self::Im => "im",
            Self::OfferTeleport => "offer-teleport",
            Self::AddFriend => "add-friend",
            Self::RemoveFriend => "remove-friend",
            Self::Block => "block",
        }
    }

    /// The action a menu token names.
    fn of_token(token: &str) -> Option<Self> {
        RECENT_ACTIONS
            .into_iter()
            .find(|action| action.token() == token)
    }

    /// The menu condition under which this action is offered.
    const fn condition(self) -> &'static str {
        match self {
            Self::Profile => COND_ONE,
            Self::Im | Self::OfferTeleport => COND_ANY,
            Self::AddFriend => COND_NOT_FRIEND,
            Self::RemoveFriend => COND_FRIEND,
            Self::Block => COND_NOT_MUTED,
        }
    }
}

/// Condition: exactly one resident is selected.
const COND_ONE: &str = "recent-one";

/// Condition: at least one resident is selected.
const COND_ANY: &str = "recent-any";

/// Condition: someone selected is not a friend.
const COND_NOT_FRIEND: &str = "recent-not-friend";

/// Condition: someone selected is a friend.
const COND_FRIEND: &str = "recent-friend";

/// Condition: someone selected is not blocked.
const COND_NOT_MUTED: &str = "recent-not-muted";

/// The Recent row context menu — the reference's `gPeopleContextMenu`, as far
/// as this list's actions go.
static RECENT_MENU: MenuDef = MenuDef {
    label_key: "menu-recent-recent",
    items: &[
        MenuItemDef::Command(
            MenuCommand::new("recent-action-profile", "profile").enabled_when(COND_ONE),
        ),
        MenuItemDef::Command(MenuCommand::new("recent-action-im", "im")),
        MenuItemDef::Command(MenuCommand::new("recent-action-teleport", "offer-teleport")),
        MenuItemDef::Separator,
        MenuItemDef::Command(
            MenuCommand::new("recent-action-add-friend", "add-friend")
                .visible_when(COND_NOT_FRIEND),
        ),
        MenuItemDef::Command(
            MenuCommand::new("recent-action-remove-friend", "remove-friend")
                .visible_when(COND_FRIEND),
        ),
        MenuItemDef::Command(
            MenuCommand::new("recent-action-block", "block").visible_when(COND_NOT_MUTED),
        ),
        MenuItemDef::Command(menu_command(ModerationAction::Freeze)),
        MenuItemDef::Command(menu_command(ModerationAction::Eject)),
    ],
};

/// What the actions read, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct RecentFacts<'w, 's> {
    /// Who is a friend.
    friends: Option<Res<'w, FriendsModel>>,
    /// Who is blocked.
    mutes: Res<'w, MuteModel>,
    /// The name cache, for the names a block carries.
    avatars: Res<'w, AvatarState>,
    /// The RLV name restriction: a resident the user cannot name is one they
    /// cannot act on from here, as on the radar.
    rlv: RlvDisplayFilter<'w, 's>,
    /// Whom the agent may moderate, for the menu's Freeze and Eject.
    moderation: AvatarModeration<'w, 's>,
}

impl RecentFacts<'_, '_> {
    /// Whether `agent` is a friend.
    fn is_friend(&self, agent: AgentKey) -> bool {
        self.friends
            .as_deref()
            .is_some_and(|friends| friends.is_friend(agent))
    }

    /// The residents of `agents` the user may act on.
    fn actionable(&self, agents: &[AgentKey]) -> Vec<AgentKey> {
        agents
            .iter()
            .copied()
            .filter(|agent| self.rlv.can_show_name(agent.uuid()))
            .collect()
    }

    /// The conditions that hold for `agents` — the **any** of them, as the
    /// radar's menu reads a mixed selection.
    fn conditions(&self, agents: &[AgentKey]) -> Vec<&'static str> {
        let mut conditions = Vec::new();
        if agents.len() == 1 {
            conditions.push(COND_ONE);
        }
        if !agents.is_empty() {
            conditions.push(COND_ANY);
        }
        if agents.iter().any(|agent| !self.is_friend(*agent)) {
            conditions.push(COND_NOT_FRIEND);
        }
        if agents.iter().any(|agent| self.is_friend(*agent)) {
            conditions.push(COND_FRIEND);
        }
        if agents
            .iter()
            .any(|agent| !self.mutes.is_muted(agent.uuid()))
        {
            conditions.push(COND_NOT_MUTED);
        }
        conditions
    }
}

/// Where the actions go, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct RecentOut<'w> {
    /// Profiles.
    profiles: MessageWriter<'w, OpenAvatarProfile>,
    /// IMs and conferences.
    conferences: MessageWriter<'w, StartConference>,
    /// The prompted friendship offer.
    friendships: MessageWriter<'w, RequestFriendship>,
    /// The guarded block.
    blocks: MessageWriter<'w, RequestBlock>,
    /// Teleport offers and ended friendships.
    sl: MessageWriter<'w, SlCommand>,
}

/// Carry out `action` on `agents` (already narrowed to the actionable ones).
fn apply_recent_action(
    action: RecentAction,
    agents: &[AgentKey],
    facts: &RecentFacts,
    out: &mut RecentOut,
) {
    if !facts.conditions(agents).contains(&action.condition()) {
        return;
    }
    match action {
        RecentAction::Profile => {
            if let Some(agent) = agents.first() {
                out.profiles.write(OpenAvatarProfile { agent: *agent });
            }
        }
        RecentAction::Im => {
            out.conferences
                .write(StartConference::with(agents.to_vec()));
        }
        RecentAction::OfferTeleport => {
            out.sl.write(SlCommand(Command::OfferTeleport {
                targets: agents.to_vec(),
                message: String::new(),
            }));
        }
        RecentAction::AddFriend => {
            out.friendships.write(RequestFriendship::many(
                agents
                    .iter()
                    .copied()
                    .filter(|agent| !facts.is_friend(*agent))
                    .collect(),
            ));
        }
        RecentAction::RemoveFriend => {
            for agent in agents.iter().filter(|agent| facts.is_friend(**agent)) {
                out.sl
                    .write(SlCommand(Command::TerminateFriendship(FriendKey::from(
                        agent.uuid(),
                    ))));
            }
        }
        RecentAction::Block => {
            for agent in agents
                .iter()
                .filter(|agent| !facts.mutes.is_muted(agent.uuid()))
            {
                let name = facts.avatars.name_of(*agent).unwrap_or_default();
                out.blocks
                    .write(RequestBlock::new(agent.uuid(), name, MuteType::Agent));
            }
        }
    }
}

// --- Plugin -----------------------------------------------------------------

/// The Recent list: the recorder that fills [`RecentPeople`] and the tab that
/// shows it.
#[derive(Debug, Clone, Copy, Default)]
pub struct RecentPlugin;

impl Plugin for RecentPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<RecentPeople>()
            .init_resource::<RecentView>()
            .init_resource::<RecentSelection>()
            .init_resource::<RecentMenuTarget>()
            .init_resource::<RecentClickTracker>()
            .add_systems(Startup, register_recent_settings)
            .add_systems(
                Update,
                (
                    record_recent_interactions,
                    spawn_recent_panel.after(UiScaffoldSystems::SpawnRoot),
                    mirror_recent_filter,
                    mirror_recent_selection,
                    rebuild_recent_view,
                    refresh_recent_actions,
                    handle_recent_menu_actions,
                )
                    .chain()
                    .before(layout_virtual_lists),
            )
            .add_systems(
                Update,
                (populate_recent_rows, bind_recent_rows)
                    .chain()
                    .after(layout_virtual_lists),
            );
    }
}

/// Register the Recent table's sort / width persistence.
fn register_recent_settings(settings: Option<ResMut<ViewerSettings>>) {
    let Some(mut settings) = settings else {
        return;
    };
    register_table_settings(&mut settings, RECENT_SECTION, &RECENT_TABLE);
}

// --- Spawn ------------------------------------------------------------------

/// Spawn the Recent list into the People pane's Recent slot, once and only
/// after that pane exists — the deferral the block list uses.
fn spawn_recent_panel(
    mut commands: Commands,
    people: Option<Res<PeopleUi>>,
    recent: Option<Res<RecentUi>>,
) {
    if recent.is_some() {
        return;
    }
    let Some(people) = people else {
        return;
    };
    let ui = spawn_recent_list(&mut commands, people.recent_content(), FONT_SIZE);
    commands.insert_resource(ui);
}

/// Build the Recent list into `content` at `font_size`: the filter row, the
/// table with its count line and the action column. Shared by the live
/// deferred spawn and the Conversations floater's specimen.
pub(crate) fn spawn_recent_list(
    commands: &mut Commands,
    content: Entity,
    font_size: f32,
) -> RecentUi {
    let controls = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                padding: UiRect::axes(Val::Px(4.0), Val::Px(2.0)),
                ..row(Val::Px(6.0))
            },
            Name::new("recent-controls"),
            ChildOf(content),
        ))
        .id();
    let search = spawn_search_field(
        commands,
        controls,
        &SearchFieldSpec {
            tab_index: 1,
            font_size,
            min_width: 140.0,
            placeholder: "Filter by name".to_owned(),
            search_glyph: true,
            ..SearchFieldSpec::new("recent-filter")
        },
    );
    if let Some(placeholder) = search.placeholder {
        commands
            .entity(placeholder)
            .insert(crate::i18n::Translated::new("recent-filter-placeholder"));
    }

    let body = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                ..row(Val::Px(6.0))
            },
            Name::new("recent-body"),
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
            Name::new("recent-list-column"),
            ChildOf(body),
        ))
        .id();
    let table = spawn_table(commands, table_column, &RECENT_TABLE, font_size);
    commands.entity(table.viewport).insert(TabIndex(2));
    let count_text = commands
        .spawn((
            Text::default(),
            UiFont::Sans.at(font_size),
            text_role(DIM_LABEL_COLOR),
            Node {
                flex_shrink: 0.0,
                padding: UiRect::axes(Val::Px(4.0), Val::Px(2.0)),
                ..default()
            },
            Pickable::IGNORE,
            Name::new("recent-count"),
            ChildOf(table_column),
        ))
        .id();

    let actions = commands
        .spawn((
            Node {
                width: Val::Px(ACTION_COL_WIDTH),
                flex_shrink: 0.0,
                align_items: AlignItems::Stretch,
                ..column(Val::Px(4.0))
            },
            Name::new("recent-actions"),
            ChildOf(body),
        ))
        .id();
    let buttons = RECENT_ACTIONS
        .into_iter()
        .map(|action| {
            (
                action,
                spawn_recent_button(commands, actions, action, font_size),
            )
        })
        .collect();

    RecentUi {
        table: table.root,
        viewport: table.viewport,
        filter_field: search.field,
        count_text,
        buttons,
    }
}

/// Spawn one action-column button, the Friends list's shape.
fn spawn_recent_button(
    commands: &mut Commands,
    parent: Entity,
    action: RecentAction,
    font_size: f32,
) -> Entity {
    let spawned = ui_spawn::spawn_button(
        commands,
        parent,
        ButtonSpec::flat(UiLabel::key(action.label_key()), "recent-action")
            .colors(ACTION_BACKGROUND, ACTION_BACKGROUND)
            .label_color(LABEL_COLOR)
            .class(ACTION_BUTTON_CLASS)
            .label_class(TEXT_CLASS)
            .font_size(font_size)
            .no_wrap(),
    );
    commands
        .entity(spawned.button)
        .insert(action)
        .observe(on_recent_button_press);
    spawned.button
}

// --- View systems -----------------------------------------------------------

/// Mirror the filter field's text into the view state.
fn mirror_recent_filter(
    ui: Option<Res<RecentUi>>,
    fields: Query<&EditableText>,
    mut view: ResMut<RecentView>,
) {
    let Some(ui) = ui else {
        return;
    };
    let Ok(field) = fields.get(ui.filter_field) else {
        return;
    };
    let term = field.value().to_string();
    if view.filter != term {
        view.filter = term;
    }
}

/// Mirror the table widget's click-driven selection into the agent-keyed one.
fn mirror_recent_selection(
    view: Res<RecentView>,
    ui: Option<Res<RecentUi>>,
    mut selection: ResMut<RecentSelection>,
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

/// What the view rebuild reads, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct RecentSources<'w, 's> {
    /// The list.
    recent: Res<'w, RecentPeople>,
    /// The names the rows show.
    avatars: Res<'w, AvatarState>,
    /// The RLV name restriction.
    rlv: RlvDisplayFilter<'w, 's>,
    /// The count line's text.
    translator: crate::i18n::Translator<'w>,
}

/// Rebuild the ordered, filtered rows when the list, a name, the sort, the
/// filter or the RLV rules moved; put the selection back onto the new order;
/// and refresh the count line.
fn rebuild_recent_view(
    sources: RecentSources,
    ui: Option<Res<RecentUi>>,
    mut view: ResMut<RecentView>,
    mut selection: ResMut<RecentSelection>,
    mut tables: Query<&mut TableState>,
    mut lists: Query<&mut VirtualList>,
    mut texts: Query<&mut Text>,
) {
    let Some(ui) = ui else {
        return;
    };
    let (sort_revision, keys) = tables
        .get(ui.table)
        .map(TableState::sort_stamp)
        .unwrap_or_default();
    if view.built_revision == sources.recent.revision()
        && view.built_names == sources.avatars.names_revision()
        && view.built_sort_revision == sort_revision
        && view.built_filter == view.filter
        && !sources.rlv.is_changed()
    {
        return;
    }
    let view = &mut *view;
    view.built_revision = sources.recent.revision();
    view.built_names = sources.avatars.names_revision();
    view.built_sort_revision = sort_revision;
    view.built_filter.clone_from(&view.filter);

    let mut rows: Vec<RecentRow> = sources
        .recent
        .newest_first()
        .into_iter()
        .map(|(agent, at)| RecentRow {
            agent,
            label: sources.rlv.avatar_label(&sources.avatars, agent),
            at,
        })
        .filter(|row| matches_filter(row, &view.filter))
        .collect();
    sort_rows(&mut rows, &keys);
    view.rows = rows;

    if let Ok(mut list) = lists.get_mut(ui.viewport) {
        list.item_count = view.rows.len();
    }
    if let Ok(mut table) = tables.get_mut(ui.table) {
        let (indices, anchor) = selection.reproject(view);
        table.set_selection(indices, anchor);
        selection.read_revision = table.selection_revision();
    }
    let label = if sources.recent.is_empty() {
        sources.translator.get("recent-empty")
    } else {
        sources.translator.format(
            "recent-count",
            &crate::i18n::TransArgs::new()
                .int("shown", i64::try_from(view.rows.len()).unwrap_or(i64::MAX))
                .int(
                    "total",
                    i64::try_from(sources.recent.len()).unwrap_or(i64::MAX),
                ),
        )
    };
    if let Ok(mut text) = texts.get_mut(ui.count_text)
        && text.0 != label
    {
        text.0 = label;
    }
}

/// Grey each action button the selection cannot support, from the same
/// conditions its press checks.
fn refresh_recent_actions(
    selection: Res<RecentSelection>,
    ui: Option<Res<RecentUi>>,
    facts: RecentFacts,
    mut commands: Commands,
    disabled: DisabledButtons,
) {
    let Some(ui) = ui else {
        return;
    };
    if !selection.is_changed() && !ui.is_added() && !facts.mutes.is_changed() {
        return;
    }
    let conditions = facts.conditions(&facts.actionable(&selection.agents));
    for (action, button) in &ui.buttons {
        let enabled = conditions.contains(&action.condition());
        set_action_button_enabled(&mut commands, &disabled, *button, enabled);
    }
}

/// Build the widget cells of each freshly-pooled row and attach its press
/// observer.
fn populate_recent_rows(
    mut commands: Commands,
    ui: Option<Res<RecentUi>>,
    new_rows: Query<(Entity, &ChildOf), Added<VirtualRow>>,
) {
    let Some(ui) = ui else {
        return;
    };
    for (row_entity, child_of) in &new_rows {
        if child_of.parent() != ui.viewport {
            continue;
        }
        spawn_table_row(&mut commands, row_entity, ui.table, &RECENT_TABLE);
        commands
            .entity(row_entity)
            .insert(BoundRecent(None))
            .observe(on_recent_row_press);
    }
}

/// Bind each pooled row to the resident it now presents — every row when the
/// view moved, and once a second for the ages.
fn bind_recent_rows(
    view: Res<RecentView>,
    ui: Option<Res<RecentUi>>,
    time: Res<Time<Real>>,
    translator: crate::i18n::Translator,
    mut last_refresh: Local<Duration>,
    mut rows: Query<(Ref<VirtualRow>, &ChildOf, &TableRowCells, &mut BoundRecent)>,
    mut texts: Query<(
        &mut Text,
        &mut TextColor,
        Option<&mut bevy_flair::style::components::ClassList>,
    )>,
) {
    let Some(ui) = ui else {
        return;
    };
    let now = time.elapsed();
    let tick = now.saturating_sub(*last_refresh) >= AGE_REFRESH;
    if tick {
        *last_refresh = now;
    }
    let refresh_all = view.is_changed() || tick;
    for (row, child_of, cells, mut bound) in &mut rows {
        if child_of.parent() != ui.viewport {
            continue;
        }
        if !refresh_all && !row.is_changed() {
            continue;
        }
        let data = row.index.and_then(|index| view.rows.get(index));
        bound.0 = data.map(|data| data.agent);
        let (name, age) = data.map_or_else(
            || (String::new(), String::new()),
            |data| {
                (
                    data.label.clone(),
                    age_text(now.saturating_sub(data.at), &translator),
                )
            },
        );
        if let Some(cell) = cells.cell(COL_NAME) {
            set_table_cell(&mut texts, cell, &name, LABEL_COLOR);
        }
        if let Some(cell) = cells.cell(COL_AGE) {
            set_table_cell(&mut texts, cell, &age, DIM_LABEL_COLOR);
        }
    }
}

// --- Interaction ------------------------------------------------------------

/// What a row press moves, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct RecentClick<'w, 's> {
    /// The clock the double-click window is measured on.
    time: Res<'w, Time>,
    /// The app's double-click window.
    double_click: DoubleClickWindow<'w>,
    /// The keyboard focus, which the clicked viewport takes.
    focus: ResMut<'w, InputFocus>,
    /// The agent-keyed selection.
    selection: ResMut<'w, RecentSelection>,
    /// The last primary click.
    clicks: ResMut<'w, RecentClickTracker>,
    /// What the menu acts on.
    target: ResMut<'w, RecentMenuTarget>,
    /// The table, whose selection a right-click outside it replaces.
    tables: Query<'w, 's, &'static mut TableState>,
    /// The rows, to find the one a right-click selects.
    view: Res<'w, RecentView>,
}

/// A press on a pooled row. The widget's own observer has already applied a
/// primary click to the selection; a second primary click on the same row
/// within the double-click window opens an IM. A right-click inside the
/// selection keeps it, outside makes that row the selection, then opens the
/// menu over the whole selection.
fn on_recent_row_press(
    mut press: On<PointerPress>,
    rows: Query<&BoundRecent>,
    ui: Res<RecentUi>,
    facts: RecentFacts,
    mut click: RecentClick,
    mut out: RecentOut,
    mut menus: MessageWriter<OpenContextMenu>,
) {
    let Ok(BoundRecent(Some(agent))) = rows.get(press.entity).copied() else {
        return;
    };
    press.propagate(false);
    click.focus.set(ui.viewport, FocusCause::Navigated);
    match press.button {
        PointerButton::Primary => {
            let now = click.time.elapsed_secs();
            if click.clicks.agent == Some(agent)
                && click.double_click.holds(f64::from(now - click.clicks.time))
            {
                click.clicks.agent = None;
                let agents = facts.actionable(&[agent]);
                apply_recent_action(RecentAction::Im, &agents, &facts, &mut out);
            } else {
                click.clicks.agent = Some(agent);
                click.clicks.time = now;
            }
        }
        PointerButton::Secondary => {
            if !click.selection.agents.contains(&agent) {
                click.selection.agents = vec![agent];
                click.selection.anchor = Some(agent);
                if let Some(index) = click.view.index_of(agent)
                    && let Ok(mut table) = click.tables.get_mut(ui.table)
                {
                    table.set_selection(vec![index], Some(index));
                    click.selection.read_revision = table.selection_revision();
                }
            }
            let agents = facts.actionable(&click.selection.agents);
            if agents.is_empty() {
                return;
            }
            let mut conditions = facts.conditions(&agents);
            conditions.extend(facts.moderation.conditions(&facts.avatars, &agents));
            click.target.0 = agents;
            menus.write(OpenContextMenu {
                menu: &RECENT_MENU,
                at: press.pointer.position,
                element: RECENT_ELEMENT,
                conditions,
            });
        }
        _other => {}
    }
}

/// An action-column button pressed: act on the selection.
fn on_recent_button_press(
    mut press: On<PointerPress>,
    buttons: Query<&RecentAction>,
    selection: Res<RecentSelection>,
    facts: RecentFacts,
    mut out: RecentOut,
) {
    press.propagate(false);
    if press.button != PointerButton::Primary {
        return;
    }
    let Ok(action) = buttons.get(press.entity).copied() else {
        return;
    };
    let agents = facts.actionable(&selection.agents);
    apply_recent_action(action, &agents, &facts, &mut out);
}

/// Dispatch the context menu's picks onto the snapshot the right-click took.
fn handle_recent_menu_actions(
    mut actions: MessageReader<UiAction>,
    target: Res<RecentMenuTarget>,
    facts: RecentFacts,
    mut out: RecentOut,
    mut moderations: MessageWriter<RequestModeration>,
) {
    for action in actions.read() {
        if action.element != RECENT_ELEMENT {
            continue;
        }
        if let Some(moderation) = action_named(action.action) {
            moderations.write(RequestModeration {
                action: moderation,
                targets: facts.actionable(&target.0),
            });
            continue;
        }
        let Some(recent_action) = RecentAction::of_token(action.action) else {
            continue;
        };
        let agents = facts.actionable(&target.0);
        apply_recent_action(recent_action, &agents, &facts, &mut out);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        RecentAction, RecentRow, RlvFiling, command_interactions, event_interactions,
        matches_filter, record_recent_interactions, rlv_admits, sort_rows,
    };
    use crate::intents::RequestFriendship;
    use crate::social::{MuteModel, RecentPeople};
    use crate::world_api::AvatarState;
    use bevy::prelude::*;
    use core::time::Duration;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{
        AgentKey, AssetType, ChatAudible, ChatMessage, ChatSource, ChatType, Command, ImDialog,
        InstantMessage, InventoryOffer, MuteEntry, MuteFlags, MuteType, ObjectKey,
        RegionCoordinates, SlCommand, SlEvent, SlIdentity, SlSessionEvent, Uuid,
    };

    /// The agent with id `id`.
    fn agent(id: u128) -> AgentKey {
        AgentKey::from(Uuid::from_u128(id))
    }

    /// The own agent of the test apps.
    const OWN: u128 = 0xA;

    /// A nearby-chat line from `source`.
    fn chat(source: ChatSource, from_name: &str) -> SlSessionEvent {
        SlSessionEvent::ChatReceived(Box::new(ChatMessage {
            from_name: from_name.to_owned(),
            source,
            owner_id: None,
            chat_type: ChatType::Normal,
            audible: ChatAudible::Fully,
            position: RegionCoordinates::new(0.0, 0.0, 0.0),
            message: "hello".to_owned(),
        }))
    }

    /// An IM of `dialog` from `from`.
    fn im(from: AgentKey, dialog: ImDialog, from_group: bool) -> SlSessionEvent {
        SlSessionEvent::InstantMessageReceived(Box::new(InstantMessage {
            from_agent_id: from,
            from_agent_name: "Some Resident".to_owned(),
            to_agent_id: agent(OWN),
            dialog,
            from_group,
            region_id: None,
            position: RegionCoordinates::new(0.0, 0.0, 0.0),
            offline: false,
            timestamp: None,
            id: Uuid::from_u128(0x1D),
            parent_estate_id: 0,
            message: "hi".to_owned(),
            binary_bucket: Vec::new(),
        }))
    }

    /// An inventory offer from `from`, by a resident or by an object.
    fn offer(from: AgentKey, from_task: bool) -> InventoryOffer {
        InventoryOffer {
            asset_type: AssetType::Notecard,
            item_id: None,
            transaction_id: Uuid::from_u128(0x7),
            from_agent_id: from,
            from_task,
        }
    }

    /// The residents each received interaction names, and nobody for a line
    /// an object said, a group IM, or a dialog that is not a message.
    #[test]
    fn received_interactions_name_the_resident_and_nobody_else() {
        let them = agent(1);
        let filed = |event: &SlSessionEvent| -> Vec<(AgentKey, RlvFiling)> {
            event_interactions(event)
                .into_iter()
                .map(|(agent, filing, _name)| (agent, filing))
                .collect()
        };
        assert_eq!(
            filed(&chat(ChatSource::Agent(them), "Them")),
            vec![(them, RlvFiling::NameShown)]
        );
        assert_eq!(
            filed(&chat(
                ChatSource::Object(ObjectKey::from(Uuid::from_u128(9))),
                "A Box"
            )),
            Vec::new(),
            "an object's line"
        );
        assert_eq!(filed(&chat(ChatSource::System, "")), Vec::new());
        assert_eq!(
            filed(&im(them, ImDialog::Message, false)),
            vec![(them, RlvFiling::Always)]
        );
        assert_eq!(
            filed(&im(them, ImDialog::Message, true)),
            Vec::new(),
            "a group IM"
        );
        assert_eq!(
            filed(&im(them, ImDialog::FriendshipOffered, false)),
            Vec::new()
        );
    }

    /// The residents each sent interaction names, with the RLV weighing of
    /// the reference site it stands for.
    #[test]
    fn sent_interactions_name_their_targets() {
        let (one, two) = (agent(1), agent(2));
        assert_eq!(
            command_interactions(&Command::OfferTeleport {
                targets: vec![one, two],
                message: String::new(),
            }),
            vec![(one, RlvFiling::NameShown), (two, RlvFiling::NameShown)]
        );
        assert_eq!(
            command_interactions(&Command::InstantMessage {
                to_agent_id: one,
                message: "hi".to_owned(),
            }),
            vec![(one, RlvFiling::Always)]
        );
        assert_eq!(
            command_interactions(&Command::AcceptInventoryOffer {
                offer: offer(one, false),
                folder_id: Uuid::nil().into(),
            }),
            vec![(one, RlvFiling::NameShownOrFar)]
        );
        assert_eq!(
            command_interactions(&Command::DeclineInventoryOffer {
                offer: offer(one, true),
                trash_folder_id: Uuid::nil().into(),
            }),
            Vec::new(),
            "an object's offer"
        );
        assert_eq!(command_interactions(&Command::QueryFriends), Vec::new());
    }

    /// The three RLV weighings.
    #[test]
    fn rlv_weighs_each_kind_of_interaction() {
        assert_eq!(rlv_admits(RlvFiling::Always, false, true), true);
        assert_eq!(rlv_admits(RlvFiling::NameShown, false, false), false);
        assert_eq!(rlv_admits(RlvFiling::NameShown, true, true), true);
        assert_eq!(rlv_admits(RlvFiling::NameShownOrFar, false, true), false);
        assert_eq!(rlv_admits(RlvFiling::NameShownOrFar, false, false), true);
    }

    /// An app running the recorder alone, the own agent `OWN`.
    fn recorder_app() -> App {
        let mut app = App::new();
        app.add_message::<SlEvent>()
            .add_message::<SlCommand>()
            .add_message::<RequestFriendship>()
            .init_resource::<RecentPeople>()
            .init_resource::<AvatarState>()
            .init_resource::<MuteModel>()
            .init_resource::<Time<Real>>()
            .insert_resource(SlIdentity {
                agent_id: Some(agent(OWN)),
                ..SlIdentity::default()
            })
            .add_systems(Update, record_recent_interactions);
        app
    }

    /// The residents the app's list holds, newest first.
    fn listed(app: &App) -> Vec<AgentKey> {
        app.world()
            .resource::<RecentPeople>()
            .newest_first()
            .into_iter()
            .map(|(agent, _at)| agent)
            .collect()
    }

    /// Each kind of traffic files the resident it names: a speaker, an IM's
    /// sender, a friendship request's targets, a teleport offer's targets;
    /// and the own agent's line and a blocked resident's line file nobody.
    #[test]
    fn the_recorder_files_who_the_traffic_names() {
        let mut app = recorder_app();
        let (speaker, writer, friend, guest, troll) =
            (agent(1), agent(2), agent(3), agent(4), agent(5));
        app.world_mut()
            .resource_mut::<MuteModel>()
            .note_mute(MuteEntry {
                id: troll.uuid(),
                name: "Troll Resident".to_owned(),
                mute_type: MuteType::Agent,
                flags: MuteFlags::default(),
            });
        for event in [
            chat(ChatSource::Agent(speaker), "Speaker"),
            chat(ChatSource::Agent(agent(OWN)), "Me"),
            chat(ChatSource::Agent(troll), "Troll Resident"),
            im(writer, ImDialog::Message, false),
        ] {
            app.world_mut().write_message(SlEvent(event));
        }
        app.world_mut()
            .write_message(RequestFriendship::one(friend));
        app.world_mut()
            .write_message(SlCommand(Command::OfferTeleport {
                targets: vec![guest],
                message: String::new(),
            }));
        app.update();

        let mut filed = listed(&app);
        filed.sort();
        assert_eq!(filed, vec![speaker, writer, friend, guest]);
        assert_eq!(
            app.world().resource::<AvatarState>().name_of(speaker),
            Some("Speaker"),
            "the line's name is kept for the row"
        );
    }

    /// The filter is a case-insensitive substring of the shown name.
    #[test]
    fn the_filter_matches_the_shown_name() {
        let row = RecentRow {
            agent: agent(1),
            label: "Alice Example".to_owned(),
            at: Duration::ZERO,
        };
        assert_eq!(matches_filter(&row, ""), true);
        assert_eq!(matches_filter(&row, "ALICE"), true);
        assert_eq!(matches_filter(&row, "bob"), false);
    }

    /// The age column sorts the most recent first ascending, the name column
    /// alphabetically.
    #[test]
    fn rows_sort_by_age_or_name() {
        let row = |id, label: &str, secs| RecentRow {
            agent: agent(id),
            label: label.to_owned(),
            at: Duration::from_secs(secs),
        };
        let mut rows = vec![row(1, "beta", 10), row(2, "Alpha", 30), row(3, "gamma", 20)];
        sort_rows(&mut rows, &[("age", true)]);
        let order: Vec<&str> = rows.iter().map(|row| row.label.as_str()).collect();
        assert_eq!(order, ["Alpha", "gamma", "beta"]);
        sort_rows(&mut rows, &[("name", true)]);
        let order: Vec<&str> = rows.iter().map(|row| row.label.as_str()).collect();
        assert_eq!(order, ["Alpha", "beta", "gamma"]);
    }

    /// The age is the largest whole unit, counted down, as the reference
    /// formats it.
    #[test]
    fn the_age_is_the_largest_whole_unit() {
        let at = |secs| super::age_unit(Duration::from_secs(secs));
        assert_eq!(at(0), ("recent-age-seconds", 0));
        assert_eq!(at(59), ("recent-age-seconds", 59));
        assert_eq!(at(60), ("recent-age-minutes", 1));
        assert_eq!(at(3_599), ("recent-age-minutes", 59));
        assert_eq!(at(7_200), ("recent-age-hours", 2));
        assert_eq!(at(86_400 * 6), ("recent-age-days", 6));
        assert_eq!(at(86_400 * 14), ("recent-age-weeks", 2));
        assert_eq!(at(86_400 * 31), ("recent-age-months", 1));
        assert_eq!(at(86_400 * 800), ("recent-age-years", 2));
    }

    /// Every action has a menu token that names it back.
    #[test]
    fn every_action_round_trips_its_token() {
        for action in super::RECENT_ACTIONS {
            assert_eq!(RecentAction::of_token(action.token()), Some(action));
        }
        assert_eq!(RecentAction::of_token("nonsense"), None);
    }
}
