//! Chat bubbles: what nearby avatars said lately, drawn in their name tags
//! (`UseChatBubbles`), and the typing dots (`UseTypingBubbles`) — the
//! reference's `LLVOAvatar::addChat` / `startTyping` state and the chat half
//! of `idleUpdateNameTagText`.
//!
//! This module keeps each avatar's recent utterances ([`ChatBubbles`]) and
//! turns them into the bubble's lines (`bubble_body`); the name-tag composer
//! ([`crate::name_tag_content`]) puts the tag's own lines above them as the
//! bubble's header, and the renderer draws the [`TagLayout::ChatBubble`] the
//! composer asks for.
//!
//! # What reaches a bubble
//!
//! A line from a resident, said, whispered or shouted, that the simulator
//! calls fully audible — the reference's `chatter->isAvatar()` path, after
//! the gates the nearby-chat overlay applies too: nothing from a blocked
//! resident, nothing while the user is in Do Not Disturb (`!is_muted &&
//! !is_do_not_disturb`), nothing RLV's `@recvchat` / `@recvemote` hides (its
//! replacement where it leaves one), and a hidden resident's name in an emote
//! read as their anonym (`@shownames`). The text is `LLViewerChat::
//! formatChatMsg`'s: an emote reads `Name does something`, and the reference's
//! `whispers: ` / `shouts: ` prefixes stay.
//!
//! An utterance always ends the speaker's typing, blocked or not, as it does in
//! the reference.
//!
//! [`TagLayout::ChatBubble`]: sl_viewer_world_objects::name_tag_billboard::TagLayout::ChatBubble

use bevy::prelude::*;
use std::collections::{HashMap, VecDeque};

use sl_client_bevy::{AgentKey, ChatAudible, ChatMessage, ChatSource, ChatType, SlEvent};
use sl_viewer_world_api::ChatPalette;

use sl_viewer_world_objects::name_tag_billboard::{
    TagLine, TagLineOverflow, TagLineSize, TagLineStyle,
};

pub use sl_viewer_settings::keys::name_tag_content::{
    SETTING_USE_CHAT_BUBBLES, SETTING_USE_TYPING_BUBBLES,
};

/// The most utterances a bubble keeps (`MAX_BUBBLE_CHAT_UTTERANCES`).
pub const MAX_BUBBLE_CHAT_UTTERANCES: usize = 12;

/// The most text, in bytes, a bubble keeps across its utterances
/// (`MAX_BUBBLE_CHAT_LENGTH`, the reference's `DB_CHAT_MSG_STR_LEN`).
pub const MAX_BUBBLE_CHAT_LENGTH: usize = 1024;

/// How long each of a line's three colour stages lasts, seconds
/// (`CHAT_FADE_TIME`): new, then normal, then old, then gone.
pub const CHAT_FADE_TIME: f32 = 8.0;

/// How long after its last utterance a bubble forgets what was said, seconds
/// (`BUBBLE_CHAT_TIME`, three fade stages).
pub const BUBBLE_CHAT_TIME: f32 = CHAT_FADE_TIME * 3.0;

/// How fast the typing dots cycle, steps per second (`idleUpdateNameTagText`'s
/// `getElapsedTimeF32() * 3`).
const TYPING_DOT_RATE: f32 = 3.0;

/// The grey a line settles towards as it ages from new to normal, and the share
/// of it (`lerp(new_chat, LLColor4(0.8, 0.8, 0.8), 0.7)`).
const NORMAL_CHAT_GREY: f32 = 0.8;

/// The grey a line settles towards as it ages from normal to old
/// (`lerp(normal_chat, LLColor4(0.6, 0.6, 0.6), 0.7)`).
const OLD_CHAT_GREY: f32 = 0.6;

/// How far each ageing step moves towards its grey.
const CHAT_AGEING_SHARE: f32 = 0.7;

/// How loud an utterance was, which picks its face.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BubbleVolume {
    /// A whisper, drawn italic.
    Whisper,
    /// An ordinary say.
    Say,
    /// A shout, drawn bold.
    Shout,
}

impl BubbleVolume {
    /// The volume of a chat type a bubble shows, or `None` for one it does not.
    const fn of(chat_type: ChatType) -> Option<Self> {
        match chat_type {
            ChatType::Whisper => Some(Self::Whisper),
            ChatType::Normal => Some(Self::Say),
            ChatType::Shout => Some(Self::Shout),
            _ => None,
        }
    }

