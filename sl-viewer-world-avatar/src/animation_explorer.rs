//! The **Animation Explorer** (`viewer-animation-explorer`): which animations
//! were started on the own avatar, by whom, whether they still play, and the
//! three ways to be rid of one.
//!
//! # The record
//!
//! [`RecentAnimations`] is the reference's `RecentAnimationList`: every
//! `(object, animation)` pair the simulator newly lists for the own avatar in an
//! `AvatarAnimation`'s `AnimationSourceList`, stamped with the session clock,
//! the newest 100 kept. It is kept whether or not the window is open, so the
//! animation a griefer's object started is there when the window is opened to
//! find it. Animations the own avatar played itself (its gestures, its sits, an
//! overrider's poses) are recorded only while the window is open, as in the
//! reference, so they do not push everything else out. A pair is *still
//! playing* while the latest statement lists it, the reference's
//! `mAnimationSources`.
//!
//! # The window
//!
//! A table of the record, newest first: **Played by** (the source's name, an
//! object's asked for once with `RequestObjectPropertiesFamily`, its id until
//! the answer arrives), **Played** ("Still playing", or how many seconds ago it
//! started) and **Priority** (the decoded asset's base priority, "unknown"
//! until it has decoded). The actions act on the selected row:
//!
//! - **Stop** eases the animation out locally and sends its stop in an
//!   `AgentAnimation` (the reference's `stopMotion` + `sendAnimationRequest`).
//! - **Stop and Revoke** stops it and revokes every permission the source
//!   holds (`RevokePermissions` naming the object with every bit set, the
//!   reference's `revokePermissionsOnObject`, which the `lsl` gridspec measured
//!   to clear them on both grids).
//! - **Blacklist** stops it and blacklists the animation asset for good
//!   (`DerenderKind::Animation`, named after the row's source, as the
//!   reference's `addNewItemToBlacklist`), which the animation layer then never
//!   plays again (`viewer-derender-blacklist`).
//!
//! **No Owned Animations** hides the rows the own avatar played.
//!
//! # Deliberate differences from the reference
//!
//! - **No preview pane.** The reference poses a dummy avatar beside the list
//!   playing the selected animation; this viewer has no off-screen avatar to
//!   pose yet (`viewer-avatar-preview-studio`).
//! - **A source this viewer has not been sent is listed too.** The reference
//!   records a pair only when the source object is in its object list; here an
//!   object out of view (an attachment of someone far away, an object in a
//!   neighbouring region) is listed under its id, since it is still what
//!   animates the avatar.
//! - **An object's name is asked for with `RequestObjectPropertiesFamily`**
//!   rather than by selecting and deselecting it (`ObjectSelect` /
//!   `ObjectDeselect`), which would briefly select someone else's object.
//! - **Stop and Revoke revokes whatever the source is**, without first finding
//!   it among the objects in view; the own avatar as a source is never revoked
//!   (a revoke names an object).
//! - **The Played column counts each second**, where the reference refreshes it
//!   every five.
//!
//! Reference (Firestorm, read-only): `animationexplorer.{h,cpp}`,
//! `floater_animation_explorer.xml`, `process_avatar_animation`
//! (`llviewermessage.cpp`).

use std::collections::{HashMap, HashSet, VecDeque};

use bevy::input_focus::tab_navigation::TabIndex;
use bevy::input_focus::{FocusCause, InputFocus};
use bevy::prelude::*;
use bevy::ui::Checked;
use bevy::ui_widgets::Activate;
use bevy_flair::style::components::ClassList;
use core::time::Duration;
use sl_client_bevy::{
    AgentKey, AnimationKey, AssetKey, Command, ObjectKey, ScriptPermissions, SlCommand, SlEvent,
    SlIdentity, SlSessionEvent, Uuid,
};
use sl_viewer_settings::ViewerSettings;
use sl_viewer_ui_core::i18n::{TransArgs, Translated, Translator};
use sl_viewer_ui_core::skin::{SELECTED_CLASS, set_state_class};
use sl_viewer_ui_core::skin_palette::SkinPalette;
use sl_viewer_ui_core::ui::{UiPanelShown, UiRoot, UiScaffoldSystems, column, row};
use sl_viewer_ui_core::ui_spawn::{self, ButtonKind, ButtonSpec, UiLabel};
use sl_viewer_ui_core::virtual_list::{VirtualList, VirtualRow, layout_virtual_lists};
use sl_viewer_ui_widgets::floater::{
    DeferredFloaterContent, Floater, FloaterCaps, FloaterHandle, FloaterSpec, floater_shown,
    spawn_floater,
};
use sl_viewer_ui_widgets::ui_checkbox::{CheckboxSpec, spawn_checkbox};
use sl_viewer_ui_widgets::ui_table::{
    SpecimenTable, TableAlign, TableColumn, TableColumnKind, TableColumnWidth, TableRowCells,
    TableSelectionMode, TableSortDefault, TableSpec, TableState, order_by_sort_keys,
    register_table_settings, set_table_cell, spawn_specimen_table_rows, spawn_table,
    spawn_table_row,
};
use sl_viewer_world_api::{AvatarState, DerenderKind, DerenderList, WorldPhase};

use crate::animations::{AnimationManager, AnimationPlayback};
use crate::derender::RequestDerender;

/// The floater's stable id (persistence, `SL_VIEWER_OPEN_FLOATER`).
pub const ANIMATION_EXPLORER_FLOATER_ID: &str = "animation-explorer";

/// How many recorded animations are kept — the reference's `MAX_ANIMATIONS`.
pub const MAX_RECENT_ANIMATIONS: usize = 100;

/// The persisted-settings section the table's sort / widths live under.
const EXPLORER_SECTION: &[&str] = &["animation_explorer"];

/// Every permission bit: what Stop and Revoke takes back from the source, as
/// the reference's `revokePermissionsOnObject` sends `0xFFFFFFFF`.
const ALL_PERMISSIONS: ScriptPermissions = ScriptPermissions(-1);

// --- Palette / geometry (the sibling list floaters' values) ---------------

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
const ACTION_COL_WIDTH: f32 = 160.0;

// --- The record -----------------------------------------------------------

