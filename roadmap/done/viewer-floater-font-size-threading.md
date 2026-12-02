---
id: viewer-floater-font-size-threading
title: Part of several floaters is drawn at a fixed size whatever font size they are built at
topic: viewer
status: done
origin: viewer-gallery-floaters-are-mostly-stubs (2026-09-25)
points: 3
refs: [viewer-gallery-floaters-are-mostly-stubs]
---

Context: [context/viewer.md](../context/viewer.md).

## Observation

Every floater's content builder now takes a `font_size` (the live window
passes its constant, the specimen the sweep cell's size), but in some windows
it does not reach every node, so the sweep's 11 / 15 / 22 px axis only partly
tests them:

- **Tables** keep their `TableSpec::font_size`, which is `'static`, so the
  cells of every table-bearing window (experience picker, search, the RLV
  lists, asset blacklist, avatar render settings, my environments, the
  settings picker, top scripts / colliders, telehub, About Land / Region)
  stay at 13 px in every cell.
- **Environment rows**: the shared spawners in
  `sl-viewer-environment/src/rows.rs` (also used by
  `sl-viewer-preferences/src/phototools.rs`) use a fixed 13 px.
- **Avatar and group profiles**: only the tab labels and a few headings
  follow; about twenty small helpers in each file keep 14 px / 13 px.

## What to do

Thread the size through. For tables, a per-spawn font size (a `TableSpec`
field that is not `'static`, or a `spawn_table` argument) is the one change
that fixes every window at once.

## Done when

At the sweep's 22 px cell every text node in these windows is at 22 px (or a
deliberate step from it), and the sweep passes.

## Done

- **Tables**: `spawn_table` takes the font size. `TableState` keeps it and the
  row height scaled from it, so the header, every row spawned later (a queued
  fix-up after `spawn_table_row`), the virtual list's row pitch and the fixed
  column widths follow. Persisted widths are stored at the spec's font size,
  so one saved string means the same column at every size. All ~25 callers
  pass theirs.
- **Windows** grow with their content: `FloaterSpec::at_font_size` scales
  `default_size` and `min_size` by the font's ratio to `SPEC_FONT_SIZE`
  (13 px), never below the written size. The registry specimens use it. A
  window that is then larger than the screen is fitted the way the viewer
  fits one as it opens; the sweep applies that fit (`fit_floaters_onto`) only
  to grown windows, so a written default rect that does not fit is still
  reported.
- **Environment rows** (`rows.rs`): every spawner takes the font size, and the
  slider track widens with the label column (`column_width`). The settings and
  day-cycle editors' column strips wrap rather than overflow.
- **Profiles**: `ProfileUi` / `GroupProfileUi` carry the font size into every
  helper.
- **Preferences** went further than the observation listed: every tab
  builder, Quick Preferences, its environment presets, Phototools and Debug
  Settings take the font size; their rows wrap. Also the colour picker, the
  code editor's find / go-to rows, the local chat volume select, nearby media,
  the inventory menu buttons, About, and name links.
- **A new sweep**, `every_floater_text_follows_its_font_size`, builds every
  floater at 22 px and fails on any text node below 0.7 of it. It started at
  3513 offending nodes. Text whose size the graphic around it sets (compass
  letters, the world map's region names) is declared with a new
  `TextSizedByGraphic` marker instead.
- **Fixes the larger fonts exposed**:
  - the truncation `…` blinked in a cell narrower than its value plus the
    marker. A centred value's start-side overflow is not in layout's
    content size, and a marker past the cell edge counted room the clip never
    had. Fixed with `natural_width` and `room_given_back` in `ui_ellipsis.rs`.
  - the floater sweep now settles until still rather than a fixed frame count.
  - default sizes grew: phototools (+24 inline), RLV behaviours (+16 block),
    the sky/water editor (+40 block). The alerts table's Show column is
    84 → 96 px.
  - the element sweep's narrow window (720×600) is now the 1280×800 laptop
    screen the floaters are judged against
    (`every_element_fits_a_laptop_window`): an element lives inside a window,
    and the radar's scaled columns no longer fit 720 px at 15 px while its
    window fits.
