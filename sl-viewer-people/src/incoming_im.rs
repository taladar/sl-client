//! **How an incoming message asks for attention** (`viewer-announce-incoming-im`):
//! the incoming-IM announcement, the toolbar and tab flash switches, a friend's
//! online / offline line in their IM, and the desktop's attention for a viewer
//! that is not focused.
//!
//! # The announcement
//!
//! With [`SETTING_ANNOUNCE_INCOMING_IM`] on (the reference's
//! `FSAnnounceIncomingIM`, off by default) a resident who *starts* typing an IM
//! to the agent opens the conversation at once and posts "Incoming message from
//! …" into it, before a word has arrived (`LLIMMgr::processIMTypingCore` and its
//! `typingNameCallback`). Without it a one-to-one typist is shown only in a
//! conversation that is already open — the typing notice alone opens nothing.
//!
//! Opening the conversation that early has a consequence the reference handles
//! in the same callback: the presence auto-reply is sent once per conversation,
//! so it is sent **now**, at the typing (`crate::presence`), or it would never
//! be sent — by the time the message arrives the conversation is open.
//!
//! The announcement counts as unread and lights its tab, as any line does, but
//! never flashes the toolbar button: the reference skips its "toast" for an
//! announcement, and the toolbar cue sits behind that.
//!
//! # The toolbar and the tabs
//!
//! The toolbar Conversations button flashes for a resident's line that arrives
//! while the window is closed, until the window is next shown
//! ([`crate::conversations::ConversationModel::wants_toolbar_attention`]). The
//! two switches here pick which lines count: [`SETTING_NOTIFY_IM_FLASH`]
//! (`FSNotifyIMFlash`) for IM, group and conference lines and
//! [`SETTING_NOTIFY_NEARBY_CHAT_FLASH`] (`FSNotifyNearbyChatFlash`) for nearby
//! chat, both on by default.
//!
//! A friend coming online or going offline is also written into an open IM with
//! them (`friend_status_line`), whenever the online / offline tip is raised
//! (`on_avatar_name_cache_notify`). Whether that lights up its tab is
//! [`SETTING_FLASH_ON_FRIEND_STATUS`] (`FSIMChatFlashOnFriendStatusChange`, off
//! by default); off, the line is recorded and counts as nothing new.
//!
//! # The desktop's attention
//!
//! With [`SETTING_FLASH_ON_MESSAGE`] on (`FSFlashOnMessage`, off by default),
//! a message that arrives while the viewer window is not focused asks the
//! desktop to draw attention to it for [`ATTENTION_SECONDS`] — a flashing
//! taskbar entry, an urgent window — through [`WindowAttentionRequest`], which
//! the viewer binary carries to the window system. "A message" is what the
//! reference's `LLIMProcessing::processNewMessage` flashes for: every instant
//! message but the typing notices, a group or conference line, not from a
//! blocked resident; an object's IM only with [`SETTING_FLASH_ON_OBJECT_IM`] on
//! (default on), and not under Do Not Disturb unless the agent owns the object
//! (the reference drops those before it gets that far).
//!
//! # The window title
//!
//! With [`SETTING_SHOW_MESSAGE_COUNT_IN_WINDOW_TITLE`] on
//! (`FSShowMessageCountInWindowTitle`, off by default) the viewer window's
//! title — and with it the taskbar entry and the window list — starts with the
//! number of unread IM, group and conference lines, as `(3) <title>`, `(99+)`
//! past [`MAX_TITLE_COUNT`], and goes back to the plain title at none
//! (`LLIMWellChiclet::updateApplicationWindowTitle`). What counts is
//! [`ConversationModel::unread_im_count`]: residents' lines that arrived while
//! their conversation could not be seen. Nearby chat never counts, as the
//! reference's IM well does not hold it.
//!
//! Reference (Firestorm, read-only): `llimview.cpp` (`processIMTypingCore`,
//! `typingNameCallback`, `on_new_message`), `fsfloaterimcontainer.cpp`
//! (`addFlashingSession`, `onNewMessageReceived`, `setVisible`),
//! `llcallingcard.cpp` (`on_avatar_name_cache_notify`), `llimprocessing.cpp`
//! (the `FSFlashOnMessage` call), `llwindowsdl.cpp` (`flashIcon`),
//! `llchiclet.cpp` (`LLIMWellChiclet::updateApplicationWindowTitle`,
//! `LLSysWellChiclet::setCounter`, `LLChicletPanel::onMessageCountChanged`),
//! `panel_preferences_chat.xml`, `panel_preferences_alerts.xml`.

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use sl_client_bevy::{AgentKey, ImDialog, SlEvent, SlIdentity, SlSessionEvent, Uuid};
use sl_settings::SettingValue;

