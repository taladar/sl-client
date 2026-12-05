---
id: viewer-perf-minimap-compass-visibility-writes
title: Minimap minor-compass labels write Visibility unconditionally
topic: viewer
status: done
origin: per-frame ECS churn audit (2026-08-09)
refs: [viewer-perf-map-hover-tooltip-node-writes]
---

Context: [context/viewer.md](../context/viewer.md).

`layout_minimap_compass` (`sl-viewer-map/src/minimap.rs`) equality-gates its
`node.left`/`node.top` writes (`moved_visibly` — the good pattern) but
writes the four minor-diagonal label `Visibility` values unconditionally
every frame the panel is shown (still so at the 2026-10-15 audit).

`Visibility` is not a layout trigger, so this does not defeat the layout
gate; it does mark 4 entities `Changed<Visibility>` per frame, re-running
visibility propagation / UI extraction for them.

Fix: `vis.set_if_neq(...)` — one-line change per write.

## Resolution (2026-12-05)

The diagonal labels' visibility now goes through the helper the map hover
tooltips already use, which writes through `set_if_neq`; it is renamed from
`show_tooltip` to `set_shown` now that it serves both.

`a_still_minimap_leaves_the_compass_unchanged` (in `minimap.rs`) runs
`layout_minimap_compass` on a 256 px surface and finds no compass label's
`Node` or `Visibility` changed on the frames after the first; shrinking the
surface to 128 px hides the four diagonals with exactly four `Visibility`
changes, and the frame after it is quiet again. With the unconditional write
back it fails on the first still frame.