/// One recorded start: `animation` began playing on the own avatar, started by
/// `played_by`, at `at` on the session clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RecentAnimation {
    /// The animation asset.
    pub animation: Uuid,
    /// The object (or the agent) whose `AnimationSourceList` entry named it.
    pub played_by: Uuid,
    /// When it was recorded, on the real-time session clock.
    pub at: Duration,
}

/// The own avatar's recently started animations and which of them still play
/// — the reference's `RecentAnimationList` and the own avatar's
/// `mAnimationSources`. See the [module documentation](self).
#[derive(Resource, Debug, Default)]
pub struct RecentAnimations {
    /// The recorded starts, oldest first, at most [`MAX_RECENT_ANIMATIONS`].
    entries: VecDeque<RecentAnimation>,
    /// The `(played_by, animation)` pairs the latest statement listed.
    sources: HashSet<(Uuid, Uuid)>,
    /// Bumped whenever the entries or the playing pairs change.
    revision: u64,
}

impl RecentAnimations {
    /// Fold one statement of the own avatar's signalled set into the record:
    /// `(animation, source)` pairs as an `AvatarAnimation` lists them (an
    /// animation without a source entry is not a pair). Each pair the previous
    /// statement did not list is recorded at `now`, one the own avatar `own`
    /// played only when `record_own` (the window is open).
    pub fn observe(
        &mut self,
        own: Uuid,
        statement: impl IntoIterator<Item = (Uuid, Uuid)>,
        now: Duration,
        record_own: bool,
    ) {
        let mut sources = HashSet::new();
        let mut changed = false;
        for (animation, played_by) in statement {
            if played_by.is_nil() || !sources.insert((played_by, animation)) {
                continue;
            }
            if self.sources.contains(&(played_by, animation)) {
                continue;
            }
            if played_by == own && !record_own {
                continue;
            }
            self.entries.push_back(RecentAnimation {
                animation,
                played_by,
                at: now,
            });
            while self.entries.len() > MAX_RECENT_ANIMATIONS {
                let _oldest = self.entries.pop_front();
            }
            changed = true;
        }
        if sources != self.sources {
            self.sources = sources;
            changed = true;
        }
        if changed {
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// Forget the record and the playing set (a new login).
    pub fn clear(&mut self) {
        if self.entries.is_empty() && self.sources.is_empty() {
            return;
        }
        self.entries.clear();
        self.sources.clear();
        self.revision = self.revision.wrapping_add(1);
    }

    /// The recorded starts, oldest first.
    pub fn entries(&self) -> impl DoubleEndedIterator<Item = &RecentAnimation> {
        self.entries.iter()
    }

    /// Whether `played_by` still plays `animation` on the own avatar.
    #[must_use]
    pub fn is_playing(&self, played_by: Uuid, animation: Uuid) -> bool {
        self.sources.contains(&(played_by, animation))
    }

    /// The change stamp the window rebuilds on.
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }
}

/// The names of the objects that played an animation, asked for once each
/// (`RequestObjectPropertiesFamily`) and filled from the answer — the
/// reference's `mRequestedIDs` / `mKnownIDs`.
#[derive(Resource, Debug, Default)]
pub struct AnimationSourceNames {
    /// The names that have arrived.
    names: HashMap<Uuid, String>,
    /// The objects asked about, answered or not.
    requested: HashSet<Uuid>,
    /// Bumped whenever a name arrives.
    revision: u64,
}

impl AnimationSourceNames {
    /// The name of `object`, if it has arrived.
    #[must_use]
    pub fn name_of(&self, object: Uuid) -> Option<&str> {
        self.names.get(&object).map(String::as_str)
    }

    /// Whether `object` still has to be asked about; marks it asked.
    fn take_request(&mut self, object: Uuid) -> bool {
        self.requested.insert(object)
    }

    /// File the answer for `object`, if it was asked about.
    fn answer(&mut self, object: Uuid, name: &str) {
        if !self.requested.contains(&object) || self.name_of(object) == Some(name) {
            return;
        }
        let _previous = self.names.insert(object, name.to_owned());
        self.revision = self.revision.wrapping_add(1);
    }
}

/// Who played a row, as the window names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlayedBy {
    /// An avatar (the own one, in practice), by its name.
    Avatar(String),
    /// An object whose name has arrived.
    Object(String),
    /// An object whose name has not arrived (yet): shown by its id.
    Unnamed(Uuid),
}

impl PlayedBy {
    /// The text of the Played-by cell.
    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::Avatar(name) | Self::Object(name) => name.clone(),
            Self::Unnamed(id) => id.to_string(),
        }
    }
}

/// Name the source of a row: an avatar the scene knows (or the own one) by
/// its name, an object by the name that arrived for it, or by its id.
#[must_use]
pub fn played_by(
    source: Uuid,
    own: Option<Uuid>,
    avatars: &AvatarState,
    names: &AnimationSourceNames,
) -> PlayedBy {
    let agent = AgentKey::from(source);
    if own == Some(source)
        || avatars.objects.contains_key(&agent)
        || avatars.coarse.contains_key(&agent)
    {
        return PlayedBy::Avatar(avatars.label_text(agent));
    }
    names
        .name_of(source)
        .map_or(PlayedBy::Unnamed(source), |name| {
            PlayedBy::Object(name.to_owned())
        })
}

// --- The view model -------------------------------------------------------

/// One row of the table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExplorerRow {
    /// The recorded start it shows.
    pub entry: RecentAnimation,
    /// Who played it.
    pub played_by: PlayedBy,
    /// Whether it still plays.
    pub playing: bool,
    /// Whole seconds since it started.
    pub seconds_ago: u64,
    /// The decoded asset's base priority, once known.
    pub priority: Option<i32>,
}

/// The rows of the table, newest first, without the own avatar's when
/// `hide_own`. `describe` names a source and reads an animation's priority.
pub fn explorer_rows(
    recent: &RecentAnimations,
    own: Option<Uuid>,
    hide_own: bool,
    now: Duration,
    mut describe: impl FnMut(&RecentAnimation) -> (PlayedBy, Option<i32>),
) -> Vec<ExplorerRow> {
    recent
        .entries()
        .rev()
        .filter(|entry| !(hide_own && Some(entry.played_by) == own))
        .map(|entry| {
            let (played_by, priority) = describe(entry);
            ExplorerRow {
                entry: *entry,
                played_by,
                playing: recent.is_playing(entry.played_by, entry.animation),
                seconds_ago: now.saturating_sub(entry.at).as_secs(),
                priority,
            }
        })
        .collect()
}

