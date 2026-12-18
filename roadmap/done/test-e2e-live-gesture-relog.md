---
id: test-e2e-live-gesture-relog
title: Live end-to-end test of a gesture's activation over a relog
topic: test
status: done
origin: split out of test-e2e-sweep-live-grid (2026-12-18)
refs: [test-e2e-sweep-live-grid, api-g11, gridspec-notecards-gestures]
---

Context: [context/automation.md](../context/automation.md).

The sweep's `api-g*` bullet names the Tier G batches that were never driven
against a live grid. [[api-g11]]'s `ActivateGestures` and `DeactivateGestures`
are what the inventory's Activate and Deactivate send, and the fake grid's
stage `an_active_gesture_is_active_after_a_relog` already covered the viewer
side of a relog. What only a live grid could say is whether the grid keeps
the set between sessions as the viewer asks it to: neither grid restates it
during a session, so the login's `gestures` array is the only answer
([[gridspec-notecards-gestures]]).

## Work

- `tests/e2e/relog.rs` gains
  `a_live_gesture_stays_active_and_inactive_over_relogs` (`Need::LiveGrid`):
  Alpha makes a gesture with the Gestures folder's New Gesture, finds it
  inactive, activates it from its inventory menu, relogs and finds it active,
  deactivates it, relogs and finds it inactive. A gesture is active when its
  menu offers Deactivate and not Activate. Every gesture named "New Gesture"
  is deleted and purged before the run and after it, however the checks
  went, so one a stopped run left cannot make the row ambiguous.
- The fake grid's stage shares the new helpers: the gesture's menu takes the
  gesture to open, and `gesture_is` reads its state.
- `InProcessHost::release` (`sl-viewer-automation`) drops a viewer's App on
  its thread, its render pipelines finishing first as at the host's stop, and
  ends the thread. The stage releases a session once it has logged out, and a
  refused login once its outcome is read. Unit test
  `a_released_viewer_drops_its_app_and_the_others_run_on`.

## Measured

Both backends passed on the local OpenSim and aditi, each with two relogs;
the local OpenSim's inventory held no "New Gesture" afterwards. A gesture made
with New Gesture is activated by both grids, although OpenSim's body is one
zero byte.

The in-process backend on aditi was killed twice for memory, after its second
relog: an exited viewer's App stayed on its thread until the host stopped, so
the stage held all three sessions at once. rationd measured 15.3 GiB, then
23.0 GiB of anonymous memory and 13.3 GiB, then 16.8 GiB of VRAM, where a
single-session aditi stage measures about 9 GiB and 6 GiB. With the release
it passed at 6.6 GiB of VRAM, but 18.7 GiB of anonymous memory: some of a
session's memory outlives its App ([[test-e2e-in-process-relog-keeps-memory]]).
