//! The **Conversations floater** (`viewer-social-im-conversations`): one window
//! that hosts every text conversation — nearby (local) chat, one-to-one instant
//! messages, group chats and ad-hoc conferences — as a set of **vertical tabs**
//! down the leading edge, each fronting a transcript pane and its own chat input.
//!
//! # The strip is the shared widget's; the panes are this module's
//!
//! Conversations are **dynamic** — a tab appears the moment a new IM / group /
//! conference message (or invitation) arrives and lives for the session (or until
//! its close button ends it). The strip is a [`DynamicTabStrip`], the tab
//! widget's form for exactly that: a tab is added when a conversation opens
//! and removed when it closes, each button carrying its `ConversationTab`
//! key, and its selected, refused and attention looks are the skin's. The
//! panes stay this module's, one per conversation with its own input, because
//! a strip whose tabs come and go has no fixed panel set to switch. The
//! strip's resizable width and its divider are the widget's too, so the split
//! is a **draggable, persisted** divider for free (`crate::floater_persist`
//! saves it per host floater). The Nearby Chat tab is always present and
//! cannot be closed (the reference viewer's arrangement).
//!
//! Which tab is active has two writers — a click or arrow key on the strip,
//! and the model selecting a conversation for itself (an IM opened from a
//! profile). `follow_strip_selection` carries the first into the model and
//! `refresh_conversations` the second onto the strip; each writes only on a
//! real difference, so neither echoes the other.
//!
//! # The model is pure; the ECS is a mirror of it
//!
//! [`ConversationModel`] is a plain, unit-tested resource: the ordered list of
//! conversations, each with a bounded transcript, an unread count, who is typing,
//! and a revision stamp, plus the name caches that
//! resolve a peer / group / conference to a readable tab title. It is fed **only**
//! from the [`SlEvent`] stream (the viewer never reaches into the session),
//! mirroring `crate::chat`'s overlay but keyed per conversation.
//!
//! A **resident's** name is the one thing the model does *not* cache: it lives
//! in the shared avatar cache ([`crate::world_api::AvatarState`]), which every
//! other surface reads, so a tab shows the same pseudonym / display name a name
//! tag does. The model contributes to that cache instead — the sender names the
//! wire stamps on messages and invitations — and asks it for the name of any
//! one-to-one peer it cannot name yet (`request_conversation_names`), which
//! is what titles a conversation *we* opened from a profile or a radar row
//! rather than one the peer happened to speak in first.
//! `ConversationsUi` is the parallel ECS side: the floater entities and one
//! `ConversationView` per model entry, spawned lazily as entries appear and
//! despawned when they close.
//!
//! # Which input widget fronts which tab
//!
//! The Nearby tab plugs in the **local-chat-input** widget
//! ([`crate::local_chat_input`]) — it carries the whisper/say/shout box, `/N`
//! channel routing and the `/command` registry that only make sense for local
//! chat — while every IM / group / conference tab plugs in the plain
//! **chat-input** widget ([`crate::chat_input`]): an IM has no channel or shout,
//! so its `Enter` maps straight to the session's IM / group / conference send.
//!
//! # Attention, not intrusion
//!
//! A new message to a conversation you are not looking at raises an **unread**
//! badge on its tab and makes the tab (when the window is open) and the toolbar
//! Conversations button (when it is closed) **flash** — but the window is never
//! popped open over what you are doing. Selecting the tab clears its unread;
//! showing the window ends the toolbar flash. Which lines raise which cue
//! (`LineCue`) and the switches over them are
//! [`crate::incoming_im`]'s.
//!
//! Reference (Firestorm, read-only): `llfloaterimcontainer`, `llfloaterimsession`,
//! `llconversationview`, `fsfloaternearbychat`. The friends and group **lists**
//! the reference also hangs off this floater are separate, already-existing tasks
//! and are deliberately not built here.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::skin_palette::SkinPalette;
use bevy::ecs::system::SystemParam;
use bevy::input::mouse::{AccumulatedMouseScroll, MouseScrollUnit};
use bevy::prelude::*;
use bevy::ui_widgets::Activate;
use sl_automation_proto::{
    ChatKind, ConversationReadout, ConversationRef, SpeakerKind, TranscriptLine as ReadoutLine,
};
use sl_client_bevy::{
    AgentKey, ChatAudible, ChatSessionKind, ChatSource, ChatType, Command, GroupKey, ImDialog,
    ImSessionId, InviteChannel, MessageCursor, ObjectKey, SlCommand, SlEvent, SlIdentity,
    SlSessionEvent, Uuid, chat_text_muted,
};

use crate::chat_input::{ChatInputSpec, ChatInputSubmit, spawn_chat_input};
use crate::floater::{
    DeferredFloaterContent, Floater, FloaterCaps, FloaterHandle, FloaterSpec, spawn_floater,
};
use crate::i18n::{TransArgs, Translator};
use crate::intents::{
    AvatarPicked, ConversationKey, OpenAvatarPicker, OpenConversation, StartConference,
};
use crate::linkified_text::{LinkTextStyle, spawn_linkified_text};
use crate::local_chat_input::{LocalChatSubmit, spawn_local_chat_input};
use crate::skin::SkinChatBands;
use crate::skin::text_role;
use crate::skin::{ATTENTION_CLASS, set_state_class, set_state_class_on};
use crate::social::{MuteModel, short_id};
use crate::ui::BOTTOM_BAR_Z;
use crate::ui::BottomArea;
use crate::ui::{
    LogicalInset, LogicalPadding, LogicalRect, UiRoot, UiScaffoldSystems, column, row,
};
use crate::ui_font::UiFont;
use crate::ui_spawn::{self, ButtonKind, ButtonSpec, UiLabel};
use crate::ui_tab::{
    DEFAULT_ELLIPSIS, DynamicTabStrip, TAB_PANEL_CLASS, TabButton, TabCaption, TabHandle,
    TabPlacement, TabSpec, TabStrip, spawn_dynamic_tab_strip, spawn_tab_divider,
};
use crate::ui_text::set_node_text;
use crate::world_api::rlv::swallows_owner_say;
use crate::world_api::rlv_gate::{
    ImRecipient, OpenImSessions, RlvBlocked, RlvGate, RlvImDecision, RlvNotice, RlvRefusals,
    RlvSessionKind,
};
use crate::world_api::{ScriptChatRoute, script_chat_route};
use bevy_flair::style::components::ClassList;
use sl_viewer_chat::nearby_chat_bar::NearbyChatSender;
use sl_viewer_ui_core::glyph;
use sl_viewer_ui_core::scrollbar::{ScrollTarget, spawn_scrollbar};

/// The hosting floater's [`crate::floater::FloaterSpec::id`] — it also keys the
/// window's remembered geometry in [`crate::floater_persist`].
pub const CONVERSATIONS_FLOATER_ID: &str = "conversations";

/// The tab strip's element id — the key [`crate::floater_persist`] remembers the
/// strip / pane split width under.
const STRIP_ELEMENT: &str = "conversations-strip";

/// The most transcript lines kept per conversation in memory. Older lines scroll
/// off the top; the reference's recall window is comparable. A conversation's
/// full on-disk history (the chat-log transcript) is a separate paging concern.
const HISTORY_CAP: usize = 200;

/// How many persisted nearby-chat lines to recall from the on-disk transcript
/// ([`crate::chat_log`]) when the panel first loads after login — the scrollback of
/// previous conversation shown above the live lines, comparable to the reference
/// viewer's log-recall window. A single page today; older paging on scroll-to-top
/// is a follow-up.
const RECALL_LIMIT: usize = 100;

/// The vertical tab strip's starting width, in logical pixels — the draggable
/// divider adjusts it from here, and a stored split overrides it at seed time.
const STRIP_WIDTH: f32 = 150.0;

/// The floater's opening content-area size, in logical pixels (strip + panes).
const DEFAULT_SIZE: Vec2 = Vec2::new(560.0, 340.0);

/// The smallest the floater's content area may be dragged to, in logical pixels —
/// enough to keep the strip, a sliver of transcript and the input usable.
const MIN_SIZE: Vec2 = Vec2::new(360.0, 210.0);

/// The chrome / label font size, in logical pixels.
const CHROME_FONT_SIZE: f32 = 13.0;

/// The transcript font size, in logical pixels, at the medium
/// [`crate::world_api::SETTING_CHAT_FONT_SIZE`] step (and when no
/// settings are available).
const TRANSCRIPT_FONT_SIZE: f32 = 13.0;

/// The transcript font size for the stored font-size step: `0` small, `1`
/// medium, `2` large (an unknown step reads as medium). Two points below the
/// overlay's sizes, as the medium pair always was.
const fn transcript_font_size_for_step(step: u32) -> f32 {
    match step {
        0 => 11.0,
        2 => 15.0,
        _medium => TRANSCRIPT_FONT_SIZE,
    }
}

/// The stored font-size step (medium when no settings are available).
fn transcript_font_step(settings: Option<&crate::settings::ViewerSettings>) -> u32 {
    settings
        .and_then(|settings| {
            settings
                .store()
                .get_u32(crate::world_api::SETTING_CHAT_FONT_SIZE)
                .ok()
        })
        .unwrap_or(1)
}

/// One wheel notch's scroll distance, in logical pixels — matched to the gallery
/// and the virtual list so every scroll surface feels the same.
const LINE_SCROLL_PIXELS: f32 = 24.0;

/// A large scroll offset used to pin a transcript to its **bottom**; `bevy_ui`
/// clamps it to the real scrollable range at layout time, so any value past the
/// end lands on the last line.
const SCROLL_TO_BOTTOM: f32 = 1.0e6;

/// A tab's close glyph — chrome, so the muted role.
const CLOSE_GLYPH_COLOR: Color = SkinPalette::FALLBACK.text_muted;

/// The [`crate::intents::OpenAvatarPicker::field`] prefix the
/// add-participants button opens its picker under. The conversation's own key
/// is appended: one window holds a pane per conversation, and two panes sharing
/// a field name would share one picker and lose the first pane's request.
const ADD_PARTICIPANTS_REQUESTER: &str = "conversations-add-participants";

/// The panel area's background — the content shade the active tab shares. The
/// spawn-time value only: the area and the two buttons that occlude a
/// transcript line in its corner wear [`TAB_PANEL_CLASS`], so a skin that
/// retunes the selected tab's shade retunes the panel it merges into as well.
const PANEL_BACKGROUND: Color = Color::srgb(0.19, 0.23, 0.31);

/// The transcript scroll surface's background — a touch darker than the panel so
/// the scrollback reads as a sunken well.
const TRANSCRIPT_BACKGROUND: Color = Color::srgba(0.0, 0.0, 0.0, 0.25);

/// A transcript line's palette colour — the user-tunable chat colours of the
/// preferences colors & skins tab ([`crate::skin_colors`]): on the Nearby tab
/// by speaker (own / other avatar / object / system), on the IM tabs (direct,
/// group, conference) our own lines keep the self colour and everything else
/// takes the IM colour. A resident's line on either goes through the shared
/// chat colour chain from there (friend, blocked, Linden, contact set) when
/// `colors` is given.
fn transcript_line_color(
    key: ConversationKey,
    link: SpeakerLink,
    settings: Option<&crate::settings::ViewerSettings>,
    colors: Option<&sl_viewer_chat::chat_colors::ChatColorFacts>,
) -> Color {
    if let (SpeakerLink::Agent(agent), Some(colors)) = (link, colors) {
        let (base, im) = match key {
            ConversationKey::Nearby => (crate::skin_colors::SETTING_CHAT_OTHERS, false),
            _im_tab => (crate::skin_colors::SETTING_CHAT_IM, true),
        };
        return colors.resident(settings, base, agent, im);
    }
    let name = match (key, link) {
        (_, SpeakerLink::Own) => crate::skin_colors::SETTING_CHAT_SELF,
        (ConversationKey::Nearby, SpeakerLink::Agent(_)) => crate::skin_colors::SETTING_CHAT_OTHERS,
        (ConversationKey::Nearby, SpeakerLink::Object(_)) => {
            crate::skin_colors::SETTING_CHAT_OBJECTS
        }
        (ConversationKey::Nearby, SpeakerLink::None) => crate::skin_colors::SETTING_CHAT_SYSTEM,
        _im_tab => crate::skin_colors::SETTING_CHAT_IM,
    };
    crate::skin_colors::setting_color(settings, name)
}

/// The floater root's skin class — the `common.css` `.sk-conversations` rule
/// lands the transcript **band** colours here as a [`SkinChatBands`] shim
/// (grey local recall, muted-green server history, white live lines), which
/// [`refresh_conversations`] reads when it rebuilds a transcript pane.
const CONVERSATIONS_CLASS: &str = "sk-conversations";

/// The "X is typing…" line's colour — dim, so it reads as ephemeral status.
const TYPING_COLOR: Color = SkinPalette::FALLBACK.text_muted;

/// The dock host's leading (left, mirrored under RTL) inset from the window edge,
/// in logical pixels — flush to the corner like the nearby-chat bar.
const DOCK_INSET: f32 = 0.0;

/// The dock host's faint background — a hosted floater reads as docked (mirrors
/// the floater manager's shared `DefaultDockHost` fill). Invisible until a
/// floater docks into it, as the host content-sizes from empty.
const DOCK_HOST_BACKGROUND: Color = Color::srgba(0.06, 0.07, 0.10, 0.85);

/// The dock host's z-index — one above the bottom bar
/// ([`crate::ui::BOTTOM_BAR_Z`]). This host sits *against* that bar, so
/// a floater docked here (which shares its host's z-plane, see
/// [`crate::floater`]'s `dock`) must out-rank the bar or the bar swallows clicks on
/// the docked floater's bottom-most control — its chat input.
const DOCK_HOST_Z: i32 = BOTTOM_BAR_Z + 1;

/// The Fluent key for the Nearby Chat tab's title.
const NEARBY_TITLE_KEY: &str = "conversations-nearby";

/// The Fluent key for the title of an ad-hoc conference **we** started — the
/// reference's `conference-title` string, used until the grid names the session.
const CONFERENCE_TITLE_KEY: &str = "conversations-conference-title";

/// The Fluent key for the "our own line" speaker label in a transcript.
const YOU_LABEL_KEY: &str = "conversations-you";

/// The Fluent key for the "one person is typing" status (arg `name`).
const TYPING_ONE_KEY: &str = "conversations-typing-one";

/// The Fluent key for the "several people are typing" status.
const TYPING_MANY_KEY: &str = "conversations-typing-many";

// ---------------------------------------------------------------------------
// Pure model
// ---------------------------------------------------------------------------

/// The clickable identity of a transcript line's speaker — what the sender-name
/// link targets (`viewer-chat-sender-name-links`). An avatar name links to the
/// resident profile, an object name to the object inspector; our own lines and
/// system lines carry no link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SpeakerLink {
    /// Our own line (rendered as the localized "You", no link).
    Own,
    /// An avatar spoke — links to `secondlife:///app/agent/<id>/about`.
    Agent(AgentKey),
    /// An object spoke — links to `secondlife:///app/objectim/<id>?...`.
    Object(ObjectKey),
    /// A system / unknown speaker — no link.
    None,
}

/// One transcript line: who said it and what, plus whether it was **our own**
/// line (rendered with the localized "You" label rather than a stored name).
#[derive(Debug, Clone, PartialEq, Eq)]
struct TranscriptLine {
    /// Whether we sent this line (a local echo of an outbound message).
    own: bool,
    /// The remote speaker's display name (empty for our own lines).
    speaker: String,
    /// The clickable identity of the speaker, for the sender-name link.
    speaker_link: SpeakerLink,
    /// The message text.
    body: String,
    /// How a nearby-chat line was said (whisper, say, shout, an object's
    /// owner-say, …), or `None` for an instant message and a line recalled from
    /// a log, which does not record it.
    chat_type: Option<ChatType>,
    /// When the line was said, in Second Life Time, as the transcript shows it
    /// in front of the line ([`slt::line_stamp`](crate::slt::line_stamp)). A
    /// live line without one is stamped with its arrival when it is pushed.
    /// `None` for a recalled line whose log carries no time and date.
    stamp: Option<String>,
}

/// The stamp of a line the grid or the log says was said at `said`, a Unix
/// instant; `None` when neither says.
fn stamp_of(said: Option<u32>) -> Option<String> {
    said.map(|said| crate::slt::line_stamp(i64::from(said), crate::slt::now_unix()))
}

/// One conversation: its key, bounded transcript, unread count, who is currently
/// typing, and a revision stamp bumped on every
/// appended line (so the view knows when to re-render the transcript).
#[derive(Debug, Clone)]
struct Conversation {
    /// The conversation's identity.
    key: ConversationKey,
    /// The transcript, oldest at the front.
    lines: VecDeque<TranscriptLine>,
    /// Unread lines received while this was not the active conversation.
    unread: u32,
    /// Residents' lines that arrived while this conversation could not be seen
    /// — not the active tab, or the window closed — and have not been since:
    /// the reference's per-session `participant_unread`, which the window
    /// title's count ([`ConversationModel::unread_im_count`]) sums. Unlike
    /// [`unread`](Self::unread) it skips the grid's and the viewer's own lines
    /// and counts on the active tab while the window is closed.
    unseen: u32,
    /// Who is currently typing, id → display name (for the "X is typing…" line).
    typing: BTreeMap<AgentKey, String>,
    /// Persisted **recall** lines rendered *above* the live [`lines`](Self::lines),
    /// loaded once from the on-disk chat-log transcript so the panel opens on
    /// previous-session history (the reference viewer's "load previous
    /// conversation"). The Nearby tab loads it via
    /// [`ConversationModel::set_nearby_recall`]; a keyed tab via
    /// [`ConversationModel::set_recall`] when its one-shot
    /// [`request_keyed_recall`] query answers. Rendered in the recall band
    /// colour (grey). Not subject to the live [`HISTORY_CAP`] and never counted
    /// as unread.
    recall: Vec<TranscriptLine>,
    /// The **server-fetched session backlog** (`Event::SessionServerHistory`,
    /// group / conference tabs only): what was said in the session before this
    /// client was listening, rendered *between* the local
    /// [`recall`](Self::recall) and the live [`lines`](Self::lines) in the
    /// server-history band colour (muted green), de-duplicated against the
    /// recall band at render time ([`filter_server_band`]). Never counted as
    /// unread.
    server_history: Vec<TranscriptLine>,
    /// Bumped on each appended line; the view's last-rendered value is compared
    /// against it to avoid rebuilding an unchanged transcript node.
    revision: u64,
}

impl Conversation {
    /// A fresh, empty conversation for `key`.
    const fn new(key: ConversationKey) -> Self {
        Self {
            key,
            lines: VecDeque::new(),
            unread: 0,
            unseen: 0,
            typing: BTreeMap::new(),
            recall: Vec::new(),
            server_history: Vec::new(),
            revision: 0,
        }
    }
}

/// Every open conversation as automation reads it — the transcript the view
/// renders, not scraped from its text nodes — in tab order, Nearby first.
///
/// Only the live lines of this session are read: the recall band (an earlier
/// session's log) and a group's server backlog are history, not something the
/// session under test said. A line the grid echoed back from the own agent
/// (local chat) counts as own, like the one the view echoed itself.
///
/// A viewer's probe source (`sl_viewer_automation::ProbeSources`); empty in an
/// app with no conversation model.
pub fn conversation_readouts(world: &mut World) -> Vec<ConversationReadout> {
    let own = world
        .get_resource::<SlIdentity>()
        .and_then(|identity| identity.agent_id);
    world
        .get_resource::<ConversationModel>()
        .map_or_else(Vec::new, |model| {
            model
                .entries
                .iter()
                .map(|entry| ConversationReadout {
                    conversation: conversation_ref(entry.key),
                    unread: entry.unread,
                    lines: entry
                        .lines
                        .iter()
                        .map(|line| line_readout(line, own))
                        .collect(),
                })
                .collect()
        })
}

/// A conversation key in the automation vocabulary.
const fn conversation_ref(key: ConversationKey) -> ConversationRef {
    match key {
        ConversationKey::Nearby => ConversationRef::Nearby,
        ConversationKey::Direct(peer) => ConversationRef::Direct(peer.uuid()),
        ConversationKey::Group(group) => ConversationRef::Group(group.uuid()),
        ConversationKey::Conference(session) => ConversationRef::Conference(session.get()),
    }
}

/// One transcript line in the automation vocabulary; `own_agent` makes the
/// grid's echo of the own local chat an own line.
fn line_readout(line: &TranscriptLine, own_agent: Option<AgentKey>) -> ReadoutLine {
    let (speaker_id, speaker_kind) = match line.speaker_link {
        SpeakerLink::Own => (own_agent.map(|agent| agent.uuid()), SpeakerKind::Agent),
        SpeakerLink::Agent(agent) => (Some(agent.uuid()), SpeakerKind::Agent),
        SpeakerLink::Object(object) => (Some(object.uuid()), SpeakerKind::Object),
        SpeakerLink::None => (None, SpeakerKind::System),
    };
    let echoed = matches!(line.speaker_link, SpeakerLink::Agent(agent) if Some(agent) == own_agent);
    ReadoutLine {
        own: line.own || echoed,
        speaker: line.speaker.clone(),
        speaker_id,
        speaker_kind,
        chat_kind: line.chat_type.map(chat_kind),
        text: line.body.clone(),
    }
}

/// A chat type in the automation vocabulary.
const fn chat_kind(chat_type: ChatType) -> ChatKind {
    match chat_type {
        ChatType::Whisper => ChatKind::Whisper,
        ChatType::Normal => ChatKind::Normal,
        ChatType::Shout => ChatKind::Shout,
        ChatType::Region => ChatKind::Region,
        ChatType::Owner => ChatKind::Owner,
        ChatType::Direct => ChatKind::Direct,
        ChatType::DebugChannel => ChatKind::Debug,
        // The typing triggers never reach a transcript; an unnamed byte (and a
        // type added to the wire enum later) is kept as its byte.
        other => ChatKind::Other(other.to_u8()),
    }
}

/// A conversation's resolved tab title: the Nearby tab is localized at render
/// time, everything else carries its already-readable text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ConversationTitle {
    /// The Nearby Chat tab — render as the localized [`NEARBY_TITLE_KEY`].
    Nearby,
    /// A named conversation — a peer, group or conference name (or a short-id
    /// fallback until the real name is known).
    Named(String),
}

/// The pure conversation model: the ordered list, the active conversation, and
/// the name caches that resolve a key to a readable title. Fed only from the
/// event stream.
#[derive(Resource, Debug)]
pub struct ConversationModel {
    /// The conversations, in tab order — Nearby is always index 0.
    entries: Vec<Conversation>,
    /// The active conversation — keyed (not indexed) so removing a tab never
    /// aliases the selection onto a different conversation.
    active: ConversationKey,
    /// Resolved group names, harvested from membership / name / profile / invite
    /// events, for group tab titles.
    group_names: BTreeMap<GroupKey, String>,
    /// Resolved conference names, harvested from conference invites.
    conference_names: BTreeMap<ImSessionId, String>,
    /// The conversations a resident spoke in while the window was closed — the
    /// reference's `FSFloaterIMContainer::mFlashingSessions`, which is what
    /// makes the toolbar Conversations button ask for attention. Emptied when
    /// the window is shown, not when a tab is read: opening the window is
    /// having seen that something arrived.
    toolbar_flash: BTreeSet<ConversationKey>,
    /// Whether, and for which conversations, a resident's line may join
    /// [`Self::toolbar_flash`] — kept current by `sync_attention_policy`.
    attention: AttentionPolicy,
}

/// What decides whether a resident's line asks for the toolbar's attention:
/// the window being closed, the two reference toggles (`FSNotifyIMFlash` for
/// IM / group / conference lines, `FSNotifyNearbyChatFlash` for nearby chat)
/// and Do Not Disturb, under which the reference raises no cue at all
/// (`on_new_message`'s early return).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct AttentionPolicy {
    /// Whether the Conversations window is shown.
    pub(crate) window_shown: bool,
    /// Which lines flash the toolbar button.
    pub(crate) flashes: crate::incoming_im::ToolbarFlashToggles,
    /// Whether Do Not Disturb is on.
    pub(crate) do_not_disturb: bool,
}

/// Which attention cues a new transcript line raises.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LineCue {
    /// A resident's (or an object's) line: unread on a tab that is not the
    /// active one, and the toolbar button while the window is closed.
    Speaker,
    /// A line of the grid's or the viewer's own (a grid notice, an
    /// autoresponse note, an incoming-IM announcement): unread, but never the
    /// toolbar — the reference skips "toasting" anything not from a
    /// participant, and the toolbar flash sits behind that.
    Notice,
    /// A line that is only recorded: no unread, no toolbar. A friend's
    /// online / offline line while `FSIMChatFlashOnFriendStatusChange` is off.
    Recorded,
}

impl Default for ConversationModel {
    fn default() -> Self {
        Self {
            // Seed the always-present Nearby tab as the first, active conversation.
            entries: vec![Conversation::new(ConversationKey::Nearby)],
            active: ConversationKey::Nearby,
            group_names: BTreeMap::new(),
            conference_names: BTreeMap::new(),
            toolbar_flash: BTreeSet::new(),
            attention: AttentionPolicy::default(),
        }
    }
}

impl ConversationModel {
    /// The active conversation's key.
    const fn active_key(&self) -> ConversationKey {
        self.active
    }

    /// The index of `key`, or `None` if no such conversation exists yet.
    fn index_of(&self, key: ConversationKey) -> Option<usize> {
        self.entries.iter().position(|entry| entry.key == key)
    }

