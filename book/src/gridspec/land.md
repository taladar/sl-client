# Land

What each grid does with a viewer's parcel traffic: how a parcel's record
arrives and what it carries, and what the grid answers when the About Land
floater, the land tool and the objects panel change it. The messages
themselves are described in
[Region & Estate Information](../content/region.md).

Measured on 2026-10-05 on Second Life's beta grid (aditi) and the local OpenSim
standalone by the conformance cases `parcel-properties`, `parcel-crossing`,
`parcel-edit`, `parcel-edit-refused`, `parcel-divide-join`,
`parcel-object-owners`, `parcel-info-dwell`, `parcel-access-list`,
`parcel-ban-enforcement` and `parcel-ban-line`, on 2026-10-17 by
`land-transactions`, on 2026-10-28 by `ban-line-trigger` and on 2026-12-07 by
`parcel-divide-join-refused`. Each case but the
last holds both grids, and both fake-grid flavours, to these answers as
`Measured` constants; `ban-line-trigger` is a probe whose record is the
measurement. The aditi
test accounts own no land and there is no known way for a resident to get some
there (`gridspec-aditi-test-land`), so on Second Life only what a resident
without land rights sees is measured.

## Reading a parcel

| behaviour | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| `ParcelProperties` transport | event queue | event queue | event queue, both flavours |
| `MediaData` block (no media set) | sent: `none/none`, 0×0, loops | sent: `none/none`, 0×0, does not loop | as its grid |
| `MediaLinkSharing` block (no media set) | absent | absent; OpenSim has no such block | as its grid |
| `ParcelExtendedFlags` (`obscure_moap`) | sent | absent; OpenSim has no such block | as its grid |
| `SeeAVs` / `AnyAVSounds` / `GroupAVSounds` | sent | sent | both |
| `ParcelPropertiesRequestByID` | answered | **ignored** ("Unhandled packet … Ignoring") | `FakeOpensim` ignores it |
| a `ParcelPropertiesRequest` rectangle over several parcels | not measured | one reply a parcel, each `RequestResult` `Multiple` (`ClientOnParcelPropertiesRequest`) | OpenSim's, both flavours |

A viewer that refetches a parcel by its region-local id waits forever on
OpenSim. The rectangle form (`ParcelPropertiesRequest`) is answered on both
grids. The UDP `ParcelProperties` message has no room for the media and
extended-flag blocks, so a grid that sent it would lose them; neither does.

### Parcel properties: the fields

Read from the raw event (`RUST_LOG=sl_client_tokio::wire=trace` logs each
event-queue event and capability reply before it is decoded). Both grids
send the **same keys** in the same five blocks — `ParcelData` (52 keys),
`MediaData`,
`AgeVerificationBlock`, `RegionAllowAccessBlock`, `ParcelEnvironmentBlock` —
and Second Life a sixth, `ParcelExtendedFlags`. Six fields differ in their
LLSD type:

| field | Second Life | OpenSim |
| --- | --- | --- |
| `ParcelData.AuctionID` | 4-byte binary | integer |
| `ParcelData.ClaimDate` | integer (`time_t`) | `date` (`2026-05-28T18:28:29Z`) |
| `ParcelData.MediaAutoScale` | integer 0 / 1 | boolean |
| `MediaData.MediaLoop` | integer 0 / 1 | boolean |
| `MediaData.ObscureMedia` | integer 0 / 1 | boolean |
| `MediaData.ObscureMusic` | integer 0 / 1 | boolean |

`ParcelFlags` and `ParcelExtendedFlags.Flags` are 4-byte big-endian binary on
both. The client reads either form of each (`parcel_info_from_llsd`), and each
fake flavour writes its grid's (`sl_proto::ParcelLlsdDialect`, set per flavour
through `ParcelPolicy::wire_types`).

Prim limits are the region's and the parcel's own, not a grid constant. The
aditi sandbox measured (Mauve, 9008 m²) reports `MaxPrims` 3094,
`SimWideMaxPrims` 44019 and `ParcelPrimBonus` 10; OpenSim's region-wide parcel
reports 15000 for both and a bonus of 1.

| what a region holds | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| Openspace | 1000 land impact, 15 agents | no products: every region is 15000 prims, 40 agents (`RegionInfo` defaults) | as its grid, by `RegionConfig::product` |
| Homestead | 7500 land impact, 20 agents | the same 15000 / 40 | as its grid |
| Full Region | one product name over a range: commonly 20000–30000 land impact, 33–44 agents on small mainland regions, up to 175 on event regions | the same 15000 / 40 | `FakeSl` 20000 and 40 (raisable to 100) unless the region sets its own (`RegionConfig::capacity`) |

