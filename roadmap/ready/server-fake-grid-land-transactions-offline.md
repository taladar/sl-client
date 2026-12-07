---
id: server-fake-grid-land-transactions-offline
title: Fake grid — answer land-transactions as each grid does, and run it offline
topic: server
status: ready
origin: server-fake-grid-parcel-divide-join (2026-12-07)
refs: [server-fake-grid-parcel-divide-join, gridspec-land-transactions,
  gridspec-aditi-test-land]
---

Context: [context/server.md](../context/server.md).

`land-transactions` divides its plot off the region on OpenSim, which kept it
off the fake grid until [[server-fake-grid-parcel-divide-join]]. The divide
works on both flavours now, but a run still differs from the measured tables
(`book/src/gridspec/land.md` § Transactions), so the case is not in the
offline list yet.

## The OpenSim flavour

Tried on 2026-12-07 with the case taking its OpenSim path on `FakeOpensim`
(the primary is the estate owner there: it reclaims the region-wide parcel,
then divides the plot), started from the region centre as the live run is:

- **What the acting avatar is pushed.** Live OpenSim sends every change's
  record to the whole region (`SendLandUpdateToAvatars`), under `-10000` to
  each avatar not standing on the parcel — the acting one included. The fake
  pushes the actor its own record unconditionally: under 0 after a change of
  hands (`parcel_edits::hands_changed`), under its last request's sequence id
  after an About Land save (`echo_parcel`, `EditEcho::LastSequence`). Keys:
  `*_told_a` / `*_told_b` of `buy`, `buy_back`, `deed`, `free_buy`,
  `free_sale_to_b`, `group_buy_back`, `group_sale_to_a`, `group_set`,
  `pass_clear`, `pass_set`, `release`, `sale_to_a`, `sale_to_b`.
- **A reclaim of land the estate owner already holds.** B abandons the plot,
  which hands it to the estate owner (A); A then reclaims it. Live OpenSim
  answers with the record (`-10000`) and the overlay to both; the fake
  refuses a reclaim of the estate owner's own land and says nothing
  (`reclaim_told_a`, `reclaim_told_b`). Read `ClientOnParcelReclaim` first.
- **The deed's listing.** After A deeds the plot to the group and the census
  rests past OpenSim's 30 s listing cache, the live listing reads
  `flags 0x04, owner the group`; the fake's reads `flags 0x80, owner A` — a
  listing of the plot from before the deed, for sale (`deed_listing`).
- **The land helper's answer** (`preflight_b`): the fake's OpenSim flavour
  answers with `landUse` keys, a `membership` map and
  `currency.estimatedLocalCost`; OpenSim's has `landuse`, an empty
  `membership` and no local estimate.

## The Second Life flavour

The live run stands both avatars on somebody else's parcel at the build
location (a group's sandbox, in search, passes L$ 10 for 10 h) and measures
the refusals and the helper only. A Second-Life-flavoured run needs a parcel
like it to stand on — the start region is one parcel held by the catalogue's
owner — and the helper key (`preflight_b`: aditi's billing system was down)
is a live infrastructure failure a fake need not imitate: filter it out for
that flavour and say why in `imitates.rs`.

## Done when

`land-transactions` declares both fake flavours, is in `OFFLINE_CASES` and
passes on both, and the book's sentence on the fake grid in § Transactions
is replaced by a column.
