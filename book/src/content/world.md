# 3D World Information

This is the heart of what a region streams to a client: the **objects** in the
scene, the **terrain** under them, the **parcels** the land is divided into, and
the **avatars** present. It is also the highest-volume traffic, so it leans
hardest on [LLUDP](../comms/lludp-transport.md) and on compact encodings.

## Objects

Everything physical in the world — prims, linked builds, trees, particle
emitters, and avatars too — is an **object**. The region announces and updates
objects with a family of messages tuned for different change rates:

- **Full object update** (`ObjectUpdate`) — the complete state: ids, the parent
  link, the *pcode* (primitive / avatar / grass / tree / particle), the
  transform (position, velocity, acceleration, rotation, angular velocity), the
  shape, the texture entry (per-face textures and colours), and extra parameters
  (flexi, light, sculpt, reflection probe, …). Sent when an object first appears
  or changes substantially.
- **Compressed object update** (`ObjectUpdateCompressed`) — the same information
  in a packed binary block, for efficiency.
- **Terse object update** (`ImprovedTerseObjectUpdate`) — *motion only*: just
  the changing position/velocity/rotation, no shape or textures. This is the
  high-frequency path that keeps moving things smooth.
- **Cached object update** (`ObjectUpdateCached`) — an id and a checksum, for a
  viewer to answer from its own cache or ask for in full with
  `RequestMultipleObjects`.
- **Kill** (`KillObject`) — the object is gone from the viewer's view: deleted,
  or out of range. A kill of a linkset's root takes the prims under it too.

Which form each grid picks, what a viewer's handshake flags, draw distance and
camera change about it, and what a kill names are measured in
[Objects](../gridspec/objects.md).

Each update carries a **local id** (a per-region handle, compact and reused) as
well as the object's **full id** (its global UUID). Real-time traffic refers to
objects by local id; persistent references use the full id.

A local id is only meaningful *within the one circuit* it was learned on: the
scene cache is partitioned per circuit, the simulator recycles ids as objects
come and go, and a reconnect (even to the same region) starts a fresh id space.
The caller-facing API therefore hands back and accepts a **`ScopedObjectId`** (a
`ScopedParcelId` for parcels) — the local id paired with a `CircuitId`, the
client-minted identity of that circuit instance. Build one from a cached
`Object::scoped_id()`, or from `Session::root_circuit_id()` plus a raw id; the
object/parcel `Session` methods resolve it back to the live circuit and return
`Error::UnknownCircuit` for a stale one, so an id captured in one region (or
before a reconnect) can never silently act on another. The wire codec still
carries only the bare local id — the circuit scope is a client-side concern and
is never serialized.

Extended, less-frequently-changing data — creator, full permissions, name,
description, sale info — comes separately as **object properties**, requested on
demand by selecting the object. What each grid's record holds, what else a
select brings and who is told when a record changes are measured in
[Objects § Properties](../gridspec/objects.md#properties).

A child names its parent only by local id, and nothing guarantees the parent's
update arrived first — or at all. The reference viewer files such a child as an
**orphan** and waits for the parent to turn up. `Session` asks for it outright
(`RequestMultipleObjects`) the first time a child names a parent it has never
seen, then again from its timer loop on a doubling interval (a minute, up to
ten) for as long as some tracked child still names it. The re-asks cannot wait
for the child to update again: a worn shoe stands still, and its whole outfit
linkset stays invisible until its root arrives.

Object updates also carry a **time dilation** value: when a region is overloaded
it runs physics slower than real time, and the dilation lets the client
interpolate correctly.

### Object animations

An **animated-mesh** (animesh) object can play skeletal animations of its own,
driven by `llStartObjectAnimation`. The simulator pushes the object's current
animation set as `Event::ObjectAnimation { object_id, animations }`, the object
analogue of an avatar's [`AvatarAnimation`](#avatars-in-the-region). Like that
event, the list is the *complete* authoritative set now playing — an animation
that stops simply drops out of a later update — not a delta. Each
`ObjectPlayingAnimation` pairs the animation's `anim_id` (an `AnimationKey`)
with its `sequence_id`.

**An animesh is an object, not an avatar — but the reference viewer models it
as one.** To animate a rigged mesh it spawns an `LLControlAvatar`, a subclass
of `LLVOAvatar` whose own documentation calls it "a control av (no associated
user)". Two consequences that cost an afternoon to rediscover:

