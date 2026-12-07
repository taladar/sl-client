# Search and the directory

The reference viewer's *Search* floater sends one query per tab:
`DirFindQuery` for people, groups and events (`DFQ_PEOPLE`, `DFQ_GROUPS`,
`DFQ_DATE_EVENTS`), `DirPlacesQuery`, `DirLandQuery` and
`DirClassifiedQuery`, each answered by its own `Dir*Reply`. The avatar
picker sends `AvatarPickerRequest` or, where granted, a GET of
`AvatarPickerSearch`; the land holdings floater sends `PlacesQuery`.
Second Life names a land row's type through `ProductInfoRequest`.

Measured on 2026-10-16 by the conformance case `search-directory` (`2av`:
avatar **A** searches, avatar **B** is the other avatar it looks for). Two
runs on aditi (Mauve) and two on the local OpenSim (`BasicSearchModule`, no
search service configured) with the final metrics, after two earlier runs
each that shaped them, and a verification run per grid with the table in
place (**held**). Every reply's road was read off the circuit probe: a
reply that came as datagrams came over UDP, one that did not over the event
queue. On 2026-12-07 one run per grid added the no-match legs (a text no
name holds, `qqqqxjjjzzv`: a run of the alphabet backwards is not one, as
aditi has residents named `zyxwvutsrqp` and longer) and a two-letter group
search, and a run per grid held them. The case runs on both fake flavours
too ([The fake grid](#the-fake-grid)).

A public search's results change from day to day, so no row is named: a
reply is described by how many rows came against the reference's page of
100, where its nil rows stand, and how two answers' rows relate. "A page and
one more row" is 101 rows — a full page and the marker that there is more.

## The roads and the page

| behaviour | Second Life | OpenSim |
| --- | --- | --- |
| people, groups, events, places, classifieds, picker (**held**) | over **UDP** | over UDP, where answered |
| land for sale (**held**) | over the **event queue** (`DirLandReply`; `UDPDeprecated` in the template) | **nothing** |
| land holdings (**held**) | over the **event queue** (`PlacesReply`, also `UDPDeprecated`) | **nothing**: no module answers `PlacesQuery` |
| a full page (**held**) | **101 rows**, in several messages (how many turns on the rows' names) | at most 101 (`BasicSearchModule` cuts there) |
| the second page (`QueryStart` 100) of people and groups (**held**) | another 101; **one row in common** with the first — the first page's marker row is the second page's first | — (no common word has more than a page here) |
| the second page of places (**held** as any) | another 101; whether it shares a row with the first turns on the parcels' traffic between the two queries (dwell sort) | — |
| the second page of land (**held**) | **one nil row**: aditi has fewer than a page of land for sale | nothing |
| the login response's `search` URL (**held**) | none | none |

## People

| behaviour | Second Life | OpenSim |
| --- | --- | --- |
| A's own name (a Resident's first name) (**held**) | one row: A, **offline** | the accounts matching A's legacy name, A among them, offline |
| B's name with `DFQ_ONLINE`, B logged in (**held**) | one row: B — and **offline**: Second Life never says online | B, offline (`BasicSearchModule` sets `online` false on every row and ignores the flag) |
| every row's `Group` and `Reputation` (**held**) | empty and 0 | empty and 0 |
| an empty text (**held**) | **nothing** | **two** empty replies: one for the empty text, then the account search's (which finds nobody for it) |
| two letters (**held**) | **nothing** | an empty reply |
| a common word, `linden` (**held**) | a page and one more row | an empty reply (no such account) |
| a text no name holds (**held**) | **one nil row** | an empty reply |

The reference refuses a people text of two characters or fewer itself
("search text too short") and reads a `.` as a space; it never reads the
`Online` field (commented out in `fsfloatersearch.cpp`).

## Groups and events

| behaviour | Second Life | OpenSim |
| --- | --- | --- |
| groups for a common word, every rating (**held**) | a page and one more row | an empty reply (no group matches) |
| groups for two letters (**held**) | **one nil row**: unlike people, answered | an empty reply |
| groups for a text no name holds (**held**) | one nil row | an empty reply |
| events, the reference's upcoming query `u\|0\|` (**held**) | one **nil row**, status `0x4` (`FOUNDNONE`): aditi lists no events | **nothing**: events are unimplemented |

## Places

| behaviour | Second Life | OpenSim |
| --- | --- | --- |
| the Linden-location browse (category Linden, empty text) (**held**) | a page and one more row, status 0 | **nothing**: no module answers `DirPlacesQuery` |
| a common word, category `C_ANY` (−1), every rating (**held**) | a page and one more row, status 0 | nothing |
| the same, category `C_NONE` (0) (**held**) | a page and one more row, **several of the same rows and others**: `C_NONE` is not "any" | nothing |
| the same, General only (**held**) | a page and one more row; several of the same rows and others | nothing |
| two letters (**held**) | **one nil row, status `0x2`** (`SHORTSTRING`) | nothing |
| a text no name holds (**held**) | one nil row, status `0x4` (`FOUNDNONE`) | nothing |

Our viewer sent `C_NONE` for its "Any" category until this census; the
reference sends `C_ANY` (`ParcelCategory::Any` since).

## Land

| behaviour | Second Life | OpenSim |
| --- | --- | --- |
| every parcel for sale, every rating, dearest first (**held**) | fewer than a page, **every row with a `ProductSKU`**, each a product the list below names | nothing |
| the same, General only (**held**) | fewer than a page, **some of the same rows**: the rating filter narrows | nothing |
| land holdings of an avatar with none, the nil query id (**held**) | **one nil row** | nothing |

## Classifieds

| behaviour | Second Life | OpenSim |
| --- | --- | --- |
| every rating, in the classifieds' bits (`CLASSIFIED_QUERY_INC_*`, `0x4C`) (**held** as any) | aditi's classifieds: none on 2026-10-16 (an empty reply, status `0x4`, `FOUNDNONE`), one on 2026-12-07 (status 0) | **nothing**: no module answers `DirClassifiedQuery` |
| every rating, in the `DFQ_INC_*` bits our client sent until this census (**held**) | **the same rows** as the classifieds' bits, on both dates | nothing |

The `DFQ_INC_*` bits hold none of the classifieds' rating bits, and with a
classified to find on 2026-12-07 they found it all the same: Second Life
reads a query with no rating bit as one of every rating. The reference
packs the classifieds' own bits (`pack_classified_flags_request`), and so
does our client since (`ClassifiedQueryFlags`). How many rows there are
turns on aditi's catalogue, so the census holds only their sameness.

## The avatar picker

| behaviour | Second Life | OpenSim |
| --- | --- | --- |
| `AvatarPickerRequest` for A's name (**held**) | **one nil row**: A is not found | the matching accounts, A among them |
| … for a common word (**held**) | one nil row | an empty reply |
| `AvatarPickerSearch` for A's name (**held**) | `200`, one agent: A, with `display_name_next_update` | `200`, **several** agents, no `display_name_next_update`: every account whose first name begins A's first or whose last name begins A's last (three on 2026-10-16, four on 2026-12-07; the census holds "several") |
| the client's own picker command (**held**) | finds A (it takes the capability) | finds A (it takes the capability) |

## Land products

| behaviour | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| `ProductInfoRequest` (**held**) | `200`, an array of **26** `{description, name, sku}` | no capability | Second Life's flavour serves aditi's 26; OpenSim's withholds it |
| the SKUs (**held**) | `023`, `024`, `027`, `029`, `121`, `123`, `125`, `127`, `129`, `131`, `132`, `133`, `141`, `221`, `224`, `229`, `241`, `324`, `329`, `424`, `524`, `624`, `733`, `833`, `841`, `844` | — | the same |
| what the client reads (**held**) | 26 products, each with a description (`Mainland / Full Region`, `Estate / Homestead`, …) | nothing | — |

## The fake grid

`sl_fake_grid::directory` answers every search as the imitated grid does
(`DirectoryPolicy`, from `ImitatedGrid::directory_policy`), from an index
gathered when the search arrives: the grid's accounts, its groups shown in
search, the parcels of its regions, the classifieds of its profiles, and
`DirectoryListings` — the rest of the grid, residents, groups, regions with
their parcels, events and classifieds a grid-wide index knows of that the
fake grid simulates nothing of (`FakeGridBuilder::directory`).

| behaviour | Second Life's flavour | OpenSim's flavour |
| --- | --- | --- |
| people | the index: every word of the text a prefix of the first or last name; under three characters not answered; pages of 100 and a marker row; one nil row for nobody; every row offline | the accounts by the SQLite store's rule (`SQLiteUserAccountData.GetUsers`: words under three characters dropped, one word a first- or last-name prefix, two a first-name prefix of the first or a last-name prefix of the second, more none); an empty text answered empty first; a cut at 101 |
| groups | the index: hosted groups shown in search and listed ones with members, every word a prefix of a word of the name; a mature one only for a moderate or adult rating; one nil row for none or a text under three characters | the hosted groups shown in search with members whose name contains the text; an empty text answered empty first, then with every group |
| events, places, land, classifieds, land holdings | answered from the index; land and land holdings over the event queue with each row's land product; places by dwell where asked, land dearest first | not answered |
| `AvatarPickerRequest` | one nil row | the accounts by the store's rule |
| `AvatarPickerSearch` | every word anywhere in a resident's username, display name or legacy name, with `display_name_next_update` | the accounts by the store's rule, without it |
| `ParcelInfoRequest` for a parcel elsewhere | answered for any region's parcel and any listed one | answered for any region's parcel |
| the rest of the grid | in search, its regions on the world map | unknown |

Not measured, and chosen: the order of a page (by name; places by dwell
where the query asks for it, land by price), what an event search matches,
and how a group search filters by rating. The conformance harness lists a
population sized to Second Life's answers
(`sl_fake_grid::fixtures::directory::population`): two and a half pages of
`Linden` residents and groups, four listed regions of 120 parcels each across
the three ratings and three categories, fewer than a page of them for sale,
one classified and no events.

## What the client does

- `Command::DirClassifiedQuery` takes `ClassifiedQueryFlags`, the
  classifieds' own bit space; `ClassifiedQueryFlags::for_ratings` packs the
  rating checkboxes as the reference does (General without Moderate also
  sets the mature filter).
- `DirLandResult` and `PlacesResult` carry the `product_sku` of an
  event-queue row (`None` over UDP, which has no field for it). The
  event-queue `PlacesReply` is decoded (`Event::PlacesReply`); it used to be
  dropped as an unknown event, so Second Life's land holdings never arrived.
- `Command::RequestLandProducts` reads `ProductInfoRequest` into
  `Event::LandProducts`; a region without it answers nothing, and the runtime
  logs that.
- `ParcelCategory::Any` is `C_ANY`, the category a places search of every
  category sends.
- `AvatarPickerSearch`'s `names` is decoded as a form value, a `+` a space
  (`names=Example+Resident`), as both grids read it; a record whose
  `display_name_next_update` is empty leaves the key out, as OpenSim's
  answer does.

## What the viewer does

The search floater:

- sends "Any" places as `C_ANY`, and the classifieds' ratings in their own
  bits;
- refuses a people text of two characters or fewer and strips the words of
  two characters or fewer from the other tabs' text, as the reference does,
  and says "The search text is too short" rather than waiting on a grid that
  answers nothing (Second Life) or an empty reply (OpenSim);
- tells every state of a search apart on its status line: "Searching…",
  "Nothing found" for an answer with no real row (a nil row is never shown),
  the grid's status (too short, a refused word, search disabled), and "The
  grid did not answer this search" after 20 s — what a places, land, events
  or classifieds search on OpenSim comes to;
- never asks for a rating above the one the account is shown — its content
  rating preference, held to the login's `agent_access_max` — and disables
  those boxes, following a change of the preference. General only also sets
  `DFQ_PG_SIMS_ONLY`, as the reference does, and the Web tab's `maturity` is
  `g`, `gm` or `gma` by the same rule. A search left with no rating is
  refused ("Tick at least one content rating you can see");
- asks for the land products once, before the first land search, and names a
  land row's type by its SKU ("Unknown" for a row without one, as the
  reference shows it).
