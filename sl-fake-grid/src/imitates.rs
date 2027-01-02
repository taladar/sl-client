//! Which live grid this one is imitating.
//!
//! The fake grid exists to fail a viewer the way a real grid would, and there
//! are two real grids that do not agree. Where they differ, one of them has to
//! be picked — and picking it per behaviour, as this crate did until
//! [`ImitatedGrid`] existed, produces a grid that is nobody: a stock fake grid
//! announced `platform: OpenSim`, kept every login field like OpenSim, and
//! withheld a taken object's asset like Second Life, all at once. A viewer
//! passing against that has not been tested against anything.
//!
//! So the grid names the live one it is being, once
//! ([`FakeGridBuilder::imitates`](crate::FakeGridBuilder::imitates)), and every
//! divergent behaviour takes its default from that. A test that wants one
//! deviation still sets that one knob directly; the flavour is what the knob
//! falls back to, not a lock.
//!
//! # What the flavour decides today
//!
//! | behaviour | Second Life | OpenSim |
//! | --- | --- | --- |
//! | a taken object's asset ([`ObjectAssetPolicy`]) | withheld: nil id, an unfetchable Linden-text body | served: minted id, a `<SceneObjectGroup>` XML body under it |
//! | the login response's `options` list ([`honor_options`](crate::FakeGridBuilder::honor_options)) | honoured: the response is trimmed to what was asked for | ignored: every field is sent |
//! | the `OpenSimExtras` block in `SimulatorFeatures` ([`advertises_open_sim_extras`](ImitatedGrid::advertises_open_sim_extras)) | absent | sent, carrying the grid's map-tile and currency-helper URLs |
//! | the script syntax, `LSLSyntaxId` and the `LSLSyntax` capability ([`lsl_syntax`](ImitatedGrid::lsl_syntax)) | Linden's document as aditi served it on 2026-10-26, with its id and `LSLSyntaxVersion` `0.6.12` | `bin/ScriptSyntax.xml` trimmed and joined as OpenSim serves it, with the id on its first line and no version |
//! | the rest of `SimulatorFeatures` ([`stock_simulator_features`](ImitatedGrid::stock_simulator_features)) | 29 keys: the PBR, mirror and pathfinding switches, the estate and group limits, the dead-reckoning pair, the host's name, a 2048 px texture limit, four material requests a second | 14 keys and the 24 of `OpenSimExtras`: the grid's name and limits, the simulator's frame rate, `ExportSupported` as a string; five empty `menus`; no texture limit, three material requests a second |
//! | the spatial-voice backend ([`VoiceBackend`]) | WebRTC, named two ways: `SimulatorFeatures.VoiceServerType` and the `RequiredVoiceVersion` push — **not** the login `voice-config`, which aditi does not send even when asked (2026-10-04) | none: a stock region loads no voice module, and nothing is advertised |
//! | how the `AttachmentResources` answer is labelled ([`attachment_resources_label`](ImitatedGrid::attachment_resources_label)) | `application/llsd+xml` | `text/html;charset=UTF-8`: the handler states none, and the HTTP server's default stands |
//! | an `AgentWearablesRequest` ([`wearables_reply`](ImitatedGrid::wearables_reply)) | four fixed placeholder items, wearable types 1 to 4, each naming a fixed asset, whatever is worn: the outfit is the Current Outfit Folder's | the outfit the simulator holds, which the last `AgentIsNowWearing` set |
//! | how an AIS3 answer states a link's target | `linked_id`, with no `asset_id` | no AIS3 |
//! | the shape of a folder or item fetch answer ([`inventory_dialect`](ImitatedGrid::inventory_dialect)) | the entry names the asking agent as a string; a sub-folder adds `agent_id` and states its ids as strings; an item states every id as a string, adds `agent_id` and an empty `metadata` and has no `is_owner_group` | the entry names the agent as a UUID; ids typed as UUIDs; an item has no `last_owner_id` |
//! | a script's asset id, wherever an item is listed to a viewer ([`inventory_dialect`](ImitatedGrid::inventory_dialect)) | nil, even to its owner with full permissions: a task listing (`Xfer` file and capability), a folder or item fetch, AIS3, `UpdateCreateInventoryItem`, `BulkUpdateInventory`; a script is read by its item, which the grid resolves itself | listed |
//! | a folder the agent's folder fetch does not hold ([`inventory_dialect`](ImitatedGrid::inventory_dialect)) | an empty entry at version 0 the agent owns, a Library folder included | the same, but a Library folder is listed |
//! | what a UDP `RemoveInventoryFolder` does to the parent's version ([`inventory_dialect`](ImitatedGrid::inventory_dialect)) | steps it | leaves it |
//! | a UDP `FetchInventory` ([`inventory_dialect`](ImitatedGrid::inventory_dialect)) | not answered | a `FetchInventoryReply` for the agent's own items; a Library item is left out, since the inventory service OpenSim reads does not hold the Library |
//! | the base and owner masks of an item `CreateInventoryItem` makes ([`inventory_dialect`](ImitatedGrid::inventory_dialect)) | `0x7fffffff`; a notecard names no asset until its first save | `0x0009e000`; a notecard names an empty one |
//! | how a UDP `CopyInventoryItem` is answered ([`inventory_dialect`](ImitatedGrid::inventory_dialect)) | a `BulkUpdateInventory` over the event queue | an `UpdateCreateInventoryItem` echoing the callback id |
//! | a UDP `LinkInventoryItem` ([`inventory_dialect`](ImitatedGrid::inventory_dialect)) | refused in every folder: the `AlertMessage` "Cannot create requested inventory." | made, the Current Outfit Folder included, and handed over with an `UpdateCreateInventoryItem` |
//! | a UDP `ChangeInventoryItemFlags` ([`inventory_dialect`](ImitatedGrid::inventory_dialect)) | the item's folder steps; the flags stay | nothing: no handler |
//! | how an AIS3 change is answered | `201` for what makes something; the folder or item asked about at the top level, dressed as a `GET`; every `_` key the operation states, empty or not (a removal's `_active_gestures_removed`, `_attachments_removed`, `_wearables_removed`, `_total_items_removed`); a slam (`PUT /category/<id>/links`) and a Library folder's `COPY` served | no AIS3 |
//! | an AIS3 move: a `PATCH` of `parent_id`, or the `MOVE` method | refused (`400` "Cannot change parent_id.  Use MOVE method.", `405` "Method Not Allowed"), nothing moves | no AIS3 |
//! | how an AIS3 `GET` answer is dressed | `_base_uri` (`slcap://` and the capability), `_links` on every folder and item, the agent as `agent_id`, ids as strings, no `is_owner_group`; an unknown folder is a `404` with the service's error map | no AIS3 |
//! | the deprecated UDP inventory fetch ([`LegacyUdpInventory`]) | refused with a `FeatureDisabled` — aditi stays silent (`inventory-fetch`, 2026-10-21); see below | served out of the session's inventory tree |
//! | how a **taken** item is announced ([`InventoryAnnouncement`]) | the legacy UDP `UpdateCreateInventoryItem` | the same |
//! | how an item a capability upload **rewrote** is announced ([`UploadAnnouncements::saved`]) | the legacy UDP `UpdateCreateInventoryItem` | nothing: the capability's HTTP response is the whole answer |
//! | how an item a capability upload **created** is announced ([`UploadAnnouncements::created`]) | nothing | nothing |
//! | who composites an avatar ([`BakePolicy`]) | the grid: an `agent_appearance_service`, the central-bake protocol bit, an `AppearanceData` block on every appearance, and the `UpdateAvatarAppearance` trigger | every viewer for itself: none of those four |
//! | the baked-texture cache, `AgentCachedTexture` ([`BakePolicy::answers_cache_queries`]) | never answered | one entry per slot asked, in order: the bake an `AgentSetAppearance` of this session published under that cache id, else nil — a new login starts empty |
//! | the Current Outfit Folder's version at a login | the version the account's last session bumped it to (`IncrementCOFVersion`) | no version named |
//! | a viewer's own publish, `AgentSetAppearance` ([`BakePolicy::keeps_published_appearance`]) | ignored | kept for the cache, and shown to every other viewer as it was sent, never to the publisher |
//! | a bake request of a version the Current Outfit Folder is not at (`UpdateAvatarAppearance`) | `400`, `success` false, "Cof Version Mismatch: asked != current", `expected` the folder's version; nothing baked | no capability |
//! | an accepted bake, the same version again included | `200` with the bake's `textures`, `visual_params` and `avatar_scale`, and the agent and every other viewer sent that appearance at the version baked | no capability |
//! | the agent's bakes (the bake service, `bake_service.rs`) | the grid's own: composited from the worn outfit with the viewer's baker, each named by a hash of its inputs, a slot nothing feeds the default placeholder; a refusal dumps the outfit (`cof_raw`, `debug_cof`) | the fixture's solid bakes, by asset id |
//! | a texture the appearance service holds no bake under | `404` with an LLSD `code` 2, `"Hash mismatch: <id>"` | no service |
//! | whether an update capability's completion names the item it rewrote ([`UpdateCompletionItem`]) | omitted: `new_asset` alone, and the client uses the id it sent | echoed: `new_inventory_item` carries the rewritten item |
//! | the rest of `RegionProtocols` ([`region_protocol_bits`](ImitatedGrid::region_protocol_bits)) | nothing else claimed | bit 63, "more than 6 baked textures" |
//! | the `EconomyData` price list ([`prices`](ImitatedGrid::prices)) | measured on aditi: L$ 10 an upload, L$ 100 a group, a 20 000 LI region | its `SampleMoneyModule` defaults: most prices free, no group price stated, a 15 000 LI region |
//! | the capabilities the seed refuses ([`withheld_capabilities`](ImitatedGrid::withheld_capabilities)) | `ObjectAnimation`, `UploadBakedTexture` | 49 of ours: AIS3, the library fetches, experiences, voice, group invites, offline messages, the bake trigger, the interest-list switch, a prim's contents and a script's experience over HTTP, a material saved into a prim, the profile capabilities, the land products, the region settings write and the restart schedule |
//! | the login response's fields beyond the `options` list ([`login_fields`](ImitatedGrid::login_fields)) | no `home`, no region size; `max-agent-groups` from the account's package | `home` and the region size; `max-agent-groups` fixed at 42 |
//! | how a login is refused, and a second login of an avatar in world ([`login_refusals`](ImitatedGrid::login_refusals)) | `key` with a localisation key, its (empty) arguments and an incident id; the second login is admitted and the first session kicked | `key` with a text and nothing else; the second login is refused as `presence` and the first session kicked all the same |
//! | whether a logout is answered ([`logout_reply`](ImitatedGrid::logout_reply)) | a `LogoutReply`, always | none: the session closes with the request unanswered and unacknowledged, which is what the live grid does six times in seven |
//! | a circuit the client stops answering ([`circuit_policy`](ImitatedGrid::circuit_policy)) | an unacknowledged packet is sent four times, a second apart, and given up; a silent client is dropped after 100 s without a word | an unacknowledged packet is resent for as long as the circuit lasts; a silent client is kicked after 60 s |
//! | how an `ObjectUpdate` is put on the wire ([`CircuitPolicy::short_zero_tails`]) | zero-coded, its final run of zeros one short | as encoded |
//! | what a region says of itself on arrival ([`arrival_policy`](ImitatedGrid::arrival_policy)) | a product name, SKU and data centre; a `HealthMessage` and an `AgentStateUpdate` whose preferences are not the stored ones; two handshakes down each child circuit; `SimStats` every 2 s and the time every 10 s, with a sun direction | none of the three names; neither message; one handshake; `SimStats` every 3 s with six more statistics and the time every 2.55 s, with no sun direction |
//! | how the land helper answers ([`LandHelper`](crate::LandHelper), picked by [`EconomyConfig::for_grid`](crate::EconomyConfig::for_grid)) | from the config: requirements, a quote in cents and local currency, its token, which a `buyLandPrep` must echo — the reference's reading, not a measurement (see below) | `SampleMoneyModule`'s fixed answer: an estimate of 0 cents, an empty `membership`, `landuse` in lower case, a fixed token; a `buyLandPrep` always succeeds |
//! | the account's entitlements ([`describes_account_entitlements`](ImitatedGrid::describes_account_entitlements)) | a benefits package, its subscription name, every package's numbers, and the maturity preference | none of the four; a viewer prices uploads from the legacy `EconomyData` instead |
//! | how a teleport runs and how it is refused ([`teleport_policy`](ImitatedGrid::teleport_policy)) | `resolving` and `Sending to destination.` between the start and the finish; a refusal after the start, over the event queue, as a key with an `AlertInfo`; a cancel answered `TPCancelled`; a region above the maturity preference refused; a local teleport flagged `WITHIN_REGION` | no progress lines; a refusal before any start, over UDP, as a sentence with no alert; a cancel unanswered; no maturity check; the request's flags alone |
//! | a parcel listing's flags for an adult region ([`ParcelPolicy::adult_listing_bits`]) | the adult and the mature bit, `0x03` | the adult bit alone, `0x02` |
//! | the world map ([`map_policy`](ImitatedGrid::map_policy)) | every empty cell of a null-sims rectangle reported; a rectangle of more than 256 cells unanswered; a name search by prefix, of any length, in silence; no map layers; an absent tile refused with `403` | an empty cell reported only when asked about alone; any rectangle answered; a search anywhere in the name, of three characters or more, with an alert for a short one and for no match; one whole-grid layer; a blank tile for an absent one |
//! | how a region's ground and wind are sent ([`terrain_policy`](ImitatedGrid::terrain_policy)) | the ground outwards from where the agent stands, a message kept within 1,200 bytes, every patch transformed; the wind with the ground and then every second, unreliably, under a stride of 18 with six bits of prequantization | the ground outwards from the patch the agent is in, a message closed once past 890 bytes, a flat patch as a header alone; the wind every 13.6 s on the region's own clock, reliably, in the ground's encoding |
//! | an arriving agent's own appearance ([`BakePolicy::sends_own_appearance`](crate::BakePolicy::sends_own_appearance)) | sent only to a viewer whose handshake reply set `SUPPORTS_SELF_APPEARANCE` | sent whatever the reply's flags |
//! | the interest-list switch (`InterestList`, in [`withheld_capabilities`](ImitatedGrid::withheld_capabilities)) | granted, and answered with the mode and the one it replaced | not granted |
//! | an `AgentPreferences` or `UpdateAgentInformation` POST that sets nothing, and the media type of the answers ([`preferences_style`](ImitatedGrid::preferences_style)) | refused, `400` "Bad Request: InvalidArguments" as `text/plain`; the stored set as LLSD | the stored set echoed; every answer `text/html;charset=UTF-8` |
//! | the simulator's release notes (`ServerReleaseNotes`, [`release_notes_style`](ImitatedGrid::release_notes_style)) | `301`, no media type, to `releasenotes.secondlife.com/simulator/<release>.html`, the release being the last word of the simulator's version | `302` as `text/html;charset=UTF-8` to the configured page, OpenSim's default one |
//! | a sit on an object the region does not have ([`SitPolicy::unknown_target`]) | refused at once with the named alert `SitFailNotSameRegion` | not answered: the client's own sit timeout ends it |
//! | where standing up puts the avatar ([`SitPolicy::stand_forward_m`], [`SitPolicy::stand_up_m`]) | 0.34 m in front of where it sat, at the same height | 0.65 m in front and 0.57 m above |
//! | the seat position in an `AvatarSitResponse` for a seat with a sit target ([`SitPolicy::response_states_seated_position`]) | where the avatar is put: the target raised by 0.35 m | the target as the script set it, 0.35 m below where the avatar is put |
//! | where a seat without a sit target puts an avatar ([`SitPolicy::plain_seat`]) | at an edge 0.34 m off the centre, 0.88 m above it, facing outwards; the response states it 0.33 m lower | 0.415 m off the centre the other way, 0.90 m above it, unturned; the response states that |
//! | a second avatar on a taken seat ([`SitPolicy::shared_seat_raise_m`]) | seated 0.54 m higher than the first | seated where it would have sat alone |
//! | how far a seat without a sit target is answered from ([`SitPolicy::plain_reach_m`]) | 7.5 m answered, 9.3 m not: no answer at all past it | from anywhere |
//! | who is sent an object's record when its name or description is edited ([`PropertiesPolicy::rename_answered`]) | the editor, selected or not | nobody |
//! | who is sent it when something is written into its contents ([`PropertiesPolicy::contents_change_told_to`]) | every session holding it selected, the writer among them or not | the writer, selected or not |
//! | what a select and a deselect bring besides the record ([`PropertiesPolicy::strangers_select_resends_object`], [`PropertiesPolicy::deselect_sends_terse`]) | a deselect brings a terse update of the object | a select of somebody else's object brings it again in full |
//! | whether a link sends the linker the root's record ([`LinkPolicy::root_record`]) | where the linker holds the root selected | always |
//! | where prims linked into a set are numbered ([`LinkPolicy::newcomers`]) | from 2 on, ahead of the prims the set had | after the prims the set had |
//! | which prim becomes the root when a root is delinked alone ([`LinkPolicy::promotes`]) | link number 2 | the first of the set's part collection, which is not kept in the order of the link numbers |
//! | the order a linkset's prims are sent in after a link or a delink ([`LinkPolicy::sent`]) | the last link number first, the root last | the root first |
//! | how many prims a linkset may have ([`LinkPolicy::most_prims`]) | 256, a link past it refused whole with an alert | any number |
//! | how far apart the prims of a linkset may stand ([`LinkPolicy::reach_m`]) | 64 m, a link past it refused whole with an alert | any distance |
//! | a link or a delink of a prim the owner has taken modify off ([`LinkPolicy::unmodifiable`]) | refused with the alert `LinkFailedNoPermToEdit`, a delink with `Unlink failed: no edit permissions.` | an owner cannot take modify off |
//! | how many prims a physical linkset may have ([`LinkPolicy::most_physical_prims`]) | 32, more refused with the alert `CantEnablePhysCostTooGreat` | any number |
//! | a refused move or turn of somebody else's object ([`Refusals`]) | a terse update and the alert "Can't reposition -- permission denied" or "Can't rotate -- permission denied" | a move a full update, a turn nothing |
//! | a refused resize, shape or flag ([`Refusals`]) | a full update and the grid's alert | nothing |
//! | a refused name, description or sale ([`Refusals`]) | the object's record | a name nothing; a sale the alert "You don't have permission to set object on sale" |
//! | a stranger's undo or redo ([`UndoRight`]) | refused in silence | taken: OpenSim's handler asks nobody |
//! | a refused duplicate, take of a copy, take or return ([`Refusals`]) | an alert naming the object (`NoCopyPermsNoObject`, `NoCopyNoSelCopy`, `NoPermsNoRemoval`) | a take of a copy "No permission to take copy object …", the rest nothing |
//! | a link or delink of somebody else's prims ([`LinkRights`]) | refused whole with an alert: `LinkFailedNoPermToEdit`, `LinkFailedOwnersDiffer`, a delink "Unlink failed: no edit permissions." | the root unmodifiable or two owners refused in silence, children the linker may not modify dropped |
//! | a deed refused to a member without the power ([`Refusals::member_deed_record`]) | the alert alone | the object's record, unchanged |
//! | a stranger's write into a prim's contents ([`ContentsRefusals`]) | an alert per write: `UnableEditItem`, `NoPermToEdit`, `NoPermToCopyInventory`, `NoPermissionToEdit` | nothing |
//! | the base mask of a copy a stranger makes (`object_rights`) | the next-owner mask | the next-owner mask and the export bit |
//! | the item a stranger's take of a copy files | base and owner the next-owner mask | the same, folded (`FixAndFoldPermissions`) |
//! | a child prim's sale state in its record ([`PropertiesPolicy::child_sale`]) | its own | the root's |
//! | a new prim's record ([`PropertiesPolicy::new_prim_owner_mask`], [`PropertiesPolicy::new_prim_last_owner`], [`PropertiesPolicy::ownership_cost`]) | base and owner masks `0x7fffffff`, no last owner, an ownership cost of 10 | masks `0x0009e000`, the rezzer as last owner, a cost of 0 |
//! | a record's texture list ([`PropertiesPolicy::textures`]) | the texture of each face of the prim's path and profile, a sculpt's and a mesh's too | none |
//! | whether a write into a prim's contents sends the prim again ([`ContentsPolicy::resends`]) | after every write but a move, to every viewer | when a script lands and when something is removed |
//! | what a script starting does to the contents serial ([`ContentsPolicy::script_start`]) | a step of its own, told to the sessions holding the prim selected in a `ReplyTaskInventory` nobody asked for | nothing |
//! | a script made with the running flag off ([`ContentsPolicy::stopped_script`]) | left stopped | run anyway |
//! | a drop naming an item the agent does not hold ([`ContentsPolicy::unheld_drop_alert`]) | refused with the alert `InventoryCreationInWorldObjectFailed` | not answered |
//! | where a removed item goes ([`ContentsPolicy::removed_item`]) | nowhere | a copy into the agent's Trash, announced as a new item |
//! | what a save into a prim over a capability tells the saver ([`ContentsPolicy::save_told`]) | what any write does | an alert, `Gesture updated` or `Notecard updated`, and no record |
//! | the script a new script starts as ([`ContentsPolicy::new_script_body`]) | `Hello, Avatar!`, and `Touched.` on a touch | `Script running` |
//! | where the asset capabilities are ([`asset_host`](ImitatedGrid::asset_host)) | a host of their own, all four its bare root | the simulator's, a token each |
//! | how an asset capability reads a `Range` and answers what it cannot serve ([`asset_http_policy`](ImitatedGrid::asset_http_policy)) | a suffix is the last bytes, several ranges a multipart body, `bytes=0-0` one byte; an entity tag and a date stated, the date honoured with `304`; a `POST` refused | a suffix is the first eleven bytes, several ranges and `bytes=0-0` the whole asset, a backwards range one byte; nothing stated for a cache; a `POST` answered as a `GET`; a request that names no asset `400` |
//! | what `NewFileAgentInventory` takes, charges and refuses ([`new_file_policy`](ImitatedGrid::new_file_policy)) | a texture or snapshot, a sound, an animation, a body part, clothing and a mesh, each at a price; the other classes refused by name; the stated cost held to the bytes; the bytes validated; a balance stated, and an upload it does not cover refused; an uploader that serves once; a model priced at the texture price, 1 an instance, the texture price a texture and its physics mesh's fee, its costs fitted to aditi's, and refused for a missing block (`MAV_BLOCK_MISSING`), a header that does not parse and a textured face that does not say where | every class, free and unvalidated; a class with no name of its own filed as a texture; an object that is no model answered as stored, stored nowhere, and the uploader stuck from then on; a model's costs as OpenSim's `ModelCost` reckons them, and its refusals in its words |
//! | what an account holds ([`upload_funds`](ImitatedGrid::upload_funds)) | L$ 10 000 to start, kept by the grid's ledger: moved by uploads, fees, gifts, payments and purchases | none kept: every transfer dropped |
//! | a payment and a purchase ([`money_policy`](ImitatedGrid::money_policy)) | taken at any price, refused by alert; `NowOwnObject` for an original; `CHANGED_OWNER` once; one item of the contents refused | any price but L$ 0 refused by message box, at L$ 0 by agent alert; `CHANGED_OWNER` three times; one item of the contents not answered |
//! | a thumbnail and a postcard over HTTP (`InventoryThumbnailUpload`, `SendPostcard`, in [`withheld_capabilities`](ImitatedGrid::withheld_capabilities)) | granted | not granted |
//! | a prim's contents and a script's experience over HTTP (`RequestTaskInventory`, `GetMetadata`, in [`withheld_capabilities`](ImitatedGrid::withheld_capabilities)) | granted | not granted: the listing is UDP and `Xfer` alone |
//! | the land products a land row's `ProductSKU` is named by ([`land_products`](ImitatedGrid::land_products)) | `ProductInfoRequest` granted, listing the 26 products aditi lists | not granted |
//! | the region's record ([`region_info_policy`](ImitatedGrid::region_info_policy)) | the extended flags block and the combat settings sent, the flags the handshake's, no redirect stated as `-1,-1` | neither block; the flags without the estate's bits, in `SimStats` too; no redirect `0,0` |
//! | a change of the region's settings ([`RegionInfoPolicy`]) | the Region tab answered with a `RegionInfo` to everybody, the Debug tab told by `SimStats` alone (OpenSim's, unmeasured here) | the same, measured |
//! | the region settings write and the restart schedule (`DispatchRegionInfo`, `RegionSchedule`) | granted; a resident refused `403`, an empty schedule `undef` | not granted |
//! | the RAW heightmap transfers ([`EstatePolicy::terrain_transfer_alerts`]) | an estate manager's only, a resident's ignored without a word; no alert (unmeasured) | the same, each step narrated in an alert |
//! | a terraform stroke's limits (`crate::terraform`, through [`god_powers`](ImitatedGrid::god_powers)) | the region's limits hold every account, none being a god; the brushes OpenSim's (Second Life's unmeasured) | the region's owner a god and unlimited, everybody else held to the limits from the baked heightmap |
//! | a freeze or an eject by somebody without the land's powers ([`EstatePolicy::land_admin_refusals`]) | an alert keyed `AvatarFreezeFailure` / `AvatarEjectFailed` | nothing |
//! | a god's tools (`crate::god_tools`, through [`god_powers`](ImitatedGrid::god_powers)) | nobody a god, so every god kick, freeze, forced owner and mark as content does nothing (a god's are unmeasured) | an account of level 200 and up or the region's owner a god in or out of god mode: kicks, freezes, forces parcel and object owners; a lesser god's kick refused to its target; marking content needs god mode |
//! | a parcel marked as content by somebody not in god mode ([`mark_content_refusal`](ImitatedGrid::mark_content_refusal)) | nothing | an alert, "Request denied. You're not priviliged." |
//! | a restart of `-1` seconds while one is counted down ([`EstatePolicy::restart_recall`]) | the countdown called off, nobody told (the reference viewer's meaning; unmeasured) | the restart put off by an hour, three times at most |
//! | when new terrain heights are told ([`EstatePolicy::terrain_heights_told_per_corner`]) | a handshake on the commit (unmeasured) | a `RegionInfo` and a handshake per corner, nothing on the commit |
//! | the region's PBR terrain overrides (`ModifyRegion`) | granted; four `undef` overrides read, a resident's write refused `403` with an LLSD answer naming the region | not granted |
//! | who may set home, and what is said ([`home_policy`](ImitatedGrid::home_policy)) | the land's owner; the `HomeLocation` answer echoes the position asked, stored or not, with a refusal keyed `HomeLocationLimits` beside it (`ListValidHomeLocations` over UDP), the same notice left unsaid for 10 s, and `undef` for a body naming no location | the land's owner and an estate manager, anywhere in the region, and anybody on the parcel holding the region's telehub; the answer names the position only when stored, as `text/html`, with plain alerts and "Home position set." keyed `HomePositionSet` |
//! | a landmark's body and masks ([`HomePolicy::landmark_body`], [`HomePolicy::landmark_masks`]) | the position to two decimals, no handle; masks `0x7fffffff`, everyone `0x7fffbfff` | the position as its floats print, and the region's handle; masks `0x0009e000`, everyone `0x0009a000` |
//! | the flags beside a home or a landmark teleport's kind ([`TeleportPolicy::kind_flags`]) | none — and within a region no `WITHIN_REGION`, and the kind line all the same | `SET_LAST_TO_TARGET` |
//! | how an instant message is passed on ([`im_policy`](ImitatedGrid::im_policy)) | stated by the grid but for the viewer's time; a script's dialog from a viewer dropped; fourteen a second; what the grid says signed "Second Life"; an automatic reply to an avatar that is away kept | as the viewer wrote it, the time now; a script's dialog passed on; no limit; signed "System"; an automatic reply to an avatar that is away refused |
//! | a teleport offer's lure ([`ImPolicy::lures`](crate::ImPolicy::lures)) | an id the grid holds until its first use or a decline, its bucket naming the place and its rating | the place packed into the id, good for ever |
//! | an agent's gift ([`gift_policy`](ImitatedGrid::gift_policy)) | filed at the offer; offered under the giver's transaction; a folder's copy announced over the event queue; an answer does nothing; the giver told "User not online - inventory has been saved." and the offer kept for an avatar that is away | filed at the offer; offered under the copy's id after a UDP announcement; an answer passed on, a declined copy moved to the Trash; the giver alerted and the offer kept for an avatar that is away |
//! | a new notecard's and gesture's body (the inventory dialect, `crate::notecards`) | a notecard names no asset until its first save; a gesture the "/hey" default | one zero byte either |
//! | a notecard over `ViewerAsset` ([`asset_http_policy`](ImitatedGrid::asset_http_policy)) | `503` whatever the asset; read through the item over the UDP transfer | served |
//! | a saved notecard's embedded items (the inventory dialect) | refused "Internal error from verifier." where the saver holds no item of an embedded asset; each kept item rewritten with a new id and group, everyone and next-owner masks `0x7fffffff`, `0x7fffbfff`, `0x7fffffff` | stored as sent |
//! | `CopyInventoryFromNotecard` (the inventory dialect, `crate::notecards`) | `200` and an undefined body, copied or not; the copy announced over the event queue | `200` and no body; an item of the agent's under the same id copied as itself; `400` and an alert "Failed to retrieve item" for nothing to copy |
//! | a gesture's active state (the inventory dialect, `crate::notecards`) | the next login's `gestures` array alone, when asked for | that array, always, and the item's flags bit 1 |
//! | the mute list ([`mutes_policy`](ImitatedGrid::mutes_policy)) | an entry keyed by its id: a second name renames it, a removal under any name removes it; a by-name entry's flags field left empty in the file | keyed by its id and name: a second name files a second entry, a removal needs the exact name; every flags field written; the entries in the order of that key |
//! | search ([`directory_policy`](ImitatedGrid::directory_policy)) | an index of the whole grid, the rest of it listed ([`DirectoryListings`](crate::DirectoryListings)): people, groups, events, places, land (with its product), classifieds and land holdings; pages of 100 and a marker row; a nil row for nothing found | people and groups from the account and groups services alone; nothing else answered |
//!
//! | an `ObjectDelete` ([`RezPolicy::object_delete`]) | deletes the object, leaving no item | ignored |
//! | the kill a derez sends ([`RezPolicy::derez_kill`]) | one `KillObject` naming every prim of the linkset | two, each naming the root alone |
//! | where a delete to "the Trash" files the item ([`RezPolicy::trash_folder`]) | the folder the derez named | the agent's own Trash, whatever it named |
//! | a taken item's masks ([`RezPolicy::taken_item_masks`]) | the object's | base and owner `0x0008e00f`: the object's without export, its slam bits set |
//! | the folder a rezzed object's record names ([`RezPolicy::rezzed_record_names_folder`]) | the item's | none |
//! | the transaction a filed item's announcement states ([`RezPolicy::announcement_states_a_transaction`]) | one of the grid's own | nil |
//! | the instant message a return of the agent's own object is followed by ([`RezPolicy::return_notice`]) | from `Second Life`, under the agent's own id, naming the parcel | from `Server`, under no id, naming the spot and "parcel owner return" |
//! | when a return's instant message goes out, and of how many objects ([`RezPolicy::return_notices`]) | at once, one for each object | at the region's next backup, every 200 frames, one for each owner telling of every object of its returned since the last |
//! | when a temporary object goes, and when a parcel's auto-return is looked for ([`RezPolicy::sweeps`]) | each object when its minute is up | temporary objects in a sweep every 180 frames, auto-return at each backup |
//! | a rez on land that does not let the agent build ([`RezPolicy::no_build_add`], [`RezPolicy::no_build_rez_told`]) | an alert for an `ObjectAdd` and another for a rez out of the inventory | an alert for an `ObjectAdd`; a rez out of the inventory fails without a word |
//! | a `RezRestoreToWorld` ([`RezPolicy::restore_to_world`]) | the object back where it stood; the item kept, a no-copy one taken away with an event-queue `RemoveInventoryObjects` | nothing |
//! | a click action and the search flag ([`EditPolicy::quiet_edits_resend`]) | answered with a full update | stored, and nobody told |
//! | a move, a turn and a resize in one message ([`EditPolicy::takes_whole_transform`]) | taken | dropped |
//! | a prim's smallest and largest side ([`EditPolicy::smallest_prim_m`], [`EditPolicy::largest_prim_m`]) | 0.01 m and 64 m | 0.001 m and 256 m |
//! | a name that is not plain ASCII ([`EditPolicy::text`]) | a question mark a byte, and for a pipe | a hex dump of the field; an ASCII one is cut at a line break |
//! | the masks an owner may edit ([`EditPolicy::masks`]) | its own owner mask; any bit but modify for everyone; a next-owner mask of transfer alone | not the owner mask; export for everyone only where every other mask has it; move always on the next-owner mask |
//! | a deed the agent has no power to make ([`EditPolicy::deed_refusal`]) | refused with the alert `DeedFailedNoPermToDeedForGroup` | refused without a word |
//! | how many transforms an undo steps back out of ([`EditPolicy::undo_depth`]) | 20 | 5 |
//! | a copy asked for selected ([`EditPolicy::copy_flagged_selected`]) | flagged `CREATE_SELECTED` | not flagged |
//! | a copy's contents serial ([`EditPolicy::copy_contents_serial`]) | the original's | two more than the original's |
//! | a duplicate on a ray that names no target ([`EditPolicy::ray_at_nothing`]) | a copy standing on the ray's end | nothing |
//! | an object moved out of the world ([`EditPolicy::out_of_world`]) | returned to the Lost And Found above 4,096 m and off the edge; a move under the ground refused | kept at any height; a move off the edge refused |
//! | an update of a held button that moves nothing ([`EditPolicy::refused_drag`]) | nobody told | the prim sent to everybody in a terse update |
//!
//! **The inventory rows are the divergence a viewer is most likely to trip
//! over**, which is why they are three rows rather than one setting. An
//! inventory implementation that still reaches for the UDP fetch, or that only
//! listens for the legacy create, works against OpenSim and fails against the
//! grid this workspace targets — silently, in both directions.
//!
//! **And the announcement rows are two measurements**, which is why they are
//! two enums: a take is announced with the legacy message on both grids, while
//! after a capability upload it is Second Life that sends the legacy message
//! and OpenSim that sends nothing at all — see the
//! [`inventory`](crate::inventory) module docs. Second Life's refusal is
//! the one deliberate deviation from the measurement in this table: aditi
//! empirically *drops* the fetch without a word (2026-08-12), and
//! [`LegacyUdpInventory::Ignored`] reproduces that, but of the two roads a grid
//! without the path has only the refusal leaves something to assert — silence
//! is indistinguishable from a lost packet.
//!
//! **The map and currency URLs survive losing the extras block**, which is the
//! part that had to be checked rather than assumed. Both are reachable by a
//! route that is not `OpenSimExtras` and that both grids serve: the map-tile
//! server through the login response's `map-server-url`
//! (`LLStartUp::process_login_success_response` reads it there and
//! `LFSimFeatureHandler` only *overrides* it from the extras), and the
//! currency helper base through `get_grid_info`'s `economy` key, which is where
//! `LLGridManager::getHelperURI` reads it when no extras block overrode it.
//! Dropping the block on the Second Life side therefore hides no URL — it
//! removes a *second* copy of them.
//!
//! The currency **symbol** is not a divergence at all: neither grid names one.
//! A stock OpenSim grid puts none in the login response or the extras block,
//! and aditi sends no `currency` field even when the request asks for the
//! option (`login-options`, 2026-10-04) — so a viewer shows its own default on
//! both (`L$` on Second Life, `OS$` for Firestorm on OpenSim).
//!
//! **The bake pair is the divergence that cost the most to derive**, and the
//! reason it is a policy type rather than a boolean: withdrawing the appearance
//! service on its own is *worse* than leaving it, because a viewer that has
//! already decided an avatar is server-baked then asks for no bake at all and
//! leaves it a cloud with nothing in the log. Four things move together or none
//! of them may — see the [`bakes`](crate::bakes) module docs for the four and
//! for where each side of each was measured.
//!
//! **The price row is the one measurement that changes a viewer's arithmetic
//! rather than its plumbing**, which is why it is worth a second look: a
//! Second-Life-flavoured grid quotes L$ 10 for an upload and OpenSim quotes
//! free, so a viewer that hard-codes either — or that sends an
//! `expected_upload_cost` copied from the wrong grid — passes against one and
//! is refused by the other. OpenSim is also the only grid of the two that
//! declines to quote a price at all, which is why
//! [`EconomyData::price_group_create`](sl_proto::EconomyData::price_group_create)
//! is an `Option`.
//!
//! # What it does not decide yet, and why
//!
//! Nothing, today. Every divergence this crate has measured is derived here.
//! The economy was the last one outstanding: the price list
//! ([`prices`](ImitatedGrid::prices)). The currency symbol was thought to be a
//! second row until aditi was measured sending none either. What is left of
//! [`EconomyConfig`](crate::EconomyConfig) — the L$-to-dollars rate, whether
//! the site is up, whether buying land demands an upgrade, the confirm token —
//! is deliberately *not* flavour policy but test policy, set per test. The
//! land helper's shape is the exception, and only on the OpenSim side, where
//! the answer is a fixed one read from source and measured by
//! `land-transactions`.
//!
//! Second Life's land helper is **not imitated**: aditi's answered every
//! preflight that its billing system was down (`land-transactions`,
//! 2026-10-17), a live outage rather than an answer, so the census holds the
//! Second-Life-flavoured grid to everything but that one key (`preflight_b`)
//! and the flavour keeps the reference viewer's reading of the call.
//!
//! One thing is deliberately **not** flavour-decided and is not a to-do:
//! [`GridIdentity::platform`](crate::GridIdentity) stays `OpenSim` whichever
//! grid is being imitated. It is not protocol behaviour — it is what Firestorm's
//! grid manager reads to decide whether it will add the grid at all, and a fake
//! grid nothing can log into tests nothing.

