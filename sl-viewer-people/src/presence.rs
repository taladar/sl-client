//! **Presence modes** (`viewer-do-not-disturb-away`): Away / auto-AFK, Do Not
//! Disturb (the reference calls the visible state *Unavailable*), and the two
//! Firestorm autorespond modes — plus the canned IM replies they send.
//!
//! # The four modes
//!
//! - **Away** — session state, set by hand from Comm ▸ Online Status or
//!   automatically after `SETTING_AFK_TIMEOUT` seconds without input, and
//!   cleared by the next input once it has held [`MIN_AFK_SECS`](crate::social::MIN_AFK_SECS) (so a stray
//!   mouse twitch while the screen-saver runs does not un-away you). Going away
//!   starts `ANIM_AGENT_AWAY` and raises `ControlFlags::AWAY` in the
//!   `AgentUpdate` the movement driver sends.
//! - **Do Not Disturb** — session state, a manual mode that starts
//!   `ANIM_AGENT_DO_NOT_DISTURB` (so every other viewer's tag reads
//!   *Unavailable*), **queues** incoming toasts and offer cards instead of
//!   showing them, and answers IMs with the busy reply.
//! - **Autorespond** and **Autorespond to non-friends** — the Firestorm
//!   extension: answer IMs but keep receiving them normally. Unlike the first
//!   two these **persist per account** ([`SETTING_AUTORESPOND_MODE`] /
//!   [`SETTING_AUTORESPOND_NON_FRIENDS_MODE`]), exactly as the reference stores
//!   them, so they survive a relog.
//!
//! The two session modes deliberately do **not** persist: the reference resets
//! both at login, and a viewer that came back Unavailable after a crash would
//! silently swallow everyone's IMs.
//!
//! # Who sees what
//!
//! Away and Do Not Disturb are broadcast the only way the protocol carries
//! them: as **signalled animations**. The simulator relays our `AgentAnimation`
//! to everyone nearby, whose viewer reads the id out of the signalled set and
//! writes the status line on our tag — which is also how *we* read *their*
//! state ([`crate::name_tag_content`]). There is deliberately no local
//! playback here (unlike `crate::typing`): a presence change is not a
//! latency-sensitive gesture, and the simulator's echo of our own
//! `AgentAnimation` is what the own tag reads, so playing it locally as well
//! would only risk double-driving the pose. The autorespond modes have no wire
//! representation at all — they are ours alone, shown only on our own tag.
//!
//! # The replies
//!
//! An IM that arrives while a mode is on gets one canned answer, sent as an
//! [`ImDialog::DoNotDisturbAutoResponse`](sl_client_bevy::ImDialog) IM
//! ([`Command::AutoResponse`]) so the sender's viewer knows it was automatic
//! and never answers it in turn. Following the reference, the reply is sent
//! **once per conversation** — only when no conversation with that resident is
//! open yet — so a back-and-forth is not answered line by line; closing the
//! conversation arms it again. The precedence between modes mirrors
//! `LLIMProcessing::getAutoresponseTextForAvatar`: Do Not Disturb, then
//! autorespond-to-non-friends (for a non-friend), then autorespond, then away
//! (only with [`SETTING_SEND_AWAY_RESPONSE`] on).
//!
//! The **text** of that reply is not always the global one: a
//! [contact set](crate::contact_sets) the sender is filed under may carry its
//! own (`crate::contact_sets::SetAutoresponseMode`), and it wins — the
//! reference's `getAutoresponseForFriend`, consulted before
//! `gSavedPerAccountSettings`, which is what makes "my partner gets a different
//! Unavailable message" work. Only the three *mode* replies can be overridden
//! that way; the away and blocked replies are statements about the user, not
//! about the sender, and the reference gives them no per-set layer either.
//!
//! A mode reply can also **carry an inventory item**
//! ([`SETTING_AUTORESPONSE_ITEM`](crate::world_api::SETTING_AUTORESPONSE_ITEM),
//! the reference's `FSAutoresponseItemUUID`) — a landmark or a notecard saying
//! more than a line of text can. The blocked-sender reply never sends it: that
//! reply exists to tell someone they are blocked, not to give them a present.
//!
//! A **blocked** sender is handled first and separately: with
//! [`SETTING_SEND_MUTED_RESPONSE`] on they get the "you are blocked" reply and
//! nothing else, and with it off they get no reply at all, whatever mode is on.
//!
//! Reference (Firestorm, read-only): `llagent.cpp`
//! (`setAFK` / `clearAFK` / `setDoNotDisturb` / `selectAutorespond*`),
//! `llappviewer.cpp` (`idle_afk_check`, the `QuitAfterSecondsOfAFK` check),
//! `llimprocessing.cpp` (`getAutoresponseTextForAvatar` and the reply
//! decision), `menu_viewer.xml` (Comm ▸ Online Status).

use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll};
use bevy::prelude::*;
use sl_client_bevy::{
    AnimationKey, Command, ImDialog, SlAgentParcel, SlCommand, SlEvent, SlIdentity, SlSessionEvent,
};
use sl_settings::SettingValue;

