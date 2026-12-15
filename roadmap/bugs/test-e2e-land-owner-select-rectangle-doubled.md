---
id: test-e2e-land-owner-select-rectangle-doubled
title: A land drag once selected twice the rectangle it was aimed at
topic: test
status: bugs
origin: a stress run for test-e2e-land-owner-ground-probe-silent-after-raw-upload (2026-12-15)
refs: [test-e2e-land-owner-ground-probe-silent-after-raw-upload]
---

Context: [context/test.md](../context/test.md).

## Observation

In a 30-iteration stress run of
`land_owner::test::the_estate_owner_raises_reverts_and_restores_the_ground`,
the `::in_process` backend failed once in `select_rectangle`. Its wait for
"the dragged rectangle" saw the Land tool show 128 m² where the drag was aimed
at 64 m², an 8 m × 8 m site from 2.5 m inside its corners. That is twice the
area, as if one side came out 8 m (two 4 m steps) longer than aimed.

Just before the drag, the camera was reframed and moved from 7.42 m to 15.29 m
from its focus. The ground drag's aim and its release are read through the
GPU pick, so a far camera makes a pixel cover more ground. But a step is 4 m,
and the drag starts and ends 2.5 m inside the corners, so a pixel's worth of
error should not reach the next step, let alone two.

It did not recur in the 150 iterations of both land_owner stages that verified
the seam fix, which included this test on both backends.

## Seen again (2026-12-15)

The commit hook's full suite for viewer-seated-region-crossing failed on this
test's `::process` backend on the fake grid: after 64 s of body, the Land panel
read "Area: 224 m²" for the dragged rectangle. That is three and a half times
the 64 m² aimed at: on the 4 m grid an 8 m × 28 m rectangle, one side five
steps longer than aimed rather than two. The run had no
`sl_viewer_edit::edit_land=debug`, so its drag corners are unknown.

## To find out

`handle_land_pointer` (`sl-viewer-edit/src/edit_land.rs`) now logs the drag's
start, end and snapped rectangle at debug level on release ("land drag
released"). When this recurs with `sl_viewer_edit::edit_land=debug`, that line
shows which corner landed a step out, and whether the drag's own end point was
wrong or the snapping moved it.
