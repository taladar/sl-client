---
id: server-fake-grid-telehubs
title: Fake grid — a region's telehub, and anyone setting home on its parcel
topic: server
status: done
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

## Outcome (2026-12-08)

- The new `sl-fake-grid` `telehubs` module keeps a region's telehub
  (`SceneFixtures::telehub`: its linkset root's id and OpenSim's spawn points,
  each a yaw, pitch and distance in the telehub's frame) and answers the
  estate's five `telehub` methods for an estate manager, the record sent after
  each as OpenSim's `HandleOnEstateManageTelehub` sends it, nothing for an
  unknown object or spawn index, nothing to a resident. Second Life's side is
  unmeasured and `FakeSl` answers as OpenSim.
- Set Home: `HomePolicy::telehub_parcel_open` lets anybody set home on the
  telehub's parcel on the OpenSim flavour.
- Measured on the local OpenSim: `SpawnPointRouting` is the default `closest`,
  and the estate allows direct teleport, so nothing is routed there. The fake
  grid routes a login, a location and a landmark teleport to the closest spawn
  point only where the estate does not allow direct teleport, and a local
  teleport by `CheckLocalTPLandingPoint` (managers and lures exempt, refused
  when no closer). A scripted teleport is not routed; that and a Mauve-placed
  telehub on the probe region stay with [[server-fake-grid-telehub-routing]].
- The world map lists telehubs as each grid does (`TelehubItems`).
- The conformance grid's `FakeOpensim` start region has the live Default
  Region's telehub; the `estate` census drops its exemption, gains a `telehub`
  leg (A reads the telehub, held on OpenSim and `FakeOpensim`), and
  `b_set_home_told_b` is re-measured on the local OpenSim as the keyed alert the
  `HomeLocation` capability brings since the client moved to it (2026-10-19).