use crate::contact_sets::{ContactSets, SetAutoresponseMode};
use crate::conversations::{ConversationModel, ConversationNotice};
use crate::intents::ConversationKey;
use crate::notifications::ShowNotification;
use crate::settings::ViewerSettings;
use crate::social::PresenceState;
use crate::world_api::rlv_gate::RlvGate;
use crate::world_api::{SETTING_AUTORESPOND_MODE, SETTING_AUTORESPOND_NON_FRIENDS_MODE};

/// The settings section the presence modes and their replies live in.
pub(crate) const PRESENCE_SECTION: &[&str] = &["presence"];

// The keys the preferences floater binds its controls to live in
// `sl-viewer-settings`, the layer beneath both this crate and the panel; the
// defaults and descriptions below stay here, with the behaviour.
pub use sl_viewer_settings::keys::presence::{
    SETTING_AWAY_RESPONSE, SETTING_MUTED_RESPONSE, SETTING_QUIT_AFTER_AFK,
    SETTING_SEND_AWAY_RESPONSE, SETTING_SEND_MUTED_RESPONSE, SETTING_SIT_ON_AWAY,
};

/// The default away reply (the reference `AwayAvatarResponseDefault`).
const AWAY_RESPONSE_DEFAULT: &str = "The Resident you messaged is currently away from keyboard. \
                                     Your message will still be shown in their IM panel for \
                                     later viewing.";

/// The default blocked-sender reply (the reference `MutedAvatarsResponseDefault`).
const MUTED_RESPONSE_DEFAULT: &str =
    "The Resident you messaged has blocked you from sending them any messages.";

/// The short name of the built-in away animation in the [`sl_anim`] registry.
const AWAY_ANIMATION: &str = "away";

/// The short name of the built-in do-not-disturb animation in the [`sl_anim`]
/// registry.
const DND_ANIMATION: &str = "do_not_disturb";

/// Register the presence settings. The two mode flags bind at account scope
/// (the reference keeps them per account); the replies live with the other
/// canned replies on the chat tab; the two away behaviours are global.
pub fn register_settings(settings: &mut ViewerSettings) {
    settings.register_in(
        PRESENCE_SECTION,
        SETTING_AUTORESPOND_MODE,
        SettingValue::Bool(false),
        "setting-desc-AutorespondMode",
    );
    settings.register_in(
        PRESENCE_SECTION,
        SETTING_AUTORESPOND_NON_FRIENDS_MODE,
        SettingValue::Bool(false),
        "setting-desc-AutorespondNonFriendsMode",
    );
    settings.register_in(
        PRESENCE_SECTION,
        SETTING_SEND_AWAY_RESPONSE,
        SettingValue::Bool(false),
        "setting-desc-SendAwayAvatarResponse",
    );
    settings.register_in(
        PRESENCE_SECTION,
        SETTING_AWAY_RESPONSE,
        SettingValue::String(AWAY_RESPONSE_DEFAULT.to_owned()),
        "setting-desc-AwayAvatarResponse",
    );
    settings.register_in(
        PRESENCE_SECTION,
        SETTING_SEND_MUTED_RESPONSE,
        SettingValue::Bool(false),
        "setting-desc-SendMutedAvatarResponse",
    );
    settings.register_in(
        PRESENCE_SECTION,
        SETTING_MUTED_RESPONSE,
        SettingValue::String(MUTED_RESPONSE_DEFAULT.to_owned()),
        "setting-desc-MutedAvatarResponse",
    );
    settings.register_in(
        PRESENCE_SECTION,
        SETTING_SIT_ON_AWAY,
        SettingValue::Bool(false),
        "setting-desc-AvatarSitOnAway",
    );
    settings.register_in(
        PRESENCE_SECTION,
        SETTING_QUIT_AFTER_AFK,
        SettingValue::U32(0),
        "setting-desc-QuitAfterSecondsOfAFK",
    );
}

/// Which presence mode a canned reply came from — what
/// [`reply_for`] resolved, so the caller can pick the right text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReplyMode {
    /// The sender is blocked and [`SETTING_SEND_MUTED_RESPONSE`] is on.
    Muted,
    /// Do Not Disturb is on.
    DoNotDisturb,
    /// Autorespond-to-non-friends is on and the sender is not a friend.
    AutorespondNonFriends,
    /// Autorespond is on.
    Autorespond,
    /// Away, with [`SETTING_SEND_AWAY_RESPONSE`] on.
    Away,
}

impl ReplyMode {
    /// Which per-set override, if any, answers this mode. The away and blocked
    /// replies have none — see the module doc.
    #[must_use]
    const fn set_override(self) -> Option<SetAutoresponseMode> {
        match self {
            Self::DoNotDisturb => Some(SetAutoresponseMode::Busy),
            Self::Autorespond => Some(SetAutoresponseMode::Autorespond),
            Self::AutorespondNonFriends => Some(SetAutoresponseMode::NonFriends),
            Self::Muted | Self::Away => None,
        }
    }
}

