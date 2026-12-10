---
id: test-live-e2e-side-by-side
title: Live end-to-end tests that crowd each other when run side by side
topic: test
status: ready
origin: an audit of the live tier for the live-opensim / live-aditi profiles (2026-12-10)
refs: []
---

Context: [context/testing.md](../context/testing.md).

The nextest profiles `live-opensim` and `live-aditi` run the live end-to-end
tier side by side. Each test logs in as the avatars rationd assigned it
from the grid's account pool. The tests that must have the region to
themselves, or must have their usual avatars, claim the whole pool in
`.config/nextest.toml`, which makes them wait until they are alone.

The rest share a region with whatever else runs. On OpenSim every viewer
of every test starts at `Default Region` 128,128. On aditi each avatar
starts where it last logged out. An audit found these remaining risks. None
has been seen to fail yet, since no full side-by-side run has been made.

- **Rezzing at the spawn point (OpenSim, medium).** `place_a_prim`
  (`objects.rs`) tries 12 fixed spots relative to the avatar, waiting 20 s
  on each. Every concurrent test aims at the same spots.
  - `pilot::a_ground_point_at_the_edge_of_the_view_is_revealed_and_rezzed_on`
    uses one of those spots with no fallback, and leaves its prim on a live
    grid.
  - `two_avatars::two_residents_befriend_trade_rights_and_contest_one_prim`
    rezzes once on the same patch.
  - `terrain::the_viewer_has_ground_beside_its_avatar` needs that ground
    free.
- **Being pushed (OpenSim, medium).** In the `movement` test
  `the_arrow_walks_the_avatar_in_the_flycam_and_w_flies_only_the_camera`,
  the avatar must drift less than 25 cm while other avatars log in on the
  same spot.
- **Beta accepts every offer card (low).** In `two_residents_befriend…`,
  `accept_every_offer` assumes every card is Alpha's.
- **A weak check (OpenSim, low).** `two_avatars::a_resident_sees_another_type`
  checks only for a "T" in the radar row, which every `… Tester` name has.
- **Grid state left after a failed run (low).** Block lists and friendships
  persist on the grid, and a later test pairing the same avatars inherits
  them.

The likely fix for the OpenSim items is a start spot per stage rather than
one for all, for example by the stage's first avatar. The local grid has
four touching regions and Far West Region, and room in each. That needs a
full run to check that no test depends on `Default Region` itself.

Fixed with the profiles: the `script_errors` test
`an_own_objects_errors_open_the_window_and_others_are_not_shown` now
declares `Need::GridControl`. It drove the grid's side without
declaring it, so it failed on live grids. `teleport_back` declares
`Need::SecondLife`, since it names aditi's regions; before, it also ran,
and failed, on OpenSim.