- It appears in `LLCharacter::sInstances` alongside real avatars. Anything
  walking that list to count or describe the avatars present — a scene dump for
  cross-viewer comparison, say — reports a region with one resident and one
  rezzed animesh as holding two avatars unless it filters on
  `LLVOAvatar::isControlAvatar()`.
- **Its id is minted by the viewer, not the grid.**
  `LLControlAvatar::createControlAvatar` goes through
  `gObjectList.createObjectViewer`, so the puppet's UUID is local and bears no
  relation to the animesh object's id. The viewer nonetheless asks
  `GetDisplayNames` about it, and *no* grid can answer: the id did not exist
  until the viewer invented it. A `bad_ids` reply is the correct answer, not a
  missing fixture — worth knowing before filing it as a grid bug, which is
  exactly the mistake this note exists to prevent. The visible name tag comes
  from the object's name, not from the avatar name cache, so nothing is lost.

A **rigged** mesh (one with a skin block) is not skinned just for having one.
The reference skins a face only when its object is worn or part of an animated
object (`!is_animated && skinInfo && isAttachment()`, or a playing control
avatar); a rigged mesh standing in the world — rezzed from inventory, a vendor
display — draws as the static mesh its vertices describe, at the object's
scale. The viewer decides by walking the linkset up: an animated object, an
attachment or an avatar binds it; an ordinary root leaves it static; a link that
has not arrived decides nothing, because a worn attachment whose root was lost
looks exactly like that.

### Editing objects

