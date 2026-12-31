//! Composed avatar name-tag **content** — the lines a tag shows and their
//! colours (the reference viewer's `LLVOAvatar::idleUpdateNameTagText`).
//!
//! This module owns the *what* of a tag; the *how* (world-space billboard
//! rendering) lives in [`sl_viewer_world_objects::name_tag_billboard`]. The renderer consumes a
//! [`TagContent`] component on each tag entity and rebuilds text layout and
//! mesh only when the composed value actually changes, so composition here is
//! deliberately change-driven: assemble, compare, and only then assign.
//!
//! # The render-cost lines
//!
//! The tag is also where an avatar's render cost (ARC) surfaces
//! (`viewer-name-tags-complexity-distance`), measured by
//! [`crate::avatar_complexity`]. Two lines, both the reference's:
//!
//! - **`Complexity: N`**, coloured on a green→amber→red ramp of the cost
//!   against the complexity budget — green at nothing, amber at exactly the
//!   budget, saturating red at twice it. With no budget set there is nothing to
//!   judge against, so the number is reported in neutral grey instead; the same
//!   goes for your own tag, where a red rating would be telling you off for a
//!   limit that does not apply to you. Where the region states the avatar's
//!   complexity from every viewer's reports (Second Life's `AvatarRenderInfo`,
//!   [`crate::avatar_render_info`]), the line ends with `(reported M)`.
//! - **`Texture Area: N m²`**, in red, only when an avatar's attachments cover
//!   more than the area limit. It appears alongside the cost rather than
//!   instead of it: the reference notes that untangling *which* limit fired
//!   would cost more than it explains, and shows the cost either way.
//!
//! Three settings gate them, with the reference's defaults, and they compose to
//! a quiet default: the cost appears only on avatars the limiter is actually
//! doing something about ([`SETTING_SHOW_COMPLEXITY`],
//! [`SETTING_SHOW_COMPLEXITY_WHEN_LIMITED_ONLY`]), and your own cost — which
//! the radar cannot show, since it lists *other* avatars — only once you ask
//! for it ([`SETTING_SHOW_OWN_COMPLEXITY`]).

use bevy::prelude::*;
use std::collections::HashSet;

use sl_client_bevy::{AgentKey, ChatAudible, SlEvent, SlSessionEvent};

use sl_viewer_world_objects::name_tag_billboard::{
    NameTag, TagContent, TagLayout, TagLine, TagLineOverflow, TagLineSize, TagLineStyle,
};

use crate::name_tag_client_tags::ClientTag;
use crate::name_tag_rez::RezStatus;
pub use crate::name_tag_rez::SETTING_SHOW_REZ_STATE;

// Every tag-line toggle but the autorespond one is bound by the preferences
// general tab, so the keys live in `sl-viewer-settings`; the defaults and the
// lines themselves stay here. Two of those defaults deviate from the reference
// deliberately: `SETTING_SHOW_DISTANCE` (Firestorm `FSTagShowDistance`) and
// `SETTING_SHOW_TYPING` (`FSShowTypingStateInNameTag`) ship **on** here, where
// Firestorm ships them off — the user asked for both. The distance is measured
// from the **own avatar** (like the reference); only the fade / cut-off is
// camera-based. `SETTING_SHOW_COMPLEXITY` is the master switch over the other
// two ARC toggles, and shows nothing on its own:
// `SETTING_SHOW_COMPLEXITY_WHEN_LIMITED_ONLY` is also on by default, so out of
// the box the number appears only on an avatar the complexity limit is actually
// doing something about.
pub use sl_viewer_settings::keys::name_tag_content::{
    SETTING_COLOR_BY_DISTANCE, SETTING_CONTACT_SET_CHAT_COLOR, SETTING_CONTACT_SET_COLOR,
    SETTING_HIDE_OWN_GROUP_TITLE, SETTING_SHOW_COMPLEXITY,
    SETTING_SHOW_COMPLEXITY_WHEN_LIMITED_ONLY, SETTING_SHOW_DISPLAY_NAMES, SETTING_SHOW_DISTANCE,
    SETTING_SHOW_FRIEND_COLOR, SETTING_SHOW_GROUP_TITLES, SETTING_SHOW_OWN_COMPLEXITY,
    SETTING_SHOW_TYPING, SETTING_SHOW_USERNAMES,
};

/// Show the `Auto-Response` status on the **own** tag while an autorespond
/// mode is on (Firestorm `FSShowAutorespondInNametag`, default off — the state
/// is yours alone, and the reference leaves it hidden until asked for).
pub(crate) const SETTING_SHOW_AUTORESPONSE: &str = "ShowAutorespondInNameTag";

// ---------------------------------------------------------------------------
// Colours (values from the reference's colors.xml).
// ---------------------------------------------------------------------------

/// Base tag colour: display names off (`NameTagLegacy`) and a *default*
/// display name (`NameTagMatch`) — both White in the reference, one
/// [`TagColors::default`] slot here.
const NAME_TAG_LEGACY: Color = Color::WHITE;

/// Base tag colour for a *custom* display name (`NameTagMismatch`, LtGray).
const NAME_TAG_MISMATCH: Color = Color::srgb(0.9, 0.9, 0.9);

/// The own tag's colour (`NameTagSelf` via the reference's contact-set
/// colouring — ships as plain White, so self reads as the default; the
/// precedence slot exists so a themed override stays a one-line change).
const NAME_TAG_SELF: Color = Color::WHITE;

/// A friend's tag colour (`NameTagFriend`), gated on
/// [`SETTING_SHOW_FRIEND_COLOR`].
const NAME_TAG_FRIEND: Color = Color::srgb(0.75, 0.92, 0.49);

/// A muted avatar's tag colour (`NameTagMuted`).
const NAME_TAG_MUTED: Color = Color::srgb(0.4, 0.4, 0.4);

/// A Linden (grid staff) tag colour (`NameTagLinden`, LtBlue).
const NAME_TAG_LINDEN: Color = Color::srgb(0.0, 0.5, 1.0);

/// Distance-line colour inside whisper range (`NameTagWhisperDistanceColor`).
const DISTANCE_WHISPER_COLOR: Color = Color::srgb(0.0, 1.0, 0.0);

/// Distance-line colour inside normal chat range
/// (`NameTagChatDistanceColor`).
const DISTANCE_CHAT_COLOR: Color = Color::srgb(0.0, 1.0, 0.0);

/// Distance-line colour inside shout range (`NameTagShoutDistanceColor`).
const DISTANCE_SHOUT_COLOR: Color = Color::srgb(1.0, 1.0, 0.0);

/// Distance-line colour beyond shout range
/// (`NameTagBeyondShoutDistanceColor`, BrightRed).
const DISTANCE_BEYOND_COLOR: Color = Color::srgb(1.0, 0.0, 0.0);

/// Whisper radius, metres.
const WHISPER_RANGE_METRES: f32 = 10.0;

/// Normal chat radius, metres.
const CHAT_RANGE_METRES: f32 = 20.0;

/// Shout radius, metres.
const SHOUT_RANGE_METRES: f32 = 100.0;

/// The render-cost line's colour when no budget is set, and on your own tag —
/// nothing is being judged, so the number is reported rather than rated. The
/// reference's `grey1`, hardcoded there as here (unlike the distance bands,
/// these two are not `colors.xml` entries, so they are not skin tokens).
const COMPLEXITY_UNRATED_COLOR: Color = Color::srgb(0.8, 0.8, 0.8);

/// The attachment-surface-area line's colour (the reference's plain red): it
/// only ever appears when the area is over the limit, so it is always a
/// complaint.
const TEXTURE_AREA_COLOR: Color = Color::srgb(1.0, 0.0, 0.0);

/// The reference desaturates the username line to 83% of the name colour
/// (`llvoavatar.cpp`).
const USERNAME_DESATURATE: f32 = 0.83;

/// Which nearby avatars are currently typing, from the `ChatTyping` start/stop
/// chat messages — deliberately the **state signal**, not the optional TYPE
/// animation (many viewers disable sending the animation, but the start/stop
/// messages are what drives it in the first place). Decoupled from the
/// conversations model, whose per-session typing map has open-window
/// semantics that don't fit a world tag.
#[derive(Resource, Debug, Default)]
pub struct NameTagStatuses {
    /// Agents whose last typing signal was "start".
    chat_typing: HashSet<AgentKey>,
}

impl NameTagStatuses {
    /// Whether `agent` is currently typing in nearby chat.
    #[must_use]
    pub fn is_typing(&self, agent: AgentKey) -> bool {
        self.chat_typing.contains(&agent)
    }
}