    /// The face the utterance is drawn in.
    const fn style(self) -> TagLineStyle {
        match self {
            Self::Whisper => TagLineStyle::Italic,
            Self::Say => TagLineStyle::Normal,
            Self::Shout => TagLineStyle::Bold,
        }
    }
}

/// One utterance in a bubble.
#[derive(Debug, Clone, PartialEq)]
pub struct BubbleChat {
    /// What was said, as the bubble shows it.
    pub text: String,
    /// How loud.
    pub volume: BubbleVolume,
    /// When it arrived, seconds of app time.
    pub at: f32,
}

/// One avatar's bubble state: what it said lately and whether it is typing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AvatarBubble {
    /// The utterances, oldest first.
    chats: VecDeque<BubbleChat>,
    /// When the last one arrived, seconds of app time (`mChatTimer`).
    last_chat_at: f32,
    /// Since when the avatar has been typing (`mTypingTimer`), if it is.
    typing_since: Option<f32>,
}

impl AvatarBubble {
    /// Add an utterance, dropping the oldest while the bubble holds more than
    /// [`MAX_BUBBLE_CHAT_UTTERANCES`] or more than [`MAX_BUBBLE_CHAT_LENGTH`]
    /// bytes of text (`LLVOAvatar::addChat`).
    pub fn add_chat(&mut self, chat: BubbleChat) {
        self.last_chat_at = chat.at;
        self.chats.push_back(chat);
        let mut length: usize = self.chats.iter().map(|chat| chat.text.len()).sum();
        while (length > MAX_BUBBLE_CHAT_LENGTH || self.chats.len() > MAX_BUBBLE_CHAT_UTTERANCES)
            && let Some(dropped) = self.chats.pop_front()
        {
            length = length.saturating_sub(dropped.text.len());
        }
    }

    /// The utterances still remembered at `now`: none once
    /// [`BUBBLE_CHAT_TIME`] has passed since the last one.
    pub fn chats(&self, now: f32) -> impl Iterator<Item = &BubbleChat> {
        let remembered = now - self.last_chat_at <= BUBBLE_CHAT_TIME;
        self.chats.iter().filter(move |_| remembered)
    }

    /// Whether any utterance is still remembered at `now`.
    #[must_use]
    pub fn has_chats(&self, now: f32) -> bool {
        self.chats(now).next().is_some()
    }

    /// Since when the avatar has been typing, if it is.
    #[must_use]
    pub const fn typing_since(&self) -> Option<f32> {
        self.typing_since
    }

    /// Whether nothing is left to show at `now`, so the entry can go.
    fn is_spent(&self, now: f32) -> bool {
        self.typing_since.is_none() && !self.has_chats(now)
    }
}

/// Every nearby avatar's bubble state.
#[derive(Resource, Debug, Default)]
pub struct ChatBubbles {
    /// Per avatar.
    avatars: HashMap<AgentKey, AvatarBubble>,
}

impl ChatBubbles {
    /// `agent`'s bubble state, if it said or typed anything lately.
    #[must_use]
    pub fn bubble(&self, agent: AgentKey) -> Option<&AvatarBubble> {
        self.avatars.get(&agent)
    }

    /// Record an utterance of `agent`'s, which also ends its typing.
    pub fn add_chat(&mut self, agent: AgentKey, chat: BubbleChat) {
        let bubble = self.avatars.entry(agent).or_default();
        bubble.typing_since = None;
        bubble.add_chat(chat);
    }

    /// `agent` started typing at `now` (a repeated start keeps the dots'
    /// phase).
    pub fn start_typing(&mut self, agent: AgentKey, now: f32) {
        let bubble = self.avatars.entry(agent).or_default();
        if bubble.typing_since.is_none() {
            bubble.typing_since = Some(now);
        }
    }

    /// `agent` stopped typing.
    pub fn stop_typing(&mut self, agent: AgentKey) {
        if let Some(bubble) = self.avatars.get_mut(&agent) {
            bubble.typing_since = None;
        }
    }

    /// Forget the avatars with nothing left to show at `now`.
    fn forget_spent(&mut self, now: f32) {
        self.avatars.retain(|_, bubble| !bubble.is_spent(now));
    }
}

/// How an utterance reads in a bubble (`LLViewerChat::formatChatMsg` over the
/// text `process_chat_from_simulator` built): an emote is the speaker's name
/// followed by the rest, a whisper and a shout carry the reference's
/// `whispers: ` / `shouts: ` prefixes, and a say is the text as it came.
#[must_use]
pub fn bubble_text(from_name: &str, message: &str, volume: BubbleVolume) -> String {
    if let Some(rest) = emote_rest(message) {
        return format!("{from_name}{rest}");
    }
    match volume {
        BubbleVolume::Whisper => format!("whispers: {message}"),
        BubbleVolume::Say => message.to_owned(),
        BubbleVolume::Shout => format!("shouts: {message}"),
    }
}

