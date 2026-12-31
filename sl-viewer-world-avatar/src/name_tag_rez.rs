//! How far an avatar has **rezzed**, for its name tag: the `Loading...` status a
//! cloud shows, and the rez-state debug line (`NameTagDebugAVRezState`) — the
//! reference's `LLVOAvatar::getRezzedStatus` and `getHasMissingParts`.
//!
//! The reference's five states, in the order an avatar passes through them:
//!
//! | State | Reference test |
//! | --- | --- |
//! | missing parts | no shape yet, or the head, upper or lower bake undefined |
//! | gray | the bakes are defined, but the body is not textured yet |
//! | downloading baked | textured, but a bake is not at full resolution |
//! | loading attachments | fully baked, but fewer attachments worn than the sim listed |
//! | full | everything there |
//!
//! Here "no shape" is "no appearance applied yet" (the avatar layer has no
//! deformation for it), "textured" is "every visible bake has decoded and been
//! draped", and the attachment count is the worn, non-HUD linksets the render
//! cost counts against the non-HUD entries of the latest appearance's
//! attachment block. A grid that sends no attachment block (OpenSim) never
//! reports the attachments short.

use bevy::prelude::*;
use std::collections::HashMap;

use sl_client_bevy::{AgentKey, SlEvent, SlSessionEvent, avatar_texture};
use sl_viewer_world_api::{AvatarState, DecodedTextures, is_hud_point};

/// Show the rez-state line on every tag (the reference's
/// `NameTagDebugAVRezState`, a debug setting that is not saved).
pub const SETTING_SHOW_REZ_STATE: &str = "NameTagDebugAVRezState";

/// The bakes whose absence makes an avatar a cloud (`getHasMissingParts`).
const ESSENTIAL_BAKES: [usize; 3] = [
    avatar_texture::HEAD_BAKED,
    avatar_texture::UPPER_BAKED,
    avatar_texture::LOWER_BAKED,
];

/// How far an avatar has rezzed (`getRezzedStatus`), in the order an avatar
/// passes through the states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RezStatus {
    /// No shape, or an essential bake undefined: a cloud.
    MissingParts,
    /// Baked, but not textured yet.
    Gray,
    /// Textured, with a bake still below full resolution.
    DownloadingBaked,
    /// Fully baked, with attachments still to arrive.
    LoadingAttachments,
    /// Everything there.
    Full,
}

impl RezStatus {
    /// The reference's wording for the debug line (`rezStatusToString`).
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::MissingParts => "missing parts",
            Self::Gray => "gray",
            Self::DownloadingBaked => "downloading baked",
            Self::LoadingAttachments => "loading attachments",
            Self::Full => "full",
        }
    }
}

/// The facts [`rez_status`] decides from, gathered for one avatar.
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is one of the reference's independent rez tests"
)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct RezFacts {
    /// Whether an appearance has been applied (the avatar has a shape).
    pub(crate) has_shape: bool,
    /// Whether the head, upper and lower bakes are all defined.
    pub(crate) essential_bakes_defined: bool,
    /// Whether every visible bake has decoded and been draped.
    pub(crate) textured: bool,
    /// Whether every visible bake has decoded at full resolution.
    pub(crate) bakes_at_full_resolution: bool,
    /// The worn, non-HUD attachment linksets the viewer has.
    pub(crate) attachments_worn: usize,
    /// The non-HUD attachments the latest appearance listed, if it listed any.
    pub(crate) attachments_listed: Option<usize>,
}

/// The rez state the facts make (`getRezzedStatus`).
pub(crate) fn rez_status(facts: &RezFacts) -> RezStatus {
    if !facts.has_shape || !facts.essential_bakes_defined {
        return RezStatus::MissingParts;
    }
    if !facts.textured {
        return RezStatus::Gray;
    }
    if !facts.bakes_at_full_resolution {
        return RezStatus::DownloadingBaked;
    }
    if facts
        .attachments_listed
        .is_some_and(|listed| facts.attachments_worn < listed)
    {
        return RezStatus::LoadingAttachments;
    }
    RezStatus::Full
}

/// Gather `agent`'s rez facts from the avatar model and the decoded textures,
/// with the attachment counts the caller already has.
///
/// `composited` says whether this viewer has composited the bake of a slot
/// itself, which only the own avatar's can be: OpenSim sends a new appearance
/// to the others alone, so the bakes this viewer made and published never come
/// back in one. The reference counts the own avatar's local textures likewise.
pub(crate) fn rez_facts(
    agent: AgentKey,
    avatars: &AvatarState,
    decoded: Option<&DecodedTextures>,
    composited: impl Fn(usize) -> bool,
    attachments_worn: usize,
    attachments_listed: Option<usize>,
) -> RezFacts {
    let bakes = avatars.baked_textures.get(&agent);
    let invisible = avatars.invisible_regions.get(&agent);
    // A region baked invisible is defined too: the reference's
    // `isTextureDefined` only rejects the default and grey placeholders.
    let essential_bakes_defined = ESSENTIAL_BAKES.iter().all(|slot| {
        bakes.is_some_and(|bakes| bakes.contains_key(slot))
            || invisible.is_some_and(|invisible| invisible.contains(slot))
            || composited(*slot)
    });
    // Each visible bake's decoded discard level, `None` while undecoded.
    let decoded_levels = || {
        bakes
            .into_iter()
            .flat_map(|bakes| bakes.values())
            .map(|id| {
                decoded
                    .and_then(|decoded| decoded.get(*id))
                    .map(|image| image.discard_level.get())
            })
    };
    RezFacts {
        has_shape: avatars.deformations(agent).is_some(),
        essential_bakes_defined,
        textured: decoded_levels().all(|level| level.is_some())
            && !avatars.bake_dirty.contains(&agent),
        bakes_at_full_resolution: decoded_levels().all(|level| level == Some(0)),
        attachments_worn,
        attachments_listed,
    }
}