    /// The peers of every open one-to-one conversation — who the tab titles
    /// need names for.
    fn direct_peers(&self) -> impl Iterator<Item = AgentKey> + '_ {
        self.entries.iter().filter_map(|entry| match entry.key {
            ConversationKey::Direct(peer) => Some(peer),
            _other => None,
        })
    }

    /// Whether a conversation is open for `key` — the reference's
    /// `LLIMMgr::hasSession`, which the presence auto-reply
    /// ([`crate::presence`]) consults so a resident is answered once per
    /// conversation rather than once per line.
    pub(crate) fn has_conversation(&self, key: ConversationKey) -> bool {
        self.index_of(key).is_some()
    }

    /// Opens `key`'s conversation, for another module's tests.
    #[cfg(test)]
    pub(crate) fn open_for_test(&mut self, key: ConversationKey) {
        self.ensure(key);
    }

    /// A resident's line from `peer` in their one-to-one conversation, for
    /// another module's tests.
    #[cfg(test)]
    pub(crate) fn push_direct_for_test(&mut self, peer: AgentKey) {
        self.push_remote(ConversationKey::Direct(peer), peer, "Avatar Test", "hi");
    }

    /// The index of `key`, creating the conversation (appended after the existing
    /// tabs) if it does not exist. Nearby is always present, so only IM / group /
    /// conference keys are ever created here.
    fn ensure(&mut self, key: ConversationKey) -> usize {
        if let Some(index) = self.index_of(key) {
            return index;
        }
        self.entries.push(Conversation::new(key));
        self.entries.len().saturating_sub(1)
    }

    /// Records a group's display name (ignoring empty names).
    fn note_group_name(&mut self, id: GroupKey, name: &str) {
        if !name.is_empty() {
            self.group_names.insert(id, name.to_owned());
        }
    }

    /// Records a conference's display name (ignoring empty names).
    fn note_conference_name(&mut self, id: ImSessionId, name: &str) {
        if !name.is_empty() {
            self.conference_names.insert(id, name.to_owned());
        }
    }

    /// Empty the Nearby transcript, the recalled history above it included —
    /// the chat bar's `clrchat` (`FSFloaterNearbyChat::clearChatHistory`).
    fn clear_nearby(&mut self) {
        let index = self.ensure(ConversationKey::Nearby);
        if let Some(entry) = self.entries.get_mut(index) {
            entry.lines.clear();
            entry.recall.clear();
            entry.unread = 0;
            entry.revision = entry.revision.wrapping_add(1);
        }
    }

    /// Appends a line to `key`'s transcript (creating the conversation if new),
    /// bumping its revision and raising the attention cues `cue` asks for — an
    /// own line raises none. A line that says no time was said now.
    fn push_line(&mut self, key: ConversationKey, mut line: TranscriptLine, cue: LineCue) {
        if line.stamp.is_none() {
            let now = crate::slt::now_unix();
            line.stamp = Some(crate::slt::line_stamp(now, now));
        }
        let active = self.active;
        let seen = key == active && self.attention.window_shown;
        let index = self.ensure(key);
        let is_own = line.own;
        if let Some(entry) = self.entries.get_mut(index) {
            entry.lines.push_back(line);
            while entry.lines.len() > HISTORY_CAP {
                entry.lines.pop_front();
            }
            entry.revision = entry.revision.wrapping_add(1);
            if !is_own && cue != LineCue::Recorded && key != active {
                entry.unread = entry.unread.saturating_add(1);
            }
            if !is_own && cue == LineCue::Speaker && !key.is_nearby() && !seen {
                entry.unseen = entry.unseen.saturating_add(1);
            }
        }
        if !is_own && cue == LineCue::Speaker && self.flashes_toolbar(key) {
            self.toolbar_flash.insert(key);
        }
    }

    /// Whether a resident's line in `key` asks for the toolbar's attention
    /// under the current [`AttentionPolicy`].
    const fn flashes_toolbar(&self, key: ConversationKey) -> bool {
        let policy = self.attention;
        !policy.window_shown
            && !policy.do_not_disturb
            && if key.is_nearby() {
                policy.flashes.nearby
            } else {
                policy.flashes.ims
            }
    }

    /// Takes the current [`AttentionPolicy`]; showing the window empties the
    /// toolbar cue, as the reference's `FSFloaterIMContainer::setVisible` does,
    /// and counts the active conversation as seen.
    pub(crate) fn set_attention_policy(&mut self, policy: AttentionPolicy) {
        if policy.window_shown {
            self.toolbar_flash.clear();
            let active = self.active;
            if let Some(entry) = self.entries.iter_mut().find(|entry| entry.key == active) {
                entry.unseen = 0;
            }
        }
        self.attention = policy;
    }

    /// The current [`AttentionPolicy`].
    pub(crate) const fn attention_policy(&self) -> AttentionPolicy {
        self.attention
    }

    /// A remote speaker's line for `key`, said now.
    fn push_remote(
        &mut self,
        key: ConversationKey,
        speaker_id: AgentKey,
        speaker: &str,
        body: &str,
    ) {
        self.push_remote_said(key, speaker_id, speaker, body, None);
    }

    /// A remote speaker's line for `key` (also clears that speaker's typing
    /// flag), `said` at the time the grid states, as it does for a message
    /// kept while we were offline, or now where it states none.
    fn push_remote_said(
        &mut self,
        key: ConversationKey,
        speaker_id: AgentKey,
        speaker: &str,
        body: &str,
        said: Option<u32>,
    ) {
        self.push_line(
            key,
            TranscriptLine {
                own: false,
                speaker: speaker.to_owned(),
                speaker_link: SpeakerLink::Agent(speaker_id),
                body: body.to_owned(),
                chat_type: None,
                stamp: stamp_of(said),
            },
            LineCue::Speaker,
        );
        self.clear_typing(key, speaker_id);
    }

    /// A line of the grid's own for `key`, under the name the grid signed it
    /// with: it links to nobody, and clears nobody's typing flag.
    fn push_notice(&mut self, key: ConversationKey, signed: &str, body: &str) {
        self.push_line(
            key,
            TranscriptLine {
                own: false,
                speaker: signed.to_owned(),
                speaker_link: SpeakerLink::None,
                body: body.to_owned(),
                chat_type: None,
                stamp: None,
            },
            LineCue::Notice,
        );
    }

    /// A remote nearby-chat line, whose speaker is an avatar or an in-world object
    /// (from the chat message's [`ChatSource`]) — so the sender name links to the
    /// right profile / inspector. It clears no typing flag (a nearby speaker's
    /// typed id is not always held).
    ///
    /// A line from `own_agent` is the grid's echo of what the agent itself
    /// said: it stays linked to the agent's profile and keeps its name, but is
    /// an own line — drawn in the self colour, as the reference colours any
    /// line from the agent (`LLViewerChat::getChatColor`).
    fn push_nearby(
        &mut self,
        speaker: &str,
        source: &ChatSource,
        chat_type: ChatType,
        body: &str,
        own_agent: Option<AgentKey>,
    ) {
        let own = matches!(source, ChatSource::Agent(agent) if Some(*agent) == own_agent);
        self.push_line(
            ConversationKey::Nearby,
            TranscriptLine {
                own,
                speaker: speaker.to_owned(),
                speaker_link: match source {
                    ChatSource::Agent(agent) => SpeakerLink::Agent(*agent),
                    ChatSource::Object(object) => SpeakerLink::Object(*object),
                    ChatSource::System | ChatSource::Unknown { .. } => SpeakerLink::None,
                },
                body: body.to_owned(),
                chat_type: Some(chat_type),
                stamp: None,
            },
            LineCue::Speaker,
        );
    }

    /// Our own outbound line for `key` (the local echo the grid does not send
    /// back for IM / group / conference).
    fn push_own(&mut self, key: ConversationKey, body: &str) {
        self.push_line(
            key,
            TranscriptLine {
                own: true,
                speaker: String::new(),
                speaker_link: SpeakerLink::Own,
                body: body.to_owned(),
                chat_type: None,
                stamp: None,
            },
            LineCue::Speaker,
        );
    }

    /// The number of **live** nearby-chat lines currently held — what the recall
    /// query must skip (`already_shown`) so it only surfaces persisted history
    /// *older* than the live tail already on screen.
    fn nearby_live_len(&self) -> usize {
        self.index_of(ConversationKey::Nearby)
            .and_then(|index| self.entries.get(index))
            .map_or(0, |entry| entry.lines.len())
    }

    /// Replace `key`'s **recall** lines (the persisted history rendered above
    /// the live transcript) and bump its revision so the view re-renders. A
    /// no-op for a conversation that does not exist — recall never opens a tab.
    fn set_recall(&mut self, key: ConversationKey, lines: Vec<TranscriptLine>) {
        if let Some(index) = self.index_of(key)
            && let Some(entry) = self.entries.get_mut(index)
        {
            entry.recall = lines;
            entry.revision = entry.revision.wrapping_add(1);
        }
    }

    /// Replace the Nearby tab's **recall** lines (see [`Self::set_recall`]).
    fn set_nearby_recall(&mut self, lines: Vec<TranscriptLine>) {
        self.set_recall(ConversationKey::Nearby, lines);
    }

    /// Replace `key`'s **server-history** lines (the server-fetched session
    /// backlog rendered between recall and the live lines) and bump its
    /// revision. A no-op for a conversation that does not exist — the backlog
    /// never opens a tab (its session opened the tab already; a tab the user
    /// closed stays closed).
    fn set_server_history(&mut self, key: ConversationKey, lines: Vec<TranscriptLine>) {
        if let Some(index) = self.index_of(key)
            && let Some(entry) = self.entries.get_mut(index)
        {
            entry.server_history = lines;
            entry.revision = entry.revision.wrapping_add(1);
        }
    }

    /// Sets or clears a typist for `key`. A typing notification updates an
    /// existing conversation (and Nearby, which always exists); it opens a new
    /// one-to-one IM only when `opens_direct` — the reference's
    /// `FSAnnounceIncomingIM`, off by default, without which a typist is just
    /// not shown until their message arrives (`LLIMMgr::processIMTypingCore`
    /// finds no floater). A stop just clears the flag.
    fn set_typing(
        &mut self,
        key: ConversationKey,
        agent: AgentKey,
        name: &str,
        typing: bool,
        opens_direct: bool,
    ) {
        if typing {
            if key.is_nearby()
                || (opens_direct && matches!(key, ConversationKey::Direct(_)))
                || self.index_of(key).is_some()
            {
                let index = self.ensure(key);
                if let Some(entry) = self.entries.get_mut(index) {
                    entry.typing.insert(agent, name.to_owned());
                }
            }
        } else {
            self.clear_typing(key, agent);
        }
    }

    /// Clears `agent` from `key`'s typing set, if present.
    fn clear_typing(&mut self, key: ConversationKey, agent: AgentKey) {
        if let Some(index) = self.index_of(key)
            && let Some(entry) = self.entries.get_mut(index)
        {
            entry.typing.remove(&agent);
        }
    }

    /// Makes `key`'s conversation the active one and clears its unread count
    /// (and, with the window shown, what the window title counts of it). A
    /// no-op if there is no such conversation.
    fn select(&mut self, key: ConversationKey) {
        let shown = self.attention.window_shown;
        if let Some(index) = self.index_of(key) {
            self.active = key;
            if let Some(entry) = self.entries.get_mut(index) {
                entry.unread = 0;
                if shown {
                    entry.unseen = 0;
                }
            }
        }
    }

    /// Moves a conversation from one key to another, keeping its transcript,
    /// unread count and active-ness — how a conference we started under the
    /// session id *we* minted follows the grid's answer onto the id the session
    /// really has ([`SlSessionEvent::ChatSessionStarted`]).
    ///
    /// It also moves a group conversation that was opened as a conference
    /// because its first line beat the membership list
    /// ([`SlSessionEvent::ChatSessionMovedToGroup`]).
    ///
    /// If a conversation already exists under `to` (the invitation to our own
    /// conference outran the start reply), the two are merged into it rather
    /// than left as two tabs for one session. Returns whether anything moved,
    /// so the caller knows to drop the stale view.
    fn rekey(&mut self, from: ConversationKey, to: ConversationKey) -> bool {
        if from == to || from.is_nearby() || to.is_nearby() {
            return false;
        }
        let Some(index) = self.index_of(from) else {
            return false;
        };
        let moved = self.entries.remove(index);
        match self.index_of(to) {
            Some(existing) => {
                if let Some(entry) = self.entries.get_mut(existing) {
                    // The moved conversation began first in both cases that
                    // move one (our own conference's first lines, a group line
                    // filed as a conference), so its lines go in front.
                    let later = std::mem::replace(&mut entry.lines, moved.lines);
                    entry.lines.extend(later);
                    while entry.lines.len() > HISTORY_CAP {
                        entry.lines.pop_front();
                    }
                    entry.unread = entry.unread.saturating_add(moved.unread);
                    entry.unseen = entry.unseen.saturating_add(moved.unseen);
                    entry.revision = entry.revision.wrapping_add(1);
                }
            }
            None => self.entries.push(Conversation { key: to, ..moved }),
        }
        if self.active == from {
            self.active = to;
        }
        if self.toolbar_flash.remove(&from) {
            self.toolbar_flash.insert(to);
        }
        true
    }

    /// Removes `key`'s conversation (never the Nearby tab). If it was active, the
    /// selection falls back to Nearby. Returns whether anything was removed.
    fn close(&mut self, key: ConversationKey) -> bool {
        if key.is_nearby() {
            return false;
        }
        let Some(index) = self.index_of(key) else {
            return false;
        };
        self.entries.remove(index);
        if self.active == key {
            self.active = ConversationKey::Nearby;
        }
        // A closed conversation stops asking for attention
        // (`FSFloaterIMContainer::removeFloater`).
        self.toolbar_flash.remove(&key);
        true
    }

    /// The resolved tab title for `key`, from the name caches, with a short-id
    /// fallback until the real name is known.
    fn title(&self, key: ConversationKey) -> ConversationTitle {
        match key {
            ConversationKey::Nearby => ConversationTitle::Nearby,
            // A resident's name lives in the one shared cache
            // ([`crate::world_api::AvatarState`]), not here: the model would
            // otherwise be a second, poorer copy of it. What the model can say
            // is the placeholder to show while nothing is known — the view
            // resolves the name over the top.
            ConversationKey::Direct(id) => ConversationTitle::Named(short_id(id.uuid())),
            ConversationKey::Group(id) => ConversationTitle::Named(
                self.group_names
                    .get(&id)
                    .cloned()
                    .unwrap_or_else(|| short_id(id.uuid())),
            ),
            ConversationKey::Conference(id) => ConversationTitle::Named(
                self.conference_names
                    .get(&id)
                    .cloned()
                    .unwrap_or_else(|| short_id(id.get())),
            ),
        }
    }

    /// Whether a resident spoke in any conversation while the window was closed
    /// — what makes the toolbar Conversations button flash (the reference's
    /// `checkFlashing`). Which conversations count is the `AttentionPolicy`'s
    /// (`FSNotifyIMFlash`, `FSNotifyNearbyChatFlash`); opening the window, or
    /// closing every such conversation, ends it.
    #[must_use]
    pub fn wants_toolbar_attention(&self) -> bool {
        !self.toolbar_flash.is_empty()
    }

    /// How many residents' IM, group and conference lines arrived where they
    /// could not be seen and have not been since — the reference's
    /// `LLChicletPanel::getTotalUnreadIMCount`, which the window title shows
    /// (`crate::incoming_im`). Nearby chat and the grid's and the viewer's own
    /// lines never count; selecting a conversation with the window shown, or
    /// showing the window on it, clears its share, and closing it drops it.
    #[must_use]
    pub fn unread_im_count(&self) -> u32 {
        self.entries
            .iter()
            .fold(0, |total, entry| total.saturating_add(entry.unseen))
    }

    /// The conversation an [`SlSessionEvent::ImTyping`] belongs to: an existing
    /// group / conference session keyed by the wire session id, else the
    /// one-to-one IM with the typist.
    pub(crate) fn typing_key(&self, from_agent_id: AgentKey, session_id: Uuid) -> ConversationKey {
        let group = ConversationKey::Group(GroupKey::from(session_id));
        if self.index_of(group).is_some() {
            return group;
        }
        let conference = ConversationKey::Conference(ImSessionId::from(session_id));
        if self.index_of(conference).is_some() {
            return conference;
        }
        ConversationKey::Direct(from_agent_id)
    }
}

/// Whom RLV's IM filter judges a line to conversation `key` against. Nearby
/// never gets here (its line goes the local-chat way).
const fn im_recipient(key: ConversationKey) -> ImRecipient {
    match key {
        ConversationKey::Direct(agent) => ImRecipient::Agent(agent.uuid()),
        ConversationKey::Group(group) => ImRecipient::Group(group.uuid()),
        ConversationKey::Nearby | ConversationKey::Conference(_) => ImRecipient::Conference,
    }
}

/// The [`Command`] that sends `message` into the conversation `key`, or `None`
/// for the Nearby tab (whose send goes through the local-chat path instead).
///
/// A pure mapping so the routing is unit-testable without a live session.
fn command_for(key: ConversationKey, message: String) -> Option<Command> {
    match key {
        ConversationKey::Nearby => None,
        ConversationKey::Direct(to_agent_id) => Some(Command::InstantMessage {
            to_agent_id,
            message,
        }),
        ConversationKey::Group(group_id) => Some(Command::SendGroupMessage { group_id, message }),
        ConversationKey::Conference(session_id) => Some(Command::SendConferenceMessage {
            session_id,
            message,
        }),
    }
}

/// The linkified source text for one transcript line — the speaker name followed
/// by the body — as fed to [`spawn_linkified_text`]. The speaker name is a
/// clickable link where the speaker is known: a `secondlife:///app/agent/<id>/…`
/// link for an avatar, a `secondlife:///app/objectim/<id>?…` link for an object
/// (both as labelled links so the display name shows but the SLURL is the target);
/// our own lines use the localized `you` label with no link. The body is passed
/// through verbatim, so any URLs / SLURLs it carries linkify too.
///
/// `alias` is the name the user gave this speaker, if any
/// (`viewer-contact-set-pseudonyms`): it replaces the name the wire carried, so
/// a transcript calls someone what the rest of the viewer calls them — including
/// the lines already on screen, since the shown name is resolved here at render
/// rather than baked into the stored line.
///
/// The line's stamp goes in front in brackets, `[HH:MM:SS]`, where it has one.
///
/// Pure, so the link construction is unit-testable. The display name is stripped
/// of `[` / `]` so it cannot break the labelled-link brackets (a labelled link's
/// target is always the real id regardless, but this keeps the shown name clean).
fn line_text(line: &TranscriptLine, you: &str, alias: Option<&str>) -> String {
    // Only an avatar can be aliased — an object's name is the object's, and our
    // own line is the localized "you".
    let shown = alias.unwrap_or(&line.speaker);
    let name = match line.speaker_link {
        SpeakerLink::Own => you.to_owned(),
        SpeakerLink::Agent(agent) => {
            format!(
                "[secondlife:///app/agent/{}/inspect {}]",
                agent.uuid(),
                sanitize_label(shown)
            )
        }
        SpeakerLink::Object(object) => {
            format!(
                "[secondlife:///app/objectim/{}? {}]",
                object.uuid(),
                sanitize_label(&line.speaker)
            )
        }
        SpeakerLink::None => line.speaker.clone(),
    };
    match &line.stamp {
        Some(stamp) => format!("[{stamp}] {name}: {}", line.body),
        None => format!("{name}: {}", line.body),
    }
}

/// Strip the labelled-link delimiters (`[` / `]`) from a speaker name so they
/// cannot terminate the `[url  name]` bracket early.
fn sanitize_label(name: &str) -> String {
    name.replace(['[', ']'], "")
}

/// The label a tab shows: its title, with a trailing unread badge when it has
/// unread lines and is not the active tab.
fn tab_label(title: &str, unread: u32, active: bool) -> String {
    if unread > 0 && !active {
        format!("{title} ({unread})")
    } else {
        title.to_owned()
    }
}

// ---------------------------------------------------------------------------
// ECS side
// ---------------------------------------------------------------------------

/// The floater entities and the per-conversation views — the ECS mirror of
/// [`ConversationModel`].
#[derive(Resource, Debug)]
pub(crate) struct ConversationsUi {
    /// The floater root — carries the [`CONVERSATIONS_CLASS`] skin class, so
    /// [`refresh_conversations`] reads the transcript band colours
    /// ([`SkinChatBands`]) off it.
    floater_root: Entity,
    /// The vertical tab strip every conversation's tab is added to.
    strip: DynamicTabStrip,
    /// The panel area the per-conversation panes stack in (only the active one
    /// is displayed).
    panel_area: Entity,
    /// The Nearby tab's local-chat input field, so its [`LocalChatSubmit`] is
    /// routed to `Command::Chat` (and not mistaken for an IM).
    nearby_field: Entity,
    /// One view per conversation, keyed by the model's key.
    views: BTreeMap<ConversationKey, ConversationView>,
}

impl ConversationsUi {
    /// The vertical tab strip, so an external pane ([`crate::people`]) can add its
    /// own pinned tab into the same strip as the conversation tabs. Such a tab
    /// wears [`ExternalStripTab`], which is how this module tells it apart.
    pub(crate) const fn strip(&self) -> DynamicTabStrip {
        self.strip
    }

    /// The panel area, so an external pane can stack its own pane beside the
    /// conversation panes (only one of all of them is ever displayed).
    pub(crate) const fn panel_area(&self) -> Entity {
        self.panel_area
    }
}

/// The ECS nodes of one conversation's tab and pane.
#[derive(Debug, Clone, Copy)]
struct ConversationView {
    /// The conversation's tab on the strip: its button (which wears
    /// [`ATTENTION_CLASS`] while it has unread lines) and its caption (title +
    /// unread badge).
    tab: TabHandle,
    /// The pane node (displayed only while this is the active conversation).
    panel: Entity,
    /// The transcript's line column — one linkified row per line, rebuilt when the
    /// revision advances.
    transcript_column: Entity,
    /// The transcript scroll container, pinned to the bottom on a new line.
    transcript_scroll: Entity,
    /// The "X is typing…" status node, shown only while someone is typing.
    typing_text: Entity,
    /// The tab's chat input field, for routing its submits to the right send.
    input_field: Entity,
    /// The revision this view last rendered, so an unchanged transcript is not
    /// rebuilt.
    rendered_revision: u64,
}

/// The conversation a strip tab stands for — put on the button the widget
/// returns, and read back off whichever tab the strip makes active.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
struct ConversationTab(ConversationKey);

/// A tab on the conversations strip that fronts an **external** pane
/// ([`StripFocus`]) rather than a conversation — the People tab. Selecting it
/// gives the strip to that pane; the marker is all this module knows about
/// what the pane is.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ExternalStripTab;

/// A request to close `key`'s conversation — written by a tab's close button.
#[derive(Message, Debug, Clone, Copy)]
struct CloseConversation {
    /// The conversation to close.
    key: ConversationKey,
}

/// A pane's **add-participants** button, carrying the conversation it adds to.
///
/// The avatar picker's answer names this button, so the conversation comes off
/// the button itself. It used to be a single `PendingParticipantPick` slot
/// beside a shared picker, which two panes — or a pane and any other feature
/// wanting a resident — quietly overwrote for each other.
#[derive(Component, Debug, Clone, Copy)]
struct AddParticipantsButton(ConversationKey);

pub(crate) use crate::intents::NearbyChatNotice;

/// A viewer-generated system line for a **keyed** conversation — the IM /
/// group / conference sibling of [`NearbyChatNotice`]. Written by a producer
/// that has something to say *inside* a conversation rather than about the
/// world: the presence auto-reply's "autoresponse sent" note
/// ([`crate::presence`]), the incoming-IM announcement and a friend's online /
/// offline line ([`crate::incoming_im`]). The line opens the conversation if
/// it is not open yet, exactly as an incoming message would, unless
/// `only_if_open`.
#[derive(Message, Debug, Clone)]
pub(crate) struct ConversationNotice {
    /// The conversation the line belongs to.
    pub(crate) key: ConversationKey,
    /// The line body, shown with no speaker label.
    pub(crate) body: String,
    /// Which attention cues the line raises.
    pub(crate) cue: LineCue,
    /// Whether the line is dropped when no conversation is open for `key` —
    /// as the reference's online / offline notification handler writes only
    /// into a session that exists.
    pub(crate) only_if_open: bool,
}

impl ConversationNotice {
    /// A notice line that opens its conversation and counts as unread, as the
    /// reference's system lines do.
    pub(crate) const fn new(key: ConversationKey, body: String) -> Self {
        Self {
            key,
            body,
            cue: LineCue::Notice,
            only_if_open: false,
        }
    }
}

/// Which surface currently owns the conversations floater's shared strip and
/// panel area: a **conversation** pane, or an **external** pane hosted in the
/// same strip (the People / Contacts tab, [`crate::people`]). The two are
/// mutually exclusive so exactly one pane is ever displayed — when an external
/// pane owns the strip, every conversation pane is suppressed and no conversation
/// tab reads as active.
///
/// Kept deliberately generic (an `external` flag, not "people") so this module
/// stays unaware of what the other pane *is* — it only needs to know that
/// something outside its own tab set is currently front.
#[derive(Resource, Debug, Default)]
pub(crate) struct StripFocus {
    /// `true` when a non-conversation (external) pane owns the strip.
    external: bool,
}

impl StripFocus {
    /// Whether an external (non-conversation) pane currently owns the strip.
    pub(crate) const fn is_external(&self) -> bool {
        self.external
    }

    /// Give the strip to the external pane (the People tab was selected).
    pub(crate) const fn take_external(&mut self) {
        self.external = true;
    }
}

/// One-shot latch for the **nearby-chat history recall**: set once the recall
/// query has been issued so it fires exactly once. The viewer logs in once per
/// process, so it need not reset within a session (a relogin re-runs the app).
#[derive(Resource, Debug, Default)]
struct NearbyRecallState {
    /// Whether the recall query has already been sent.
    requested: bool,
}

/// Force every transcript to rebuild on the next refresh when the stored
/// font-size step changes (the preferences combo applies live through the
/// store), by resetting each view's rendered revision to the always-rebuild
/// sentinel. Guarded on the *step* changing — the settings resource dirties
/// on every unrelated write too — and inert on its first observation, when
/// nothing was rendered under a different step yet.
fn restyle_transcripts_on_font_change(
    settings: Option<Res<crate::settings::ViewerSettings>>,
    mut ui: Option<ResMut<ConversationsUi>>,
    mut last_step: Local<Option<u32>>,
) {
    let step = transcript_font_step(settings.as_deref());
    if *last_step == Some(step) {
        return;
    }
    let first_observation = last_step.is_none();
    *last_step = Some(step);
    if first_observation {
        return;
    }
    if let Some(ui) = ui.as_deref_mut() {
        for view in ui.views.values_mut() {
            view.rendered_revision = u64::MAX;
        }
    }
}

