---
id: test-e2e-live-opensim-estate-tab
title: Live end-to-end tests on the local OpenSim as the estate owner — the Estate and Access tabs' write paths
topic: test
status: done
origin: split out of test-e2e-sweep-live-grid (2026-12-14)
refs: [test-e2e-sweep-live-grid, viewer-region-options-estate,
  test-e2e-live-opensim-estate-owner]
---

Context: [context/automation.md](../context/automation.md).

The second group of [[test-e2e-sweep-live-grid]], after
[[test-e2e-live-opensim-estate-owner]]: [[viewer-region-options-estate]]'s
write paths, which were never verified on a live grid, as the local
OpenSim's estate owner.

- The Estate tab's flags: a box flipped and applied (`estatechangeinfo`) is
  how the estate reads when the window is opened again, and the boxes left
  alone read as they did. Voice is the box flipped: public access, direct
  teleport and the payment and age gates would change who may enter the
  estate the other live tests share.
- The Access tab's lists (`estateaccessdelta`): a second avatar added to the
  allowed residents and the managers through the avatar picker, removed
  again with each row's Remove, banned and unbanned.
- The messages: the Region tab's region message and the Estate tab's estate
  message each come back to the sender as a system message.

## Done

- `tests/e2e/estate_owner.rs`, three stages, each on the fake grid as its
  estate owner and on the local OpenSim, where the `live-opensim` profile
  claims `account:opensim-estate-owner` (and for the access lists also
  `account:opensim-god`, the second avatar, whose key sorts after the estate
  owner's so the owner stays Alpha):
  - the flags: voice flipped and applied reads flipped on a fresh open, the
    other six boxes unchanged; flipped back, all seven read as found;
  - the access lists: the owner itself added to the allowed residents, then
    Beta to the allowed residents and the managers; on a fresh open Beta is
    on both and the owner on neither; Beta removed from the managers, then
    the allowed residents, then (logged out) banned and unbanned. Each "not
    on the list" is read once a list the grid sends after it has come (the
    allowed residents follow the managers, the banned residents follow
    both), except the last, which waits for the estate's own reply;
  - the messages: both come back to the sender as a `SystemMessage`.
- The Estate tab's estate-name value carries the test id
  `about-region-estate-name`: empty until the estate reply, which is what
  says the boxes show the estate's flags rather than the window's defaults.
- **Found on OpenSim**: an access change about the estate owner is dropped
  without a word, no list sent (`HandleEstateAccessDeltaRequest`, "never
  process EO"). The fake grid now does the same on both flavours (it added
  the owner to the list), and `book/src/gridspec/estate.md` § Access lists
  says so. The viewer still shows the owner on the list it was added to
  until the window is opened again, as the reference does (it refuses the
  owner only on the ban list, `OwnerCanNotBeDenied`).

Left out: the covenant on OpenSim (the estate owner holds no notecard there;
the fake-grid stage `a_manager_sets_resets_the_covenant_and_messages_the_region`
covers set and Reset), the allowed groups (the estate owner is in no group
there), and kick and send-home, which act on the second avatar's session
(a kick logs it out; sending home, where it has no home set, logs it out too).

## Verified

- Fake grid, release, both backends: the six stages pass (7–17 s).
- Local OpenSim, `SL_E2E_GRID=opensim --profile live-opensim`, both backends:
  the six stages pass (10–25 s); the estate keeps no allowed residents, no
  managers, no bans, and voice on, as found.
