---
id: test-gpu-tier-timeout-margin
title: GPU tests can reach their 360 s limit when another viewer is open
topic: test
status: done
origin: a commit hook run stopped by the limit (2026-11-30)
refs: [test-speed-render-matrix-device-reuse]
---

Context: [context/testing.md](../context/testing.md).

A GPU test can reach the GPU group's limit in `.config/nextest.toml`
(`period = "120s"`, `terminate-after = 3`, so 360 s) when another viewer is
open during a full run. On 2026-11-30 nextest stopped the time-of-day sweep of
`render_matrix`, then a single test, there with no failed check. That ended the
commit hook's run with 5,305 of 5,334 tests not run.

## State

- Done: the sweeps are dealt out to smaller tests, which leaves a wide margin
  when no other viewer is open, and frames are read only after new probe
  captures, a separate fault found on the way.
- Found: beside another viewer, the slowdown depends on RADV putting the
  tests' command buffers in the 256 MiB of VRAM that the CPU can reach here
  (last section before Verify). With them in system memory
  (`RADV_PERFTEST=nosam`, the tests only) a full run beside a viewer passed.
- Done: a nextest setup script (`scripts/nextest-radv-nosam.sh`) sets `nosam`
  for every test and the viewers it starts, unless `RADV_PERFTEST` is already
  set. A full run beside a headless viewer with RADV's default settings passes
  (see Verify).
- This is a workaround for the tests, by a driver debug option. The fix must not
  depend on firmware settings (Resizable BAR), because the tests have to work
  on other machines with the same limit. It does not help anyone who runs two
  viewers, and was not tested beside Firestorm. Plain `cargo test` does not run
  the script.

## Measured (2026-11-30)

| Run | Other GPU work | Time |
| --- | --- | --- |
| Full suite | no other viewer open | 311 s, passed |
| Full suite | another viewer open | stopped at 360 s |
| On its own, dev build | another viewer open | 98.6 s, passed |
| Full suite | no other viewer open | 249 s, passed |

In order. The code changed between the first run and the second, and was the
same from the second run on. While the other viewer was open, rationd counted
0.28 of the GPU as held, and the GPU was about 39% busy.

- Running beside the suite makes the test about 2.5 to 3 times as slow. Up to
  three end-to-end tests run beside each GPU test, as do the tests outside both
  groups. Which of them slow it down was not measured.
- The two full runs without the other viewer differ by 62 s, so even without it
  the margin was between 49 and 111 s.
- The other viewer fits as the cause of the timeout, but one run with it is not
  proof.
- The crowd fixes in `viewer-crowd-harness-copies-render-grey` did not slow the
  test. Alone, with only the avatar crate swapped (2026-12-01), it took 97.26,
  97.34 and 97.51 s with them, and 97.38 and 96.77 s with the crate from
  `e5aa5c1c`.

## Splitting this test alone is not enough (2026-12-01)

A full run of the split, with a headless viewer open on the local OpenSim,
stopped `r1_every_subject_is_drawn_from_every_eye` at 360 s. It has 21
captures, so the limit of 24 cells a test used by that split was not safe.
Protocol tests took the time they had in the last passing run; end-to-end tests
took 1.2 to 2.8 times as long.

The eye test with the old `settle`, which waited for a number of quiet frames
(30, or 8 as a trial), one run each:

| Beside it | Quiet frames | Time |
| --- | --- | --- |
| nothing | 30 | 44.1 s |
| a selection of 31 other tests, mostly end-to-end | 30 | 152.6 s |
| a viewer that had been open for a while | 30 | 183.0 s |
| a viewer just started | 30 | 85.3 s |
| the same viewer, later | 8 | 45.9 s |
| nothing | 8 | 37.1 s |

- The spread between the two viewer runs at 30 (183 and 85 s) is not explained.
  A pass beside a newly started viewer is therefore not proof of a fix.
- The GPU was not saturated beside the end-to-end tests: 55 to 63% busy on
  average while viewers ran.
- Under `strace`, which slowed the run alone to 130 s and shrank the gap, the
  number of submissions was about the same beside the viewer and the GPU clock
  was higher. The time in `AMDGPU_CS` went from 1.7 to 24.4 s. That points at
  stalls when submitting work, but does not prove them.
- Firestorm, at about the same GPU use, barely slowed the time-of-day test
  alone (98.6 s against 97 s), so GPU use does not predict the slowdown, and
  the viewer used here does not stand in for Firestorm.

## Frames were read with old or incomplete probe captures

The default probe is due only every 2 s of scene time. `settle` holds the
clock, and most frames are read at 1 s, so they used the probe's first capture,
however long `settle` waited:

- A metallic sphere did not reflect a red box behind the eye at 1 s, and did at
  2.5 s. The likely cause is that the first capture is taken while pipelines
  still compile.