/// Order `rows` by the table's sort keys (most significant first), falling back
/// to newest first so the order is total.
pub fn sort_rows(rows: &mut [ExplorerRow], keys: &[(&str, bool)]) {
    order_by_sort_keys(
        rows,
        keys,
        |token, left, right| match *token {
            "played_by" => left
                .played_by
                .label()
                .to_lowercase()
                .cmp(&right.played_by.label().to_lowercase()),
            "priority" => left.priority.cmp(&right.priority),
            _played => left.entry.at.cmp(&right.entry.at),
        },
        |left, right| right.entry.at.cmp(&left.entry.at),
    );
}

// --- Actions --------------------------------------------------------------

/// What an action button does to the selected row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExplorerAction {
    /// Stop the animation.
    Stop,
    /// Stop it and revoke the source's permissions.
    StopAndRevoke,
    /// Stop it and blacklist the animation asset.
    Blacklist,
}

impl ExplorerAction {
    /// The Fluent key for this button's label.
    const fn label_key(self) -> &'static str {
        match self {
            Self::Stop => "animation-explorer-action-stop",
            Self::StopAndRevoke => "animation-explorer-action-stop-revoke",
            Self::Blacklist => "animation-explorer-action-blacklist",
        }
    }
}

/// Carry out `action` on the selected row.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnimationExplorerRequest {
    /// What to do.
    pub action: ExplorerAction,
    /// The row it is done to.
    pub entry: RecentAnimation,
}

/// What an action sends: the commands, in order, and the blacklist entry.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ActionPlan {
    /// Stop the animation locally.
    stop_locally: Uuid,
    /// The animation stop, then the revoke when there is one.
    stop: Uuid,
    /// The object whose permissions are revoked.
    revoke: Option<Uuid>,
    /// The asset to blacklist and the name to file it under.
    blacklist: Option<(Uuid, String)>,
}

/// What `request` does, given the own agent and the row's source label.
fn plan_action(request: &AnimationExplorerRequest, own: Uuid, label: String) -> ActionPlan {
    let animation = request.entry.animation;
    let source = request.entry.played_by;
    ActionPlan {
        stop_locally: animation,
        stop: animation,
        revoke: (request.action == ExplorerAction::StopAndRevoke
            && source != own
            && !source.is_nil())
        .then_some(source),
        blacklist: (request.action == ExplorerAction::Blacklist).then_some((animation, label)),
    }
}

/// What the action handler reads, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct ActionSources<'w> {
    /// Who the own agent is.
    identity: Res<'w, SlIdentity>,
    /// The clock a local stop eases out from.
    time: Res<'w, Time>,
    /// The names a blacklist entry is filed under.
    avatars: Res<'w, AvatarState>,
    /// The object names that have arrived.
    names: Res<'w, AnimationSourceNames>,
}

/// Carry out each [`AnimationExplorerRequest`] — see the module documentation
/// for what each action sends.
fn apply_explorer_requests(
    mut requests: MessageReader<AnimationExplorerRequest>,
    sources: ActionSources,
    mut playback: ResMut<AnimationPlayback>,
    mut commands: MessageWriter<SlCommand>,
    mut blacklist: MessageWriter<RequestDerender>,
) {
    for request in requests.read() {
        let Some(own) = sources.identity.agent_id else {
            warn!("animation explorer: asked to stop an animation before logging in");
            continue;
        };
        let label = played_by(
            request.entry.played_by,
            Some(own.uuid()),
            &sources.avatars,
            &sources.names,
        )
        .label();
        let plan = plan_action(request, own.uuid(), label);
        playback.stop_locally(own, &[plan.stop_locally], sources.time.elapsed_secs());
        commands.write(SlCommand(Command::StopAnimation(AnimationKey::from(
            plan.stop,
        ))));
        if let Some(object) = plan.revoke {
            commands.write(SlCommand(Command::RevokeScriptPermissions {
                object_id: ObjectKey::from(object),
                permissions: ALL_PERMISSIONS,
            }));
        }
        if let Some((asset, name)) = plan.blacklist {
            blacklist.write(RequestDerender::new(
                asset,
                name,
                DerenderKind::Animation,
                true,
            ));
        }
    }
}

// --- Table ----------------------------------------------------------------

/// Column index of who played it.
const COL_PLAYED_BY: usize = 0;
/// Column index of when it played.
const COL_PLAYED: usize = 1;
/// Column index of its priority.
const COL_PRIORITY: usize = 2;

/// The explorer table: a flexible source beside the fixed played / priority
/// cells, newest first by default (the reference adds each row at the top).
static EXPLORER_TABLE: TableSpec = TableSpec {
    element: "animation-explorer",
    selection: TableSelectionMode::None,
    columns: &[
        TableColumn {
            header_key: "animation-explorer-col-played-by",
            token: "played_by",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Flex(1.0),
            align: TableAlign::Start,
            sortable: true,
        },
        TableColumn {
            header_key: "animation-explorer-col-played",
            token: "played",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Fixed { default: 120.0 },
            align: TableAlign::Start,
            sortable: true,
        },
        TableColumn {
            header_key: "animation-explorer-col-priority",
            token: "priority",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Fixed { default: 60.0 },
            align: TableAlign::End,
            sortable: true,
        },
    ],
    default_sort: &[TableSortDefault {
        column: COL_PLAYED,
        ascending: false,
    }],
    builtin_sort: true,
    row_height: ROW_HEIGHT,
    font_size: FONT_SIZE,
    header_color: DIM_LABEL_COLOR,
    cell_color: LABEL_COLOR,
    column_gap: 4.0,
    row_padding: 4.0,
    sort_setting: Some("AnimationExplorerSortOrder"),
    widths_setting: Some("AnimationExplorerColumnWidths"),
};