/// What follows `/me` in an emote (`" waves"`, `"'s hat"`), or `None` when the
/// text is no emote (`FSCommon::is_irc_me_prefix`: `/me ` or `/me'` with
/// something after it).
fn emote_rest(message: &str) -> Option<&str> {
    if message.len() > 4 && (message.starts_with("/me ") || message.starts_with("/me'")) {
        message.get(3..)
    } else {
        None
    }
}

/// The colours a bubble's lines take: the user's own chat colour on their own
/// bubble (`UserChatColor`), and on everyone else's the colour the shared chat
/// chain gives them ([`sl_viewer_world_api::resident_chat_color`]) from this
/// palette.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct BubbleColors {
    /// The own chat colour.
    pub(crate) own: Color,
    /// The palette other residents' colour is picked from.
    pub(crate) palette: ChatPalette,
}

impl Default for BubbleColors {
    fn default() -> Self {
        Self {
            // The reference's `UserChatColor` (Yellow), `AgentChatColor` and
            // `FriendsChatColor` (White), `MutedChatColor` and
            // `LindenChatColor` (LtBlue).
            own: Color::srgb(1.0, 1.0, 0.0),
            palette: ChatPalette {
                base: Color::WHITE,
                friend: Color::WHITE,
                muted: Color::srgb(0.4, 0.4, 0.4),
                linden: Color::srgb(0.0, 0.5, 1.0),
            },
        }
    }
}

impl BubbleColors {
    /// The skin's chat colours, as the user set them.
    pub(crate) fn from_settings(settings: Option<&sl_viewer_settings::ViewerSettings>) -> Self {
        use sl_viewer_ui_core::skin_colors::{
            SETTING_CHAT_FRIENDS, SETTING_CHAT_LINDEN, SETTING_CHAT_MUTED, SETTING_CHAT_OTHERS,
            SETTING_CHAT_SELF, setting_color,
        };
        let color = |name: &str| setting_color(settings, name);
        Self {
            own: color(SETTING_CHAT_SELF),
            palette: ChatPalette {
                base: color(SETTING_CHAT_OTHERS),
                friend: color(SETTING_CHAT_FRIENDS),
                muted: color(SETTING_CHAT_MUTED),
                linden: color(SETTING_CHAT_LINDEN),
            },
        }
    }
}

/// `from` moved `share` of the way to `to`, component by component in sRGB, as
/// the reference's `lerp` over `LLColor4` does.
fn lerp_color(from: Color, to: Color, share: f32) -> Color {
    // The ends exactly, rather than through an sRGB round trip.
    if share <= 0.0 {
        return from;
    }
    if share >= 1.0 {
        return to;
    }
    let (from, to) = (from.to_srgba(), to.to_srgba());
    let mix = |a: f32, b: f32| a + (b - a) * share;
    Color::srgba(
        mix(from.red, to.red),
        mix(from.green, to.green),
        mix(from.blue, to.blue),
        mix(from.alpha, to.alpha),
    )
}

/// An opaque grey of `level`.
const fn grey(level: f32) -> Color {
    Color::srgb(level, level, level)
}

/// `value` in `[from, to]` rescaled to `[0, 1]`, clamped (`clamp_rescale`).
fn clamp_rescale(value: f32, from: f32, to: f32) -> f32 {
    ((value - from) / (to - from)).clamp(0.0, 1.0)
}

/// The colour of a line `age` seconds old, or `None` once it has aged out: new
/// for a fade stage, then normal, then old, each change easing in over the
/// last tenth of its stage.
fn aged_color(new: Color, age: f32) -> Option<Color> {
    let normal = lerp_color(new, grey(NORMAL_CHAT_GREY), CHAT_AGEING_SHARE);
    let old = lerp_color(normal, grey(OLD_CHAT_GREY), CHAT_AGEING_SHARE);
    let stage = (age / CHAT_FADE_TIME).clamp(0.0, 4.0);
    if stage < 1.0 {
        Some(lerp_color(new, normal, clamp_rescale(stage, 0.9, 1.0)))
    } else if stage < 2.0 {
        Some(lerp_color(normal, old, clamp_rescale(stage, 1.9, 2.0)))
    } else if stage < 3.0 {
        Some(old)
    } else {
        None
    }
}

