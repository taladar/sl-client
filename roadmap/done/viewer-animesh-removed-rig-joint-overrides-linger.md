---
id: viewer-animesh-removed-rig-joint-overrides-linger
title: A rigged prim leaving an animesh keeps its joint overrides on it
topic: viewer
status: done
origin: viewer-detached-rig-joint-overrides-linger (2026-12-28)
refs: [viewer-detached-rig-joint-overrides-linger, viewer-avatar-skeleton-recovery, viewer-animesh-unlinked-rigged-part-stays-skinned]
---

Context: [context/viewer.md](../context/viewer.md).

The animesh half of [[viewer-detached-rig-joint-overrides-linger]].
`ControlAvatarState` keeps each control avatar's joint overrides by mesh
asset (`ControlAvatar::overrides`, filled from `apply_rigged_attachments`) and
dropped them only with the control avatar or when a Reset skeleton pruned them
to the linkset's meshes (`retain_overrides`). So a rigged child unlinked from an
animated object, or deleted, left its rig's overrides on the control avatar's
skeleton.

The reference updates them when a linked object dies or is unlinked:
`LLViewerObject::markDead` and `unlinkControlAvatar` call the root's
`LLControlAvatar::updateAttachmentOverrides`.

## Fix (2026-12-28)

- `ControlAvatar` remembers which linkset part (by its grid-wide key) bound
  which rigged mesh (`parts`). `apply_rigged_attachments` now calls
  `ControlAvatarState::bind_part` instead of the old `record_overrides`; a part
  that binds a different mesh first releases the one it bound before.
- `prune_control_avatars` checks, each frame, that every bound part is still
  tracked and still resolves (`animesh_root`) to the root it bound to.
  `release_departed_parts` forgets each part that does not and drops its mesh's
  overrides unless another part still binds the same mesh, bumping the control
  avatar's `overrides_generation` so the GPU rest rows are recomposed.
- Keyed by the part's grid-wide key rather than its region-scoped id, so a copy
  handed over to a neighbour region keeps the link without a hand-over step.

Unit tests cover a departed part, a mesh shared by two parts, a rebind to
another mesh, and the prune pass over an unlink and a deletion.

Not checked live.

Found and filed: the unlinked part's *geometry* stays skinned to the animesh
(new [[viewer-animesh-unlinked-rigged-part-stays-skinned]]).