/// The texts the row cells are drawn with, translated once per rebuild.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RowTexts {
    /// "Still playing".
    pub still_playing: String,
    /// "unknown", for a priority not yet known.
    pub unknown_priority: String,
}

/// The `(column, value, colour)` cells of one row; `ago` formats the seconds
/// since a stopped animation started.
fn row_values(
    row: &ExplorerRow,
    texts: &RowTexts,
    ago: impl Fn(u64) -> String,
) -> [(usize, String, Color); 3] {
    let played = if row.playing {
        texts.still_playing.clone()
    } else {
        ago(row.seconds_ago)
    };
    let priority = row
        .priority
        .map_or_else(|| texts.unknown_priority.clone(), |value| value.to_string());
    [
        (COL_PLAYED_BY, row.played_by.label(), LABEL_COLOR),
        (
            COL_PLAYED,
            played,
            if row.playing {
                LABEL_COLOR
            } else {
                DIM_LABEL_COLOR
            },
        ),
        (COL_PRIORITY, priority, DIM_LABEL_COLOR),
    ]
}

// --- Resources ------------------------------------------------------------

/// The floater's live view state: the ordered rows the virtual list binds, and
/// the stamps they were built against.
#[derive(Resource, Debug, Default)]
struct ExplorerView {
    /// The display rows, in table order.
    rows: Vec<ExplorerRow>,
    /// The stamps the rows were built at: the record, the object names, the
    /// avatar names, the sort, the filter box and the whole second.
    built: Option<(u64, u64, u64, u64, bool, u64)>,
}

/// The selected row, which the action buttons act on. Keyed by the record
/// (not the row index) so it survives a re-sort and the row recycling.
#[derive(Resource, Debug, Default)]
struct SelectedAnimation(Option<RecentAnimation>);

/// The floater's retained entities (inserted by the deferred content build;
/// consumers take `Option<Res<ExplorerUi>>` until then).
#[derive(Resource, Debug)]
struct ExplorerUi {
    /// The table root (carries [`TableState`]).
    table: Entity,
    /// The virtualized viewport (carries [`VirtualList`]).
    viewport: Entity,
    /// The No Owned Animations checkbox.
    hide_own: Entity,
}

/// The record a pooled row currently presents.
#[derive(Component, Debug, Clone, Copy, Default)]
struct BoundAnimation(Option<RecentAnimation>);

// --- Plugin ---------------------------------------------------------------

/// Registers the record, its recorder, the Animation Explorer floater and its
/// actions.
#[derive(Debug, Clone, Copy, Default)]
pub struct AnimationExplorerPlugin;

impl Plugin for AnimationExplorerPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<RecentAnimations>()
            .init_resource::<AnimationSourceNames>()
            .init_resource::<ExplorerView>()
            .init_resource::<SelectedAnimation>()
            .add_message::<AnimationExplorerRequest>()
            .add_systems(
                Startup,
                (
                    register_explorer_settings,
                    spawn_explorer_floater.after(UiScaffoldSystems::SpawnRoot),
                ),
            )
            .add_systems(
                Update,
                (
                    record_recent_animations,
                    file_source_names,
                    // A local stop eases out from this frame's pose on.
                    apply_explorer_requests.before(WorldPhase::AvatarSkeletonsDriven),
                ),
            )
            .add_systems(
                Update,
                rebuild_explorer_view
                    .before(layout_virtual_lists)
                    .run_if(floater_shown(ANIMATION_EXPLORER_FLOATER_ID)),
            )
            .add_systems(
                Update,
                (populate_explorer_rows, bind_explorer_rows)
                    .chain()
                    .after(layout_virtual_lists)
                    .run_if(floater_shown(ANIMATION_EXPLORER_FLOATER_ID)),
            );
    }
}

/// Register the explorer table's sort / width persistence.
fn register_explorer_settings(settings: Option<ResMut<ViewerSettings>>) {
    let Some(mut settings) = settings else {
        return;
    };
    register_table_settings(&mut settings, EXPLORER_SECTION, &EXPLORER_TABLE);
}

/// Record every new `(source, animation)` pair the simulator lists for the own
/// avatar, and forget the record when another agent logs in.
fn record_recent_animations(
    mut events: MessageReader<SlEvent>,
    identity: Res<SlIdentity>,
    derender: Res<DerenderList>,
    time: Res<Time<Real>>,
    floaters: Query<(&Floater, &UiPanelShown)>,
    mut recent: ResMut<RecentAnimations>,
    mut last_agent: Local<Option<AgentKey>>,
) {
    if *last_agent != identity.agent_id {
        *last_agent = identity.agent_id;
        recent.clear();
    }
    let open = floaters
        .iter()
        .any(|(floater, shown)| floater.id == ANIMATION_EXPLORER_FLOATER_ID && shown.0);
    for event in events.read() {
        let SlSessionEvent::AvatarAnimation {
            avatar_id,
            animations,
            ..
        } = &event.0
        else {
            continue;
        };
        let Some(own) = identity.agent_id else {
            continue;
        };
        if *avatar_id != own {
            continue;
        }
        // A blacklisted animation never plays, so it never started either
        // (the reference skips it before filing its source).
        let statement = animations.iter().filter_map(|animation| {
            let source = animation.source_id?;
            (!derender.blacklists(animation.anim_id, DerenderKind::Animation))
                .then(|| (animation.anim_id, source.uuid()))
        });
        recent.observe(own.uuid(), statement, time.elapsed(), open);
    }
}

/// File each object name an `ObjectPropertiesFamily` answer brings for a source
/// the window asked about.
fn file_source_names(mut events: MessageReader<SlEvent>, mut names: ResMut<AnimationSourceNames>) {
    for event in events.read() {
        if let SlSessionEvent::ObjectPropertiesFamily { properties } = &event.0 {
            names.answer(properties.object_id.uuid(), &properties.name);
        }
    }
}

// --- Floater --------------------------------------------------------------

