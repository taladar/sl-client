---
id: test-e2e-live-opensim-estate-kick-groups
title: Live end-to-end tests on the local OpenSim as the estate owner — kick, send home and the allowed groups
topic: test
status: done
origin: split out of test-e2e-sweep-live-grid (2026-12-14)
refs: [test-e2e-sweep-live-grid, viewer-region-options-estate,
  test-e2e-live-opensim-estate-tab]
---

Context: [context/automation.md](../context/automation.md).

The third group of [[test-e2e-sweep-live-grid]], after
[[test-e2e-live-opensim-estate-tab]]: what that task left out of
[[viewer-region-options-estate]]'s write paths but the covenant.

- The Estate tab's kick (`kickestate`): a second avatar, picked through the
  avatar picker, is kicked off the grid.
- The Region tab's send-home of one avatar (`teleporthomeuser`), picked the
  same way.
- The Access tab's allowed groups (`estateaccessdelta`, the group codes): a
  group added through the group picker, and removed again.

## Done

- `tests/e2e/estate_owner.rs`, three more stages, each on the fake grid as its
  estate owner and on the local OpenSim, where the `live-opensim` profile
  claims `account:opensim-estate-owner`, and for the kick and the send-home
  also `account:opensim-god` as Beta:
  - the kick: Beta's own viewer logs `Kicked` with "You have been kicked out",
    and exits. Beta's event log is streamed from before the kick
    (`Viewer::subscribe`), so the entry arrives although the viewer exits in
    the frame it is recorded;
  - sending home: Beta's viewer is told a teleport started, then lands at home
    (`TeleportLocal` / `TeleportFinished`) or, told the teleport failed, is
    kicked with OpenSim's "You were teleported home by the region owner, but
    the TP failed". The fake grid sends an avatar that never set a home to its
    start region, so there Beta has to land; on OpenSim the grid god has no
    home (`GridUser`'s `HomeRegionID` is nil, the sim logs `no home set`), so
    it is kicked;
  - the allowed groups: the first of Alpha's own groups in the group picker
    (on the fake grid one the stage founds for it, `GroupConfig`; on OpenSim
    one the estate owner is a member of) is on the list when the window is
    opened again, and once removed, is not.
- The avatar picker's steps are one helper, `pick_avatar`, shared by the
  access lists, the kick and the send-home.

The earlier note that the estate owner "is in no group" on OpenSim was wrong:
it is a member of one a land census founded. The test takes whichever group
the picker lists first, and fails saying so if there is none.

Left out: the covenant, which needs a notecard of the estate owner's. The
viewer can make one (inventory New Notecard, and its editor), but no e2e flow
writes and saves a notecard yet; it stays open in [[test-e2e-sweep-live-grid]].

## Verified

- Fake grid, release, both backends: the six stages pass (7–10 s).
- Local OpenSim, `SL_E2E_GRID=opensim --profile live-opensim`, both backends:
  the six stages pass (11–13 s). The sim logged both send-homes as `no home
  set` for the grid god, and the estate keeps no allowed groups afterwards.
