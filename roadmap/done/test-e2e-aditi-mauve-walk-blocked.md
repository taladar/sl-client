---
id: test-e2e-aditi-mauve-walk-blocked
title: The walk to the aditi build spot in Mauve meets walls since the landing point moved
topic: test
status: done
origin: test-e2e-sweep-live-grid, the friendship stage's contested prim on aditi (2026-12-16)
refs: [test-e2e-live-prim-floor-ramp, test-e2e-sweep-live-grid, viewer-memory-after-aditi-login]
---

Context: [context/automation.md](../context/automation.md).

## Observation

`movement.rs`'s `to_the_aditi_build_spot`, which
`the_own_avatar_walks_up_a_prim_ramp_onto_a_prim_floor` uses on aditi,
teleports into Mauve and walks in a straight line to the build spot 52/62.
When it was written (2026-12-14) every teleport into Mauve landed at its
landing point 116/95, and the walk from there was clear.

On 2026-12-16, tried from the friendship stage, it no longer gets there:

- A teleport into Mauve now lands at about 91/200, 29.6 m up, on a
  platform about 3 m above the ground.
- The straight walk south from there stopped at 54/140: facing the spot,
  every step slid east along something. An avatar that logs in at that
  point (aditi logs it in where it last stood) is stuck the same way.
- Routed by the old landing point 116/95 instead, the walk stopped at
  96/176, on the platform (foot plane 22.35 m over ground at 19.1 m).

The friendship stage now rezzes at the Morris sandbox spot the seated
crossing uses (`sit.rs`'s `build_spot`), which a map teleport reaches
directly. The ramp stage still walks to Mauve and will fail the same way.

## To do

- Find a way down from the platform and a clear path to 52/62 (with the
  person at the viewer, who can look), or
- move the ramp stage to Morris too, if the sandbox there has the dozen
  metres of buildable land ahead of the avatar the ramp and floor need
  (14/100 faces its western border at 14 m: turn east).

`go_to` now logs where each walk starts (info) and every step (debug,
`RUST_LOG=e2e::movement=debug`), which is how the readings above were taken.

## Done (2026-12-16)

The ramp stage moved to Morris: on aditi it teleports to `sit.rs`'s
`build_spot` (14/100, or 14/116 on the process backend) and no longer walks,
so `go_to` and its constants went. Two more things came up there:

- **East was uphill.** Built east, the ramp rose no faster than the land
  (about 6° east and as much north at the spot): two metres up it the foot
  plane lay 0.03 and 0.1 m over the land, under the stage's 0.2 m. The
  stage now builds south, down the land. The process backend's ramp and
  floor end some 4 m short of where the in-process avatar stands.
- **The ramp's rotation was only right facing east.** The stage typed
  `[0, -12, heading]` into the Build window, taking it as "pitch, then turn".
  The fields compose as the reference's `LLQuaternion::setQuat(roll, pitch,
  yaw)` (`LLPanelObject::sendRotation`), which applies the yaw first and
  then the pitch about the region's Y. Our viewer does the same, so built
  south the ramp tipped sideways and the stage refused it. It now types the
  Euler triple of the rotation it wants (`ramp_turn_deg`, through the
  viewer's own `edit_math`). The unit test
  `the_ramp_rises_along_every_heading_and_keeps_its_sides_level` checks six
  headings and that the old triple tips a southward ramp sideways.

Both backends passed on aditi and on the local OpenSim, where the ramp is built
along whatever heading the login gives. One aditi run lost the process viewer to
the kernel's global OOM killer at 13.7 GB anon
([[viewer-memory-after-aditi-login]]) and passed when rerun alone.
