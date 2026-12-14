---
id: test-e2e-live-prim-floor-ramp
title: Live end-to-end test of the foot plane on a prim ramp and a prim floor
topic: test
status: done
origin: split out of test-e2e-sweep-live-grid (2026-12-14)
refs: [test-e2e-sweep-live-grid, viewer-avatar-ground-from-collision-plane]
---

Context: [context/automation.md](../context/automation.md).

[[viewer-avatar-ground-from-collision-plane]] stands the avatar and its feet on
the collision (foot) plane the simulator reports. `tests/e2e/movement.rs`
covered flat ground and a slope; a prim floor and a ramp need a live grid,
since the fake grid's avatar controller collides with no prim.

## Done

- `tests/e2e/movement.rs`,
  `the_own_avatar_walks_up_a_prim_ramp_onto_a_prim_floor`, live only
  (`Need::LiveGrid`): from the Build window the avatar rezzes a 6 m ramp
  pitched 12° along its heading, its lower edge 1.5 m ahead and just under the
  land, and a 5 m floor at its top; it steps up the ramp and checks that the
  foot plane is the ramp's tilted top face (normal within ~8°, height within
  10 cm under the avatar, at least 20 cm over the land) with both feet
  planted; then steps on onto the floor and checks the same against its level
  face, 1.2 m over the land. Both prims are deleted afterwards, also when a
  check failed. The ramp's face is checked to rise along the walk before the
  walk, so a turn written the wrong way fails as that.
- The walk steps in 10-frame taps, letting the avatar come to rest after
  each: a walk held until the readout shows the distance runs metres past it,
  as the readout lags.
- The delete selects each prim with the Move tool and waits until exactly it
  is selected, clicking again if not: the Select action waits for build mode,
  not the selection, and at the Default Region centre a click once selected a
  probe volume round other content. A pie on the floor under the avatar puts
  its lower slices under the toolbar.
- `objects.rs` shares its rez helpers (`rez_a_prim`, `place_a_prim`,
  `name_it`, `shape_and_place`, which now takes all three Euler angles), and
  its leftover sweep knows the ramp's and the floor's sizes.
- On aditi the stage first brings the avatar to the build spot, Mauve 52/62
  (`fixtures.aditi.toml`'s `build_location`), and turns it east: a `uri:`
  start or a teleport into Mauve is routed to its landing point (116, 95),
  where nobody may build. An avatar standing in another region goes to Mauve
  by the world map (`handover.rs`'s `ask_teleport`, now shared). From the
  landing point it walks with the arrow keys: it turns towards the spot when
  it faces more than 0.2 rad off, holds the forward key 30 frames while more
  than 8 m away and taps it closer in, comes to rest after each, and fails as
  stuck after eight walks that bring it no closer. Turns halve their hold
  each time they pass the heading.

## Verified

- Local OpenSim, `SL_E2E_GRID=opensim --profile live-opensim`, both backends
  pass (38–44 s); the feet were checked (no overrider), and no prim is left.
- aditi, `SL_E2E_GRID=aditi --profile live-aditi`, release build, both
  backends side by side on two pool avatars (504–505 s, about 340 s of that
  the stage's own wait for a quiet scene at login). Both walked from Mauve's
  landing point to within 1.3 m of 52/62 in about 40 s, built, and held the
  ramp's and then the floor's face; the prims were taken down. The feet went
  unchecked: the avatars' overrider plays no built-in stand.
