---
id: viewer-audit-world-api-query-tests
title: sl-viewer-world-api has 214 functions and 5 tests
topic: viewer
status: done
origin: static code audit (2026-08-26)
points: 5
refs: [viewer-audit-object-children-index]
---

Context: [context/viewer.md](../context/viewer.md).

`sl-viewer-world-api` is the largest test gap in the viewer: 214 functions and
methods against **5 tests**, all of them on `TerrainState` and small helpers.

Every one of these is pure over a synthetic `HashMap` and needs no Bevy — and
none is referenced from any test anywhere in the workspace:

- `ObjectState::{tracked_descendants:4874, linkset_members:4992,
  linkset_root_of, minimap_objects:5338, attachment_roots_by_wearer:5402,
  pick_summary, non_motion_blocks_changed}`. `non_motion_blocks_changed` is the
  highest-consequence one — it decides whether a re-tessellation happens;
- the extra-param parsers `reflection_probe_from_object:5692`,
  `particles_from_object:5837`, `bevy_rotation_of:5936`,
  `surface_info_from_hit:6238`.

Four self-contained state machines in the same file, also untested and also
plain data-in/data-out: `DerenderList` (`:2686-3029`, with `HiddenBy` /
`DerenderKind`), `SelectionSet` (`:109-357`, add/remove/toggle/linkset
semantics), `MuteModel` (`:632`) and `CameraRig` (`:2263`).

This is the prerequisite for [[viewer-audit-object-children-index]] — the
children index changes exactly these query methods, and there is nothing pinning
their current behaviour.

## Partly done (2026-09-20)

The hierarchy queries the children index rewrote are covered now, in
`object_graph.rs`'s own `mod tests` (15 tests): `linkset_members`,
`linkset_prim_count`, `linkset_root_of`, `remove_object` and its
`tracked_descendants` walk, `attachment_roots_by_wearer`, `wearer_of`,
`attachment_point_of`, `purge`, and `children_of` itself. Ten of them were
written against the pre-index implementation and passed unchanged after it,
which is what they were for.

Still open, and the reason this task is not done: `minimap_objects`,
`pick_summary`, `non_motion_blocks_changed` (the highest-consequence one — it
decides whether a re-tessellation happens), the four extra-param parsers, and
the four state machines `DerenderList` / `SelectionSet` / `MuteModel` /
`CameraRig`.

Audit 2026-10-15: the crate has been split since, so the line numbers above
point nowhere. Where the still-open targets live now: `minimap_objects`,
`pick_summary` and `non_motion_blocks_changed` in `object_graph.rs` (its
tests still do not touch them); the four extra-param parsers in
`object_components.rs` (no tests); `DerenderList` and `CameraRig` in
`world_state.rs` (no tests); `SelectionSet` in `edit_selection.rs` (one
test); `MuteModel` moved out to `sl-viewer-social/src/mute.rs`.

## Done (2026-12-04)

Every target the audit named is now pinned, in its own module's tests:

- `object_graph.rs`: `minimap_objects` (a child carries its root's bits;
  avatars, attachments and an attachment's children are left out; an orphan
  child is plotted with its own bits), `pick_summary` (a child resolves its root
  and unions the flags; a worn child stops at the attachment root and names the
  wearer; untracked is `None`, an orphan is its own root), a parent cycle that
  both walks survive, `non_motion_blocks_changed` (a motion-only update is no
  change; each of the flags, material, text, text colour, texture animation,
  extra parameters, linkset and attachment identity is one on its own; a local
  echo lets an equal update through), and `ShapeFingerprint::of` (a prim's
  scale is not geometry, grass rebuilds at 1 mm, flexi on its softness only).
- `object_components.rs`: `reflection_probe_from_object` with the box and
  sphere volume, falloff, radius and near-clip floor;
  `light_from_object` (linear channels, alpha as intensity, the projector
  parameters); `particles_from_object` (no block and the zero-CRC stop sentinel
  are no source); `bevy_rotation_of`; `surface_info_from_hit` in the region
  frame (axis map, binormal in the surface, face index, ST flip), with a face's
  repeats applied to the UV, in a HUD object's frame, and without a triangle.
- `world_state.rs`: `CameraRig` (the rear-view default, the clamped orbit seed
  and reset, the aim round trip and its pole clamp, the held up), the
  `WorldUiVisibility` hiders, and `DerenderList` (kinds, the upgrade-never-
  downgrade repeat, exact subtree release on remove and on clearing the
  temporary entries, the queued-object inheritance, the friends-only filter's
  purge and release).
- `edit_selection.rs`: `SelectionSet`'s promote-on-reselect, the plain clicks
  that keep a selected node's properties, the face toggle that drops an emptied
  object, a face toggle on a whole-object selection, properties matched by key,
  the name echo, removal by full id across circuits, and `clear`.
- `MuteModel` is a thin wrapper over `sl-proto`'s `MuteList` now, whose
  matching was already tested; the by-name keying (`has_by_name`, a re-block
  replacing, an unblock by name) and the limit were not, and are.

One bug found on the way: re-derendering an entry that had been made without a
name (the properties reply not yet in) filled the name in but neither bumped
the revision nor marked a permanent entry dirty, so the blacklist floater kept
showing it blank and the file never kept the name. Both happen now.

`fixture_object`, the shared bare `Object` every tier's tests start from, moved
from `sl-viewer-world-objects` down into `sl-viewer-world-api` so these tests
can use it; the object layer re-exports it, so its callers are unchanged.