/// Per-tab one-shot latches for the **keyed-session history recall**
/// ([`request_keyed_recall`]): a tab's key is added when its recall query is
/// issued, so each IM / group / conference tab is queried exactly once as it
/// first appears. Like [`NearbyRecallState`], never reset within a session.
#[derive(Resource, Debug, Default)]
struct KeyedRecallState {
    /// The tabs whose recall query has already been sent.
    requested: BTreeSet<ConversationKey>,
}

/// The plugin: the model + UI resources, the floater spawn, and the systems that
/// ingest events, spawn / close tabs, refresh the view and route input.
#[derive(Debug, Clone, Copy, Default)]
pub struct ConversationsPlugin;

impl Plugin for ConversationsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ConversationModel>()
            .init_resource::<OpenImSessions>()
            .init_resource::<StripFocus>()
            .init_resource::<NearbyRecallState>()
            .init_resource::<KeyedRecallState>()
            // The Nearby tab's line may be a chat-bar command.
            .add_message::<sl_viewer_chat_commands::RunChatCommand>()
            .add_message::<CloseConversation>()
            .add_message::<OpenConversation>()
            .add_message::<StartConference>()
            .add_message::<NearbyChatNotice>()
            .add_message::<crate::intents::ClearNearbyChat>()
            .add_message::<ConversationNotice>()
            .add_systems(
                Startup,
                spawn_conversations_floater.after(UiScaffoldSystems::SpawnRoot),
            )
            .add_systems(
                Update,
                (
                    sync_attention_policy,
                    ingest_conversation_events,
                    ingest_nearby_notices,
                    ingest_conversation_notices,
                    request_conversation_names,
                    apply_participant_picks,
                    start_conferences,
                    open_conversations,
                    follow_strip_selection,
                    close_conversations,
                    publish_open_im_sessions,
                    spawn_conversation_tabs,
                    restyle_transcripts_on_font_change,
                    refresh_conversations
                        .run_if(crate::floater::floater_shown(CONVERSATIONS_FLOATER_ID)),
                )
                    .chain(),
            )
            .add_systems(
                Update,
                (
                    request_nearby_recall,
                    request_keyed_recall,
                    route_conversation_input,
                    scroll_active_transcript,
                    position_conversations_dock_host,
                ),
            );
    }
}

// ---------------------------------------------------------------------------
// Spawn
// ---------------------------------------------------------------------------

/// Marker on the Conversations floater's own dock host, so
/// [`position_conversations_dock_host`] can pin it without going through the
/// (lazily-inserted) `ConversationsUi` resource.
#[derive(Component, Debug, Clone, Copy)]
struct ConversationsDockHost;

/// The Conversations floater's [`FloaterSpec`] — shared with the `FLOATERS`
/// registry, so the swept window is the one the viewer spawns.
///
/// Its [`dock_host`](FloaterSpec::dock_host) is `None` here and filled in by the
/// live spawn with the host it creates beside the nearby-chat bar: a host is an
/// entity, which no registry constructor can name.
#[must_use]
pub fn conversations_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: CONVERSATIONS_FLOATER_ID,
        title: "Conversations".to_owned(),
        position: Vec2::new(60.0, 80.0),
        default_size: Some(DEFAULT_SIZE),
        min_size: Some(MIN_SIZE),
        dock_host: None,
        caps: FloaterCaps {
            resizable: true,
            minimizable: true,
            closable: true,
            dockable: true,
        },
    }
}

/// Startup: spawn the Conversations floater's own dock host, then the floater
/// chrome (wired to that host); the strip/pane content and the seeded Nearby
/// tab are built on the first open ([`DeferredFloaterContent`]).
fn spawn_conversations_floater(mut commands: Commands, root: Res<UiRoot>) {
    // This floater's own dock host, at the bottom leading corner — an absolute,
    // bottom-pinned container the floater docks into instead of the shared
    // top-trailing host. Empty (and so invisible) until docked;
    // [`position_conversations_dock_host`] keeps it pinned above the nearby-chat
    // bar. Sits one above the bottom bar ([`DOCK_HOST_Z`]) so a floater docked
    // against the bar still takes clicks on its chat input.
    let dock_host = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                ..column(Val::Px(4.0))
            },
            LogicalInset(LogicalRect {
                inline_start: Val::Px(DOCK_INSET),
                block_end: Val::Px(0.0),
                ..LogicalRect::AUTO
            }),
            LogicalPadding(LogicalRect::all(Val::Px(4.0))),
            BackgroundColor(DOCK_HOST_BACKGROUND),
            GlobalZIndex(DOCK_HOST_Z),
            // Transparent to the pick *and* out of the hover map: nothing
            // observes the host itself, the docked floater is a child and picks
            // for itself, and the host's padding rim is lifted in front of the
            // bottom bar's buttons by `DOCK_HOST_Z`. A hoverable container in
            // front of a focusable it does not own is a second hit for every
            // press aimed at that focusable
            // ([[viewer-nonblocking-overlay-steals-focus]]).
            Pickable::IGNORE,
            Name::new("conversations-dock-host"),
            ChildOf(root.0),
        ))
        .id();

    commands.entity(dock_host).insert(ConversationsDockHost);
    // Docks into this floater's own host beside the nearby-chat bar (spawned
    // just above) rather than the shared top-trailing host — the dock button and
    // free-floating tear-off work as usual. A live entity, so it cannot be part
    // of the registry's spec.
    let spec = FloaterSpec {
        dock_host: Some(dock_host),
        ..conversations_floater_spec()
    };
    let handle = spawn_floater(&mut commands, root.0, spec);
    commands
        .entity(handle.title_text)
        .insert(crate::i18n::Translated::new("conversations-title"));
    // The skin class the `.sk-conversations` CSS rule matches — it lands the
    // transcript band colours on this root as a `SkinChatBands` component.
    // Added beside the floater's own `.sk-floater`, never in its place.
    commands
        .entity(handle.root)
        .entry::<ClassList>()
        .and_modify(|mut classes| add_conversations_class(&mut classes));
    let builder = commands.register_system(build_conversations_content);
    commands
        .entity(handle.root)
        .insert(DeferredFloaterContent { builder, handle });
}

/// First-open content build (see [`spawn_conversations_floater`]): the
/// strip/divider/pane split and the seeded Nearby view, ending with the
/// `ConversationsUi` insert — whose appearance wakes the
/// `Option<Res<ConversationsUi>>` consumers, including the People/Groups pane
/// builders that poll for it ([`crate::people`]).
fn build_conversations_content(In(handle): In<FloaterHandle>, mut commands: Commands) {
    let ConversationsParts {
        strip,
        panel_area,
        nearby,
    } = spawn_conversations_content(&mut commands, handle.content, CHROME_FONT_SIZE);
    let nearby_field = nearby.input_field;
    let mut views = BTreeMap::new();
    views.insert(ConversationKey::Nearby, nearby);

    commands.insert_resource(ConversationsUi {
        floater_root: handle.root,
        strip,
        panel_area,
        nearby_field,
        views,
    });
}

/// The Conversations floater's content, as built: the strip, the panel area
/// and the seeded Nearby view.
struct ConversationsParts {
    /// The vertical tab strip.
    strip: DynamicTabStrip,
    /// The panel area the panes stack in.
    panel_area: Entity,
    /// The Nearby tab's view, seeded with the content.
    nearby: ConversationView,
}

/// Add the [`CONVERSATIONS_CLASS`] skin class to the floater root's classes —
/// the one thing this window puts on its root, shared by the live spawn and the
/// specimen's [`mark_conversations_root`].
fn add_conversations_class(classes: &mut Mut<'_, ClassList>) {
    set_state_class(classes, CONVERSATIONS_CLASS, true);
}

/// Build the Conversations floater's content into `content` at `font_size`:
/// the `[strip | divider | panel area]` split and the Nearby tab's view. Shared
/// by the live first-open build and the gallery specimen.
fn spawn_conversations_content(
    commands: &mut Commands,
    content: Entity,
    font_size: f32,
) -> ConversationsParts {
    // The content slot is a column; fill it with one row: [strip | divider | pane].
    let split = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                ..row(Val::ZERO)
            },
            Name::new("conversations-split"),
            ChildOf(content),
        ))
        .id();

    // The vertical tab strip — the shared widget's dynamic form, empty until
    // the Nearby tab below and every later conversation add theirs. Resizable,
    // so its width is persisted per floater and long names clip behind an
    // ellipsis; filled, so it runs the floater's full height rather than
    // stopping at the widget's own bound.
    let strip = spawn_dynamic_tab_strip(
        commands,
        split,
        &TabSpec {
            element: STRIP_ELEMENT,
            placement: TabPlacement::InlineStart,
            labels: &[],
            active: 0,
            tab_index: 0,
            font_size,
            strip_width: Some(STRIP_WIDTH),
            ellipsis: DEFAULT_ELLIPSIS,
            translate_labels: false,
            names: &[],
        },
    );
    strip.fill_parent(commands, Some(STRIP_WIDTH));
    spawn_tab_divider(
        commands,
        split,
        STRIP_ELEMENT,
        TabPlacement::InlineStart,
        strip.strip,
    );

    // The panel area — the panes stack here, only the active one displayed.
    let panel_area = commands
        .spawn((
            Node {
                flex_grow: 1.0,
                min_width: Val::Px(0.0),
                min_height: Val::Px(0.0),
                ..column(Val::ZERO)
            },
            BackgroundColor(PANEL_BACKGROUND),
            ClassList::new_with_classes([TAB_PANEL_CLASS]),
            Name::new("conversations-panel-area"),
            ChildOf(split),
        ))
        .id();

    // Seed the Nearby tab's view directly (its input is the local-chat widget).
    let nearby = spawn_conversation_view(
        commands,
        strip,
        panel_area,
        ConversationKey::Nearby,
        font_size,
    );
    ConversationsParts {
        strip,
        panel_area,
        nearby,
    }
}

/// The test address of `key`'s tab: `conversations-tab:nearby`, or the kind
/// and id the conversations probe names it by (`conversations-tab:conference:
/// <session id>`), since a tab's caption is a name the grid chose.
fn tab_address(key: ConversationKey) -> String {
    match key {
        ConversationKey::Nearby => "conversations-tab:nearby".to_owned(),
        ConversationKey::Direct(agent) => format!("conversations-tab:direct:{}", agent.uuid()),
        ConversationKey::Group(group) => format!("conversations-tab:group:{}", group.uuid()),
        ConversationKey::Conference(session) => {
            format!("conversations-tab:conference:{}", session.get())
        }
    }
}

/// Spawn one conversation's tab button and pane, returning the view. The Nearby
/// tab uses the local-chat-input widget and has no close button; every other tab
/// uses the plain chat-input and a close button.
fn spawn_conversation_view(
    commands: &mut Commands,
    strip: DynamicTabStrip,
    panel_area: Entity,
    key: ConversationKey,
    font_size: f32,
) -> ConversationView {
    let nearby = key.is_nearby();
    // The tab: the widget's, captioned by `refresh_conversations` (which knows
    // the title and the unread count), and keyed so a selection on the strip
    // can be read back as a conversation.
    let tab = strip.add_tab(commands, TabCaption::Literal(""), None);
    commands
        .entity(tab.button)
        .insert((ConversationTab(key), Name::new(tab_address(key))));
    // The pane — [transcript scroll | typing | input], hidden unless
    // active. A closable tab's close button lives in the pane's top-trailing
    // corner (below), not on the strip tab — the reference viewer's arrangement.
    let panel = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                // Fill the (fixed / user-resized) panel area and allow the flex
                // children to shrink below their content — `min_height: 0` is what
                // lets the transcript scroll inside a bounded height instead of
                // growing the pane (and so the whole floater). Mirrors the
                // inventory viewport's recipe.
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                display: Display::None,
                padding: UiRect::all(Val::Px(6.0)),
                ..column(Val::Px(6.0))
            },
            Name::new("conversations-pane"),
            ChildOf(panel_area),
        ))
        .id();
    // The transcript and its scrollbar share a row that takes the pane's
    // spare height.
    let transcript_row = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                ..row(Val::ZERO)
            },
            Name::new("conversations-transcript-row"),
            ChildOf(panel),
        ))
        .id();
    let transcript_scroll = commands
        .spawn((
            Node {
                flex_grow: 1.0,
                min_width: Val::Px(0.0),
                min_height: Val::Px(0.0),
                padding: UiRect::all(Val::Px(6.0)),
                overflow: Overflow::scroll_y(),
                // A column, so the transcript below is laid out along the
                // scrolled axis: in the default row it is stretched to this
                // box's height and its lines spill out of it instead of
                // growing it into the scrolled extent.
                flex_direction: FlexDirection::Column,
                ..default()
            },
            ScrollPosition::default(),
            BackgroundColor(TRANSCRIPT_BACKGROUND),
            Pickable {
                should_block_lower: true,
                is_hoverable: true,
            },
            Name::new("conversations-transcript-scroll"),
            ChildOf(transcript_row),
        ))
        .id();
    spawn_scrollbar(
        commands,
        transcript_row,
        ScrollTarget::Container(transcript_scroll),
        Node::default(),
        "conversations-transcript-scrollbar",
    );
    // The transcript is a vertical column of per-line linkified rows (rebuilt on a
    // new line), so a speaker name and any URLs / SLURLs render as clickable links.
    let transcript_column = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                // Its full height, however long: the scroll box above clips it.
                flex_shrink: 0.0,
                ..column(Val::ZERO)
            },
            Pickable::IGNORE,
            Name::new("conversations-transcript"),
            ChildOf(transcript_scroll),
        ))
        .id();
    let typing_text = commands
        .spawn((
            Text::new(String::new()),
            UiFont::Sans.at(font_size),
            text_role(TYPING_COLOR),
            Node {
                display: Display::None,
                ..default()
            },
            Name::new("conversations-typing"),
            ChildOf(panel),
        ))
        .id();

    // The input widget: local-chat for Nearby, plain chat-input otherwise.
    let input_field = if nearby {
        spawn_local_chat_input(
            commands,
            panel,
            &ChatInputSpec {
                font_size,
                width: Some(Val::Percent(100.0)),
                ..ChatInputSpec::new("conversations-nearby-input")
            },
        )
        .field
    } else {
        spawn_chat_input(
            commands,
            panel,
            &ChatInputSpec {
                font_size,
                width: Some(Val::Percent(100.0)),
                ..ChatInputSpec::new("conversations-im-input")
            },
        )
        .field
    };

    // Every closable (non-Nearby) tab carries a small ✕ in the **top-trailing
    // corner of its pane** — spawned last so it paints over the transcript, and
    // RTL-aware via `LogicalInset`. Nearby Chat cannot be closed, so it gets none.
    if !nearby {
        spawn_pane_close_button(commands, panel, key, font_size);
        // A 1:1 IM and an ad-hoc conference can both grow into a (larger)
        // conference; a group session cannot (its roster is the group).
        if matches!(
            key,
            ConversationKey::Direct(_) | ConversationKey::Conference(_)
        ) {
            spawn_add_participants_button(commands, panel, key, font_size);
        }
    }

    ConversationView {
        tab,
        panel,
        transcript_column,
        transcript_scroll,
        typing_text,
        input_field,
        rendered_revision: u64::MAX,
    }
}

/// Spawn a conversation pane's close button — a small ✕ pinned to the pane's
/// **top-trailing corner** (`LogicalInset` so it is top-right under LTR and
/// top-left under RTL), wired to a [`CloseConversation`]. It is the button
/// widget at row scale, so the skin paints it an opaque control that cleanly
/// occludes the transcript line behind it; spawned as the pane's last child so
/// it paints on top. The reference viewer puts the session-close control on the
/// conversation content, not the tab.
fn spawn_pane_close_button(
    commands: &mut Commands,
    panel: Entity,
    key: ConversationKey,
    font_size: f32,
) {
    // The skin's `glyph::CLOSE` mark, on every non-Nearby tab.
    let button = spawn_pane_glyph_button(
        commands,
        panel,
        glyph::CLOSE,
        "conversations-pane-close",
        "conversations-pane-close-name",
        2.0,
        font_size,
    );
    commands.entity(button).observe(
        move |_activate: On<Activate>, mut close: MessageWriter<CloseConversation>| {
            close.write(CloseConversation { key });
        },
    );
}

/// Spawn one of a pane's corner glyph buttons: the button widget at row scale
/// wearing a glyph slot for its caption, pinned `inline_end` from the pane's
/// top-trailing corner. A headless button, so a click raises `Activate` and
/// the skin paints its hover and press.
fn spawn_pane_glyph_button(
    commands: &mut Commands,
    panel: Entity,
    slot: &'static str,
    name: &'static str,
    name_key: &'static str,
    inline_end: f32,
    font_size: f32,
) -> Entity {
    let button = ui_spawn::spawn_button(
        commands,
        panel,
        ButtonSpec::bordered(UiLabel::glyph(slot, name_key), name)
            .kind(ButtonKind::Headless)
            .compact()
            .padding(6.0, 2.0)
            .border(0.0)
            .colors(PANEL_BACKGROUND, PANEL_BACKGROUND)
            .label_color(CLOSE_GLYPH_COLOR)
            .font_size(font_size)
            .layout(|node| {
                node.position_type = PositionType::Absolute;
                node.align_items = AlignItems::Center;
                node.justify_content = JustifyContent::Center;
            }),
    )
    .button;
    commands.entity(button).insert(LogicalInset(LogicalRect {
        block_start: Val::Px(2.0),
        inline_end: Val::Px(inline_end),
        ..LogicalRect::AUTO
    }));
    button
}

/// Spawn a conversation pane's **add-participants** button — a small ✚ beside
/// the close ✕, the reference's "Add Someone to this Conversation"
/// (`llfloaterimsession.cpp:573`, which likewise calls `startConference` with
/// the session it is already in).
///
/// It opens the shared avatar picker in its multi mode; the answer becomes a
/// conference with everyone picked, either a new one (from a 1:1, whose peer
/// joins the list) or more people invited into this one.
fn spawn_add_participants_button(
    commands: &mut Commands,
    panel: Entity,
    key: ConversationKey,
    font_size: f32,
) {
    // The skin's `glyph::ADD` mark, on a one-to-one or conference pane.
    let button = spawn_pane_glyph_button(
        commands,
        panel,
        glyph::ADD,
        "conversations-pane-add-participants",
        "conversations-pane-add-participants-name",
        26.0,
        font_size,
    );
    commands
        .entity(button)
        .insert(AddParticipantsButton(key))
        .observe(
            move |activate: On<Activate>, mut pickers: MessageWriter<OpenAvatarPicker>| {
                // One picker per pane: the field carries the conversation, so
                // two panes each waiting on a resident are two windows.
                pickers.write(OpenAvatarPicker::many(
                    activate.entity,
                    format!("{ADD_PARTICIPANTS_REQUESTER}/{key:?}"),
                ));
            },
        );
}

// ---------------------------------------------------------------------------
// Gallery specimen
// ---------------------------------------------------------------------------

/// The Conversations floater's gallery / `ui_test` specimen: the window as the
/// viewer composes it. The live content, built by the same
/// `spawn_conversations_content` at the cell's font size, with a second,
/// one-to-one tab beside Nearby, captions drawn through `tab_label` and a
/// Nearby transcript drawn through `spawn_transcript_line` — a recalled line
/// in the grey band, then live lines from another resident, from us and from an
/// object. Then what other code adds to the live window once it exists: the
/// `.sk-conversations` class on the floater root (`mark_conversations_root`),
/// and the pinned People tab with its (hidden) pane and the Friends / Groups /
/// Blocked / Contact Sets lists (`crate::people::spawn_people_specimen`).
///
/// The transcript bands are drawn in the reference defaults: live they are read
/// off the root's `SkinChatBands`, which the skin's style pass lands only after
/// this has run. The captions, which the live refresh resolves through the
/// translator, are English strings carried through the cell's transform.
pub fn spawn_conversations_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: crate::ui_element::ElementCx,
) -> Entity {
    let parts = spawn_conversations_content(commands, parent, cx.font_size);
    commands.queue(move |world: &mut World| mark_conversations_root(world, parent));
    crate::people::spawn_people_specimen(commands, parts.strip, parts.panel_area, cx.font_size);
    let peer = AgentKey::from(Uuid::from_u128(0x5a11_e000_0000_4000_8000_0000_0000_0001));
    let greeter = ObjectKey::from(Uuid::from_u128(0x5a11_e000_0000_4000_8000_0000_0000_0002));
    let direct = spawn_conversation_view(
        commands,
        parts.strip,
        parts.panel_area,
        ConversationKey::Direct(peer),
        cx.font_size,
    );
    // Nearby is the active tab; the one-to-one has unread lines, so it carries
    // the badge the live refresh gives an inactive tab.
    let resident = cx.text("Sample Resident");
    for (view, title, unread, active) in [
        (&parts.nearby, cx.text("Nearby Chat"), 0, true),
        (&direct, resident.clone(), 2, false),
    ] {
        commands
            .entity(view.tab.label)
            .insert(Text::new(tab_label(&title, unread, active)));
    }
    commands
        .entity(parts.nearby.panel)
        .entry::<Node>()
        .and_modify(|mut node| node.display = Display::Flex);

    let you = cx.text("You");
    let render = TranscriptRender {
        key: ConversationKey::Nearby,
        font_size: cx.font_size,
        settings: None,
        colors: None,
        you: &you,
    };
    let line =
        |own: bool, speaker: String, speaker_link: SpeakerLink, body: String, stamp: &str| {
            TranscriptLine {
                own,
                speaker,
                speaker_link,
                body,
                chat_type: None,
                stamp: Some(stamp.to_owned()),
            }
        };
    let bands = SkinChatBands::default();
    let lines = [
        (
            line(
                false,
                resident.clone(),
                SpeakerLink::Agent(peer),
                cx.text("See you at the build meeting tomorrow."),
                "2026/07/28 18:04:51",
            ),
            Some(bands.recall),
        ),
        (
            line(
                false,
                resident,
                SpeakerLink::Agent(peer),
                cx.text("Hello! The sandbox on Test Parcel is open again."),
                "12:00:07",
            ),
            None,
        ),
        (
            line(
                true,
                String::new(),
                SpeakerLink::Own,
                cx.text("On my way over now."),
                "12:00:32",
            ),
            None,
        ),
        (
            line(
                false,
                cx.text("Test Greeter"),
                SpeakerLink::Object(greeter),
                cx.text("Welcome to Test Parcel."),
                "12:01:15",
            ),
            None,
        ),
    ];
    for (transcript_line, band) in &lines {
        spawn_transcript_line(
            commands,
            parts.nearby.transcript_column,
            &render,
            transcript_line,
            *band,
            None,
        );
    }
    parent
}

/// Give a specimen's floater root the class the live spawn gives the real one.
/// A specimen is handed only its content slot, so the root is found as the
/// slot's nearest [`Floater`] ancestor; a slot outside any floater (a bare
/// gallery card) has no root to mark and is left alone.
fn mark_conversations_root(world: &mut World, content: Entity) {
    let mut entity = content;
    while world.get::<Floater>(entity).is_none() {
        let Some(parent) = world.get::<ChildOf>(entity).map(ChildOf::parent) else {
            return;
        };
        entity = parent;
    }
    if let Some(mut classes) = world.get_mut::<ClassList>(entity) {
        add_conversations_class(&mut classes);
    }
}

// ---------------------------------------------------------------------------
// Ingest
// ---------------------------------------------------------------------------

/// Keep the model's [`AttentionPolicy`] current — whether the window is shown,
/// the two toolbar-flash toggles and Do Not Disturb — ahead of the ingest that
/// reads it. Written only on a real change, so an idle frame does not mark the
/// model changed.
fn sync_attention_policy(
    floaters: Query<(&Floater, &crate::ui::UiPanelShown)>,
    settings: Option<Res<crate::settings::ViewerSettings>>,
    presence: Option<Res<crate::social::PresenceState>>,
    mut model: ResMut<ConversationModel>,
) {
    let window_shown = floaters
        .iter()
        .any(|(floater, shown)| floater.id == CONVERSATIONS_FLOATER_ID && shown.0);
    let policy = AttentionPolicy {
        window_shown,
        flashes: crate::incoming_im::ToolbarFlashToggles::read(settings.as_deref()),
        do_not_disturb: presence
            .as_deref()
            .is_some_and(crate::social::PresenceState::is_do_not_disturb),
    };
    if model.attention_policy() != policy {
        model.set_attention_policy(policy);
    }
}

/// Fold viewer-generated [`NearbyChatNotice`] lines into the Nearby
/// transcript as system lines (with a clickable speaker when an agent is
/// attached).
fn ingest_nearby_notices(
    mut clears: MessageReader<crate::intents::ClearNearbyChat>,
    mut notices: MessageReader<NearbyChatNotice>,
    mut model: ResMut<ConversationModel>,
) {
    // A clear first, so a command's own report written after it stays.
    if clears.read().count() > 0 {
        model.clear_nearby();
    }
    for notice in notices.read() {
        model.push_line(
            ConversationKey::Nearby,
            TranscriptLine {
                own: false,
                speaker: notice.speaker.clone(),
                speaker_link: notice
                    .speaker_agent
                    .map_or(SpeakerLink::None, SpeakerLink::Agent),
                body: notice.body.clone(),
                chat_type: None,
                stamp: None,
            },
            LineCue::Notice,
        );
    }
}