/// The mode flags a reply decision reads — pulled out of the settings store and
/// the live presence state so the decision itself is a pure function.
#[expect(
    clippy::struct_excessive_bools,
    reason = "a direct mirror of the independent mode flags the reference's \
              `getAutoresponseTextForAvatar` reads; folding them into enums would \
              invent states the settings cannot express"
)]
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ReplyModes {
    /// Away is on.
    pub(crate) away: bool,
    /// Away replies are enabled ([`SETTING_SEND_AWAY_RESPONSE`]).
    pub(crate) send_away: bool,
    /// Do Not Disturb is on.
    pub(crate) do_not_disturb: bool,
    /// Autorespond is on.
    pub(crate) autorespond: bool,
    /// Autorespond-to-non-friends is on.
    pub(crate) autorespond_non_friends: bool,
    /// Blocked-sender replies are enabled ([`SETTING_SEND_MUTED_RESPONSE`]).
    pub(crate) send_muted: bool,
}

/// Decide which canned reply (if any) answers an IM from a sender who is / is
/// not a friend and is / is not blocked — the reference's
/// `getAutoresponseTextForAvatar` precedence, with the blocked case lifted in
/// front of it (the reference decides that one a level up, before the modes are
/// consulted at all).
#[must_use]
pub(crate) const fn reply_for(
    modes: ReplyModes,
    is_friend: bool,
    is_blocked: bool,
) -> Option<ReplyMode> {
    if is_blocked {
        // A blocked sender never reaches the mode chain: either they are told
        // they are blocked, or they hear nothing at all.
        return if modes.send_muted {
            Some(ReplyMode::Muted)
        } else {
            None
        };
    }
    if modes.do_not_disturb {
        return Some(ReplyMode::DoNotDisturb);
    }
    if modes.autorespond_non_friends && !is_friend {
        return Some(ReplyMode::AutorespondNonFriends);
    }
    if modes.autorespond {
        return Some(ReplyMode::Autorespond);
    }
    if modes.away && modes.send_away {
        return Some(ReplyMode::Away);
    }
    None
}

/// The presence plugin: the state, its settings, the AFK clock, the wire
/// advertisement and the IM auto-reply.
#[derive(Debug)]
pub struct PresencePlugin;

impl Plugin for PresencePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PresenceState>().add_systems(
            Update,
            (
                track_presence_activity,
                clear_away_when_its_animation_stops.before(advertise_presence),
                advertise_presence,
                // The reply decision asks whether a conversation with the
                // sender is already open, which must mean "before this IM" —
                // so it runs ahead of the ingest that would open one.
                // After the incoming-IM announcement, so the "Autoresponse
                // sent" line follows it as in the reference.
                auto_respond_to_ims
                    .after(crate::incoming_im::IncomingImAnnouncement)
                    .before(crate::conversations::ingest_conversation_events),
            ),
        );
    }
}

/// What counts as activity, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the keys and buttons held,
/// and the pointer motion and wheel of this frame.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct ActivityInput<'w> {
    /// Held keys.
    keys: Res<'w, ButtonInput<KeyCode>>,
    /// Held mouse buttons.
    buttons: Res<'w, ButtonInput<MouseButton>>,
    /// This frame's pointer motion.
    motion: Res<'w, AccumulatedMouseMotion>,
    /// This frame's wheel scroll.
    scroll: Res<'w, AccumulatedMouseScroll>,
}

impl ActivityInput<'_> {
    /// Whether the user did anything this frame — what resets the idle timer.
    fn is_active(&self) -> bool {
        self.keys.get_pressed().next().is_some()
            || self.buttons.get_pressed().next().is_some()
            || self.motion.delta != Vec2::ZERO
            || self.scroll.delta != Vec2::ZERO
    }
}

/// What an auto-reply is decided by, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the settings that switch each
/// mode on, the friend and mute lists the sender is classified against, the
/// contact sets a per-set reply comes from, the inventory an attached item is
/// resolved in, the conversations that say whether this sender has had a reply,
/// and our own agent id.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct AutoRespondFacts<'w> {
    /// The settings that switch each reply mode on and hold its text.
    settings: Option<Res<'w, ViewerSettings>>,
    /// The friend roster, which the non-friend mode splits on.
    friends: Option<Res<'w, crate::social::FriendsModel>>,
    /// The mute list, which selects the blocked-sender reply.
    mutes: Option<Res<'w, crate::social::MuteModel>>,
    /// The contact sets, for a per-set reply.
    sets: Option<Res<'w, ContactSets>>,
    /// The inventory an attached autoresponse item is resolved in.
    inventory: Res<'w, crate::inventory::InventoryModel>,
    /// The open conversations: an open one means this sender already had a reply.
    conversations: Res<'w, ConversationModel>,
    /// Our own agent, so our own IMs are never answered.
    identity: Res<'w, SlIdentity>,
}

