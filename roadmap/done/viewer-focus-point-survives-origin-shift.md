---
id: viewer-focus-point-survives-origin-shift
title: A focus point is not moved when the scene origin shifts
topic: viewer
status: done
origin: found by reading the code for viewer-alt-click-focus-shader-pick (2026-12-01)
refs: [viewer-alt-click-focus-shader-pick]
---

Context: [context/viewer.md](../context/viewer.md).

When the root region changes, `recenter_terrain`
(`sl-viewer-world-scene/src/terrain.rs`) moves the camera by the origin's shift,
but not a `FocusTarget::Point`, which is in the same coordinates. In third
person, `position_camera` derives the eye from that point, so after a crossing
the camera would look at a place one region away from the one it was focused
on. `FramedObject::center` has the same problem, and is compared with the focus
point to decide which prims do not stop the camera.

Walking across a border with the movement keys hides this, because moving
returns the focus to the avatar. A passenger in a vehicle who Alt-clicked
something would not be covered by that. A distant teleport resets the focus, so
it is not affected.

Found by reading the code.

## Done

`recenter_terrain` sends `SceneOriginShifted` (`sl-viewer-world-api`) with the
displacement it gives the camera. `shift_focus_with_origin`, the first of the
camera systems, adds it to a `FocusTarget::Point` and to
`FramedObject::center`. The camera systems are now ordered after
`recenter_terrain`, so both move in the frame the camera does. Both get the same
addition, so a framing still equals its centre.

The view crate does not compare origins itself, because a distant teleport's
purge resets the origin without moving the camera.

An awaited Alt-click pick is still dropped when the origin moves.

## Verified

- A unit test: the point and the framed centre move together, once, and a focus
  on the avatar is left alone.
- A fixture-world test: after the root region changes to its eastern neighbour,
  the focus point and the camera have moved 256 m west after one frame and are
  still there 30 frames later. The prim has moved by the same amount.
