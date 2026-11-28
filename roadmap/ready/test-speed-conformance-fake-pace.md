---
id: test-speed-conformance-fake-pace
title: Offline conformance cases use fake-grid timing windows instead of the live-grid ones
topic: test
status: ready
origin: commit-time investigation (2026-11-27), agenda task "make work on sl-client faster"
---

Context: [context/test.md](../context/test.md).

The 190 offline `sl-conformance` tests take about 192 test-minutes of the hook
run. `act()` is `act_until(.., |_| false)` and runs the full 20 s
`ECHO_WINDOW`; `ask`/`watch` take a fixed 6 s, `listen(.., |_| false)` 30 s,
`listen_on` 5+1 s, plus `SETTLE` and named pauses. Only `Pace`
(`object_rez_derez.rs`) is scaled for the fake grid, which answers in
milliseconds.

Extend `Pace` to cover `ECHO_WINDOW`, `LISTEN`, `SETTLE`, `UNANSWERED_WINDOW`,
`PUSH_WINDOW` and the named pauses; the fake grid gets short values and live
grids keep theirs. Do groups, friends_presence and inventory_mutations first
(about 60 % of the time). Also make the fake grid's 60–100 s inactivity
timeouts in `sl-fake-grid/src/imitates.rs` (friends_presence vanish,
circuit_silence) configurable and short offline. The wire behaviour stays the
same; only the duration changes.

Guard: each shortened window must still fail the case when the reply is wrong
or missing.

## Done so far (2026-11-28)

`groups`, `friends_presence` and `inventory_mutations` each carry a
per-grid `Windows` set (live constants on a live grid, a fraction on the fake
grid). `groups` went from 1224 / 1164 s to 415 / 409 s per flavour. The
vanishing, logout, tracking and relogin waits of `friends_presence`, and
`groups`' founding wait when no group was made, keep their live windows.

Still to do: the other slow offline cases (avatar_presence, agent_movement,
terrain_editing, outfits, local_chat, inventory_offers, circuit_silence
excepted since it measures the inactivity timeout itself), and the
configurable fake-grid inactivity timeout for `friends_presence`' vanish leg.

## Second pass (2026-11-28)

- `avatar_presence` has a `Windows` set for its fixed listens: settle, idle,
  track, arrival, between teleports and departure. Each fake window still
  covers the flavour's coarse interval (4.5 s on fake OpenSim) at least once,
  and the idle leg's covers it twice.
- `agent_movement` only shortens its arrival settle. Its legs measure
  distances, speeds and drift that depend on how long a control is held.
- `terrain_editing` shortens each leg's listen and the refused-transfer wait.
  The RAW heightmap's transfer is real work and ends when it is done.
- `outfits` shortens its leg and arrival listens.
- `local_chat` and `inventory_offers` already used fake pacing. Their time is
  the climbs and the offers themselves.