/// Advance the idle / away clocks, note any user input, and apply the two
/// timeouts: go away after `SETTING_AFK_TIMEOUT` idle seconds, and log out
/// after [`SETTING_QUIT_AFTER_AFK`] away seconds.
///
/// "Input" is any key held or pressed, any mouse button, and any pointer motion
/// or scroll — the same breadth the reference's window handlers cover.
///
/// `SETTING_AFK_TIMEOUT`: crate::world_api::SETTING_AFK_TIMEOUT
fn track_presence_activity(
    time: Res<Time>,
    input: ActivityInput,
    settings: Option<Res<ViewerSettings>>,
    identity: Res<SlIdentity>,
    mut state: ResMut<PresenceState>,
    mut quit: MessageWriter<crate::session::QuitRequested>,
    rlv: RlvGate,
) {
    let dt = time.delta_secs();
    state.tick(dt);
    if input.is_active() {
        state.note_activity();
    }
    // Nothing is timed until there is a session to be away in (the reference's
    // "don't set AFK before a region" guard).
    if identity.agent_id.is_none() {
        state.reset_idle();
        return;
    }
    let store = settings.as_deref().map(ViewerSettings::store);
    // `@allowidle` holds the timeout at half an hour, whatever the user set
    // (`llappviewer.cpp:540`).
    let afk_timeout = rlv.away_timeout_seconds(
        store
            .and_then(|store| store.get_u32(crate::world_api::SETTING_AFK_TIMEOUT).ok())
            .unwrap_or(0),
    );
    if afk_timeout > 0 && f64::from(state.idle_secs()) > f64::from(afk_timeout) && !state.is_away()
    {
        info!("presence: idle for {afk_timeout}s, going away");
        state.set_away(true);
    }
    let quit_after = store
        .and_then(|store| store.get_u32(SETTING_QUIT_AFTER_AFK).ok())
        .unwrap_or(0);
    if quit_after > 0 && state.is_away() && f64::from(state.away_secs()) > f64::from(quit_after) {
        info!("presence: away for {quit_after}s, logging out");
        quit.write(crate::session::QuitRequested);
    }
}

/// Clear Away when the own avatar's away animation stops — the reference's
/// `LLAgent::onAnimStop` for `ANIM_AGENT_AWAY`: the animation ending (Stop
/// Animations, or a script stopping it) means the user came back. Not under
/// `@allowidle`, where whatever stopped it may have been anything but the user.
///
/// "Stops" is the animation dropping out of an update that follows one which
/// listed it; the simulator lists the whole set each time.
fn clear_away_when_its_animation_stops(
    mut events: MessageReader<SlEvent>,
    identity: Res<SlIdentity>,
    mut playing: Local<bool>,
    mut state: ResMut<PresenceState>,
    rlv: RlvGate,
) {
    let Some(away) = sl_anim::builtin_animation_by_name(AWAY_ANIMATION) else {
        return;
    };
    for event in events.read() {
        let SlSessionEvent::AvatarAnimation {
            avatar_id,
            animations,
            ..
        } = &event.0
        else {
            continue;
        };
        if identity.agent_id != Some(*avatar_id) {
            continue;
        }
        let now = animations
            .iter()
            .any(|animation| animation.anim_id == away.id);
        if *playing && !now && state.is_away() {
            if rlv.clears_away_on_animation_stop() {
                info!("presence: the away animation stopped, no longer away");
                state.set_away(false);
            } else {
                info!("presence: the away animation stopped; RLV keeps the agent away");
            }
        }
        *playing = now;
    }
}

/// Reconcile the wire representation of the two session modes on their edges:
/// start / stop the away and do-not-disturb animations (which is how every
/// other viewer learns the state), and sit / stand the avatar under
/// [`SETTING_SIT_ON_AWAY`].
///
/// The `ControlFlags::AWAY`(sl_client_bevy::ControlFlags) bit is not sent
/// here — the movement driver owns the control-flag word and folds the away bit
/// into it (`movement::drive_avatar_controls`), because a separate
/// writer would just fight it for the same field.
fn advertise_presence(
    settings: Option<Res<ViewerSettings>>,
    agent: Res<SlAgentParcel>,
    mut ground_sit: ResMut<crate::world_api::SelfGroundSit>,
    mut state: ResMut<PresenceState>,
    mut commands: MessageWriter<SlCommand>,
) {
    if let Some(away) = state.take_away_edge() {
        if let Some(id) = sl_anim::builtin_animation_by_name(AWAY_ANIMATION) {
            let key = AnimationKey::from(id.id);
            commands.write(SlCommand(if away {
                Command::PlayAnimation(key)
            } else {
                Command::StopAnimation(key)
            }));
        }
        apply_sit_on_away(
            away,
            settings.as_deref(),
            &agent,
            &mut ground_sit,
            &mut state,
            &mut commands,
        );
    }
    if let Some(busy) = state.take_dnd_edge()
        && let Some(id) = sl_anim::builtin_animation_by_name(DND_ANIMATION)
    {
        let key = AnimationKey::from(id.id);
        commands.write(SlCommand(if busy {
            Command::PlayAnimation(key)
        } else {
            Command::StopAnimation(key)
        }));
    }
}

/// The reference's `AvatarSitOnAway`: ground-sit on going away and stand back
/// up on returning — but only when *we* sat it down (an avatar that was already
/// sitting on an object when it went away is left exactly where it is).
fn apply_sit_on_away(
    away: bool,
    settings: Option<&ViewerSettings>,
    agent: &SlAgentParcel,
    ground_sit: &mut crate::world_api::SelfGroundSit,
    state: &mut PresenceState,
    commands: &mut MessageWriter<SlCommand>,
) {
    let enabled = settings.is_some_and(|settings| {
        settings
            .store()
            .get_bool(SETTING_SIT_ON_AWAY)
            .unwrap_or(false)
    });
    if away {
        if enabled && agent.seated_on.is_none() && !ground_sit.sitting {
            commands.write(SlCommand(Command::SitOnGround));
            ground_sit.sitting = true;
            state.set_sat_on_away(true);
        }
    } else if state.sat_on_away() {
        // Stand back up whatever the setting says now — leaving the avatar sat
        // down because the preference was switched off mid-away would be worse
        // than honouring the state we created.
        commands.write(SlCommand(Command::Stand));
        ground_sit.sitting = false;
        state.set_sat_on_away(false);
    }
}