/// Fold viewer-generated [`ConversationNotice`] lines into their keyed
/// conversation as speaker-less system lines.
pub(crate) fn ingest_conversation_notices(
    mut notices: MessageReader<ConversationNotice>,
    mut model: ResMut<ConversationModel>,
) {
    for notice in notices.read() {
        if notice.only_if_open && !model.has_conversation(notice.key) {
            continue;
        }
        model.push_line(
            notice.key,
            TranscriptLine {
                own: false,
                speaker: String::new(),
                speaker_link: SpeakerLink::None,
                body: notice.body.clone(),
                chat_type: None,
                stamp: None,
            },
            notice.cue,
        );
    }
}

/// The names the grids sign their own instant messages with: Second Life's
/// (the reference's `SYSTEM_FROM`) and OpenSim's.
const GRID_NOTICE_NAMES: [&str; 2] = ["Second Life", "System"];

/// Whether `im` is the grid's own notice rather than a resident's line.
///
/// Both grids tell the sender of a message to somebody who is away that it
/// was kept, as an ordinary instant message **from the id of the resident
/// who is away**, signed "Second Life" or "System", from no region and no
/// place (`book/src/gridspec/chat.md`, *Instant messages*). The reference
/// tells such a line by the same three things (`chat_from_system`). A
/// resident's own message states a region or a place on both grids.
pub(crate) fn is_grid_notice(im: &sl_client_bevy::InstantMessage) -> bool {
    GRID_NOTICE_NAMES.contains(&im.from_agent_name.as_str())
        && im.region_id.is_none()
        && im.position.x() == 0.0
        && im.position.y() == 0.0
        && im.position.z() == 0.0
}

/// Whether the resident `id` / `name` names has their **text chat** blocked —
/// the reference's `LLMuteList::isMuted(id, name, LLMute::flagTextChat)`, the
/// one question every conversation surface asks of the mute list.
///
/// `None` for the model means no mute list is present (a headless world that
/// never registered one), which reads as "nothing is blocked": a missing list
/// must not silence the conversation floater. An empty `name` falls back to
/// matching by id alone.
fn text_muted(mutes: Option<&MuteModel>, id: Uuid, name: &str) -> bool {
    mutes.is_some_and(|mutes| mutes.text_muted(id, name))
}

/// What an incoming conversation event is judged against, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): our own agent, the settings
/// and friend roster the auto-reject reads, the object mirror the RLV owner-say
/// gate reads, the mute list the block filter reads, and the presence whose
/// Do Not Disturb keeps a chat-session invitation out.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub(crate) struct ConversationFacts<'w, 's> {
    /// What RLV's information hiding leaves of a nearby line.
    display: crate::world_api::rlv_display::RlvDisplayFilter<'w, 's>,
    /// Our presence, so a chat-session invitation is dropped under Do Not
    /// Disturb.
    presence: Option<Res<'w, crate::social::PresenceState>>,
    /// Our own agent, so our own lines are recognised.
    identity: Res<'w, SlIdentity>,
    /// The settings the auto-reject and chat filters read.
    settings: Option<Res<'w, crate::settings::ViewerSettings>>,
    /// The friend roster the from-friends-only policies split on.
    friends: Option<Res<'w, crate::social::FriendsModel>>,
    /// The object mirror the RLV owner-say gate reads.
    objects: Option<Res<'w, crate::world_api::ObjectState>>,
    /// The mute list the block filter reads.
    mutes: Option<Res<'w, MuteModel>>,
}

/// The transcript view's widgets, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the tab labels and typing
/// lines, the tabs' attention class and the strip's active tab, the panes'
/// display flags, the
/// transcript scroll, the skin's chat-band colours, and the commands that
/// respawn a changed transcript.
#[derive(bevy::ecs::system::SystemParam)]
struct ConversationChrome<'w, 's> {
    /// The tab labels and typing lines.
    texts: Query<'w, 's, &'static mut Text>,
    /// The tab buttons' skin classes, for the attention state.
    classes: Query<'w, 's, &'static mut ClassList>,
    /// The tab buttons' places on the strip.
    tabs: Query<'w, 's, &'static TabButton>,
    /// The strip, whose active tab follows the model.
    strips: Query<'w, 's, &'static mut TabStrip>,
    /// The panes' and bars' display flags.
    nodes: Query<'w, 's, &'static mut Node>,
    /// The transcript scroll, pinned to the newest line.
    scrolls: Query<'w, 's, &'static mut ScrollPosition>,
    /// The skin's chat-band colours.
    band_colors: Query<'w, 's, &'static SkinChatBands>,
    /// What respawns a changed transcript.
    commands: Commands<'w, 's>,
}

/// The refresh's own cadence, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the palette and alias
/// revision the transcripts were last rendered against — so a change to either
/// re-renders them and nothing else does.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct RefreshMemo<'s> {
    /// The palette the transcripts were last rendered with.
    last_palette: Local<'s, Option<[Color; 9]>>,
    /// The alias revision they were last rendered against.
    last_alias_revision: Local<'s, Option<u64>>,
}

/// Fold every relevant inbound event into the model: chat / IM / group /
/// conference lines, typing notifications, invites, and the name caches behind
/// the tab titles.
///
/// One inbound event can be refused outright here: an **ad-hoc conference**
/// invitation under the ignore-conferences mode ([`crate::auto_reject`]), or
/// from a resident whose text chat is blocked, is declined on the wire and
/// never given a tab.
///
/// A **blocked** resident is filtered at this ingest, which is where the
/// reference does it too: not their nearby chat, not their IM, not their line
/// in a group or conference (live or in the server's backlog), and not their
/// typing notification — because with the incoming-IM announcement on, a
/// one-to-one typing notice *opens the tab*
/// ([`ConversationModel::set_typing`]), so letting it through would put a
/// blocked resident's name on screen with nothing said. See [`text_muted`]
/// for what "blocked" means per aspect.
pub(crate) fn ingest_conversation_events(
    mut events: MessageReader<SlEvent>,
    mut model: ResMut<ConversationModel>,
    mut world: ParamSet<(RlvGate, ResMut<crate::world_api::AvatarState>)>,
    facts: ConversationFacts,
    mut sl: MessageWriter<SlCommand>,
) {
    let mutes = facts.mutes.as_deref();
    for event in events.read() {
        match &event.0 {
            SlSessionEvent::ChatReceived(message) => {
                // Skip the typing-animation triggers and any empty line, like the
                // overlay does. Our own local chat is echoed here too, under our
                // name — the same as the overlay shows it.
                //
                // An owner-say `@`-line is an object talking to the *viewer*,
                // not to the person, and the RLV intake takes it: showing the
                // commands a collar issues in the transcript is both noise and
                // a leak of what it is doing.
                if is_displayable(&message.chat_type, &message.message, message.audible)
                    && !swallows_owner_say(
                        facts.settings.as_deref(),
                        facts.objects.as_deref(),
                        message.source,
                        message.chat_type,
                        &message.message,
                    )
                    && script_chat_route(
                        facts.settings.as_deref(),
                        facts.identity.agent_id,
                        message,
                    ) == ScriptChatRoute::Chat
                    && !mutes.is_some_and(|mutes| chat_text_muted(mutes.list(), message))
                    // What a worn object's `@recvchat` / `@recvemote` leaves
                    // of it — the same answer the overlay gets.
                    && let Some(heard) = world.p0().heard_chat(message).map(Cow::into_owned)
                {
                    // What `@shownames` and `@showloc` leave of who spoke and
                    // what — the same answer the overlay gets.
                    let heard = facts.display.heard_chat(&heard, &world.p1());
                    model.push_nearby(
                        &heard.from_name,
                        &heard.source,
                        heard.chat_type,
                        &heard.message,
                        facts.identity.agent_id,
                    );
                }
            }
            SlSessionEvent::ChatTyping {
                from_name,
                source_id,
                typing,
                audible,
                ..
            } => {
                // A blocked resident's "…is typing" is the one line of theirs
                // that carries no text, and so would slip past the filter on
                // `ChatReceived` and announce them anyway.
                if typing_is_shown(*typing, *audible) && !text_muted(mutes, *source_id, from_name) {
                    let agent = AgentKey::from(*source_id);
                    // A hidden resident types under their anonym, as they speak.
                    let avatars = world.p1();
                    let name = facts.display.avatar_name(&avatars, agent, from_name);
                    model.set_typing(ConversationKey::Nearby, agent, &name, *typing, false);
                }
            }
            SlSessionEvent::InstantMessageReceived(im)
                if im.dialog == ImDialog::Message
                    && !im.from_group
                    && !text_muted(mutes, im.from_agent_id.uuid(), &im.from_agent_name) =>
            {
                if is_grid_notice(im) {
                    // The grid's own word — "User not online - message will be
                    // stored and delivered later." — comes signed with the
                    // id of the resident it is about, or with no id at all
                    // (Second Life's "You have sent out excessive instant
                    // messages"). It is nobody's line and nobody's name.
                    let key = if im.from_agent_id.uuid().is_nil() {
                        ConversationKey::Nearby
                    } else {
                        ConversationKey::Direct(im.from_agent_id)
                    };
                    model.push_notice(key, &im.from_agent_name, &im.message);
                } else {
                    // `@recvim` censors rather than drops: the conversation
                    // still opens, with the `blocked_recvim` text where the
                    // words were, and the sender is told
                    // (`llimprocessing.cpp:1167`).
                    let gate = world.p0();
                    let shown =
                        match gate.incoming_im(im.from_agent_id, &im.from_agent_name, im.offline) {
                            RlvImDecision::Show => Some(im.message.clone()),
                            RlvImDecision::Censor { tell_sender } => {
                                info!("conversations: RLV censors an IM from {}", im.from_agent_id);
                                if tell_sender {
                                    sl.write(SlCommand(Command::AutoResponse {
                                        to_agent_id: im.from_agent_id,
                                        message: gate.blocked_recvim_remote(),
                                    }));
                                }
                                Some(gate.blocked_recvim())
                            }
                            _hide => None,
                        };
                    if let Some(shown) = shown {
                        world
                            .p1()
                            .note_legacy_name(im.from_agent_id, &im.from_agent_name);
                        model.push_remote_said(
                            ConversationKey::Direct(im.from_agent_id),
                            im.from_agent_id,
                            &im.from_agent_name,
                            &shown,
                            im.timestamp,
                        );
                    }
                }
            }
            SlSessionEvent::ImTyping {
                from_agent_id,
                from_agent_name,
                session_id,
                typing,
            } => {
                // As for nearby typing — and this one is the sharper edge:
                // with the incoming-IM announcement on, a one-to-one typing
                // notice *opens* the IM tab, so a blocked resident could put
                // their name on screen without saying a word.
                if !text_muted(mutes, from_agent_id.uuid(), from_agent_name) {
                    let key = model.typing_key(*from_agent_id, *session_id);
                    world.p1().note_legacy_name(*from_agent_id, from_agent_name);
                    model.set_typing(
                        key,
                        *from_agent_id,
                        from_agent_name,
                        *typing,
                        crate::incoming_im::announces_incoming_ims(facts.settings.as_deref()),
                    );
                }
            }
            SlSessionEvent::GroupSessionMessage {
                group_id,
                from_agent_id,
                from_name,
                message,
                im,
            } => {
                // The grid broadcasts our own group message back to us; we already
                // echo it locally as "You:" on send (`route_conversation_input`),
                // so drop the self-echo to avoid showing it twice (once as "You:"
                // and once under our own name).
                if facts.identity.agent_id != Some(*from_agent_id)
                    && !text_muted(mutes, from_agent_id.uuid(), from_name)
                {
                    world.p1().note_legacy_name(*from_agent_id, from_name);
                    model.push_remote_said(
                        ConversationKey::Group(*group_id),
                        *from_agent_id,
                        from_name,
                        message,
                        im.timestamp,
                    );
                }
            }
            SlSessionEvent::ConferenceSessionMessage {
                session_id,
                from_agent_id,
                from_name,
                message,
                im,
            } => {
                // Same self-echo suppression as group sessions (a conference
                // session likewise echoes the sender's own line back).
                if facts.identity.agent_id != Some(*from_agent_id)
                    && !text_muted(mutes, from_agent_id.uuid(), from_name)
                {
                    world.p1().note_legacy_name(*from_agent_id, from_name);
                    model.push_remote_said(
                        ConversationKey::Conference(ImSessionId::from(*session_id)),
                        *from_agent_id,
                        from_name,
                        message,
                        im.timestamp,
                    );
                }
            }
            // A text invitation (dropped whole under Do Not Disturb) opens the
            // tab (and records its name) and is accepted at once, as the
            // reference does
            // (`LLViewerChatterBoxInvitation::post` → `chatterBoxInvitationCoro`):
            // until it is, Second Life hands every further line over as a
            // fresh invitation and sends no roster (`gridspec/chat.md`). The
            // line it carries is the session's first (both grids invite with
            // the message that opened the session, `group-chat` census), so it
            // is shown: our own line, which OpenSim routes back through here,
            // is not, and our own invitation is not answered — we are in that
            // session already.
            SlSessionEvent::ConferenceInvited {
                session_id,
                from_agent_id,
                from_name,
                session,
                session_name,
                message,
                channel,
                ..
            } => {
                // A voice call. The reference shows one only while voice works
                // (`voiceEnabled() && isVoiceWorking()`), and this viewer has no
                // voice calls yet (`viewer-voice-call-dialogs`), so it is left
                // unanswered, as there. An invitation to both channels is a text
                // one first, as the reference reads it.
                if *channel == InviteChannel::Voice
                    || matches!(session, ChatSessionKind::Direct { .. })
                {
                    info!(
                        "conversations: voice invitation to {session_id} from {from_agent_id} \
                         not shown: no voice calls in this viewer yet"
                    );
                    continue;
                }
                // Under Do Not Disturb the reference returns before anything
                // else (`LLViewerChatterBoxInvitation::post`): no line, no tab,
                // no answer. Second Life keeps handing the session's later
                // lines over as fresh invitations, so the first one after Do
                // Not Disturb ends joins it.
                if facts
                    .presence
                    .as_deref()
                    .is_some_and(crate::social::PresenceState::is_do_not_disturb)
                {
                    info!(
                        "conversations: invitation to {session_id} from {from_agent_id} \
                         dropped under do-not-disturb"
                    );
                    continue;
                }
                // `@recvim` next, in the reference's order
                // (`llimview.cpp:5068`): a group's invitation is not accepted
                // unless the group is excepted, while a conference's goes
                // ahead with its line censored unless its inviter is.
                let (rlv_session, rlv_kind) = match *session {
                    ChatSessionKind::Group { group_id } => (group_id.uuid(), RlvSessionKind::Group),
                    _conference => (*session_id, RlvSessionKind::Conference),
                };
                let gate = world.p0();
                let censored =
                    match gate.incoming_session_invite(rlv_session, *from_agent_id, rlv_kind) {
                        RlvImDecision::Show => None,
                        RlvImDecision::Censor { .. } => Some(gate.blocked_recvim()),
                        _hide => {
                            info!(
                                "conversations: RLV keeps the invitation to {session_id} from \
                             {from_agent_id} out"
                            );
                            continue;
                        }
                    };
                let own = facts.identity.agent_id == Some(*from_agent_id);
                let carried = (!message.is_empty() && !own).then_some((
                    *from_agent_id,
                    from_name.as_str(),
                    censored.as_deref().unwrap_or(message.as_str()),
                ));
                let accept = (!own).then_some(Command::AcceptChatInvite { session: *session });
                // The inviter's name counts too, as in the reference
                // (`isMuted(id, name, flagTextChat)`): a by-name entry blocks
                // an inviter whose id it does not know.
                let invited_by_blocked = text_muted(mutes, from_agent_id.uuid(), from_name);
                if let ChatSessionKind::Group { group_id: group } = *session {
                    // A group session a blocked resident started opens no tab
                    // — but the invitation is *not* declined, because the group
                    // is one the user chose to be in and everyone else in it is
                    // still worth hearing (the reference's reasoning verbatim).
                    if invited_by_blocked {
                        continue;
                    }
                    model.note_group_name(group, session_name);
                    if let Some((from, name, line)) = carried {
                        world.p1().note_legacy_name(from, name);
                        model.push_remote(ConversationKey::Group(group), from, name, line);
                        sl.write(SlCommand(transcribe_invitation_line(
                            ChatSessionKind::Group { group_id: group },
                            from,
                            name,
                            line,
                        )));
                    }
                    let _index = model.ensure(ConversationKey::Group(group));
                } else if let ChatSessionKind::Conference { id } = *session {
                    // The ignore-conferences mode: decline the invitation and
                    // open no tab. Only ad-hoc conferences are refused — a
                    // group IM invitation is a group the user chose to be in.
                    //
                    // A blocked inviter's ad-hoc conference takes the same exit.
                    // Unlike a group, an ad-hoc conference *is* the person who
                    // opened it, so there is nothing left to stay for — the
                    // reference leaves such a session outright.
                    let is_friend = facts
                        .friends
                        .as_deref()
                        .is_some_and(|friends| friends.is_friend(*from_agent_id));
                    if invited_by_blocked
                        || crate::auto_reject::ignores_ad_hoc(facts.settings.as_deref(), is_friend)
                    {
                        info!(
                            "conversations: ignoring ad-hoc conference invite from {from_agent_id}"
                        );
                        sl.write(SlCommand(Command::DeclineChatInvite { session: *session }));
                        continue;
                    }
                    model.note_conference_name(id, session_name);
                    if let Some((from, name, line)) = carried {
                        world.p1().note_legacy_name(from, name);
                        model.push_remote(ConversationKey::Conference(id), from, name, line);
                        sl.write(SlCommand(transcribe_invitation_line(
                            ChatSessionKind::Conference { id },
                            from,
                            name,
                            line,
                        )));
                    }
                    let _index = model.ensure(ConversationKey::Conference(id));
                }
                if let Some(command) = accept {
                    sl.write(SlCommand(command));
                }
            }
            // The grid's answer to a conference we started: the session id we
            // minted was temporary, so the tab moves onto the one the session
            // really has (a failed start closes it instead). The runtime has
            // already moved its own registry entry.
            SlSessionEvent::ChatSessionStarted {
                temp_session_id,
                session_id,
                success,
                session_name,
                error,
                ..
            } => {
                let from = ConversationKey::Conference(*temp_session_id);
                if *success {
                    model.note_conference_name(*session_id, session_name);
                    let _moved = model.rekey(from, ConversationKey::Conference(*session_id));
                } else {
                    info!("conversations: conference start refused: {error}");
                    let _closed = model.close(from);
                }
            }
            // A group line that beat the membership list was filed as a
            // conference; the runtime has moved its registry entry onto the
            // group, so the tab follows it rather than leaving the
            // conversation split across a Conference and a Group tab.
            SlSessionEvent::ChatSessionMovedToGroup { group_id } => {
                let _moved = model.rekey(
                    ConversationKey::Conference(ImSessionId::from(group_id.uuid())),
                    ConversationKey::Group(*group_id),
                );
            }
            // Harvest group names so a group tab is titled for the group, not a
            // raw id (mirrors the chat-log's name harvesting).
            SlSessionEvent::GroupMemberships(memberships) => {
                for membership in memberships {
                    model.note_group_name(membership.group_id, &membership.group_name);
                }
            }
            SlSessionEvent::GroupNames(names) => {
                for group in names {
                    model.note_group_name(group.id, &group.name);
                }
            }
            SlSessionEvent::GroupProfileReceived(profile) => {
                model.note_group_name(profile.group_id, &profile.name);
            }
            // Persisted nearby-chat recall (reply to our one-shot
            // `QueryNearbyChatHistoryPage`): the page is newest-first, so reverse it
            // to oldest-first and set it as the Nearby tab's recall, rendered above
            // the live lines. `prev` (older pages) is ignored for the single recall
            // window today.
            SlSessionEvent::NearbyChatHistoryPage { lines, prev: _prev } => {
                let recalled: Vec<TranscriptLine> = lines
                    .iter()
                    .rev()
                    .map(|line| TranscriptLine {
                        own: false,
                        speaker: line.speaker.clone().unwrap_or_default(),
                        // Persisted history carries only the speaker name, not the
                        // typed id, so a recalled name is not a link.
                        speaker_link: SpeakerLink::None,
                        body: line.text.clone(),
                        chat_type: None,
                        stamp: stamp_of(line.timestamp),
                    })
                    .collect();
                model.set_nearby_recall(recalled);
            }
            // Persisted keyed-session recall (reply to a per-tab one-shot
            // `QueryChatHistoryPage` from `request_keyed_recall`): newest-first,
            // so reverse to oldest-first and set as the tab's grey recall band.
            // Unlike Nearby, these lines carry a typed sender key, so recalled
            // names are clickable. `prev` (older pages) is ignored for the
            // single recall window today.
            SlSessionEvent::ChatHistoryPage {
                session,
                messages,
                prev: _prev,
            } => {
                let key = ConversationKey::from_session_kind(*session);
                let avatars = world.p1();
                let recalled: Vec<TranscriptLine> = messages
                    .iter()
                    .rev()
                    .map(|message| {
                        transcript_line_for(
                            &avatars,
                            &facts.identity,
                            message.sender,
                            &message.text,
                            message.timestamp,
                        )
                    })
                    .collect();
                model.set_recall(key, recalled);
            }
            // The server-side session backlog (`ChatSessionRequest` "fetch
            // history", auto-issued when a group / conference session is
            // joined): already oldest-first and de-duplicated against the live
            // ring by the session layer; set as the tab's muted-green
            // server-history band. The record carries the sender's display name
            // as the server rendered it — harvest it into the name cache too.
            //
            // The backlog is the one place a blocked resident's line can arrive
            // long after they said it, so it is filtered like the live ring is
            // (the reference does the same, in `LLFloaterIMSessionTab`'s
            // server-history walk).
            SlSessionEvent::SessionServerHistory { kind, messages } => {
                let key = ConversationKey::from_session_kind(*kind);
                let mut avatars = world.p1();
                let lines: Vec<TranscriptLine> = messages
                    .iter()
                    .filter(|message| {
                        !text_muted(mutes, message.sender.uuid(), &message.sender_name)
                    })
                    .map(|message| {
                        avatars.note_legacy_name(message.sender, &message.sender_name);
                        let own = facts.identity.agent_id == Some(message.sender);
                        TranscriptLine {
                            own,
                            speaker: if own {
                                String::new()
                            } else if message.sender_name.is_empty() {
                                speaker_name(&avatars, message.sender)
                            } else {
                                message.sender_name.clone()
                            },
                            speaker_link: if own {
                                SpeakerLink::Own
                            } else {
                                SpeakerLink::Agent(message.sender)
                            },
                            body: message.text.clone(),
                            chat_type: None,
                            stamp: stamp_of(message.timestamp),
                        }
                    })
                    .collect();
                model.set_server_history(key, lines);
            }
            _other => {}
        }
    }
}

/// A speaker's name for a stored transcript line: the shared avatar cache's
/// *shown* name (pseudonym, else display name, else legacy), with the same
/// short-id placeholder the tab titles use while nothing has resolved.
fn speaker_name(avatars: &crate::world_api::AvatarState, sender: AgentKey) -> String {
    avatars
        .shown_name_of(sender)
        .map_or_else(|| short_id(sender.uuid()), ToOwned::to_owned)
}

/// The command that writes an invitation's line to the session's transcript,
/// sent once the line is shown: the runtime does not write it on its own,
/// because whether it is shown (Do Not Disturb, a blocked inviter, the
/// ignore-ad-hoc policy) is decided here.
fn transcribe_invitation_line(
    session: ChatSessionKind,
    from: AgentKey,
    name: &str,
    line: &str,
) -> Command {
    Command::TranscribeInvitationLine {
        session,
        from_agent_id: from,
        from_name: name.to_owned(),
        message: line.to_owned(),
    }
}

/// Build a recalled transcript line for a keyed-session history message: our
/// own lines render as the localized "You" (no stored name), a remote sender's
/// name resolves through the shared avatar cache (short-id fallback) and links
/// to their profile. `said` is when it was said, where the history knows.
fn transcript_line_for(
    avatars: &crate::world_api::AvatarState,
    identity: &SlIdentity,
    sender: AgentKey,
    text: &str,
    said: Option<u32>,
) -> TranscriptLine {
    let own = identity.agent_id == Some(sender);
    TranscriptLine {
        own,
        speaker: if own {
            String::new()
        } else {
            speaker_name(avatars, sender)
        },
        speaker_link: if own {
            SpeakerLink::Own
        } else {
            SpeakerLink::Agent(sender)
        },
        body: text.to_owned(),
        chat_type: None,
        stamp: stamp_of(said),
    }
}

/// Fire the one-shot **nearby-chat history recall** once we are logged in: ask the
/// runtime for a page of persisted local-chat history from the on-disk transcript
/// ([`crate::chat_log`]), which [`ingest_conversation_events`] renders above the
/// live lines in the Nearby tab (the reference viewer's "load previous
/// conversation"). `already_shown` is the current live nearby line count, so the
/// recall only surfaces history *older* than what is already on screen.
fn request_nearby_recall(
    identity: Res<SlIdentity>,
    model: Res<ConversationModel>,
    mut state: ResMut<NearbyRecallState>,
    mut commands: MessageWriter<SlCommand>,
) {
    if state.requested || identity.agent_id.is_none() {
        return;
    }
    commands.write(SlCommand(Command::QueryNearbyChatHistoryPage {
        already_shown: model.nearby_live_len(),
        before: None,
        limit: RECALL_LIMIT,
    }));
    state.requested = true;
}

/// Fire the one-shot **keyed-session history recall** for each IM / group /
/// conference tab as it first exists: ask the runtime for a page of that
/// session's persisted history (the in-memory-ring→on-disk-transcript view
/// behind [`Command::QueryChatHistoryPage`]), which
/// [`ingest_conversation_events`] renders as the tab's grey recall band — the
/// keyed analogue of [`request_nearby_recall`]. The `before` cursor skips the
/// newest lines the tab already shows live (the ring holds this session's live
/// messages too, which would otherwise recall as duplicates), exactly like
/// Nearby's `already_shown`.
fn request_keyed_recall(
    identity: Res<SlIdentity>,
    model: Res<ConversationModel>,
    mut state: ResMut<KeyedRecallState>,
    mut commands: MessageWriter<SlCommand>,
) {
    if identity.agent_id.is_none() {
        return;
    }
    for entry in &model.entries {
        let Some(session) = entry.key.session_kind() else {
            continue;
        };
        if state.requested.contains(&entry.key) {
            continue;
        }
        commands.write(SlCommand(Command::QueryChatHistoryPage {
            session,
            before: Some(MessageCursor::from_consumed(entry.lines.len())),
            limit: RECALL_LIMIT,
        }));
        state.requested.insert(entry.key);
    }
}

