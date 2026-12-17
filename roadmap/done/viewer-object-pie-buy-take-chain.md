---
id: viewer-object-pie-buy-take-chain
title: Object pie Buy slices + the reference Buy/Take autohide chain
topic: viewer
status: done
origin: follow-up from viewer-object-context-menu (2026-07-21)
refs: [viewer-object-context-menu, viewer-ui-radial-menu, viewer-object-menu-reorder-when-implemented, api-g6]
---

Context: [context/viewer.md](../context/viewer.md).

[[viewer-object-context-menu]] left the object pie's two `Buy` slices greyed
(`UNIMPLEMENTED`) and — deliberately — did **not** reproduce the reference's
west-slot autohide chain, where a `Buy` slice hides the `Take >` sub-pie when
the picked object is for sale. Two reasons, both to resolve here:

- **Buying itself is unwired in the viewer.** The wire path is done
  ([[api-g6]]: `ObjectBuy` with sale-type / price echo — the
  purchase/pay/spin families), and the object pie already fires
  `RequestObjectPropertiesFamily` on open, whose reply carries `sale_type` and
  `sale_price` — so the open-time conditions can know "for sale". What is
  missing is the purchase UI: a confirmation surface showing name, price and
  sale type (contents / copy / original) before any money moves. A pie slice
  must never buy silently on a flick.
- **A chain member that is a sub-pie is not expressible.** `pie_menu`'s
  `PieContent::Chain` holds only `PieAction`s; the reference chain is
  `Buy` (action) / `Take >` (sub-pie). Extend the widget so a chain link can
  be a sub-pie. Navigation (`sub_pie_at` / `follow`) resolves sub-pies
  condition-independently today, which is safe as long as **at most one link
  of a chain is a sub-pie** — enforce that by construction or by test.

Scope:

- Wire both `Buy` addresses (west chain, and the More > south-east slice) to
  the purchase flow, enabled on a new for-sale condition fed from the
  properties-family reply.
- Extend `PieContent::Chain` (or a successor) to admit one sub-pie link;
  re-declare the west slot as the reference chain `Buy` / `Take >`.
- Update the committed `object_pie_keeps_every_address` table in the same
  commit — the addresses themselves must not move (both chain members keep
  the west address, as chains already report).

## From gridspec-money (2026-10-18)

What the purchase flow will be answered with is measured in
`book/src/gridspec/economy.md` § Buying an object: Second Life confirms a
purchase only with balance replies (and `NowOwnObject` for an original) and
refuses a stale price or sale type with an alert; OpenSim refuses any price
but L$ 0 with an `IM_MESSAGEBOX` (now shown as the `SystemMessageTip`). Both
grids sell a copy whose next owner may not copy, so the confirmation should
show the next-owner rights the properties family carries.

## Done (2026-12-17)

- `PieContent::ChainThenSubPie { members, sub_pie }` puts a chain of actions
  before one sub-pie, so a chain cannot hold two sub-pies by construction; the
  west slot is `Buy` (on the new `target-for-sale` condition) or `Take >`. A
  pie relabels when its conditions are amended while open, as the
  properties-family reply arrives after the pie is open.
- Beyond the plan: the confirmation is the reference's two floaters, Buy
  (`buy-object`: the object with its next-owner rights and what it contains)
  and Buy Contents (`buy-contents`: what the owner may hand over, with
  "Wear clothing now"), in `sl-viewer-edit/src/buy_object.rs`. The left-click
  Buy action opens them too. A purchase above the balance shows a
  `NotEnoughCurrency` notice in place of the reference's Buy L$ floater,
  which belongs to [[viewer-money-economy-ui]]. Wearing bought clothing is
  `sl-viewer-inventory/src/wear_bought.rs`.
- `Command::BuyObject` takes the circuit of the object's region, as the
  object may stand in a neighbour; `AgentBalance` moved to `sl-viewer-kit` so
  the floaters can read it.
- The stage `an_object_and_its_contents_are_bought_from_the_pie`
  (`tests/e2e/buying.rs`) found that a folder a `BulkUpdateInventory` brings
  never reached the inventory tree; the parent folder is now re-read.

## Verified

The stage passed on both backends on the fake grid (Second Life flavour,
which charges); unit tests cover the reference's decision order, the floaters'
lists, the chain, the relabel and the bulk-updated folder.