/// The explorer floater's [`FloaterSpec`] — shared with the `FLOATERS`
/// registry, so the swept window is the one the viewer spawns. Not
/// minimizable, as the reference's `can_minimize="false"`.
#[must_use]
pub fn explorer_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: ANIMATION_EXPLORER_FLOATER_ID,
        title: "Animation Explorer".to_owned(),
        position: Vec2::new(320.0, 180.0),
        default_size: Some(Vec2::new(574.0, 314.0)),
        min_size: Some(Vec2::new(400.0, 200.0)),
        dock_host: None,
        caps: FloaterCaps {
            resizable: true,
            minimizable: false,
            closable: true,
            dockable: false,
        },
    }
}

/// Startup: spawn the floater chrome; the content builds on first open.
fn spawn_explorer_floater(mut commands: Commands, root: Res<UiRoot>) {
    let handle = spawn_floater(&mut commands, root.0, explorer_floater_spec());
    commands
        .entity(handle.title_text)
        .insert(Translated::new("animation-explorer-title"));
    let builder = commands.register_system(build_explorer_content);
    commands
        .entity(handle.root)
        .insert(DeferredFloaterContent { builder, handle });
}

/// First-open content build.
fn build_explorer_content(In(handle): In<FloaterHandle>, mut commands: Commands) {
    let ui = spawn_explorer_content(&mut commands, handle.content, FONT_SIZE, true);
    commands.insert_resource(ui);
}

/// Build the floater's content into `parent` at `font_size`: the table beside
/// the action column (the three buttons over the No Owned Animations box).
/// Shared by the live floater's first-open build and its specimen;
/// `translate` is false in a specimen, whose labels are fixed sample text.
fn spawn_explorer_content(
    commands: &mut Commands,
    parent: Entity,
    font_size: f32,
    translate: bool,
) -> ExplorerUi {
    let body = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                min_height: Val::Px(0.0),
                ..row(Val::Px(6.0))
            },
            Name::new("animation-explorer-body"),
            ChildOf(parent),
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
            Name::new("animation-explorer-list-column"),
            ChildOf(body),
        ))
        .id();
    let table = spawn_table(commands, table_column, &EXPLORER_TABLE, font_size);
    commands.entity(table.viewport).insert(TabIndex(0));

    let actions = commands
        .spawn((
            Node {
                width: Val::Px(ACTION_COL_WIDTH),
                flex_shrink: 0.0,
                align_items: AlignItems::Stretch,
                ..column(Val::Px(4.0))
            },
            Name::new("animation-explorer-actions"),
            ChildOf(body),
        ))
        .id();
    for action in [
        ExplorerAction::Stop,
        ExplorerAction::StopAndRevoke,
        ExplorerAction::Blacklist,
    ] {
        spawn_explorer_action(commands, actions, action, font_size);
    }
    let hide_own = spawn_checkbox(
        commands,
        actions,
        &CheckboxSpec {
            element: "animation-explorer-no-owned",
            label: if translate {
                "animation-explorer-no-owned".to_owned()
            } else {
                "No Owned Animations".to_owned()
            },
            tab_index: 2,
            font_size,
            translate_label: translate,
        },
    );

    ExplorerUi {
        table: table.root,
        viewport: table.viewport,
        hide_own: hide_own.checkbox,
    }
}

/// Spawn one action button and its `Activate` observer, which a primary click
/// and `Enter` / `Space` on the focused button raise alike.
///
/// The selection and the request queue are optional so an activation in a
/// host that has neither (the gallery's specimen) is a no-op rather than a
/// failed observer.
fn spawn_explorer_action(
    commands: &mut Commands,
    parent: Entity,
    action: ExplorerAction,
    font_size: f32,
) {
    let entity = ui_spawn::spawn_button(
        commands,
        parent,
        ButtonSpec::flat(
            UiLabel::key(action.label_key()),
            "animation-explorer-action",
        )
        .kind(ButtonKind::Headless)
        // Behind the table (0) in the tab cycle, before the checkbox (2).
        .tab_index(1)
        .colors(ACTION_BACKGROUND, ACTION_BACKGROUND)
        .label_color(LABEL_COLOR)
        .font_size(font_size),
    )
    .button;
    commands.entity(entity).observe(
        move |_activate: On<Activate>,
              selected: Option<Res<SelectedAnimation>>,
              requests: Option<MessageWriter<AnimationExplorerRequest>>| {
            let (Some(selected), Some(mut requests)) = (selected, requests) else {
                return;
            };
            if let Some(entry) = selected.0 {
                requests.write(AnimationExplorerRequest { action, entry });
            }
        },
    );
}

// --- View systems (floater open) ------------------------------------------

/// What the view rebuild reads, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct ViewSources<'w, 's> {
    /// The record.
    recent: Res<'w, RecentAnimations>,
    /// The object names, and which were asked about.
    names: ResMut<'w, AnimationSourceNames>,
    /// The avatar names.
    avatars: Res<'w, AvatarState>,
    /// The decoded animations, for their priority.
    manager: Res<'w, AnimationManager>,
    /// Who the own agent is.
    identity: Res<'w, SlIdentity>,
    /// The session clock.
    time: Res<'w, Time<Real>>,
    /// The No Owned Animations box.
    checked: Query<'w, 's, Has<Checked>>,
    /// Where a name request goes.
    commands: Option<MessageWriter<'w, SlCommand>>,
}

