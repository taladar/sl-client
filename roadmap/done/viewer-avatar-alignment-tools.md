---
id: viewer-avatar-alignment-tools
title: Face-nearest and avatar fine-alignment tools
topic: viewer
status: done
origin: main-menu survey (2026-07-23)
refs: [viewer-attachment-align, viewer-p31-5]
---

Context: [context/viewer.md](../context/viewer.md).

Two Firestorm posing helpers under Avatar ▸ Movement: "Face nearest
avatar" rotates the own avatar to face the closest avatar, and "Avatar
alignment" opens a nudge floater that applies fine incremental
position/rotation offsets to the own avatar for lining up precisely with
another (posing, photography, couples animations).

Scope:

- Face-nearest action: pick the nearest rendered avatar and issue the
  body rotation to face them.
- Alignment floater: small step buttons (±position on each axis,
  ±rotation) sending incremental own-avatar adjustments the way the
  reference does, with a step-size control.
- Distinct from [[viewer-attachment-align]] (attachment alignment).

Reference (Firestorm, read-only): `Avatar.FaceNearest`,
`Avatar.AlignToggle` (`menu_viewer.xml` Avatar ▸ Movement) and the FS
alignment floater implementation.

Builds on: avatar movement controls ([[viewer-p31-5]], done).

## Parity-audit addendum (2026-08-19)

The parity audit adds the context-menu **Face Towards** verb: the
reference's `Avatar.FaceTowards` turns the agent to face the *picked*
avatar, offered on the avatar-other and attachment-other menus. Our
`face-towards` slices in `avatar_menu.rs` / `attachment_menu.rs` are
UNIMPLEMENTED placeholders; the task as written only covers the Face
nearest-avatar action. Wire both slices onto the same turn-to-face
core.

## As implemented

`sl-viewer-world-view`'s `avatar_align` module holds the turning core:
one `AlignAvatar` message (a bearing, a turn, the nearest of the eight
points, the nearest avatar, a named avatar) handed to the movement
driver as its forced heading, and `AvatarFacing::can_face`, the
reference's 20 m gate. Written by Avatar ▸ Movement ▸ *Face nearest
avatar*, the *Face Towards* slices of the avatar and attachment pies,
the radar's *Face towards avatar* and the **Compass** window
(`avatar_align::compass`), which Avatar ▸ Movement ▸ *Avatar alignment*
opens in the form last used (`AvatarAlignMini`).

**The scope above misread the reference.** Its floater
(`fsfloateravataralign.cpp`) only turns the avatar: a compass rose to
click, fixed steps of 1°, 10°, 45° and 90°, *To nearest cardinal* and
*Face nearest avatar*. It has no position steps and no step-size
control, and neither has ours.

Differences from the reference:

- The small form keeps its title bar, and can be closed from it.
- The button that switches forms names the form it switches to.
- A seated avatar is not turned, since its seat owns its facing.

Not done here: the minimap's entry ([[viewer-minimap-menu-cam-face]])
and the two toolbar buttons (`avatar_align`, `face_nearest_avatar`),
which need a toolbar that can be customised.
