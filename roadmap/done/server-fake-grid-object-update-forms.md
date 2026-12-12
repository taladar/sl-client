---
id: server-fake-grid-object-update-forms
title: Fake grid — send compressed, terse and cached object updates as each grid does
topic: server
status: done
origin: gridspec survey (2026-10-03)
refs: [gridspec-survey]
blocked_by: [gridspec-object-update-stream]
---

Context: [context/server.md](../context/server.md).

## What

Today every object goes out as a full `ObjectUpdate` at arrival. Send the forms
each grid sends (compressed, terse, cache probes honouring the handshake flags).

## How

Implement the behaviour the discovery task measured and the book's
`gridspec` chapter records, per `ImitatedGrid` flavour (a row in
`sl-fake-grid/src/imitates.rs` for every divergence), and hold it to the
measurement with the discovery task's conformance cases run against
`FakeSl` and `FakeOpensim`. See `roadmap/context/gridspec.md`.

## What was measured (2026-10-09)

`book/src/gridspec/objects.md` § Updates. In short: compressed updates
four or five to a message for prims, full ones for avatars; a cache probe
of every object first unless the handshake reply's bit 1 is set; on
`FakeSl` the draw-distance cull by linkset root, the re-send on return, bit
0's whole region, and the kills of probed objects out of range; on
`FakeOpensim` none of those. `object-update-decode` and
`object-handshake-flags` already run offline and skip exactly these rows on
a fake grid (`check_live`, the `!grid.is_fake()` branch): holding the fake
flavours to them is this task's acceptance.

## Done (2026-12-12)

`sl_fake_grid::interest` streams a region's objects per viewer, by
`ImitatedGrid::object_stream_policy`. Prims, trees and grass go out as
`ObjectUpdateCompressed` (`FakeSl` four to a message, `FakeOpensim` five),
avatars in full, at arrival, down a child circuit and in the answer to a
`RequestMultipleObjects` (packed on both live grids, per the records). A viewer
that did not say its cache is empty is probed first with `ObjectUpdateCached`
(98 / 45 to a message), each entry carrying `sl_proto::object_checksum`, which
the packed updates carry too. A viewer that has not answered the handshake at
its arrival is owed the objects until it does, as OpenSim's `SendInitialData`
waits. `FakeSl` keeps each root agent's list to its draw distance, by linkset
root from the avatar: killed by its root when it leaves, sent again whole when
it comes back, a probed one out of range killed when asked for unless bit 0 was
set, and a withheld linkset left out of later updates and new rezzes.

sl-proto gained `SimSession::send_object_update_cached` and `CachedObject`, a
per-message cap and the stated owner on `send_object_update_compressed`, and
the tree form for a tree's species in `encode_compressed_object`.

Held: `object-update-decode` and `object-handshake-flags` now check every row
on both fake flavours (the `check_live` split is gone), plus a new row that
probed objects come packed when asked for. The viewer's e2e
`each_fake_flavour_keeps_to_its_range` holds both flavours on the catalogue.
Unit tests in `interest`, `object_update::tests` and sl-proto's loopback
`server_cache_probes_are_asked_for`. Book: `gridspec/objects.md` § Updates.

Only a settled linkset goes packed or probed: one unchanged for five minutes
(stamped by the region's ticks in `SceneFixtures::changed`; what a region
starts with counts as settled), not physical, temporary or worn, as OpenSim's
`IsViewerCachable`; anything else goes in full. `effects-sounds` holds it: a
prim whose loop started moments before an arrival came in full on both grids.
Both flavours use OpenSim's five minutes; Second Life's wait is not measured.

Not imitated: the camera reaching a little further on Second Life, culling
down a child circuit, the interest-list mode's effect (none seen), and
OpenSim's other exceptions to packing (a selected, animated or keyframed
linkset).
