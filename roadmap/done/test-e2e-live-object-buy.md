---
id: test-e2e-live-object-buy
title: Live end-to-end test of buying an object and its contents from the pie
topic: test
status: done
origin: split out of test-e2e-sweep-live-grid (2026-12-18)
refs: [test-e2e-sweep-live-grid, api-g6, viewer-object-pie-buy-take-chain, viewer-build-general-sale-clickaction]
---

Context: [context/automation.md](../context/automation.md).

The sweep's `api-g*` bullet names the Tier G batches that were never driven
against a live grid. Of [[api-g6]]'s families the viewer reaches two:
`ObjectBuy`, which the pie's Buy sends
([[viewer-object-pie-buy-take-chain]]), and
`RequestObjectPropertiesFamily`, whose reply turns the pie's west slot from
Take into Buy. Both had only run on the fake grid's Second Life flavour.

The rest of G6 has no viewer control yet: `RequestPayPrice` (no Pay window),
the spin, `ObjectDuplicateOnRay`, `RezObjectFromNotecard` and
`BuyObjectInventory`. `RezRestoreToWorld` has one, the inventory's Restore to
Last Position, and is left to a stage of its own.

## Work

The stage `a_live_object_and_its_contents_are_bought_from_the_pie`
(`tests/e2e/buying.rs`, `Need::LiveGrid`, two viewers):

- Alpha rezzes a prim, names it with the run's stamp, adds a new script from
  the Content tab and puts it on sale as a copy from the General tab
  ([[viewer-build-general-sale-clickaction]]): For Sale ticked, Copy picked,
  the price committed.
- Beta, brought beside it, opens the prim's pie, picks Buy, and the Buy
  window lists the script; its Buy files a copy in Beta's Objects folder.
- Alpha sells the contents instead; Beta's Buy now opens Buy Contents, and
  the script arrives in a folder named after the prim.
- Beta's balance falls by the price each time: L$1 on aditi, nothing on
  OpenSim, whose stock money module refuses every sale but a free one
  ("Buying anything for a price other than zero is not implemented").
- What Beta bought is deleted and purged, and Alpha deletes the prim,
  however the checks went.

The two viewers claim two accounts in both live nextest profiles.

## What it found

Purging a folder from the Trash left it listed there, although the grid had
deleted it (OpenSim's `inventory.db` held none of the stage's folders). The
session drops a removed folder at once, but the viewer's tree only learns of
a removal from a complete page of the folder that held it, and Purge read
again only an item's folder; for a folder it asked for the folder list,
which only ever adds. Purge now reads each purged folder's parent too
(`purge_commands` in `sl-viewer-inventory`'s `inventory_actions`, with a unit
test). Deleting a folder to the Trash was not affected.

## Measured

Both backends passed on the local OpenSim and on aditi, and the fake grid's
buying stage still passes. On both live grids the contents arrive in a
folder at the top of the buyer's inventory, as the viewer asks.
`book/src/gridspec/economy.md` records the live run.
