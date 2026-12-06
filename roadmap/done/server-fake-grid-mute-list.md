---
id: server-fake-grid-mute-list
title: Fake grid — mute list storage, the Xfer file and each grid's empty-list reply
topic: server
status: done
origin: gridspec survey (2026-10-03)
refs: [gridspec-survey]
blocked_by: [gridspec-mute-list]
---

Context: [context/server.md](../context/server.md).

## What

Mute requests are dropped. Decode them server-side, store, serve the CRC-cached
file and `emptymutelist` — as measured by `mute-list` (2026-10-16,
`book/src/gridspec/friends.md` § Mute list):

- an empty list (any CRC) and a list emptied by removals answer
  `emptymutelist`; a list answers `MuteListUpdate` + the file over Xfer; a
  request naming the IEEE CRC-32 of the file answers `UseCachedMuteList`;
- the file is `<type> <id> <name>|<flags>` lines in the order added; Second
  Life writes a by-name entry's flags field **empty** (`…|`), OpenSim `|0`;
- Second Life keys an entry by id (a re-mute under another name renames it, a
  removal under any name removes it); OpenSim by id **and** name (a second
  name files a second entry, a removal needs the exact name);
- a self-mute is not kept on either grid; edits are never answered;
- **nothing is enforced** on either grid — every message a muted resident sends
  is delivered and the sender is told nothing.

Add `mute-list` to the offline list for `FakeSl` and `FakeOpensim` once the
store is in.

## How

Implement the behaviour the discovery task measured and the book's
`gridspec` chapter records, per `ImitatedGrid` flavour (a row in
`sl-fake-grid/src/imitates.rs` for every divergence), and hold it to the
measurement with the discovery task's conformance cases run against
`FakeSl` and `FakeOpensim`. See `roadmap/context/gridspec.md`.

## From server-fake-grid-im-relay (2026-10-23)

`instant-messages` runs on both fake flavours with
`mute_list_after_the_mute` exempt (its `FAKE_EXEMPT`, naming this task):
take it out of that list once the store answers `MuteListRequest`.

## From server-fake-grid-agent-avatars-shared (2026-11-07)

`e2e_two_avatars`' `a_live_block_is_kept_by_the_grid_and_the_radar_unblocks_it`
runs on the fake grid but for this: take its `Need::LiveGrid` off once the
list is kept across a relog.

## Done (2026-12-06)

- **sl-proto**: `SimSession` decodes `MuteListRequest`,
  `UpdateMuteListEntry` and `RemoveMuteListEntry` into
  `ServerEvent::RequestMuteList` (the cached copy's CRC),
  `UpdateMuteListEntry(MuteEntry)` and `RemoveMuteListEntry`, and answers a
  read with `send_empty_mute_list` (`emptymutelist`, one empty parameter as
  OpenSim packs it), `send_use_cached_mute_list` or `send_mute_list_update`,
  which registers the file for `Xfer`. The file is written by the new
  `mute_list_file` (a by-name entry's flags field written or left empty,
  `ByNameFlagsField`) and compared by `mute_list_crc`; the conformance case
  uses both instead of its own copies. The mute family left the symmetry
  test's raw-forward ledger; `tests/sim_session.rs` round-trips all six.
- **sl-fake-grid**: the new `mutes` module keeps every avatar's list on the
  grid core (so it outlives a login) and answers per flavour through
  `MutesPolicy` (`ImitatedGrid::mutes_policy`): Second Life keys an entry by
  its id and leaves a by-name entry's flags empty; OpenSim keys it by id and
  name (case-insensitive) and lists the entries in the order of its MySQL
  store's key, which the census cannot tell from the order added. A self-mute
  is not kept, no edit is answered, nothing is enforced.
- `mute-list` runs on both fake flavours and is in the offline list;
  `instant-messages` lost its `FAKE_EXEMPT` (and the mechanism with it);
  `e2e_two_avatars`'
  `a_live_block_is_kept_by_the_grid_and_the_radar_unblocks_it` runs on the fake
  grid.

Not modelled: OpenSim's refusal of an agent mute of an administrator (the
estate owner or a god account), read from its `MuteListModule` and not
measured. The fake conformance grid's primary is its estate owner, unlike any
live test avatar, so the `instant-messages` census's mute of it would be
refused on the fake alone. Noted in the book's mute-list section.
