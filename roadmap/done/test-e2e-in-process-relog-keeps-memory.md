---
id: test-e2e-in-process-relog-keeps-memory
title: An in-process stage's memory grows with each relog, even with the App released
topic: test
status: done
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
The anonymous memory did not come down to one session's.

## Cause: glibc's malloc, not a leak

The stage now logs the test process's `RssAnon` before each in-process logout
and after each release. Four aditi runs of the stage, one per allocator
setting:

| `RssAnon` | glibc | glibc, two arenas | the same again | jemalloc |
| --- | --- | --- | --- | --- |
| session 1, before logout | 12.0 GiB | 12.9 GiB | 12.5 GiB | 9.5 GiB |
| after its release | 10.7 GiB | 12.8 GiB | 12.5 GiB | 4.8 GiB |
| session 2, before logout | 18.8 GiB | 13.3 GiB | 17.5 GiB | 9.3 GiB |
| after its release | 16.9 GiB | 12.8 GiB | 17.3 GiB | 4.9 GiB |

Under jemalloc (preloaded with `LD_PRELOAD` for the measurement) each session
came back to the same 4.8 GiB after its release, so nothing of a session is
kept once its App is dropped. glibc kept most of what a released session
freed and did not reuse it for the next. Limiting glibc to two arenas
(`GLIBC_TUNABLES=glibc.malloc.arena_max=2`) held the second session flat once
and grew it by 5 GiB the next time, so it is no fix. jemalloc also kept each
session about 3 GiB smaller.

## Fix

The `e2e` test binary, which hosts the in-process viewers, allocates with
jemalloc (`tikv-jemallocator` as its `#[global_allocator]` in
`tests/e2e/main.rs`), except under `profile-tracy-memory`, which installs
Bevy's own. The shipped viewer keeps the system allocator: it never builds a
second App. The `RssAnon` log lines stay, as the way to see this again.

With it the stage passed on aditi: 8.8 GiB before the first logout and
4.8 GiB after its release, 9.3 GiB and 5.1 GiB for the second, and a peak of
9.5 GiB for the whole test (rationd), in 5 min 35 s and 932 s of CPU.
