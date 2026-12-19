---
id: test-conformance-object-link-delink-fake-sl-misreads-links
title: The offline link case once misread which cubes were linked on fake-sl
topic: test
status: bugs
origin: the commit hook's suite run for test-e2e-land-owner-ground-probe-silent-after-raw-upload (2026-12-15)
refs: [test-e2e-land-owner-ground-probe-silent-after-raw-upload]
---

Context: [context/test.md](../context/test.md).

## Observation

`sl-conformance::offline test::object_link_delink::fake_sl` failed once in
the commit hook's full suite run (63 s, rationd concurrency 6.3), with every
measurement of its reach leg wrong:

| Measurement | Expected | Measured |
| --- | --- | --- |
| `line_beyond_reach_from_an_end` | C under A | nothing links |
| `line_beyond_reach_from_an_end_alerts` | none | Link failed, too far apart |
| `line_beyond_reach_from_the_middle` | A and C under B | nothing links |
| `line_beyond_reach_from_the_middle_alerts` | none | Link failed, too far apart |
| `line_within_reach_from_an_end` | C under A | B and C under A |
| `small_cubes_link_within` | 0 m and not 1 m | 64 m and not 65 m |

The alert was "Link failed -- Unable to link any pieces - pieces are too far
apart. \[LinkFailed\]".

Both flavours passed when run alone right after (fake_opensim 41 s, fake_sl
56 s), and every earlier run in rationd's history passed, some at a
concurrency of 22.

## What it says

The reach leg reads its answers through `ask`, which listens only for
`run.pace.quiet` windows and then folds what it heard into `Scene`. Nothing
ties an answer to the command that caused it. If one answer comes late, say a
delink or a move, the next step reads the cubes as still linked or still
apart. The whole bisection in `furthest` then runs on a stale picture:
"64 m and not 65 m" where fake-sl links nothing at all.

## Seen again, otherwise (2026-12-19)

The commit hook's full suite for test-e2e-in-process-relog-keeps-memory
failed `object_link_delink::fake_opensim` after 8 s, at the arrival: "the
arrival streamed nothing to place a cube against" (`census`, after
`settle_scene`). So its settle window saw no object at all of the fake
region's scene, before any cube was rezzed; 148 tests had passed in that run,
`fake_sl` among them. `materials` and `object_touch_grab` place their cubes
the same way.

## To find out

Whether the fake grid ever answers that late, or `Scene` folds updates out
of order. When it recurs, compare the trail recorded under
`small_cubes_tried` with the expected trail.
