---
id: viewer-audit-search-map-edge
title: sl-viewer-search depends on sl-viewer-map for one two-field struct
topic: viewer
status: done
origin: static code audit (2026-08-26)
points: 1
---

Context: [context/viewer.md](../context/viewer.md).

`sl-viewer-search/src/lib.rs:20` re-aliases `sl_viewer_map::world_map` solely to
reach `OpenWorldMap` (used at `search.rs:74`, `:2903`, `:2965`) — a two-field
`Message` defined at `sl-viewer-map/src/world_map.rs:188`.

That drags a 7k-line crate, plus its `tokio` / `arboard` / `sl-map-apis` tree,
into search's build graph for one struct.

`sl-viewer-world-api` is precisely where "a beacon on what the map is tracking"
belongs — its module doc says so, and it already hosts `MapTracking` at `:1414`.
Move `OpenWorldMap` there and the edge disappears.

## Done (2026-12-04)

`OpenWorldMap` moved to `sl-viewer-intents` (`requests.rs`), not to
`sl-viewer-world-api` as proposed above. Since this audit, `MapTracking` has
moved out of world-api into `sl-viewer-social`, and world-api's module doc now
names `sl-viewer-intents` as the home for what one surface asks another to do.
Opening the world map is one of those requests. Search, places and the map
already depended on intents, so no new edge was needed.

`sl-viewer-places` reached `sl-viewer-map` for the same struct alone (its
about-landmark **Show on Map** and the `app/worldmap` SLURL handler), so it
drops the dependency too. `cargo tree -e normal` closure, unique lines:

| crate | before | after |
| --- | --- | --- |
| `sl-viewer-search` | 1015 | 913 |
| `sl-viewer-places` | 985 | 887 |

Gone from both: `sl-viewer-map`, `sl-map-apis`, `sl-viewer-world-scene`, the
`native-tls` / `h2` / `hyper-tls` HTTP stack and the `image` codec tree
(`rav1e`, `exr`, `tiff`, `gif`, …).
