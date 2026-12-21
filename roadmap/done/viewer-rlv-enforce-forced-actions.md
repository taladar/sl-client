---
id: viewer-rlv-enforce-forced-actions
title: RLV — forced actions and the #RLV inventory sub-protocol
topic: viewer
status: done
origin: user request (2026-07); split from viewer-rlva-enforcement
blocked_by: [viewer-rlv-restriction-state, viewer-sit-stand-actions, viewer-inventory-folder-tree]
---

Context: [context/viewer.md](../context/viewer.md).

Perform the `=force` **forced actions** the object commands, driven by
[[viewer-rlv-restriction-state]]:

- `@sit:<uuid>=force` / `@unsit=force` — via the sit/stand path
  ([[viewer-sit-stand-actions]]);
- `@tpto:<x>/<y>/<z>=force` — force a teleport to a location;
- `@remoutfit=force`, `@attach:<path>=force` — outfit changes against the
  **shared `#RLV` inventory folder**.

The `#RLV` folder is a whole **sub-protocol of its own**: a folder tree the
object addresses **by path** ([[viewer-inventory-folder-tree]] supplies the
tree), with `@getinvworn` (which folders' contents are worn), `@findfolder`
(resolve a name to a path), and path-addressed attach/detach. Model the path
addressing and the worn-state reporting faithfully — content relies on the exact
folder-name matching rules the reference uses.

Reference (Firestorm, read-only): `rlvinventory.cpp` (the `#RLV` folder tree,
path addressing, `@getinvworn` / `@findfolder`), `rlvhandler.cpp` (`=force`
dispatch).

## Parity-audit addendum (2026-08-19)

Missing scope found by the audit: the full force-wear keyword matrix —
28 strings (`@attach`, `@attachall`, `@attachover`, `@attachallover`,
`@attachthis`, `@attachallthis`, `@attachthisover`,
`@attachallthisover`; the 8 `@addoutfit*` synonyms; the 4
`@*overorreplace` synonyms; `@detach`, `@detachall`, `@detachthis`,
`@detachallthis`, `@remattach`, `@remoutfit` as force commands) with
the WEAR_REPLACE vs WEAR_ADD vs WEAR_REMOVE × NODE vs SUBTREE ×
CONTEXT_NONE vs CONTEXT_OBJECT semantics encoded in the dictionary
flags (rlvhelper.cpp:256-283 + rlvinventory.cpp). Also `@detachme`,
`@sitground`, `@adjustheight`, `@setgroup=force`, `@fly=force`; the
`#RLV` folder-name matching rules (`+` stack prefix, `.` hidden folders,
the WearAddPrefix / WearReplacePrefix settings); the `@sharedwear` /
`@sharedunwear` gating restrictions (RLVaEnableSharedWear); the
ForbidGiveToRlv setting (accept llGiveInventory folders into #RLV); and
RLVaSharedInvAutoRename.

## Done (2026-12-21)

- Forced actions (`sl-rlv` `force.rs`, the viewer's `force.rs`):
  `@sit` / `@unsit` / `@sitground`, `@tpto`, `@fly=force`,
  `@setgroup=force` (60 s throttle), `@adjustheight` (where the region
  allows hover), `@detachme`, and the whole force-wear keyword matrix as
  one outfit change per line (`RlvOutfitPlanner`, the reference's
  `RlvForceWear`): locks and `nostrip` honoured, a strip before its lock
  in a line happens and one after it does not.
- The `#RLV` sub-protocol (`sl-rlv` `inventory.rs`, `worn.rs`; the
  viewer's `rlv_outfit.rs` mirror): path addressing with the reference's
  folder-name rules (`+`, `.`, the add / replace prefixes),
  `@sharedwear` / `@sharedunwear`, and the inventory queries
  (`@getinv`, `@getinvworn`, `@findfolder`, `@getpath`, `@getattach`, …)
  answered; an `@attachthis` from an object not yet rezzed waits for it.
- Locks enforced: the inventory greys Detach and Take Off for a locked
  item (Current Outfit links too) and refuses the command; the re-attach
  watchdog (`watchdog.rs`) puts a locked attachment back and undoes a
  wear onto a closed point, at once on Second Life's
  `SaveAssetIntoInventory` (new `Event::AssetSavedIntoInventory`, raised
  by both drivers; `SimSession::send_save_asset_into_inventory`), after
  15 s where none comes (OpenSim). It is fed while it owes a re-attach,
  and an attachment whose item arrives late counts as arriving.
- Give to `#RLV` (`sl-rlv` `share.rs`, `sl-viewer-inventory`
  `rlv_share.rs`, the offer card): an object's or a resident's folder
  named `#RLV/~…` is held back from auto-accept, accepted into the shared
  root and moved and renamed to its path (folders made one by one, as
  AIS3 mints their ids); `@notify` hears `accepted_in_rlv`,
  `accepted_in_inv` (ForbidGiveToRlv on) or `declined` for an object's
  offer on Second Life, whose offer text carries the SLurl the reference
  looks for.
- RLVaSharedInvAutoRename: an item worn from directly under `#RLV`
  without a point in its name is renamed `name (point)`, or, no-modify,
  its folder renamed or a `.(point)` folder made for it, as
  `RlvRenameOnWearObserver` does.
- The RLVa console runs a typed line through the intake as the agent:
  forced actions carried out, queries answered from the world, shown and
  chatted on their channels.
- Inventory: a New Folder sorted below the fold never started its inline
  rename (only a bound row can); the pending rename now scrolls its row
  into view, as the reference does. Found by the live stage.
- Fake grid: its Second Life flavour sends `SaveAssetIntoInventory` on a
  detach into inventory (`AttachmentPolicy::announces_saved_asset`).
- Tests: unit tests for each part (the planner, the shared tree and its
  queries, the watchdog and its gating, the give plan and its filing, the
  rename plans, the offer card, the console); the fake-grid RLV tier runs
  a typed console query; the live stages `rlv_worn_object` (a locked
  collar taken off by its script is put back) and `rlv_give_to_rlv` (an
  object's gift filed under `#RLV`, seen by `@getinv`).

Not done, by decision:

- No live stage for RLVaSharedInvAutoRename: it needs an object item
  directly under `#RLV` worn from inventory; the plans and their
  commands are unit-tested.
