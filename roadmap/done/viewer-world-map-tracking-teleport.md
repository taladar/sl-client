---
id: viewer-world-map-tracking-teleport
title: World-map floater — tracking & teleport hand-off
topic: viewer
status: done
origin: user request (2026-07); split from viewer-world-map
blocked_by: [viewer-world-map-floater, viewer-beacons-beam-render, viewer-teleport-flow-progress]
---

Context: [context/viewer.md](../context/viewer.md).

Landmark / friend / event tracking and double-click-to-teleport on the map
surface. Tracking a location hands off to the in-world beam
([[viewer-beacons-beam-render]]) pointed at the tracked point; double-clicking a
region hands off to the teleport progress flow
([[viewer-teleport-flow-progress]]). This task owns the map-side selection and
hand-off, not the beam or teleport flows themselves.

Reference (Firestorm, read-only): `llfloaterworldmap` (tracking + map teleport),
`llworldmap`.

Builds on: the map floater surface ([[viewer-world-map-floater]]), the beam
render, and the teleport progress flow.

Deps: [[viewer-world-map-floater]], [[viewer-beacons-beam-render]],
[[viewer-teleport-flow-progress]].

## Partial (2026-08-07, updated by the 2026-10-15 audit)

The **teleport + map-marker** half landed as
[[viewer-world-map-double-click-teleport]] (done): a single click on the
map sets the shared `MapTracking` target and feeds the X/Y/Z fields and the
Teleport button; a double-click teleports through the shared backend
(`sl-viewer-map/src/world_map.rs`). The **in-world tracking beam** this
item used to wait for exists too: [[viewer-beacons-beam-render]] draws the
`MapTracking` target (`sl-viewer-world-scene/src/beacons.rs`).

What remained was the map floater's own track selectors — track a **friend**
(the reference's online-friends combo, a `TrackTarget::Avatar`), a
**landmark** (the landmarks combo) and an **event** from its marker — and
the option below. All of it is done now, see below.

## Parity-audit addendum (2026-08-19)

Parity-audit extension: a keep-map-open-on-teleport option
(`FSDoNotHideMapOnTeleport`) — do not auto-close the world-map floater
when a map-initiated teleport starts.

## Done (2026-12-31)

- **Friend**: the map lists the friends who are online and let us see them on
  the map. The one picked is tracked by `TrackAgent` and `FindAgent`, asked
  again every 29.7 s (`sl-viewer-map/src/track_friend.rs`), so the map, the
  minimap and the beam point at them across regions too. Tracking ends when
  they go offline or take the right away.
- **Landmark**: the map lists the own landmarks by name. The one picked is
  looked up, then selected and shown; Teleport goes by the landmark itself
  unless the coordinates were edited. Show on Map in the Places window tracks
  the landmark as well.
- **Event**: a click on an event or land-for-sale marker tracks its spot under
  its name (`sl-viewer-map/src/world_map/track.rs`, `world_map.rs`).
- **Show Selection** and **Clear** buttons, as in the reference.
- **Closing on teleport**: the map closes when the agent asks for a teleport,
  unless `FSDoNotHideMapOnTeleport` is on (Preferences has the checkbox).
- Combo lists of more than 20 rows scroll, for every combo.
- The map's side panel scrolls where the window is too low for it.
- The fake grid resolves a landmark in another of its regions, as both live
  grids do (`SimSession::set_other_regions`); it answered only for the
  region the agent was in.

A new end-to-end test (`tests/e2e/map_tracking.rs`) tracks a friend ten regions
away and a landmark, and teleports to it, on both fake grid flavours. Not
checked on a live grid.

Differences from the reference: a teleport does not close the About Land and
Region windows with the map, and a double click on an event does not open its
details.
