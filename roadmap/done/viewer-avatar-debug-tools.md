---
id: viewer-avatar-debug-tools
title: Avatar debug & maintenance tools (incl. Rebake)
topic: viewer
status: done
origin: Advanced/Develop menu survey (2026-07-22)
refs: [viewer-render-metadata-overlays, viewer-avatar-test-male-female, viewer-build-allow-select-avatar, viewer-perf-avatar-mesh-lod-screen-size]
---

Context: [context/viewer.md](../context/viewer.md).

The Develop → Avatar utility set. Two of these are everyday **user**
features, not debug: **Rebake Textures** (Ctrl+Alt+R — rerun the appearance
/ bake pipeline and republish, the universal "I am a cloud" fix) and
**Refresh Attachments** (re-request attachment objects). Both get menu
entries + keybind and must work reliably; the bake pipeline
(`appearance.rs`, `bake_publish.rs`) already has the pieces.

The rest is a debug checklist, implemented as cheaply as the data allows:

- [x] Appearance-to-XML dump (worn wearables + visual params to a file —
      pairs with the reference format for diffing)
- [x] Grab baked texture to disk (save a bake channel as PNG)
- [x] Animation speed 10% faster/slower/reset + slow motion
- [x] Force visual params to default
- [x] Animation info overlay (playing anims + priorities over each avatar)
- [x] Debug avatar textures floater (per-channel bake/texture state)
- [ ] Test male / test female canned shapes — split out as
      [[viewer-avatar-test-male-female]]

Reference (Firestorm, read-only): `menu_viewer.xml` (Develop → Avatar),
`llvoavatarself` (rebake), `llfloateravatartextures`.

Builds on: the avatar appearance/bake pipeline and the animation registry.

## Parity-audit addendum (2026-08-19)

The parity audit adds four Develop ▸ Avatar entries not yet in the
body: **Toggle Character Geometry**, **Allow Select Avatar** (permit
selecting avatars with the build tool), avatar **Disable LOD**, and
the **Dump Local Textures** dump. (Debug Joint Updates / Character
Vis / Rez
State / Debug Rotation are implemented differently via our
SL_VIEWER_LOG_AVATAR_* env toggles and the avatar dump harness; Dump
Attachments exists as `avatar_dump.rs`.)

Toggle Character Geometry and Dump Local Textures are done. Allow Select
Avatar is split out as [[viewer-build-allow-select-avatar]] (the build
selection takes no avatar at all yet), and Disable LOD moved to
[[viewer-perf-avatar-mesh-lod-screen-size]] (only the base body's finest
LOD is loaded, so there is nothing to disable yet).

## Done (2026-12-28)

Where each piece lives:

- Avatar ▸ Avatar Health: **Force Appearance Update (Rebake)** (Ctrl+Alt+R,
  `sl-viewer-world-avatar`'s `rebake`: the local composite invalidated, the
  publish restarted past its cache, the server bake forced with a COF
  version increment, the own textures refetched) and **Refresh
  Attachments** (Alt+Shift+R, `sl-viewer-inventory`'s
  `refresh_attachments`: every worn attachment re-rezzed in place, one
  `RezAttachments` a frame, a 5 s retry floor per item).
- Advanced ▸ **Avatar**: Grab Baked Texture (Iris / Head / Upper / Lower /
  Skirt, gated by `canGrabBakedTexture`), Character Tests (Appearance To
  XML, Toggle Character Geometry for customer-service gods), Animation
  Speed (±10 %, reset, slow motion), Force Params to Default, Animation
  Info, Debug Avatar Textures (gods) and Dump Local Textures (Alt+Shift+M).
- The avatar pies' **Textures** (anyone's Avatar Textures window) and the
  self pie's **Dump XML**.
- The new `sl-viewer-avatar-debug` crate: the archetype writer, the bake
  grab, the slot table and the Avatar Textures window; `OpenAvatarTextures`
  and `DumpAppearanceXml` are intents.

Deliberate differences from the reference:

- A grabbed bake is written to a PNG file instead of filed as an inventory
  texture item: a central bake is not an asset the grid stores, and a
  client composite on a server-bake grid never leaves the viewer.
- The rebake does not reset the mesh LOD (`reset_mesh_lod`), which has no
  counterpart here.
- The archetype leaves out `joint_scale` and `joint_rig_info` lines and has
  no sequential file counter (the chooser names the file).
- Turning slow motion off returns the own avatar to the global factor,
  where the reference returns it to 1.0; avatars that arrive later take the
  global factor.
- Animation Info lists name, `*` for a looping motion and priority, without
  the reference's source tags and size culling.
- The pie's Dump XML is always enabled (the reference gates it on
  `DebugAvatarAppearanceMessage`, which also dumps every appearance message
  and does not exist here); the other-avatar pie still has no Dump XML
  slice (its deferred tail).
- The Avatar Textures window shows the reference's tooltip text as a
  caption under each swatch, and the pie's Textures does not also log the
  own local textures.
- The Develop menu's Debug Avatar Textures is greyed for a non-god rather
  than doing nothing.

Not checked live.
