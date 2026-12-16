---
id: test-e2e-live-particle-emitters
title: Live end-to-end test of a particle stream through its updates
topic: test
status: done
origin: split out of test-e2e-sweep-live-grid (2026-12-16)
refs: [test-e2e-sweep-live-grid, viewer-ecs-idiom-audit]
---

Context: [context/automation.md](../context/automation.md).

[[viewer-ecs-idiom-audit]] moved the particle clouds onto their sources and
left `drive_particles` / `retire_orphaned_clouds` checked by unit tests only:
no grid at hand carried an emitter. What it asked of a live one was a stream
that does not flicker.

## Work

A `particles` probe (`Probe::Particles`, `ParticlesReadout`,
`Viewer::particles`, `sl-viewer-ctl particles`) lists each source's cloud by
its object's full id: its render entity, its live particles, whether it is
drawn, and a history the cloud keeps (`CloudHistory`): the frames it drew
particles in, how often it went empty after drawing some, and how often a
re-tuned system restarted its emitter. A steady stream keeps one render
entity and never empties, so a flicker is a count that climbs.

`tests/e2e/particles.rs`,
`a_steady_particle_stream_holds_through_its_updates_and_stops_when_told`
(`Need::LiveGrid`): at the seated crossing's build spot the avatar rezzes a
prim and writes a script into it that starts a stream (two small particles
every tenth of a second, each living three seconds) and then counts up in
the prim's floating text twice a second, so every text is a full update that
repeats the particle system. Over twelve such updates the stage wants the same
cloud, drawn, never emptied, never restarted and drawing frames. A touch then
stops the timer and the stream with a bare `llParticleSystem([])` and
owner-says `stopped`, so the update that stops it changes nothing else on the
prim; the cloud must be retired while the prim stays. The prim is deleted also
when a check failed.

## Two bugs it found

- **A stop alone never reached the emitter** (both grids). The object
  refresh skips the component helpers for an update it takes for motion
  alone (`TrackedObject::non_motion_blocks_changed`), and the particle block
  was not among the blocks it compared: its doc listed particles among the
  extra parameters, which they are not. So `llParticleSystem([])`, or a
  re-tune, with nothing else changed left the old stream drawing. The first
  OpenSim run failed this way on both backends. `TrackedObject` now keeps the
  particle block and the gate compares it
  (`starting_retuning_or_stopping_an_emitter_is_a_change`).
- **Second Life drained the stream at every update.** Its updates carry the
  source's age in `start_age` (0.02, 0.53, 1.04 s…), and `drive_particles`
  cleared the particles and restarted the emitter on any difference in the
  system: 15 restarts over 12 updates and 4 live particles where OpenSim kept
  58. A changed system is now taken in place (`retune`), as the reference's
  `LLViewerPartSourceScript::unpackPSS` re-reads an existing source: the
  particles out keep flying, the timing starts over only when a source with a
  finite life has its `max_age` or `start_age` changed, and the sprite is
  resolved again only for another texture
  (`a_retuned_system_keeps_the_stream_unless_its_life_changed`).

`book/src/gridspec/objects.md` § A particle source in its updates records both
grids' blocks. The fake grid does not imitate Second Life's advancing
`start_age`.

## Runs

- OpenSim: the first run held the stream (one cloud, 0 emptied, 0 restarts,
  58 live) and failed the stop on both backends; with the gate fixed, both
  backends passed, twice under `--stress-count 2` with a text-setting stop and
  then with the bare one; with `retune` too, both passed again (process 40 s,
  in-process 38 s, 56 live particles after the updates).
- aditi: the first run failed on the process backend, 15 restarts over 12
  updates; with `retune`, both backends passed (process 360 s, in-process
  309 s), 0 restarts and 40 and 52 live particles after the updates, the stop
  retiring the cloud.
