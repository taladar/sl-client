---
id: viewer-animesh-unlinked-rigged-part-stays-skinned
title: A rigged prim unlinked from an animesh stays skinned to its skeleton
topic: viewer
status: done
origin: viewer-animesh-removed-rig-joint-overrides-linger (2026-12-28)
refs: [viewer-animesh-removed-rig-joint-overrides-linger]
---

Context: [context/viewer.md](../context/viewer.md).

Found while fixing [[viewer-animesh-removed-rig-joint-overrides-linger]], from
reading the code; not seen live.

When `apply_rigged_attachments` binds a rigged mesh to an animesh control
avatar, it spawns the skinned submeshes under the control avatar's root (a
child of the animesh root's entity) with the `Animesh` pose slot, and then
throws the pending build away (`take_pending`, `drop_if_resolved`). Nothing
rebuilds the part when it is later **unlinked** from the animated object: its
face entities stay under the old root, keep the old pose slot and go on being
posed by the animesh's animations, wherever the unlinked prim now stands.

The reference skins a rigged mesh only while it is worn or part of an animated
object (`LLVolumeGeometryManager::rebuildGeom`), and an unlink rebuilds the
drawable, so the prim then renders as the static in-world mesh it is.

`route_in_world_rigged_meshes` already handles the opposite move (an in-world
rigged mesh becoming worn or animated, through `rebind_in_world_rigged`). This
direction needs the skinned bind to keep what is needed to rebuild the mesh
statically (as `mesh_rebuild` does for the in-world case), and the routing pass
to send a built skinned part whose `rig_placement` became `InWorld` back to
`apply_object_meshes`, despawning its skinned faces. Relinking it into another
animated object should rebind it to that one's control avatar.

## Fixed (2026-12-28)

- `ObjectBuilds` keeps a built skinned mesh's inputs together with the pose
  slot it was bound under (`skinned`). `apply_rigged_attachments` files them
  through `PendingBuilds::finish_skinned_build`, in place of dropping the
  record (`take_pending`, and the now-removed `drop_if_resolved`).
- `route_in_world_rigged_meshes` re-checks each part bound to a control avatar
  (`skinned_reroute`). It despawns the skinned faces and then either hands the
  inputs to the static mesh path (`build_skinned_in_world`, flagged
  `in_world_rig`, re-queued on `PendingDecodedMeshes`) or parks them on the
  skinned bind again (`rebind_skinned`), which binds them to the new control
  avatar in the same frame. It builds the part static when the part is unlinked
  into the world, or when its object is no longer animated. It binds the part
  again when the part is linked into another animated object. Nothing changes
  while the part still belongs to its object, or while its chain cannot be
  read. The joint overrides leave the old control avatar through
  `prune_control_avatars`, as before.
- Worn meshes are not re-checked. Attachments cannot be linked or unlinked,
  and a detach or a drop arrives as a removal followed by a fresh object.
  Walking every worn part of a crowd's mesh bodies each frame would cost
  thousands of
  lookups for nothing.

Unit tests cover the record's transitions (`objects.rs`) and the re-check's
decision over an unlink, a relink, an object no longer animated, an unread
chain and a worn mesh (`rigged_attachments.rs`).

Not checked live.
