---
id: protocol-audit-asset-store-duplication
title: Three hand-rolled copies of the same asset store
topic: protocol
status: done
origin: static code audit (2026-08-26)
points: 8
---

Context: [context/protocol.md](../context/protocol.md).

`sl-asset`, `sl-texture` and `sl-mesh` each ship `store.rs` + `disk.rs` +
`entry.rs` + `fetcher.rs` + `progress.rs` (334/299/102/73/32,
987/636/289/154/252 and 920/464/245/37/252 lines respectively), implementing the
same weak-reference `DashMap<_, Weak<Entry>>` cache, single-flight fetch,
Firestorm-shaped on-disk cache with LRU purge, and progress enum.

The variation between them is real — LOD in two of the three, a progressive
codestream in one — but the purge / index / single-flight halves are
near-identical. `sl-asset-sched` already exists as the shared scheduling piece;
the store/disk/LRU skeleton is the obvious next extraction.

Note `sl-asset` has **3 tests for ~840 lines** of store plus disk cache plus LRU
purge. Nothing covers the disk-cache header/entry byte-layout round trip, LRU
eviction ordering, or single-flight de-duplication under concurrency — all three
are pure in-memory tests (`pollster` is already a dev-dependency), and all three
become one test suite once the skeleton is shared.

`sl-asset-sched/src/gate.rs` has the same shape of gap: its three headline
guarantees are untested. `set_priority` (`:95`) and `remove` (`:106`) have zero
coverage anywhere; `gate_admits_up_to_capacity_then_serialises` (`:186`) drops
the first permit before acquiring the second, so it never exercises contention,
never reaches the `listener.await` path (`:90`) and never checks that the
highest-priority waiter wins; and `WaiterCleanup` (`:162-177`) — the "a
cancelled waiter never starves another" promise from the module doc — has no
test that drops an unresolved `acquire` future.

Audit 2026-10-15: still accurate — no shared store/disk skeleton exists.
The figures have drifted: `sl-texture`'s progress type now lives in
`schedule.rs` (it has no `progress.rs`), the stores have grown (`sl-asset`
store 458, `sl-texture` 1,095, `sl-mesh` 978 lines), `sl-asset` has two
tests in `store.rs` and two in `disk.rs`, and `gate.rs` still has only its
two tests, with `set_priority` at `:94` and `remove` at `:105`.

## Done (2026-12-02)

The skeleton moved into `sl-asset-sched`, beside the gate it already held:

- **`purge`** — one `CacheLimits` for all three caches, and `LruIndex<K, V>`,
  the least-recently-written accounting every cache purges by (oldest first,
  under the entry ceiling and down to 80% of the byte budget; same-second
  writes go in key order). The texture cache's slot number rides in `V`.
  `CacheLimits::default()` is the asset/mesh 256 Ki entries; a texture cache
  starts from `CacheLimits::TEXTURE` (the viewer's ~1M), and the replay
  bundle's two hand-written unbounded limits became `CacheLimits::UNBOUNDED`.
- **`file_cache`** — `FileCache<K>`, the sharded `<c>/<id>.<ext>` cache with
  its index rebuilt from file times; `AssetDiskCache` is now that and nothing
  else, `MeshDiskCache` that plus its preamble. The texture cache uses the
  parts — `shard_path`, `AtomicWriter` — around its own slot table and head
  file. `now_unix` and the little-endian helpers are shared too.
- **`live`** — `WeakRegistry<K, E>`, the `DashMap<_, Weak<_>>` with its
  race-free resolve, sweep and collected counter, used by all three stores.

What stays per store, deliberately: the progress enums (their stages differ,
and each already maps onto the shared `StoreStats`), and the single-flight
lock, which lives in each entry and re-checks a store-specific condition
(bytes present, a discard level covered, a LOD loaded).

One fix fell out: the asset and mesh caches named their temp files by process
id alone, so two writes of one file in flight at once shared a temp path. The
shared `AtomicWriter` adds a sequence number, as the texture cache already did,
and removes its temp file when a write fails.

Tests: `LruIndex` eviction order, entry ceiling, re-write and removal
accounting, unbounded purge target; `FileCache` round trip, reopen scan
ignoring foreign files, purge; atomic write leaves no temp file; little-endian
bounds; `WeakRegistry` dedup, dead-reference replacement, sweep, and eight
threads resolving one key creating it once; `AssetStore` three overlapping
`get`s sharing one fetch and one entry. The gate got its four missing
guarantees, stepped by hand with a no-op waker: a contended slot goes to the
highest-priority waiter regardless of arrival order, `set_priority` reorders
(and ignores an id not queued), `remove` dequeues, and dropping an unresolved
`acquire` dequeues it so the next waiter is admitted; the capacity test now
actually contends.
