---
id: viewer-avatar-test-male-female
title: Advanced ▸ Avatar ▸ Character Tests ▸ Test Male / Test Female
topic: viewer
status: ready
origin: split out of viewer-avatar-debug-tools (2026-12-28)
refs: [viewer-avatar-debug-tools]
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
