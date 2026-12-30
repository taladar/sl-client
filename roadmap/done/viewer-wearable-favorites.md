---
id: viewer-wearable-favorites
title: Wearable favorites floater
topic: viewer
status: done
origin: Vintage-parity coverage audit (2026-07-22)
blocked_by: [viewer-ui-widget-scaffold, viewer-ui-virtualized-list]
refs: [viewer-inventory-worn-actions, viewer-inventory-attach-to-point,
  viewer-inventory-favorites, viewer-toolbar-customization]
---

Context: [context/viewer.md](../context/viewer.md).

Firestorm's favorite-wearables floater: a small, always-handy list of
hand-picked wearables / attachments for quick wear / take-off without diving
into inventory — the "jewellery box" for things swapped many times a day.
Entries are added from the inventory context menu ("Add to wearable
favorites"), the list shows worn state, and clicking toggles wear / detach
via the existing wear machinery ([[viewer-inventory-worn-actions]],
[[viewer-inventory-attach-to-point]]). Persist the list per account
(inventory links in a client-managed folder, as the reference does, so it
survives across viewers).

Reference (Firestorm, read-only): `fsfloaterwearablefavorites`,
`floater_fs_wearable_favorites.xml`.

Builds on: the wear/detach actions and the inventory link machinery.

## Done (2026-12-30)

- **The favorites** are links in `#Firestorm/#Wearable Favorites` and its
  subfolders, the reference's folder, so both viewers show the same ones. The
  folder is made at login where it is missing. One finder of `#Firestorm` now
  serves it and the animation overrider, so the two do not each make one. The
  folder is locked against changes by hand unless
  `LockWearableFavoritesFolders` is off.
- **The window** (Avatar ▸ Favorite Wearables) lists all favorites, each item
  once, or one subfolder's. A double click puts an item on or takes it off, and
  what is worn is marked. It has a filter, four sort orders
  (`FSWearableFavoritesSortOrder`, three of them in the options menu, as in the
  reference), prompts to make, rename and delete a subfolder, and a remove
  button. The context menu has Wear, Take Off, Edit, Show Original, Assign to
  Folder and Remove from Favorites.
- **Adding**: by a drag from the inventory onto the window, as in the
  reference, or by Add to Wearable Favorites in the inventory's menu, which the
  reference lacks.
- **Deliberate differences**: an item already in the folder is not linked
  twice; removing something that is not a link moves it to the Trash instead of
  deleting it; a subfolder is deleted by way of the Trash, because OpenSim
  deletes only from there.
- **A bug found on the way**: a right press on a table row that was not
  selected opened its menu, but left the selection alone, so the menu's
  entries acted on nothing or on the rows selected before. The table now
  selects such a row, as `LLFlatListView::onItemRightMouseClick` does, which
  also mends the Gestures, Appearance and Money Tracker windows' menus.
- **Elsewhere**: the toolbar button waits for the command registry
  ([[viewer-toolbar-customization]]), and the inventory's own favorites are
  [[viewer-inventory-favorites]].
- **Tests**: unit tests of the list, its orders and filter, the commands, the
  prompts, the folder finder and the lock; an end-to-end test on both fake grid
  flavours. Not checked on a live grid.
