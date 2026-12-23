//! What colours a resident's chat text on the chat surfaces of this crate and
//! the Conversations window: the shared chain of
//! [`sl_viewer_world_api::resident_chat_color`] (friend, blocked, Linden, a
//! filed non-friend toned down, a contact set's colour), fed from the live
//! friends, mute list, contact-set tints and RLV `@shownames`.

use bevy::prelude::*;

use crate::settings::ViewerSettings;
use crate::social::{FriendsModel, MuteModel};
use crate::world_api::rlv_display::RlvDisplayFilter;
use crate::world_api::{AvatarState, ChatPalette, ChatSpeaker, ChatTints, resident_chat_color};
use sl_client_bevy::AgentKey;

/// The facts the chat colour chain reads about a speaker, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
pub struct ChatColorFacts<'w, 's> {
    /// The friend roster.
    friends: Option<Res<'w, FriendsModel>>,
    /// The mute list.
    mutes: Option<Res<'w, MuteModel>>,
    /// What the contact sets say about chat colours.
    tints: Option<Res<'w, ChatTints>>,
    /// The name cache, for who is a Linden.
    avatars: Option<Res<'w, AvatarState>>,
    /// What RLV's `@shownames` hides.
    display: RlvDisplayFilter<'w, 's>,
}

impl core::fmt::Debug for ChatColorFacts<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ChatColorFacts").finish_non_exhaustive()
    }
}

impl ChatColorFacts<'_, '_> {
    /// Whether any input of the chain changed since this system last ran — a
    /// surface that colours its lines once has to colour them again.
    #[must_use]
    pub fn is_changed(&self) -> bool {
        self.friends.as_ref().is_some_and(DetectChanges::is_changed)
            || self.mutes.as_ref().is_some_and(DetectChanges::is_changed)
            || self.tints.as_ref().is_some_and(DetectChanges::is_changed)
            || self.display.is_changed()
    }

    /// The colour `agent`'s line takes on a surface whose colour for other
    /// residents is the skin setting `base`; `im` for an IM tab's lines.
    #[must_use]
    pub fn resident(
        &self,
        settings: Option<&ViewerSettings>,
        base: &str,
        agent: AgentKey,
        im: bool,
    ) -> Color {
        let speaker = ChatSpeaker {
            is_friend: self
                .friends
                .as_ref()
                .is_some_and(|friends| friends.is_friend(agent)),
            is_muted: self
                .mutes
                .as_ref()
                .is_some_and(|mutes| mutes.is_muted(agent.uuid())),
            is_linden: self
                .avatars
                .as_ref()
                .and_then(|avatars| avatars.name_of(agent))
                .is_some_and(crate::world_api::rlv_gate::is_linden_name),
            names_hidden: !self.display.can_show_name(agent.uuid()),
            im,
        };
        resident_chat_color(
            palette(settings, base),
            self.tints.as_deref(),
            agent,
            speaker,
        )
    }
}

/// The skin palette the chain picks from, on a surface whose colour for other
/// residents is the setting `base`.
#[must_use]
pub fn palette(settings: Option<&ViewerSettings>, base: &str) -> ChatPalette {
    use crate::skin_colors::{
        SETTING_CHAT_FRIENDS, SETTING_CHAT_LINDEN, SETTING_CHAT_MUTED, setting_color,
    };
    ChatPalette {
        base: setting_color(settings, base),
        friend: setting_color(settings, SETTING_CHAT_FRIENDS),
        muted: setting_color(settings, SETTING_CHAT_MUTED),
        linden: setting_color(settings, SETTING_CHAT_LINDEN),
    }
}
