---
id: viewer-hero-probe-rig-reuse-carries-state
title: A mirror's pooled hero probe rig carries something of its last mirror's surroundings
topic: viewer
status: bugs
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

## Why it matters

The viewer reassigns hero rigs whenever a mirror leaves the budget and
another enters it. If the state survives there as it does in the rig, a
translucent face near a newly bound mirror is lit or reflected with a
previous mirror's surroundings, for as long as the rig stays bound.

## Meanwhile

The render matrix never captures a cell in a rig a mirror has been live in
(`CellRig::mirrored` in `sl-client-bevy-viewer/src/render_stage.rs`), so
every cell after a mirror cell pays for a new rig: the whole R1 mirror sweep
and a few curated pairs. Once this is fixed, drop that rule and put a mirror
cell first in `a_cell_reads_the_same_in_a_used_rig_as_in_a_new_one`, which
then checks that the cells after it still match a new rig.

## To find out

- Reproduce in the rig without the matrix: bind a mirror under a bright
  sky, despawn it, bind a second one, and compare the second's
  `EnvironmentMapLight` specular mips (read back) with a new rig's.
- Whether the live viewer shows it: two mirrors, one leaving draw distance
  so the other takes its rig.