/// Answer an incoming IM with the canned reply of whichever mode is on, once
/// per conversation, and note the reply in that conversation's transcript —
/// or, with the incoming-IM announcement on ([`crate::incoming_im`]), answer
/// the typing start that opens the conversation instead.
fn auto_respond_to_ims(
    mut events: MessageReader<SlEvent>,
    presence: Res<PresenceState>,
    facts: AutoRespondFacts,
    mut commands: MessageWriter<SlCommand>,
    mut notices: MessageWriter<ConversationNotice>,
    rlv: RlvGate,
) {
    let modes = ReplyModes {
        away: presence.is_away(),
        send_away: bool_setting(facts.settings.as_deref(), SETTING_SEND_AWAY_RESPONSE),
        do_not_disturb: presence.is_do_not_disturb(),
        autorespond: bool_setting(facts.settings.as_deref(), SETTING_AUTORESPOND_MODE),
        autorespond_non_friends: bool_setting(
            facts.settings.as_deref(),
            SETTING_AUTORESPOND_NON_FRIENDS_MODE,
        ),
        send_muted: bool_setting(facts.settings.as_deref(), SETTING_SEND_MUTED_RESPONSE),
    };
    let announces = crate::incoming_im::announces_incoming_ims(facts.settings.as_deref());
    for event in events.read() {
        let (sender, sender_name) = match &event.0 {
            // Only a typed 1:1 IM from a live sender is answered: a group or
            // conference line, an offer, another client's auto-reply, and a
            // store-and-forward offline IM all fall through (the reference's
            // `offline == IM_ONLINE` and `from_id.notNull()` guards).
            SlSessionEvent::InstantMessageReceived(im)
                if im.dialog == ImDialog::Message
                    && !im.from_group
                    && !im.offline
                    && !crate::conversations::is_grid_notice(im) =>
            {
                (im.from_agent_id, im.from_agent_name.as_str())
            }
            // With the incoming-IM announcement on, a resident *starting* to
            // type opens the conversation — so the reply goes now, or it would
            // never go: by the time their message arrives the conversation is
            // open. The reference sends it from the same callback that posts
            // the announcement (`typingNameCallback`), and spares a Linden.
            SlSessionEvent::ImTyping {
                from_agent_id,
                from_agent_name,
                session_id,
                typing: true,
            } if announces
                && facts.conversations.typing_key(*from_agent_id, *session_id)
                    == ConversationKey::Direct(*from_agent_id)
                && !crate::world_api::rlv_gate::is_linden_name(from_agent_name) =>
            {
                (*from_agent_id, from_agent_name.as_str())
            }
            _other => continue,
        };
        if sender.uuid().is_nil() || facts.identity.agent_id == Some(sender) {
            continue;
        }
        let is_friend = facts
            .friends
            .as_deref()
            .is_some_and(|friends| friends.is_friend(sender));
        // A sender whose words RLV keeps from the user gets no canned reply
        // either: they are told `blocked_recvim_remote` instead
        // (`llimprocessing.cpp:983`).
        if !rlv.allows_receive_im(sender.uuid()) {
            continue;
        }
        let is_blocked = facts
            .mutes
            .as_deref()
            .is_some_and(|mutes| mutes.text_muted(sender.uuid(), sender_name));
        let Some(mode) = reply_for(modes, is_friend, is_blocked) else {
            continue;
        };
        // Once per conversation, as the reference does: an already-open
        // conversation means this resident has had the reply.
        let key = ConversationKey::Direct(sender);
        if facts.conversations.has_conversation(key) {
            continue;
        }
        let Some(message) = reply_text(
            facts.settings.as_deref(),
            facts.sets.as_deref(),
            sender,
            mode,
        ) else {
            continue;
        };
        commands.write(SlCommand(Command::AutoResponse {
            to_agent_id: sender,
            message: message.clone(),
        }));
        notices.write(ConversationNotice::new(
            key,
            format!("Autoresponse sent: {message}"),
        ));
        // The reference's `FSAutoresponseItemUUID`: an autoresponse can carry an
        // inventory item along with the text (a landmark, a notecard saying more
        // than the reply has room for). Only the *mode* replies send it — the
        // blocked-sender reply exists to tell someone they are blocked, and
        // handing them a gift with it would be absurd.
        if mode != ReplyMode::Muted
            && let Some((item, command)) =
                autoresponse_item(facts.settings.as_deref(), &facts.inventory, sender)
        {
            commands.write(SlCommand(command));
            notices.write(ConversationNotice::new(
                key,
                format!("Autoresponse item sent: {item}"),
            ));
        }
    }
}