The Second Life rows are the product limits as residents know them, not a
measurement. On the fake grid a region's budget is shared among its parcels by
area — `MaxPrims` the parcel's share, `SimWideMaxPrims` the owner's total over
the region — and `RegionInfo` reports the same budget and agent limits
(`ImitatedGrid::region_capacity`).

### Parcel properties: the pushes

A grid sends the parcel under the agent without being asked. `parcel-crossing`
walks the avatar over a parcel line and back and records what comes.

| behaviour | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| on arrival | pushed, sequence 0 | pushed, sequence 0 | pushed, sequence 0, both flavours |
| on crossing a parcel line | pushed, 1.4 s into a 16 m flight | pushed, 1.0 s into an 8 m flight | pushed in the step the avatar controller puts the avatar over the line |
| the push's sequence id | **counts up** for the session: 0 on arrival, then 1, 2, … | always 0 | each flavour's (`ParcelPolicy::counts_unsolicited_pushes`) |
| the push's result and snap | `Single`, no snap | `Single`, no snap | the same |
| crossing back | pushed again | pushed again | pushed again |

Second Life's push ids are small positive numbers, so a client that numbers
its own `ParcelPropertiesRequest`s upward from 1 cannot tell the answer to its
question from the next parcel the agent walks onto. The reference viewer keeps
its own ids negative (`SELECTED_PARCEL_SEQ_ID` -10000 and below); so does this
viewer since 2026-10-05 — About Land counts down from -100000, the land tool
from -10000. The session finds the agent's parcel from its position and the
pushed parcels' bitmaps, not from the sequence id.

The case divides its line off the region on OpenSim and on both fake-grid
flavours, whose start region is one parcel too, and runs offline on both. The
fake grid's pushes are also held by
`walking_over_a_parcel_line_pushes_each_parcel` in its own client tests.

## Parcel info

The condensed listing a place profile, a landmark and a search result show for
a parcel **id** (`ParcelInfoRequest` → `ParcelInfoReply`), the id itself
(`RemoteParcelRequest`), and the parcel's dwell (`ParcelDwellRequest`).
Measured by `parcel-info-dwell` on 2026-10-05: on aditi as a resident without
land, in an adult sandbox region whose centre parcel a group owns, and over the
listings of the first rows of a land search and a places search; on OpenSim as
the estate owner, who also put the parcel up for sale and took it off again.

| behaviour | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| `RemoteParcelRequest` for a location | a parcel id | a parcel id that encodes the region handle and the position (`Util.BuildFakeParcelID`) | the parcel's fixture id, both flavours; for another region an id that encodes the place, as OpenSim's |
| `ParcelInfoReply` transport | UDP | UDP | UDP |
| a listing for a parcel in another region | answered | answered through the grid's land service (from source) | answered |
| `ParcelDwellReply` | answered, 0 | answered, 0 on a region nobody visits | answered with the fixture's dwell |
| the listing's `Dwell` | 0 for every parcel sampled, busy places included | the dwell module's value | the fixture's dwell |
| `ActualArea` | the parcel's area | the parcel's area | the parcel's area |
| `BillableArea` | the area on some parcels, **0** on others (13 of 16 search rows) | always the area | always the area |
| `SalePrice` of a parcel that is not for sale | still filled: 1, 10000 and 29958 seen on the wire (an `sl-repl` probe) | the stored price | 0 |
| `AuctionID` | 0 on every parcel sampled | the stored id | the parcel's |
| a listing after an edit | not measured (no land) | **stale**: cached for 30 s past its last read, swept every 10 s | follows the edit at once, both flavours |

### The listing's flags byte

`ParcelInfoReply.Data.Flags` is a packing of its own, not the parcel-flags
field of `ParcelProperties` cut down to a byte. The reference viewer reads the
rating and the ownership out of it (`llpanelplaceprofile.cpp`,
`llpanellandmarkinfo.cpp`) and never the sale state.

