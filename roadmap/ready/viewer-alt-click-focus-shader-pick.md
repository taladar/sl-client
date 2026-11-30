---
id: viewer-alt-click-focus-shader-pick
title: Alt-click camera focus picks with the shader picker, so it lands on posed avatars
topic: viewer
status: ready
origin: found while fixing viewer-crowd-harness-copies-render-grey (2026-11-30)
refs: [viewer-camera-focus-on-object, viewer-perf-gpu-avatar-phase3-gpu-picking, viewer-cpu-pick-resolver, viewer-crowd-harness-copies-render-grey]
---

Context: [context/viewer.md](../context/viewer.md),
[context/gpu-avatars.md](../context/gpu-avatars.md) §6.

Alt + left click (`focus_on_object`, `sl-viewer-world-view/src/camera.rs`)
finds its point with a whole-scene `MeshRayCast`. That tests a skinned mesh's
triangles in their unposed shape, so on a posed avatar the click can miss what
is drawn, or focus on a point where nothing is drawn. The other cursor picks
(hover, touch, right click, double click, inventory drag) already use
`GpuPicker`, which draws the avatar with the same skin palettes as the visible
frame. The `gpu_pick` module docs keep `MeshRayCast` for *non-cursor* rays.
This one goes through the cursor, so that exception does not cover it. (With no
cursor position it uses the window's centre; keep that.)

Found by reading the code, not reproduced live.

## The change

Add a `PickPurpose` for the focus pick, request it on the click, and set the
focus when its `GpuPickResolved` arrives. Drop the `MeshRayCast` parameter.

## What to watch

- **Water.** The focus pick must go on ignoring water: the endless ocean would
  otherwise take clicks meant for what is under it. The shader picker draws
  water as opaque and returns `PickResolution::Water`. Discarding that answer
  is not enough, because what is under the water was never returned. The
  request has to leave water out of the draw. `take_requests` lets every
  request at one point share a submission, so a request without water must not
  share one with a request that includes it.
- **The answer comes 1–2 frames later**, and can take up to 120 frames when it
  times out as a miss.
  - Work out `point_offset` from the camera's position when the answer
    arrives, so that the camera still does not jump.
  - Drop the answer if the avatar has moved, the camera mode has changed or
    something else has set the focus since the click.
  - Check an Alt-drag that starts with the click: until the answer arrives it
    turns around the old focus.
- **A miss** leaves the focus as it is, as now. The shader picker sees only
  pick-tagged meshes, where the ray cast hits any mesh it can test. Check
  whether anything people focus on today has no tag.
- **The CPU resolver** (`CpuPickResolverPlugin`, the fixture world) has to
  leave water out for this request too.

## Verify

- Fixture-world tests: an Alt-click focuses on an object under water, a miss
  keeps the focus, moving before the answer arrives drops it, and the camera
  does not move when the focus is set.
- A test that a request without water and one with it, at the same point, get
  separate submissions.
- Live: Alt-click the raised arm of an avatar in a pose far from its unposed
  shape. The focus point should be on the arm. The fixture world's CPU
  resolver does not test the posed shape, so it cannot show this.
