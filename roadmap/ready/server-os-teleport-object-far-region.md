---
id: server-os-teleport-object-far-region
title: Measure and imitate osTeleportObject to a region that does not touch the object's
topic: server
status: ready
origin: server-os-teleport-object-crossing (2026-12-10)
refs: [server-os-teleport-object-crossing, server-world-changed-object-crossing]
---

Context: [context/server.md](../context/server.md).

## What

OpenSim's `osTeleportObject` to a point off the region asks the grid for
whatever region holds that point (`EntityTransferModule.GetObjectDestination`,
`GridService.GetRegionByPosition`), however far away, and crosses the object
into it. The fake grid's object crossing (`sl_fake_grid::object_crossing`)
only knows the regions that touch the object's, so since
[[server-os-teleport-object-crossing]] a point beyond them is answered 0 and
the object stays where it was, as it does where no region holds the point.

## Scope

- **Measure** on the local OpenSim under both engines: `osTeleportObject` of
  an object to a point in a region two steps away (the local grid has only
  the 2×2 megaregion, so a further region would have to be added for it), and
  to a point in the diagonal neighbour. Record the answer, whether it gets
  there, and the `changed` bits.
- **Write it down** in `book/src/gridspec/lsl.md` beside the
  `events/os-teleport-crossing` rows.
- **Fake grid:** let a held teleport (`HeldTeleport`) cross into any region of
  the grid that holds the point, not only a touching one, if OpenSim does.
