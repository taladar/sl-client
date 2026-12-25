//! The sans-I/O session state machine: login, circuit establishment,
//! keep-alive, and clean logout, driven entirely by passed-in time.

use crate::bookkeeping_ids::TransactionId;
use crate::link::{ReliableLink, deadline, merge_deadline};
use crate::mute::MuteList;
use crate::scoped_id::CircuitId;
use crate::types::{
    AssetType, Camera, CircuitProbe, Diagnostic, Event, Friend, ImageCodec, LoginAccount,
    LoginParams, RegionHandshakeReplyFlags, Throttle,
};
use sl_types::key::{AgentKey, ExperienceKey, FriendKey, InventoryKey, ObjectKey};
use sl_types::lsl::Rotation;
use sl_types::lsl::ScriptPermissions;
use sl_types::lsl::Vector;
use sl_types::map::Distance;
use sl_types::map::RegionCoordinates;
use sl_wire::CircuitCode;
use sl_wire::ControlFlags;
use sl_wire::RegionHandle;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::net::SocketAddr;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// How often an `AgentUpdate` is sent to keep the agent active.
const AGENT_UPDATE_INTERVAL: Duration = Duration::from_millis(1000);
/// How long the session waits for a `LogoutReply` before it ends the logout
/// itself, as [`Event::LoggedOut`](crate::Event::LoggedOut) with a
/// [`Diagnostic::ExpectedReplyMissing`](crate::Diagnostic::ExpectedReplyMissing).
///
/// A grid may never answer — OpenSim usually does not — so this timeout *is*
/// the logout there. A driver that puts its own deadline around a quit has to
/// make it longer than this, or it cuts the session off before the session
/// has ended (and before whatever the driver does when it ends, such as
/// saving the inventory cache).
pub const LOGOUT_TIMEOUT: Duration = Duration::from_secs(5);
/// How long to wait for a `TeleportFinish` before declaring the teleport failed.
const TELEPORT_TIMEOUT: Duration = Duration::from_secs(30);
/// How long after a teleport fails or is cancelled ahead of its own start a
/// `TeleportStart` that arrives outside a teleport is still taken as part of
/// the ended one.
///
/// Second Life sends a refused teleport's `TeleportStart` over UDP and its
/// `TeleportFailed` over the event queue, so the two can arrive in either
/// order, and a cancel can overtake the start too; a start that comes second
/// would otherwise begin a teleport of the
/// grid's own that nothing ends. Ignoring it is safe for a teleport the grid
/// really does start in the window: that one ends in a `TeleportFinish` (or a
/// `TeleportLocal`), which the session honours without a start. Long enough
/// to cover a reliable datagram's resends after a lost first copy.
const LATE_TELEPORT_START_WINDOW: Duration = Duration::from_secs(10);
/// The alert key under which Second Life answers a `TeleportCancel`.
const TELEPORT_CANCELLED_ALERT: &str = "TPCancelled";
/// How long to wait for an `AvatarSitResponse` before giving up on a sit
/// request and surfacing a [`Diagnostic::ExpectedReplyMissing`](crate::Diagnostic::ExpectedReplyMissing).
const SIT_TIMEOUT: Duration = Duration::from_secs(15);
/// The `AlertInfo` names under which a simulator refuses a sit request —
/// the reference's sit-refusal notifications (`notifications.xml`). Second
/// Life names its refusals; one of these ends a pending sit at once rather
/// than leaving it to [`SIT_TIMEOUT`].
const SIT_REFUSAL_ALERTS: &[&str] = &[
    "SitFailNotSameRegion",
    "SitFailCantMove",
    "SitFailNotAllowedOnLand",
    "CantSitNoRoom",
    "CantSitNoSuitableSurface",
];
/// The texts with which OpenSim refuses a sit request from the agent's own
/// region. It names none of its alerts, so its two sit refusals
/// (`ScenePresence.PhysicsSit` and `PhysicsSitResponse`) are known by their
/// wording, compared without the space each begins with; like a named
/// refusal, one of these ends a pending sit at once.
const SIT_REFUSAL_TEXTS: &[&str] = &[
    "There is no suitable surface to sit on, try another spot.",
    "Sit position on restricted land, try another spot",
];
/// The default draw distance (metres) advertised in keep-alive `AgentUpdate`s,
/// large enough that the simulator enables the neighbouring regions.
const DEFAULT_DRAW_DISTANCE: Distance = Distance::new(256.0);
/// The identity (no-op) rotation: the default body/head facing.
pub(crate) const IDENTITY_ROTATION: Rotation = Rotation {
    x: 0.0,
    y: 0.0,
    z: 0.0,
    s: 1.0,
};

/// The HTTP capability for fetching inventory folder contents (a POST of an LLSD
/// folder list). Used as the seed capability name, the request cap, and the
/// message tag a driver feeds back via [`Session::handle_caps_event`].
pub const CAP_FETCH_INVENTORY: &str = "FetchInventoryDescendents2";

/// The HTTP capability for fetching **shared Library** folder contents — the same
/// request/response shape as [`CAP_FETCH_INVENTORY`] but POSTed with the Library
/// owner id so the read-only Library tree (held under
/// [`InventoryOwner::Library`](crate::InventoryOwner)) is fetched separately from
/// the agent's own inventory. Stock OpenSim does not serve this cap (the Library
/// is reachable there only over the UDP `FetchInventoryDescendents` path); it is a
/// Second-Life capability.
pub const CAP_FETCH_LIBRARY: &str = "FetchLibDescendents2";

/// The HTTP capability for fetching individual inventory **items** by id (a
/// POST of `{ agent_id, items: [ { owner_id, item_id } ] }`) — the reference
/// viewer's per-item fallback when an item is referenced (a worn link, a
/// gesture) before its containing folder has been listed. The reply is the
/// same flat item shape as the descendents caps and folds into
/// [`Event::InventoryBulkUpdate`] via
/// [`Session::handle_caps_event`].
pub const CAP_FETCH_INVENTORY_ITEM: &str = "FetchInventory2";

/// The HTTP capability for fetching individual **shared Library** items by id —
/// the same request/response shape as [`CAP_FETCH_INVENTORY_ITEM`] but with the
/// Library owner, folding under
/// [`InventoryOwner::Library`](crate::InventoryOwner).
pub const CAP_FETCH_LIBRARY_ITEM: &str = "FetchLib2";

/// The HTTP capability for fetching a group's full member roster (a POST of an
/// LLSD `{ group_id }` map — the modern Second Life path that replaces the UDP
/// `GroupMembersRequest`/`Reply`). The LLSD response is decoded by
/// [`Session::handle_caps_event`] into [`Event::GroupMembers`].
pub const CAP_GROUP_MEMBER_DATA: &str = "GroupMemberData";

/// The HTTP capability for fetching a texture by UUID (an HTTP `GET` of
/// `?texture_id=<uuid>`, returning a `.j2c` codestream). The modern Second Life
/// path that replaces the legacy UDP `RequestImage`/`ImageData` stream; the
/// driver fetches it and surfaces an [`Event::TextureReceived`].
pub const CAP_GET_TEXTURE: &str = "GetTexture";

/// The HTTP capability for fetching a mesh asset by UUID (an HTTP `GET` of
/// `?mesh_id=<uuid>`). Surfaces as an [`Event::AssetReceived`].
pub const CAP_GET_MESH: &str = "GetMesh";

/// The newer HTTP capability for fetching a mesh asset by UUID, preferred over
/// [`CAP_GET_MESH`] when offered.
pub const CAP_GET_MESH2: &str = "GetMesh2";

/// The HTTP capability for fetching a generic asset by UUID and class (an HTTP
/// `GET` of `?<class>_id=<uuid>`, e.g. `?sound_id=`/`?animatn_id=`). The modern
/// path that replaces the legacy UDP `TransferRequest` for every asset class;
/// surfaces as an [`Event::AssetReceived`]. Both Second Life and OpenSim expose
/// it under the name `ViewerAsset`.
pub const CAP_VIEWER_ASSET: &str = "ViewerAsset";

/// The HTTP capability for the modern Second Life **server-side appearance bake**
/// ("Sunshine" / central baking): a POST of an LLSD `{ "cof_version": <int> }`
/// map asking the grid's bake service to composite the agent's current outfit.
/// On a baking-capable region the client no longer computes or uploads baked
/// textures itself (the legacy `AgentSetAppearance` / `UploadBakedTexture`
/// path); it manages the Current Outfit Folder in inventory and triggers this
/// capability, after which the server broadcasts the resulting baked-texture ids
/// to every viewer via the UDP `AvatarAppearance` ([`Event::AvatarAppearance`]).
/// The POST's own LLSD reply (`{ success, error?, expected? }`) is surfaced as
/// [`Event::ServerAppearanceUpdate`]. Driven by the runtimes'
/// `RequestServerAppearanceUpdate` command (an HTTP POST, like the inventory
/// and group-roster capabilities), whose LLSD reply is decoded by
/// [`Session::handle_caps_event`].
pub const CAP_UPDATE_AVATAR_APPEARANCE: &str = "UpdateAvatarAppearance";

/// The HTTP capability that bumps the agent's **Current Outfit Folder version**
/// on the grid (`IncrementCOFVersion`): a `GET` answered with the new version,
/// `{ "version": <int> }`. Second Life's recovery for an appearance the grid
/// has lost track of — Firestorm's `LLAppearanceMgr::syncCofVersionAndRefresh`
/// increments the version this way and then requests a server-side bake
/// ([`CAP_UPDATE_AVATAR_APPEARANCE`]) at it, so the grid re-bakes and
/// re-publishes the outfit. Driven by the runtimes' `IncrementCofVersion`
/// command; the reply is surfaced as [`Event::CofVersionIncremented`].
pub const CAP_INCREMENT_COF_VERSION: &str = "IncrementCOFVersion";

/// The HTTP capability for the modern asset upload: storing a new asset **and**
/// creating an inventory item for it (`NewFileAgentInventory`). A two-step
/// uploader — the driver POSTs the LLSD metadata (folder, asset/inventory type,
/// name, permissions, expected cost) and receives an `uploader` URL, then POSTs
/// the raw asset bytes there and receives `{ new_asset, new_inventory_item }`.
/// Surfaced as [`Event::AssetUploaded`] (or [`Event::AssetUploadFailed`]).
pub const CAP_NEW_FILE_AGENT_INVENTORY: &str = "NewFileAgentInventory";

/// The HTTP capability for uploading a client-computed **baked avatar texture**
/// (`UploadBakedTexture`): the legacy (pre-server-side-bake) appearance path.
/// Same two-step uploader as [`CAP_NEW_FILE_AGENT_INVENTORY`] but the metadata
/// POST is an empty map and the result is a *temporary* asset with no inventory
/// item (`new_inventory_item` is nil → `None`).
pub const CAP_UPLOAD_BAKED_TEXTURE: &str = "UploadBakedTexture";

/// The HTTP capability for replacing the asset of an existing **gesture**
/// inventory item (`UpdateGestureAgentInventory`). Two-step uploader; the
/// metadata POST carries the `item_id`. See also
/// [`AssetType::update_item_cap`](crate::AssetType::update_item_cap) for the
/// notecard / script / settings equivalents.
pub const CAP_UPDATE_GESTURE_AGENT_INVENTORY: &str = "UpdateGestureAgentInventory";

/// The HTTP capability for replacing the asset of an existing **notecard**
/// inventory item (`UpdateNotecardAgentInventory`). Two-step uploader carrying
/// the `item_id`.
pub const CAP_UPDATE_NOTECARD_AGENT_INVENTORY: &str = "UpdateNotecardAgentInventory";

/// The HTTP capability for replacing the asset of a **notecard** inside an
/// in-world object's task inventory (`UpdateNotecardTaskInventory`). Two-step
/// uploader carrying `task_id`/`item_id` (no compile target — a notecard is not
/// compiled).
pub const CAP_UPDATE_NOTECARD_TASK_INVENTORY: &str = "UpdateNotecardTaskInventory";

/// The HTTP capability for copying an inventory item **embedded in a notecard**
/// into the agent's inventory (`CopyInventoryFromNotecard`). A one-way LLSD POST
/// of `{notecard-id, object-id, item-id, folder-id, callback-id}`; the simulator
/// delivers the copied item through the normal inventory-update stream, so there
/// is no reply to parse. The reference `copy_inventory_from_notecard`
/// (`llviewerinventory.cpp`) posts under this cap.
pub const CAP_COPY_INVENTORY_FROM_NOTECARD: &str = "CopyInventoryFromNotecard";

/// The HTTP capability for replacing the source of an existing **script**
/// inventory item in the agent's own inventory (`UpdateScriptAgent`). Two-step
/// uploader carrying the `item_id` and a compile `target`; the completion reply
/// carries the simulator's compile result (`compiled` + `errors`).
pub const CAP_UPDATE_SCRIPT_AGENT: &str = "UpdateScriptAgent";

/// The HTTP capability for replacing the source of a **script** inside an
/// in-world object's task inventory (`UpdateScriptTask`). Two-step uploader
/// carrying `task_id`/`item_id`, `is_script_running`, a compile `target`, and an
/// optional `experience`; the completion reply carries the compile result.
pub const CAP_UPDATE_SCRIPT_TASK: &str = "UpdateScriptTask";

/// The HTTP capability for replacing the asset of an existing **settings**
/// inventory item (`UpdateSettingsAgentInventory`). Two-step uploader carrying
/// the `item_id`.
pub const CAP_UPDATE_SETTINGS_AGENT_INVENTORY: &str = "UpdateSettingsAgentInventory";

/// The HTTP capability for replacing the asset of a **settings** item inside an
/// in-world object's task inventory (`UpdateSettingsTaskInventory`). Two-step
/// uploader carrying `task_id`/`item_id`, the task sibling of
/// [`CAP_UPDATE_SETTINGS_AGENT_INVENTORY`].
///
/// Requested even though no surface writes a settings item into a prim yet,
/// because the pair is also what tells a viewer the **grid** does settings at
/// all: the reference's `LLEnvironment::isInventoryEnabled` is exactly "both of
/// these caps are granted", and every settings creator and save is gated on it.
/// A region that grants only one of the two is a region a settings item cannot
/// round-trip through.
pub const CAP_UPDATE_SETTINGS_TASK_INVENTORY: &str = "UpdateSettingsTaskInventory";

/// The HTTP capability for the **media-on-a-prim** read/write surface
/// (`ObjectMedia`): a POST of a `{ verb, object_id, … }` map. A `GET` verb asks
/// for an object's current per-face media (the simulator replies with an
/// `object_media_data` array decoded into [`Event::ObjectMedia`]); an `UPDATE`
/// verb sets it. Driven by the runtimes' `RequestObjectMedia` /
/// `SetObjectMedia` commands; the GET reply is decoded by
/// [`Session::handle_caps_event`].
pub const CAP_OBJECT_MEDIA: &str = "ObjectMedia";

/// The seed capability that advertises animesh support (`ObjectAnimation`).
///
/// Despite the name, this capability is **never fetched or POSTed** — an animated
/// object's animation state arrives as the UDP `ObjectAnimation` message
/// ([`Event::ObjectAnimation`](crate::Event::ObjectAnimation)), not over HTTP.
/// Listing it in the seed-capabilities request is how a viewer tells the simulator
/// it can render animesh; a simulator withholds the `ObjectAnimation` UDP stream
/// from a viewer that did not request the capability, so an animated object stays
/// frozen at its rest pose (the reference viewer lists it in
/// `LLViewerRegionImpl::buildCapabilityNames`). Kept in
/// [`REQUESTED_CAPABILITIES`] purely to opt in to that stream.
pub const CAP_OBJECT_ANIMATION: &str = "ObjectAnimation";

/// The HTTP capability for navigating the media on a single prim face to a new
/// URL (`ObjectMediaNavigate`): a POST of a `{ object_id, current_url,
/// texture_index }` map. Driven by the runtimes' `NavigateObjectMedia` command;
/// the simulator advances the object's media version (visible on a subsequent
/// [`CAP_OBJECT_MEDIA`] GET) rather than replying with media data.
pub const CAP_OBJECT_MEDIA_NAVIGATE: &str = "ObjectMediaNavigate";

