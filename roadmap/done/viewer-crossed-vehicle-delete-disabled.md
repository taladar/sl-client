---
id: viewer-crossed-vehicle-delete-disabled
title: An own vehicle's pie greyed out Delete after it crossed a border on aditi
topic: viewer
status: done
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
too, Attach, Attach HUD, Return and Buy drawn enabled.

## What it was

Not the cube's flags. A debug line in `open_object_menu` naming the picked
object and its update flags caught it again on the next runs: the pie for
Stand Up opened on the cube (flags `0x1002017c`, `FLAGS_OBJECT_YOU_OWNER`
set), and the right click for Delete, 0.6 s later, opened the pie of a
Linden prim beyond it (local 1170, flags `0x10020c10`). Standing up moves
the avatar off the seat and the follow camera glides after it. The world
aim waits for the camera to hold still for two polls before it probes, and
for the probes to be read, but the glide can begin after the probe landed
and before the click's own pick: with the aim and the click's pick logged,
the target was seen to move 64 px on screen (against 13 px of tolerance)
between the probe landing on the cube and the end of the click.

## Fixes

- **The automation** (`sl-viewer-automation`): when a right click's gesture
  ends, `WorldTarget::held` compares where the target now lies on screen
  with where it lay when the probe landed; past 15 % of its projected size
  the pie that opened may be another object's, so the executor waits for it
  to open, closes it with `Escape` and aims again (at most three times).
  Seen to fire on two of five live aditi runs, each time just after the
  Stand Up, and the next aim opened the cube's pie. With all the fixes
  below, five more aditi runs passed, the re-aim firing in four of them.
- **The pie menu** (`sl-viewer-ui-pie-menu`): one of those runs then failed
  on More, the Delete pie having opened low on the screen with its south
  slice under the chat bar, which was drawn over it and covered it. A live
  pie had no z-index of its own, so it stacked under the bottom bar (9000)
  and every floater. It now opens in the menu layer (`MENU_Z`, 10 000, now
  shared by menus and pies from `sl-viewer-ui-core`), as the reference's
  pies live in its menu holder.
- **The stage**: the vehicle stops two steps past the border instead of
  five; five carried it into a pavilion in Ahern, against a building where
  one run could not click it at all.
- **The session** (`sl-proto`), found on the way: a cache hit
  (`ObjectUpdateCached` whose CRC matches) now loads the update flags it
  carries into the held object and emits `ObjectUpdated`, as the
  reference's `probeCache` calls `loadFlags`, so ownership granted or taken
  while the object was cached is not lost. It played no part here.
