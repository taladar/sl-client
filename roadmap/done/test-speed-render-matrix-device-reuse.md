---
id: test-speed-render-matrix-device-reuse
title: render_matrix reuses one render app and GPU device across the cells of an axis
topic: test
status: done
origin: commit-time investigation (2026-11-27), agenda task "make work on sl-client faster"
refs: [viewer-hero-probe-rig-reuse-carries-state]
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

## Done (2026-12-13)

`render_stage::CellRigs` holds one headless rig per test (one with the
underwater fog pass, one without, since a plugin cannot join a running app).
`build_rig` is the readback rig with no scene. Each cell resets the clock
and frame count, aims the camera, spawns its subject and stage into the warm
rig, captures with and without the subject, then despawns both roots. It
fails if any entity outlives that beyond the empty rig's own.

`a_cell_reads_the_same_in_a_used_rig_as_in_a_new_one` compares two cells
captured after a sky, sea and wall cell with the same cells in new rigs,
within 2/255. New rigs, and a cell repeated in one rig, are identical to
the bit.

That check found one carrier of state: a mirror's pooled hero probe rig. A
mirror cell after a mirrored cell under the midday sky drew 30 px up to
36/255 off, and more settling did not remove it. That is filed as
[[viewer-hero-probe-rig-reuse-carries-state]]. Until it is fixed, no cell
takes a rig a mirror has been live in, so the R1 mirror sweep still builds a
rig per cell.

Release, test-seconds summed over each sweep's tests. Before is the
2026-12-13 baseline, after is the run with the rig shared, on an otherwise
quiet machine:

| sweep | before | after |
| --- | --- | --- |
| R1 time of day (5 tests) | 99.7 | 51.9 |
| R1 layering (3) | 41.5 | 20.0 |
| R1 eye (4) | 43.6 | 24.1 |
| R2 curated (2) | 26.7 | 19.6 |
| R1 mirror (1) | 12.4 | about 12 (a rig per cell, as before) |

The cells went from 223.9 s to about 128 s. The new check costs about 13 s.
The R0 silhouette sweep (31.8 s) still captures through
`render_readback::capture`, a rig per scene: it reads Bevy's tone-mapped
output, which the cell rigs pin linear, so it would need a rig of its own
kind.
