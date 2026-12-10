---
id: server-os-teleport-object-far-region
title: Measure and imitate osTeleportObject to a region that does not touch the object's
topic: server
status: done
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

## Done (2026-12-10)

- **Region:** the local OpenSim has a fifth region, Far West Region at
  998,1000 (`Regions.ini`, port 9004), two west of Default Region and touching
  no other region, so no existing region gained a neighbour. The conformance
  fake grid has its stand-in, Fake Region Two West (`fake::TWO_WEST_REGION`),
  allowing `osTeleportObject` as its probe regions do.
- **Probe** `events/os-teleport-far` (Mover A linked to Child B, Relay C that
  stays put; the Mover `library: opensim`). Legs: `far` (A teleports itself to
  its own place two regions west, waits, and teleports itself back the same
  way), `diagonal` (the same one region north-east) and `beyond` (five west,
  where no region is). The Mover reports how many regions east and north it
  arrived, how far from its own place there it stood (`drift`), and keeps both
  in its description, so XEngine's restart on arrival still reports where it
  went.
- **Measured** (YEngine twice, XEngine twice, aditi, both fake flavours):
  OpenSim answers 0 and goes to the region two away and to the corner
  neighbour, landing exactly at the point, and back the same way, answered 0;
  `CHANGED_REGION` in both prims there and `CHANGED_REGION | CHANGED_TELEPORT`
  back home, as for a neighbour. Five west: 0, and it stays. XEngine restarts
  the scripts on each arrival. On Second Life the Mover does not compile.
- **Fake grid:** `ObjectCrossing` keeps the offsets of every other region of
  the grid (`regions`, from `object_crossing::region_offsets`), where it kept
  the touching ones. A move past an edge still `enters` only a region that
  touches this one, at a side or a corner; `teleport_reaches` and
  `may_teleport` take whatever region holds the point, and
  `script_physics::teleport_object` and `release_teleports` use them. `pack`
  takes the destination from the region holding the object, and the crossing
  shifts by any number of regions. Unit tests in `object_crossing` and
  `script_physics`, and `tests/scripts.rs`
  `an_object_teleports_itself_two_regions_away_on_opensim`. The fake-opensim
  transcript matches YEngine's but for the `diagonal` leg, where the
  conformance fake grid has no region.
- **Book:** three rows in `gridspec/lsl.md` § `changed`: what a viewer's
  change raises, `simulator/lsl-engine.md`'s OSSL paragraph, and the probe
  chapter's notes (XEngine's restart, the `[OSSL]` setting, the regions it
  needs).