/// The HTTP capability for the legacy (normal/specular) **materials** surface
/// (`RenderMaterials`): a POST of a `{ "Zipped": <binary> }` map whose binary is
/// the zlib-compressed binary-LLSD array of the material ids to fetch. The
/// simulator replies with the matching materials (decoded into
/// [`Event::RenderMaterials`]). This is the path stock OpenSim implements.
/// Driven by the runtimes' `RequestRenderMaterials` command.
pub const CAP_RENDER_MATERIALS: &str = "RenderMaterials";

/// The HTTP capability for setting **GLTF (PBR) materials** on object faces
/// (`ModifyMaterialParams`): a POST of an array of `{ object_id, side,
/// gltf_json?, asset_id? }` maps. Driven by the runtimes' `ModifyMaterialParams`
/// command; the `{ success, message }` reply is decoded by
/// [`Session::handle_caps_event`] into [`Event::MaterialParamsResult`].
pub const CAP_MODIFY_MATERIAL_PARAMS: &str = "ModifyMaterialParams";

/// The HTTP capability for replacing the asset of an existing **material**
/// inventory item (`UpdateMaterialAgentInventory`). Two-step uploader carrying
/// the `item_id` (see [`AssetType::update_item_cap`](crate::AssetType::update_item_cap)).
pub const CAP_UPDATE_MATERIAL_AGENT_INVENTORY: &str = "UpdateMaterialAgentInventory";

/// The HTTP capability for obtaining voice-chat account credentials
/// (`ProvisionVoiceAccountRequest`): a POST that returns either the legacy Vivox
/// SIP account (`{ username, password, voice_sip_uri_hostname,
/// voice_account_server_name }`) or, for the modern WebRTC path, a JSEP answer
/// SDP plus a viewer session. Driven by the runtimes' `RequestVoiceAccount`
/// command; the reply is decoded by [`Session::handle_caps_event`] into
/// [`Event::VoiceAccountProvisioned`]. Only the *signalling* is handled — the
/// audio transport (Vivox SIP/RTP or a WebRTC peer connection) is out of scope.
pub const CAP_PROVISION_VOICE_ACCOUNT: &str = "ProvisionVoiceAccountRequest";

/// The HTTP capability for a parcel's voice channel (`ParcelVoiceInfoRequest`):
/// a POST (empty body) that returns `{ parcel_local_id, region_name,
/// voice_credentials: { channel_uri } }`. Driven by the runtimes'
/// `RequestParcelVoiceInfo` command; the reply is decoded by
/// [`Session::handle_caps_event`] into [`Event::ParcelVoiceInfo`].
pub const CAP_PARCEL_VOICE_INFO: &str = "ParcelVoiceInfoRequest";

/// The HTTP capability for WebRTC ICE-candidate trickling
/// (`VoiceSignalingRequest`): a fire-and-forget POST of the gathered candidates
/// (or an end-of-gathering marker) keyed by the viewer session from the
/// provision reply. Driven by the runtimes' `SendVoiceSignaling` command; the
/// simulator returns only an HTTP status, so there is no surfaced event. WebRTC
/// only (Vivox does not use it).
pub const CAP_VOICE_SIGNALING: &str = "VoiceSignalingRequest";

/// The HTTP capability for batch experience-metadata lookup (`GetExperienceInfo`):
/// a GET of `…/id/?page_size=N&public_id=<id>&…` returning `{ experience_keys,
/// error_ids }`. Driven by the runtimes' `RequestExperienceInfo` command; the
/// reply is decoded by [`Session::handle_caps_event`] into [`Event::ExperienceInfo`].
/// Experiences are a Second Life feature (stock OpenSim ships no module).
pub const CAP_GET_EXPERIENCE_INFO: &str = "GetExperienceInfo";

/// The HTTP capability for searching experiences by name (`FindExperienceByName`):
/// a GET of `…?page=N&page_size=M&query=<text>` returning `{ experience_keys }`
/// plus a `next_page_url` / `previous_page_url` for each neighbouring page that
/// exists. Driven by `FindExperiences`; decoded into
/// [`Event::ExperienceSearchResults`].
pub const CAP_FIND_EXPERIENCE_BY_NAME: &str = "FindExperienceByName";

/// The HTTP capability for the agent's admitted/blocked experiences
/// (`GetExperiences`): a GET returning `{ experiences, blocked }`. Driven by
/// `RequestExperiencePermissions`; decoded into [`Event::ExperiencePermissions`].
pub const CAP_GET_EXPERIENCES: &str = "GetExperiences";

/// The HTTP capability for the experiences the agent owns (`AgentExperiences`): a
/// GET returning `{ experience_ids }`. Driven by `RequestOwnedExperiences`;
/// decoded into [`Event::OwnedExperiences`].
pub const CAP_AGENT_EXPERIENCES: &str = "AgentExperiences";

/// The HTTP capability for the experiences the agent administers
/// (`GetAdminExperiences`): a GET returning `{ experience_ids }`. Driven by
/// `RequestAdminExperiences`; decoded into [`Event::AdminExperiences`].
pub const CAP_GET_ADMIN_EXPERIENCES: &str = "GetAdminExperiences";

/// The HTTP capability for the experiences the agent created
/// (`GetCreatorExperiences`): a GET returning `{ experience_ids }`. Driven by
/// `RequestCreatorExperiences`; decoded into [`Event::CreatorExperiences`].
pub const CAP_GET_CREATOR_EXPERIENCES: &str = "GetCreatorExperiences";

/// The HTTP capability for the experiences a group owns (`GroupExperiences`): a
/// GET of `…?<group_id>` returning `{ experience_ids }`. Driven by
/// `RequestGroupExperiences`; the runtime tags the reply with the queried group
/// to build [`Event::GroupExperiences`].
pub const CAP_GROUP_EXPERIENCES: &str = "GroupExperiences";

/// The HTTP capability for the agent's per-experience preferences
/// (`ExperiencePreferences`): an `Allow`/`Block` PUT of `{ "<id>": { permission }
/// }`, or a `Forget` DELETE of `…?<id>`; both reply `{ experiences, blocked }`.
/// Driven by `SetExperiencePermission`; decoded into [`Event::ExperiencePermissions`].
pub const CAP_EXPERIENCE_PREFERENCES: &str = "ExperiencePreferences";

/// The HTTP capability testing whether the agent is an admin of an experience
/// (`IsExperienceAdmin`): a GET of `…?experience_id=<id>` returning `{ status }`.
/// Driven by `RequestExperienceAdmin`; the runtime tags the reply with the queried
/// experience to build [`Event::ExperienceAdminStatus`].
pub const CAP_IS_EXPERIENCE_ADMIN: &str = "IsExperienceAdmin";

/// The HTTP capability testing whether the agent contributes to an experience
/// (`IsExperienceContributor`): a GET of `…?experience_id=<id>` returning `{
/// status }`. Driven by `RequestExperienceContributor`; the runtime tags the
/// reply with the queried experience to build [`Event::ExperienceContributorStatus`].
pub const CAP_IS_EXPERIENCE_CONTRIBUTOR: &str = "IsExperienceContributor";

/// The HTTP capability for editing an experience's metadata (`UpdateExperience`):
/// a POST of the editable fields returning the updated experience. Driven by
/// `UpdateExperience`; decoded into [`Event::ExperienceUpdated`].
pub const CAP_UPDATE_EXPERIENCE: &str = "UpdateExperience";

/// The HTTP capability for the region's experience allow/block/trust lists
/// (`RegionExperiences`): a GET to read, or a POST of `{ allowed, blocked,
/// trusted }` to update (estate-gated); both reply with the three lists. Driven by
/// `RequestRegionExperiences` / `SetRegionExperiences`; decoded into
/// [`Event::RegionExperiences`].
pub const CAP_REGION_EXPERIENCES: &str = "RegionExperiences";

/// The HTTP capability asking which of a set of experiences a **parcel** admits
/// (`ExperienceQuery`): a GET of `…?parcelid=<id>&experiences=<id>,<id>`
/// returning `{ experiences: { "<id>": bool } }`. Unlike the rest of the
/// experience family this is a region capability, and the reference asks it from
/// inside an injected environment whenever the agent steps over a parcel line —
/// an experience is admitted per land, so its sky must not follow the agent off
/// the land that admitted it. Driven by `QueryParcelExperiences`; the runtime
/// tags the reply [`EXPERIENCE_QUERY_TAG`] with the queried parcel to build
/// [`Event::ParcelExperiences`].
pub const CAP_EXPERIENCE_QUERY: &str = "ExperienceQuery";

/// Completing the IM surface (#28): the modern Second Life capability that
/// returns the agent's stored offline instant messages as an LLSD array (the
/// legacy path is the UDP `RetrieveInstantMessages` trigger). GET; decoded into
/// one [`Event::InstantMessageReceived`] per stored message.
pub const CAP_READ_OFFLINE_MSGS: &str = "ReadOfflineMsgs";

/// Completing the IM surface (#28): the modern Second Life capability for
/// accepting or declining a chat-session invitation. A POST of `{ "method":
/// "accept invitation" | "decline invitation", "session-id": <uuid> }`; the
/// `"accept invitation"` reply body is the session's current agent roster (the
/// modern equivalent of replaying the UDP `SessionAdd` stream). OpenSim stubs this
/// cap (returns `<llsd>true</llsd>`), so the UDP `SessionLeave` fallback is what
/// the local grid exercises for a decline. The reply names no session, so the
/// runtimes hand it back as a [`ChatSessionReply`] carrying the session they
/// posted for, to [`Session::handle_chat_session_reply`]; the roster seeds the
/// session participants.
pub const CAP_CHAT_SESSION_REQUEST: &str = "ChatSessionRequest";

/// The modern capability for **accepting** a group-membership invitation that
/// arrived while the agent was **offline** (a null IM session id). A POST of
/// `{ "group": <group-uuid> }` ([`group_invite_response_body`]); the simulator
/// enrolls the agent and replies with a `{ "success": bool }` map. An *online*
/// invitation is answered over UDP instead (see
/// [`Session::accept_group_invitation`]). Second Life exposes this cap; OpenSim
/// does not (its invitations use the UDP reply path), so the local grid never
/// exercises it.
pub const CAP_ACCEPT_GROUP_INVITE: &str = "AcceptGroupInvite";

/// The modern capability for **declining** an offline group-membership
/// invitation — the decline counterpart of [`CAP_ACCEPT_GROUP_INVITE`], same
/// `{ "group": <group-uuid> }` body.
pub const CAP_DECLINE_GROUP_INVITE: &str = "DeclineGroupInvite";

/// The modern capability for **accepting** a friendship offer that was kept
/// while the agent was **offline**. A POST of an empty body to
/// `{cap}?from=<offerer>&agent_name="<own name>"` ([`friendship_answer_url`]);
/// the grid forms the friendship and replies `{ "success": bool }`. A kept offer
/// read over `ReadOfflineMsgs` carries no transaction id, so the UDP
/// `AcceptFriendship` cannot answer it. Second Life grants it; OpenSim does not.
pub const CAP_ACCEPT_FRIENDSHIP: &str = "AcceptFriendship";

/// The modern capability for **declining** a friendship offer that was kept
/// while the agent was offline — the decline counterpart of
/// [`CAP_ACCEPT_FRIENDSHIP`]: a DELETE of `{cap}?from=<offerer>`.
pub const CAP_DECLINE_FRIENDSHIP: &str = "DeclineFriendship";

/// The capability that reads and writes **profiles**: a GET of
/// `{cap}/{avatar}` answers the whole profile — properties, the groups and
/// picks it lists, and the agent's notes about that avatar — and a PUT of a
/// partial map to `{cap}/{avatar}` writes the agent's own profile (or, for
/// `notes`, its notes about another avatar). With it the reference sends no
/// UDP profile request at all. Second Life grants it; OpenSim does not.
pub const CAP_AGENT_PROFILE: &str = "AgentProfile";

/// The capability that uploads a **profile image**: a two-step upload whose
/// first POST names the field (`{ profile-image-asset: "sl_image_id" |
/// "fl_image_id" }`) and whose second POSTs the JPEG-2000 bytes; the grid sets
/// the field to the new asset itself. Second Life grants it; OpenSim does not.
pub const CAP_UPLOAD_AGENT_PROFILE_IMAGE: &str = "UploadAgentProfileImage";

/// The capability that **sets the agent's display name**: a POST of `{
/// display_name: [<old>, <new>] }`, answered over the event queue as a
/// `SetDisplayNameReply`. Second Life grants it; OpenSim has no display names
/// to set.
pub const CAP_SET_DISPLAY_NAME: &str = "SetDisplayName";

/// The capability that reads a classified's **click counts**: a POST of `{
/// classified_id }` answers the six counters the owner's classified panel
/// shows. Second Life grants it; OpenSim does not.
pub const CAP_SEARCH_STAT_REQUEST: &str = "SearchStatRequest";

/// The capability that names the **land types**: a GET answers
/// `[ { sku, name, description } ]`, one entry per land product, and the
/// `ProductSKU` the event-queue forms of a land search's and a land holdings
/// lookup's rows carry is looked up in it. The reference fetches it once.
/// Second Life grants it; OpenSim does not.
pub const CAP_PRODUCT_INFO_REQUEST: &str = "ProductInfoRequest";

/// The capabilities a region must grant for the kept messages to be read over
/// [`CAP_READ_OFFLINE_MSGS`]: the capability itself and the two that answer
/// what it hands over without a transaction id — a friendship offer and a
/// group invitation. Without any of them the reference reads over the UDP
/// `RetrieveInstantMessages` instead (`LLIMProcessing::requestOfflineMessages`),
/// as [`Command::RequestOfflineMessages`](crate::Command::RequestOfflineMessages) does.
pub const OFFLINE_DRAIN_CAPABILITIES: [&str; 3] = [
    CAP_READ_OFFLINE_MSGS,
    CAP_ACCEPT_FRIENDSHIP,
    CAP_ACCEPT_GROUP_INVITE,
];

/// The capability that reads and writes a group's **ban list**: a GET of
/// `{cap}?group_id=<group>` answers `{ group_id, ban_list: { <agent>: {
/// ban_date } } }`, and a POST of `{ ban_action: 1 (ban) | 2 (unban), ban_ids:
/// [<agent>…] }` to the same URL changes it. There is no UDP equivalent.
/// Second Life grants it; OpenSim does not.
pub const CAP_GROUP_API_V1: &str = "GroupAPIv1";

/// The `ChatSessionRequest` method that accepts (joins) a chat-session invitation,
/// for both text and voice channels (the voice-join signalling is layered on top
/// — see chat task B8). The reply carries the session's current agent roster.
pub const CHAT_SESSION_ACCEPT: &str = "accept invitation";

/// The `ChatSessionRequest` method that declines (refuses) a multi-agent
/// chat-session invitation, text or voice.
pub const CHAT_SESSION_DECLINE: &str = "decline invitation";

/// The `ChatSessionRequest` method that **starts an ad-hoc conference** with a
/// list of invitees — the modern replacement for the deprecated
/// `IM_SESSION_CONFERENCE_START` instant message
/// ([`Session::start_conference`](crate::Session::start_conference)), which
/// Firestorm's `startConferenceCoro` (`llimview.cpp:576`) POSTs whenever the
/// region publishes the capability. The body carries the invitee ids in
/// `params` and a **temporary** session id in `session-id`; the session's real
/// id arrives afterwards over the event queue as a
/// `ChatterBoxSessionStartReply` ([`Event::ChatSessionStarted`]).
pub const CHAT_SESSION_START_CONFERENCE: &str = "start conference";

/// The `ChatSessionRequest` method that **invites more agents into an already-
/// open** multi-agent session — the ad-hoc conference's "add participants"
/// (Firestorm `LLFloaterIMSession::inviteToSession`,
/// `llfloaterimsession.cpp:1242`). Same body shape as
/// [`CHAT_SESSION_START_CONFERENCE`], but the `session-id` is a real session
/// rather than a minted one, so no `ChatterBoxSessionStartReply` follows.
pub const CHAT_SESSION_INVITE: &str = "invite";

/// The `ChatSessionRequest` method that declines / leaves a **1:1 P2P** voice
/// call (a `Direct` session's voice channel), as distinct from the multi-agent
/// [`CHAT_SESSION_DECLINE`] (Firestorm `llimview.cpp` voice-call teardown).
pub const CHAT_SESSION_DECLINE_P2P_VOICE: &str = "decline p2p voice";