use std::time::Duration;

use crate::assets::ObjectAssetPolicy;
use crate::bakes::{BakePolicy, REGION_PROTOCOL_BAKES_ON_MESH};
use crate::inventory::{
    InventoryAnnouncement, LegacyUdpInventory, UploadAnnouncement, UploadAnnouncements,
};
use crate::login_sections::LoginSections;
use crate::script_syntax::{LslSyntaxDocument, LslSyntaxPolicy};
use crate::uploads::UpdateCompletionItem;
use crate::voice::VoiceBackend;

/// The live grid a [`FakeGrid`](crate::FakeGrid) imitates where the two real
/// ones disagree.
///
/// The default is [`SecondLife`](Self::SecondLife): it is the grid this
/// workspace targets, and it is the stricter of the two almost everywhere the
/// pair has been measured — so it is the flavour that catches a viewer relying
/// on something only OpenSim allows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImitatedGrid {
    /// Second Life, which this workspace targets.
    #[default]
    SecondLife,
    /// OpenSim, which this workspace treats as a safe grid to test against.
    OpenSim,
}

impl ImitatedGrid {
    /// Whether an **update** capability's completion names the item it rewrote.
    ///
    /// OpenSim echoes it; Second Life does not, and the reference client never
    /// asks it to. See [`UpdateCompletionItem`] for both sources — it is the
    /// divergence a client is most likely to depend on **without noticing**,
    /// because the lenient answer makes a broken correlation work.
    #[must_use]
    pub const fn update_completion_item(self) -> UpdateCompletionItem {
        match self {
            Self::SecondLife => UpdateCompletionItem::Omitted,
            Self::OpenSim => UpdateCompletionItem::Echoed,
        }
    }

    /// What this grid does with a taken object's asset.
    ///
    /// Second Life gives a viewer a nil asset id and no way to reach the body;
    /// OpenSim names a minted id and serves the body under it. Measured on
    /// aditi 2026-09-06 — see [`ObjectAssetPolicy`] for the numbers.
    ///
    /// The **format** follows from the same choice, because the class is two
    /// formats on the two grids: a withheld body is the Linden text and a
    /// served one is OpenSim's `<SceneObjectGroup>` XML.
    #[must_use]
    pub const fn object_assets(self) -> ObjectAssetPolicy {
        match self {
            Self::SecondLife => ObjectAssetPolicy::Withheld,
            Self::OpenSim => ObjectAssetPolicy::Served,
        }
    }

    /// Whether this grid trims a login response to the `options` list the
    /// request asked for.
    ///
    /// Second Life does; OpenSim sends every field it has whatever was asked
    /// for. A viewer that reads a field it never requested works against one
    /// grid and not the other, which is the whole reason this is observable.
    #[must_use]
    pub const fn honors_login_options(self) -> bool {
        matches!(self, Self::SecondLife)
    }

