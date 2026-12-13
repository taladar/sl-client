---
id: server-fake-grid-asset-save
title: The fake grid saves as asset-save measured the live grids save
topic: test
status: ideas
origin: test-asset-save-mutation-survey (2026-12-13)
refs:
  [
    test-asset-save-mutation-survey,
    test-fake-grid-asset-round-trip,
    test-fake-grid-concurrent-edits,
  ]
---

Context: [context/testing.md](../context/testing.md).

## What

`asset-save` runs on the live grids only: what the fake grid should do was
its output. It is written up in `book/src/gridspec/assets.md` § Saving, and
the fake grid should imitate each row there, flavour by flavour:

- **Who is told of a save into a prim.** Second Life tells every session
  holding the prim selected: the prim's record at the new serial and a full
  update, plus an unasked contents listing for a script. OpenSim tells nobody
  of a notecard save, and for a script it sends the writer its record and a
  full update, the other avatar a full update only.
- **The serial step.** It is 1 for a notecard save on both grids. A script
  save moves it by 3 on Second Life and by 1 on OpenSim.
- **A friend's save.** OpenSim refuses a friend's notecard save into the
  owner's prim (*Failed to update inventory item asset*) and takes the
  friend's script save. Second Life takes both. Two saves at once both land
  on Second Life, and the last one wins.
- **The wearable roads.** OpenSim pushes `UpdateCreateInventoryItem` after
  `AssetUploadComplete`. Second Life pushes nothing for either road. It
  answers AIS3's `PATCH` with `hash_id` with the item and binds the asset.
- **A texture upload on Second Life** comes back re-encoded. The fake grid
  should store something other than the bytes written, so that a viewer which
  keeps its own copy after an upload is caught.

Done when `asset-save` runs on `FakeSl` and `FakeOpensim` too (with its
`grids()` widened and offline entries added) and holds to the same table.