/// Rebuild the row projection when the record, a name, the sort, the filter
/// box or the second moved; ask once for each unnamed object's name; keep the
/// virtual list's item count in step.
fn rebuild_explorer_view(
    mut sources: ViewSources,
    mut view: ResMut<ExplorerView>,
    ui: Option<Res<ExplorerUi>>,
    tables: Query<&TableState>,
    mut lists: Query<&mut VirtualList>,
) {
    let Some(ui) = ui else {
        return;
    };
    let (sort_revision, keys) = tables
        .get(ui.table)
        .map(TableState::sort_stamp)
        .unwrap_or_default();
    let hide_own = sources.checked.get(ui.hide_own).unwrap_or(false);
    let now = sources.time.elapsed();
    let stamp = (
        sources.recent.revision(),
        sources.names.revision,
        sources.avatars.names_revision(),
        sort_revision,
        hide_own,
        now.as_secs(),
    );
    if view.built == Some(stamp) {
        return;
    }
    view.built = Some(stamp);

    let own = sources.identity.agent_id.map(|agent| agent.uuid());
    let mut unnamed = Vec::new();
    let mut rows = explorer_rows(&sources.recent, own, hide_own, now, |entry| {
        let source = played_by(entry.played_by, own, &sources.avatars, &sources.names);
        if let PlayedBy::Unnamed(object) = source {
            unnamed.push(object);
        }
        let priority = sources
            .manager
            .motion(AssetKey::from(entry.animation))
            .map(|motion| motion.base_priority.value());
        (source, priority)
    });
    sort_rows(&mut rows, &keys);
    view.rows = rows;

    for object in unnamed {
        if sources.names.take_request(object)
            && let Some(commands) = sources.commands.as_mut()
        {
            commands.write(SlCommand(Command::RequestObjectPropertiesFamily {
                request_flags: 0,
                object_id: ObjectKey::from(object),
            }));
        }
    }
    if let Ok(mut list) = lists.get_mut(ui.viewport) {
        list.item_count = view.rows.len();
    }
}

/// Build the cells of each freshly-pooled row and attach the press observer.
fn populate_explorer_rows(
    mut commands: Commands,
    ui: Option<Res<ExplorerUi>>,
    new_rows: Query<(Entity, &ChildOf), Added<VirtualRow>>,
) {
    let Some(ui) = ui else {
        return;
    };
    for (row_entity, child_of) in &new_rows {
        if child_of.parent() != ui.viewport {
            continue;
        }
        let _cells = spawn_table_row(&mut commands, row_entity, ui.table, &EXPLORER_TABLE);
        commands
            .entity(row_entity)
            .insert(BoundAnimation(None))
            .observe(on_explorer_row_press);
    }
}

/// Select the pressed row (the actions act on the selection).
fn on_explorer_row_press(
    mut press: On<PointerPress>,
    rows: Query<&BoundAnimation>,
    ui: Res<ExplorerUi>,
    mut focus: ResMut<InputFocus>,
    mut selected: ResMut<SelectedAnimation>,
) {
    let Ok(BoundAnimation(Some(entry))) = rows.get(press.entity).copied() else {
        return;
    };
    press.propagate(false);
    if press.button != PointerButton::Primary {
        return;
    }
    focus.set(ui.viewport, FocusCause::Navigated);
    selected.0 = Some(entry);
}

/// The cells one table row is painted into, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct RowCells<'w, 's> {
    /// The virtual rows and what each is currently bound to.
    rows: Query<
        'w,
        's,
        (
            Entity,
            Ref<'static, VirtualRow>,
            &'static ChildOf,
            &'static TableRowCells,
            &'static mut BoundAnimation,
        ),
    >,
    /// Each row's selection class. `Without<Text>` keeps it disjoint from the
    /// cell texts' own class lists below (Bevy's B0001 otherwise).
    classes: Query<'w, 's, &'static mut ClassList, Without<Text>>,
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
}

/// Bind each pooled row to the record it now presents.
fn bind_explorer_rows(
    view: Res<ExplorerView>,
    selected: Res<SelectedAnimation>,
    ui: Option<Res<ExplorerUi>>,
    translator: Translator,
    mut table: RowCells,
) {
    let Some(ui) = ui else {
        return;
    };
    let refresh_all = view.is_changed() || selected.is_changed();
    let texts = RowTexts {
        still_playing: translator.get("animation-explorer-still-playing"),
        unknown_priority: translator.get("animation-explorer-unknown-priority"),
    };
    let ago = |seconds: u64| {
        translator.format(
            "animation-explorer-seconds-ago",
            &TransArgs::new().int("seconds", i64::try_from(seconds).unwrap_or(i64::MAX)),
        )
    };
    for (row_entity, row, child_of, cells, mut bound) in &mut table.rows {
        if child_of.parent() != ui.viewport {
            continue;
        }
        if !refresh_all && !row.is_changed() {
            continue;
        }
        let data = row.index.and_then(|index| view.rows.get(index));
        bound.0 = data.map(|data| data.entry);
        let Some(data) = data else {
            for column in 0..EXPLORER_TABLE.columns.len() {
                if let Some(cell) = cells.cell(column) {
                    set_table_cell(&mut table.texts, cell, "", LABEL_COLOR);
                }
            }
            continue;
        };
        for (column, value, color) in row_values(data, &texts, ago) {
            if let Some(cell) = cells.cell(column) {
                set_table_cell(&mut table.texts, cell, &value, color);
            }
        }
        if let Ok(mut classes) = table.classes.get_mut(row_entity) {
            set_state_class(&mut classes, SELECTED_CLASS, selected.0 == Some(data.entry));
        }
    }
}

// --- Gallery specimen -----------------------------------------------------

/// The Animation Explorer's gallery / `ui_test` specimen: the live content,
/// built by the same `spawn_explorer_content` the floater is, with the table
/// filled from sample rows through the live cell mapping (`row_values`) in
/// the table's default order. The first row is shown selected.
pub fn spawn_explorer_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: sl_viewer_ui_core::ui_element::ElementCx,
) -> Entity {
    let ui = spawn_explorer_content(commands, parent, cx.font_size, false);
    let table = SpecimenTable {
        root: ui.table,
        viewport: ui.viewport,
    };
    let mut rows = specimen_rows(cx);
    let keys: Vec<(&str, bool)> = EXPLORER_TABLE
        .default_sort
        .iter()
        .filter_map(|key| {
            EXPLORER_TABLE
                .columns
                .get(key.column)
                .map(|column| (column.token, key.ascending))
        })
        .collect();
    sort_rows(&mut rows, &keys);
    let texts = RowTexts {
        still_playing: cx.text("Still playing"),
        unknown_priority: cx.text("unknown"),
    };
    let values: Vec<Vec<(String, Color)>> = rows
        .iter()
        .map(|data| {
            let mut cells = vec![(String::new(), LABEL_COLOR); EXPLORER_TABLE.columns.len()];
            for (column, value, color) in row_values(data, &texts, |seconds| {
                cx.text(&format!("{seconds} seconds ago"))
            }) {
                if let Some(cell) = cells.get_mut(column) {
                    *cell = (value, color);
                }
            }
            cells
        })
        .collect();
    let bound = spawn_specimen_table_rows(commands, table, &EXPLORER_TABLE, &values);
    for (index, (data, (row, _cells))) in rows.iter().zip(&bound).enumerate() {
        commands
            .entity(*row)
            .insert(BoundAnimation(Some(data.entry)))
            .entry::<ClassList>()
            .and_modify(move |mut classes| {
                set_state_class(&mut classes, SELECTED_CLASS, index == 0);
            });
    }
    parent
}

