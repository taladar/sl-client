//! Viewer-side poses of avatars moved with the build tools, between the edit
//! tools that set them and the avatar layer that draws them.
//!
//! The reference's `AllowSelectAvatar` debug switch (Advanced ▸ Avatar ▸
//! Character Tests ▸ Allow Select Avatar) lets the select tool pick an avatar
//! and the move / rotate manipulators place it. The move is the viewer's own:
//! no grid moves an avatar for an object update, and the grid keeps streaming
//! where the avatar really is. So the reference holds the edited pose against
//! those updates (`LLSelectMgr::overrideObjectUpdates` while the avatar is
//! selected, `overrideAvatarUpdates` and its `mAvatarOverridesMap` once it is
//! not), until the switch goes off or the avatar leaves.
//!
//! `sl-viewer-edit` records the edited poses in [`AvatarPoseOverrides`]; the
//! avatar dead-reckoner in `sl-viewer-world-view` draws each overridden avatar
//! there in place of where the grid says it is.

use std::collections::HashMap;

use bevy::prelude::*;
use sl_client_bevy::{AgentKey, Rotation, ScopedObjectId, Vector};

/// `AllowSelectAvatar` (not saved, as the reference's `Persist` 0): whether
/// the build tools may select, move and turn avatars. Declared by
/// `sl-viewer-edit`.
pub const SETTING_ALLOW_SELECT_AVATAR: &str = "AllowSelectAvatar";

/// One avatar's edited pose: the reference's `AvatarPositionOverride`.
#[derive(Debug, Clone, PartialEq)]
pub struct AvatarPoseOverride {
    /// The avatar's object, in the region it was edited in.
    pub scoped: ScopedObjectId,
    /// Where it was put, region-local metres (Second Life frame); `None` until
    /// it is moved, only turned.
    pub position: Option<Vector>,
    /// How it was turned; `None` until it is turned, and always for the own
    /// avatar, whose facing is the heading the movement controls hold.
    pub rotation: Option<Rotation>,
}

/// The edited poses, by avatar (see the module documentation).
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct AvatarPoseOverrides(HashMap<AgentKey, AvatarPoseOverride>);

impl AvatarPoseOverrides {
    /// Hold `agent` (whose object is `scoped`) at `position`.
    pub fn set_position(&mut self, agent: AgentKey, scoped: ScopedObjectId, position: Vector) {
        self.entry(agent, scoped).position = Some(position);
    }

    /// Hold `agent` (whose object is `scoped`) turned to `rotation`.
    pub fn set_rotation(&mut self, agent: AgentKey, scoped: ScopedObjectId, rotation: Rotation) {
        self.entry(agent, scoped).rotation = Some(rotation);
    }

    /// The override of `agent`, created empty for `scoped` when it has none,
    /// and moved to `scoped` when the avatar arrived under another id.
    fn entry(&mut self, agent: AgentKey, scoped: ScopedObjectId) -> &mut AvatarPoseOverride {
        let entry = self.0.entry(agent).or_insert(AvatarPoseOverride {
            scoped,
            position: None,
            rotation: None,
        });
        entry.scoped = scoped;
        entry
    }

    /// The override of `agent`, if it is held.
    #[must_use]
    pub fn get(&self, agent: AgentKey) -> Option<&AvatarPoseOverride> {
        self.0.get(&agent)
    }

    /// Let `agent` go back to where the grid says it is.
    pub fn remove(&mut self, agent: AgentKey) -> Option<AvatarPoseOverride> {
        self.0.remove(&agent)
    }

    /// Keep only the overrides `keep` accepts.
    pub fn retain(&mut self, mut keep: impl FnMut(AgentKey, &AvatarPoseOverride) -> bool) {
        self.0.retain(|agent, held| keep(*agent, held));
    }

    /// Whether no avatar is held.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Every held avatar and its override.
    pub fn iter(&self) -> impl Iterator<Item = (AgentKey, &AvatarPoseOverride)> {
        self.0.iter().map(|(agent, held)| (*agent, held))
    }
}

#[cfg(test)]
mod tests {
    use super::{AvatarPoseOverride, AvatarPoseOverrides};
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{
        AgentKey, CircuitId, RegionLocalObjectId, Rotation, ScopedObjectId, Uuid, Vector,
    };

    /// A scoped object id on one fixed circuit.
    fn scoped(id: u32) -> ScopedObjectId {
        ScopedObjectId {
            circuit: CircuitId::new(1),
            id: RegionLocalObjectId(id),
        }
    }

    /// A move and a turn of one avatar make one override, which follows the
    /// avatar to a new object id, and removing it lets it go.
    #[test]
    fn a_move_and_a_turn_make_one_override() {
        let agent = AgentKey::from(Uuid::from_u128(7));
        let mut overrides = AvatarPoseOverrides::default();
        assert!(overrides.is_empty());
        overrides.set_position(
            agent,
            scoped(1),
            Vector {
                x: 1.0,
                y: 2.0,
                z: 3.0,
            },
        );
        overrides.set_rotation(
            agent,
            scoped(2),
            Rotation {
                x: 0.0,
                y: 0.0,
                z: 1.0,
                s: 0.0,
            },
        );
        assert_eq!(
            overrides.get(agent),
            Some(&AvatarPoseOverride {
                scoped: scoped(2),
                position: Some(Vector {
                    x: 1.0,
                    y: 2.0,
                    z: 3.0,
                }),
                rotation: Some(Rotation {
                    x: 0.0,
                    y: 0.0,
                    z: 1.0,
                    s: 0.0,
                }),
            })
        );
        assert_eq!(overrides.iter().count(), 1);
        assert!(overrides.remove(agent).is_some());
        assert!(overrides.get(agent).is_none());
    }
}
