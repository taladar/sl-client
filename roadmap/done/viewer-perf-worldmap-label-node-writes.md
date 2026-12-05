---
id: viewer-perf-worldmap-label-node-writes
title: World-map region labels write Node unconditionally every frame
topic: viewer
status: done
origin: per-frame ECS churn audit (2026-08-09)
refs: [viewer-perf-ui-layout-gate-open-widget-churn, viewer-perf-frame-churn-cleanups]
---

Context: [context/viewer.md](../context/viewer.md).

`layout_world_map_labels` (`sl-viewer-map/src/world_map.rs`, runs every frame
while the world-map floater is open with names on) writes `node.left` /
`node.top` for **every visible region label** with no equality guard and
`*visibility = Visibility::Inherited` unconditionally (plus `Hidden` on the
unused tail). Audit 2026-10-15: still so; only the label *text* write is
guarded.

Any `Changed<Node>` on a visible UI entity trips `ui_perf::ui_layout_dirty`,
so this defeats the layout gate outright: **full taffy relayout + parley text
reshape every frame the world map is open**, even on a completely static map.
This is the loudest UI churn item of the audit.

Fix: add the same `!=` guard on `left`/`top` that `layout_minimap_compass`
already uses (`sl-viewer-map/src/minimap.rs`, with a comment naming the
layout gate), and
`set_if_neq` the visibility writes. Bounded by `MAX_LABELS` entities.

Deliberately **not** done on the `performance` branch (2026-08-09): a parallel
agent owns the UI code and edits there would conflict.

## Resolution (2026-12-05)

`layout_world_map_labels` now writes a label's `left`/`top` only on a move
of more than a tenth of a pixel, through the same `moved_visibly` the
minimap's compass labels use (now `pub(crate)` in `minimap.rs`, its epsilon
renamed `LABEL_MOVE_EPSILON`), and both visibility writes go through
`set_if_neq`. The text write was already guarded but allocated the region
name every frame to compare it; it now compares the borrowed name and
copies it only on a change.

A unit test runs the system over a still map and finds no label `Node`,
`Visibility` or `Text` changed on any frame after the first placement, and
that a 64 m pan still moves the label by 32 px and touches nothing else.
With the `left`/`top` guard removed it fails on the first still frame.

The two sibling items in the same crate stay open:
[[viewer-perf-map-hover-tooltip-node-writes]] and
[[viewer-perf-minimap-compass-visibility-writes]].
