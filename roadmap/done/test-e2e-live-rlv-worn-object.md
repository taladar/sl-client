---
id: test-e2e-live-rlv-worn-object
title: Live end-to-end test of a worn object's RLV lock and its release
topic: test
status: done
origin: split out of test-e2e-sweep-live-grid (2026-12-20)
refs: [test-e2e-sweep-live-grid, test-e2e-live-rlv-rezzed-object,
  viewer-rlv-command-intake, viewer-rlv-locks, viewer-object-wear-attach,
  viewer-rlv-enforce-forced-actions]
---

Context: [context/automation.md](../context/automation.md).

[[test-e2e-live-rlv-rezzed-object]] ran a rezzed prim's `@` commands on both
live grids and left the worn half of the sweep's RLV bullet: a collar's
commands, from an attachment. [[viewer-object-wear-attach]] now wears a prim
from its pie, so a live script can speak RLV from the avatar. What only an
attachment exercises is the lock a bare `@detach=n` makes: it locks the
attachment the issuing object belongs to, which the viewer learns from the
world mirror's attachment point ([[viewer-rlv-locks]]), not from the command.

## Work

`tests/e2e/rlv.rs`,
`a_worn_objects_lock_is_held_at_its_point_and_released_with_it`
(`Need::LiveGrid`): with RLV on, the avatar teleports to the build spot,
rezzes a prim, writes a script into it and wears it on the skull from its
pie. Worn, the script listens to its owner on channel 7358 and owner-says
`@detach=n,fly=n`. The stage finds both in the Restrictions window under the
prim's key at `(skull)`, two restrictions from one object, and the Locks
window holding one attachment lock. The owner says `unlock` on the channel,
the script owner-says `@detach=y`, and the Locks window counts none while
`@fly` stays. Taking the prim off from the Worn tab lifts `@fly` too, and its
item is deleted.

## Found: a collar placed after it spoke stayed unplaced in the windows

The first OpenSim runs counted two restrictions from one object but showed
the prim's key with no `(skull)`. The script speaks in its `attach` event, and
its chat reached the viewer before the update that put the prim on the
avatar, so the intake found it still rezzed. The expiry pass then cached where
it is worn (`resolve_rlv_objects`), but without ticking `RlvSession`'s
revision, so the Restrictions and Locks windows kept the projection from
before: no point in the issuer column, and no attachment lock for the bare
`@detach=n`, which needs the issuer's attachment to make one. The pass now
places an issuer through `place_issuer`, which ticks the revision when the
place is news (unit test
`placing_a_collar_after_it_spoke_ticks_the_revision`).

`wear.rs`'s pie wear and Worn-tab take-off became `wear_by_its_pie` and
`take_off_from_the_worn_tab`, which both stages share.

The lock is released before the prim is taken off, and also when a check
failed: nothing in the viewer keeps a locked attachment on yet. The Worn
tab's Detach is not greyed by the lock and the re-attach watchdog is not
wired, both left to [[viewer-rlv-enforce-forced-actions]], so the stage does
not try a detach the reference would refuse.

## Runs

- OpenSim: both backends passed (process 39 s, in-process 32 s); each
  viewer logged `rlv: garbage collecting restrictions from vanished object`
  for the prim once it was taken off.
- aditi: both backends passed (in-process 151 s, process 289 s), with the
  same expiry line.
