---
id: viewer-rlv-camera-render-overrides
title: RLV — @setcam_textures and @setcam_avdist render overrides
topic: viewer
status: done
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

## Outcome (2026-12-21)

Done. Two details of the description above were corrected against the
reference: `LLFace::setDefaultTexture` leaves *every* attachment alone (its
`isAttachment` test), not only the own avatar's, and `isRlvSilhouette`
measures from the agent's position, not the camera's.

- `sl-rlv` answers the forced texture (`@setcam_textures`, its modifier held
  only from the `@setcam` holder while one holds it) and the silhouette
  distance (the largest `@setcam_avdist`); the RLV layer keeps both in
  `sl-viewer-world-api`'s `RlvRenderOverrides`.
- A volume face that is not part of an attachment is built with the forced
  texture (`spawn_face_entity`, which every prim, sculpt and mesh face goes
  through), marked `ForcedFaceTexture` while `FaceTextureDebug` keeps its own
  texture entry; the glTF faces take it into their base-colour slot with the
  slot's own transform (`setAllObjectPBRDefaultTextures`), and an animesh
  standing in the world takes it too. Trees, grass and avatars are left, as
  the reference swaps only `LL_PCODE_VOLUME` faces. When the forced texture
  comes, goes or changes, every unworn volume is marked in `ObjectState`
  and re-emitted from the session's object cache (`ResendCachedObjects`), so
  its faces are rebuilt through the usual budgeted path.
- The paths that recompose a face from its texture entry (the Blinn-Phong
  revert of a PBR face, the material preview's hide, the edit tool's texture
  and material preview reverts) recompose the drawn texture, and the texture
  priority pass ranks it.
- Particles: every in-world cloud is drawn with the forced sprite, those of
  attachments included; a HUD's keep their own (`LL_VO_HUD_PART_GROUP` is not
  swapped).
- Media: a MoaP face drawn with the forced texture keeps it while its media
  plays on and stays clickable, and gets the media back when the restriction
  lifts; parcel media shows only on faces *drawn* with its texture.
- `@setcam_avdist`: every other avatar farther from the own avatar than the
  distance, judged every half second and at once when the distance changes,
  is drawn through the jellydoll path with the new `JellyReason::RlvSilhouette`
  in the reference's silhouette colour (0.05 grey), ahead of every other rule
  including "always render in full", and reported to the region as too
  complex, as `isTooComplex` answers for one.

The automation's `WorldNode` gained `forced_texture`, and the fake-grid stage
`the_console_draws_the_world_with_a_forced_texture` (`tests/e2e/rlv.rs`)
types `@setcam_textures` with and without a texture and lifts it, watching
every volume's drawn texture follow; it passed on both backends. The
silhouettes have unit tests (the judging, the decision's priority) but no
stage, as no readout says how an avatar is drawn.
