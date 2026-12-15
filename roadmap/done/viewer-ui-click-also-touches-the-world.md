---
id: viewer-ui-click-also-touches-the-world
title: A left click on a window can also touch the world object behind it
topic: viewer
status: done
origin: test-e2e-live-aditi-conference, aditi runs of the process backend (2026-12-14)
refs: [test-e2e-live-aditi-conference]
---

Context: [context/viewer.md](../context/viewer.md).

## Cause and fix

The world touch read only the hover map, which fails open for a press whose
own handling despawns the node it landed on. `pick_and_touch` runs in
`Update`; by then a node the press's observer removed (a menu item closing its
menu, a row the selection rebuilds) is still the hover map's entry but has no
`ComputedNode`, and `pointer_over_blocking_ui` reads an entry without one as
"not a UI node". `UiPointerClaim`, set by a picking observer at the press while
the node is alive, exists for exactly this and the edit tools already honoured
it; the touch did not. It does now (`TouchPointer::over_blocking_ui`), and so
do the two other world picks that act on a left press: the double-click
teleport (`UiOcclusion::blocks`) and the build gizmo's drag.

Reproduced on the fake grid by the new e2e test
`a_click_on_a_window_never_touches_the_world_behind_it` (`two_avatars.rs`):
a 64 m touch-handling box fills Alpha's view, and the conference test's window
clicks are made in front of it. Before the fix three of the six clicks touched
the box on both backends; a logged hover map showed each of them holding only
an entity with neither `Pickable` nor `ComputedNode` while the claim was set.
After it, none does, and a control click on the box itself still touches it.
The radar conference stage then passed on aditi on the process backend (222 s)
with no `touch (world)` line in any of the three viewers' logs.

## Observation

On aditi, in the process-backend runs of
`a_conference_started_from_the_radar_reaches_both_invitees` (Mauve, three
viewers), Alpha's log holds `touch (world) object …` lines
(`sl_viewer_world_view::hud_pick`) for clicks the test aimed at its own
windows:

- **Failed run**: three touches of object 115 (133.70, 82.2, 37.6), at
  18:29:48.99, 18:29:50.35 and 18:29:52.94. These are the click on Beta's
  radar row, the `Ctrl`-click on Gamma's and the click on the menu's IM entry,
  and none of them reached the UI: no conference was started.
- **Passing run**: two touches (object 7, then object 115) 0.3 s apart, 9 s
  before teardown, which is when Alpha clicked its conference tab and then the
  input field it filled. Those clicks *did* reach the UI (the line arrived),
  so one click both worked the window and touched the world.

The fake-grid runs of the same test logged no touch, but that proves little:
the stock stage region may hold nothing behind those windows, and a pick that
hits no object logs nothing. The in-process aditi run's log is not kept on a
pass.

## What decides it

`pick_and_touch` (`sl_viewer_world_view::hud_pick`) touches when
`touch_started()` (left button just pressed, no `Alt`) and not
`pointer.over_blocking_ui()`, which asks whether the `HoverMap` holds a node
that blocks lower hits (`should_block_lower`, or no `Pickable`) and has a
non-zero `ComputedNode` size. The stage viewers have no real window, so live
desktop input is ruled out: the pointer is the synthetic one alone. So at the
press, the hover map either held no blocking node with an area while the UI
still took the click, or this check ran on a different frame's hover map than
the press.

## To find out

- Reproduce on the fake grid with a prim behind the conversations window and
  the radar (the catalogue scene), and look for `touch (world)` lines.
- Log, at each `touch_started`, the hover map's entries with their
  `Pickable` and size, and the system order of `pick_and_touch` against
  `bevy_picking`'s hover pass and the synthetic input's press.
