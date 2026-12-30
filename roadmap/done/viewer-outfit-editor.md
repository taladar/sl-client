---
id: viewer-outfit-editor
title: Outfit editor — edit the current outfit, save to My Outfits
topic: viewer
status: done
origin: user request (2026-07-22); follow-up to
  viewer-inventory-cof-maintenance
refs: [viewer-inventory-cof-maintenance, viewer-inventory-replace-outfit]
---

Context: [context/viewer.md](../context/viewer.md).

The reference's **outfit editing** surface (Appearance floater / "Edit
Outfit"): the current outfit listed by category (attachments, clothing
per layer, body parts) from the COF links the viewer now maintains,
with add (from inventory) / take-off per row, **Save** / **Save As**
into a new outfit folder under My Outfits (links + copies the way the
reference composes outfit folders), wearing a saved outfit from the
list (via the Replace / Add paths that already exist), and the "now
wearing" summary. Layer re-ordering inside a type is its own task
([[viewer-outfit-layer-reorder]]).

Reference (Firestorm, read-only): `llpaneloutfitedit.cpp`,
`llpaneloutfitsinventory.cpp`, `llappearancemgr.cpp`
(`makeNewOutfitLinks`).

## Parity-audit addendum (2026-08-19)

Scope additions from the parity audit: **"Copy outfit list to
clipboard"** (menu_wearing_gear.xml — a textual dump of everything
currently worn; nothing similar exists in our tree) and the outfit
gallery/list sort options from menu_outfit_gallery_sort.xml /
menu_outfit_list_sort.xml ("Sort images to top", "Show entire outfit in
search"; the "Sort favorites to top" entries belong to
viewer-inventory-favorites).

## Done (2026-12-30)

- **Appearance window** (`sl-viewer-inventory`'s `outfit_floater`, with its
  lists in `outfit_rows`), opened by the toolbar's Appearance button,
  Avatar ▸ Now Wearing and Outfits, and Edit Outfit on the own avatar's and
  attachments' pies. Its top line names the saved outfit worn and says when
  it has unsaved changes.
- **Outfits**: every outfit under My Outfits, opened in place by a click;
  Wear (replace, add), Take Off, Rename, Save to this Outfit and Delete;
  sorted by name or newest first (`FSOutfitListSortOrder`), and filtered with
  the whole outfit shown or only what matches (`OutfitListFilterFullList`).
- **Wearing**: attachments, clothing by layer with the empty slots, and body
  parts; Take Off, Edit, Show Original, and Copy outfit list to clipboard.
- **Add More**: everything in the inventory that can be worn, by type.
- **Save**, **Save As** and **Undo Changes**. A save writes only the links
  that differ and numbers the clothing layers afresh.
- **Wearing an outfit** now goes one way for the window, the inventory's
  folder menu and the by-name wear (`outfits`, `wear_outfit_by_name`). It
  fetches what the outfit's links name first, and fixes four bugs: a wear
  sent the ids of the links rather than of the items; the outfit worn was
  never named in the Current Outfit Folder; several new layers of one type
  got the same order token; and adding an outfit dropped the worn clothing of
  the same types.

Deliberate differences:

- One window with three tabs for the reference's outfits and Edit Outfit
  panels; the gear menus are the rows' context menu and an Options button.
- An outfit counts as changed by its items and their layer order, not by the
  names or descriptions of its links.
- The Attachments heading shows how many are worn, not how many slots are
  free.
- One rename, overwrite or delete is asked about at a time: a second is not
  raised while the first is open.

Moved to [[viewer-inventory-thumbnails]]: the outfit gallery, its "Sort
images to top" and an outfit's "Image…", which need thumbnails the inventory
model does not carry yet.

Not checked live.