/// Fold `ChatTyping` start/stop signals into [`NameTagStatuses`] (writing the
/// resource only when membership actually changes, so its change tick stays
/// meaningful).
pub fn ingest_tag_statuses(
    mut events: MessageReader<SlEvent>,
    mut statuses: ResMut<NameTagStatuses>,
) {
    for event in events.read() {
        if let SlSessionEvent::ChatTyping {
            source_id,
            typing,
            audible,
            ..
        } = &event.0
        {
            // Second Life sends a typist's notices out to a shout's reach,
            // marked barely audible past a say's; like the reference, only a
            // fully audible start shows. A stop always clears.
            if *typing && !matches!(audible, ChatAudible::Fully) {
                continue;
            }
            let agent = AgentKey::from(*source_id);
            // The membership pre-check is load-bearing: `contains` goes
            // through the shared `Deref`, so a no-op signal never flags the
            // `ResMut` as changed (insert/remove would, regardless of effect).
            let is_member = statuses.chat_typing.contains(&agent);
            if *typing && !is_member {
                statuses.chat_typing.insert(agent);
            } else if !*typing && is_member {
                statuses.chat_typing.remove(&agent);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Composition.
// ---------------------------------------------------------------------------

/// Everything the composer knows about one avatar when assembling its tag.
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is an independent avatar state feeding one line or colour of \
              the tag; folding them into enums would just obscure the mapping"
)]
#[derive(Debug, Default, Clone)]
pub(crate) struct TagInputs<'a> {
    /// Whether this is the logged-in avatar's own tag.
    pub(crate) is_self: bool,
    /// The avatar's resolved names, if any source answered yet.
    pub(crate) record: Option<&'a sl_viewer_world_api::NameRecord>,
    /// The id-fragment fallback shown until a name resolves.
    pub(crate) provisional: String,
    /// The avatar's group title, if any.
    pub(crate) title: Option<&'a str>,
    /// Whether the avatar is on the friends list.
    pub(crate) is_friend: bool,
    /// Whether the avatar is muted.
    pub(crate) is_muted: bool,
    /// Whether the avatar is typing in nearby chat.
    pub(crate) is_typing: bool,
    /// Whether the avatar's signalled animation set carries the AWAY entry.
    pub(crate) is_away: bool,
    /// Whether the avatar's signalled animation set carries the DO NOT DISTURB
    /// entry, shown as the reference's `Unavailable` status.
    pub(crate) is_do_not_disturb: bool,
    /// Whether *our own* tag should carry the `Auto-Response` status — one of
    /// the two autorespond modes is on ([`sl_viewer_people::presence`]). Purely local:
    /// autorespond has no wire representation, so it can only ever be true on
    /// the own tag.
    pub(crate) is_autoresponse: bool,
    /// Whether the avatar is editing its appearance (the CUSTOMIZE signalled
    /// animation), shown as the reference's `(Editing Appearance)` status.
    pub(crate) is_editing_appearance: bool,
    /// Own-avatar→avatar distance, metres; `None` suppresses the distance
    /// line (the own tag, or the own avatar not being placed yet).
    pub(crate) distance_m: Option<f32>,
    /// The avatar's measured render cost (ARC), or `None` while it has not been
    /// scored — which suppresses the complexity line entirely rather than
    /// showing a zero that means "not known yet".
    pub(crate) complexity: Option<u32>,
    /// The avatar's complexity as the region states it from every viewer's
    /// reports ([`crate::avatar_render_info::ReportedComplexity`]), shown
    /// beside our own measurement; `None` where no statement named it (and on
    /// every grid without `AvatarRenderInfo`).
    pub(crate) reported_complexity: Option<u32>,
    /// The avatar's total attachment surface area, in square metres, feeding
    /// the texture-area line.
    pub(crate) attachment_area_m2: f32,
    /// Whether the viewer is currently limiting this avatar (drawing them as a
    /// jellydoll) — what the "only when limited" mode keys off.
    pub(crate) is_limited: bool,
    /// How far the avatar has rezzed: a cloud's `Loading...` status, and the
    /// rez-state debug line.
    pub(crate) rez_status: Option<RezStatus>,
    /// The avatar's client tag, resolved under the client-tag settings.
    pub(crate) client_tag: Option<ClientTag>,
    /// The contact-set colour the people layer gives this tag, if the user
    /// colours tags by contact set and the avatar is in a set.
    pub(crate) contact_set_color: Option<Color>,
    /// The colour the avatar is marked with on the minimap, which wins over
    /// every other tag colour.
    pub(crate) mark_color: Option<Color>,
    /// What the information-hiding restrictions leave of the tag.
    pub(crate) rlv: RlvTag,
    /// What the avatar said and typed lately, for its chat bubble.
    pub(crate) bubble: Option<&'a crate::chat_bubbles::AvatarBubble>,
    /// The app time, seconds, the bubble's lines are aged against.
    pub(crate) now: f32,
    /// The colour another resident's chat-bubble lines start from, from the
    /// shared chat chain (`None` on the own tag, and where the palette's own
    /// colour for other residents applies).
    pub(crate) speaker_chat_color: Option<Color>,
    /// The name cache, for the residents a bubble's lines mention.
    pub(crate) names: Option<&'a sl_viewer_world_api::AvatarState>,
}

/// What RLV's information hiding leaves of one avatar's name tag
/// (`LLVOAvatar::idleUpdateNameTagText` under RLVa).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum RlvTag {
    /// Nothing hidden.
    #[default]
    Whole,
    /// `@shownames` hides who this is: the name line reads as this anonym,
    /// and the group title, the username line, the client tag and the friend
    /// colour — every line that would tell who it is — are left out.
    Anonymous(&'static str),
    /// `@shownametags` hides the whole tag.
    Hidden,
}

/// The name-tag content toggles, resolved from the settings store once per
/// composer run.
#[expect(
    clippy::struct_excessive_bools,
    reason = "a direct mirror of the independent boolean settings the tag honours"
)]
#[derive(Debug, Clone, Copy)]
pub(crate) struct TagToggles {
    /// [`SETTING_SHOW_DISPLAY_NAMES`].
    pub(crate) show_display_names: bool,
    /// [`SETTING_SHOW_USERNAMES`].
    pub(crate) show_usernames: bool,
    /// [`SETTING_SHOW_GROUP_TITLES`].
    pub(crate) show_group_titles: bool,
    /// [`SETTING_SHOW_FRIEND_COLOR`].
    pub(crate) show_friend_color: bool,
    /// [`SETTING_SHOW_DISTANCE`].
    pub(crate) show_distance: bool,
    /// [`SETTING_SHOW_TYPING`].
    pub(crate) show_typing: bool,
    /// [`SETTING_SHOW_AUTORESPONSE`].
    pub(crate) show_autoresponse: bool,
    /// [`SETTING_COLOR_BY_DISTANCE`].
    pub(crate) color_by_distance: bool,
    /// [`SETTING_SHOW_COMPLEXITY`].
    pub(crate) show_complexity: bool,
    /// [`SETTING_SHOW_OWN_COMPLEXITY`].
    pub(crate) show_own_complexity: bool,
    /// [`SETTING_SHOW_COMPLEXITY_WHEN_LIMITED_ONLY`].
    pub(crate) complexity_when_limited_only: bool,
    /// The complexity budget the render-cost line is rated against
    /// (`crate::avatar_complexity`'s `RenderAvatarMaxComplexity`); `0` = no
    /// budget, so the number is reported unrated.
    pub(crate) complexity_limit: u32,
    /// The attachment-area limit, in square metres, past which the texture-area
    /// line appears; `0` = no limit, so it never does.
    pub(crate) area_limit_m2: f32,
    /// [`SETTING_SHOW_REZ_STATE`].
    pub(crate) show_rez_state: bool,
    /// [`SETTING_HIDE_OWN_GROUP_TITLE`].
    pub(crate) hide_own_group_title: bool,
    /// Which chat bubbles the user asked for.
    pub(crate) bubbles: crate::chat_bubbles::BubbleToggles,
}

impl Default for TagToggles {
    fn default() -> Self {
        Self {
            show_display_names: true,
            show_usernames: true,
            show_group_titles: true,
            show_friend_color: true,
            show_distance: true,
            show_typing: true,
            show_autoresponse: false,
            color_by_distance: false,
            show_complexity: true,
            show_own_complexity: false,
            complexity_when_limited_only: true,
            complexity_limit: 0,
            area_limit_m2: 0.0,
            show_rez_state: false,
            hide_own_group_title: false,
            bubbles: crate::chat_bubbles::BubbleToggles::default(),
        }
    }
}

impl TagToggles {
    /// Resolve the toggles from the settings store (all default-on except the
    /// distance tint, matching the registered defaults).
    fn from_settings(settings: Option<&sl_viewer_settings::ViewerSettings>) -> Self {
        let Some(settings) = settings else {
            return Self::default();
        };
        let store = settings.store();
        let get = |name: &str, default: bool| store.get_bool(name).unwrap_or(default);
        Self {
            show_display_names: get(SETTING_SHOW_DISPLAY_NAMES, true),
            show_usernames: get(SETTING_SHOW_USERNAMES, true),
            show_group_titles: get(SETTING_SHOW_GROUP_TITLES, true),
            show_friend_color: get(SETTING_SHOW_FRIEND_COLOR, true),
            show_distance: get(SETTING_SHOW_DISTANCE, true),
            show_typing: get(SETTING_SHOW_TYPING, true),
            show_autoresponse: get(SETTING_SHOW_AUTORESPONSE, false),
            color_by_distance: get(SETTING_COLOR_BY_DISTANCE, false),
            show_complexity: get(SETTING_SHOW_COMPLEXITY, true),
            show_own_complexity: get(SETTING_SHOW_OWN_COMPLEXITY, false),
            complexity_when_limited_only: get(SETTING_SHOW_COMPLEXITY_WHEN_LIMITED_ONLY, true),
            // The limits themselves belong to the complexity limiter; the tag
            // only rates its number against them.
            complexity_limit: store
                .get_u32(crate::avatar_complexity::SETTING_MAX_COMPLEXITY)
                .unwrap_or(0),
            area_limit_m2: store
                .get_f32(crate::avatar_complexity::SETTING_SURFACE_AREA_LIMIT)
                .unwrap_or(0.0),
            show_rez_state: get(SETTING_SHOW_REZ_STATE, false),
            hide_own_group_title: get(SETTING_HIDE_OWN_GROUP_TITLE, false),
            bubbles: crate::chat_bubbles::BubbleToggles::from_settings(Some(settings)),
        }
    }
}

