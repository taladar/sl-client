---
id: test-inventory-offers-fake-sl-restore-window-flake
title: inventory-offers on fake-sl once missed the restore's event-queue removal in a full hook run
topic: test
status: done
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

## Cause

Not the 2 s window. The restore leg waited for the restored object with
`wait_for_own_new_object`, a `Session::wait_for` that **drops** every event
its predicate rejects, and only then started the `watch` that records what A
was told. The fake grid sends the object's update over UDP and then wakes the
held event-queue poll, so the update leaves first. But the tokio client's
main loop is an unbiased `tokio::select!` over the socket and the finished
polls. When the client task is starved, as under the full hook suite, both
are ready by the time it runs, and the removal is read first half the time.
The wait then swallowed it, and the listen after the object heard nothing.
A CPU quota on a single test does not leave both ready at once, which is why
it never reproduced.

Reproduced deterministically by making the fake grid's `finish_flush` wake
the event queue and hold its datagrams back 500 ms. The test then failed with
exactly the message above, and only that one divergence.

## Fix

`support::wait_for_own_new_object_seeing` is the same wait, but it passes
every other event to a callback instead of dropping it.
`wait_for_own_new_object` now calls it with a callback that does nothing. The
restore leg folds what arrives during the wait into the same `Got` as the
listen after it, so what A is told counts from the request. The test passes
under the same perturbation, and on Second Life, where the two transports are
not ordered either, the leg is now right too. No other case listens after
`wait_for_own_new_object`.
