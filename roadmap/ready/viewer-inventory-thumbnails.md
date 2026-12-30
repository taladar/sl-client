---
id: viewer-inventory-thumbnails
title: Inventory thumbnails — view & edit
topic: viewer
status: ready
origin: Vintage-parity coverage audit (2026-07-22)
blocked_by: [viewer-ui-texture-picker]
refs: [viewer-inventory-gallery]
---

Context: [context/viewer.md](../context/viewer.md).

Item and folder **thumbnails**: the gallery view
([[viewer-inventory-gallery]]) already renders thumbnail images where
inventory carries them; this task adds the *editing* side — set / change /
remove a thumbnail on an item or folder (AIS3 `thumbnail` field update),
picking the image from inventory via the texture picker
([[viewer-ui-texture-picker]]) or from a snapshot, plus the bulk helper the
reference ships (apply one image to a selection, copy/paste thumbnails
between items).

Reference (Firestorm, read-only): `llfloaterchangeitemthumbnail`,
`floater_inventory_thumbnails_helper.xml` (bulk helper), AIS3 update
semantics in `llaisapi`.

Builds on: AIS3 inventory mutation (`protocol-30` / `protocol-61`) and the
inventory gallery.

Deps: [[viewer-ui-texture-picker]] (image selection).

## Capability (triage 2026-10-04)

Uploading a thumbnail uses `InventoryThumbnailUpload` (Second Life only): the
two-step upload with `{item_id}`, `{category_id}` or `{item_id, task_id}`, then
the JPEG2000 image (64–256 px) → `{state:"complete", new_asset}`. A texture
already small enough skips the upload and sets `thumbnail:{asset_id}` over
AIS3.

Shapes and Firestorm references: `book/src/comms/caps-reference.md`; which grid
grants it: `book/src/gridspec/capabilities.md`.

## Protocol half done (2026-10-13)

[[gridspec-asset-upload]] adopted the capability:
`Command::UploadInventoryThumbnail { target, data }` →
`Event::InventoryThumbnailUploaded` / `Event::InventoryThumbnailUploadFailed`
in both runtimes, served by the Second-Life-flavoured fake grid. Measured on
aditi (`book/src/gridspec/assets.md` § Uploads): any first request is handed
an uploader; an image up to 256 pixels wide is taken whatever its shape, a
wider one refused; the grid sets the thumbnail on the item itself. **Still
open here**: the inventory model carries no thumbnail (neither the client's
nor the fake grid's), so nothing reads one back yet.

## From the outfit editor (2026-12-30)

[[viewer-outfit-editor]] built the Appearance window with the outfits as a
list only. What needs thumbnails moved here: the **outfit gallery**
(`lloutfitgallery.cpp`), its "Sort images to top"
(`menu_outfit_gallery_sort.xml`), and an outfit's "Image…" entry. A save
already leaves an outfit's own texture item, the older form of its picture,
alone.
