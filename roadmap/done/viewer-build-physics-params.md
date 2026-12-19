---
id: viewer-build-physics-params
title: Features tab — physics shape type & material params
topic: viewer
status: done
origin: Firestorm full-parity audit (2026-08-19)
refs: [viewer-prim-parameter-editing, viewer-build-display-options]
---

Context: [context/viewer.md](../context/viewer.md).

The Features tab's physics block: the **Physics Shape Type** combo
(Prim / Convex Hull / None) and the **Gravity / Friction / Density /
Restitution** spinners. Our Features tab
(`sl-viewer-edit/src/edit_params.rs`) has no physics fields at
all.

The read side already exists (`Command::RequestObjectPhysicsData`,
`Event::ObjectPhysicsProperties`), but the write side is missing: our
ObjectFlagUpdate sender hardcodes `extra_physics: Vec::new()`
(`sl-proto/src/session/circuit.rs:4868` — the message's ExtraPhysics
block is where shape type and the four material params travel). This
task fills that block from a real command and adds the UI, following
the reference commit path (llpanelvolume's sendPhysicsShapeType /
sendPhysicsGravity / sendPhysicsFriction / sendPhysicsDensity /
sendPhysicsRestitution). The display-side "Show Physics Shape When
Editing" toggle stays in [[viewer-build-display-options]].

Reference (Firestorm, read-only):
`indra/newview/skins/default/xui/en/floater_tools.xml` (L3173-3283),
`indra/newview/llpanelvolume.cpp`.

Done (2026-12-19): `Command::SetObjectFlags` takes an optional
`ObjectPhysicsData` that goes out as the `ExtraPhysics` block (both
drivers, sl-repl's `set_object_flags … physics_shape= density= friction=
restitution= gravity=`, and `SimSession`'s `ObjectFlagsSet`). The Features
tab shows the block where the region lists `PhysicsShapeTypes`, with the
shape combo (Prim refused for a mesh without a physics shape, and any type
the region refuses) and the four spinners in the reference's ranges; a
material change sets the material table's physics locally, as
`onCommitMaterial` does. The fake grid keeps a prim's record where a
script's `PRIM_PHYSICS_*` keeps it, applies an edit as OpenSim's
`UpdateExtraPhysics` does and answers a select with it. The stage
`the_features_tab_sets_a_prims_physics` (`tests/e2e/build_physics.rs`)
passed on the fake grid, the local OpenSim and aditi, on both backends;
book/src/gridspec/objects.md records the grids' answers.