/// Whether a nearby chat line should appear: it carries text, is not a
/// typing-animation trigger, and is fully audible (mirrors `crate::chat`).
const fn is_displayable(chat_type: &ChatType, message: &str, audible: ChatAudible) -> bool {
    !matches!(chat_type, ChatType::StartTyping | ChatType::StopTyping)
        && !message.is_empty()
        && matches!(audible, ChatAudible::Fully)
}

/// Whether a typing notice changes what is shown. Second Life sends the
/// notices of a typist between a say's reach and a shout's too, marked
/// *barely audible* (`book/src/gridspec/chat.md`), and the reference shows
/// nothing of those: a resident sixty metres off is not "typing" at anybody.
/// A stop is always taken, so a typist who walked out of earshot mid-line
/// does not stay typing for good.
const fn typing_is_shown(typing: bool, audible: ChatAudible) -> bool {
    !typing || matches!(audible, ChatAudible::Fully)
}

// ---------------------------------------------------------------------------
// Selection / invites / close / spawn / refresh
// ---------------------------------------------------------------------------

/// Open (create if needed) and activate conversations requested from outside the
/// floater — the [`crate::people`] Friends "IM" action opening a one-to-one tab.
/// Ensures the conversation exists so the next [`spawn_conversation_tabs`] gives
/// it a view, selects it, and hands the strip back from any external pane.
///
/// A conversation not open yet is first asked of RLV (`@startim`), as the
/// reference's `LLAvatarActions::startIM` and `LLGroupActions::startIM` ask;
/// an open one is only selected, which no restriction stops.
fn open_conversations(
    mut opens: MessageReader<OpenConversation>,
    mut model: ResMut<ConversationModel>,
    mut focus: ResMut<StripFocus>,
    avatars: Option<Res<crate::world_api::AvatarState>>,
    mut rlv: RlvRefusals,
) {
    for open in opens.read() {
        let opening = match open.key {
            ConversationKey::Direct(agent) => Some((
                agent.uuid(),
                avatars.as_deref().map_or_else(
                    || agent.uuid().to_string(),
                    |avatars| avatars.label_text(agent),
                ),
            )),
            ConversationKey::Group(group) => Some((
                group.uuid(),
                model
                    .group_names
                    .get(&group)
                    .cloned()
                    .unwrap_or_else(|| group.uuid().to_string()),
            )),
            ConversationKey::Nearby | ConversationKey::Conference(_) => None,
        };
        if let Some((id, name)) = opening
            && !model.has_conversation(open.key)
            && !rlv.gate.allows_start_im(id)
        {
            info!("conversations: RLV forbids starting an IM with {name}");
            rlv.commands
                .trigger(RlvBlocked(RlvNotice::StartIm { recipient: name }));
            continue;
        }
        model.ensure(open.key);
        model.select(open.key);
        focus.external = false;
    }
}

/// Keep RLV's view of the open IM sessions ([`OpenImSessions`]) in step with
/// the conversations, so `@startim` lets a conversation already under way go
/// on (`RlvActions::hasOpenP2PSession`, `hasOpenGroupSession`).
fn publish_open_im_sessions(model: Res<ConversationModel>, mut open: ResMut<OpenImSessions>) {
    if !model.is_changed() {
        return;
    }
    let ids = model
        .entries
        .iter()
        .filter_map(|entry| match entry.key {
            ConversationKey::Direct(agent) => Some(agent.uuid()),
            ConversationKey::Group(group) => Some(group.uuid()),
            ConversationKey::Conference(session) => Some(session.get()),
            ConversationKey::Nearby => None,
        })
        .collect();
    // Written through `bypass_change_detection` and marked by hand, so a
    // frame that changed nothing the gate reads leaves it quiet.
    if open.bypass_change_detection().replace(ids) {
        open.set_changed();
    }
}

/// Start ad-hoc conferences (or invite more people into an open one) — the
/// [`StartConference`] verb every multi-selection of avatars routes to.
///
/// The list is cleaned first: our own agent is not an invitee (the grid puts us
/// in the session it creates for us), and a repeated id would invite the same
/// person twice. What is left decides the shape:
///
/// - **nobody** — nothing happens, rather than a conference of one;
/// - **one resident**, for a *new* conference — a plain one-to-one IM tab, the
///   count branch the reference's `Avatar.IM` makes so a caller does not have
///   to;
/// - **several** — one `StartConference` command under a freshly minted session
///   id, and the tab for it. The id is **temporary**: the grid answers with the
///   session's real id ([`SlSessionEvent::ChatSessionStarted`]), and
///   [`ingest_conversation_events`] moves the tab across.
///
/// Inviting into an *existing* conference keeps its session id, so one resident
/// is a perfectly good request there.
fn start_conferences(
    mut requests: MessageReader<StartConference>,
    identity: Res<SlIdentity>,
    translator: Translator,
    mut model: ResMut<ConversationModel>,
    mut commands: MessageWriter<SlCommand>,
    mut opens: MessageWriter<OpenConversation>,
    mut rlv: RlvRefusals,
) {
    for request in requests.read() {
        match conference_plan(&request.agents, identity.agent_id, request.into) {
            None => {}
            Some(ConferencePlan::Im(peer)) => {
                opens.write(OpenConversation {
                    key: ConversationKey::Direct(peer),
                });
            }
            Some(ConferencePlan::Conference { session, invitees }) => {
                // `@startim`: one invitee the agent may not IM stops the whole
                // conference, as `LLAvatarActions::startConference` refuses it.
                if let Some(&blocked) = invitees
                    .iter()
                    .find(|invitee| !rlv.gate.allows_start_im(invitee.uuid()))
                {
                    info!("conference: RLV forbids starting an IM with {blocked:?}");
                    rlv.commands.trigger(RlvBlocked(RlvNotice::StartConference {
                        recipient: blocked,
                    }));
                    continue;
                }
                // Two different requests: a conference that does not exist yet
                // is *started* under a freshly minted (temporary) id; one that
                // does is *invited into*, keeping the id it already has.
                let session_id = match session {
                    Some(open) => {
                        commands.write(SlCommand(Command::InviteToChatSession {
                            session_id: open,
                            invitees,
                        }));
                        open
                    }
                    None => {
                        let fresh = ImSessionId::from(Uuid::new_v4());
                        commands.write(SlCommand(Command::StartConference {
                            session_id: fresh,
                            invitees,
                            message: String::new(),
                        }));
                        // Name the tab the way the reference names a conference
                        // it started — its own `conference-title` string —
                        // until the start reply (or an invitation) supplies the
                        // session's real name.
                        model.note_conference_name(fresh, &translator.get(CONFERENCE_TITLE_KEY));
                        fresh
                    }
                };
                opens.write(OpenConversation {
                    key: ConversationKey::Conference(session_id),
                });
            }
        }
    }
}

/// What a [`StartConference`] request turns into — the pure half of
/// [`start_conferences`], so the count branch and the cleaning of the list are
/// testable without a grid.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ConferencePlan {
    /// One resident, and no session to add them to: a one-to-one IM.
    Im(AgentKey),
    /// A conference of `invitees` — `session` names the one to invite them
    /// into, or `None` to mint a fresh (temporary) id for a new one.
    Conference {
        /// The conference to invite into, or `None` for a new one.
        session: Option<ImSessionId>,
        /// Everyone to invite, in the order they were given.
        invitees: Vec<AgentKey>,
    },
}

/// Decide what a conference request means. Our own agent is dropped (the grid
/// puts us in the session it makes for us) and repeats are dropped (nobody is
/// invited twice); an empty result is no request at all.
fn conference_plan(
    agents: &[AgentKey],
    own: Option<AgentKey>,
    into: Option<ImSessionId>,
) -> Option<ConferencePlan> {
    let mut invitees: Vec<AgentKey> = Vec::new();
    for agent in agents {
        if own == Some(*agent) || invitees.contains(agent) {
            continue;
        }
        invitees.push(*agent);
    }
    let first = invitees.first().copied()?;
    if into.is_none() && invitees.len() == 1 {
        return Some(ConferencePlan::Im(first));
    }
    Some(ConferencePlan::Conference {
        session: into,
        invitees,
    })
}

/// Turn the avatar picker's answer to an **add-participants** press into a
/// conference: from a one-to-one that is the peer plus everyone picked (a new
/// ad-hoc session — the reference makes a fresh one too), and from a conference
/// it is an invitation of the picked into the session already open.
fn apply_participant_picks(
    mut picks: MessageReader<AvatarPicked>,
    buttons: Query<&AddParticipantsButton>,
    mut conferences: MessageWriter<StartConference>,
    mut closes: MessageWriter<CloseConversation>,
) {
    for pick in picks.read() {
        // The pick names the button that opened the picker, and the button
        // names its conversation.
        let Ok(AddParticipantsButton(key)) = buttons.get(pick.requester).copied() else {
            continue;
        };
        let picked = pick.picks.iter().map(|picked| picked.agent);
        match key {
            ConversationKey::Direct(peer) => {
                conferences.write(StartConference::with(
                    std::iter::once(peer).chain(picked).collect(),
                ));
                // The 1:1 does not survive the upgrade. A one-to-one session
                // *becomes* the conference — the reference closes the P2P
                // floater and re-homes it onto the new ad-hoc session
                // (`llfloaterimsession.cpp`'s `addP2PSessionParticipants`) —
                // and leaving both open is two tabs for one conversation, the
                // older of which the peer is no longer the only party to.
                //
                // Ordered after the conference in the same frame: it is
                // selected first, so closing this one never falls back to
                // Nearby.
                closes.write(CloseConversation { key });
            }
            ConversationKey::Conference(session) => {
                conferences.write(StartConference::adding(session, picked.collect()));
            }
            ConversationKey::Nearby | ConversationKey::Group(_) => {}
        }
    }
}

/// Ask the grid for the name of anyone we have a one-to-one tab with and cannot
/// name yet — the other half of titling a conversation *we* opened.
///
/// The request goes through the shared batched cache
/// ([`crate::world_api::AvatarState::request_name`]), so it costs one entry in
/// the frame's `UUIDNameRequest` / `GetDisplayNames` batch and is issued once
/// per agent however many surfaces ask. Only reached while the model changed,
/// and the mutable borrow is taken only when something is actually missing, so
/// an idle conversation list neither re-requests nor marks the cache dirty.
fn request_conversation_names(
    model: Res<ConversationModel>,
    mut avatars: ResMut<crate::world_api::AvatarState>,
) {
    if !model.is_changed() {
        return;
    }
    for peer in model.direct_peers() {
        if avatars.name_record(peer).is_none() {
            avatars.request_name(peer);
        }
    }
}

/// Carry a selection made **on the strip** — a click, or an arrow key on the
/// focused strip — into the model: a conversation tab selects its
/// conversation and hands the strip back from any external pane
/// ([`StripFocus`]); an [`ExternalStripTab`] gives the strip to its pane.
///
/// Runs before [`refresh_conversations`], which writes the model's own
/// selections back onto the strip: the other order would overwrite a click with
/// the selection it replaced before this ever read it. Both halves write only
/// on a real difference, so the refresh's write, heard here a frame later, is
/// a no-op.
fn follow_strip_selection(
    ui: Option<Res<ConversationsUi>>,
    strips: Query<&TabStrip, Changed<TabStrip>>,
    tabs: Query<(&TabButton, Option<&ConversationTab>, Has<ExternalStripTab>)>,
    mut model: ResMut<ConversationModel>,
    mut focus: ResMut<StripFocus>,
) {
    let Some(ui) = ui else {
        return;
    };
    let strip = ui.strip.strip;
    let Ok(state) = strips.get(strip) else {
        return;
    };
    let Some((conversation, external)) = tabs
        .iter()
        .find(|(tab, _, _)| tab.strip == strip && tab.index == state.active)
        .map(|(_, conversation, external)| (conversation.copied(), external))
    else {
        return;
    };
    if let Some(ConversationTab(key)) = conversation {
        if model.active_key() != key {
            model.select(key);
        }
        if focus.is_external() {
            focus.external = false;
        }
    } else if external && !focus.is_external() {
        focus.take_external();
    }
}

/// Close conversations: remove them from the model and despawn their view nodes.
fn close_conversations(
    mut closes: MessageReader<CloseConversation>,
    mut model: ResMut<ConversationModel>,
    mut ui: Option<ResMut<ConversationsUi>>,
    mut commands: Commands,
) {
    let Some(ui) = ui.as_deref_mut() else {
        return;
    };
    for close in closes.read() {
        if model.close(close.key)
            && let Some(view) = ui.views.remove(&close.key)
        {
            // Drop the tab and the pane (their children go with them).
            ui.strip.remove_tab(&mut commands, view.tab.button);
            commands.entity(view.panel).despawn();
        }
    }
}

/// Spawn a view for any model conversation that does not have one yet (a newly
/// discovered IM / group / conference), and drop the view of any conversation
/// the model no longer has. Nearby is seeded at startup.
///
/// The pruning half is what lets a conversation **move** keys
/// ([`ConversationModel::rekey`], when the grid renames the session we started):
/// the tab's press observer captured its key, so the stale view is despawned and
/// a fresh one spawned under the new key rather than re-labelled in place. Every
/// other removal goes through [`close_conversations`], which drops both halves
/// itself, so this normally finds nothing.
fn spawn_conversation_tabs(
    mut commands: Commands,
    model: Res<ConversationModel>,
    mut ui: Option<ResMut<ConversationsUi>>,
) {
    let Some(ui) = ui.as_deref_mut() else {
        return;
    };
    let stale: Vec<ConversationKey> = ui
        .views
        .keys()
        .copied()
        .filter(|key| model.index_of(*key).is_none())
        .collect();
    for key in stale {
        if let Some(view) = ui.views.remove(&key) {
            ui.strip.remove_tab(&mut commands, view.tab.button);
            commands.entity(view.panel).despawn();
        }
    }
    let (strip, panel_area) = (ui.strip, ui.panel_area);
    for entry in &model.entries {
        if ui.views.contains_key(&entry.key) {
            continue;
        }
        let view = spawn_conversation_view(
            &mut commands,
            strip,
            panel_area,
            entry.key,
            CHROME_FONT_SIZE,
        );
        ui.views.insert(entry.key, view);
    }
}

/// The read-only resources the conversation refresh resolves its labels and
/// colours against — grouped as one parameter, which also keeps the refresh
/// inside Bevy's system-parameter arity.
#[derive(SystemParam)]
struct RefreshContext<'w, 's> {
    /// The palette / preference source the transcript colours read.
    settings: Option<Res<'w, crate::settings::ViewerSettings>>,
    /// The contact sets, for a member's set colour and its alias revision.
    sets: Option<Res<'w, crate::contact_sets::ContactSets>>,
    /// The shared avatar cache, for a one-to-one tab's *shown* name.
    avatars: Option<Res<'w, crate::world_api::AvatarState>>,
    /// What the shared chat colour chain reads about a speaker.
    colors: sl_viewer_chat::chat_colors::ChatColorFacts<'w, 's>,
}

/// Keep the view in step with the model: each tab's label and attention state,
/// the strip's active tab, the active pane's visibility, the typing line,
/// and each transcript node when its revision has advanced.
fn refresh_conversations(
    model: Res<ConversationModel>,
    focus: Res<StripFocus>,
    mut ui: Option<ResMut<ConversationsUi>>,
    translator: Translator,
    mut chrome: ConversationChrome,
    context: RefreshContext,
    mut memo: RefreshMemo,
) {
    let RefreshContext {
        settings,
        sets,
        avatars,
        colors,
    } = context;
    let Some(ui) = ui.as_deref_mut() else {
        return;
    };
    // Force every transcript to rebuild when the chat palette changes (a live
    // colour-picker drag, a skin switch), so a recolour does not wait for the
    // next arriving line. `u64::MAX` is the established force-rebuild marker.
    let palette = [
        crate::skin_colors::SETTING_CHAT_SELF,
        crate::skin_colors::SETTING_CHAT_OTHERS,
        crate::skin_colors::SETTING_CHAT_OBJECTS,
        crate::skin_colors::SETTING_CHAT_SYSTEM,
        crate::skin_colors::SETTING_CHAT_IM,
        crate::skin_colors::SETTING_CHAT_SCRIPT_ERROR,
        crate::skin_colors::SETTING_CHAT_FRIENDS,
        crate::skin_colors::SETTING_CHAT_MUTED,
        crate::skin_colors::SETTING_CHAT_LINDEN,
    ]
    .map(|name| crate::skin_colors::setting_color(settings.as_deref(), name));
    // And when who a speaker is to the user moves — a new friend, a block, a
    // contact-set change, an RLV `@shownames` — which recolours their lines.
    if colors.is_changed() {
        for view in ui.views.values_mut() {
            view.rendered_revision = u64::MAX;
        }
    }
    if *memo.last_palette != Some(palette) {
        if memo.last_palette.is_some() {
            for view in ui.views.values_mut() {
                view.rendered_revision = u64::MAX;
            }
        }
        *memo.last_palette = Some(palette);
    }
    // The same force-rebuild when the user's names for people move: an alias
    // given (or cleared) renames that speaker throughout the transcript at once,
    // rather than from the next line they say onwards.
    let alias_revision = sets
        .as_deref()
        .map(crate::contact_sets::ContactSets::alias_revision);
    if *memo.last_alias_revision != alias_revision {
        if memo.last_alias_revision.is_some() {
            for view in ui.views.values_mut() {
                view.rendered_revision = u64::MAX;
            }
        }
        *memo.last_alias_revision = alias_revision;
    }
    // The skin's transcript band colours, landed on the floater root by the
    // `.sk-conversations` CSS rule; the reference values are the fallback for a
    // skin that does not style them.
    let bands = chrome
        .band_colors
        .get(ui.floater_root)
        .copied()
        .unwrap_or_default();
    let active_key = model.active_key();
    let you = translator.get(YOU_LABEL_KEY);
    let nearby_title = translator.get(NEARBY_TITLE_KEY);

    for entry in &model.entries {
        let Some(view) = ui.views.get_mut(&entry.key) else {
            continue;
        };
        // A conversation reads as active only while a conversation pane owns the
        // strip; if an external pane (the People tab) holds it, every conversation
        // pane is suppressed and no conversation tab highlights.
        let is_active = !focus.is_external() && entry.key == active_key;
        let flashing = entry.unread > 0 && !is_active;

        // Tab label: resolved title + unread badge. A one-to-one prefers the
        // *shown* name from the shared avatar cache — the user's pseudonym,
        // else the display name — so a tab agrees with the name tag over the
        // same avatar's head; the model's own harvested copy is the fallback
        // for a peer that cache no longer holds.
        let title = match model.title(entry.key) {
            ConversationTitle::Nearby => nearby_title.clone(),
            ConversationTitle::Named(name) => match entry.key {
                ConversationKey::Direct(peer) => avatars
                    .as_deref()
                    .and_then(|avatars| avatars.shown_name_of(peer))
                    .map_or(name, ToOwned::to_owned),
                _other => name,
            },
        };
        let label = tab_label(&title, entry.unread, is_active);
        set_node_text(&mut chrome.texts, view.tab.label, &label);

        // The model's selection onto the strip. The selected look is the
        // widget's `:checked`, and a tab with unread lines says only that it
        // wants attention — whether that blinks is the skin's `.sk-attention`.
        if is_active && let Ok(tab) = chrome.tabs.get(view.tab.button) {
            select_strip_tab(&mut chrome.strips, ui.strip.strip, tab.index);
        }
        set_state_class_on(
            &mut chrome.classes,
            view.tab.button,
            ATTENTION_CLASS,
            flashing,
        );

        // Pane visibility — only the active pane is laid out.
        set_display(&mut chrome.nodes, view.panel, is_active);

        // The typing line: "X is typing…", hidden when nobody is.
        let typing = typing_status(&translator, &entry.typing);
        set_display(&mut chrome.nodes, view.typing_text, typing.is_some());
        if let Some(status) = typing {
            set_node_text(&mut chrome.texts, view.typing_text, &status);
        }

        // Transcript, only when a new line landed: rebuild the line column — one
        // linkified row per line, in the reference's three bands (grey persisted
        // recall, muted-green server-fetched history, then the live lines in
        // white) — so speaker names and body URLs / SLURLs render clickable.
        // The server band is de-duplicated against the recall band by speaker +
        // text at render time, so it stays correct whichever of the two replies
        // (local recall vs the HTTP fetch) lands first. Rebuilt (not appended)
        // on the revision change, matching the previous whole-string cadence;
        // the live transcript is bounded by `HISTORY_CAP`.
        if view.rendered_revision != entry.revision {
            view.rendered_revision = entry.revision;
            chrome
                .commands
                .entity(view.transcript_column)
                .despawn_related::<Children>();
            // The historical bands keep their skin colours (grey local recall,
            // muted-green server history) so backlog reads as distinct from
            // live chat; live lines take the user-tunable per-speaker colour of
            // the colors & skins tab. `None` marks a live line — coloured by
            // speaker at render time — while a `Some(band)` line keeps its band.
            let server_band =
                filter_server_band(&entry.recall, &entry.lines, &entry.server_history);
            let banded_lines = entry
                .recall
                .iter()
                .map(|line| (line, Some(bands.recall)))
                .chain(
                    server_band
                        .into_iter()
                        .map(|line| (line, Some(bands.server_history))),
                )
                .chain(entry.lines.iter().map(|line| (line, None)));
            let render = TranscriptRender {
                key: entry.key,
                font_size: transcript_font_size_for_step(transcript_font_step(settings.as_deref())),
                settings: settings.as_deref(),
                colors: Some(&colors),
                you: &you,
            };
            for (line, band) in banded_lines {
                // The user's own name for the speaker, if they gave one — read
                // at render, so an alias given now renames the backlog too.
                let alias = match line.speaker_link {
                    SpeakerLink::Agent(agent) => {
                        sets.as_deref().and_then(|sets| sets.shown_alias_of(agent))
                    }
                    SpeakerLink::Own | SpeakerLink::Object(_) | SpeakerLink::None => None,
                };
                spawn_transcript_line(
                    &mut chrome.commands,
                    view.transcript_column,
                    &render,
                    line,
                    band,
                    alias.as_deref(),
                );
            }
            // Pin the scroll to the newest line.
            if let Ok(mut scroll) = chrome.scrolls.get_mut(view.transcript_scroll) {
                scroll.0.y = SCROLL_TO_BOTTOM;
            }
        }
    }
}

/// What one transcript's lines are drawn with: whose transcript it is (the
/// palette differs between Nearby and the IM tabs), the size, the colour
/// source and the localized label for our own lines.
struct TranscriptRender<'render> {
    /// The conversation the transcript belongs to.
    key: ConversationKey,
    /// The transcript font size, in logical pixels.
    font_size: f32,
    /// The palette / preference source the live lines' colours read.
    settings: Option<&'render crate::settings::ViewerSettings>,
    /// What the shared chat colour chain reads about a speaker; `None` where
    /// no world backs the transcript (the gallery specimen), whose residents'
    /// lines then take the tab's plain colour.
    colors: Option<&'render sl_viewer_chat::chat_colors::ChatColorFacts<'render, 'render>>,
    /// The localized "You" our own lines are labelled with.
    you: &'render str,
}

/// Spawn one transcript line into `column`: a linkified row (speaker name and
/// any URLs clickable), in its history `band` colour, or — a live line, `None`
/// — the speaker's palette colour. `alias` is the user's own name for the
/// speaker, when they gave one.
fn spawn_transcript_line(
    commands: &mut Commands,
    column: Entity,
    render: &TranscriptRender,
    line: &TranscriptLine,
    band: Option<Color>,
    alias: Option<&str>,
) {
    let mut style = LinkTextStyle::at(render.font_size);
    // An own line keeps its speaker link (the echo links to the agent's
    // profile) but takes the self colour.
    let colour_of = if line.own {
        SpeakerLink::Own
    } else {
        line.speaker_link
    };
    // A script's debug line routed to nearby chat wears the script-error
    // colour, so it does not read as something the object said.
    style.plain_color = band.unwrap_or_else(|| {
        if line.chat_type == Some(ChatType::DebugChannel) {
            crate::skin_colors::setting_color(
                render.settings,
                crate::skin_colors::SETTING_CHAT_SCRIPT_ERROR,
            )
        } else {
            transcript_line_color(render.key, colour_of, render.settings, render.colors)
        }
    });
    spawn_linkified_text(commands, column, &line_text(line, render.you, alias), style);
}

/// The server-history lines to render: `server` minus any line whose
/// `(speaker, body)` pair the tab already shows, in the grey `recall` band or
/// among the `live` lines. The backlog is the session's lines so far, so it
/// holds what the local transcript recalled and what this session heard
/// live — above all the line that opened the session, which arrives inside
/// the invitation (no session ring to de-duplicate it against) and is fetched
/// again on joining; each would otherwise show twice. Order-independent (pure
/// filtering), so it is correct whichever reply landed first.
fn filter_server_band<'history>(
    recall: &[TranscriptLine],
    live: &VecDeque<TranscriptLine>,
    server: &'history [TranscriptLine],
) -> Vec<&'history TranscriptLine> {
    server
        .iter()
        .filter(|line| {
            !recall
                .iter()
                .chain(live)
                .any(|shown| shown.body == line.body && same_speaker(shown, line))
        })
        .collect()
}

