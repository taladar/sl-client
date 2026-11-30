---
id: viewer-crowd-harness-copies-render-grey
title: Crowd harness copies render grey (snapshot the template before its bake)
topic: viewer
status: done
origin: GPU-avatar Phase 5 crowd harness, OpenSim run (2026-08-14)
refs: [viewer-perf-gpu-avatar-phase5-lod-polish]
---

Context: [context/gpu-avatars.md](../context/gpu-avatars.md); code
`sl-viewer-world-avatar/src/gpu_avatars/crowd.rs`.

`SL_VIEWER_CROWD=N` copies can render **grey / untextured** while the local
avatar is textured (a center-grid copy overlapping the avatar makes it "flicker"
grey/textured). Observed on **OpenSim** (client-bake path, P15.3 client-side
composite — not the aditi server bake). The harness settle-detection waits for
the **visible-submesh set** to stabilize, but the mesh becomes visible
**before** the client-side bake composite finishes applying the
material/texture, so the copies snapshot the template's material pre-bake →
grey. (Cosmetic only — it does **not** affect the frustum-culling verification,
which is bounds / `ViewVisibility`, independent of materials.)

## Since filed (audit 2026-10-15)

The settle detection described above is gone: commit 74d2f78f (2026-08-15)
replaced it with a **manual trigger** — while a crowd is armed a "Spawn crowd"
button on the bottom toolbar shows the live visible-part count, and nothing is
captured until the user clicks it (`sl-viewer-world-avatar/src/gpu_avatars/
crowd.rs`, module docs). That is the first fix option below done by hand: a
user who waits until the avatar looks complete captures the baked material.
What remains is the second option — copies still hold the handles captured at
the click, so a bake that lands (or re-lands) **after** the capture leaves them
grey — and the verification run below, which has not been done.

## Done

- **The copies follow the template's materials.** A bake gives a body part
  another material handle, so the captured handles went stale.
  `follow_template_materials` moves the copies, and the template later copies
  spawn from, onto the handle each source submesh now wears. It walks the
  copies only when a handle changed. Bake-on-mesh faces are painted in place
  and were never affected.
- **Bevy overwrote the posed cull box of GPU-posed skins.** With the first fix
  in, all copies vanished when the bake landed, and a crowd captured after the
  bake never appeared. Bevy marks a `Mesh3d` as changed when its material
  changes, and `calculate_bounds` then puts the mesh's bind-pose box back, after
  `apply_gpu_avatar_bounds` and before the cull. A copy's entity stands near
  the world origin, so it was culled. Real avatars had the wrong box too, but
  beside them. `apply_gpu_avatar_bounds` now marks the skins whose box it
  writes `NoAutoAabb`. The skin binding must not require it: a world without
  that system then has no box at all, and the ray cast cannot hit an avatar.
- **The client-side bake modified its materials every frame**, which made the
  overwrite permanent, and prepared the materials and marked their meshes as
  changed each frame. They are now written only when something differs.

Each has a regression test.

## Limits

- The follow changes materials, not the set of parts: a capture taken before
  a worn mesh body has loaded keeps the system body parts it captured. The
  button's live part count is there to wait for.
- A source submesh that despawns, such as a rebuilt attachment, leaves its
  copies on the last material it wore.

## Verified

OpenSim, 100 copies, headless: captured before the client bake and after it,
all copies are drawn and textured, and the bounds census stays at 2.17 m after
the bake. Without the material follow the copies keep the plain skin, and
without the bounds fix they vanish.

Aditi, 100 copies of an avatar in a mesh body, captured once its part count
had settled (61 parts): the copies in view are dressed and textured like the
avatar. An earlier capture, taken on arrival with 5 parts, kept the system body
(see Limits). No aditi run swapped a bake after a complete capture.