use crate::conversations::{ConversationModel, ConversationNotice, LineCue};
use crate::i18n::{TransArgs, Translator};
use crate::intents::ConversationKey;
use crate::settings::ViewerSettings;
use crate::social::{MuteModel, PresenceState};

pub use sl_viewer_settings::keys::incoming_im::{
    SETTING_ANNOUNCE_INCOMING_IM, SETTING_FLASH_ON_FRIEND_STATUS, SETTING_FLASH_ON_MESSAGE,
    SETTING_FLASH_ON_OBJECT_IM, SETTING_NOTIFY_IM_FLASH, SETTING_NOTIFY_NEARBY_CHAT_FLASH,
    SETTING_SHOW_MESSAGE_COUNT_IN_WINDOW_TITLE,
};

/// The settings section these switches live in.
const ATTENTION_SECTION: &[&str] = &["chat", "attention"];

/// The Fluent key of the announcement line (arg `name`).
const ANNOUNCE_KEY: &str = "conversations-announce-incoming";

/// How long the desktop is asked to draw attention to the window — the
/// reference's `flashIcon(5.f)`.
pub const ATTENTION_SECONDS: f32 = 5.0;

/// The highest count the window title spells out; more reads `99+` — the IM
/// well's `max_displayed_count`.
pub const MAX_TITLE_COUNT: u32 = 99;

/// The longest window title, in characters — the reference's
/// `LLStringUtil::truncate(window_title, 255)`.
const MAX_TITLE_CHARS: usize = 255;

/// The window title for `base` with `unread` lines waiting: `(<n>) <base>`,
/// `(99+) <base>` past [`MAX_TITLE_COUNT`], and `base` itself at none — cut to
/// 255 characters either way.
#[must_use]
pub fn window_title(base: &str, unread: u32) -> String {
    let title = if unread == 0 {
        base.to_owned()
    } else if unread > MAX_TITLE_COUNT {
        format!("({MAX_TITLE_COUNT}+) {base}")
    } else {
        format!("({unread}) {base}")
    };
    title.chars().take(MAX_TITLE_CHARS).collect()
}

/// Register the switches with the reference's defaults.
pub fn register_settings(settings: &mut ViewerSettings) {
    for (name, default, description) in [
        (
            SETTING_ANNOUNCE_INCOMING_IM,
            false,
            "setting-desc-FSAnnounceIncomingIM",
        ),
        (
            SETTING_FLASH_ON_FRIEND_STATUS,
            false,
            "setting-desc-FSIMChatFlashOnFriendStatusChange",
        ),
        (
            SETTING_NOTIFY_NEARBY_CHAT_FLASH,
            true,
            "setting-desc-FSNotifyNearbyChatFlash",
        ),
        (
            SETTING_NOTIFY_IM_FLASH,
            true,
            "setting-desc-FSNotifyIMFlash",
        ),
        (
            SETTING_FLASH_ON_MESSAGE,
            false,
            "setting-desc-FSFlashOnMessage",
        ),
        (
            SETTING_FLASH_ON_OBJECT_IM,
            true,
            "setting-desc-FSFlashOnObjectIM",
        ),
        (
            SETTING_SHOW_MESSAGE_COUNT_IN_WINDOW_TITLE,
            false,
            "setting-desc-FSShowMessageCountInWindowTitle",
        ),
    ] {
        settings.register_in(
            ATTENTION_SECTION,
            name,
            SettingValue::Bool(default),
            description,
        );
    }
}

/// A boolean switch, or `default` (its registered default) when the store has
/// no answer.
fn switch(settings: Option<&ViewerSettings>, name: &str, default: bool) -> bool {
    settings
        .and_then(|settings| settings.store().get_bool(name).ok())
        .unwrap_or(default)
}

/// Whether a one-to-one typing start opens its conversation and is announced
/// ([`SETTING_ANNOUNCE_INCOMING_IM`]).
pub(crate) fn announces_incoming_ims(settings: Option<&ViewerSettings>) -> bool {
    switch(settings, SETTING_ANNOUNCE_INCOMING_IM, false)
}