/// The `ChatSessionRequest` method that asks for a session's **voice
/// channel**: the reply's `voice_credentials` map is the channel to connect to
/// (`channel_uri`, `channel_credentials`, `voice_server_type`). The reference
/// posts it when it joins the voice of a session whose channel it does not
/// have yet (`LLVoiceChannelGroup::voiceCallCapCoro`, `llvoicechannel.cpp`) —
/// a group's, a conference's, and under WebRTC a 1:1 call's too, once
/// [`CHAT_SESSION_START_P2P_VOICE`] has set that up. The body names the
/// backend the client speaks in `alt_params.preferred_voice_server_type`
/// ([`chat_session_call_body`](crate::chat_session_call_body)). A `403` means
/// the agent may not use voice there.
pub const CHAT_SESSION_CALL: &str = "call";

/// The `ChatSessionRequest` method that **starts a 1:1 voice call** on a
/// backend without the Vivox peer-to-peer relay — under WebRTC every 1:1 call
/// is a two-person ad-hoc channel (`startP2PVoiceCoro`, `llimview.cpp`). The
/// body names the other agent as a single uuid in `params` and the backend in
/// `alt_params.voice_server_type`
/// ([`chat_session_start_p2p_voice_body`](crate::chat_session_start_p2p_voice_body));
/// the grid answers with a `ChatterBoxSessionStartReply` for the 1:1 session,
/// after which the channel is asked for with [`CHAT_SESSION_CALL`]. A `400`
/// means the session does not exist.
pub const CHAT_SESSION_START_P2P_VOICE: &str = "start p2p voice";

/// The `ChatSessionRequest` method that fetches the **server-side recent-message
/// backlog** of a group / conference session (Firestorm `chatterBoxHistoryCoro`,
/// `llimview.cpp:784`). The reply body is a bare LLSD *array* (oldest→newest,
/// bounded by the server) of `{ from, from_id, message, num, time }` maps.
/// Second Life serves it; OpenSim has no `ChatSessionRequest` handler at all, so
/// on the local grid the fetch is simply never issued (the cap is absent).
pub const CHAT_SESSION_FETCH_HISTORY: &str = "fetch history";

/// The `ChatSessionRequest` method by which a session's moderator takes an
/// agent's text or voice away, or gives it back (`LLIMSpeakerMgr::moderateVoice`
/// and `toggleAllowTextChat`, `llspeakers.cpp`): `params` names the agent in
/// `agent_id` and what changes in `mute_info` (`text`, `voice`). Second Life
/// answers `200` and an empty map; OpenSim has no capability.
pub const CHAT_SESSION_MUTE_UPDATE: &str = "mute update";

/// Inventory mutation (#30): the modern Second Life **AIS3** REST inventory
/// capability (`InventoryAPIv3`). Folder/item create/update/move/remove are HTTP
/// verbs against path suffixes under this base URL (see `sl_wire::inventory`).
/// Served only by Second Life; stock OpenSim ships no AIS3 cap. Replies are
/// decoded by [`Session::handle_caps_event`] into [`Event::InventoryBulkUpdate`].
pub const CAP_INVENTORY_API_V3: &str = "InventoryAPIv3";

/// Inventory mutation (#30): the AIS3 capability for the *library* inventory
/// (read-only, same REST shape as [`CAP_INVENTORY_API_V3`]). Second-Life only.
pub const CAP_LIBRARY_API_V3: &str = "LibraryAPIv3";

/// The tag the runtimes attach when forwarding the reply to an AIS3 *fetch* of
/// a folder of the agent's own inventory (`GET <InventoryAPIv3>/category/<id>/children`)
/// to [`Session::handle_caps_event`]. A synthetic routing key (never a real
/// capability name): the same capability answers a mutation and a fetch with
/// the same shape, but only a fetch lists a folder completely, so only a fetch
/// may mark it loaded at its version — the reply is decoded into
/// [`Event::InventoryDescendents`], exactly as a `FetchInventoryDescendents2`
/// reply is.
pub const AIS3_FETCH_INVENTORY_TAG: &str = "InventoryAPIv3/fetch";

/// [`AIS3_FETCH_INVENTORY_TAG`] for a folder of the shared library, fetched over
/// [`CAP_LIBRARY_API_V3`].
pub const AIS3_FETCH_LIBRARY_TAG: &str = "LibraryAPIv3/fetch";

/// Inventory mutation (#30): the `CreateInventoryCategory` capability — a folder
/// create that returns a synchronous `{ folder_id, name, parent_id, type }`
/// reply (unlike the no-reply UDP `CreateInventoryFolder`). Served by **both**
/// OpenSim and Second Life. Decoded into [`Event::InventoryBulkUpdate`].
pub const CAP_CREATE_INVENTORY_CATEGORY: &str = "CreateInventoryCategory";

/// The HTTP capability for the Extended Environment (EEP): an HTTP `GET` of
/// `?parcelid=<id>` (or `-1` for the region) returns the region/parcel sky,
/// water, and day-cycle settings as LLSD. Decoded into [`Event::Environment`].
pub const CAP_EXT_ENVIRONMENT: &str = "ExtEnvironment";

/// The HTTP capability for batch **display-name** resolution (`GetDisplayNames`):
/// a GET of `…?ids=<id>&ids=<id>&…` returning `{ agents, bad_ids }`. Driven by the
/// runtimes' `RequestDisplayNames` command; the reply is decoded by
/// [`Session::handle_caps_event`] into [`Event::DisplayNames`]. Complements the
/// always-present UDP legacy-name lookup ([`Session::request_avatar_names`]);
/// stock OpenSim serves it only when its user-management component is present.
pub const CAP_GET_DISPLAY_NAMES: &str = "GetDisplayNames";

/// The HTTP capability behind the **"Choose Resident" name search**
/// (`AvatarPickerSearch`): a GET of `…?page_size=N&names=<escaped>` returning
/// `{ agents: [ … ] }` — the same per-avatar records
/// [`CAP_GET_DISPLAY_NAMES`] answers with, so a match carries the username, the
/// display name *and* the legacy pair.
///
/// This is the modern replacement for the UDP `AvatarPickerRequest`
/// ([`Session::avatar_picker_request`]), and on Second Life the *only* one that
/// works: the legacy message answers a single nil-uuid "no matches" block for
/// every query there, however common the name. The runtimes prefer this
/// capability where the region publishes it and fall back to the message
/// otherwise (OpenSim), exactly as Firestorm does
/// (`llfloateravatarpicker.cpp`). The reply is decoded by
/// [`Session::handle_caps_event`] into [`Event::AvatarPickerReply`], tagged
/// [`AVATAR_PICKER_SEARCH_TAG`] so the query id rides along.
pub const CAP_AVATAR_PICKER_SEARCH: &str = "AvatarPickerSearch";

/// The tag the runtimes attach when forwarding a [`CAP_AVATAR_PICKER_SEARCH`]
/// reply to [`Session::handle_caps_event`]. A synthetic routing key (never a
/// real capability name): the reply carries no query id of its own — the
/// legacy message's `QueryID` has no HTTP counterpart — so the runtime wraps it
/// as `{ "agents": <array>, "query-id": <uuid> }` under this tag.
pub const AVATAR_PICKER_SEARCH_TAG: &str = "AvatarPickerSearch/reply";

/// The tag the runtimes attach when forwarding a [`CAP_EXPERIENCE_QUERY`] reply
/// to [`Session::handle_caps_event`], stamping the queried parcel into the reply
/// map as `parcelid`. The same synthetic-routing-key convention
/// [`AVATAR_PICKER_SEARCH_TAG`] uses, and for the same reason: the reply names
/// only the experiences, so without the stamp an answer could not be told from
/// one for the parcel the agent has already left — which is exactly the race the
/// reference guards against by re-reading the agent's parcel when the coroutine
/// resumes.
pub const EXPERIENCE_QUERY_TAG: &str = "ExperienceQuery/reply";

/// The HTTP capability that resolves a region location to a grid-wide **parcel
/// id** (`RemoteParcelRequest`): a POST of `{ location, region_id | region_handle
/// }` returning `{ parcel_id }`. Driven by the runtimes' `RequestRemoteParcelId`
/// command; the reply is decoded by [`Session::handle_caps_event`] into
/// [`Event::RemoteParcelId`]. The resolved id then feeds a UDP `ParcelInfoRequest`
/// ([`Session::request_parcel_info`]) for the parcel's listing.
pub const CAP_REMOTE_PARCEL_REQUEST: &str = "RemoteParcelRequest";

/// The HTTP capability that **edits a parcel** (`ParcelPropertiesUpdate`): a
/// POST of the whole parcel record as LLSD
/// ([`build_parcel_properties_update_request`](crate::build_parcel_properties_update_request)),
/// the reply ignored. Both grids grant it; the runtimes send
/// [`Command::UpdateParcel`](crate::Command::UpdateParcel) over it where the
/// region does and over the UDP `ParcelPropertiesUpdate` where it does not.
/// The capability carries what the UDP block cannot — the media type and size,
/// who sees and hears avatars — and on OpenSim the UDP form leaves the
/// parcel's media type null, which breaks every later save of the region.
pub const CAP_PARCEL_PROPERTIES_UPDATE: &str = "ParcelPropertiesUpdate";

/// The HTTP capability for the region's **feature flags** (`SimulatorFeatures`):
/// a GET returning the simulator's mesh/physics/attachment/GLTF switches and
/// limits (plus, on OpenSim, a nested `OpenSimExtras` map). The runtimes GET it
/// automatically once the capability map is known (at login and on each region
/// change) and also on demand via the `RequestSimulatorFeatures` command; the
/// reply is decoded by [`Session::handle_caps_event`] into
/// [`Event::SimulatorFeatures`].
pub const CAP_SIMULATOR_FEATURES: &str = "SimulatorFeatures";

/// The HTTP capability for the grid's **LSL language definition** (`LSLSyntax`):
/// a plain GET returning the `llsd-lsl-syntax-version: 2` document identified by
/// the `LSLSyntaxId` a [`SimulatorFeatures`](sl_wire::SimulatorFeatures) reply
/// advertises — the library functions, constants, events and keywords the grid
/// actually speaks (on OpenSim this includes the `os*` OSSL calls). The runtimes
/// GET it when a region advertises a syntax id that changed, cache the decoded
/// table by that id, and surface it as [`Event::LslSyntax`]. Absent (an older
/// OpenSim, or the feature disabled) the client falls back to no
/// identifier-level highlighting. Cross-checked against Firestorm's
/// `llsyntaxid.cpp` and OpenSim's `SimulatorFeaturesModule` (which registers the
/// cap and serves `bin/ScriptSyntax.xml`).
pub const CAP_LSL_SYNTAX: &str = "LSLSyntax";

/// The HTTP capability for the agent's **server-stored preferences**
/// (`AgentPreferences`): a POST of the fields to change (hover height, default
/// object permission masks, maturity-access ceiling, UI language) returning the
/// full stored set. Driven by the runtimes' `SetAgentPreferences` /
/// `RequestAgentPreferences` commands; the reply is decoded by
/// [`Session::handle_caps_event`] into [`Event::AgentPreferences`].
pub const CAP_AGENT_PREFERENCES: &str = "AgentPreferences";

/// The HTTP capability the reference viewer sets the agent's **maturity
/// preference** through (`UpdateAgentInformation`, `LLAgent::
/// sendMaturityPreferenceToServer`): a POST of `{ access_prefs: { max } }`,
/// answered with the stored preference in the same shape. Driven by the
/// runtimes' `SetMaturityPreference` command, which falls back to
/// [`CAP_AGENT_PREFERENCES`] where a region withholds it; the reply is decoded
/// by [`Session::handle_caps_event`] into [`Event::AgentPreferences`].
pub const CAP_UPDATE_AGENT_INFORMATION: &str = "UpdateAgentInformation";

/// The HTTP capability for the agent's **account contact / directory
/// preferences** (`UserInfo`): a GET returning the stored settings (directory
/// visibility, IM-to-email forwarding, the account e-mail) and a POST of
/// `{ dir_visibility, im_via_email }` updating them. The modern equivalent of
/// the legacy `UserInfoRequest` / `UpdateUserInfo` UDP messages; the reply is
/// decoded by [`Session::handle_caps_event`] into [`Event::UserInfo`]. Second
/// Life serves it (Firestorm's `llagent.cpp` `updateAgentUserInfoCoro`);
/// OpenSim implements only the UDP path.
pub const CAP_USER_INFO: &str = "UserInfo";

/// The HTTP capability for an object's **land-impact / physics costs**
/// (`GetObjectCost`): a POST of `{ object_ids }` returning the per-object resource
/// and physics costs. Driven by the runtimes' `RequestObjectCost` command; the
/// reply is decoded by [`Session::handle_caps_event`] into [`Event::ObjectCosts`].
pub const CAP_GET_OBJECT_COST: &str = "GetObjectCost";

/// The HTTP capability for the **current selection's summed costs**
/// (`ResourceCostSelected`): a POST of `{ selected_roots | selected_prims }`
/// returning `{ selected: { physics, streaming, simulation } }`. Driven by the
/// runtimes' `RequestSelectedCost` command; the reply is decoded by
/// [`Session::handle_caps_event`] into [`Event::SelectedResourceCost`].
pub const CAP_RESOURCE_COST_SELECTED: &str = "ResourceCostSelected";

/// The HTTP capability for an object's **physics-material parameters**
/// (`GetObjectPhysicsData`): a POST of `{ object_ids }` returning each object's
/// physics shape type, density, friction, restitution, and gravity multiplier.
/// Driven by the runtimes' `RequestObjectPhysicsData` command; the reply is
/// decoded by [`Session::handle_caps_event`] into [`Event::ObjectPhysicsData`].
/// The simulator also pushes the same data unsolicited via the `ObjectPhysicsProperties`
/// event-queue event ([`Event::ObjectPhysicsProperties`]).
pub const CAP_GET_OBJECT_PHYSICS_DATA: &str = "GetObjectPhysicsData";

/// The HTTP capability for the agent's **attachment resource report**
/// (`AttachmentResources`): a GET returning the agent's scripted attachments
/// grouped by attachment point, with a resource summary. Driven by the runtimes'
/// `RequestAttachmentResources` command; the reply is decoded by
/// [`Session::handle_caps_event`] into [`Event::AttachmentResources`].
pub const CAP_ATTACHMENT_RESOURCES: &str = "AttachmentResources";

/// The HTTP capability viewers report each other's **avatar complexity** to
/// and read it back from (`AvatarRenderInfo`): a GET of
/// `{agents:{<id>:{weight}}, reportinglimit, overlimit}`, a POST of
/// `{agents:{<id>:{weight, tooComplex}}}`. Second Life only, and only granted
/// to a seed request that names it. The session keeps the reference cadence
/// ([`Session::next_avatar_render_info`]); a statement surfaces as
/// [`Event::AvatarRenderInfo`].
pub const CAP_AVATAR_RENDER_INFO: &str = "AvatarRenderInfo";

/// The HTTP capability for a parcel's **script resource report** (`LandResources`):
/// a POST of `{ parcel_id }` returning follow-up `ScriptResourceSummary` /
/// `ScriptResourceDetails` capability URLs. Driven by the runtimes'
/// `RequestLandResources` command; the URL hand-off is decoded by
/// [`Session::handle_caps_event`] into [`Event::LandResourcesUrls`], and the
/// runtimes then GET the follow-up URLs, surfacing
/// [`Event::LandResourceSummary`] / [`Event::LandResourceDetail`].
pub const CAP_LAND_RESOURCES: &str = "LandResources";

/// The tag the runtimes attach to a `LandResources` *summary* follow-up GET when
/// forwarding its body to [`Session::handle_caps_event`]. It is the LLSD key the
/// `LandResources` POST returns the follow-up URL under (`ScriptResourceSummary`),
/// not a seed capability — the URL is transient, minted per request.
pub const LAND_RESOURCE_SUMMARY_TAG: &str = "ScriptResourceSummary";

/// The tag the runtimes attach to a `LandResources` *detail* follow-up GET when
/// forwarding its body to [`Session::handle_caps_event`] (`ScriptResourceDetails`).
/// Like [`LAND_RESOURCE_SUMMARY_TAG`], this is a transient per-request URL key,
/// not a seed capability.
pub const LAND_RESOURCE_DETAIL_TAG: &str = "ScriptResourceDetails";