A client with build rights reshapes a prim by sending edit messages that target
it by [`ScopedObjectId`](#objects). Three rewrite the parts of an object that a
full update carries:

- `Command::SetObjectShape { local_id, shape }` sets the path/profile geometry —
  the quantized `PrimShapeParams` that an `ObjectUpdate` decodes to.
- `Command::SetObjectImage { local_id, media_url, texture_entry }` sets the
  per-face textures and colours (a `TextureEntry`), plus the legacy parcel-media
  URL (`None` for none).
- `Command::SetObjectExtraParams { local_id, params }` sets the *complete*
  extra-parameter state (flexi, light, sculpt, …). It is wholesale: any subtype
  **absent** from `params` is cleared, so `ObjectExtraParams::default()` strips
  every extra parameter from the prim.

These join the other object-edit commands (material, flags, group, …). A
grid answers most of them by pushing the changed object's `ObjectUpdate`,
but not all and not always in full: a move and a turn come back terse,
OpenSim says nothing of a click action, and either grid may keep something
other than what was sent — see
[Grid Behaviour → Building](../gridspec/building.md#editing).

`Command::LinkObjects` (`ObjectLink`, the first id the root) and
`Command::DelinkObjects` (`ObjectDelink`) are answered the same way: every
prim of a set that changed comes again, with the parent it now has. Where
the prims of a set are numbered, which of them becomes the root when a
root is delinked alone, and the links a grid refuses — too far apart, too
many, not the owner's to modify — are in
[Grid Behaviour → Building](../gridspec/building.md#linking).

A touch is `Command::GrabObject` at the press and `Command::DegrabObject`
at the release, with `Command::GrabObjectUpdate` between them
(`Command::TouchObject` sends the first and the last at once). No grid
answers them. What a script is handed for each, on which grid a held
button raises `touch` events by itself, and what the same messages do to a
prim with no script — its owner's update moves it — are in
[Grid Behaviour → Building](../gridspec/building.md#touch-and-grab).

Ownership follows the same shape: `Command::SetObjectGroup` sets the group an
object is *set to* (`ObjectGroup`), and `Command::DeedObjectsToGroup` then
**deeds** it — an `ObjectOwner` with a nil owner and no god-override, after
which the group owns the object (`Session::deed_objects_to_group`;
irreversible for a plain resident, and the object must be set to that group
first).

## The region handshake

When a [circuit](../comms/circuits.md) to a region comes up, the region
introduces itself with a **`RegionHandshake`** carrying its *identity*: name,
region flags, maturity rating, product type, owner, water height, billing
factor, and whether you are an estate manager there. The client replies with
`RegionHandshakeReply`, whose `Flags` say what it holds in its object cache and
whether it understands an appearance message about its own avatar
(`RegionHandshakeReplyFlags`), after which the scene/terrain stream begins.
Richer, updatable region settings (`RegionInfo`) can be requested afterward.

The descriptive and configuration data of a region — its identity, agent
limits, estate, and sky/water environment — is covered on its own in
[Region & Estate Information](region.md); this chapter is about the live scene.

## Terrain

The ground is a heightfield, delivered as compressed **terrain patches** — small
square tiles of height data encoded with a frequency transform. The client
assembles patches into the region's terrain and re-applies updates as the land
is edited. There are also terrain *texture/material* layers describing how the
heightfield is painted.

The wind is sent in the same encoding, as two patches over the whole region:
its east-west component and then its north-south one, which the session pairs
into one `Event::RegionWind`. A viewer hears it as the rushing air of flight.
How each grid cuts the ground into messages, the order it sends it in and how
often the wind comes are measured in
[Terrain, wind and clouds](../gridspec/terrain.md).

## Parcels

A region's land is subdivided into **parcels**, each with its own ownership,
rules, and media. A parcel's data includes its geometry (an axis-aligned
bounding box and an ownership bitmap over the region grid), ownership (owner,
group, group owned, status — leased / pending / abandoned), prim limits, dwell,
access lists, and [media](sound-media.md) settings. How each grid answers the
access-list messages, and what an avatar the lists keep out meets at the
parcel's edge, is measured in
[Grid Behaviour → Land](../gridspec/land.md#access).

A protocol subtlety: while there are UDP messages for parcels, the **rich parcel
data (`ParcelProperties`) is delivered through the
[event queue](../comms/caps.md#the-event-queue-eventqueueget)**, not over UDP.
A client requests it (`Command::RequestParcelProperties`) and receives
`Event::ParcelProperties` from the event-queue side. Overlay info (the colored
parcel grid) and dwell come back separately.

### Parcel management

Beyond reading a parcel, a client with land rights can **manage** it over UDP:

- **edit** its settings (`Command::UpdateParcel`), **buy** / **deed** /
  **reclaim** / **release** it, and edit its **access** and **ban** lists,
- **join** several owned, leased parcels inside a metre rectangle into one
  (`Command::JoinParcels`) or **divide** a rectangle out of a parcel into a new
  one (`Command::DivideParcel`),
- list **who owns objects** on the parcel
  (`Command::RequestParcelObjectOwners` → `Event::ParcelObjectOwners`, one row
  per owner with a count, an online flag and — over the event queue only — the
  owner's most recent rez time). The reply names no parcel, so the event
  carries the circuit it arrived on and whether it is the whole tally (the
  event-queue form, one document) or one packet of a tally a simulator may
  split; a consumer asking about several parcels keeps one question outstanding
  per circuit,
  and **return** or **disable** those objects
  (`Command::ReturnParcelObjects` / `Command::DisableParcelObjects`, scoped by
  owner/group/other or an explicit id list),
- and **buy a temporary access pass** to a restricted parcel
  (`Command::BuyParcelPass`).

What each grid refuses, says and charges when land changes hands is in
[Grid Behaviour → Land](../gridspec/land.md#transactions).

The places/search panels identify a parcel by a grid-wide **parcel id** rather
than a region-local id. A client resolves that id from a region location through
the `RemoteParcelRequest` capability (`Command::RequestRemoteParcelId` →
`Event::RemoteParcelId`), then fetches the parcel's basic listing — name,
description, area, owner, sale price, dwell, global position —
over UDP (`Command::RequestParcelInfo` → `Event::ParcelDetails`). This is
distinct from the rich `ParcelProperties` above: it is the condensed, by-id form
the search results show.

The listing's flags byte is a packing of its own (`ParcelListingFlags`): the
region's rating, whether a group owns the parcel, and whether it is for sale.
Its sale-price field is filled either way, so `ParcelDetails::sale_price` is
`Some` only when the for-sale bit is set. What each grid puts in the byte is in
[Grid Behaviour → Land](../gridspec/land.md#parcel-info).

## Avatars in the region

Other avatars are simply objects with the **avatar** pcode, so they arrive
through the same object-update stream and move via terse updates. Layered on
top:

- **appearance** — the baked textures and worn items that determine how an
  avatar looks (`Event::AvatarAppearance`; see the [Appearance](appearance.md)
  chapter),
- **animations** — which animations an avatar is currently playing
  (`Event::AvatarAnimation`),
- and the usual name/identity data.

### Sitting on objects

Sitting is a three-message handshake. The client asks with `AgentRequestSit`
(the target object and the clicked offset); the simulator answers with an
`AvatarSitResponse` carrying the **sit transform** — the seat position and
rotation relative to the object, the scripted-camera eye/focus offsets, a
force-mouselook flag, and whether the viewer should autopilot into range
first; the client completes with `AgentSit`. The result surfaces as
`Event::SitResult`, and `Session::seat` reports the current seat.

The request goes to the simulator of the region the **object** is in, which is
not always the agent's own: the reference sends it with
`object->getRegion()->sendReliableMessage()`. A neighbour region refuses it,
because a child agent cannot sit, and the refusal is an ordinary `AlertMessage`
(surfaced as `Event::AlertMessage`). Second Life names it `SitFailNotSameRegion`
("Try moving closer"); OpenSim sends the same words with no name. Second Life's
other refusals (`SitFailCantMove`, `CantSitNoRoom`, …) are named alerts too. A
refusal ends the pending sit at once. Only a request nothing answers at all
runs into the sit timeout, which reports it as
`Diagnostic::ExpectedReplyMissing`.

Neither live grid waits for the `AgentSit`, both set the autopilot flag on
every response, and they disagree about what the response's seat position
means and about where standing up leaves the avatar: the measurements are
in [Grid Behaviour → Movement](../gridspec/movement.md#sitting). OpenSim's
own refusals of a seat in the agent's region carry no name; the session
knows the two by their wording and ends the pending sit on them too.

Standing up is not a message at all: one `AgentUpdate` with the transient
`STAND_UP` control flag (`Session::stand`). Sitting on the ground is likewise
just the `SIT_ON_GROUND` control flag (`Session::sit_on_ground`) — a pure
animation state with no object involved.

A third transient flag ends a movement state. After a hard landing
(`standup`), and around a jump (`pre_jump`, `land`, `medium_land`), a
Second Life simulator waits for the viewer to report that the animation
has finished playing — `FINISH_ANIM` (`Session::finish_animation`). Only
the viewer can know when that is, because only it plays the motion. The
Bevy viewer raises it when its own copy of the motion runs out, beside the
`AgentAnimation` stop the reference sends for every self-terminating
motion. OpenSim ends those states on its own timer and ignores the flag.

What each grid does with the controls themselves — how fast a walk, a run
and a flight are, how often the avatar is reported back, and exactly which
of those states Second Life holds an avatar in — is measured in
[Grid Behaviour → Movement](../gridspec/movement.md).

On the server side `SimSession` mirrors the machine: `AgentRequestSit`
decodes as `ServerEvent::SitRequested`, the driver answers with
`send_avatar_sit_response` (a `SitTransform`), the completing `AgentSit`
surfaces as `ServerEvent::SitConfirmed` (marking the agent seated —
`SimSession::seated_on`), and the stand-up control flag folds into
`ServerEvent::StoodUp`. The loopback proof is `object_sit_flow_round_trips`
in `sl-proto/tests/sim_session.rs`.

## The world map

The world map is assembled from three separate queries, all sent to the current
region's circuit and answered over UDP:

- **Map blocks** — `Command::RequestMapBlocks` (a grid-coordinate rectangle
  and the request's `MapRequestFlags`) or `RequestMapByName` (search by name)
  ask for the per-region details: name, grid coordinates and maturity. Each
  region arrives as an `Event::MapBlock`, and each reply whole as an
  `Event::MapBlockBatch` — the flags it echoed and every entry, the ones
  that are not regions included: a cell reported empty
  (`MapRequestFlags::RETURN_NULL_SIMS`), and the entry at cell `(0, 0)` that
  ends a name search (`MapBlockRecord::kind`).
- **Map items** — `Command::RequestMapItems` asks for a map overlay of a given
  kind (avatar "green dots", telehubs, land for sale, events). They arrive as an
  `Event::MapItems` carrying global-coordinate `MapItem`s and the reply's
  flags.
- **Map layers** — `Command::RequestMapLayer` asks for the zoomed-out image
  tiles: each `MapLayer` (in the resulting `Event::MapLayers`) gives a texture
  and the inclusive grid rectangle (`left..=right` by `bottom..=top`) it covers.
  Second Life answers with no layers at all — its map is the HTTP tiles
  below — and OpenSim with one covering the whole grid.

The two grids answer all of these differently — how large a rectangle may
be, which empty cells are reported, what a search matches, whether an item
request is about a region or the whole grid: see
[Grid Behaviour → World map](../gridspec/world-map.md).

Modern grids additionally serve the zoomed-out imagery over plain HTTP: a
**map-tile service** hosting `map-<zoom>-<x>-<y>-objects.jpg` files (zoom
1–8; a zoom-`n` tile spans `2^(n-1)` regions per edge, its `x`/`y` snapped to
that span). The service's base URL is announced as `map-server-url` — in the
login response (OpenSim sends it whenever its `MapTileURL` is configured,
which the standalone default does) and/or in a region's `SimulatorFeatures`
`OpenSimExtras`; Second Life's main grid serves the same naming from its
public CDN. A viewer that fetches these tiles only needs the UDP map-layer
query as a legacy fallback.

## Reporting abuse & filing postcards

Two outbound, fire-and-forget viewer actions reach the grid here:

- **Abuse / bug reports** — the "Report Abuse" floater gathers a complaint
  (the abuser, the offending object, a summary and free-text details, a
  snapshot, and the region the abuse happened in) and sends it. Second Life
  prefers the `SendUserReport` capability (`Command::SendAbuseReportViaCaps`, an
  LLSD POST), falling back to the legacy `UserReport` UDP message
  (`Command::SendAbuseReport`); OpenSim implements only the UDP path. Either way
  there is no reply. When `SendAbuseReportViaCaps` carries a `screenshot` and
  the region offers the `SendUserReportWithScreenshot` capability, the runtime
  first uploads the snapshot over that cap's two-step uploader (the same
  `{ state, uploader, … }` flow as `NewFileAgentInventory`), fills the report's
  `screenshot_id` with the new texture asset id, and completes the report
  referencing it — mirroring the viewer's `sendReportViaCaps`. With no
  screenshot (or on a grid without the cap) the plain `SendUserReport` POST is
  used.
- **Postcards** — `Command::SendPostcardViaCaps` sends a card and its snapshot
  (a JPEG) over the `SendPostcard` capability, the only road the reference
  viewer takes, and answers `Event::PostcardSent` or `Event::PostcardFailed`;
  a region without the capability — every OpenSim region — fails it at once.
  `Command::SendPostcard` is the older UDP message naming a snapshot already
  uploaded as an asset, fire-and-forget, which OpenSim ignores. What the
  capability answers is in
  [Grid Behaviour: Assets](../gridspec/assets.md#sendpostcard).

## Simulator notifications

Beyond world geometry, the simulator pushes a handful of receive-only
notifications a viewer surfaces directly to the user or its HUD:

- **Alerts** — a general `AlertMessage` carries an already-localized string to
  show the user, optionally with structured `AlertInfo` keys (a message key the
  viewer looks up in its `alerts.xml` for localization, plus substitution
  parameters) and the agents the alert targets. An `AgentAlertMessage` is the
  same thing addressed to one specific agent, with a `modal` flag asking the
  viewer to block on a dialog.
- **Mean collisions** — a `MeanCollisionAlert` reports avatar-on-avatar
  collisions (the data behind the viewer's "Bumps, Pushes & Hits" panel): for
  each, the victim, the perpetrator, when it happened, the magnitude, and how it
  occurred (a bump, an `llPushObject`, or a dragged/scripted/physical object).
- **Health** — a `HealthMessage` reports the agent's current health in a
  damage-enabled region (`100.0` is full; `0.0` sends the agent home).
- **Camera constraint** — a `CameraConstraint` hands the viewer a collision
  plane `[nx, ny, nz, d]` so it can keep the third-person camera from clipping
  into an obstruction.
- **Viewer freeze** — a `ViewerFrozenMessage` carries a single boolean telling
  the viewer it has been frozen (`true`) or thawed (`false`) by an estate
  manager or parcel owner (the estate-tools freeze, the parcel "freeze"
  option, or `llFreezeAvatar`). The freeze is enforced **server-side**: the
  simulator stops processing the agent's movement input, so walking, flying,
  turning, and in-world interaction are all suppressed until it thaws (the
  reference viewer's handler is a no-op — the message is purely informational,
  letting the viewer show the user why their controls stopped responding).
  Teleporting is **not** blocked: a teleport request is a separate message path
  the freeze does not gate, so teleporting away (or relogging) is the usual way
  out of a freeze, which is region-local.

None of these has a reply; the client just acts on them.

---

> **In this codebase**
>
> - Object-update codecs are in `sl-proto/src/object_update/` (`full.rs`,
>   `compressed.rs`, `terse.rs`); the `Object`, `ObjectMotion`,
>   `ObjectProperties`, `TextureEntry`, and extra-parameter types are in
>   `sl-proto/src/types/object.rs` (extra params in
>   `sl-proto/src/extra_params.rs`, particles in `sl-proto/src/particles.rs`).
>   Events: `ObjectAdded`, `ObjectUpdated`, `ObjectRemoved`, `ObjectProperties`,
>   `TimeDilation`, and per message `ObjectStreamBatch` (its form and the
>   objects it named). `Command::SetInterestListMode` switches Second Life's
>   interest list (`Event::InterestListMode` is the answer). Animesh animation
>   pushes are `Event::ObjectAnimation { object_id, animations }` carrying
>   `ObjectPlayingAnimation` (`anim_id` / `sequence_id`); the sim-side inverse
>   is `SimSession::send_object_animation`.
> - Object editing: `Command::SetObjectShape` / `SetObjectImage` /
>   `SetObjectExtraParams` have `Session` helpers `set_object_shape` /
>   `set_object_image` / `set_object_extra_params`
>   (`sl-proto/src/session/methods.rs`), reusing the inbound `PrimShapeParams` /
>   `TextureEntry` / `ObjectExtraParams` domain types. The simulator decodes
>   them into `ServerEvent::ObjectShapeSet` / `ObjectImageSet` /
>   `ObjectExtraParamsSet` (`sl-proto/src/sim_session.rs`); REPL tokens
>   `set_object_shape` / `set_object_image` / `set_object_extra_params`.
> - The region handshake yields `Event::RegionHandshakeComplete` then
>   `Event::RegionInfoHandshake(RegionIdentity)`
>   (`sl-proto/src/types/region.rs`); `Command::RequestRegionInfo` fetches
>   updatable settings (`RegionInfoUpdate`).
> - Terrain is `sl-proto/src/terrain.rs` (`TerrainPatch`, `encode_layer`),
>   surfaced as `Event::TerrainPatch` per patch and, per message with its
>   headers, as `Event::TerrainLayerBatch`. A simulator sends a region's
>   ground with `SimSession::send_terrain` (a `TerrainStream`: where it is
>   sent outwards from, where a message is cut, how a patch is written) and
>   its wind on a timer with `set_wind_feed`.
> - Parcels are `sl-proto/src/types/parcel.rs` (`ParcelInfo`, `ParcelStatus`,
>   `ParcelCategory`, `LandingType`, plus the by-id `ParcelDetails` and
>   per-owner `ParcelObjectOwner`); request via
>   `Command::RequestParcelProperties`, receive `Event::ParcelProperties` /
>   `ParcelOverlay` / `ParcelDwell`. Overlay chunks are tagged with their
>   source circuit's region (`ParcelOverlayInfo::region_handle`) — the same
>   stream arrives on the root and neighbour child circuits, so a consumer
>   (the minimap) can assemble one grid per region. That assembly, and when a
>   held grid stops being true, is `sl-client-common`'s
>   `ParcelOverlays::apply`, which the Bevy runtime folds into its
>   `SlParcelOverlay` resource and a tokio consumer folds the forwarded events
>   through itself. The agent's own parcel, fly permission and seat are one
>   `AgentParcel` snapshot, the Bevy `SlAgentParcel` resource or the tokio
>   `Client::set_agent_parcel_reporter` channel.
> - Parcel management (`JoinParcels`, `DivideParcel`,
>   `RequestParcelObjectOwners`, `BuyParcelPass`, `DisableParcelObjects`,
>   `RequestParcelInfo`) maps to the UDP encoders in
>   `sl-proto/src/session/circuit.rs`; the simulator side decodes each into a
>   `ServerEvent` and answers `RequestParcelObjectOwners` / `RequestParcelInfo`
>   with `SimSession::send_parcel_object_owners_reply` /
>   `send_parcel_info_reply`. `ParcelObjectOwnersReply` is `UDPDeprecated`:
>   Second Life answers it on the event queue
>   (`SimSession::enqueue_parcel_object_owners_reply`, decoded by the client's
>   `handle_caps_event`), while OpenSim still sends the UDP message, so the
>   client takes both ([Land](../gridspec/land.md)).
> - `RequestRemoteParcelId` posts the `RemoteParcelRequest` capability
>   (`sl-wire/src/remote_parcel.rs`), decoded into `Event::RemoteParcelId`.
> - The world map's three queries are `Command::RequestMapBlocks` /
>   `RequestMapByName` (→ `Event::MapBlock`, `MapRegionInfo`, and
>   `Event::MapBlockBatch`, `MapBlockBatch`/`MapBlockRecord`),
>   `RequestMapItems` (→ `Event::MapItems`, `MapItem`/`MapItemType`), and
>   `RequestMapLayer` (→ `Event::MapLayers`, `MapLayer`) — types in
>   `sl-proto/src/types/map.rs`, UDP encoders in
>   `sl-proto/src/session/circuit.rs`. The simulator side decodes the four
>   request messages into `ServerEvent::MapBlockRequested` /
>   `MapNameRequested` / `MapItemRequested` / `MapLayerRequested` (carrying the
>   requested rectangle / name / item type / region handle, plus the map-layer
>   flags) and answers with `SimSession::send_map_block_reply` (regions) or
>   `send_map_block_batch` (any entries, as the live grids send them) /
>   `send_map_item_reply` / `send_map_layer_reply`.
> - The map-tile service base URL from login is
>   `LoginSuccess::map_server_url` (`sl-wire/src/login.rs`), kept on the
>   session as `Session::map_server_url()` and mirrored into the Bevy
>   viewer's `SlIdentity`; the `SimulatorFeatures` variant is
>   `OpenSimExtras::map_server_url` (`sl-wire/src/sim_features.rs`). The Bevy
>   viewer's world-map floater (`sl-client-bevy-viewer/src/world_map.rs`)
>   fetches and caches the tiles through the sibling `sl-map-tools`
>   workspace's `sl-map-apis` `MapTileCache`.
> - Abuse reports use `sl-wire/src/abuse_report.rs` (`AbuseReport`,
>   `AbuseReportType`): `Command::SendAbuseReport` encodes the `UserReport` UDP
>   message; `Command::SendAbuseReportViaCaps { report, screenshot }` posts the
>   `SendUserReport` capability (`build_send_user_report`), or — when
>   `screenshot` is present and the region offers `SendUserReportWithScreenshot`
>   (`CAP_SEND_USER_REPORT_WITH_SCREENSHOT`) — runs that cap's two-step uploader
>   (`run_report_screenshot_upload`) to attach the snapshot first. The simulator
>   decodes the UDP form into `ServerEvent::AbuseReportReceived`.
> - Postcards are `sl-proto/src/types/report.rs` (`Postcard`):
>   `Command::SendPostcard` encodes the `SendPostcard` UDP message, decoded on
>   the simulator side into `ServerEvent::PostcardReceived`.
> - Simulator notifications are receive-only: `AlertMessage`,
>   `AgentAlertMessage`, `MeanCollisionAlert`, `HealthMessage`,
>   `CameraConstraint`, and `ViewerFrozenMessage` decode into the same-named
>   `Event`s (`ViewerFrozenMessage` → `Event::ViewerFrozen { frozen }`; the
>   `AlertInfo` type is in `sl-proto/src/types/script.rs`; `MeanCollision` /
>   `MeanCollisionType` in `sl-proto/src/types/alert.rs`). The simulator side
>   emits them with `SimSession::send_alert_message`,
>   `send_agent_alert_message`, `send_mean_collision_alert`,
>   `send_health_message`, `send_camera_constraint`, and `send_viewer_frozen`.