    /// The capabilities this grid's seed **refuses** of the ones a client
    /// here asks for — measured by `seed-capabilities` on aditi and the local
    /// OpenSim (2026-10-04, `book/src/gridspec/capabilities.md`). A fake grid
    /// imitating it withholds every one it would otherwise grant, so a client
    /// takes the path it would take on the live grid: no AIS3 and no
    /// experiences on OpenSim, no baked-texture upload on Second Life.
    ///
    /// `ObjectAnimation` is refused by both and served by neither fake
    /// flavour; it is listed for completeness.
    #[must_use]
    pub const fn withheld_capabilities(self) -> &'static [&'static str] {
        match self {
            Self::SecondLife => SECOND_LIFE_REFUSED_CAPABILITIES,
            Self::OpenSim => OPENSIM_REFUSED_CAPABILITIES,
        }
    }

    /// How this grid's people service answers `GetDisplayNames`
    /// (`profiles`, 2026-10-15, `book/src/gridspec/profiles.md`): Second
    /// Life names a Resident by its first name, leaves the expiry out and
    /// lists an unknown id under `bad_ids`; OpenSim's user name is the legacy
    /// name, space and all, and an unknown id is left out.
    #[must_use]
    pub const fn display_name_style(self) -> sl_proto::DisplayNameStyle {
        match self {
            Self::SecondLife => sl_proto::DisplayNameStyle::SecondLife,
            Self::OpenSim => sl_proto::DisplayNameStyle::OpenSim,
        }
    }

    /// How this grid's `AgentPreferences` and `UpdateAgentInformation`
    /// answer: Second Life refuses a POST that sets nothing `400`, "Bad
    /// Request: InvalidArguments" (aditi, 2026-11-17); OpenSim echoes the
    /// stored set to it, and states its HTTP server's default media type
    /// rather than LLSD's (maturity-preference, 2026-12-05).
    #[must_use]
    pub const fn preferences_style(self) -> sl_proto::PreferencesStyle {
        match self {
            Self::SecondLife => sl_proto::PreferencesStyle::SecondLife,
            Self::OpenSim => sl_proto::PreferencesStyle::OpenSim,
        }
    }

    /// How this grid's `ServerReleaseNotes` redirects: Second Life `301`
    /// with no media type to the page of the simulator's release, OpenSim
    /// `302` as `text/html` to the page its configuration names
    /// (server-release-notes, 2026-12-23).
    #[must_use]
    pub const fn release_notes_style(self) -> sl_proto::ReleaseNotesStyle {
        match self {
            Self::SecondLife => sl_proto::ReleaseNotesStyle::SecondLife,
            Self::OpenSim => sl_proto::ReleaseNotesStyle::OpenSim,
        }
    }

    /// The land products this grid's `ProductInfoRequest` lists — what the
    /// `ProductSKU` of a land search's or a land holdings lookup's row is
    /// called (`search-directory`, 2026-10-16, `book/src/gridspec/search.md`).
    /// Second Life lists 26; OpenSim grants no such capability.
    #[must_use]
    pub fn land_products(self) -> Vec<sl_proto::LandProduct> {
        match self {
            Self::SecondLife => SECOND_LIFE_LAND_PRODUCTS
                .iter()
                .map(|(sku, name, description)| sl_proto::LandProduct {
                    sku: (*sku).to_owned(),
                    name: (*name).to_owned(),
                    description: (*description).to_owned(),
                })
                .collect(),
            Self::OpenSim => Vec::new(),
        }
    }

    /// What a region of `product` holds on this grid: its land impact budget
    /// and how many agents it admits.
    ///
    /// Second Life's limits start from the product. A Homestead holds 7 500
    /// land impact and 20 agents, an Openspace 1 000 and 15. A Full Region is
    /// one product name over a range — most commonly 20 000 to 30 000 land
    /// impact and 33 to 44 agents on small mainland regions, up to 175 on event
    /// regions — so this answers with the common low end and a region that is
    /// something else says so itself ([`RegionConfig::capacity`](crate::RegionConfig::capacity)).
    /// These are the product limits as the grid's residents know them,
    /// not a measurement: the aditi test avatars can reach one sandbox, whose
    /// parcel reports its own prim bonus. OpenSim has no products: every region
    /// is `RegionInfo`'s default 15 000 prims and 40 agents (the same local
    /// measurement the price list's `object_capacity` comes from).
    #[must_use]
    pub const fn region_capacity(self, product: sl_proto::ProductType) -> RegionCapacity {
        match self {
            Self::SecondLife => match product {
                sl_proto::ProductType::Homestead => RegionCapacity {
                    land_impact: 7_500,
                    max_agents: 20,
                    hard_max_agents: 20,
                },
                sl_proto::ProductType::Openspace => RegionCapacity {
                    land_impact: 1_000,
                    max_agents: 15,
                    hard_max_agents: 15,
                },
                // A Full Region, and anything this crate does not know yet.
                _ => RegionCapacity {
                    land_impact: 20_000,
                    max_agents: 40,
                    hard_max_agents: 100,
                },
            },
            Self::OpenSim => RegionCapacity {
                land_impact: 15_000,
                max_agents: 40,
                hard_max_agents: 100,
            },
        }
    }

    /// How this grid labels the day of a region nobody set an environment on:
    /// the cycle's name and the environment version it reports.
    ///
    /// OpenSim's is called `Default` and is version 0. Second Life's default
    /// has no one name to measure — the aditi region reached serves a named
    /// day somebody chose, at version 1 — so its flavour keeps the fake grid's
    /// own name at version 1. Both grids' default day is 14 400 s long, offset
    /// 57 600 s, with eight sky keyframes on the ground track and one water
    /// frame; the fake grid's stays a single keyframe on purpose, so a render
    /// capture does not depend on the region clock
    /// (`EnvironmentSettings::default_region`).
    #[must_use]
    pub const fn stock_day(self) -> StockDay {
        match self {
            Self::SecondLife => StockDay {
                name: "Default Daycycle",
                env_version: 1,
            },
            Self::OpenSim => StockDay {
                name: "Default",
                env_version: 0,
            },
        }
    }

    /// How this grid labels its `AttachmentResources` answer.
    ///
    /// Second Life labels it LLSD; OpenSim's handler states no media type, so its HTTP
    /// server's default, `text/html;charset=UTF-8`, stands over the same
    /// LLSD body (`avatar-render-info`, 2026-10-21,
    /// `book/src/gridspec/avatars.md` § Attachment resources). Neither viewer
    /// reads the label, so it is imitated only to be the grid's answer.
    #[must_use]
    pub const fn attachment_resources_label(self) -> sl_proto::LlsdLabel {
        match self {
            Self::SecondLife => sl_proto::LlsdLabel::Llsd,
            Self::OpenSim => sl_proto::LlsdLabel::ServerDefault,
        }
    }

    /// Whether a parcel's own environment is served only while the estate
    /// allows parcel environments, and answered `is_default` otherwise.
    ///
    /// OpenSim stores a parcel environment whatever the estate says and
    /// serves it only while `RegionAllowEnvironmentOverride` is on (measured
    /// by `environment`, 2026-10-05, `book/src/gridspec/environment.md`).
    /// Second Life is unmeasured — the aditi test avatars may change no land
    /// — and serves what it has.
    #[must_use]
    pub const fn parcel_environments_need_estate(self) -> bool {
        matches!(self, Self::OpenSim)
    }

    /// What this grid answers an accepted `ExtEnvironment` set or reset with.
    ///
    /// OpenSim sends a bare verdict: `{success: true}` to a PUT, the region and message ids
    /// beside it to a DELETE (measured by `environment` as the local grid's
    /// estate owner, 2026-10-05, `book/src/gridspec/environment.md`). A client
    /// that waits for the stored settings in the reply waits for ever there.
    /// Second Life's answer to an accepted change is unmeasured — the aditi
    /// test avatars may change no land — and is taken to be the stored
    /// settings the reference viewer reads from it.
    #[must_use]
    pub const fn environment_change_reply(self) -> EnvironmentChangeReply {
        match self {
            Self::SecondLife => EnvironmentChangeReply::Settings,
            Self::OpenSim => EnvironmentChangeReply::Bare,
        }
    }

    /// How this grid answers the About Land traffic where the two disagree —
    /// measured by `parcel-edit` and `parcel-edit-refused` on aditi and the
    /// local OpenSim (2026-10-05, `book/src/gridspec/land.md`).
    #[must_use]
    pub const fn parcel_policy(self) -> ParcelPolicy {
        match self {
            Self::SecondLife => ParcelPolicy {
                answers_request_by_id: true,
                edit_echo: EditEcho::Fixed(SELECTED_PARCEL_SEQUENCE_ID),
                udp_edit_nulls_media_type: false,
                unset_media_loops: true,
                sends_extended_blocks: true,
                parcel_return_reads_task_ids: true,
                owners_reply_over_event_queue: true,
                wire_types: sl_proto::ParcelLlsdDialect::SecondLife,
                adult_listing_bits: sl_proto::AdultListingBits::AdultAndMature,
                list_update_sets_use_flag: false,
                empty_list_placeholder_names_its_list: false,
                land_change_reaches_region: false,
                counts_unsolicited_pushes: true,
                not_for_sale_told: Some("Unable to buy, this parcel is not for sale."),
                deed_refused_told: Some("Unable to deed parcel to group."),
                abandon_marks_abandoned: true,
                pass_needs_pass_list: false,
                pass_sale_told: Some("You purchased a pass."),
                divide_refused_told: Some(SL_DIVIDE_REFUSED),
                join_count: JoinCount::OwnLand("Not enough leased parcels in selection to join."),
                access: AccessPolicy::SECOND_LIFE,
            },
            Self::OpenSim => ParcelPolicy {
                answers_request_by_id: false,
                edit_echo: EditEcho::LastSequence,
                udp_edit_nulls_media_type: true,
                unset_media_loops: false,
                sends_extended_blocks: false,
                parcel_return_reads_task_ids: false,
                owners_reply_over_event_queue: false,
                wire_types: sl_proto::ParcelLlsdDialect::OpenSim,
                adult_listing_bits: sl_proto::AdultListingBits::AdultOnly,
                list_update_sets_use_flag: true,
                empty_list_placeholder_names_its_list: true,
                land_change_reaches_region: true,
                counts_unsolicited_pushes: false,
                not_for_sale_told: None,
                deed_refused_told: None,
                abandon_marks_abandoned: false,
                pass_needs_pass_list: true,
                pass_sale_told: None,
                divide_refused_told: None,
                join_count: JoinCount::AllParcels,
                access: AccessPolicy::OPENSIM,
            },
        }
    }

    /// The login response's fields that differ by grid **whatever the
    /// `options` list asked for** — measured by `login-options` on aditi and
    /// the local OpenSim (2026-10-04, `book/src/gridspec/login.md`).
    #[must_use]
    pub const fn login_fields(self) -> LoginFields {
        match self {
            Self::SecondLife => LoginFields {
                home: false,
                region_size: false,
                max_agent_groups: None,
                sections: LoginSections::SECOND_LIFE,
            },
            Self::OpenSim => LoginFields {
                home: true,
                region_size: true,
                max_agent_groups: Some(OPENSIM_MAX_AGENT_GROUPS),
                sections: LoginSections::OPENSIM,
            },
        }
    }

    /// How this grid refuses a login, and what it does with a second login of
    /// an avatar that is already in world — measured by `login-refusals` on
    /// aditi and the local OpenSim (2026-10-06, `book/src/gridspec/login.md`
    /// § Refusals).
    #[must_use]
    pub const fn login_refusals(self) -> LoginRefusals {
        match self {
            Self::SecondLife => LoginRefusals {
                bad_credentials_message: "Sorry! We couldn't log you in.\n\nPlease check to make \
                    sure you entered the right\n\n    * Username (like bobsmith12 or \
                    steller.sunshine)\n\n    * Password\n\n    * Second Factor Token (if \
                    enabled)\n\nAlso, please make sure your Caps Lock key is off. If you feel \
                    this is an error, please contact support@secondlife.com.",
                bad_credentials_message_id: Some("LoginFailedAuthenticationFailed"),
                stamps_error_code: true,
                already_logged_in_message: sl_wire::LoginServer::ALREADY_LOGGED_IN_MESSAGE,
                second_login: SecondLogin::Admitted,
                second_login_kick_reason: "The system has logged you out because you are \
                    attempting to log in from another location.",
            },
            Self::OpenSim => LoginRefusals {
                bad_credentials_message: "Could not authenticate your avatar. Please check your \
                    username and password, and check the grid if problems persist.",
                bad_credentials_message_id: None,
                stamps_error_code: false,
                // The doubled "a a" and the trailing space are OpenSim's own.
                already_logged_in_message: "You appear to be already logged in. Please wait a a \
                    minute or two and retry. If this takes longer than a few minutes please \
                    contact the grid owner. ",
                second_login: SecondLogin::Refused,
                second_login_kick_reason: "New login detected",
            },
        }
    }

    /// Whether this grid answers a `LogoutRequest` — measured by
    /// `logout-clean` and a run of REPL probes on aditi and the local OpenSim
    /// (2026-10-06, `book/src/gridspec/session.md` § Logout).
    ///
    /// Second Life answered every logout, in about 0.17 s. OpenSim's answer is
    /// a race it usually loses: it queues the reply and closes the agent, which
    /// clears the queue — the reply reached the wire in 5 of 35 logouts, and in
    /// none of the 15 made within two seconds of arriving. The flavour takes the
    /// usual outcome, which is also the one a client has to be built for: with
    /// the reply the two grids look alike, without it the client is on its own
    /// timeout.
    #[must_use]
    pub const fn logout_reply(self) -> LogoutReply {
        match self {
            Self::SecondLife => LogoutReply::Sent,
            Self::OpenSim => LogoutReply::Withheld,
        }
    }

    /// How this grid runs a circuit — measured by `keepalive-ping`,
    /// `circuit-unacked-resend` and `circuit-silence` on aditi and the local
    /// OpenSim (2026-10-06, `book/src/gridspec/session.md` § Circuits).
    ///
    /// Second Life's simulators ran on the reference library's numbers: an
    /// unacknowledged reliable packet went out four times, a second apart,
    /// and was then given up with the circuit none the worse; a client that
    /// stopped transmitting was pinged every five seconds for 95 more and
    /// dropped at 100 without a word. OpenSim resent the same packet 140
    /// times in 45 seconds and would not have stopped — its retransmission
    /// timeout is five times the last ping, held between 250 ms and 3 s
    /// (`LLUDPClient.UpdateRoundTrip`), and nothing counts the resends — and
    /// kicked the silent client at 60 seconds (`AckTimeout`).
    #[must_use]
    pub const fn circuit_policy(self) -> CircuitPolicy {
        match self {
            Self::SecondLife => CircuitPolicy {
                link: sl_proto::LinkTuning {
                    inactivity_timeout: Duration::from_secs(100),
                    // Twelve seconds after an arrival the resends were already
                    // a second apart, which the reference's one-second initial
                    // average takes most of a minute to decay to: the
                    // simulator's starts low.
                    ping_initial: Duration::from_millis(100),
                    ..sl_proto::LinkTuning::REFERENCE
                },
                timeout_kick: None,
                short_zero_tails: true,
            },
            Self::OpenSim => CircuitPolicy {
                link: sl_proto::LinkTuning {
                    inactivity_timeout: Duration::from_secs(60),
                    max_transmissions: None,
                    resend_floor: Duration::from_millis(250),
                    ping_initial: Duration::from_millis(50),
                    ping_min: Duration::from_millis(50),
                    ping_max: Duration::from_millis(600),
                },
                timeout_kick: Some("Simulator logged you out due to connection timeout."),
                short_zero_tails: false,
            },
        }
    }

    /// How this grid runs a teleport and how it refuses one — measured by
    /// scripted `sl-repl` probes and the `teleport-*` conformance cases on
    /// aditi and the local OpenSim (2026-10-07,
    /// `book/src/gridspec/teleport.md`). The lure rows are from the
    /// `teleport-offer-*` and `teleport-lure-*` cases of the same day.
    ///
    /// The two grids agree on the skeleton (`TeleportStart`, then either a
    /// `TeleportLocal` or an event-queue `TeleportFinish`) and on nothing
    /// around it. Second Life narrates: `resolving`, then the literal sentence
    /// `Sending to destination.`, after a `sending_home` / `sending_landmark`
    /// for those two kinds. OpenSim sends no progress line at all. Second
    /// Life refuses *after* the start and its first lines, over the event
    /// queue, with a key (`no_host`, `nolandmark_tport`) repeated in an
    /// `AlertInfo`; OpenSim refuses *instead of* starting, over UDP, with an
    /// English sentence and no alert.
    #[must_use]
    pub const fn teleport_policy(self) -> TeleportPolicy {
        match self {
            Self::SecondLife => TeleportPolicy {
                progress: &["resolving", "Sending to destination."],
                names_the_kind: true,
                local_flags: sl_types::map::TeleportFlags::WITHIN_REGION,
                kind_flags: 0,
                local_look_at: LocalLookAt::TowardsRegionOrigin,
                finish_location_id: sl_proto::TELEPORT_FINISH_LOCATION_ID_SECOND_LIFE,
                finish_states_region_size: false,
                refusals: RefusalTransport::EventQueue,
                unknown_region: "no_host",
                unknown_landmark: "nolandmark_tport",
                no_home: sl_proto::teleport_strings::INVALID_TPORT,
                unknown_lure: None,
                lure_line: Some(sl_proto::teleport_strings::COMPLETING),
                finish_flags: FinishFlags::TheKind,
                cancel: CancelAnswer::Failed {
                    reason: "Teleport cancelled.",
                    alert: "TPCancelled",
                },
                enforces_maturity_preference: true,
                scripted_global_flags: sl_types::map::TeleportFlags::VIA_GLOBAL_COORDS,
                scripted_alert: ScriptedTeleportAlert::NamesTheObject,
                landing: LandingRouting::ToTheLandingPoint,
                no_closer: "Could not teleport closer to destination",
            },
            Self::OpenSim => TeleportPolicy {
                progress: &[],
                names_the_kind: false,
                local_flags: 0,
                kind_flags: sl_types::map::TeleportFlags::SET_LAST_TO_TARGET,
                local_look_at: LocalLookAt::Requested,
                finish_location_id: sl_proto::TELEPORT_FINISH_LOCATION_ID,
                finish_states_region_size: true,
                refusals: RefusalTransport::Udp,
                unknown_region: "The region you tried to teleport to was not found",
                unknown_landmark: "Could not find the landmark asset data",
                no_home: "Home set not",
                unknown_lure: Some("The region you tried to teleport to was not found"),
                lure_line: None,
                finish_flags: FinishFlags::ViaLocation,
                cancel: CancelAnswer::Ignored,
                enforces_maturity_preference: false,
                scripted_global_flags: sl_types::map::TeleportFlags::VIA_LOCATION,
                scripted_alert: ScriptedTeleportAlert::Silent,
                landing: LandingRouting::Direct,
                no_closer: "Can't teleport closer to destination",
            },
        }
    }

    /// How this grid answers the estate where the two disagree — measured by
    /// the `estate` census on aditi and the local OpenSim (2026-10-17,
    /// `book/src/gridspec/estate.md`).
    ///
    /// On aditi the test avatars hold no estate rights, so Second Life's side
    /// is what a resident is told: nothing but four empty lists, and a keyed
    /// alert for a freeze or an eject. The rest of its column — the notices
    /// an estate manager's actions send — keeps OpenSim's measured answer,
    /// except the restart notice, which keeps the reference viewer's reading
    /// of the keyed form Second Life sends.
    #[must_use]
    pub const fn estate_policy(self) -> EstatePolicy {
        match self {
            Self::SecondLife => EstatePolicy {
                access_capability_refuses_residents: false,
                restart_notice: RestartNoticeForm::Keyed,
                restart_recall: RestartRecall::Cancels,
                land_admin_refusals: LandAdminRefusal::Keyed,
                terrain_transfer_alerts: false,
                terrain_heights_told_per_corner: false,
            },
            Self::OpenSim => EstatePolicy {
                access_capability_refuses_residents: true,
                restart_notice: RestartNoticeForm::Spelled,
                restart_recall: RestartRecall::DelaysAnHour,
                land_admin_refusals: LandAdminRefusal::Silent,
                terrain_transfer_alerts: true,
                terrain_heights_told_per_corner: true,
            },
        }
    }

    /// How this grid states its region's record where the two disagree —
    /// measured by the `region-info` census on aditi and the local OpenSim
    /// (2026-10-17, `book/src/gridspec/estate.md` § Region info).
    ///
    /// Both answer `RequestRegionInfo` to anybody, estate manager or not, and
    /// neither re-sends the handshake when the settings change. Second Life's
    /// record carries every optional block and the flags its handshake does;
    /// OpenSim's sends neither the extended flags nor the combat block, and
    /// its record and its `SimStats` state the region's own flags without the
    /// estate's (`EstateManagementModule.GetRegionFlags` against the
    /// handshake's estate and region flags together).
    #[must_use]
    pub const fn region_info_policy(self) -> RegionInfoPolicy {
        match self {
            Self::SecondLife => RegionInfoPolicy {
                extended_flags_block: true,
                region_flags_only: false,
                combat: Some(SECOND_LIFE_COMBAT),
                no_redirect: -1,
            },
            Self::OpenSim => RegionInfoPolicy {
                extended_flags_block: false,
                region_flags_only: true,
                combat: None,
                no_redirect: 0,
            },
        }
    }

    /// How this grid answers a sit request where the two disagree — measured
    /// by the `sit-stand` conformance case on aditi and the local OpenSim
    /// (2026-10-08, `book/src/gridspec/movement.md` § Sitting).
    ///
    /// They agree on more than they differ in: both answer a sit on a seat
    /// with an `AvatarSitResponse` whose `AutoPilot` flag is set whatever the
    /// distance, and both have the avatar on the seat before the client's
    /// `AgentSit` can have arrived. What a client can tell them apart by is
    /// the answer to a sit on nothing, and which of two positions the
    /// response carries for a scripted seat.
    #[must_use]
    pub const fn sit_policy(self) -> SitPolicy {
        match self {
            Self::SecondLife => SitPolicy {
                unknown_target: Some(SitRefusal {
                    name: "SitFailNotSameRegion",
                    text: "Try moving closer.  Can't sit on object because\n\
                           it is not in the same region as you.",
                }),
                response_states_seated_position: true,
                stand_forward_m: 0.34,
                stand_up_m: 0.0,
                plain_seat: PlainSeat {
                    off_centre_m: -0.34,
                    above_m: 0.88,
                    faces_outwards: true,
                    stated_below_m: 0.33,
                },
                shared_seat_raise_m: 0.54,
                plain_reach_m: Some(SECOND_LIFE_PLAIN_REACH_M),
            },
            Self::OpenSim => SitPolicy {
                unknown_target: None,
                response_states_seated_position: false,
                stand_forward_m: 0.65,
                stand_up_m: 0.57,
                plain_seat: PlainSeat {
                    off_centre_m: 0.415,
                    above_m: 0.90,
                    faces_outwards: false,
                    stated_below_m: 0.0,
                },
                shared_seat_raise_m: 0.0,
                plain_reach_m: None,
            },
        }
    }

    /// How this grid answers a viewer's `AgentAnimation` — measured by the
    /// `animations` conformance case on aditi and the local OpenSim
    /// (2026-10-19, `book/src/gridspec/avatars.md` § Animations), and
    /// tabulated in [`crate::animations`].
    ///
    /// OpenSim states the avatar's set after every request, one that changed
    /// nothing included; Second Life only after one that changed it. Second
    /// Life names a source for every entry of a statement to the agent itself
    /// (the nil id for the default posture, the agent for what it started);
    /// OpenSim names one for an object's entries only. Every Second Life
    /// statement carries one empty `PhysicalAvatarEventList` block, every
    /// OpenSim one none.
    #[must_use]
    pub const fn animation_policy(self) -> crate::animations::AnimationPolicy {
        match self {
            Self::SecondLife => crate::animations::AnimationPolicy {
                restates_unchanged: false,
                names_sources: true,
                empty_physical_block: true,
            },
            Self::OpenSim => crate::animations::AnimationPolicy {
                restates_unchanged: true,
                names_sources: false,
                empty_physical_block: false,
            },
        }
    }
    /// How this grid moves an avatar when its viewer holds a key — measured
    /// by `agent-movement` on aditi and the local OpenSim (2026-10-08,
    /// `book/src/gridspec/movement.md`).
    ///
    /// The speeds are the measured steady paces. The gravity is what makes
    /// the measured jump as high as it was (`v² / 2h`: 8.1 m/s to 4 m on
    /// Second Life, 9.86 m/s to 5.57 m on OpenSim), which also brings a
    /// 420 m fall down in the measured eleven or twelve seconds once the
    /// fastest fall is reached. A walk let go comes to rest over the time
    /// each grid took: Second Life half a second or so and a metre on,
    /// OpenSim 0.3 s and 0.6 m.
    #[must_use]
    pub const fn movement_policy(self) -> crate::movement::MovementPolicy {
        match self {
            Self::SecondLife => crate::movement::MovementPolicy {
                walk_speed: 3.2,
                run_speed: 5.13,
                crouch_walk_speed: 2.05,
                fly_speed: 16.0,
                climb_speed: 16.0,
                descent_speed: 22.8,
                jump_speed: 8.1,
                gravity: 8.24,
                terminal_fall_speed: 52.8,
                ground_stop: Duration::from_millis(600),
                air_stop: Duration::from_millis(100),
                hard_landing_speed: 20.0,
                timed_holds: None,
                soft_landing: Duration::from_millis(100),
                cadence: crate::movement::UpdateCadence {
                    walking: Some(Duration::from_millis(100)),
                    airborne: None,
                    at_rest: Some(Duration::from_millis(700)),
                },
            },
            Self::OpenSim => crate::movement::MovementPolicy {
                walk_speed: 3.145,
                run_speed: 5.10,
                crouch_walk_speed: 3.145,
                fly_speed: 12.58,
                climb_speed: 16.36,
                descent_speed: 16.35,
                jump_speed: 9.86,
                gravity: 8.73,
                terminal_fall_speed: 50.1,
                ground_stop: Duration::from_millis(300),
                air_stop: Duration::ZERO,
                hard_landing_speed: 20.0,
                timed_holds: Some(Duration::from_millis(1_100)),
                soft_landing: Duration::from_millis(400),
                cadence: crate::movement::UpdateCadence {
                    walking: Some(Duration::from_secs(2)),
                    airborne: Some(Duration::from_millis(360)),
                    at_rest: None,
                },
            },
        }
    }

    /// How this grid answers a select and tells of a change to an object's
    /// record where the two disagree — measured by the `object-properties`
    /// conformance case on aditi and the local OpenSim (2026-10-09,
    /// `book/src/gridspec/objects.md` § Properties).
    ///
    /// They agree on the outline: a select is answered with the record and
    /// with the object's physics record over the event queue, whoever owns
    /// the object and however often it is selected; a select of a linkset's
    /// root is answered for the root alone; a family request about a child
    /// prim is answered with the root's record; a child's record carries the
    /// root's permission masks; the creation date is in microseconds; and no
    /// edit of a name, a description, a price or a permission is told to
    /// anybody but the session that made it.
    #[must_use]
    pub const fn properties_policy(self) -> PropertiesPolicy {
        match self {
            Self::SecondLife => PropertiesPolicy {
                rename_answered: true,
                contents_change_told_to: ContentsAudience::Selectors,
                strangers_select_resends_object: false,
                deselect_sends_terse: true,
                child_sale: ChildSale::Own,
                new_prim_owner_mask: sl_wire::Permissions::ALL,
                new_prim_last_owner: LastOwner::Nobody,
                ownership_cost: 10,
                textures: RecordTextures::PathAndProfileFaces,
            },
            Self::OpenSim => PropertiesPolicy {
                rename_answered: false,
                contents_change_told_to: ContentsAudience::Writer,
                strangers_select_resends_object: true,
                deselect_sends_terse: false,
                child_sale: ChildSale::Roots,
                new_prim_owner_mask: OPENSIM_ALL_PERMISSIONS,
                new_prim_last_owner: LastOwner::Rezzer,
                ownership_cost: 0,
                textures: RecordTextures::Nothing,
            },
        }
    }

    /// How this grid answers the world map where the two disagree — measured
    /// by the `map-blocks-items` conformance case on aditi and the local
    /// OpenSim (2026-10-08, `book/src/gridspec/world-map.md`).
    ///
    /// They agree on the outline: a block reply echoes the low sixteen bits of
    /// the request's flags and carries a map image id only when those are
    /// zero; water height, agent count and region flags are always zero; a
    /// name search ends with an entry at cell `(0, 0)` carrying the text that
    /// was searched for; a rectangle whose bounds are the wrong way round and
    /// a lone empty cell asked about without the null-sims flag get no reply.
    #[must_use]
    pub const fn map_policy(self) -> MapPolicy {
        match self {
            Self::SecondLife => MapPolicy {
                empty_cells: EmptyCells::Every,
                blocks_per_reply: 255,
                agent_dot_name: DotName::Uuid,
                largest_block_request: Some(MapPolicy::SECOND_LIFE_LARGEST_BLOCK_REQUEST),
                name_match: NameMatch::Prefix,
                shortest_search: 1,
                short_search_alert: None,
                no_match_alert: None,
                layers: MapLayerAnswer::None,
                named_region_sends_agents: false,
                telehubs: TelehubItems::GridWide,
                agent_items: AgentItems::CountedPerCell {
                    cell_m: AgentItems::SECOND_LIFE_CELL_M,
                },
                empty_region_dot_m: 0,
                absent_tile: AbsentTile::Forbidden,
                tile_cache_headers: true,
            },
            Self::OpenSim => MapPolicy {
                empty_cells: EmptyCells::LoneCell,
                blocks_per_reply: MapPolicy::OPENSIM_BLOCKS_PER_REPLY,
                agent_dot_name: DotName::Hash,
                largest_block_request: None,
                name_match: NameMatch::Anywhere,
                shortest_search: 3,
                short_search_alert: Some("Use a search string with at least 3 characters"),
                no_match_alert: Some("No regions found with that name."),
                layers: MapLayerAnswer::WholeGrid,
                named_region_sends_agents: true,
                telehubs: TelehubItems::OwnRegion,
                agent_items: AgentItems::EachAtWholeMetres,
                empty_region_dot_m: 1,
                absent_tile: AbsentTile::BlankTile,
                tile_cache_headers: false,
            },
        }
    }

    /// Which neighbouring regions this grid holds a child agent in, and what
    /// it says when an agent walks into one — measured by scripted `sl-repl`
    /// probes and the `draw-distance`, `neighbour-child-circuits` and
    /// `region-crossing` cases on aditi and the local OpenSim (2026-10-07,
    /// `book/src/gridspec/teleport.md` § Neighbours and crossings).
    ///
    /// Both grids announce a neighbour with an event-queue `EnableSimulator`
    /// and take it away with a `DisableSimulator` down its child circuit, and
    /// both decide which from the draw distance in the agent's `AgentUpdate`.
    /// They read that distance differently. OpenSim adds 64 m to it, holds the
    /// sum between 96 and 255, and keeps every region a square of that
    /// half-width around the *avatar* touches
    /// (`ScenePresence.RegionViewDistance`, `EntityTransferModule.RegionsInView`),
    /// answering a change within a second either way. Second Life compares it
    /// with a figure per neighbour — 128 m for one sharing an edge, 128·√2 m
    /// for one touching at a corner, from a spot eight metres from two borders
    /// — announces within a second, and retires fifty seconds late.
    ///
    /// A **ridden** crossing was measured by `seated-crossing` (2026-10-28):
    /// on both grids the riders are re-sent already seated on the
    /// destination's copy of the vehicle, and the region left kills nothing.
    /// They differ in when the vehicle comes. OpenSim streams a vehicle
    /// stepped over with `llSetPos` down the child circuit up to a tenth of a
    /// second *ahead* of the `CrossedRegion`; Second Life sends it after,
    /// with the rider's arrival.
    #[must_use]
    pub const fn neighbour_policy(self) -> NeighbourViewPolicy {
        match self {
            Self::SecondLife => NeighbourViewPolicy {
                reach: NeighbourReach::RegionSpacing,
                retire_delay: Duration::from_secs(50),
                states_region_size: false,
                crossing_look_at: CrossingLookAt::Facing,
                handshake_on_crossing: true,
                vehicle_handover: VehicleHandover::WithArrival,
                refuses_entry_above_preference: true,
            },
            Self::OpenSim => NeighbourViewPolicy {
                reach: NeighbourReach::SquareAroundAvatar {
                    margin: 64.0,
                    least: 96.0,
                    most: 255.0,
                },
                retire_delay: Duration::ZERO,
                states_region_size: true,
                crossing_look_at: CrossingLookAt::FlightVelocity,
                handshake_on_crossing: false,
                vehicle_handover: VehicleHandover::VehicleFirst,
                refuses_entry_above_preference: false,
            },
        }
    }

    /// What a region says of itself as an agent arrives and afterwards —
    /// measured by `region-arrival` on aditi and the local OpenSim
    /// (2026-10-07, `book/src/gridspec/region-arrival.md`).
    #[must_use]
    pub const fn arrival_policy(self) -> ArrivalPolicy {
        match self {
            Self::SecondLife => ArrivalPolicy {
                product_name: "Mainland / Full Region",
                product_sku: "023",
                colo_name: "aws-us-west-2b",
                cpu_class_id: 1140,
                billable_factor: 1.0,
                child_handshakes: 2,
                health_message: true,
                agent_state_update: true,
                stats_interval: Duration::from_secs(2),
                stat_ids: &[
                    0, 1, 2, 3, 31, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 17, 18, 19, 20, 24,
                    25, 26, 27, 28, 29, 30, 32, 33, 34, 35, 38, 39, 40,
                ],
                frames_per_second: 45.0,
                time_interval: Duration::from_secs(10),
                coarse_interval: Duration::from_millis(1_333),
                coarse_rounding: sl_proto::CoarseRounding::Nearest,
                sun_direction: [0.419_341_44, 0.0, 0.907_828_6],
                sun_phase: 1.114_392_9,
            },
            Self::OpenSim => ArrivalPolicy {
                product_name: "",
                product_sku: "",
                colo_name: "",
                cpu_class_id: 9,
                billable_factor: 0.0,
                child_handshakes: 1,
                health_message: false,
                agent_state_update: false,
                stats_interval: Duration::from_secs(3),
                stat_ids: &[
                    0, 1, 2, 3, 13, 14, 11, 12, 4, 5, 7, 9, 6, 17, 18, 24, 8, 19, 20, 15, 33, 32,
                    27, 21, 22, 23, 25, 26, 31, 38, 34, 35, 36, 37, 39, 40, 30, 10, 16, 28, 29,
                ],
                frames_per_second: 55.0,
                time_interval: Duration::from_millis(2_550),
                coarse_interval: Duration::from_millis(4_545),
                coarse_rounding: sl_proto::CoarseRounding::Down,
                sun_direction: [0.0, 0.0, 0.0],
                sun_phase: 2.665_263,
            },
        }
    }

    /// How a region's ground and wind are sent (`terrain-layerdata`,
    /// 2026-10-08, `book/src/gridspec/terrain.md`).
    #[must_use]
    pub const fn terrain_policy(self) -> TerrainPolicy {
        match self {
            Self::SecondLife => TerrainPolicy {
                land_origin: LandOrigin::AgentPosition,
                land_packing: sl_proto::LayerPacking::KeepWithin(1_200),
                land_encoding: sl_proto::LayerEncoding::REFERENCE,
                wind_start: WindStart::WithTheGround,
                wind_interval: Duration::from_secs(1),
                wind_reliability: sl_proto::Reliability::Unreliable,
                wind_encoding: sl_proto::LayerEncoding {
                    stride: 18,
                    prequant: 6,
                    flat_patches: sl_proto::FlatPatches::Transformed,
                },
            },
            Self::OpenSim => TerrainPolicy {
                land_origin: LandOrigin::AgentPatch,
                land_packing: sl_proto::LayerPacking::CloseOnceOver(890),
                land_encoding: sl_proto::LayerEncoding {
                    flat_patches: sl_proto::FlatPatches::HeaderOnly,
                    ..sl_proto::LayerEncoding::REFERENCE
                },
                wind_start: WindStart::OnTheRegionClock,
                wind_interval: Duration::from_millis(13_636),
                wind_reliability: sl_proto::Reliability::Reliable,
                wind_encoding: sl_proto::LayerEncoding::REFERENCE,
            },
        }
    }

    /// The `SimulatorFeatures` document a stock region of this grid serves —
    /// every key the live grid was measured sending, in the LLSD kind it sent
    /// it in (`simulator-features`, 2026-10-07,
    /// `book/src/gridspec/region-arrival.md`).
    ///
    /// Four things in a live reply are not here, because they are the grid's
    /// own and not its flavour's, and the fake grid fills them in where it
    /// knows them: the `OpenSimExtras` addresses and grid names, the currency
    /// symbol, the voice backend (`VoiceServerType`), and the script syntax
    /// (`LSLSyntaxId`, with Second Life's `LSLSyntaxVersion`), which a region
    /// advertises beside the syntax document it serves
    /// ([`lsl_syntax`](Self::lsl_syntax)).
    #[must_use]
    pub fn stock_simulator_features(self) -> sl_proto::SimulatorFeatures {
        let shared = sl_proto::SimulatorFeatures {
            mesh_rez_enabled: Some(true),
            mesh_upload_enabled: Some(true),
            mesh_xfer_enabled: Some(true),
            bakes_on_mesh_enabled: Some(true),
            avatar_hover_height_enabled: Some(true),
            physics_materials_enabled: Some(true),
            physics_shape_types: Some(sl_proto::PhysicsShapeTypes {
                convex: true,
                none: true,
                prim: true,
            }),
            max_agent_attachments: Some(38),
            max_materials_per_transaction: Some(50),
            ..sl_proto::SimulatorFeatures::default()
        };
        match self {
            Self::SecondLife => sl_proto::SimulatorFeatures {
                animated_objects: Some(sl_proto::AnimatedObjects {
                    max_tris: 100_000,
                    max_agent_attachments: 1,
                }),
                dynamic_pathfinding_enabled: Some(true),
                max_agent_groups: Some(50),
                max_agent_groups_basic: Some(42),
                max_agent_groups_premium: Some(70),
                max_estate_access_ids: Some(750),
                max_estate_managers: Some(20),
                max_texture_resolution: Some(2048),
                render_materials_capability: Some(4.0),
                pbr_terrain_enabled: Some(true),
                pbr_terrain_transforms_enabled: Some(true),
                pbr_material_swatch_enabled: Some(true),
                gltf_enabled: Some(false),
                mirrors_enabled: Some(true),
                no_mod_bypass_support: Some(true),
                // Per region on the live grid; this grid runs no Lua.
                lua_scripts_enabled: Some(false),
                dead_reckoning_distance: Some(20.0),
                dead_reckoning_time: Some(1.0),
                host_name: Some("simhost-fake.sl-fake-grid.invalid".to_owned()),
                ..shared
            },
            Self::OpenSim => sl_proto::SimulatorFeatures {
                animated_objects: Some(sl_proto::AnimatedObjects {
                    max_tris: 150_000,
                    max_agent_attachments: 2,
                }),
                max_agent_groups_basic: Some(60),
                max_agent_groups_premium: Some(60),
                render_materials_capability: Some(3.0),
                menus: Some(sl_proto::DynamicMenus::default()),
                open_sim_extras: Some(sl_proto::OpenSimExtras {
                    export_supported: Some(true),
                    animation_set: Some(true),
                    avatar_skeleton: Some(true),
                    grid_url_alias: Some(String::new()),
                    say_range: Some(20),
                    shout_range: Some(100),
                    whisper_range: Some(10),
                    min_prim_scale: Some(0.001),
                    max_prim_scale: Some(256.0),
                    min_phys_prim_scale: Some(0.01),
                    max_phys_prim_scale: Some(64.0),
                    min_sim_height: Some(-100.0),
                    max_sim_height: Some(50_000.0),
                    min_heightmap: Some(-100.0),
                    max_heightmap: Some(4000.0),
                    // The reciprocal of the 0.0909 s frame, and what the region
                    // multiplies it by to report the 55 a viewer expects.
                    simulator_fps: Some(11.001_1),
                    simulator_fps_factor: Some(4.999_5),
                    simulator_fps_warn_percent: Some(60),
                    simulator_fps_crit_percent: Some(40),
                    ..sl_proto::OpenSimExtras::default()
                }),
                ..shared
            },
        }
    }

    /// The script syntax this grid's regions advertise and serve: each grid's
    /// own document, byte for byte, under the id it advertised for it — Second
    /// Life's with its `LSLSyntaxVersion`, OpenSim's `ScriptSyntax.xml` with
    /// none (see the [`script_syntax`](crate::script_syntax) module docs for why the
    /// live documents rather than one rendered from the script engine's
    /// table).
    #[must_use]
    pub fn lsl_syntax(self) -> LslSyntaxPolicy {
        LslSyntaxPolicy::Serve(match self {
            Self::SecondLife => LslSyntaxDocument::second_life(),
            Self::OpenSim => LslSyntaxDocument::open_sim(),
        })
    }

    /// Whether this grid's `SimulatorFeatures` carries the `OpenSimExtras`
    /// block.
    ///
    /// OpenSim always sends it (`SimulatorFeaturesModule.cs` fills it in
    /// unconditionally, and `GridService` injects the grid-wide URLs into it);
    /// Second Life sends no such key, which is the one structural difference
    /// that reliably tells the two replies apart. What rides in it — the
    /// map-tile server and the currency helper — reaches a viewer on Second
    /// Life by another route, so this is a block to drop rather than a set of
    /// URLs to hide: see the module docs.
    #[must_use]
    pub const fn advertises_open_sim_extras(self) -> bool {
        matches!(self, Self::OpenSim)
    }

    /// The spatial-voice backend this grid's regions serve.
    ///
    /// Second Life is WebRTC. A stock OpenSim region is
    /// [`VoiceBackend::Silent`]: both its voice modules are optional and off by
    /// default, and both answer with the Vivox SIP shape this workspace does
    /// not implement anywhere — so the honest model of the grid nobody
    /// configured is a grid that offers no voice, and every advertisement of it
    /// falls away with the backend. See the [`voice`](crate::voice) module docs.
    #[must_use]
    pub const fn voice_backend(self) -> VoiceBackend {
        match self {
            Self::SecondLife => VoiceBackend::WebRtc,
            Self::OpenSim => VoiceBackend::Silent,
        }
    }

    /// Which grid's inventory answers a session gives where the two differ
    /// — the shape of a folder or item fetch, what a UDP folder removal does
    /// to the parent's version, whether a UDP `FetchInventory` is answered
    /// (`book/src/gridspec/inventory.md` § Fetching, measured by the
    /// `inventory-fetch` census).
    #[must_use]
    pub const fn inventory_dialect(self) -> sl_proto::InventoryDialect {
        match self {
            Self::SecondLife => sl_proto::InventoryDialect::SecondLife,
            Self::OpenSim => sl_proto::InventoryDialect::OpenSim,
        }
    }

    /// How this grid answers the deprecated UDP inventory fetch.
    ///
    /// OpenSim still serves it (`LLClientView.HandleFetchInventoryDescendents`
    /// is wired to the region's inventory service); Second Life dropped it when
    /// inventory moved behind AIS3. The Second Life side is the *refusal* rather
    /// than the silence aditi was measured giving — see the module docs for why
    /// that deviation is deliberate.
    #[must_use]
    pub const fn legacy_udp_inventory(self) -> LegacyUdpInventory {
        match self {
            Self::SecondLife => LegacyUdpInventory::Refused,
            Self::OpenSim => LegacyUdpInventory::Served,
        }
    }

    /// What this grid answers an `AgentWearablesRequest` with — measured by
    /// the `outfits` census on aditi and the local OpenSim (2026-10-20,
    /// `book/src/gridspec/appearance.md` § Outfits).
    #[must_use]
    pub const fn wearables_reply(self) -> crate::agent_requests::WearablesReply {
        match self {
            Self::SecondLife => crate::agent_requests::WearablesReply::Placeholders,
            Self::OpenSim => crate::agent_requests::WearablesReply::Outfit,
        }
    }

    /// How this grid answers a request for god powers — measured by the
    /// `god-tools` census on aditi and the local OpenSim (2026-10-18,
    /// `book/src/gridspec/estate.md` § God tools). OpenSim grants by the
    /// agent's rights; Second Life refused every test account, none of which
    /// is a god, so a god's grant there is not measured and not imitated.
    #[must_use]
    pub const fn god_powers(self) -> crate::god_powers::PowersAnswer {
        match self {
            Self::SecondLife => crate::god_powers::PowersAnswer::Refused,
            Self::OpenSim => crate::god_powers::PowersAnswer::ByRights,
        }
    }

    /// What this grid tells somebody not in god mode who marks a parcel as
    /// content (`ParcelGodMarkAsContent`), or `None` for nothing — measured by
    /// the `god-tools` census (2026-10-18, `book/src/gridspec/estate.md` § God
    /// tools): OpenSim's `ClientOnParcelGodMark` alert, Second Life's silence.
    #[must_use]
    pub const fn mark_content_refusal(self) -> Option<&'static str> {
        match self {
            Self::SecondLife => None,
            Self::OpenSim => Some(crate::god_tools::NOT_PRIVILEGED),
        }
    }

    /// How this grid words its answers to the `UntrustedSimulatorMessage`
    /// capability — measured by the `god-tools` census (2026-10-18,
    /// `book/src/gridspec/estate.md` § God tools): OpenSim's bare statuses,
    /// Second Life's `undef` and `404` "Not Found".
    #[must_use]
    pub const fn untrusted_message_style(self) -> sl_proto::UntrustedMessageStyle {
        match self {
            Self::SecondLife => sl_proto::UntrustedMessageStyle::Llsd,
            Self::OpenSim => sl_proto::UntrustedMessageStyle::Bare,
        }
    }

    /// How the grid stores the name a viewer gives a new or renamed item
    /// ([`ItemNames`]).
    #[must_use]
    pub const fn item_names(self) -> ItemNames {
        match self {
            Self::SecondLife => ItemNames::Corrected,
            Self::OpenSim => ItemNames::Dumped,
        }
    }

    /// How this grid answers "Set Home to Here" and what a landmark it makes
    /// holds — measured by the `landmarks-home` census on aditi and the local
    /// OpenSim (2026-10-19, `book/src/gridspec/teleport.md` § Home and
    /// landmarks).
    ///
    /// OpenSim lets the land's owner and an estate manager set home anywhere
    /// in the region, over either road, and says so in an alert beside the
    /// capability's answer; Second Life refuses a resident on land it does not
    /// own with a keyed alert (`HomeLocationLimits` beside the capability,
    /// `ListValidHomeLocations` over UDP) and echoes the position it was asked
    /// even when refusing.
    #[must_use]
    pub const fn home_policy(self) -> HomePolicy {
        match self {
            Self::SecondLife => HomePolicy {
                capability: sl_proto::HomeLocationStyle::SecondLife,
                managers_may_set_home: false,
                telehub_parcel_open: false,
                udp: HomeNotices {
                    stored: HomeNotice::AgentAlert(HOME_SET),
                    refused: HomeNotice::Alert {
                        message: SL_HOME_LIMITS,
                        key: Some("ListValidHomeLocations"),
                    },
                    outside: HomeNotice::Nothing,
                    no_location: HomeNotice::Nothing,
                },
                capability_notices: HomeNotices {
                    stored: HomeNotice::Alert {
                        message: HOME_SET,
                        key: Some("HomePositionSet"),
                    },
                    refused: HomeNotice::Alert {
                        message: SL_HOME_LIMITS,
                        key: Some("HomeLocationLimits"),
                    },
                    outside: HomeNotice::Nothing,
                    no_location: HomeNotice::Nothing,
                },
                landmark_body: LandmarkBody::SecondLife,
                landmark_masks: [0x7fff_ffff, 0x7fff_ffff, 0x7fff_ffff, 0x7fff_bfff],
                repeat_quiet: Some(std::time::Duration::from_secs(10)),
            },
            Self::OpenSim => HomePolicy {
                capability: sl_proto::HomeLocationStyle::OpenSim,
                managers_may_set_home: true,
                telehub_parcel_open: true,
                udp: HomeNotices {
                    stored: HomeNotice::AgentAlert(HOME_SET),
                    refused: HomeNotice::AgentAlert(OPENSIM_HOME_REFUSED),
                    outside: HomeNotice::AgentAlert("Set Home request failed."),
                    no_location: HomeNotice::AgentAlert("Set Home request failed."),
                },
                capability_notices: HomeNotices {
                    stored: HomeNotice::Alert {
                        message: HOME_SET,
                        key: Some("HomePositionSet"),
                    },
                    refused: HomeNotice::Alert {
                        message: OPENSIM_HOME_REFUSED,
                        key: None,
                    },
                    outside: HomeNotice::Alert {
                        message: "Set Home request failed",
                        key: None,
                    },
                    no_location: HomeNotice::Alert {
                        message: "Set Home request failed",
                        key: None,
                    },
                },
                landmark_body: LandmarkBody::OpenSim,
                landmark_masks: [0x0009_e000, 0x0009_e000, 0x0009_e000, 0x0009_a000],
                repeat_quiet: None,
            },
        }
    }

    /// How this grid announces an inventory item it just created — the item a
    /// take files away.
    ///
    /// Both grids send the legacy UDP `UpdateCreateInventoryItem`, for a
    /// take, a copy, a delete to the Trash and a return alike — measured by
    /// the `object-rez-derez` conformance case on aditi and the local OpenSim
    /// (2026-10-10, `book/src/gridspec/building.md` § Rez and take). Until
    /// then this said Second Life pushed a `BulkUpdateInventory` over the
    /// event queue, which nothing had measured. A grid that does can still be
    /// built ([`FakeGridBuilder::inventory_announcement`](crate::FakeGridBuilder::inventory_announcement)),
    /// and a client has to take either: the bulk form is what Second Life
    /// announces other inventory changes with.
    #[must_use]
    pub const fn inventory_announcement(self) -> InventoryAnnouncement {
        match self {
            Self::SecondLife | Self::OpenSim => InventoryAnnouncement::Legacy,
        }
    }

    /// How this grid takes an object out of a region and puts one back, where
    /// the two disagree — measured by the `object-rez-derez` and
    /// `object-rez-land` conformance cases on aditi and the local OpenSim
    /// (2026-10-10, `book/src/gridspec/building.md`).
    ///
    /// They agree on the outline: every derez that files an item announces it
    /// with the legacy `UpdateCreateInventoryItem`, whose transaction id is
    /// never the derez's, and none sends a `DeRezAck`; a copy leaves the object
    /// standing; a return of the agent's own object files it in its Lost And
    /// Found; a rez sends the object in a full update and leaves a copyable
    /// item where it was; the rezzed object's record carries the creation
    /// date and the masks of the object the item was made from, names the
    /// item, and names the agent as its last owner.
    #[must_use]
    pub const fn rez_policy(self) -> RezPolicy {
        match self {
            Self::SecondLife => RezPolicy {
                object_delete: ObjectDelete::Deletes,
                derez_kill: DerezKill::EveryPrimOnce,
                trash_folder: TrashFolder::Named,
                group_object_trash: GroupObjectTrash::AsAnyOther,
                taken_item_masks: TakenItemMasks::Objects,
                undescribed_take: Some("(No Description)"),
                announcement_states_a_transaction: true,
                rezzed_record_names_folder: true,
                return_notice: ReturnNotice::SecondLife,
                return_notices: ReturnNotices::EachAtOnce,
                sweeps: Sweeps::EachInItsOwnTime,
                no_build_add: NoBuildAlert {
                    text: "You cannot create objects here.  The owner of this land does not \
                           allow it.  Use the land tool to see land ownership.",
                    key: Some("CantCreateObjectParcelPerms"),
                },
                no_build_rez_told: true,
                restore_to_world: RestoreToWorld::Rezzes,
            },
            Self::OpenSim => RezPolicy {
                object_delete: ObjectDelete::Ignored,
                derez_kill: DerezKill::RootTwice,
                trash_folder: TrashFolder::AgentsOwn,
                group_object_trash: GroupObjectTrash::LostAndFound,
                taken_item_masks: TakenItemMasks::Folded,
                undescribed_take: None,
                announcement_states_a_transaction: false,
                rezzed_record_names_folder: false,
                return_notice: ReturnNotice::Server,
                return_notices: ReturnNotices::GatheredAtBackup,
                sweeps: Sweeps::OpenSimFrames,
                no_build_add: NoBuildAlert {
                    text: "You cannot create objects here.",
                    key: None,
                },
                no_build_rez_told: false,
                restore_to_world: RestoreToWorld::Ignored,
            },
        }
    }

    /// What this grid makes of an edit of an object where the two disagree —
    /// measured by the `object-edit` conformance case on aditi and the local
    /// OpenSim (2026-10-10, `book/src/gridspec/building.md` § Editing).
    ///
    /// They agree on the outline: a move and a turn come back in a terse
    /// update and everything else in a full one; a name is kept to 63 bytes
    /// and a description to 127; an `ObjectCategory` is ignored; nobody may
    /// change a base mask, and a next-owner mask without copy keeps transfer;
    /// an undo steps back out of moves, turns and resizes and of nothing
    /// else; a duplicate copies the record, the contents and the creation
    /// date, and names the agent as the copy's last owner.
    #[must_use]
    pub const fn edit_policy(self) -> EditPolicy {
        match self {
            Self::SecondLife => EditPolicy {
                quiet_edits_resend: true,
                takes_whole_transform: true,
                smallest_prim_m: 0.01,
                largest_prim_m: 64.0,
                text: StoredText::Questioned,
                masks: MaskRules::SecondLife,
                deed_refusal: Some(NoBuildAlert {
                    text: "Deed failed because you do not have permission to deed objects for \
                           your group.",
                    key: Some("DeedFailedNoPermToDeedForGroup"),
                }),
                undo_depth: 20,
                copy_flagged_selected: true,
                copy_contents_serial: CopiedSerial::Originals,
                ray_at_nothing: RayAtNothing::CopiesAtItsEnd,
                out_of_world: OutOfWorld::Returned,
                refused_drag: RefusedDrag::Silent,
                refusals: Refusals {
                    move_: RefusedEdit {
                        resent: Resent::Terse,
                        alert: Some(Refusals::CANT_REPOSITION),
                    },
                    turn: RefusedEdit {
                        resent: Resent::Terse,
                        alert: Some(Refusals::CANT_ROTATE),
                    },
                    resize: RefusedEdit {
                        resent: Resent::Full,
                        alert: Some(Refusals::CANT_RESCALE),
                    },
                    shape: RefusedEdit {
                        resent: Resent::Full,
                        alert: Some(NoBuildAlert {
                            text: "You are not allowed to change this shape.",
                            key: None,
                        }),
                    },
                    flags: RefusedEdit {
                        resent: Resent::Full,
                        alert: Some(NoBuildAlert {
                            text: "You don't have permissions to modify that object",
                            key: None,
                        }),
                    },
                    text: RefusedEdit {
                        resent: Resent::Record,
                        alert: None,
                    },
                    sale: RefusedEdit {
                        resent: Resent::Record,
                        alert: None,
                    },
                    undo: UndoRight::Modify,
                    duplicate: Some(NamedAlert {
                        text: "Copy failed because you lack permission to copy the object 'NAME'.",
                        key: Some("NoCopyPermsNoObject"),
                    }),
                    take_copy: Some(NamedAlert {
                        text: "You cannot copy your selection because you do not have \
                               permission to copy the object 'NAME'.",
                        key: Some("NoCopyNoSelCopy"),
                    }),
                    removal: Some(NamedAlert {
                        text: "Removal of the object 'NAME' from the simulator is disallowed \
                               by the permissions system.",
                        key: Some("NoPermsNoRemoval"),
                    }),
                    link: LinkRights::Alerted,
                    member_deed_record: false,
                    contents: ContentsRefusals {
                        script: Some(NoBuildAlert {
                            text: "Not permitted to edit this!",
                            key: Some("NoPermToEdit"),
                        }),
                        remove: Some(NoBuildAlert {
                            text: "Not permitted to edit this.",
                            key: Some("NoPermissionToEdit"),
                        }),
                        copy_out: Some(NoBuildAlert {
                            text: "Not permitted to copy that inventory.",
                            key: Some("NoPermToCopyInventory"),
                        }),
                    },
                },
            },
            Self::OpenSim => EditPolicy {
                quiet_edits_resend: false,
                takes_whole_transform: false,
                smallest_prim_m: 0.001,
                largest_prim_m: 256.0,
                text: StoredText::HexDumped,
                masks: MaskRules::OpenSim,
                deed_refusal: None,
                undo_depth: 5,
                copy_flagged_selected: false,
                copy_contents_serial: CopiedSerial::Advanced,
                ray_at_nothing: RayAtNothing::Ignored,
                out_of_world: OutOfWorld::Kept,
                refused_drag: RefusedDrag::Resent,
                refusals: Refusals {
                    move_: RefusedEdit {
                        resent: Resent::Full,
                        alert: None,
                    },
                    turn: RefusedEdit::SILENT,
                    resize: RefusedEdit::SILENT,
                    shape: RefusedEdit::SILENT,
                    flags: RefusedEdit::SILENT,
                    text: RefusedEdit::SILENT,
                    sale: RefusedEdit {
                        resent: Resent::Nothing,
                        alert: Some(NoBuildAlert {
                            text: "/You don't have permission to set object on sale",
                            key: None,
                        }),
                    },
                    undo: UndoRight::Anyone,
                    duplicate: None,
                    take_copy: Some(NamedAlert {
                        text: "No permission to take copy object NAME",
                        key: None,
                    }),
                    removal: None,
                    link: LinkRights::OpenSims,
                    member_deed_record: true,
                    contents: ContentsRefusals {
                        script: None,
                        remove: None,
                        copy_out: None,
                    },
                },
            },
        }
    }

    /// How this grid keeps media on a prim and answers `ObjectMedia` and
    /// `ObjectMediaNavigate` — measured by the `object-media` conformance case
    /// on aditi and the local OpenSim (2026-10-12, `book/src/gridspec/media.md`
    /// § Media on a prim).
    ///
    /// They agree on the outline: the media is the region's, one record a
    /// face; every request taken moves the version in the prim's `MediaURL`
    /// up by one, naming whoever sent it, changed or not, and sends the prim
    /// in full to everybody; a refused one moves nothing and tells nobody; an
    /// `UPDATE` is for whoever may edit the prim, whatever `perms_control`
    /// says; a navigation of a face that has no media, of a prim that has
    /// none and of a prim the region has not got is refused; an `ObjectImage`
    /// stating another version is not heard; and a `GET` states no media for
    /// a face whose media flag is clear.
    #[must_use]
    pub const fn media_policy(self) -> MediaPolicy {
        match self {
            Self::SecondLife => MediaPolicy {
                answers: MediaAnswers::ErrorMaps,
                unset_version: UnsetVersion::Empty,
                whitelist_always_stated: false,
                update_flags: UpdateFlags::FollowRecords,
                get_forgets_unflagged: false,
                short_update: ShortUpdate::Refused,
                stranger_update: StrangerUpdate::Refused,
                empty_navigation: EmptyNavigation::Refused,
                schemeless_navigation: SchemelessNavigation::Https,
                owner_always_interacts: true,
                empty_whitelist_passes: true,
                cleared_flag_drops_record: true,
                set_flag_lends_record: true,
            },
            Self::OpenSim => MediaPolicy {
                answers: MediaAnswers::BadRequests,
                unset_version: UnsetVersion::ZeroSerial,
                whitelist_always_stated: true,
                update_flags: UpdateFlags::FirstSetOnly,
                get_forgets_unflagged: true,
                short_update: ShortUpdate::FirstFaceKept,
                stranger_update: StrangerUpdate::Announced,
                empty_navigation: EmptyNavigation::Kept,
                schemeless_navigation: SchemelessNavigation::AsSent,
                owner_always_interacts: false,
                empty_whitelist_passes: false,
                cleared_flag_drops_record: false,
                set_flag_lends_record: false,
            },
        }
    }

    /// How this grid keeps the materials on a prim's faces — measured by the
    /// `materials` conformance case on aditi and the local OpenSim
    /// (2026-10-12, `book/src/gridspec/materials.md`).
    ///
    /// They agree that a material id is the region's to give and is written
    /// into the face's texture entry, that a set that changes nothing and
    /// another avatar's set tell nobody, and that an `ObjectImage` neither
    /// sets nor clears a material. They answer a `PUT` and a body they cannot
    /// read differently, list the region's materials or do not, keep the
    /// viewer's default material or do not, hash a material differently, and
    /// only Second Life keeps PBR overrides.
    #[must_use]
    pub const fn material_policy(self) -> MaterialPolicy {
        match self {
            Self::SecondLife => MaterialPolicy {
                put_lists_taken: true,
                get_lists_all: true,
                keeps_blank: true,
                missing_face_told: false,
                empty_put_refused: true,
                unreadable_refused: true,
                replacement_terse: true,
                ids: MaterialIds::Own,
                overrides: true,
            },
            Self::OpenSim => MaterialPolicy {
                put_lists_taken: false,
                get_lists_all: false,
                keeps_blank: false,
                missing_face_told: true,
                empty_put_refused: false,
                unreadable_refused: false,
                replacement_terse: false,
                ids: MaterialIds::OpenSimGenId,
                overrides: false,
            },
        }
    }

    /// What this grid says of a write into a prim's contents — measured by
    /// the `task-inventory` conformance case on aditi and the local OpenSim
    /// (2026-10-12, `book/src/gridspec/building.md` § Contents).
    ///
    /// They agree on the outline: a dropped item is a new item under a new
    /// id that keeps its name, or its name with a number after it where the
    /// prim has one of that name already; a script lands running unless
    /// asked not to; a remove and a move of an item the prim does not hold,
    /// and a script naming an item the agent does not hold, are answered
    /// with nothing; a move leaves a copyable item in the prim, hands the
    /// agent a new item with the legacy announcement, and neither moves the
    /// serial nor tells anybody.
    #[must_use]
    pub const fn contents_policy(self) -> ContentsPolicy {
        match self {
            Self::SecondLife => ContentsPolicy {
                resends: PrimResent::EveryWrite,
                script_start: ScriptStart::MovesSerial,
                stopped_script: StoppedScript::LeftStopped,
                unheld_drop_alert: Some(ContentsPolicy::UNHELD_DROP),
                removed_item: RemovedItem::Gone,
                save_told: SaveTold::Record,
                new_script_body: ContentsPolicy::SECOND_LIFE_NEW_SCRIPT,
            },
            Self::OpenSim => ContentsPolicy {
                resends: PrimResent::ScriptsAndRemovals,
                script_start: ScriptStart::Unmarked,
                stopped_script: StoppedScript::RunAnyway,
                unheld_drop_alert: None,
                removed_item: RemovedItem::FiledInTrash,
                save_told: SaveTold::Alert,
                new_script_body: ContentsPolicy::OPENSIM_NEW_SCRIPT,
            },
        }
    }

    /// Which `changed` a change made from a viewer raises in a prim's
    /// scripts, where the live grids disagree — measured by the
    /// `events/changed-edits` and `events/changed-contents` probes on aditi
    /// and the local OpenSim under both engines (2026-11-03,
    /// `book/src/gridspec/lsl.md` § `changed`: what a viewer's change raises),
    /// and applied where the region takes a viewer's edits and contents
    /// writes.
    ///
    /// They agree on the rest: a face's colour or alpha raises
    /// `CHANGED_COLOR` and any other face field `CHANGED_TEXTURE`, each only
    /// when it changed; a resize raises `CHANGED_SCALE` even to the size the
    /// prim has; a shape `CHANGED_SHAPE`, face media `CHANGED_MEDIA` (a set and
    /// a clear); a light, a name, a description and the phantom flag nothing;
    /// a drop, a rename, a remove, a new script and a save raise
    /// `CHANGED_INVENTORY` in the prim written alone, and an avatar who may not
    /// edit the prim may drop into it only where it allows drops, raising
    /// `CHANGED_ALLOWED_DROP`.
    #[must_use]
    pub const fn change_policy(self) -> ChangePolicy {
        match self {
            Self::SecondLife => ChangePolicy {
                moves: MovesHeard::Nothing,
                child_resize: ChildResizeHeard::TheRoot,
                refused_drop_alert: Some(ChangePolicy::REFUSED_DROP),
            },
            Self::OpenSim => ChangePolicy {
                moves: MovesHeard::OpenSimPosition,
                child_resize: ChildResizeHeard::TheChild,
                refused_drop_alert: None,
            },
        }
    }

    /// How an object that is not worn crosses into a neighbouring region by
    /// itself — measured on OpenSim by the `events/changed-crossing` probe
    /// under YEngine and XEngine (2026-12-10, `book/src/gridspec/lsl.md`
    /// § `changed`); aditi offered no border our avatars could reach with
    /// scripts allowed on both sides, so Second Life's is the reference's
    /// documented one, not a measurement.
    ///
    /// On both, a script's `llSetPos` past an edge with a neighbour beyond
    /// it, a viewer's move there and a physical object's motion over it take
    /// the object into the neighbour, and every prim's scripts hear
    /// `CHANGED_REGION` there, running on with their globals and listens.
    /// OpenSim's `llSetRegionPos` refuses any point outside the region, and
    /// its arriving scripts hear `CHANGED_TELEPORT` as well where the owner's
    /// presence last came by a login or a teleport (in practice: back home
    /// in the region its owner logged in to). Second Life's `llSetRegionPos`
    /// reaches ten metres into the neighbour.
    #[must_use]
    pub const fn object_crossing_policy(self) -> ObjectCrossingPolicy {
        match self {
            Self::SecondLife => ObjectCrossingPolicy {
                region_pos_reach: Some(10.0),
                teleport_bit_from_owner: false,
            },
            Self::OpenSim => ObjectCrossingPolicy {
                region_pos_reach: None,
                teleport_bit_from_owner: true,
            },
        }
    }

    /// How this grid answers a script upload — measured by the
    /// `script-compile` census on aditi and the local OpenSim (2026-10-25,
    /// `book/src/gridspec/lsl.md` § Compiling), and applied by
    /// [`crate::script_compile`].
    ///
    /// Second Life compiles every upload, answers one error at the token
    /// after the fault, stops a script that did not compile, and names the
    /// stored asset. OpenSim compiles as YEngine — every error, at the fault —
    /// compiles no agent-inventory upload, leaves a script that did not
    /// compile without an instance, and names the item's own id.
    #[must_use]
    pub const fn script_compile_policy(self) -> crate::script_compile::CompilePolicy {
        use crate::script_compile::{CompilePolicy, FailedScript, ScriptCompiler, TaskNewAsset};
        match self {
            Self::SecondLife => CompilePolicy {
                compiler: ScriptCompiler::SecondLife,
                compiles_agent_uploads: true,
                failed_script: FailedScript::Stopped,
                task_new_asset: TaskNewAsset::StoredAsset,
            },
            Self::OpenSim => CompilePolicy {
                compiler: ScriptCompiler::YEngine,
                compiles_agent_uploads: false,
                failed_script: FailedScript::NoInstance,
                task_new_asset: TaskNewAsset::ItemId,
            },
        }
    }

    /// Whose script engine this grid's regions run ([`crate::scripts`]): the
    /// words and reach of a run-time error, what becomes of a faulted
    /// script, how memory is counted. OpenSim's is YEngine, its default
    /// engine and the one the probe corpus measures a fake run against
    /// (`probes/results/opensim-yengine/`); XEngine's divergences are rows of
    /// their own in `book/src/gridspec/lsl.md`, not a flavour of this grid.
    #[must_use]
    pub const fn script_engine(self) -> sl_lsl_runtime::vm::EngineFlavour {
        match self {
            Self::SecondLife => sl_lsl_runtime::vm::EngineFlavour::SecondLife,
            Self::OpenSim => sl_lsl_runtime::vm::EngineFlavour::YEngine,
        }
    }

    /// One frame of this grid's simulator, at the rate it was measured to
    /// report (45 a second on Second Life, 55 on OpenSim): the heartbeat step
    /// of a run that wants the live grid's own clock rather than the fake
    /// grid's coarser default ([`RegionConfig::heartbeat`](crate::RegionConfig::heartbeat)) —
    /// a census that counts what a region raises a frame, as Second Life's
    /// held touch, reads the rate off it.
    #[must_use]
    pub fn frame_step(self) -> Duration {
        Duration::from_secs_f64(1.0 / f64::from(self.arrival_policy().frames_per_second))
    }

    /// How this grid turns a held mouse button into a script's touch events —
    /// measured by the `object-touch-grab` conformance case on aditi and the
    /// local OpenSim (2026-10-12, `book/src/gridspec/building.md` § Touch and
    /// grab), and applied by [`crate::touches`].
    ///
    /// Second Life holds a touch open from the press to the release and
    /// raises `touch` on the region's clock, 22.5 a second; OpenSim answers
    /// each message, a `touch` an update. They differ too in what
    /// `llDetectedGrab` and `llDetectedType` read, in what `PASS_NEVER`
    /// means, and in the flags a child of a touch-taking root carries.
    #[must_use]
    pub const fn touch_policy(self) -> crate::touches::TouchPolicy {
        match self {
            Self::SecondLife => crate::touches::TouchPolicy::SECOND_LIFE,
            Self::OpenSim => crate::touches::TouchPolicy::OPENSIM,
        }
    }

    /// How this grid's physics shows in what its scripts hear — measured by
    /// the `events/collision` probe on aditi and the local OpenSim under both
    /// engines (2026-10-25, `book/src/gridspec/lsl.md` § Collisions), and
    /// applied by [`crate::physics`].
    ///
    /// Second Life's object at rest sleeps and stops touching what it lies
    /// on, and a script busy when a collision began hears none of it;
    /// OpenSim's bounces off what it lands on, keeps touching it, and queues
    /// everything for a busy script.
    #[must_use]
    pub const fn physics_policy(self) -> crate::physics::PhysicsPolicy {
        match self {
            Self::SecondLife => crate::physics::PhysicsPolicy::SECOND_LIFE,
            Self::OpenSim => crate::physics::PhysicsPolicy::OPENSIM,
        }
    }

    /// How this grid passes a viewer's effects and sounds on to the other
    /// viewers — measured by the `effects-sounds` conformance case on aditi
    /// and the local OpenSim (2026-10-13, `book/src/gridspec/avatars.md`
    /// § Effects and sounds), and tabulated in [`crate::relays`].
    ///
    /// Second Life sends an effect to everybody in the region, its sender
    /// too, under the sender's name, and drops floating text and a gaze, a
    /// pointing or a beam that does not begin with the sender's id; it sends
    /// a viewer's sound to everybody, wherever the sound is said to be.
    /// OpenSim sends an effect as it came to everybody but the sender — a
    /// message of nothing but gazes and beams only to a camera within 10 m —
    /// and a sound to whoever stands within 100 m of where it is said to be.
    #[must_use]
    pub const fn relay_policy(self) -> crate::relays::RelayPolicy {
        match self {
            Self::SecondLife => crate::relays::RelayPolicy {
                effects_echo: true,
                effects: crate::relays::EffectsVetting::Vetted,
                gaze_camera_range_m: None,
                sound_range_m: None,
                sound_names_a_parent: false,
                script_sounds: crate::relays::ScriptSounds::Messages,
            },
            Self::OpenSim => crate::relays::RelayPolicy {
                effects_echo: false,
                effects: crate::relays::EffectsVetting::AsSent,
                gaze_camera_range_m: Some(crate::relays::OPENSIM_GAZE_RANGE_M),
                sound_range_m: Some(crate::relays::OPENSIM_SOUND_RANGE_M),
                sound_names_a_parent: true,
                script_sounds: crate::relays::ScriptSounds::OnThePrim,
            },
        }
    }

    /// How this grid shows its residents to each other, where the live grids
    /// disagree — measured by the `avatar-presence` and `parcel-privacy`
    /// conformance cases (2026-10-08, `book/src/gridspec/avatars.md`).
    ///
    /// Both send every avatar in a region to every agent in it, however far
    /// off. OpenSim hides an avatar standing on a parcel that turned off
    /// *avatars on other parcels can see* from everybody not on it; on
    /// Second Life our avatars own no land, and that was not measured.
    #[must_use]
    pub const fn presence_policy(self) -> PresencePolicy {
        match self {
            Self::SecondLife => PresencePolicy {
                hides_on_private_parcels: false,
            },
            Self::OpenSim => PresencePolicy {
                hides_on_private_parcels: true,
            },
        }
    }

    /// How this grid streams a region's objects to a viewer, where the live
    /// grids disagree — measured by `object-update-decode` and
    /// `object-handshake-flags` (2026-10-09, `book/src/gridspec/objects.md` §
    /// Updates), and applied by [`crate::interest`].
    ///
    /// Both pack a region's prims into `ObjectUpdateCompressed`s, Second Life
    /// four to a message and OpenSim five, and both probe a viewer that did
    /// not say its cache is empty. Only Second Life keeps each viewer's list
    /// to its draw distance.
    #[must_use]
    pub const fn object_stream_policy(self) -> crate::interest::ObjectStreamPolicy {
        match self {
            Self::SecondLife => crate::interest::ObjectStreamPolicy::SECOND_LIFE,
            Self::OpenSim => crate::interest::ObjectStreamPolicy::OPENSIM,
        }
    }

    /// How this grid wears and takes off attachments, where the live grids
    /// disagree — measured by the `attachments` census on aditi and the local
    /// OpenSim (2026-10-20, `book/src/gridspec/appearance.md` §
    /// Attachments), and tabulated in [`crate::attachments`].
    #[must_use]
    pub const fn attachment_policy(self) -> crate::attachments::AttachmentPolicy {
        match self {
            Self::SecondLife => crate::attachments::AttachmentPolicy {
                replace: crate::attachments::Replace::First,
                alerts_unknown_item: true,
                restated: crate::inventory::InventoryAnnouncement::BulkUpdate,
                appearance_lists_worn: true,
                others_told_owner_modifies: true,
                hud_off_killed_for_others: true,
                teleport_kills_avatar: true,
                returning_keeps_local_id: false,
                update_owner: sl_proto::UpdateOwner::WithSound,
                script_memory: Some(MONO_SCRIPT_MEMORY),
                default_point: 6,
                announces_worn_folder: false,
                announces_saved_asset: true,
            },
            Self::OpenSim => crate::attachments::AttachmentPolicy {
                replace: crate::attachments::Replace::All,
                alerts_unknown_item: false,
                restated: crate::inventory::InventoryAnnouncement::Legacy,
                appearance_lists_worn: false,
                others_told_owner_modifies: false,
                hud_off_killed_for_others: false,
                teleport_kills_avatar: false,
                returning_keeps_local_id: true,
                update_owner: sl_proto::UpdateOwner::WithSoundOrFlags,
                script_memory: None,
                default_point: 5,
                announces_worn_folder: true,
                announces_saved_asset: false,
            },
        }
    }

    /// How this grid passes instant messages, teleport offers and requests on
    /// — measured by the `instant-messages` conformance case and the
    /// `teleport-offer-*`, `teleport-request` and `teleport-lure-*` cases on
    /// aditi and the local OpenSim (2026-10-07 and 2026-10-13,
    /// `book/src/gridspec/chat.md`, `book/src/gridspec/teleport.md`), and
    /// tabulated in [`crate::messages`].
    ///
    /// Second Life rewrites a message to state the sender, drops a viewer's
    /// script dialog, suspends a sender after fourteen messages in a second,
    /// signs what it says "Second Life", keeps an automatic reply to an avatar
    /// that is away, and holds each lure it passes on until it is spent.
    /// OpenSim passes on what the viewer wrote with the time now, passes a
    /// viewer's script dialog on, signs what it says "System", refuses an
    /// automatic reply to an avatar that is away, and packs the offerer's
    /// place into the lure id.
    #[must_use]
    pub const fn im_policy(self) -> crate::messages::ImPolicy {
        use crate::messages::{
            AwayAutoResponse, ImPolicy, Lures, OPENSIM_KEPT_TEXT, OPENSIM_SCRIPT_ESTATE,
            OPENSIM_SIGNATURE, SECOND_LIFE_BURST, SECOND_LIFE_KEPT_TEXT, SECOND_LIFE_SIGNATURE,
            SECOND_LIFE_SUSPENSION, Statement,
        };
        match self {
            Self::SecondLife => ImPolicy {
                statement: Statement::Rewritten,
                viewer_from_task_passed_on: false,
                burst: Some((SECOND_LIFE_BURST, SECOND_LIFE_SUSPENSION)),
                signature: SECOND_LIFE_SIGNATURE,
                kept_text: SECOND_LIFE_KEPT_TEXT,
                away_auto_response: AwayAutoResponse::Kept,
                lures: Lures::Held,
                script_estate: 1,
            },
            Self::OpenSim => ImPolicy {
                statement: Statement::Stamped,
                viewer_from_task_passed_on: true,
                burst: None,
                signature: OPENSIM_SIGNATURE,
                kept_text: OPENSIM_KEPT_TEXT,
                away_auto_response: AwayAutoResponse::Refused,
                lures: Lures::Places,
                script_estate: OPENSIM_SCRIPT_ESTATE,
            },
        }
    }

    /// How this grid hands over what one avatar gives another — measured by
    /// the `inventory-offers` conformance case on aditi and the local OpenSim
    /// (2026-10-22, `book/src/gridspec/inventory.md` § Giving), and tabulated
    /// in [`crate::gifts`].
    ///
    /// Both file the copy when the offer is made. Second Life offers it under
    /// the giver's transaction, announces only a folder's copy, does nothing
    /// with an answer, and tells the giver of a gift to an avatar that is away
    /// in a message and keeps the offer under an id of its own (measured again
    /// 2026-12-03, once the region had dropped the recipient: the October run
    /// gave into the recipient's closing session). OpenSim offers it
    /// under the copy's id after announcing it, passes an answer on and moves
    /// a declined copy to the Trash, and alerts the giver of a gift to an
    /// avatar that is away and keeps the offer.
    #[must_use]
    pub const fn gift_policy(self) -> crate::gifts::GiftPolicy {
        use crate::gifts::{
            AwayGift, GiftAnnouncement, GiftAnswers, GiftPolicy, ObjectGiftFiling, OfferId,
        };
        match self {
            Self::SecondLife => GiftPolicy {
                offer_id: OfferId::Transaction,
                announcement: GiftAnnouncement::FoldersOverEventQueue,
                answers: GiftAnswers::Ignored,
                away: AwayGift::ToldAndKept,
                object_filing: ObjectGiftFiling::OnAccept,
            },
            Self::OpenSim => GiftPolicy {
                offer_id: OfferId::Copy,
                announcement: GiftAnnouncement::EveryCopyOverUdp,
                answers: GiftAnswers::Relayed,
                away: AwayGift::AlertedAndKept,
                object_filing: ObjectGiftFiling::AtOffer,
            },
        }
    }

    /// How this grid runs friendship — measured by the `friends-presence`
    /// conformance case on aditi and the local OpenSim (2026-10-14,
    /// `book/src/gridspec/friends.md`), and tabulated in [`crate::social`].
    ///
    /// Second Life passes an offer on under an id of its own and keeps one for
    /// an avatar that is away until it asks; tells the offerer nothing of a
    /// decline and of an accept only bare, with the accepter online; never
    /// tells a grantee of the see-online right; and points the coarse feed at
    /// a friend tracked with the map right. OpenSim passes an offer on under
    /// the offerer's id and hands a kept one over at login; refuses an offer
    /// to a friend; tells the offerer of either answer from the session of the
    /// two; and makes a calling card for each side of a friendship, and one
    /// for a card offer at once.
    #[must_use]
    pub const fn friends_policy(self) -> crate::social::FriendsPolicy {
        use crate::social::{Acceptance, CardOffers, FriendsPolicy, KeptOffers, OfferForm};
        match self {
            Self::SecondLife => FriendsPolicy {
                offers: OfferForm::Minted,
                decline_told: false,
                offer_to_a_friend_passed_on: true,
                acceptance: Acceptance::Bare,
                masks_see_online: true,
                tracks: true,
                cards: CardOffers::AsSent,
                kept_offers: KeptOffers::Kept,
            },
            Self::OpenSim => FriendsPolicy {
                offers: OfferForm::OfferersId,
                decline_told: true,
                offer_to_a_friend_passed_on: false,
                acceptance: Acceptance::Stated,
                masks_see_online: false,
                tracks: false,
                cards: CardOffers::MadeAtOnce,
                kept_offers: KeptOffers::HandedOverAtLogin,
            },
        }
    }

    /// How this grid runs groups — measured by the `groups` conformance case
    /// on aditi and the local OpenSim (2026-10-14,
    /// `book/src/gridspec/groups.md`), and tabulated in [`crate::groups`].
    ///
    /// Second Life charges for a founding and cuts its name, reads a profile
    /// like a cache, lists no roster over UDP, tells by alerts and failed
    /// balance updates, sends a notice from its sender under an id per
    /// recipient, answers the accounts, invites a member, and deeds only an
    /// object shared with the group. OpenSim founds for free and makes the
    /// group active, answers as the group stands, tells by the active group
    /// and the memberships, sends a notice from the group, and deeds any.
    #[must_use]
    pub const fn groups_policy(self) -> crate::groups::GroupsPolicy {
        use crate::groups::{GroupsPolicy, InvitationForm, StockRoles};
        match self {
            Self::SecondLife => GroupsPolicy {
                founding_fee: crate::groups::SECOND_LIFE_FOUNDING_FEE,
                name_limit: Some(35),
                founding_text: "",
                stock_roles: StockRoles::SecondLife,
                activates_on_join: false,
                stale_profile: true,
                roster_over_udp: false,
                everyone_pairs: false,
                titles_by_role_name: false,
                powers_of_worn_role: false,
                assignment_wears: false,
                roles_to_outsiders: false,
                role_edits_told: false,
                told_by_alerts: true,
                notices_from_group: false,
                accounts_answered: true,
                invites_members: true,
                invitation: InvitationForm::SecondLife,
                deeds_unshared: false,
                refused_move: Some("Can't reposition -- permission denied"),
                chat: crate::chat_sessions::ChatPolicy::second_life(),
            },
            Self::OpenSim => GroupsPolicy {
                founding_fee: 0,
                name_limit: None,
                founding_text: "Group created successfully",
                stock_roles: StockRoles::OpenSim,
                activates_on_join: true,
                stale_profile: false,
                roster_over_udp: true,
                everyone_pairs: true,
                titles_by_role_name: true,
                powers_of_worn_role: true,
                assignment_wears: true,
                roles_to_outsiders: true,
                role_edits_told: true,
                told_by_alerts: false,
                notices_from_group: true,
                accounts_answered: false,
                invites_members: false,
                invitation: InvitationForm::OpenSim,
                deeds_unshared: true,
                refused_move: None,
                chat: crate::chat_sessions::ChatPolicy::opensim(),
            },
        }
    }

    /// How this grid runs profiles, picks and classifieds — measured by the
    /// `profiles` conformance case on aditi and the local OpenSim
    /// (2026-10-15, `book/src/gridspec/profiles.md`), and tabulated in
    /// [`crate::profiles`].
    ///
    /// Second Life states the caption byte and the publish flag, lists the
    /// groups and cuts a text to 500 bytes over UDP, keeps a pick where the
    /// client put it, charges at least L$50 for a listing and tells a
    /// classified's record and click counts unasked. OpenSim echoes an edit of
    /// one's profile, keeps a pick where the agent stands, lists for free,
    /// rates and dates a classified itself and cannot delete one.
    #[must_use]
    pub const fn profiles_policy(self) -> crate::profiles::ProfilesPolicy {
        use crate::profiles::{
            ClassifiedRecord, ListingPrice, OPENSIM_CLASSIFIED_DELETE_FAILED, PickPlace,
            ProfilesPolicy, SECOND_LIFE_INVALID_LISTING_PRICE, SECOND_LIFE_MINIMUM_LISTING_PRICE,
            SECOND_LIFE_UDP_TEXT_LIMIT,
        };
        match self {
            Self::SecondLife => ProfilesPolicy {
                caption: Some(1),
                publish_in_flags: true,
                groups_in_reply: true,
                udp_text_limit: Some(SECOND_LIFE_UDP_TEXT_LIMIT),
                edit_echoed: false,
                pick_place: PickPlace::AsSent {
                    user: crate::profiles::SECOND_LIFE_PICK_USER,
                },
                pick_delete_lists: false,
                listing_price: Some(ListingPrice {
                    minimum: SECOND_LIFE_MINIMUM_LISTING_PRICE,
                    refusal: SECOND_LIFE_INVALID_LISTING_PRICE,
                    payee: crate::profiles::SECOND_LIFE_LISTING_PAYEE,
                }),
                classified_record: ClassifiedRecord::SecondLife,
                classified_told: true,
                classified_delete_fails: None,
            },
            Self::OpenSim => ProfilesPolicy {
                caption: None,
                publish_in_flags: false,
                groups_in_reply: false,
                udp_text_limit: None,
                edit_echoed: true,
                pick_place: PickPlace::WhereTheAgentStands,
                pick_delete_lists: true,
                listing_price: None,
                classified_record: ClassifiedRecord::OpenSim,
                classified_told: false,
                classified_delete_fails: Some(OPENSIM_CLASSIFIED_DELETE_FAILED),
            },
        }
    }

    /// How this grid keeps and serves the mute list — measured by the
    /// `mute-list` conformance case on aditi and the local OpenSim
    /// (2026-10-16, `book/src/gridspec/friends.md` § Mute list), and tabulated
    /// in [`crate::mutes`].
    ///
    /// Second Life keys an entry by its id and leaves a by-name entry's flags
    /// field empty in the file; OpenSim keys an entry by its id and name and
    /// writes every flags field.
    #[must_use]
    pub const fn mutes_policy(self) -> crate::mutes::MutesPolicy {
        use crate::mutes::{MuteKeying, MutesPolicy};
        use sl_proto::ByNameFlagsField;
        match self {
            Self::SecondLife => MutesPolicy {
                keying: MuteKeying::ById,
                by_name_flags: ByNameFlagsField::Empty,
            },
            Self::OpenSim => MutesPolicy {
                keying: MuteKeying::ByIdAndName,
                by_name_flags: ByNameFlagsField::Written,
            },
        }
    }

    /// How this grid answers search — measured by the `search-directory`
    /// conformance case on aditi and the local OpenSim (2026-10-16 and
    /// 2026-12-07, `book/src/gridspec/search.md`), and tabulated in
    /// [`crate::directory`].
    ///
    /// Second Life answers every search from an index of the whole grid;
    /// OpenSim answers people and groups from its account and groups
    /// services, and nothing else.
    #[must_use]
    pub const fn directory_policy(self) -> crate::directory::DirectoryPolicy {
        use crate::directory::{CapPicker, DirectoryPolicy, GroupSearch, PeopleSearch, UdpPicker};
        match self {
            Self::SecondLife => DirectoryPolicy {
                people: PeopleSearch::Index,
                groups: GroupSearch::Index,
                index_searches: true,
                udp_picker: UdpPicker::NilRow,
                cap_picker: CapPicker::Index,
                rest_of_grid: true,
            },
            Self::OpenSim => DirectoryPolicy {
                people: PeopleSearch::AccountService,
                groups: GroupSearch::GroupsService,
                index_searches: false,
                udp_picker: UdpPicker::AccountService,
                cap_picker: CapPicker::AccountService,
                rest_of_grid: false,
            },
        }
    }

    /// How this grid passes local chat on — measured by the `local-chat`
    /// conformance case on aditi and the local OpenSim (2026-10-13,
    /// `book/src/gridspec/chat.md`), and tabulated on
    /// [`ChatPolicy`](crate::chat::ChatPolicy).
    ///
    /// They agree on the three ranges — a whisper's 10 m, a say's 20 m, a
    /// shout's 100 m, measured between the two avatars and never from a
    /// camera — on dropping a line out of range rather than marking it less
    /// audible, on sending a speaker its own line back, on passing on a line
    /// with no text, and on a typing notice carrying no text and none being
    /// sent for a channel.
    #[must_use]
    pub const fn chat_policy(self) -> crate::chat::ChatPolicy {
        use crate::chat::{
            ChatPolicy, ObjectLines, OddViewerTypes, OverBorders, SAY_RANGE_M, TextLimit,
            TypingReach, ViewerDebugChannel,
        };
        match self {
            Self::SecondLife => ChatPolicy {
                odd_viewer_types: OddViewerTypes::Dropped,
                viewer_debug_channel: ViewerDebugChannel::KeepsItsType,
                viewer_negative_channels: false,
                typing: TypingReach::ToAShout,
                // Heard at 18.7 m and not at 36.5 m, whichever of the say
                // functions said it: taken to be a say's reach.
                debug_range_m: Some(SAY_RANGE_M),
                text: TextLimit::WithTheName,
                states_ranges: true,
                over_borders: OverBorders::FromTheHearersRegion,
                object_lines: ObjectLines::AsSaid,
            },
            Self::OpenSim => ChatPolicy {
                odd_viewer_types: OddViewerTypes::PassedOn,
                viewer_debug_channel: ViewerDebugChannel::SaidAsDebug,
                viewer_negative_channels: true,
                typing: TypingReach::Everywhere,
                debug_range_m: None,
                text: TextLimit::CharactersThenBytes,
                states_ranges: false,
                over_borders: OverBorders::DownTheChildCircuit,
                object_lines: ObjectLines::Rewritten,
            },
        }
    }

    /// What this grid makes of a link and a delink — measured by the
    /// `object-link-delink` conformance case on aditi and the local OpenSim
    /// (2026-10-11, `book/src/gridspec/building.md` § Linking).
    ///
    /// They agree on the outline: the first prim a link names is the root; a
    /// link that names a child brings the child's whole set; a link of one
    /// prim does nothing; every prim of a set a link or a delink changed is
    /// sent again in a full update; a delink of a child leaves the rest
    /// linked, and a delink of a root alone makes another prim the root of
    /// the rest.
    #[must_use]
    pub const fn link_policy(self) -> LinkPolicy {
        match self {
            Self::SecondLife => LinkPolicy {
                root_record: RootRecord::WhenSelected,
                newcomers: Newcomers::AfterTheRoot,
                promotes: Promoted::LinkNumberTwo,
                sent: SentOrder::RootLast,
                most_prims: Some(256),
                reach_m: Some(64.0),
                unmodifiable: Some(LinkPolicy::NO_EDIT_PERMISSION),
                most_physical_prims: Some(32),
                events: LinkEvents {
                    newcomers_moved: false,
                    break_link: BreakLinkHeard::TheWholeSet,
                    root_hears_each_child: false,
                    break_all_links_stands_sitters: true,
                    refused_link: RefusedLinkHeard::TheCaller,
                },
            },
            Self::OpenSim => LinkPolicy {
                root_record: RootRecord::Always,
                newcomers: Newcomers::AtTheEnd,
                promotes: Promoted::FirstOfParts,
                sent: SentOrder::RootFirst,
                most_prims: None,
                reach_m: None,
                unmodifiable: None,
                most_physical_prims: None,
                events: LinkEvents {
                    newcomers_moved: true,
                    break_link: BreakLinkHeard::TheChildAlone,
                    root_hears_each_child: true,
                    break_all_links_stands_sitters: false,
                    refused_link: RefusedLinkHeard::Nobody,
                },
            },
        }
    }

    /// How this grid's `GetTexture`, `GetMesh`, `GetMesh2` and `ViewerAsset`
    /// answer as HTTP — measured by the `asset-http` conformance case on
    /// aditi and the local OpenSim (2026-10-12, `book/src/gridspec/assets.md`).
    ///
    /// They agree on more than they differ in: the whole asset is a `200`, a
    /// range it has bytes for a `206` with a `Content-Range`, an end past the
    /// asset is the asset's end, a `HEAD` states the length — and **a range
    /// that starts at or past the end is a `200` with the whole asset**, not
    /// a `416`.
    ///
    /// Two things aditi does are deliberately not imitated. It states
    /// `Content-Encoding: binary/octet-stream`, which a viewer that decodes
    /// content encodings may refuse. And it answers an asset it has not got
    /// — and the four body parts and clothes the test avatar wears — with a
    /// `503` from its proxy ("DNS failure"), which says that beta grid's
    /// proxy cannot reach its store rather than what Second Life says of a
    /// missing asset; the fake grid answers `404`.
    #[must_use]
    pub const fn asset_http_policy(self) -> sl_proto::AssetHttpPolicy {
        match self {
            Self::SecondLife => sl_proto::AssetHttpPolicy {
                ranges: sl_proto::RangeReading::ByteRanges,
                unreadable_status: 404,
                answers_post: false,
                validators: true,
                // No notecard over HTTP (`notecards-gestures`, 2026-10-23).
                refused_keys: (&["notecard_id"], 503),
            },
            Self::OpenSim => sl_proto::AssetHttpPolicy {
                ranges: sl_proto::RangeReading::OpenSim,
                unreadable_status: 400,
                answers_post: true,
                validators: false,
                refused_keys: (&[], 503),
            },
        }
    }

    /// How this grid's `NewFileAgentInventory` answers — measured on aditi
    /// and the local OpenSim (2026-10-13, `book/src/gridspec/assets.md`
    /// § Uploads); [`sl_proto::NewFilePolicy`] has the detail.
    ///
    /// A model's first answer is costed as each grid costs it (2026-12-11,
    /// § A mesh): OpenSim's `ModelCost` ported, Second Life's fitted to what
    /// aditi answered for the census's models. The Second-Life flavour's
    /// words for an animation it cannot read, and for a model header it
    /// cannot read past its first token, are this crate's own: aditi's are
    /// its verifier's Python errors.
    #[must_use]
    pub fn new_file_policy(self) -> sl_proto::NewFilePolicy {
        match self {
            Self::SecondLife => {
                sl_proto::NewFilePolicy::SecondLife(sl_proto::UploadPrices::default())
            }
            Self::OpenSim => sl_proto::NewFilePolicy::OpenSim,
        }
    }

    /// The L$ an account of this grid holds before anything moves it, or
    /// `None` for a grid that keeps no balances.
    ///
    /// The grid's ledger ([`crate::money`]) starts every account here and
    /// keeps what moves it for as long as the grid runs: an upload's price, a
    /// founding fee, a gift, a payment, a purchase. Second Life states the
    /// balance in the first answer of every upload and refuses one it does not
    /// cover; OpenSim's stock money module keeps none, and every balance reads
    /// zero.
    #[must_use]
    pub const fn upload_funds(self) -> Option<i64> {
        match self {
            Self::SecondLife => Some(SECOND_LIFE_UPLOAD_FUNDS),
            Self::OpenSim => None,
        }
    }

    /// How this grid answers a payment and a purchase where its ledger alone
    /// does not say — measured by the `money` conformance census on aditi and
    /// the local OpenSim (2026-10-18, `book/src/gridspec/economy.md`) and the
    /// `events/changed-owner` probe, and tabulated in [`crate::money`].
    ///
    /// Second Life sells at any price, refuses the wrong kind of sale and then
    /// the wrong price by alert, tells the buyer of an original by an alert
    /// keyed `NowOwnObject`, raises `changed(CHANGED_OWNER)` once and refuses
    /// one item of the contents. OpenSim's stock module refuses any price but
    /// L$ 0 by message box, at L$ 0 an object not for sale, the wrong price and
    /// then the wrong kind by agent alert, raises `CHANGED_OWNER` three times
    /// and does not answer a purchase of one item of the contents.
    #[must_use]
    pub const fn money_policy(self) -> crate::money::MoneyPolicy {
        use crate::money::{MoneyPolicy, Purchases};
        match self {
            Self::SecondLife => MoneyPolicy {
                purchases: Purchases::Charged,
                owner_changed_raised: 1,
                refuses_contents_item: true,
            },
            Self::OpenSim => MoneyPolicy {
                purchases: Purchases::FreeOnly,
                owner_changed_raised: 3,
                refuses_contents_item: false,
            },
        }
    }

    /// Where this grid's asset-delivery capabilities are — measured with
    /// [`asset_http_policy`](Self::asset_http_policy).
    #[must_use]
    pub const fn asset_host(self) -> AssetHost {
        match self {
            Self::SecondLife => AssetHost::ItsOwn,
            Self::OpenSim => AssetHost::TheSimulators,
        }
    }

    /// How this grid announces an item a **capability upload** created or
    /// rewrote — which is neither one answer nor how it announces a taken one.
    ///
    /// After a `NewFileAgentInventory` completion both grids say nothing: the
    /// response body carries the whole new item. After an in-place save they
    /// diverge, and it is Second Life that pushes the legacy UDP
    /// `UpdateCreateInventoryItem` while OpenSim stays quiet — the opposite
    /// pairing to [`inventory_announcement`](Self::inventory_announcement).
    /// Every cell is measured rather than reasoned; see the
    /// [`inventory`](crate::inventory) module docs for the table and for what
    /// the push still carries where it survives.
    #[must_use]
    pub const fn upload_announcements(self) -> UploadAnnouncements {
        match self {
            Self::SecondLife => UploadAnnouncements {
                created: UploadAnnouncement::Silent,
                saved: UploadAnnouncement::Legacy,
            },
            Self::OpenSim => UploadAnnouncements::uniform(UploadAnnouncement::Silent),
        }
    }

    /// Who composites this grid's avatars ([`BakePolicy`]).
    ///
    /// Second Life central-bakes; a stock OpenSim region leaves it to each
    /// viewer. Four separate things move with this answer, and moving fewer
    /// than all four leaves avatars silently cloud-shaped — see the
    /// [`bakes`](crate::bakes) module docs.
    #[must_use]
    pub const fn bakes(self) -> BakePolicy {
        match self {
            Self::SecondLife => BakePolicy::ServerSide,
            Self::OpenSim => BakePolicy::ClientSide,
        }
    }

    /// The L$ price list and region object budget this grid answers an
    /// `EconomyDataRequest` with.
    ///
    /// Second Life's is measured (aditi, 2026-09-08, all seventeen fields);
    /// OpenSim's is read off its `SampleMoneyModule` defaults, which are *not*
    /// a table of zeroes — five of the seventeen are the numbers a Linden
    /// simulator was sending when that module was written, and the two grids
    /// still agree on them. Only OpenSim declines to quote a group-creation
    /// price. See the [`economy_policy`](crate::economy_policy) module docs for
    /// both columns side by side.
    #[must_use]
    pub const fn prices(self) -> sl_proto::EconomyData {
        match self {
            Self::SecondLife => crate::economy_policy::second_life_prices(),
            Self::OpenSim => crate::economy_policy::open_sim_prices(),
        }
    }

    /// Whether this grid's login response describes what the account is
    /// entitled to: the benefits package and the maturity *preference*.
    ///
    /// Second Life sends `account_type`, `account_level_benefits` and
    /// `premium_packages`, and separately `agent_region_access`. A stock OpenSim
    /// grid sends none of the four — `agent_region_access` appears nowhere in
    /// its source, and its login service has no notion of a subscription at all.
    ///
    /// The four move together because the reference viewer treats them as one
    /// decision: Firestorm gates its whole benefits init behind
    /// `isInSecondLife()`, because the parse *fails* on a missing field and
    /// insists on both a `Base` and a `Premium` package — so a grid that sent
    /// half of this would make a viewer complain at every login, which is worse
    /// than sending none.
    ///
    /// It leaves the *other* two maturity fields alone. `agent_access` and
    /// `agent_access_max` are sent by both grids; what differs there is that
    /// OpenSim hard-codes them to `M`/`A` for every account while Second Life
    /// answers per account, which is
    /// [`AccountConfig::maturity_ceiling`](crate::AccountConfig::maturity_ceiling)'s
    /// business rather than this knob's.
    #[must_use]
    pub const fn describes_account_entitlements(self) -> bool {
        matches!(self, Self::SecondLife)
    }

    /// The `RegionProtocols` bits this grid claims that are **not** the bake
    /// policy's to claim.
    ///
    /// Only one so far: OpenSim sets bit 63,
    /// [`REGION_PROTOCOL_BAKES_ON_MESH`], on every region handshake. It shares
    /// a field with the central-bake bit and nothing else, which is why the two
    /// halves are contributed separately and OR'd together — a grid told to
    /// bake client-side is still whichever grid it is imitating about Bakes on
    /// Mesh.
    ///
    /// Second Life claims nothing here rather than claiming bit 63 too: the
    /// reference viewer reads that bit as an OpenSim extension and decides the
    /// same question from the grid's identity on Second Life, so whether the
    /// Second Life simulator sets it is unmeasured.
    #[must_use]
    pub const fn region_protocol_bits(self) -> u64 {
        match self {
            Self::SecondLife => 0,
            Self::OpenSim => REGION_PROTOCOL_BAKES_ON_MESH,
        }
    }
}