/// Whether two transcript lines are by the same speaker. The bands name a
/// speaker differently (a recalled or live line by the name the viewer
/// shows, a fetched one by the legacy name the server sent), so an avatar is
/// matched by its key, our own lines match each other, and only a line with
/// no usable key (an object, a system line, an unresolved recalled sender)
/// falls back to the name.
fn same_speaker(one: &TranscriptLine, other: &TranscriptLine) -> bool {
    match (&one.speaker_link, &other.speaker_link) {
        (SpeakerLink::Own, SpeakerLink::Own) => true,
        (SpeakerLink::Agent(one_key), SpeakerLink::Agent(other_key))
            if !one_key.uuid().is_nil() && !other_key.uuid().is_nil() =>
        {
            one_key == other_key
        }
        _other => one.own == other.own && one.speaker == other.speaker,
    }
}

/// The "X is typing…" / "several are typing…" status for a typing set, or `None`
/// when nobody is typing.
fn typing_status(translator: &Translator, typing: &BTreeMap<AgentKey, String>) -> Option<String> {
    let mut names = typing.values();
    let first = names.next()?;
    if names.next().is_some() {
        Some(translator.get(TYPING_MANY_KEY))
    } else {
        Some(translator.format(TYPING_ONE_KEY, &TransArgs::new().text("name", first)))
    }
}

/// Make the strip's tab at `index` the active one, guarded so an unchanged
/// selection does not mark the strip changed (which [`follow_strip_selection`]
/// would otherwise hear every frame). The widget's own reconcile moves
/// `Checked` to follow.
pub(crate) fn select_strip_tab(strips: &mut Query<&mut TabStrip>, strip: Entity, index: usize) {
    if let Ok(mut state) = strips.get_mut(strip)
        && state.active != index
    {
        state.active = index;
    }
}

/// Toggle a node between shown (`Flex`) and hidden (`None`) only on a real change.
fn set_display(nodes: &mut Query<&mut Node>, entity: Entity, shown: bool) {
    let wanted = if shown { Display::Flex } else { Display::None };
    if let Ok(mut node) = nodes.get_mut(entity)
        && node.display != wanted
    {
        node.display = wanted;
    }
}

// ---------------------------------------------------------------------------
// Input routing
// ---------------------------------------------------------------------------

/// Route each tab's chat-input submit to the right send, and echo our own IM /
/// group / conference line into its transcript.
///
/// The Nearby tab is a local-chat widget, so its line arrives as a
/// [`LocalChatSubmit`] mapped to `Command::Chat` (the sim echoes it back, so no
/// local echo); every other tab is a plain chat-input, so its line arrives as a
/// [`ChatInputSubmit`] mapped to the session's IM / group / conference send.
fn route_conversation_input(
    ui: Option<Res<ConversationsUi>>,
    mut model: ResMut<ConversationModel>,
    mut chat_submits: MessageReader<ChatInputSubmit>,
    mut local_submits: MessageReader<LocalChatSubmit>,
    mut commands: MessageWriter<SlCommand>,
    rlv: RlvGate,
    mut nearby: NearbyChatSender,
) {
    let Some(ui) = ui.as_deref() else {
        // Drain so a pre-spawn submit is not replayed once the floater exists.
        chat_submits.clear();
        local_submits.clear();
        return;
    };

    // Nearby: the local-chat widget's resolved channel / volume / message.
    for submit in local_submits.read() {
        if submit.field != ui.nearby_field {
            continue;
        }
        commands.write_batch(nearby.commands_for(submit).into_iter().map(SlCommand));
    }

    // IM / group / conference: find the tab whose input field this came from.
    for submit in chat_submits.read() {
        let Some((&key, _view)) = ui
            .views
            .iter()
            .find(|(_key, view)| view.input_field == submit.field)
        else {
            continue;
        };
        // The Nearby field also emits a raw ChatInputSubmit (its widget wraps the
        // base one); it is handled above via LocalChatSubmit, so skip it here so a
        // local line is never re-sent as an IM.
        if key.is_nearby() {
            continue;
        }
        // `@sendim`: the line goes out as the blocked notice instead, and the
        // transcript shows what was actually sent, as the reference's does.
        let message = rlv.outgoing_im_text(im_recipient(key), &submit.text);
        if let Some(command) = command_for(key, message.clone()) {
            commands.write(SlCommand(command));
            // Echo our own line: the grid does not send IM / group / conference
            // messages back to their sender.
            model.push_own(key, &message);
        }
    }
}

/// Scroll the active conversation's transcript with the mouse wheel.
///
/// `bevy_ui` clips a scroll node but does not move it — the app owns the wheel,
/// mirroring [`crate::gallery`] and the virtual list. The offset floors at zero;
/// `bevy_ui` clamps the far end to the scrollable range at layout.
fn scroll_active_transcript(
    wheel: Res<AccumulatedMouseScroll>,
    ui: Option<Res<ConversationsUi>>,
    model: Res<ConversationModel>,
    mut scrolls: Query<&mut ScrollPosition>,
) {
    if wheel.delta.y.abs() < f32::EPSILON {
        return;
    }
    let Some(ui) = ui.as_deref() else {
        return;
    };
    let Some(view) = ui.views.get(&model.active_key()) else {
        return;
    };
    let delta = match wheel.unit {
        MouseScrollUnit::Line => wheel.delta.y * LINE_SCROLL_PIXELS,
        MouseScrollUnit::Pixel => wheel.delta.y,
    };
    if let Ok(mut scroll) = scrolls.get_mut(view.transcript_scroll) {
        scroll.0.y = (scroll.0.y - delta).max(0.0);
    }
}