| bit | meaning | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- | --- |
| `0x01` | region rated moderate | set; **also set for an adult region** | set for moderate only | as its grid |
| `0x02` | region rated adult | set (so adult reads `0x03`) | set (adult reads `0x02`; from source — the local grid has no adult region) | as its grid (`ParcelPolicy::adult_listing_bits`) |
| `0x04` | a group owns the parcel | set (checked against the parcel's own `ParcelProperties`) | set (measured by `land-transactions` after a deed, 2026-10-17) | set when the fixture's owner is a group |
| `0x80` | the parcel is for sale | set on all 8 land-search rows sampled, each at the row's price | set while the estate owner had the parcel for sale, cleared after | set while the parcel carries a sale price |

Every listing's rating was compared with its region's rating on the world map
(`MapNameRequest`) where the map knew the region: on aditi 3 adult (rating bits
`0x03`), 2 moderate (`0x01`) and 2 general (`0x00`). The rows of aditi's places
search name regions its map no longer has, so those were not compared.

`0x04` is also the value the *parcel* flags use for "for sale", which is how
this client read the byte until 2026-10-05: a group-owned parcel was given the
stale price in its `SalePrice` field and a parcel for sale was given none. The
byte is now `ParcelListingFlags`, and `ParcelDetails::sale_price` is `Some`
exactly when `0x80` is set.

OpenSim's cache is keyed by parcel id and each read pushes its expiry out, so
a viewer that polls a listing after an edit never sees the edit. The fake grid
does not imitate it: the wait would cost every offline run a minute and a half
for a lag a viewer cannot act on.

### Land search on Second Life

Aditi answers a `DirLandQuery` over the **event queue**, never over UDP: a
`DirLandReply` event whose body mirrors the UDP message block for block
(`AgentData`, `QueryData`, `QueryReplies`), with a `ProductSKU` string on every
row that the UDP template has no field for (`023` and `024` seen). The client
decodes it into the same `Event::DirLandReply` since 2026-10-05; before that
the event was dropped and a land search on Second Life showed nothing. The SKU
is carried as `DirLandResult::product_sku` since 2026-10-16, and named by the
`ProductInfoRequest` list ([Search](search.md#land)). OpenSim's standalone
answers a land search with nothing at all, and so does the fake grid
(`server-fake-grid-directory-search`).

## Managing a parcel

### Saving About Land

Both grids grant the `ParcelPropertiesUpdate` capability. The client POSTs the
parcel as the reference viewer's `LLParcel::packMessage` writes it, and falls
back to the UDP `ParcelPropertiesUpdate` only where a region does not grant the
capability. The capability body carries what the UDP message cannot: the media
type, size and loop flag, the avatar-visibility flags and `obscure_moap`.

The fallback matters on OpenSim. The UDP message has no media type, OpenSim
stores the missing field as `NULL`, and its SQLite store declares
`land.MediaType NOT NULL` — so after one UDP edit **every** later commit of the
region fails: the periodic land save, rezzing, and attaching. The
OpenSim-flavoured fake grid empties the media type on a UDP edit, so a client
that falls back where the capability is granted fails the fake grid's
`an_about_land_save_keeps_the_media_type_on_opensim`.

| behaviour | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| accepted edit, the POST | not measured | answered | answered |
| accepted edit, the parcel pushed back | not measured | yes, under the sequence id of the client's **last** parcel request (`m_lastSeqId`) | `FakeOpensim` the same; `FakeSl` under `SELECTED_PARCEL_SEQ_ID` |
| refused edit, the POST | answered (no HTTP error) | answered (no HTTP error) | — (the fake grid enforces no land rights) |
| refused edit, an alert | none | none | — |
| refused edit, the parcel pushed back | yes, unchanged, under `-10000` (the reference's `SELECTED_PARCEL_SEQ_ID`) | no | — |

Neither grid tells a viewer its edit was refused. The only sign is that the
record comes back unchanged (Second Life) or does not come back at all
(OpenSim). The update's `flags` ask for the push; the client sends no refetch
after an edit, and the About Land floater merges whatever arrives for its
parcel by its region-local id.

### Dividing and joining

Neither `ParcelDivide` nor `ParcelJoin` has a reply. What a viewer reads back
is what the land change pushes: on OpenSim the reshaped parcels to the avatars
standing on them (`SendLandUpdateToAvatarsOverMe`) and the overlay to every
viewer. The land tool therefore asks for the selected rectangle again after
sending either, so the selection describes the new parcel rather than the one
that was split or merged. `parcel-divide-join` measured a divide and a join by
OpenSim's estate owner; Second Life's is not measured, for want of land.

A refusal is measured on both (`parcel-divide-join-refused`: a resident cuts
the 4 m square at the region centre off somebody else's parcel, then joins the
whole region):

| behaviour | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| a refused divide | alert "Cannot subdivide land.\nYou do not have permission to subdivide your group land." (the parcel was a group's) | nothing | as its grid; `FakeSl` says the same of any land |
| a whole-region join by a resident holding nothing there | alert "Not enough leased parcels in selection to join." | nothing | as its grid |
| a parcel record or the overlay after either | none | none | none |

The overlay that does arrive in the first seconds of a session is the arrival
burst's, and a neighbour's arrives over its child circuit: the case listens
both out before it asks anything.

From OpenSim's source (`LandManagementModule.Subdivide` and `Join`, both
rounding the rectangle with `Math.Round`): a divide is allowed to the parcel's
owner, a member holding the divide/join power of a group that owns it, the
estate owner and a grid god — not an estate manager, with the stock
`region_manager_is_god = false`. Every metre of the rectangle must be on the
parcel under its south-west corner. The cut is a copy of that parcel with the
next local id, a new key, no dwell, no search listing and no landing point,
and a landing point the old parcel no longer covers goes too. A join takes the
parcels under the rectangle in 4 m steps, column by column, needs two, joins
them into the largest (the first met of equal ones) if the agent may reshape
it and every other has its owner, and adds their dwell to it. Every refusal
is silent.

The fake grid does both by those rules on both flavours, with three
differences: it keeps no group powers, so group land is reshaped by the
estate owner alone; it refuses an empty rectangle and one that is the whole
parcel, which OpenSim takes (the first adds a parcel of no land, the second
leaves the old one with none) and the reference viewer never sends; and on
the Second Life flavour a join counts only the land the agent may reshape
(`JoinCount`), as the alert's wording says Second Life does. `osParcelSubdivide`
and `osParcelJoin` reshape land through the same code (`land_shapes`).

### The objects panel

| behaviour | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| `ParcelObjectOwnersReply` transport | event queue (`UDPDeprecated` in the template; not measured) | UDP | as its grid |
| a return addressed to a parcel | not measured | by class (`RT_OWNER`, `RT_GROUP`, `RT_OTHER`) or by the owners named (`RT_LIST`, measured); the task list is **ignored** (`LandObject.ReturnLandObjects`) | `FakeOpensim` the same; `FakeSl` also takes the named tasks |
| a return addressed to the whole region (`LocalID = -1`) | not measured | the named tasks only (the top-objects window's return; from the source, `ReturnObjectsInParcel`) | both flavours |
| a highlight (`ParcelSelectObjects`) | not measured | by class, or the owners named (`RT_LIST`); answered with `ForceObjectSelect` and nothing when none match; needs the land-options right (`LandManagementModule.ClientOnParcelSelectObjects`) | both flavours, by the return's own class rule, nothing when none match |
| the autoreturn time (`ParcelSetOtherCleanTime`) | not measured | stored, in minutes; no record pushed after it, the next request reads it (measured) | stored |
| the prim counts in a parcel record | the parcel's | the parcel's | counted from the prims standing on it when a request is answered |

A return on OpenSim cannot take one object: it takes everything its owner has
on the parcel. `parcel-object-owners` therefore rezzes and returns the object
of an account that owns nothing anywhere on the local grid, and tallies and
returns it as the land owner; the `land_objects` stage returns the estate
owner's own objects in `East Region`, where it owns nothing else.

About Land's Objects tab acts on these as the reference does
(`LLPanelLandObjects`). Each class has **Show**, which asks for the
highlight, and **Return…**, which asks for it too and then confirms with the
reference's notification for the class and the parcel's owner
(`ReturnObjectsOwnedBySelf`, `ReturnObjectsNotOwnedByGroup`, …); OK sends
the return and the notice, and every answer drops the highlight. A class is
open when the parcel holds some of it and the agent may return it: on its
own land only while the land is leased, on a group's with the group's return
power for the class (`LAND_RETURN_GROUP_OWNED`, `LAND_RETURN_GROUP_SET`,
`LAND_RETURN_NON_GROUP`), and as a god anywhere. An owner picked in the
owner list is highlighted (`RT_LIST`), and **Return objects…** returns that
owner's objects; a double-click opens the owner's profile. The autoreturn
field sends a changed time on Enter or when focus leaves it. The highlight is
drawn whether or not the Build tool is open, and is dropped when the window
closes. After a return the viewer asks for the owner tally again; it re-sends
the grid's own last record rather than the window's draft, as the reference
re-sends the parcel, so a half-made edit does not go out with a return. The
window asks for the parcel's record each time it opens, as the reference
does, since a grid pushes no record for a rez or a return.

## Transactions

Land changing hands: a purchase, a sale to a named buyer, an access pass, a
deed to a group, an abandonment and a reclaim. Measured on 2026-10-17 by the
census `land-transactions`, two avatars a run: **A** owns the plot, **B** is
another resident. On OpenSim A is the estate owner and the plot is a 32 m
corner it divides off the Default Region; every leg is run. On aditi the test
avatars own no land and cannot get any (`gridspec-aditi-test-land`): every
parcel for sale lies in a Linden test region they may not enter but one, and
there the grid's land helper refuses the purchase. So on Second Life B stands
on somebody else's parcel at the build location (a group's sandbox, not for
sale) and only the refusals and the helper are measured. Naming a parcel A
owns as `land_parcel` in `fixtures.aditi.toml` runs the rest.

### Refusals and passes

| B asks to | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| buy land not for sale | refused: alert "Unable to buy, this parcel is not for sale." and the overlay re-sent | refused, nothing said | as its grid |
| abandon land it does not hold | refused, nothing said | refused, nothing said | both |
| deed land it does not hold | refused: alert "Unable to deed parcel to group." | refused, nothing said | as its grid |
| reclaim land as a resident | refused, nothing said | refused, nothing said | both |
| buy a pass to land that names a pass price but has the pass list off | **sold**: alert "You purchased a pass." and a balance reply, type `5006` (`LandPassSale`), L$ 10 from B to the parcel's group, "You paid Public Sandbox Group  L$10 for a land access pass." | refused, nothing said | as its grid: the pass price paid to the parcel's owner (to nobody, for a group's), and the reply naming a group with the space a missing last name leaves |
| a second pass while the first has time left | sold again (aditi's sandbox, twice in an hour) | refused: agent alert "/You already have a pass valid for 59.87 minutes" | `FakeOpensim` the same |

A refused purchase on Second Life also re-sends the overlay, and the alerts
are `AlertMessage`s. OpenSim's pass refusal is an `AgentAlertMessage`: OpenSim
puts `/` before the text of every non-modal one, which the reference reads as
"show as a system message" and strips. This viewer shows the text without the
slash since 2026-10-17.

On OpenSim a pass is sold only by a parcel with the pass list on
(`ClientParcelBuyPass`). It writes B onto the allow list as an `AL_ACCESS`
entry that expires after the pass's hours, and is refused once a held pass has
more than a quarter of its time left. The local OpenSim's money module charges
nothing and sends no balance reply.

### The economy helper

Before a purchase the reference viewer asks the grid's helper
(`landtool.php`, `preflightBuyLandPrep`) what it needs, with the region's
billable factor times the parcel's area. The helper is found in the
reference's order: a region's `currency-base-uri`, then `get_grid_info`, then
the built-in Second Life grids (`sl_wire::economy_helper_uri`).

| | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| where | `https://secondlife.aditi.lindenlab.com/helpers/` (built in) | the region's `currency-base-uri`, the simulator itself | its login endpoint, named as the region's `currency-base-uri` on `FakeOpensim` |
| billable factor (`RegionHandshake`) | 1 on mainland, 0 on estates | 0 | `FakeSl` 1, `FakeOpensim` 0 |
| answer | HTTP 200, `success` false: "Our billing system is currently down.  Please try again later." | `success` with `confirm`, `currency.estimatedCost`, `landuse.action`, `landuse.upgrade` and an empty `membership` | `FakeOpensim` the same (`LandHelper::SampleMoneyModule`); `FakeSl` a quote in the reference's shape, since aditi's answer is an outage and not imitated |

OpenSim writes `landuse` where the reference reads `landUse`, so the
reference never sees its land-use answer; it is `false` anyway. The reference
buys nothing on aditi's answer. With nothing to upgrade, no L$ to buy and a
`confirm` other than `password`, it skips `buyLandPrep` and sends the
`ParcelBuy` straight away.

### Sales on OpenSim

| behaviour | OpenSim | fake grid |
| --- | --- | --- |
| A sets the plot for sale (About Land) | the record pushed to every avatar in the region, A included, under `-10000` to those not on the plot | `FakeOpensim` the same; `FakeSl` to the plot's occupants and to A (Second Life unmeasured) |
| B offers less than the price | refused, nothing said | refused |
| B buys | the plot is B's, off the market, its group the group the `ParcelBuy` names; the record pushed to everyone and the overlay re-sent | the same, without the charge |
| a sale for L$ 0 to a named buyer | sold like any other | the same |
| a deed (A first sets the plot's group) | the group holds it, off the market; record and overlay to everyone | the same |
| the listing after a deed (`ParcelInfoReply`, 45 s later) | flags `0x04`: group-owned | the same, read from the live record and the parcel's `FOR_SALE` flag |
| the group's land sold to A for L$ 0 | sold; its group is now the one the buy names | the same |
| B abandons its plot | the estate owner holds it, no group, still **leased** | `FakeOpensim` the same; `FakeSl` marks it abandoned (Second Life unmeasured) |
| the estate owner reclaims it, though it already holds it | the record and the overlay to everyone, as for any reclaim (`CanReclaimParcel` asks only who reclaims) | the same |

The reference viewer's `ParcelBuy` names the buyer's **active** group even for
a personal purchase, and OpenSim makes it the bought land's group (A's buy
back came under the group A had just founded). The fake grid writes whatever
group the buy names. OpenSim writes `SalePrice` 0 after every change of hands.

None of this is measured on Second Life. Both fake-grid flavours run the
census offline: `FakeOpensim` divides its plot off the start region as the
local OpenSim does, and `FakeSl` stands both avatars on a sandbox, a group's
region-wide parcel in search with a pass at L$ 10 for 10 h
(`sl_fake_grid::fixtures::sandbox`, in a region only that flavour has), and
measures the refusals as aditi's run does. A `RemoteParcelRequest` on the fake
grid resolves a location against covers drawn from the parcels' bitmaps and
redrawn after a divide or a join, so the plot's listing is the plot's and not
that of the parcel it was cut from.

### The overlay after a sale

Each cell of the overlay (`ParcelOverlay`) carries an ownership class in its
low three bits, numbered as the reference viewer's `llparcel.h` and OpenSim's
`LandChannel` number them: public `0`, somebody else's `1`, a group's `2`, the
viewer's own `3`, for sale `4`, auction `5`. The class is chosen per viewer,
which is why every viewer is sent its own overlay after land changes hands.

OpenSim's `LandManagementModule.SendParcelOverlay`, read from source, takes the
first of these that holds:

| test | class |
| --- | --- |
| the viewer owns the parcel | own |
| a group owns it and the viewer is a member | group |
| `SalePrice` above L$ 0, and no buyer named or the viewer named | for sale |
| the owner is nil | public |
| anything else | somebody else's |

The `ForSale` flag is not read: land offered for L$ 0 draws as owned, and so
does land just bought, which keeps the price of L$ 0 the change of hands
writes. The seller's own land stays its own while it is for sale, and land
offered to one buyer is somebody else's to everybody else. The fake grid draws
both flavours by this rule. Second Life's is unmeasured, since the test avatars
own no land on aditi.

## Access

Who may enter a parcel: its **allow list** (`AL_ACCESS`) and **ban list**
(`AL_BAN`), read with `ParcelAccessListRequest` and replaced whole with
`ParcelAccessListUpdate`, and what an avatar the lists keep out meets at the
parcel's edge. Measured on 2026-10-05 by `parcel-access-list` (aditi as a
resident without land, on a group's sandbox parcel; OpenSim as the estate owner
and as a resident; both fake flavours), `parcel-ban-enforcement` (OpenSim: the
estate owner bans a second avatar that holds no estate rights) and
`parcel-ban-line` (aditi: a resident walks into somebody else's closed
parcel), and on 2026-10-28 by `ban-line-trigger` (aditi: the camera moved round
one). The UDP shapes are read from the raw messages:
`RUST_LOG=sl_proto::wire=trace` logs every inbound message, each block and
field, before the session reads anything out of it, and every message sent
(see [LLUDP transport](../comms/lludp-transport.md)).

### The lists

| behaviour | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| `ParcelAccessListReply` transport | UDP | UDP | UDP |
| a request from an agent with no rights over the parcel | answered | answered, with the entries (a banned resident reads the ban on itself) | answered, both flavours |
| the reply's `SequenceID` | 0 | 0 | the request's, which a viewer sends as 0 |
| an empty list | one block: nil id, `Time` 0, `Flags` **0** | one block: nil id, `Time` 0, `Flags` **the list's bit** | as its grid (`ParcelPolicy::empty_list_placeholder_names_its_list`) |
| an entry's `Flags` | not measured (no land) | the list's bit — `0x1` allow, `0x2` ban — whatever the update carried | what the update carried, which from this client is the list's bit |
| an entry's `Time` | not measured | the expiry as written, a Unix time; 0 for never | the same |
| a list longer than one packet | not measured | several replies under the same header: 60 entries came as 48 + 12 | split at 48, both flavours |
| a `ParcelAccessListUpdate` | not measured | not answered: no reply, no alert, no parcel pushed | the same |
| saving a non-empty list | not measured | **switches the parcel's `USE_ACCESS_LIST` / `USE_BAN_LIST` flag on**; emptying the list switches it off | `FakeOpensim` the same; `FakeSl` leaves the flags alone (`ParcelPolicy::list_update_sets_use_flag`) |
| an update from an agent with no rights | refused with a plain `AlertMessage`: "You do not have permission to update the ban list on your group land." | dropped silently | — (the fake grid enforces no land rights) |

A viewer unions the packets of a reply and empties its copy when it *asks*,
not when a packet lands; the reference does the same (`unpackAccessEntries`
inserts into a map `sendParcelAccessListRequest` cleared). In the other
direction the reference cuts a long list into **sections** of 48 entries
(`PARCEL_MAX_ENTRIES_PER_PACKET`), numbered from 1 under one transaction id,
and a simulator replaces the list with the first and appends the rest. This
client sent every entry in one message until 2026-10-05, which at Second
Life's 300-entry limit is a 7 kB datagram; it sends sections now.

OpenSim's flag side effect has teeth. Adding one resident to a parcel's allow
list **closes the parcel to everybody else** without the About Land checkbox
being touched, and nothing tells the viewer: its "anyone can visit" box stayed
ticked, and the next About Land save wrote that stale flag back and opened the
parcel again (`viewer-about-land-list-save-leaves-flags-stale`, fixed
2026-11-07). About Land now reads the parcel back after every list save,
addressed by a point inside it (OpenSim ignores the by-id request), and merges
the flags per checkbox, so the box follows even beside an unapplied tick.

`USE_ACCESS_GROUP` on its own closes nothing. The flag *admits* the parcel's
group to a parcel that `USE_ACCESS_LIST` has closed; an aditi parcel with only
the group flag let a stranger walk in, and OpenSim reads it the same way
(`LandObject.IsRestrictedFromLand`).

### At the parcel's edge

What an avatar the lists keep out meets. On OpenSim every row is
`parcel-ban-enforcement`; on Second Life `parcel-ban-line`, against a 64 m²
parcel on aditi flagged `USE_ACCESS_LIST` and `USE_ACCESS_GROUP`. A *ban* on
Second Life is not measured: it needs land to ban somebody from.

| behaviour | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| who is never kept out | not measured | the parcel's owner, estate owner and managers, administrators (`LandObject.IsBannedFromLand`) | OpenSim's, both flavours |
| the refusal | `AlertMessage` naming a notification: `NOTIFY: Cannot enter parcel: not a group member` | `AlertMessage` with the text: "You are banned from parcel" / "You do not have access to the parcel" | as its grid; `FakeSl` names the reference viewer's `banned` and `not on access list` for the unmeasured two |
| walking in | stopped at the line; stays there while it keeps walking | — (flown, below) | as its grid: `FakeSl` alerts once a contact, `FakeOpensim` puts it back as a flight |
| flying in | stopped, then **lifted** straight up — 40 m in two seconds — and let across above the line's top, about 50 m over the ground | crosses the line, is alerted and put back just outside it, again and again while it keeps flying | as its grid; a ban lifts nobody on `FakeSl`, and `FakeOpensim` puts the avatar back at every tick it comes in, faster than OpenSim's five a second |
| teleporting in | not measured | the teleport lands (`TeleportLocal` to the spot asked for); the avatar is alerted and moved out | as OpenSim, both flavours |
| banned while standing on the parcel | not measured | nothing until it moves; then alerted and put outside | as OpenSim, both flavours |
| after the ban is lifted | not measured | walks in at once | the same |
| how high the line reaches | about 50 m above the ground for an allow list (the lifted avatar crossed at 80 m over ground at 35 m; the reference viewer's `PARCEL_HEIGHT` is 50 m); a ban's is not measured — the reference draws 5000 m (`BAN_HEIGHT`) | 100 m above the ground, ban and allow list alike (`BanLineSafeHeight`, from the source, `EnforceBans`) | as its grid, `FakeSl`'s ban at 5000 m |

### The ban line

The fence a viewer draws is not a message of its own. It is an ordinary
`ParcelProperties` for the parcel the avatar may not enter — every block and
field of a normal record — under one of three **sequence ids** the reference
viewer reserves (`COLLISION_*_PARCEL_SEQ_ID`), with `SnapSelection` false and
`RequestResult` 0. Its `Bitmap` is the closed parcel's own squares, which is
where the fence goes. The client reads the three ids as
`ParcelInfo::collision()`.

| sequence id | meaning | Second Life | OpenSim |
| --- | --- | --- | --- |
| `-20000` | not in the parcel's group | sent, for a parcel flagged for both list and group | never sent: OpenSim has only the other two |
| `-30000` | banned | not measured | sent |
| `-40000` | not on the allow list | not measured | sent |

| behaviour | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| transport | event queue | event queue | event queue |
| when it is pushed | by the agent's **camera**, not its avatar: every 0.53 s for as long as part of the parcel's 50 m column is in the camera's view and within about 20 m of it (below) | on every significant movement near a parcel that keeps the avatar out, nearest parcel only (`SendOutNearestBanLine`): one or two before the avatar reaches the line, another each time it is put back | as its grid; `FakeSl` takes the half-angle as 40° and the avatar's eyes for the camera before the first `AgentUpdate` |
| off-switch | — | `ShowParcelBansLines` and `DisableParcelBans` in `[LandManagement]`; never on a tax-free estate | none |

#### What makes Second Life push it

`ban-line-trigger` (aditi, 2026-10-28) moved the camera — the `CameraCenter`
and `CameraAtAxis` of the agent's `AgentUpdate` — round a 64 m² parcel closed
by list and group, eight seconds a place, with the avatar standing 100–170 m
away. The ground under the parcel was at z 21.

| the camera | ban lines |
| --- | --- |
| at eye height, looking at the parcel, 21 m or less from its nearest square's centre (19 m from its edge) | one every 0.53 s, the first about a second after the camera got there |
| the same, 22 m out or further | none |
| straight over the parcel looking down, up to 68 m above the ground | one every 0.53 s |
| the same, 70 m up or higher | none |
| 16 m out and 10 m above the column's top (17 m from its nearest edge), looking at that edge | one every 0.53 s |
| the same place, looking down at the parcel — the edge out of view | none |
| 16 m out and 18 m above the column's top (23 m from it), either way | none |
| 4 m out, turned 75° aside / 90° aside | one every 0.53 s / none |
| 16 m out, turned 45° aside / 60° aside | one every 0.53 s / none |
| the session's default, the region's middle (128/128, z 30) | none |
| 12 m out with a draw distance (`Far`) of 8 m | one every 0.53 s |

So the test is a view of the parcel's column, from the ground to 50 m above it
(the reference viewer's `PARCEL_HEIGHT`), out to about 20 m — not the
avatar's distance, the camera's alone, and not the draw distance the agent
advertises. Nothing in `AgentUpdate` carries a field of view, so the width of
the view is the grid's own: the turns put its half-angle between about 30° and
45° to the side. Where the avatar is and what it does — standing, hovering,
falling, walking into the line — makes no difference: with the camera at the
region's middle nothing came, and with the camera beside the line it came with
the avatar 171 m away.

That explains what `parcel-ban-line` saw. Its session left the camera at the
region's middle for the whole run, so no approach brought a line; the two
arrivals that did each got four in the first two seconds, which is the
cadence above cut short. Before a new agent's first `AgentUpdate` is read the
grid has only the avatar to go by, and an avatar facing the parcel 7–12 m
away is a camera that sees it. Which way the avatars that got none were facing
was not recorded, so this part is inferred from the cadence, not measured.

A viewer therefore cannot wait for a ban line to learn that it was refused:
the alert is the refusal, and on Second Life the line comes only while the
camera looks at the parcel from close by — a camera that follows its avatar
usually does, a camera turned away does not. The reference viewer works the
same way round — a ban line that arrives is kept,
and it is the "Cannot enter parcel" alert that shows the fence for ten seconds
(`process_alert_message`, `ShowBanLines` in its collision mode).

This viewer raises Second Life's named refusals as the notifications they
name since 2026-10-05; before that it showed the raw
`NOTIFY: Cannot enter parcel: …` string. It does not draw the fence yet
(`viewer-parcel-ban-lines-on-refusal`).

### The fake grid's edge

The fake grid enforces both lists since 2026-12-08
(`sl_fake_grid::parcel_access`, each difference a row of
`imitates::AccessPolicy`). Who is kept out is OpenSim's rule on both
flavours: a ban counts where the parcel uses its ban list, an allow list
closes the parcel where it is used, the parcel's group is let in beside it
where the parcel says so, and an entry past its expiry counts for nothing;
the parcel's owner, an estate manager and an administrator are never kept
out. Neither a parcel's payment nor its age restriction is enforced, since
the fake grid's accounts hold both.

On the Second-Life-flavoured grid the line is a wall the avatar's
controller meets (`parcel_access::Fence`): a walk stops at it, a flight is
stopped and lifted at 20 m/s until it is over the line's top. On the
OpenSim-flavoured one `EnforceBans` is ported: an avatar that moves on a
parcel that keeps it out is put back where it was last allowed, or — where
that was on the parcel — at the point `GetNearestAllowedPosition` finds,
ported with its cell walk; its re-look at the spot it was put on is what
lets the next entry alert again. OpenSim looks at an avatar once it has moved
half a metre and when it comes onto another parcel; the fake grid looks at
every tick that moves it while it stands where it may not, so no update ever
shows it there, and a ban bites an avatar standing still only once it moves.
An avatar already on a parcel that keeps it out — teleported there, banned
where it stands — is put out the same way on both flavours, which on Second
Life is unmeasured.

`parcel-ban-enforcement` runs offline on the OpenSim flavour, as an estate
manager bans a resident as the estate owner does on the live grid; Second
Life's side of it needs land the test avatars hold, so the Second-Life
flavour has nothing to hold it to. `parcel-ban-line` runs offline on both,
in a region its fixtures name (`Fake Region Closed`,
`fixtures::closed_parcel`) whose 64 m² parcel is closed by its allow list —
and by its group on the Second Life flavour, as the aditi parcel was — and
walked into by the secondary, since the fake grid's primary is an estate
manager. `ban-line-trigger` stays live only; the camera test is held to its
table by the unit test `the_camera_sees_the_column_as_aditi_did`.