/// The land products aditi's `ProductInfoRequest` lists, `(sku, name,
/// description)` in SKU order (`search-directory`, 2026-10-16).
const SECOND_LIFE_LAND_PRODUCTS: &[(&str, &str, &str)] = &[
    ("023", "mainland_full", "Mainland / Full Region"),
    ("024", "estate_full", "Estate / Full Region"),
    ("027", "estate_openspace", "Estate / Openspace"),
    (
        "029",
        "estate_homestead_pre20090701",
        "Grandfathered / Homestead",
    ),
    (
        "121",
        "developed_estate_full",
        "Estate / Full Region - Developed",
    ),
    (
        "123",
        "developed_estate_homestead",
        "Estate / Homestead - Developed",
    ),
    (
        "125",
        "developed_estate_openspace",
        "Estate / Openspace - Developed",
    ),
    ("127", "mainland_openspace", "Mainland / Openspace"),
    ("129", "mainland_homestead", "Mainland / Homestead"),
    ("131", "linden_homes", "Linden Homes / Full Region"),
    ("132", "linden_homes_30k", "Linden Homes Full Region 30k"),
    (
        "133",
        "linden_homes_commercial",
        "Linden Homes Commercial Full Region",
    ),
    (
        "141",
        "gaming_estate_full",
        "Estate / Full Region - Skill Gaming",
    ),
    (
        "221",
        "developed_estate_full_30k",
        "Estate / Full Region - Developed 30k",
    ),
    (
        "224",
        "estate_full_grandfathered",
        "Grandfathered / Full Region",
    ),
    ("229", "estate_homestead", "Estate / Homestead"),
    (
        "241",
        "gaming_estate_full_30k",
        "Estate / Full Region - Skill Gaming 30k",
    ),
    (
        "324",
        "estate_full_buydown",
        "Estate / Full Region - Buy Down",
    ),
    (
        "329",
        "estate_homestead_buydown",
        "Estate / Homestead - Buy Down",
    ),
    (
        "424",
        "estate_full_grandfathered_30k",
        "Grandfathered / Full Region 30k",
    ),
    (
        "524",
        "estate_full_buydown_30k",
        "Estate / Full Region - Buy Down 30k",
    ),
    ("624", "estate_full_30k", "Estate / Full Region 30k"),
    ("733", "events_pro", "Estate / Events Pro"),
    ("833", "events_pro_30k", "Estate / Events Pro 30k"),
    (
        "841",
        "gaming_events_elite",
        "Estate / Events Elite - Skill Gaming",
    ),
    ("844", "events_elite", "Estate / Events Elite"),
];

