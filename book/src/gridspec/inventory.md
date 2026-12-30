# Inventory

What each grid hands a viewer to read its inventory with, and what a change
does to the folder versions a cached tree is checked against. The messages
and the client's model are described in [Inventory](../content/inventory.md).

## Fetching

Measured on 2026-10-21 on Second Life's beta grid (aditi) and the local
OpenSim standalone by the census `inventory-fetch` (one avatar), run eight
times on aditi and as often on OpenSim while it grew, and held to the table
below on the last two runs of each. Every answer is asked of the grid **raw**:
the capability's own request, and the UDP messages sent with the circuit
probe on, so a reply's road is the datagrams that arrived. The census crawls
both trees whole (the test avatar's tree is three levels deep), and the
folders it makes are removed again; a run costs nothing.

The census holds both live grids and both fake flavours to these answers as
`Measured` constants (`sl-conformance/src/cases/inventory_fetch.rs`), except
where its `FAKE_EXEMPT` list names a gap and the task that closes it.

### The login skeleton

| behaviour | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| fields of an `inventory-skeleton` / `inventory-skel-lib` entry | `folder_id`, `name`, `parent_id`, `type_default`, `version` | the same | the same |
| the root | type 8, nil parent | the same | the same |
| against a crawl of the whole tree | every folder named, every version and parent the fetch states | the same | the same |
| every version positive | yes | yes | yes |
| the Library's owner (`inventory-lib-owner`) | another agent | another agent | another agent |
| inventory messages in `udp_blacklist` | none | none (no blacklist) | none |

The skeleton is the whole folder tree on both grids, so a viewer can check
every cached folder against it without a fetch.

### The capabilities

| capability | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| `FetchInventoryDescendents2`, `FetchInventory2`, `CreateInventoryCategory` | granted | granted | each flavour as its grid |
| `FetchLibDescendents2`, `FetchLib2`, `InventoryAPIv3`, `LibraryAPIv3` | granted | **not** granted | each flavour as its grid |

### The folder fetch (`FetchInventoryDescendents2`)

| behaviour | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| answer | `200`, `{ folders: [...] }` | the same | the same |
| a folder entry | `agent_id` (a **string**), `categories`, `descendents`, `folder_id`, `items`, `owner_id` (the agent), `version` | the same, `agent_id` a UUID | each flavour as its grid |
| a sub-folder entry | `agent_id` (string), `category_id`, `name`, `parent_id`, `type_default`, `version`; ids as **strings** | no `agent_id`; ids as UUIDs | each flavour as its grid |
| an item | every id a string, `agent_id`, an empty `metadata` map, `permissions` with `last_owner_id` and no `is_owner_group` | ids as UUIDs, no `agent_id` or `metadata`, `permissions` with `is_owner_group` and no `last_owner_id` | each flavour as its grid |
| `descendents` | the sub-folders plus the items listed | the same | the same |
| an item link in the folder | its target item listed too (`inventory-mutations`' slam leg) | the same, ahead of the folder's own items and outside `descendents` (`FetchInvDescHandler.ProcessLinks`; [Appearance](appearance.md)) | as OpenSim, both flavours |
| a folder nobody has | **not refused**: an empty entry, version 0, descendents 0, owned by the agent (no `bad_folders`) | the same | the same |
| a Library folder through the agent's capability | that same empty entry | **listed** | each flavour as its grid |
| the Library is crawled through | `FetchLibDescendents2` | `FetchInventoryDescendents2`, the Library owner as owner | each flavour as its grid |
| nil-id sub-folders in a whole crawl | none | none | none |

The *Known already* note that OpenSim's Library leaves carry a phantom
nil-id folder did not reproduce: a raw crawl of both trees through the
capability found none on either grid.

### The item fetch (`FetchInventory2` / `FetchLib2`)

| behaviour | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| answer | `200`, `{ agent_id, items }` | the same | the same |
| an item against the folder fetch's entry for it | identical | identical | identical |
| an item nobody has | `200`, no items (no `bad_items`) | the same | the same |
| a Library item through `FetchInventory2` | `200`, no items | the same | the same |
| a Library item through `FetchLib2` | identical to the folder fetch's | no capability | each flavour as its grid |

`inventory-item-fetch` asks for three items of each tree and an id nobody has
in one `Command::FetchInventoryItems`, and holds every answer to the item's
folder listing, field by field. On OpenSim the Library items go out as UDP
`FetchInventory` (no `FetchLib2`) and nothing comes back for them; the case
asserts that silence.

| case | Second Life | OpenSim |
| --- | --- | --- |
| `inventory-item-fetch` | passed (2026-11-26) | passed (2026-11-26) |

### The UDP fetches

| sent raw | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| `FetchInventoryDescendents`, the agent's root | **nothing** | `InventoryDescendents`, over several packets | Second Life flavour: a `FeatureDisabled` (a deliberate deviation, below); OpenSim flavour: `InventoryDescendents` |
| `FetchInventoryDescendents`, the Library's root | nothing | `InventoryDescendents` | as above |
| `FetchInventory`, one item | nothing | `FetchInventoryReply` | each flavour as its grid |
| `FetchInventory`, a Library item addressed to the Library owner | nothing | **nothing**: its inventory service does not hold the Library (2026-11-26) | nothing |

The fake grid's Second Life flavour answers the deprecated folder fetch with a
`FeatureDisabled` rather than aditi's silence on purpose
(`LegacyUdpInventory`): only an answer leaves something to assert. The census
does not hold it to the silence.

### AIS3 (`InventoryAPIv3`, Second Life only)

| behaviour | Second Life | fake grid (Second Life flavour) |
| --- | --- | --- |
| `GET /category/<id>` | `200`: the folder, with `_base_uri` (`slcap://InventoryAPIv3`), `_links` (`categories`, `children`, `items`, `links`, `parent`, `self`, each `{ href }` as a URI), `agent_id`, `category_id`, `name`, `parent_id`, `type_default`, `version`, ids as strings | the same |
| `GET /item/<id>` | `200`: the item, with `_base_uri`, `_links` (`parent`, `self` = `/item/<id>`), `agent_id`, ids as strings, no `is_owner_group` | the same |
| `GET /category/<id>/children?depth=N` | the folder at the top (`_links` adds `category` = `/category/<id>` named `self`, and `self` is `/children`), its contents under `_embedded` | the same |
| how far a listing reaches | `depth` + 1 levels, for depth 0, 1, 2, 3 and 100 (the tree is three deep, so a clamp above 2 cannot show) | the same |
| nesting | each folder's children under that folder's own `_embedded`, a level per level | the same |
| an embedded folder or item | `_links` (`parent`, `self`), `agent_id`, ids as strings | the same |
| a folder nobody has | `404` and an error map: `category_id`, `error_code` 4, `error_description` "Category not found.", `error_filename` `category.py`, `error_function` `Category._get`, `error_line_number` 427 | the same |
| `LibraryAPIv3`, the Library root | `200`, the same shape | the same |
| `LibraryAPIv3` asked for an agent folder | `404` "Category not found." | the same |

OpenSim grants no AIS3, and the fake's OpenSim flavour none either.

### What a change does to the versions

Each step read back through the folder fetch (and, on Second Life, through
AIS3 too, which agreed every time).

| change | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| the skeleton's root version against a fetch at login | equal | equal | equal |
| a folder made with UDP `CreateInventoryFolder` | listed; the parent's version +1 | the same | the same |
| a folder made with `CreateInventoryCategory` | answered and listed; parent +1 | the same | the same |
| a folder made with AIS3 `POST` | listed; parent +1 | no AIS3 | Second Life flavour: the same |
| a UDP `UpdateInventoryFolder` rename | listed; the **parent** +1, the folder's own version unchanged (aditi stated −1 on two runs) | the parent +1, the folder unchanged | the parent +1, the folder unchanged |
| a UDP `MoveInventoryFolder` into the Trash | moved; the old parent and the Trash +1 each | the same | the same |
| a UDP `RemoveInventoryFolder` from the Trash | gone; the Trash **+1** | gone; the Trash **unchanged** | each flavour as its grid |
| an AIS3 `PATCH /category/<id>` of `parent_id` | **refused**: `400`, `error_code` 0, "Cannot change parent_id.  Use MOVE method.  *folder*, *parent* " (`categories.py`, `Category.mergeUntrusted`, line 306); nothing moves | no AIS3 | Second Life flavour: the same |
| an AIS3 `MOVE /category/<id>`, `Destination` absolute or relative | **refused**: `405` "Method Not Allowed", `error_code` 7, `allowed_methods` `DELETE, GET, PATCH, POST, PUT, HEAD, OPTIONS`, `method`, `url` (`access.py`, `Category._not_allowed`, line 61) | no AIS3 | Second Life flavour: the same |
| an AIS3 `DELETE /category/<id>` of a folder **outside** the Trash | removed where it stands; its parent +1 | no AIS3 | Second Life flavour: removed |
| an AIS3 `PATCH /item/<id>` of `parent_id` | refused: `400`, "Cannot change parent_id.  Use MOVE method. *item* *parent*" (`items.py`, `Item.mergeUntrusted`, line 732) | no AIS3 | Second Life flavour: the same |
| a UDP `MoveInventoryItem` | moved | moved | moved |
| the next login's skeleton | states the versions the last session read, root and Trash | the same | the same |

**AIS3 cannot move anything on Second Life**, folder or item. The reference
viewer never asks it to: its `AISAPI` has no move, and every move it makes —
`changeCategoryParent`, `changeItemParent` — ends in `updateParentOnServer`,
the UDP `MoveInventoryFolder` / `MoveInventoryItem`. Its AIS3 updates send a
`parent_id` only unchanged. Ours leave it out: a UDP move sent right after an
update may arrive first, and the update naming the old folder would then be
refused whole. Our client used to send moves to AIS3 on Second
Life, so every move and every delete-to-Trash there silently did nothing on
the grid; since this census both runtimes send the UDP messages on every
grid, the `Ais3MoveFolder` / `Ais3MoveItem` commands are gone, and
`ais3-folder-lifecycle` passes on aditi for the first time.

The fake grid keeps each account's inventory tree, every folder's version
with it, from one login to the next (`sl_fake_grid::inventory::Inventories`):
a logout, the kick a second login gives, and a client going silent on the
agent's own circuit all leave it where the next login starts from, and a
teleport or a crossing carries it to the region arrived in. The Current
Outfit Folder's version, which `IncrementCOFVersion` moves, is that folder's
own and is kept with the rest.

### The cache across a login

`inventory-cache-skip` crawls the tree, logs out (the runtime writes its disk
cache), logs in again and checks that every root sub-folder comes back loaded
from the cache at the version the skeleton names, with nothing refetched.
Because the skeleton states the last session's versions on both grids (above),
the check is the same on both.

| case | Second Life | OpenSim |
| --- | --- | --- |
| `inventory-cache-skip` | passed (2026-10-21) | passed (2026-10-21) |
| `inventory-tree-crawl` | passed (2026-10-21) | passed (2026-10-21) |
| `library-tree-fetch` | passed (2026-10-21) | passed (2026-10-21) |

## Changing inventory

Measured on 2026-10-22 on aditi and the local OpenSim by the census
`inventory-mutations` (two avatars), run ten times on aditi and eight on
OpenSim while it grew, and held to the tables below on the last two runs of
each. Every operation is sent **raw** — the UDP message with the circuit probe
on, the AIS3 request with `reqwest` — because the client routes several of
them per grid; each is then read back through the folder fetch and the item
fetch, and what arrived in a five-second window after it is recorded by name
and road. The census makes two run folders, `F` and `G`, a notecard in `F`, and
copies of it for the removal legs, and takes them all away again; a run costs
nothing.

The census holds both live grids and both fake flavours to these answers as
`Measured` constants (`sl-conformance/src/cases/inventory_mutations.rs`); the
fake grid's column says what each flavour does. The gives below are the fake
grid's too: each flavour hands an offer over as [Giving](#giving) records, and
takes a no-copy original out of its giver's inventory as OpenSim does.

### Items over UDP

| operation | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| `CreateInventoryItem`, a notecard in `F` | answered with `UpdateCreateInventoryItem` (UDP, the callback id echoed); `F` +1; base and owner mask `0x7fffffff`; **no asset** (nil) | the same answer; `F` +1; base and owner mask `0x0009e000`; an asset | each flavour as its grid |
| `CopyInventoryItem` into `F` | copied; answered with `BulkUpdateInventory` over the **event queue**; `F` +1 | copied; answered with `UpdateCreateInventoryItem` (UDP, the callback id echoed); `F` +1 | each flavour as its grid |
| `UpdateInventoryItem`, a new name and description | applied; nothing pushed; `F` +1 | the same | each flavour as its grid |
| `ChangeInventoryItemFlags` (flags 1) | the flags read back 0; nothing pushed; `F` **+1** | the flags read back 0; nothing pushed; `F` unchanged — OpenSim has no handler for the message | each flavour as its grid |
| `MoveInventoryItem` from `F` to `G` | moved; `BulkUpdateInventory` over the event queue; `F` and `G` +1 each | the same | each flavour as its grid |
| `LinkInventoryItem` to the notecard, into `G` | **refused**: an `AlertMessage` "Cannot create requested inventory." (UDP); nothing made | made, type 24 naming the notecard; `UpdateCreateInventoryItem` (UDP, no callback id); `G` +1 | each flavour as its grid |
| `LinkInventoryItem` into the Current Outfit Folder | refused the same way | made, as into `G` | each flavour as its grid |
| a notecard body saved with `UpdateNotecardAgentInventory` | saved | saved | each flavour as its grid |

Second Life refuses the UDP link in every folder, not only the Current Outfit
Folder; the client links through AIS3 there. A notecard made on Second Life
names no asset until a body is saved, and neither road links to such an item
(AIS3 answers `400` "Cannot link to items with a NULL asset_id."), so the
census saves a body before its link legs.

### Removals and the Trash

| operation | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| `RemoveInventoryItem` of an item outside the Trash | **removed**; its folder +1, the Trash unchanged; nothing pushed | the same | the same |
| `RemoveInventoryItem` of an item in the Trash | removed; the Trash +1; nothing pushed | the same | the same |
| `RemoveInventoryFolder` of a folder outside the Trash | **refused silently**: still under the root, no version moves | the same | the same |
| `PurgeInventoryDescendents` of a folder outside the Trash | **refused silently**: every item left, the folder's version unchanged | the same | the same |
| `PurgeInventoryDescendents` of a folder in the Trash | emptied; the folder +1; nothing pushed | the same | the same |
| `RemoveInventoryObjects`, a folder and an item, outside the Trash | the **item removed, the folder left** | the same | the same |
| `RemoveInventoryObjects` in the Trash | both removed | the same | the same |

So the Trash gates a folder's removal and an emptying on both grids, and an
item's removal on neither. No grid pushes anything after a removal: a viewer
that sent one has already changed its own model.

### AIS3 (Second Life only)

Every answer carries the item or folder itself at the top level (with
`_base_uri` and `_links`) beside the keys that say what changed, and nothing
is pushed over UDP or the event queue after any of them.

| request | answer | what its keys say | fake grid (Second Life flavour) |
| --- | --- | --- | --- |
| `POST /category/<root>` with `categories` | `201` | `_created_categories` [the folder], `_created_items` [], `_embedded` the new folder, `_updated_category_versions` {root +1} | the same |
| the same, naming a `category_id` | `201`, the folder made under **another id** | as above: AIS3 mints a folder's id and ignores one the request names | the same |
| `PATCH /category/<id>` with `name` | `200` | `_updated_categories` [the folder], `_updated_category_versions` {**the parent** +1} | the same |
| `PATCH /item/<id>` with `name`, `desc` | `200`, the item | `_updated_items` [the item], `_updated_category_versions` {its folder +1} | the same |
| `PATCH /item/<id>` with the **whole item** (the reference's `asLLSD` without `asset_id`, the unchanged `parent_id` included) | `200`; name, description and next-owner mask all applied | as above | the same |
| `POST /category/<id>` with `links` | `201` | `_created_items` [the link], `_embedded` {links}, `_updated_category_versions` {the folder +1} | the same |
| `PUT /category/<id>/links`, a bare array of one link | `201` | `_updated_items` [the folder's existing link to the same item], `_linked_ids`, `_category_items_removed` [], `_created_items` [] — it rewrote the existing link rather than making one | the same |
| `DELETE /item/<id>` outside the Trash | `200`, **removed** | `_category_items_removed` [the item], `_active_gestures_removed`, `_attachments_removed`, `_broken_links_removed`, `_wearables_removed`, `_updated_category_versions` {its folder +1} | the same |
| `DELETE /category/<id>/children` outside the Trash | `200`, **emptied** | `_category_items_removed` [each item], `_categories_removed` [], `_total_items_removed`, and the four above | the same |
| `DELETE /category/<id>` outside the Trash | `200`, removed | `_categories_removed` [the folder], `_updated_category_versions` {the parent +1}, and the rest above | the same |
| `COPY` (`LibraryAPIv3`) of a Library folder, `Destination` `F`, `?tid=…,depth=0` | `201`; a copy of the folder and its two items in `F` | `_created_categories` [the copy], `_created_items` [two], `_moved_items` [], `_removed_items` [], `_top_category_id`, `_updated_category_versions` {`F` +1} | the same |

AIS3 removes and empties **outside the Trash**, where the UDP messages refuse.
Three slams the reference never sends are refused whole, the folder's links and
version untouched and nothing pushed:

| slam | answer |
| --- | --- |
| two links to one item | `400`, `error_code` 0, "Duplicate links or invalid link type." (`CategoryAPI._get_links`) |
| one entry of a type that is no link (a notecard's 7) | the same |
| a map `{ links: [...] }` instead of the bare array | `400`, `error_code` 1, "List of links required." (`Category.put`) |

The fake grid answers a slam as Second Life did here — an existing link to the
same item kept and renamed, a new target linked, a link no entry names removed,
the three above refused with the same errors — and its Library holds one small
folder for the `COPY`.

### Gives

The no-copy give the task asked about — a notecard whose next owner may not
copy it, given by B to A and given back — was measured on OpenSim; on aditi
the first gift never arrived (below).

| step | Second Life | OpenSim |
| --- | --- | --- |
| A gives B a notecard (`give-inventory`'s shape), B accepts | filed in B's Notecards | filed in B's Notecards |
| B gives A a notecard, A accepts into its Notecards | the offer arrives; **nothing is filed and nothing pushed** in 30 s — the same for a full-permission control | filed in A's Notecards; nothing pushed to A |
| A's copy of the no-copy notecard | not received | owner may not copy |
| A gives it back: where A's copy is when the offer is made | not received | **gone** at once — OpenSim files B's copy at offer time |
| what A is told when B accepts | not received | `ImprovedInstantMessage` `InventoryAccepted` (UDP) |
| B holds it again | not received | yes |

The aditi failure is the primary test account's, not the census's:
`give-inventory` with its roles swapped (`--avatar secondary --secondary
primary`) fails the same way, while the same case as written (the primary
giving) passes. [Giving](#giving) found why: Second Life files that account's
notecard gifts in a folder it no longer has.

## Giving

Measured on 2026-10-22 on aditi (the Mauve sandbox) and the local OpenSim by
the census `inventory-offers` (two avatars), run seven times on each grid
while it grew and held to the tables below on the last two runs of each and a
third with the table in place. A is the primary test account, B the
secondary. Each give is answered as the reference viewer's legacy accept does
(`FSUseLegacyInventoryAcceptMessages`): an accept names the folder of the
gift's type, a decline names the Trash. Where the gift is is read through the
item fetch (by the id the offer names) and through the folder fetch of every
system folder (by its name), when the offer arrives and after the answer, and
what each avatar was sent is recorded for a window after each step. The
census holds both grids to these answers as `Measured` constants
(`sl-conformance/src/cases/inventory_offers.rs`), and holds both fake
flavours to them as well, an object's gift included: each files it on the
accept or at the offer as its grid does (`GiftPolicy::object_filing`). Each
fake flavour files an agent's gift at the offer as its grid does, offers it
under the id its grid names, answers an accept and a decline as its grid does,
and holds a gift to an avatar that is away for its next login (the fake grid
keeps no inventory between sessions); a gift of an object it took carries the
object along, with the next owner's masks, so the recipient can rez it, and the
Second Life flavour takes a restored no-copy item away over the event queue.

The gift to an avatar that is offline was measured again on 2026-12-03. Until
then the census gave the instant the recipient logged out, and Second Life
handed the offer down the recipient's closing session, where it was lost:
the October table said Second Life keeps no offer. Given once the region has
dropped the recipient, it keeps one.

### An agent's gift

| behaviour | Second Life | OpenSim |
| --- | --- | --- |
| when the gift is filed | **when the offer is made**, in the recipient's folder of its type (Notecards, Objects; a folder under the root) | the same |
| the offer's bucket | the asset type and the **recipient's copy's** id (17 bytes) | the same |
| the offer's id | the giver's transaction | the recipient's copy's id |
| what else the recipient is sent | nothing: the offer is the only word of the new item (a folder's offer comes after a `BulkUpdateInventory` naming the new folder) | a `BulkUpdateInventory` naming the copy, before the offer |
| the giver's original | stays, for a copyable item and a no-copy one alike | the same |
| an accept (`InventoryAccepted`, the folder in the bucket) | changes nothing; nobody is sent anything | changes nothing; the giver is sent `InventoryAccepted` |
| a decline (`InventoryDeclined`, the Trash in the bucket) | **changes nothing**: the copy stays where it was filed; nobody is sent anything | the copy is moved to the Trash and announced (`UpdateCreateInventoryItem`); the giver is sent `InventoryDeclined` |
| no answer at all | the copy stays where it was filed | the same |
| a no-copy notecard, declined | as any decline: the copy stays, the giver keeps its original | as any decline |
| an offer to an avatar that is offline | the copy is filed at once; the giver is sent a message from the recipient's id signed "Second Life" (dialog 21), "User not online - inventory has been saved."; the offer is kept, under an id of its own, and comes when the offline messages are asked for | the copy is filed at once; the giver is alerted "User not online. Inventory has been saved"; the offer is kept and comes when the offline messages are asked for |

So on both grids an agent's gift is already in the inventory when its offer
arrives, and on Second Life nothing the recipient answers changes that: the
reference viewer's Discard moves the copy to the Trash itself
(`LLDiscardAgentOffer`), and its default accept sends nothing at all. Our
viewer fetches the gift's folder when the offer arrives (Second Life sends no
announcement of the copy) and moves a declined gift to the Trash after the
decline.

The primary test account is the exception that hid this: on Second Life its
notecard gifts are filed in a folder that does not exist — the item fetch
names its parent, AIS3 answers that folder `404` "Category not found", and
the folder fetch answers it at version 0 — so they show nowhere. Its object
gifts land in its Objects folder as anybody's. The census holds the rows of
that give as anything on Second Life; it is the account's, not the grid's.

### An object's gift

A probe script in a cube of A's gives a notecard it holds with
`llGiveInventory`, and a folder of it with `llGiveInventoryList`, to whom A
names on a channel.

| behaviour | Second Life | OpenSim |
| --- | --- | --- |
| the offer | `TaskInventoryOffered` from the object's owner under the object's name, its bucket **the asset type alone** (1 byte), marked kept for an item (`Offline` 1) | the same |
| the offer's text | the item's name in quotes and a SLurl of where the object stands | the item's name in quotes and "(Object is located at *region* *position*)"; a folder's name alone |
| the offer's id | an id of its own | the recipient's copy's id |
| when the gift is filed | **on the accept**, in the folder the accept names, announced (`UpdateCreateInventoryItem`) | **when the offer is made**, in the folder of its type, announced |
| a decline | nothing is filed | the copy is moved to the Trash and announced |
| an offer to the object's owner | an offer as to anybody | the same |
| `llGiveInventoryList` | a `TaskInventoryOffered` of type 8; on the accept, the folder under the root, announced with a `BulkUpdateInventory` | the folder filed under the root at once; on the accept, a `BulkUpdateInventory` naming the folder and the item in it |
| what the object's owner is told | nothing but the probe's own chat | the same |

The reference reads an object's offer with a one-byte bucket and answers it
with the task dialogs, `TaskInventoryAccepted` (the folder in the bucket) and
`TaskInventoryDeclined`. Our client read an offer only with an id in its
bucket, so an object's raised no card at all, and answered every offer with
the agent dialogs; it now does as the reference does.

### A no-copy object that has changed hands

B rezzes a cube, takes it and gives the item to A (a new prim's next owner may
move and transfer it, not copy it); A accepts, rezzes it, takes it back and
restores it to its last position (`RezRestoreToWorld`).

| behaviour | Second Life | OpenSim |
| --- | --- | --- |
| A's item | owner may not copy | the same |
| A rezzes it | the object stands; the item leaves A's inventory | the same |
| A takes it back | a new item in A's Objects, still not copyable | the same |
| A restores it | **the object stands again and the item leaves A's inventory** (a `RemoveInventoryObjects` over the event queue) — as a rez | nothing: OpenSim reads the message and nothing listens for it |

Second Life restored the object here, where it may build. The reference
refuses a no-copy item's restore on Second Life (`CantRestoreToWorldNoCopy`),
because the item goes whether or not the object comes back; our viewer's
guard (`restore_refused`) keeps that refusal. The event-queue
`RemoveInventoryObjects` went unread by our client until 2026-11-18, so its
inventory model held the item until the folder was fetched again; it now reads
it as it reads the UDP message, and drops the item.

## Notecards and gestures

Measured on 2026-10-23 on aditi (the Mauve sandbox) and the local OpenSim by
the census `notecards-gestures` (one avatar), run four times on each grid
while it grew and held to the tables below on the last two of each, every
metric of which held still between them. The census makes a run folder `F`,
and in it notecards and gestures it takes away again; a run costs nothing.
Every body is read back both ways a viewer has: the `ViewerAsset` capability,
and the UDP `TransferRequest` of an inventory item (the reference's road for
a notecard, `LLAssetStorage::getInvItemAsset`). A copy out of a notecard is
POSTed raw. The census holds both grids and both fake flavours to these
answers as `Measured` constants
(`sl-conformance/src/cases/notecards_gestures.rs`), the rows read after the
relogin included.

### A notecard's body

| behaviour | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| a notecard made with `CreateInventoryItem` | names **no asset** (nil); the transfer is refused `UnknownSource` | an asset of **one zero byte**, read both ways | each flavour as its grid |
| a body saved over `UpdateNotecardAgentInventory` | saved; the item names the new asset | the same | the same |
| the saved body over `ViewerAsset` | **`503`** | the bytes written | each flavour as its grid |
| the saved body over the UDP transfer | the bytes written | the bytes written | the same |

Second Life serves no notecard over `ViewerAsset`: a gesture saved in the
same run reads back `200` there, so this is the asset class, not a body not
yet propagated — although aditi's asset host answers `503` for much it has
not in hand (§ [Assets](assets.md)), and only the main grid could say
whether it is the beta grid's. The reference never asks: it reads a notecard
through its item. Our viewer read a notecard by its asset over `ViewerAsset`,
so no notecard opened on Second Life; it now reads one through its item, an
agent item's or a task item's (`Command::FetchInventoryItemAsset`,
`Command::FetchTaskItemAsset`), and opens one that names no asset empty, as
the reference does.

### An embedded item

The census embeds the saved notecard (full permission, its own) in a second
notecard's body, reads the body back and compares the embedded item field by
field; then embeds an item nobody has (an item and an asset id the run made
up).

| behaviour | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| the embedded item as read back | **rewritten**: a new item id; group mask `0x7fffffff`, everyone `0x7fffbfff`, next owner `0x7fffffff` (written as `0`, `0`, `0x0008e000`) | as written | each flavour as its grid |
| a body embedding an item nobody has | **refused**: "Internal error from verifier." | saved | each flavour as its grid |

So the item id a viewer wrote is not the id to copy by on Second Life: a copy
names the embedded item as the saved notecard states it, which is what a
viewer that read the notecard has.

### `CopyInventoryFromNotecard`

| copy | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| of the embedded item, into `F` | `200` and an undefined body; the copy filed in `F` and announced with a `BulkUpdateInventory` over the **event queue** (no callback id) | `200` and **no body**; the same | each flavour as its grid |
| the copy | the embedded asset, its name; base and owner `0x7fffffff`, next owner `0x7fffffff` | the embedded asset, its name; base and owner `0x0009e000`, next owner `0x0008e000` | each flavour as its grid |
| with no folder named | filed in Notecards | the same | the same |
| of an id the notecard does not hold | `200` and an undefined body; nothing | **`400`** and no body; an alert "Failed to retrieve item" (UDP) | each flavour as its grid |
| out of the notecard that embeds an item nobody has | `200`, nothing (the notecard holds nothing: its save was refused) | `400` and the alert: the embedded item's asset is not there | each flavour as its grid |

OpenSim copies an item of the copier's own under the id asked for as itself,
whatever the notecard holds (`BunchOfCaps.CopyInventoryFromNotecard`); here
that is the embedded notecard, which is why its copy has the masks of the
original.

### Gestures

Three gestures are made and saved over `UpdateGestureAgentInventory`; all
three are activated, one is deactivated, one is removed while active; then
the avatar logs in again, once without asking for `gestures` and once asking.

| behaviour | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| a new gesture's body | the **"/hey" default** gesture (122 bytes: a wave and a sound), read both ways | one zero byte | each flavour as its grid |
| a saved gesture's body | the bytes written, both ways | the same | the same |
| `ActivateGestures` / `DeactivateGestures` | nothing pushed; the item's flags stay `0` | nothing pushed; the item's flags **`0x1`** while active | each flavour as its grid |
| a gesture removed while active | removed; nothing pushed | the same | the same |
| the next login's `gestures`, not asked for | **absent** | sent (a list, empty when none) | each flavour as its grid |
| the next login's `gestures`, asked for | the active gesture alone, under its saved asset | the same | the same |

So the login array is the one statement of the active set either grid makes
— Second Life keeps no item flag for it, and neither restates it later in the
session — and Second Life sends it only to a viewer that asks. Our client did
not ask, and our viewer took a gesture activated in an earlier session for
inactive; the client now asks for `gestures` as the reference does and hands
the array over as `Event::ActiveGestures`, which the inventory's active set
starts from.

The viewer's own run agrees on both grids (2026-12-18, `tests/e2e/relog.rs`,
`a_live_gesture_stays_active_and_inactive_over_relogs`): a gesture made with
the inventory's New Gesture and activated from its menu is active after a
relog, and once deactivated is inactive after the next — OpenSim's one zero
byte of body included.
