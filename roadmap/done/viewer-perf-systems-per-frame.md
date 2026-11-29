---
id: viewer-perf-systems-per-frame
title: Update and PostUpdate cost more in scheduling than in work
topic: viewer
status: done
origin: Tracy capture of a headless stage viewer (2026-11-29), agenda task "make work on sl-client faster"
refs: [viewer-perf-render-app-bound-frame]
---

Context: [context/viewer.md](../context/viewer.md).

In a 2026-11-29 capture of an idle viewer on the fake grid, Update ran 1108
systems per frame (bodies summing to 5.1 ms, 7.3 ms of wall clock) and
PostUpdate 1271 (10.4 ms of bodies over four threads, 7.1 ms wall). Most are
tiny: a UI or world system that finds nothing to do still costs the
executor's dispatch, and bevy_flair runs a style system per property type.
Tracy's own per-span cost inflates these numbers, so measure the gain without
it (frame counts, or the F3 panel).

Levers: run conditions on whole system sets (a closed floater's systems, an
absent feature's), merging the per-type generic systems that run over empty
queries, and checking which of the 30-odd
`check_entities_needing_specialization<M>` instances can share one pass.
Rank by system count removed per frame, not by summed self time.

## Correction and result (2026-11-29)

The 1108 and 1271 above counted spans, not systems: a system's `par_iter`
batches run as tasks that enter its span again on each worker thread
(`mark_dirty_trees` 136 spans a frame, `calculate_styles_and_set_vars` 133).
Counted by name, the three schedules run about 1,500 distinct systems a frame.
The finding held: `Update` had a system running on some thread for 3.5 ms of
its 7.35 ms, the rest the multi-threaded executor's dispatch, run conditions
and sync points.

`run_frame_schedules_on_one_thread` (`sl-client-bevy-viewer/src/assembly.rs`)
puts `PreUpdate`, `Update` and `PostUpdate` on Bevy's single-threaded executor;
`par_iter` inside systems still uses the compute pool. Measured:

- headless Tracy capture, 45 s idle on the fake grid: 1277 → 1580 frames, Main
  17.8 → 13.7 ms (Update 7.8 → 6.6, PostUpdate 7.3 → 5.0); each schedule alone
  gave part of it.
- `scripts/replay-ab.py`, local region recording, two ABBA rounds, inline:
  p50 36.6 → 31.8 ms (noise 11.3 %), p95 49.9 → 45.1, p99 52.5 → 48.2 (noise
  4.5 %), every single-threaded run faster than every multi-threaded one.
- the same, pipelined (as a window runs): p50 24.3 → 23.2 ms, within the noise
  (5.9 %): the render world sets that frame.
- six e2e tests: 433 → 396 s of test time.

The render world's `Render` schedule followed (same replay, two ABBA rounds):
on the render thread, as a window runs, p50 23.1 → 19.4 ms (noise 7 %) and p95
35.5 → 26.7 ms, every single-threaded run faster; inline, p95 41.9 → 37.1 ms
with p50 within the noise. Gating whole system sets behind one run condition
remains a lever on top.
