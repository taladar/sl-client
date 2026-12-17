---
id: viewer-in-world-sounds
title: In-world spatial sounds
topic: viewer
status: done
origin: user request (2026-07)
blocked_by: [viewer-audio-backend]
---

Context: [context/viewer.md](../context/viewer.md).

3-D positional sound from the world: `llTriggerSound` one-shots, looped and
attached object sounds, collision sounds — the layer that makes a region feel
inhabited rather than silent.

The **receive protocol is done** (`protocol-22`) and entirely unconsumed by the
viewer: `Event::SoundTrigger` (sound, owner, object, parent, region handle,
position, gain), `Event::AttachedSound` with `SoundFlags` (LOOP / SYNC_MASTER /
SYNC_SLAVE / SYNC_PENDING / QUEUE / STOP), `Event::AttachedSoundGainChange`, and
`Event::PreloadSound` — plus the per-object `sound` / `gain` / `sound_flags` /
`sound_radius` fields that already ride along on every `Object`. The send side
exists too (`Command::TriggerSound`), so gestures and scripted client sounds
have a path out.

Scope on top of [[viewer-audio-backend]]: spatialise each source against the
listener, distance attenuation and rolloff (match the reference's curve — SL
content is authored against it), attached sounds that follow their object as it
moves and stop when it is removed, looped sounds with the sync master / slave
and queue semantics the flags describe, `PreloadSound` prefetch so a triggered
clip is not late, and collision sounds (the P31 `avian3d` contacts are already
there to hang them on).

Two policies worth deciding early: **parcel-local sound** — the `SOUND_LOCAL`
bit in the parcel overlay grid that [[viewer-parcel-overlay-decode]] decodes,
which
clamps a parcel's audio to its boundary — and the source budget (SL scenes can
easily ask for more simultaneous sounds than any device wants; the reference
caps and evicts by priority and distance). Muting (per-object, per-owner, the
mute list) belongs here too.

## Beyond the reference: occlusion

Distance attenuation is the floor, not the ceiling. **Steam Audio is Apache-2.0
with full source** and the `audionimbus` binding already supports Bevy 0.19,
giving HRTF plus **occlusion and transmission against real geometry** — sound
muffled by the prim wall between you and the emitter, which no SL viewer does.
The reason it is tractable here: `audionimbus` exposes a **`CustomRayTracer`**,
so it can query the **avian3d/parry BVH we already maintain** for the prim world
rather than building and re-committing its own acoustic scene every time a prim
moves — which is exactly what would otherwise kill the idea in SL, where
geometry is rezzed and animated constantly.

Treat it as **phase 2 behind a toggle**: phase 1 is pan + distance + a low-pass,
phase 2 adds occlusion/transmission and binaural HRTF for the nearest few
emitters, with reflections/reverb last (most expensive). Open questions worth
knowing before committing: nobody has benchmarked ray queries at SL prim
densities, and **SL carries no acoustic material metadata**, so the material
model has to be synthesised (from the prim material enum, or just a default) —
a design decision, not a lookup.

Reference (Firestorm, read-only): `llaudio/llaudioengine_*`, `lldeferredsounds`,
`LLViewerObject::setAttachedSound`.

Builds on: `protocol-22` sound-receive, `sl-asset` fetch, and the P31 physics
contacts.

Deps: [[viewer-audio-backend]] (device, decode, listener, mixer).

## Progress (2026-08-10)

Shipped: `sound_cache.rs` (shared fetch/decode/cache of `AssetType::Sound` over
`ViewerAsset`, parked until cap + device sample rate) and `world_sounds.rs` —
`SoundTrigger` one-shots, `AttachedSound` (looped, follows its object, `LOOP` /
`STOP`), `AttachedSoundGainChange`, `PreloadSound`, and mute-list muting (owner
or object). The mixer's own priority pool handles the source budget; two new
`sl-audio` mixer methods (`set_voice_position` / `set_voice_gain`) let attached
loops follow and re-gain without a restart.

- **Parcel-local `SOUND_LOCAL`** is faithful to the reference's
  `LLViewerParcelMgr::canHearSound`: the own-parcel bitmap
  (`ParcelInfo::contains_point`), the agent parcel's flag, and the overlay
  per-square `sound_local` bit at the source. One-shots are dropped when
  inaudible; attached sounds are driven to silence (time-coherent) and return on
  re-entry. No flood-fill needed (the reference anchors on the agent's own
  parcel, which we know exactly).
- **Collision sounds** are the viewer-*synthesized* layer only: a scripted
  `llCollisionSound` already arrives as an ordinary `SoundTrigger`.
  Material-pair defaults (Firestorm `sound_ids.cpp`, reduced to the primary
  object's material) play on avian `CollisionStart`, gated by a per-pair
  cooldown. `physics.rs` now puts `CollisionEventsEnabled` on every physical
  prim. Coverage is prim–prim (avatars/terrain carry no collider); no
  impact-scaled gain (kinematic bodies give avian no reliable contact velocity).
  **Removed** by [[test-e2e-live-collision-sounds]] (2026-12-17): the
  reference makes no collision sound of its own. The simulator triggers each
  as a `SoundTrigger` naming a material-pair sound, and this layer played a
  second sound for each impact and one at each bounce. `EnableCollisionSounds`
  now gates the grid's material-pair triggers, as in the reference.

Deferred (own follow-ups): sample-accurate **sync-master/slave & queue**
phase-locking across objects, and the **phase-2 occlusion / HRTF** pass (Steam
Audio) the task describes.
