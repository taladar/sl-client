---
id: viewer-avatar-test-male-female
title: Advanced ▸ Avatar ▸ Character Tests ▸ Test Male / Test Female
topic: viewer
status: done
origin: split out of viewer-avatar-debug-tools (2026-12-28)
refs: [viewer-avatar-debug-tools, viewer-menu-advanced-shortcuts, viewer-outfit-editor]
---

Context: [context/viewer.md](../context/viewer.md).

The two Character Tests entries [[viewer-avatar-debug-tools]] left out:
the reference's `handle_test_male` / `handle_test_female` wear the outfit
folder named `Male Shape & Outfit` / `Female Shape & Outfit`
(`LLAppearanceMgr::wearOutfitByName`).

What it needs, which the viewer does not have yet:

- Find the first category of that name in the user's own inventory
  (outside the Trash) and wear it as an outfit (replace).
- Failing that, find it in the Library and wear it **with a copy**
  (`wearInventoryCategory(cat, copy_items = true, …)`): the Library's items
  are copied into the user's inventory first and the copies worn. Wearing a
  Library folder is not possible today (the Library is read-only and the
  outfit wear works on the user's own items only).
- A missing folder is a warning in the log (`Couldn't find outfit …`), not a
  notice.
- RLV: refused while any attachment point or wearable type is locked
  (`hasLockedAttachmentPoint(RLV_LOCK_ANY)` /
  `hasLockedWearableType(RLV_LOCK_ANY)`).

Menu entries go into `CHARACTER_TESTS_MENU` in
`sl-client-bevy-viewer/src/menu_bar.rs`, after Toggle Character Geometry.

## Done (2026-12-28)

- `sl-viewer-inventory`'s new `wear_outfit_by_name` (`WearOutfitByName`,
  `MALE_TEST_OUTFIT` / `FEMALE_TEST_OUTFIT`): the own folder outside the
  Trash first (breadth-first, through the new
  `InventoryModel::folder_by_name_outside`), fetched whole before it is worn;
  otherwise the Library's, copied and the copy worn. With `LibraryAPIv3` the
  copy is the new `Command::Ais3CopyLibraryFolder` (`COPY
  /category/<source>?tid=…,depth=0`, `Destination` the Clothing folder), in
  both runtimes and in `sl-repl` (`ais3_copy_library_folder`); without it a
  folder of the same name is created in Gestures (first item a gesture) or
  Clothing and each item copied in with `CopyInventoryItem`. The copy is worn
  once every item has arrived; a wear the grid does not answer within 60 s is
  given up with a warning. A name found nowhere is a warning in the log.
- The wear is the inventory's Replace Current Outfit, now the shared
  `inventory_actions::replace_outfit`.
- RLV: `RlvLocks::has_any_outfit_lock` and `RlvGate::allows_outfit_replace`.
- Deliberate differences: the outfit editor the reference opens after a
  Library copy does not exist yet ([[viewer-outfit-editor]]), and the search is
  breadth-first rather than the reference's hash order.
- Not done here: the reference also has these two wears in Avatar ▸ Avatar
  Health as Reset Default Male / Female Avatar (Character Test). They duplicate
  this pair's actions, which the menu bar forbids until
  [[viewer-menu-advanced-shortcuts]] settles the alias marker; noted there.
- Not checked live.
