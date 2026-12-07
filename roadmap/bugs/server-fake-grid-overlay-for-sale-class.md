---
id: server-fake-grid-overlay-for-sale-class
title: Fake grid — the overlay calls land for sale whenever it has a price
topic: server
status: bugs
origin: server-fake-grid-land-transactions-offline (2026-12-07)
refs: [server-fake-grid-land-transactions-offline]
---

Context: [context/server.md](../context/server.md).

`overlay_class` in `sl-fake-grid/src/world.rs` marks a parcel's cells
`OVERLAY_FOR_SALE` whenever its `sale_price` is `Some`, before it looks at
the owner. A change of hands (`land_sales::change_hands`) leaves the price at
`Some(0)`, as OpenSim writes `SalePrice` 0, so land that has just been bought
draws as for sale in every viewer's overlay, the buyer's included, instead of
as the buyer's own.

The listing had the same fault and was fixed with this task: it reads the
parcel's `FOR_SALE` flag now. The overlay was left alone because the two
grids decide it differently and neither is measured:

- OpenSim's `LandManagementModule.SendParcelOverlay` checks, in order, the
  requester's own land, a group's land the requester is a member of, then
  `SalePrice > 0` with no buyer named or the requester named, then no owner.
  The `ForSale` flag is not read, so land for sale at L$ 0 draws as owned.
- Second Life is unmeasured.

## Done when

The overlay class follows each grid's rule (OpenSim's from its source,
Second Life's measured or read off the reference viewer's handling of
`PARCEL_FOR_SALE`), with a unit test for land just bought.
