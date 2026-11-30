---
id: test-speed-render-matrix-device-reuse
title: render_matrix reuses one render app and GPU device across the cells of an axis
topic: test
status: ready
origin: commit-time investigation (2026-11-27), agenda task "make work on sl-client faster"
---

Context: [context/testing.md](../context/testing.md).

`render_matrix` builds a new GPU device and recompiles pipelines for every
cell, on the serial `viewer` group's critical path. Reuse one render app and
device per axis and swap the scene between cells, keeping each cell's result
independent of the cell before it.

## Measured (2026-11-30)

`r1_every_subject_is_drawn_from_every_eye` alone, 21 cells in 43 s; per cell
the app build (the wgpu instance, adapter and device included) 0.20 s,
`finish` 0.001 s, the settle 1.11 s and the two captures 0.56 s. Sharing one
device would save at most the build's share, about a tenth. The settle is
mostly each new app compiling its pipelines again, which only one app reused
across an axis's cells would avoid, at the risk of one cell's state (probes,
exposure, loaded assets) reaching the next.

Not on the commit hook's critical path any more: the GPU group sums to
16.7 min run serially, while the end-to-end group's 66.9 test-minutes over
three slots set the floor at 22.3 min. Worth doing for GPU time, not for the
hook's wall clock, until the end-to-end floor drops below it.

Four end-to-end tests at a time (2026-11-30) made the GPU group the floor:
16.7 → 22.0 min from the contention, against the end-to-end tier's 20.8.
Faster GPU tests are what would let the tier widen.
