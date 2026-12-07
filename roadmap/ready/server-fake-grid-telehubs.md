---
id: server-fake-grid-telehubs
title: Fake grid — a region's telehub, and anyone setting home on its parcel
topic: server
status: ready
origin: server-fake-grid-estate-actions (2026-12-07)
refs: [server-fake-grid-estate-actions, gridspec-estate]
---

Context: [context/server.md](../context/server.md).

## What

The fake grid has no telehub. On the live OpenSim the Default Region's telehub
stands on its centre parcel, and `LandManagementModule.ClientOnSetHome` lets
anybody set home on a parcel holding the region's telehub (its rule (d)). So
the `estate` census's B sets its home at the region's centre there, "Home
position set.", where the fake grid refuses it, "You are not allowed to set
your home location in this parcel." — the census exempts
`b_set_home_told_b` on `FakeOpensim` (`NOT_IMITATED_AS_OPENSIM` in
`sl-conformance/src/cases/estate.rs`) until the fake grid has one.

## How

- A telehub in the region's fixture (the object, its spawn points), what the
  `telehub` estate methods (`info ui`, `connect`, `delete`, `spawnpoint add`,
  `spawnpoint remove`) answer per flavour, and `TelehubInfo`.
- `agent_requests::set_home` allowing anybody on the telehub's parcel, on the
  OpenSim flavour (Second Life's rule unmeasured; it lets the land's owner
  alone, `HomeLocationLimits`).
- Arrivals at a region with a telehub landing at a spawn point, where the
  grid routes them so (measure first: the local OpenSim's
  `[Startup] SpawnPointRouting`).
- Give the conformance grid's start region the telehub the live Default
  Region has, and drop the census exemption.