/// The name-tag colour palette, resolved once per composer run from the
/// settings store — the active skin's tokens under any per-account overrides
/// (the [`sl_viewer_ui_core::skin_colors`] bridge, edited on the preferences colors &
/// skins tab). [`Default`] is the built-in palette (the reference
/// `colors.xml` values), used by tests and settings-less apps.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TagColors {
    /// The base tag colour: legacy names and matching display names
    /// (`NameTagLegacy` / `NameTagMatch`).
    pub(crate) default: Color,
    /// The own tag's colour (`NameTagSelf`).
    pub(crate) self_: Color,
    /// A friend's tag colour (`NameTagFriend`), gated on
    /// [`TagToggles::show_friend_color`].
    pub(crate) friend: Color,
    /// A muted avatar's tag colour (`NameTagMuted`).
    pub(crate) muted: Color,
    /// A Linden (grid staff) tag colour (`NameTagLinden`).
    pub(crate) linden: Color,
    /// A custom display name's tag colour (`NameTagMismatch`).
    pub(crate) mismatch: Color,
    /// Distance-band colour inside whisper range.
    pub(crate) distance_whisper: Color,
    /// Distance-band colour inside normal chat range.
    pub(crate) distance_chat: Color,
    /// Distance-band colour inside shout range.
    pub(crate) distance_shout: Color,
    /// Distance-band colour beyond shout range.
    pub(crate) distance_beyond: Color,
    /// The chat bubbles' line colours.
    pub(crate) bubbles: crate::chat_bubbles::BubbleColors,
}

impl Default for TagColors {
    fn default() -> Self {
        Self {
            default: NAME_TAG_LEGACY,
            self_: NAME_TAG_SELF,
            friend: NAME_TAG_FRIEND,
            muted: NAME_TAG_MUTED,
            linden: NAME_TAG_LINDEN,
            mismatch: NAME_TAG_MISMATCH,
            distance_whisper: DISTANCE_WHISPER_COLOR,
            distance_chat: DISTANCE_CHAT_COLOR,
            distance_shout: DISTANCE_SHOUT_COLOR,
            distance_beyond: DISTANCE_BEYOND_COLOR,
            bubbles: crate::chat_bubbles::BubbleColors::default(),
        }
    }
}

impl TagColors {
    /// Resolve the palette from the settings store; without one the built-in
    /// [`Default`] palette stands.
    fn from_settings(settings: Option<&sl_viewer_settings::ViewerSettings>) -> Self {
        let color = |name: &str| sl_viewer_ui_core::skin_colors::setting_color(settings, name);
        Self {
            default: color(sl_viewer_ui_core::skin_colors::SETTING_NAME_TAG_DEFAULT),
            self_: color(sl_viewer_ui_core::skin_colors::SETTING_NAME_TAG_SELF),
            friend: color(sl_viewer_ui_core::skin_colors::SETTING_NAME_TAG_FRIEND),
            muted: color(sl_viewer_ui_core::skin_colors::SETTING_NAME_TAG_MUTED),
            linden: color(sl_viewer_ui_core::skin_colors::SETTING_NAME_TAG_LINDEN),
            mismatch: color(sl_viewer_ui_core::skin_colors::SETTING_NAME_TAG_MISMATCH),
            distance_whisper: color(
                sl_viewer_ui_core::skin_colors::SETTING_NAME_TAG_DISTANCE_WHISPER,
            ),
            distance_chat: color(sl_viewer_ui_core::skin_colors::SETTING_NAME_TAG_DISTANCE_CHAT),
            distance_shout: color(sl_viewer_ui_core::skin_colors::SETTING_NAME_TAG_DISTANCE_SHOUT),
            distance_beyond: color(
                sl_viewer_ui_core::skin_colors::SETTING_NAME_TAG_DISTANCE_BEYOND,
            ),
            bubbles: crate::chat_bubbles::BubbleColors::from_settings(settings),
        }
    }
}

/// The chat-range band colour for a distance (the reference's
/// whisper / say / shout / beyond bands), from the resolved palette.
fn distance_band_color(distance_m: f32, colors: &TagColors) -> Color {
    if distance_m <= WHISPER_RANGE_METRES {
        colors.distance_whisper
    } else if distance_m <= CHAT_RANGE_METRES {
        colors.distance_chat
    } else if distance_m <= SHOUT_RANGE_METRES {
        colors.distance_shout
    } else {
        colors.distance_beyond
    }
}

/// Whether an avatar's tag carries the render-cost line, under the reference's
/// three-setting rule: the master switch, then your own tag by its own opt-in,
/// and everyone else either always or only while the viewer is limiting them.
pub(crate) const fn shows_complexity(
    is_self: bool,
    is_limited: bool,
    toggles: &TagToggles,
) -> bool {
    if !toggles.show_complexity {
        return false;
    }
    if is_self {
        return toggles.show_own_complexity;
    }
    !toggles.complexity_when_limited_only || is_limited
}

/// The render-cost line's colour: a green→amber→red ramp of the cost against
/// the budget (green at nothing, amber at exactly the budget, saturating red at
/// twice it), or the unrated grey when there is no budget to judge against.
///
/// The reference's ramp, unchanged: `green = 1 - clamp((c - max)/max, 0, 1)` and
/// `red = min(c/max, 1)`.
fn complexity_color(complexity: u32, limit: u32) -> Color {
    if limit == 0 {
        return COMPLEXITY_UNRATED_COLOR;
    }
    let (cost, limit) = (complexity_as_f32(complexity), complexity_as_f32(limit));
    let green = 1.0 - ((cost - limit) / limit).clamp(0.0, 1.0);
    let red = (cost / limit).min(1.0);
    Color::srgb(red, green, 0.0)
}

/// A cost or budget as `f32` for the ramp; both are far below the precision
/// threshold that would matter to a colour.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "the value only picks a colour on a continuous ramp"
)]
const fn complexity_as_f32(value: u32) -> f32 {
    value as f32
}

/// Multiply a colour's RGB by a factor, keeping alpha (the reference's
/// username-line desaturation).
fn scale_rgb(color: Color, factor: f32) -> Color {
    let mut linear = color.to_linear();
    linear.red *= factor;
    linear.green *= factor;
    linear.blue *= factor;
    Color::LinearRgba(linear)
}

/// Whether a legacy name marks grid staff (the reference colours `* Linden`
/// tags `NameTagLinden`).
fn is_linden(record: Option<&sl_viewer_world_api::NameRecord>) -> bool {
    record
        .and_then(|record| record.legacy.as_deref())
        .is_some_and(|legacy| legacy.ends_with(" Linden"))
}

/// Assemble one avatar's tag content — the reference's
/// `idleUpdateNameTagText` line order and `getNameTagColor` precedence, pure
/// and unit-testable. Line order, top to bottom: status (comma-joined
/// `Away` / `Unavailable` / `Auto-Response` / `Blocked` /
/// `(Editing Appearance)` / `Loading...` / `Typing`), group title, name (with
/// a client tag's `(Viewer)`), username, distance, render cost, rez state.
///
/// The colour chain is the reference's: the identity colour (self, a friend,
/// blocked, a Linden, else the display-name base), then a contact set's colour,
/// then a minimap mark's; where the user picked none of those, a whole-tag
/// distance tint and then a client tag's colour may still apply.
///
/// While the avatar's tag is a chat bubble ([`crate::chat_bubbles`]), those
/// lines become its header, drawn the reference's way (`addNameTagLine` turned
/// `addLabel`): dark on the bubble's light band, all at the name's size,
/// wrapping rather than cut — and what the avatar said follows them. A tag
/// RLV's `@shownametags` hides keeps no header but still shows what was said:
/// the reference shows the bubble too, and with it the name in its header,
/// which is what the restriction was asked to hide.
pub(crate) fn compose_tag(
    inputs: &TagInputs<'_>,
    toggles: &TagToggles,
    colors: &TagColors,
) -> TagContent {
    let plain = compose_plain_tag(inputs, toggles, colors);
    let bubble = crate::chat_bubbles::BubbleInputs {
        bubble: inputs.bubble,
        is_self: inputs.is_self,
        now: inputs.now,
        speaker_color: inputs.speaker_chat_color,
        names: inputs.names,
    };
    let Some(body) = crate::chat_bubbles::bubble_body(bubble, toggles.bubbles, colors.bubbles)
    else {
        return plain;
    };
    let mut lines: Vec<TagLine> = plain
        .lines
        .into_iter()
        .map(|line| TagLine {
            size: TagLineSize::Name,
            color: BUBBLE_LABEL_COLOR,
            overflow: TagLineOverflow::Wrap,
            style: TagLineStyle::Normal,
            ..line
        })
        .collect();
    let header_lines = lines.len();
    lines.extend(body);
    TagContent {
        lines,
        base_color: plain.base_color,
        layout: TagLayout::ChatBubble { header_lines },
    }
}

/// The colour of a chat bubble's header lines (the reference draws its labels
/// in black, `LLColor4(0, 0, 0, alpha)`).
const BUBBLE_LABEL_COLOR: Color = Color::BLACK;

