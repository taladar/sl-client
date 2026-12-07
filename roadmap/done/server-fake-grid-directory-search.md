---
id: server-fake-grid-directory-search
title: Fake grid — answer directory searches from an index of accounts, parcels and fixtures
topic: server
status: done
origin: gridspec survey (2026-10-03)
refs: [gridspec-survey]
blocked_by: [gridspec-search-directory]
---

Context: [context/server.md](../context/server.md).

## What

The protocol exists but the fake grid answers no `Dir*` query. Build the index;
OpenSim's people / groups-only answers and SL's sentinel as flavour rows.

## How

Implement the behaviour the discovery task measured and the book's
`gridspec` chapter records, per `ImitatedGrid` flavour (a row in
`sl-fake-grid/src/imitates.rs` for every divergence), and hold it to the
measurement with the discovery task's conformance cases run against
`FakeSl` and `FakeOpensim`. See `roadmap/context/gridspec.md`.

## Measured since (2026-10-05)

Second Life's land-search answer is the event-queue `DirLandReply`, not the UDP
message ([[gridspec-parcel-info-dwell]], `book/src/gridspec/land.md`), so the
Second Life flavour has to send it that way. `parcel-info-dwell` reads the
listings of a land search's rows wherever the search is answered, and will
start exercising the fake grid's index as soon as there is one.

## Measured (2026-10-16, [[gridspec-search-directory]])

`book/src/gridspec/search.md` has each grid's answer to every search, and the
`search-directory` census holds them (live grids only until this task: add it
to the offline list for both flavours when the index answers). In short:

- **Second Life**: everything over UDP but land search and land holdings,
  which go over the event queue (`DirLandReply`, `PlacesReply` with a
  `ProductSKU` per row). Pages of 101 rows in several messages; page two
  shares one row with page one (the marker). An empty or two-letter people
  text is not answered; a short places text is one nil row with status
  `SHORTSTRING`. Every people row says offline. Events and classifieds: one
  nil row / an empty reply with status `FOUNDNONE` on aditi. The UDP avatar
  picker answers one nil row, always; land holdings of an avatar with none,
  one nil row. `C_NONE` and `C_ANY` are different places searches.
- **OpenSim**: people and groups over UDP from the account and group
  services (a cut at 101, `online` always false, an empty text answered
  twice); places, land, events, classifieds and land holdings not answered at
  all.

`ProductInfoRequest` is already served per flavour.

## Done (2026-12-07)

`sl-fake-grid/src/directory.rs` answers every search per flavour
(`DirectoryPolicy`, `ImitatedGrid::directory_policy`) from an index gathered
when a search arrives: accounts, the groups shown in search, the regions'
parcels, the profiles' classifieds and `DirectoryListings`, the rest of the
grid (`FakeGridBuilder::directory`), which only the Second Life flavour knows
of: listed in search, its regions on the world map, its parcels' listings
answered by `ParcelInfoRequest`. OpenSim's people, the UDP picker and the
picker capability follow its SQLite account store's rule, read from
`SQLiteUserAccountData.GetUsers`. The conformance harness lists
`fixtures::directory::population()`, and `search-directory` runs offline on
both flavours; `parcel-info-dwell` now samples listed parcels on fake SL.

Two live runs per grid added legs and found drift:

- New legs: a text no name holds (people and groups one nil row on Second
  Life, places one nil row with `FOUNDNONE`; OpenSim empty replies or
  nothing) and two-letter groups (one nil row on Second Life, unlike people).
  The census's old no-match text `zyxwvutsrq` is a prefix of real aditi
  residents' names; it is `qqqqxjjjzzv` now.
- Aditi listed one classified on 2026-12-07 (none on 2026-10-16), and the
  `DFQ_INC_*` query found it too: Second Life reads a query with none of the
  classifieds' rating bits as every rating. The row count is held as any,
  their sameness held.
- The local OpenSim has a fourth `Tester` account, so the picker
  capability's count is recorded as a word (`1 agent`, `several agents`).

Fixed on the way: `AvatarPickerSearch`'s `names` is a form value (`+` is a
space), and a picker record with an empty next-update date leaves the key out.
The `Dir*Reply` senders split their rows across messages as Second Life does,
and `enqueue_dir_land_reply` / `enqueue_places_reply` send the event-queue
forms.

Not measured, and chosen: a page's order, what an event search matches, a
rating's effect on a group search.
