---
id: viewer-hero-probe-rig-reuse-carries-state
title: A mirror's pooled hero probe rig carries something of its last mirror's surroundings
topic: viewer
status: done
origin: test-speed-render-matrix-device-reuse (2026-12-13)
refs: [test-speed-render-matrix-device-reuse, viewer-render-context-matrix]
---

Context: [context/viewer.md](../context/viewer.md).

## Observation

Found by the render matrix's used-rig check, which captures a cell in a rig
that has already captured another and compares it with the same cell in a new
rig. Measured on the readback rig (bare render stack, RADV, release):

| cell before | the cell `prim-translucent-box [eye over + in-mirror]` |
| --- | --- |
| none (two new rigs) | identical |
| the same cell | identical |
| `prim-box` plain | identical |
| `prim-box [in-mirror]` | identical |
| `prim-box [midday]` | at most 1/255 |
| `prim-box [midday + in-mirror]` | 30 px up to 36/255 darker |

The 30 pixels are the translucent box's own edge (one column at its right
side) and the box's image at the left rim of the mirror. Only the green
channel moves; the box is green. The frame with the subject hidden matches to
the bit, so the change is in how the box is drawn, not in the sea or the
mirror's surroundings.

It does not settle away: another 60 frames and a full settle before the read
leave the same 30 pixels. Churning entity ids (spawning and despawning 1 to
333 empty entities between cells) reproduces nothing, so it is not a draw
order decided by entity ids. A cell without a mirror after the same
predecessor reads identically.

So the carrier is the mirror path: the hero rigs are pooled, and the next
mirror is handed the rig the last one released (`drive_hero_probes`). Each
new holder gets a fresh `GeneratedEnvironmentMapLight`, the cube is
re-rendered whole on every due frame, and the filter runs every frame, so
which state outlives the hand-over is not established. Candidates: the
filter's intermediate texture from Bevy's `TextureCache` (shared by
descriptor), the hero capture cameras' own per-view state, or the cube's
contents being read before the first new capture lands.

## Resolution (2026-12-14)

Not the mirror: the pre-water transparency split
(`sl-viewer-world-scene/src/transparency.rs`). The box sits on the water
level, so its faces and their water-clip twins fall on both sides of the
pre-water prefix, and all ten share a pipeline, `DrawMaterial` and a
material slab. Bevy's GPU batching merges such a run into one multi-draw
batch set and records it on the set's **first** item only
(`SortedRenderBatchSet::flush`). The other items keep whatever batch range
and indirect index an earlier frame left them, which Bevy's own
`render_range` never reads, because it steps over a batch after drawing it.
The split broke that. The pre-water pass drew the batch whole, the
suppression emptied the prefix, and Bevy's transparent pass reached the
batch's later items one by one and drew each again from its stale data.
What that drew depended on the phase's history, so the hero view drew the
box differently after another cell.

Ruled out while finding it: a new cube image, re-inserting the probe
holder, the cluster and light-probe state, Bevy's specialization caches, the
`TextureCache`, entity order, and the phase order and pipelines, which
matched in both rigs. New hero cameras, always-active hero cameras and a
sunless sky each hid it, as did adding a no-op system anywhere in the
`Render` schedule. A single-threaded `Render` schedule showed the outcome
following the system order deterministically. That pointed at state carried
between frames rather than any one cell's data.

The fix: an early-drawn material item wears a draw function of its own,
`EarlyDraw<DrawMaterial, bucket>`, a twin of `DrawMaterial` that draws the
same. The draw function is part of the key Bevy batches on, so every batch
now ends at a prefix's end. Only material items needed it: a particle
system or a gizmo has no mesh instance and always ends a batch.

The render matrix's `CellRig::mirrored` rule is gone, and
`a_cell_reads_the_same_in_a_used_rig_as_in_a_new_one` captures
`prim-box [midday + in-mirror]` first. With the fix switched off it fails
at the original 36/255.

## Why it mattered

The same stale draws happen in the live viewer for any translucent prim
whose faces straddle the water, in every view that splits its phase: a
face drawn twice, or with another item's data, depending on frame history.
