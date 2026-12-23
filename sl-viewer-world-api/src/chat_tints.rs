//! The colour a resident's chat text takes — one chain for every chat surface:
//! the nearby-chat overlay, the Conversations transcript, the IM tabs and the
//! chat bubbles over the avatars.
//!
//! The reference decides it in `LLViewerChat::getChatColor` (and, for a bubble,
//! `LLVOAvatar::idleUpdateNameTagText`) through `LGGContactSets::colorize` and
//! `hasFriendColorThatShouldShow` (Firestorm's FIRE-1061):
//!
//! 1. the surface's own colour for other residents (`AgentChatColor`, or the
//!    IM colour on an IM tab);
//! 2. a friend's lines in the friends' colour (`FriendsChatColor`) — in nearby
//!    chat only while RLV's `@shownames` lets the user see who they are;
//! 3. otherwise, unless `@shownames` hides who they are, a blocked resident's
//!    lines in the blocked colour (`MutedChatColor`) and a Linden's in the
//!    Linden colour (`LindenChatColor`);
//! 4. a resident filed in a contact set without being a friend at 80 %
//!    opacity (`toneDownColor`);
//! 5. while the user colours chat by contact set (`FSContactSetsColorizeChat`)
//!    and may see who they are, their contact set's colour over all of that.
//!
//! The user's own lines are not run through it: they keep the own chat colour.
//!
//! The contact sets live in the people layer, above every chat surface, so it
//! publishes what they decide here ([`ChatTints`]), as it publishes the name
//! tags' colours in [`crate::NameTagTints`].

use bevy::prelude::*;
use std::collections::{HashMap, HashSet};
use std::ops::DerefMut;

use sl_client_bevy::AgentKey;

/// The opacity the reference gives a contact-set member who is not a friend
/// (`COLOR_DAMPENING`).
pub const NON_FRIEND_OPACITY: f32 = 0.8;

/// What the contact sets say about residents' chat colours.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct ChatTints {
    /// The contact-set colour each filed resident's chat takes — filled only
    /// while the user colours chat by contact set, and already at
    /// [`NON_FRIEND_OPACITY`] for one who is not a friend.
    contact_sets: HashMap<AgentKey, Color>,
    /// The residents filed in a contact set who are not friends.
    non_friends: HashSet<AgentKey>,
}

impl ChatTints {
    /// The contact-set colour `agent`'s chat takes, if any.
    #[must_use]
    pub fn contact_set(&self, agent: AgentKey) -> Option<Color> {
        self.contact_sets.get(&agent).copied()
    }

    /// Whether `agent` is filed in a contact set without being a friend.
    #[must_use]
    pub fn is_filed_non_friend(&self, agent: AgentKey) -> bool {
        self.non_friends.contains(&agent)
    }

    /// Replace what the contact sets say, touching nothing when it is the same
    /// (so a reader's change detection stays quiet).
    pub fn set(
        this: &mut impl DerefMut<Target = Self>,
        contact_sets: HashMap<AgentKey, Color>,
        non_friends: HashSet<AgentKey>,
    ) {
        if this.contact_sets != contact_sets || this.non_friends != non_friends {
            this.contact_sets = contact_sets;
            this.non_friends = non_friends;
        }
    }
}

/// The skin colours the chain picks from (the skin's `ChatColorOthers` or
/// `ChatColorIm`, `ChatColorFriends`, `ChatColorMuted` and `ChatColorLinden`,
/// which the caller reads: the skin palette sits in a layer beside this one).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChatPalette {
    /// The surface's colour for other residents' lines.
    pub base: Color,
    /// Friends' lines (`FriendsChatColor`).
    pub friend: Color,
    /// Blocked residents' lines (`MutedChatColor`).
    pub muted: Color,
    /// Lindens' lines (`LindenChatColor`).
    pub linden: Color,
}

/// Who spoke, as far as the colour cares.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is an independent fact about the speaker the reference's chain \
              tests in turn"
)]
pub struct ChatSpeaker {
    /// Whether they are a friend.
    pub is_friend: bool,
    /// Whether the user has blocked them.
    pub is_muted: bool,
    /// Whether they are a Linden.
    pub is_linden: bool,
    /// Whether RLV's `@shownames` hides who they are.
    pub names_hidden: bool,
    /// Whether the line is an IM's (an IM tab's friend colour ignores
    /// `@shownames`, as the reference's does).
    pub im: bool,
}