/// A fixed sample of rows — an object still playing, the own avatar, an object
/// whose name has not arrived and an older stopped one; no real residents' or
/// objects' names.
fn specimen_rows(cx: sl_viewer_ui_core::ui_element::ElementCx) -> Vec<ExplorerRow> {
    [
        (
            1_u128,
            PlayedBy::Object(cx.text("Dance Ball")),
            true,
            3,
            Some(4),
        ),
        (
            2,
            PlayedBy::Avatar(cx.text("Sample Resident")),
            true,
            12,
            Some(3),
        ),
        (
            3,
            PlayedBy::Unnamed(Uuid::from_u128(0x5eed)),
            false,
            47,
            None,
        ),
        (
            4,
            PlayedBy::Object(cx.text("Greeter Mat")),
            false,
            95,
            Some(2),
        ),
    ]
    .into_iter()
    .map(
        |(id, played_by, playing, seconds_ago, priority)| ExplorerRow {
            entry: RecentAnimation {
                animation: Uuid::from_u128(0xa41a_0000_0000_4000_8000_0000_0000_0000 | id),
                played_by: Uuid::from_u128(0x0b1e_0000_0000_4000_8000_0000_0000_0000 | id),
                at: Duration::from_secs(1_000_u64.saturating_sub(seconds_ago)),
            },
            played_by,
            playing,
            seconds_ago,
            priority,
        },
    )
    .collect()
}

#[cfg(test)]
mod tests {
    use core::time::Duration;

    use super::{
        ALL_PERMISSIONS, ActionPlan, AnimationExplorerRequest, AnimationSourceNames,
        ExplorerAction, MAX_RECENT_ANIMATIONS, PlayedBy, RecentAnimation, RecentAnimations,
        RowTexts, explorer_rows, plan_action, played_by, row_values, sort_rows,
    };
    use pretty_assertions::{assert_eq, assert_ne};
    use sl_client_bevy::Uuid;
    use sl_viewer_world_api::AvatarState;

    /// The own agent.
    fn own() -> Uuid {
        Uuid::from_u128(0xA1)
    }

    /// A scripted object.
    fn ball() -> Uuid {
        Uuid::from_u128(0xBA11)
    }

    /// A dance.
    fn dance() -> Uuid {
        Uuid::from_u128(0xDA)
    }

    /// A wave.
    fn wave() -> Uuid {
        Uuid::from_u128(0x3A)
    }

