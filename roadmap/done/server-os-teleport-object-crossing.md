---
id: server-os-teleport-object-crossing
title: Measure and imitate osTeleportObject to a point in a neighbouring region
topic: server
status: done
origin: server-world-changed-object-crossing (2026-12-10)
refs: [server-world-changed-object-crossing, server-lsl-lib-physics-vehicles, server-os-teleport-object-far-region]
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

## Done (2026-12-10)

- **Probe** `events/os-teleport-crossing` (Mover A linked to Child B, Relay C
  that stays put; `library: opensim`). Legs: `inside` (two in-region calls in
  one event), `self` (2 m past the nearest edge with a neighbour), `again`
  (the same ~11 s later), `other` (the Relay teleports A, then says the answer
  and numbered beats every 0.1 s), `void` (2 m past the nearest edge with no
  neighbour). The stock `[OSSL]` allows the function only the estate's owner
  and managers, so the local OpenSim now has `Allow_osTeleportObject = true`
  (noted in `fixtures.toml`'s `lsl_settings`, so in the transcript headers),
  and the conformance fake grid's start and east regions allow it likewise
  (`fake::probe_ossl`).
- **Measured** (YEngine three times, XEngine, aditi, both fake flavours):
  in-region calls answer 1 and both move; a crossing answers **0** and goes
  through, `CHANGED_REGION` in both prims there and
  `CHANGED_REGION | CHANGED_TELEPORT` back home, as `llSetPos`'s; a second
  crossing 11 s later goes through too. OpenSim's code names cool-downs (1 s,
  20 s) in `Scene.InTeleportTargetsCoolDown`, but nothing ever writes its
  cache, so neither holds; the fake grid's −2 within a second was wrong and is
  gone. Over a void edge: 0, the object stays. XEngine restarts the scripts on
  each arrival, as for every crossing. On Second Life it does not compile.
  `OSTPOBJ_STOPONFAIL` only matters when a found neighbour refuses the object,
  which the probe cannot provoke.
- **Timing:** the Relay's answer, said in the same event as its call, reached
  the Mover before it left in all three YEngine runs, and no beat 0.1 s later
  ever did. The first fake-opensim run missed the answer, the crossing made at
  the end of the call's own tick, before the next 100 ms async pass delivered
  chat. `sl_fake_grid::object_crossing::HeldTeleport` now holds the crossing,
  the object in transit where it was (another call answers −1), until the
  async pass after the call (`Engine::holds_pass`, `release_teleports` in
  `cross_departures`); `RegionHost` carries the tick it runs, since the lent
  engine's place-holder reads tick 0.
- **Fake grid:** `script_physics::teleport_object` answers 0 off the region,
  holds the crossing into a touching neighbour, or stops the object where it
  is otherwise (`land`, `stop`). Unit tests in `script_physics`, and in
  `tests/scripts.rs`
  `an_object_teleports_itself_into_the_next_region_on_opensim` (a void
  teleport, then a second box teleports it east and says the answer
  in the same event, which it must hear). The fake-opensim transcript now
  matches YEngine's but for the region's layout (which edges have
  neighbours) and the `vary` fields.
- **Book:** four rows in `gridspec/lsl.md` § `changed`: what a viewer's
  change raises, `simulator/lsl-engine.md`'s OSSL paragraph, and the probe
  chapter's `[OSSL]` note.
- **Follow-up:** a point beyond the touching regions, which OpenSim would
  reach if a region held it, is
  [[server-os-teleport-object-far-region]].