/// What a bubble shows of its avatar at `now`.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct BubbleInputs<'a> {
    /// The avatar's bubble state, if it said or typed anything lately.
    pub(crate) bubble: Option<&'a AvatarBubble>,
    /// Whether it is the user's own avatar.
    pub(crate) is_self: bool,
    /// The app time, seconds.
    pub(crate) now: f32,
    /// The colour the shared chat chain gives another resident's lines
    /// ([`sl_viewer_world_api::resident_chat_color`]); the palette's own
    /// colour for other residents when `None`. Unused on the own bubble.
    pub(crate) speaker_color: Option<Color>,
    /// The name cache, for the residents a line mentions.
    pub(crate) names: Option<&'a sl_viewer_world_api::AvatarState>,
}

/// `text` with every chat mention of a resident on this grid
/// (`secondlife:///app/agent/<id>/mention`) read as `@` and their complete
/// name, as `LLViewerChat::formatChatMsg` reads them for a bubble; any other
/// link stays as written. A name not resolved yet reads as the reference's
/// `(Loading...)`.
///
/// Unlike the reference, which reads the label once when the line arrives,
/// this runs as the bubble is drawn, so a name that resolves later replaces
/// the placeholder.
fn with_mentions_named<'t>(
    text: &'t str,
    names: Option<&sl_viewer_world_api::AvatarState>,
) -> std::borrow::Cow<'t, str> {
    use sl_viewer_platform::url_linkify::{LinkTarget, TextRun, linkify};
    // The cheap test first: almost no line mentions anyone.
    if !text.contains("/mention") {
        return std::borrow::Cow::Borrowed(text);
    }
    let mut named = String::with_capacity(text.len());
    for run in linkify(text) {
        match run {
            TextRun::Plain(plain) => named.push_str(&plain),
            TextRun::Link(link) => match link.target {
                LinkTarget::Agent {
                    key,
                    ref action,
                    grid: None,
                } if action.eq_ignore_ascii_case("mention") => {
                    match names
                        .and_then(|names| names.name_record(key))
                        .and_then(sl_viewer_world_api::NameRecord::complete_name)
                    {
                        Some(name) => {
                            named.push('@');
                            named.push_str(&name);
                        }
                        None => named.push_str(MENTION_NAME_WAITING),
                    }
                }
                _ => named.push_str(&link.matched),
            },
        }
    }
    std::borrow::Cow::Owned(named)
}

/// What a mention of a resident whose name has not resolved reads as (the
/// reference's `AvatarNameWaiting`).
const MENTION_NAME_WAITING: &str = "(Loading...)";

/// Which bubbles the user asked for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct BubbleToggles {
    /// [`SETTING_USE_CHAT_BUBBLES`].
    pub(crate) chat: bool,
    /// [`SETTING_USE_TYPING_BUBBLES`].
    pub(crate) typing: bool,
}

impl BubbleToggles {
    /// The two settings (both off, the reference's defaults, without a store).
    pub(crate) fn from_settings(settings: Option<&sl_viewer_settings::ViewerSettings>) -> Self {
        let get = |name: &str| {
            settings.is_some_and(|settings| settings.store().get_bool(name).unwrap_or(false))
        };
        Self {
            chat: get(SETTING_USE_CHAT_BUBBLES),
            typing: get(SETTING_USE_TYPING_BUBBLES),
        }
    }
}

