---
id: test-conformance-live-drift-2026-12
title: Live conformance runs fail against tables measured in October
topic: test
status: done
origin: test-audit-conformance-census-settles live runs (2026-12-03)
refs: [test-audit-conformance-census-settles, test-avatar-render-info-aditi-quiet-region-occupied]
---

Context: [context/test.md](../context/test.md).

The live runs that verified [[test-audit-conformance-census-settles]] found
these failures. Each one also failed with the build of the commit before it
(`a41b96a8`), on the same grid in the same state. None was there when its
table was measured in October. Each item below gives what was found and how
it was resolved. Everything listed passes on its grid now, except
`avatar-render-info` on aditi, which is filed as
[[test-avatar-render-info-aditi-quiet-region-occupied]].

## The grid answers differently now

- **`task-inventory-stranger`, OpenSim:** a stranger's `FetchTaskInventory`
  is answered (`serial 2, 2 item(s)`, no asset ids, the owner's ids).
  *Resolved: our side changed.* OpenSim's `RequestInventoryFile` always
  answered anybody. October's "not answered" came from our Xfer ids, which
  collided with OpenSim's region-wide transfer table until d75b0329
  (2026-10-16). The OpenSim row and building.md § Somebody else's prim now
  say so.
- **`group-chat`, both live grids:** each invitation records
  `SessionSend (Text)`. *Resolved: our side changed.* b470b1f6 changed how we
  render the message, and the five rows now match it. On aditi, the
  moderation, leave and rejoin legs no longer bring group rosters. The
  conference accept now *does* bring "You were invited to this conversation
  by …" from "Second Life"; the bug's claim had it the wrong way round. The
  table and chat.md hold the December answers. The case no longer puts the
  third avatar back into the census group (see below).
- **`groups`, aditi:** members have a new, undocumented power bit 52
  (`0x10000000000000`) in both stock roles. The table, groups.md and the
  fake grid's Second-Life roles now carry it. A founder's leave now *does*
  bring `AgentDropGroup` over the event queue; the fake grid sends it and
  groups.md says so. The profile's member count is a stale cache, so the
  profile rows are `Any` on Second Life. On OpenSim,
  `outsider_profile_after_the_charter` read "nothing" because
  `LLClientView` drops a repeat `GroupProfileRequest` for the same group
  within about 3 s. The row is now taken from the read-back of the charter.
  The ban capability's single 504 did not come back.
- **`profiles`, aditi:** the second, UDP-shaped profile in
  `client_read_other_told_a` comes from our deliberate change 33d37cb0. The
  row now holds it.
- **`attachments`, aditi:** Mauve has no neighbour on the map, and Dore,
  the only fixture region the map knew, refuses every teleport
  (`invalid_tport`). *Resolved:* `teleport_trace::other_regions` lists every
  candidate, and the move leg tries each in turn until one admits the agent.
  Bonifacio refused one as well; Ahern admits. The operator's
  `ban_line_regions` needs a region that admits the agent; runner.md says so.

## The avatars cannot get where the case sends them

- **`lsl-probes` and `lsl-probes-xengine`, OpenSim:** OpenSim's
  `ScenePresence` leaks `IgnoredControls` after the accept-off
  `llTakeControls` + `llReleaseControls` sequence of `avatar/controls`, so
  forward stays ignored and the avatar cannot walk. Only
  `ForceScriptControlRelease` or a relog clears it. *Resolved:* `put_back`
  sends `ReleaseScriptControls` before the walk back, and lsl.md describes
  the leak.
- **`lsl-probes`, aditi:** passes again (2026-12-03).
- **`effects-sounds`, aditi:** the walk back stuck against an obstacle at
  52/134 on Mauve. *Resolved:* `support::steer` climbs (`UP_POS`) while
  flying once horizontal progress stalls for 3 s. The case passes.

## Not this grid's fixtures

- **`avatar-render-info`, aditi:** the case now waits for Ahern's
  `CoarseLocationUpdate` and stops with a harness state error if anybody
  besides A and B is there, instead of recording "1 other(s)" into every
  read. Two runs eight hours apart both found one other avatar there. Filed
  as [[test-avatar-render-info-aditi-quiet-region-occupied]].
- **`parcel-object-owners`, aditi:** if the primary owns no land, the run is
  recorded `partial` (gridspec-aditi-test-land) instead of failing.

## Grid state the runs had to clear first

- The local grid's `avatars.db` listing two stale attachments on the primary,
  and the estate owner's membership in the census group, were cleared by
  hand.
- `group-chat` no longer puts the third avatar back into the group when it
  finds it there. A leftover membership is ended for good, and
  `c_was_a_member` is recorded but not held. With the aditi third avatar out
  of the group, `groups` counts two members again.
