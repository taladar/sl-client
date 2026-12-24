---
id: viewer-avatar-preview-studio
title: An off-screen avatar preview that plays a chosen animation, in a window
topic: viewer
status: ready
origin: split out of viewer-animation-explorer (2026-12-24)
refs: [viewer-animation-explorer, viewer-inventory-sound-anim-preview, viewer-poser, viewer-material-swatch-sphere-preview]
---

Context: [context/viewer.md](../context/viewer.md).

The reference shows several animations on a dummy avatar in a corner of a
window rather than on the own avatar in world (`LLPreviewAnimation`, the
render-to-texture behind `llfloaterbvhpreview`): the Animation Explorer's
preview pane, the BVH / `.anim` upload preview and the inventory animation
preview's local play. [[viewer-animation-explorer]] shipped without its pane,
because this viewer has no avatar it can pose outside the world.

## What there is

- `sl-viewer-world-objects/src/material_preview.rs` renders a sphere per
  studio into an `Image` on its own `RenderLayers` and shows it in a UI node
  (`MaterialPreview` → `ImageNode`). Its studio, pool and layers are private
  to it and hard-wired to the sphere. Its base layer, 9, is also
  `sl-viewer-kit/src/probe_layers.rs`'s `WORLD_UI_LAYER`: check whether the
  first swatch sphere is drawn by the main camera too, and allocate layers in
  one place.
- An avatar body is only spawned by `avatars.rs`'s private `spawn_body`, from
  an `ObjectAdded`, under an `AgentKey`, with the main and probe layers
  propagated, a name tag, and its head socket registered in `AvatarState` —
  which makes it rigged for `drive_avatar_skeletons` and the GPU pose
  pipeline (`PoseSlotKey::Avatar`).
- The synthetic crowd (`gpu_avatars/crowd.rs`, `PoseSlotKey::Crowd`) copies
  the own avatar's visible submeshes into GPU slots with no agent: the
  closest precedent for a preview avatar.

## What it needs

- A body outside the world: the own avatar's submeshes (as the crowd copies
  them) or the default body, on a layer only the studio camera draws, with
  no name tag and nothing in `AvatarState` that the radar, the complexity
  score or the derender filter would read.
- A pose slot of its own (`PoseSlotKey::Preview`) whose playback is a local
  set — `stand` plus the chosen animation, restarted on a new choice — staged
  by `stage_gpu_avatars` like an avatar's, with the rest rows of the body it
  copies.
- A studio: camera, light and clear colour into an `Image`, framed on the
  body, orbit / zoom / pan by dragging and the wheel as the reference's
  `handleHover` / `handleScrollWheel`.
- The Animation Explorer's pane: the selection plays on it (the reference's
  `startMotion`), and nothing plays while nothing is selected.

## Tests

The playback set and the framing are pure; the pane's image is checked in a
full-stack render test (a selected animation poses the preview body).