/// [`compose_tag`] for a tag that is no chat bubble.
fn compose_plain_tag(
    inputs: &TagInputs<'_>,
    toggles: &TagToggles,
    colors: &TagColors,
) -> TagContent {
    let anonym = match inputs.rlv {
        RlvTag::Hidden => {
            // No lines: the billboard draws no tag at all.
            return TagContent {
                lines: Vec::new(),
                base_color: colors.default,
                layout: TagLayout::Plain,
            };
        }
        RlvTag::Anonymous(anonym) => Some(anonym),
        RlvTag::Whole => None,
    };
    // An anonymous tag gives away nothing the name would: no friend colour,
    // no title, no client tag, no username (`fRlvShowAvName`).
    let anonymous;
    let inputs = if anonym.is_some() {
        anonymous = TagInputs {
            is_friend: false,
            title: None,
            client_tag: None,
            record: None,
            ..inputs.clone()
        };
        &anonymous
    } else {
        inputs
    };
    // --- The whole-tag colour (the reference's precedence chain). ---
    // A user-given alias counts as a custom name too: the shown name is not
    // this person's legacy name, so it gets the mismatch colour and the
    // username line under it (`viewer-contact-set-pseudonyms`).
    let has_custom_display_name = toggles.show_display_names
        && inputs
            .record
            .is_some_and(sl_viewer_world_api::NameRecord::has_custom_display_name);
    // A legacy name and a matching display name share the base colour (the
    // reference's NameTagLegacy / NameTagMatch, both White).
    let display_base = if has_custom_display_name {
        colors.mismatch
    } else {
        colors.default
    };
    let shows_friend_color = inputs.is_friend && toggles.show_friend_color;
    let identity_color = if inputs.is_self {
        colors.self_
    } else if shows_friend_color {
        colors.friend
    } else if inputs.is_muted {
        colors.muted
    } else if is_linden(inputs.record) {
        colors.linden
    } else {
        display_base
    };
    // A contact set's colour, then a minimap mark, override the identity
    // colour (`getNameTagColor`: contact sets after `colorize`, the mark last).
    let marked_color = inputs
        .mark_color
        .or(inputs.contact_set_color)
        .unwrap_or(identity_color);
    // What the user picked for this person — a friend colour, a contact set, a
    // mark — is never overridden by the two automatic tints below
    // (`special_color_override`).
    let user_picked =
        shows_friend_color || inputs.contact_set_color.is_some() || inputs.mark_color.is_some();
    let base_color = if user_picked || inputs.is_self {
        marked_color
    } else if toggles.color_by_distance
        && let Some(distance) = inputs.distance_m
    {
        // The distance tint wins over a client tag's colour, as the reference
        // applies it after.
        distance_band_color(distance, colors)
    } else {
        inputs
            .client_tag
            .as_ref()
            .and_then(|tag| tag.color)
            .unwrap_or(marked_color)
    };

    let mut lines = Vec::new();

    // --- Status line (small, tag colour), in the reference's order. ---
    let mut states: Vec<&str> = Vec::new();
    if inputs.is_away {
        states.push("Away");
    }
    // The reference's `AvatarDoNotDisturb` reads "Unavailable" — the state's
    // outward name, distinct from the menu entry that sets it.
    if inputs.is_do_not_disturb {
        states.push("Unavailable");
    }
    if inputs.is_autoresponse && toggles.show_autoresponse {
        states.push("Auto-Response");
    }
    if inputs.is_muted && !inputs.is_self {
        states.push("Blocked");
    }
    // The reference shows this for the own and other avatars alike (the CUSTOMIZE
    // animation is signalled either way).
    if inputs.is_editing_appearance {
        states.push("(Editing Appearance)");
    }
    // A cloud says it is still loading — unless it is blocked, which says
    // more about it.
    if inputs.rez_status == Some(RezStatus::MissingParts) && !inputs.is_muted {
        states.push("Loading...");
    }
    if inputs.is_typing && toggles.show_typing && !inputs.is_self {
        states.push("Typing");
    }
    if !states.is_empty() {
        lines.push(TagLine {
            text: states.join(", "),
            size: TagLineSize::Small,
            color: base_color,
            overflow: TagLineOverflow::Wrap,
            style: TagLineStyle::Normal,
        });
    }

    // --- Group title (small, tag colour). Your own can be hidden, which the
    // simulator is told too, so nobody else sees it either. ---
    if toggles.show_group_titles
        && !(inputs.is_self && toggles.hide_own_group_title)
        && let Some(title) = inputs.title
        && !title.is_empty()
    {
        lines.push(TagLine {
            text: title.chars().map(replace_control).collect(),
            size: TagLineSize::Small,
            color: base_color,
            overflow: TagLineOverflow::Ellipsis,
            style: TagLineStyle::Normal,
        });
    }

    // --- Name line (large, tag colour). ---
    let name = inputs
        .record
        .and_then(|record| {
            if toggles.show_display_names {
                record.preferred_name()
            } else {
                // Display names off still shows a user-given alias: the toggle
                // picks between the grid's two names, and an alias is neither.
                record.legacy_display_name()
            }
        })
        .map_or_else(|| inputs.provisional.clone(), str::to_owned);
    let name = anonym.map_or(name, str::to_owned);
    // A client tag names the viewer after the name, as `Name (Viewer)`.
    let name = match inputs
        .client_tag
        .as_ref()
        .and_then(|tag| tag.name.as_deref())
    {
        Some(viewer) => format!("{name} ({viewer})"),
        None => name,
    };
    lines.push(TagLine {
        text: name,
        size: TagLineSize::Name,
        color: base_color,
        overflow: TagLineOverflow::Ellipsis,
        style: TagLineStyle::Normal,
    });

    // --- Username line (small, desaturated) under a custom display name. ---
    if toggles.show_usernames
        && has_custom_display_name
        && let Some(username) = inputs.record.and_then(|record| record.username.as_deref())
    {
        lines.push(TagLine {
            text: username.to_owned(),
            size: TagLineSize::Small,
            color: scale_rgb(base_color, USERNAME_DESATURATE),
            overflow: TagLineOverflow::Ellipsis,
            style: TagLineStyle::Normal,
        });
    }

    // --- Distance line (small, band colour; own-avatar distance, like the
    // reference — the fade/cut-off is what's camera-based). ---
    if toggles.show_distance
        && let Some(distance) = inputs.distance_m
    {
        lines.push(TagLine {
            text: format!("{distance:.2} m"),
            size: TagLineSize::Small,
            color: distance_band_color(distance, colors),
            overflow: TagLineOverflow::Wrap,
            style: TagLineStyle::Normal,
        });
    }

    // --- Render-cost lines (small): the ARC, rated against the budget, and —
    // only when the attachment area is what put the avatar over — the area that
    // did it. The reference shows the cost either way, noting that untangling
    // which limit fired would cost more than it explains.
    if shows_complexity(inputs.is_self, inputs.is_limited, toggles)
        && let Some(complexity) = inputs.complexity
    {
        lines.push(TagLine {
            text: match inputs.reported_complexity {
                Some(reported) => format!("Complexity: {complexity} (reported {reported})"),
                None => format!("Complexity: {complexity}"),
            },
            size: TagLineSize::Small,
            // Your own cost is reported, never rated: the limit does not apply
            // to you, so a red tag would be telling you off for nothing.
            color: if inputs.is_self {
                COMPLEXITY_UNRATED_COLOR
            } else {
                complexity_color(complexity, toggles.complexity_limit)
            },
            overflow: TagLineOverflow::Wrap,
            style: TagLineStyle::Normal,
        });
        if toggles.area_limit_m2 > 0.0 && inputs.attachment_area_m2 > toggles.area_limit_m2 {
            let area = inputs.attachment_area_m2.round();
            lines.push(TagLine {
                text: format!("Texture Area: {area:.0} m²"),
                size: TagLineSize::Small,
                color: TEXTURE_AREA_COLOR,
                overflow: TagLineOverflow::Wrap,
                style: TagLineStyle::Normal,
            });
        }
    }

    // --- The rez-state debug line (small, tag colour), last. ---
    if toggles.show_rez_state
        && let Some(status) = inputs.rez_status
    {
        lines.push(TagLine {
            text: status.label().to_owned(),
            size: TagLineSize::Small,
            color: base_color,
            overflow: TagLineOverflow::Ellipsis,
            style: TagLineStyle::Normal,
        });
    }

    TagContent {
        lines,
        base_color,
        layout: TagLayout::Plain,
    }
}

/// A group title's ASCII control characters drawn as the reference draws them
/// (`LLStringFn::replace_ascii_controlchars` with `LL_UNKNOWN_CHAR`, `?`): a
/// title is anyone's free text, and a control character has no glyph.
const fn replace_control(character: char) -> char {
    if character.is_ascii_control() {
        '?'
    } else {
        character
    }
}

/// The two client-tag modes, from the settings store (off and the per-UUID
/// colouring, the reference's defaults, without one).
fn client_tag_modes(
    settings: Option<&sl_viewer_settings::ViewerSettings>,
) -> (
    crate::name_tag_client_tags::ClientTagVisibility,
    crate::name_tag_client_tags::ClientTagColoring,
) {
    use crate::name_tag_client_tags::{
        ClientTagColoring, ClientTagVisibility, SETTING_CLIENT_TAG_COLOR,
        SETTING_CLIENT_TAG_VISIBILITY,
    };
    let Some(settings) = settings else {
        return (ClientTagVisibility::default(), ClientTagColoring::default());
    };
    let store = settings.store();
    (
        store.get_u32(SETTING_CLIENT_TAG_VISIBILITY).map_or_else(
            |_| ClientTagVisibility::default(),
            ClientTagVisibility::from_setting,
        ),
        store.get_u32(SETTING_CLIENT_TAG_COLOR).map_or_else(
            |_| ClientTagColoring::default(),
            ClientTagColoring::from_setting,
        ),
    )
}

