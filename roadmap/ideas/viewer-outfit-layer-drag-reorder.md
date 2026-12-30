---
id: viewer-outfit-layer-drag-reorder
title: Drag a clothing layer to its place in the stack
topic: viewer
status: ideas
origin: found while working viewer-outfit-layer-reorder (2026-12-30)
refs: [viewer-outfit-layer-reorder]
---

Context: [context/viewer.md](../context/viewer.md).

The reference also lets a layer be dragged to its place among the layers of its
type, beside the arrows ("Drag to reorder layers, or use the arrows"). Ours has
the arrows only ([[viewer-outfit-layer-reorder]]).

`move_layer_commands` (`sl-viewer-inventory/src/outfits.rs`) swaps neighbours; a
drop needs the same renumbering for any new order. The table widget has no row
drag yet.

Reference (Firestorm, read-only): `llcofwearables.cpp`
(`reorderWearableGroup` and the drag handling around it), `llappearancemgr.cpp`
(`reorderWearableGroup`, `persistWearableOrder`).