/// The HTTP capability for filing an **abuse / bug report** (`SendUserReport`):
/// a fire-and-forget POST of the report's LLSD body (built by
/// [`build_send_user_report`](sl_wire::build_send_user_report)), the modern
/// equivalent of the legacy `UserReport` UDP message. Driven by the runtimes'
/// `SendAbuseReportViaCaps` command; the simulator returns only an HTTP status,
/// so there is no reply event. Second Life serves it (the
/// `SendUserReportWithScreenshot` variant adds a snapshot —
/// [`CAP_SEND_USER_REPORT_WITH_SCREENSHOT`]); OpenSim implements only the UDP
/// path.
pub const CAP_SEND_USER_REPORT: &str = "SendUserReport";

/// The HTTP capability for filing an **abuse / bug report with a snapshot**
/// (`SendUserReportWithScreenshot`): the screenshot-bearing sibling of
/// [`CAP_SEND_USER_REPORT`]. It is the modern two-step asset uploader (the same
/// `{ state, uploader, … }` flow as [`CAP_NEW_FILE_AGENT_INVENTORY`]) — the
/// runtimes POST the report's LLSD body (with
/// [`screenshot_id`](sl_wire::AbuseReport::screenshot_id) set to a fresh texture
/// asset id) to obtain an `uploader` URL, then PUT the snapshot's JPEG-2000
/// bytes there. Driven by the runtimes' `SendAbuseReportViaCaps` command when a
/// screenshot is supplied; like the no-screenshot path the simulator returns
/// only an HTTP status, so there is no reply event. Second Life only; OpenSim
/// has no abuse-report cap at all. Cross-checked against the Firestorm viewer's
/// `llfloaterreporter.cpp` `sendReportViaCaps` / `LLARScreenShotUploader`.
pub const CAP_SEND_USER_REPORT_WITH_SCREENSHOT: &str = "SendUserReportWithScreenshot";

/// The HTTP capability that says whether the agent may upload mesh
/// (`MeshUploadFlag`): a GET answered with `{ mesh_upload_status, … }`. Driven
/// by the runtimes' `RequestMeshUploadFlag` command and surfaced as
/// [`Event::MeshUploadFlag`](crate::Event::MeshUploadFlag). Both grids grant
/// it. The reference viewer (`llfloatermodeluploadbase.cpp`) asks before it
/// offers an upload and takes a missing capability for "allowed".
pub const CAP_MESH_UPLOAD_FLAG: &str = "MeshUploadFlag";

/// The HTTP capability that names the simulator's **release notes**
/// (`ServerReleaseNotes`): a GET the region answers with a redirect whose
/// `Location:` header is the release-notes page. The reference viewer
/// (`LLFloaterAbout::fetchServerReleaseNotesCoro`) asks with redirects off and
/// shows that header, since the capability URL itself is not one an outside
/// browser can open. Driven by the runtimes' `RequestServerReleaseNotes`
/// command and surfaced as
/// [`Event::ServerReleaseNotes`](crate::Event::ServerReleaseNotes). Both grids
/// grant it.
pub const CAP_SERVER_RELEASE_NOTES: &str = "ServerReleaseNotes";

/// The HTTP capability that uploads an **inventory thumbnail**
/// (`InventoryThumbnailUpload`): the two-step uploader, the first request
/// naming the item or folder (`{ item_id }`, `{ category_id }` or
/// `{ item_id, task_id }`), the second carrying the image as JPEG-2000.
/// Driven by the runtimes' `UploadInventoryThumbnail` command. Second Life
/// only. Cross-checked against `llfloatersimplesnapshot.cpp`.
pub const CAP_INVENTORY_THUMBNAIL_UPLOAD: &str = "InventoryThumbnailUpload";

/// The HTTP capability that e-mails a **snapshot postcard** (`SendPostcard`):
/// the two-step uploader, the first request carrying the card
/// (`{ pos-global, to, name, subject, msg }`), the second the snapshot as
/// JPEG. Driven by the runtimes' `SendPostcard` command where the region
/// grants it. Second Life only; the reference viewer sends postcards no other
/// way (`llpanelsnapshotpostcard.cpp`).
pub const CAP_SEND_POSTCARD: &str = "SendPostcard";

/// The HTTP capability for the estate's four access lists (`EstateAccess`): a
/// GET answering `{ AllowedAgents: [{ id }], AllowedGroups: [{ id }],
/// BannedAgents: [{ id, banning_id, ban_date, last_login_date }], Managers:
/// [{ agent_id }] }` — the lists a `getinfo` trails as `setaccess` replies,
/// plus who banned whom and when, which only this read carries. Both grids
/// grant it; edits stay on the UDP `estateaccessdelta`. Driven by
/// `RequestEstateAccessLists`; decoded into [`Event::EstateAccessLists`].
pub const CAP_ESTATE_ACCESS: &str = "EstateAccess";

/// The HTTP capability for writing the region's settings
/// (`DispatchRegionInfo`): a POST of the Region/Estate floater's General tab,
/// every field of the UDP `setregioninfo` plus `block_fly_over` and
/// `block_parcel_search`, which that message cannot carry. Second Life grants
/// it, OpenSim does not; driven by `SetRegionInfo` where granted.
pub const CAP_DISPATCH_REGION_INFO: &str = "DispatchRegionInfo";

/// The HTTP capability for the region's restart schedule (`RegionSchedule`):
/// a GET answering `{ restart: { type, days, time } }` (no `restart` for
/// none) and a POST of the same shape. Second Life grants it, OpenSim does
/// not; driven by `RequestRegionSchedule` / `SetRegionSchedule` and decoded
/// into [`Event::RegionSchedule`].
pub const CAP_REGION_SCHEDULE: &str = "RegionSchedule";

/// The HTTP capability for the region's PBR terrain overrides
/// (`ModifyRegion`): a GET answering `{ success, message?, overrides: [×4] }`
/// — one GLTF material override per terrain material slot — and a POST of
/// `{ overrides: [×4] }`. Second Life grants it, OpenSim does not; driven by
/// `RequestTerrainMaterialOverrides` / `SetTerrainMaterialOverrides` and
/// decoded into [`Event::TerrainMaterialOverrides`] /
/// [`Event::TerrainMaterialOverridesWritten`].
pub const CAP_MODIFY_REGION: &str = "ModifyRegion";

/// The tag the runtimes attach to the answer to a `ModifyRegion` **POST** when
/// forwarding it to [`Session::handle_caps_event`]: it carries no overrides,
/// so it is not read as a GET's answer.
pub const MODIFY_REGION_WRITE_TAG: &str = "ModifyRegion#write";

/// The HTTP capability "Set Home to Here" goes over (`HomeLocation`): a POST
/// of `{ HomeLocation: { LocationId, LocationPos, LocationLookAt } }`
/// answered `{ success, HomeLocation?: { LocationPos } }`
/// (`LLAgent::setStartPosition`). Where a region grants it,
/// [`Command::SetStartLocation`](crate::Command::SetStartLocation) takes it,
/// as the reference does, and the answer is
/// [`Event::HomeLocationAnswered`]; elsewhere the command is the UDP
/// `SetStartLocationRequest`.
pub const CAP_HOME_LOCATION: &str = "HomeLocation";

/// The HTTP capability that carries a template message as LLSD
/// (`UntrustedSimulatorMessage`): a POST of `{ message, body }` for the
/// messages the reference's `message.xml` flavours `llsd` — in practice the god
/// kick, freeze and unfreeze (`GodKickUser`, `Command::GodKickUser`). Both
/// grids grant it; the body is [`sl_wire::build_god_kick_user_untrusted`].
pub const CAP_UNTRUSTED_SIMULATOR_MESSAGE: &str = "UntrustedSimulatorMessage";

/// The HTTP capability for the **Second Life Marketplace (SLM)
/// DirectDelivery API** (`DirectDelivery`): the base URL of the
/// marketplace listing-management REST service. Unlike every other
/// capability this one speaks **plain JSON**, not LLSD — routes
/// (`/merchant`, `/listings`, `/listing/<id>`,
/// `/associate_inventory/<id>`) are appended verbatim to the cap URL
/// (the reference viewer's `getSLMConnectURL` in
/// `llmarketplacefunctions.cpp`). Request builders and response
/// parsers live in the `sl-marketplace` crate; the runtimes drive it
/// via the `Marketplace*` commands. Second Life only; OpenSim grids do
/// not serve this capability at all.
pub const CAP_DIRECT_DELIVERY: &str = "DirectDelivery";

/// The `InterestList` capability: which objects the simulator sends. A POST
/// of `{mode}` — `default` or `360` — switches between the objects the
/// camera's view takes in and every object round the agent; a DELETE has the
/// simulator forget what it has sent and send it again. Second Life only.
/// Driven by the runtimes' `SetInterestListMode` and `ResetInterestList`
/// commands.
pub const CAP_INTEREST_LIST: &str = "InterestList";

/// The HTTP capability for replacing the asset of a **gesture** inside an
/// in-world object's task inventory (`UpdateGestureTaskInventory`): the
/// two-step uploader of [`CAP_UPDATE_NOTECARD_TASK_INVENTORY`], carrying
/// `task_id`/`item_id`. Both grids grant it.
pub const CAP_UPDATE_GESTURE_TASK_INVENTORY: &str = "UpdateGestureTaskInventory";

/// The HTTP capability for replacing the asset of a **material** inside an
/// in-world object's task inventory (`UpdateMaterialTaskInventory`): the
/// two-step uploader of [`CAP_UPDATE_NOTECARD_TASK_INVENTORY`], carrying
/// `task_id`/`item_id`. Second Life only.
pub const CAP_UPDATE_MATERIAL_TASK_INVENTORY: &str = "UpdateMaterialTaskInventory";

/// The `RequestTaskInventory` capability: a prim's contents listing as LLSD.
/// A GET of [`task_inventory_cap_url`](crate::task_inventory_cap_url) is
/// answered with the serial and the items, or with `304` when the serial the
/// request named is still the prim's. Second Life only; where it is not
/// granted the listing is read over UDP and `Xfer`. Driven by the runtimes'
/// `FetchTaskInventory` command.
pub const CAP_REQUEST_TASK_INVENTORY: &str = "RequestTaskInventory";

/// The `GetMetadata` capability: which experience a script in a prim was
/// compiled under. A POST of
/// [`build_get_metadata_request`](crate::build_get_metadata_request). Second
/// Life only. Driven by the runtimes' `RequestScriptExperience` command.
pub const CAP_GET_METADATA: &str = "GetMetadata";

/// The capability names the client requests from the region seed. A driver POSTs
/// these to the seed URL to obtain the capability map, then uses `EventQueueGet`
/// for the event-queue long-poll, [`CAP_FETCH_INVENTORY`] for inventory fetches,
/// [`CAP_GROUP_MEMBER_DATA`] for group rosters, the asset/texture/mesh caps
/// ([`CAP_GET_TEXTURE`], [`CAP_GET_MESH`], [`CAP_GET_MESH2`], [`CAP_VIEWER_ASSET`])
/// for the HTTP asset-fetch pipeline, and the upload caps
/// ([`CAP_NEW_FILE_AGENT_INVENTORY`], [`CAP_UPLOAD_BAKED_TEXTURE`], and the
/// `Update*AgentInventory` family) for the HTTP asset-upload pipeline.
pub const REQUESTED_CAPABILITIES: &[&str] = &[
    "EventQueueGet",
    CAP_FETCH_INVENTORY,
    CAP_FETCH_LIBRARY,
    CAP_FETCH_INVENTORY_ITEM,
    CAP_FETCH_LIBRARY_ITEM,
    CAP_GROUP_MEMBER_DATA,
    CAP_GET_TEXTURE,
    CAP_GET_MESH,
    CAP_GET_MESH2,
    CAP_VIEWER_ASSET,
    CAP_UPDATE_AVATAR_APPEARANCE,
    CAP_INCREMENT_COF_VERSION,
    CAP_NEW_FILE_AGENT_INVENTORY,
    CAP_UPLOAD_BAKED_TEXTURE,
    CAP_UPDATE_GESTURE_AGENT_INVENTORY,
    CAP_UPDATE_NOTECARD_AGENT_INVENTORY,
    CAP_UPDATE_NOTECARD_TASK_INVENTORY,
    CAP_COPY_INVENTORY_FROM_NOTECARD,
    CAP_UPDATE_SCRIPT_AGENT,
    CAP_UPDATE_SCRIPT_TASK,
    CAP_UPDATE_SETTINGS_AGENT_INVENTORY,
    CAP_UPDATE_SETTINGS_TASK_INVENTORY,
    CAP_OBJECT_ANIMATION,
    CAP_OBJECT_MEDIA,
    CAP_OBJECT_MEDIA_NAVIGATE,
    CAP_RENDER_MATERIALS,
    CAP_MODIFY_MATERIAL_PARAMS,
    CAP_UPDATE_MATERIAL_AGENT_INVENTORY,
    CAP_PROVISION_VOICE_ACCOUNT,
    CAP_PARCEL_VOICE_INFO,
    CAP_VOICE_SIGNALING,
    CAP_GET_EXPERIENCE_INFO,
    CAP_FIND_EXPERIENCE_BY_NAME,
    CAP_GET_EXPERIENCES,
    CAP_AGENT_EXPERIENCES,
    CAP_GET_ADMIN_EXPERIENCES,
    CAP_GET_CREATOR_EXPERIENCES,
    CAP_GROUP_EXPERIENCES,
    CAP_EXPERIENCE_PREFERENCES,
    CAP_IS_EXPERIENCE_ADMIN,
    CAP_IS_EXPERIENCE_CONTRIBUTOR,
    CAP_UPDATE_EXPERIENCE,
    CAP_REGION_EXPERIENCES,
    CAP_EXPERIENCE_QUERY,
    CAP_READ_OFFLINE_MSGS,
    CAP_CHAT_SESSION_REQUEST,
    CAP_ACCEPT_GROUP_INVITE,
    CAP_DECLINE_GROUP_INVITE,
    CAP_ACCEPT_FRIENDSHIP,
    CAP_DECLINE_FRIENDSHIP,
    CAP_GROUP_API_V1,
    CAP_AGENT_PROFILE,
    CAP_UPLOAD_AGENT_PROFILE_IMAGE,
    CAP_SET_DISPLAY_NAME,
    CAP_SEARCH_STAT_REQUEST,
    CAP_PRODUCT_INFO_REQUEST,
    CAP_INVENTORY_API_V3,
    CAP_LIBRARY_API_V3,
    CAP_CREATE_INVENTORY_CATEGORY,
    CAP_EXT_ENVIRONMENT,
    CAP_GET_DISPLAY_NAMES,
    CAP_AVATAR_PICKER_SEARCH,
    CAP_REMOTE_PARCEL_REQUEST,
    CAP_PARCEL_PROPERTIES_UPDATE,
    CAP_SIMULATOR_FEATURES,
    CAP_LSL_SYNTAX,
    CAP_AGENT_PREFERENCES,
    CAP_USER_INFO,
    CAP_GET_OBJECT_COST,
    CAP_RESOURCE_COST_SELECTED,
    CAP_GET_OBJECT_PHYSICS_DATA,
    CAP_ATTACHMENT_RESOURCES,
    CAP_AVATAR_RENDER_INFO,
    CAP_LAND_RESOURCES,
    CAP_SEND_USER_REPORT,
    CAP_SEND_USER_REPORT_WITH_SCREENSHOT,
    CAP_DIRECT_DELIVERY,
    CAP_INTEREST_LIST,
    CAP_UPDATE_GESTURE_TASK_INVENTORY,
    CAP_UPDATE_MATERIAL_TASK_INVENTORY,
    CAP_REQUEST_TASK_INVENTORY,
    CAP_GET_METADATA,
    CAP_MESH_UPLOAD_FLAG,
    CAP_INVENTORY_THUMBNAIL_UPLOAD,
    CAP_SEND_POSTCARD,
    CAP_ESTATE_ACCESS,
    CAP_DISPATCH_REGION_INFO,
    CAP_REGION_SCHEDULE,
    CAP_MODIFY_REGION,
    CAP_HOME_LOCATION,
    CAP_UNTRUSTED_SIMULATOR_MESSAGE,
    CAP_UPDATE_AGENT_INFORMATION,
    CAP_SERVER_RELEASE_NOTES,
];

/// The maximum UDP datagram size an I/O driver should be prepared to receive.
///
/// Sized at the theoretical IPv4/UDP payload maximum (64 KiB) so a driver's
/// receive buffer never truncates an inbound datagram.
pub const RECV_BUFFER_SIZE: usize = 0x1_0000;