/// What aditi's seed refused of the client's requested capabilities.
pub const SECOND_LIFE_REFUSED_CAPABILITIES: &[&str] = &["ObjectAnimation", "UploadBakedTexture"];

/// What the local OpenSim's seed refused of the client's requested
/// capabilities: AIS3 and the library fetches, every experience capability,
/// voice (no voice module), the group-invite and offline-message capabilities
/// (OpenSim does both over UDP), the central-bake trigger, the two reads
/// of a prim's contents over HTTP (OpenSim lists them over UDP and `Xfer`, and
/// has no experience to say a script is under), and the four profile
/// capabilities (OpenSim reads and writes profiles over UDP only, and has no
/// display names to set; `profiles`, 2026-10-15), and the land products
/// (`ProductInfoRequest`: OpenSim answers no land search to name a type in;
/// `search-directory`, 2026-10-16), and the region's PBR terrain overrides
/// (`ModifyRegion`: OpenSim has no PBR terrain; `terrain-editing`,
/// 2026-10-18), and the Marketplace's listing service (`DirectDelivery`:
/// OpenSim has no marketplace, while Second Life grants it to a storeless
/// avatar and answers its every route `404 Not found`;
/// `marketplace-direct-delivery`, 2026-10-19), and the avatars' render info
/// (`AvatarRenderInfo`: OpenSim takes no complexity reports, while Second
/// Life grants it to a seed request that names it; `avatar-render-info`,
/// 2026-10-21).
pub const OPENSIM_REFUSED_CAPABILITIES: &[&str] = &[
    "AcceptFriendship",
    "AcceptGroupInvite",
    "AgentExperiences",
    "AgentProfile",
    "AvatarRenderInfo",
    "ChatSessionRequest",
    "DeclineFriendship",
    "DeclineGroupInvite",
    "DirectDelivery",
    "DispatchRegionInfo",
    "ExperiencePreferences",
    "ExperienceQuery",
    "FetchLib2",
    "FetchLibDescendents2",
    "FindExperienceByName",
    "GetAdminExperiences",
    "GetCreatorExperiences",
    "GetExperienceInfo",
    "GetExperiences",
    "GetMetadata",
    "GroupAPIv1",
    "GroupExperiences",
    "IncrementCOFVersion",
    "InterestList",
    "InventoryAPIv3",
    "InventoryThumbnailUpload",
    "IsExperienceAdmin",
    "IsExperienceContributor",
    "LibraryAPIv3",
    "ModifyMaterialParams",
    "ModifyRegion",
    "ObjectAnimation",
    "ParcelVoiceInfoRequest",
    "ProductInfoRequest",
    "ProvisionVoiceAccountRequest",
    "ReadOfflineMsgs",
    "RegionExperiences",
    "RegionSchedule",
    "RequestTaskInventory",
    "SearchStatRequest",
    "SendPostcard",
    "SendUserReport",
    "SendUserReportWithScreenshot",
    "SetDisplayName",
    "UpdateAvatarAppearance",
    "UpdateExperience",
    "UpdateMaterialAgentInventory",
    "UpdateMaterialTaskInventory",
    "UploadAgentProfileImage",
    "UserInfo",
    "VoiceSignalingRequest",
];

/// The L$ an account of a Second-Life-flavoured grid starts with
/// ([`ImitatedGrid::upload_funds`]).
pub const SECOND_LIFE_UPLOAD_FUNDS: i64 = 10_000;

/// `max-agent-groups` on a stock OpenSim grid: its login service's
/// `MaxAgentGroups` default, which the local grid answered (2026-10-04).
pub const OPENSIM_MAX_AGENT_GROUPS: u32 = 42;

/// The sequence id Second Life gives the parcel it pushes back after an edit:
/// the reference viewer's `SELECTED_PARCEL_SEQ_ID`.
pub const SELECTED_PARCEL_SEQUENCE_ID: i32 = -10_000;

/// What Second Life alerts an agent that divides land it may not
/// (`parcel-divide-join-refused` on aditi, 2026-12-07, a group's sandbox).
const SL_DIVIDE_REFUSED: &str =
    "Cannot subdivide land.\nYou do not have permission to subdivide your group land.";

/// How a grid labels a region's default day ([`ImitatedGrid::stock_day`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StockDay {
    /// The day cycle's name.
    pub name: &'static str,
    /// The environment version reported with it.
    pub env_version: i32,
}

/// What a grid answers an accepted environment set or reset with
/// ([`ImitatedGrid::environment_change_reply`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvironmentChangeReply {
    /// The environment now in force.
    Settings,
    /// A verdict and nothing else.
    Bare,
}

/// The estate flags a stock OpenSim estate states in its `estateupdateinfo`
/// (`estate` census, 2026-10-17): `EstateManagementModule.GetEstateFlags`
/// over `EstateSettings`' defaults — landmarks, set-home, the parcel access
/// override (`TaxFree` off), public access (bits 15 and 17), direct teleport,
/// parcel changes and voice. Second Life's is unmeasured, as no test avatar
/// may read an estate's record there, and taken to be the same.
pub const STOCK_ESTATE_FLAGS: u32 = 0x1412_8026;

/// The region flags both live grids' stock regions were measured sending in
/// their handshake (2026-10-07): landmarks and set-home allowed, direct
/// teleport, parcel changes and voice allowed, externally visible, and bit 5.
/// (The aditi sandbox added bit 9 to these.)
pub const STOCK_REGION_FLAGS: u32 = 0x1410_8026;

/// How a region's ground and wind are sent
/// ([`ImitatedGrid::terrain_policy`]).
///
/// Both live grids send the whole ground of the agent's region and of every
/// neighbour it is shown, reliably, nearest first, and go on sending the wind
/// as two patches at position `(0, 0)`; neither sends a cloud or a water
/// layer. Everything else here is where they part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerrainPolicy {
    /// What "nearest" is measured from.
    pub land_origin: LandOrigin,
    /// How many land patches go into one `LayerData`.
    pub land_packing: sl_proto::LayerPacking,
    /// How a land patch is written.
    pub land_encoding: sl_proto::LayerEncoding,
    /// When an arriving root agent gets its first wind.
    pub wind_start: WindStart,
    /// How far apart the wind messages are. OpenSim's is 150 frames of its
    /// eleven a second.
    pub wind_interval: Duration,
    /// Whether a wind message is sent reliably.
    pub wind_reliability: sl_proto::Reliability,
    /// How a wind patch is written.
    pub wind_encoding: sl_proto::LayerEncoding,
}

impl TerrainPolicy {
    /// How the ground is streamed at an agent placed at `(east, north)`
    /// region metres.
    #[must_use]
    pub fn land_stream(&self, east: f32, north: f32) -> sl_proto::TerrainStream {
        let cells = crate::terrain::PATCH_CELLS_M;
        let nearest_to = match self.land_origin {
            LandOrigin::AgentPosition => (east, north),
            LandOrigin::AgentPatch => (
                (east / cells).floor().mul_add(cells, cells / 2.0),
                (north / cells).floor().mul_add(cells, cells / 2.0),
            ),
        };
        sl_proto::TerrainStream {
            nearest_to,
            packing: self.land_packing,
            encoding: self.land_encoding,
        }
    }

    /// The wind a region goes on sending, given the wind layer's patches —
    /// or none for a region with no wind.
    #[must_use]
    pub fn wind_feed(&self, patches: Vec<sl_proto::TerrainPatch>) -> Option<sl_proto::WindFeed> {
        (!patches.is_empty()).then_some(sl_proto::WindFeed {
            interval: self.wind_interval,
            patches,
            encoding: self.wind_encoding,
            reliability: self.wind_reliability,
        })
    }
}

/// What the ground is sent outwards from ([`TerrainPolicy::land_origin`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LandOrigin {
    /// Where the agent stands: Second Life, roughly — its order is nearest
    /// first with a patch here and there out of turn, and not the same twice.
    AgentPosition,
    /// The patch the agent is in, distances counted in whole patches:
    /// OpenSim, exactly.
    AgentPatch,
}

/// When an arriving root agent gets its first wind
/// ([`TerrainPolicy::wind_start`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindStart {
    /// Behind the last message of the ground, and then on the region's clock.
    WithTheGround,
    /// Whenever the region's clock next says, up to an interval away.
    OnTheRegionClock,
}

/// What a region says of itself as an agent arrives, and on a timer after
/// ([`ImitatedGrid::arrival_policy`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArrivalPolicy {
    /// The stock Full Region's `ProductName` in the handshake. A region
    /// configured as another product keeps that product's own name.
    pub product_name: &'static str,
    /// The stock Full Region's `ProductSKU`.
    pub product_sku: &'static str,
    /// The handshake's `ColoName`: the data centre.
    pub colo_name: &'static str,
    /// The handshake's `CPUClassID`.
    pub cpu_class_id: i32,
    /// The handshake's `BillableFactor`.
    pub billable_factor: f32,
    /// How many `RegionHandshake`s a child circuit is sent as it opens.
    pub child_handshakes: u8,
    /// Whether an arrival is told the agent's health (`HealthMessage`).
    pub health_message: bool,
    /// Whether an arrival is pushed an `AgentStateUpdate` over the event
    /// queue, naming preferences that are not the stored ones.
    pub agent_state_update: bool,
    /// How far apart the `SimStats` are.
    pub stats_interval: Duration,
    /// The statistic ids a `SimStats` carries, in the order the grid sends
    /// them.
    pub stat_ids: &'static [u32],
    /// The frame rate the statistics report: the live grids' own, 45 and 55.
    pub frames_per_second: f32,
    /// How far apart the `SimulatorViewerTimeMessage`s are.
    pub time_interval: Duration,
    /// How far apart the `CoarseLocationUpdate`s are.
    pub coarse_interval: Duration,
    /// How a position is cut down to a coarse entry: Second Life rounds,
    /// OpenSim cuts off.
    pub coarse_rounding: sl_proto::CoarseRounding,
    /// The sun direction the time message carries; OpenSim's is zero.
    pub sun_direction: [f32; 3],
    /// The sun phase the time message carries.
    pub sun_phase: f32,
}

impl ArrivalPolicy {
    /// The region's periodic telemetry: the statistics of an idle region with
    /// one agent in it, and the time as of `unix_usec`.
    #[must_use]
    pub fn telemetry(
        &self,
        identity: &sl_proto::RegionIdentity,
        object_capacity: u32,
        unix_usec: u64,
    ) -> sl_proto::RegionTelemetry {
        let [x, y, z] = self.sun_direction;
        let zero = sl_proto::Vector {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        };
        sl_proto::RegionTelemetry {
            // The region's heartbeat sends them, every root agent in the region
            // at once, with the dilation its ticks kept ([`crate::heartbeat`]).
            stats_interval: None,
            stats: sl_proto::RegionStats {
                grid_coordinates: identity.grid_coordinates,
                region_flags: identity.region_flags,
                object_capacity,
                region_flags_extended: identity.region_flags_extended,
                stats: self
                    .stat_ids
                    .iter()
                    .map(|id| {
                        let stat = sl_proto::SimStatId::from_id(*id);
                        let value = match stat {
                            sl_proto::SimStatId::TimeDilation => 1.0,
                            sl_proto::SimStatId::SimFps | sl_proto::SimStatId::PhysicsFps => {
                                self.frames_per_second
                            }
                            _ => 0.0,
                        };
                        (stat, value)
                    })
                    .collect(),
            },
            time_interval: self.time_interval,
            time: sl_proto::SimulatorTime {
                usec_since_start: unix_usec,
                sec_per_day: 14_400,
                sec_per_year: 158_400,
                sun_direction: sl_proto::Vector { x, y, z },
                sun_phase: self.sun_phase,
                sun_ang_velocity: zero,
            },
            coarse_interval: Some(self.coarse_interval),
            coarse_rounding: self.coarse_rounding,
        }
    }
}

/// Which neighbours a grid holds for an agent and how it hands the agent to
/// one ([`ImitatedGrid::neighbour_policy`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NeighbourViewPolicy {
    /// How the agent's draw distance decides whether a neighbour is held.
    pub reach: NeighbourReach,
    /// How long after the draw distance stopped reaching a neighbour its child
    /// circuit is retired. A neighbour reached again in the meantime is kept.
    pub retire_delay: Duration,
    /// Whether an `EnableSimulator` and a `CrossedRegion` state the region's
    /// size (`RegionSizeX` / `RegionSizeY`).
    pub states_region_size: bool,
    /// What a `CrossedRegion`'s `LookAt` holds.
    pub crossing_look_at: CrossingLookAt,
    /// Whether the region crossed into sends its `RegionHandshake` again as
    /// the child circuit becomes the root. OpenSim's said everything it had
    /// to when the child circuit opened.
    pub handshake_on_crossing: bool,
    /// How a vehicle carrying the agent is handed over
    /// ([`FakeGrid::cross_vehicle`](crate::FakeGrid::cross_vehicle)).
    pub vehicle_handover: VehicleHandover,
    /// Whether an agent is kept out of a neighbour rated above its maturity
    /// preference. Second Life keeps it at the border and tells it with
    /// [`MATURITY_ENTRY_REFUSAL_ALERT`], again every ten seconds for as long
    /// as it pushes on (`region-entry-refused`, 2027-01-02); OpenSim has no
    /// such check.
    pub refuses_entry_above_preference: bool,
}

impl NeighbourViewPolicy {
    /// Whether a draw distance of `far` metres reaches the neighbour
    /// `(dx, dy)` region slots away, for an avatar standing at `(x, y)` in its
    /// own region.
    #[must_use]
    pub fn reaches(&self, far: f32, avatar: (f32, f32), slots: (i16, i16)) -> bool {
        /// A region's side in metres.
        const SIDE: f32 = 256.0;
        let (dx, dy) = (f32::from(slots.0), f32::from(slots.1));
        match self.reach {
            NeighbourReach::RegionSpacing => far >= (SIDE / 2.0) * dx.hypot(dy),
            NeighbourReach::SquareAroundAvatar {
                margin,
                least,
                most,
            } => {
                let view = (far + margin).clamp(least, most);
                // The neighbour's rectangle, in the avatar's region's metres,
                // against the square of half-width `view` around the avatar:
                // they touch unless one lies wholly past the other on an axis.
                let touches = |at: f32, slot: f32| {
                    let low = slot * SIDE;
                    at + view >= low && at - view <= low + SIDE
                };
                touches(avatar.0, dx) && touches(avatar.1, dy)
            }
        }
    }
}

/// How a draw distance is read as reaching a neighbouring region
/// ([`NeighbourViewPolicy::reach`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NeighbourReach {
    /// Second Life: the draw distance has to be at least half the distance
    /// between the two regions' centres — 128 m for a region sharing an edge,
    /// 128·√2 m for one touching at a corner — wherever the avatar stands.
    RegionSpacing,
    /// OpenSim: the draw distance plus `margin`, held between `least` and
    /// `most`, is the half-width of a square around the avatar; a neighbour
    /// that square touches is held.
    SquareAroundAvatar {
        /// Added to the draw distance.
        margin: f32,
        /// The smallest half-width.
        least: f32,
        /// The largest half-width.
        most: f32,
    },
}

/// What a `CrossedRegion`'s `LookAt` holds
/// ([`NeighbourViewPolicy::crossing_look_at`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrossingLookAt {
    /// Second Life: the unit direction the agent crossed in.
    Facing,
    /// OpenSim: the agent's horizontal velocity when it crossed flying, and
    /// zero when it walked.
    FlightVelocity,
}

/// How a vehicle and its riders are handed to the region across a border
/// ([`NeighbourViewPolicy::vehicle_handover`]).
///
/// On both grids the agent arrives already seated on the destination's copy
/// (the destination inherits the sit with the agent; there is no unsit and
/// no resit) and the region left sends no `KillObject` — the client drops
/// its stale copies when the destination's arrive under the same full ids.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VehicleHandover {
    /// OpenSim, for a vehicle stepped over with `llSetPos`: the destination
    /// streams the vehicle and the other riders down its child circuit
    /// *before* the `CrossedRegion` (`SceneObjectGroup.CrossAsync` crosses
    /// the object, then its avatars).
    VehicleFirst,
    /// Second Life: the vehicle comes *after* the `CrossedRegion`, with the
    /// rider's arrival — 75 ms after it for one rider, in one burst with its
    /// own seated avatar for the other.
    WithArrival,
}

/// The alert a stored Set-Home is answered with on both grids. OpenSim's
/// `LandManagementModule` notes that the text has to be exactly this, or the
/// reference viewer does not save its home screenshot.
pub const HOME_SET: &str = "Home position set.";

/// OpenSim's refusal of a Set-Home on land the agent may not make its home,
/// verbatim from its `LandManagementModule`.
pub const OPENSIM_HOME_REFUSED: &str =
    "You are not allowed to set your home location in this parcel.";

/// Second Life's refusal of a Set-Home on land the agent may not make its
/// home, as aditi words it under both of its keys.
pub const SL_HOME_LIMITS: &str =
    "You can only set your 'Home Location' on your land or at a mainland Infohub.";

/// What a grid tells an agent about a Set-Home, beside or instead of an
/// answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeNotice {
    /// Nothing at all.
    Nothing,
    /// An `AgentAlertMessage` of this text.
    AgentAlert(&'static str),
    /// An `AlertMessage` of this text, keyed where the grid keys it.
    Alert {
        /// The text.
        message: &'static str,
        /// The reference viewer's notification key, in an `AlertInfo`.
        key: Option<&'static str>,
    },
}

/// What a grid tells an agent about each outcome of one road of Set-Home.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HomeNotices {
    /// The location was stored.
    pub stored: HomeNotice,
    /// The location was refused by the set-home rule.
    pub refused: HomeNotice,
    /// The location is outside the region.
    pub outside: HomeNotice,
    /// The request named no location.
    pub no_location: HomeNotice,
}

/// How a grid writes a landmark's body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LandmarkBody {
    /// `region_id` and `local_pos` to two decimals.
    SecondLife,
    /// `region_id`, `local_pos` as its floats print and `region_handle`
    /// (`InventoryAccessModule.GenerateLandmark`).
    OpenSim,
}

/// How a grid answers "Set Home to Here" and what its landmarks hold
/// ([`ImitatedGrid::home_policy`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HomePolicy {
    /// How the `HomeLocation` capability words its answers.
    pub capability: sl_proto::HomeLocationStyle,
    /// Whether an estate manager may set home anywhere in the region
    /// (OpenSim's `IsAdministrator`); the land's owner always may.
    pub managers_may_set_home: bool,
    /// Whether anybody may set home on the parcel holding the region's
    /// telehub (OpenSim's `LandManagementModule.ClientOnSetHome`, its rule
    /// (d): the live Default Region's telehub stands on its one parcel, so
    /// the `estate` census's resident sets home there). Second Life's rule is
    /// unmeasured, and the land's owner alone is what was measured there.
    pub telehub_parcel_open: bool,
    /// What the UDP `SetStartLocationRequest` is answered with.
    pub udp: HomeNotices,
    /// What is told beside the capability's answer.
    pub capability_notices: HomeNotices,
    /// How a landmark's body is written.
    pub landmark_body: LandmarkBody,
    /// A new landmark's base, owner, group and everyone masks (the next
    /// owner's is the creator's to ask).
    pub landmark_masks: [u32; 4],
    /// How long after telling an agent something about its home the grid
    /// leaves the same notice unsaid: aditi sent no second `HomeLocationLimits`
    /// 6 s after the first and sent one 18 s after; ten seconds is a bound
    /// between the two, not a measured figure.
    pub repeat_quiet: Option<std::time::Duration>,
}

impl Default for HomePolicy {
    /// The Second Life policy, matching the default flavour.
    fn default() -> Self {
        ImitatedGrid::SecondLife.home_policy()
    }
}

/// How a grid runs and refuses a teleport
/// ([`ImitatedGrid::teleport_policy`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TeleportPolicy {
    /// The `TeleportProgress` lines sent between the `TeleportStart` and the
    /// `TeleportFinish` of an inter-region teleport, in order. A refusal cuts
    /// the list short where the grid found out: an unknown region after the
    /// first, a region the agent may not enter after the last.
    pub progress: &'static [&'static str],
    /// Whether a home or landmark teleport opens with a line naming its kind
    /// (`sending_home`, `sending_landmark`) ahead of
    /// [`progress`](Self::progress).
    pub names_the_kind: bool,
    /// The flags added to the request's own on a local teleport's
    /// `TeleportStart` and `TeleportLocal` — of a teleport to a location or a
    /// lure: a home or a landmark teleport that turns out to be local carries
    /// its kind alone on Second Life (`landmarks-home`, 2026-10-19).
    pub local_flags: u32,
    /// The flags a home or a landmark teleport carries beside its kind:
    /// OpenSim's `SET_LAST_TO_TARGET` (`EntityTransferModule.TeleportHome`,
    /// `Scene.RequestTeleportLandmark`), nothing on Second Life.
    pub kind_flags: u32,
    /// Which way a `TeleportLocal` says the agent faces.
    pub local_look_at: LocalLookAt,
    /// The `LocationID` of a `TeleportFinish`.
    pub finish_location_id: u32,
    /// Whether a `TeleportFinish` states the destination region's size.
    pub finish_states_region_size: bool,
    /// How a refusal reaches the client.
    pub refusals: RefusalTransport,
    /// The reason given for a region handle no region answers to.
    pub unknown_region: &'static str,
    /// The reason given for a landmark asset the grid does not hold.
    pub unknown_landmark: &'static str,
    /// The reason given for a home teleport by an agent with no home. Second
    /// Life's is not measured (every test avatar has a home) and stays the
    /// key the fake grid always sent.
    pub no_home: &'static str,
    /// The reason given for accepting a lure the grid does not hold, or
    /// `None` for a grid that answers it with nothing at all. Second Life
    /// says nothing — a lure nobody offered and one its target had declined
    /// both went unanswered, and the client's own deadline ended each (a lure
    /// whose offerer had logged out was still honoured). OpenSim's lure id
    /// *is* the destination, so the only lure it cannot honour is one naming
    /// a region that does not exist.
    pub unknown_lure: Option<&'static str>,
    /// The progress line an accepted lure opens with, ahead of
    /// [`progress`](Self::progress) and on a local one too. Second Life sends
    /// `completing` — first, whatever the name suggests.
    pub lure_line: Option<&'static str>,
    /// Which flags a `TeleportFinish` carries.
    pub finish_flags: FinishFlags,
    /// What a `TeleportCancel` that arrives before the finish is answered
    /// with.
    pub cancel: CancelAnswer,
    /// Whether a location teleport into a region rated above the agent's
    /// maturity preference is refused. Second Life refuses it with
    /// `RegionTPAccessBlocked` (a home teleport is let through); OpenSim has
    /// no such check.
    pub enforces_maturity_preference: bool,
    /// The flags of a scripted teleport to global coordinates
    /// (`llTeleportAgentGlobalCoords`, `experience/powers`): Second Life's
    /// `VIA_GLOBAL_COORDS`, OpenSim's `VIA_LOCATION` as for every other.
    pub scripted_global_flags: u32,
    /// What a scripted teleport tells the avatar it moved.
    pub scripted_alert: ScriptedTeleportAlert,
    /// Where a teleport into a parcel with a landing point lands.
    pub landing: LandingRouting,
    /// The reason a teleport routed no closer to its aim fails with
    /// (Second Life's measured on aditi, OpenSim's
    /// `ScenePresence.CheckLocalTPLandingPoint`).
    pub no_closer: &'static str,
}

/// The reason Second Life gives for refusing a region above the agent's
/// maturity preference, and the alert key it repeats it under
/// ([`TeleportPolicy::enforces_maturity_preference`]).
pub const MATURITY_REFUSAL_REASON: &str = "You aren't allowed in that Region due to your \
     maturity Rating. You may need to validate your age and/or install the latest Viewer. \
     Please go to the Knowledge Base for details on accessing areas with this maturity Rating.";

/// The alert key of a maturity refusal ([`MATURITY_REFUSAL_REASON`]).
pub const MATURITY_REFUSAL_ALERT: &str = "RegionTPAccessBlocked";

/// The alert key of a maturity refusal at a border, whose text is
/// [`MATURITY_REFUSAL_REASON`] too
/// ([`NeighbourViewPolicy::refuses_entry_above_preference`]).
pub const MATURITY_ENTRY_REFUSAL_ALERT: &str = "RegionEntryAccessBlocked";

impl TeleportPolicy {
    /// The `ExtraParams` of a maturity refusal's alert: an LLSD map naming the
    /// refusing region's `SimAccess`, serialized as Second Life sends it.
    #[must_use]
    pub fn maturity_refusal_params(region_access: u8) -> String {
        format!(
            "<? LLSD/XML ?>\n<llsd><map><key>_region_access</key><integer>{region_access}\
             </integer></map></llsd>\n"
        )
    }
}

/// Which flags a `TeleportFinish` carries
/// ([`TeleportPolicy::finish_flags`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FinishFlags {
    /// The flags of the teleport it finishes: its kind (Second Life).
    TheKind,
    /// `VIA_LOCATION` whatever kind of teleport it finishes, keeping only the
    /// flying bit of the request's own flags (OpenSim:
    /// `EventQueueGetHandlers.TeleportFinishEvent`).
    ViaLocation,
}

/// What a scripted teleport tells the avatar it moved
/// ([`TeleportPolicy::scripted_alert`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptedTeleportAlert {
    /// An alert naming the object, the parcel it stands on and its owner, for
    /// the first teleport after each grant (Second Life, `experience/powers`).
    NamesTheObject,
    /// Nothing (OpenSim).
    Silent,
}

/// Where a teleport into a parcel with a landing point lands
/// ([`TeleportPolicy::landing`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LandingRouting {
    /// On the landing point, for anyone but the parcel's owner and for every
    /// teleport but a lure, failing a local one that would not bring the
    /// avatar closer to its aim (Second Life).
    ToTheLandingPoint,
    /// At the aim: the local OpenSim allows direct teleport
    /// (`AllowDirectTeleport`).
    Direct,
}

/// Which way a `TeleportLocal` says the agent faces
/// ([`TeleportPolicy::local_look_at`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalLookAt {
    /// The direction the request asked for, flattened to the horizontal, and
    /// east when that leaves nothing (OpenSim).
    Requested,
    /// The unit vector from the landing position towards the region's origin,
    /// whatever the request asked for (Second Life: four teleports, four
    /// look-ats equal to the negated, normalised position).
    TowardsRegionOrigin,
}

/// How a teleport refusal reaches the client
/// ([`TeleportPolicy::refusals`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusalTransport {
    /// The UDP `TeleportFailed`, sent in place of a `TeleportStart`, its
    /// reason an English sentence and no `AlertInfo` (OpenSim).
    Udp,
    /// A `TeleportFailed` event on the event queue, after the `TeleportStart`
    /// and the progress lines sent so far, its reason repeated as the key of
    /// an `AlertInfo` (Second Life).
    EventQueue,
}

/// What a `TeleportCancel` ahead of the finish is answered with
/// ([`TeleportPolicy::cancel`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelAnswer {
    /// The teleport is abandoned and reported failed with this reason and
    /// alert key (Second Life).
    Failed {
        /// The `Reason`.
        reason: &'static str,
        /// The `AlertInfo` key.
        alert: &'static str,
    },
    /// The teleport goes through. OpenSim honours a cancel only between
    /// creating the agent at the destination and sending the finish — tens of
    /// milliseconds — and then abandons the teleport without a word; the
    /// measured cancel, sent on the heels of its request, missed that window
    /// and the agent arrived. The flavour takes the measured outcome.
    Ignored,
}

/// How a grid runs a circuit ([`ImitatedGrid::circuit_policy`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CircuitPolicy {
    /// When silence closes the circuit, and how often and how many times an
    /// unacknowledged reliable packet is sent again.
    pub link: sl_proto::LinkTuning,
    /// What a root agent is told as its circuit is closed for silence: the
    /// reason of a `KickUser`, or `None` for a grid that just stops sending.
    pub timeout_kick: Option<&'static str>,
    /// Whether an `ObjectUpdate` goes out zero-coded with its final run of
    /// zeros counted one short, as Second Life's simulators send it a few
    /// times per login — the message a client must zero-fill to read
    /// (`viewer-objectupdate-truncated-block-drops-message`). A flavour that
    /// does sends *every* one so, so that no test of it can miss the case.
    pub short_zero_tails: bool,
}

/// What a grid answers a `LogoutRequest` with
/// ([`ImitatedGrid::logout_reply`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogoutReply {
    /// A `LogoutReply`.
    Sent,
    /// Nothing: the session closes, and the request is not even acknowledged.
    Withheld,
}

/// What one region holds ([`ImitatedGrid::region_capacity`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RegionCapacity {
    /// The region's land impact budget — `RegionInfo`'s object limit, and what
    /// its parcels' prim allowances add up to.
    pub land_impact: u32,
    /// How many agents the region admits.
    pub max_agents: u32,
    /// How many the estate could raise that to.
    pub hard_max_agents: u32,
}

impl RegionCapacity {
    /// Gives a region's parcels their share of the budget, by area: each
    /// parcel's own allowance, and for each owner the total over every parcel
    /// they hold in the region (the two numbers About Land's Objects tab shows
    /// as the parcel's and the region's).
    pub(crate) fn allot(self, parcels: &mut [sl_proto::ParcelInfo]) {
        /// The area of a standard region, in square metres.
        const REGION_AREA: u64 = 256 * 256;
        let share = |area: u64| {
            i32::try_from(u64::from(self.land_impact).saturating_mul(area) / REGION_AREA)
                .unwrap_or(i32::MAX)
        };
        let held: Vec<(sl_types::key::OwnerKey, u64)> = parcels
            .iter()
            .map(|parcel| (parcel.owner, u64::from(parcel.area.0)))
            .collect();
        for parcel in parcels {
            parcel.max_prims = share(u64::from(parcel.area.0));
            parcel.sim_wide_max_prims = share(
                held.iter()
                    .filter(|(owner, _)| *owner == parcel.owner)
                    .map(|(_, area)| *area)
                    .sum(),
            );
        }
    }
}

/// How a grid answers the About Land traffic ([`ImitatedGrid::parcel_policy`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is an independent measured behaviour of a live grid, not a state machine"
)]
pub struct ParcelPolicy {
    /// Whether a `ParcelPropertiesRequestByID` is answered at all. OpenSim has
    /// no handler for it and logs "Unhandled packet"; a client that refetches
    /// by id there waits forever.
    pub answers_request_by_id: bool,
    /// The sequence id of the parcel pushed back to the editing agent after a
    /// `ParcelPropertiesUpdate` — the push the update's `flags` ask for.
    pub edit_echo: EditEcho,
    /// Whether an edit over the UDP message (which has no media type) wipes
    /// the parcel's media type. OpenSim stores the missing field as `NULL`,
    /// which its own database then refuses on every later commit of the region
    /// — the fake keeps the record and empties the type, which a client reads
    /// back as the loss it is.
    pub udp_edit_nulls_media_type: bool,
    /// The loop flag of a parcel nobody set media on. Both grids send the
    /// `MediaData` block for it, typed `none/none` and sized 0×0; Second Life
    /// has it loop and OpenSim does not.
    pub unset_media_loops: bool,
    /// Whether the grid has the newer blocks at all: `ParcelExtendedFlags`
    /// (`obscure_moap`), which Second Life sends for every parcel, and
    /// `MediaLinkSharing`, which it sends for none without media. OpenSim's
    /// encoder writes neither, and an edit that carries them changes nothing a
    /// client can read back.
    pub sends_extended_blocks: bool,
    /// Whether a return addressed to a parcel takes the objects it names one
    /// by one. OpenSim's `LandObject.ReturnLandObjects` matches by class and
    /// owner only and never reads the task list (a whole-region return, the
    /// top-objects window's, does). Second Life is unmeasured — the test
    /// avatars own no land on aditi — and keeps the reference viewer's reading
    /// that a named object is returned.
    pub parcel_return_reads_task_ids: bool,
    /// Whether the object-owner tally (`ParcelObjectOwnersReply`) comes over
    /// the event queue, as the template's `UDPDeprecated` says Second Life's
    /// does, or as the UDP message, as OpenSim's does
    /// (`LLClientView.SendLandObjectOwners`).
    pub owners_reply_over_event_queue: bool,
    /// Which LLSD types the event-queue `ParcelProperties` writes the six
    /// fields the grids disagree about in ([`sl_proto::ParcelLlsdDialect`]).
    pub wire_types: sl_proto::ParcelLlsdDialect,
    /// Which maturity bits a `ParcelInfoReply` listing carries for a parcel in
    /// an adult region: Second Life sets the mature bit beside the adult one
    /// (measured by `parcel-info-dwell` on aditi, 2026-10-05), OpenSim the
    /// adult bit alone (`Util.ConvertAccessLevelToMaturity`, read from source:
    /// the local grid has no adult region). The rest of the byte — group-owned
    /// `0x04`, for-sale `0x80` — the two pack alike.
    pub adult_listing_bits: sl_proto::AdultListingBits,
    /// Whether saving a non-empty allow or ban list switches the parcel's own
    /// `USE_ACCESS_LIST` / `USE_BAN_LIST` flag on, and emptying it switches the
    /// flag off again. OpenSim's `LandObject.UpdateAccessList` does both
    /// (measured by `parcel-access-list`, 2026-10-05), so giving a parcel an
    /// allow list there closes it to everybody else without the About Land
    /// checkbox being touched. Second Life is unmeasured — the test avatars
    /// own no land on aditi — and keeps the reference viewer's reading that
    /// the flags are the checkboxes and nothing else.
    pub list_update_sets_use_flag: bool,
    /// Whether the nil-agent placeholder a grid answers an empty list with
    /// carries the list's own bit in its `Flags`. OpenSim's does; Second
    /// Life's is `0` (both measured by `parcel-access-list`, 2026-10-05).
    pub empty_list_placeholder_names_its_list: bool,
    /// Whether a changed parcel's record — an About Land save, a purchase, a
    /// deed, an abandonment, a reclaim — is pushed to every avatar in the
    /// region, the one who changed it included, the ones not standing on it
    /// under `-10000`. OpenSim's
    /// `UpdateLandProperties` and `SendLandUpdateToAvatars` do (measured by
    /// `land-transactions`, 2026-10-17); Second Life is unmeasured for an
    /// owner's change — the test avatars own no land there — and keeps the
    /// occupants-only reading.
    pub land_change_reaches_region: bool,
    /// Whether the parcel an agent walks onto is pushed under a sequence id
    /// counted up for the session — 1 for its first crossing, 2 for the next —
    /// as Second Life pushes it, rather than under the unsolicited 0 every
    /// time, as OpenSim does (`parcel-crossing`, 2026-10-05,
    /// `book/src/gridspec/land.md`). The arrival's push is 0 on both.
    pub counts_unsolicited_pushes: bool,
    /// What a buyer is told when it buys land that is not for sale: Second
    /// Life alerts and re-sends the overlay, OpenSim says nothing (both
    /// measured by `land-transactions`, 2026-10-17).
    pub not_for_sale_told: Option<&'static str>,
    /// What an agent is told when it deeds land it may not: Second Life
    /// alerts, OpenSim says nothing (`land-transactions`, 2026-10-17).
    pub deed_refused_told: Option<&'static str>,
    /// Whether abandoning land marks it abandoned. OpenSim's
    /// `ClientOnParcelAbandonRequest` hands it to the estate owner and leaves
    /// its status alone (`land-transactions`, 2026-10-17); Second Life is
    /// unmeasured and keeps the reference viewer's `OS_ABANDONED`.
    pub abandon_marks_abandoned: bool,
    /// Whether a pass is sold only by a parcel with the pass list switched
    /// on. OpenSim's `ClientParcelBuyPass` requires it; Second Life sold a
    /// pass to the aditi sandbox off its price alone, the flag off
    /// (`land-transactions`, 2026-10-17).
    pub pass_needs_pass_list: bool,
    /// What the buyer of a pass is told: Second Life alerts "You purchased a
    /// pass.", OpenSim says nothing (`land-transactions`, 2026-10-17).
    pub pass_sale_told: Option<&'static str>,
    /// What an agent is told when it divides land it may not: Second Life
    /// alerts, OpenSim says nothing (`parcel-divide-join-refused`,
    /// 2026-12-07). Second Life's text was measured on group land, and names
    /// it; the fake grid tells it for any land.
    pub divide_refused_told: Option<&'static str>,
    /// Which parcels a join counts towards the two it needs, and what an agent
    /// is told when there are fewer ([`JoinCount`]).
    pub join_count: JoinCount,
    /// What an avatar a parcel's lists keep out meets at its edge
    /// ([`AccessPolicy`]).
    pub access: AccessPolicy,
}

