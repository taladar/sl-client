---
id: viewer-remove-all-attachments
title: Detach All + per-attachment-point detach submenus
topic: viewer
status: done
origin: Firestorm full-parity audit (2026-08-19)
refs: [viewer-inventory-worn-actions, viewer-attachment-context-menu,
  viewer-inventory-attach-to-point]
---

Context: [context/viewer.md](../context/viewer.md).

The reference's Avatar ▸ Take off ▸ Detach All
(`Self.RemoveAllAttachments`, menu_viewer.xml L302–319) detaches every
worn attachment at once, and the dynamic "Detach" / "HUD" submenus
(menu names "Avatar Detach" / "Avatar Detach HUD", populated at
runtime in `llviewermenu.cpp`) list each occupied attachment point for
one-click detach of whatever is worn there.

We can detach a specific worn object (`attachment_menu.rs` "detach" →
Command::DetachObjects, [[viewer-attachment-context-menu]] done; the
inventory worn-item actions, [[viewer-inventory-worn-actions]] done)
and attach to a chosen point ([[viewer-inventory-attach-to-point]]
done), but have no detach-all action and no per-point listing (grep
for RemoveAllAttachments / detach_all comes up empty). Scope: a
detach-all command batching Command::DetachObjects over the worn set,
with the reference's enable gate (only enabled while something is
worn), plus per-attachment-point submenus built from the live
attachment map — shared between the top menu's Take off ▸ Detach /
HUD submenus and the avatar self pie menu.

Reference (Firestorm, read-only):
`indra/newview/skins/default/xui/en/menu_viewer.xml` L302–319,
`indra/newview/llviewermenu.cpp` (handle_detach_all, the
"Avatar Detach" / "Avatar Detach HUD" dynamic menu population).

## Done (2026-12-30)

- **Avatar ▸ Take Off** in the menu bar (`take_off_menu.rs`) has HUD, Detach
  and Detach All. HUD lists the eight screen points, Detach the body's points
  by group, both in the reference's order. Its Clothes submenu is left to
  [[viewer-menu-bar-fill-implemented-entries]].
- **The own avatar's pie** has the same under Take Off: Detach HUD and Detach
  are sub-pies with each point at the place it has in the object pie's Attach
  pies (`detach_pie.rs`), and Detach All is live.
- **Every point is listed**, as in the reference, not only the occupied ones:
  a point is greyed unless something on it can come off, Detach All unless
  anything can.
- **Everything on the avatar counts**, HUDs and temporary attachments too.
  What an RLV lock holds on stays on, the rest comes off, in one
  `ObjectDetach` (`sl-viewer-inventory`'s `detach_attachments` module,
  `RlvGate::attachments_held_on`).
- **The Current Outfit Folder** loses an item's link once its object is gone,
  as after any other detach.

Tests: unit tests for the actions, the greying, what a request takes and what
a point lock holds on; the pinned pie and menu bar tables; a world-tier test
that detaches a point and everything from the pie; and an end-to-end test that
does it from the menu bar and the pie on the fake grid.

Not checked live.