/// Tell the simulator to hide (or show) the own group title whenever
/// [`SETTING_HIDE_OWN_GROUP_TITLE`] changes, and again for each new login
/// (the session starts with the flag clear) — the reference sets the
/// `AgentUpdate` hide-title flag from `RenderHideGroupTitle` on every send.
pub fn send_hide_own_group_title(
    settings: Option<Res<sl_viewer_settings::ViewerSettings>>,
    identity: Option<Res<sl_client_bevy::SlIdentity>>,
    mut writer: MessageWriter<sl_client_bevy::SlCommand>,
    mut sent: Local<Option<(sl_client_bevy::Uuid, bool)>>,
) {
    // Each login is a new session id, and a new session starts with the flag
    // clear.
    let Some(session) = identity.and_then(|identity| identity.session_id) else {
        *sent = None;
        return;
    };
    let hide = settings.is_some_and(|settings| {
        settings
            .store()
            .get_bool(SETTING_HIDE_OWN_GROUP_TITLE)
            .unwrap_or(false)
    });
    let told = match *sent {
        Some((told_session, told_hide)) if told_session == session => told_hide,
        _ => false,
    };
    if told != hide {
        writer.write(sl_client_bevy::SlCommand(
            sl_client_bevy::Command::SetHideTitle(hide),
        ));
    }
    *sent = Some((session, hide));
}

/// The AWAY built-in animation's id, resolved once — the signalled-set entry
/// is the protocol's only carrier of another avatar's away state. Shared
/// with the avatar radar's away column.
pub static AWAY_ANIM: std::sync::LazyLock<Option<sl_client_bevy::Uuid>> =
    std::sync::LazyLock::new(|| {
        sl_anim::registry::builtin_animation_by_name("away").map(|animation| animation.id)
    });

/// The DO NOT DISTURB built-in animation's id, resolved once — like AWAY, the
/// signalled-set entry is the protocol's only carrier of another avatar's
/// unavailable state.
pub(crate) static DND_ANIM: std::sync::LazyLock<Option<sl_client_bevy::Uuid>> =
    std::sync::LazyLock::new(|| {
        sl_anim::registry::builtin_animation_by_name("do_not_disturb").map(|animation| animation.id)
    });

/// The CUSTOMIZE built-in animation's id, resolved once — its presence in an
/// avatar's signalled set is the protocol's carrier of "editing appearance".
static CUSTOMIZE_ANIM: std::sync::LazyLock<Option<sl_client_bevy::Uuid>> =
    std::sync::LazyLock::new(|| {
        sl_anim::registry::builtin_animation_by_name("customize").map(|animation| animation.id)
    });

/// How often the avatar-distance inputs refresh, seconds (avatars move most
/// frames — without a throttle every tag would recompose per frame).
const DISTANCE_REFRESH_SECS: f32 = 0.25;

/// The distance change, metres, below which a cached distance is kept (the
/// two-decimal display grain).
const DISTANCE_HYSTERESIS_METRES: f32 = 0.05;

/// The per-avatar models a name tag's lines are composed from, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
///
/// Every line of a tag comes from one of these — the name and title from the
/// avatar model, the `T` glyph from the typing set, the away glyph from
/// playback, the friend / muted colours from the social models, the complexity
/// figure from the jellydoll scorer — so they travel as one rather than as six
/// optional resources.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub struct NameTagFacts<'w> {
    /// Names, usernames, group titles, seats.
    avatars: Res<'w, sl_viewer_world_api::AvatarState>,
    /// The typing set behind the `T` glyph.
    statuses: Res<'w, NameTagStatuses>,
    /// Playing animations, for the away glyph.
    playback: Res<'w, crate::animations::AnimationPlayback>,
    /// The friend roster (absent before login).
    friends: Option<Res<'w, sl_viewer_social::FriendsModel>>,
    /// The mute list, for the muted name colour.
    mutes: Option<Res<'w, sl_viewer_social::MuteModel>>,
    /// The group roster, for the active title.
    groups: Option<Res<'w, sl_viewer_social::GroupsModel>>,
    /// The render-cost scores shown beside the name.
    complexity: Option<Res<'w, crate::avatar_complexity::AvatarComplexityModel>>,
    /// The region's statement of each avatar's complexity, shown beside ours.
    reported: Option<Res<'w, crate::avatar_render_info::ReportedComplexity>>,
    /// Our own agent, whose tag is the one marked "self" and measured from.
    identity: Option<Res<'w, sl_client_bevy::SlIdentity>>,
    /// The settings store the content toggles and colours are read from.
    settings: Option<Res<'w, sl_viewer_settings::ViewerSettings>>,
    /// The contact-set and minimap-mark colours the people layer publishes.
    tints: Option<Res<'w, sl_viewer_world_api::NameTagTints>>,
    /// Each avatar's client-tag face.
    client_faces: Res<'w, crate::name_tag_client_tags::ClientTagFaces>,
    /// Each avatar's listed attachments, for the rez state.
    listed_attachments: Res<'w, crate::name_tag_rez::ListedAttachments>,
    /// The decoded textures, for whether an avatar's bakes have arrived.
    decoded: Option<Res<'w, sl_viewer_world_api::DecodedTextures>>,
    /// The own avatar's bakes this viewer composited itself, which no
    /// appearance names.
    own_bake: Option<Res<'w, crate::avatars::OwnLocalBake>>,
    /// What RLV's `@shownames` and `@shownametags` hide.
    rlv: Option<Res<'w, sl_viewer_world_api::rlv::RlvDisplayRules>>,
    /// What each avatar said and typed lately, for its chat bubble.
    bubbles: Res<'w, crate::chat_bubbles::ChatBubbles>,
    /// What the contact sets say about residents' chat colours.
    chat_tints: Option<Res<'w, sl_viewer_world_api::ChatTints>>,
    /// Develop ▸ Avatar ▸ Animation Info: whether each tag lists what its
    /// avatar plays, and the clip library the lines read priorities from.
    animation_info: Option<Res<'w, crate::animation_info::AnimationInfo>>,
    /// The decoded clips, for Animation Info's priorities.
    animation_manager: Option<Res<'w, crate::animations::AnimationManager>>,
    /// Whether the agent is a god, which lets Animation Info name anyone's
    /// animations by id.
    god_level: Option<Res<'w, sl_viewer_social::AgentGodLevel>>,
}

/// What RLV leaves of `agent`'s tag, `distance` metres from the user's own
/// avatar (infinitely far while unmeasured).
fn rlv_tag(
    facts: &NameTagFacts<'_>,
    agent: AgentKey,
    own: Option<AgentKey>,
    distance: f32,
) -> RlvTag {
    let Some(rules) = facts.rlv.as_deref() else {
        return RlvTag::Whole;
    };
    let own = own.map(|own| own.uuid()).unwrap_or_default();
    if !rules.can_show_name_tag(agent.uuid(), own, distance) {
        RlvTag::Hidden
    } else if !rules.can_show_name(agent.uuid(), own) {
        let legacy = facts
            .avatars
            .name_of(agent)
            .map_or_else(|| facts.avatars.label_text(agent), str::to_owned);
        RlvTag::Anonymous(sl_viewer_world_api::rlv::anonym::anonym(&legacy))
    } else {
        RlvTag::Whole
    }
}

/// The colour another resident's chat-bubble lines start from: the shared chat
/// chain ([`sl_viewer_world_api::resident_chat_color`]) — friend, blocked,
/// Linden, a filed non-friend toned down, a contact set's colour — over the
/// bubble palette, as every chat surface colours the same resident.
fn speaker_chat_color(facts: &NameTagFacts<'_>, colors: &TagColors, agent: AgentKey) -> Color {
    let own = facts
        .identity
        .as_ref()
        .and_then(|identity| identity.agent_id)
        .map(|own| own.uuid())
        .unwrap_or_default();
    let speaker = sl_viewer_world_api::ChatSpeaker {
        is_friend: facts
            .friends
            .as_ref()
            .is_some_and(|friends| friends.is_friend(agent)),
        is_muted: facts
            .mutes
            .as_ref()
            .is_some_and(|mutes| mutes.is_muted(agent.uuid())),
        is_linden: is_linden(facts.avatars.name_record(agent)),
        names_hidden: facts
            .rlv
            .as_deref()
            .is_some_and(|rules| !rules.can_show_name(agent.uuid(), own)),
        im: false,
    };
    sl_viewer_world_api::resident_chat_color(
        colors.bubbles.palette,
        facts.chat_tints.as_deref(),
        agent,
        speaker,
    )
}