/// A sensible default bound on the number of inventory folder-contents fetches a
/// background crawler keeps in flight at once, passed by the runtime shells to
/// [`Session::next_inventory_fetch_batch`]. Matches Firestorm's legacy
/// `max_concurrent_fetches = 12` (`LLInventoryModelBackgroundFetch`).
pub const INVENTORY_FETCH_MAX_IN_FLIGHT: usize = 12;

/// How long an in-flight inventory folder-contents fetch may go unanswered
/// before the session declares it stalled, releases its in-flight slot and lets
/// the background crawl re-issue it.
///
/// A lost UDP request, a CAPS POST that errored out, or a folder the simulator
/// simply never answers would otherwise strand that folder `Fetching` for the
/// session's life — and [`INVENTORY_FETCH_MAX_IN_FLIGHT`] such folders would
/// deadlock the crawl outright. Matches Firestorm's non-AIS `FETCH_TIMER_EXPIRY`
/// (`LLViewerInventoryCategory::setFetching`).
pub const INVENTORY_FETCH_TIMEOUT: Duration = Duration::from_secs(30);

/// How many times one folder's contents fetch may stall
/// ([`INVENTORY_FETCH_TIMEOUT`]) before the background crawl gives up on it and
/// leaves it [`FolderState::Failed`]. An explicit on-demand request for the
/// folder starts a fresh budget. Matches Firestorm's `MAX_FETCH_RETRIES`
/// (`LLInventoryModelBackgroundFetch`), past which a category is dropped from
/// the fetch queue rather than re-queued.
pub const INVENTORY_FETCH_MAX_ATTEMPTS: u32 = 10;

/// How long an in-flight legacy UDP texture download (`RequestImage` →
/// `ImageData`/`ImagePacket`) may go without a packet before the session
/// re-issues its `RequestImage`, resuming at the first packet index still
/// missing.
///
/// Matches Firestorm's `SIM_LAZY_FLUSH_TIMEOUT`
/// (`LLTextureFetch::sendRequestListToSimulators`), which re-sends a request
/// that has gone this long without progress for exactly this reason.
pub const TEXTURE_DOWNLOAD_STALL_TIMEOUT: Duration = Duration::from_secs(10);

/// How many times a stalled texture download is re-requested
/// ([`TEXTURE_DOWNLOAD_STALL_TIMEOUT`] apart) before the session gives up on it,
/// drops its partial packet buffer and surfaces
/// [`Event::TextureNotFound`](crate::Event::TextureNotFound). A packet that
/// actually arrives restores the full budget.
///
/// Matches Firestorm's `LL_PACKET_RETRY_LIMIT` (`LLXferManager`), the
/// reference's retry ceiling for a UDP stream that stops answering. The
/// reference's *texture* path has no ceiling of its own because a worker there
/// is dropped when the viewer stops wanting the image; a sans-I/O session has
/// no such signal, so an unbounded retry would be an unbounded registry.
pub const TEXTURE_DOWNLOAD_MAX_ATTEMPTS: u32 = 10;

/// How long an in-flight legacy UDP asset Transfer (`TransferRequest` →
/// `TransferInfo`/`TransferPacket`) may go without a packet before the session
/// abandons it, sending a `TransferAbort` and surfacing
/// [`Event::TransferFailed`](crate::Event::TransferFailed) with
/// [`TransferStatus::Abort`](crate::TransferStatus::Abort).
///
/// Matches Firestorm's `LL_ASSET_STORAGE_TIMEOUT`, the five minutes after which
/// `LLAssetStorage::checkForTimeouts` fails a download request that has not
/// completed.
pub const ASSET_TRANSFER_TIMEOUT: Duration = Duration::from_secs(300);

/// How many packets of a legacy UDP asset Transfer may be buffered *ahead* of
/// the contiguous prefix — packets that arrived out of order and cannot be
/// delivered yet — before the session abandons the transfer.
///
/// Matches the reference's `LL_MAX_DELAYED_PACKETS`
/// (`LLTransferTarget::addDelayedPacket`), which aborts a transfer whose
/// delayed-packet map grows past this ("Too many delayed packets processing
/// transfer"). Without it a simulator that streams nothing but far-future
/// indices grows the buffer without bound, and none of it is ever deliverable.
const MAX_DELAYED_TRANSFER_PACKETS: usize = 100;

/// How long an in-flight `Xfer` (an inbound file download or an outbound file
/// upload) may go without a packet or a confirmation before the session
/// abandons it, sending an `AbortXfer` and surfacing
/// [`Event::XferAborted`](crate::Event::XferAborted).
///
/// Matches the reference's own ceiling for an `Xfer` that stops answering:
/// `LL_PACKET_TIMEOUT` (3 s) times `LL_PACKET_RETRY_LIMIT` (10) in
/// `LLXferManager::retransmitUnackedPackets`, past which the transfer is
/// `abort`ed with `LL_ERR_TCP_TIMEOUT`.
pub const XFER_STALL_TIMEOUT: Duration = Duration::from_secs(30);

/// How long a file or asset offered for an outbound `Xfer` upload waits for the
/// simulator's `RequestXfer` before the offer is withdrawn and its bytes
/// dropped.
///
/// An offer the simulator never picks up — a terrain upload from a non-owner,
/// say, which is silently refused — would otherwise hold a whole asset payload
/// for the session's life. Matches Firestorm's `LL_XFER_REGISTRATION_TIMEOUT`
/// ("registered xfer never requested, xfer dropped").
pub const XFER_OFFER_TIMEOUT: Duration = Duration::from_secs(60);

/// How long a legacy [`Session::save_inventory_asset`] waits for its
/// `AssetUploadComplete` before the save is reported failed.
///
/// The save's only completion is a message the simulator may simply never send
/// — an inlined payload it drops on the floor has no `Xfer` offer to expire
/// either — and an editor waiting on one would sit on "Saving…" for the rest of
/// the session. Longer than [`XFER_OFFER_TIMEOUT`] on purpose: an oversized
/// save that is never pulled is already reported by its offer expiring, and
/// that is the more specific answer of the two.
pub const INVENTORY_SAVE_TIMEOUT: Duration = Duration::from_secs(120);

/// The `Result` code an `AbortXfer` carries when *this* side gives up on a
/// stalled transfer: the reference's `LL_ERR_TCP_TIMEOUT` (`llcircuit.h`), which
/// is what `LLXfer::abort` sends in the same situation.
pub(crate) const XFER_TIMEOUT_RESULT: i32 = -23016;

/// The `Result` code an `AbortXfer` carries when this side refuses a download it
/// cannot assemble: the reference's `LL_ERR_CANNOT_OPEN_FILE` (`llxfer.h`),
/// which is what `LLXferManager::processReceiveData` aborts with when
/// `receiveData` cannot make room for the bytes that arrived.
const XFER_REFUSED_RESULT: i32 = -42;

/// The largest file this side will assemble from an inbound `Xfer` download,
/// when the sender declared no usable length of its own.
///
/// A stream is normally bounded by the total length packet 0 declares — the
/// reference allocates exactly that (`LLXfer_Mem::setXferSize`) and
/// `LLXfer::receiveData` refuses to append past it. This is the backstop for a
/// sender that declares nothing, or declares a length no real file has: the
/// largest thing a simulator sends this way is a region's terrain RAW
/// (13 x 256 x 256 = 832 KiB for a standard region, a small multiple of that
/// for an OpenSim var-region).
const MAX_XFER_DOWNLOAD_BYTES: usize = 16 * 1024 * 1024;

/// How long a speculative, reliably-sent request may go unanswered before the
/// session stops expecting its reply — used where the reply carries no
/// correlation id of its own, so a claim left standing would be filled by an
/// unrelated later reply.
///
/// Deliberately longer than the reliable layer's own worst-case retransmission
/// window ([`RELIABLE_TIMEOUT_FACTOR`] × [`PING_AVERAGE_MAX`] ×
/// [`MAX_RESEND_ATTEMPTS`] = 40 s), so giving up never races the original
/// request still being retransmitted.
const RELIABLE_REPLY_GRACE: Duration = Duration::from_secs(60);

/// The longest a parent object a child still names waits between two requests
/// for it ([`ParentRequest`]).
///
/// The interval starts at [`RELIABLE_REPLY_GRACE`] and doubles per unanswered
/// request up to this, rather than giving up: every child that still names the
/// parent is evidence it exists, and a simulator that does not send it now — a
/// neighbour whose interest list has not reached it yet — may well send it
/// later. At this interval a region stranding a dozen roots costs a dozen ids
/// in one message every ten minutes.
const PARENT_REQUEST_MAX_INTERVAL: Duration = Duration::from_secs(600);

/// How many requests for one parent object go unanswered before the session
/// says so ([`ParentRequest`]): by then the reliable layer has delivered the
/// request several times over, so the simulator is declining to send the object
/// and every child hanging off it is invisible until it does.
const PARENT_REQUEST_WARN_ATTEMPTS: u32 = 3;

/// One outstanding request for a parent object a tracked child names but the
/// session has never been sent (`Session::requested_parents`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ParentRequest {
    /// When the parent was last asked for.
    asked: Instant,
    /// How many times it has been asked for, the first request included.
    attempts: u32,
}

impl ParentRequest {
    /// The record of a first request, made at `now`.
    const fn first(now: Instant) -> Self {
        Self {
            asked: now,
            attempts: 1,
        }
    }

    /// When the parent is due to be asked for again: [`RELIABLE_REPLY_GRACE`]
    /// after the first request, doubling with each further one up to
    /// [`PARENT_REQUEST_MAX_INTERVAL`].
    fn next_ask(&self) -> Instant {
        let doublings = self.attempts.saturating_sub(1).min(16);
        let interval = RELIABLE_REPLY_GRACE
            .saturating_mul(2_u32.saturating_pow(doublings))
            .min(PARENT_REQUEST_MAX_INTERVAL);
        deadline(self.asked, interval)
    }
}

/// The per-connection timers a circuit owns that are not the reliable link's
/// own — the link keeps the inactivity and ack-flush deadlines itself (see
/// [`ReliableLink`](crate::link::ReliableLink)), because they are transport;
/// these are what the *session* is waiting for.
#[derive(Debug)]
struct Timers {
    /// When to send the next `AgentUpdate`, once the session is active.
    agent_update: Option<Instant>,
    /// When to send the next keep-alive `StartPingCheck`, once the session is
    /// active. Armed on the root circuit at region arrival.
    ping: Option<Instant>,
    /// When to give up waiting for a `LogoutReply`, once logging out.
    logout: Option<Instant>,
    /// When to give up waiting for a `TeleportFinish`, once teleporting.
    teleport: Option<Instant>,
    /// When to give up waiting for an `AvatarSitResponse`, once a sit was
    /// requested.
    sit: Option<Instant>,
}

/// An in-flight legacy UDP texture download (`RequestImage` →
/// `ImageData`/`ImagePacket`). The first packet (`ImageData`) carries the codec,
/// total size and packet count plus packet 0's data; subsequent `ImagePacket`s
/// carry packets `1..`. Packets are buffered by index so an out-of-order arrival
/// still reassembles correctly.
#[derive(Debug)]
struct TextureDownload {
    /// The codec reported by the `ImageData` header.
    codec: ImageCodec,
    /// The total number of packets, from the `ImageData` header.
    packets: u16,
    /// The received packet payloads, keyed by packet index (0 = `ImageData`).
    chunks: BTreeMap<u16, Vec<u8>>,
    /// The level of detail the request named, kept so a stalled download can be
    /// re-requested on the same terms.
    discard_level: i8,
    /// The fetch priority the request named, kept for the same reason as
    /// [`discard_level`](Self::discard_level).
    priority: f32,
    /// When this download last made progress — the request going out, or a
    /// packet arriving. [`TEXTURE_DOWNLOAD_STALL_TIMEOUT`] past this the
    /// `RequestImage` is re-issued.
    last_progress: Instant,
    /// How many times the `RequestImage` has been re-issued since the last
    /// packet arrived. At [`TEXTURE_DOWNLOAD_MAX_ATTEMPTS`] the session gives
    /// up on the download; an arriving packet resets it.
    attempts: u32,
}

impl TextureDownload {
    /// Whether every packet `0..packets` has been received — the *indices*,
    /// not merely a matching count.
    ///
    /// Mirrors the reference's `mLastPacket >= mTotalPackets - 1`
    /// (`LLTextureFetchWorker::processSimulatorPackets`), where `mLastPacket`
    /// is the contiguous high-water mark: a stream missing packet 3 but
    /// carrying a spurious packet 9 is short, however its packets count up.
    /// A download whose header has not arrived yet (`packets == 0`) is never
    /// complete, however many follow-on packets are already buffered.
    fn is_complete(&self) -> bool {
        self.packets > 0 && self.next_missing_packet() == self.packets
    }

    /// Records the `ImageData` header — the codec, the packet count and packet
    /// zero's data — dropping any follow-on packet that arrived ahead of the
    /// header with an index the header now says does not exist.
    fn note_header(&mut self, codec: ImageCodec, packets: u16, data: Vec<u8>) {
        self.codec = codec;
        self.packets = packets;
        if packets > 0 {
            self.chunks.retain(|index, _payload| *index < packets);
        }
        self.insert_chunk(0, data);
    }

    /// Buffers `data` as packet `index`, on the reference's terms
    /// (`LLTextureFetchWorker::insertPacket`): an index at or past the header's
    /// packet count is not part of this image and is dropped, and a repeat of
    /// an index already held keeps the copy already buffered (a re-issued
    /// `RequestImage` re-sends packets that did arrive).
    ///
    /// A packet count of zero means the header has not arrived yet, so no range
    /// is known to check against.
    fn insert_chunk(&mut self, index: u16, data: Vec<u8>) {
        if self.packets > 0 && index >= self.packets {
            return;
        }
        let _buffered = self.chunks.entry(index).or_insert(data);
    }

    /// Records that a packet arrived: the stall clock restarts and the retry
    /// budget is restored, so a slow but advancing stream is never abandoned
    /// (the reference viewer resets `mRequestedDeltaTimer` the same way).
    const fn note_progress(&mut self, now: Instant) {
        self.last_progress = now;
        self.attempts = 0;
    }

    /// The index of the first packet not yet received, counting up from zero —
    /// where a re-issued `RequestImage` resumes (the reference viewer's
    /// `mLastPacket + 1`).
    fn next_missing_packet(&self) -> u16 {
        let mut next = 0;
        for index in self.chunks.keys() {
            if *index != next {
                break;
            }
            next = next.saturating_add(1);
        }
        next
    }

    /// Concatenates the buffered packets in index order into the full encoded
    /// image bytes.
    fn assemble(&self) -> Vec<u8> {
        let mut data = Vec::new();
        for chunk in self.chunks.values() {
            data.extend_from_slice(chunk);
        }
        data
    }
}

/// What a completed legacy UDP asset Transfer download is for — the routing
/// tag stored alongside each in-flight transfer in
/// [`Session::transfer_downloads`](Session::transfer_downloads), so the single
/// `TransferPacket` handler can route the assembled asset bytes to the right
/// typed event.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
enum TransferPurpose {
    /// A task-inventory item's asset (a script/notecard body in a prim's
    /// contents): surface as
    /// [`Event::TaskItemAssetReceived`](crate::Event::TaskItemAssetReceived).
    TaskInventoryItem {
        /// The prim whose task inventory holds the item.
        task: ObjectKey,
        /// The task-inventory item whose asset was requested.
        item: InventoryKey,
    },
    /// An item of the agent's own inventory (a notecard body, the road the
    /// reference reads one by): surface as
    /// [`Event::InventoryItemAssetReceived`](crate::Event::InventoryItemAssetReceived).
    InventoryItem {
        /// The inventory item whose asset was requested.
        item: InventoryKey,
    },
    /// The estate covenant notecard: surface as
    /// [`Event::EstateCovenantAssetReceived`](crate::Event::EstateCovenantAssetReceived).
    EstateCovenant,
}

impl TransferPurpose {
    /// The inventory item a transfer for this purpose reads, if any.
    const fn item(&self) -> Option<InventoryKey> {
        match self {
            Self::TaskInventoryItem { item, .. } | Self::InventoryItem { item } => Some(*item),
            Self::EstateCovenant => None,
        }
    }
}

