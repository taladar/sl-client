---
id: viewer-object-wear-attach
title: Wear / Add / Attach To an in-world object from the object menu
topic: viewer
status: done
origin: Firestorm full-parity audit (2026-08-19)
refs: [viewer-object-context-menu, api-g1,
  viewer-object-menu-reorder-when-implemented,
  viewer-inventory-attach-to-point]
---

Context: [context/viewer.md](../context/viewer.md).

The reference object menu can attach a picked in-world object directly
to the avatar: **Wear** (`Object.AttachToAvatar` — take and attach,
replacing whatever sits at the default/last point), **Add**
(`Object.AttachAddToAvatar` — attach without replacing), and the
paired **Attach To ▸** / **Attach To HUD ▸** submenus, which the viewer
fills at runtime from the attachment-point list, marking points that are
already occupied. Our object pie in
`sl-viewer-ui-context-menus/src/object_menu.rs` keeps `wear` as an
UNIMPLEMENTED placeholder, and its ATTACH_PIE pins only the static Bento
"Ext. Skeleton" tree while the plain and HUD point lists stay empty.

The wire side already exists: `ObjectAttach` and the attachment flows
landed with [[api-g1]], and the rez+attach paths were exercised in the
missing-out batches. Scope: dispatch Wear/Add on the picked linkset
root; fill the two attach-point sub-pies at open time from `sl-avatar`'s
attachment-point table (marking filled points like the reference does);
and honour the reference's `Object.EnableWear` gates — the target must
not already be an attachment, and the agent needs copy/transfer
permission as applicable. Pie addresses stay put per the pinned tables;
the runtime-list mechanics land here rather than waiting for the
deferred re-lay in [[viewer-object-menu-reorder-when-implemented]]. The
per-point list UI can share structure with the inventory-side tables
from [[viewer-inventory-attach-to-point]].

Reference (Firestorm, read-only):
`indra/newview/skins/default/xui/en/menu_object.xml`,
`menu_pie_object.xml`; `indra/newview/llviewermenu.cpp`
(`Object.AttachToAvatar`, `Object.EnableWear`),
`indra/newview/llagentwearables.cpp`.

## Done (2026-12-19)

- The object pie's More ▸ **Wear** sends `ObjectAttach` of the picked
  linkset's root with point 0 and replace, and every point of **Attach ▸**
  and **Attach HUD ▸** sends its own point with `ATTACHMENT_ADD`, with the
  root's rotation; outside build mode the selection is dropped, as
  `LLSelectMgr::sendAttach` does.
- The sub-pies are the reference's static layout (`buildMenus` from
  `avatar_lad.xml`): Attach ▸ has Ext. Skeleton (with its More), Right Arm,
  Head, Left Arm, Left Leg, Torso and Right Leg, Attach HUD ▸ the eight HUD
  points; all 55 points once each. They are declared, not built at open
  time, since the table is fixed.
- Wear and the points show only where `Object.EnableWear`'s
  `object_is_wearable` holds: one root prim, owned, movable, not affecting
  the navmesh, not an attachment, not ridden by anyone, and one more
  attachment within the limit (the account's `attachment_limit` benefit,
  else the region's `MaxAgentAttachments`, else 38).
- The new stage `a_prim_is_worn_from_its_pie` (`tests/e2e/wear.rs`) wears
  a rezzed prim by Wear, Attach ▸ Head ▸ Skull and Attach HUD ▸ Center 2,
  and takes each off from the Worn tab; it passed on both backends on the
  fake grid, the local OpenSim and aditi.
- Found on aditi: Second Life announces the item for a prim worn from the
  world with a **nil folder**, which left it in a phantom folder no view
  showed (AIS answered its fetch 404). `Session` now files such an item
  in the root's system folder for its type and sends `MoveInventoryItem`,
  as `LLInventoryModel::updateItem` does (`FolderType::default_for`, moved
  from the viewer into `sl-proto`). The worn object also arrives before
  its item there, and the attachment's Current Outfit link, asked for
  while the item was missing, was never asked for again: it now is. Wear
  replaces, so on aditi it also took off what the run's avatar wore on
  its right hand, and that attachment's link went with it, as in the
  reference. Second Life's `InventoryAPIv3` then states the item with
  `inv_type` 0 (texture) beside `type` 6 (object), so its row offered a
  texture's menu, with no Detach; `ItemInfo` now resolves the inventory
  class by the asset type where the two disagree
  (`InventoryType::resolved_for`), as `LLInvFVBridge::createBridge` picks
  a bridge, and warns as the reference does.
- The fake grid's Wear picks the grid's own default point (right hand on
  Second Life, left hand on OpenSim, as measured) and its Second Life
  flavour announces the item without a folder.

Deviations from the text above:

- Occupied points are **not** marked: the reference's pies do not mark
  them either (only the non-pie context menu's lists, which this viewer
  does not have).
- No separate **Add**: in the reference it lives in `menu_object.xml`,
  the non-pie menu; every Attach ▸ point adds.
- Wear does not walk to the object first, as the reference's autopilot
  does: there is no client autopilot yet
  ([[viewer-autopilot-click-to-walk]]).
- RLVa's extra `EnableWear` conditions are left out.