/// The colour `agent`'s line takes (see the module documentation for the
/// chain).
#[must_use]
pub fn resident_chat_color(
    palette: ChatPalette,
    tints: Option<&ChatTints>,
    agent: AgentKey,
    speaker: ChatSpeaker,
) -> Color {
    let mut color = if speaker.is_friend && (speaker.im || !speaker.names_hidden) {
        palette.friend
    } else if speaker.names_hidden {
        palette.base
    } else if speaker.is_muted {
        palette.muted
    } else if speaker.is_linden {
        palette.linden
    } else {
        palette.base
    };
    if speaker.names_hidden {
        return color;
    }
    if tints.is_some_and(|tints| tints.is_filed_non_friend(agent)) {
        color = color.with_alpha(NON_FRIEND_OPACITY);
    }
    tints
        .and_then(|tints| tints.contact_set(agent))
        .unwrap_or(color)
}

#[cfg(test)]
mod tests {
    use super::{ChatPalette, ChatSpeaker, ChatTints, NON_FRIEND_OPACITY, resident_chat_color};
    use bevy::prelude::*;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{AgentKey, Uuid};
    use std::collections::{HashMap, HashSet};

    /// A palette of four telling colours.
    const PALETTE: ChatPalette = ChatPalette {
        base: Color::WHITE,
        friend: Color::srgb(0.0, 1.0, 0.0),
        muted: Color::srgb(0.4, 0.4, 0.4),
        linden: Color::srgb(0.0, 0.5, 1.0),
    };

    /// The chain's order: friend, then (names shown) blocked, then Linden,
    /// else the surface's own colour; RLV's `@shownames` keeps a friend's
    /// colour only in an IM.
    #[test]
    fn the_chain_picks_in_the_reference_order() {
        let agent = AgentKey::from(Uuid::from_u128(1));
        let color = |speaker| resident_chat_color(PALETTE, None, agent, speaker);
        assert_eq!(color(ChatSpeaker::default()), PALETTE.base);
        let friend = ChatSpeaker {
            is_friend: true,
            is_linden: true,
            ..ChatSpeaker::default()
        };
        assert_eq!(color(friend), PALETTE.friend);
        let hidden_friend = ChatSpeaker {
            names_hidden: true,
            ..friend
        };
        assert_eq!(color(hidden_friend), PALETTE.base);
        assert_eq!(
            color(ChatSpeaker {
                im: true,
                ..hidden_friend
            }),
            PALETTE.friend
        );
        let muted_linden = ChatSpeaker {
            is_muted: true,
            is_linden: true,
            ..ChatSpeaker::default()
        };
        assert_eq!(color(muted_linden), PALETTE.muted);
        assert_eq!(
            color(ChatSpeaker {
                is_muted: false,
                ..muted_linden
            }),
            PALETTE.linden
        );
        assert_eq!(
            color(ChatSpeaker {
                names_hidden: true,
                ..muted_linden
            }),
            PALETTE.base
        );
    }

    /// A filed non-friend is toned down, and a contact set's colour wins over
    /// everything — but neither applies to someone RLV hides.
    #[test]
    fn contact_sets_tone_down_and_colour_unless_names_are_hidden() {
        let filed = AgentKey::from(Uuid::from_u128(1));
        let coloured = AgentKey::from(Uuid::from_u128(2));
        let set_color = Color::srgb(1.0, 0.0, 1.0);
        let mut tints = ChatTints::default();
        ChatTints::set(
            &mut &mut tints,
            HashMap::from([(coloured, set_color)]),
            HashSet::from([filed]),
        );
        let color = |agent, speaker| resident_chat_color(PALETTE, Some(&tints), agent, speaker);
        assert_eq!(
            color(filed, ChatSpeaker::default()),
            PALETTE.base.with_alpha(NON_FRIEND_OPACITY)
        );
        assert_eq!(color(coloured, ChatSpeaker::default()), set_color);
        let hidden = ChatSpeaker {
            names_hidden: true,
            ..ChatSpeaker::default()
        };
        assert_eq!(color(filed, hidden), PALETTE.base);
        assert_eq!(color(coloured, hidden), PALETTE.base);
    }
}
