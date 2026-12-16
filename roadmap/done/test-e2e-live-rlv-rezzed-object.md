---
id: test-e2e-live-rlv-rezzed-object
title: Live end-to-end test of a rezzed object's RLV handshake and expiry
topic: test
status: done
origin: split out of test-e2e-sweep-live-grid (2026-12-16)
refs: [test-e2e-sweep-live-grid, viewer-rlv-command-intake,
  viewer-object-wear-attach]
---

Context: [context/automation.md](../context/automation.md).

[[viewer-rlv-command-intake]] runs an object's owner-say `@` lines, chats the
replies back and lifts what a vanished object held (the expiry pass), but only
the fake grid's UDP had driven it: no script on a real grid had spoken `@` to
this viewer. Its two live checks were a `@version` handshake being answered
and a derezzed prim's restriction being released.

## Work

`tests/e2e/rlv.rs`,
`a_rezzed_objects_handshake_is_answered_and_its_restriction_expires_with_it`
(`Need::LiveGrid`): with RLV turned on, the avatar teleports to the build
spot the seated crossing uses, rezzes a prim and writes a script into it that
listens to its owner on channel 7357, owner-says `@version=7357` and
`@fly=n`, and owner-says back what it hears. The stage waits for the script to
say back `RestrainedLife viewer v3.4.3 (RLVa 2.4.2)`, then finds the
Restrictions window's row under the prim's key holding `fly` and counting one
restriction from one object. It deletes the prim from its pie, which no object
announces, and the window then counts nothing. The prim is deleted also when a
check failed.

The worn half of the sweep's RLV bullet, a collar's commands from an
attachment, is left there: the object pie's Wear is still unimplemented
([[viewer-object-wear-attach]]).

## Runs

- OpenSim: both backends passed (in-process 36 s, process 35 s); each viewer
  logged `rlv: garbage collecting restrictions from vanished object` for the
  prim. The first run failed on the count's wording only (`1 restriction`, the
  stage expected the plural), after the handshake had come round.
- aditi: both backends passed (in-process 107 s, process 97 s), with the same
  expiry line in each viewer's log.
