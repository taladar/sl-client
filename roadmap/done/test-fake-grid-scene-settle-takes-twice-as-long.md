---
id: test-fake-grid-scene-settle-takes-twice-as-long
title: A probe run's scene settle takes 10 s on the fake grid, 5 s on OpenSim
topic: test
status: done
origin: server-fake-grid-estate-actions (2026-12-07)
refs: [server-fake-grid-estate-actions]
---

Context: [context/test.md](../context/test.md).

## Observation

The `lsl-probes` runner settles each avatar into the scene
(`support::settle_scene_observing`: drain the object stream until it is idle
for `SETTLE_IDLE`, 5 s, within `SETTLE_WINDOW`, 15 s; walk to the build
position; drain again). Measured on 2026-12-07 from the runs' logs:

- `fake-opensim`: login to "the avatar's spot between probes" about 10 s for
  each avatar, at the start and again after a restart;
- the local OpenSim: about 5.4 s.

After a region restart the runner settles the owner, logs the other avatar
back in and settles it before it chats the line `persistence/restart` waits
for. On the fake grid that came about 25 s after the owner's return, past the
probe's patience of 40 counts (a 1 s timer and a 1 s `no_sensor`, about
20 s): the probe timed out and heard the line after its end, a run with two
`end`s. Its patience was raised to 80 counts (re-recorded on the local OpenSim
and both fake flavours), which hides the gap from that probe, not the gap.

## What

Find what keeps the fake region's stream from going idle sooner (a second
drain that never finds the scene quiet? the walk?) and whether it is the fake
grid or the runner that differs, and fix it there; every probe run on the fake
grid spends the difference twice a probe.

## Done (2026-12-08)

Not the fake region, the runner: it gives the fake grid a build position
(`lsl_probes::FAKE_BUILD_POSITION`, south of the arrival point) and the local
OpenSim none (its anchor is the workspace's test object). With a build
position `settle_scene_observing` drains a second time after aiming the
camera (and once more after a walk), each drain ending on a 5 s quiet gap, so
10 s where OpenSim's single drain takes 5. The runner now settles the fake
grid with the 1 s gap the other cases use (`lsl_probes::settle_idle`,
`object_rez_derez::FAKE_SETTLE_IDLE`): 2 s a settle, measured on both fake
flavours. `persistence/restart`, `persistence/lists` and `events/other-avatar`
were re-recorded on both: the restart probe's line now comes well within the
patience it had before, and the other avatar reads 4 m from the probe as the
owner does, where the old record had it at 1 m.
