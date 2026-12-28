---
id: viewer-detached-rig-joint-overrides-linger
title: A detached rigged mesh's joint overrides stay on the avatar
topic: viewer
status: bugs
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