/// An in-flight legacy UDP asset Transfer download: the buffered packets and
/// what to do with them once the final (`Done`-status) packet arrives and the
/// stream is contiguous. Packets are buffered by index so an out-of-order
/// arrival still reassembles correctly (mirroring the reference viewer's
/// `LLTransferTarget` delayed-packet buffer).
#[derive(Debug)]
struct TransferDownload {
    /// What the assembled asset bytes should be routed to on completion.
    purpose: TransferPurpose,
    /// The asset type the request named, echoed on the completion event.
    asset_type: AssetType,
    /// When this transfer last made progress — the request going out, or a
    /// `TransferInfo`/`TransferPacket` arriving. [`ASSET_TRANSFER_TIMEOUT`] past
    /// this the session abandons it.
    last_progress: Instant,
    /// The declared total size from the `TransferInfo` header, once received.
    /// The assembled asset is held to it: a stream that overruns it, or that
    /// says `Done` short of it, delivered something other than the asset.
    expected_size: Option<usize>,
    /// The received packet payloads, keyed by packet index (from 0).
    chunks: BTreeMap<u32, Vec<u8>>,
    /// The total length of the buffered payloads — the length
    /// [`assemble`](Self::assemble) will produce, kept running so each packet
    /// can be weighed against [`expected_size`](Self::expected_size) without
    /// re-walking the buffer.
    buffered_bytes: usize,
    /// The index of the final packet (the one carrying the `Done` status),
    /// once seen.
    last_packet: Option<u32>,
}

/// Where a legacy UDP asset Transfer stands after a `TransferPacket` was
/// buffered — the verdict [`TransferDownload::progress`] returns.
#[derive(Debug)]
enum TransferProgress {
    /// Packets are still outstanding: keep buffering.
    Incomplete,
    /// Every packet `0..=last` is buffered and the assembled bytes match what
    /// the `TransferInfo` declared: deliver the asset.
    Complete,
    /// The stream cannot become the asset that was asked for. The reason is a
    /// log line, not something a caller distinguishes — the fetch fails either
    /// way.
    Failed(&'static str),
}

impl TransferDownload {
    /// Buffers `data` as packet `index`, keeping the copy already held if the
    /// index repeats: the reference delivers each packet exactly once
    /// (`LLTransferManager::processTransferPacket` plays a delayed packet back
    /// and erases it), so a re-sent index must not be counted twice.
    fn insert_chunk(&mut self, index: u32, data: Vec<u8>) {
        if self.chunks.contains_key(&index) {
            return;
        }
        self.buffered_bytes = self.buffered_bytes.saturating_add(data.len());
        let _buffered = self.chunks.insert(index, data);
    }

    /// Records `index` as the final packet — the one that carried the `Done`
    /// status — and drops anything buffered past it.
    ///
    /// The reference stops delivering at that packet and discards the rest of
    /// its delayed map (`processTransferPacket` returns after the completion
    /// callback), so a higher index is not part of the asset and must not be
    /// concatenated onto the end of it.
    fn note_last_packet(&mut self, index: u32) {
        self.last_packet = Some(index);
        self.chunks.retain(|packet, _payload| *packet <= index);
        self.buffered_bytes = self.chunks.values().map(Vec::len).sum();
    }

    /// The index of the first packet not yet buffered, counting up from zero —
    /// the boundary between what the reference would already have delivered in
    /// order and what it would still be holding back as delayed.
    fn next_missing_packet(&self) -> u32 {
        let mut next = 0;
        for index in self.chunks.keys() {
            if *index != next {
                break;
            }
            next = next.saturating_add(1);
        }
        next
    }

    /// How many buffered packets sit *past* the contiguous prefix: the
    /// reference's delayed-packet map, which is what
    /// [`MAX_DELAYED_TRANSFER_PACKETS`] bounds.
    fn delayed_packets(&self) -> usize {
        let delivered = usize::try_from(self.next_missing_packet()).unwrap_or(usize::MAX);
        self.chunks.len().saturating_sub(delivered)
    }

    /// Whether every packet `0..=last` has been received — the *indices*, not
    /// merely a matching count.
    ///
    /// The reference reaches the same place from the other side: it delivers
    /// packets strictly in order and acts on the terminating status only when
    /// that packet's turn comes, so a `Done` at index 5 finishes nothing while
    /// packet 3 is still missing, however many packets arrived in total.
    fn is_complete(&self) -> bool {
        self.last_packet
            .is_some_and(|last| self.next_missing_packet() > last)
    }

    /// Where the transfer stands now that a packet was buffered.
    fn progress(&self) -> TransferProgress {
        if let Some(expected) = self.expected_size
            && self.buffered_bytes > expected
        {
            return TransferProgress::Failed("the packet stream overran the declared asset size");
        }
        if self.delayed_packets() > MAX_DELAYED_TRANSFER_PACKETS {
            return TransferProgress::Failed(
                "too many out-of-order packets are waiting on a missing one",
            );
        }
        if !self.is_complete() {
            return TransferProgress::Incomplete;
        }
        if let Some(expected) = self.expected_size
            && self.buffered_bytes != expected
        {
            return TransferProgress::Failed("the assembled asset is shorter than declared");
        }
        TransferProgress::Complete
    }

    /// Concatenates the buffered packets in index order into the full asset
    /// bytes.
    fn assemble(&self) -> Vec<u8> {
        let mut data = Vec::new();
        for chunk in self.chunks.values() {
            data.extend_from_slice(chunk);
        }
        data
    }
}

/// What a completed inbound `Xfer` file download should become — the routing
/// tag stored alongside each in-flight download in
/// [`Session::xfer_downloads`](Session::xfer_downloads). Every consumer of the
/// shared download machinery (mute list, task inventory, and the generic
/// [`Session::request_xfer`](Session::request_xfer) path) registers its purpose
/// so the single `SendXferPacket` handler can route the assembled bytes to the
/// right typed event.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
enum XferPurpose {
    /// A mute-list file: parse it into [`Event::MuteList`](crate::Event::MuteList).
    MuteList,
    /// A task-inventory listing for the given object (`task`) at contents
    /// `serial`: parse it into
    /// [`Event::TaskInventoryContents`](crate::Event::TaskInventoryContents).
    TaskInventory {
        /// The in-world object whose task inventory this listing describes.
        task: ObjectKey,
        /// The contents serial reported by the `ReplyTaskInventory` that named
        /// the file, echoed back on the parsed event.
        serial: i16,
    },
    /// A caller-initiated raw download: surface the bytes verbatim as
    /// [`Event::XferDownloaded`](crate::Event::XferDownloaded).
    Generic,
    /// A file the *simulator* offered via `InitiateDownload` (today only the
    /// region terrain RAW download): surface the assembled bytes as
    /// [`Event::ServerFileDownloaded`](crate::Event::ServerFileDownloaded),
    /// tagged with the viewer filename we asked for (echoed back in the
    /// `InitiateDownload`).
    ServerInitiated {
        /// The viewer-side filename we named in the download request, echoed by
        /// the simulator's `InitiateDownload` and returned on the event so a
        /// caller can correlate the bytes to the file it requested.
        viewer_filename: String,
    },
}

/// An in-flight inbound `Xfer` file download: the accumulated bytes and what to
/// do with them once the final packet arrives. Started by a `MuteListUpdate`, an
/// auto-fetched `ReplyTaskInventory`, or [`Session::request_xfer`], and keyed by
/// [`XferId`] in [`Session::xfer_downloads`](Session::xfer_downloads).
#[derive(Debug)]
struct XferDownload {
    /// What the assembled file should be routed to on completion.
    purpose: XferPurpose,
    /// The file bytes accumulated so far (the seq-0 length prefix already
    /// stripped).
    buffer: Vec<u8>,
    /// The packet number the next `SendXferPacket` must carry. `Xfer` is a
    /// strictly ordered, one-packet-in-flight stream, so anything else is a
    /// duplicate or a gap and is refused rather than concatenated blindly
    /// (`LLXferManager::processReceiveData`'s `mPacketNum` check).
    next_packet: u32,
    /// The total file length the sender declared in packet 0's prefix, once
    /// that packet has arrived. The stream may not deliver more than it said
    /// it would; until it is known, [`MAX_XFER_DOWNLOAD_BYTES`] is the bound.
    declared_len: Option<usize>,
    /// When this download last made progress — the `RequestXfer` going out, or
    /// a `SendXferPacket` arriving. [`XFER_STALL_TIMEOUT`] past this the session
    /// abandons it.
    last_progress: Instant,
}

/// A file or asset offered for an outbound `Xfer` upload that the simulator has
/// not yet asked for. Held only until [`XFER_OFFER_TIMEOUT`] passes, so an offer
/// the simulator silently declines does not hold its payload for the session's
/// life (the reference's `LL_XFER_REGISTRATION_TIMEOUT`).
#[derive(Debug)]
struct OfferedUpload {
    /// The complete bytes held for the simulator's pull.
    data: Vec<u8>,
    /// When the offer is withdrawn and [`data`](Self::data) dropped.
    expires: Instant,
}

/// A legacy asset save waiting for the simulator's `AssetUploadComplete`.
///
/// The completion names only the stored asset, so the transaction the caller
/// minted is held here to be handed back with the result — see
/// [`Event::InventoryAssetSaved::transaction_id`](crate::Event::InventoryAssetSaved).
#[derive(Debug)]
struct PendingInventorySave {
    /// The transaction the save was started with.
    transaction_id: TransactionId,
    /// When the save is given up on and reported failed.
    expires: Instant,
}

/// An in-flight outbound `Xfer` file upload: the file bytes and how far we have
/// streamed them. Registered by a `RequestXfer` the simulator sends in answer to
/// a client trigger (today only `EstateOwnerMessage`/`terrain`
/// `["upload filename", …]`, see
/// [`Session::request_region_terrain_upload`](Session::request_region_terrain_upload)),
/// and keyed by the **simulator-assigned** [`XferId`] in
/// [`Session::xfer_uploads`](Session::xfer_uploads). Unlike downloads, the
/// simulator drives the pacing: each `SendXferPacket` we queue is released only
/// once the previous one's `ConfirmXferPacket` arrives.
#[derive(Debug)]
struct XferUpload {
    /// The viewer-side filename this upload was named with, echoed back on
    /// [`Event::XferUploaded`](crate::Event::XferUploaded) once the final packet
    /// is confirmed.
    viewer_filename: String,
    /// The complete file bytes being streamed out.
    data: Vec<u8>,
    /// How many bytes of [`data`](Self::data) have already been sent.
    sent: usize,
    /// The sequence number to assign the next `SendXferPacket` (the first packet
    /// is sequence 0).
    next_sequence: u32,
    /// Whether the final packet (with the high-bit end-of-file marker) has been
    /// sent and is only awaiting its confirmation.
    last_sent: bool,
    /// When this upload last made progress — a packet going out, or its
    /// `ConfirmXferPacket` arriving. [`XFER_STALL_TIMEOUT`] past this the
    /// session abandons it. The simulator drives the pacing, so a simulator that
    /// stops confirming would otherwise hold the whole payload forever.
    last_progress: Instant,
}

/// Which circuit an inbound message arrived on: the region hosting the agent,
/// or one of the neighbours it holds a child agent in.
///
/// The two carry overlapping traffic — see
/// [`Session::dispatch_shared`] — and this is the whole of what the shared
/// handlers need to tell them apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CircuitRole {
    /// The root circuit: the region that hosts the agent itself.
    Root,
    /// A child-agent circuit to a neighbouring region.
    Child,
}

impl CircuitRole {
    /// Whether this is a child-agent circuit, the way the client-facing events
    /// tag the circuit a measurement or a message came from.
    const fn is_child(self) -> bool {
        matches!(self, Self::Child)
    }
}

/// The UDP circuit to a single simulator.
#[derive(Debug)]
struct Circuit {
    /// This circuit instance's client-side identity, minted when the circuit is
    /// established (and preserved when a child is promoted to root). Used to
    /// scope region-local ids ([`CircuitId`]) so a stale id fails to resolve.
    id: CircuitId,
    /// The simulator's UDP address.
    sim_addr: SocketAddr,
    /// The agent/avatar id.
    agent_id: AgentKey,
    /// The session id.
    session_id: Uuid,
    /// The circuit code.
    code: CircuitCode,
    /// The monotonically increasing serial number shared by `AgentPause` and
    /// `AgentResume`; the simulator ignores non-increasing values.
    pause_serial_num: u32,
    /// The reliable-transport half of this circuit: sequence numbering, the
    /// unacknowledged set and its resend policy, owed acknowledgements,
    /// duplicate suppression, the outbound queue, and the keep-alive ping that
    /// measures the round trip. Shared with the server direction — see
    /// [`ReliableLink`](crate::link::ReliableLink).
    link: ReliableLink,
    /// The draw distance (metres) advertised in keep-alive `AgentUpdate`s.
    draw_distance: Distance,
    /// The connection timers.
    timers: Timers,
}

/// The lifecycle state of a [`Session`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum SessionState {
    /// Constructed; the login request is available but not yet answered.
    New,
    /// Login succeeded; bootstrap packets sent, awaiting the region handshake.
    AwaitingHandshake,
    /// The region handshake completed; keep-alives are flowing.
    Active,
    /// A `TeleportLocationRequest` was sent; awaiting the `TeleportFinish`.
    Teleporting,
    /// A `LogoutRequest` was sent; awaiting the `LogoutReply`.
    LoggingOut,
    /// The session is finished.
    Closed,
}

/// Where the session is in a teleport / region-handover sequence.
///
/// Collapses what were two correlated `Option` fields (the in-flight teleport's
/// destination and the post-arrival handover bookkeeping) into one value, so the
/// illegal "both set at once" combination is unrepresentable: a request and a
/// pending handover are mutually exclusive phases of the same sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TeleportPhase {
    /// No teleport or region handover is in progress.
    Idle,
    /// A `TeleportLocationRequest` / `TeleportLureRequest` was sent; awaiting the
    /// `TeleportFinish`. `target` is the best-effort destination region handle
    /// (a cross-region lure's authoritative handle arrives with the finish).
    Requested {
        /// The destination region handle the teleport was aimed at, or `None`
        /// when the request never named one — a landmark or home teleport, a
        /// teleport the simulator decided on, or a lure whose id is opaque
        /// rather than one of OpenSim's fake parcel ids. `None` is *unknown*,
        /// which is not the same as the region at grid origin, so it must not
        /// be flattened to `RegionHandle(0)` while the phase is in flight.
        target: Option<RegionHandle>,
        /// Whether its `TeleportStart` has arrived. Read when the teleport
        /// fails or is cancelled: an end ahead of its start means the start
        /// may still be on its way (see `LATE_TELEPORT_START_WINDOW`).
        start_seen: bool,
    },
    /// A teleport finished or a region border was crossed: the new root circuit
    /// is up and the next `RegionHandshake` should surface a
    /// [`Event::RegionChanged`] for `region_handle` (rather than the login-time
    /// `RegionHandshakeComplete`).
    Handover {
        /// The destination region handle reported by `TeleportFinish` / the
        /// region crossing.
        region_handle: RegionHandle,
        /// Whether the world caches were cleared for this handover (a distant
        /// teleport to an unconnected region), carried through to the
        /// [`Event::RegionChanged`](crate::Event::RegionChanged) `world_reset`
        /// flag so the driver purges (vs re-bases) its scene mirror. A crossing
        /// and a neighbour teleport keep the world, so this is `false` for them.
        world_reset: bool,
    },
}

/// The channel a `TeleportFailed` arrived on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TeleportFailedVia {
    /// A UDP message, which OpenSim uses. Its `TeleportFinish` can already be
    /// on the event queue, so the failure can overtake it.
    Udp,
    /// An event-queue event, which Second Life uses.
    EventQueue,
}

/// A teleport to a known region that the grid refused over UDP, whose
/// `TeleportFinish` may still be on the event queue.
#[derive(Debug, Clone, Copy)]
struct RefusedTeleport {
    /// The region the refused teleport was aimed at.
    target: RegionHandle,
    /// When a finish naming `target` stops being taken for this teleport's.
    until: Instant,
}

/// How long a circuit to a region the agent has left ([`Session::departed`])
/// is kept without an answer to its own pings: the reference viewer's circuit
/// timeout (`circuit_timeout` in `llstartup.cpp`, checked against the last
/// `CompletePingCheck` in `LLCircuitData::checkCircuitTimeout`).
const DEPARTED_CIRCUIT_TIMEOUT: Duration = Duration::from_secs(100);

