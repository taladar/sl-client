---
id: viewer-perf-systems-per-frame
title: About 2400 systems run each frame; Update and PostUpdate cost more in scheduling than in work
topic: viewer
status: ready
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