/// The two toolbar-flash switches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ToolbarFlashToggles {
    /// An IM, group or conference line flashes ([`SETTING_NOTIFY_IM_FLASH`]).
    pub(crate) ims: bool,
    /// A nearby-chat line flashes ([`SETTING_NOTIFY_NEARBY_CHAT_FLASH`]).
    pub(crate) nearby: bool,
}

impl Default for ToolbarFlashToggles {
    /// The reference defaults: both on.
    fn default() -> Self {
        Self {
            ims: true,
            nearby: true,
        }
    }
}

impl ToolbarFlashToggles {
    /// The switches as the store holds them.
    pub(crate) fn read(settings: Option<&ViewerSettings>) -> Self {
        Self {
            ims: switch(settings, SETTING_NOTIFY_IM_FLASH, true),
            nearby: switch(settings, SETTING_NOTIFY_NEARBY_CHAT_FLASH, true),
        }
    }
}

/// A friend's online / offline line for their IM: written only into a
/// conversation that is open, and lighting its tab only with
/// [`SETTING_FLASH_ON_FRIEND_STATUS`] on.
pub(crate) fn friend_status_line(
    friend: AgentKey,
    body: String,
    settings: Option<&ViewerSettings>,
) -> ConversationNotice {
    ConversationNotice {
        key: ConversationKey::Direct(friend),
        body,
        cue: if switch(settings, SETTING_FLASH_ON_FRIEND_STATUS, false) {
            LineCue::Notice
        } else {
            LineCue::Recorded
        },
        only_if_open: true,
    }
}

/// A request that the desktop draw attention to the viewer window for
/// `seconds` (or until it is focused) — the reference's `LLWindow::flashIcon`.
/// Raised only while the window is not focused; the viewer binary owns the
/// window system and carries it out.
#[derive(Message, Debug, Clone, Copy, PartialEq)]
pub struct WindowAttentionRequest {
    /// How long the attention is asked for.
    pub seconds: f32,
}

/// The plugin: the announcement and the desktop-attention request. The
/// toolbar flash lives in the conversation model, and the friend line in the
/// friends' presence tips, which these switches only steer.
#[derive(Debug, Clone, Copy, Default)]
pub struct IncomingImPlugin;

impl Plugin for IncomingImPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<WindowAttentionRequest>().add_systems(
            Update,
            (
                // Before the ingest that would open the conversation (and
                // before the presence auto-reply, which orders itself after
                // this set).
                announce_incoming_ims
                    .in_set(IncomingImAnnouncement)
                    .before(crate::conversations::ingest_conversation_events),
                request_window_attention,
                show_count_in_window_title.after(crate::conversations::ingest_conversation_events),
            ),
        );
    }
}

/// Keep the primary window's title at [`window_title`] for the unread IM count
/// while [`SETTING_SHOW_MESSAGE_COUNT_IN_WINDOW_TITLE`] is on, and at its plain
/// title otherwise. The plain title is the one the window had when this first
/// ran; the title is written only when it changes.
fn show_count_in_window_title(
    settings: Option<Res<ViewerSettings>>,
    model: Res<ConversationModel>,
    mut windows: Query<&mut Window, With<PrimaryWindow>>,
    mut base: Local<Option<String>>,
) {
    let Ok(mut window) = windows.single_mut() else {
        return;
    };
    let base = base.get_or_insert_with(|| window.title.clone());
    let unread = if switch(
        settings.as_deref(),
        SETTING_SHOW_MESSAGE_COUNT_IN_WINDOW_TITLE,
        false,
    ) {
        model.unread_im_count()
    } else {
        0
    };
    let title = window_title(base, unread);
    if window.title != title {
        window.title = title;
    }
}

/// The system set the incoming-IM announcement runs in, so the presence
/// auto-reply can follow it.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct IncomingImAnnouncement;

/// Who a typing start announces, if anyone: a resident starting a one-to-one
/// IM ([`ConversationModel::typing_key`] finds no group or conference session
/// for it) with no conversation open yet, who is not the agent and not
/// blocked. `None` with the announcement off.
fn announced_typist(
    event: &SlSessionEvent,
    announces: bool,
    model: &ConversationModel,
    own: Option<AgentKey>,
    muted: impl Fn(Uuid, &str) -> bool,
) -> Option<AgentKey> {
    let SlSessionEvent::ImTyping {
        from_agent_id,
        from_agent_name,
        session_id,
        typing: true,
    } = event
    else {
        return None;
    };
    let key = ConversationKey::Direct(*from_agent_id);
    (announces
        && model.typing_key(*from_agent_id, *session_id) == key
        && !model.has_conversation(key)
        && !from_agent_id.uuid().is_nil()
        && own != Some(*from_agent_id)
        && !muted(from_agent_id.uuid(), from_agent_name))
    .then_some(*from_agent_id)
}

