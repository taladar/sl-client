---
id: test-assets-unify-cube-fixtures
title: Two generators make the fixture mesh cube; there should be one
topic: test
status: ideas
origin: noticed while doing test-assets-unify-rigged-fixtures (2026-12-12)
points: 2
refs: [test-assets-unify-rigged-fixtures]
---

Context: [context/testing.md](../context/testing.md).

The same split [[test-assets-unify-rigged-fixtures]] closed for rigged
geometry exists for the static cube. `sl_test_meshes::mesh::unit_cube_submesh`
is the cube the fake grid serves and the conformance uploads send;
`sl-viewer-render-fixtures`' private `cube_submesh` is the one the `mesh-cube`
render scene draws. Both are 24 vertices and 12 triangles on `±0.5`, but their
per-face `(u, v)` axes differ on three of the six faces (`-X`, `+Y`, `-Z`),
so the texture lies differently on those faces.

That difference is the whole cost. The `mesh-cube` scene exists to show that
`to_bevy_mesh` flips V correctly, and its baseline was recorded on the render
fixtures' orientation. Pick one orientation, say why (does either match how a
real uploader lays a cube's UVs out?), have the scene draw
`sl_test_meshes::mesh::unit_cube_submesh`, and rebless
`baselines/sl-client-bevy-viewer/render/mesh-cube.toml` if what it records
moves.

The render fixtures crate already depends on `sl-test-meshes`, so there is no
dependency cost left to measure.

Acceptance: one generator produces the fixture cube in every tier.