/// The optional inventory item an autoresponse carries
/// ([`SETTING_AUTORESPONSE_ITEM`](crate::world_api::SETTING_AUTORESPONSE_ITEM)),
/// as its name and the give command for it. `None` when no item is configured,
/// the setting does not parse as an id, or the item is not in the (loaded)
/// inventory — a stale configured id is silently skipped rather than sending a
/// give for something that no longer exists.
fn autoresponse_item(
    settings: Option<&ViewerSettings>,
    inventory: &crate::inventory::InventoryModel,
    to_agent_id: sl_client_bevy::AgentKey,
) -> Option<(String, Command)> {
    let configured = settings?
        .store()
        .get_str(crate::world_api::SETTING_AUTORESPONSE_ITEM)
        .ok()?;
    if configured.is_empty() {
        return None;
    }
    let item_id =
        sl_client_bevy::InventoryKey::from(configured.parse::<sl_client_bevy::Uuid>().ok()?);
    let item = inventory.find_item(item_id)?;
    Some((
        item.name.clone(),
        Command::GiveInventory {
            to_agent_id,
            item_id,
            asset_type: item.asset_type,
            item_name: item.name.clone(),
            transaction_id: sl_client_bevy::TransactionId::from(sl_client_bevy::Uuid::new_v4()),
        },
    ))
}

/// A boolean setting, defaulting to off when the store has no answer.
fn bool_setting(settings: Option<&ViewerSettings>, name: &str) -> bool {
    settings.is_some_and(|settings| settings.store().get_bool(name).unwrap_or(false))
}

/// The reply text to answer `sender` with in a resolved [`ReplyMode`]: the
/// override from the smallest contact set they are filed under that carries one,
/// else the configured global text — or `None` when that is empty (a user who
/// blanked the field wants no reply sent).
pub(crate) fn reply_text(
    settings: Option<&ViewerSettings>,
    sets: Option<&ContactSets>,
    sender: sl_client_bevy::AgentKey,
    mode: ReplyMode,
) -> Option<String> {
    if let Some(set_mode) = mode.set_override()
        && let Some(text) = sets.and_then(|sets| sets.autoresponse_for(sender, set_mode))
    {
        return Some(text.to_owned());
    }
    let name = match mode {
        ReplyMode::Muted => SETTING_MUTED_RESPONSE,
        ReplyMode::DoNotDisturb => crate::world_api::SETTING_BUSY_RESPONSE,
        ReplyMode::AutorespondNonFriends => {
            crate::world_api::SETTING_AUTORESPOND_NON_FRIENDS_RESPONSE
        }
        ReplyMode::Autorespond => crate::world_api::SETTING_AUTORESPOND_RESPONSE,
        ReplyMode::Away => SETTING_AWAY_RESPONSE,
    };
    let text = settings?.store().get_str(name).ok()?;
    if text.is_empty() {
        None
    } else {
        Some(text.to_owned())
    }
}

/// Toggle a presence mode from the Comm ▸ Online Status menu, raising the
/// reference's "mode is on" notification on the rising edge.
///
/// The two session modes live on [`PresenceState`]; the two autorespond modes
/// are persisted settings, so toggling those writes the store (and saves it) —
/// which is also what makes them survive a relog.
pub fn toggle_presence_mode(
    action: &str,
    state: &mut PresenceState,
    settings: &mut ViewerSettings,
    notify: &mut MessageWriter<ShowNotification>,
) -> bool {
    match action {
        "presence-away" => {
            state.set_away(!state.is_away());
        }
        "presence-do-not-disturb" => {
            let on = !state.is_do_not_disturb();
            state.set_do_not_disturb(on);
            if on {
                notify.write(ShowNotification::new("DoNotDisturbModeSet"));
            }
        }
        "presence-autorespond" => {
            toggle_mode_setting(
                SETTING_AUTORESPOND_MODE,
                "AutorespondModeSet",
                settings,
                notify,
            );
        }
        "presence-autorespond-non-friends" => {
            toggle_mode_setting(
                SETTING_AUTORESPOND_NON_FRIENDS_MODE,
                "AutorespondNonFriendsModeSet",
                settings,
                notify,
            );
        }
        _ => return false,
    }
    true
}

/// Flip a persisted mode flag and, on the rising edge, raise its notification.
fn toggle_mode_setting(
    name: &str,
    template: &'static str,
    settings: &mut ViewerSettings,
    notify: &mut MessageWriter<ShowNotification>,
) {
    let on = !settings.store().get_bool(name).unwrap_or(false);
    settings.set_account(name, SettingValue::Bool(on));
    settings.save_async();
    if on {
        notify.write(ShowNotification::new(template));
    }
}

