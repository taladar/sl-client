---
id: test-speed-conformance-fake-pace
title: Offline conformance cases use fake-grid timing windows instead of the live-grid ones
topic: test
status: done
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

## Third pass (2026-12-13), closing the task

Guided by the JUnit report of the hook run of `466fd9a9`
(`scripts/slowest-tests.py`): `sl-conformance::offline` was still 190.9 of the
run's 301.7 test-minutes, `group_chat` the slowest test at 8 minutes per
flavour.

- **The fake grid's inactivity timeout is configurable**:
  `FakeGridBuilder::inactivity_timeout` replaces the imitated grid's 100 s /
  60 s, and a case asks for it with `GridTest::fake_inactivity_timeout`
  (`FakeGridHarness::start` now takes the case, for its roles and this).
  `friends_presence` sets 15 s, three of the client's five-second pings, so its
  vanishing leg no longer waits out a minute or more; `circuit_silence`
  measures the timeout and keeps it.
- `group_chat` has a `Windows` set: each `act` listened a fixed 6 s plus two
  drains, about sixty times; the history polls after the bursts ran out 15 s
  each on the Second Life flavour (reads past the fifth are empty); and the
  return's unasked window was 25 s. Timed per leg before the change.
- `land_transactions` shortens its leg window (8 s) and skips the 45 s listing
  rest, which waits out a cache only OpenSim keeps and the fake grid does not
  imitate.
- `search_directory` shortens its listen and the quiet after an answer.
- `profiles` has a `Windows` set for its listens, quiets, drains, told windows
  and a write's read-back. Its restore keeps the live timeout: it ends as soon
  as the profile reads back.
- `Session::grid` lets a helper that holds only a session pace itself.

Per flavour, fake SL / fake OpenSim, measured in one run of the six cases at
once: `group_chat` 486 / 475 s → 158 / 183 s, `land_transactions` 264 s →
68 s on fake OpenSim, `search_directory` 114 / 240 s → 30 / 85 s, `profiles`
198 / 174 s → 54 / 52 s, `friends_presence` 210 / 258 s → 125 / 214 s. Every
metric is still held to `MEASURED`, so a reply a shorter window cut off fails
the case rather than passing it.