/// What the announcement and its name are read against, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the switch, the open
/// conversations, the mute list, the agent, and the name cache.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct AnnounceFacts<'w> {
    /// The settings holding the switch.
    settings: Option<Res<'w, ViewerSettings>>,
    /// The open conversations.
    model: Res<'w, ConversationModel>,
    /// The mute list: a blocked typist is not announced.
    mutes: Option<Res<'w, MuteModel>>,
    /// The agent, never announced to itself.
    identity: Res<'w, SlIdentity>,
    /// The shared name cache, for the reference's complete name.
    avatars: Res<'w, crate::world_api::AvatarState>,
}

/// Post "Incoming message from …" into the conversation a typing start opens
/// (see the module docs). The name is the reference's `getCompleteName`,
/// falling back to the name the typing notice carried until one resolves.
fn announce_incoming_ims(
    mut events: MessageReader<SlEvent>,
    facts: AnnounceFacts,
    translator: Translator,
    mut notices: MessageWriter<ConversationNotice>,
    mut announced: Local<Vec<AgentKey>>,
) {
    let announces = announces_incoming_ims(facts.settings.as_deref());
    let mutes = facts.mutes.as_deref();
    let muted = |id: Uuid, name: &str| mutes.is_some_and(|mutes| mutes.text_muted(id, name));
    // Two typing starts in one frame open one conversation, so announce once.
    announced.clear();
    for event in events.read() {
        let Some(typist) = announced_typist(
            &event.0,
            announces,
            &facts.model,
            facts.identity.agent_id,
            muted,
        ) else {
            continue;
        };
        if announced.contains(&typist) {
            continue;
        }
        announced.push(typist);
        let SlSessionEvent::ImTyping {
            from_agent_name, ..
        } = &event.0
        else {
            continue;
        };
        let name = facts
            .avatars
            .name_record(typist)
            .and_then(crate::world_api::NameRecord::complete_name)
            .unwrap_or_else(|| from_agent_name.clone());
        notices.write(ConversationNotice::new(
            ConversationKey::Direct(typist),
            translator.format(ANNOUNCE_KEY, &TransArgs::new().text("name", &name)),
        ));
    }
}

/// What a message's desktop attention depends on beside the message itself.
#[derive(Debug, Clone, Copy)]
struct AttentionRules {
    /// Whether an object's IM asks too ([`SETTING_FLASH_ON_OBJECT_IM`]).
    object_ims: bool,
    /// Whether Do Not Disturb is on, which drops a stranger object's IM.
    do_not_disturb: bool,
    /// The agent: its own echoed session lines ask nothing, its own objects'
    /// IMs pass Do Not Disturb.
    own: Option<AgentKey>,
}

/// Whether `event` is a message that asks for the desktop's attention (see the
/// module docs); `muted` says whether a sender is blocked.
fn asks_for_attention(
    event: &SlSessionEvent,
    rules: AttentionRules,
    muted: impl Fn(Uuid, &str) -> bool,
) -> bool {
    match event {
        SlSessionEvent::InstantMessageReceived(im) => match im.dialog {
            ImDialog::TypingStart | ImDialog::TypingStop => false,
            ImDialog::FromTask => {
                rules.object_ims
                    && (!rules.do_not_disturb || rules.own == Some(im.from_agent_id))
                    && !muted(im.from_agent_id.uuid(), &im.from_agent_name)
            }
            _other => !muted(im.from_agent_id.uuid(), &im.from_agent_name),
        },
        SlSessionEvent::GroupSessionMessage {
            from_agent_id,
            from_name,
            ..
        }
        | SlSessionEvent::ConferenceSessionMessage {
            from_agent_id,
            from_name,
            ..
        } => rules.own != Some(*from_agent_id) && !muted(from_agent_id.uuid(), from_name),
        _other => false,
    }
}

