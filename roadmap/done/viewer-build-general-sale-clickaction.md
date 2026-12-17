---
id: viewer-build-general-sale-clickaction
title: General tab — for-sale, click action, show in search, locked
topic: viewer
status: done
origin: Firestorm full-parity audit (2026-08-19)
refs: [viewer-prim-parameter-editing, viewer-object-menu-custom-verbs,
       viewer-edit-permission-gating, viewer-object-mark-copy-key,
       gridspec-object-edit]
---

Context: [context/viewer.md](../context/viewer.md).

The build floater General tab's commerce/behaviour block, all absent
from `sl-viewer-edit/src/edit_params.rs`: the **For Sale**
checkbox with the sale-type combo (Copy / Contents / Original) and the
L$ price field; the **click-action** combo (Touch / Sit / Buy / Pay /
Open / Zoom / Ignore / None); the **Show in search** checkbox; and the
Object-tab **Locked** checkbox (the owner move-mask flag — no "locked"
handling exists in edit_params / edit_tool / gizmos today).

The wire paths already exist unused in sl-proto:
`Command::SetObjectForSale` (`sl-proto/src/command.rs:1462`),
`Command::SetObjectClickAction` (`command.rs:1547`),
`Command::SetObjectIncludeInSearch` (`command.rs:1637`), and the
permission-mask update covers Locked. So this task is UI plus wiring.
Greying under insufficient permissions belongs to
[[viewer-edit-permission-gating]]; the pie-menu side of custom click
verbs is [[viewer-object-menu-custom-verbs]].

Body extras: the FS **Copy Keys** button (`btnCopyKeys` — copy the
selection's object UUIDs; the pie-menu/marking side is
[[viewer-object-mark-copy-key]]) and the **export permission** checkbox
(`checkbox allow export`, OpenSim/FS grids only, low priority — no
export perm exists anywhere in edit_params).

Reference (Firestorm, read-only):
`indra/newview/skins/default/xui/en/floater_tools.xml` (L1185-1310,
1550), `indra/newview/llpanelpermissions.cpp`.

Measured ([[gridspec-object-edit]], `book/src/gridspec/building.md`
§ Editing): Second Life answers a click action and the search flag with a
full `ObjectUpdate`; **OpenSim stores each and tells nobody**, so the
controls must show what was set without waiting for an echo. "Locked" is
the owner mask's move bit, which an owner may clear on Second Life and
which OpenSim leaves alone whatever is sent — on OpenSim the checkbox has
nothing to write. (Wrong for the lock, see Done: that row measured clearing
transfer, and OpenSim keeps the owner's move bit.)

## Done

`sl-viewer-edit/src/edit_commerce.rs` holds the block, its rules as pure
functions (`commerce_view`, `sale_edits`, `click_action_edit`) under unit
tests, following the reference (`LLPanelPermissions`):

- **For Sale** with the sale type (Copy / Contents / Original), the price
  and **Apply**: a tick opens the type and Apply and sends nothing, Apply
  sends the sale (Firestorm's default `FSCommitForSaleOnChange` off), an
  untick and a price committed while on sale go at once. The sale is open to
  an owner, or a group member with the group's set-sale power
  (`group_powers::OBJECT_SET_SALE`), never on an attachment, and a type and
  price only for an object the owner may transfer; one already on sale may
  still be taken off.
- On a modifiable object a sale turns a Touch click action into Buy and
  taking it off sale turns Buy back into Touch (FIRE-5273).
- **Click to**: the eight actions; Buy on an object not for sale is
  refused with `CantSetBuyObject` and Pay on one with no money script warns
  with `ClickActionNotPayable`.
- **Show in search** (`SetObjectIncludeInSearch`) and the Object tab's
  **Locked** (the owner mask's move bit).
- OpenSim answers neither a click action nor the search flag, so both are
  echoed locally (`ObjectGraph::apply_local_click_action_edit`, the
  existing flag echo); a sale and the lock echo into the record and ask for
  it again.

Like the rest of the Build window, an edit goes to the primary selection.

The stage `the_general_tab_sells_lists_and_locks_a_prim`
(`tests/e2e/build_general.rs`) works every control and reads the grid's
record on both fake flavours, and the window read back from a fresh
selection on a live grid. It passed on both backends on both fake flavours,
the local OpenSim and aditi. The live OpenSim run found the fake grid wrong:
OpenSim rebuilds the owner mask after an edit but keeps its move bit
(`SceneObjectGroup.AdjustChildPrimPermissions`), so an owner may lock and
unlock there too, and the local OpenSim stored `0x0001e000` for a locked
prim. The fake grid's OpenSim rules now take the lock, and
`book/src/gridspec/building.md` § Masks has the row.

Not done, moved to the ideas that own them: the **Copy Keys** button to
[[viewer-object-mark-copy-key]] and the **export permission** checkbox to
[[viewer-object-export-import]].
