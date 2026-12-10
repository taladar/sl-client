---
id: server-os-teleport-object-crossing
title: Measure and imitate osTeleportObject to a point in a neighbouring region
topic: server
status: ready
origin: server-world-changed-object-crossing (2026-12-10)
refs: [server-world-changed-object-crossing, server-lsl-lib-physics-vehicles]
---

Context: [context/server.md](../context/server.md).

## What

`osTeleportObject` to a point off the region is OpenSim's crossing
(`SceneObjectGroup.TeleportObject`'s cross-region half, with a 20 s cooldown
per mover and the `OSTPOBJ_STOPONFAIL` flag). The fake grid answers it −1
(`script_physics::teleport_object`). Since
[[server-world-changed-object-crossing]] the fake grid carries an unworn
object into a neighbour (`sl_fake_grid::object_crossing`), so it could take
this crossing too, but what OpenSim answers and raises for it is not measured.

## Scope

- **Measure** on the local OpenSim under both engines: a probe whose object
  `osTeleportObject`s itself, and another object, to a point a few metres into
  a neighbour. Record the return value, whether it crosses, the `changed` bits
  in each prim (`CHANGED_REGION`, `CHANGED_TELEPORT`), and a second call within
  20 s.
- **Write it down** in `book/src/gridspec/lsl.md`.
- **Fake grid:** have `teleport_object` file a departure
  (`ObjectCrossing::depart`, through `object_crossing::may_cross`) where
  OpenSim crosses, and test it in `sl-fake-grid/tests/scripts.rs`.