/// Keep the Conversations floater's **dock host** anchored to the nearby-chat bar
/// at the bottom leading corner: its bottom edge sits at the **top of the bottom
/// area**, so a floater docked into it rests directly **above the nearby-chat
/// bar** when the bar is shown, and drops into the bar's place when the bar is
/// toggled off (the bottom area shrinks with it).
///
/// The host is an absolute, bottom-pinned container (empty and invisible until the
/// floater docks into it); pinning its `block_end` to the measured bottom-area
/// height makes it track the bar. This is what relocates *where* this floater
/// docks — from the shared top-trailing host to the bottom-left — while leaving
/// the dock button and free-floating tear-off intact. Only written on a real
/// change, so an idle UI does not churn layout. Mirrors
/// [`crate::chat::position_chat_overlay`], which anchors the chat overlay above
/// the same area.
fn position_conversations_dock_host(
    hosts: Query<Entity, With<ConversationsDockHost>>,
    bottom_area: Option<Res<BottomArea>>,
    computed: Query<&ComputedNode>,
    mut insets: Query<&mut LogicalInset>,
) {
    let (Ok(host), Some(bottom_area)) = (hosts.single(), bottom_area) else {
        return;
    };
    let Ok(area_node) = computed.get(bottom_area.area) else {
        return;
    };
    let area_height = area_node.size().y * area_node.inverse_scale_factor();
    // Pin the host's bottom edge to the top of the bottom area (above the chat bar,
    // or in its place when the bar is off); the host content-sizes upward from
    // there to fit the docked floater.
    let wanted = LogicalInset(LogicalRect {
        inline_start: Val::Px(DOCK_INSET),
        block_end: Val::Px(area_height),
        ..LogicalRect::AUTO
    });
    if let Ok(mut inset) = insets.get_mut(host)
        && *inset != wanted
    {
        *inset = wanted;
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AttentionPolicy, Command, ConferencePlan, ConversationKey, ConversationModel,
        ConversationNotice, ConversationTitle, LineCue, MuteModel, SpeakerLink, TranscriptLine,
        command_for, conference_plan, conversation_readouts, line_text, tab_address, tab_label,
    };
    use bevy::app::{App, Update};
    use bevy::prelude::{Messages, World};
    use pretty_assertions::assert_eq;
    use sl_automation_proto::{
        ChatKind, ConversationReadout, ConversationRef, SpeakerKind, TranscriptLine as ReadoutLine,
    };
    use sl_client_bevy::{
        AgentKey, ChatAudible, ChatMessage, ChatSessionKind, ChatSource, ChatType, GroupKey,
        ImDialog, ImSessionId, InstantMessage, InviteChannel, MuteEntry, MuteFlags, MuteType,
        NearbyHistoryLine, ObjectKey, RegionCoordinates, ServerHistoryMessage, SessionMessage,
        SlCommand, SlEvent, SlIdentity, SlSessionEvent, Uuid,
    };
    use sl_viewer_platform::url_linkify::{TextRun, linkify};
    use std::collections::VecDeque;

    /// A tab's test address names its conversation as the automation readout
    /// does, kind and id, whatever its caption says.
    #[test]
    fn a_tab_is_addressed_by_its_conversation() {
        let id = Uuid::from_u128(0xc0f);
        assert_eq!(
            [
                ConversationKey::Nearby,
                ConversationKey::Direct(AgentKey::from(id)),
                ConversationKey::Group(GroupKey::from(id)),
                ConversationKey::Conference(ImSessionId::from(id)),
            ]
            .map(tab_address),
            [
                "conversations-tab:nearby".to_owned(),
                format!("conversations-tab:direct:{id}"),
                format!("conversations-tab:group:{id}"),
                format!("conversations-tab:conference:{id}"),
            ]
        );
    }

    /// The automation readout is the live transcript of every tab, in tab
    /// order: how nearby lines were said and who said them, the grid's echo of
    /// the own local chat as an own line, a direct session's unread count — and
    /// not the recall band an earlier session's log fills in above it.
    #[test]
    fn the_automation_readout_is_the_live_transcript() {
        let own = AgentKey::from(Uuid::from_u128(1));
        let other = AgentKey::from(Uuid::from_u128(2));
        let door = ObjectKey::from(Uuid::from_u128(3));
        let mut world = World::new();
        assert_eq!(conversation_readouts(&mut world), Vec::new(), "no model");
        world.insert_resource(SlIdentity {
            agent_id: Some(own),
            ..SlIdentity::default()
        });
        let mut model = ConversationModel::default();
        model.push_nearby(
            "Door",
            &ChatSource::Object(door),
            ChatType::Shout,
            "Locked",
            None,
        );
        model.push_nearby(
            "Own Resident",
            &ChatSource::Agent(own),
            ChatType::Normal,
            "hi",
            Some(own),
        );
        model.push_nearby(
            "Region",
            &ChatSource::System,
            ChatType::Region,
            "Restart",
            None,
        );
        model.push_remote(
            ConversationKey::Direct(other),
            other,
            "Two Resident",
            "psst",
        );
        model.push_own(ConversationKey::Direct(other), "hello back");
        model.set_nearby_recall(vec![TranscriptLine {
            own: false,
            speaker: "Old".to_owned(),
            speaker_link: SpeakerLink::None,
            body: "yesterday".to_owned(),
            chat_type: None,
            stamp: None,
        }]);
        world.insert_resource(model);
        let line = |own: bool,
                    speaker: &str,
                    speaker_id: Option<Uuid>,
                    speaker_kind: SpeakerKind,
                    chat_kind: Option<ChatKind>,
                    text: &str| ReadoutLine {
            own,
            speaker: speaker.to_owned(),
            speaker_id,
            speaker_kind,
            chat_kind,
            text: text.to_owned(),
        };
        assert_eq!(
            conversation_readouts(&mut world),
            vec![
                ConversationReadout {
                    conversation: ConversationRef::Nearby,
                    unread: 0,
                    lines: vec![
                        line(
                            false,
                            "Door",
                            Some(door.uuid()),
                            SpeakerKind::Object,
                            Some(ChatKind::Shout),
                            "Locked"
                        ),
                        line(
                            true,
                            "Own Resident",
                            Some(own.uuid()),
                            SpeakerKind::Agent,
                            Some(ChatKind::Normal),
                            "hi"
                        ),
                        line(
                            false,
                            "Region",
                            None,
                            SpeakerKind::System,
                            Some(ChatKind::Region),
                            "Restart"
                        ),
                    ],
                },
                ConversationReadout {
                    conversation: ConversationRef::Direct(other.uuid()),
                    unread: 1,
                    lines: vec![
                        line(
                            false,
                            "Two Resident",
                            Some(other.uuid()),
                            SpeakerKind::Agent,
                            None,
                            "psst"
                        ),
                        line(
                            true,
                            "",
                            Some(own.uuid()),
                            SpeakerKind::Agent,
                            None,
                            "hello back"
                        ),
                    ],
                },
            ]
        );
    }

    /// The transcript colour chooser: the Nearby tab colours by speaker, every
    /// IM-flavoured tab colours own lines self and everything else IM.
    #[test]
    fn transcript_colors_choose_by_tab_and_speaker() {
        let palette = |name: &str| crate::skin_colors::setting_color(None, name);
        // Without the chain's facts, as the gallery specimen draws.
        let transcript_line_color = |key, link| super::transcript_line_color(key, link, None, None);
        let agent = SpeakerLink::Agent(AgentKey::from(Uuid::from_u128(1)));
        let object = SpeakerLink::Object(ObjectKey::from(Uuid::from_u128(2)));
        let nearby = ConversationKey::Nearby;
        assert_eq!(
            transcript_line_color(nearby, SpeakerLink::Own),
            palette(crate::skin_colors::SETTING_CHAT_SELF)
        );
        assert_eq!(
            transcript_line_color(nearby, agent),
            palette(crate::skin_colors::SETTING_CHAT_OTHERS)
        );
        assert_eq!(
            transcript_line_color(nearby, object),
            palette(crate::skin_colors::SETTING_CHAT_OBJECTS)
        );
        assert_eq!(
            transcript_line_color(nearby, SpeakerLink::None),
            palette(crate::skin_colors::SETTING_CHAT_SYSTEM)
        );

        let direct = ConversationKey::Direct(AgentKey::from(Uuid::from_u128(3)));
        assert_eq!(
            transcript_line_color(direct, SpeakerLink::Own),
            palette(crate::skin_colors::SETTING_CHAT_SELF)
        );
        assert_eq!(
            transcript_line_color(direct, agent),
            palette(crate::skin_colors::SETTING_CHAT_IM)
        );
        let group = ConversationKey::Group(GroupKey::from(Uuid::from_u128(4)));
        assert_eq!(
            transcript_line_color(group, agent),
            palette(crate::skin_colors::SETTING_CHAT_IM)
        );
        let conference = ConversationKey::Conference(ImSessionId::from(Uuid::from_u128(5)));
        assert_eq!(
            transcript_line_color(conference, SpeakerLink::None),
            palette(crate::skin_colors::SETTING_CHAT_IM)
        );
    }

    /// A shared reference to `key`'s conversation in `model`, if it exists — the
    /// test-side lookup (the model has no non-test accessor for it).
    fn get(model: &ConversationModel, key: ConversationKey) -> Option<&super::Conversation> {
        model
            .index_of(key)
            .and_then(|index| model.entries.get(index))
    }

    /// A fresh model has the Nearby tab, active, and nothing else.
    #[test]
    fn seeds_the_nearby_tab_active() {
        let model = ConversationModel::default();
        assert_eq!(model.active_key(), ConversationKey::Nearby);
        assert_eq!(model.entries.len(), 1);
    }

    /// A remote IM creates a Direct tab, appends the line, and — because it is not
    /// the active tab — counts one unread.
    #[test]
    fn remote_im_creates_tab_and_counts_unread() {
        let mut model = ConversationModel::default();
        let peer = AgentKey::from(Uuid::from_u128(2));
        model.push_remote(ConversationKey::Direct(peer), peer, "Avatar One", "hi");
        assert_eq!(model.index_of(ConversationKey::Direct(peer)), Some(1));
        assert_eq!(model.entries.get(1).map(|entry| entry.lines.len()), Some(1));
        assert_eq!(model.entries.get(1).map(|entry| entry.unread), Some(1));
    }

    /// `clrchat` empties the Nearby transcript and leaves the other tabs.
    #[test]
    fn clearing_nearby_chat_empties_only_nearby() {
        let mut model = ConversationModel::default();
        let peer = AgentKey::from(Uuid::from_u128(4));
        model.push_nearby(
            "Avatar Three",
            &ChatSource::Agent(peer),
            ChatType::Normal,
            "hello",
            None,
        );
        model.push_remote(ConversationKey::Direct(peer), peer, "Avatar Three", "psst");
        model.clear_nearby();
        assert_eq!(
            model
                .entries
                .iter()
                .map(|entry| entry.lines.len())
                .collect::<Vec<_>>(),
            vec![0, 1]
        );
        assert_eq!(model.entries.first().map(|entry| entry.unread), Some(0));
    }

    /// Selecting a tab makes it active and clears its unread count.
    #[test]
    fn selecting_clears_unread() {
        let mut model = ConversationModel::default();
        let peer = AgentKey::from(Uuid::from_u128(3));
        model.push_remote(ConversationKey::Direct(peer), peer, "Avatar Two", "yo");
        model.select(ConversationKey::Direct(peer));
        assert_eq!(model.active_key(), ConversationKey::Direct(peer));
        assert_eq!(model.entries.get(1).map(|entry| entry.unread), Some(0));
    }

    /// The grid's echo of the agent's own nearby chat is an own line — the
    /// self colour — that keeps its speaker's name and profile link; another
    /// avatar's line is not.
    #[test]
    fn the_echo_of_own_nearby_chat_is_an_own_line() {
        let own = AgentKey::from(Uuid::from_u128(1));
        let other = AgentKey::from(Uuid::from_u128(2));
        let mut model = ConversationModel::default();
        model.push_nearby(
            "Own Resident",
            &ChatSource::Agent(own),
            ChatType::Normal,
            "mine",
            Some(own),
        );
        model.push_nearby(
            "Other Resident",
            &ChatSource::Agent(other),
            ChatType::Normal,
            "theirs",
            Some(own),
        );
        let lines: Vec<(bool, String, SpeakerLink)> = model
            .entries
            .first()
            .map(|entry| {
                entry
                    .lines
                    .iter()
                    .map(|line| (line.own, line.speaker.clone(), line.speaker_link))
                    .collect()
            })
            .unwrap_or_default();
        assert_eq!(
            lines,
            vec![
                (true, "Own Resident".to_owned(), SpeakerLink::Agent(own)),
                (
                    false,
                    "Other Resident".to_owned(),
                    SpeakerLink::Agent(other)
                ),
            ]
        );
    }

    /// A line to the active tab never counts as unread.
    #[test]
    fn active_tab_has_no_unread() {
        let mut model = ConversationModel::default();
        model.push_nearby(
            "Avatar Three",
            &ChatSource::System,
            ChatType::Normal,
            "hello",
            None,
        );
        assert_eq!(model.entries.first().map(|entry| entry.unread), Some(0));
    }

    /// The transcript is bounded to the history cap.
    #[test]
    fn transcript_is_bounded() {
        let mut model = ConversationModel::default();
        let peer = AgentKey::from(Uuid::from_u128(4));
        for index in 0..(super::HISTORY_CAP + 50) {
            model.push_remote(
                ConversationKey::Direct(peer),
                peer,
                "Avatar Four",
                &format!("line {index}"),
            );
        }
        assert_eq!(
            model.index_of(ConversationKey::Direct(peer)),
            Some(1),
            "the direct tab exists"
        );
        assert_eq!(
            model.entries.get(1).map(|entry| entry.lines.len()),
            Some(super::HISTORY_CAP)
        );
    }

    /// A group tab is titled by its harvested name once known, and by a short id
    /// until then.
    #[test]
    fn group_title_resolves_from_the_name_cache() {
        let mut model = ConversationModel::default();
        let group = GroupKey::from(Uuid::from_u128(0x1234_5678_9abc));
        model.ensure(ConversationKey::Group(group));
        assert!(matches!(
            model.title(ConversationKey::Group(group)),
            ConversationTitle::Named(_)
        ));
        model.note_group_name(group, "My Cool Group");
        assert_eq!(
            model.title(ConversationKey::Group(group)),
            ConversationTitle::Named("My Cool Group".to_owned())
        );
    }

    /// Closing a conversation removes it; if it was active the selection falls
    /// back to Nearby. The Nearby tab itself cannot be closed.
    #[test]
    fn closing_removes_and_falls_back_to_nearby() {
        let mut model = ConversationModel::default();
        let peer = AgentKey::from(Uuid::from_u128(5));
        model.push_remote(ConversationKey::Direct(peer), peer, "Avatar Five", "hi");
        model.select(ConversationKey::Direct(peer));
        assert_eq!(model.close(ConversationKey::Direct(peer)), true);
        assert_eq!(model.index_of(ConversationKey::Direct(peer)), None);
        assert_eq!(model.active_key(), ConversationKey::Nearby);
        // Nearby is never closable.
        assert_eq!(model.close(ConversationKey::Nearby), false);
        assert_eq!(model.entries.len(), 1);
    }

    /// Typing sets the typist; their message clears it.
    #[test]
    fn typing_and_message_lifecycle() {
        let mut model = ConversationModel::default();
        let group = GroupKey::from(Uuid::from_u128(6));
        model.ensure(ConversationKey::Group(group));
        let typist = AgentKey::from(Uuid::from_u128(7));
        model.set_typing(
            ConversationKey::Group(group),
            typist,
            "Avatar Six",
            true,
            false,
        );
        assert_eq!(
            get(&model, ConversationKey::Group(group)).map(|c| c.typing.len()),
            Some(1)
        );
        // A message clears the sender's typing flag.
        model.push_remote(ConversationKey::Group(group), typist, "Avatar Six", "hey");
        let entry = get(&model, ConversationKey::Group(group));
        assert_eq!(entry.map(|c| c.typing.is_empty()), Some(true));
    }

    /// ImTyping resolves to an existing group / conference session, else the
    /// one-to-one IM with the typist.
    #[test]
    fn typing_key_prefers_existing_sessions() {
        let mut model = ConversationModel::default();
        let session = Uuid::from_u128(8);
        let agent = AgentKey::from(Uuid::from_u128(9));
        // No session yet → a one-to-one IM with the typist.
        assert_eq!(
            model.typing_key(agent, session),
            ConversationKey::Direct(agent)
        );
        // With a group session on that id → the group.
        model.ensure(ConversationKey::Group(GroupKey::from(session)));
        assert_eq!(
            model.typing_key(agent, session),
            ConversationKey::Group(GroupKey::from(session))
        );
    }

    /// A one-to-one typing start opens no conversation by default — the typist
    /// shows only once there is one — and opens it with the announcement on.
    #[test]
    fn a_typing_start_opens_an_im_only_when_announcing() {
        let mut model = ConversationModel::default();
        let peer = AgentKey::from(Uuid::from_u128(12));
        let key = ConversationKey::Direct(peer);
        model.set_typing(key, peer, "Avatar Twelve", true, false);
        assert_eq!(model.has_conversation(key), false);
        model.set_typing(key, peer, "Avatar Twelve", true, true);
        assert_eq!(get(&model, key).map(|c| c.typing.len()), Some(1));
        // Once open, a typing start shows without the announcement too.
        model.set_typing(key, peer, "Avatar Twelve", false, false);
        model.set_typing(key, peer, "Avatar Twelve", true, false);
        assert_eq!(get(&model, key).map(|c| c.typing.len()), Some(1));
    }

    /// A resident's line flashes the toolbar button while the window is closed
    /// — an IM and nearby chat alike, each behind its own switch — and showing
    /// the window ends it, whether or not the tab was read.
    #[test]
    fn a_line_while_the_window_is_closed_flashes_the_toolbar() {
        let mut model = ConversationModel::default();
        let peer = AgentKey::from(Uuid::from_u128(10));
        let key = ConversationKey::Direct(peer);
        model.push_remote(key, peer, "Avatar Ten", "hi");
        assert_eq!(model.wants_toolbar_attention(), true);
        model.set_attention_policy(AttentionPolicy {
            window_shown: true,
            ..AttentionPolicy::default()
        });
        assert_eq!(model.wants_toolbar_attention(), false);
        assert_eq!(
            get(&model, key).map(|c| c.unread),
            Some(1),
            "the tab stays unread"
        );
        // While shown nothing new flashes it.
        model.push_remote(key, peer, "Avatar Ten", "still there?");
        assert_eq!(model.wants_toolbar_attention(), false);
        // Closed again, nearby chat flashes it too — unless switched off.
        model.set_attention_policy(AttentionPolicy::default());
        model.push_nearby(
            "Avatar Ten",
            &ChatSource::Agent(peer),
            ChatType::Normal,
            "hello",
            None,
        );
        assert_eq!(model.wants_toolbar_attention(), true);
        model.set_attention_policy(AttentionPolicy {
            window_shown: true,
            ..AttentionPolicy::default()
        });
        model.set_attention_policy(AttentionPolicy {
            flashes: crate::incoming_im::ToolbarFlashToggles {
                nearby: false,
                ims: true,
            },
            ..AttentionPolicy::default()
        });
        model.push_nearby(
            "Avatar Ten",
            &ChatSource::Agent(peer),
            ChatType::Normal,
            "again",
            None,
        );
        assert_eq!(model.wants_toolbar_attention(), false);
    }

    /// The IM switch, Do Not Disturb, an own line and a line of the grid's or
    /// the viewer's own raise no toolbar flash; closing the conversation ends
    /// one that was raised.
    #[test]
    fn what_does_not_flash_the_toolbar() {
        let peer = AgentKey::from(Uuid::from_u128(11));
        let key = ConversationKey::Direct(peer);
        for policy in [
            AttentionPolicy {
                flashes: crate::incoming_im::ToolbarFlashToggles {
                    ims: false,
                    nearby: true,
                },
                ..AttentionPolicy::default()
            },
            AttentionPolicy {
                do_not_disturb: true,
                ..AttentionPolicy::default()
            },
        ] {
            let mut model = ConversationModel::default();
            model.set_attention_policy(policy);
            model.push_remote(key, peer, "Avatar Eleven", "hi");
            assert_eq!(model.wants_toolbar_attention(), false, "{policy:?}");
        }
        let mut model = ConversationModel::default();
        model.push_own(key, "hello");
        model.push_notice(key, "Second Life", "User not online");
        model.push_line(
            key,
            TranscriptLine {
                own: false,
                speaker: String::new(),
                speaker_link: SpeakerLink::None,
                body: "Incoming message from Avatar Eleven".to_owned(),
                chat_type: None,
                stamp: None,
            },
            LineCue::Notice,
        );
        assert_eq!(model.wants_toolbar_attention(), false);
        assert_eq!(
            get(&model, key).map(|c| c.unread),
            Some(2),
            "the notices count as unread"
        );
        model.push_remote(key, peer, "Avatar Eleven", "hi");
        assert_eq!(model.wants_toolbar_attention(), true);
        model.close(key);
        assert_eq!(model.wants_toolbar_attention(), false);
    }

    /// The window title's count: residents' IM, group and conference lines
    /// that could not be seen — never nearby chat, an own line or a notice —
    /// counted on the active tab too while the window is closed, cleared by
    /// showing the window on it or selecting it in the shown window, and
    /// dropped with a closed conversation.
    #[test]
    fn the_unread_im_count_is_what_could_not_be_seen() {
        let mut model = ConversationModel::default();
        let peer = AgentKey::from(Uuid::from_u128(12));
        let direct = ConversationKey::Direct(peer);
        let group = ConversationKey::Group(GroupKey::from(Uuid::from_u128(13)));
        model.push_remote(direct, peer, "Avatar Twelve", "hi");
        model.push_remote(direct, peer, "Avatar Twelve", "are you there?");
        model.push_remote(group, peer, "Avatar Twelve", "hello all");
        model.push_nearby(
            "Avatar Twelve",
            &ChatSource::Agent(peer),
            ChatType::Normal,
            "hello",
            None,
        );
        model.push_own(direct, "here");
        model.push_notice(direct, "Second Life", "User not online");
        assert_eq!(model.unread_im_count(), 3);

        // Selecting while the window is closed shows nothing, so nothing is seen.
        model.select(direct);
        assert_eq!(model.unread_im_count(), 3);
        // The active tab still counts while the window is closed.
        model.push_remote(direct, peer, "Avatar Twelve", "hello?");
        assert_eq!(model.unread_im_count(), 4);
        // Showing the window on it clears its share, not the group's.
        let shown = AttentionPolicy {
            window_shown: true,
            ..AttentionPolicy::default()
        };
        model.set_attention_policy(shown);
        assert_eq!(model.unread_im_count(), 1);
        // A line to the active tab in the shown window is seen as it arrives.
        model.push_remote(direct, peer, "Avatar Twelve", "oh, hi");
        assert_eq!(model.unread_im_count(), 1);
        model.select(group);
        assert_eq!(model.unread_im_count(), 0);

        model.set_attention_policy(AttentionPolicy::default());
        model.push_remote(direct, peer, "Avatar Twelve", "bye");
        assert_eq!(model.unread_im_count(), 1);
        model.close(direct);
        assert_eq!(model.unread_im_count(), 0);
    }

    /// A recorded line (a friend's online line with its tab flash off) counts
    /// as nothing new, and a notice meant only for an open conversation opens
    /// none.
    #[test]
    fn a_recorded_line_raises_nothing_and_only_if_open_opens_nothing() {
        let peer = AgentKey::from(Uuid::from_u128(13));
        let key = ConversationKey::Direct(peer);
        let mut app = App::new();
        app.add_message::<ConversationNotice>()
            .init_resource::<ConversationModel>()
            .add_systems(Update, super::ingest_conversation_notices);
        let notice = |cue| ConversationNotice {
            key,
            body: "Avatar Thirteen is online.".to_owned(),
            cue,
            only_if_open: true,
        };
        app.world_mut().write_message(notice(LineCue::Recorded));
        app.update();
        assert_eq!(
            app.world()
                .resource::<ConversationModel>()
                .has_conversation(key),
            false
        );
        app.world_mut()
            .resource_mut::<ConversationModel>()
            .ensure(key);
        app.world_mut().write_message(notice(LineCue::Recorded));
        app.update();
        let model = app.world().resource::<ConversationModel>();
        assert_eq!(
            get(model, key).map(|c| (c.lines.len(), c.unread)),
            Some((1, 0))
        );
        app.world_mut().write_message(notice(LineCue::Notice));
        app.update();
        let model = app.world().resource::<ConversationModel>();
        assert_eq!(
            get(model, key).map(|c| (c.lines.len(), c.unread)),
            Some((2, 1))
        );
    }

    /// Each conversation key maps to its matching send command; Nearby maps to
    /// none (it goes through the local-chat path).
    #[test]
    fn command_mapping_is_per_kind() {
        assert!(command_for(ConversationKey::Nearby, "x".to_owned()).is_none());
        let peer = AgentKey::from(Uuid::from_u128(11));
        assert!(matches!(
            command_for(ConversationKey::Direct(peer), "hi".to_owned()),
            Some(Command::InstantMessage { .. })
        ));
        let group = GroupKey::from(Uuid::from_u128(12));
        assert!(matches!(
            command_for(ConversationKey::Group(group), "hi".to_owned()),
            Some(Command::SendGroupMessage { .. })
        ));
        let conf = ImSessionId::from(Uuid::from_u128(13));
        assert!(matches!(
            command_for(ConversationKey::Conference(conf), "hi".to_owned()),
            Some(Command::SendConferenceMessage { .. })
        ));
    }

    /// One line renders as `"name: body"`, with the speaker a labelled
    /// agent / object SLURL link where known, "You" for our own line, and plain
    /// text for a system speaker.
    #[test]
    fn line_text_builds_the_speaker_link_and_body() {
        let agent = AgentKey::from(Uuid::from_u128(0xa1));
        let remote = TranscriptLine {
            own: false,
            speaker: "Avatar Five".to_owned(),
            speaker_link: SpeakerLink::Agent(agent),
            body: "hi".to_owned(),
            chat_type: None,
            stamp: None,
        };
        assert_eq!(
            line_text(&remote, "You", None),
            format!(
                "[secondlife:///app/agent/{}/inspect Avatar Five]: hi",
                agent.uuid()
            )
        );

        let object = ObjectKey::from(Uuid::from_u128(0x0b));
        let object_line = TranscriptLine {
            own: false,
            speaker: "Radio".to_owned(),
            speaker_link: SpeakerLink::Object(object),
            body: "tune in".to_owned(),
            chat_type: None,
            stamp: None,
        };
        assert_eq!(
            line_text(&object_line, "You", None),
            format!(
                "[secondlife:///app/objectim/{}? Radio]: tune in",
                object.uuid()
            )
        );

        let own = TranscriptLine {
            own: true,
            speaker: String::new(),
            speaker_link: SpeakerLink::Own,
            body: "hey".to_owned(),
            chat_type: None,
            stamp: None,
        };
        assert_eq!(line_text(&own, "You", None), "You: hey");

        let system = TranscriptLine {
            own: false,
            speaker: "Region".to_owned(),
            speaker_link: SpeakerLink::None,
            body: "notice".to_owned(),
            chat_type: None,
            stamp: None,
        };
        assert_eq!(line_text(&system, "You", None), "Region: notice");
    }

    /// The stamp goes in front of the line in brackets of its own, and leaves
    /// the bracketed speaker link behind it a link.
    #[test]
    fn a_stamp_leads_the_line_and_leaves_the_link() {
        let agent = AgentKey::from(Uuid::from_u128(0xa1));
        let mut line = plain_line("Avatar Five", "hi");
        line.speaker_link = SpeakerLink::Agent(agent);
        line.stamp = Some("10:22:33".to_owned());
        let text = line_text(&line, "You", None);
        assert_eq!(
            text,
            format!(
                "[10:22:33] [secondlife:///app/agent/{}/inspect Avatar Five]: hi",
                agent.uuid()
            )
        );
        let runs: Vec<(bool, String)> = linkify(&text)
            .into_iter()
            .map(|run| match run {
                TextRun::Plain(plain) => (false, plain),
                TextRun::Link(link) => (true, link.label.fallback()),
            })
            .collect();
        assert_eq!(
            runs,
            vec![
                (false, "[10:22:33] ".to_owned()),
                (true, "Avatar Five".to_owned()),
                (false, ": hi".to_owned()),
            ]
        );
    }

    /// An alias replaces the name the wire carried — the link still targets the
    /// real agent, so the person a renamed speaker links to is unchanged.
    #[test]
    fn an_alias_renames_the_speaker_not_the_link() {
        let agent = AgentKey::from(Uuid::from_u128(0xa1));
        let remote = TranscriptLine {
            own: false,
            speaker: "Avatar Five".to_owned(),
            speaker_link: SpeakerLink::Agent(agent),
            body: "hi".to_owned(),
            chat_type: None,
            stamp: None,
        };
        assert_eq!(
            line_text(&remote, "You", Some("'Neighbour'")),
            format!(
                "[secondlife:///app/agent/{}/inspect 'Neighbour']: hi",
                agent.uuid()
            )
        );
    }

    /// Nearby recall lines render *above* the live lines, and only the Nearby tab
    /// carries them.
    #[test]
    fn nearby_recall_renders_above_live_lines() {
        let mut model = ConversationModel::default();
        // A live line arrives first…
        model.push_nearby(
            "Avatar Live",
            &ChatSource::System,
            ChatType::Normal,
            "live line",
            None,
        );
        assert_eq!(model.nearby_live_len(), 1);
        // …then persisted history is recalled (oldest-first, as the ingest builds).
        model.set_nearby_recall(vec![
            TranscriptLine {
                own: false,
                speaker: "Avatar Past".to_owned(),
                speaker_link: SpeakerLink::None,
                body: "older".to_owned(),
                chat_type: None,
                stamp: None,
            },
            TranscriptLine {
                own: false,
                speaker: "Avatar Past".to_owned(),
                speaker_link: SpeakerLink::None,
                body: "newer".to_owned(),
                chat_type: None,
                stamp: None,
            },
        ]);
        // Recall lines render above the live lines (recall first, then live).
        let bodies = get(&model, ConversationKey::Nearby).map(|entry| {
            entry
                .recall
                .iter()
                .chain(entry.lines.iter())
                .map(|line| line.body.clone())
                .collect::<Vec<_>>()
        });
        assert_eq!(
            bodies,
            Some(vec![
                "older".to_owned(),
                "newer".to_owned(),
                "live line".to_owned()
            ])
        );
    }

    /// A one-to-one's name is **not** the model's to hold: it answers the
    /// short-id placeholder and the view resolves the resident's name over it
    /// from the one shared cache. What the model does own is *which* peers have
    /// a tab, which is what the name requests are made for.
    #[test]
    fn a_direct_tab_defers_its_name_to_the_shared_cache() {
        let mut model = ConversationModel::default();
        let peer = AgentKey::from(Uuid::from_u128(0xD1));
        let key = ConversationKey::Direct(peer);
        model.ensure(key);
        assert_eq!(
            model.title(key),
            ConversationTitle::Named(super::short_id(peer.uuid())),
            "the placeholder, never a name of its own"
        );
        assert_eq!(model.direct_peers().collect::<Vec<_>>(), vec![peer]);
    }

    /// What a multi-selection of residents means: nobody is nothing, one
    /// resident is a plain IM (the count branch the reference's `Avatar.IM`
    /// makes), several are one conference — with our own agent and any repeat
    /// dropped, since the grid seats us itself and nobody is invited twice.
    #[test]
    fn a_selection_becomes_an_im_or_a_conference_by_count() {
        let own = AgentKey::from(Uuid::from_u128(0xB0));
        let one = AgentKey::from(Uuid::from_u128(0xB1));
        let two = AgentKey::from(Uuid::from_u128(0xB2));

        assert_eq!(conference_plan(&[], Some(own), None), None);
        assert_eq!(conference_plan(&[own], Some(own), None), None);
        assert_eq!(
            conference_plan(&[one], Some(own), None),
            Some(ConferencePlan::Im(one))
        );
        assert_eq!(
            conference_plan(&[one, two, one, own], Some(own), None),
            Some(ConferencePlan::Conference {
                session: None,
                invitees: vec![one, two],
            }),
            "our own id and the repeat are dropped, the order is kept"
        );

        // Adding to an open conference is the same request with its id, and
        // one resident is a perfectly good thing to add.
        let session = ImSessionId::from(Uuid::from_u128(0xB3));
        assert_eq!(
            conference_plan(&[one], Some(own), Some(session)),
            Some(ConferencePlan::Conference {
                session: Some(session),
                invitees: vec![one],
            })
        );
    }

    /// A conference we started under our own minted id follows the grid's
    /// answer onto the id the session really has, transcript and all — and if
    /// an invitation to our own conference beat the reply there, the two tabs
    /// become one rather than staying two views of one session.
    #[test]
    fn a_started_conference_follows_the_grid_s_session_id() {
        let mut model = ConversationModel::default();
        let temp = ConversationKey::Conference(ImSessionId::from(Uuid::from_u128(0xC1)));
        let real = ConversationKey::Conference(ImSessionId::from(Uuid::from_u128(0xC2)));
        let speaker = AgentKey::from(Uuid::from_u128(0xC3));
        model.push_remote(temp, speaker, "Avatar One", "before the reply");
        model.select(temp);

        assert!(model.rekey(temp, real), "the conversation moved");
        assert!(!model.has_conversation(temp), "the temporary tab is gone");
        assert_eq!(model.active_key(), real, "and it stayed the active tab");
        assert_eq!(
            get(&model, real).map(|entry| entry
                .lines
                .iter()
                .map(|line| line.body.clone())
                .collect::<Vec<_>>()),
            Some(vec!["before the reply".to_owned()]),
            "the transcript came along"
        );

        // The merge case: a second start onto a key that already exists.
        let second = ConversationKey::Conference(ImSessionId::from(Uuid::from_u128(0xC4)));
        model.push_remote(second, speaker, "Avatar One", "from the invitation");
        assert!(model.rekey(real, second));
        assert_eq!(
            get(&model, second).map(|entry| entry
                .lines
                .iter()
                .map(|line| line.body.clone())
                .collect::<Vec<_>>()),
            Some(vec![
                "before the reply".to_owned(),
                "from the invitation".to_owned()
            ]),
            "both transcripts ended up in the one surviving tab, the moved one first"
        );
        assert!(!model.has_conversation(real));
    }

    /// A re-key that names the Nearby tab, or goes nowhere, does nothing — the
    /// singleton local-chat tab is not a session and cannot move.
    #[test]
    fn rekey_refuses_nearby_and_no_ops() {
        let mut model = ConversationModel::default();
        let conference = ConversationKey::Conference(ImSessionId::from(Uuid::from_u128(0xC5)));
        assert!(!model.rekey(ConversationKey::Nearby, conference));
        assert!(!model.rekey(conference, ConversationKey::Nearby));
        assert!(!model.rekey(conference, conference));
        assert!(!model.rekey(
            conference,
            ConversationKey::Conference(ImSessionId::from(Uuid::from_u128(0xC6)))
        ));
    }

    /// The unread badge shows only on an inactive tab with unread lines.
    #[test]
    fn tab_label_badges_only_inactive_unread() {
        assert_eq!(tab_label("Group", 3, false), "Group (3)");
        assert_eq!(tab_label("Group", 3, true), "Group");
        assert_eq!(tab_label("Group", 0, false), "Group");
    }

    /// A plain transcript line from `speaker` saying `body`.
    fn plain_line(speaker: &str, body: &str) -> TranscriptLine {
        TranscriptLine {
            own: false,
            speaker: speaker.to_owned(),
            speaker_link: SpeakerLink::None,
            body: body.to_owned(),
            chat_type: None,
            stamp: None,
        }
    }

    /// A keyed tab renders its three bands in the reference order — grey local
    /// recall, then the muted-green server backlog, then the live lines — with a
    /// server line that duplicates a recall line (same speaker + text) dropped,
    /// exactly as [`super::refresh_conversations`] assembles the pane.
    #[test]
    fn keyed_tab_renders_three_bands_deduped() {
        let mut model = ConversationModel::default();
        let group = GroupKey::from(Uuid::from_u128(0x91));
        let key = ConversationKey::Group(group);
        let speaker = AgentKey::from(Uuid::from_u128(0x92));
        model.push_remote(key, speaker, "Avatar Live", "live line");
        model.set_recall(key, vec![plain_line("Avatar Past", "recalled line")]);
        model.set_server_history(
            key,
            vec![
                // Duplicates the recall line — the transcript already recalled
                // this locally, so the server copy is filtered at render.
                plain_line("Avatar Past", "recalled line"),
                plain_line("Avatar Past", "server-only line"),
            ],
        );
        let bodies = get(&model, key).map(|entry| {
            let server_band =
                super::filter_server_band(&entry.recall, &entry.lines, &entry.server_history);
            entry
                .recall
                .iter()
                .chain(server_band)
                .chain(entry.lines.iter())
                .map(|line| line.body.clone())
                .collect::<Vec<_>>()
        });
        assert_eq!(
            bodies,
            Some(vec![
                "recalled line".to_owned(),
                "server-only line".to_owned(),
                "live line".to_owned()
            ])
        );
    }

    /// The recall↔server de-dup is pure filtering on `(speaker, body)`, so it
    /// gives the same band whichever of the two replies (the local recall page
    /// vs the HTTP fetch) landed first — and keeps a same-text line from a
    /// *different* speaker.
    #[test]
    fn filter_server_band_is_order_independent() {
        let recall = vec![plain_line("Avatar Past", "shared line")];
        let server = vec![
            plain_line("Avatar Past", "shared line"),
            plain_line("Avatar Other", "shared line"),
            plain_line("Avatar Past", "unique line"),
        ];
        let filtered: Vec<&str> = super::filter_server_band(&recall, &VecDeque::new(), &server)
            .into_iter()
            .map(|line| line.body.as_str())
            .collect();
        assert_eq!(filtered, vec!["shared line", "unique line"]);
        // Against an empty recall (the fetch answered first), nothing filters.
        assert_eq!(
            super::filter_server_band(&[], &VecDeque::new(), &server).len(),
            3
        );
    }

    /// A backlog line the tab already shows live is not drawn again: the line
    /// that opened a group session arrives inside the invitation and comes
    /// back in the history fetched on joining. Our own line, live or fetched,
    /// is matched as our own.
    #[test]
    fn filter_server_band_drops_lines_already_live() {
        let mut own = plain_line("", "my line");
        own.own = true;
        let live: VecDeque<TranscriptLine> =
            [plain_line("Avatar Past", "opening line"), own.clone()]
                .into_iter()
                .collect();
        let server = vec![
            plain_line("Avatar Past", "earlier line"),
            plain_line("Avatar Past", "opening line"),
            own,
        ];
        let filtered: Vec<&str> = super::filter_server_band(&[], &live, &server)
            .into_iter()
            .map(|line| line.body.as_str())
            .collect();
        assert_eq!(filtered, vec!["earlier line"]);
    }

    /// A recalled line names its avatar as the viewer shows it, a fetched one
    /// by the legacy name the server sent: the key, not the name, says they
    /// are one speaker. Two avatars with one name stay apart.
    #[test]
    fn filter_server_band_matches_an_avatar_by_key() {
        let speaker = AgentKey::from(Uuid::from_u128(0xA7));
        let namesake = AgentKey::from(Uuid::from_u128(0xA8));
        let mut recalled = plain_line("Shown Name", "same words");
        recalled.speaker_link = SpeakerLink::Agent(speaker);
        let mut fetched = plain_line("legacy.name Resident", "same words");
        fetched.speaker_link = SpeakerLink::Agent(speaker);
        let mut other = plain_line("Shown Name", "same words");
        other.speaker_link = SpeakerLink::Agent(namesake);
        let server = vec![fetched, other];
        let filtered: Vec<SpeakerLink> =
            super::filter_server_band(&[recalled], &VecDeque::new(), &server)
                .into_iter()
                .map(|line| line.speaker_link)
                .collect();
        assert_eq!(filtered, vec![SpeakerLink::Agent(namesake)]);
    }

    /// The tab-key ↔ session-kind mapping round-trips for every keyed tab, and
    /// Nearby maps to no session (it is not a `ChatSessionKind`), so the keyed
    /// recall request never queries it.
    #[test]
    fn conversation_key_session_kind_round_trips() {
        let keys = [
            ConversationKey::Direct(AgentKey::from(Uuid::from_u128(0xA1))),
            ConversationKey::Group(GroupKey::from(Uuid::from_u128(0xA2))),
            ConversationKey::Conference(ImSessionId::from(Uuid::from_u128(0xA3))),
        ];
        for key in keys {
            assert_eq!(
                key.session_kind().map(ConversationKey::from_session_kind),
                Some(key)
            );
        }
        assert_eq!(ConversationKey::Nearby.session_kind(), None);
    }

    /// The blocked resident every filter test speaks as.
    const TROLL: u128 = 0xB10C;

    /// An app running *only* [`super::ingest_conversation_events`] over the
    /// resources it reads — no floater, no UI, no grid. `blocked` is the mute
    /// list it sees; an empty one is the control.
    fn ingest_app(blocked: &[AgentKey]) -> App {
        let mut model = MuteModel::default();
        model.replace(
            blocked
                .iter()
                .map(|agent| MuteEntry {
                    id: agent.uuid(),
                    name: "Troll Resident".to_owned(),
                    mute_type: MuteType::Agent,
                    flags: MuteFlags::default(),
                })
                .collect(),
        );
        let mut app = App::new();
        app.add_message::<SlEvent>()
            .add_message::<SlCommand>()
            .init_resource::<ConversationModel>()
            .init_resource::<crate::world_api::AvatarState>()
            .init_resource::<SlIdentity>()
            .insert_resource(model)
            .add_systems(Update, super::ingest_conversation_events);
        app
    }

    /// Feed one session event through the ingest.
    fn ingest(app: &mut App, event: SlSessionEvent) {
        app.world_mut().write_message(SlEvent(event));
        app.update();
    }

    /// The message a session line arrived as, from `from` under `name`.
    fn session_im(from: AgentKey, name: &str, text: &str) -> Box<InstantMessage> {
        Box::new(InstantMessage {
            from_agent_id: from,
            from_agent_name: name.to_owned(),
            to_agent_id: AgentKey::from(Uuid::from_u128(1)),
            dialog: ImDialog::SessionSend,
            from_group: false,
            region_id: None,
            position: RegionCoordinates::new(0.0, 0.0, 0.0),
            offline: false,
            timestamp: None,
            id: Uuid::nil(),
            parent_estate_id: 0,
            message: text.to_owned(),
            binary_bucket: Vec::new(),
        })
    }

    /// The events a blocked resident's presence arrives as: a nearby say, a
    /// nearby typing notice, a direct IM, an IM typing notice, a group line and
    /// a conference line.
    fn blocked_traffic(troll: AgentKey) -> Vec<SlSessionEvent> {
        let im = InstantMessage {
            from_agent_id: troll,
            from_agent_name: "Troll Resident".to_owned(),
            to_agent_id: AgentKey::from(Uuid::from_u128(1)),
            dialog: ImDialog::Message,
            from_group: false,
            region_id: None,
            position: RegionCoordinates::new(0.0, 0.0, 0.0),
            offline: false,
            timestamp: None,
            id: Uuid::from_u128(0xDEF),
            parent_estate_id: 0,
            message: "let me in".to_owned(),
            binary_bucket: Vec::new(),
        };
        vec![
            SlSessionEvent::ChatReceived(Box::new(ChatMessage {
                from_name: "Troll Resident".to_owned(),
                source: ChatSource::Agent(troll),
                owner_id: None,
                chat_type: ChatType::Normal,
                audible: ChatAudible::Fully,
                position: RegionCoordinates::new(0.0, 0.0, 0.0),
                message: "shouting at you".to_owned(),
            })),
            SlSessionEvent::ChatTyping {
                from_name: "Troll Resident".to_owned(),
                source_id: troll.uuid(),
                typing: true,
                audible: ChatAudible::Fully,
                position: RegionCoordinates::new(0.0, 0.0, 0.0),
            },
            SlSessionEvent::InstantMessageReceived(Box::new(im)),
            SlSessionEvent::ImTyping {
                from_agent_id: troll,
                from_agent_name: "Troll Resident".to_owned(),
                session_id: Uuid::from_u128(0xDEF),
                typing: true,
            },
            SlSessionEvent::GroupSessionMessage {
                group_id: GroupKey::from(Uuid::from_u128(0x6409)),
                from_agent_id: troll,
                from_name: "Troll Resident".to_owned(),
                message: "and here too".to_owned(),
                im: session_im(troll, "Troll Resident", "and here too"),
            },
            SlSessionEvent::ConferenceSessionMessage {
                session_id: Uuid::from_u128(0xC0FE),
                from_agent_id: troll,
                from_name: "Troll Resident".to_owned(),
                message: "and here".to_owned(),
                im: session_im(troll, "Troll Resident", "and here"),
            },
        ]
    }

    /// The control: with nothing blocked, every one of those events lands — so
    /// the filter test below is measuring the block, not a broken fixture.
    #[test]
    fn an_unblocked_resident_reaches_every_conversation_surface() {
        let troll = AgentKey::from(Uuid::from_u128(TROLL));
        let mut app = ingest_app(&[]);
        for event in blocked_traffic(troll) {
            ingest(&mut app, event);
        }
        let model = app.world().resource::<ConversationModel>();
        assert_eq!(
            get(model, ConversationKey::Nearby).map(|entry| entry.lines.len()),
            Some(1),
            "the nearby say is shown"
        );
        assert_eq!(
            get(model, ConversationKey::Nearby).map(|entry| entry.typing.len()),
            Some(1),
            "the nearby typing notice is shown"
        );
        assert!(
            get(model, ConversationKey::Direct(troll)).is_some(),
            "the IM opens a tab"
        );
        assert!(
            get(
                model,
                ConversationKey::Group(GroupKey::from(Uuid::from_u128(0x6409)))
            )
            .is_some(),
            "the group line opens a tab"
        );
        assert!(
            get(
                model,
                ConversationKey::Conference(ImSessionId::from(Uuid::from_u128(0xC0FE))),
            )
            .is_some(),
            "the conference line opens a tab"
        );
    }

    /// A line is stamped with when it was said: a live one with its arrival, one
    /// the grid states a time for, such as a message kept while we were
    /// offline, with that time, and a recalled one with the time its log has.
    /// A recalled line whose log has none carries no stamp rather than the
    /// time it was loaded.
    #[test]
    fn a_line_is_stamped_with_when_it_was_said() {
        let peer = AgentKey::from(Uuid::from_u128(TROLL));
        let group = GroupKey::from(Uuid::from_u128(0x6409));
        // 2021-07-01 00:00:09 UTC is 17:00:09 PDT of the day before.
        let kept = Some(1_625_097_609);
        let dated = Some("2021/06/30 17:00:09".to_owned());
        let mut app = ingest_app(&[]);
        for event in blocked_traffic(peer) {
            ingest(
                &mut app,
                match event {
                    SlSessionEvent::InstantMessageReceived(mut im) => {
                        im.offline = true;
                        im.timestamp = kept;
                        SlSessionEvent::InstantMessageReceived(im)
                    }
                    other => other,
                },
            );
        }
        let recalled = |text: &str, timestamp: Option<u32>| NearbyHistoryLine {
            speaker: Some("Avatar Past".to_owned()),
            text: text.to_owned(),
            timestamp,
        };
        ingest(
            &mut app,
            SlSessionEvent::NearbyChatHistoryPage {
                // Newest first, as the log is paged.
                lines: vec![recalled("undated", None), recalled("dated", kept)].into(),
                prev: None,
            },
        );
        ingest(
            &mut app,
            SlSessionEvent::ChatHistoryPage {
                session: ChatSessionKind::Direct { peer },
                messages: vec![SessionMessage {
                    sender: peer,
                    dialog: ImDialog::Message,
                    text: "from the log".to_owned(),
                    timestamp: kept,
                }]
                .into(),
                prev: None,
            },
        );
        ingest(
            &mut app,
            SlSessionEvent::SessionServerHistory {
                kind: ChatSessionKind::Group { group_id: group },
                messages: vec![ServerHistoryMessage {
                    sender: peer,
                    sender_name: "Avatar Past".to_owned(),
                    text: "from the grid".to_owned(),
                    timestamp: kept,
                }],
            },
        );

        let model = app.world().resource::<ConversationModel>();
        let stamps = |lines: &mut dyn Iterator<Item = &TranscriptLine>| {
            lines.map(|line| line.stamp.clone()).collect::<Vec<_>>()
        };
        let nearby = get(model, ConversationKey::Nearby);
        let arrived = nearby
            .and_then(|entry| entry.lines.front())
            .and_then(|line| line.stamp.clone())
            .unwrap_or_default();
        assert_eq!(
            arrived.split(':').map(str::len).collect::<Vec<_>>(),
            [2, 2, 2],
            "a line said now shows the clock alone: {arrived}"
        );
        assert_eq!(
            nearby.map(|entry| stamps(&mut entry.recall.iter())),
            Some(vec![dated.clone(), None])
        );
        let direct = get(model, ConversationKey::Direct(peer));
        assert_eq!(
            direct.map(|entry| stamps(&mut entry.lines.iter())),
            Some(vec![dated.clone()]),
            "a kept message shows when it was sent"
        );
        assert_eq!(
            direct.map(|entry| stamps(&mut entry.recall.iter())),
            Some(vec![dated.clone()])
        );
        assert_eq!(
            get(model, ConversationKey::Group(group))
                .map(|entry| stamps(&mut entry.server_history.iter())),
            Some(vec![dated])
        );
    }

    /// The grid's "your message was kept" comes signed "Second Life" (or
    /// "System" on OpenSim) from the id of the resident who is away, and its
    /// throttle notice from no id at all: either is shown where it belongs,
    /// links to nobody, and never becomes that resident's name.
    #[test]
    fn a_grid_notice_is_nobodys_line_and_nobodys_name() {
        let away = AgentKey::from(Uuid::from_u128(0xA3A7));
        let notice = |from: AgentKey, signed: &str, body: &str| {
            SlSessionEvent::InstantMessageReceived(Box::new(InstantMessage {
                from_agent_id: from,
                from_agent_name: signed.to_owned(),
                to_agent_id: AgentKey::from(Uuid::from_u128(1)),
                dialog: ImDialog::Message,
                from_group: false,
                region_id: None,
                position: RegionCoordinates::new(0.0, 0.0, 0.0),
                offline: false,
                timestamp: None,
                id: Uuid::from_u128(0xDEF),
                parent_estate_id: 0,
                message: body.to_owned(),
                binary_bucket: vec![0],
            }))
        };
        let mut app = ingest_app(&[]);
        ingest(
            &mut app,
            notice(
                away,
                "Second Life",
                "User not online - message will be stored and delivered later.",
            ),
        );
        ingest(
            &mut app,
            notice(away, "System", "User is not logged in. Message saved."),
        );
        ingest(
            &mut app,
            notice(
                AgentKey::from(Uuid::nil()),
                "Second Life",
                "You have sent out excessive instant messages.",
            ),
        );
        let model = app.world().resource::<ConversationModel>();
        let direct: Vec<(&str, bool)> = get(model, ConversationKey::Direct(away))
            .map(|entry| {
                entry
                    .lines
                    .iter()
                    .map(|line| {
                        (
                            line.speaker.as_str(),
                            matches!(line.speaker_link, SpeakerLink::None),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        assert_eq!(direct, vec![("Second Life", true), ("System", true)]);
        assert_eq!(
            get(model, ConversationKey::Nearby).map(|entry| entry.lines.len()),
            Some(1),
            "a notice from no id is shown with the nearby chat"
        );
        assert!(
            get(model, ConversationKey::Direct(AgentKey::from(Uuid::nil()))).is_none(),
            "a notice from no id opens no conversation"
        );
        assert_eq!(
            app.world()
                .resource::<crate::world_api::AvatarState>()
                .name_of(away),
            None,
            "the grid's signature is not the resident's name"
        );
    }

    /// What a grid does not call fully audible is out of earshot: a typist
    /// between a say's reach and a shout's, whose notices Second Life sends
    /// marked barely audible, is not shown typing, and a line so marked is
    /// not shown. A stop is taken however it is marked.
    #[test]
    fn a_typist_out_of_earshot_is_not_shown_typing() {
        let typist = AgentKey::from(Uuid::from_u128(TROLL));
        let notice = |typing: bool, audible: ChatAudible| SlSessionEvent::ChatTyping {
            from_name: "Far Resident".to_owned(),
            source_id: typist.uuid(),
            typing,
            audible,
            position: RegionCoordinates::new(0.0, 0.0, 0.0),
        };
        let typing = |app: &App| {
            get(
                app.world().resource::<ConversationModel>(),
                ConversationKey::Nearby,
            )
            .map(|entry| entry.typing.len())
        };
        let mut app = ingest_app(&[]);
        ingest(&mut app, notice(true, ChatAudible::Barely));
        assert_eq!(typing(&app), Some(0), "a barely audible start");
        ingest(&mut app, notice(true, ChatAudible::Fully));
        assert_eq!(typing(&app), Some(1), "a fully audible start");
        ingest(&mut app, notice(false, ChatAudible::Barely));
        assert_eq!(typing(&app), Some(0), "a stop, however it is marked");
        ingest(
            &mut app,
            SlSessionEvent::ChatReceived(Box::new(ChatMessage {
                from_name: "Far Resident".to_owned(),
                source: ChatSource::Agent(typist),
                owner_id: None,
                chat_type: ChatType::Normal,
                audible: ChatAudible::Barely,
                position: RegionCoordinates::new(0.0, 0.0, 0.0),
                message: "too far to hear".to_owned(),
            })),
        );
        assert_eq!(
            get(
                app.world().resource::<ConversationModel>(),
                ConversationKey::Nearby
            )
            .map(|entry| entry.lines.len()),
            Some(0),
            "a barely audible line"
        );
    }

    /// Blocking a resident's text chat drops every text surface they reach:
    /// nearby chat, nearby *and* IM typing (either would name them without a
    /// word said), the direct IM, and their group / conference lines. The
    /// Nearby tab is still there — it always is — but it holds nothing.
    #[test]
    fn a_blocked_resident_reaches_no_conversation_surface() {
        let troll = AgentKey::from(Uuid::from_u128(TROLL));
        let mut app = ingest_app(&[troll]);
        for event in blocked_traffic(troll) {
            ingest(&mut app, event);
        }
        let model = app.world().resource::<ConversationModel>();
        assert_eq!(
            get(model, ConversationKey::Nearby).map(|entry| entry.lines.len()),
            Some(0),
            "no nearby line"
        );
        assert_eq!(
            get(model, ConversationKey::Nearby).map(|entry| entry.typing.len()),
            Some(0),
            "no nearby typing notice"
        );
        assert!(
            get(model, ConversationKey::Direct(troll)).is_none(),
            "no IM tab is opened"
        );
        assert!(
            get(
                model,
                ConversationKey::Group(GroupKey::from(Uuid::from_u128(0x6409)))
            )
            .is_none(),
            "no group tab is opened"
        );
        assert!(
            get(
                model,
                ConversationKey::Conference(ImSessionId::from(Uuid::from_u128(0xC0FE))),
            )
            .is_none(),
            "no conference tab is opened"
        );
        assert_eq!(model.entries.len(), 1, "only the permanent Nearby tab");
    }

    /// A chat-session invitation from `from` to `session`, carrying `message`
    /// on `channel`.
    fn invitation(
        session: Uuid,
        from: AgentKey,
        from_group: bool,
        message: &str,
        channel: InviteChannel,
    ) -> SlSessionEvent {
        SlSessionEvent::ConferenceInvited {
            session_id: session,
            from_agent_id: from,
            from_name: "Avatar One".to_owned(),
            dialog: if from_group {
                ImDialog::SessionGroupStart
            } else {
                ImDialog::SessionConferenceStart
            },
            session: if from_group {
                ChatSessionKind::Group {
                    group_id: GroupKey::from(session),
                }
            } else {
                ChatSessionKind::Conference {
                    id: ImSessionId::from(session),
                }
            },
            session_name: "A Session".to_owned(),
            message: message.to_owned(),
            channel,
            region_id: Uuid::nil(),
            position: RegionCoordinates::new(0.0, 0.0, 0.0),
            parent_estate_id: 1,
            timestamp: None,
            binary_bucket: Vec::new(),
        }
    }

    /// How an invitation was answered.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum InviteAnswer {
        /// It was accepted.
        Accept,
        /// It was declined.
        Decline,
    }

    /// The accept / decline answers the last update sent, as `(session,
    /// answer)`.
    fn invitation_answers(app: &App) -> Vec<(ChatSessionKind, InviteAnswer)> {
        app.world()
            .resource::<Messages<SlCommand>>()
            .iter_current_update_messages()
            .filter_map(|command| match &command.0 {
                Command::AcceptChatInvite { session } => Some((*session, InviteAnswer::Accept)),
                Command::DeclineChatInvite { session } => Some((*session, InviteAnswer::Decline)),
                _ => None,
            })
            .collect()
    }

    /// The invitation lines the last update asked the runtime to transcribe,
    /// as `(session, line)`.
    fn transcribed(app: &App) -> Vec<(ChatSessionKind, String)> {
        app.world()
            .resource::<Messages<SlCommand>>()
            .iter_current_update_messages()
            .filter_map(|command| match &command.0 {
                Command::TranscribeInvitationLine {
                    session, message, ..
                } => Some((*session, message.clone())),
                _ => None,
            })
            .collect()
    }

    /// A text invitation to a group is joined at once, as the reference does
    /// (Second Life sends no roster and hands every further line over as a
    /// fresh invitation until it is): the tab shows the line it carries, and
    /// the acceptance goes out with no button pressed.
    #[test]
    fn a_group_invitation_is_accepted_at_once_with_its_line() {
        let friend = AgentKey::from(Uuid::from_u128(0xF11E));
        let group = GroupKey::from(Uuid::from_u128(0x640A));
        let mut app = ingest_app(&[]);
        ingest(
            &mut app,
            invitation(
                group.uuid(),
                friend,
                true,
                "first line",
                InviteChannel::Text,
            ),
        );
        assert_eq!(
            invitation_answers(&app),
            vec![(
                ChatSessionKind::Group { group_id: group },
                InviteAnswer::Accept
            )]
        );
        let model = app.world().resource::<ConversationModel>();
        let entry = get(model, ConversationKey::Group(group));
        let lines: Vec<&str> = entry
            .map(|entry| entry.lines.iter().map(|line| line.body.as_str()).collect())
            .unwrap_or_default();
        assert_eq!(lines, vec!["first line"]);
        assert_eq!(
            transcribed(&app),
            vec![(
                ChatSessionKind::Group { group_id: group },
                "first line".to_owned()
            )],
            "the shown line goes to the transcript"
        );
    }

    /// An ad-hoc conference's text invitation is accepted at once too, as a
    /// conference's; one to both channels is a text invitation first.
    #[test]
    fn a_conference_invitation_is_accepted_at_once() {
        let friend = AgentKey::from(Uuid::from_u128(0xF11E));
        let conference = Uuid::from_u128(0xC0F1);
        let mut app = ingest_app(&[]);
        ingest(
            &mut app,
            invitation(conference, friend, false, "hi all", InviteChannel::Both),
        );
        assert_eq!(
            invitation_answers(&app),
            vec![(
                ChatSessionKind::Conference {
                    id: ImSessionId::from(conference)
                },
                InviteAnswer::Accept
            )]
        );
        assert_eq!(
            transcribed(&app),
            vec![(
                ChatSessionKind::Conference {
                    id: ImSessionId::from(conference)
                },
                "hi all".to_owned()
            )]
        );
        let model = app.world().resource::<ConversationModel>();
        assert!(
            get(
                model,
                ConversationKey::Conference(ImSessionId::from(conference))
            )
            .is_some()
        );
    }

    /// Our own invitation — OpenSim routes the line we opened a session with
    /// back through one — opens the tab but is not answered: we are in that
    /// session already, and the reference returns before accepting it.
    #[test]
    fn our_own_invitation_is_not_answered() {
        let own = AgentKey::from(Uuid::from_u128(0x0C0));
        let group = GroupKey::from(Uuid::from_u128(0x640B));
        let mut app = ingest_app(&[]);
        app.world_mut().resource_mut::<SlIdentity>().agent_id = Some(own);
        ingest(
            &mut app,
            invitation(group.uuid(), own, true, "my line", InviteChannel::Text),
        );
        assert_eq!(invitation_answers(&app), Vec::new());
        assert_eq!(transcribed(&app), Vec::new(), "the send wrote it");
        let model = app.world().resource::<ConversationModel>();
        let entry = get(model, ConversationKey::Group(group));
        assert_eq!(entry.map(|entry| entry.lines.len()), Some(0));
    }

    /// Under Do Not Disturb an invitation — a group's, a conference's, even
    /// our own — opens no tab, shows no line and is not answered, as the
    /// reference returns first thing; once Do Not Disturb is off, the next
    /// one is joined.
    #[test]
    fn an_invitation_under_do_not_disturb_is_dropped() {
        let friend = AgentKey::from(Uuid::from_u128(0xF11E));
        let group = GroupKey::from(Uuid::from_u128(0x640E));
        let conference = Uuid::from_u128(0xC0F3);
        let mut app = ingest_app(&[]);
        let mut presence = crate::social::PresenceState::default();
        presence.set_do_not_disturb(true);
        app.insert_resource(presence);
        ingest(
            &mut app,
            invitation(group.uuid(), friend, true, "busy?", InviteChannel::Text),
        );
        assert_eq!(invitation_answers(&app), Vec::new());
        assert_eq!(
            transcribed(&app),
            Vec::new(),
            "a dropped line is not written"
        );
        ingest(
            &mut app,
            invitation(conference, friend, false, "hi all", InviteChannel::Both),
        );
        assert_eq!(invitation_answers(&app), Vec::new());
        assert_eq!(
            transcribed(&app),
            Vec::new(),
            "a dropped line is not written"
        );
        {
            let model = app.world().resource::<ConversationModel>();
            assert!(get(model, ConversationKey::Group(group)).is_none());
            assert!(
                get(
                    model,
                    ConversationKey::Conference(ImSessionId::from(conference))
                )
                .is_none()
            );
        }
        app.world_mut()
            .resource_mut::<crate::social::PresenceState>()
            .set_do_not_disturb(false);
        ingest(
            &mut app,
            invitation(
                group.uuid(),
                friend,
                true,
                "still there",
                InviteChannel::Text,
            ),
        );
        assert_eq!(
            invitation_answers(&app),
            vec![(
                ChatSessionKind::Group { group_id: group },
                InviteAnswer::Accept
            )]
        );
        let model = app.world().resource::<ConversationModel>();
        let lines: Vec<&str> = get(model, ConversationKey::Group(group))
            .map(|entry| entry.lines.iter().map(|line| line.body.as_str()).collect())
            .unwrap_or_default();
        assert_eq!(lines, vec!["still there"], "the dropped line never shows");
    }

    /// A voice-only invitation is a call, which this viewer cannot take yet:
    /// it opens no tab and is not answered, as the reference leaves one while
    /// voice is not working.
    #[test]
    fn a_voice_invitation_is_left_alone() {
        let friend = AgentKey::from(Uuid::from_u128(0xF11E));
        let group = GroupKey::from(Uuid::from_u128(0x640C));
        let mut app = ingest_app(&[]);
        ingest(
            &mut app,
            invitation(group.uuid(), friend, true, "", InviteChannel::Voice),
        );
        assert_eq!(invitation_answers(&app), Vec::new());
        assert_eq!(transcribed(&app), Vec::new());
        let model = app.world().resource::<ConversationModel>();
        assert!(get(model, ConversationKey::Group(group)).is_none());
    }

    /// A group session a blocked resident started opens no tab and is not
    /// answered either way: the reference neither joins nor leaves it, as the
    /// group is still the user's.
    #[test]
    fn a_blocked_inviters_group_invitation_is_not_answered() {
        let troll = AgentKey::from(Uuid::from_u128(TROLL));
        let group = GroupKey::from(Uuid::from_u128(0x640D));
        let mut app = ingest_app(&[troll]);
        ingest(
            &mut app,
            invitation(group.uuid(), troll, true, "bait", InviteChannel::Text),
        );
        assert_eq!(invitation_answers(&app), Vec::new());
        assert_eq!(transcribed(&app), Vec::new());
        let model = app.world().resource::<ConversationModel>();
        assert!(get(model, ConversationKey::Group(group)).is_none());
    }

    /// A blocked resident's ad-hoc conference is declined, never accepted.
    #[test]
    fn a_blocked_inviters_conference_is_declined() {
        let troll = AgentKey::from(Uuid::from_u128(TROLL));
        let conference = Uuid::from_u128(0xC0F2);
        let mut app = ingest_app(&[troll]);
        ingest(
            &mut app,
            invitation(conference, troll, false, "bait", InviteChannel::Text),
        );
        assert_eq!(
            invitation_answers(&app),
            vec![(
                ChatSessionKind::Conference {
                    id: ImSessionId::from(conference)
                },
                InviteAnswer::Decline
            )]
        );
        // The ignore-ad-hoc policy takes this same exit.
        assert_eq!(transcribed(&app), Vec::new());
    }

    /// A blocked resident's line in the **server backlog** is dropped too — the
    /// one path by which something they said before the block can still arrive
    /// — while everybody else's line in the same fetch is kept.
    #[test]
    fn server_backlog_drops_a_blocked_speaker() {
        let troll = AgentKey::from(Uuid::from_u128(TROLL));
        let friend = AgentKey::from(Uuid::from_u128(0xF11E));
        let group = GroupKey::from(Uuid::from_u128(0x6409));
        let mut app = ingest_app(&[troll]);
        // The backlog deliberately opens no tab of its own — the session that
        // fetched it opened one already — so an unblocked line opens it first.
        ingest(
            &mut app,
            SlSessionEvent::GroupSessionMessage {
                group_id: group,
                from_agent_id: friend,
                from_name: "Avatar One".to_owned(),
                message: "live line".to_owned(),
                im: session_im(friend, "Avatar One", "live line"),
            },
        );
        ingest(
            &mut app,
            SlSessionEvent::SessionServerHistory {
                kind: ChatSessionKind::Group { group_id: group },
                messages: vec![
                    ServerHistoryMessage {
                        sender: troll,
                        sender_name: "Troll Resident".to_owned(),
                        text: "said before the block".to_owned(),
                        timestamp: None,
                    },
                    ServerHistoryMessage {
                        sender: friend,
                        sender_name: "Avatar One".to_owned(),
                        text: "kept".to_owned(),
                        timestamp: None,
                    },
                ],
            },
        );
        let model = app.world().resource::<ConversationModel>();
        let band: Vec<&str> = get(model, ConversationKey::Group(group))
            .map(|entry| {
                entry
                    .server_history
                    .iter()
                    .map(|line| line.body.as_str())
                    .collect()
            })
            .unwrap_or_default();
        assert_eq!(band, vec!["kept"]);
    }

    /// **The strip and the model agree, whichever of them moved.** A click on
    /// the strip lands in the widget's `TabStrip::active`;
    /// `follow_strip_selection` is what carries it into the model — a
    /// conversation tab selects its conversation and takes the strip back from
    /// the People pane, the People tab gives the strip away. Driven through the
    /// real dynamic strip, so the tab indices it reads are the ones the widget
    /// re-derives when the People tab is put in front of Nearby.
    mod strip_sync {
        use bevy::ecs::world::CommandQueue;
        use bevy::prelude::*;
        use pretty_assertions::assert_eq;
        use sl_client_bevy::{AgentKey, Uuid};

        use super::super::{
            ConversationKey, ConversationModel, ConversationTab, ConversationsUi, ExternalStripTab,
            STRIP_ELEMENT, StripFocus, follow_strip_selection,
        };
        use crate::ui_tab::{
            DEFAULT_ELLIPSIS, DynamicTabStrip, TabButton, TabCaption, TabPlacement, TabSpec,
            TabStrip, spawn_dynamic_tab_strip,
        };

        /// A boxed error so tests can use `?`.
        type TestError = Box<dyn core::error::Error>;

        /// Run `build` against the world's commands and settle a frame.
        fn with_commands<T>(app: &mut App, build: impl FnOnce(&mut Commands) -> T) -> T {
            let mut queue = CommandQueue::default();
            let out = {
                let mut commands = Commands::new(&mut queue, app.world());
                build(&mut commands)
            };
            queue.apply(app.world_mut());
            app.update();
            out
        }

        /// The app, the strip, and its Nearby / People tab buttons: the strip
        /// the floater builds, with People put in front of Nearby the way
        /// `crate::people` does.
        fn strip_app() -> (App, DynamicTabStrip, Entity, Entity) {
            let mut app = App::new();
            app.init_resource::<ConversationModel>()
                .init_resource::<StripFocus>()
                .add_systems(Update, follow_strip_selection);
            let parent = app.world_mut().spawn(Node::default()).id();
            let strip = with_commands(&mut app, |commands| {
                spawn_dynamic_tab_strip(
                    commands,
                    parent,
                    &TabSpec {
                        element: STRIP_ELEMENT,
                        placement: TabPlacement::InlineStart,
                        labels: &[],
                        active: 0,
                        tab_index: 0,
                        font_size: 13.0,
                        strip_width: Some(150.0),
                        ellipsis: DEFAULT_ELLIPSIS,
                        translate_labels: false,
                        names: &[],
                    },
                )
            });
            let nearby = with_commands(&mut app, |commands| {
                let tab = strip.add_tab(commands, TabCaption::Literal("Nearby"), None);
                commands
                    .entity(tab.button)
                    .insert(ConversationTab(ConversationKey::Nearby));
                tab.button
            });
            let people = with_commands(&mut app, |commands| {
                let tab = strip.add_tab(commands, TabCaption::Key("people-tab"), Some(0));
                commands.entity(tab.button).insert(ExternalStripTab);
                tab.button
            });
            app.insert_resource(ConversationsUi {
                floater_root: Entity::PLACEHOLDER,
                strip,
                panel_area: Entity::PLACEHOLDER,
                nearby_field: Entity::PLACEHOLDER,
                views: std::collections::BTreeMap::new(),
            });
            app.update();
            (app, strip, nearby, people)
        }

        /// Make the tab whose button is `button` the strip's active one, as the
        /// widget's click observer does, and run a frame.
        fn click(app: &mut App, strip: DynamicTabStrip, button: Entity) -> Result<(), TestError> {
            let index = app
                .world()
                .get::<TabButton>(button)
                .ok_or("not a tab")?
                .index;
            app.world_mut()
                .get_mut::<TabStrip>(strip.strip)
                .ok_or("no strip")?
                .active = index;
            app.update();
            Ok(())
        }

        /// Whether the People pane owns the strip.
        fn external(app: &App) -> bool {
            app.world().resource::<StripFocus>().is_external()
        }

        #[test]
        fn a_click_on_the_strip_moves_the_model() -> Result<(), TestError> {
            let (mut app, strip, nearby, people) = strip_app();
            assert_eq!(
                app.world()
                    .get::<TabStrip>(strip.strip)
                    .map(|state| state.active),
                Some(1),
                "People went in front, and Nearby is still the open tab"
            );
            assert!(!external(&app));

            click(&mut app, strip, people)?;
            assert!(external(&app), "the People tab takes the strip");

            click(&mut app, strip, nearby)?;
            assert!(!external(&app), "a conversation tab takes it back");
            assert_eq!(
                app.world().resource::<ConversationModel>().active_key(),
                ConversationKey::Nearby
            );

            let peer = ConversationKey::Direct(AgentKey::from(Uuid::from_u128(7)));
            app.world_mut()
                .resource_mut::<ConversationModel>()
                .push_remote(
                    peer,
                    AgentKey::from(Uuid::from_u128(7)),
                    "Avatar Seven",
                    "hi",
                );
            let direct = with_commands(&mut app, |commands| {
                let tab = strip.add_tab(commands, TabCaption::Literal(""), None);
                commands.entity(tab.button).insert(ConversationTab(peer));
                tab.button
            });
            click(&mut app, strip, direct)?;
            let model = app.world().resource::<ConversationModel>();
            assert_eq!(model.active_key(), peer, "the IM is the open conversation");
            assert_eq!(
                model.entries.get(1).map(|entry| entry.unread),
                Some(0),
                "and opening it read it"
            );
            Ok(())
        }
    }
}
