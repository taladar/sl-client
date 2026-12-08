---
id: server-fake-grid-telehub-routing
title: Fake grid — route a scripted teleport by a telehub placed as Mauve's
topic: server
status: ideas
origin: server-lsl-scripted-teleport-unmodelled (2026-11-10)
refs: [server-lsl-scripted-teleport-unmodelled, gridspec-estate,
  server-fake-grid-teleport-edges, server-fake-grid-telehubs]
---

Context: [context/server.md](../context/server.md).

Since [[server-fake-grid-telehubs]] the fake grid keeps a region's telehub (the
object and its spawn points, from a fixture and the estate's `telehub`
methods), routes a login, a teleport to a location and a landmark teleport by
it where the region's estate does not allow direct teleport (OpenSim's
`CheckAndAdjustTelehub` and `CheckLocalTPLandingPoint`), and lists it on the
world map. What is left is the scripted teleport and the probe region.

aditi's Mauve has a telehub, and `experience/powers` lands every scripted
teleport inside the region by one of its spawn points, 18 to 69 m from the aim,
and refuses a teleport that would bring the avatar no closer with `Could not
teleport closer to destination` (`book/src/gridspec/lsl.md`).

## What to do

- Route `llTeleportAgent` and `llTeleportAgentGlobalCoords` through the
  telehub as `teleport_session` routes a client's teleport, where the region
  routes one.
- Give the Second-Life-flavoured probe region a telehub placed as Mauve's, and
  an estate without direct teleport, once Mauve's telehub and spawn points are
  measured (where they stand, and whether Second Life exempts an estate manager
  as OpenSim does from a local teleport's routing and not from an arrival's).
- Retire `experience/powers`' accepted entry in `probes/accepted.toml`, which
  names this task.