    /// `seconds` on the session clock.
    const fn at(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    /// The `(animation, source)` pairs of the record, oldest first.
    fn recorded(recent: &RecentAnimations) -> Vec<(Uuid, Uuid, u64)> {
        recent
            .entries()
            .map(|entry| (entry.animation, entry.played_by, entry.at.as_secs()))
            .collect()
    }

    /// **A pair is recorded once, when it first appears**, and again only
    /// after a statement without it — re-listing it in the next statement (a
    /// changed set elsewhere, a resend) is not a new start.
    #[test]
    fn a_pair_is_recorded_when_it_first_appears() {
        let mut recent = RecentAnimations::default();
        recent.observe(own(), [(dance(), ball())], at(1), false);
        recent.observe(own(), [(dance(), ball()), (wave(), ball())], at(2), false);
        recent.observe(own(), [(wave(), ball())], at(3), false);
        recent.observe(own(), [(wave(), ball()), (dance(), ball())], at(4), false);
        assert_eq!(
            recorded(&recent),
            vec![
                (dance(), ball(), 1),
                (wave(), ball(), 2),
                (dance(), ball(), 4)
            ]
        );
        assert!(recent.is_playing(ball(), dance()));
        recent.observe(own(), [], at(5), false);
        assert!(!recent.is_playing(ball(), dance()));
    }

    /// **The own avatar's starts are recorded only while the window is
    /// open**, but count as playing either way; a nil source is no source.
    #[test]
    fn own_starts_are_recorded_only_while_the_window_is_open() {
        let mut recent = RecentAnimations::default();
        recent.observe(
            own(),
            [(wave(), own()), (dance(), Uuid::nil())],
            at(1),
            false,
        );
        assert_eq!(recorded(&recent), vec![]);
        assert!(recent.is_playing(own(), wave()));
        recent.observe(own(), [], at(2), true);
        recent.observe(own(), [(wave(), own())], at(3), true);
        assert_eq!(recorded(&recent), vec![(wave(), own(), 3)]);
    }

    /// The record keeps the newest hundred.
    #[test]
    fn the_record_keeps_the_newest_hundred() {
        let mut recent = RecentAnimations::default();
        for index in 0..=u128::try_from(MAX_RECENT_ANIMATIONS).unwrap_or(100) {
            recent.observe(
                own(),
                [(Uuid::from_u128(0x1000 + index), ball())],
                at(u64::try_from(index).unwrap_or(0)),
                false,
            );
        }
        let entries = recorded(&recent);
        assert_eq!(entries.len(), MAX_RECENT_ANIMATIONS);
        assert_eq!(entries.first().map(|entry| entry.2), Some(1));
    }

    /// The revision moves on a recorded start and on a change of what plays,
    /// and not on a repeated statement.
    #[test]
    fn the_revision_moves_only_on_a_change() {
        let mut recent = RecentAnimations::default();
        recent.observe(own(), [(dance(), ball())], at(1), false);
        let first = recent.revision();
        recent.observe(own(), [(dance(), ball())], at(2), false);
        assert_eq!(recent.revision(), first);
        recent.observe(own(), [], at(3), false);
        assert_ne!(recent.revision(), first);
    }

    /// **Rows are newest first, say whether they still play, and leave out
    /// the own avatar's when asked.**
    #[test]
    fn rows_are_newest_first_and_hide_the_own_on_request() {
        let mut recent = RecentAnimations::default();
        recent.observe(own(), [(wave(), own())], at(10), true);
        recent.observe(own(), [(wave(), own()), (dance(), ball())], at(20), true);
        recent.observe(own(), [(dance(), ball())], at(25), true);
        let describe = |entry: &RecentAnimation| (PlayedBy::Unnamed(entry.played_by), None);
        let rows = explorer_rows(&recent, Some(own()), false, at(30), describe);
        assert_eq!(
            rows.iter()
                .map(|row| (row.entry.animation, row.playing, row.seconds_ago))
                .collect::<Vec<_>>(),
            vec![(dance(), true, 10), (wave(), false, 20)]
        );
        let rows = explorer_rows(&recent, Some(own()), true, at(30), describe);
        assert_eq!(
            rows.iter()
                .map(|row| row.entry.animation)
                .collect::<Vec<_>>(),
            vec![dance()]
        );
    }

    /// The Played column says "Still playing" or how long ago it started, and
    /// an undecoded priority is "unknown".
    #[test]
    fn the_cells_say_what_plays_and_its_priority() {
        let mut recent = RecentAnimations::default();
        recent.observe(own(), [(dance(), ball()), (wave(), ball())], at(0), false);
        recent.observe(own(), [(dance(), ball())], at(1), false);
        let rows = explorer_rows(&recent, Some(own()), false, at(42), |entry| {
            (
                PlayedBy::Object("Dance Ball".to_owned()),
                (entry.animation == dance()).then_some(4),
            )
        });
        let texts = RowTexts {
            still_playing: "Still playing".to_owned(),
            unknown_priority: "unknown".to_owned(),
        };
        let cells: Vec<Vec<String>> = rows
            .iter()
            .map(|row| {
                row_values(row, &texts, |seconds| format!("{seconds} seconds ago"))
                    .into_iter()
                    .map(|(_column, value, _color)| value)
                    .collect()
            })
            .collect();
        assert_eq!(
            cells,
            vec![
                // Both started at 0; the wave was listed after the dance, so it
                // is the newer row.
                vec!["Dance Ball", "42 seconds ago", "unknown"],
                vec!["Dance Ball", "Still playing", "4"],
            ]
        );
    }

    /// Each sort key orders its own column.
    #[test]
    fn sort_keys_order_their_column() {
        let mut recent = RecentAnimations::default();
        recent.observe(own(), [(dance(), ball())], at(1), false);
        recent.observe(own(), [(dance(), ball()), (wave(), own())], at(2), true);
        let mut rows = explorer_rows(&recent, Some(own()), false, at(3), |entry| {
            if entry.played_by == own() {
                (PlayedBy::Avatar("Zed".to_owned()), Some(1))
            } else {
                (PlayedBy::Object("alpha".to_owned()), Some(5))
            }
        });
        sort_rows(&mut rows, &[("played", true)]);
        assert_eq!(
            rows.iter()
                .map(|row| row.entry.animation)
                .collect::<Vec<_>>(),
            vec![dance(), wave()]
        );
        sort_rows(&mut rows, &[("priority", true)]);
        assert_eq!(
            rows.iter().map(|row| row.priority).collect::<Vec<_>>(),
            vec![Some(1), Some(5)]
        );
        sort_rows(&mut rows, &[("played_by", true)]);
        assert_eq!(
            rows.iter()
                .map(|row| row.played_by.label())
                .collect::<Vec<_>>(),
            vec!["alpha", "Zed"]
        );
    }

    /// A source is named as an avatar when it is the own agent, by the name
    /// an answer brought for an object it asked about, and by its id until
    /// then; an answer nobody asked for is not filed.
    #[test]
    fn sources_are_named_by_kind() {
        let avatars = AvatarState::default();
        let mut names = AnimationSourceNames::default();
        assert!(matches!(
            played_by(own(), Some(own()), &avatars, &names),
            PlayedBy::Avatar(_)
        ));
        assert_eq!(
            played_by(ball(), Some(own()), &avatars, &names),
            PlayedBy::Unnamed(ball())
        );
        names.answer(ball(), "Dance Ball");
        assert_eq!(
            played_by(ball(), Some(own()), &avatars, &names),
            PlayedBy::Unnamed(ball()),
            "an answer nobody asked for"
        );
        assert!(names.take_request(ball()));
        assert!(!names.take_request(ball()), "asked once");
        names.answer(ball(), "Dance Ball");
        assert_eq!(
            played_by(ball(), Some(own()), &avatars, &names),
            PlayedBy::Object("Dance Ball".to_owned())
        );
        assert_eq!(
            PlayedBy::Unnamed(ball()).label(),
            ball().to_string(),
            "an unnamed source shows its id"
        );
    }

    /// **Stop stops; Stop and Revoke also revokes every permission of the
    /// source, but never of the own avatar; Blacklist also files the asset
    /// under the source's name.**
    #[test]
    fn each_action_plans_its_messages() {
        let entry = |played_by| RecentAnimation {
            animation: dance(),
            played_by,
            at: at(1),
        };
        let plan = |action, played_by| {
            plan_action(
                &AnimationExplorerRequest {
                    action,
                    entry: entry(played_by),
                },
                own(),
                "Dance Ball".to_owned(),
            )
        };
        let stop = ActionPlan {
            stop_locally: dance(),
            stop: dance(),
            revoke: None,
            blacklist: None,
        };
        assert_eq!(plan(ExplorerAction::Stop, ball()), stop);
        assert_eq!(
            plan(ExplorerAction::StopAndRevoke, ball()),
            ActionPlan {
                revoke: Some(ball()),
                ..stop.clone()
            }
        );
        assert_eq!(plan(ExplorerAction::StopAndRevoke, own()), stop);
        assert_eq!(
            plan(ExplorerAction::Blacklist, ball()),
            ActionPlan {
                blacklist: Some((dance(), "Dance Ball".to_owned())),
                ..stop
            }
        );
        assert_eq!(ALL_PERMISSIONS.0, -1, "every bit, 0xFFFFFFFF on the wire");
    }
}
