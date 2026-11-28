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