/// What a desktop-attention request is decided by, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct AttentionFacts<'w, 's> {
    /// The two switches.
    settings: Option<Res<'w, ViewerSettings>>,
    /// The mute list: a blocked sender asks nothing.
    mutes: Option<Res<'w, MuteModel>>,
    /// Do Not Disturb.
    presence: Option<Res<'w, PresenceState>>,
    /// The agent.
    identity: Res<'w, SlIdentity>,
    /// The primary window, whose focus decides whether attention is wanted.
    windows: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
}

/// Ask the desktop for attention when a message arrives while the window is
/// not focused and [`SETTING_FLASH_ON_MESSAGE`] is on — at most once a frame.
fn request_window_attention(
    mut events: MessageReader<SlEvent>,
    facts: AttentionFacts,
    mut requests: MessageWriter<WindowAttentionRequest>,
) {
    let settings = facts.settings.as_deref();
    let wanted = switch(settings, SETTING_FLASH_ON_MESSAGE, false)
        && !facts.windows.iter().any(|window| window.focused);
    if !wanted {
        events.clear();
        return;
    }
    let rules = AttentionRules {
        object_ims: switch(settings, SETTING_FLASH_ON_OBJECT_IM, true),
        do_not_disturb: facts
            .presence
            .as_deref()
            .is_some_and(PresenceState::is_do_not_disturb),
        own: facts.identity.agent_id,
    };
    let mutes = facts.mutes.as_deref();
    let muted = |id: Uuid, name: &str| mutes.is_some_and(|mutes| mutes.text_muted(id, name));
    if events
        .read()
        .any(|event| asks_for_attention(&event.0, rules, muted))
    {
        requests.write(WindowAttentionRequest {
            seconds: ATTENTION_SECONDS,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{GroupKey, InstantMessage, RegionCoordinates};

    /// The agent the tests run as.
    const OWN: u128 = 0x0001;

    /// A resident who writes to it.
    const PEER: u128 = 0x0BEE;

    /// An instant message of `dialog` from `from`.
    fn im(from: AgentKey, dialog: ImDialog) -> SlSessionEvent {
        SlSessionEvent::InstantMessageReceived(Box::new(InstantMessage {
            from_agent_id: from,
            from_agent_name: "Avatar Bee".to_owned(),
            to_agent_id: AgentKey::from(Uuid::from_u128(OWN)),
            dialog,
            from_group: false,
            region_id: None,
            position: RegionCoordinates::new(0.0, 0.0, 0.0),
            offline: false,
            timestamp: None,
            id: Uuid::from_u128(0x5E55),
            parent_estate_id: 0,
            message: "hello".to_owned(),
            binary_bucket: Vec::new(),
        }))
    }

    /// A typing start (or stop) from `from` in `session`.
    fn typing(from: AgentKey, session: Uuid, typing: bool) -> SlSessionEvent {
        SlSessionEvent::ImTyping {
            from_agent_id: from,
            from_agent_name: "Avatar Bee".to_owned(),
            session_id: session,
            typing,
        }
    }

    /// The rules of an available agent who lets object IMs through.
    fn rules() -> AttentionRules {
        AttentionRules {
            object_ims: true,
            do_not_disturb: false,
            own: Some(AgentKey::from(Uuid::from_u128(OWN))),
        }
    }

    /// Nobody is blocked.
    fn nobody(_id: Uuid, _name: &str) -> bool {
        false
    }

    /// Everybody is blocked.
    fn everybody(_id: Uuid, _name: &str) -> bool {
        true
    }

    /// With the switch on, a stranger starting an IM is announced; with it off,
    /// with a conversation already open, from a blocked resident or for the
    /// agent itself, nobody is.
    #[test]
    fn a_typing_start_is_announced_only_when_it_opens_a_conversation() {
        let peer = AgentKey::from(Uuid::from_u128(PEER));
        let own = Some(AgentKey::from(Uuid::from_u128(OWN)));
        let session = Uuid::from_u128(0x5E55);
        let model = ConversationModel::default();
        let start = typing(peer, session, true);
        assert_eq!(
            announced_typist(&start, true, &model, own, nobody),
            Some(peer)
        );
        assert_eq!(announced_typist(&start, false, &model, own, nobody), None);
        assert_eq!(announced_typist(&start, true, &model, own, everybody), None);
        assert_eq!(
            announced_typist(&typing(peer, session, false), true, &model, own, nobody),
            None,
            "a stop announces nothing"
        );
        assert_eq!(
            announced_typist(&start, true, &model, Some(peer), nobody),
            None,
            "the agent is never announced to itself"
        );
    }

    /// A typing start in a group session that is open is that group's, not a
    /// new one-to-one IM, so it announces nothing.
    #[test]
    fn a_typing_start_in_an_open_group_is_not_announced() {
        let peer = AgentKey::from(Uuid::from_u128(PEER));
        let group = Uuid::from_u128(0x6409);
        let mut model = ConversationModel::default();
        model.open_for_test(ConversationKey::Group(GroupKey::from(group)));
        assert_eq!(
            announced_typist(&typing(peer, group, true), true, &model, None, nobody),
            None
        );
    }

    /// A typing start for a conversation that is already open is not announced
    /// a second time.
    #[test]
    fn an_open_conversation_is_not_announced_again() {
        let peer = AgentKey::from(Uuid::from_u128(PEER));
        let mut model = ConversationModel::default();
        model.open_for_test(ConversationKey::Direct(peer));
        assert_eq!(
            announced_typist(
                &typing(peer, Uuid::from_u128(1), true),
                true,
                &model,
                None,
                nobody
            ),
            None
        );
    }

    /// An IM, a teleport offer and a group or conference line ask for the
    /// desktop's attention; a typing notice, a blocked sender and the agent's
    /// own echoed session line do not.
    #[test]
    fn messages_ask_for_attention_and_typing_does_not() {
        let peer = AgentKey::from(Uuid::from_u128(PEER));
        let own = AgentKey::from(Uuid::from_u128(OWN));
        assert!(asks_for_attention(
            &im(peer, ImDialog::Message),
            rules(),
            nobody
        ));
        assert!(asks_for_attention(
            &im(peer, ImDialog::LureUser),
            rules(),
            nobody
        ));
        assert!(!asks_for_attention(
            &im(peer, ImDialog::TypingStart),
            rules(),
            nobody
        ));
        assert!(!asks_for_attention(
            &im(peer, ImDialog::Message),
            rules(),
            everybody
        ));
        let group_line = |from: AgentKey| SlSessionEvent::GroupSessionMessage {
            group_id: GroupKey::from(Uuid::from_u128(0x6409)),
            from_agent_id: from,
            from_name: "Avatar Bee".to_owned(),
            message: "hi all".to_owned(),
            im: Box::new(InstantMessage {
                from_agent_id: from,
                from_agent_name: "Avatar Bee".to_owned(),
                to_agent_id: own,
                dialog: ImDialog::SessionSend,
                from_group: true,
                region_id: None,
                position: RegionCoordinates::new(0.0, 0.0, 0.0),
                offline: false,
                timestamp: None,
                id: Uuid::from_u128(0x6409),
                parent_estate_id: 0,
                message: "hi all".to_owned(),
                binary_bucket: Vec::new(),
            }),
        };
        assert!(asks_for_attention(&group_line(peer), rules(), nobody));
        assert!(!asks_for_attention(&group_line(own), rules(), nobody));
    }

    /// An object's IM asks only with its switch on, and under Do Not Disturb
    /// only when the agent owns the object.
    #[test]
    fn an_object_im_follows_its_switch_and_do_not_disturb() {
        let stranger = AgentKey::from(Uuid::from_u128(PEER));
        let own = AgentKey::from(Uuid::from_u128(OWN));
        let object_im = im(stranger, ImDialog::FromTask);
        assert!(asks_for_attention(&object_im, rules(), nobody));
        let off = AttentionRules {
            object_ims: false,
            ..rules()
        };
        assert!(!asks_for_attention(&object_im, off, nobody));
        let busy = AttentionRules {
            do_not_disturb: true,
            ..rules()
        };
        assert!(!asks_for_attention(&object_im, busy, nobody));
        assert!(asks_for_attention(
            &im(own, ImDialog::FromTask),
            busy,
            nobody
        ));
        assert!(
            asks_for_attention(&im(stranger, ImDialog::Message), busy, nobody),
            "Do Not Disturb keeps a resident's IM asking, as the reference does"
        );
    }

    /// A friend's line lights its tab only with the switch on, and is only ever
    /// written into an open conversation.
    #[test]
    fn a_friend_status_line_is_quiet_unless_asked() {
        let friend = AgentKey::from(Uuid::from_u128(PEER));
        let line = friend_status_line(friend, "Avatar Bee is online.".to_owned(), None);
        assert_eq!(line.cue, LineCue::Recorded);
        assert!(line.only_if_open);
        assert_eq!(line.key, ConversationKey::Direct(friend));
        let mut settings = ViewerSettings::declared_for_test(&[register_settings]);
        settings.set(
            sl_settings::Scope::Global,
            SETTING_FLASH_ON_FRIEND_STATUS,
            SettingValue::Bool(true),
        );
        let lit = friend_status_line(friend, String::new(), Some(&settings));
        assert_eq!(lit.cue, LineCue::Notice);
    }

    /// The switches register with the reference's defaults.
    #[test]
    fn the_switches_default_as_the_reference_does() {
        let settings = ViewerSettings::declared_for_test(&[register_settings]);
        let settings = Some(&settings);
        assert!(!announces_incoming_ims(settings));
        assert_eq!(
            ToolbarFlashToggles::read(settings),
            ToolbarFlashToggles {
                ims: true,
                nearby: true
            }
        );
        assert!(!switch(settings, SETTING_FLASH_ON_MESSAGE, true));
        assert!(switch(settings, SETTING_FLASH_ON_OBJECT_IM, false));
        assert!(!switch(settings, SETTING_FLASH_ON_FRIEND_STATUS, true));
        assert!(!switch(
            settings,
            SETTING_SHOW_MESSAGE_COUNT_IN_WINDOW_TITLE,
            true
        ));
    }

    /// The count goes in front in brackets, `99+` past the well's limit, and
    /// not at all at none; the title is cut to 255 characters.
    #[test]
    fn the_window_title_carries_the_count() {
        assert_eq!(window_title("Viewer", 0), "Viewer");
        assert_eq!(window_title("Viewer", 1), "(1) Viewer");
        assert_eq!(window_title("Viewer", 99), "(99) Viewer");
        assert_eq!(window_title("Viewer", 100), "(99+) Viewer");
        let long = "ü".repeat(300);
        let cut = window_title(&long, 7);
        assert_eq!(cut.chars().count(), 255);
        assert!(cut.starts_with("(7) üü"));
    }

    /// The system keeps the primary window's title: plain while the switch is
    /// off, counted while it is on — a shown window on another tab still
    /// counts — and plain again once it is switched off.
    #[test]
    fn the_window_title_follows_the_switch_and_the_count() {
        let mut app = App::new();
        app.insert_resource(ConversationModel::default())
            .insert_resource(ViewerSettings::declared_for_test(&[register_settings]))
            .add_systems(Update, show_count_in_window_title);
        let window = app
            .world_mut()
            .spawn((
                Window {
                    title: "Viewer".to_owned(),
                    ..Window::default()
                },
                PrimaryWindow,
            ))
            .id();
        let title = |app: &App| {
            app.world()
                .get::<Window>(window)
                .map(|window| window.title.clone())
        };
        let peer = AgentKey::from(Uuid::from_u128(PEER));
        app.world_mut()
            .resource_mut::<ConversationModel>()
            .push_direct_for_test(peer);
        app.update();
        assert_eq!(title(&app).as_deref(), Some("Viewer"), "off by default");

        app.world_mut().resource_mut::<ViewerSettings>().set(
            sl_settings::Scope::Global,
            SETTING_SHOW_MESSAGE_COUNT_IN_WINDOW_TITLE,
            SettingValue::Bool(true),
        );
        app.update();
        assert_eq!(title(&app).as_deref(), Some("(1) Viewer"));
        app.world_mut()
            .resource_mut::<ConversationModel>()
            .push_direct_for_test(peer);
        app.update();
        assert_eq!(title(&app).as_deref(), Some("(2) Viewer"));

        app.world_mut()
            .resource_mut::<ConversationModel>()
            .set_attention_policy(crate::conversations::AttentionPolicy {
                window_shown: true,
                ..crate::conversations::AttentionPolicy::default()
            });
        app.update();
        assert_eq!(
            title(&app).as_deref(),
            Some("(2) Viewer"),
            "not the active tab"
        );
        app.world_mut().resource_mut::<ViewerSettings>().set(
            sl_settings::Scope::Global,
            SETTING_SHOW_MESSAGE_COUNT_IN_WINDOW_TITLE,
            SettingValue::Bool(false),
        );
        app.update();
        assert_eq!(title(&app).as_deref(), Some("Viewer"));
    }
}
