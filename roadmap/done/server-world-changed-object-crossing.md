---
id: server-world-changed-object-crossing
title: Measure and raise changed() when an unworn object crosses a region border
topic: server
status: done
origin: server-world-changed-raisers (2026-11-03), left unmeasured
refs: [server-world-changed-raisers, fake-grid-own-attachments-and-region-moves,
  server-physics-integration, viewer-object-moved-region-reuse]
blocked_by: [gridspec-neighbours-crossing]
---

Context: [context/server.md](../context/server.md).

## What

[[server-world-changed-raisers]] measured `CHANGED_REGION` and
`CHANGED_TELEPORT` only for an object worn across a teleport (handed to
[[fake-grid-own-attachments-and-region-moves]]). An object that is not worn
and crosses into the neighbouring region by itself has not been measured. The
fake grid cannot make that crossing either: `sl-fake-grid` has neighbouring
regions and an avatar crossing (`fixtures/border.rs`, `crossing.rs`), but no
object ever moves from one region to the next.

## Scope

- **Measure.** Add a probe (for example `events/changed-crossing`) whose
  object crosses the border by itself. Try the ways a script or a viewer can
  do that, and record which work on which grid:
  - a script's `llSetPos` / `llSetRegionPos` past the edge;
  - a viewer's edit move past the edge;
  - a physical object pushed over it.

  For each, record the bits, how many times they come, in which prims, and
  whether the script carries on, restarts (`state_entry` again) or keeps its
  globals and listens. Run it on aditi (the border rez spot from the
  "Aditi border rez & camera" notes) and both local OpenSim engines; the
  local 2×2 megaregion may hide a crossing, so check that first and use a
  region with a real neighbour if it does.

- **Write it down** in `book/src/gridspec/lsl.md`, in the owner-and-region
  table of § `changed`: what a viewer's change raises.

- **Cross on the fake grid.** Move an object, its contents and its running
  scripts (saved and restored as a take and a rez already are) from one
  region's store into the neighbour's, retire it on the old region's
  circuits and announce it on the new one. Raise what each grid raises. Hold
  it with a `tests/scripts.rs` case on both flavours. Physical motion over the
  edge waits for [[server-physics-integration]]; a script's or a viewer's
  move does not.

## From server-lsl-lib-physics-vehicles (2026-11-15)

`osTeleportObject` to a point off the region is OpenSim's crossing
(`SceneObjectGroup.TeleportObject`'s cross-region half, with a 20 s cooldown
per mover and the `OSTPOBJ_STOPONFAIL` flag); the fake grid answers it −1
(`script_physics::teleport_object`) until objects cross. The fake grid's
physics now moves a physical object by forces, impulses, vehicles and
characters as well, all clamped at the region's edge.

## Done (2026-12-10)

- **Measured** by the new `events/changed-crossing` probe on the local OpenSim
  under YEngine and XEngine. Its prims are a root A, a child B and a relay C
  that stays put. A picks the nearest edge with a neighbour (`llEdgeOfWorld`),
  stands 4 m inside it and crosses four ways: `llSetPos` 2 m past it,
  `llSetRegionPos` there, an owner's edit move (the `edit` drive's
  `what=move`), and a physical push (`llSetVelocity`). After each it steps home
  and reports. The local grid's regions are separate, not a megaregion: A
  crossed north into North Region.
  - YEngine: `llSetPos`, the edit and the push cross. Both prims hear
    `CHANGED_REGION` in the neighbour and `CHANGED_REGION | CHANGED_TELEPORT`
    back home, and the scripts keep their globals, listens and permissions.
    `llSetRegionPos` answers `FALSE` and stays.
  - XEngine: every arrival starts every prim's scripts again, with no
    `changed`, losing their globals and grant. The probe keeps what it needs in
    the prims' descriptions to recover and report this.
- **Aditi: not run.** No border spot with scripts allowed on both sides was
  reachable. Filed as [[gridspec-object-crossing-aditi]], blocked on
  [[gridspec-aditi-test-land]]. The Second Life flavour follows the
  reference's documented behaviour (and the measured ridden-vehicle crossing).
- **Book:** the crossing rows in `book/src/gridspec/lsl.md` § `changed`; the
  probe corpus chapter's per-circuit derez and the XEngine restart pitfall.
- **Runner:** `clear_away` derezzes the grounded prims with one `DeRezObject`
  per circuit, since a prim that crossed is the neighbour's to derez.
- **Fake grid:** `sl_fake_grid::object_crossing`, with
  `ImitatedGrid::object_crossing_policy`.
  - A script's `llSetPos`, Second Life's `llSetRegionPos` (10 m reach), an
    edit move, or physics taking an unworn, unridden root past an edge with a
    neighbour files a departure.
  - The region's heartbeat carries each departing linkset into the neighbour
    after the tick: its contents, its scripts (saved as they leave, brought
    back by `RegionScripts::travel` with the change bits), what scripts wrote
    of each prim, its seats, linkset data, pay layouts, and the root's physics.
    It is killed on the old region's circuits and announced on the new one's,
    under the same full ids and fresh local ids.
  - OpenSim's `CHANGED_TELEPORT` comes where the owner's root presence in the
    destination last came by a login or a teleport (`SimState::arrived_by`).
  - Held by `an_object_crosses_into_the_next_region` on both flavours in
    `tests/scripts.rs`.
- `osTeleportObject` to a neighbour is left for
  [[server-os-teleport-object-crossing]].