/// The lines a chat bubble shows below its header at `inputs.now`, or `None`
/// when the tag is no bubble right now (`idleUpdateNameTagText`'s chat half).
///
/// A tag is a bubble while chat bubbles are on and the avatar said something
/// lately or is typing (`visible_chat`), or typing bubbles are on and it is
/// typing (`visible_typing`). Its lines are the remembered utterances, each in
/// the colour its age gives it and the face its volume does (the colour they
/// age from is the own chat colour on the own bubble, else the shared chat
/// chain's colour for the speaker, [`BubbleInputs::speaker_color`]; mentions
/// read as names), then — while it
/// types and typing bubbles are on — one to three dots cycling three times a
/// second. A full bubble gives up its oldest line to the dots.
///
/// Deliberately not the reference: with chat bubbles on, typing bubbles off and
/// nothing said lately, a typist's tag there has nothing in its text lines, and
/// `LLHUDNameTag` draws nothing at all, so the name disappears while they type.
/// Here that tag stays a plain tag.
pub(crate) fn bubble_body(
    inputs: BubbleInputs<'_>,
    toggles: BubbleToggles,
    colors: BubbleColors,
) -> Option<Vec<TagLine>> {
    let bubble = inputs.bubble?;
    let typing = bubble.typing_since();
    let visible_chat = toggles.chat && (bubble.has_chats(inputs.now) || typing.is_some());
    let visible_typing = toggles.typing && typing.is_some();
    if !visible_chat && !visible_typing {
        return None;
    }
    let new = if inputs.is_self {
        colors.own
    } else {
        inputs.speaker_color.unwrap_or(colors.palette.base)
    };
    let mut lines = Vec::new();
    if visible_chat {
        let chats: Vec<&BubbleChat> = bubble.chats(inputs.now).collect();
        // The dots take the oldest line's place in a full bubble.
        let skip = usize::from(typing.is_some() && chats.len() >= MAX_BUBBLE_CHAT_UTTERANCES);
        for chat in chats.into_iter().skip(skip) {
            if let Some(color) = aged_color(new, inputs.now - chat.at) {
                lines.push(TagLine {
                    text: with_mentions_named(&chat.text, inputs.names).into_owned(),
                    size: TagLineSize::Name,
                    color,
                    overflow: TagLineOverflow::Wrap,
                    style: chat.volume.style(),
                });
            }
        }
    }
    if visible_typing && let Some(since) = typing {
        lines.push(TagLine {
            text: ".".repeat(typing_dots(inputs.now - since)),
            size: TagLineSize::Name,
            color: new,
            overflow: TagLineOverflow::Wrap,
            style: TagLineStyle::Normal,
        });
    }
    (!lines.is_empty()).then_some(lines)
}

/// How many typing dots show `elapsed` seconds after the typing started: one,
/// two, three, around again, three steps a second, starting at three
/// (`(floor(t * 3) + 2) % 3 + 1`).
fn typing_dots(elapsed: f32) -> usize {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a non-negative, finite step count, floored"
    )]
    let step = (elapsed.max(0.0) * TYPING_DOT_RATE).floor() as u64;
    usize::try_from(step.wrapping_add(2) % 3)
        .unwrap_or(0)
        .saturating_add(1)
}

/// What decides whether a resident's line reaches their bubble, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): who we are, the mute list,
/// the user's Do Not Disturb, and the two RLV filters.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub struct BubbleGates<'w, 's> {
    /// Our own agent.
    identity: Option<Res<'w, sl_client_bevy::SlIdentity>>,
    /// The mute list.
    mutes: Option<Res<'w, sl_viewer_social::MuteModel>>,
    /// Playing animations, for the user's own Do Not Disturb.
    playback: Option<Res<'w, crate::animations::AnimationPlayback>>,
    /// The names an emote's speaker is read under.
    avatars: Option<Res<'w, sl_viewer_world_api::AvatarState>>,
    /// What `@recvchat` / `@recvemote` leave of a line.
    rlv: sl_viewer_world_api::rlv_gate::RlvGate<'w, 's>,
    /// What `@shownames` leaves of who spoke.
    display: sl_viewer_world_api::rlv_display::RlvDisplayFilter<'w, 's>,
}

impl BubbleGates<'_, '_> {
    /// Whether the user is in Do Not Disturb, during which the reference adds
    /// nothing to a bubble.
    fn do_not_disturb(&self) -> bool {
        let own = self
            .identity
            .as_ref()
            .and_then(|identity| identity.agent_id);
        match (
            own,
            self.playback.as_deref(),
            *crate::name_tag_content::DND_ANIM,
        ) {
            (Some(own), Some(playback), Some(busy)) => playback.is_playing(own, busy),
            _ => false,
        }
    }

    /// The utterance `message` puts in `speaker`'s bubble at `now`, if any.
    fn utterance(&self, speaker: AgentKey, message: &ChatMessage, now: f32) -> Option<BubbleChat> {
        let volume = BubbleVolume::of(message.chat_type)?;
        if message.message.is_empty() || !matches!(message.audible, ChatAudible::Fully) {
            return None;
        }
        if self
            .mutes
            .as_deref()
            .is_some_and(|mutes| mutes.is_muted(speaker.uuid()))
            || self.do_not_disturb()
        {
            return None;
        }
        let heard = self.rlv.heard_chat(message)?;
        let heard = match self.avatars.as_deref() {
            Some(avatars) => self.display.heard_chat(&heard, avatars),
            None => heard.into_owned(),
        };
        Some(BubbleChat {
            text: bubble_text(&heard.from_name, &heard.message, volume),
            volume,
            at: now,
        })
    }
}

