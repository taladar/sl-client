---
id: viewer-outfit-layer-reorder
title: Clothing layer re-ordering UI (and token read-back)
topic: viewer
status: done
origin: user request (2026-07-22); follow-up to the COF
  layer-ordering tokens
blocked_by: [viewer-outfit-editor]
refs: [viewer-inventory-cof-maintenance, viewer-bake-cof-layer-order]
---

Context: [context/viewer.md](../context/viewer.md).

Re-ordering same-type clothing layers: the outfit editor's up / down
arrows on a layer row, rewriting the affected COF links' ordering
tokens dense (the write / renumber helpers from
[[viewer-inventory-cof-maintenance]] already exist —
`cof_order_description` / the renumber pass) and re-baking. Also the
**read-back**: on login / COF reload, order the held wear set by the
links' tokens so a stack arranged in another viewer comes back in the
same order (today the in-session order is whatever arrived).

Reference (Firestorm, read-only): `llpaneloutfitedit.cpp` (ordering
arrows), `llappearancemgr.cpp` (`getWearableOrderingDescUpdates`).

## Done (2026-12-30)

- **Arrows** on each clothing layer of the Appearance window's Wearing tab
  that has another of its type to move past. The list runs from the outermost
  layer to the innermost, so up is away from the body. A move
  (`move_layer_commands` in `sl-viewer-inventory`'s `outfits`) numbers the
  slot's links afresh and writes only the ones whose token changes. Moving a
  layer of a saved outfit counts as an unsaved change of it.
- **Re-bake**. Second Life's reply steps the folder's version, which already
  asked for a new bake. OpenSim answers nothing to a rewritten link, so the
  bake inputs now also read the layer order from the session's own copy of the
  folder, which every change to the folder reads back.
- **Read-back** was already in place: Second Life's outfit is read from the
  folder in token order, and [[viewer-bake-cof-layer-order]] did the same for
  the outfit OpenSim states.

Tests: the move, its limits and the renumbering, which rows have arrows and
the arrow's press as unit tests; a full-stack test that the bake inputs follow
swapped tokens on the fake OpenSim; and an end-to-end test on both fake
flavours that puts on two shirts and moves one down and up again.

The reference also takes a drag of the row; that is
[[viewer-outfit-layer-drag-reorder]].

Not checked live.
