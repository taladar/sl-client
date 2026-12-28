//! **Force Appearance Update (Rebake)**: Avatar Health's Ctrl+Alt+R, the
//! reference's `handle_rebake_textures`.
//!
//! Every way our own avatar's look is made is started again:
//!
//! - the **client-side composite** this viewer drapes over its own body is
//!   thrown away and built afresh from the worn layers
//!   ([`OwnLocalBake::invalidate`]);
//! - on a grid that takes **uploaded bakes** (OpenSim), every slot is baked
//!   and uploaded again, past the region's bake cache, and the appearance
//!   published with them (`OwnBakePublish::restart`) —
//!   `forceBakeAllTextures(true)`;
//! - on a grid that **bakes centrally** (Second Life), the grid is asked to
//!   bake again, after the Current Outfit Folder version is bumped where the
//!   grid offers that (`ServerBakeState::force_rebake`) —
//!   `syncCofVersionAndRefresh` / `requestServerAppearanceUpdate`;
//! - our own **baked textures are fetched again** (the reference's
//!   `avatar_tex_refresh`, through [`RefetchAvatarTextures`]).
//!
//! The reference also resets the avatar's mesh levels of detail
//! (`reset_mesh_lod`). This viewer draws the base body at one level only, and
//! the worn meshes' reset is the pies' separate Reset ▸ Mesh LOD
//! ([`crate::skeleton_reset::ResetMeshLod`]), which a rebake does not send.

use bevy::prelude::*;
use sl_client_bevy::{SlCommand, SlIdentity};

use crate::appearance::ServerBakeState;
use crate::avatars::{OwnLocalBake, RefetchAvatarTextures};
use crate::bake_publish::OwnBakePublish;

/// Rebake our own avatar (the menu item and its accelerator).
#[derive(Message, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RebakeOwnAvatar;

/// Carry out this frame's rebake requests.
pub(crate) fn rebake_own_avatar(
    mut requests: MessageReader<RebakeOwnAvatar>,
    identity: Res<SlIdentity>,
    mut local: ResMut<OwnLocalBake>,
    mut publish: ResMut<OwnBakePublish>,
    mut server: ResMut<ServerBakeState>,
    mut writer: MessageWriter<SlCommand>,
    mut refetch: MessageWriter<RefetchAvatarTextures>,
) {
    if requests.read().count() == 0 {
        return;
    }
    local.invalidate();
    let uploads = publish.restart();
    let central = server.force_rebake(&mut writer);
    if let Some(agent) = identity.agent_id {
        refetch.write(RefetchAvatarTextures { agent });
    }
    info!(
        "rebaking our own avatar (uploading bakes: {uploads}, asking the grid to bake: {central})"
    );
}

#[cfg(test)]
mod tests {
    use super::{RebakeOwnAvatar, rebake_own_avatar};
    use crate::appearance::ServerBakeState;
    use crate::avatars::{OwnLocalBake, RefetchAvatarTextures};
    use crate::bake_publish::OwnBakePublish;
    use bevy::ecs::message::Messages;
    use bevy::ecs::system::RunSystemOnce as _;
    use bevy::prelude::World;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{AgentKey, SlCommand, SlIdentity, Uuid};

    /// A rebake with no session refetches our own bakes and sends nothing to
    /// a grid that has offered neither way of baking.
    #[test]
    fn a_rebake_refetches_our_own_bakes() -> Result<(), String> {
        let own = AgentKey::from(Uuid::from_u128(0x0a));
        let mut world = World::new();
        world.insert_resource(SlIdentity {
            agent_id: Some(own),
            ..SlIdentity::default()
        });
        world.init_resource::<OwnLocalBake>();
        world.init_resource::<OwnBakePublish>();
        world.init_resource::<ServerBakeState>();
        world.init_resource::<Messages<RebakeOwnAvatar>>();
        world.init_resource::<Messages<SlCommand>>();
        world.init_resource::<Messages<RefetchAvatarTextures>>();
        world.write_message(RebakeOwnAvatar);
        world
            .run_system_once(rebake_own_avatar)
            .map_err(|error| error.to_string())?;
        let refetched: Vec<AgentKey> = world
            .resource_mut::<Messages<RefetchAvatarTextures>>()
            .drain()
            .map(|request| request.agent)
            .collect();
        assert_eq!(refetched, vec![own]);
        assert_eq!(
            world.resource_mut::<Messages<SlCommand>>().drain().count(),
            0
        );
        Ok(())
    }
}
