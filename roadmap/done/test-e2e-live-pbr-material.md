---
id: test-e2e-live-pbr-material
title: Live end-to-end test of a saved PBR material drawn from its asset
topic: test
status: done
origin: split out of test-e2e-sweep-live-grid (2026-12-17)
refs: [test-e2e-sweep-live-grid, viewer-p27-1, fake-grid-everyone-modify-flags-disagree-with-rights]
---

Context: [context/automation.md](../context/automation.md).

[[viewer-p27-1]] fetches, decodes and draws a face's GLTF material from its
asset, and the sweep asked for that on real PBR content. The Build window's
material Save stage (`a_material_is_saved_from_the_build_window`) already
saved a polished box's material to inventory on aditi; it now goes on to put
that saved material back on the box and checks it is drawn from the asset.

## Work

A `materials` probe (`Probe::Materials`, `MaterialsReadout`,
`Viewer::materials`, `sl-viewer-ctl materials`) lists each PBR face by its
object's full id. For each face it gives the material asset, whether that has
loaded, is loading or is unavailable, whether an override or a hide is on the
face, the asset's decoded base colour, metallic and roughness factors, and
what the face's render material draws (PBR or not, and the same factors).
`MaterialManager::pbr_faces` is what it reads.

The stage closes the inventory, picks the Material channel on the Texture
tab and opens its swatch. In the texture picker it searches for the saved
material, clicks its row and presses OK. Then it waits until all six faces
name a material they did not wear before, loaded, with no override, decoded
and drawn with metallic 1 and roughness 0. On a failure it lists the faces
and the `ModifyMaterialParams` commands the pick sent. On the fake grid the
box is polished first, as on a live grid, so the pick has an override to
clear.

## Findings

- **The picker opened as a texture picker for a material swatch.** It was
  titled "Pick: Texture" and offered Blank and Default, which a material
  picker does not. `build_picker_content` now applies the kind's title and
  hides those two buttons.
- **The picker's rows could not be found by name.** A row had no semantic
  role, and its name took in the icon glyph ("🎨 New Material"). A row is now
  a `TreeItem` named by its label, with its depth as the level and
  `Expanded` on an open folder.
- **A picked material stayed under the face's old override.** Second Life
  keeps a face's override when an update names an asset without a
  `gltf_json`, as `book/src/gridspec/materials.md` already recorded. On aditi
  the new material came in, loaded and decoded, but every face was still
  overridden by its polish. The reference always sends a `gltf_json` with the
  asset (`LLGLTFMaterialList::queueApply`): `""` for a face without an
  override, and for one with an override that override cleared down to its
  texture transforms. `pbr_updates_for_node` now does the same for a pick and
  for New; a whole-object pick sends `-1` with `""` and then the faces whose
  transforms stay. The fake grid already behaved like Second Life and
  reproduced it once the box was polished.
- **A refused material edit was silent.** The viewer dropped
  `MaterialParamsResult`, so an edit the grid refused looked taken: the faces
  kept the viewer's local copy of the override. It now logs a warning and
  posts a local-chat notice with the grid's reason. Like the reference, it
  does not undo the local copy, which stays until the grid next sends the
  object's overrides.
- **The fake grid told a stranger a prim was modifiable when its rights check
  refused the edit.** The fake scene's box had an everyone mask of all
  rights. `as_seen_by` passed modify through to the stranger's flags, but
  `object_rights` (OpenSim's `AggregatePerms`, `everyone &= ~Modify`) refused
  the edit with 403. The viewer therefore let every PBR edit through, and the
  grid turned all of them down unseen. The stage now makes Alpha the box's
  owner, and the fake grid logs each `ModifyMaterialParams` call at debug.
  Dropping modify from `as_seen_by` broke the scripts scene's broken-script
  prim, which grants everyone modify on purpose. That disagreement is filed
  as [[fake-grid-everyone-modify-flags-disagree-with-rights]].

Both backends passed on the fake grid (Second Life flavour) and on aditi. On
aditi, faces that wore the blank material took the saved one, loaded with no
override and drawn PBR with metallic 1 and roughness 0. OpenSim grants no
`ModifyMaterialParams`, so the stage needs Second Life.
