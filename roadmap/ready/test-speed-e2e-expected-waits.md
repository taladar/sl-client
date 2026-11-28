---
id: test-speed-e2e-expected-waits
title: The e2e tier no longer waits out timeouts that are expected to run out on the fake grid
topic: test
status: ready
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
