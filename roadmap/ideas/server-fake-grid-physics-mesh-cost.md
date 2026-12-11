---
id: server-fake-grid-physics-mesh-cost
title: Fake grid — what Second Life charges for a physics mesh that is not flat
topic: server
status: ideas
origin: server-fake-grid-mesh-upload-cost (2026-12-11)
refs: [server-fake-grid-mesh-upload-cost]
---

Context: [context/server.md](../context/server.md).

## What

A model's physics mesh is costed by Second Life's server, and the formula is
not published. `upload-http` measured it on aditi (2026-12-11,
`book/src/gridspec/assets.md` § What a model costs):

| physics mesh | triangles | scale | `mesh` | `mesh_physics` fee |
| --- | --- | --- | --- | --- |
| the cube | 12 | 1, 4 | 0.500 | 0 |
| flat sheet 2² | 8 | 1 | 0.500 | 0 |
| flat sheet 4² | 32 | 1 | 3.620 | 0 |
| flat sheet 8² | 128 | 1 / 2 / 4 | 28.963 / 14.481 / 7.241 | 2 |
| flat sheet 16² | 512 | 1 | 231.698 | 10 |
| rippled sheet 8² | 128 | 1 | 87.371 | 2 |

The flat sheets fit 0.04 over each triangle's longest edge, at least 0.5,
which is what `sl_proto::sim_model_cost` imitates. The rippled sheet costs
three times that, and no per-triangle term of size or shape tried explains it
(inverse edges, area, perimeter, altitude, aspect: all within 0.8–1.03 of the
flat value); it looks like the server's Havok shape building. The fee is a
step of the cost (0 to 3.6, 2 from 7.2 to 87, 10 at 232) whose edges are not
known. `FakeSl` charges no fee and costs any physics mesh as a flat one; the
rows it is not held to are in `NOT_IMITATED_AS_SECOND_LIFE`.

## How

More fee requests on aditi (they are free): sheets of one triangle count with
ripples of several heights, a single tilted plane, a closed box, to find what
non-flatness adds; physics meshes whose cost lands between 3.6 and 7.2 and
between 87 and 232 to place the fee's steps. Then fit, imitate, and hold the
rows.
