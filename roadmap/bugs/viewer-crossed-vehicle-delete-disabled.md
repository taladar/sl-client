---
id: viewer-crossed-vehicle-delete-disabled
title: An own vehicle's pie greyed out Delete after it crossed a border on aditi
topic: viewer
status: bugs
origin: test-e2e-ground-aim-never-settles-on-aditi, the aditi seated-crossing stage (2026-12-15)
refs: [viewer-seated-region-crossing]
---

Context: [context/viewer.md](../context/viewer.md).

## Observation

On aditi on 2026-12-15 the process backend of
`a_seated_avatar_rides_its_vehicle_over_a_border` (`tests/e2e/sit.rs`) rode
the cube from Morris into Ahern with no fault, stood up, and opened the
cube's pie to delete it (More, then Delete). The Delete slice stayed
disabled for 10 s, so the step timed out
(`TimedOut { failed_check: Enabled }`); Take Copy and Wear were disabled
too, Attach, Attach HUD, Return and Buy drawn enabled. The screenshot shows
the pie over the cube at Ahern (9, 9, 41), the avatar standing on it.

Delete is enabled by `TARGET_OWNED`, which `open_object_menu`
(`sl-viewer-ui-context-menus/src/object_menu.rs`) takes from the picked
object's `FLAGS_OBJECT_YOU_OWNER` update flag. So the copy the pick resolved
to carried update flags without it. Two later runs of the stage the same
evening, and the aditi runs of the day before, deleted the crossed cube
without trouble.

The run's directory is kept locally as
`process.failed-20261215T201116.223423Z` beside the stage's
`e2e/seated_crossing/aditi/process` (failure report
`Alpha/failures/004-…-pie-object-delete`), but its events end before the
cube's own updates, so they do not say which copy was picked or which flags
it carried.

## Questions

- Was the picked entity the cube's copy in Ahern, the old one from Morris,
  or another object under the avatar?
- Which update gave that copy its flags: a full `ObjectUpdate`, a
  compressed or cached one, and did it carry `FLAGS_OBJECT_YOU_OWNER`?
  The reference re-reads flags from each full and compressed update.

## To do

When it recurs, log the pick's target and its `update_flags` when an object
pie opens (a debug line in `open_object_menu`), and compare against the wire
(`sl-repl --script` as a wire probe) for the crossed object.