/// A circuit to a region the agent has left, kept at the transport level
/// ([`Session::departed`]).
#[derive(Debug)]
struct DepartedCircuit {
    /// The circuit itself, with its numbering and unacked packets.
    circuit: Circuit,
    /// When it is dropped unless one of its pings is answered first.
    alive_until: Instant,
    /// Whether its simulator has sent `DisableSimulator`, which removes the
    /// region from the reference viewer's world (and stops its event-queue
    /// poll) while its circuit goes on. A region not yet disabled is still
    /// [held](Session::holds_region).
    disabled: bool,
}

/// Cancels sent to the grid whose `TPCancelled` answers have not arrived.
/// OpenSim sends no answer, so the count expires rather than waiting for one.
#[derive(Debug, Clone, Copy)]
struct UnansweredCancels {
    /// How many answers may still arrive.
    count: u32,
    /// When they stop being expected.
    until: Instant,
}

/// A teleport handover whose destination has been contacted but not yet
/// confirmed: `CompleteAgentMovement` has gone out on the destination's **child**
/// circuit, and the session is waiting for the destination's
/// `AgentMovementComplete` before it commits (promotes the destination to root
/// and tears down the source).
///
/// Deferring the teardown to the confirmation is what keeps a **lost** handshake
/// from stranding the session: while this is `Some`, the source region and its
/// child circuits are still fully live, so a timeout/cancel just drops the
/// pending destination and leaves the agent exactly where it was
/// (`protocol-teleport-deferred-teardown-handover`).
#[derive(Debug, Clone)]
struct PendingHandover {
    /// The destination simulator's address — a child circuit until commit.
    dest: SocketAddr,
    /// The destination region handle (from `TeleportFinish`), for the eventual
    /// `RegionChanged`.
    region_handle: RegionHandle,
    /// The destination's seed capability, applied to the session on commit.
    seed: Option<url::Url>,
    /// Whether committing this handover **resets the world**: `false` when the
    /// destination is kept-in-scene — either already a child circuit (connected,
    /// streaming) or positionally adjacent — so the old root demotes to a child
    /// like a crossing; `true` only for a jump that is **both** disconnected and
    /// out of range, clearing the source's objects / terrain / neighbours for the
    /// fresh local-id space. Decided in [`Session::begin_handover`]; combining the
    /// child and adjacency signals is what keeps both a retry to a neighbour whose
    /// child a failed teleport dropped, and a catch of a still-held child several
    /// regions away, as neighbour teleports.
    world_reset: bool,
}

/// The pose an `AgentMovementComplete` states the simulator placed the agent at
/// on arrival: where it stands and which way it faces, before any `ObjectUpdate`
/// echoes either back.
///
/// Carried from the message handler to the arrival paths so the
/// [`Event::AgentArrived`](crate::Event::AgentArrived) they emit states the
/// simulator's own placement — the facing a viewer must apply at once on a
/// teleport rather than leaving the avatar at its pre-teleport heading until the
/// destination's first object update turns it.
#[derive(Debug, Clone)]
struct ArrivalPose {
    /// The region the simulator says the agent arrived in (`Data.RegionHandle`).
    region_handle: RegionHandle,
    /// The region-local position it placed the agent at (`Data.Position`).
    position: RegionCoordinates,
    /// The direction it says the agent faces (`Data.LookAt`), in the region
    /// frame. Possibly degenerate — see [`Event::AgentArrived`](crate::Event::AgentArrived).
    look_at: Vector,
}

impl ArrivalPose {
    /// The arrival pose an `AgentMovementComplete` `Data` block states.
    fn from_movement_complete(data: &sl_wire::messages::AgentMovementCompleteDataBlock) -> Self {
        Self {
            region_handle: RegionHandle(data.region_handle),
            position: RegionCoordinates::new(data.position.x, data.position.y, data.position.z),
            look_at: data.look_at.clone(),
        }
    }
}

/// Where the agent is in an object-sit sequence.
///
/// Replaces a bare `sit_requested: bool` with the three distinct phases the
/// flag conflated, so the seat object learned from the `AvatarSitResponse` is
/// carried by the type rather than dropped: a request that has not been
/// answered cannot be confused with being seated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum SitState {
    /// Not seated on an object and no sit request outstanding. Whether the
    /// agent is standing, walking, or ground-sitting is an avatar *animation*
    /// concern, not an object sit, and is not tracked here.
    NotSitting,
    /// An `AgentRequestSit` was sent; awaiting the `AvatarSitResponse`.
    AwaitingResponse {
        /// The circuit the request went out on: the region the seat object is
        /// streamed from. A neighbour region's child circuit can only refuse
        /// (a child agent cannot sit), so its alert ends the wait.
        circuit: CircuitId,
    },
    /// Seated on an object: the `AvatarSitResponse` arrived and the session
    /// answered with an `AgentSit`.
    Seated {
        /// The object the agent is seated on.
        on: ObjectKey,
    },
}

/// The key of a script-permission grant: the script that holds it, uniquely a
/// `(holding object, inventory item within it)` pair (one object may run several
/// scripts, each with its own grant). Both halves come straight off the
/// `ScriptQuestion` / [`Event::ScriptPermissionRequest`](crate::Event::ScriptPermissionRequest).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
struct ScriptHolder {
    /// The task (object) id holding the script.
    task_id: ObjectKey,
    /// The script item id within the object.
    item_id: InventoryKey,
}

/// Whether the script holding a grant lives in one of *this* agent's
/// attachments (the grant crosses regions with the avatar) or in an in-world
/// object (region/circuit scoped, left behind on a real teleport).
///
/// Detection failure falls back to [`InWorld`](Self::InWorld) — the
/// conservative direction (an unrecognised holder is cleared on the next
/// teleport rather than kept forever; losing a mirror entry is cheap, the
/// simulator still enforces).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum HolderKind {
    /// The script lives in an attachment worn by this agent; the grant crosses
    /// regions with the avatar (kept on teleport, cleared on detach).
    Attachment,
    /// The script lives in an in-world object (or another avatar's attachment,
    /// which is in-world from our frame); the grant is region/circuit scoped and
    /// dropped when the agent leaves it.
    InWorld,
}

/// The agent's recorded answer to a script-permission request: an explicit deny
/// (answered with no permissions) or a granted, non-empty subset. The third
/// state — *never asked* — is the absence of a registry entry, so it has no
/// variant here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum GrantStatus {
    /// The agent answered with no permissions (an explicit deny). Distinct from
    /// a never-asked holder, which has no registry entry at all, so the driver's
    /// prompt UI can tell "already refused this" from "not yet seen".
    Denied,
    /// The agent granted this subset, stored wholesale as the raw bitfield (the
    /// record-only flags need no handler, the cooperation flags reuse existing
    /// event surfaces). Never empty — an empty answer is [`Denied`](Self::Denied).
    Granted(ScriptPermissions),
}

/// One recorded answer to a script-permission request — the value half of the
/// grant registry. Records both grants and explicit denials (the `status`
/// distinguishes them); a never-asked holder is simply absent from the map.
///
/// The simulator stays authoritative; this is an API-convenience mirror of what
/// the agent answered, never a security boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct ScriptGrant {
    /// Whether the agent denied this script outright or granted it a non-empty
    /// permission subset. A denial still carries the `kind` / `circuit` below so
    /// the region-leave resets treat it identically to a grant.
    status: GrantStatus,
    /// Whether the holder is one of our attachments or an in-world object; drives
    /// the region-leave reset (attachments cross with the avatar, in-world
    /// objects are left behind).
    kind: HolderKind,
    /// The circuit the holder was last seen on, for scoping the
    /// `DisableSimulator` / circuit-retired reset. `None` when the holder was not
    /// in the object cache at grant time (the in-world fallback).
    circuit: Option<CircuitId>,
    /// The experience the grant was made under, copied from the request; `None`
    /// outside an experience.
    experience_id: Option<ExperienceKey>,
}

/// The session-global *taken-controls* tracker: which movement controls scripts
/// are currently holding, fed by the inbound `ScriptControlChange` and cleared by
/// [`Session::release_script_controls`].
///
/// `ScriptControlChange` carries no object/holder id (only a `Data` array of
/// `{ TakeControls, Controls, PassToAgent }`), so taken controls cannot be
/// attributed to a holder and do not live in the per-script grant registry; they
/// are agent-global. Like the viewer (`LLAgent::mControlsTakenCount` /
/// `mControlsTakenPassedOnCount`) this is a **per-control-bit count** split by
/// `PassToAgent`: two scripts may take the same bit, and one releasing it must
/// not clear it for the other — a single union would lose that.
///
/// The simulator stays authoritative; this is an API-convenience mirror.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct TakenControls {
    /// Per-control-bit take count for controls the script *consumes*
    /// (`PassToAgent` clear; the avatar does not move from the input). Keyed by
    /// the single-bit mask, the entry removed when the count reaches zero, so a
    /// present key ≡ a currently-held control (a sparse map, deterministic order).
    consumed: BTreeMap<u32, u32>,
    /// Per-control-bit take count for controls *also* passed to the agent
    /// (`PassToAgent` set). Same single-bit-mask keying and remove-at-zero rule.
    passed_on: BTreeMap<u32, u32>,
}

