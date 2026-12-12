---
id: test-assets-unify-rigged-fixtures
title: Two generators make a rigged fixture; there should be one
topic: test
status: done
origin: noticed while doing test-assets-rigged-mesh-encoder (2026-09-01)
points: 3
refs: [test-assets-rigged-mesh-encoder, viewer-r1, viewer-p17-2]
blocked_by: [viewer-audit-render-fixtures-crate]
---

Context: [context/testing.md](../context/testing.md).

[[test-assets-rigged-mesh-encoder]] added `sl-test-assets::rigged`, and
`sl-viewer-render-fixtures` (then
`sl-viewer-world-scene/src/render_scene.rs`) already had `rigged_strip`.
Both build a `(Submesh, MeshSkin)` for the same purpose — exercise the
skinning path — and `sl-test-assets`' own crate docs open by arguing that
for a fixture oracle to mean the same thing in two tiers "the generator
has to be one".

They are not gratuitously different, which is why this is a task and not
a deletion:

| | `sl_viewer_render_fixtures::rigged_strip` | `rigged::cylinder` |
| --- | --- | --- |
| shape | flat strip, 18 verts, 16 tris | closed cylinder, 45 verts, 64 tris |
| joints | `mPelvis` / `mTorso` | `mTorso` / `mChest` |
| weights | ramp scaled to sum **0.9** | ramp summing to one |
| output | in-memory only | that, plus asset bytes |

Each difference is load-bearing somewhere:

- the **0.9** is deliberate. `rigged_strip`'s doc argues it at length: a
  rig that arrives tidy would let a regression in `to_bevy_rigged_mesh`'s
  renormalization pass unnoticed, because the check would be looking at
  data that never needed fixing. That is the [[viewer-r1]] case, and the
  render baseline is what catches it.
- `mChest` is the cylinder's upper joint because it is the joint the
  catalogue's chest-twist motion drives, which is what lets one asset
  serve both the rigged and the animesh prim.
- the strip is flat because a render baseline wants a subject whose
  silhouette changes obviously when the deformation is wrong.

So the unification is a **design decision**, not a move. The shapes are
the question: either `sl-test-assets::rigged` grows the strip beside the
cylinder (and an unnormalised variant, since `pathological_rig` makes
only *one* of its four vertices unnormalised — not enough for a whole
subject to read as distorted), or the render scene keeps its own geometry
and imports only the ramp and the skin builders. Pick one and say why.

**Why this waits on [[viewer-audit-render-fixtures-crate]].** Today
`sl-test-assets` is the only crate that turns on `sl-texture/encode`, so
`sl-j2c-encode` is absent from the viewer's production dependency tree.
Making it a non-dev dependency of `sl-viewer-world-scene` — a library
five crates and the viewer binary depend on — would put the JPEG2000
*encoder* in all of them, to serve a fixture. Once the fixtures live in
their own crate, that crate can depend on `sl-test-assets` for free.

Audit 2026-10-15: that blocker is done — the fixtures are
`sl-viewer-render-fixtures` (`rigged_strip` in its `src/lib.rs`), a
dev-dependency of the viewer. One caveat for "for free":
`sl-viewer-gallery` takes it as an ordinary dependency, so adding
`sl-test-assets` there brings the encoder into the gallery's tree; measure
with `cargo tree` before choosing the first option.

Costs to budget: reblessing
`baselines/sl-client-bevy-viewer/render/rigged-mesh.toml`, whose recorded
facts (18 vertices, 16 triangles, the `±0.125` bounds) are the strip's
exact geometry, and re-checking the `SymmetricAbout` claim beside the
scene, which names `±0.125 on X` in its own reason string.

Acceptance: one generator produces every rigged fixture in the workspace;
the malformed-weight subject the render baseline needs still arrives
malformed, and its doc says so where the fixture is built rather than
where it is used.

## Done (2026-12-12)

**The first option, the strip beside the cylinder, in a crate of its own.**
`rigged::strip` is the old `rigged_strip` vertex for vertex (18 vertices, 16
triangles, `±0.125` on X, weights summing to 0.9, pelvis and torso joints),
so `rigged-mesh.toml` and the `SymmetricAbout` claim did not move and
nothing was reblessed. Strip and cylinder share `ramp_influences` (renamed
from `cylinder_influences`, which had no outside users) and the identity
skin builder; the strip scales the ramp by `STRIP_WEIGHT_SUM`. Keeping the
render scene's own geometry, the second option, would have left two
generators of rigged vertices, which is what the task set out to end.

The measurement settled *where*, not *which*. `cargo tree` showed that the
viewer binary takes `sl-viewer-gallery` as an **ordinary** dependency, so
the render fixtures ship in the viewer, not only in the gallery. The
JPEG2000 encoder the task worried about is already in the viewer's tree. But
`sl-test-assets` would have added `sl-sound` and its C-built aoTuV libvorbis
and libogg (`vorbis_rs`, `aotuv_lancer_vorbis_sys`, `ogg_next_sys`),
`sl-object-asset` and itself. Both options needed that dependency, so the
choice of shape could not avoid the cost.

So `mesh` and `rigged`, which need `sl-mesh` and nothing else, moved into a
new `sl-test-meshes` crate. `sl-test-assets` re-exports them under their old
paths (`sl_test_assets::rigged::…` everywhere still works), and
`sl-viewer-render-fixtures` depends on `sl-test-meshes` alone, which adds
only itself to the viewer.

The malformation is argued in `strip`'s doc, and
`the_strip_weights_are_the_ramp_short_of_one` (in `sl-test-meshes`) is now
the tripwire. It replaces the viewer's
`the_rigged_fixture_arrives_unnormalized_like_the_wire`, which guarded the
fixture from the consumer's side.

Out of scope and filed as [[test-assets-unify-cube-fixtures]]: the render
scenes still have their own fixture cube beside `mesh::unit_cube_submesh`,
with different UV axes on three faces. Unit tests that build a few weights
inline (`sl-avatar`'s `skin.rs`, `sl-client-bevy`'s `meshes.rs` and
`avatars.rs`, `sl-mesh`'s encoder) are not fixtures shared between tiers and
stay as they are.
