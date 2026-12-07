# Search & Directory

The viewer's *Search* floater and its land / land-holdings panels are driven by
a small family of query/reply message pairs. A query carries a client-chosen
`query_id` (a fresh UUID) that the simulator echoes back in the reply, so a
client can correlate an answer with the request that produced it. Results are
paged: most queries take a `query_start` index and the simulator returns a
batch from there.

A reply's blocks are not all results, and the events are handed on verbatim —
filtering them is the caller's job, as it is the reference viewer's:

- a page is **100** results, and a grid with more to give answers with
  **101** — the last entry means only "there is more", and is not a result to
  display (`llpaneldirbrowser.cpp`, `showNextButton`). So "there is a next
  page" is `> 100` blocks, not `>= 100`; exactly 100 is the end of the
  results.
- one page is **not** one packet. A `Dir*Reply` carries at most 255 variable
  blocks and the simulator is free to answer a single query with several
  replies, each echoing the same `query_id`. A client must therefore
  accumulate: clear the list on the first reply of a query, append every
  later one, and run both the 100-block trim and the `> 100` test over the
  *running* total — the reference's `mResultsReceived`. A page the grid sends
  as 60 + 41 is one 101-block page, not a 60-result page followed by a stale
  reply. There is no end-of-page marker on the wire; the reference never
  decides a page is complete either — the next query simply resets the list.
- blocks whose subject id is **nil** are padding, in every category — a nil
  `AgentID`, `GroupID`, `ParcelID`, `OwnerID` or `ClassifiedID` is skipped
  rather than rendered as a blank row. The trim to 100 is positional and comes
  first, so a full page can show fewer than 100 rows.

This chapter covers the directory searches (`Dir*Query`), the avatar-name
autocomplete (`AvatarPickerRequest`), and the land-holdings lookup
(`PlacesQuery`). What each grid answers to every one of them, over which
road, is measured in
[Grid Behaviour → Search and the directory](../gridspec/search.md).

## Query flags

`DirFindFlags` is the `DFQ_*` bitfield of `DirFindQuery`, `DirPlacesQuery`,
`DirLandQuery` and `PlacesQuery` — not of `DirClassifiedQuery`, whose
`ClassifiedQueryFlags` are the classifieds' own bits (below). It does three
jobs:

- **selects what a `DirFindQuery` searches** — `DirFindFlags::PEOPLE`,
  `DirFindFlags::GROUPS` or `DirFindFlags::EVENTS`;
- **filters results** — e.g. `DirFindFlags::ONLINE` (people online now),
  `DirFindFlags::FOR_SALE` / `DirFindFlags::AGENT_OWNED` (land), and the
  maturity-inclusion bits `DirFindFlags::INC_PG` / `INC_MATURE` / `INC_ADULT`;
- **sorts results** — `DirFindFlags::NAME_SORT`, `DirFindFlags::PRICE_SORT`,
  `DirFindFlags::AREA_SORT`, `DirFindFlags::DWELL_SORT`, and
  `DirFindFlags::SORT_ASC` for ascending order.

