---
id: test-e2e-ground-aim-never-settles-on-aditi
title: A live ground placement on aditi never settled on any of twelve spots
topic: test
status: bugs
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
