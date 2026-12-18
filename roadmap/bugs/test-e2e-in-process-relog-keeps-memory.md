---
id: test-e2e-in-process-relog-keeps-memory
title: An in-process stage's memory grows with each relog, even with the App released
topic: test
status: bugs
origin: test-e2e-live-gesture-relog's aditi runs (2026-12-18)
refs: [test-e2e-live-gesture-relog]
---

Context: [context/automation.md](../context/automation.md).

## Observation

`relog::test::a_live_gesture_stays_active_and_inactive_over_relogs::in_process`
logs one viewer into aditi three times in one test process. rationd's history
of it (peaks over the whole test):

| run | sessions | anonymous | VRAM | outcome |
| --- | --- | --- | --- | --- |
| Apps kept until the host stops | 3 | 15.3 GiB | 13.3 GiB | killed for memory |
| the same | 3 | 23.0 GiB | 16.8 GiB | killed for memory |
| each App released after its logout | 3 | 18.7 GiB | 6.6 GiB | passed |
| a single-session aditi stage (`script_control` live) | 1 | 8.9 GiB | 5.8 GiB | passed |
| the process backend, same stage | 3 | 7.9 GiB | 5.3 GiB | passed |

`InProcessHost::release` fixed the VRAM: a released App's GPU device goes.
The anonymous memory did not come down to one session's: each session went
quiet after about 170 s, and the three together peaked at about twice what
one does.

## To find out

- Whether it is held or only not returned: glibc keeps freed heap in its
  per-thread arenas, and Bevy's process-wide task pools and each viewer's
  thread allocate from different arenas. Read the scope's `memory.stat`
  `anon` after each release, and try `MALLOC_ARENA_MAX=2` or a `malloc_trim`
  after the release.
- What survives an App: process-wide statics (texture or asset caches, a
  tokio runtime, `OnceLock`s in the session crates) that a new App appends to
  rather than replaces.

Only the in-process backend runs several sessions in one process; a viewer
process relogs through its login screen in the same App.
