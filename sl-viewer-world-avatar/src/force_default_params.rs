//! **Force Params to Default**: Develop ▸ Avatar's reset of our own avatar's
//! shape to every visual parameter's default (the reference's
//! `handle_force_params_to_default`: `clearVisualParamWeights` and
//! `updateVisualParams` on the own avatar).
//!
//! It is local, as in the reference: nothing goes to the grid, so the next
//! appearance the grid sends, or the next change to what we wear, puts the
//! real shape back.

use bevy::prelude::*;
use sl_client_bevy::SlIdentity;
use sl_viewer_kit::avatar_assets::AvatarAssetLibrary;
use sl_viewer_world_api::AvatarState;

/// Put our own avatar's visual parameters back to their defaults.
#[derive(Message, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ForceOwnParamsToDefault;

/// Carry out this frame's requests: our own cached appearance becomes the
/// all-default one, and the body is re-shaped from it.
pub(crate) fn force_own_params_to_default(
    mut requests: MessageReader<ForceOwnParamsToDefault>,
    identity: Res<SlIdentity>,
    library: Option<Res<AvatarAssetLibrary>>,
    mut state: ResMut<AvatarState>,
) {
    if requests.read().count() == 0 {
        return;
    }
    let (Some(agent), Some(library)) = (identity.agent_id, library) else {
        warn!("Force Params to Default: no own avatar, or no avatar assets loaded");
        return;
    };
    let defaults = library.params().encode_appearance(|_id| None);
    let _previous = state.appearances.insert(agent, defaults);
    state.appearance_dirty.insert(agent);
    info!("our own avatar's visual parameters are at their defaults (until the next appearance)");
}
