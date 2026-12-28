---
id: viewer-animesh-removed-rig-joint-overrides-linger
title: A rigged prim leaving an animesh keeps its joint overrides on it
topic: viewer
status: bugs
origin: viewer-detached-rig-joint-overrides-linger (2026-12-28)
refs: [viewer-detached-rig-joint-overrides-linger, viewer-avatar-skeleton-recovery]
---

Context: [context/viewer.md](../context/viewer.md).

The animesh half of [[viewer-detached-rig-joint-overrides-linger]].
`ControlAvatarState` keeps each control avatar's joint overrides by mesh
asset (`ControlAvatar::overrides`, filled by `record_overrides` from
`apply_rigged_attachments`) and drops them only with the control avatar or
when a Reset skeleton prunes them to the linkset's meshes
(`retain_overrides`). So a rigged child unlinked from an animated object, or
deleted, leaves its rig's overrides on the control avatar's skeleton.

The reference updates them when a linked object dies or is unlinked:
`LLViewerObject::markDead` and `unlinkControlAvatar` call the root's
`LLControlAvatar::updateAttachmentOverrides`. Do the same: when a tracked
object that bound a rigged mesh to a control avatar is removed or leaves the
linkset, drop that mesh's overrides unless another part still binds it, and
bump the control avatar's `overrides_generation`.