/// What an avatar a parcel's allow or ban list keeps out meets at the
/// parcel's edge, and when it is pushed the ban line — measured by
/// `parcel-ban-enforcement` on OpenSim, `parcel-ban-line` and
/// `ban-line-trigger` on aditi (2026-10-05 and 2026-10-28,
/// `book/src/gridspec/land.md` § At the parcel's edge, § The ban line).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccessPolicy {
    /// How the avatar is kept out ([`AccessEdge`]).
    pub edge: AccessEdge,
    /// How far above the ground an allow list reaches, metres: about 50 on
    /// Second Life (the lifted avatar crossed 45 m over the ground; the
    /// reference viewer's `PARCEL_HEIGHT`), 100 on OpenSim
    /// (`BanLineSafeHeight`, read from source).
    pub list_height_m: u16,
    /// How far above the ground a ban reaches, metres: 100 on OpenSim, as an
    /// allow list; Second Life's is unmeasured — a ban needs land to ban
    /// somebody from — and is the reference viewer's `BAN_HEIGHT`, 5000.
    pub ban_height_m: u16,
    /// When the ban line is pushed ([`BanLineTrigger`]).
    pub ban_lines: BanLineTrigger,
    /// How the avatar is told it is kept out ([`RefusalWords`]).
    pub refusal: RefusalWords,
    /// Whether an avatar kept out of a parcel that admits its group only
    /// for not being in the group is told so apart, under the ban line's
    /// `-20000`: Second Life's, measured on a parcel flagged for list and
    /// group; OpenSim has only the banned and the not-on-the-list lines.
    pub group_line: bool,
}

impl AccessPolicy {
    /// Second Life's.
    pub const SECOND_LIFE: Self = Self {
        edge: AccessEdge::Wall { lift_m_per_s: 20 },
        list_height_m: 50,
        ban_height_m: 5000,
        ban_lines: BanLineTrigger::Camera {
            period: Duration::from_millis(530),
            reach_m: 20,
            half_angle_deg: 40,
        },
        refusal: RefusalWords::Named,
        group_line: true,
    };

    /// OpenSim's.
    pub const OPENSIM: Self = Self {
        edge: AccessEdge::PutBack,
        list_height_m: 100,
        ban_height_m: 100,
        ban_lines: BanLineTrigger::Movement,
        refusal: RefusalWords::Plain,
        group_line: false,
    };
}

/// How a grid keeps an avatar out of a parcel its lists close to it
/// ([`AccessPolicy::edge`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessEdge {
    /// Second Life's: the line is a wall up to the parcel's height. A walking
    /// avatar is stopped at it and stays there while it keeps walking; a
    /// flying one is stopped and lifted straight up, `lift_m_per_s` metres a
    /// second (40 m in two seconds on aditi), until it is above the line,
    /// which then lets it across. Measured for an allow list only; a ban is
    /// walled the same way and lifts nobody, its line reaching 5000 m. What
    /// Second Life does with an avatar that is already on the parcel — one
    /// teleported there, one banned where it stands — is unmeasured, and the
    /// fake grid puts it out as OpenSim does once it moves.
    Wall {
        /// How fast a flying avatar against the line is lifted.
        lift_m_per_s: u8,
    },
    /// OpenSim's `LandManagementModule.EnforceBans`: an avatar that moves on
    /// a parcel that keeps it out, below the line, is put back where it last
    /// stood allowed (or, when that was on the parcel, at the nearest point
    /// of the nearest parcel that lets it in), its motion stopped; one within
    /// four metres under the line's top is lifted four metres over it
    /// instead. Each time it comes in from somewhere it was allowed it is
    /// alerted again, so an avatar that keeps flying at the line is alerted
    /// and put back again and again. One banned where it stands is left
    /// alone until it moves; a teleport onto the parcel lands, and the
    /// avatar is put back where it came from.
    PutBack,
}

/// When a grid pushes an avatar the ban line of a parcel that keeps it out
/// ([`AccessPolicy::ban_lines`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BanLineTrigger {
    /// Second Life's, by the agent's **camera**: every `period` for as long
    /// as part of the parcel's column — from the ground to the line's top —
    /// lies within `reach_m` of the camera and within `half_angle_deg` of
    /// where it looks, wherever the avatar is (`ban-line-trigger`, aditi,
    /// 2026-10-28: 0.53 s, about 20 m, a half-angle between 30° and 45°).
    /// Before the viewer's first `AgentUpdate` the avatar stands in for the
    /// camera, looking the way it faces.
    Camera {
        /// How often the camera is looked at.
        period: Duration,
        /// How close to the camera the column has to come, metres.
        reach_m: u8,
        /// How far off the camera's axis it may lie, degrees.
        half_angle_deg: u8,
    },
    /// OpenSim's `SendOutNearestBanLine`: on every significant movement
    /// (four metres since the last), the first parcel within eight metres
    /// that keeps the avatar out, sampled every four.
    Movement,
}

/// How a grid tells an avatar it may not enter a parcel
/// ([`AccessPolicy::refusal`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusalWords {
    /// Second Life's: an alert naming a notification,
    /// `NOTIFY: Cannot enter parcel: not a group member` (measured), and the
    /// reference viewer's `banned` and `not on access list` for the other
    /// two, once each time the avatar comes up against the line.
    Named,
    /// OpenSim's: "You are banned from parcel" or "You do not have access to
    /// the parcel", each time it comes in from somewhere it was allowed.
    Plain,
}

/// Which parcels in a join's rectangle a grid counts, and what it says when
/// there are fewer than two.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinCount {
    /// Every parcel in the rectangle, and nothing said: OpenSim's
    /// `LandManagementModule.Join` collects them all, needs two, and only
    /// then asks whether the agent may join the largest (read from source;
    /// `parcel-divide-join-refused` measured the silence, 2026-12-07).
    AllParcels,
    /// Only the land the agent may reshape — its own, or any as the estate
    /// owner — and the alert when that is fewer than two: Second Life
    /// answered a whole-region join by an agent who holds nothing there
    /// "Not enough leased parcels in selection to join." (measured by
    /// `parcel-divide-join-refused`, 2026-12-07; the reference viewer's
    /// `CantJoinTooFewLeasedParcels`).
    OwnLand(&'static str),
}

impl ParcelPolicy {
    /// Fills in what the imitated grid sends for a parcel its fixture or an
    /// edit left unset: the media block of a parcel without media, the
    /// avatar-visibility booleans, and the extended flags where the grid has
    /// them — and drops the newer blocks where it does not. A value that was
    /// set and that the grid has is kept.
    pub(crate) fn dress(self, parcel: &mut sl_proto::ParcelInfo) {
        if parcel.media_data.is_none() {
            parcel.media_data = Some(sl_proto::ParcelMediaData {
                description: String::new(),
                media_type: "none/none".to_owned(),
                width: 0,
                height: 0,
                looping: self.unset_media_loops,
            });
        }
        // Both grids send the avatar-visibility booleans, and an unset parcel
        // shows its avatars and their sounds.
        parcel.see_avs = parcel.see_avs.or(Some(true));
        parcel.any_av_sounds = parcel.any_av_sounds.or(Some(true));
        parcel.group_av_sounds = parcel.group_av_sounds.or(Some(true));
        if self.sends_extended_blocks {
            parcel.obscure_moap = parcel.obscure_moap.or(Some(false));
        } else {
            parcel.obscure_moap = None;
            parcel.media_sharing = None;
        }
    }
}

/// How a grid answers the world map ([`ImitatedGrid::map_policy`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MapPolicy {
    /// Which empty cells a `MapBlockRequest` carrying the null-sims flag is
    /// told about.
    pub empty_cells: EmptyCells,
    /// The most entries one `MapBlockReply` carries before the answer goes on
    /// in another. OpenSim cuts at ten; Second Life was not seen to cut one
    /// (the most the case drew from it was nine entries), so its figure is
    /// what the message allows.
    pub blocks_per_reply: usize,
    /// What an agent-location item is called.
    pub agent_dot_name: DotName,
    /// The most cells a `MapBlockRequest` may name and still be answered, or
    /// `None` on a grid that answers a rectangle of any size.
    pub largest_block_request: Option<u32>,
    /// Which part of a region's name a search has to match.
    pub name_match: NameMatch,
    /// The fewest characters a search may have and still be run.
    pub shortest_search: usize,
    /// The `AlertMessage` a search shorter than that is answered with, beside
    /// the entry that ends it.
    pub short_search_alert: Option<&'static str>,
    /// The modal `AgentAlertMessage` a search that matched nothing is
    /// answered with, beside the entry that ends it.
    pub no_match_alert: Option<&'static str>,
    /// What a `MapLayerRequest` is answered with.
    pub layers: MapLayerAnswer,
    /// Whether a `MapItemRequest` that names the agent's own region is
    /// answered with that region's agent locations whatever type it asked
    /// for. OpenSim does it for every type; Second Life answers the type
    /// asked for and nothing else.
    pub named_region_sends_agents: bool,
    /// How a region's avatars become agent-location items.
    pub agent_items: AgentItems,
    /// Which telehubs a `MapItemRequest` is answered with.
    pub telehubs: TelehubItems,
    /// How far inside a region's south-west corner the one agent-location
    /// item of a region with nobody to show sits, in metres along each axis.
    /// Both grids send such an item with an `Extra` of zero; Second Life puts
    /// it on the corner and OpenSim a metre in.
    pub empty_region_dot_m: u32,
    /// What the tile server answers for a tile it does not have.
    pub absent_tile: AbsentTile,
    /// Whether a tile comes with `Cache-Control`, `ETag` and `Last-Modified`.
    /// Second Life's content network sends all three; OpenSim sends none.
    pub tile_cache_headers: bool,
}

impl MapPolicy {
    /// The most cells Second Life answers a `MapBlockRequest` for.
    pub const SECOND_LIFE_LARGEST_BLOCK_REQUEST: u32 = 256;

    /// The image id of OpenSim's one map layer, fixed in its source.
    pub const OPENSIM_LAYER_IMAGE: uuid::Uuid =
        uuid::Uuid::from_u128(0x0000_0000_0000_1111_9999_0000_0000_0006);

    /// The upper bound, on each axis, of the rectangle OpenSim's one map
    /// layer claims to cover.
    pub const OPENSIM_LAYER_EXTENT: u32 = 30_000;

    /// The most matches OpenSim returns for one name search.
    pub const OPENSIM_SEARCH_LIMIT: usize = 20;

    /// The most entries OpenSim puts in one `MapBlockReply`.
    pub const OPENSIM_BLOCKS_PER_REPLY: usize = 10;

    /// The `Access` byte both grids give an entry that is not a region.
    pub const NON_EXISTENT_ACCESS: u8 = 255;
}

/// Which telehubs a `MapItemRequest` is answered with
/// ([`MapPolicy::telehubs`], `book/src/gridspec/world-map.md` § Items).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TelehubItems {
    /// The whole grid's telehubs, whichever region the request names, with
    /// no id (Second Life: eleven items in one reply on aditi).
    GridWide,
    /// The agent's own region's telehub, asked for with a handle of zero; and
    /// the telehub of a region named by its handle after its agent locations,
    /// with its id where that region is another (OpenSim's
    /// `WorldMapModule`).
    OwnRegion,
}

/// How a region's avatars become agent-location items
/// ([`MapPolicy::agent_items`]): never counting the agent that asks, on both
/// grids (`gridspec-world-map`, `book/src/gridspec/world-map.md` § Agent
/// locations).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentItems {
    /// One item for each avatar, where it stands cut down to whole metres,
    /// with an `Extra` of one: OpenSim.
    EachAtWholeMetres,
    /// One item for each square of `cell_m` metres anybody stands in, at its
    /// south-west corner, with an `Extra` of how many stand there: Second
    /// Life. Two residents at (8, 10) were one item on the region's corner,
    /// and one at (128, 128) an item at (128, 128): the square is somewhere
    /// from 11 to 128 m wide.
    CountedPerCell {
        /// How wide a square is, in metres.
        cell_m: u8,
    },
}

impl AgentItems {
    /// How wide a square of Second Life's is taken to be: a width inside the
    /// measured window, which no measurement has narrowed further.
    pub const SECOND_LIFE_CELL_M: u8 = 64;
}

/// Which empty cells a null-sims `MapBlockRequest` reports
/// ([`MapPolicy::empty_cells`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmptyCells {
    /// Every empty cell of the rectangle, beside the regions in it: Second
    /// Life.
    Every,
    /// A cell only when the request names that one cell and nothing is there:
    /// OpenSim, which answers a larger empty rectangle with nothing.
    LoneCell,
}

/// The script memory Second Life reports for one Mono script, in bytes
/// ([`crate::attachments::AttachmentPolicy::script_memory`]).
const MONO_SCRIPT_MEMORY: i32 = 0x0001_0000;

/// How a region shows its residents to each other, where the live grids
/// disagree ([`ImitatedGrid::presence_policy`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PresencePolicy {
    /// Whether an avatar standing on a parcel whose `SeeAVs` is off is hidden
    /// from every viewer whose avatar is not on that parcel: killed for it
    /// when it steps in, sent again whole when it steps out or the viewer
    /// steps in. Hiding is one-way — the hidden avatar still sees the rest —
    /// and the coarse feed lists it throughout (`parcel-privacy`,
    /// 2026-10-08). OpenSim's; Second Life's is not measured.
    pub hides_on_private_parcels: bool,
}

/// What an agent-location item's `Name` holds ([`MapPolicy::agent_dot_name`]).
/// No viewer reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DotName {
    /// A UUID in text: Second Life, for a region other than the agent's own.
    Uuid,
    /// Thirty-two hexadecimal digits: OpenSim's MD5 of the region's name and
    /// a clock tick.
    Hash,
}

/// How a name search matches ([`MapPolicy::name_match`]). Both ignore case.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameMatch {
    /// The name has to begin with the text: Second Life.
    Prefix,
    /// The name has to contain it: OpenSim.
    Anywhere,
}

/// What a `MapLayerRequest` is answered with ([`MapPolicy::layers`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapLayerAnswer {
    /// A reply with no layers in it, echoing the request's flags: Second
    /// Life, whose map is tiles alone.
    None,
    /// One layer from `(0, 0)` to
    /// [`MapPolicy::OPENSIM_LAYER_EXTENT`] with the image
    /// [`MapPolicy::OPENSIM_LAYER_IMAGE`], under flags of zero whatever the
    /// request carried: OpenSim.
    WholeGrid,
}

/// What a tile server answers for a tile it does not have
/// ([`MapPolicy::absent_tile`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AbsentTile {
    /// `403` with an XML `AccessDenied` body: Second Life's content network,
    /// for open ocean, for a zoom it does not serve and for a tile named by a
    /// region that is not its corner alike.
    #[default]
    Forbidden,
    /// `200` with a tile of plain water: OpenSim, for all three.
    BlankTile,
}

/// How a grid answers a select and tells of a change to an object's record
/// ([`ImitatedGrid::properties_policy`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PropertiesPolicy {
    /// Whether an `ObjectName` or an `ObjectDescription` is answered with the
    /// new record. Second Life answers every edit of the record to the
    /// session that made it, whether or not it holds the object selected;
    /// OpenSim's two handlers store the text and send nothing
    /// (`SceneGraph.PrimName`), while its sale and permission handlers answer.
    pub rename_answered: bool,
    /// Who is sent the record, with its advanced contents serial, when
    /// something is written into the object's task inventory.
    pub contents_change_told_to: ContentsAudience,
    /// Whether a select of an object the agent does not own sends it the
    /// object again in a full `ObjectUpdate` ahead of the record: OpenSim's
    /// `SelectPrim`, "if a friend got or lost edit rights after login, a full
    /// update is needed".
    pub strangers_select_resends_object: bool,
    /// Whether a deselect is answered with a terse update of the object.
    pub deselect_sends_terse: bool,
    /// Whose sale type and price a child prim's record states.
    pub child_sale: ChildSale,
    /// The base and owner masks of a prim nobody has changed the permissions
    /// of. Second Life's "everything" is thirty-one bits; OpenSim's is the
    /// five it defines ([`OPENSIM_ALL_PERMISSIONS`]).
    pub new_prim_owner_mask: sl_wire::Permissions,
    /// Who a new prim's record names as its last owner.
    pub new_prim_last_owner: LastOwner,
    /// The `OwnershipCost` of a record and of a family record, in L$.
    pub ownership_cost: u64,
    /// What a record lists as the prim's textures.
    pub textures: RecordTextures,
}

/// What an object's record lists as its textures
/// ([`PropertiesPolicy::textures`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordTextures {
    /// The texture of each face of the prim's path and profile, one id a face
    /// and never deduplicated: Second Life. A child prim's as a root's (whose
    /// list is its own faces, not the linkset's), and a sculpt or a mesh lists
    /// the faces its path and profile would have, not its own
    /// (`object-properties`, `object-select-scene`, 2026-12-11).
    PathAndProfileFaces,
    /// Nothing: OpenSim (`CreateObjectPropertiesBlock`: "still not sending,
    /// not clear the impact on viewers").
    Nothing,
}

impl Default for PropertiesPolicy {
    /// Second Life's, as the grid's own default flavour is.
    fn default() -> Self {
        ImitatedGrid::SecondLife.properties_policy()
    }
}

/// OpenSim's `PermissionMask.All`: transfer, modify, copy, export and move.
pub const OPENSIM_ALL_PERMISSIONS: sl_wire::Permissions = sl_wire::Permissions::TRANSFER
    .union(sl_wire::Permissions::MODIFY)
    .union(sl_wire::Permissions::COPY)
    .union(sl_wire::Permissions::EXPORT)
    .union(sl_wire::Permissions::MOVE);

/// Who a write into an object's contents is told to
/// ([`PropertiesPolicy::contents_change_told_to`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentsAudience {
    /// Every session holding the object selected, and nobody else: Second
    /// Life. The writer is told only if it is one of them.
    Selectors,
    /// The session that wrote, selected or not, and nobody else: OpenSim.
    Writer,
}

/// Whose sale state a child prim's record carries
/// ([`PropertiesPolicy::child_sale`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChildSale {
    /// The child's own: Second Life.
    Own,
    /// The root's: OpenSim reads the sale type and price off the root part.
    Roots,
}

/// Who a new prim's record names as its last owner
/// ([`PropertiesPolicy::new_prim_last_owner`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LastOwner {
    /// Nobody: Second Life.
    Nobody,
    /// Whoever rezzed it: OpenSim.
    Rezzer,
}

/// Where a grid's asset-delivery capabilities are
/// ([`ImitatedGrid::asset_host`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssetHost {
    /// On a host of their own, and all four the same URL: that host's root,
    /// with no token and no path, the same for every agent. Second Life. The
    /// fake grid's host is a second listener on a port of its own, which
    /// answers by whatever name it is reached.
    ItsOwn,
    /// On the simulator's own host and port, each a URL with a token of its
    /// own: OpenSim.
    TheSimulators,
}

/// What a grid makes of a link and a delink ([`ImitatedGrid::link_policy`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LinkPolicy {
    /// When a link sends the session that linked the root's record.
    pub root_record: RootRecord,
    /// Where the prims a link brings into a set are numbered.
    pub newcomers: Newcomers,
    /// Which prim becomes the root when a root is delinked alone.
    pub promotes: Promoted,
    /// The order a linkset's prims are sent in after a link or a delink.
    pub sent: SentOrder,
    /// The most prims a linkset may have. A link that would make more is
    /// refused whole.
    pub most_prims: Option<usize>,
    /// The furthest apart two prims of a linkset may stand, centre to centre,
    /// in metres. A link that would join prims further apart is refused
    /// whole, whichever of them is the root.
    pub reach_m: Option<f32>,
    /// The alert a link is refused with when the owner mask of one of its
    /// roots lacks modify. Where there is one, a delink that names such a
    /// prim is answered with [`UNLINK_REFUSED`](Self::UNLINK_REFUSED).
    pub unmodifiable: Option<NoBuildAlert>,
    /// The most prims a linkset may have and be physical. Second Life's limit
    /// is a physics cost; a fake region simulates no physics, and a cube
    /// costs one.
    pub most_physical_prims: Option<usize>,
    /// What the scripts of a set hear of a link and a delink.
    pub events: LinkEvents,
}

/// What the scripts of a linkset hear when it is linked or delinked, and what
/// becomes of whoever sits on it ([`LinkPolicy::events`]), as the `prim/link`
/// and `prim/link-refusals` probes measured it on each grid
/// (`book/src/gridspec/lsl.md` § Linking) and, where they did not, OpenSim's
/// `SceneObjectGroup`, `SceneGraph` and `LSL_Api`.
///
/// A link, a viewer's or a script's, raises `changed(CHANGED_LINK)` once in
/// every prim of the set it made on both grids, and a viewer's delink once in
/// every prim of every set it touched, the prims it set free among them. A
/// script's `llBreakLink` of a prim stands up everybody sitting on the set
/// first on both grids; one of a sitter's link number does nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkEvents {
    /// Whether each prim a link brings into a set first hears OpenSim's own
    /// `changed(32768)` (its `CHANGED_POSITION`, no LSL constant): the
    /// prim was moved into the set.
    pub newcomers_moved: bool,
    /// Who hears a script's `llBreakLink` of a child.
    pub break_link: BreakLinkHeard,
    /// Whether a script's `llBreakAllLinks` raises `CHANGED_LINK` in the root
    /// once per child it lets go (OpenSim's `BreakAllLinks`) rather than once.
    pub root_hears_each_child: bool,
    /// Whether a script's `llBreakAllLinks` stands up everybody sitting on
    /// the set first, as Second Life does; OpenSim's `BreakAllLinks` leaves
    /// them sitting on the root.
    pub break_all_links_stands_sitters: bool,
    /// Who hears a script's `llCreateLink` the grid refused as too far.
    pub refused_link: RefusedLinkHeard,
}

/// Who hears a script's `llCreateLink` refused as too far
/// ([`LinkEvents::refused_link`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusedLinkHeard {
    /// Nobody: OpenSim, which refuses no link as too far.
    Nobody,
    /// The calling prim's scripts, as `changed(CHANGED_LINK)`, though nothing
    /// was linked: Second Life, in both runs of `prim/link-refusals` on aditi
    /// (2026-11-03 and 2026-11-09), where a refused and then a granted link
    /// in one event raised it twice in the caller and a lone granted link in
    /// `prim/link` once.
    TheCaller,
}

/// Who hears a script's `llBreakLink` of a child ([`LinkEvents::break_link`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BreakLinkHeard {
    /// The child and the rest of the set: Second Life.
    TheWholeSet,
    /// The child alone (`DelinkFromGroup`'s own event): OpenSim.
    TheChildAlone,
}

impl LinkPolicy {
    /// What Second Life says of a link that would make a set too large.
    pub const TOO_MANY: NoBuildAlert = NoBuildAlert {
        text: "Link failed -- Unable to link any pieces - too many pieces.",
        key: Some("LinkFailed"),
    };

    /// What Second Life says of a link of prims too far apart.
    pub const TOO_FAR: NoBuildAlert = NoBuildAlert {
        text: "Link failed -- Unable to link any pieces - pieces are too far apart.",
        key: Some("LinkFailed"),
    };

    /// What Second Life says of a link of a prim its owner may not modify.
    pub const NO_EDIT_PERMISSION: NoBuildAlert = NoBuildAlert {
        text: "Link failed because you do not have edit permission.",
        key: Some("LinkFailedNoPermToEdit"),
    };

    /// What Second Life says of a link that brings a prim of somebody other
    /// than the root's owner (`object-link-stranger`, 2026-10-11).
    pub const OWNERS_DIFFER: NoBuildAlert = NoBuildAlert {
        text: "Link failed -- owners differ",
        key: Some("LinkFailedOwnersDiffer"),
    };

    /// What Second Life says of a delink that names a prim its owner may not
    /// modify.
    pub const UNLINK_REFUSED: NoBuildAlert = NoBuildAlert {
        text: "Unlink failed: no edit permissions.",
        key: None,
    };

    /// What Second Life says of a linkset too costly to be physical.
    pub const TOO_MUCH_PHYSICS: NoBuildAlert = NoBuildAlert {
        text: "Can't enable physics for object with physics resource cost greater than 32",
        key: Some("CantEnablePhysCostTooGreat"),
    };
}

/// Which `changed` a viewer's change raises where the grids disagree
/// ([`ImitatedGrid::change_policy`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChangePolicy {
    /// What a move or a turn of a prim with the build floater raises.
    pub moves: MovesHeard,
    /// Which prim's scripts hear a resize of a child.
    pub child_resize: ChildResizeHeard,
    /// What an avatar who may not edit a prim, dropping an item into it while
    /// it does not allow drops, is told; the drop is refused either way.
    pub refused_drop_alert: Option<NoBuildAlert>,
}

impl ChangePolicy {
    /// What Second Life tells an avatar whose drop into a prim it may not
    /// edit, which allows no drops, it refused (`events/changed-contents`).
    pub const REFUSED_DROP: NoBuildAlert = NoBuildAlert {
        text: "Unable to edit this!",
        key: Some("UnableEditItem"),
    };
}

impl Default for ChangePolicy {
    /// Second Life's, as the grid's own default flavour is.
    fn default() -> Self {
        ImitatedGrid::SecondLife.change_policy()
    }
}

/// How an object that is not worn crosses into a neighbouring region by
/// itself, where the grids disagree ([`ImitatedGrid::object_crossing_policy`]).
/// A script's `llSetPos` past an edge with a neighbour beyond it, and a
/// physical object's motion over it, cross on both.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ObjectCrossingPolicy {
    /// How far past an edge with a neighbour `llSetRegionPos` takes an
    /// object, in metres; [`None`] where it refuses any point outside the
    /// region (`FALSE`), as OpenSim's does.
    pub region_pos_reach: Option<f32>,
    /// Whether the scripts of an object arriving where its owner's presence
    /// last came by a login or a teleport hear `CHANGED_TELEPORT` with
    /// `CHANGED_REGION`: OpenSim's, whose arriving scripts take the owner's
    /// presence's teleport flags for their own.
    pub teleport_bit_from_owner: bool,
}

impl Default for ObjectCrossingPolicy {
    /// Second Life's, as the grid's own default flavour is.
    fn default() -> Self {
        ImitatedGrid::SecondLife.object_crossing_policy()
    }
}

/// What a move or a turn made with the build floater raises
/// ([`ChangePolicy::moves`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MovesHeard {
    /// Nothing: Second Life.
    Nothing,
    /// OpenSim's own `changed(32768)` (its `CHANGED_POSITION`): a root moved
    /// is heard once in the root and twice in each child, a root turned once
    /// in each child, a child moved once in the child.
    OpenSimPosition,
}

/// Which prim's scripts hear a resize of a child
/// ([`ChangePolicy::child_resize`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChildResizeHeard {
    /// The root's, and not the child's: Second Life.
    TheRoot,
    /// The child's: OpenSim.
    TheChild,
}

impl Default for LinkPolicy {
    /// Second Life's, as the grid's own default flavour is.
    fn default() -> Self {
        ImitatedGrid::SecondLife.link_policy()
    }
}

/// What a grid says of a write into a prim's contents
/// ([`ImitatedGrid::contents_policy`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContentsPolicy {
    /// Which writes send the prim again in full.
    pub resends: PrimResent,
    /// What a script starting, and a running script being removed, does to
    /// the contents serial.
    pub script_start: ScriptStart,
    /// What becomes of a script made with the running flag off.
    pub stopped_script: StoppedScript,
    /// What a drop that names an item the agent does not hold is answered
    /// with. Second Life sends an alert; OpenSim says nothing.
    pub unheld_drop_alert: Option<NoBuildAlert>,
    /// Where a removed item goes.
    pub removed_item: RemovedItem,
    /// What a save over an `Update*TaskInventory` capability tells the saver.
    pub save_told: SaveTold,
    /// The body a script made new in a prim is given.
    pub new_script_body: &'static str,
}

/// How a region keeps media on a prim and answers the two capabilities that
/// read and write it, where the live grids disagree
/// ([`ImitatedGrid::media_policy`]; the region's side is the crate's
/// `object_media` module).
#[expect(
    clippy::struct_excessive_bools,
    reason = "one field per measured row of `book/src/gridspec/media.md`, each read on its \
              own by the rule it decides"
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MediaPolicy {
    /// How a request the region understood and will not serve is answered,
    /// and how one it took is.
    pub answers: MediaAnswers,
    /// The version a `GET` states for a prim that has never had media.
    pub unset_version: UnsetVersion,
    /// Whether a record states its `whitelist` when the list is empty. Second
    /// Life leaves the key out; OpenSim states an empty array.
    pub whitelist_always_stated: bool,
    /// Which faces' media flag an `UPDATE` sets and clears.
    pub update_flags: UpdateFlags,
    /// Whether a `GET` that finds no face of the prim flagged forgets the
    /// prim's records: OpenSim's `HandleObjectMediaRequest` drops the list
    /// ("remove the damm thing"), so a later flag finds no media.
    pub get_forgets_unflagged: bool,
    /// What an `UPDATE` naming fewer records than the prim has faces does.
    pub short_update: ShortUpdate,
    /// What an `UPDATE` by an avatar who may not edit the prim does.
    pub stranger_update: StrangerUpdate,
    /// What a navigation to an empty address does.
    pub empty_navigation: EmptyNavigation,
    /// What a navigation to text with no scheme keeps.
    pub schemeless_navigation: SchemelessNavigation,
    /// Whether the prim's owner may navigate a face whose `perms_interact`
    /// leaves the owner out. Second Life does not hold the owner to it;
    /// OpenSim does.
    pub owner_always_interacts: bool,
    /// Whether an enabled whitelist with no entry passes every address
    /// (Second Life) or none (OpenSim's `CheckUrlAgainstWhitelist`).
    pub empty_whitelist_passes: bool,
    /// Whether an `ObjectImage` that clears a face's media flag takes the
    /// face's record with it. On Second Life the face is then given an empty
    /// record if the flag comes back; OpenSim keeps the record until a `GET`
    /// finds no face flagged ([`get_forgets_unflagged`](Self::get_forgets_unflagged)).
    pub cleared_flag_drops_record: bool,
    /// Whether a face flagged with no record is stated as having media, the
    /// record's defaults with no addresses (Second Life), or as having none
    /// (OpenSim).
    pub set_flag_lends_record: bool,
}

/// How a region answers a request on media ([`MediaPolicy::answers`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaAnswers {
    /// Second Life: a request it understood and will not serve is a `200`
    /// with an `error` map of `code` and `message`; a prim, a face or a record
    /// that is not there is a `404`; an HTTP `GET` is a `503` on `ObjectMedia`
    /// and a `405` on `ObjectMediaNavigate`; a change it took is a `200` with
    /// an `undef` body.
    ErrorMaps,
    /// OpenSim: every refusal is a `400` with no body; an `UPDATE` it took is
    /// a `200` with no body, a navigation a `200` with an `undef` one.
    BadRequests,
}

/// The version a `GET` states for a prim that has never had media
/// ([`MediaPolicy::unset_version`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnsetVersion {
    /// An empty string: Second Life.
    Empty,
    /// `x-mv:0000000000/` and the nil id: OpenSim.
    ZeroSerial,
}

/// Which faces' media flag an `UPDATE` sets and clears
/// ([`MediaPolicy::update_flags`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateFlags {
    /// Set on every face that now has media and cleared on every face that
    /// has none: Second Life.
    FollowRecords,
    /// Set on the faces given media when the prim had no records, and
    /// otherwise left as they were: OpenSim, whose handler sets the flags of
    /// a prim that already has records on a texture entry it then overwrites
    /// with the one it read before (`MoapModule.HandleObjectMediaUpdate`).
    FirstSetOnly,
}

/// What an `UPDATE` naming fewer records than the prim has faces does
/// ([`MediaPolicy::short_update`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortUpdate {
    /// Refused, and nothing changes: Second Life.
    Refused,
    /// Refused, but the faces named before the handler failed are written —
    /// at the old version and with nobody told: OpenSim, whose handler writes
    /// face by face over a prim that has records and fails on the first face
    /// the request has no record for. A prim with no records takes the short
    /// list whole, as its first.
    FirstFaceKept,
}

/// What an `UPDATE` by an avatar who may not edit the prim does
/// ([`MediaPolicy::stranger_update`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrangerUpdate {
    /// Refused: nothing changes and nobody is told. Second Life.
    Refused,
    /// Answered as taken: no record changes, but the version goes up by one
    /// naming that avatar and the prim goes to everybody. OpenSim.
    Announced,
}

