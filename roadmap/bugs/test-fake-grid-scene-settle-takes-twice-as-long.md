---
id: test-fake-grid-scene-settle-takes-twice-as-long
title: A probe run's scene settle takes 10 s on the fake grid, 5 s on OpenSim
topic: test
status: bugs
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
