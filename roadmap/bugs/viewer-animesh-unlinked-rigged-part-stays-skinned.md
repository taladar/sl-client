---
id: viewer-animesh-unlinked-rigged-part-stays-skinned
title: A rigged prim unlinked from an animesh stays skinned to its skeleton
topic: viewer
status: bugs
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