/// The agent a [`ConversationKey::Direct`] names, for a caller that only has
/// the key — used by the tests below to assert the reply is addressed to the
/// sender.
#[cfg(test)]
const fn direct_peer(key: ConversationKey) -> Option<sl_client_bevy::AgentKey> {
    match key {
        ConversationKey::Direct(agent) => Some(agent),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AWAY_ANIMATION, ContactSets, DND_ANIMATION, PresenceState, ReplyMode, ReplyModes,
        SetAutoresponseMode, direct_peer, reply_for,
    };
    use crate::intents::ConversationKey;
    use crate::social::MIN_AFK_SECS;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::AgentKey;

    /// Both presence animations resolve in the built-in registry — without them
    /// no other viewer could ever learn the state.
    #[test]
    fn presence_animations_are_builtins() {
        assert!(
            sl_anim::builtin_animation_by_name(AWAY_ANIMATION).is_some(),
            "ANIM_AGENT_AWAY is a built-in"
        );
        assert!(
            sl_anim::builtin_animation_by_name(DND_ANIMATION).is_some(),
            "ANIM_AGENT_DO_NOT_DISTURB is a built-in"
        );
    }

    /// A blocked sender short-circuits the mode chain: the blocked reply when
    /// it is enabled, silence when it is not — never the busy / away text.
    #[test]
    fn a_blocked_sender_never_reaches_the_mode_chain() {
        let modes = ReplyModes {
            do_not_disturb: true,
            send_muted: true,
            ..ReplyModes::default()
        };
        assert_eq!(reply_for(modes, false, true), Some(ReplyMode::Muted));
        let silent = ReplyModes {
            send_muted: false,
            ..modes
        };
        assert_eq!(reply_for(silent, false, true), None);
        // Unblocked, the same modes answer with the busy reply.
        assert_eq!(
            reply_for(silent, false, false),
            Some(ReplyMode::DoNotDisturb)
        );
    }

    /// The mode precedence is the reference's: Do Not Disturb, then
    /// autorespond-to-non-friends (only for a non-friend), then autorespond,
    /// then away.
    #[test]
    fn mode_precedence_matches_the_reference() {
        let all = ReplyModes {
            away: true,
            send_away: true,
            do_not_disturb: true,
            autorespond: true,
            autorespond_non_friends: true,
            send_muted: false,
        };
        assert_eq!(reply_for(all, false, false), Some(ReplyMode::DoNotDisturb));
        let no_dnd = ReplyModes {
            do_not_disturb: false,
            ..all
        };
        assert_eq!(
            reply_for(no_dnd, false, false),
            Some(ReplyMode::AutorespondNonFriends)
        );
        // A friend skips the non-friends mode and lands on plain autorespond.
        assert_eq!(reply_for(no_dnd, true, false), Some(ReplyMode::Autorespond));
        let only_away = ReplyModes {
            autorespond: false,
            autorespond_non_friends: false,
            ..no_dnd
        };
        assert_eq!(reply_for(only_away, true, false), Some(ReplyMode::Away));
        // Away alone, without the away-reply toggle, answers nothing.
        let quiet_away = ReplyModes {
            send_away: false,
            ..only_away
        };
        assert_eq!(reply_for(quiet_away, true, false), None);
    }

    /// With no mode on at all, an ordinary IM gets no reply.
    #[test]
    fn no_mode_no_reply() {
        assert_eq!(reply_for(ReplyModes::default(), true, false), None);
        assert_eq!(reply_for(ReplyModes::default(), false, false), None);
    }

    /// Input clears a settled away state but is swallowed while it is younger
    /// than the debounce — the reference's `MIN_AFK_TIME` rule, which keeps the
    /// mouse move that lands right after the auto-AFK from undoing it.
    #[test]
    fn away_clears_only_after_the_debounce() {
        let mut state = PresenceState::default();
        state.set_away(true);
        state.tick(MIN_AFK_SECS / 2.0);
        state.note_activity();
        assert!(
            state.is_away(),
            "a twitch inside the debounce keeps away on"
        );
        assert!(
            state.idle_secs().abs() < f32::EPSILON,
            "but it still resets the idle clock"
        );
        state.tick(MIN_AFK_SECS / 2.0 + 1.0);
        state.note_activity();
        assert!(!state.is_away(), "past the debounce, input clears away");
    }

    /// Setting away restarts the away clock, so the quit-after-AFK timeout
    /// measures this away spell rather than an older one.
    #[test]
    fn the_away_clock_restarts_on_each_edge() {
        let mut state = PresenceState::default();
        state.set_away(true);
        state.tick(30.0);
        // A redundant set is not an edge and must not reset the clock.
        state.set_away(true);
        assert!(
            (state.away_secs() - 30.0).abs() < f32::EPSILON,
            "a redundant set left the away clock alone"
        );
        state.set_away(false);
        assert!(
            state.away_secs().abs() < f32::EPSILON,
            "the away clock restarted"
        );
    }

    /// Only the three *mode* replies can be overridden per contact set: the away
    /// and blocked texts are statements about the user, not about the sender.
    #[test]
    fn only_the_mode_replies_have_a_per_set_layer() {
        assert_eq!(
            ReplyMode::DoNotDisturb.set_override(),
            Some(SetAutoresponseMode::Busy)
        );
        assert_eq!(
            ReplyMode::Autorespond.set_override(),
            Some(SetAutoresponseMode::Autorespond)
        );
        assert_eq!(
            ReplyMode::AutorespondNonFriends.set_override(),
            Some(SetAutoresponseMode::NonFriends)
        );
        assert_eq!(ReplyMode::Away.set_override(), None);
        assert_eq!(ReplyMode::Muted.set_override(), None);
    }

    /// A contact set's own reply is answered with in place of the global one —
    /// and with no settings store at all, which is what proves the per-set text
    /// is consulted *before* the global reply rather than after it.
    #[test]
    fn a_per_set_reply_answers_before_the_global_one()
    -> Result<(), crate::contact_sets::ContactSetRefusal> {
        let sender = AgentKey::from(sl_client_bevy::Uuid::from_u128(0x7));
        let mut sets = ContactSets::default();
        sets.create_set("Partner")?;
        sets.add_member("Partner", sender, "Alpha Resident")?;
        sets.set_autoresponse(
            "Partner",
            SetAutoresponseMode::Busy,
            true,
            "back in five minutes",
        )?;
        assert_eq!(
            super::reply_text(None, Some(&sets), sender, ReplyMode::DoNotDisturb).as_deref(),
            Some("back in five minutes")
        );
        // A mode this set does not override has no answer without a store.
        assert_eq!(
            super::reply_text(None, Some(&sets), sender, ReplyMode::Autorespond),
            None
        );
        // Nor does someone the set has never heard of.
        let stranger = AgentKey::from(sl_client_bevy::Uuid::from_u128(0x8));
        assert_eq!(
            super::reply_text(None, Some(&sets), stranger, ReplyMode::DoNotDisturb),
            None
        );
        Ok(())
    }

    /// An app running the auto-reply and the notice ingest (whose "Autoresponse
    /// sent" line opens the conversation, as the full viewer's announcement or
    /// message would), away with the away reply on, and the incoming-IM
    /// announcement `announce`.
    fn reply_app(announce: bool) -> bevy::app::App {
        use crate::settings::ViewerSettings;
        use bevy::prelude::IntoScheduleConfigs as _;
        use sl_settings::{Scope, SettingValue};
        let mut settings = ViewerSettings::declared_for_test(&[
            super::register_settings,
            crate::incoming_im::register_settings,
        ]);
        settings.set(
            Scope::Global,
            super::SETTING_SEND_AWAY_RESPONSE,
            SettingValue::Bool(true),
        );
        settings.set(
            Scope::Global,
            crate::incoming_im::SETTING_ANNOUNCE_INCOMING_IM,
            SettingValue::Bool(announce),
        );
        let mut presence = PresenceState::default();
        presence.set_away(true);
        let mut app = bevy::app::App::new();
        app.add_message::<sl_client_bevy::SlEvent>()
            .add_message::<sl_client_bevy::SlCommand>()
            .add_message::<crate::conversations::ConversationNotice>()
            .insert_resource(settings)
            .insert_resource(presence)
            .init_resource::<crate::inventory::InventoryModel>()
            .init_resource::<crate::conversations::ConversationModel>()
            .init_resource::<sl_client_bevy::SlIdentity>()
            .add_systems(
                bevy::app::Update,
                (
                    super::auto_respond_to_ims,
                    crate::conversations::ingest_conversation_notices,
                )
                    .chain(),
            );
        app
    }

    /// The auto-replies `app` sent so far.
    fn replies(app: &bevy::app::App) -> usize {
        app.world()
            .resource::<bevy::prelude::Messages<sl_client_bevy::SlCommand>>()
            .iter_current_update_messages()
            .filter(|command| matches!(command.0, sl_client_bevy::Command::AutoResponse { .. }))
            .count()
    }

    /// A typing start, then the message, from `sender`.
    fn typing_then_message(sender: AgentKey) -> [sl_client_bevy::SlSessionEvent; 2] {
        use sl_client_bevy::{ImDialog, InstantMessage, RegionCoordinates, SlSessionEvent, Uuid};
        [
            SlSessionEvent::ImTyping {
                from_agent_id: sender,
                from_agent_name: "Avatar Bee".to_owned(),
                session_id: Uuid::from_u128(0x5E55),
                typing: true,
            },
            SlSessionEvent::InstantMessageReceived(Box::new(InstantMessage {
                from_agent_id: sender,
                from_agent_name: "Avatar Bee".to_owned(),
                to_agent_id: AgentKey::from(Uuid::from_u128(1)),
                dialog: ImDialog::Message,
                from_group: false,
                region_id: Some(Uuid::from_u128(0x2E61)),
                position: RegionCoordinates::new(128.0, 128.0, 25.0),
                offline: false,
                timestamp: None,
                id: Uuid::from_u128(0x5E55),
                parent_estate_id: 0,
                message: "are you there?".to_owned(),
                binary_bucket: Vec::new(),
            })),
        ]
    }

    /// The reply goes once, at whichever event opens the conversation: the
    /// message by default (a typing start opens nothing — see
    /// `conversations`' `a_typing_start_opens_an_im_only_when_announcing`,
    /// whose opposite once left the message unanswered), the typing start with
    /// the announcement on.
    #[test]
    fn the_away_reply_goes_once_when_the_conversation_opens() {
        let sender = AgentKey::from(sl_client_bevy::Uuid::from_u128(0xBEE));
        for (announce, per_event) in [(false, [0, 1]), (true, [1, 0])] {
            let mut app = reply_app(announce);
            for (event, expected) in typing_then_message(sender).into_iter().zip(per_event) {
                app.world_mut()
                    .write_message(sl_client_bevy::SlEvent(event));
                app.update();
                assert_eq!(replies(&app), expected, "announce {announce}");
            }
        }
    }

    /// A direct conversation key names the resident the reply is addressed to.
    #[test]
    fn the_reply_targets_the_sender() {
        let sender = AgentKey::from(sl_client_bevy::Uuid::from_u128(0x42));
        assert_eq!(
            direct_peer(ConversationKey::Direct(sender)),
            Some(sender),
            "the notice lands in the sender's own conversation"
        );
        assert_eq!(direct_peer(ConversationKey::Nearby), None);
    }
}