- After the box was hidden the sphere's colour did not change at all, so the
  matrix's frame without its subject could still be lit by it.
- Two runs of the same code read different frames: 25 of 227 differed by more
  than 2/255, the worst by 161.

`settle` now waits for the pipelines, has every live probe capture the scene
again four times (`recapture_probes`, which puts them in the schedule's urgent
queue), then waits for each mirror to capture. It starts again if a pipeline
starts compiling or a probe or mirror comes or goes. `warm_up` is the shorter
wait before `frame_at`.
`a_hidden_object_leaves_the_default_probes_reflection` failed before this and
passes now.

Against eight rounds, over 229 frames:

| Rounds | Frames that differ by more than 2/255 | Worst |
| --- | --- | --- |
| 1 | 16 | 135 |
| 2 | 4 | 14 |
| 3 | 1 | 4 |
| 4 | 0 | 1 |

Two runs with two rounds differ by at most 1/255. Between the old code and the
new with eight rounds, 160 frames differ by more than 2/255. Eight of the most
changed were looked at, at most one from each test: surfaces turned away from
the sun were almost black under a bright sky and are now lit by it, and light
from bright surroundings reaches what is near it. The others were not looked
at.

This does not make the tests faster. Alone, the matrix and readback tests took
300 s before, and with the new test 327 s with four rounds. Beside one viewer
the eye test took 114 s (old), 137 s (four rounds), 67 s (three), 66 s (two)
and 78 s (old again), in that order. The two old runs differ by 36 s, so these
do not rank the versions.

## Smaller tests

No matrix test that runs by default takes more than eight cells
(`CELLS_PER_TEST`). The time-of-day, eye, layering, silhouette and curated
sweeps are dealt out to 5, 4, 3, 3 and 2 tests (`dealt_tests!`, which declares
the tests and the list of them together). Each subject stays in one part, so
its midday is still compared with its own midnight.
`every_test_stays_inside_its_cell_budget` checks the limit and that the tests
hold their whole sweep. The limit was chosen from the stopped eye test, whose
cells took 17 s or more, so eight were expected to take about 137 s. The run
below shows that cells can take far longer.

## Eight cells are not enough beside another viewer (2026-12-01)

Two full runs of the same code (four rounds, eight cells), both with OpenSim
running and without Firestorm, one with a headless viewer open:

| | Second viewer | None |
| --- | --- | --- |
| Whole run | 3,607 s | 1,455 s |
| Failed or timed out | 2 end-to-end, 1 GPU test | 1 (automation) |
| Time of day, parts 1 to 5 | 317, 324, 303, >360, 24 s | 65, 36, 39, 51, 61 s |
| Slowest `render_matrix` test | stopped at 360 s | 72 s |
| Mean GPU use, by viewers running | 42 to 50% | 44 to 56% |

Median time against the last passing run (old code, no second viewer), over the
tests that took 1 s or more there:

| Tests | Second viewer | None |
| --- | --- | --- |
| Conformance | 1.00 | 1.00 |
| `ui_contract` | 0.93 | 1.08 |
| End-to-end | 2.29 | 1.11 |
| `full_stack_test` | 3.28 | 1.29 |
| Matrix and readback with unchanged names | 3.40 | 1.07 |

- The second viewer, not the new code, fits as the cause, but that is one run
  of each, and earlier timings varied a lot. Desktop activity was not
  controlled.
- The tests that do not draw were not slowed, so this is not a general shortage
  of CPU. Mean GPU use was no higher beside the viewer. The next section has
  what slows the work down.
- Smaller tests alone do not fix this. Beside the viewer two end-to-end tests
  also failed, each on a `fill` that viewer Alpha had not answered after 40 s:
  `a_line_on_the_debug_channel_is_heard_as_each_grid_says_it` and
  `the_own_animations_are_stated_back_as_each_grid_states_them`. They took
  about four times as long as before. That the slowdown caused this is likely,
  not shown.
- The failure in the run without the viewer is
  `in_process_host::tests::a_task_on_a_viewer_stuck_in_a_frame_times_out`: the
  task returned `Ok(())` instead of timing out. That was a race in the test,
  fixed here: the host answers before a viewer's first frame and obeys the
  waiting commands before it steps one, so the task could run before the viewer
  was stuck. With 100 ms added before the host's loop, the old test failed the
  same way and `stopping_gives_up_on_a_thread_stuck_in_a_frame` failed too. The
  tests now wait until the viewer is held in a frame, and all three that use
  one pass with and without the delay.

## Command buffers in CPU-visible VRAM (2026-12-01)

