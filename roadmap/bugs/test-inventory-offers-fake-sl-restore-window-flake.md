---
id: test-inventory-offers-fake-sl-restore-window-flake
title: inventory-offers on fake-sl once missed the restore's event-queue removal in a full hook run
topic: test
status: bugs
origin: commit hook run while doing protocol-llsd-cross-codec-unwritable-values (2026-12-02)
refs: [test-speed-conformance-fake-pace]
---

Context: [context/test.md](../context/test.md).

## Observation

One full ggh hook test run (7859 tests, about 620 s in) failed
`sl-conformance::offline test::inventory_offers::fake_sl` after 164.8 s:

```text
fake-sl: the fake grid no longer imitates book/src/gridspec/inventory.md
§ Giving (inventory-offers, 2026-10-22): nocopy_object_restore_told_a was
Text("nothing"), measured Text("items removed: [A's object item, taken back]")
```

So on fake-sl, A was told **nothing** in the window after the Restore to Last
Position of a no-copy object. The fake grid announces that removal with an
event-queue `RemoveInventoryObjects` (`sl-fake-grid/src/world.rs`,
`rez_from_inventory`, the `request.at.is_none()` branch).

The commit that failed changed only `sl-llsd` (the LLSD writers' non-finite
reals and XML control characters, and the LLSD-XML nesting limit) and the
fuzz crate. None of that touches this path: the removal body holds two UUIDs
and an id list.

## Not reproduced

The same test, on the hook's own build (`target/nextest_check`), passed alone
(164 s), under `systemd-run --scope -p CPUQuota=50%` (166 s) and under
`CPUQuota=10%` (179 s).

## Leading hypothesis

The step listens for `FAKE_WINDOW` (2 s, against the live `WINDOW` of 6 s)
after the restored object appears (`inventory_offers.rs`, the restore leg near
`nocopy_object_restore_told_a`). The fake grid wakes a held `EventQueueGet`
poll as soon as an event is queued (`driver.rs`, `wake_event_queue`), so only
scheduling delay on a machine running the whole suite could push the
event-queue message past 2 s. A CPU quota on one test does not recreate that
load, which may be why it did not reproduce.

To settle: rerun the full hook suite a few times, or run many copies of this
test in parallel with other tests, and log when the removal arrives relative
to the window. If the hypothesis holds, the fix belongs with
[[test-speed-conformance-fake-pace]] (which still lists `inventory_offers`).
An event-queue leg needs a window that ends when the expected event arrives,
or one with load headroom. A fixed 2 s does not have it.