/// Recompose every labelled avatar's [`TagContent`] from the live inputs
/// (names, title, friend/mute/typing/away state, own-avatar distance).
/// Assembly runs each frame but the final compare-then-assign is the
/// authoritative guard — the renderer only sees `Changed<TagContent>` when
/// something the tag *shows* actually changed; the distance additionally
/// refreshes at most at `DISTANCE_REFRESH_SECS` with a metre hysteresis.
pub fn compose_name_tags(
    time: Res<Time>,
    mut next_distance_at: Local<f32>,
    mut distance_cache: Local<std::collections::HashMap<AgentKey, f32>>,
    facts: NameTagFacts,
    anchors: Query<&Transform, With<sl_viewer_world_api::AvatarAnchor>>,
    mut contents: Query<&mut TagContent, With<NameTag>>,
) {
    let toggles = TagToggles::from_settings(facts.settings.as_deref());
    let colors = TagColors::from_settings(facts.settings.as_deref());
    let (tag_visibility, tag_coloring) = client_tag_modes(facts.settings.as_deref());
    // Autorespond is local-only state, so it can only ever mark the own tag.
    let autoresponse = sl_viewer_world_api::shows_autoresponse(facts.settings.as_deref());
    let own_agent = facts
        .identity
        .as_ref()
        .and_then(|identity| identity.agent_id);
    // The distance line measures from the OWN AVATAR (the reference's
    // behaviour) — the camera-based distances only govern fade/cut-off.
    let own_position = own_agent
        .and_then(|own| {
            facts
                .avatars
                .labelled_avatars()
                .find(|(agent, _, _)| *agent == own)
        })
        .and_then(|(_, anchor, _)| anchors.get(anchor).ok())
        .map(|transform| transform.translation);

    // Refresh the throttled avatar-distance cache when due.
    let now = time.elapsed_secs();
    if now >= *next_distance_at {
        *next_distance_at = now + DISTANCE_REFRESH_SECS;
        if let Some(own_position) = own_position {
            for (agent, anchor, _) in facts.avatars.labelled_avatars() {
                let Ok(transform) = anchors.get(anchor) else {
                    continue;
                };
                let distance = own_position.distance(transform.translation);
                let cached = distance_cache.get(&agent).copied();
                if cached
                    .is_none_or(|cached| (cached - distance).abs() >= DISTANCE_HYSTERESIS_METRES)
                {
                    distance_cache.insert(agent, distance);
                }
            }
        }
    }

    for (agent, _, label) in facts.avatars.labelled_avatars() {
        let Ok(mut content) = contents.get_mut(label) else {
            continue;
        };
        let is_self = own_agent == Some(agent);
        let title = if is_self {
            facts
                .groups
                .as_ref()
                .and_then(|groups| groups.own_title())
                .or_else(|| facts.avatars.title_of(agent))
        } else {
            facts.avatars.title_of(agent)
        };
        let measured = facts
            .complexity
            .as_ref()
            .and_then(|complexity| complexity.complexity(agent));
        let inputs = TagInputs {
            is_self,
            record: facts.avatars.name_record(agent),
            provisional: facts.avatars.label_text(agent),
            title,
            is_friend: facts
                .friends
                .as_ref()
                .is_some_and(|friends| friends.is_friend(agent)),
            is_muted: facts
                .mutes
                .as_ref()
                .is_some_and(|mutes| mutes.is_muted(agent.uuid())),
            is_typing: facts.statuses.is_typing(agent),
            is_away: AWAY_ANIM.is_some_and(|away| facts.playback.is_playing(agent, away)),
            is_do_not_disturb: DND_ANIM.is_some_and(|busy| facts.playback.is_playing(agent, busy)),
            is_autoresponse: is_self && autoresponse,
            is_editing_appearance: CUSTOMIZE_ANIM
                .is_some_and(|customize| facts.playback.is_playing(agent, customize)),
            distance_m: if is_self {
                None
            } else {
                distance_cache.get(&agent).copied()
            },
            complexity: measured.map(|cost| cost.score),
            reported_complexity: facts
                .reported
                .as_ref()
                .and_then(|reported| reported.reported(agent)),
            attachment_area_m2: measured.map_or(0.0, |cost| cost.surface_area),
            is_limited: facts
                .complexity
                .as_ref()
                .is_some_and(|complexity| complexity.is_jellied(agent)),
            rez_status: Some(crate::name_tag_rez::rez_status(
                &crate::name_tag_rez::rez_facts(
                    agent,
                    &facts.avatars,
                    facts.decoded.as_deref(),
                    |slot| {
                        is_self
                            && facts
                                .own_bake
                                .as_ref()
                                .is_some_and(|own_bake| own_bake.has_region(slot))
                    },
                    measured.map_or(0, |cost| cost.attachments),
                    facts.listed_attachments.listed(agent),
                ),
            )),
            client_tag: facts.client_faces.face(agent).and_then(|face| {
                crate::name_tag_client_tags::resolve_client_tag(face, tag_visibility, tag_coloring)
            }),
            contact_set_color: facts
                .tints
                .as_ref()
                .and_then(|tints| tints.contact_set(agent)),
            mark_color: facts.tints.as_ref().and_then(|tints| tints.mark(agent)),
            rlv: rlv_tag(
                &facts,
                agent,
                own_agent,
                distance_cache.get(&agent).copied().unwrap_or(f32::INFINITY),
            ),
            bubble: facts.bubbles.bubble(agent),
            now,
            speaker_chat_color: (!is_self).then(|| speaker_chat_color(&facts, &colors, agent)),
            names: Some(&*facts.avatars),
        };
        let mut composed = compose_tag(&inputs, &toggles, &colors);
        // A tag RLV hides stays hidden, lines and all.
        if facts.animation_info.as_ref().is_some_and(|info| info.shown)
            && !composed.lines.is_empty()
            && let Some(manager) = facts.animation_manager.as_deref()
        {
            let reveal_ids =
                is_self || facts.god_level.as_ref().is_some_and(|level| level.is_god());
            let lines = crate::animation_info::animation_info_lines(
                &facts.playback.playing_animations(agent, now, manager),
                &facts.playback.signalled_animations(agent),
                reveal_ids,
            );
            composed.lines.extend(lines.into_iter().map(|text| TagLine {
                text,
                size: TagLineSize::Small,
                color: Color::WHITE,
                overflow: TagLineOverflow::Wrap,
                style: TagLineStyle::Normal,
            }));
        }
        if *content != composed {
            *content = composed;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        COMPLEXITY_UNRATED_COLOR, DISTANCE_BEYOND_COLOR, DISTANCE_CHAT_COLOR, DISTANCE_SHOUT_COLOR,
        DISTANCE_WHISPER_COLOR, NAME_TAG_FRIEND, NAME_TAG_LINDEN, NAME_TAG_MISMATCH,
        NAME_TAG_MUTED, TEXTURE_AREA_COLOR, TagColors, TagInputs, TagLayout, TagLineOverflow,
        TagLineSize, TagLineStyle, TagToggles, complexity_color, compose_tag, distance_band_color,
        shows_complexity,
    };
    use crate::name_tag_client_tags::ClientTag;
    use crate::name_tag_rez::RezStatus;
    use bevy::prelude::*;
    use pretty_assertions::{assert_eq, assert_ne};
    use sl_viewer_world_api::NameRecord;

    /// A record with a custom display name (username line shows).
    fn custom_record() -> NameRecord {
        NameRecord {
            legacy: Some("Avatar Tester".to_owned()),
            username: Some("avatar.tester".to_owned()),
            display_name: Some("Shiny Name".to_owned()),
            is_display_name_default: false,
            alias: None,
        }
    }

    /// The composed line texts, in order.
    fn texts(content: &super::TagContent) -> Vec<&str> {
        content
            .lines
            .iter()
            .map(|line| line.text.as_str())
            .collect()
    }

    /// Everything on: status, title, name, username, distance — in the
    /// reference's order, with the reference's size tiers.
    #[test]
    fn full_tag_line_order() {
        let record = custom_record();
        let inputs = TagInputs {
            record: Some(&record),
            title: Some("Crew Chief"),
            is_typing: true,
            is_away: true,
            distance_m: Some(12.34),
            ..TagInputs::default()
        };
        let content = compose_tag(&inputs, &TagToggles::default(), &TagColors::default());
        assert_eq!(
            texts(&content),
            vec![
                "Away, Typing",
                "Crew Chief",
                "Shiny Name",
                "avatar.tester",
                "12.34 m",
            ],
        );
        let sizes: Vec<TagLineSize> = content.lines.iter().map(|line| line.size).collect();
        assert_eq!(
            sizes,
            vec![
                TagLineSize::Small,
                TagLineSize::Small,
                TagLineSize::Name,
                TagLineSize::Small,
                TagLineSize::Small,
            ],
        );
        // A custom display name renders on the LtGray mismatch base.
        assert_eq!(content.base_color, NAME_TAG_MISMATCH);
    }

    /// `@shownames` leaves the status and distance lines and replaces the name
    /// with the anonym, dropping the title and the username that would say
    /// who it is; `@shownametags` leaves no line at all.
    #[test]
    fn rlv_anonymises_or_hides_the_tag() {
        let record = custom_record();
        let inputs = TagInputs {
            record: Some(&record),
            title: Some("Crew Chief"),
            is_typing: true,
            is_friend: true,
            distance_m: Some(3.0),
            rlv: super::RlvTag::Anonymous("A stranger"),
            ..TagInputs::default()
        };
        let content = compose_tag(&inputs, &TagToggles::default(), &TagColors::default());
        assert_eq!(texts(&content), vec!["Typing", "A stranger", "3.00 m"]);
        assert_ne!(content.base_color, TagColors::default().friend);

        let hidden = TagInputs {
            rlv: super::RlvTag::Hidden,
            ..inputs
        };
        let content = compose_tag(&hidden, &TagToggles::default(), &TagColors::default());
        assert!(content.lines.is_empty());
    }

    /// With chat bubbles on, a tag whose avatar said something becomes a bubble:
    /// the plain tag's lines as dark, wrapping, name-sized labels on top, what
    /// was said below. With nothing said, or bubbles off, it stays plain, and
    /// a tag RLV hides keeps only what was said.
    #[test]
    fn a_speaking_avatars_tag_becomes_a_chat_bubble() {
        use crate::chat_bubbles::{AvatarBubble, BubbleChat, BubbleToggles, BubbleVolume};
        let record = custom_record();
        let mut bubble = AvatarBubble::default();
        bubble.add_chat(BubbleChat {
            text: "shouts: hello".to_owned(),
            volume: BubbleVolume::Shout,
            at: 1.0,
        });
        let inputs = TagInputs {
            record: Some(&record),
            title: Some("Crew Chief"),
            bubble: Some(&bubble),
            now: 2.0,
            ..TagInputs::default()
        };
        let toggles = TagToggles {
            bubbles: BubbleToggles {
                chat: true,
                typing: false,
            },
            ..TagToggles::default()
        };
        let content = compose_tag(&inputs, &toggles, &TagColors::default());
        assert_eq!(
            texts(&content),
            vec!["Crew Chief", "Shiny Name", "avatar.tester", "shouts: hello"],
        );
        assert_eq!(content.layout, TagLayout::ChatBubble { header_lines: 3 });
        let header: Vec<(TagLineSize, Color, TagLineOverflow)> = content
            .lines
            .iter()
            .take(3)
            .map(|line| (line.size, line.color, line.overflow))
            .collect();
        assert!(header == vec![(TagLineSize::Name, Color::BLACK, TagLineOverflow::Wrap); 3]);
        assert_eq!(
            content.lines.last().map(|line| line.style),
            Some(TagLineStyle::Bold)
        );

        let off = compose_tag(&inputs, &TagToggles::default(), &TagColors::default());
        assert_eq!(off.layout, TagLayout::Plain);
        let silent = TagInputs {
            bubble: None,
            ..inputs.clone()
        };
        let plain = compose_tag(&silent, &toggles, &TagColors::default());
        assert_eq!(plain.layout, TagLayout::Plain);

        let hidden = TagInputs {
            rlv: super::RlvTag::Hidden,
            ..inputs
        };
        let content = compose_tag(&hidden, &toggles, &TagColors::default());
        assert_eq!(texts(&content), vec!["shouts: hello"]);
        assert_eq!(content.layout, TagLayout::ChatBubble { header_lines: 0 });
    }

    /// Toggles with the render-cost line shown for everyone, rated against a
    /// budget of 100k.
    fn complexity_toggles() -> TagToggles {
        TagToggles {
            complexity_when_limited_only: false,
            complexity_limit: 100_000,
            ..TagToggles::default()
        }
    }

    /// The reference's three-setting rule: the master switch gates everything,
    /// your own tag needs its own opt-in, and other avatars show the line
    /// either always or only while the viewer is limiting them.
    #[test]
    fn complexity_line_visibility_rule() {
        let default = TagToggles::default();
        // Out of the box: nothing, until an avatar is actually being limited.
        assert!(!shows_complexity(false, false, &default));
        assert!(shows_complexity(false, true, &default));
        assert!(!shows_complexity(true, false, &default), "own tag opts in");

        let own = TagToggles {
            show_own_complexity: true,
            ..default
        };
        assert!(shows_complexity(true, false, &own));

        let everyone = TagToggles {
            complexity_when_limited_only: false,
            ..default
        };
        assert!(shows_complexity(false, false, &everyone));

        let off = TagToggles {
            show_complexity: false,
            show_own_complexity: true,
            complexity_when_limited_only: false,
            ..default
        };
        assert!(
            !shows_complexity(false, true, &off),
            "the master switch wins"
        );
        assert!(!shows_complexity(true, false, &off));
    }

    /// The cost ramps green → amber → red against the budget, and is reported
    /// in neutral grey when there is no budget to rate it against.
    #[test]
    fn complexity_color_ramps_against_the_budget() {
        assert_eq!(
            complexity_color(500_000, 0),
            COMPLEXITY_UNRATED_COLOR,
            "no budget means nothing to judge"
        );
        let srgb = |color: Color| {
            let linear = Srgba::from(color);
            (linear.red, linear.green, linear.blue)
        };
        assert_eq!(srgb(complexity_color(0, 100_000)), (0.0, 1.0, 0.0));
        assert_eq!(srgb(complexity_color(100_000, 100_000)), (1.0, 1.0, 0.0));
        assert_eq!(srgb(complexity_color(200_000, 100_000)), (1.0, 0.0, 0.0));
        assert_eq!(
            srgb(complexity_color(400_000, 100_000)),
            (1.0, 0.0, 0.0),
            "the ramp saturates rather than running past red"
        );
    }

    /// The cost line follows the distance line, carries the ramp colour, and is
    /// suppressed entirely for an avatar that has not been scored yet — a
    /// missing measurement must not read as a cost of zero.
    #[test]
    fn complexity_line_follows_the_distance_line() {
        let record = custom_record();
        let inputs = TagInputs {
            record: Some(&record),
            distance_m: Some(5.0),
            complexity: Some(250_000),
            ..TagInputs::default()
        };
        let content = compose_tag(&inputs, &complexity_toggles(), &TagColors::default());
        assert_eq!(
            texts(&content),
            vec![
                "Shiny Name",
                "avatar.tester",
                "5.00 m",
                "Complexity: 250000"
            ],
        );
        assert_eq!(
            content.lines.last().map(|line| line.color),
            Some(complexity_color(250_000, 100_000)),
        );

        // The region's statement, where there is one, is shown beside ours.
        let stated = TagInputs {
            reported_complexity: Some(231_004),
            ..inputs
        };
        let content = compose_tag(&stated, &complexity_toggles(), &TagColors::default());
        assert_eq!(
            texts(&content).last().copied(),
            Some("Complexity: 250000 (reported 231004)")
        );

        let unscored = TagInputs {
            record: Some(&record),
            complexity: None,
            ..TagInputs::default()
        };
        let content = compose_tag(&unscored, &complexity_toggles(), &TagColors::default());
        assert!(
            !texts(&content)
                .iter()
                .any(|line| line.starts_with("Complexity")),
            "an unscored avatar shows no cost line at all"
        );
    }

    /// The texture-area line appears only when the attachment area is over the
    /// limit, always in red — and never when the area limit is off.
    #[test]
    fn texture_area_line_is_the_complaint_it_looks_like() {
        let toggles = TagToggles {
            area_limit_m2: 1000.0,
            ..complexity_toggles()
        };
        let under = TagInputs {
            complexity: Some(10),
            attachment_area_m2: 999.0,
            ..TagInputs::default()
        };
        assert!(
            !texts(&compose_tag(&under, &toggles, &TagColors::default()))
                .iter()
                .any(|line| line.starts_with("Texture Area")),
        );

        let over = TagInputs {
            attachment_area_m2: 2500.4,
            ..under
        };
        let content = compose_tag(&over, &toggles, &TagColors::default());
        let area = content
            .lines
            .iter()
            .find(|line| line.text.starts_with("Texture Area"));
        assert_eq!(
            area.map(|line| (line.text.as_str(), line.color)),
            Some(("Texture Area: 2500 m²", TEXTURE_AREA_COLOR)),
            "the area line shows once the limit is passed"
        );

        // With the area limit off, no amount of area produces the line.
        let unlimited = TagToggles {
            area_limit_m2: 0.0,
            ..toggles
        };
        assert!(
            !texts(&compose_tag(&over, &unlimited, &TagColors::default()))
                .iter()
                .any(|line| line.starts_with("Texture Area")),
        );
    }

    /// Your own cost is reported in neutral grey, never rated red — the limit
    /// does not apply to you, so a red tag would be telling you off for nothing.
    #[test]
    fn your_own_cost_is_reported_not_rated() {
        let toggles = TagToggles {
            show_own_complexity: true,
            ..complexity_toggles()
        };
        let inputs = TagInputs {
            is_self: true,
            complexity: Some(500_000),
            ..TagInputs::default()
        };
        let content = compose_tag(&inputs, &toggles, &TagColors::default());
        let line = content
            .lines
            .iter()
            .find(|line| line.text.starts_with("Complexity"));
        assert_eq!(
            line.map(|line| (line.text.as_str(), line.color)),
            Some(("Complexity: 500000", COMPLEXITY_UNRATED_COLOR)),
            "the own tag reports its cost, unrated, once opted in"
        );
    }

    /// A default display name shows without a username line; display names display names
    /// off falls back to the legacy name.
    #[test]
    fn display_name_fallbacks() {
        let mut record = custom_record();
        record.is_display_name_default = true;
        record.display_name = Some("Avatar Tester".to_owned());
        let inputs = TagInputs {
            record: Some(&record),
            ..TagInputs::default()
        };
        let content = compose_tag(&inputs, &TagToggles::default(), &TagColors::default());
        assert_eq!(texts(&content), vec!["Avatar Tester"]);

        let record = custom_record();
        let inputs = TagInputs {
            record: Some(&record),
            ..TagInputs::default()
        };
        let toggles = TagToggles {
            show_display_names: false,
            ..TagToggles::default()
        };
        let content = compose_tag(&inputs, &toggles, &TagColors::default());
        assert_eq!(texts(&content), vec!["Avatar Tester"]);
    }

    /// No record at all → the provisional id fragment.
    #[test]
    fn provisional_name_without_record() {
        let inputs = TagInputs {
            provisional: "cafebabe".to_owned(),
            ..TagInputs::default()
        };
        let content = compose_tag(&inputs, &TagToggles::default(), &TagColors::default());
        assert_eq!(texts(&content), vec!["cafebabe"]);
    }

    /// Colour precedence: friend > muted > Linden > display base; the friend
    /// gate falls through when off; self never shows Blocked/Typing/distance.
    #[test]
    fn colour_precedence_and_self_suppression() {
        let record = custom_record();
        let base = TagInputs {
            record: Some(&record),
            is_friend: true,
            is_muted: true,
            ..TagInputs::default()
        };
        assert_eq!(
            compose_tag(&base, &TagToggles::default(), &TagColors::default()).base_color,
            NAME_TAG_FRIEND
        );
        let toggles_no_friend = TagToggles {
            show_friend_color: false,
            ..TagToggles::default()
        };
        assert_eq!(
            compose_tag(&base, &toggles_no_friend, &TagColors::default()).base_color,
            NAME_TAG_MUTED
        );

        let linden_record = NameRecord {
            legacy: Some("Kindly Linden".to_owned()),
            ..NameRecord::default()
        };
        let linden = TagInputs {
            record: Some(&linden_record),
            ..TagInputs::default()
        };
        assert_eq!(
            compose_tag(&linden, &TagToggles::default(), &TagColors::default()).base_color,
            NAME_TAG_LINDEN
        );

        // Self: muted/typing/distance are all suppressed.
        let own = TagInputs {
            record: Some(&record),
            is_self: true,
            is_muted: true,
            is_typing: true,
            distance_m: None,
            ..TagInputs::default()
        };
        let content = compose_tag(&own, &TagToggles::default(), &TagColors::default());
        assert_eq!(texts(&content), vec!["Shiny Name", "avatar.tester"],);
    }

    /// The `(Editing Appearance)` status shows for the own avatar too (only
    /// Blocked / Typing are self-suppressed), joined after Away.
    #[test]
    fn editing_appearance_status_shows() {
        let record = custom_record();
        let inputs = TagInputs {
            record: Some(&record),
            is_self: true,
            is_away: true,
            is_editing_appearance: true,
            ..TagInputs::default()
        };
        let content = compose_tag(&inputs, &TagToggles::default(), &TagColors::default());
        assert_eq!(
            content.lines.first().map(|line| line.text.as_str()),
            Some("Away, (Editing Appearance)"),
        );
    }

    /// The presence statuses read as the reference's outward names and join in
    /// its order: `Unavailable` for do-not-disturb, `Auto-Response` for an
    /// autorespond mode, both after `Away`.
    #[test]
    fn presence_statuses_use_the_reference_wording() {
        let record = custom_record();
        let inputs = TagInputs {
            record: Some(&record),
            is_self: true,
            is_away: true,
            is_do_not_disturb: true,
            is_autoresponse: true,
            ..TagInputs::default()
        };
        let toggles = TagToggles {
            show_autoresponse: true,
            ..TagToggles::default()
        };
        let content = compose_tag(&inputs, &toggles, &TagColors::default());
        assert_eq!(
            content.lines.first().map(|line| line.text.as_str()),
            Some("Away, Unavailable, Auto-Response"),
        );
        // The autorespond entry is off by default, like the reference's
        // `FSShowAutorespondInNametag`; the wire-carried states are not.
        let quiet = compose_tag(&inputs, &TagToggles::default(), &TagColors::default());
        assert_eq!(
            quiet.lines.first().map(|line| line.text.as_str()),
            Some("Away, Unavailable"),
        );
    }

    /// The distance bands at their boundaries, and the two-decimal format.
    #[test]
    fn distance_bands_and_format() {
        let colors = TagColors::default();
        assert_eq!(distance_band_color(9.99, &colors), DISTANCE_WHISPER_COLOR);
        assert_eq!(distance_band_color(10.01, &colors), DISTANCE_CHAT_COLOR);
        assert_eq!(distance_band_color(20.01, &colors), DISTANCE_SHOUT_COLOR);
        assert_eq!(distance_band_color(100.01, &colors), DISTANCE_BEYOND_COLOR);

        let record = custom_record();
        let inputs = TagInputs {
            record: Some(&record),
            distance_m: Some(150.0),
            ..TagInputs::default()
        };
        let content = compose_tag(&inputs, &TagToggles::default(), &TagColors::default());
        let distance_line = content.lines.last().cloned();
        assert_eq!(
            distance_line.as_ref().map(|line| line.text.as_str()),
            Some("150.00 m")
        );
        assert_eq!(
            distance_line.map(|line| line.color),
            Some(DISTANCE_BEYOND_COLOR)
        );
    }

    /// An overridden palette colour lands on the tag: a friend's tag takes
    /// the palette's friend slot, not the built-in constant.
    #[test]
    fn overridden_palette_reaches_the_tag() {
        let record = custom_record();
        let inputs = TagInputs {
            record: Some(&record),
            is_friend: true,
            ..TagInputs::default()
        };
        let colors = TagColors {
            friend: Color::srgb(0.1, 0.2, 0.9),
            ..TagColors::default()
        };
        let content = compose_tag(&inputs, &TagToggles::default(), &colors);
        assert_eq!(content.base_color, Color::srgb(0.1, 0.2, 0.9));
    }

    /// The change-detection contract: identical inputs compose an equal
    /// value (so the compare-then-assign writers stay quiet).
    #[test]
    fn equal_inputs_compose_equal_content() {
        let record = custom_record();
        let inputs = TagInputs {
            record: Some(&record),
            title: Some("Crew Chief"),
            distance_m: Some(5.0),
            ..TagInputs::default()
        };
        assert_eq!(
            compose_tag(&inputs, &TagToggles::default(), &TagColors::default()),
            compose_tag(&inputs, &TagToggles::default(), &TagColors::default()),
        );
    }

    /// The status line runs in the reference's order, a cloud says it is
    /// loading unless it is blocked, and the rez-state line comes last when
    /// asked for.
    #[test]
    fn statuses_loading_and_the_rez_line() {
        let record = custom_record();
        let cloud = TagInputs {
            record: Some(&record),
            is_away: true,
            is_typing: true,
            is_editing_appearance: true,
            rez_status: Some(RezStatus::MissingParts),
            ..TagInputs::default()
        };
        let toggles = TagToggles {
            show_rez_state: true,
            ..TagToggles::default()
        };
        assert_eq!(
            texts(&compose_tag(&cloud, &toggles, &TagColors::default())),
            vec![
                "Away, (Editing Appearance), Loading..., Typing",
                "Shiny Name",
                "avatar.tester",
                "missing parts",
            ],
        );
        let blocked = TagInputs {
            is_muted: true,
            is_typing: false,
            is_editing_appearance: false,
            ..cloud
        };
        assert_eq!(
            texts(&compose_tag(
                &blocked,
                &TagToggles::default(),
                &TagColors::default()
            )),
            vec!["Away, Blocked", "Shiny Name", "avatar.tester"],
            "a blocked cloud is not announced as loading, and the rez line is off by default"
        );
    }

    /// Hiding your own group title hides it on your tag only.
    #[test]
    fn the_own_title_can_be_hidden() {
        let record = custom_record();
        let toggles = TagToggles {
            hide_own_group_title: true,
            ..TagToggles::default()
        };
        let own = TagInputs {
            record: Some(&record),
            title: Some("Crew Chief"),
            is_self: true,
            ..TagInputs::default()
        };
        assert_eq!(
            texts(&compose_tag(&own, &toggles, &TagColors::default())),
            vec!["Shiny Name", "avatar.tester"],
        );
        let other = TagInputs {
            is_self: false,
            ..own
        };
        assert_eq!(
            texts(&compose_tag(&other, &toggles, &TagColors::default())),
            vec!["Crew Chief", "Shiny Name", "avatar.tester"],
        );
    }

    /// A client tag names the viewer after the name and colours the tag where
    /// nothing the user picked does; a contact set's colour beats it, and a
    /// minimap mark beats everything, friends included.
    #[test]
    fn client_tags_contact_sets_and_marks_colour_in_order() {
        let record = custom_record();
        let viewer_color = Color::srgb(0.0, 1.0, 0.0);
        let set_color = Color::srgb(0.5, 0.0, 0.5);
        let mark_color = Color::srgb(1.0, 0.5, 0.0);
        let tagged = TagInputs {
            record: Some(&record),
            client_tag: Some(ClientTag {
                name: Some("Kokua".to_owned()),
                color: Some(viewer_color),
            }),
            ..TagInputs::default()
        };
        let content = compose_tag(&tagged, &TagToggles::default(), &TagColors::default());
        assert_eq!(texts(&content), vec!["Shiny Name (Kokua)", "avatar.tester"]);
        assert_eq!(content.base_color, viewer_color);

        let in_a_set = TagInputs {
            contact_set_color: Some(set_color),
            ..tagged.clone()
        };
        assert_eq!(
            compose_tag(&in_a_set, &TagToggles::default(), &TagColors::default()).base_color,
            set_color
        );

        let marked_friend = TagInputs {
            is_friend: true,
            mark_color: Some(mark_color),
            ..in_a_set
        };
        assert_eq!(
            compose_tag(
                &marked_friend,
                &TagToggles::default(),
                &TagColors::default()
            )
            .base_color,
            mark_color
        );

        // A distance tint takes over from a client tag's colour, but never
        // from a colour the user picked.
        let by_distance = TagToggles {
            color_by_distance: true,
            ..TagToggles::default()
        };
        let far_tagged = TagInputs {
            distance_m: Some(50.0),
            ..tagged
        };
        assert_eq!(
            compose_tag(&far_tagged, &by_distance, &TagColors::default()).base_color,
            DISTANCE_SHOUT_COLOR
        );
        let far_in_a_set = TagInputs {
            contact_set_color: Some(set_color),
            ..far_tagged
        };
        assert_eq!(
            compose_tag(&far_in_a_set, &by_distance, &TagColors::default()).base_color,
            set_color
        );
    }

    /// The lines a tag cuts with an ellipsis rather than wrap: the title and
    /// the names, which the reference adds with `use_ellipses`.
    #[test]
    fn titles_and_names_cut_rather_than_wrap() {
        let record = custom_record();
        let inputs = TagInputs {
            record: Some(&record),
            title: Some("Crew Chief"),
            is_away: true,
            distance_m: Some(5.0),
            ..TagInputs::default()
        };
        let content = compose_tag(&inputs, &TagToggles::default(), &TagColors::default());
        let overflow: Vec<TagLineOverflow> =
            content.lines.iter().map(|line| line.overflow).collect();
        assert_eq!(
            overflow,
            vec![
                TagLineOverflow::Wrap,
                TagLineOverflow::Ellipsis,
                TagLineOverflow::Ellipsis,
                TagLineOverflow::Ellipsis,
                TagLineOverflow::Wrap,
            ]
        );
    }
}
