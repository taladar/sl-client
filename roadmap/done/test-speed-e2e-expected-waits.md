---
id: test-speed-e2e-expected-waits
title: The e2e tier no longer waits out timeouts that are expected to run out on the fake grid
topic: test
status: done
origin: commit-time investigation (2026-11-27), agenda task "make work on sl-client faster"
---

Context: [context/testing.md](../context/testing.md).

The serial `viewer` nextest group (about 120 min of a 2 h hook run) is the
commit gate's critical path. `e2e_objects`'
`a_prims_contents_follow_the_grid…` waits out `UNANSWERED_LISTING` (100 s) on
every one of its four runs, at least 240 s of its 329 s.

Make the unanswered-request timeout configurable so the fake-grid stage sets a
few seconds (live grids keep today's value), then sweep the `e2e` tests for
other fixed sleeps and waits that can only end by running out. A wait that can
only run out is a bug. Check with `scripts/slowest-tests.py` after the next hook
run.

## Done so far (2026-11-28)

`a_prims_contents_follow_the_grid_on_each_fake_flavour` went from 329 s to 140
s. The session's task-inventory reply grace is configurable
(`Session::set_task_inventory_reply_grace`, `SlClientPlugin` /
`SessionContent::task_inventory_reply_grace`, the hidden
`--task-inventory-reply-grace` flag), and
`StageBuilder::fake_task_inventory_reply_grace` sets it on the fake grid only.
The stage now logs each run's start, body and teardown time and each viewer's
arrival and settle time, so the next hook run's artifacts
(`<target>/debug/build/sl-client-bevy-viewer/e2e/*/fake/*/grid.log`) show which
e2e runs are dominated by cold start and which by their body.

Still to do: the sweep of the other `e2e` waits, guided by those timings.

## Phase timings from the hook run of 3d3012a7

349 stage runs: start 22.5 min (median 3.3 s, of which 2 s is the viewer
launch), body 66.6 min, teardown 11.1 min (median 1 s). The body time is
spread thinly: no stage's two runs reach 120 s together. The arrival waits'
fixed one-second quiet window adds up to 7.8 min.

The 74 fake-OpenSim process runs each took 6 s to tear down, 7.2 min in all.
That is the session's five-second `LOGOUT_TIMEOUT`, waiting out the
`LogoutReply` the flavour withholds as OpenSim does. The fake grid's stages
now set `Session::set_logout_timeout` to 2 s (`FAKE_LOGOUT_TIMEOUT`, the
hidden `--logout-timeout` flag, `SlClientPlugin` /
`SessionContent::logout_timeout`).

Next candidates: the quiet window, and per-stage bodies, starting with the
slowest (new_shirt_second_life, objects_range, rlv_no_set_env).

## The sweep (2026-12-13)

Ranked by body time in the hook run of 466fd9a9's artifacts. Release builds,
one run of each stage, both backends, per run:

| stage | was | now | what waited |
| --- | --- | --- | --- |
| `objects_range*` (3 stages) | 45 s | 6 s | 6 s after each of three draw-distance changes, and a 9 s steady count |
| `behaviour_*` | 25 s | 2.8 s | 3 s after each of seven toggles for the grid's answer |
| `search_status_line_opensim` | 21.6 s | 4 s | the viewer's 20 s search-answer timeout |
| `contents_*` | 15 s | 6 s | the 10 s listing grace the stage set |
| `live_lure` (fake) | 14 s | 1 to 4 s | a 10 s watch for a decline nobody passes on |
| `record_*` | 5 s | 2.5 s | 3 s for a select the grid does not answer |

- The behaviour test now waits for the grid's own update of the prim in the
  viewer's event log, read from a cursor taken before each toggle, on every
  grid. It passed on the local OpenSim (body 24 s to 6 s) and on aditi
  (8 to 9 s).
- `FakeAgent::draw_distance` says the fake grid heard a draw distance, and has
  queued its kills and updates by then. The range tests wait for it on the
  fake grid and count every 0.5 s there. Live grids keep the 6 s and 3 s.
- The viewer's search-answer timeout is the `SearchAnswerTimeout` resource
  (hidden `--search-answer-timeout`, `SessionContent::search_answer_timeout`),
  and the stage gives the fake grid 3 s (`FAKE_SEARCH_ANSWER_TIMEOUT`).
- The record test's unanswered select and `live_lure`'s decline wait for the
  fake grid to hear the select or decline instead of a time. Live grids keep
  the time.
- The arrival "quiet window" is not a fixed window: `wait_until_quiet` ends
  when nothing is outstanding or compiling, and the 1.2 s median is that work.
  It stays.
- The stages still over 10 s wait on events: the validation stage (slow on
  purpose), `scripts_scene`, the relogs, and `render_info`, which waits for
  the viewer's own `AvatarRenderInfo` cadence.
  `new_shirt_second_life` and `rlv_no_set_env` were already down to 7 to 9 s.
- The book's automation page says how a stage paces itself on the fake grid.
