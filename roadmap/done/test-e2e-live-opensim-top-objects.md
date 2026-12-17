---
id: test-e2e-live-opensim-top-objects
title: Live end-to-end test of the estate's Top Scripts and Top Colliders
topic: test
status: done
origin: split out of test-e2e-sweep-live-grid (2026-12-17)
refs: [test-e2e-sweep-live-grid, viewer-region-top-objects, api-g15]
---

Context: [context/automation.md](../context/automation.md).

The sweep's `api-g*` bullet names the Tier G batches that were never driven
against a live grid. Of [[api-g15]]'s, `LandStatRequest` / `LandStatReply` is
the one a viewer feature stands on: [[viewer-region-top-objects]]'s two
windows. Those were checked by hand on the local OpenSim (the list, sorting,
selection, the beacon), but Return Selected, Disable Selected and the filters
never ran against a grid, and nothing re-checks the rest.

## Work

The stage `a_live_estate_owner_finds_and_returns_its_top_scripts_and_colliders`
(`tests/e2e/top_objects.rs`, OpenSim only: the reports need estate powers,
which no aditi test avatar has, and the fake grid runs no scripts or physics)
logs in as the estate owner and rezzes two prims: one whose script reads its
position a few hundred times five times a second, and one made physical and
spun about its vertical axis on the ground. Then, from About Region's Debug
tab:

- Top Scripts lists the busy prim (asked again until the region has counted
  it), a row picked shows the object's id, a filter by the prim's name
  narrows the report to that one row, Disable Selected is sent, and Return
  Selected takes the prim out of the world and the refreshed report and files
  it in the owner's inventory;
- Top Colliders does the same for the spinning prim, without the Disable.

Either prim still standing when a check failed is deleted. The stage claims
the estate owner from rationd's pool like the estate and land owner's stages
(`.config/nextest.toml`), and reuses their helpers, now `pub(crate)`.

## Found

No viewer bug: the windows, the filter, Return Selected and the request
shapes all held. What the stage learned about OpenSim is in
`book/src/gridspec/estate.md` § Top objects:

- **Disable Selected does nothing on OpenSim**, which has no
  `ParcelDisableObjects` handler; the stage holds that (the busy prim stays on
  the report after it), so a grid that starts honouring it shows up.
- **The colliders report counts only awake bodies, by the last physics
  step's contacts** (ubODE's `GetTopColliders`). A prim spun once with
  `llTargetOmega` was on no report in 90 s; the stage's prim keeps a torque
  on it with `llSetTorque`, set again every second, because ubODE drops a
  torque set while the prim is selected in the editor, as it is when its
  script starts.
- The first run failed on the table's parked pool rows, which carry no name;
  the stage counts named rows only.

## Verified

Both backends passed on the local OpenSim, twice running.
