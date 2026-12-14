---
id: test-e2e-live-opensim-estate-owner
title: Live end-to-end tests on the local OpenSim as the estate owner — terrain and parcel write paths
topic: test
status: done
origin: split out of test-e2e-sweep-live-grid (2026-12-14)
refs: [test-e2e-sweep-live-grid, viewer-region-options-terrain,
  viewer-terrain-edit-brushes, viewer-terrain-edit-bake-revert,
  viewer-parcel-join-split]
---

Context: [context/automation.md](../context/automation.md).

The first group of [[test-e2e-sweep-live-grid]]: what only an estate owner's
login can prove, on the local OpenSim, where the `estate-owner` avatar owns
every region's land. No test claimed rationd's `account:opensim-estate-owner`
pool before these.

- [[viewer-region-options-terrain]] and [[viewer-terrain-edit-bake-revert]]:
  the Terrain tab's RAW download and upload and its Bake reach the grid, and
  the Land tool's raise and revert, applied to a drawn rectangle, move the
  ground the viewer has there — up, then back toward the baked ground. The
  RAW uploaded back at the end leaves the region's ground as it was found.
- [[viewer-terrain-edit-brushes]] and [[viewer-parcel-join-split]]: a drag
  on the ground selects the rectangle drawn; Subdivide makes it a parcel of
  its own, and Join over it and its neighbour makes it one parcel again.

The automation could only click, hover and drop on the ground, so the drag is
a new ground action: a press on one point of the ground, dragged to another
and released there.

The estate tab's write paths ([[viewer-region-options-estate]]) went to
[[test-e2e-live-opensim-estate-tab]].

## Done

- `RequestBody::GroundDrag` (`sl-automation-proto`), played by the world
  executor as a drop gesture between two ground aims taken from one camera
  pose, the end aimed first with a reveal that frames both ends
  (`GroundAim::framing`); `GroundHandle::drag_to` in the driver.
- The fake grid answers a `ParcelPropertiesRequest` rectangle over several
  parcels as OpenSim does: one reply a parcel, each `Multiple`
  (`SceneFixtures::parcels_in_rect`). It answered from the rectangle's
  centre alone, so the viewer greyed Join on any selection there.
- `tests/e2e/land_owner.rs`: the ground (RAW download, bake, Raise ×2 on an
  8 m square ahead of the avatar, Revert back to the bake, Raise again, RAW
  upload back) and the parcels (whole parcel, Subdivide, the land beside 64 m²
  smaller, the square 64 m², Join over it and a 4 m strip, whole again). Each
  on the fake grid as its estate owner, and on the local OpenSim, where the
  `live-opensim` profile claims `account:opensim-estate-owner`.

## Verified

- Fake grid, release, both backends: the four stages pass (about 12 s each).
- Local OpenSim, `SL_E2E_GRID=opensim --profile live-opensim`, both backends:
  all four pass (16–42 s); `Default Region` keeps one 65,536 m² parcel
  afterwards.
- Unit tests: the request's round trip, the driver's drag request, the drag's
  aim through the fixture world's pick (both ends land, a drag across two
  regions or off the square refused), `parcels_in_rect`.
