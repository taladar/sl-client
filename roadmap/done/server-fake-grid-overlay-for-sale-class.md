---
id: server-fake-grid-overlay-for-sale-class
title: Fake grid — the overlay calls land for sale whenever it has a price
topic: server
status: done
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

## Fixed (2026-12-07)

`overlay_class` follows `SendParcelOverlay`'s order on both flavours: the
viewer's own land, a group's land the viewer is a member of (the session's
`AgentGroups`, carried as `OverlayViewer`), land priced above L$ 0 offered to
nobody in particular or to the viewer, nil-owned land as public, anybody
else's otherwise. Land just bought draws as its new owner's
(`land_just_bought_draws_as_its_new_owners`), the seller's own land stays its
own while for sale, and land offered to one buyer is somebody else's to a
third avatar.

Two more faults turned up on the way. The fake grid's class numbers had own
land and somebody else's swapped (1 and 3) against both `llparcel.h` and
OpenSim's `LandChannel`, so every viewer drew its own land as somebody else's
and the reverse; and a child circuit's overlay was coloured for a nil agent,
where OpenSim colours it for the child agent's own id.

Second Life's rule is still unmeasured: the test avatars own no land on aditi,
and the reference viewer only draws the class the simulator sends. The
`FakeSl` flavour draws by OpenSim's rule, as the other unmeasured land rules
do, and the land chapter says so.
