---
id: test-e2e-aditi-mauve-walk-blocked
title: The walk to the aditi build spot in Mauve meets walls since the landing point moved
topic: test
status: bugs
origin: test-e2e-sweep-live-grid, the friendship stage's contested prim on aditi (2026-12-16)
refs: [test-e2e-live-prim-floor-ramp, test-e2e-sweep-live-grid]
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
