---
id: test-e2e-live-opensim-telehub
title: Live end-to-end test of the estate owner's Telehub window
topic: test
status: done
origin: split out of test-e2e-sweep-live-grid (2026-12-18)
refs: [test-e2e-sweep-live-grid, viewer-region-telehub, api-g8, server-fake-grid-telehubs]
---

Context: [context/automation.md](../context/automation.md).

The sweep's `api-g*` bullet names the Tier G batches never driven against a
live grid. Of [[api-g8]]'s, the estate's `telehub` methods are the ones a
viewer feature stands on: [[viewer-region-telehub]]'s window. It was checked
by hand on the local OpenSim when it was built (Connect, Add Spawn and the
markers), but Remove Spawn, Disconnect and a spawn point outliving its prim
never ran against a grid, and nothing re-checks any of it. The fake grid has
answered the five methods since [[server-fake-grid-telehubs]].

## Work

A stage, `the_owner_connects_a_telehub_and_records_a_spawn_point`
(`tests/e2e/telehub.rs`), on the fake grid, whose estate owner the viewer is,
and on the local OpenSim as the estate owner. The live run teleports to
`East Region` first: `Default Region` keeps a telehub the `estate` census
reads, and Connect replaces a region's telehub and clears its spawn points.

- From About Region's Region tab, Manage Telehub opens the window, which
  reads "No telehub connected." (the run refuses to go on otherwise).
- A prim rezzed and named, Connect Telehub names it as the region's telehub.
- A second prim rezzed and named, Add Spawn lists one spawn point, at the
  offset between the two prims (to the list's one decimal).
- The second prim deleted and the window opened again, the region still
  names the telehub and lists the same spawn point.
- Remove Spawn empties the list, Disconnect leaves no telehub.
- However the checks went, a telehub still connected to the run's prim is
  disconnected and both prims are deleted.

## Outcome (2026-12-18)

The stage passed on both backends on the fake grid and on the local OpenSim
(in `East Region`), and left OpenSim's `regionsettings` and `spawn_points`
as it found them. The live run needs the `estate-owner` account, so the
`live-opensim` profile's estate override now takes `telehub::` too.

### The bug it found

The window never asked the region about its telehub: it stayed blank, with
every button but Connect greyed. Its content is built on the first opening
(`DeferredFloaterContent`), after the frame the window is shown in, and
`request_on_open` reacted only to `Changed<UiPanelShown>`, which it saw that
frame while the window's handles did not yet exist, so the change went by and
`RequestTelehubInfo` was never sent. Connect still worked, since every
`telehub` method is answered with the whole record, which is why the hand
check in [[viewer-region-telehub]] did not notice. `request_on_open` now
compares the shown state with whether this opening has asked, every frame,
and paints the "asking" line at once. The unit test
`each_opening_asks_once_the_first_included` builds the window's handles a
frame after it is shown, as the deferred build does.
