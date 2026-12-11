---
id: server-fake-grid-object-record-texture-ids
title: Fake grid — list face textures in a Second Life object record
topic: server
status: done
origin: gridspec-object-properties (2026-10-09)
refs: [gridspec-object-properties, server-fake-grid-object-update-forms]
---

Context: [context/server.md](../context/server.md).

Second Life's `ObjectProperties` carries a `TextureID` list: one id for each
face of the prim, not deduplicated — a new cube's reads the default texture
six times (`object-properties`, aditi, 2026-10-09,
`book/src/gridspec/objects.md` § Properties). OpenSim sends none
(`CreateObjectPropertiesBlock`: "still not sending, not clear the impact on
viewers"). The fake grid sends none on either flavour, and the case's
`texture_ids` metric is the one field of a new prim's record no run is held
to.

It was left out of [[gridspec-object-properties]] because the list needs the
prim's **face count**, and the fake grid has none: an `Object` holds its
texture entry as the undecoded blob, and `decode_texture_entry` takes the
count from its caller. The count follows from the shape (path and profile
curves, cut, hollow, and for a sculpt or a mesh something else again), which
the viewer's prim mesher works out and nothing below it does.

## To do

- A face count for a prim's shape somewhere the fake grid can reach — in the
  pure crate that owns the shape, not copied out of the viewer's mesher.
- `PropertiesPolicy::lists_textures` (`sl-fake-grid/src/imitates.rs`): on
  for Second Life, off for OpenSim; `SceneFixtures::record_of` fills
  `texture_ids` from the decoded texture entry, one id a face.
- Measure before building what is not known yet: what the list holds for a
  **child** prim's record and for a root's (the reference viewer reads it as
  the linkset's), and for a sculpt and a mesh. `object-properties` read a
  lone cube only.
- `texture_ids` joins the case's table of measured answers, so both live
  grids and both flavours are held to it.

No viewer code of ours reads the list today.

Audit 2026-10-15: the viewer's prim mesher *is* a pure crate — `sl-prim`
(Bevy-free, I/O-free) tessellates a `PrimShape` and its `PrimMesh` has a
`face_count()`. `sl-fake-grid` does not depend on it and tessellating to
count faces is heavier than needed, so the first bullet is either a cheap
face-count function beside `sl-prim`'s profile/path face ranges or that
dependency; sculpts and meshes still need their own answer.

## Done (2026-12-11)

**Measured.** `object-properties` gained a sixth leg: one face of the linked
root painted with the library blank texture, the root's record read against
its own faces and the linkset's, then the child made a cylinder and then
sculpted, its record read after each. `object-select-scene` selects the mesh
prim of its region with the lowest local id and fetches the mesh. On aditi:

- a root's list is **its own** faces, the painted one among them, never the
  linkset's;
- a cylinder child lists its three faces;
- the sculpted cylinder still lists **three**, and a stranger's mesh on a
  cylinder's path and profile lists three where its mesh has four faces.

So Second Life counts the list from the **path and profile alone**, sculpt or
mesh set aside. OpenSim lists nothing in every leg.

**The face count** needed no new code: the fake grid already counted faces for
`llGetNumberOfSides` (`sl_lsl_runtime::library::faces_of`, measured by the
`prim/faces` probe) through its own `shape_of`, which the audit above missed.
`sl_fake_grid::path_profile_faces` / `path_profile_textures` call it with the
sculpt set aside, and `SceneFixtures::properties_of` fills `texture_ids` from
them where `PropertiesPolicy::textures` is
`RecordTextures::PathAndProfileFaces` (Second Life; `Nothing` for OpenSim, an
enum rather than the planned `lists_textures` bool, which would have been the
policy's fourth bool).

Held: `texture_ids`, `new_cube_texture_ids`, `linked_root_texture_ids`,
`cylinder_child_texture_ids`, `sculpt_took` and `sculpt_child_texture_ids` join
`object-properties`' table; `object-select-scene` holds `mesh_texture_ids`
where a mesh is in view (the local OpenSim's start region has none). All
four grids pass both cases. Unit test:
`prim_state::test::a_record_lists_the_textures_of_the_path_and_profile_faces`.
Book: `book/src/gridspec/objects.md` § The texture list.
