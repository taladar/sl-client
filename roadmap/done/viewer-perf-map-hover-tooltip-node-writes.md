---
id: viewer-perf-map-hover-tooltip-node-writes
title: Minimap / world-map hover tooltips write Node + Visibility unconditionally
topic: viewer
status: done
origin: per-frame ECS churn audit (2026-08-09)
refs: [viewer-perf-ui-layout-gate-open-widget-churn, viewer-perf-worldmap-label-node-writes]
---

Context: [context/viewer.md](../context/viewer.md).

Two systems share the same ungated pattern:

- `update_minimap_hover` (`sl-viewer-map/src/minimap.rs`): while the cursor
  is over the minimap surface it writes the tooltip's `node.left`/`node.top`
  with no equality guard, and writes the tooltip `Visibility`
  unconditionally every frame **regardless of hover**.
- `update_world_map_hover` (`sl-viewer-map/src/world_map.rs`): identical —
  ungated tooltip `node.left/top` while hovering and unconditional tooltip
  visibility.

(Audit 2026-10-15: both still write unguarded; the modules moved out of the
viewer crate into `sl-viewer-map`, so the old line numbers are gone.)

The `Node` writes trip `ui_perf::ui_layout_dirty` → full relayout + text
reshape **every frame while the cursor rests on a map surface** (a common
resting place). The tooltip *text* in both systems is already equality-gated
— only the node/visibility writes regressed.

Fix: `!=`-guard the `left`/`top` writes (skip when the cursor did not move a
whole pixel) and `set_if_neq` the visibility writes.

## Resolution (2026-12-05)

Both systems now go through two helpers in `minimap.rs`: `place_tooltip`
writes the tooltip's insets only on a move of more than a tenth of a pixel
(the `moved_visibly` the compass and region labels already use, so a
sub-pixel drift at a fractional scale factor is not a relayout), and
`show_tooltip` writes its `Visibility` through `set_if_neq`.

`a_resting_cursor_leaves_the_world_map_tooltip_unchanged` (in `world_map.rs`)
finds no `Node`, `Visibility` or `Text` change on a resting cursor's later
frames or after a sub-pixel drift, one `Node` change for a real move and one
`Visibility` change for leaving the map; it fails on the first resting frame
with the guards removed. The minimap's hover system calls the same helpers and
has no test of its own: standing it up needs its whole avatar, region and
parcel lookup for nothing the helpers do not already cover.
