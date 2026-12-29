//! The client-side spin of prims a script set turning with `llTargetOmega`.
//!
//! The simulator does not turn such a prim: it only states the angular velocity in
//! the object update, and every viewer turns its own copy. This is the reference
//! viewer's `LLViewerObject::applyAngularVelocity`, for everything but a physical
//! root, whose spin is part of its dead-reckoning
//! ([`crate::physics`]). The object ingest path keeps an [`ObjectSpin`] on every
//! object that spins; [`drive_object_spin`] turns them.
//!
//! Only the entity's own [`Transform`] is turned, so a spinning root carries its
//! linkset and whoever sits on it, a spinning child turns within its linkset, and a
//! worn prim turns on its attachment point.
//!
//! A selected object does not spin, as in the reference viewer. There it keeps the
//! angle it had reached; here it goes back to its authored rotation, because that
//! is the one the build tools show, place their handles by and send.

use std::collections::HashSet;

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use sl_viewer_kit::coords::sl_to_bevy_rotation;
use sl_viewer_world_api::{ObjectSpin, SelectionSet};
use sl_viewer_world_objects::objects::{ObjectSlMotion, SceneObject};

use crate::physics::RegionTimeDilation;

/// Turn every spinning object on by one frame, slowed by its region's time
/// dilation, or hold it at its authored rotation while it or its linkset's root is
/// selected.
///
/// The authored rotation comes from [`ObjectSlMotion`], which an edit's local echo
/// writes as well as an update, so a prim let go after a rotation spins on from the
/// new one.
pub(crate) fn drive_object_spin(
    time: Res<Time>,
    dilations: Res<RegionTimeDilation>,
    selection: Res<SelectionSet>,
    scene: Query<&SceneObject>,
    mut spinners: Query<(
        &mut ObjectSpin,
        &SceneObject,
        &ObjectSlMotion,
        Option<&ChildOf>,
        &mut Transform,
    )>,
) {
    let dt_raw = time.delta_secs();
    for (mut spin, object, motion, parent, mut transform) in &mut spinners {
        let selected = selection.is_selected(object.scoped_id)
            || parent
                .and_then(|parent| scene.get(parent.parent()).ok())
                .is_some_and(|root| selection.is_selected(root.scoped_id));
        if selected && !spin.rewind() {
            // Held already: the transform is the build tools' to write.
            continue;
        }
        let dt = if selected {
            0.0
        } else {
            dilations.speed_factor(spin.region_handle()) * dt_raw
        };
        let rotation = spin.spin(&motion.rotation, dt);
        // A root stands in the scene, so it takes the basis change; anything else
        // turns in its parent's frame.
        transform.rotation = if motion.is_root {
            sl_to_bevy_rotation().mul_quat(rotation)
        } else {
            rotation
        };
    }
}

/// Which objects move because a spin turns them: a spinning object itself, and
/// every child of a spinning root.
#[derive(SystemParam)]
pub(crate) struct SpinningLinksets<'w, 's> {
    /// The spinning objects, with what hangs off them.
    spinners: Query<'w, 's, (Entity, Option<&'static Children>), With<ObjectSpin>>,
    /// The parent of each entity.
    parents: Query<'w, 's, &'static ChildOf>,
}

impl SpinningLinksets<'_, '_> {
    /// Whether a spin moves `entity`.
    pub(crate) fn moves(&self, entity: Entity) -> bool {
        self.spinners.contains(entity)
            || self
                .parents
                .get(entity)
                .is_ok_and(|parent| self.spinners.contains(parent.parent()))
    }

    /// Every entity a spin moves, once each. Other children of a spinning object
    /// (its geometry holder) are among them.
    pub(crate) fn moved(&self) -> HashSet<Entity> {
        self.spinners
            .iter()
            .flat_map(|(entity, children)| {
                core::iter::once(entity).chain(children.into_iter().flatten().copied())
            })
            .collect()
    }
}

#[cfg(test)]
mod tests;
