---
id: test-e2e-live-collision-sounds
title: Live end-to-end test of two physical prims' collision sound
topic: test
status: done
origin: split out of test-e2e-sweep-live-grid (2026-12-17)
refs: [test-e2e-sweep-live-grid, viewer-perf-custom-static-raycast-index, viewer-in-world-sounds, viewer-preferences-audio-tab]
---

Context: [context/automation.md](../context/automation.md).

[[viewer-perf-custom-static-raycast-index]] left the collision sounds unit
tested only: two colliding server-physical prims were needed, and its open
decision 1 asked whether the viewer's own contact test was faithful at all,
or whether collision sounds should come from the server's sound triggers.

## Work

The reference answers it: Firestorm makes no collision sound of its own.
The simulator triggers each as a `SoundTrigger` naming a material-pair sound
(OpenSim's `CollisionSounds`, Second Life's `SND_<A>_<B>`), and
`process_sound_trigger` drops one while `EnableCollisionSounds` is off
(`LLMaterialTable::isCollisionSound`).

`world_sounds` now holds both grids' material-pair tables
(`COLLISION_SOUNDS`, 28 each) and drops a trigger naming one of them while
the setting is off. Every collision sound it queues writes a
`CollisionSoundQueued`, which the automation logs on its sound stream as
`collision_sound`. The viewer's own layer is removed: `ingest_collisions`,
its material table, cooldowns and contact edges, `DynamicColliders::
contact_pairs` and the two `ObjectState` lookups only it used. The setting's
description says it is the grid's sound.

`tests/e2e/collisions.rs`,
`two_physical_prims_meeting_sound_as_the_grid_triggers_it`
(`Need::LiveGrid`): at the seated crossing's build spot the avatar rezzes a
prim, flattens it by script into a physical 4×4 m slab, rezzes a second on
it and writes a script into that one that lifts it three metres and makes it
physical, and on a touch throws it up again with an impulse. Over a touch
the stage counts, from the viewer's event log, the collision sounds the grid
triggered (any object's), those for the two prims, and the sounds the viewer
queued. With the setting on, the grid must have triggered one for the prims
and the viewer must have queued exactly as many as the grid triggered. With
it off (written through the automation), the grid still triggers one and the
viewer queues none. Both prims are deleted also when a check failed.

## The bug it found

On the local OpenSim, before the removal, a touch drop that the grid
answered with one wood-on-wood trigger had the viewer queue four collision
sounds: the grid's, and three of its own at the contact and the bounces.
On a drop the grid answered with nothing, it queued one of its own. With
the layer gone both backends queue the grid's one.

## Two things the stage had to learn

- A prim dropped onto a 0.5 m cube rolls off onto the ground, whose sound
  on OpenSim is no material pair's. Hence the slab.
- OpenSim plays a sound only for a contact that starts, and a prim whose
  physics is switched off and on while resting on the slab keeps the slab
  among its contacts, so it lands on it again in silence. Hence the impulse,
  which keeps the prim physical while it leaves the slab.

`book/src/gridspec/avatars.md` § Effects and sounds records both grids'
triggers, including that each grid's ground sound is in neither table (so
the setting does not silence it, in the reference either), and that Second
Life's gains go past 1, which the reference and our mixer clamp.

## Runs

- OpenSim: before the removal (process backend) the viewer queued 4 for the
  grid's 1; after it, both backends passed (process 57 s, in-process 43 s):
  1 triggered and 1 queued on, 1 triggered and 0 queued off.
- aditi: both backends passed (process 307 s, in-process 272 s), the same
  counts; Second Life sent `SND_WOOD_WOOD` for the slab and
  `SND_STONE_DIRT_02` for the ground.