/// What a navigation to an empty address does
/// ([`MediaPolicy::empty_navigation`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmptyNavigation {
    /// A `404`, and nothing changes: Second Life.
    Refused,
    /// The face's current address becomes empty: OpenSim.
    Kept,
}

/// What a navigation to text with no scheme keeps
/// ([`MediaPolicy::schemeless_navigation`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemelessNavigation {
    /// The text with `https://` in front (`not a url` becomes
    /// `https://not a url`): Second Life.
    Https,
    /// The text as sent: OpenSim.
    AsSent,
}

/// Which writes into a prim's contents send the prim again in full
/// ([`ContentsPolicy::resends`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrimResent {
    /// Every write — a drop, a script, a remove, a save — to every viewer
    /// that has the prim in sight: Second Life.
    EveryWrite,
    /// A script landing and anything being removed; a drop and a save send
    /// nothing to the region: OpenSim.
    ScriptsAndRemovals,
}

/// What a script starting does to a prim's contents serial
/// ([`ContentsPolicy::script_start`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptStart {
    /// A step of its own, so that a script landing running moves the serial
    /// by two and a running script removed does too; the second step is told
    /// to the sessions holding the prim selected in a `ReplyTaskInventory`
    /// they did not ask for: Second Life.
    MovesSerial,
    /// Nothing: OpenSim's serial moves by one.
    Unmarked,
}

/// What becomes of a script made with the running flag off
/// ([`ContentsPolicy::stopped_script`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoppedScript {
    /// It is left stopped: Second Life.
    LeftStopped,
    /// It runs, as every script that lands does: OpenSim.
    RunAnyway,
}

/// Where an item removed from a prim goes ([`ContentsPolicy::removed_item`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemovedItem {
    /// Nowhere: Second Life.
    Gone,
    /// A copy into the agent's Trash, with the announcement that goes with a
    /// new item: OpenSim's remove is a move into the Trash.
    FiledInTrash,
}

/// What a save into a prim over a capability tells the saver
/// ([`ContentsPolicy::save_told`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveTold {
    /// The prim's record, as after any write: Second Life.
    Record,
    /// An alert naming what was saved
    /// ([`ContentsPolicy::save_alert`]), and no record: OpenSim.
    Alert,
}

impl ContentsPolicy {
    /// What Second Life says of a drop naming an item the agent does not
    /// hold.
    pub const UNHELD_DROP: NoBuildAlert = NoBuildAlert {
        text: "Inventory creation on in-world object failed.",
        key: Some("InventoryCreationInWorldObjectFailed"),
    };

    /// Second Life's new script.
    pub const SECOND_LIFE_NEW_SCRIPT: &'static str = "default\n{\n    state_entry()\n    {\n        llSay(0, \"Hello, Avatar!\");\n    }\n\n    touch_start(integer total_number)\n    {\n        llSay(0, \"Touched.\");\n    }\n}\n";

    /// OpenSim's (`Scene.RezNewScript`).
    pub const OPENSIM_NEW_SCRIPT: &'static str =
        "default\n{\n    state_entry()\n    {\n        llSay(0, \"Script running\");\n    }\n}";

    /// The alert a save of an item of `item_type` is answered with, where
    /// this grid answers one with an alert: OpenSim's `Notecard updated` and
    /// `Gesture updated`.
    #[must_use]
    pub const fn save_alert(&self, item_type: sl_proto::InventoryType) -> Option<&'static str> {
        if matches!(self.save_told, SaveTold::Record) {
            return None;
        }
        match item_type {
            sl_proto::InventoryType::Notecard => Some("Notecard updated"),
            sl_proto::InventoryType::Gesture => Some("Gesture updated"),
            _ => None,
        }
    }
}

impl Default for ContentsPolicy {
    /// Second Life's, as the grid's own default flavour is.
    fn default() -> Self {
        ImitatedGrid::SecondLife.contents_policy()
    }
}

impl Default for MediaPolicy {
    /// Second Life's, as the grid's own default flavour is.
    fn default() -> Self {
        ImitatedGrid::SecondLife.media_policy()
    }
}

/// How a region keeps the materials on a prim's faces and answers
/// `RenderMaterials` and `ModifyMaterialParams`, where the live grids
/// disagree ([`ImitatedGrid::material_policy`]; the region's side is the
/// crate's `object_materials` module).
#[expect(
    clippy::struct_excessive_bools,
    reason = "one field per measured row of `book/src/gridspec/materials.md`, each read on its \
              own by the rule it decides"
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MaterialPolicy {
    /// Whether a `PUT` is answered with an entry for each face it took
    /// (Second Life) or always with an empty array (OpenSim).
    pub put_lists_taken: bool,
    /// Whether a `GET` lists every material of the region (Second Life) or
    /// always answers an empty array (OpenSim's stub).
    pub get_lists_all: bool,
    /// Whether a material that says nothing — alpha blending with neither
    /// map, the viewer's default — is kept with an id (Second Life) or is no
    /// material (OpenSim's `RenderMaterialsPutCap`).
    pub keeps_blank: bool,
    /// Whether a `PUT` naming a face the prim has not got sends the prim in
    /// full all the same (OpenSim) or tells nobody (Second Life).
    pub missing_face_told: bool,
    /// Whether a `PUT` of no face at all is a `400` (Second Life) or an
    /// empty array (OpenSim).
    pub empty_put_refused: bool,
    /// Whether a body that does not read is a `400` (Second Life) or a `200`
    /// with no body (OpenSim).
    pub unreadable_refused: bool,
    /// Whether another material on a face that has one is told in a terse
    /// update carrying the texture entry (Second Life) or in full (OpenSim).
    pub replacement_terse: bool,
    /// How a material's id is made.
    pub ids: MaterialIds,
    /// Whether the region keeps PBR overrides and tells of them in a
    /// `GenericStreamingMessage`: Second Life alone, OpenSim granting no
    /// `ModifyMaterialParams`.
    pub overrides: bool,
}

/// How a region makes a legacy material's id from the material
/// ([`MaterialPolicy::ids`]). Both grids hash it, so the same material is the
/// same id, but not alike.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaterialIds {
    /// The fake grid's own hash: Second Life's is not known, and an id means
    /// nothing off the grid that made it.
    Own,
    /// OpenSim's `FaceMaterial.genID`: MD5 over the material's LLSD-XML.
    OpenSimGenId,
}

impl Default for MaterialPolicy {
    /// Second Life's, as the grid's own default flavour is.
    fn default() -> Self {
        ImitatedGrid::SecondLife.material_policy()
    }
}

/// When a link sends the linker the root's record
/// ([`LinkPolicy::root_record`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RootRecord {
    /// Where the linker holds the root selected: Second Life.
    WhenSelected,
    /// Always: OpenSim.
    Always,
}

/// Where the prims a link brings into a set are numbered
/// ([`LinkPolicy::newcomers`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Newcomers {
    /// From 2 on, in the order the link named them, each set that came whole
    /// in its own order — and the prims the set already had after them:
    /// Second Life.
    AfterTheRoot,
    /// After the prims the set already had: OpenSim.
    AtTheEnd,
}

/// Which prim becomes the root when a root is delinked alone
/// ([`LinkPolicy::promotes`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Promoted {
    /// Link number 2, the rest keeping their order: Second Life.
    LinkNumberTwo,
    /// The first of the set's part collection, and the rest renumbered in
    /// that collection's order: OpenSim, whose `SceneObjectGroup` keeps its
    /// parts in a dictionary that hands a new part the slot the part removed
    /// last gave up.
    FirstOfParts,
}

/// The order a linkset's prims are sent in ([`LinkPolicy::sent`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SentOrder {
    /// The last link number first and the root last: Second Life.
    RootLast,
    /// The root first, then the link numbers in order: OpenSim.
    RootFirst,
}

/// How a grid takes an object out of a region and puts one back
/// ([`ImitatedGrid::rez_policy`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RezPolicy {
    /// What an `ObjectDelete` does: the reference viewer's force-delete.
    pub object_delete: ObjectDelete,
    /// What the session that derezzed an object is sent to say it is gone.
    pub derez_kill: DerezKill,
    /// Which folder a delete to the Trash files the item in.
    pub trash_folder: TrashFolder,
    /// Where a delete to the Trash of a group's object files the item.
    pub group_object_trash: GroupObjectTrash,
    /// The base and owner masks of the item a derez files.
    pub taken_item_masks: TakenItemMasks,
    /// The description the item a derez files has when the object has none:
    /// Second Life's `(No Description)` (`inventory/newer`); OpenSim's is
    /// unmeasured, and left empty.
    pub undescribed_take: Option<&'static str>,
    /// Whether the announcement of that item states a transaction. Second
    /// Life's states one, which is not the derez's; OpenSim's is nil.
    pub announcement_states_a_transaction: bool,
    /// Whether the record of an object rezzed out of an item names the folder
    /// the item is in. Both grids name the item.
    pub rezzed_record_names_folder: bool,
    /// The instant message a return of an object is followed by. Both grids
    /// send one; they word and sign it differently.
    pub return_notice: ReturnNotice,
    /// When that message goes out, and how many objects one tells of.
    pub return_notices: ReturnNotices,
    /// When the region takes its expired temporary objects away and looks
    /// for objects due a parcel's auto-return.
    pub sweeps: Sweeps,
    /// The alert an `ObjectAdd` on land that does not let the agent build is
    /// answered with.
    pub no_build_add: NoBuildAlert,
    /// Whether a rez out of the inventory on such land is answered with an
    /// alert naming the object, the spot and the parcel. OpenSim's fails
    /// without a word.
    pub no_build_rez_told: bool,
    /// What a `RezRestoreToWorld` does: the reference viewer's Restore to
    /// Last Position.
    pub restore_to_world: RestoreToWorld,
}

impl Default for RezPolicy {
    /// Second Life's, as the grid's own default flavour is.
    fn default() -> Self {
        ImitatedGrid::SecondLife.rez_policy()
    }
}

impl RezPolicy {
    /// The text of the alert a rez of the item `name` out of the inventory is
    /// refused with at `at`, on the parcel `parcel` of the region `region` —
    /// or [`None`] on a grid that says nothing.
    #[must_use]
    pub fn no_build_rez_alert(
        &self,
        name: &str,
        at: &sl_proto::Vector,
        parcel: &str,
        region: &str,
    ) -> Option<String> {
        self.no_build_rez_told.then(|| {
            format!(
                "Can't rez object '{name}' at {{ {}, {}, {} }} on parcel '{parcel}' in region \
                 {region} because the owner of this land does not allow it.  Use the land \
                 tool to see land ownership.",
                at.x, at.y, at.z
            )
        })
    }
}

/// The instant message that tells an agent its object was returned
/// ([`RezPolicy::return_notice`]), worded by `crate::returns`. Both are of
/// the dialog an object's message has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReturnNotice {
    /// From `Second Life`, under the id of the agent it is sent to: "Your
    /// object '…' has been returned to your inventory Lost and Found folder
    /// by … from parcel '…' at …". It comes a second after the kill.
    SecondLife,
    /// From `Server`, under no id: "Your object … was returned from <…> in
    /// region … due to …", or "Your 3 objects were returned …".
    Server,
}

/// When the instant message telling of a return goes out, and how many
/// objects one tells of ([`RezPolicy::return_notices`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReturnNotices {
    /// One for each object, at once: Second Life, measured for an agent's
    /// own object; a return by the land and an auto-return are unmeasured
    /// there (`gridspec-aditi-test-land`).
    EachAtOnce,
    /// One for each owner with the region's next backup, every 200 frames,
    /// telling of every object of the owner's returned since the last from
    /// the first one's spot and reason: OpenSim's `Scene.Backup`, up to a
    /// third of a minute after the kill.
    GatheredAtBackup,
}

/// When a region gets round to what it does with its objects by itself
/// ([`RezPolicy::sweeps`]), on its object minute
/// ([`RegionConfig::object_minute`](crate::RegionConfig)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sweeps {
    /// Each object when its time is up: Second Life's temporary prims went
    /// one by one, 60.3 to 66.1 s after each was flagged; its auto-return is
    /// unmeasured, and goes the same way here.
    EachInItsOwnTime,
    /// On OpenSim's frame counts, a frame 0.0908 s: expired temporary objects
    /// in a sweep every 180 frames (`Scene.CleanTempObjects`, 60.8 to 76.1 s
    /// after the flag), auto-return looked for at each backup every 200
    /// (`SceneObjectGroup.ProcessBackup`, 62 to 73 s after the rez on a
    /// one-minute parcel).
    OpenSimFrames,
}

impl ReturnNotice {
    /// The name the message says it is from.
    #[must_use]
    pub const fn sender(self) -> &'static str {
        match self {
            Self::SecondLife => "Second Life",
            Self::Server => "Server",
        }
    }

    /// Whether the message states a sender's id.
    #[must_use]
    pub const fn states_an_id(self) -> bool {
        matches!(self, Self::SecondLife)
    }
}

/// What an `ObjectDelete` does ([`RezPolicy::object_delete`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectDelete {
    /// The object is gone and no inventory item is made of it: Second Life.
    Deletes,
    /// Nothing: OpenSim has no handler for the message.
    Ignored,
}

/// What a `RezRestoreToWorld` does ([`RezPolicy::restore_to_world`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestoreToWorld {
    /// The item is rezzed where the object it was made from stood, and
    /// stays — unless its owner may not copy it, when it is taken away and
    /// the client told over the event queue (`RemoveInventoryObjects`):
    /// Second Life.
    Rezzes,
    /// Nothing: OpenSim reads the message and nobody listens for it.
    Ignored,
}

/// What the session that derezzed an object is sent to say it is gone
/// ([`RezPolicy::derez_kill`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DerezKill {
    /// One `KillObject` naming every prim of the linkset once: Second Life.
    EveryPrimOnce,
    /// Two `KillObject`s, each naming the linkset's root and no child:
    /// OpenSim, whose `DeleteSceneObject` and `DeRezObjects` each send one.
    RootTwice,
}

/// Which folder a delete to the Trash files the item in
/// ([`RezPolicy::trash_folder`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrashFolder {
    /// The folder the derez named, whatever its type: Second Life.
    Named,
    /// The agent's own Trash, whatever folder the derez named: OpenSim.
    AgentsOwn,
}

/// Where a delete to the Trash of a group's object files the item
/// ([`RezPolicy::group_object_trash`]) — measured by `groups` (2026-10-14,
/// `book/src/gridspec/groups.md` § A deed by the owner).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupObjectTrash {
    /// Where [`RezPolicy::trash_folder`] files any other: Second Life.
    AsAnyOther,
    /// In the agent's Lost And Found: OpenSim.
    LostAndFound,
}

/// The base and owner masks of the item a derez files
/// ([`RezPolicy::taken_item_masks`]). The group, everyone and next-owner masks
/// are the object's on both grids.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TakenItemMasks {
    /// The object's own: Second Life.
    Objects,
    /// The object's without the export bit and with the four slam bits OpenSim
    /// folds a linkset's permissions into ([`OPENSIM_FOLDED_BITS`]): an
    /// unedited prim's `0x0009e000` becomes `0x0008e00f`.
    Folded,
}

/// The bits OpenSim sets on a taken item's base and owner masks: its
/// `PermissionsUtil.FoldedMask`, shifted down.
pub const OPENSIM_FOLDED_BITS: u32 = 0x0f;

/// An alert a refused rez is answered with ([`RezPolicy::no_build_add`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoBuildAlert {
    /// The alert's text.
    pub text: &'static str,
    /// The key of the `AlertInfo` block that comes with it, where there is
    /// one.
    pub key: Option<&'static str>,
}

/// What a grid makes of an edit of an object ([`ImitatedGrid::edit_policy`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EditPolicy {
    /// Whether an `ObjectClickAction` and an `ObjectIncludeInSearch` send the
    /// object again. Second Life answers each with a full update; OpenSim
    /// stores the value and tells nobody, so a viewer learns of it the next
    /// time something else sends the object.
    pub quiet_edits_resend: bool,
    /// Whether a `MultipleObjectUpdate` stating a position, a rotation and a
    /// scale at once is taken. No build floater sends one; Second Life takes
    /// it, and OpenSim logs "unknown packet type" for a type of 7 or 15 and
    /// drops it.
    pub takes_whole_transform: bool,
    /// The smallest a prim's side may be, in metres. A smaller one is made
    /// this, without a word.
    pub smallest_prim_m: f32,
    /// The largest a prim's side may be, in metres. A larger one is made
    /// this, without a word.
    pub largest_prim_m: f32,
    /// What becomes of a name or a description that is not plain ASCII.
    pub text: StoredText,
    /// Which bits of which mask an owner may set and clear.
    pub masks: MaskRules,
    /// The alert a deed is refused with when the agent may not deed objects
    /// for the group. Both grids leave the object the agent's; OpenSim says
    /// nothing.
    pub deed_refusal: Option<NoBuildAlert>,
    /// How many moves, turns and resizes of one object an `Undo` steps back
    /// out of.
    pub undo_depth: usize,
    /// Whether a copy made with `FLAGS_CREATE_SELECTED` in its duplicate
    /// flags carries that flag in the update it arrives in.
    pub copy_flagged_selected: bool,
    /// The contents serial of a copy of an object with something in it.
    pub copy_contents_serial: CopiedSerial,
    /// What an `ObjectDuplicateOnRay` that names no target does.
    pub ray_at_nothing: RayAtNothing,
    /// What becomes of an object moved out of the world: above the ceiling,
    /// or off a region's edge where no region is.
    pub out_of_world: OutOfWorld,
    /// What an `ObjectGrabUpdate` or an `ObjectSpinUpdate` that moves nothing
    /// — the prim is somebody else's, or a script in it takes the touch — is
    /// answered with.
    pub refused_drag: RefusedDrag,
    /// What an edit, a copy, a take, a link or a write into the contents of
    /// an object the editor holds no right over is answered with
    /// (`object_rights`).
    pub refusals: Refusals,
}

/// What a grid answers an agent with that sent an edit of an object it holds
/// no right to make ([`EditPolicy::refusals`]) — measured by the conformance
/// cases `object-edit-stranger`, `object-link-stranger` and
/// `task-inventory-stranger` on aditi and the local OpenSim
/// (`book/src/gridspec/building.md` § Somebody else's object, § Linking
/// § Somebody else's prims, § Contents § Somebody else's prim).
///
/// Who holds which right is the same rule on both
/// (`object_rights::effective`); what differs is what
/// a refusal says. Second Life puts a viewer right that has drawn the edit
/// and says why; OpenSim mostly says nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refusals {
    /// A move the agent may not make.
    pub move_: RefusedEdit,
    /// A turn the agent may not make.
    pub turn: RefusedEdit,
    /// A resize: it needs modify, which the move bit does not give.
    pub resize: RefusedEdit,
    /// A shape.
    pub shape: RefusedEdit,
    /// The physical, temporary and phantom flags.
    pub flags: RefusedEdit,
    /// A name and a description.
    pub text: RefusedEdit,
    /// A sale.
    pub sale: RefusedEdit,
    /// Who may step an object back out of its moves.
    pub undo: UndoRight,
    /// What a duplicate the agent may not make is answered with.
    pub duplicate: Option<NamedAlert>,
    /// What a take of a copy the agent may not make is answered with.
    pub take_copy: Option<NamedAlert>,
    /// What a take or a return the agent may not make is answered with. A
    /// delete to the Trash and an `ObjectDelete` are refused in silence on
    /// both grids.
    pub removal: Option<NamedAlert>,
    /// How a link of prims the linker may not modify, or of two owners'
    /// prims, is refused.
    pub link: LinkRights,
    /// Whether a member without the power to deed, refused, is sent the
    /// object's record: OpenSim, measured; its `ObjectOwner` handler sends
    /// nothing itself, so the record is presumably the group set's pending
    /// update. Second Life alerts instead ([`EditPolicy::deed_refusal`]).
    pub member_deed_record: bool,
    /// What a write into a prim's contents the agent may not make is
    /// answered with.
    pub contents: ContentsRefusals,
}

impl Refusals {
    /// What Second Life says of a refused move.
    const CANT_REPOSITION: NoBuildAlert = NoBuildAlert {
        text: "Can't reposition -- permission denied",
        key: None,
    };

    /// What Second Life says of a refused turn.
    const CANT_ROTATE: NoBuildAlert = NoBuildAlert {
        text: "Can't rotate -- permission denied",
        key: None,
    };

    /// What Second Life says of a refused resize.
    const CANT_RESCALE: NoBuildAlert = NoBuildAlert {
        text: "Can't rescale -- permission denied",
        key: None,
    };
}

/// What one refused edit is answered with ([`Refusals`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RefusedEdit {
    /// What the agent is sent of the object as the grid has it.
    pub resent: Resent,
    /// The alert beside it, where there is one.
    pub alert: Option<NoBuildAlert>,
}

impl RefusedEdit {
    /// Nothing at all.
    pub const SILENT: Self = Self {
        resent: Resent::Nothing,
        alert: None,
    };
}

/// What a refused edit sends the agent of the object as the grid has it
/// ([`RefusedEdit::resent`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resent {
    /// Nothing.
    Nothing,
    /// A terse update of where it stands.
    Terse,
    /// A full `ObjectUpdate`.
    Full,
    /// Its record, unchanged.
    Record,
}

/// Who may step an object back out of its moves ([`Refusals::undo`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UndoRight {
    /// An agent that may modify it: Second Life, where a stranger's `Undo` is
    /// answered with nothing. Which right it asks for is not measured; the
    /// fake grid asks for modify.
    Modify,
    /// Anybody: OpenSim, whose handler asks nobody's permission.
    Anyone,
}

/// An alert that names the object it refuses ([`Refusals`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NamedAlert {
    /// The alert's text, `NAME` standing for the object's name.
    pub text: &'static str,
    /// The key of the `AlertInfo` block that comes with it, where there is
    /// one.
    pub key: Option<&'static str>,
}

impl NamedAlert {
    /// The text, naming `name`.
    #[must_use]
    pub fn naming(&self, name: &str) -> String {
        self.text.replace("NAME", name)
    }
}

/// How a link the linker has no right to make is refused
/// ([`Refusals::link`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkRights {
    /// Whole and with an alert: Second Life asks first whether the linker
    /// may modify the root (`LinkFailedNoPermToEdit`), then whether every
    /// prim it brings is the root owner's (`LinkFailedOwnersDiffer`), then
    /// whether it may modify each.
    Alerted,
    /// Without a word, OpenSim's `Scene.LinkObjects`: nothing links where the
    /// linker may not modify the root or where the prims it brings have more
    /// than one owner between them; a prim the linker may not modify is left
    /// out, and a link left with none links nothing.
    OpenSims,
}

/// What a write into a prim's contents the writer may not make is answered
/// with ([`Refusals::contents`]). Nothing lands, and the prim's owner is told
/// nothing, on either grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContentsRefusals {
    /// A script made or dropped in.
    pub script: Option<NoBuildAlert>,
    /// An item removed.
    pub remove: Option<NoBuildAlert>,
    /// An item copied out into the writer's inventory.
    pub copy_out: Option<NoBuildAlert>,
}

/// What an update of a held mouse button that moves nothing is answered with
/// ([`EditPolicy::refused_drag`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusedDrag {
    /// Nobody is told: Second Life sends a prim only when it went somewhere.
    Silent,
    /// The prim is sent to everybody in a terse update: OpenSim sends one for
    /// every update of a held button, moved or not.
    Resent,
}

impl Default for EditPolicy {
    /// Second Life's, as the grid's own default flavour is.
    fn default() -> Self {
        ImitatedGrid::SecondLife.edit_policy()
    }
}

impl EditPolicy {
    /// The longest name a prim keeps, in bytes.
    pub const NAME_BYTES: usize = 63;

    /// The longest description a prim keeps, in bytes.
    pub const DESCRIPTION_BYTES: usize = 127;

    /// The height above which Second Life takes an object for off-world, in
    /// metres. Measured with a move to 5,000 m; the limit itself is the
    /// documented one.
    pub const SECOND_LIFE_CEILING_M: f32 = 4096.0;

    /// The side of a region, in metres.
    const REGION_SIDE_M: f32 = 256.0;

    /// A scale as the grid keeps it: each side within its limits.
    #[must_use]
    pub const fn kept_scale(&self, sent: &sl_proto::Vector) -> sl_proto::Vector {
        sl_proto::Vector {
            x: sent.x.clamp(self.smallest_prim_m, self.largest_prim_m),
            y: sent.y.clamp(self.smallest_prim_m, self.largest_prim_m),
            z: sent.z.clamp(self.smallest_prim_m, self.largest_prim_m),
        }
    }

    /// A name or a description as the grid keeps it, `limit` bytes at most.
    ///
    /// Second Life reads the field a byte at a time and keeps a question mark
    /// for every one that is not printable ASCII and for a pipe, which is the
    /// separator of its own inventory listings: an `é` is two question marks.
    ///
    /// OpenSim's `Util.FieldToString` takes a field with a byte outside
    /// printable ASCII for binary and stores a **hex dump** of it, terminator
    /// included; a field that is all ASCII is cut at its first line break.
    #[must_use]
    pub fn kept_text(&self, sent: &str, limit: usize) -> String {
        let kept: String = match self.text {
            StoredText::Questioned => sent
                .bytes()
                .map(|byte| {
                    if byte == b'|' || !(0x20..=0x7e).contains(&byte) {
                        '?'
                    } else {
                        char::from(byte)
                    }
                })
                .collect(),
            StoredText::HexDumped => {
                let binary = sent.bytes().any(|byte| {
                    !(0x20..=0x7e).contains(&byte) && !matches!(byte, 0x09 | 0x0a | 0x0d)
                });
                if binary {
                    hex_dump(sent.as_bytes())
                } else {
                    sent.split(['\r', '\n']).next().unwrap_or("").to_owned()
                }
            }
        };
        kept.chars().take(limit).collect()
    }

    /// Applies an `ObjectPermissions` edit by the object's owner to `masks`:
    /// `bits` set on or cleared from the mask `field` names, as far as the
    /// grid lets an owner.
    ///
    /// Neither grid lets an owner change the base mask, and both keep
    /// transfer on a next-owner mask without copy. Second Life lets an owner
    /// take bits off its own owner mask and sets any bit but modify for
    /// everyone; OpenSim lets an owner change only the owner mask's move bit
    /// (the lock), keeps move on the next-owner mask, and sets export for
    /// everyone only where the owner, base and next-owner masks all have it.
    pub const fn edit_masks(
        &self,
        masks: &mut sl_wire::Permissions5,
        field: sl_proto::PermissionField,
        set: bool,
        bits: sl_wire::Permissions,
    ) {
        use sl_proto::PermissionField as Field;
        use sl_wire::Permissions;
        /// `current` with `bits` set or cleared, kept within `base`.
        const fn applied(
            current: Permissions,
            set: bool,
            bits: Permissions,
            base: Permissions,
        ) -> Permissions {
            let edited = if set {
                current.union(bits)
            } else {
                current.difference(bits)
            };
            Permissions::from_bits(edited.bits() & base.bits())
        }
        let base = masks.base;
        match (self.masks, field) {
            (MaskRules::SecondLife, Field::Owner) => {
                masks.owner = applied(masks.owner, set, bits, base);
            }
            // OpenSim rebuilds the owner mask from the base mask after every
            // edit but for move, the lock (`AdjustChildPrimPermissions`): an
            // owner may lock and unlock, and nothing else it sends sticks.
            (MaskRules::OpenSim, Field::Owner) => {
                if bits.contains(Permissions::MOVE) {
                    if !set {
                        masks.owner = masks.owner.difference(Permissions::MOVE);
                    } else if base.contains(Permissions::MOVE) {
                        masks.owner = masks.owner.union(Permissions::MOVE);
                    }
                }
            }
            (MaskRules::SecondLife | MaskRules::OpenSim, Field::Group) => {
                masks.group = applied(masks.group, set, bits, base);
            }
            (MaskRules::SecondLife, Field::Everyone) => {
                masks.everyone =
                    applied(masks.everyone, set, bits, base).difference(Permissions::MODIFY);
            }
            (MaskRules::OpenSim, Field::Everyone) => {
                let exportable = masks.owner.contains(Permissions::EXPORT)
                    && base.contains(Permissions::EXPORT)
                    && masks.next_owner.contains(Permissions::EXPORT);
                let bits = if set && !exportable {
                    bits.difference(Permissions::EXPORT)
                } else {
                    bits
                };
                masks.everyone = applied(masks.everyone, set, bits, base);
            }
            (MaskRules::SecondLife | MaskRules::OpenSim, Field::NextOwner) => {
                let rules = self.masks;
                let mut next = applied(masks.next_owner, set, bits, base);
                if !next.contains(Permissions::COPY) {
                    next = next.union(Permissions::TRANSFER);
                }
                if matches!(rules, MaskRules::OpenSim) {
                    next = next.union(Permissions::MOVE);
                }
                masks.next_owner = next;
            }
            // A base mask is nobody's to edit, nor a mask this crate does not
            // know of.
            _ => {}
        }
    }

    /// What becomes of an object moved to `to`, in a region with no
    /// neighbour where `to` lies beyond its edge.
    #[must_use]
    pub fn placement(&self, to: &sl_proto::Vector) -> Placement {
        let off_the_edge = !(0.0..=Self::REGION_SIDE_M).contains(&to.x)
            || !(0.0..=Self::REGION_SIDE_M).contains(&to.y);
        match self.out_of_world {
            OutOfWorld::Returned if off_the_edge || to.z > Self::SECOND_LIFE_CEILING_M => {
                Placement::Returned
            }
            OutOfWorld::Returned if to.z < 0.0 => Placement::Refused { in_full: false },
            OutOfWorld::Kept if off_the_edge => Placement::Refused { in_full: true },
            OutOfWorld::Returned | OutOfWorld::Kept => Placement::Taken,
        }
    }

    /// The text of the instant message Second Life sends the owner of the
    /// object `name` that went out of the world at `at`, over the parcel
    /// `parcel` — which is empty off a region's edge — of the region
    /// `region`.
    #[must_use]
    pub fn off_world_notice(
        name: &str,
        parcel: &str,
        region: &str,
        at: &sl_proto::Vector,
    ) -> String {
        format!(
            "Your object '{name}' has been returned to your inventory Lost and Found folder \
             from parcel '{parcel}' at {region} {:.0}, {:.0} because it went off-world.",
            at.x, at.y
        )
    }
}

/// OpenSim's `Util.FieldToString` for a field it takes for binary: sixteen
/// bytes a line, each as two hex digits and a space, a short line padded to
/// the same width, and then the bytes again as text with a full stop for
/// each that is not printable. The field's terminator is dumped with it.
fn hex_dump(field: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut bytes = field.to_vec();
    bytes.push(0);
    let mut dump = String::new();
    for (index, line) in bytes.chunks(16).enumerate() {
        if index != 0 {
            dump.push('\n');
        }
        for column in 0..16 {
            match line.get(column) {
                Some(byte) => {
                    // Writing into a `String` cannot fail.
                    let _written = write!(dump, "{byte:02X} ");
                }
                None => dump.push_str("   "),
            }
        }
        for byte in line {
            dump.push(if (0x20..0x7e).contains(byte) {
                char::from(*byte)
            } else {
                '.'
            });
        }
    }
    dump
}

/// What becomes of a name that is not plain ASCII ([`EditPolicy::text`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoredText {
    /// A question mark for every byte that is not printable ASCII, and for a
    /// pipe: Second Life.
    Questioned,
    /// A hex dump of the whole field: OpenSim.
    HexDumped,
}

/// Which bits of which mask an owner may change ([`EditPolicy::masks`],
/// [`EditPolicy::edit_masks`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaskRules {
    /// Second Life's.
    SecondLife,
    /// OpenSim's `SceneObjectPart.UpdatePermissions`.
    OpenSim,
}

/// The contents serial of a copy ([`EditPolicy::copy_contents_serial`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopiedSerial {
    /// The original's: Second Life.
    Originals,
    /// Two more than the original's: OpenSim, measured with one item in the
    /// contents.
    Advanced,
}

/// What an `ObjectDuplicateOnRay` that names no target does
/// ([`EditPolicy::ray_at_nothing`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RayAtNothing {
    /// A copy standing on the ray's end: Second Life.
    CopiesAtItsEnd,
    /// Nothing: OpenSim copies only onto a prim.
    Ignored,
}

/// What becomes of an object moved out of the world
/// ([`EditPolicy::out_of_world`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutOfWorld {
    /// It is returned to its owner's Lost And Found with an instant message,
    /// "because it went off-world"; a move under the ground is refused and
    /// the object stays: Second Life. The fake grid takes a height below zero
    /// for under the ground — what was measured is a move to 50 m below
    /// zero, with the ground at 46 m.
    Returned,
    /// It stands at any height it is sent to, and a move off the region's
    /// edge is refused with a full update of where it stands: OpenSim.
    Kept,
}

/// What a grid does with a move ([`EditPolicy::placement`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// The object goes where it was sent.
    Taken,
    /// The object stays where it stood, and the session that moved it is
    /// sent it again: in a terse update on Second Life, in a full one on
    /// OpenSim.
    Refused {
        /// Whether the object is sent again in full.
        in_full: bool,
    },
    /// The object leaves the world for its owner's Lost And Found.
    Returned,
}

/// How a grid states its region's record ([`ImitatedGrid::region_info_policy`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RegionInfoPolicy {
    /// Whether the record carries the extended flags (`RegionInfo3`).
    pub extended_flags_block: bool,
    /// Whether the record and `SimStats` state the region's own flags alone,
    /// leaving out the estate's ([`ESTATE_ONLY_FLAGS`]) the handshake carries.
    pub region_flags_only: bool,
    /// The combat settings the record carries, if it sends the block.
    pub combat: Option<sl_proto::RegionCombatSettings>,
    /// The redirect coordinates a region that redirects nowhere states, both
    /// ways.
    pub no_redirect: i32,
}

impl Default for RegionInfoPolicy {
    /// Second Life's, the fake grid's default flavour.
    fn default() -> Self {
        ImitatedGrid::SecondLife.region_info_policy()
    }
}

impl RegionInfoPolicy {
    /// The flags the record and `SimStats` state, for a region whose flags
    /// (as its handshake states them) are `flags`.
    #[must_use]
    pub const fn stated_flags(&self, flags: sl_proto::RegionFlags) -> sl_proto::RegionFlags {
        if self.region_flags_only {
            sl_proto::RegionFlags::from_bits(flags.bits() & !ESTATE_ONLY_FLAGS.bits())
        } else {
            flags
        }
    }
}

/// The estate's bits of the region flag space that OpenSim's handshake
/// carries and its `RegionInfo` and `SimStats` leave out: what
/// `EstateManagementModule.GetEstateFlags` adds and `GetRegionFlags` does not.
/// Measured as the first three (`region-info`, 2026-10-17); the rest by the
/// same source.
pub const ESTATE_ONLY_FLAGS: sl_proto::RegionFlags = sl_proto::RegionFlags::from_bits(
    sl_proto::RegionFlags::ALLOW_ACCESS_OVERRIDE.bits()
        | sl_proto::RegionFlags::EXTERNALLY_VISIBLE.bits()
        | sl_proto::RegionFlags::ALLOW_DIRECT_TELEPORT.bits()
        | sl_proto::RegionFlags::ESTATE_SKIP_SCRIPTS.bits()
        | sl_proto::RegionFlags::DENY_ANONYMOUS.bits()
        | sl_proto::RegionFlags::DENY_AGEUNVERIFIED.bits(),
);

