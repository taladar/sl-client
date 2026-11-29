---
id: viewer-perf-water-exclusion-camera-idle
title: The water exclusion camera renders every frame, also with nothing on its layer
topic: viewer
status: done
origin: Tracy capture of a headless stage viewer (2026-11-29), agenda task "make work on sl-client faster"
refs: [viewer-perf-render-app-bound-frame, viewer-water-exclusion]
---

Context: [context/viewer.md](../context/viewer.md).

`WaterExclusionCamera` (`sl-viewer-world-scene/src/water_exclusion.rs`) is an
always-active `Camera3d` rendering a window-sized mask: a white clear ("water
everywhere") with the exclusion faces painted black. With no exclusion face in
view (most scenes: invisiprims are rare) it still runs a whole 3D view every
frame, prepass, GPU preprocessing and indirect-parameter builds included. In a
2026-11-29 capture `Core3d` ran 3.1 times a frame for one visible camera.

Turn the camera off (`is_active = false`) while its layer holds no visible
entity, leaving the mask cleared to white once, and back on when a face
arrives. Measure the render leg before and after; check that the water still
hides under an invisiprim when one rezzes after login, and that the mask does
not keep a stale hole when the last face is removed.

Also find the third view in that capture (a probe face, or the water scene
depth copy) and whether it has the same idle cost.

## Done 2026-11-29

`gate_water_exclusion_mask` (replacing the one-shot `bind_water_exclusion_mask`)
keeps the mask camera off while no `WaterExclusionFace` exists and binds a 1×1
white "water everywhere" image into the water material then; with a face, the
camera runs and the material samples its mask, both switched in the same frame.
The camera starts off. Same 45 s headless capture as above: `Core3d` 3.1 → 2.1
runs per frame, the Render schedule 16.6 → 15.1 ms, 1219 → 1277 frames.

The remaining extra view is the reflection-probe capture, one cube face per
frame in its continuous round-robin, which is deliberate (a slower cycle
trips cache purging) and is [[viewer-perf-probe-scheduling]]'s to change.
