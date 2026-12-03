---
id: test-conformance-live-drift-2026-12
title: Live conformance runs fail against tables measured in October
topic: test
status: bugs
origin: test-audit-conformance-census-settles live runs (2026-12-03)
refs: [test-audit-conformance-census-settles]
---

Context: [context/test.md](../context/test.md).

The live runs that verified [[test-audit-conformance-census-settles]] found
these failures. Each one also fails with the build of the commit before it
(`a41b96a8`), on the same grid in the same state. None was there when its
table was measured in October.

## The grid answers differently now

- **`task-inventory-stranger`, OpenSim:** a stranger's `FetchTaskInventory`
  is answered (`serial 2, 2 item(s)`, no asset ids, the owner's ids). The
  table and `book/src/gridspec/building.md` § Somebody else's prim say "not
  answered", measured twice on 2026-10-12. OpenSim's `RequestInventoryFile`
  answers anybody and only leaves the asset ids out for a non-editor. Find
  out what changed before rewriting the row: the grid, or our Xfer
  handling.
- **`group-chat`, both live grids:** each invitation now records
  `SessionSend (Text)`, where the table has `SessionSend`. On aditi the
  conference accept no longer brings the "You were invited to this
  conversation" message from "Second Life".
- **`groups`, aditi:** members have a new power bit (`0x10000000000000`),
  the ban capability answered `504` "Internal Server Error" once (not on the
  next run), and a founder's
  leave no longer brings `AgentDropGroup` over the event queue. On both
  grids, `outsider_profile_after_the_charter` reads "nothing" where the table
  has a profile.
- **`profiles`, aditi:** the client's read of another avatar
  (`client_read_other_told_a`) brings a second, UDP-shaped profile with
  interests and "groups: some", besides the capability's answer.
- **`attachments`, aditi:** the in-region teleport of the move leg is
  refused, `invalid_tport`, on every run.

## The avatars cannot get where the case sends them

- **`lsl-probes` and `lsl-probes-xengine`, OpenSim:** after the
  `avatar/controls` probe, the avatar stops at x≈124 and never reaches its
  spot at 128.5/128 (three tries of 40 s each). Nothing in the region's
  prims stands between the two at standing height.
- **`lsl-probes`, aditi:** the avatar comes to rest at 48.4/60.1 instead of
  38.6/51.7.
- **`effects-sounds`, aditi:** the walk back from the sound location
  (80/176) to the build location (52/62) sticks at 52/134 every time, after
  every leg has passed. Something new stands at about y=134 on Mauve.

## Not this grid's fixtures

- **`avatar-render-info`, aditi:** another avatar was in view of the build
  location on every run, so every read lists "1 other(s)".
- **`parcel-object-owners`, aditi:** never run before. The case documents
  why: it needs land the primary owns, which aditi has none of.

## Grid state the runs had to clear first

These were cleaned up by hand on the local grid; each one leaves a case
failing until someone removes it:

- `avatars.db` still listed two attachments on the primary account
  (`_ap_34`, `_ap_5`), one of them an e2e "Worn By The Viewer" probe whose
  `PROBE events/changed-worn` chat reached the `told_a` metrics of
  `inventory-offers` and `money`.
- The estate-owner account, the third avatar of `group-chat`, was a member
  of the census group, so `groups` counted three members. On aditi the third
  avatar is a member too: `c_was_a_member` is true there and the
  member counts are one higher.
- `group-chat` puts the third avatar back into the group when it found it
  there, so such a membership never clears by itself.
