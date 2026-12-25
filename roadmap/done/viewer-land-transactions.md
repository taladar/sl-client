---
id: viewer-land-transactions
title: Land sale & transfer actions — sell, deed, abandon, reclaim, buy pass
topic: viewer
status: done
origin: Firestorm full-parity audit (2026-08-19)
refs: [viewer-parcel-options-general, viewer-money-economy-ui,
  viewer-land-holdings, viewer-land-context-menu]
---

Context: [context/viewer.md](../context/viewer.md).

The reference About Land General tab carries the land-transaction button
row: Sell Land… (the `floater_sell_land.xml` flow — price, sell to anyone
or a specific resident, sell-objects-with-land radio, Show Objects),
Cancel Land Sale, Deed to Group with the optional "owner makes
contribution with deed" checkbox, Abandon Land, Reclaim Land, Buy For
Group, and Buy Pass, each behind a confirmation dialog.

Our nine-tab About Land floater
(`sl-viewer-places/src/about_land.rs`) has none of these:
`AboutLandAction` covers only Apply/Refresh/pickers/landing/access-add,
and the land pie's Buy This Land / Buy Pass slices are greyed
`UNIMPLEMENTED` in `sl-viewer-ui-context-menus/src/land_menu.rs`. Every write
path already exists unused in sl-proto (`sl-proto/src/command.rs`):
`ParcelBuy` (with the group-owned variant for Buy For Group),
`ParcelDeedToGroup`, `ParcelRelease` (abandon), `ParcelReclaim`,
`ParcelBuyPass`, and `ParcelUpdate.sale_price` / `auth_buyer_id`
(`sl-proto/src/types/parcel.rs`) for setting and cancelling the sale
state.

This task adds the General-tab button row with its confirmation dialogs,
the Sell Land floater, the deed-to-group confirmation (plus contribution
checkbox), and wires the two greyed pie slices. The Buy Land purchase
floater itself (currency estimation, covenant agree, group-contribution
removal) stays with [[viewer-money-economy-ui]].

Reference (Firestorm, read-only): `indra/newview/llfloaterland.cpp`
(LLPanelLandGeneral), `indra/newview/llfloatersellland.cpp`,
`indra/newview/skins/default/xui/en/floater_sell_land.xml`,
`indra/newview/skins/default/xui/en/floater_about_land.xml`.

## From gridspec-land-transactions (2026-10-17)

The reference's `ParcelBuy` names the buyer's active group even for a
personal purchase, and OpenSim makes it the bought land's group — pass the
active group as `Command::BuyParcel::group_id`. Second Life refuses a
purchase of land not for sale and a deed without rights with an alert, and
says nothing to an abandon or a reclaim without rights; OpenSim says nothing
to any of them, so the floaters should not wait for an answer.
`book/src/gridspec/land.md` § Transactions.

## Done (2026-12-25)

About Land's General tab carries the reference's transaction rows
(`sl-viewer-places/src/about_land/transactions.rs`), gated by a pure
`transaction_gates` over the reference's `isParcelOwnedByAgent`,
`isParcelModifiableByAgent` and `canAgentBuyParcel`:

- Sell Land… / Cancel Land Sale beside the sale line, one or the other, for
  whoever may sell. The sale line gains "For sale to" (the buyer's name link,
  or Anyone) and whether the objects are included.
- Allow Deed to Group, Owner Makes Contribution With Deed and Deed… (with
  `DeedLandToGroup` / `…WithContribution`).
- Buy Land… and Buy For Group… (the Buy Land window on the parcel), Buy
  Pass… (`LandBuyPass`), and Abandon Land… (`ReleaseLandWarning`) or, for the
  region's owner, Reclaim Land… (sent at once).

The new Sell Land window (`sl-viewer-places/src/sell_land.rs`) has the
price with its rate, anyone or a resident picked with Select, the objects
choice, Show Objects (`ParcelSelectObjects` RT_SELL and
`TransferObjectsHighlighted`), the `SalePriceRestriction` refusal and the
two sale confirmations, skipped for a parcel already for sale.

The land pie's Buy Pass is live (`BuyParcelPassAt`): it is lit by the known
parcel's pass list, and lit for an unknown parcel, which is then asked for.
`ParcelFlags` gains `ALLOW_DEED_TO_GROUP`, `CONTRIBUTE_WITH_DEED` and
`SELL_PARCEL_OBJECTS`, and `group_powers` gains `LAND_RELEASE`.

Deliberate differences:

- The deed checkboxes are draft flags committed by Apply.
- A pass is refused only for a parcel a ban line named, not for the whole
  session.
- Buy Land is not greyed by the maturity preference.
- Sell Land follows the record About Land had, not the land tool's
  selection.

Not done: Linden Sale (a god's auction tool) and Scripts…
(`viewer-script-limits`). Not checked live.
