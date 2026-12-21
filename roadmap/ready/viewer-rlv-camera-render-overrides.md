---
id: viewer-rlv-camera-render-overrides
title: RLV — @setcam_textures and @setcam_avdist render overrides
topic: viewer
status: ready
origin: split from viewer-rlv-enforce-camera (2026-12-21)
blocked_by: [viewer-rlv-enforce-camera]
refs: [viewer-rlv-vision-render]
---

Context: [context/viewer.md](../context/viewer.md).

The two `@setcam*` restrictions that change what is **drawn** rather than
where the camera is. [[viewer-rlv-enforce-camera]] enforced the camera
clamps, the RLV view, mouselook, `@setcam_unlock` and the camera force
commands. It left these two because the viewer has nothing to hook them into
yet:

- `@setcam_textures[:<uuid>]` (deprecated `@camtextures`): every object face's
  diffuse texture (and a PBR material's textures) is drawn as the modifier's
  texture, `IMG_DEFAULT` when the command has no option. The reference swaps
  it in at draw time (`LLViewerObject` / `LLFace`) and puts the real ones back
  when the restriction goes. Here a face's material is composed once and
  interned (`sl-viewer-world-objects` `textures.rs`, `compose_face_material`
  / `MaterialKey`), and nothing recomposes every face at once. The override
  needs that pass, a texture key in the material key so the swap and the
  return are each one recompose, and the own avatar's attachments and HUDs
  left as the reference leaves them.
- `@setcam_avdist:<distance>` (deprecated `@camavdist`): other avatars further
  from the camera than the distance are drawn as a flat silhouette
  (`LLVOAvatar::isRlvSilhouette`, re-judged every half second, never the own
  avatar or its attached animesh), in the silhouette colour the reference
  uses for its impostors. The viewer has no jelly-doll / impostor path to
  draw that silhouette with.

The restriction state already holds both behaviours and their modifiers
(`sl-rlv` `RlvModifier::SetcamTexture`, `SetcamAvdist`), so this is render
work only.

Reference (Firestorm, read-only): `llvoavatar.cpp` (`isRlvSilhouette`),
`rlvhandler.cpp` (the `@setcam_textures` toggle and modifier handlers),
`llviewerobject.cpp` / `llface.cpp` (the texture override at draw time).