/// A single agent session: login bookkeeping plus one simulator circuit.
///
/// This is a pure state machine. Feed it bytes and the current [`Instant`] via
/// the `handle_*` methods; drain datagrams, timeouts, and events via the
/// `poll_*` methods. It performs no I/O and never reads a clock.
#[derive(Debug)]
pub struct Session {
    /// The login parameters.
    login: LoginParams,
    /// The XML-RPC method name for the login call when a redirect
    /// (`login = "indeterminate"`) re-armed it with a `next_method` other
    /// than the standard `login_to_simulator`. `None` until then.
    login_method: Option<String>,
    /// The current lifecycle state.
    state: SessionState,
    /// The active (root) circuit, once login has succeeded.
    circuit: Option<Circuit>,
    /// Child-agent circuits to neighbouring regions, keyed by simulator address.
    /// Opened from `EnableSimulator` so a neighbour already holds the agent's
    /// presence when the avatar crosses the border (promoted to root on
    /// `CrossedRegion`).
    children: BTreeMap<SocketAddr, Circuit>,
    /// The capability-seed URL for each child region (from the CAPS
    /// `EstablishAgentCommunication` event), keyed by simulator address; used as
    /// the new seed when a child is promoted to root.
    child_seeds: BTreeMap<SocketAddr, url::Url>,
    /// Circuits to regions the agent is no longer in, keyed by simulator
    /// address: the regions a distant teleport left behind, and neighbours
    /// retired by `DisableSimulator` or an abandoned teleport transfer. The
    /// reference viewer never tears a circuit down when it drops a region,
    /// not even on `DisableSimulator` (its `disableCircuit` finds no circuit
    /// code on the viewer side), so it goes on acking, answering pings and
    /// pinging. When this session dropped the circuit instead, a teleport back
    /// to the region about a minute later arrived (on aditi) with the
    /// capabilities of the first visit revoked, and the region answered no
    /// further teleport request; aditi sends the region left behind a
    /// `DisableSimulator` about 50 s after the agent goes. These are kept at
    /// the transport level only — acks, pings, resends — and reused by a later
    /// circuit to the same simulator. One is dropped only when its pings go
    /// unanswered for [`DEPARTED_CIRCUIT_TIMEOUT`], as the reference viewer
    /// drops a circuit.
    departed: BTreeMap<SocketAddr, DepartedCircuit>,
    /// A monotonic counter for minting a fresh [`CircuitId`] each time a circuit
    /// instance is established (never zero — zero is the "no circuit" sentinel).
    next_circuit_id: u64,
    /// The draw distance (metres) advertised in keep-alive `AgentUpdate`s.
    draw_distance: Distance,
    /// The `AU_FLAGS_*` byte keep-alive `AgentUpdate`s carry: whether they ask
    /// the simulator to hide the group title ([`Session::set_hide_title`]).
    agent_flags: u8,
    /// The agent control flags advertised in keep-alive `AgentUpdate`s; the
    /// simulator moves the agent accordingly.
    controls: ControlFlags,
    /// The desired bandwidth throttle (`AgentThrottle`), once the application
    /// has set one. Persisted so it can be re-sent on every region change (a new
    /// root circuit starts with the simulator's defaults until re-told).
    throttle: Option<Throttle>,
    /// The agent's body rotation (facing) sent in `AgentUpdate`s.
    body_rotation: Rotation,
    /// The agent's head rotation sent in `AgentUpdate`s.
    head_rotation: Rotation,
    /// The agent's camera viewpoint advertised in keep-alive `AgentUpdate`s on
    /// the root *and* every child circuit. Drives the simulator's interest list,
    /// so it follows where the agent looks rather than the region origin.
    /// Defaults to [`Camera::region_center`] until a client calls
    /// [`Session::set_camera`].
    camera: Camera,
    /// Where the agent is in an object-sit sequence (request → response →
    /// seated). Drives whether an incoming `AvatarSitResponse` is one the
    /// session asked for, and records the seat object once sat.
    sit: SitState,
    /// Where the session is in a teleport / region-handover sequence (between
    /// sending a `TeleportLocationRequest` and the next region's
    /// `RegionHandshake`).
    teleport: TeleportPhase,
    /// Until when a `TeleportStart` that arrives outside a teleport is taken as
    /// a straggler of the teleport that just ended, not as one the grid
    /// started (see [`LATE_TELEPORT_START_WINDOW`]). Set by a `TeleportFailed`
    /// or a cancel that ends a teleport whose start had not arrived; `None`
    /// when none has.
    late_teleport_start_until: Option<Instant>,
    /// The last teleport refused over UDP, while its `TeleportFinish` could
    /// still be behind the refusal on the event queue.
    refused_teleport: Option<RefusedTeleport>,
    /// Cancels whose answers may still arrive, so that one does not end the
    /// teleport requested after it.
    unanswered_cancels: Option<UnansweredCancels>,
    /// A teleport handover in flight whose destination has not yet confirmed (see
    /// [`PendingHandover`]). `Some` only between sending the destination's
    /// `CompleteAgentMovement` and its `AgentMovementComplete`; the source region
    /// stays live throughout, so a timeout/cancel leaves the agent in place.
    pending_handover: Option<PendingHandover>,
    /// The script-permission registry: what the agent has answered each script
    /// (a grant or an explicit deny), keyed by the holding `(object, item)`
    /// pair; a never-asked script is simply absent. Written by
    /// [`Session::answer_script_permissions`], cleared on revoke and the
    /// region-leave signals (a real teleport drops in-world entries, a circuit
    /// retiring drops that circuit's, an object going away drops its). The
    /// simulator stays authoritative; this is an API-convenience mirror, not a
    /// security boundary. Read via [`Session::granted_permissions`] /
    /// [`Session::script_permission_status`] / [`Session::script_grants`].
    script_grants: BTreeMap<ScriptHolder, ScriptGrant>,
    /// The session-global taken-controls tracker: which movement controls scripts
    /// are currently holding (per-bit counts split by `PassToAgent`). Folded from
    /// the inbound `ScriptControlChange` (a `Take` increments, a `Release`
    /// decrements), cleared wholesale by [`Session::release_script_controls`].
    /// Not attributable to a holder (`ScriptControlChange` carries no object id)
    /// and not reset on a region change — the viewer keeps it across teleport.
    /// Read via [`Session::script_controls`]. The simulator stays authoritative;
    /// this is an API-convenience mirror.
    taken_controls: TakenControls,
    /// The buddy-list cache: every current friend keyed by id, with the
    /// friendship rights in both directions. Seeded from the login buddy list
    /// (`FriendList`) and kept live — a friendship formed mid-session is added
    /// the moment it forms (we accepted via [`Session::accept_friendship`], or
    /// they accepted our offer via an inbound `FriendshipAccepted` IM), a
    /// `ChangeUserRights` updates the cached rights, and a terminated friendship
    /// drops the entry. Grid-level: it survives teleport, cleared only by a
    /// relogin through the constructor. The simulator stays authoritative; this
    /// is an API-convenience read model. Read via [`Session::friends`] /
    /// [`Session::friend`].
    friends: BTreeMap<FriendKey, Friend>,
    /// The set of friends currently known to be online. The **sole** source of
    /// presence truth (a friend is online iff present here), fed only by the
    /// authoritative `OnlineNotification` / `OfflineNotification` signals (and a
    /// terminated friendship removal) — never inferred from buddy-list or IM
    /// traffic, so an IM just after a peer goes offline cannot re-mark them
    /// online. Starts empty at login (the buddy list carries rights, not
    /// presence) and is grid-level like [`friends`](Self::friends). Read via
    /// [`Session::is_online`] / [`Session::online_friends`]. Absence is "offline
    /// or not visible", never provably offline (a friend who does not grant us
    /// `CAN_SEE_ONLINE` never generates a notification).
    online: BTreeSet<FriendKey>,
    /// The agent's mute (block) list, mirrored from the list the simulator
    /// serves ([`Event::MuteList`](crate::Event::MuteList)) and from the mutes
    /// this session sends ([`Session::mute`] / [`Session::unmute`]), so a
    /// locally-issued block takes effect without waiting for a re-request.
    ///
    /// Empty until the list is fetched — the simulator volunteers it only in
    /// answer to a [`Session::request_mute_list`], so a consumer that never
    /// asks blocks nothing. Grid-level like the buddy cache: it survives
    /// teleport / region handover, cleared only by a relogin through the
    /// constructor. Read via [`Session::mutes`].
    mutes: MuteList,
    /// The chat-session registry: one entry per open IM session (1:1 direct,
    /// group, or ad-hoc conference), keyed by the typed [`ChatSessionKind`] (which
    /// *is* the canonical session id, keeping the three id spaces disjoint). Each
    /// value mirrors that session's mutable state. Opened lazily on the first
    /// inbound *or* outbound traffic for a session and removed on an explicit
    /// `SessionLeave` (1:1 has no leave, so it persists to logout). Grid-level
    /// like the buddy cache: it survives teleport / region handover, cleared only
    /// by a relogin through the constructor. The simulator stays authoritative;
    /// this is an API-convenience read model. Read via [`Session::chat_sessions`].
    chat_sessions: BTreeMap<ChatSessionKind, ChatSession>,
    /// The groups the agent is in, as the grid last listed them
    /// (`AgentGroupDataUpdate`, either road) and as joins, leaves and drops
    /// since then changed them. A session message names its group only by id
    /// — Second Life sends group chat with `from_group` clear — so this is
    /// what tells a group session from a conference, as the reference's
    /// `gAgent.isInGroup` does.
    member_groups: BTreeSet<sl_types::key::GroupKey>,
    /// The current region's capability-seed URL (from login or a teleport), for
    /// the driver to fetch the CAPS map and event queue.
    seed_capability: Option<url::Url>,
    /// Whether the initial-login `CompleteAgentMovement` has been **deferred** until
    /// the region's capabilities are fetched. `true` from login until
    /// [`Session::notify_capabilities_ready`] releases it; `false` otherwise (once
    /// sent, or when it was not deferred — a teleport handover sends it immediately).
    ///
    /// The simulator gates object streaming — including an animesh's one-shot
    /// `ObjectAnimation` — on `CompleteAgentMovement`, and only streams
    /// `ObjectAnimation` to a viewer that advertised the `ObjectAnimation`
    /// capability. Sending `CompleteAgentMovement` only after the seed-caps request
    /// (which advertises it) is processed ensures the sim knows we support animesh
    /// before it streams the scene. The driver releases it after its caps fetch
    /// settles — on success *and* failure (a failed fetch proceeds into a degraded,
    /// capless session, the pre-existing behaviour), the fetch itself bounded by the
    /// driver's HTTP timeout — so no session-side timer is needed.
    pending_complete_movement: bool,
    /// The agent-appearance (server-side "Sunshine" bake) service base URL, from
    /// the `agent_appearance_service` login field. Server-baked avatar textures are
    /// fetched from here (`<url>texture/<avatar>/<slot>/<uuid>`), not by UUID from
    /// the `GetTexture` CDN. `None` on a grid without central baking (OpenSim).
    agent_appearance_service: Option<url::Url>,
    /// The grid's map-tile server base URL, from the `map-server-url` login
    /// field. World-map tiles are fetched from here as
    /// `<url>map-<zoom>-<x>-<y>-objects.jpg`. `None` when the grid does not
    /// announce one.
    map_server_url: Option<url::Url>,
    /// The OpenID endpoint from the `openid_url` login field, POSTed
    /// [`openid_token`](Self::openid_token) to mint the grid's web-session
    /// cookie. `None` off Second Life (OpenSim omits it).
    openid_url: Option<url::Url>,
    /// The one-time token from the `openid_token` login field, POSTed to
    /// [`openid_url`](Self::openid_url). `None` off Second Life.
    openid_token: Option<String>,
    /// Account-level facts from the login response (home, maturity, group limit,
    /// Library roots), or `None` before login.
    login_account: Option<LoginAccount>,
    /// The whole parsed login response, or `None` before login — every section
    /// a grid sent, including the ones nothing above extracts.
    login_success: Option<Box<sl_wire::LoginSuccess>>,
    /// The account's secure session id from the login response, used to predict
    /// a legacy asset upload's stored id (`combine(transaction_id,
    /// secure_session_id)` — see [`sl_wire::combine_uuids`]). Nil before login.
    secure_session_id: Uuid,
    /// The current region's economy helper base (`OpenSimExtras`
    /// `currency-base-uri`), as its last `SimulatorFeatures` said; it wins
    /// over the grid's in [`Session::economy_request`].
    region_currency_base: Option<url::Url>,
    /// Every asset stream in flight: the inbound `Xfer` downloads and legacy
    /// UDP texture / Transfer downloads, the outbound `Xfer` uploads, the
    /// upload offers and inventory saves waiting to be picked up, the
    /// task-inventory claims waiting on a reply, and the two id counters that
    /// address them. Each store is insert-on-request and remove-on-completion,
    /// and each is swept for what has stalled by
    /// [`Session::expire_asset_transfers`].
    transfers: Transfers,
    /// Everything the session mirrors about the regions it is streaming, keyed
    /// by the circuit instance it belongs to: the scene-graph object cache, the
    /// terrain patches, each region's handle and raw `RegionFlags`, its parcels,
    /// its last time dilation, the agent's own avatar id there, the outstanding
    /// linkset-root re-asks, and which circuit each object's script request
    /// arrived on.
    ///
    /// Per circuit rather than per region because a region-local id is unique
    /// only within one simulator instance: a reconnect to the same address mints
    /// a fresh circuit, whose objects never alias the old ones. A circuit's
    /// share is dropped when it goes away (`DisableSimulator`, teleport
    /// handover, relogin) by [`WorldCache::forget_circuit`], and the whole cache
    /// by [`WorldCache::reset`] on a world-resetting teleport or a fresh login.
    world: WorldCache,
    /// The held inventory model: the agent's own inventory tree and the read-only
    /// Library tree, each owning its folder/item stores, per-folder fetch state,
    /// and a parent→children index, plus the inventory roots and the async
    /// `CallbackID` counter. Seeded from the login skeleton
    /// ([`Event::InventorySkeleton`]), grown by folder-contents fetches
    /// ([`Event::InventoryDescendents`], both UDP and CAPS) and the simulator's
    /// [`Event::InventoryBulkUpdate`] pushes, and kept current by the agent's own
    /// mutations. See [`Session::inventory_folder`].
    inventory: Inventory,
    /// The folder creates sent through AIS3 whose answer has not come back,
    /// oldest first: the id the caller asked for, the parent and the name.
    /// Second Life's AIS3 mints a new folder's id itself (an id the request
    /// names is ignored), so an answer is matched to its request by parent and
    /// name, and [`Event::InventoryFolderCreated`] names both ids.
    pending_folder_creates:
        std::collections::VecDeque<(crate::InventoryFolderKey, crate::InventoryFolderKey, String)>,
    /// Whether the automatic background inventory crawl is enabled. Off by
    /// default so a consumer that never reads inventory (e.g. a survey bot) issues
    /// no folder fetches; the explicit pull paths work regardless. Toggled by
    /// [`Session::set_background_inventory_fetch`] and consulted by
    /// [`Session::next_inventory_fetch_batch`].
    background_inventory_fetch: bool,
    /// Whether a joined group / conference session's server-side chat backlog
    /// is fetched automatically (`ChatSessionRequest` `fetch history`).
    /// [`Enabled`](ServerHistoryFetch::Enabled) by default, matching the
    /// reference viewer's `FetchGroupChatHistory` setting — unlike the opt-in
    /// inventory crawl, seeing what was said before you were listening is the
    /// expected chat experience. Toggled by
    /// [`Session::set_fetch_server_chat_history`] and consulted by
    /// [`Session::next_server_history_fetches`]; the explicit
    /// [`Command::FetchSessionHistory`](crate::Command::FetchSessionHistory)
    /// works regardless.
    fetch_server_chat_history: ServerHistoryFetch,
    /// Pending high-level events for the driver.
    events: VecDeque<Event>,
    /// What every `RegionHandshakeReply` tells the simulator about this
    /// client's object cache ([`Session::set_region_handshake_reply_flags`]).
    handshake_reply_flags: RegionHandshakeReplyFlags,
    /// The interest-list mode last asked for or answered
    /// ([`Session::interest_list_mode`]).
    interest_list_mode: sl_wire::InterestListMode,
    /// The agent's stored preferences as far as the grid has stated them: the
    /// login response's maturity preference, then the full set of the last
    /// `AgentPreferences` reply; never Second Life's `AgentStateUpdate` push
    /// ([`Session::answer_agent_preferences_request`]).
    agent_preferences: Option<sl_wire::AgentPreferences>,
    /// Where the simulator last said it placed the agent (the latest
    /// `AgentMovementComplete`, at login, a crossing or a teleport's arrival):
    /// the agent's position until its own avatar object arrives on the new root
    /// circuit ([`Session::own_region_position`]).
    arrival_position: Option<Vector>,
    /// Whether protocol diagnostics are collected. Off by default so the
    /// silent-drop sites cost nothing (no raw-byte capture, no queueing) on the
    /// normal path. Toggled by [`Session::set_diagnostics`].
    diagnostics_enabled: bool,
    /// Pending [`Diagnostic`]s for the driver, populated only while
    /// `diagnostics_enabled`. Drained by [`Session::poll_diagnostic`].
    diagnostics: VecDeque<Diagnostic>,
    /// What the session is doing to its circuits to measure the simulator
    /// ([`Session::probe_circuits`]). [`CircuitProbe::Off`] on every normal
    /// session.
    circuit_probe: CircuitProbe,
    /// How long a logout waits for its `LogoutReply` before the session
    /// closes on its own ([`Session::set_logout_timeout`]);
    /// [`LOGOUT_TIMEOUT`] unless set.
    logout_timeout: Duration,
    /// The avatars whose profile is being read over `AgentProfile`, so that a
    /// second read of one is not sent while the first is out
    /// ([`Session::begin_profile_read`]).
    profile_reads: std::collections::BTreeSet<AgentKey>,
    /// The profiles `AgentProfile` answered without `online`, kept until the
    /// UDP `AvatarPropertiesReply` sent for it says whether the avatar is
    /// online.
    profiles_awaiting_presence: std::collections::BTreeMap<AgentKey, crate::AvatarProperties>,
    /// When the region's `AvatarRenderInfo` is next asked and told, and what
    /// it is told ([`Session::next_avatar_render_info`]).
    avatar_render_info: render_info::RenderInfoSchedule,
}

mod caps_event;
mod chat_session;
mod circuit;
pub(crate) mod conversions;
pub use render_info::AvatarRenderInfoDue;
mod inventory;
mod inventory_cache;
mod legacy_preset;
mod methods;
mod profile_caps;
mod render_info;
mod transfers;
mod world_cache;

use self::chat_session::{ChatSession, ServerHistoryFetch, ServerHistoryState, TYPING_TIMEOUT};
use self::inventory::Inventory;
use self::transfers::Transfers;
use self::world_cache::WorldCache;
pub use chat_session::{
    ChatLifecycleView, ChatSessionAgentUpdate, ChatSessionInfo, ChatSessionKind,
    ChatSessionLifecycle, ChatSessionReply, ChatSessionRequestPurpose, FriendPresence,
    InviteChannel, MessageCursor, NearbyHistoryLine, PendingInvite, ServerHistoryMessage,
    SessionMessage, SessionTransition, SessionVoiceFailure, SessionVoiceRequest, VoiceChannelInfo,
    VoiceChannelState,
};
pub use inventory::{FolderState, InventoryOwner, ItemFetchRequest};
pub use inventory_cache::INVENTORY_CACHE_VERSION;
pub use legacy_preset::{
    LEGACY_DAY_SKY_FRAME_PREFIX, LEGACY_DAY_WATER_FRAME_PREFIX, LEGACY_DAY_WATER_PRESET,
    LegacyDayCycleError, LegacyPresetError, legacy_day_cycle_from_bytes, legacy_preset_from_bytes,
    legacy_preset_name, sky_settings_from_legacy_preset, water_settings_from_legacy_preset,
};

pub(crate) use chat_session::SERVER_HISTORY_CAP;
pub use conversions::{
    CrossedRegionInfo, STANDARD_REGION_SIZE_METRES, TELEPORT_FINISH_LOCATION_ID,
    TELEPORT_FINISH_LOCATION_ID_SECOND_LIFE, TeleportFinishInfo, agent_drop_group_to_llsd,
    agent_list_updates_to_llsd, agent_state_update_to_llsd, ais_category_children_reply_to_llsd,
    ais_category_links_reply_to_llsd, ais_inventory_update_to_llsd, ais_item_reply_to_llsd,
    ais_item_update_body, ais_mutation_reply_to_llsd, build_environment_update_request,
    build_map_block_batch_reply, build_map_block_reply, build_map_item_reply,
    build_map_layer_reply, bulk_update_inventory_to_llsd, chat_session_agent_params_from_llsd,
    chat_session_agents_body, chat_session_call_body, chat_session_call_reply_to_llsd,
    chat_session_p2p_peer_from_llsd, chat_session_request_body, chat_session_request_from_llsd,
    chat_session_roster_to_llsd, chat_session_start_p2p_voice_body,
    chat_session_voice_server_type_from_llsd, chatterbox_invitation_to_llsd,
    chatterbox_session_event_reply_to_llsd, chatterbox_session_start_reply_to_llsd,
    cof_version_increment_to_llsd, copy_inventory_from_notecard_body, created_category_to_llsd,
    crossed_region_to_caps_llsd, day_cycle_from_asset, dir_land_reply_to_caps_llsd,
    display_name_update_to_llsd, enable_simulator_to_caps_llsd, environment_asset_from_bytes,
    environment_asset_to_bytes, environment_cap_url, environment_reply_needs_refetch,
    environment_to_llsd, establish_agent_communication_to_llsd, fetch_inventory_items_to_llsd,
    friendship_answer_url, group_ban_request_body, group_bans_url, group_invite_response_body,
    group_members_to_caps_llsd, group_memberships_to_caps_llsd, inventory_descendents_to_llsd,
    land_products_body, land_stat_reply_to_caps_llsd, nav_mesh_status_to_llsd,
    offline_messages_to_llsd, open_region_info_to_llsd, parcel_info_to_llsd,
    parcel_object_owners_to_caps_llsd, places_reply_to_caps_llsd, required_voice_version_to_llsd,
    server_appearance_update_to_llsd, session_history_to_llsd, set_display_name_reply_to_llsd,
    sim_console_response_to_llsd, sky_settings_from_asset, sky_with_blended_values,
    sky_with_pushed_values, teleport_failed_to_caps_llsd, teleport_finish_to_llsd,
    update_inventory_item_message, voice_channel_info_to_llsd, water_settings_from_asset,
    water_with_blended_values, water_with_pushed_values, windlight_refresh_to_llsd,
};
pub(crate) use conversions::{
    ZERO_VECTOR, build_task_inventory, environment_update_from_llsd, full_update_block,
    inheriting_environment_to_llsd, instant_message, llsd_map, object_transform_from_wire,
    parcel_properties_to_llsd, parcel_properties_to_wire, parse_copy_inventory_from_notecard,
    region_handshake_message, shape_from_object_shape_block, unpack_uuids,
};
#[cfg(test)]
pub(crate) use profile_caps::agent_profile_events;
pub use profile_caps::{
    agent_profile_notes_body, agent_profile_put_body, agent_profile_url,
    parse_profile_image_upload_body, parse_search_stat_request_body, parse_set_display_name_body,
    profile_image_upload_body, profile_image_upload_outcome, search_stat_answer_body,
    search_stat_request_body, set_display_name_body, stamp_search_stat_answer,
};
