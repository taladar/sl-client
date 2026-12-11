---
id: server-fake-grid-terraform
title: Fake grid — terraforming, undo and bake
topic: server
status: done
origin: gridspec survey (2026-10-03)
refs: [gridspec-survey]
blocked_by: [gridspec-terrain-editing]
---

Context: [context/server.md](../context/server.md).

## What

`ModifyLand` / `UndoLand` are unhandled and a raw upload re-broadcasts nothing.
Brushes, patch re-broadcast, undo honoured per flavour, bake baseline.

## How

Implement the behaviour the discovery task measured and the book's
`gridspec` chapter records, per `ImitatedGrid` flavour (a row in
`sl-fake-grid/src/imitates.rs` for every divergence), and hold it to the
measurement with the discovery task's conformance cases run against
`FakeSl` and `FakeOpensim`. See `roadmap/context/gridspec.md`.

## Measured by gridspec-terrain-editing (2026-10-18)

`book/src/gridspec/terrain.md` § Editing has the answers. Per flavour: a
stroke sends the one moved patch to every avatar (OpenSim), a refused stroke
nothing (both); OpenSim's brushes are its `PaintBrushes` (cosine raise/lower,
flatten reaching `√2` × radius, revert reaching `√radius`), the area form its
`FloodBrushes`; undo does nothing on OpenSim; limits are counted from the
baked map and skipped for a god (OpenSim's region owner by default); a RAW
load re-bakes; bake is silent. When done, drop the brush rows from
`NOT_IMITATED_AS_OPENSIM` in `sl-conformance/src/cases/terrain_editing.rs`.

## From server-lsl-lib-ossl-land-writers (2026-11-15)

The region has a live heightmap now: `region_edits::RegionEdits::ground`
(`terrain::Heightmap`, read through `terrain::LiveGround`), the fixture's
closed form until the first edit, and every ground reader goes through it
(session streams, the avatar controller, physics, scripts, teleports, the RAW
download a session opens with). A script's `osSetTerrainHeight` moves it and
the moved patches go to every viewer after the tick
(`RegionChange::TerrainPatched`). Brushes, undo and a RAW upload should write
there; a session's RAW download is still the snapshot it opened with.

## Done (2026-12-11)

`sl_fake_grid::terraform` answers `ModifyLand`, `UndoLand` and the bake:

- The brushes are OpenSim's `PaintBrushes` (point form) and `FloodBrushes`
  (area form) ported line for line, `NoiseSphere`'s Perlin field included
  and held to values Mono printed from OpenSim's own `TerrainUtil`.
- Who may move a cell is `CanTerraformLand`: an estate manager or a god
  anywhere, anybody else on land that allows terraforming, its own, or its
  group's with `LAND_ALLOW_EDIT_LAND`; the area form naming a parcel is the
  parcel's to terraform or nothing. A refused stroke tells nobody.
- The region's limits hold everybody but a god (`god_powers`: OpenSim's
  region owner), counted from the baked heightmap
  (`RegionEdits::baked`), every patch the stroke moved held — OpenSim's own
  pass scans blocks from the stroke's corner with two corners swapped, which
  is the same for a stroke inside one patch.
- The moved patches go to the editor at once and to everybody else as
  `RegionChange::TerrainPatched`. Undo does nothing; a bake is an estate
  command, silent.
- A RAW upload of the region's size is loaded as the ground
  (`RegionEdits::load_raw`) and baked, the patches it moved sent to every
  avatar; the download reads the ground as it stands at the download, not
  the snapshot a session opened with.

Both flavours stroke alike, Second Life's brushes being unmeasured. The
brush rows left `NOT_IMITATED_AS_OPENSIM` (now empty); A's stroke rows joined
`NOT_IMITATED_AS_SECOND_LIFE`, under its existing reason: the fake grid's
first account is an estate manager there, aditi's A a resident.