Combine flags with `DirFindFlags::union`; query the set with `contains`. The
land query additionally takes a `LandSearchType` (`ST_*`) selecting which sale
categories to include (`AUCTION`, `NEWBIE`, `MAINLAND`, `ESTATE`, or `ALL`,
which is the viewer's default).

## The unified find query

`DirFindQuery` is one message used for three searches; the flags pick which, and
the simulator answers with the matching reply:

| Flag                  | Command           | Event                       |
| --------------------- | ----------------- | --------------------------- |
| `DirFindFlags::PEOPLE`| `DirFindQuery`    | `Event::DirPeopleReply`     |
| `DirFindFlags::GROUPS`| `DirFindQuery`    | `Event::DirGroupsReply`     |
| `DirFindFlags::EVENTS`| `DirFindQuery`    | `Event::DirEventsReply`     |

```rust,ignore
session.dir_find_query(
    query_id,
    "alice",
    DirFindFlags::PEOPLE.union(DirFindFlags::ONLINE),
    0, // query_start
    now,
)?;
// later: Event::DirPeopleReply { query_id, results }
```

Each result type carries the fields the viewer shows in its result list:
`DirPeopleResult` (agent id, legacy name, online), `DirGroupResult` (group id,
name, member count, ranking) and `DirEventResult` (owner, name, event id, date
string, Unix time, event flags). The events reply also carries a `status` word
(`STATUS_SEARCH_EVENTS_*`; `0` on success).

## Places, land and classifieds

Three dedicated queries cover the remaining directory tabs:

- **`DirPlacesQuery`** → `Event::DirPlacesReply` — named parcels, optionally
  filtered by `ParcelCategory` and region name. A search of every category
  sends `ParcelCategory::Any` (`C_ANY`, −1); `ParcelCategory::None` asks for
  the parcels with no category, and Second Life answers it with other rows.
  Results (`DirPlaceResult`) give the parcel id, name, for-sale/auction flags
  and dwell.
- **`DirLandQuery`** → `Event::DirLandReply` — land for sale or auction,
  filtered by `LandSearchType`, price and area. Results (`DirLandResult`) give
  the parcel id, name, auction/for-sale flags, sale price and area, and the
  land product (`product_sku`) where the reply carries one. Second Life sends
  the reply over the event queue rather than UDP; both arrive as the same
  event
  ([Grid Behaviour → Land](../gridspec/land.md#land-search-on-second-life)).
  `Command::RequestLandProducts` reads what each SKU is called from the
  `ProductInfoRequest` capability (`Event::LandProducts`, a `LandProduct` per
  product: `sku`, `name`, `description`), as the reference does once to name
  the land type.
- **`DirClassifiedQuery`** → `Event::DirClassifiedReply` — classified ads,
  filtered by a `ClassifiedCategory` (`AnyCategory` for any) and by rating in
  the classifieds' own bit space: `ClassifiedQueryFlags::for_ratings(general,
  moderate, adult)` packs the checkboxes as the reference's
  `pack_classified_flags_request` does (`CLASSIFIED_QUERY_INC_PG` is `1 << 2`,
  not `DFQ_INC_PG`). Results
  (`DirClassifiedResult`) give the
  classified id, name, flags, creation/expiration dates and weekly listing
  price. Fetch the full ad with `ClassifiedInfoRequest` (see
  [Profiles, Picks & Classifieds](profiles.md)).

The places and classified replies also carry a `status` word
(`STATUS_SEARCH_PLACES_*` / `STATUS_SEARCH_CLASSIFIEDS_*`).

## Events directory

A `DirEventResult` (or the events directory floater) only carries an event's
summary; its `event_id` keys the rest. `EventInfoRequest` fetches the full
listing, which arrives as `Event::EventInfoReply` carrying an `EventInfo`: the
running avatar (`creator`), name, category, description, the human-readable
`date` plus a Unix `date_utc`, the `duration` in minutes, the cover charge
(`cover` non-zero, with the L$ `amount` as `Some(LindenAmount)` — `None` when no
cover charge applies), the region name, the global position and the
`EVENT_FLAG_*` maturity flags.

```rust,ignore
session.event_info_request(event_id, now)?;
// later: Event::EventInfoReply { info }
```

Two fire-and-forget requests manage event reminders (there is no direct reply):
`EventNotificationAddRequest` subscribes to a reminder as the event approaches,
and `EventNotificationRemoveRequest` cancels it.

```rust,ignore
session.event_notification_add_request(event_id, now)?;
session.event_notification_remove_request(event_id, now)?;
```

The `EventLocationRequest` / `EventLocationReply` pair is *not* wrapped: those
are trusted simulator↔dataserver messages the viewer never sends or receives
(the event's location already arrives in `EventInfoReply`'s global position).

## Avatar-name autocomplete

`Command::AvatarPickerRequest` is the lookup behind the avatar picker: send a
partial name, receive a short list of matches in `Event::AvatarPickerReply`
(each an `AvatarPickerResult`). It has **two wire paths**, and the runtimes pick
by capability presence:

- **`AvatarPickerSearch`** (the modern one) — `GET
  <cap>?page_size=100&names=<escaped>`, answering `{ agents: [ … ] }` with the
  *same* per-avatar records `GetDisplayNames` returns. It matches the
  **username and display name** as well as the legacy name, and each result
  carries all three.
- **`AvatarPickerRequest`** (the legacy UDP message) — a partial legacy name,
  answered by `AvatarPickerReply`. Kept for grids without the capability
  (OpenSim). On Second Life it answers a single nil-uuid "no matches" block to
  *every* query, however common the name, which is why the capability is
  preferred wherever it exists — the reference viewer made the same switch
  (`llfloateravatarpicker.cpp`).

So `AvatarPickerResult`'s `username` / `display_name` are filled on the
capability path and empty on the legacy one; its legacy pair is always set.
A **uuid** is not a name search at all: look it up through `GetDisplayNames`
(`Command::RequestDisplayNames`), as the reference's picker does.

```rust,ignore
session.avatar_picker_request(query_id, "bob", now)?;
// later: Event::AvatarPickerReply { query_id, results }
```

## Land holdings

`PlacesQuery` is distinct from the directory: it lists an agent's or a group's
land *holdings* (the land and group-land panels), not the public search index.
It echoes both a `query_id` and a `transaction_id`, and answers with
`Event::PlacesReply` carrying `PlacesResult` entries (owner, name, description,
actual/billable area, flags, global position, region name, snapshot, dwell,
price and land product). Second Life answers it over the event queue
(`PlacesReply` is `UDPDeprecated`), which is the only form that carries the
`ProductSKU`; the reference's land holdings floater asks with the nil query
id.

## Server side

The simulator side mirrors every query and reply. Each inbound query surfaces as
a `ServerEvent` (`ServerEvent::DirFindQuery`, `DirPlacesQuery`, `DirLandQuery`,
`DirClassifiedQuery`, `AvatarPickerRequest`, `PlacesQuery`, `EventInfoRequest`,
`EventNotificationAddRequest`, `EventNotificationRemoveRequest`) and
`SimSession` gains a matching reply encoder (`send_dir_people_reply`,
`send_dir_groups_reply`, `send_dir_events_reply`, `send_dir_classified_reply`,
`send_dir_places_reply`, `send_dir_land_reply`, `send_avatar_picker_reply`,
`send_places_reply`, `send_event_info_reply`), so the whole surface round-trips
through the real wire path. A reply's rows go out in as many messages as they
take, each filled to the reference's `MTUBYTES`, as Second Life splits a page
of 101; an empty list is one empty message. Second Life answers land and land
holdings over the event queue, which `enqueue_dir_land_reply` and
`enqueue_places_reply` do (the bodies from `dir_land_reply_to_caps_llsd` and
`places_reply_to_caps_llsd`, each row with its `ProductSKU`).

The `AvatarPickerSearch` capability reaches the driver as
`CapsDispatch::AvatarPickerSearch` with the names and page size, and
`SimCaps::avatar_picker_search_response` answers it with the records found;
`SimSession::search_display_names` is the simple search a driver without a
directory of its own can answer with. The fake grid's answers per flavour are
in [Search and the directory](../gridspec/search.md#the-fake-grid).

## REPL

The REPL exposes one command per query: `dir_find_query`, `dir_places_query`,
`dir_land_query`, `dir_classified_query`, `avatar_picker_request`,
`places_query`, `event_info_request`, `event_notification_add_request` and
`event_notification_remove_request`, and `request_land_products` for the land
products. Flags are passed as raw `u32` bit values
(the `DFQ_*` / `ST_*` numbers, and the `CLASSIFIED_QUERY_*` ones for
`dir_classified_query`), so for a people search you might run:

```text
dir_find_query <query_id> alice 3 0
```

where `3` is `DFQ_PEOPLE | DFQ_ONLINE`.
