---
id: test-e2e-ground-aim-never-settles-on-aditi
title: A live ground placement on aditi never settled on any of twelve spots
topic: test
status: done
origin: viewer-seated-region-crossing, the aditi seated-crossing stage (2026-12-15)
refs: [test-e2e-objects-live-opensim-intermittent, viewer-automation-ground-aim]
---

Context: [context/automation.md](../context/automation.md).

## Observation

The process backend of `a_seated_avatar_rides_its_vehicle_over_a_border`
(`tests/e2e/sit.rs`), on aditi on 2026-12-15, teleported to Morris
(14, 116) and called `objects::rez_a_prim`. Every one of its twelve ground
spots then failed with
`GroundTimedOut { failed_check: Stable, frames: ~536, millis: 20006 }`; the
last spot was `<6.5, 111.8>`, about 4 minutes in all. `Stable` is
`AimStage::Settling` (`sl-viewer-automation/src/ground_aim.rs`, `step`):
either the camera or the located ground point never held still, or the
camera's view or viewport was missing.

The failure report's events show nothing moving the avatar: animations
of another avatar, the Wind layer's terrain patches of Morris and its
neighbour Ahern, and a few unrelated prim updates. The in-process backend
passed the same step in that run (from 14, 100), and so did the process
backend in the three other aditi runs that day and the one straight after.
The run before it had ended with the avatar seated across the border in
Ahern, stood up and with its vehicle deleted; this run logged in there and
teleported back.

## Not known

Which of the three conditions failed: that run had no `RUST_LOG` for
`sl_viewer_automation`. Its lines go to the stage's `grid.log`, not to a
viewer's log (see [[test-e2e-objects-live-opensim-intermittent]]), and the
next run of the stage overwrote that directory.

## To do

A stage's next run no longer deletes a failed run's directory: since
2026-12-15 it is kept beside it as `<backend>.failed-<UTC time>`, so the
`grid.log` of the next occurrence survives. To see whether the camera or the
located point kept moving, run the live stages with
`RUST_LOG=info,sl_viewer_automation=debug,sl_viewer_world_view::camera=debug`.

## Resolution (2026-12-15)

Reproduced on aditi with `sl_viewer_automation=debug`; on the process
backend those lines are in `Alpha/viewer.log` (the automation runs in the
viewer), not in `grid.log`. The camera held still; the probe at the point
found the ground every time, but 0.91 m from the point at the first spot,
0.52 m at the second and 0.32 m at the third, each the same on every
framing, against a 0.25 m tolerance; the fourth spot passed at 0.24 m. The
timed-out wait reports `Stable` because each failed probe frames the point
again and the aim then waits to settle.

The cause was `TerrainState::land_height`: it answered the height of the
floored sample, while the scene draws each one-metre cell as two triangles
between four samples. On the steep shore of Morris near (6.5, 111.8) the
located point was up to 0.9 m above or below the drawn ground, the camera's
ray to it met the drawn ground elsewhere, and no framing closed that gap.
`land_height` now interpolates over the same triangle the mesh draws, from
the same samples: `sample_height` and `resolve_axis` moved from the scene to
`sl-viewer-world-api`, and the patch mesh and the height read share them.
Everything else that reads `land_height` or `ground_at` (the avatar's
ground floor and dead-reckoning, the camera, the parcel border lines, the
land tool, the double-click teleport, the minimap) now reads the drawn
ground too.

The unit test `land_height_lies_on_the_drawn_triangles`
(`sl-viewer-world-scene/src/terrain.rs`) reads the height at four points
inside every triangle of four built patch meshes over rough ground, across a
region border and along a far edge with no loaded neighbour; with the old
floored read it fails at 0.93 m. Two live aditi runs of the stage after the
fix placed the cube on the first spot, 1 mm from the point.
