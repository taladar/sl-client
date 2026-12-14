---
id: test-e2e-live-opensim-estate-covenant
title: Live end-to-end test on the local OpenSim as the estate owner — the covenant
topic: test
status: done
origin: split out of test-e2e-sweep-live-grid (2026-12-14)
refs: [test-e2e-sweep-live-grid, viewer-region-options-estate,
  test-e2e-live-opensim-estate-kick-groups]
---

Context: [context/automation.md](../context/automation.md).

The last of [[viewer-region-options-estate]]'s write paths that
[[test-e2e-live-opensim-estate-tab]] and
[[test-e2e-live-opensim-estate-kick-groups]] left open: the Covenant tab's
notecard drop (`estatechangecovenantid`) and its Reset. It needed a notecard
of the estate owner's, and no e2e flow wrote and saved one yet.

## Done

- `tests/e2e/estate_owner.rs`, one more stage, on the fake grid as its estate
  owner and on the local OpenSim, where the `live-opensim` profile claims
  `account:opensim-estate-owner`:
  - the note: the Notecards folder row's **New Notecard** makes a "New Note",
    which is opened, written and saved in its editor (waiting for the
    editor's "Saved.");
  - the covenant: the note dragged from the inventory onto the Covenant tab
    and confirmed (`EstateChangeCovenant`) shows its text; the window opened
    again reads the same text from the grid, over the estate's own transfer;
    Reset, confirmed, shows "There is no Covenant provided for this Estate.",
    also on a fresh open;
  - cleanup: every "New Note" in the Notecards folder and the Trash is
    deleted and purged before and after, also after a failed check, and a
    failed check resets the covenant; both errors are reported when the
    cleanup fails too.
- The inventory helper reopens the window, so it stands over About Region
  opened before it (it was under it, and the drag could not reach the row).
- The fake grid served one fixed stock body for every covenant transfer,
  whatever covenant the estate named, so a covenant set from a fresh notecard
  read back as the stock text. It now serves the asset the estate's covenant
  id names in the grid-wide store, as both grids do
  (`udp_assets::estate_covenant_asset`), and keeps the stock body for an id
  the store holds nothing under (the fixture covenant of
  `windows.rs`'s manager test). Unit-tested, and stated in
  `book/src/tools/fake-grid.md`.

## Verified

- Fake grid, release, both backends: the stage passes (14–15 s), and so does
  `windows.rs`'s `a_manager_sets_resets_the_covenant_and_messages_the_region`.
- Local OpenSim, `SL_E2E_GRID=opensim --profile live-opensim`, both backends:
  the stage passes (11–19 s). Afterwards every region's `regionsettings`
  covenant is nil again, as before, and the estate owner holds no notecard.
