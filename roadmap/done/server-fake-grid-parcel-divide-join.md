---
id: server-fake-grid-parcel-divide-join
title: Fake grid — divide and join parcels
topic: server
status: done
origin: gridspec survey (2026-10-03)
refs: [gridspec-survey, server-fake-grid-agent-avatars-shared]
---

Context: [context/server.md](../context/server.md).

## What

`DivideParcel` / `JoinParcels` are unhandled. Bitmap surgery, local id
allocation, overlay re-send, pushes to occupants.

## How

Implement the behaviour the discovery task measured and the book's
`gridspec` chapter records, per `ImitatedGrid` flavour (a row in
`sl-fake-grid/src/imitates.rs` for every divergence), and hold it to the
measurement with the discovery task's conformance cases run against
`FakeSl` and `FakeOpensim`. See `roadmap/context/gridspec.md`.

## Measured (2026-10-05, [[gridspec-parcel-management]])

OpenSim answers neither message: it re-sends the overlay, nothing else.
Second Life is unmeasured. `book/src/gridspec/land.md` § Dividing and joining.

## From gridspec-land-transactions (2026-10-17)

`land-transactions` divides its plot off the region on OpenSim, so it cannot
run against either fake flavour until this lands: add it to the offline list
for both (`sl-conformance/src/fake.rs`) here, with the fake grid's land rules
(`sl-fake-grid/src/land_sales.rs`) already in place.

## From server-fake-grid-parcel-on-movement (2026-11-06)

The fake grid now walks an avatar and pushes each parcel it walks onto, with
each flavour's sequence ids, but `parcel-crossing` still cannot run offline:
it divides its line off the region on OpenSim and needs a line on the start
region, which the shared fake grid's catalogue does not have. Once a divide
works, add `Grid::FakeSl` / `Grid::FakeOpensim` to its `grids()` and
`"parcel-crossing"` to `OFFLINE_CASES`, so its `CROSSING_PUSH` holds the
fake flavours too.

## From server-fake-grid-agent-avatars-shared (2026-11-06)

`parcel-privacy` is the next case waiting on a divide: the fake grid hides a
resident on a parcel whose `SeeAVs` is off on `FakeOpensim`
(`PresencePolicy`), but the case chops a corner off the region's parcel to
make one, so it is OpenSim-only. Once a divide is answered, add it to the
offline list for `FakeOpensim`.

## From server-lsl-lib-ossl-land-writers (2026-11-15)

`osParcelJoin` and `osParcelSubdivide` do OpenSim's land-module surgery on
the fake grid (`scripts::land_writers::join_parcels`, `subdivide_parcel`):
blocks and dwell merged into the largest, a cut given the next local id, a
new listing, no landing point and no search flag, both parcels sent to the
avatars on them and every viewer the overlay. A viewer's `DivideParcel` /
`JoinParcels` can share them once its own rules (measured: OpenSim answers an
ordinary resident with the overlay alone) are in.

## Done (2026-12-07)

- **Measured the refusal on Second Life** with a new census,
  `parcel-divide-join-refused` (a resident divides the region centre's 4 m
  square off somebody else's parcel, then joins the whole region; on the fake
  grid the secondary, since the primary is the estate owner). aditi alerts
  "Cannot subdivide land.\nYou do not have permission to subdivide your group
  land." (the parcel was a group's sandbox) and "Not enough leased parcels in
  selection to join."; OpenSim says nothing; neither pushes a record or the
  overlay. The overlay the 2026-10-05 note took for OpenSim's answer was the
  arrival burst's last chunks and the neighbours' over their child circuits:
  the census now listens those out and reads the root region's overlay only.
- **sl-fake-grid**: the new `land_shapes` module holds the bitmap surgery
  (`subdivide`, `join`, `Blocks`), shared by `osParcelSubdivide` /
  `osParcelJoin` and the new `parcel_edits` handlers for `DivideParcel` and
  `JoinParcels`, which follow `LandManagementModule.Subdivide` / `Join`:
  `Math.Round`'s half-to-even rounding, the owner or the estate owner (no group
  powers, no estate managers), the whole rectangle on one parcel, the join's
  4 m column walk and largest-first master, the same owner throughout. Per
  flavour through `ParcelPolicy::divide_refused_told` and `join_count`
  (`JoinCount::AllParcels` / `OwnLand(alert)`). A new
  `RegionChange::ParcelToOccupants` pushes a reshaped parcel to the avatars on
  it alone (`SendLandUpdateToAvatarsOverMe`), where `ParcelChanged` reaches the
  whole region on OpenSim; the OSSL writers and a parcel environment change
  use it too.
- `parcel-divide-join` and `parcel-crossing` run on both fake flavours,
  `parcel-privacy` on `FakeOpensim` (`SINGLE_FLAVOUR`: no land of the avatars'
  own on Second Life), all four cases in the offline list.

Not done: `land-transactions` divides its plot on `FakeOpensim` now but still
differs from the measured tables in four places, and `FakeSl` has no stand-in
for aditi's sandbox — [[server-fake-grid-land-transactions-offline]].
