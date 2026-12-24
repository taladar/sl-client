---
id: test-e2e-experience-profile-opens-the-neighbouring-row
title: The experience-profile stage once opened the neighbouring row's profile
topic: test
status: done
origin: the commit hook's full suite for viewer-window-title-unread-count (2026-12-24)
refs: []
---

Context: [context/test.md](../context/test.md).

## Observation

The commit hook's full suite (5723 s, a loaded machine) failed
`windows::test::an_experience_profile_shows_its_location_word_and_its_group`
on its `::in_process` backend on the fake grid. The `::process` backend of the
same run passed, and both passed in 4.5 s when the test ran alone.

The stage's `experience_profile` helper finds the Allowed table's row named
"Fake Grid Tour", clicks it, presses Profile and waits for the text
"Fake Grid Tour" in the window `experience-profile#…e40001`. That wait ran out
after 60 s with no matching node. The failure screenshot shows why: the
selected row was the second one, "Fake Grid Weather", and the open profile was
Weather's. The click landed on the neighbouring row, so the Tour profile the
test waited for was never asked for.

## Cause

A row whose experience has not been described yet is labelled with its short
id (`short_experience_id`), and the table sorts by that label. Weather's id
(`00000000-…-000000e40002`) shows as `00000000…`, which sorts before
"Fake Grid Tour". While Weather's description was still on its way, Tour was
the second row. The click's pursuit found Tour there and aimed at that spot,
Weather's description arrived before the press, the rows swapped, and the
press selected Weather.

The automation's click aims at a position once the node is stable. A recycled
virtual row keeps its bounds when its content changes, so stability cannot see
the swap. Rows moving when names resolve is intended, so the viewer is not
wrong here.

## Done (2026-12-24)

`experience_profile` in `tests/e2e/windows.rs` now clicks the row until the
model reports that row selected (up to five clicks, 5 s each, logging each
miss), and only then presses Profile. The other Experiences tables in the
stages are read, not clicked and acted on, so the helper was the only place
with this race. Both backends pass alone; the race itself was not reproduced
on demand.