Measured on an RX 7900 XTX with 24,560 MiB of VRAM, of which the CPU can reach
256 MiB (no Resizable BAR), with Mesa 26.3.1 (RADV). The runs are the four eye
tests, with no second viewer or beside a newly started headless viewer on
OpenSim. The second viewer ran to the end of every run that had one.

- In five pairs the tests were 2.3 to 3.2 times as slow beside the viewer,
  three pairs with the viewer run second and two with it first.
- It is not the amount of data moved: in the first three pairs, 0.4 to 0.8 GB a
  run with or without the viewer, and as many CPU page faults. Evictions went
  from 0 to between 45 and 74, and the CPU-visible VRAM in use peaked at
  256 MiB instead of 222 to 235.
- Over the other two pairs the kernel CPU time of the tests went from 40 and 39
  s to 143 and 132 s. Their user CPU time fell a little, and they waited at most
  7.3 s for a core.

Two ioctls took nearly all the time measured in DRM ioctls. CPU time in them,
two runs each:

| | No viewer | Second viewer |
| --- | --- | --- |
| `GEM_CREATE` (about 30,000 calls) | 11.1, 10.5 s | 35.5, 36.7 s |
| `CS` | 2.0, 2.0 s | 49.0, 100.1 s |

Most of the `GEM_CREATE` time was in buffers of 64 to 128 KiB and 16 to
32 KiB in CPU-visible VRAM. That fits RADV's command buffers, by size and
flags; the calls were not traced to their callers. Each gets 80 KiB when it
is created, and upload space from 16 KiB when it needs some. RADV puts both
in VRAM until the process has more than half of the CPU-visible VRAM, 128 MiB
here, allocated. It does not count other processes.

`RADV_PERFTEST=nosam` changes only that choice in this version of Mesa, to
system memory. Two runs each, the second round in reverse order:

| Second viewer | Tests | Time | CPU time in `CS` | Evictions |
| --- | --- | --- | --- | --- |
| none | default | 55, 55 s | 2, 2 s | 0, 0 |
| none | `nosam` | 56, 54 s | 2, 2 s | 0, 0 |
| default | default | 157, 139 s | 93, 80 s | 38, 36 |
| default | `nosam` | 58, 66 s | 2, 2 s | 0, 0 |
| `nosam` | `nosam` | 55, 56 s | 2, 2 s | 0, 0 |

So where the tests' command buffers go decides whether the second viewer slows
these tests. How the kernel spends the time once that memory is full was not
looked at.

Tried, and not a fix: wgpu-hal creates command buffers 16 at a time for each
encoder (`ALLOCATION_GRANULARITY`). With 1 instead, the tests took 233 and 88 s
beside the viewer, against 142 and 135 s with 16, and 55 and 53 s against 52 s
without it (nextest's own times, without the builds). The buffers of 64 to
128 KiB in VRAM fell only from about 13,100 to 11,300. How many are in use at
once, and why so many are created, is not known. The fork is unchanged.

A full run of `e15c0d22` with `nosam` for the tests, beside a headless viewer
with the default settings, without Firestorm:

| | Default (table above) | `nosam` |
| --- | --- | --- |
| Whole run | 3,607 s | 1,205 s |
| Failed or timed out | 2 end-to-end, 1 GPU test | none of 5,348 |
| Time of day, parts 1 to 5 | 317, 324, 303, >360, 24 s | 31, 26, 27, 29, 32 s |
| Slowest test of the GPU group | stopped at 360 s | 31.5 s |

- Both end-to-end tests that had failed passed, in 39.0 and 26.1 s.
- That is one run. It was also faster than the default run without a viewer
  (1,455 s), which is not explained, so the times do not show that `nosam` makes
  the tests faster in general.

The setting does not change the frames. The 229 frames the matrix and readback
tests read were saved from two runs with the default settings and two with
`nosam`, without another viewer. In all six comparisons of two of those runs, no
byte differs by more than 1/255, also between runs with the same setting. One
default run and one `nosam` run are identical. The frames of the full-stack and
end-to-end tests were not compared.

The setup script was checked with one matrix test and one end-to-end test that
starts a viewer process. With `RADV_PERFTEST` unset, both test processes and the
viewer got `nosam`. When it was empty or `nggc`, all three kept that.

## Verify

A full run with another viewer open passes, and every GPU test stays under
half its limit. Record the times here.

Met on 2026-12-01: a full run with the setup script as committed, beside a
headless viewer with RADV's default settings, open to the end, on OpenSim, and
without Firestorm:

| | |
| --- | --- |
| Tests | all 5,348 passed |
| Whole run | 1,207 s |
| Slowest of the 83 tests in the GPU group | 33.5 s |
| Time of day, parts 1 to 5 | 34, 30, 29, 29, 32 s |
| The two end-to-end tests that had failed | 40.0 and 25.8 s |