/// Fold nearby chat into [`ChatBubbles`]: a resident's typing starts and
/// stops, and each line they say (`process_chat_from_simulator`'s bubble
/// path) — then forget whoever has nothing left to show.
///
/// The typing set is kept here rather than shared with the tag's `Typing`
/// status ([`crate::name_tag_content::NameTagStatuses`]) because a bubble also
/// needs when the typing began, for the dots, and ends it on the next line.
pub fn ingest_chat_bubbles(
    time: Res<Time>,
    mut events: MessageReader<SlEvent>,
    mut bubbles: ResMut<ChatBubbles>,
    gates: BubbleGates,
) {
    let now = time.elapsed_secs();
    for event in events.read() {
        match &event.0 {
            sl_client_bevy::SlSessionEvent::ChatTyping {
                source_id,
                typing,
                audible,
                ..
            } => {
                let agent = AgentKey::from(*source_id);
                // As for the tag's Typing status, only a fully audible start
                // shows; a stop always clears.
                if !*typing {
                    bubbles.stop_typing(agent);
                } else if matches!(audible, ChatAudible::Fully) {
                    bubbles.start_typing(agent, now);
                }
            }
            sl_client_bevy::SlSessionEvent::ChatReceived(message) => {
                let ChatSource::Agent(speaker) = message.source else {
                    continue;
                };
                // A real utterance ends the typing, whether it is shown or not.
                bubbles.stop_typing(speaker);
                if let Some(chat) = gates.utterance(speaker, message, now) {
                    bubbles.add_chat(speaker, chat);
                }
            }
            _ => {}
        }
    }
    // Only write when something is spent, so the resource's change tick keeps
    // meaning something.
    if bubbles.avatars.values().any(|bubble| bubble.is_spent(now)) {
        bubbles.forget_spent(now);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AvatarBubble, BUBBLE_CHAT_TIME, BubbleChat, BubbleColors, BubbleInputs, BubbleToggles,
        BubbleVolume, CHAT_FADE_TIME, ChatBubbles, MAX_BUBBLE_CHAT_LENGTH,
        MAX_BUBBLE_CHAT_UTTERANCES, aged_color, bubble_body, bubble_text, typing_dots,
        with_mentions_named,
    };
    use bevy::prelude::*;
    use pretty_assertions::{assert_eq, assert_ne};
    use sl_client_bevy::{AgentKey, Uuid};
    use sl_viewer_world_objects::name_tag_billboard::TagLineStyle;

    /// An utterance said at `at`.
    fn said(text: &str, volume: BubbleVolume, at: f32) -> BubbleChat {
        BubbleChat {
            text: text.to_owned(),
            volume,
            at,
        }
    }

    /// The texts of a bubble's lines.
    fn texts(lines: &[sl_viewer_world_objects::name_tag_billboard::TagLine]) -> Vec<&str> {
        lines.iter().map(|line| line.text.as_str()).collect()
    }

    /// Both bubble kinds on.
    const BOTH: BubbleToggles = BubbleToggles {
        chat: true,
        typing: true,
    };

    /// An emote reads as the speaker's name and the rest, a whisper and a
    /// shout carry the reference's prefixes, and a say is the text itself.
    #[test]
    fn utterances_read_as_the_reference_formats_them() {
        assert_eq!(
            bubble_text("Ann", "/me waves", BubbleVolume::Say),
            "Ann waves"
        );
        assert_eq!(
            bubble_text("Ann", "/me's hat", BubbleVolume::Whisper),
            "Ann's hat"
        );
        assert_eq!(bubble_text("Ann", "/me ", BubbleVolume::Say), "/me ");
        assert_eq!(
            bubble_text("Ann", "psst", BubbleVolume::Whisper),
            "whispers: psst"
        );
        assert_eq!(
            bubble_text("Ann", "HEY", BubbleVolume::Shout),
            "shouts: HEY"
        );
        assert_eq!(bubble_text("Ann", "hello", BubbleVolume::Say), "hello");
    }

    /// A bubble keeps its last twelve utterances and no more than its length
    /// limit of text, dropping from the oldest.
    #[test]
    fn a_bubble_drops_its_oldest_lines_past_its_limits() {
        let mut bubble = AvatarBubble::default();
        for index in 0..15 {
            bubble.add_chat(said(&format!("line {index}"), BubbleVolume::Say, 0.0));
        }
        let kept: Vec<String> = bubble.chats(0.0).map(|chat| chat.text.clone()).collect();
        assert_eq!(kept.len(), MAX_BUBBLE_CHAT_UTTERANCES);
        assert_eq!(kept.first().map(String::as_str), Some("line 3"));

        let mut long = AvatarBubble::default();
        long.add_chat(said(&"a".repeat(600), BubbleVolume::Say, 0.0));
        long.add_chat(said(&"b".repeat(600), BubbleVolume::Say, 0.0));
        let kept: Vec<usize> = long.chats(0.0).map(|chat| chat.text.len()).collect();
        assert_eq!(
            kept,
            vec![600],
            "1200 bytes is over {MAX_BUBBLE_CHAT_LENGTH}"
        );
    }

    /// A line is new for a fade stage, normal for the next, old for the third
    /// and gone after it, and the whole bubble forgets what was said once the
    /// last line is that old.
    #[test]
    fn lines_age_through_three_stages_and_then_go() {
        let new = Color::WHITE;
        assert_eq!(aged_color(new, 0.0), Some(new));
        let normal = aged_color(new, CHAT_FADE_TIME * 1.5);
        let old = aged_color(new, CHAT_FADE_TIME * 2.5);
        assert!(normal.is_some() && old.is_some() && normal != old);
        assert_ne!(normal, Some(new));
        assert_eq!(aged_color(new, CHAT_FADE_TIME * 3.0), None);

        let mut bubble = AvatarBubble::default();
        bubble.add_chat(said("hi", BubbleVolume::Say, 10.0));
        assert!(bubble.has_chats(10.0 + BUBBLE_CHAT_TIME));
        assert!(!bubble.has_chats(10.0 + BUBBLE_CHAT_TIME + 0.1));
    }

    /// Each line takes its volume's face, the colour of whose bubble it is, and
    /// the typing dots follow the lines.
    #[test]
    fn a_bubble_shows_its_lines_then_the_typing_dots() {
        let mut bubbles = ChatBubbles::default();
        let agent = AgentKey::from(Uuid::from_u128(1));
        bubbles.add_chat(agent, said("whispers: psst", BubbleVolume::Whisper, 0.0));
        bubbles.add_chat(agent, said("shouts: HEY", BubbleVolume::Shout, 1.0));
        bubbles.start_typing(agent, 2.0);
        let colors = BubbleColors::default();
        let inputs = BubbleInputs {
            bubble: bubbles.bubble(agent),
            is_self: false,
            now: 2.0,
            ..BubbleInputs::default()
        };
        let lines = bubble_body(inputs, BOTH, colors).unwrap_or_default();
        assert_eq!(texts(&lines), vec!["whispers: psst", "shouts: HEY", "..."]);
        let styles: Vec<TagLineStyle> = lines.iter().map(|line| line.style).collect();
        assert_eq!(
            styles,
            vec![
                TagLineStyle::Italic,
                TagLineStyle::Bold,
                TagLineStyle::Normal
            ]
        );
        assert_eq!(
            lines.last().map(|line| line.color),
            Some(colors.palette.base)
        );

        // The user's own bubble is in the own chat colour.
        let own = BubbleInputs {
            is_self: true,
            ..inputs
        };
        let lines = bubble_body(own, BOTH, colors).unwrap_or_default();
        assert_eq!(lines.first().map(|line| line.color), Some(colors.own));

        // Saying something ends the typing.
        bubbles.add_chat(agent, said("done", BubbleVolume::Say, 3.0));
        let inputs = BubbleInputs {
            bubble: bubbles.bubble(agent),
            is_self: false,
            now: 3.0,
            ..BubbleInputs::default()
        };
        let lines = bubble_body(inputs, BOTH, colors).unwrap_or_default();
        assert_eq!(texts(&lines).last().copied(), Some("done"));
    }

    /// Which settings make a bubble: chat bubbles show what was said and the
    /// dots only with typing bubbles on too; typing bubbles alone show only
    /// the dots; and a typist with chat bubbles on alone stays a plain tag.
    #[test]
    fn the_two_settings_decide_what_a_bubble_shows() {
        let mut bubbles = ChatBubbles::default();
        let agent = AgentKey::from(Uuid::from_u128(1));
        bubbles.add_chat(agent, said("hello", BubbleVolume::Say, 0.0));
        bubbles.start_typing(agent, 0.0);
        let inputs = BubbleInputs {
            bubble: bubbles.bubble(agent),
            is_self: false,
            now: 0.0,
            ..BubbleInputs::default()
        };
        let colors = BubbleColors::default();
        let body = |toggles| {
            bubble_body(inputs, toggles, colors)
                .map(|lines| lines.into_iter().map(|line| line.text).collect::<Vec<_>>())
        };
        let chat_only = BubbleToggles {
            chat: true,
            typing: false,
        };
        let typing_only = BubbleToggles {
            chat: false,
            typing: true,
        };
        assert_eq!(body(chat_only), Some(vec!["hello".to_owned()]));
        assert_eq!(body(typing_only), Some(vec!["...".to_owned()]));
        assert_eq!(body(BubbleToggles::default()), None);

        let mut typist = ChatBubbles::default();
        typist.start_typing(agent, 0.0);
        let inputs = BubbleInputs {
            bubble: typist.bubble(agent),
            ..inputs
        };
        assert_eq!(bubble_body(inputs, chat_only, colors), None);
    }

    /// A full bubble gives its oldest line up to the typing dots.
    #[test]
    fn the_dots_take_the_oldest_line_of_a_full_bubble() {
        let mut bubbles = ChatBubbles::default();
        let agent = AgentKey::from(Uuid::from_u128(1));
        for index in 0..MAX_BUBBLE_CHAT_UTTERANCES {
            bubbles.add_chat(
                agent,
                said(&format!("line {index}"), BubbleVolume::Say, 0.0),
            );
        }
        bubbles.start_typing(agent, 0.0);
        let inputs = BubbleInputs {
            bubble: bubbles.bubble(agent),
            is_self: false,
            now: 0.0,
            ..BubbleInputs::default()
        };
        let lines = bubble_body(inputs, BOTH, BubbleColors::default()).unwrap_or_default();
        assert_eq!(lines.len(), MAX_BUBBLE_CHAT_UTTERANCES);
        assert_eq!(lines.first().map(|line| line.text.as_str()), Some("line 1"));
    }

    /// The speaker's colour from the chat chain, when given, is what their
    /// lines and dots start from; the own bubble keeps the own chat colour.
    #[test]
    fn the_speakers_chat_colour_is_where_the_lines_start() {
        let mut bubbles = ChatBubbles::default();
        let agent = AgentKey::from(Uuid::from_u128(1));
        bubbles.add_chat(agent, said("hi", BubbleVolume::Say, 0.0));
        bubbles.start_typing(agent, 0.0);
        let set_color = Color::srgb(0.2, 0.6, 1.0);
        let colors = BubbleColors::default();
        let inputs = BubbleInputs {
            bubble: bubbles.bubble(agent),
            speaker_color: Some(set_color),
            ..BubbleInputs::default()
        };
        let lines = bubble_body(inputs, BOTH, colors).unwrap_or_default();
        let shown: Vec<Color> = lines.iter().map(|line| line.color).collect();
        assert_eq!(shown, vec![set_color, set_color]);
        let own = BubbleInputs {
            is_self: true,
            ..inputs
        };
        let lines = bubble_body(own, BOTH, colors).unwrap_or_default();
        assert_eq!(lines.first().map(|line| line.color), Some(colors.own));
    }

    /// A chat mention reads as `@` and the mentioned resident's name, or the
    /// reference's placeholder until the name is known; other links stay as
    /// they were written.
    #[test]
    fn mentions_read_as_names() {
        let known = Uuid::from_u128(7);
        let unknown = Uuid::from_u128(8);
        let mut names = sl_viewer_world_api::AvatarState::default();
        names.note_legacy_name(AgentKey::from(known), "Ann Resident");
        let text = format!(
            "hi secondlife:///app/agent/{known}/mention and \
             secondlife:///app/agent/{unknown}/mention, see \
             secondlife:///app/agent/{known}/about"
        );
        assert_eq!(
            with_mentions_named(&text, Some(&names)),
            format!(
                "hi @Ann Resident and (Loading...), see \
                 secondlife:///app/agent/{known}/about"
            )
        );
        assert_eq!(with_mentions_named("plain", Some(&names)), "plain");
    }

    /// The dots run three, one, two, three, … three steps a second.
    #[test]
    fn the_typing_dots_cycle_three_times_a_second() {
        let counts: Vec<usize> = [0.0, 0.34, 0.67, 1.0, 1.34]
            .into_iter()
            .map(typing_dots)
            .collect();
        assert_eq!(counts, vec![3, 1, 2, 3, 1]);
    }

    /// An avatar that has neither typed nor said anything for a while is
    /// forgotten.
    #[test]
    fn spent_bubbles_are_forgotten() {
        let mut bubbles = ChatBubbles::default();
        let agent = AgentKey::from(Uuid::from_u128(1));
        bubbles.add_chat(agent, said("hi", BubbleVolume::Say, 0.0));
        bubbles.forget_spent(BUBBLE_CHAT_TIME);
        assert!(bubbles.bubble(agent).is_some());
        bubbles.forget_spent(BUBBLE_CHAT_TIME + 1.0);
        assert!(bubbles.bubble(agent).is_none());
    }
}
