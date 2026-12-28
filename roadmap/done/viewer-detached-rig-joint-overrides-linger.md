---
id: viewer-detached-rig-joint-overrides-linger
title: A detached rigged mesh's joint overrides stay on the avatar
topic: viewer
status: done
origin: viewer-avatar-skeleton-recovery (2026-12-28)
refs: [viewer-avatar-skeleton-recovery]
---

Context: [context/viewer.md](../context/viewer.md).

`AvatarState::joint_overrides` keys each avatar's overrides by mesh asset and
drops them only when the avatar despawns; `forget_object` leaves them alone.
So taking off a mesh body or head whose rig moves joints keeps its overrides
on the skeleton until the avatar leaves, or until a Reset skeleton prunes them
to the still-worn meshes.

The reference removes them when the attachment goes
(`LLVOAvatar::removeAttachmentOverridesForObject` from
`LLVOAvatar::detachObject`). Do the same: when a worn object with a rigged
mesh is forgotten, drop the overrides of its mesh unless another worn object
uses the same mesh, mark the appearance dirty and bump the pose inputs
(`AvatarState::retain_joint_overrides` already does the last two).

## Done (2026-12-28)

- `AvatarState` now remembers which worn object bound which rigged mesh to
  which avatar (`rigged_objects`, filled by the new
  `bind_worn_rigged_mesh`, which `apply_rigged_attachments` calls in place of
  the separate override and worn-mesh records).
- `forget_object` releases the object's mesh: its overrides and its entry in
  the avatar-state dump's worn-mesh set go unless another worn object still
  binds the same mesh (pieces of one mesh body can share an asset), and the
  avatar is marked appearance-dirty with the pose inputs bumped.
- An object rebinding a different mesh releases the old one first.
- A worn object's copy arriving in a region crossed into takes over the link
  of the copy left behind (`track_object`, on the copy's first sighting), so
  the retirement of the old copy, which the session announces after the
  arrival, does not drop the overrides until the new copy binds.
- The links go with the avatar on a despawn and wholesale on a purge, like
  the rest of the scoped-id bookkeeping.

Unit tests cover a detach, a mesh shared by two pieces, a rebind to another
mesh and a crossing's hand-over. Not checked live. Found and filed: the same
gap on an animated object's control avatar
([[viewer-animesh-removed-rig-joint-overrides-linger]]).