/// The combat block Second Life's record carries for a region with no combat
/// rules of its own: flags `0x5`, a throttle of 100, regeneration 1, the rest
/// zero (Mauve, aditi, 2026-10-17).
pub const SECOND_LIFE_COMBAT: sl_proto::RegionCombatSettings = sl_proto::RegionCombatSettings {
    flags: 0x5,
    on_death: 0,
    damage_throttle: 100.0,
    regeneration_rate: 1.0,
    invulnerability_time: 0.0,
    damage_limit: 0.0,
};

/// How a grid answers the estate ([`ImitatedGrid::estate_policy`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EstatePolicy {
    /// Whether the `EstateAccess` capability refuses a resident without
    /// estate rights — `401`, OpenSim's answer — rather than answer it four
    /// `undef` lists, Second Life's.
    pub access_capability_refuses_residents: bool,
    /// How a restart is announced to the region.
    pub restart_notice: RestartNoticeForm,
    /// What a restart of `-1` seconds does to one being counted down.
    pub restart_recall: RestartRecall,
    /// How a freeze or an eject from somebody without the powers over the
    /// target's land is answered.
    pub land_admin_refusals: LandAdminRefusal,
    /// Whether the region's RAW heightmap transfers are narrated in alerts —
    /// OpenSim's "Terrain file written, starting download...", "Terrain
    /// Upload Complete. Loading...." and "Your terrain was loaded as a .raw
    /// file. It may take a few moments to appear." (`terrain-editing`,
    /// 2026-10-18). Second Life's are unmeasured: no test avatar may
    /// transfer them there.
    pub terrain_transfer_alerts: bool,
    /// When a region tells everybody of new terrain heights: on the commit
    /// (Second Life's, unmeasured — no test avatar may write them there), or
    /// a `RegionInfo` and a handshake for every corner of a `textureheights`
    /// and nothing on the commit (OpenSim's, `terrain-editing`, 2026-10-18).
    pub terrain_heights_told_per_corner: bool,
}

/// How a grid announces a region restart ([`EstatePolicy::restart_notice`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestartNoticeForm {
    /// Second Life's: an `AlertMessage` keyed `RegionRestartMinutes` (a
    /// minute or more ahead) or `RegionRestartSeconds`, its parameters the
    /// count and the region's `NAME`.
    Keyed,
    /// OpenSim's: a non-modal agent alert, `/Region will restart in 30
    /// seconds`, the duration spelled out in minutes and seconds.
    Spelled,
}

/// How a freeze or an eject from somebody without the powers over the
/// target's land is answered ([`EstatePolicy::land_admin_refusals`]),
/// measured by the `estate` census (2026-10-17).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LandAdminRefusal {
    /// Second Life's: an alert keyed `AvatarFreezeFailure` or
    /// `AvatarEjectFailed`, saying the asker has no admin permission for the
    /// parcel.
    Keyed,
    /// OpenSim's: nothing.
    Silent,
}

/// What a restart of `-1` seconds does to a restart being counted down
/// ([`EstatePolicy::restart_recall`]).
///
/// With none counted down both grids answer it with nothing (OpenSim measured
/// by the `estate` census, 2026-10-17).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestartRecall {
    /// The reference viewer's meaning, the one its Region tab's cancel button
    /// sends: the countdown called off. Nobody is told — what Second Life
    /// says, if anything, is unmeasured, as no test avatar may restart a
    /// region there.
    Cancels,
    /// OpenSim's (`EstateManagementModule.HandleEstateRestartSimRequest`): the
    /// restart put off to an hour from now, its notices then due again at the
    /// times they were; three times in the region's life at most, every `-1`
    /// counted whether or not a restart was pending.
    DelaysAnHour,
}

/// How a grid answers a sit request ([`ImitatedGrid::sit_policy`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SitPolicy {
    /// What a sit on an object the region does not have is refused with, or
    /// `None` on a grid that does not answer it. Second Life uses the alert
    /// it refuses a neighbour region's seat with, which is what an object it
    /// cannot find in the agent's own region amounts to; OpenSim logs "Sit
    /// requested on unknown object" and sends nothing.
    pub unknown_target: Option<SitRefusal>,
    /// Whether the `SitPosition` of an `AvatarSitResponse` for a seat with a
    /// sit target is where the avatar ends up. Both grids put the avatar
    /// [`SIT_TARGET_RAISE_M`] above the target a script sets; Second Life's
    /// response says that position and OpenSim's says the target, so only
    /// the avatar's own object update says the same thing on both.
    pub response_states_seated_position: bool,
    /// How far in front of where it sat an avatar that stands up is put, in
    /// metres, along the way it faced on the seat. The same for two avatars
    /// on each grid, from a seat with a sit target and from one without.
    pub stand_forward_m: f32,
    /// How far above where it sat it is put, in metres. Second Life stands
    /// it at the height it sat at and lets it drop; OpenSim lifts it first.
    pub stand_up_m: f32,
    /// Where a seat without a sit target — or with one somebody already
    /// took — puts an avatar.
    pub plain_seat: PlainSeat,
    /// How much higher than the avatars already on it a further avatar on a
    /// seat without a free target is put, in metres, for each of them:
    /// Second Life stacks them, OpenSim seats each where it would have sat
    /// alone.
    pub shared_seat_raise_m: f32,
    /// How far from a seat without a free sit target, along the ground, an
    /// avatar may be for the sit to be answered, or [`None`] for anywhere.
    /// Past it Second Life sends nothing at all — no response, no alert —
    /// and the client's own sit timeout ends the request; a seat with a free
    /// target is answered from anywhere on both.
    pub plain_reach_m: Option<f32>,
}

impl Default for SitPolicy {
    /// Second Life's, as every policy of a world no grid has adopted.
    fn default() -> Self {
        ImitatedGrid::SecondLife.sit_policy()
    }
}

/// How far from a seat without a sit target Second Life still answers a sit,
/// in metres: halfway between the furthest distance answered (7.5 m) and the
/// nearest refused (9.3 m) on 2026-10-08, the edge itself unmeasured.
pub const SECOND_LIFE_PLAIN_REACH_M: f32 = 8.4;

/// Where a seat without a sit target puts an avatar
/// ([`SitPolicy::plain_seat`]), measured on a half-metre cube asked for at
/// its centre (`sit-stand`, `avatar/sit`).
///
/// Both grids choose the spot by the point clicked and the prim's surface
/// (`book/src/gridspec/movement.md` § Where the avatar is put); the fake grid
/// does not search a surface, and puts every avatar on every such seat where
/// the measured cube put it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlainSeat {
    /// How far off the centre along the prim's own `x` the avatar is put, in
    /// metres: Second Life's edge is behind it, OpenSim's ahead.
    pub off_centre_m: f32,
    /// How far above the centre, in metres.
    pub above_m: f32,
    /// Whether the avatar faces outwards from that edge — turned half round
    /// on Second Life's side — rather than the prim's way.
    pub faces_outwards: bool,
    /// How much lower than where the avatar is put the response states the
    /// seat, in metres: Second Life's states 0.55 m against the 0.88 m its
    /// avatar update says; OpenSim's states where it is.
    pub stated_below_m: f32,
}

/// How far above a script's sit target both grids put the seated avatar, in
/// metres: `llSitTarget(<0, 0, 1>, …)` seated both test avatars at 1.35 m.
/// OpenSim's arithmetic is its `SIT_TARGET_ADJUSTMENT` of 0.4 m less 0.05 m
/// along the target's own up axis, "empirically determined to be what is
/// used in SL".
pub const SIT_TARGET_RAISE_M: f32 = 0.35;

/// A named alert refusing a sit ([`SitPolicy::unknown_target`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SitRefusal {
    /// The alert's name: its `AlertInfo` message.
    pub name: &'static str,
    /// The alert's text.
    pub text: &'static str,
}

/// Which sequence id a grid's post-edit push carries ([`ParcelPolicy`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditEcho {
    /// Always this id: Second Life's
    /// [`SELECTED_PARCEL_SEQUENCE_ID`], measured on an edit it refused (the
    /// test avatars own no land on aditi, so an accepted edit is unmeasured).
    Fixed(i32),
    /// The id the parcel was last sent under: OpenSim's `LandObject` keeps
    /// `m_lastSeqId` and reuses it for a snap-selection push with sequence 0,
    /// so the echo carries the id of the client's last properties request.
    LastSequence,
}

/// How a grid refuses a login ([`ImitatedGrid::login_refusals`]).
///
/// Both grids answer a wrong password and a name they have never heard of
/// **identically**, with the reason `key`, so neither tells a caller which
/// accounts exist; and both end the session an avatar already had when the
/// same account logs in again. They differ in everything else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoginRefusals {
    /// The text of a `key` refusal.
    pub bad_credentials_message: &'static str,
    /// The localisation key sent with it (`message_id`, and with it an empty
    /// `message_args`). Second Life only.
    pub bad_credentials_message_id: Option<&'static str>,
    /// Whether a refusal carries a per-response incident id
    /// (`Linden_Error_Code`). Second Life only.
    pub stamps_error_code: bool,
    /// The text of a `presence` refusal for an avatar the grid believes is
    /// already logged in. OpenSim's was measured; Second Life never gave one
    /// (it admits the second login), so its flavour keeps the wire crate's.
    pub already_logged_in_message: &'static str,
    /// What becomes of a login of an avatar that is in world.
    pub second_login: SecondLogin,
    /// The `KickUser` reason the session already in world is ended with —
    /// which both grids do, whatever they answer the second login.
    pub second_login_kick_reason: &'static str,
}

/// What a grid answers a login of an avatar that is already in world
/// ([`LoginRefusals::second_login`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecondLogin {
    /// The new login gets in and takes the avatar over. Second Life.
    Admitted,
    /// The new login is refused as `presence` — but the refusal clears the
    /// way, so the next attempt gets in. OpenSim.
    Refused,
}

/// The login response's fields a grid sends or omits regardless of the
/// request's `options` list ([`ImitatedGrid::login_fields`]).
///
/// Both grids send `look_at`, `max-agent-groups`, `map-server-url` and the
/// library owner; neither sends `voice-config` or a currency symbol. Those need
/// no row. What is here is where the two disagree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoginFields {
    /// Whether the response carries `home`. OpenSim does; aditi did not, even
    /// with every option asked for.
    pub home: bool,
    /// Whether the response carries `region_size_x` / `region_size_y`. Only
    /// OpenSim, whose regions may be larger than 256 m, sends them.
    pub region_size: bool,
    /// The `max-agent-groups` figure, or `None` for the account's own package
    /// limit — which is what Second Life sends (50 for a `Base` account on
    /// aditi, its `group_membership_limit`).
    pub max_agent_groups: Option<u32>,
    /// The content sections and the one-grid scalars, with the values each
    /// grid was measured sending.
    pub sections: LoginSections,
}

/// How a grid stores the name a viewer gives an item
/// ([`ImitatedGrid::item_names`]): `inventory/listing` named a notecard
/// "élan".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemNames {
    /// The reference viewer's `correctInventoryName`, which Second Life
    /// applies itself: every byte past ASCII (and every control byte but a
    /// line feed) a space, every `|` a space, trimmed and cut to 63 bytes —
    /// aditi stored "élan" as "lan".
    Corrected,
    /// OpenSim's `Util.FieldToString` over the field's bytes, its trailing
    /// NUL in: a name of printable ASCII as it is, any other as a hex dump,
    /// sixteen bytes a row, each as two hex digits and a space and then the
    /// printable ones as themselves and the rest as dots — the local OpenSim
    /// stored "élan" as `C3 A9 6C 61 6E 00` and padding, then `..lan.`.
    Dumped,
}

/// The longest item name Second Life keeps, in bytes
/// (`DB_INV_ITEM_NAME_STR_LEN`).
const ITEM_NAME_BYTES: usize = 63;

impl ItemNames {
    /// The name the grid stores for `name`.
    #[must_use]
    pub fn stored(self, name: &str) -> String {
        match self {
            Self::Corrected => {
                let bytes: Vec<u8> = name
                    .bytes()
                    .map(|byte| {
                        if (byte < 0x20 && byte != b'\n') || byte >= 0x80 || byte == b'|' {
                            b' '
                        } else {
                            byte
                        }
                    })
                    .collect();
                let text = String::from_utf8_lossy(&bytes);
                let trimmed = text.trim();
                let mut end = trimmed.len().min(ITEM_NAME_BYTES);
                while !trimmed.is_char_boundary(end) {
                    end = end.saturating_sub(1);
                }
                trimmed.get(..end).unwrap_or_default().to_owned()
            }
            Self::Dumped => {
                let printable =
                    |byte: u8| (0x20..=0x7E).contains(&byte) || matches!(byte, 0x09 | 0x0A | 0x0D);
                if name.bytes().all(printable) {
                    return name.to_owned();
                }
                let mut bytes = name.as_bytes().to_vec();
                bytes.push(0);
                let rows: Vec<String> = bytes
                    .chunks(16)
                    .map(|row| {
                        let mut line = String::new();
                        for slot in 0..16 {
                            match row.get(slot) {
                                Some(byte) => {
                                    for nibble in [byte >> 4, byte & 0x0F] {
                                        line.extend(
                                            char::from_digit(u32::from(nibble), 16)
                                                .map(|digit| digit.to_ascii_uppercase()),
                                        );
                                    }
                                    line.push(' ');
                                }
                                None => line.push_str("   "),
                            }
                        }
                        line.extend(row.iter().map(|byte| {
                            if (0x20..0x7E).contains(byte) {
                                char::from(*byte)
                            } else {
                                '.'
                            }
                        }));
                        line
                    })
                    .collect();
                rows.join("\n")
            }
        }
    }
}

#[cfg(test)]
mod test {
    use pretty_assertions::{assert_eq, assert_ne};

    use super::*;

    /// The names `inventory/listing`'s "élan" notecard was stored under:
    /// "lan" on aditi, the hex dump on the local OpenSim; a plain name as it
    /// is on both.
    #[test]
    fn an_item_name_is_stored_as_its_grid_stores_it() {
        assert_eq!(ItemNames::Corrected.stored("élan"), "lan");
        assert_eq!(ItemNames::Corrected.stored(" a|b "), "a b");
        assert_eq!(ItemNames::Corrected.stored(&"x".repeat(70)).len(), 63);
        assert_eq!(
            ItemNames::Dumped.stored("élan"),
            format!("C3 A9 6C 61 6E 00 {}..lan.", " ".repeat(30))
        );
        for names in [ItemNames::Corrected, ItemNames::Dumped] {
            assert_eq!(names.stored("aaa Helper"), "aaa Helper");
        }
    }

    /// The default is the grid the workspace targets. Every derived knob reads
    /// this, so it is the one place a stock fake grid's whole personality is
    /// decided.
    #[test]
    fn a_grid_nobody_configured_is_second_life() {
        assert_eq!(ImitatedGrid::default(), ImitatedGrid::SecondLife);
    }

    /// A region's budget is its product's on Second Life and one number on
    /// OpenSim, and its parcels share it by area — each owner's total being
    /// what they hold across the region.
    #[test]
    fn a_regions_budget_follows_its_product_and_is_shared_by_area() {
        use sl_proto::{LandArea, ProductType, RegionLocalParcelId};
        use sl_types::key::{AgentKey, OwnerKey};

        let sl = ImitatedGrid::SecondLife;
        assert_eq!(
            sl.region_capacity(ProductType::FullRegion).land_impact,
            20_000
        );
        assert_eq!(
            sl.region_capacity(ProductType::Homestead).land_impact,
            7_500
        );
        assert_eq!(sl.region_capacity(ProductType::Openspace).max_agents, 15);
        for product in [ProductType::Homestead, ProductType::Openspace] {
            assert_eq!(
                ImitatedGrid::OpenSim.region_capacity(product).land_impact,
                15_000,
                "OpenSim has no products"
            );
        }

        let owner = |id: u128| OwnerKey::Agent(AgentKey::from(uuid::Uuid::from_u128(id)));
        let parcel = |id: i32, area: u32, held_by: u128| {
            let mut parcel =
                crate::world::region_wide_parcel(RegionLocalParcelId(id), owner(held_by), "Land");
            parcel.area = LandArea(area);
            parcel
        };
        // A quarter and a half for one owner, the last quarter for another.
        let mut parcels = vec![
            parcel(1, 128 * 128, 1),
            parcel(2, 128 * 256, 1),
            parcel(3, 128 * 128, 2),
        ];
        sl.region_capacity(ProductType::FullRegion)
            .allot(&mut parcels);
        let allowances: Vec<(i32, i32)> = parcels
            .iter()
            .map(|parcel| (parcel.max_prims, parcel.sim_wide_max_prims))
            .collect();
        assert_eq!(
            allowances,
            vec![(5_000, 15_000), (10_000, 15_000), (5_000, 5_000)]
        );
    }

    /// The two grids take opposite sides of every knob derived here. That is
    /// not a coincidence worth asserting for its own sake — it is the check
    /// that a knob added later actually *decides* something, rather than
    /// answering both flavours the same way and only looking derived.
    #[test]
    fn every_derived_knob_separates_the_two_grids() {
        let sl = ImitatedGrid::SecondLife;
        let opensim = ImitatedGrid::OpenSim;
        assert_ne!(sl.object_assets(), opensim.object_assets());
        assert_ne!(sl.honors_login_options(), opensim.honors_login_options());
        assert_ne!(
            sl.advertises_open_sim_extras(),
            opensim.advertises_open_sim_extras()
        );
        assert_ne!(sl.voice_backend(), opensim.voice_backend());
        assert_ne!(sl.legacy_udp_inventory(), opensim.legacy_udp_inventory());
        assert_ne!(sl.rez_policy(), opensim.rez_policy());
        assert_ne!(sl.edit_policy(), opensim.edit_policy());
        assert_ne!(sl.link_policy(), opensim.link_policy());
        assert_ne!(sl.upload_announcements(), opensim.upload_announcements());
        assert_ne!(sl.bakes(), opensim.bakes());
        assert_ne!(sl.region_protocol_bits(), opensim.region_protocol_bits());
        assert_ne!(sl.prices(), opensim.prices());
        assert_ne!(
            sl.describes_account_entitlements(),
            opensim.describes_account_entitlements()
        );
        assert_ne!(sl.sit_policy(), opensim.sit_policy());
        let (sl_parcels, opensim_parcels) = (sl.parcel_policy(), opensim.parcel_policy());
        assert_ne!(
            sl_parcels.answers_request_by_id,
            opensim_parcels.answers_request_by_id
        );
        assert_ne!(sl_parcels.edit_echo, opensim_parcels.edit_echo);
        assert_ne!(
            sl_parcels.udp_edit_nulls_media_type,
            opensim_parcels.udp_edit_nulls_media_type
        );
        assert_ne!(
            sl_parcels.unset_media_loops,
            opensim_parcels.unset_media_loops
        );
        assert_ne!(
            sl_parcels.sends_extended_blocks,
            opensim_parcels.sends_extended_blocks
        );
        assert_ne!(
            sl_parcels.parcel_return_reads_task_ids,
            opensim_parcels.parcel_return_reads_task_ids
        );
        assert_ne!(
            sl_parcels.owners_reply_over_event_queue,
            opensim_parcels.owners_reply_over_event_queue
        );
        assert_ne!(sl_parcels.wire_types, opensim_parcels.wire_types);
        assert_ne!(
            sl.environment_change_reply(),
            opensim.environment_change_reply()
        );
        assert_ne!(
            sl.attachment_resources_label(),
            opensim.attachment_resources_label()
        );
        assert_ne!(sl.stock_day(), opensim.stock_day());
        assert_ne!(sl.logout_reply(), opensim.logout_reply());
        assert_ne!(sl.circuit_policy(), opensim.circuit_policy());
        assert_ne!(sl.arrival_policy(), opensim.arrival_policy());
        assert_ne!(sl.terrain_policy(), opensim.terrain_policy());
        assert_ne!(sl.teleport_policy(), opensim.teleport_policy());
        let (sl_view, opensim_view) = (sl.neighbour_policy(), opensim.neighbour_policy());
        assert_ne!(sl_view.reach, opensim_view.reach);
        assert_ne!(sl_view.retire_delay, opensim_view.retire_delay);
        assert_ne!(sl_view.states_region_size, opensim_view.states_region_size);
        assert_ne!(sl_view.crossing_look_at, opensim_view.crossing_look_at);
        assert_ne!(
            sl_view.handshake_on_crossing,
            opensim_view.handshake_on_crossing
        );
        assert_ne!(sl_view.vehicle_handover, opensim_view.vehicle_handover);
        assert_ne!(
            sl.stock_simulator_features(),
            opensim.stock_simulator_features()
        );
        assert_ne!(
            sl.region_capacity(sl_proto::ProductType::FullRegion),
            opensim.region_capacity(sl_proto::ProductType::FullRegion)
        );
    }

    /// The draw distances each grid was measured holding a neighbour at
    /// (2026-10-07): on aditi 126 m did not reach a region sharing an edge
    /// and 128 m did, 180 m did not reach the one touching at a corner and
    /// 184 m did; on OpenSim, from the middle of a region, 32 m reached
    /// nothing and 100 m everything.
    #[test]
    fn each_grid_reaches_the_neighbours_it_was_measured_reaching() {
        let sl = ImitatedGrid::SecondLife.neighbour_policy();
        // Where the aditi avatar stood: eight metres from two borders, so no
        // figure below is a distance to anything.
        let corner = (7.7, 10.1);
        let (west, south, south_west) = ((-1, 0), (0, -1), (-1, -1));
        for edge in [west, south] {
            assert!(!sl.reaches(126.0, corner, edge));
            assert!(sl.reaches(128.0, corner, edge));
        }
        assert!(!sl.reaches(180.0, corner, south_west));
        assert!(sl.reaches(184.0, corner, south_west));
        // ... and the same from anywhere else.
        assert!(!sl.reaches(126.0, (128.0, 128.0), west));

        let opensim = ImitatedGrid::OpenSim.neighbour_policy();
        let middle = (128.0, 128.0);
        for neighbour in [(1, 0), (0, 1), (1, 1)] {
            assert!(!opensim.reaches(32.0, middle, neighbour));
            assert!(opensim.reaches(100.0, middle, neighbour));
            assert!(opensim.reaches(512.0, middle, neighbour));
        }
        // Twelve metres from the eastern border even the smallest view
        // reaches east, and still not north.
        assert!(opensim.reaches(32.0, (244.0, 128.0), (1, 0)));
        assert!(!opensim.reaches(32.0, (244.0, 128.0), (0, 1)));
        // And from the western edge the largest does not reach east at all.
        assert!(!opensim.reaches(512.0, (0.0, 128.0), (1, 0)));
    }

    /// The bake policy is four coupled advertisements, and the flavour has to
    /// carry all four: a grid that says it is OpenSim while still naming an
    /// appearance service is the shape of divergence this whole module exists
    /// to make impossible, and one that drops the service while still stamping
    /// an `AppearanceData` block is the *worse* shape — every avatar a cloud,
    /// silently.
    #[test]
    fn an_open_sim_flavoured_grid_bakes_nothing_of_its_own() {
        let opensim = ImitatedGrid::OpenSim.bakes();
        assert_eq!(opensim, BakePolicy::ClientSide);
        assert!(!opensim.advertises_appearance_service());
        assert!(!opensim.grants_bake_capability());
        assert_eq!(opensim.region_protocol_bits(), 0);

        let sl = ImitatedGrid::SecondLife.bakes();
        assert_eq!(sl, BakePolicy::ServerSide);
        assert!(sl.advertises_appearance_service());
        assert!(sl.grants_bake_capability());
        assert_eq!(
            sl.region_protocol_bits(),
            crate::bakes::REGION_PROTOCOL_SERVER_BAKES
        );
    }

    /// The two halves of `RegionProtocols` are independent, and the whole field
    /// is what a region handshake carries: OpenSim's bit 63 is measured from
    /// `LLClientView.SendRegionHandshake`, and it survives a grid that has been
    /// told to bake server-side anyway.
    #[test]
    fn the_region_protocol_halves_compose() {
        assert_eq!(
            ImitatedGrid::OpenSim.region_protocol_bits()
                | ImitatedGrid::OpenSim.bakes().region_protocol_bits(),
            REGION_PROTOCOL_BAKES_ON_MESH
        );
        assert_eq!(
            ImitatedGrid::SecondLife.region_protocol_bits()
                | ImitatedGrid::SecondLife.bakes().region_protocol_bits(),
            crate::bakes::REGION_PROTOCOL_SERVER_BAKES
        );
        // An explicit override moves only its own half.
        assert_eq!(
            ImitatedGrid::OpenSim.region_protocol_bits()
                | BakePolicy::ServerSide.region_protocol_bits(),
            REGION_PROTOCOL_BAKES_ON_MESH | crate::bakes::REGION_PROTOCOL_SERVER_BAKES
        );
    }

    /// Only OpenSim still serves the UDP inventory fetch, and getting that
    /// backwards would let a viewer that depends on it pass against a grid
    /// claiming to be Second Life. A **take** is another matter: both grids
    /// were measured announcing its item with the legacy message
    /// (`object-rez-derez`, 2026-10-10), where this test used to hold Second
    /// Life to a `BulkUpdateInventory` nobody had measured.
    #[test]
    fn only_the_open_sim_flavour_serves_the_legacy_inventory_fetch() {
        assert_eq!(
            ImitatedGrid::OpenSim.legacy_udp_inventory(),
            LegacyUdpInventory::Served
        );
        assert_eq!(
            ImitatedGrid::OpenSim.inventory_announcement(),
            InventoryAnnouncement::Legacy
        );
        assert_eq!(
            ImitatedGrid::SecondLife.legacy_udp_inventory(),
            LegacyUdpInventory::Refused
        );
        assert_eq!(
            ImitatedGrid::SecondLife.inventory_announcement(),
            InventoryAnnouncement::Legacy
        );
    }

    /// A take and a *save* are announced by **different** rules: the grids
    /// agree about the one and not about the other. Written as one test
    /// because the mistake it guards against is reusing one answer for both
    /// questions: every part of it is a measurement
    /// (`notecard-create-update`'s `save_announcement`, `asset-upload`'s
    /// `upload_announcement`, `object-rez-derez`'s take legs), so a "tidying"
    /// that collapsed the two enums would be wrong about a live grid.
    #[test]
    fn a_take_and_a_save_are_announced_by_different_rules() {
        assert_eq!(
            ImitatedGrid::SecondLife.inventory_announcement(),
            InventoryAnnouncement::Legacy
        );
        assert_eq!(
            ImitatedGrid::SecondLife.upload_announcements().saved,
            UploadAnnouncement::Legacy
        );
        assert_eq!(
            ImitatedGrid::OpenSim.inventory_announcement(),
            InventoryAnnouncement::Legacy
        );
        assert_eq!(
            ImitatedGrid::OpenSim.upload_announcements().saved,
            UploadAnnouncement::Silent
        );
    }

    /// The half of the upload table the two grids **agree** on, which is the
    /// half that was got wrong by reasoning from the other half.
    ///
    /// It is asserted rather than left implicit because the wrong answer is the
    /// tempting one: Second Life sends the legacy push after an in-place save,
    /// and "so it must send it after a creation too" is what the fake grid
    /// served until the aditi run (2026-09-08, `asset-upload`) recorded `none`
    /// on both grids. A future flavour that starts announcing a creation should
    /// have to delete this test on purpose.
    #[test]
    fn no_live_grid_announces_an_item_a_capability_upload_created() {
        for grid in [ImitatedGrid::SecondLife, ImitatedGrid::OpenSim] {
            assert_eq!(
                grid.upload_announcements().created,
                UploadAnnouncement::Silent,
                "{grid:?} announced an item a NewFileAgentInventory upload created"
            );
        }
    }

    /// The fake grid's own default has to be the one Second Life actually is,
    /// and the other side has to be silence rather than a Vivox fixture: this
    /// workspace implements no Vivox-shaped voice, so a grid defaulting to it
    /// would serve a path nothing here speaks.
    #[test]
    fn the_stock_grid_speaks_webrtc_and_the_other_one_speaks_nothing() {
        assert_eq!(
            ImitatedGrid::SecondLife.voice_backend(),
            VoiceBackend::WebRtc
        );
        assert_eq!(ImitatedGrid::OpenSim.voice_backend(), VoiceBackend::Silent);
        assert_eq!(VoiceBackend::default(), VoiceBackend::WebRtc);
    }

    /// **The two flavours answer an update's completion differently**, and the
    /// stock grid is the strict one.
    ///
    /// This is the divergence a client is most likely to depend on without
    /// noticing, because the lenient answer makes a broken correlation work: a
    /// viewer that matches "my save landed" on the echoed item passes against
    /// OpenSim and hangs on "Saving…" against Second Life. Modelling only the
    /// lenient side is what let exactly that ship — so the default has to be the
    /// side that fails it, and the other side has to remain reachable, or a run
    /// imitating OpenSim is not imitating OpenSim.
    #[test]
    fn only_the_open_sim_flavour_echoes_a_rewritten_item() {
        assert_eq!(
            ImitatedGrid::SecondLife.update_completion_item(),
            UpdateCompletionItem::Omitted
        );
        assert_eq!(
            ImitatedGrid::OpenSim.update_completion_item(),
            UpdateCompletionItem::Echoed
        );
        assert_eq!(
            UpdateCompletionItem::default(),
            UpdateCompletionItem::Omitted
        );
        assert!(!UpdateCompletionItem::Omitted.names_item());
        assert!(UpdateCompletionItem::Echoed.names_item());
    }

    /// **A name is kept as each grid was measured keeping it**
    /// (`object-edit`, 2026-10-10): Second Life a question mark for every
    /// byte that is not printable ASCII and for a pipe, OpenSim a hex dump of
    /// a field with such a byte in it and an ASCII one up to its first line
    /// break; both 63 bytes of a name and 127 of a description.
    #[test]
    fn a_name_is_kept_as_each_grid_keeps_it() {
        let sl = ImitatedGrid::SecondLife.edit_policy();
        let opensim = ImitatedGrid::OpenSim.edit_policy();
        let name = EditPolicy::NAME_BYTES;
        assert_eq!(sl.kept_text("a|b\nc", name), "a?b?c");
        assert_eq!(opensim.kept_text("a|b\nc", name), "a|b");
        assert_eq!(sl.kept_text("on\u{e9}off \u{20ac}", name), "on??off ???");
        assert_eq!(
            opensim.kept_text("on\u{e9}off \u{20ac}", name),
            "6F 6E C3 A9 6F 66 66 20 E2 82 AC 00             on..off ...."
        );
        assert_eq!(sl.kept_text("", name), "");
        assert_eq!(opensim.kept_text("", name), "");
        let long = "n".repeat(254);
        for policy in [sl, opensim] {
            assert_eq!(policy.kept_text(&long, name).len(), 63);
            assert_eq!(
                policy.kept_text(&long, EditPolicy::DESCRIPTION_BYTES).len(),
                127
            );
        }
    }

    /// **An owner's edits of a prim's masks land as each grid was measured
    /// landing them**, one after another on a prim nobody has edited: the
    /// rows of `book/src/gridspec/building.md` § Masks.
    #[test]
    fn masks_are_edited_as_each_grid_edits_them() {
        use sl_proto::PermissionField as Field;
        use sl_wire::Permissions;
        let everything = Permissions::ALL;
        let four = Permissions::MOVE
            .union(Permissions::COPY)
            .union(Permissions::MODIFY)
            .union(Permissions::TRANSFER);
        // The edit, then the mask it names as Second Life and as OpenSim
        // read afterwards.
        let edits = [
            (Field::NextOwner, true, everything, 0x7fff_ffff, 0x0009_e000),
            (
                Field::NextOwner,
                false,
                everything,
                0x0000_2000,
                0x0008_2000,
            ),
            (
                Field::Everyone,
                true,
                Permissions::COPY.union(Permissions::MOVE),
                0x0008_8000,
                0x0008_8000,
            ),
            (
                Field::Everyone,
                true,
                Permissions::MODIFY.union(Permissions::TRANSFER),
                0x0008_a000,
                0x0008_e000,
            ),
            (Field::Everyone, true, everything, 0x7fff_bfff, 0x0008_e000),
            (Field::Everyone, false, everything, 0, 0),
            (Field::Group, true, four, 0x0008_e000, 0x0008_e000),
            (Field::Group, false, everything, 0, 0),
            (
                Field::Owner,
                false,
                Permissions::TRANSFER,
                0x7fff_dfff,
                0x0009_e000,
            ),
            // The lock: both grids take move off the owner mask and put it
            // back.
            (
                Field::Owner,
                false,
                Permissions::MOVE,
                0x7ff7_dfff,
                0x0001_e000,
            ),
            (
                Field::Owner,
                true,
                Permissions::MOVE,
                0x7fff_dfff,
                0x0009_e000,
            ),
            (
                Field::Base,
                false,
                Permissions::TRANSFER,
                0x7fff_ffff,
                0x0009_e000,
            ),
        ];
        for (flavour, pick) in [
            (ImitatedGrid::SecondLife, 0_usize),
            (ImitatedGrid::OpenSim, 1),
        ] {
            let owner = flavour.properties_policy().new_prim_owner_mask;
            let mut masks = sl_wire::Permissions5 {
                base: owner,
                owner,
                group: Permissions::NONE,
                everyone: Permissions::NONE,
                next_owner: Permissions::MOVE.union(Permissions::TRANSFER),
            };
            for (field, set, bits, second_life, opensim) in edits {
                flavour
                    .edit_policy()
                    .edit_masks(&mut masks, field, set, bits);
                let read = match field {
                    Field::Base => masks.base,
                    Field::Owner => masks.owner,
                    Field::Group => masks.group,
                    Field::Everyone => masks.everyone,
                    _next_owner => masks.next_owner,
                };
                let measured = if pick == 0 { second_life } else { opensim };
                assert_eq!(
                    format!("{:#010x}", read.bits()),
                    format!("{measured:#010x}"),
                    "{flavour:?}: {field:?} after {} {:#010x}",
                    if set { "setting" } else { "clearing" },
                    bits.bits()
                );
            }
        }
    }

    /// **A move ends where each grid was measured ending it**: taken,
    /// refused, or — on Second Life, above the ceiling and off the edge —
    /// out of the world; and a side is kept within each grid's limits.
    #[test]
    fn a_place_and_a_size_are_kept_as_each_grid_keeps_them() {
        let at = |x: f32, z: f32| sl_proto::Vector { x, y: 128.0, z };
        let sl = ImitatedGrid::SecondLife.edit_policy();
        let opensim = ImitatedGrid::OpenSim.edit_policy();
        assert_eq!(sl.placement(&at(128.0, 30.0)), Placement::Taken);
        assert_eq!(sl.placement(&at(128.0, 5000.0)), Placement::Returned);
        assert_eq!(sl.placement(&at(-10.0, 30.0)), Placement::Returned);
        assert_eq!(
            sl.placement(&at(128.0, -50.0)),
            Placement::Refused { in_full: false }
        );
        assert_eq!(opensim.placement(&at(128.0, 5000.0)), Placement::Taken);
        assert_eq!(opensim.placement(&at(128.0, -50.0)), Placement::Taken);
        assert_eq!(
            opensim.placement(&at(-10.0, 30.0)),
            Placement::Refused { in_full: true }
        );

        let sent = sl_proto::Vector {
            x: 1000.0,
            y: 0.001,
            z: 0.5,
        };
        let kept = sl.kept_scale(&sent);
        assert_eq!(format!("{} {} {}", kept.x, kept.y, kept.z), "64 0.01 0.5");
        let kept = opensim.kept_scale(&sent);
        assert_eq!(format!("{} {} {}", kept.x, kept.y, kept.z), "256 0.001 0.5");
    }
}