/// The non-HUD attachments each avatar's latest appearance listed — the
/// reference's `mSimAttachments`, which the rez state compares the worn count
/// against.
#[derive(Resource, Debug, Default)]
pub struct ListedAttachments {
    /// The count per avatar, for appearances that carried an attachment block.
    counts: HashMap<AgentKey, usize>,
}

impl ListedAttachments {
    /// How many non-HUD attachments `agent`'s latest appearance listed, if it
    /// listed any.
    #[must_use]
    pub fn listed(&self, agent: AgentKey) -> Option<usize> {
        self.counts.get(&agent).copied()
    }
}

/// Record the non-HUD attachment count of every appearance that lists its
/// attachments, and forget the avatars the viewer no longer tracks.
pub fn ingest_listed_attachments(
    mut events: MessageReader<SlEvent>,
    mut listed: ResMut<ListedAttachments>,
    avatars: Res<AvatarState>,
) {
    for event in events.read() {
        if let SlSessionEvent::AvatarAppearance(appearance) = &event.0 {
            if appearance.attachments.is_empty() {
                continue;
            }
            let count = appearance
                .attachments
                .iter()
                .filter(|attachment| !is_hud_point(attachment.attachment_point))
                .count();
            if listed.counts.get(&appearance.avatar_id) != Some(&count) {
                let _previous = listed.counts.insert(appearance.avatar_id, count);
            }
        }
    }
    if avatars.is_changed()
        && listed
            .counts
            .keys()
            .any(|agent| !avatars.objects.contains_key(agent))
    {
        listed
            .counts
            .retain(|agent, _count| avatars.objects.contains_key(agent));
    }
}

#[cfg(test)]
mod tests {
    use super::{ESSENTIAL_BAKES, RezFacts, RezStatus, rez_facts, rez_status};
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{AgentKey, Uuid, avatar_texture};
    use sl_viewer_world_api::AvatarState;

    /// Bakes this viewer composited itself count as defined, though no
    /// appearance names them; one essential region short is still a cloud.
    #[test]
    fn a_composited_bake_is_defined() {
        let agent = AgentKey::from(Uuid::from_u128(0x0a));
        let avatars = AvatarState::default();
        let defined = |composited: &dyn Fn(usize) -> bool| {
            rez_facts(agent, &avatars, None, composited, 0, None).essential_bakes_defined
        };
        assert!(!defined(&|_slot| false));
        assert!(defined(&|slot| ESSENTIAL_BAKES.contains(&slot)));
        assert!(!defined(&|slot| slot != avatar_texture::HEAD_BAKED));
    }

    /// Facts of a fully rezzed avatar.
    fn full() -> RezFacts {
        RezFacts {
            has_shape: true,
            essential_bakes_defined: true,
            textured: true,
            bakes_at_full_resolution: true,
            attachments_worn: 3,
            attachments_listed: Some(3),
        }
    }

    /// Each missing fact lands on the state the reference reports, earliest
    /// first.
    #[test]
    fn the_states_follow_the_reference_order() {
        assert_eq!(rez_status(&full()), RezStatus::Full);
        assert_eq!(
            rez_status(&RezFacts {
                attachments_worn: 2,
                ..full()
            }),
            RezStatus::LoadingAttachments
        );
        assert_eq!(
            rez_status(&RezFacts {
                attachments_listed: None,
                attachments_worn: 0,
                ..full()
            }),
            RezStatus::Full,
            "a grid that lists no attachments never reports them short"
        );
        assert_eq!(
            rez_status(&RezFacts {
                bakes_at_full_resolution: false,
                attachments_worn: 0,
                ..full()
            }),
            RezStatus::DownloadingBaked
        );
        assert_eq!(
            rez_status(&RezFacts {
                textured: false,
                bakes_at_full_resolution: false,
                ..full()
            }),
            RezStatus::Gray
        );
        assert_eq!(
            rez_status(&RezFacts {
                essential_bakes_defined: false,
                ..full()
            }),
            RezStatus::MissingParts
        );
        assert_eq!(
            rez_status(&RezFacts {
                has_shape: false,
                ..full()
            }),
            RezStatus::MissingParts
        );
    }

    /// The debug line reads as the reference's `rezStatusToString`.
    #[test]
    fn the_labels_are_the_references() {
        assert_eq!(
            [
                RezStatus::MissingParts,
                RezStatus::Gray,
                RezStatus::DownloadingBaked,
                RezStatus::LoadingAttachments,
                RezStatus::Full,
            ]
            .map(RezStatus::label),
            [
                "missing parts",
                "gray",
                "downloading baked",
                "loading attachments",
                "full"
            ]
        );
    }
}
