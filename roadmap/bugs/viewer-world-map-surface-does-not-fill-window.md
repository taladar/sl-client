---
id: viewer-world-map-surface-does-not-fill-window
title: The world map leaves bars above and below it in a tall window
topic: viewer
status: bugs
origin: a screenshot taken for viewer-world-map-tracking-teleport (2026-12-31)
refs: [viewer-world-map-floater, viewer-world-map-tracking-teleport]
---

Context: [context/viewer.md](../context/viewer.md).

## Observation

At its default size the World Map window has empty bars of about 40 px above
and below the map. The end-to-end test
`the_world_map_teleports_to_the_neighbouring_region` leaves a screenshot that
shows them (`world-map.png` among its artifacts).

## Cause, from the source

`surface_dimension` (`sl-viewer-map/src/world_map.rs`) caps each side of the
composited image at `MAX_SURFACE_PX`, 512 px, on its own. A surface about 400
wide and 590 high so gets an image of 400 by 512, which has another aspect
than the node, and the image node keeps the image's aspect.

The cursor's place is worked out over the whole node (`state.cursor`), so a
click may be read as a spot some way off the one under the cursor, the more
so the further it is from the middle. That is not measured yet.

## Fix

Scale both sides by one factor where the cap applies, so that the image keeps
the node's aspect, and test that a click near the top edge selects the spot
drawn there. The minimap has the same cap; check it as well.
