//! The driver-facing `Session` API: login, UDP/CAPS dispatch, and command methods.

use super::caps_event::CapsEvent;
use super::chat_session::VoiceRequestState;
use super::circuit::{AU_FLAGS_HIDE_TITLE, EMPTY_BINARY_BUCKET, ParcelBuyTerms};
use super::conversions::{
    EnvironmentReply, OutgoingIm, ZERO_VECTOR, active_group, agent_drop_group_from_llsd,
    agent_list_updates_from_llsd, agent_state_preferences_from_llsd, agent_state_update_from_llsd,
    ais_folder_listing_from_llsd, ais_inventory_update_from_llsd, ais_updated_category_versions,
    avatar_animations, avatar_appearance, avatar_group, avatar_interests, avatar_names,
    avatar_picker_result, avatar_properties, benefits_of, bulk_update_folder,
    bulk_update_inventory_from_llsd, bulk_update_item, chat_message, chat_session_roster_from_llsd,
    chatterbox_invitation_from_llsd, chatterbox_session_event_reply_from_llsd,
    chatterbox_session_start_reply_from_llsd, classified_info, cof_version_increment_from_llsd,
    created_category_from_llsd, crossed_region_from_caps_llsd, dir_land_reply_from_caps_llsd,
    display_name_update_from_llsd, economy_data, enable_simulator_from_caps_llsd,
    environment_reply_from_llsd, establish_agent_communication_from_llsd,
    estate_access_from_params, estate_info_from_params, fetch_inventory_items_from_llsd,
    force_close_chatterbox_session_from_llsd, friend, grid_coordinates_from_handle,
    group_account_details, group_account_summary, group_account_transactions,
    group_active_proposal_item, group_bans_from_caps_llsd, group_member,
    group_members_from_caps_llsd, group_membership, group_memberships_from_caps_llsd, group_names,
    group_notice, group_profile, group_role, group_title, group_vote_history_item, index_into,
    instant_message, inventory_descendents_from_llsd, inventory_folder, inventory_item,
    inventory_item_from_create, inventory_item_from_fetch_reply, inventory_offer_bucket,
    land_products_from_llsd, land_stat_reply_from_caps_llsd, map_block_batch, map_item, map_layer,
    map_region_info, money_balance, nav_mesh_status_from_llsd, neighbor_info,
    object_from_full_update, object_properties, offline_messages_from_llsd,
    open_region_info_from_llsd, pack_uuids, packages_of, parcel_info, parcel_info_from_llsd,
    parcel_object_owners_from_caps_llsd, parse_lure_region_handle, parse_mute_list,
    parse_task_inventory, parse_uuid_string, pick_info, places_reply_from_caps_llsd,
    region_identity, region_limits, remove_inventory_objects_from_llsd,
    required_voice_version_from_llsd, script_dialog, script_permission_request,
    script_running_from_caps_llsd, server_appearance_update_from_llsd, session_history_from_llsd,
    set_display_name_reply_from_llsd, sim_console_response_from_llsd, skeleton_folder,
    teleport_failed_from_caps_llsd, teleport_finish_from_llsd, trimmed_string,
    voice_channel_info_from_llsd, windlight_refresh_from_llsd,
};
use super::inventory::{DescendentsFold, DescendentsReply};
use super::transfers::Transfers;
use super::world_cache::WorldCache;
use super::{
    AGENT_UPDATE_INTERVAL, ASSET_TRANSFER_TIMEOUT, ArrivalPose, ChatLifecycleView, ChatSession,
    ChatSessionInfo, ChatSessionKind, ChatSessionLifecycle, ChatSessionReply,
    ChatSessionRequestPurpose, Circuit, CircuitRole, DEFAULT_DRAW_DISTANCE,
    DEPARTED_CIRCUIT_TIMEOUT, DepartedCircuit, FolderState, FriendPresence, GrantStatus,
    HolderKind, IDENTITY_ROTATION, INVENTORY_FETCH_MAX_ATTEMPTS, INVENTORY_SAVE_TIMEOUT, Inventory,
    InventoryOwner, ItemFetchRequest, LATE_TELEPORT_START_WINDOW, LOGOUT_TIMEOUT,
    MAX_XFER_DOWNLOAD_BYTES, MessageCursor, OfferedUpload, PARENT_REQUEST_WARN_ATTEMPTS,
    PendingHandover, PendingInventorySave, PendingInvite, RefusedTeleport, SIT_REFUSAL_ALERTS,
    SIT_REFUSAL_TEXTS, SIT_TIMEOUT, ScriptGrant, ScriptHolder, ServerHistoryFetch,
    ServerHistoryMessage, ServerHistoryState, Session, SessionMessage, SessionState,
    SessionTransition, SessionVoiceFailure, SessionVoiceRequest, SitState,
    TELEPORT_CANCELLED_ALERT, TELEPORT_TIMEOUT, TEXTURE_DOWNLOAD_MAX_ATTEMPTS,
    TEXTURE_DOWNLOAD_STALL_TIMEOUT, TYPING_TIMEOUT, TakenControls, TeleportFailedVia,
    TeleportPhase, TextureDownload, TransferDownload, TransferProgress, TransferPurpose,
    UnansweredCancels, VoiceChannelInfo, XFER_OFFER_TIMEOUT, XFER_REFUSED_RESULT,
    XFER_STALL_TIMEOUT, XFER_TIMEOUT_RESULT, XferDownload, XferPurpose, XferUpload, deadline,
    merge_deadline,
};
use crate::GroupRoleKey;
use crate::ObjectPhysicsData;
use crate::asset_keys::{AnimationKey, AssetKey};
use crate::bookkeeping_ids::{
    GroupRequestId, ImSessionId, InventoryCallbackId, InvoiceId, LureId, PingId, QueryId,
    TransactionId, TransferId, XferId,
};
use crate::error::Error;
use crate::link::{PING_INTERVAL, ReliableSeverity};
use crate::mute::MuteList;
use crate::neighbour_caps::ObjectRegion;
use crate::scoped_id::{CircuitId, ScopedObjectId, ScopedParcelId};
use crate::terrain;
use crate::types::EventId;
use crate::types::{
    AlertInfo, Arrival, AssetType, AttachmentMode, AttachmentPoint, AvatarClassified, AvatarPick,
    AvatarPickerResult, Camera, ChatAudible, ChatType, Child, CircuitProbe, ClassifiedCategory,
    ClassifiedQueryFlags, ClassifiedUpdate, ClickAction, CoarseLocation, CreateGroupParams,
    DeRezDestination, DetachOrder, Diagnostic, DirClassifiedResult, DirEventResult, DirFindFlags,
    DirGroupResult, DirLandResult, DirPeopleResult, DirPlaceResult, DirectoryVisibility,
    DisconnectReason, ESTATE_ACCESS_NO_REPLY, EjectAction, EstateAccessDelta, EstateAccessScope,
    EstateCovenant, EstateInfoUpdate, Event, EventInfo, FeatureDisabled, FolderInfo, FolderType,
    FollowCamProperty, FollowCamPropertyValue, FreezeAction, Friend, FriendRights, GenericMessage,
    GenericStreamingMessage, GestureActivation, GodKickAction, GodKickTarget, GodRegionUpdate,
    GroupNoticeAttachment, GroupNoticeKey, GroupRoleEdit, GroupRoleMember, GroupRoleMemberChange,
    ImDialog, ImageCodec, InterestsUpdate, InventoryCursor, InventoryFolder, InventoryItem,
    InventoryItemMove, InventoryOffer, ItemInfo, Kick, LandEdit, LandSearchType, LandStatItem,
    LandStatReportType, LandStatScore, LoadUrlRequest, LoginAccount, LoginHttpRequest, LoginParams,
    MapItemType, MapRequestFlags, Material, Maturity, MeanCollision, MeanCollisionType, MoneyPayee,
    MoneyTransactionType, MovementMode, MuteEntry, MuteFlags, MuteType, NeighborInfo,
    NeighborRetirement, NewInventoryItem, NewInventoryLink, NotecardRez, Object, ObjectBuyItem,
    ObjectExtraParams, ObjectFlagSettings, ObjectPlayingAnimation, ObjectPropertiesFamily,
    ObjectStreamBatch, ObjectStreamEntry, ObjectTransform, ObjectUpdateForm, ParcelAccessEntry,
    ParcelAccessFlags, ParcelAccessScope, ParcelCategory, ParcelDetails, ParcelInfo,
    ParcelListingFlags, ParcelMediaCommand, ParcelMediaUpdateInfo, ParcelObjectOwner,
    ParcelObjectOwnersPart, ParcelOverlayInfo, ParcelRect, ParcelReturnType, ParcelUpdate,
    PermissionField, PickKey, PickUpdate, PlacesResult, Postcard, PrimShape, PrimShapeParams,
    ProfileUpdate, ProposalVoteId, RegionDebugUpdate, RegionHandshakeReplyFlags, RegionInfoUpdate,
    RegionStats, RegionTerrainUpdate, RegionWind, Reliability, RestoreItem, RezAttachment,
    RezObjectParams, RezScriptParams, SaleType, ScriptControl, ScriptControlAction,
    ScriptControlsInfo, ScriptGrantInfo, ScriptLanguage, ScriptPermissionState,
    ScriptPermissionStatus, ScriptPermissions, ScriptTeleportFlags, ScriptTeleportRequest,
    ServerError, SimStatId, SimWideDeleteFlags, SimulatorTime, SoundFlags, SoundPreload,
    StartLocationSlot, SurfaceInfo, TaskInventoryKey, TaskInventoryReply, TelehubInfo,
    TeleportFlags, TerrainLayerBatch, TerrainLayerType, TerrainPatch, TerrainPatchHeader, Texture,
    TextureEntry, Throttle, TransferStatus, Transmit, UpdateGroupInfoParams, UserInfo,
    ViewerEffect, ViewerEffectData, ViewerEffectType, Wearable, WearableType, XferListing,
};
use sl_types::chat::ChatChannel;
use sl_types::key::{
    AgentKey, ClassifiedKey, ExperienceKey, FriendKey, GroupKey, InventoryFolderKey, InventoryKey,
    ObjectKey, OwnerKey, ParcelKey, TextureKey,
};
use sl_types::lsl::{Rotation, Vector};
use sl_types::map::{Distance, GridCoordinates, RegionCoordinates};
use sl_types::money::LindenAmount;
use sl_wire::{
    AbuseReport, AnyMessage, CircuitCode, ControlFlags, GLTF_MATERIAL_OVERRIDE_METHOD, Llsd,
    MessageId, ObjectMediaResponse, PacketFlags, ParcelVoiceInfo, ParsedDatagram, Permissions,
    Permissions5, Reader, RegionFlags, RegionHandle, RegionLocalObjectId, RegionLocalParcelId,
    SequenceNumber, VoiceAccountInfo, WireError, build_group_notice_bucket, build_login_request,
    ends_in_zero_run, message_name, parse_agent_preferences, parse_attachment_resources,
    parse_avatar_picker_search, parse_datagram, parse_display_names, parse_experience_ids,
    parse_experience_infos, parse_experience_permissions, parse_experience_query_reply,
    parse_experience_search_page, parse_get_object_cost, parse_get_object_physics_data,
    parse_gltf_material_override, parse_land_resource_detail, parse_land_resource_summary,
    parse_land_resources_reply, parse_lsl_syntax, parse_object_physics_properties,
    parse_region_experiences, parse_remote_parcel_answer, parse_resource_cost_selected,
    parse_simulator_features, parse_user_info_reply, zero_decode,
};
use sl_wire::{
    Direction, GlobalCoordinates, XFER_CHUNK_SIZE, XferPacketId, combine_uuids, decode_xfer_chunk,
    next_xfer_chunk,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// The maximum number of ids packed into a single `UUIDNameRequest` /
/// `UUIDGroupNameRequest`. Each id is 16 bytes; 80 keeps the datagram (plus its
/// header and block count) comfortably within a typical UDP MTU.
const UUID_NAMES_PER_REQUEST: usize = 80;

/// How many parents [`Session::own_region_position`] follows from the agent's
/// own avatar before giving up: a seated avatar's chain is one link deep, so
/// the bound only stops a malformed cycle in the object cache.
const MAX_PARENT_CHAIN: usize = 8;

/// The component-wise sum `a + b`.
fn add_vectors(a: &Vector, b: &Vector) -> Vector {
    Vector {
        x: a.x + b.x,
        y: a.y + b.y,
        z: a.z + b.z,
    }
}

/// `vector` rotated by the unit quaternion `rotation`, as the reference's
/// `LLVector3 * LLQuaternion` rotates a child's offset into its parent's frame:
/// `v + 2s(q × v) + 2q × (q × v)`, `q` the rotation's vector part.
fn rotate_vector(vector: &Vector, rotation: &Rotation) -> Vector {
    let cross = |[ax, ay, az]: [f32; 3], [bx, by, bz]: [f32; 3]| {
        [ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx]
    };
    let axis = [rotation.x, rotation.y, rotation.z];
    let v = [vector.x, vector.y, vector.z];
    let [tx, ty, tz] = cross(axis, v).map(|c| 2.0 * c);
    let [ux, uy, uz] = cross(axis, [tx, ty, tz]);
    Vector {
        x: vector.x + rotation.s * tx + ux,
        y: vector.y + rotation.s * ty + uy,
        z: vector.z + rotation.s * tz + uz,
    }
}

/// The maximum number of object ids packed into a single `ParcelReturnObjects` /
/// `ParcelDisableObjects`. Each id is 16 bytes, and the two messages carry a
/// second id list (the owners) besides, so this is half the name-request batch —
/// the same reasoning the reference viewer applies dynamically, filling a
/// message until `isSendFullFast` says it is full and starting another
/// (`LLFloaterTopObjects::returnObjects`).
const TASK_IDS_PER_REQUEST: usize = 40;

/// The largest asset (in bytes) a [`Session::save_inventory_asset`] inlines into
/// a single `AssetUploadRequest`; a larger asset sends an empty `AssetData` and
/// streams over `Xfer`. Kept at the `Xfer` chunk size so it comfortably fits one
/// reliable UDP packet alongside the message header.
const ASSET_UPLOAD_INLINE_LIMIT: usize = XFER_CHUNK_SIZE;

/// Whether the session outlived a phase of one timer tick
/// ([`Session::run_timeout`]).
///
/// Only two phases can end it — the link timeouts (inactivity, logout) and a
/// session-critical packet that exhausts its retransmissions. Everything else a
/// tick does runs whatever those found, so it is worth being explicit about
/// which is which.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Liveness {
    /// The session is still running; the tick continues.
    Alive,
    /// The session reached its terminal state in this phase; the rest of the
    /// tick has nothing left to act on.
    Ended,
}

/// Splits a slice of [`ScopedObjectId`]s into the single [`CircuitId`] they all
/// belong to and the bare region-local ids, ready for a batch request (which
/// targets one simulator). Returns `Ok(None)` for an empty slice (a no-op), or
/// [`Error::MixedCircuits`] if the ids are not all scoped to the same circuit.
fn split_scoped_object_ids(
    scoped: &[ScopedObjectId],
) -> Result<Option<(CircuitId, Vec<RegionLocalObjectId>)>, Error> {
    let Some(first) = scoped.first() else {
        return Ok(None);
    };
    let circuit = first.circuit;
    let mut ids = Vec::with_capacity(scoped.len());
    for entry in scoped {
        if entry.circuit != circuit {
            return Err(Error::MixedCircuits);
        }
        ids.push(entry.id);
    }
    Ok(Some((circuit, ids)))
}

/// Yields each set bit of `controls` as its own single-bit mask (e.g. `0b1010`
/// yields `0b10` then `0b1000`), low bit first. Used to fold a control bitfield
/// into the per-bit taken-controls counts without raw indexing (clippy-clean),
/// replacing the viewer's `for i in 0..TOTAL_CONTROLS { if controls & (1<<i) }`.
fn iter_bits(controls: ControlFlags) -> impl Iterator<Item = u32> {
    let mut remaining = controls.bits();
    core::iter::from_fn(move || {
        if remaining == 0 {
            return None;
        }
        let bit = remaining.isolate_lowest_one();
        remaining &= !bit;
        Some(bit)
    })
}

/// An [`ObjectStreamBatch`] being put together while its message is
/// processed: where in the event queue it belongs, and what it has named.
struct OpenObjectBatch {
    /// How many events were queued when the message arrived: the batch goes
    /// in ahead of everything the message itself queues.
    at: usize,
    /// The circuit the message came down, if it is one of the session's.
    circuit: Option<CircuitId>,
    /// Whether that is a child circuit.
    child: bool,
    /// The message's form.
    form: ObjectUpdateForm,
    /// The region the message is about.
    region_handle: RegionHandle,
    /// The objects named so far.
    entries: Vec<ObjectStreamEntry>,
}

impl OpenObjectBatch {
    /// Records that the message names `local_id`, and whether `session` holds
    /// that object now — so call it before the message's effect is applied.
    fn name(&mut self, session: &Session, local_id: RegionLocalObjectId) {
        let known = self
            .circuit
            .and_then(|circuit| session.world.objects_in(circuit))
            .is_some_and(|objects| objects.contains_key(&local_id));
        self.entries.push(ObjectStreamEntry {
            local_id,
            known,
            crc: None,
            cache_hit: None,
        });
    }

    /// Queues the batch, ahead of the events its message queued.
    fn close(self, session: &mut Session) {
        let event = Event::ObjectStreamBatch(Box::new(ObjectStreamBatch {
            region_handle: self.region_handle,
            child: self.child,
            form: self.form,
            entries: self.entries,
        }));
        let at = self.at.min(session.events.len());
        session.events.insert(at, event);
    }
}

impl Session {
    /// Creates a new session for the given login parameters.
    #[must_use]
    pub const fn new(login: LoginParams) -> Self {
        Self {
            login,
            login_method: None,
            state: SessionState::New,
            circuit: None,
            children: BTreeMap::new(),
            child_seeds: BTreeMap::new(),
            departed: BTreeMap::new(),
            next_circuit_id: 1,
            draw_distance: DEFAULT_DRAW_DISTANCE,
            agent_flags: 0,
            controls: ControlFlags::empty(),
            throttle: None,
            body_rotation: IDENTITY_ROTATION,
            head_rotation: IDENTITY_ROTATION,
            camera: Camera::region_center(),
            sit: SitState::NotSitting,
            teleport: TeleportPhase::Idle,
            late_teleport_start_until: None,
            refused_teleport: None,
            unanswered_cancels: None,
            pending_handover: None,
            script_grants: BTreeMap::new(),
            taken_controls: TakenControls {
                consumed: BTreeMap::new(),
                passed_on: BTreeMap::new(),
            },
            friends: BTreeMap::new(),
            online: BTreeSet::new(),
            mutes: MuteList::new(),
            chat_sessions: BTreeMap::new(),
            member_groups: BTreeSet::new(),
            seed_capability: None,
            pending_complete_movement: false,
            agent_appearance_service: None,
            map_server_url: None,
            openid_url: None,
            openid_token: None,
            login_account: None,
            login_success: None,
            secure_session_id: Uuid::nil(),
            region_currency_base: None,
            transfers: Transfers::new(),
            world: WorldCache::new(),
            inventory: Inventory::new(),
            background_inventory_fetch: false,
            fetch_server_chat_history: ServerHistoryFetch::Enabled,
            events: VecDeque::new(),
            handshake_reply_flags: RegionHandshakeReplyFlags::CLIENT_DEFAULT,
            interest_list_mode: sl_wire::InterestListMode::Default,
            agent_preferences: None,
            arrival_position: None,
            diagnostics_enabled: false,
            diagnostics: VecDeque::new(),
            circuit_probe: CircuitProbe::Off,
            logout_timeout: LOGOUT_TIMEOUT,
            profile_reads: std::collections::BTreeSet::new(),
            pending_folder_creates: std::collections::VecDeque::new(),
            profiles_awaiting_presence: std::collections::BTreeMap::new(),
            avatar_render_info: super::render_info::RenderInfoSchedule::new(),
        }
    }

    /// Sets what the session does to its circuits to measure the simulator at
    /// the other end — see [`CircuitProbe`]. Takes effect with the next
    /// datagram in either direction; going back to [`CircuitProbe::Off`]
    /// resumes normal service on whatever circuits the simulator has kept.
    ///
    /// The reports are [`Diagnostic::Datagram`]s, so they need
    /// [`Session::set_diagnostics`] as every diagnostic does.
    pub const fn probe_circuits(&mut self, probe: CircuitProbe) {
        self.circuit_probe = probe;
    }

    /// Sets how long a task-inventory request
    /// ([`fetch_task_inventory`](Self::fetch_task_inventory)) waits for its
    /// `ReplyTaskInventory` before the session stops expecting it and says so
    /// with [`Event::TaskInventoryUnanswered`].
    ///
    /// The default, 60 s, outlasts the reliable layer's worst-case
    /// retransmission window, so giving up never races a request still being
    /// resent. Shorten it only against a grid known to answer at once — a
    /// loopback test grid — where waiting out a minute for a reply that is
    /// deliberately never sent only costs time.
    pub const fn set_task_inventory_reply_grace(&mut self, grace: Duration) {
        self.transfers.task_reply_grace = grace;
    }

    /// Sets how long a logout ([`initiate_logout`](Self::initiate_logout))
    /// waits for the grid's `LogoutReply` before the session closes on its
    /// own, as it does when the reply never comes.
    ///
    /// The default is [`LOGOUT_TIMEOUT`]. OpenSim withholds the reply more
    /// often than not, so there every logout lasts this long. Shorten it only
    /// against a grid known to answer at once, a loopback test grid, where
    /// the wait for a reply that is deliberately never sent only costs time.
    pub const fn set_logout_timeout(&mut self, timeout: Duration) {
        self.logout_timeout = timeout;
    }

    /// Enables or disables protocol-diagnostic collection.
    ///
    /// Off by default. While enabled, the session records a [`Diagnostic`] (and
    /// emits `tracing` records) at the points where it would otherwise silently
    /// drop inbound data: undecodable datagrams, unhandled messages, and unknown
    /// or malformed CAPS events. Disabling clears any already-queued
    /// diagnostics. Drain them with [`Session::poll_diagnostic`].
    pub fn set_diagnostics(&mut self, enabled: bool) {
        self.diagnostics_enabled = enabled;
        if !enabled {
            self.diagnostics.clear();
        }
    }

    /// Sets the `Flags` every `RegionHandshakeReply` of this session carries
    /// — what it tells a simulator about its object cache
    /// ([`RegionHandshakeReplyFlags`]). Takes effect with the next handshake
    /// answered, so set it before the session connects.
    pub const fn set_region_handshake_reply_flags(&mut self, flags: RegionHandshakeReplyFlags) {
        self.handshake_reply_flags = flags;
    }

    /// The interest-list mode this session last asked for
    /// ([`Command::SetInterestListMode`](crate::Command::SetInterestListMode)) — what a driver asks again of every
    /// region the agent moves into, since each simulator starts from
    /// `default`.
    #[must_use]
    pub const fn interest_list_mode(&self) -> sl_wire::InterestListMode {
        self.interest_list_mode
    }

    /// Records the interest-list mode a driver is about to ask for.
    pub const fn set_interest_list_mode(&mut self, mode: sl_wire::InterestListMode) {
        self.interest_list_mode = mode;
    }

    /// Answers a [`Command::RequestAgentPreferences`](crate::Command::RequestAgentPreferences)
    /// from what the grid has stated, queueing an [`Event::AgentPreferences`]
    /// and returning `true` when the session holds anything; `false` leaves
    /// the asking to the driver, which POSTs to the `AgentPreferences`
    /// capability.
    ///
    /// Second Life refuses a POST that sets nothing (`400`, "Bad Request:
    /// InvalidArguments", aditi 2026-11-17), and the reference viewer never
    /// asks. Its login response states the maturity preference, so a read is
    /// answered with that alone until a change has been answered with the full
    /// set, and with that set afterwards. The preferences of its
    /// `AgentStateUpdate` push are not used: they are not the stored ones
    /// ([`Event::AgentStateUpdate`]). OpenSim states no preference at login
    /// and echoes an empty POST, so it is asked until it has answered once.
    pub fn answer_agent_preferences_request(&mut self) -> bool {
        let Some(preferences) = self.agent_preferences.clone() else {
            return false;
        };
        self.events
            .push_back(Event::AgentPreferences(Box::new(preferences)));
        true
    }

    /// The `Flags` this session's `RegionHandshakeReply`s carry.
    #[must_use]
    pub const fn region_handshake_reply_flags(&self) -> RegionHandshakeReplyFlags {
        self.handshake_reply_flags
    }

    /// Whether protocol-diagnostic collection is currently enabled.
    #[must_use]
    pub const fn diagnostics_enabled(&self) -> bool {
        self.diagnostics_enabled
    }

    /// The next pending [`Diagnostic`], if any. Always `None` unless diagnostics
    /// were enabled with [`Session::set_diagnostics`].
    pub fn poll_diagnostic(&mut self) -> Option<Diagnostic> {
        self.diagnostics.pop_front()
    }

    /// Queues `diagnostic` for the driver when diagnostics are enabled; a no-op
    /// otherwise (so the silent-drop sites stay free on the normal path).
    fn push_diagnostic(&mut self, diagnostic: Diagnostic) {
        if self.diagnostics_enabled {
            self.diagnostics.push_back(diagnostic);
        }
    }

    /// Records that a recognised CAPS event named `message` arrived but its LLSD
    /// body failed to parse into the expected shape, for a legacy decoder that
    /// reports no specific cause. Logs a warning and queues a
    /// [`Diagnostic::CapsDecodeFailed`] with no `reason`.
    fn caps_decode_failed(&mut self, message: &str) {
        tracing::warn!(event = message, "CAPS event body failed to parse");
        self.push_diagnostic(Diagnostic::CapsDecodeFailed {
            message: message.to_owned(),
            reason: None,
        });
    }

    /// Keeps `preferences`, the stored set of an `AgentPreferences` reply, for
    /// [`Session::answer_agent_preferences_request`], and surfaces it as an
    /// [`Event::AgentPreferences`].
    fn stated_agent_preferences(&mut self, preferences: sl_wire::AgentPreferences) {
        self.agent_preferences = Some(preferences.clone());
        self.events
            .push_back(Event::AgentPreferences(Box::new(preferences)));
    }

    /// Keeps `max_access_pref`, the maturity preference an
    /// `UpdateAgentInformation` reply that names nothing else states, in the
    /// held stored set and surfaces that set as an [`Event::AgentPreferences`].
    ///
    /// Only the preference changes: the reply names nothing else, so the rest
    /// of what an `AgentPreferences` reply stated stands. With nothing held
    /// (OpenSim before it has been asked) the event carries the preference
    /// alone and nothing is kept, so a later read still asks the grid for the
    /// whole set rather than being answered with one field of it.
    fn stated_maturity_preference(&mut self, max_access_pref: String) {
        let preferences = match self.agent_preferences.as_mut() {
            Some(held) => {
                held.max_access_pref = Some(max_access_pref);
                held.clone()
            }
            None => sl_wire::AgentPreferences {
                max_access_pref: Some(max_access_pref),
                ..sl_wire::AgentPreferences::default()
            },
        };
        self.events
            .push_back(Event::AgentPreferences(Box::new(preferences)));
    }

    /// Like [`caps_decode_failed`](Self::caps_decode_failed) but records the
    /// specific [`WireError`] that rejected the body (which field was missing or
    /// malformed), logging it loudly and carrying it in the diagnostic's
    /// `reason` so a drop can be debugged.
    fn caps_decode_error(&mut self, message: &str, error: &WireError) {
        tracing::warn!(
            event = message,
            error = %error,
            "CAPS event body failed to parse"
        );
        self.push_diagnostic(Diagnostic::CapsDecodeFailed {
            message: message.to_owned(),
            reason: Some(error.to_string()),
        });
    }

    /// Decodes a `PushExpEnvironment` parameter list and queues the resulting
    /// [`Event::ExperienceEnvironmentPush`]; `large` says which envelope it
    /// arrived in, for the diagnostic.
    ///
    /// A push that will not decode is **not** silently dropped and is **not**
    /// swallowed either: it comes back out as the raw
    /// [`Event::GenericMessage`] it arrived as, beside a warning naming the
    /// reason. A consumer that cannot render an environment it cannot parse can
    /// at least tell the user an experience tried to change their sky.
    fn push_environment_push(&mut self, invoice: Uuid, params: Vec<Vec<u8>>, large: bool) {
        let experience_id = ExperienceKey::from(invoice);
        match sl_wire::parse_environment_push(experience_id, &params) {
            Ok(push) => self
                .events
                .push_back(Event::ExperienceEnvironmentPush(Box::new(push))),
            Err(error) => {
                tracing::warn!(
                    error = %error,
                    experience = %experience_id,
                    "an experience environment push failed to parse; forwarding it raw"
                );
                let generic = GenericMessage {
                    method: sl_wire::PUSH_EXP_ENVIRONMENT_METHOD.to_owned(),
                    invoice: InvoiceId::from(invoice),
                    params,
                };
                self.events.push_back(if large {
                    Event::LargeGenericMessage(generic)
                } else {
                    Event::GenericMessage(generic)
                });
            }
        }
    }

    /// Decodes an `ExperienceEvent` parameter list and queues the resulting
    /// [`Event::ExperienceEvent`]; `large` says which envelope it arrived in.
    ///
    /// As with [`push_environment_push`](Self::push_environment_push), a report
    /// that will not decode comes back out as the raw envelope it arrived in
    /// rather than vanishing: this is the only record the agent gets of what an
    /// experience did to them, so an unparsable one is still worth surfacing.
    fn push_experience_event(&mut self, invoice: Uuid, params: Vec<Vec<u8>>, large: bool) {
        let experience_id = ExperienceKey::from(invoice);
        match sl_wire::parse_experience_event(experience_id, &params) {
            Ok(event) => self
                .events
                .push_back(Event::ExperienceEvent(Box::new(event))),
            Err(error) => {
                tracing::warn!(
                    error = %error,
                    experience = %experience_id,
                    "an experience event failed to parse; forwarding it raw"
                );
                let generic = GenericMessage {
                    method: sl_wire::EXPERIENCE_EVENT_METHOD.to_owned(),
                    invoice: InvoiceId::from(invoice),
                    params,
                };
                self.events.push_back(if large {
                    Event::LargeGenericMessage(generic)
                } else {
                    Event::GenericMessage(generic)
                });
            }
        }
    }

    /// Sets the draw distance (metres) advertised in keep-alive `AgentUpdate`s.
    /// A larger value makes the simulator enable more neighbouring regions
    /// (surfaced as [`Event::NeighborDiscovered`]). Takes effect on the next
    /// keep-alive, including for the current circuit.
    pub fn set_draw_distance(&mut self, draw_distance: Distance) {
        if let Some(circuit) = self.circuit.as_mut() {
            circuit.draw_distance = draw_distance.clone();
        }
        self.draw_distance = draw_distance;
    }

    /// Ask the simulator to hide (or show again) the agent's group title from
    /// everyone, through the hide-title flag of every `AgentUpdate` from now on
    /// (the reference's `RenderHideGroupTitle`). Second Life honours it;
    /// OpenSim ignores the flag.
    pub const fn set_hide_title(&mut self, hide: bool) {
        self.agent_flags = if hide {
            self.agent_flags | AU_FLAGS_HIDE_TITLE
        } else {
            self.agent_flags & !AU_FLAGS_HIDE_TITLE
        };
    }

    /// The `AU_FLAGS_*` byte every `AgentUpdate` carries.
    const fn agent_update_flags(&self) -> u8 {
        self.agent_flags
    }

    /// The current region's capability-seed URL, once login (or a teleport) has
    /// provided one. The driver POSTs this to obtain the capability map and the
    /// `EventQueueGet` URL. It changes on each region change.
    #[must_use]
    pub const fn seed_capability(&self) -> Option<&url::Url> {
        self.seed_capability.as_ref()
    }

    /// The agent-appearance (server-side "Sunshine" bake) service base URL from
    /// login, or `None` on a grid without central baking. Server-baked avatar
    /// textures are fetched from here (`<url>texture/<avatar>/<slot>/<uuid>`), not
    /// by UUID from the `GetTexture` CDN which rejects a baked id.
    #[must_use]
    pub const fn agent_appearance_service(&self) -> Option<&url::Url> {
        self.agent_appearance_service.as_ref()
    }

    /// The grid's map-tile server base URL from login, or `None` when the grid
    /// did not announce one. World-map tiles are fetched from here as
    /// `<url>map-<zoom>-<x>-<y>-objects.jpg` (zoom 1–8, tile-corner grid
    /// coordinates). A region's `SimulatorFeatures` may carry a fresher
    /// `map-server-url`; consumers should prefer that where present.
    #[must_use]
    pub const fn map_server_url(&self) -> Option<&url::Url> {
        self.map_server_url.as_ref()
    }

    /// The login service this session logged in through (after any login
    /// redirect): the grid's `get_grid_info` is read under it.
    #[must_use]
    pub const fn login_uri(&self) -> &url::Url {
        &self.login.login_uri
    }

    /// The OpenID endpoint from login (`openid_url`), or `None` off Second Life.
    /// The viewer POSTs [`openid_token`](Self::openid_token) here to mint the
    /// grid's web-session cookie, which it injects into the embedded browser so
    /// the in-viewer web surfaces open logged in.
    #[must_use]
    pub const fn openid_url(&self) -> Option<&url::Url> {
        self.openid_url.as_ref()
    }

    /// The one-time OpenID token from login (`openid_token`), POSTed to
    /// [`openid_url`](Self::openid_url). `None` off Second Life.
    #[must_use]
    pub fn openid_token(&self) -> Option<&str> {
        self.openid_token.as_deref()
    }

    /// The address of the root region's simulator, once a circuit is open.
    /// Events from that region's event queue are the ones
    /// [`handle_caps_event_from`](Self::handle_caps_event_from) takes as the
    /// root's.
    #[must_use]
    pub fn root_simulator(&self) -> Option<SocketAddr> {
        self.circuit.as_ref().map(|root| root.sim_addr)
    }

    /// The destination of the teleport handover in flight, and the seed
    /// capability its `TeleportFinish` named, once the finish has arrived and
    /// until the destination confirms the arrival. The reference viewer POSTs
    /// that seed (and so starts polling the destination's event queue) as soon
    /// as the finish arrives, right after `CompleteAgentMovement`, not when the
    /// arrival is confirmed. A driver does the same.
    #[must_use]
    pub fn handover_destination(&self) -> Option<(SocketAddr, &url::Url)> {
        let pending = self.pending_handover.as_ref()?;
        Some((pending.dest, pending.seed.as_ref()?))
    }

    /// Whether the session still holds the region whose simulator is at `sim`,
    /// the way the reference viewer holds a region in its world: the root, a
    /// neighbour with a child circuit, or a region left behind that has not
    /// yet sent `DisableSimulator`. A driver polls the event queue of every
    /// region held and stops polling one once this turns `false`, as the
    /// reference keeps an `LLEventPoll` for each region until the region is
    /// removed.
    #[must_use]
    pub fn holds_region(&self, sim: SocketAddr) -> bool {
        self.circuit
            .as_ref()
            .is_some_and(|root| root.sim_addr == sim)
            || self.children.contains_key(&sim)
            || self
                .departed
                .get(&sim)
                .is_some_and(|departed| !departed.disabled)
    }

    /// Feeds an event from the event queue of the region whose simulator is at
    /// `sim` into the session. Events from the root region's queue are taken
    /// exactly as [`handle_caps_event`](Self::handle_caps_event) takes them.
    /// The reference viewer polls every region's queue and dispatches each
    /// event with its region as the sender. The handlers that describe a
    /// region (`ParcelProperties`, `LandStatReply`, `ParcelObjectOwnersReply`)
    /// are about the root region here, so one of those from any other region
    /// is not applied. Every other event is taken whichever queue it came
    /// from.
    ///
    /// # Errors
    ///
    /// As [`handle_caps_event`](Self::handle_caps_event).
    pub fn handle_caps_event_from(
        &mut self,
        sim: SocketAddr,
        message: &str,
        body: &Llsd,
        now: Instant,
    ) -> Result<(), Error> {
        let from_root = self
            .circuit
            .as_ref()
            .is_some_and(|root| root.sim_addr == sim);
        if !from_root
            && matches!(
                CapsEvent::from_tag(message),
                Some(
                    CapsEvent::ParcelProperties
                        | CapsEvent::LandStatReply
                        | CapsEvent::ParcelObjectOwnersReply
                )
            )
        {
            tracing::debug!(
                event = message,
                %sim,
                "an event describing a region other than the agent's is not applied"
            );
            return Ok(());
        }
        if !from_root {
            tracing::trace!(event = message, %sim, "inbound CAPS event from a region other than the root");
        }
        self.handle_caps_event(message, body, now)
    }

    /// Feeds a parsed CAPS response into the session, surfacing any recognised
    /// payload. `message` is either an event-queue message name
    /// (`ParcelProperties`, `TeleportFinish` — things delivered over the event
    /// queue rather than UDP) or the name of the capability whose POST the
    /// driver performed on the client's behalf, standing in for "this is the
    /// answer to that request": [`CAP_FETCH_INVENTORY`](crate::CAP_FETCH_INVENTORY),
    /// say, for the LLSD response to a `FetchInventoryDescendents2` POST,
    /// surfaced as [`Event::InventoryDescendents`]. A tag the session does not
    /// handle is surfaced as [`Diagnostic::UnknownCapsEvent`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::Wire`] if a teleport-handover bootstrap packet fails to
    /// encode.
    pub fn handle_caps_event(
        &mut self,
        message: &str,
        body: &Llsd,
        now: Instant,
    ) -> Result<(), Error> {
        tracing::trace!(event = message, "inbound CAPS event");
        // The body too, on its own target — the CAPS counterpart of
        // `sl_proto::wire`, for "what did the grid send?" over HTTP.
        tracing::trace!(target: "sl_proto::caps_body", event = message, ?body, "CAPS event body");
        let Some(event) = CapsEvent::from_tag(message) else {
            tracing::trace!(event = message, ?body, "unhandled CAPS event");
            self.push_diagnostic(Diagnostic::UnknownCapsEvent {
                message: message.to_owned(),
            });
            return Ok(());
        };
        // Exhaustive, so a tag added to `CapsEvent` cannot be left unhandled
        // here: the one fall-through is the unknown tag ruled out above.
        match event {
            CapsEvent::ParcelProperties => {
                if let Some(parcel) = parcel_info_from_llsd(body) {
                    // The event queue rides the root region's circuit, so a CAPS
                    // parcel push describes the root region.
                    if let Some(circuit_id) = self.root_circuit_id() {
                        self.note_parcel(circuit_id, &parcel);
                    }
                    self.events
                        .push_back(Event::ParcelProperties(Box::new(parcel)));
                } else {
                    self.caps_decode_failed(message);
                }
            }
            CapsEvent::ExtEnvironment => match environment_reply_from_llsd(body) {
                // A reply from the region the agent has since left: its parcel
                // ids and its sky belong to that region, and taking it would
                // paint the old region's environment over the new one. The
                // reference drops it the same way (`recordEnvironment`); a reply
                // that names no region is kept, as it does.
                EnvironmentReply::Settings(environment)
                    if self.is_another_regions(environment.region_id) =>
                {
                    tracing::debug!(
                        region_id = %environment.region_id,
                        parcel_id = environment.parcel_id,
                        "an environment reply from a region the agent has left is ignored"
                    );
                }
                EnvironmentReply::Settings(environment) => {
                    self.events.push_back(Event::Environment(environment));
                }
                // Taken, with nothing to apply: the drivers follow such a reply
                // with a GET, so this is only what one that did not would see.
                EnvironmentReply::Accepted => {
                    tracing::debug!("an environment change was accepted without its settings");
                }
                EnvironmentReply::Refused(message) => {
                    self.events
                        .push_back(Event::EnvironmentChangeRefused { message });
                }
                EnvironmentReply::Malformed => self.caps_decode_failed(message),
            },
            // A task script's run state, answered over the event queue when the
            // region has one (OpenSim's default, and modern SL) in place of the
            // UDP `ScriptRunningReply`, in response to a `GetScriptRunning`.
            CapsEvent::ScriptRunningReply => {
                if let Some((object_id, item_id, running)) = script_running_from_caps_llsd(body) {
                    self.events.push_back(Event::ScriptRunning {
                        object_id,
                        item_id,
                        running,
                    });
                } else {
                    self.caps_decode_failed(message);
                }
            }
            // The region's top-scripts / top-colliders report. A simulator with
            // an event queue answers a `LandStatRequest` over it rather than
            // with the (`UDPDeprecated`) packet — and only this form carries the
            // `DataExtended` half, which is where the parcel, rez date, script
            // memory and URL count come from.
            CapsEvent::LandStatReply => {
                if let Some((report_type, request_flags, total_object_count, items)) =
                    land_stat_reply_from_caps_llsd(body)
                {
                    self.events.push_back(Event::LandStatReply {
                        report_type,
                        request_flags,
                        total_object_count,
                        items,
                    });
                } else {
                    self.caps_decode_failed(message);
                }
            }
            // The event-queue form of a land search's results: Second Life
            // answers a `DirLandQuery` here, never over UDP.
            CapsEvent::DirLandReply => match dir_land_reply_from_caps_llsd(body) {
                Ok(Some((query_id, results))) => {
                    self.events
                        .push_back(Event::DirLandReply { query_id, results });
                }
                Ok(None) => self.caps_decode_failed(message),
                Err(error) => self.caps_decode_error(message, &error),
            },
            // The event-queue form of a land holdings lookup: the message is
            // `UDPDeprecated`, and only this form carries each row's land
            // product.
            CapsEvent::PlacesReply => match places_reply_from_caps_llsd(body) {
                Ok(Some((query_id, transaction_id, results))) => {
                    self.events.push_back(Event::PlacesReply {
                        query_id,
                        transaction_id,
                        results,
                    });
                }
                Ok(None) => self.caps_decode_failed(message),
                Err(error) => self.caps_decode_error(message, &error),
            },
            // The land products a land row's `ProductSKU` names, in answer to
            // a `ProductInfoRequest` GET.
            CapsEvent::ProductInfoRequest => match land_products_from_llsd(body) {
                Some(products) => self.events.push_back(Event::LandProducts(products)),
                None => self.caps_decode_failed(message),
            },
            // A parcel's object-owner tally. The message is `UDPDeprecated`: a
            // simulator with an event queue answers a `ParcelObjectOwnersRequest`
            // over it, as one document — and only this form carries the
            // `DataExtended` half, which is where each owner's most recent rez
            // time comes from.
            CapsEvent::ParcelObjectOwnersReply => {
                if let Some(owners) = parcel_object_owners_from_caps_llsd(body) {
                    // The event queue rides the root region's circuit.
                    let circuit = self.root_circuit_id().unwrap_or_default();
                    self.events.push_back(Event::ParcelObjectOwners {
                        circuit,
                        part: ParcelObjectOwnersPart::Complete,
                        owners,
                    });
                } else {
                    self.caps_decode_failed(message);
                }
            }
            // Second Life reports a teleport it refused over the event queue;
            // OpenSim sends the UDP message. Either way the teleport is over.
            CapsEvent::TeleportFailed => {
                if let Some((reason, alert_info)) = teleport_failed_from_caps_llsd(body) {
                    self.teleport_refused(reason, alert_info, TeleportFailedVia::EventQueue, now);
                } else {
                    self.caps_decode_failed(message);
                }
            }
            CapsEvent::TeleportFinish => {
                if let Some(finish) = teleport_finish_from_llsd(body)
                    .filter(|finish| !self.is_refused_teleports_finish(finish.region_handle, now))
                {
                    // A finish without a start: the simulator decided on this
                    // teleport (see the UDP arm) — enter the teleport now.
                    if !matches!(self.state, SessionState::Teleporting)
                        && self.enter_remote_teleport(now)
                    {
                        self.events.push_back(Event::TeleportStarted {
                            flags: TeleportFlags(finish.teleport_flags),
                        });
                    }
                    // The wire handle is authoritative (a lure or landmark
                    // teleport never knew its target); a server that omits it
                    // leaves us the handle we asked for, or none.
                    let region_handle = finish
                        .region_handle
                        .or(match self.teleport {
                            TeleportPhase::Requested { target, .. } => target,
                            TeleportPhase::Idle | TeleportPhase::Handover { .. } => None,
                        })
                        // Neither side named a destination: report the
                        // "unknown region" handle rather than a guess. The
                        // destination's own `AgentMovementComplete` supplies the
                        // real one when the handover commits.
                        .unwrap_or(RegionHandle(0));
                    if matches!(self.state, SessionState::Teleporting) {
                        self.events.push_back(Event::TeleportFinished {
                            region_handle,
                            sim: finish.dest,
                            maturity: Maturity::from_sim_access(finish.sim_access),
                            flags: TeleportFlags(finish.teleport_flags),
                        });
                    }
                    self.begin_handover(finish.dest, region_handle, Some(finish.seed), now)?;
                } else if teleport_finish_from_llsd(body).is_none() {
                    self.caps_decode_failed(message);
                } else {
                    // OpenSim queues the finish and can then fail the transfer
                    // over UDP, keeping the agent in the source region.
                    tracing::debug!("ignoring a TeleportFinish behind its teleport's failure");
                    self.refused_teleport = None;
                }
            }
            // A neighbouring region is announced over the CAPS event queue (the
            // modern path; OpenSim does not use the UDP `EnableSimulator`). Open a
            // child-agent circuit so it holds the agent's presence before a
            // crossing.
            CapsEvent::EnableSimulator => {
                if let Some((handle, sim)) = enable_simulator_from_caps_llsd(body) {
                    let handle = RegionHandle(handle);
                    self.announce_neighbour(
                        NeighborInfo {
                            region_handle: handle,
                            sim,
                            grid_coordinates: grid_coordinates_from_handle(handle),
                        },
                        now,
                    )?;
                } else {
                    self.caps_decode_failed(message);
                }
            }
            // A neighbouring region's child-agent seed capability, sent after we
            // open the child circuit; cache it for when the child is promoted to
            // root on a border crossing.
            CapsEvent::EstablishAgentCommunication => {
                let Some((sim, seed)) = establish_agent_communication_from_llsd(body) else {
                    self.caps_decode_failed(message);
                    return Ok(());
                };
                if self.circuit_id_for(sim).is_none() {
                    // A seed for a simulator no circuit is open to is dropped,
                    // as Firestorm drops one for an unknown region. It is
                    // late: the event queue delivered it behind the UDP
                    // `DisableSimulator` that retired the child. Held, it
                    // would read as already known when the neighbour comes
                    // back with the same seed, and that child's capabilities
                    // would never be fetched. A neighbour that is still there
                    // repeats the event, so nothing it needs is lost.
                    tracing::debug!(%sim, "dropping a seed for a simulator with no circuit");
                } else {
                    // Second Life repeats this event — every five seconds for
                    // some neighbours, and for all of them when the draw
                    // distance changes — always with the seed it sent first. A
                    // seed already held is not news: surfacing it again would
                    // have the driver POST the same seed every five seconds for
                    // as long as the agent stands there.
                    let known = self.child_seeds.insert(sim, seed.clone());
                    if known.as_ref() != Some(&seed) {
                        // Surface the seed so the driver POSTs it: OpenSim only
                        // streams a region's scene to the (child) agent once its
                        // capabilities have been requested (`SentSeeds`), so
                        // this unlocks neighbour object streaming on the child
                        // circuit.
                        self.events.push_back(Event::NeighborSeed {
                            sim,
                            seed_capability: seed,
                        });
                    }
                }
            }
            // The agent has physically crossed a region border; OpenSim signals
            // the handover over the CAPS event queue (not the UDP `CrossedRegion`).
            // Promote the pre-opened child circuit for the destination to root
            // (`begin_crossing` first finalizes/aborts any transfer still in
            // flight — the corner double-crossing / a racing teleport).
            CapsEvent::CrossedRegion => {
                if let Some((handle, dest, seed)) = crossed_region_from_caps_llsd(body) {
                    self.begin_crossing(dest, RegionHandle(handle), Some(seed), now)?;
                } else {
                    self.caps_decode_failed(message);
                }
            }
            CapsEvent::FetchInventoryDescendents | CapsEvent::FetchLibraryDescendents => {
                for event in inventory_descendents_from_llsd(body) {
                    if let Event::InventoryDescendents {
                        folder_id,
                        version,
                        folders,
                        items,
                        ..
                    } = &event
                    {
                        // Route the reply into the tree its target folder belongs
                        // to — agent or Library — so a `FetchLibDescendents2`
                        // response folds under the Library owner.
                        let owner = self.inventory_reply_owner(*folder_id);
                        let reply = DescendentsReply {
                            folder: *folder_id,
                            version: *version,
                            folders,
                            items,
                            complete: true,
                        };
                        if !self.fold_descendents(reply, owner, now) {
                            continue;
                        }
                    }
                    self.events.push_back(event);
                }
            }
            // The reply to an AIS3 folder *fetch* — the modern read path the
            // runtimes take wherever `InventoryAPIv3` / `LibraryAPIv3` is
            // granted. Each folder the listing opened is folded into its tree and
            // marked loaded at its version, exactly as a descendents-cap reply
            // is, and surfaced as the same `InventoryDescendents`.
            CapsEvent::Ais3FetchInventory | CapsEvent::Ais3FetchLibrary => {
                let owner = if matches!(event, CapsEvent::Ais3FetchLibrary) {
                    InventoryOwner::Library
                } else {
                    InventoryOwner::Agent
                };
                for listing in ais_folder_listing_from_llsd(body) {
                    if let Event::InventoryDescendents {
                        folder_id,
                        version,
                        folders,
                        items,
                        ..
                    } = &listing
                    {
                        // Every folder the listing opened is listed whole.
                        let reply = DescendentsReply {
                            folder: *folder_id,
                            version: *version,
                            folders,
                            items,
                            complete: true,
                        };
                        if !self.fold_descendents(reply, owner, now) {
                            continue;
                        }
                    }
                    self.events.push_back(listing);
                }
            }
            // A `FetchInventory2` / `FetchLib2` per-item fetch reply
            // (`{ agent_id, items }`, the same flat item shape as the
            // descendents caps). Merge into the matching tree and surface the
            // items as a bulk update (nil transaction id — the per-item fetch
            // has no correlating transaction).
            CapsEvent::FetchInventoryItem | CapsEvent::FetchLibraryItem => {
                let owner = if matches!(event, CapsEvent::FetchLibraryItem) {
                    InventoryOwner::Library
                } else {
                    InventoryOwner::Agent
                };
                let items = fetch_inventory_items_from_llsd(body);
                if !items.is_empty() {
                    self.cache_inventory(&[], &items, owner);
                    self.events.push_back(Event::InventoryBulkUpdate {
                        transaction_id: Uuid::nil(),
                        folders: Vec::new(),
                        items,
                        item_callbacks: Vec::new(),
                    });
                }
            }
            // A `BulkUpdateInventory` the simulator delivers over the CAPS event
            // queue (the modern path OpenSim prefers for copies/gives over the
            // UDP packet). Merge it into the cache like the UDP form.
            CapsEvent::BulkUpdateInventory => {
                if let Some((transaction_id, folders, items)) =
                    bulk_update_inventory_from_llsd(body)
                {
                    self.cache_inventory(&folders, &items, InventoryOwner::Agent);
                    self.events.push_back(Event::InventoryBulkUpdate {
                        transaction_id,
                        folders,
                        items,
                        item_callbacks: Vec::new(),
                    });
                } else {
                    self.caps_decode_failed(message);
                }
            }
            // The event-queue form of `RemoveInventoryObjects`: Second Life
            // takes a no-copy item away this way when it is restored to its
            // last position. The same lists as the UDP message, so the same
            // event and the same pruning.
            CapsEvent::RemoveInventoryObjects => {
                if let Some((folders, items)) = remove_inventory_objects_from_llsd(body) {
                    self.grid_removed_inventory(&folders, &items);
                    self.events
                        .push_back(Event::InventoryObjectsRemoved { folders, items });
                } else {
                    self.caps_decode_failed(message);
                }
            }
            // The reply to an AIS3 (`InventoryAPIv3`/`LibraryAPIv3`) REST
            // operation — folders/items it created, updated, or fetched, embedded
            // under `_embedded` (and/or at the top level). Merge into the cache.
            CapsEvent::InventoryApiV3 | CapsEvent::LibraryApiV3 => {
                let owner = if matches!(event, CapsEvent::LibraryApiV3) {
                    InventoryOwner::Library
                } else {
                    InventoryOwner::Agent
                };
                let (folders, items) = ais_inventory_update_from_llsd(body);
                self.answer_folder_creates(body, &folders);
                if !folders.is_empty() || !items.is_empty() {
                    self.cache_inventory(&folders, &items, owner);
                    self.events.push_back(Event::InventoryBulkUpdate {
                        transaction_id: Uuid::nil(),
                        folders,
                        items,
                        item_callbacks: Vec::new(),
                    });
                }
                // Re-fetch any folder whose version this mutation advanced (chiefly
                // the Current Outfit Folder on a wear / take-off): the background
                // crawl re-reads its authoritative contents so the model reconverges
                // — a DELETE reply names no removed item, so nothing else drops the
                // stale link and the take-off would otherwise stay worn in the UI.
                for (folder, version) in ais_updated_category_versions(body) {
                    self.inventory.invalidate_folder(folder, version);
                }
            }
            // The synchronous reply to a `CreateInventoryCategory` POST:
            // `{ folder_id, name, parent_id, type }` for the new folder.
            CapsEvent::CreateInventoryCategory => {
                if let Some(folder) = created_category_from_llsd(body) {
                    self.cache_inventory_folder(folder.clone());
                    self.events.push_back(Event::InventoryBulkUpdate {
                        transaction_id: Uuid::nil(),
                        folders: vec![folder],
                        items: Vec::new(),
                        item_callbacks: Vec::new(),
                    });
                } else {
                    self.caps_decode_failed(message);
                }
            }
            // The modern (CAPS event-queue) delivery of group memberships; the
            // UDP `AgentGroupDataUpdate` is deprecated on Second Life.
            CapsEvent::AgentGroupDataUpdate => {
                if let Some(event) = group_memberships_from_caps_llsd(body) {
                    self.note_memberships(&event);
                    self.events.push_back(event);
                } else {
                    self.caps_decode_failed(message);
                }
            }
            // The response to a `GroupMemberData` capability POST (the modern
            // group roster fetch).
            CapsEvent::AgentProfile => match super::profile_caps::agent_profile_events(body) {
                Some(events) => {
                    for event in &events {
                        if let Event::AvatarProperties(props) = event {
                            let _was_out = self.profile_reads.remove(&props.avatar_id);
                            if props.online.is_none() {
                                let _earlier = self
                                    .profiles_awaiting_presence
                                    .insert(props.avatar_id, (**props).clone());
                                self.request_avatar_properties(props.avatar_id, now)?;
                            }
                        }
                    }
                    self.events.extend(events);
                }
                None => {
                    // An answer that names nobody does not say whose read it
                    // ends.
                    self.profile_reads.clear();
                    self.caps_decode_failed(message);
                }
            },
            CapsEvent::UploadAgentProfileImage => {
                match super::profile_caps::profile_image_uploaded(body) {
                    Some(event) => self.events.push_back(event),
                    None => self.caps_decode_failed(message),
                }
            }
            CapsEvent::SearchStatRequest => {
                match super::profile_caps::classified_click_stats(body) {
                    Some(event) => self.events.push_back(event),
                    None => self.caps_decode_failed(message),
                }
            }
            CapsEvent::GroupApiV1 => {
                if let Some(event) = group_bans_from_caps_llsd(body) {
                    self.events.push_back(event);
                } else {
                    self.caps_decode_failed(message);
                }
            }
            CapsEvent::GroupMemberData => {
                if let Some(event) = group_members_from_caps_llsd(body) {
                    self.events.push_back(event);
                } else {
                    self.caps_decode_failed(message);
                }
            }
            // The reply to an `UpdateAvatarAppearance` POST (server-side baking).
            // The baked result itself arrives separately as a UDP
            // `AvatarAppearance`; this only reports whether the bake request was
            // accepted (and, on a version mismatch, the COF version the server
            // expected, so the client can re-request).
            CapsEvent::UpdateAvatarAppearance => {
                self.events
                    .push_back(server_appearance_update_from_llsd(body));
            }
            // The reply to an `IncrementCOFVersion` GET. A runtime whose request
            // failed delivers an undefined body, so the caller hears about the
            // failure as a reply with no version and can retry.
            CapsEvent::IncrementCofVersion => {
                self.events.push_back(cof_version_increment_from_llsd(body));
            }
            // The reply to an `ObjectMedia` GET: an object's current per-face
            // media (`UPDATE` and the navigate cap have no media-bearing reply —
            // they advance the object's media version instead).
            CapsEvent::ObjectMedia => match ObjectMediaResponse::from_llsd(body) {
                Ok(response) => self.events.push_back(Event::ObjectMedia {
                    object_id: response.object_id,
                    version: response.version,
                    faces: response.faces,
                }),
                Err(error) => self.caps_decode_error(message, &error),
            },
            // The reply to a `ModifyMaterialParams` POST (setting a GLTF material
            // on object faces): a `{ success, message }` status map.
            CapsEvent::ModifyMaterialParams => {
                match (
                    body.field_bool("success", "success"),
                    body.field_str("message", "message"),
                ) {
                    (Ok(success), Ok(field_message)) => {
                        self.events.push_back(Event::MaterialParamsResult {
                            success: success.unwrap_or(false),
                            message: field_message.unwrap_or_default().to_owned(),
                        });
                    }
                    _ => self.caps_decode_failed(message),
                }
            }
            // The reply to a `ProvisionVoiceAccountRequest` POST: either Vivox
            // SIP credentials or a WebRTC JSEP answer. Only the signalling is
            // surfaced; opening the audio session is the caller's concern.
            CapsEvent::ProvisionVoiceAccount => match VoiceAccountInfo::from_llsd(body) {
                Ok(info) => self.events.push_back(Event::VoiceAccountProvisioned(info)),
                Err(error) => self.caps_decode_error(message, &error),
            },
            // The reply to a `ParcelVoiceInfoRequest` POST: the parcel's voice
            // channel URI (absent when the parcel has no voice).
            CapsEvent::ParcelVoiceInfo => match ParcelVoiceInfo::from_llsd(body) {
                Ok(Some(info)) => self.events.push_back(Event::ParcelVoiceInfo(info)),
                Ok(None) => self.caps_decode_failed(message),
                Err(error) => self.caps_decode_error(message, &error),
            },
            // The reply to a `GetDisplayNames` GET: the requested agents' display
            // names (with unresolved ids folded in as `missing` placeholders).
            CapsEvent::GetDisplayNames => match parse_display_names(body) {
                Ok(names) => self.events.push_back(Event::DisplayNames(names)),
                Err(error) => self.caps_decode_error(message, &error),
            },
            // The reply to an `AvatarPickerSearch` GET: the residents whose
            // username or display name matched. The runtime stamps the query id
            // the caller minted into the reply map (the HTTP path has no
            // `QueryID` of its own), so the answer routes back to the search
            // that asked. Matches carry the full identity, so they also seed the
            // display-name cache — one search, both uses, exactly as the
            // reference's picker fills its `LLAvatarName` map from the same
            // rows.
            CapsEvent::AvatarPickerSearchReply => match parse_avatar_picker_search(body) {
                Ok(names) => {
                    let query_id = body
                        .get("query-id")
                        .and_then(Llsd::as_uuid)
                        .unwrap_or_default();
                    self.events.push_back(Event::AvatarPickerReply {
                        query_id,
                        results: names.iter().map(avatar_picker_result).collect(),
                    });
                    if !names.is_empty() {
                        self.events.push_back(Event::DisplayNames(names));
                    }
                }
                Err(error) => self.caps_decode_error(message, &error),
            },
            // The reply to a `RemoteParcelRequest` POST: the grid-wide parcel id
            // covering the requested region location (feeds a `ParcelInfoRequest`).
            // The grid's answer names no question, so the runtime stamps the one
            // it holds across the POST into the reply — the same trick
            // `AvatarPickerSearch` plays with its query id — and the event
            // carries it, so two resolves in flight are told apart by what they
            // asked rather than by arrival order. An unstamped reply is a decode
            // error, not a defaulted origin every waiting caller would match.
            CapsEvent::RemoteParcelRequest => match parse_remote_parcel_answer(body) {
                Ok(Some(answer)) => self.events.push_back(Event::RemoteParcelId {
                    parcel_id: answer.parcel_id,
                    location: answer.request.location,
                    region_id: answer.request.region_id,
                    region_handle: answer.request.region_handle,
                }),
                Ok(None) => self.caps_decode_failed(message),
                Err(error) => self.caps_decode_error(message, &error),
            },
            // The reply to a `SimulatorFeatures` GET: the region's feature flags
            // and limits (with the OpenSim-only grid extras folded in when present).
            CapsEvent::SimulatorFeatures => match parse_simulator_features(body) {
                Ok(features) => {
                    self.region_currency_base = features
                        .open_sim_extras
                        .as_ref()
                        .and_then(|extras| extras.currency_base_uri.clone());
                    self.events
                        .push_back(Event::SimulatorFeatures(Box::new(features)));
                }
                Err(error) => self.caps_decode_error(message, &error),
            },
            // The reply to an `LSLSyntax` GET: the grid's LSL language definition
            // (functions, constants, events and keywords). The runtime fetches it
            // when a region advertises a changed `LSLSyntaxId`; a document of an
            // unsupported schema version is a decode error, so the previous table
            // (or none) stands rather than a wrongly-parsed one replacing it.
            CapsEvent::LslSyntax => match parse_lsl_syntax(body) {
                Ok(syntax) => self.events.push_back(Event::LslSyntax(Box::new(syntax))),
                Err(error) => self.caps_decode_error(message, &error),
            },
            // The reply to an `InterestList` POST: the mode now in force.
            CapsEvent::InterestList => match sl_wire::parse_interest_list_reply(body) {
                Ok(reply) => {
                    self.interest_list_mode = reply.mode;
                    self.events.push_back(Event::InterestListMode(reply));
                }
                Err(error) => self.caps_decode_error(message, &error),
            },
            // A prim's contents over the `RequestTaskInventory` capability:
            // the listing itself, where the UDP road answers with a file to
            // download.
            CapsEvent::RequestTaskInventory => match crate::parse_task_inventory_cap_reply(body) {
                Ok(reply) => self.events.push_back(Event::TaskInventoryContents {
                    task: reply.task,
                    serial: reply.serial,
                    items: reply.items,
                }),
                Err(error) => self.caps_decode_error(message, &error),
            },
            CapsEvent::TaskInventoryUnchanged => {
                match crate::parse_task_inventory_unchanged(body) {
                    Ok((task, serial)) => self
                        .events
                        .push_back(Event::TaskInventoryUnchanged { task, serial }),
                    Err(error) => self.caps_decode_error(message, &error),
                }
            }
            // The capability did not answer with a listing. UDP still does,
            // on every grid: read the prim that way rather than leave whoever
            // asked waiting on a listing that is not coming.
            CapsEvent::TaskInventoryFailed => match crate::parse_task_inventory_failed(body) {
                Ok((task, held_serial)) => {
                    let target = self
                        .world
                        .objects()
                        .find(|object| object.full_id == task)
                        .map(Object::scoped_id);
                    match target {
                        Some(target) => {
                            tracing::warn!(
                                %task,
                                "the task inventory capability failed; reading the prim over UDP"
                            );
                            self.fetch_task_inventory(target, held_serial, now)?;
                        }
                        None => {
                            tracing::warn!(
                                %task,
                                "the task inventory capability failed for a prim no longer in view"
                            );
                            self.push_diagnostic(Diagnostic::ExpectedReplyMissing {
                                request: super::CAP_REQUEST_TASK_INVENTORY.to_owned(),
                                sequence: None,
                            });
                            self.events
                                .push_back(Event::TaskInventoryUnanswered { task: Some(task) });
                        }
                    }
                }
                Err(error) => self.caps_decode_error(message, &error),
            },
            CapsEvent::GetMetadata => match crate::parse_get_metadata_reply(body) {
                Ok(metadata) => self.events.push_back(Event::ScriptExperience {
                    task: metadata.task,
                    item_id: metadata.item,
                    experience: metadata.experience,
                }),
                Err(error) => self.caps_decode_error(message, &error),
            },
            CapsEvent::MeshUploadFlag => {
                let status = crate::MeshUploadStatus::from_reply(body);
                self.events.push_back(Event::MeshUploadFlag(status));
            }
            CapsEvent::ServerReleaseNotes => {
                let notes = crate::ServerReleaseNotes::from_answer(body);
                self.events.push_back(Event::ServerReleaseNotes(notes));
            }
            // The reply to an `AgentPreferences` POST: the agent's full stored
            // preferences after the (possibly empty) update.
            CapsEvent::AgentPreferences => match parse_agent_preferences(body) {
                Ok(preferences) => self.stated_agent_preferences(preferences),
                Err(error) => self.caps_decode_error(message, &error),
            },
            // The reply to an `UpdateAgentInformation` POST. Both grids serve
            // it with their `AgentPreferences` handler and answer with the full
            // stored set (maturity-preference, 2026-12-05); the reference reads
            // only `access_prefs.max`, which is all OpenSim's fallback handler
            // (`BunchOfCaps`) states.
            CapsEvent::UpdateAgentInformation => match parse_agent_preferences(body) {
                Ok(answer) => match answer.max_access_pref.clone() {
                    None => self.caps_decode_failed(message),
                    Some(max_access_pref)
                        if answer
                            == (sl_wire::AgentPreferences {
                                max_access_pref: Some(max_access_pref.clone()),
                                ..sl_wire::AgentPreferences::default()
                            }) =>
                    {
                        self.stated_maturity_preference(max_access_pref);
                    }
                    Some(_with_the_rest) => self.stated_agent_preferences(answer),
                },
                Err(error) => self.caps_decode_error(message, &error),
            },
            // The reply to a `UserInfo` GET or POST: a GET carries the
            // account's stored contact preferences (surfaced as
            // [`Event::UserInfo`], the same event the legacy `UserInfoReply`
            // UDP message feeds); a POST acknowledges with only
            // `success`/`message`, so it surfaces nothing — a failure is
            // logged.
            CapsEvent::UserInfo => match parse_user_info_reply(body) {
                Ok(reply) => {
                    if !reply.success {
                        tracing::warn!(
                            message = reply.message.as_deref().unwrap_or_default(),
                            "UserInfo capability request failed"
                        );
                    } else if let Some(directory_visibility) = reply.directory_visibility {
                        self.events.push_back(Event::UserInfo(UserInfo {
                            im_via_email: reply.im_via_email.unwrap_or(false),
                            directory_visibility: DirectoryVisibility::from_wire(
                                &directory_visibility,
                            ),
                            email: reply.email.unwrap_or_default(),
                        }));
                    }
                }
                Err(error) => self.caps_decode_error(message, &error),
            },
            // The reply to a `GetObjectCost` POST: the per-object land-impact and
            // physics costs, keyed by object id.
            CapsEvent::GetObjectCost => match parse_get_object_cost(body) {
                Ok(costs) => self.events.push_back(Event::ObjectCosts(costs)),
                Err(error) => self.caps_decode_error(message, &error),
            },
            // The reply to a `ResourceCostSelected` POST: the summed selection
            // costs.
            CapsEvent::ResourceCostSelected => match parse_resource_cost_selected(body) {
                Ok(cost) => self.events.push_back(Event::SelectedResourceCost(cost)),
                Err(error) => self.caps_decode_error(message, &error),
            },
            // The reply to a `GetObjectPhysicsData` POST: the per-object physics
            // material parameters, keyed by object id.
            CapsEvent::GetObjectPhysicsData => match parse_get_object_physics_data(body) {
                Ok(data) => self.events.push_back(Event::ObjectPhysicsData(data)),
                Err(error) => self.caps_decode_error(message, &error),
            },
            // An `ObjectPhysicsProperties` event-queue push: updated physics
            // material parameters for a batch of objects, keyed by region-local id.
            CapsEvent::ObjectPhysicsProperties => match parse_object_physics_properties(body) {
                Ok(raw) => {
                    // An event-queue push for the current region: scope each id to
                    // the root circuit.
                    let circuit = self.root_circuit_id().unwrap_or_default();
                    let entries = raw
                        .into_iter()
                        .map(|(id, data)| (ScopedObjectId::new(circuit, id), data))
                        .collect();
                    self.events
                        .push_back(Event::ObjectPhysicsProperties(entries));
                }
                Err(error) => self.caps_decode_error(message, &error),
            },
            // The reply to an `AttachmentResources` GET: the agent's scripted
            // attachments grouped by attachment point, with a resource summary.
            // The region's `AvatarRenderInfo` statement: each avatar's
            // complexity as the region reckons it, and how many viewers
            // report on (and would not render) ours.
            CapsEvent::AvatarRenderInfo => match sl_wire::parse_avatar_render_info(body) {
                Ok(info) => self
                    .events
                    .push_back(Event::AvatarRenderInfo(Box::new(info))),
                Err(error) => self.caps_decode_error(message, &error),
            },
            CapsEvent::AttachmentResources => match parse_attachment_resources(body) {
                Ok(report) => self
                    .events
                    .push_back(Event::AttachmentResources(Box::new(report))),
                Err(error) => self.caps_decode_error(message, &error),
            },
            // The reply to a `LandResources` POST: the follow-up cap URLs the
            // runtimes then GET (surfacing the summary/detail reports below).
            CapsEvent::LandResources => match parse_land_resources_reply(body) {
                Ok(urls) => self.events.push_back(Event::LandResourcesUrls(urls)),
                Err(error) => self.caps_decode_error(message, &error),
            },
            // A `LandResources` `ScriptResourceSummary` follow-up GET: the parcel's
            // resource totals (forwarded by the runtimes under this tag).
            CapsEvent::LandResourceSummary => match parse_land_resource_summary(body) {
                Ok(summary) => self.events.push_back(Event::LandResourceSummary(summary)),
                Err(error) => self.caps_decode_error(message, &error),
            },
            // A `LandResources` `ScriptResourceDetails` follow-up GET: the parcel's
            // per-object resource breakdown.
            CapsEvent::LandResourceDetail => match parse_land_resource_detail(body) {
                Ok(detail) => self.events.push_back(Event::LandResourceDetail(detail)),
                Err(error) => self.caps_decode_error(message, &error),
            },
            // The reply to a `GetExperienceInfo` GET: the requested experiences'
            // metadata (with unresolved ids folded in as `missing` placeholders).
            CapsEvent::GetExperienceInfo => match parse_experience_infos(body) {
                Ok(infos) => self.events.push_back(Event::ExperienceInfo(infos)),
                Err(error) => self.caps_decode_error(message, &error),
            },
            // The reply to a `FindExperienceByName` GET: one page of search
            // hits, plus the grid's `next_page_url` / `previous_page_url`
            // markers saying whether there is a page on either side of it.
            CapsEvent::FindExperienceByName => match parse_experience_search_page(body) {
                Ok(page) => self.events.push_back(Event::ExperienceSearchResults(page)),
                Err(error) => self.caps_decode_error(message, &error),
            },
            // The reply to a `GetExperiences` GET or an `ExperiencePreferences`
            // PUT/DELETE: the agent's allowed/blocked experiences.
            CapsEvent::GetExperiences | CapsEvent::ExperiencePreferences => {
                match parse_experience_permissions(body) {
                    Ok((allowed, blocked)) => self
                        .events
                        .push_back(Event::ExperiencePermissions { allowed, blocked }),
                    Err(error) => self.caps_decode_error(message, &error),
                }
            }
            // The reply to an `AgentExperiences` GET: experiences the agent owns.
            CapsEvent::AgentExperiences => match parse_experience_ids(body) {
                Ok(ids) => self.events.push_back(Event::OwnedExperiences(ids)),
                Err(error) => self.caps_decode_error(message, &error),
            },
            // The reply to a `GetAdminExperiences` GET: experiences the agent
            // administers.
            CapsEvent::GetAdminExperiences => match parse_experience_ids(body) {
                Ok(ids) => self.events.push_back(Event::AdminExperiences(ids)),
                Err(error) => self.caps_decode_error(message, &error),
            },
            // The reply to a `GetCreatorExperiences` GET: experiences the agent
            // created.
            CapsEvent::GetCreatorExperiences => match parse_experience_ids(body) {
                Ok(ids) => self.events.push_back(Event::CreatorExperiences(ids)),
                Err(error) => self.caps_decode_error(message, &error),
            },
            // The reply to an `UpdateExperience` POST: the experience's metadata
            // after the edit.
            CapsEvent::UpdateExperience => match parse_experience_infos(body) {
                Ok(infos) => self.events.push_back(Event::ExperienceUpdated(
                    infos.into_iter().next().unwrap_or_default(),
                )),
                Err(error) => self.caps_decode_error(message, &error),
            },
            // The reply to an `EstateAccess` GET: the estate's four lists.
            CapsEvent::EstateAccess => match sl_wire::parse_estate_access(body) {
                Ok(lists) => self
                    .events
                    .push_back(Event::EstateAccessLists(Box::new(lists))),
                Err(error) => self.caps_decode_error(message, &error),
            },
            // The answer to a `DispatchRegionInfo` POST says nothing a client
            // acts on — the reference logs it and moves on: the region's new
            // settings arrive as the `RegionInfo` the simulator sends after
            // the write. A refused write is a capability failure instead.
            CapsEvent::DispatchRegionInfo => {}
            // The answer to a `RegionSchedule` GET (or the read after a POST).
            CapsEvent::RegionSchedule => match sl_wire::parse_region_schedule(body) {
                Ok(schedule) => self.events.push_back(Event::RegionSchedule(schedule)),
                Err(error) => self.caps_decode_error(message, &error),
            },
            // The answer to a `ModifyRegion` GET: the region's PBR terrain
            // overrides, or why there are none.
            CapsEvent::ModifyRegion => match sl_wire::parse_modify_region_answer(body, true) {
                Ok(answer) => self
                    .events
                    .push_back(Event::TerrainMaterialOverrides(Box::new(answer))),
                Err(error) => self.caps_decode_error(message, &error),
            },
            // The answer to a `ModifyRegion` POST: whether the write was taken.
            // The new overrides come with the next read.
            CapsEvent::ModifyRegionWrite => {
                match sl_wire::parse_modify_region_answer(body, false) {
                    Ok(answer) => self
                        .events
                        .push_back(Event::TerrainMaterialOverridesWritten(Box::new(answer))),
                    Err(error) => self.caps_decode_error(message, &error),
                }
            }
            // The answer to a `HomeLocation` POST: whether the grid stored the
            // location, and where. A refusal says why in an alert of its own.
            CapsEvent::HomeLocation => match sl_wire::parse_home_location_answer(body) {
                Ok(answer) => self.events.push_back(Event::HomeLocationAnswered(answer)),
                Err(error) => self.caps_decode_error(message, &error),
            },
            // The reply to a `RegionExperiences` GET or POST: the region's
            // allow/block/trust lists.
            CapsEvent::RegionExperiences => match parse_region_experiences(body) {
                Ok(lists) => {
                    self.events.push_back(Event::RegionExperiences {
                        allowed: lists.allowed,
                        blocked: lists.blocked,
                        trusted: lists.trusted,
                        default_experience: lists.default_experience,
                    });
                }
                Err(error) => self.caps_decode_error(message, &error),
            },
            // The reply to an `ExperienceQuery` GET: which of the queried
            // experiences the parcel admits. The runtime stamps the parcel it
            // asked about into the reply (the answer names only experiences),
            // so a viewer that has stepped on again can discard an answer about
            // land it has already left.
            CapsEvent::ExperienceQueryReply => match parse_experience_query_reply(body) {
                Ok(experiences) => {
                    let parcel_id = body
                        .field_i32("parcelid", "parcelid")
                        .ok()
                        .flatten()
                        .unwrap_or(-1);
                    self.events.push_back(Event::ParcelExperiences {
                        parcel_id,
                        experiences,
                    });
                }
                Err(error) => self.caps_decode_error(message, &error),
            },
            // The reply to a `ReadOfflineMsgs` GET (the modern Second Life
            // offline-IM history, #28): an array of stored instant messages, each
            // surfaced as an offline [`Event::InstantMessageReceived`] (the legacy
            // UDP `RetrieveInstantMessages` path re-delivers them as UDP IMs
            // instead).
            CapsEvent::ReadOfflineMsgs => {
                for im in offline_messages_from_llsd(body) {
                    // A replayed offline IM drains into the 1:1 session keyed by
                    // its sender, logged with the original wire timestamp (only
                    // conversation `Message` dialogs are logged — a stored group
                    // notice is surfaced as an event but not logged to a session).
                    if im.dialog == ImDialog::Message {
                        let peer = im.from_agent_id;
                        self.log_inbound_message(
                            ChatSessionKind::Direct { peer },
                            SessionMessage {
                                sender: peer,
                                dialog: ImDialog::Message,
                                text: im.message.clone(),
                                timestamp: im.timestamp,
                            },
                            &im.from_agent_name,
                            now,
                        );
                    }
                    self.events
                        .push_back(Event::InstantMessageReceived(Box::new(im)));
                }
            }
            // A conference / group IM-session invitation delivered over the CAPS
            // event queue (the modern path, #28). Join by sending into the session
            // with [`Session::send_conference_message`].
            CapsEvent::ChatterBoxInvitation => {
                if let Some(mut event) = chatterbox_invitation_from_llsd(body) {
                    // Second Life invites to a group session with `from_group`
                    // clear: an invitation to a group the agent is in is the
                    // group's, as the reference reads it.
                    if let Event::ConferenceInvited { session, .. } = &mut event
                        && let ChatSessionKind::Conference { id } = *session
                        && self.reads_as_group(id.get(), false)
                    {
                        *session = ChatSessionKind::Group {
                            group_id: GroupKey::from(id.get()),
                        };
                    }
                    // Record the invitation as a pending `Invited` chat-session
                    // entry (the registry is the pending-invitation read model)
                    // before surfacing the event unchanged for the driver to act
                    // on. The channel(s) are classified from the body's
                    // `instantmessage` / `voice` sub-maps.
                    if let Event::ConferenceInvited {
                        session: kind,
                        from_agent_id,
                        session_name,
                        channel,
                        ..
                    } = &event
                    {
                        let kind = *kind;
                        self.mark_chat_session_invited(
                            kind,
                            PendingInvite {
                                inviter: *from_agent_id,
                                session_name: session_name.clone(),
                                channel: *channel,
                            },
                            now,
                        );
                        // A voice invitation carries a `voice` body (B8): record
                        // that the session offers voice and decode whatever channel
                        // coordinates the invite supplied. `has_voice` is set from
                        // the body's presence even when the coordinates are empty
                        // (the full coordinates arrive in the accept reply).
                        if let Some(voice) = body.get("voice")
                            && let Some(chat_session) = self.chat_session_get_mut(kind)
                        {
                            chat_session.note_voice_offered(voice_channel_info_from_llsd(voice));
                            self.announce_voice_channel(kind);
                        }
                    }
                    self.events.push_back(event);
                } else {
                    self.caps_decode_failed(message);
                }
            }
            // The grid's answer to a session start we requested: the session's
            // real id next to the temporary one we minted. An ad-hoc conference
            // on Second Life is given a *different* id here, so the registry
            // entry moves before the event is surfaced (a driver then only has
            // to move what it keyed by the temporary id). A failed start drops
            // the optimistic entry entirely.
            CapsEvent::ChatterBoxSessionStartReply => {
                if let Some(event) = chatterbox_session_start_reply_from_llsd(body) {
                    if let Event::ChatSessionStarted {
                        temp_session_id,
                        session_id,
                        success,
                        error,
                        ..
                    } = &event
                    {
                        self.rekey_started_session(
                            *temp_session_id,
                            *session_id,
                            *success,
                            error.clone(),
                            now,
                        );
                    }
                    self.events.push_back(event);
                } else {
                    self.caps_decode_failed(message);
                }
            }
            // The grid's answer to something said or done in a session, and a
            // session it closed on us: surfaced as they are.
            CapsEvent::ChatterBoxSessionEventReply => {
                self.events
                    .push_back(chatterbox_session_event_reply_from_llsd(body));
            }
            CapsEvent::ForceCloseChatterBoxSession => {
                self.events
                    .push_back(force_close_chatterbox_session_from_llsd(body));
            }
            // A `ChatterBoxSessionAgentListUpdates` push (#28): who came into a
            // session we are in, who left, who moderates and whose text a
            // moderator took away. As the reference does
            // (`LLIMSpeakerMgr::updateSpeakers`), an `ENTER` adds the agent to
            // the roster and a `LEAVE` drops it, and the voice flag is folded
            // into the session's `voice.members` (B8) — adding the
            // voice-connected, dropping those who left or are text-only. The
            // session is resolved from the wire id against the existing registry
            // (the event carries no group/conference discriminator); the event
            // is surfaced either way.
            //
            // This is an informational roster push, **not** a join: it folds via
            // the non-promoting [`Self::chat_session_get_mut`] so a still-pending
            // `Invited` session keeps its lifecycle (OpenSim sends such an update
            // alongside the `ChatterBoxInvitation` itself, before we have accepted
            // it). Joining happens on an explicit accept, our own send, or an
            // inbound session message — never on a bare roster update. Activity is
            // still stamped so the update orders the session list.
            CapsEvent::ChatterBoxSessionAgentListUpdates => {
                if let Some((session_uuid, updates)) = agent_list_updates_from_llsd(body) {
                    if let Some(kind) = self.chat_session_kind_for_session_id(session_uuid)
                        && let Some(session) = self.chat_session_get_mut(kind)
                    {
                        session.last_activity = now;
                        for update in &updates {
                            match update.transition {
                                Some(SessionTransition::Enter) => {
                                    session.note_participant(update.agent, true);
                                }
                                Some(SessionTransition::Leave) => {
                                    session.note_participant(update.agent, false);
                                }
                                Some(SessionTransition::Unrecognised) | None => {}
                            }
                            if !update.legacy {
                                let leaving = update.transition == Some(SessionTransition::Leave);
                                session.note_voice_membership(
                                    update.agent,
                                    !leaving && update.can_voice_chat.unwrap_or(false),
                                );
                            }
                        }
                    }
                    self.events.push_back(Event::ChatSessionAgentsUpdated {
                        session_id: session_uuid,
                        updates,
                    });
                } else {
                    self.caps_decode_failed(message);
                }
            }
            // A pathfinding agent-state push: whether the agent may currently
            // rebake this region's navmesh (`{ "can_modify_navmesh": bool }`).
            // SL-only.
            // Second Life's names preferences too, in the shape of an
            // `AgentPreferences` reply. They are not the stored ones, so they
            // are surfaced with the push and not kept to answer a read.
            CapsEvent::AgentStateUpdate => {
                let preferences = match agent_state_preferences_from_llsd(body) {
                    None => None,
                    Some(Ok(preferences)) => Some(Box::new(preferences)),
                    Some(Err(error)) => {
                        self.caps_decode_error(message, &error);
                        None
                    }
                };
                if let Some(can_modify_navmesh) = agent_state_update_from_llsd(body) {
                    self.events.push_back(Event::AgentStateUpdate {
                        can_modify_navmesh,
                        preferences,
                    });
                } else {
                    self.caps_decode_failed(message);
                }
            }
            // A pathfinding navmesh-status push: the region's navmesh build
            // state and version. SL-only.
            CapsEvent::NavMeshStatusUpdate => {
                if let Some(status) = nav_mesh_status_from_llsd(body) {
                    self.events.push_back(Event::NavMeshStatus(status));
                } else {
                    self.caps_decode_failed(message);
                }
            }
            // The simulator dropped this agent from a group (ejected, group
            // dissolved, …); the client should forget its cached membership.
            CapsEvent::AgentDropGroup => {
                if let Some(group) = agent_drop_group_from_llsd(body) {
                    let event = Event::AgentDroppedFromGroup { group };
                    self.note_memberships(&event);
                    self.events.push_back(event);
                } else {
                    self.caps_decode_failed(message);
                }
            }
            // A cached display name changed (for this agent or another). SL-only.
            CapsEvent::DisplayNameUpdate => {
                if let Some(update) = display_name_update_from_llsd(body) {
                    self.events
                        .push_back(Event::DisplayNameUpdate(Box::new(update)));
                } else {
                    self.caps_decode_failed(message);
                }
            }
            // The result of this agent's own set-display-name request. SL-only.
            CapsEvent::SetDisplayNameReply => {
                self.events.push_back(Event::SetDisplayNameReply(Box::new(
                    set_display_name_reply_from_llsd(body),
                )));
            }
            // The simulator asks the client to re-fetch the region's environment
            // (e.g. after an estate-manager windlight change).
            CapsEvent::WindLightRefresh => {
                self.events.push_back(Event::WindLightRefresh {
                    interpolate: windlight_refresh_from_llsd(body),
                });
            }
            // The text output of a region debug-console command.
            CapsEvent::SimConsoleResponse => {
                self.events.push_back(Event::SimConsoleResponse {
                    output: sim_console_response_from_llsd(body),
                });
            }
            // The voice protocol version this region requires. SL-only.
            CapsEvent::RequiredVoiceVersion => {
                self.events.push_back(Event::RequiredVoiceVersion(
                    required_voice_version_from_llsd(body),
                ));
            }
            // OpenSim's extended per-region settings/limits. OpenSim-only.
            CapsEvent::OpenRegionInfo => {
                self.events
                    .push_back(Event::OpenRegionInfo(Box::new(open_region_info_from_llsd(
                        body,
                    ))));
            }
        }
        Ok(())
    }

    /// Begins a teleport handover to `dest` with **deferred teardown**: opens (or
    /// reuses) a child circuit to the destination, sends `CompleteAgentMovement`
    /// on it to ask the destination to make us root, records the pending handover
    /// (destination seed, region handle, and whether committing will reset the
    /// world — decided by region-handle adjacency), and stays `Teleporting` with
    /// the **source still root**. The commit ([`commit_handover`]) happens only on
    /// the destination's `AgentMovementComplete`; until then nothing is torn down,
    /// so a lost handshake fails the teleport in place rather than stranding the
    /// session. No-op unless a teleport is in flight, or for a duplicate
    /// `TeleportFinish` naming the destination already pending.
    fn begin_handover(
        &mut self,
        dest: SocketAddr,
        region_handle: RegionHandle,
        seed_capability: Option<url::Url>,
        now: Instant,
    ) -> Result<(), Error> {
        if !matches!(self.state, SessionState::Teleporting) {
            return Ok(());
        }
        // A duplicate `TeleportFinish` for the handover already in flight is a
        // no-op; one naming a *different* destination re-targets (abort the old
        // pending handover first, so its freshly-opened circuit is not leaked).
        if self.pending_handover.as_ref().map(|pending| pending.dest) == Some(dest) {
            return Ok(());
        }
        self.abort_pending_handover(now);
        // Prefer the destination seed from the `TeleportFinish`; fall back to the
        // one cached from a pre-opened child's `EstablishAgentCommunication`.
        let seed = seed_capability.or_else(|| self.child_seeds.get(&dest).cloned());
        // Deferred teardown: the destination lives as a **child** circuit until it
        // confirms our arrival (its `AgentMovementComplete`), so the source region
        // and all its child circuits stay live throughout. A neighbour we are
        // already connected to is already a child; a distant region needs one
        // opened now. Either way we then send `CompleteAgentMovement` on that
        // child circuit to ask the destination to make us a root agent there.
        //
        // Whether committing will reset the world combines two "keep the scene"
        // signals — reset only when the destination is **neither** already a
        // child circuit **nor** positionally adjacent:
        //
        // - already a child: we are connected and its scene is already streaming,
        //   so keep it however far away it is. Following a vehicle across several
        //   regions can leave a still-held child two or three regions off; falling
        //   off and "catching" it by teleporting there must not clear everything.
        // - adjacent by region handle: an in-range hop, like a crossing — and, in
        //   particular, a retry to a neighbour whose child circuit a failed
        //   teleport just dropped is still in range, so it stays a neighbour
        //   teleport rather than misfiring as a world-clearing distant jump.
        //
        // Only a destination that is both disconnected and out of range resets.
        // An unknown source handle (no current region) falls back to the child
        // check alone.
        let dest_is_child = self.children.contains_key(&dest);
        let dest_is_adjacent = self
            .region_handle()
            .is_some_and(|source| source.is_adjacent_to(region_handle));
        let world_reset = !dest_is_child && !dest_is_adjacent;
        // The destination lives as a child circuit until it confirms. A region we
        // are already connected to is already a child; any other needs one opened
        // now. Nothing else is torn down here, so a lost handshake is fully
        // recoverable: the timeout / cancel path ([`abort_pending_handover`])
        // drops only this pending destination and leaves the agent in the source.
        if dest_is_child {
            tracing::debug!("teleport handover to {dest}: reusing the neighbour child circuit");
        } else {
            tracing::debug!("teleport handover to {dest}: opening a fresh destination circuit");
            self.open_child_circuit(dest, now)?;
        }
        if let Some(child) = self.children.get_mut(&dest) {
            child.send_complete_agent_movement(now)?;
            // Name the destination's region on its circuit now, not at commit:
            // its `RegionHandshake` arrives while it is still this child, and an
            // identity keyed by an unknown handle would be attributed to the
            // source region instead. (A neighbour's child already carries it
            // from `EnableSimulator`.)
            let child_id = child.id;
            self.world.note_region(child_id, region_handle);
        }
        self.pending_handover = Some(PendingHandover {
            dest,
            region_handle,
            seed,
            world_reset,
        });
        // State stays `Teleporting` (source still root) and the teleport timer
        // armed by `teleport_to` still guards the handover; on expiry `run_timeout`
        // aborts the pending destination and fails the teleport in place.
        Ok(())
    }

    /// Commit a pending teleport handover once the destination confirms our
    /// arrival (its `AgentMovementComplete` arrived on its child circuit): promote
    /// the destination child to root and only **now** tear down the source — a
    /// neighbour keeps the world (the old root is demoted to a child, like a
    /// crossing), a distant region clears it — apply the destination seed, unseat
    /// the agent and drop its in-world grants (attachments cross with it), arm the
    /// new root's keep-alives, and emit [`Event::RegionChanged`]. A no-op unless a
    /// handover to exactly `dest` is pending. `arrival` is the destination's own
    /// `AgentMovementComplete` `Data.RegionHandle` — preferred (when non-zero)
    /// over the pending handover's requested handle, which for a lure teleport
    /// on Second Life is an opaque-id guess, not a real handle. The rest of
    /// `pose` (the position and facing the destination placed the agent at) rides
    /// out with the [`Event::AgentArrived`] this pushes after the
    /// [`Event::RegionChanged`], so a viewer can apply the arrival facing at once
    /// instead of waiting for the destination's first object update.
    fn commit_handover(
        &mut self,
        dest: SocketAddr,
        pose: ArrivalPose,
        simulator_version: String,
        now: Instant,
    ) {
        // Logging out ends the session wherever the agent lands.
        if matches!(self.state, SessionState::LoggingOut) {
            return;
        }
        let arrival = pose.region_handle;
        let Some(pending) = self.pending_handover.take() else {
            return;
        };
        if pending.dest != dest {
            // A stray confirmation from some other circuit: restore the pending
            // handover untouched.
            self.pending_handover = Some(pending);
            return;
        }
        let Some(new_root) = self.children.remove(&dest) else {
            // The destination circuit vanished (e.g. a `DisableSimulator` raced
            // the confirmation); nothing to promote, so the teleport quietly
            // fails back to the source region.
            self.state = SessionState::Active;
            self.teleport = TeleportPhase::Idle;
            if let Some(circuit) = self.circuit.as_mut() {
                circuit.timers.teleport = None;
            }
            self.events.push_back(Event::TeleportFailed {
                reason: "destination circuit was retired before arrival".to_owned(),
                alert_info: None,
            });
            return;
        };
        // The destination's own statement of where we arrived wins over the
        // request-time guess; fall back to the guess only if the sim sent 0.
        let region_handle = if arrival == RegionHandle(0) {
            pending.region_handle
        } else {
            arrival
        };
        self.child_seeds.remove(&dest);
        let old_root = self.circuit.replace(new_root);
        if pending.world_reset {
            // Distant teleport: drop the old root and clear the source's world —
            // its local-id spaces and region are all new at the destination. The
            // driver purges its scene mirror on the `world_reset` flag below (the
            // clear emits no per-object removals). Only a genuine positional jump
            // reaches here (adjacency is checked in `begin_handover`), so the
            // neighbour circuits being cleared really are out of range.
            //
            // Their circuits are not torn down but kept going at the transport
            // level, as the reference viewer keeps every circuit it has opened
            // ([`Session::departed`]).
            let left = core::mem::take(&mut self.children);
            for (sim, circuit) in left
                .into_iter()
                .chain(old_root.map(|old| (old.sim_addr, old)))
            {
                self.depart_circuit(sim, circuit, false, now);
            }
            self.child_seeds.clear();
            // The destination's handshake already arrived on its circuit, which
            // is the new root and is not torn down: what it said about the
            // region survives the clear, or the region's flags and id would be
            // unknown until the next handshake.
            let handshake = self.circuit.as_ref().map(|circuit| {
                (
                    circuit.id,
                    self.world.region_flags(circuit.id),
                    self.world.region_id(circuit.id),
                )
            });
            self.world.reset();
            if let Some((circuit_id, flags, region_id)) = handshake {
                if let Some(flags) = flags {
                    self.world.note_region_flags(circuit_id, flags);
                }
                if let Some(region_id) = region_id {
                    self.world.note_region_id(circuit_id, region_id);
                }
            }
        } else {
            // Neighbour teleport: demote the old root to a child of the new region
            // and keep the whole world (objects / terrain / regions / neighbours),
            // exactly like a crossing.
            if let Some(old) = old_root {
                self.children.insert(old.sim_addr, old);
            }
        }
        if pending.seed.is_some() {
            self.seed_capability = pending.seed;
        }
        // Record the destination region for the (now root) circuit so
        // `region_handle` is correct — a neighbour already had it from
        // `EnableSimulator`; a fresh circuit cleared `regions` above and needs it
        // re-added.
        if let Some(circuit_id) = self.circuit.as_ref().map(|circuit| circuit.id) {
            self.world.note_region(circuit_id, region_handle);
        }
        // A teleport unseats the agent (a crossing keeps the seat), and leaves its
        // in-world objects behind — drop their permission grants (attachments
        // cross with the avatar). Grid-level state (chat / friends / inventory) is
        // deliberately untouched, as at every region boundary.
        self.sit = SitState::NotSitting;
        self.drop_inworld_grants();
        if let Some(circuit) = self.circuit.as_mut() {
            circuit.timers.agent_update = Some(deadline(now, AGENT_UPDATE_INTERVAL));
            circuit.timers.ping = Some(deadline(now, PING_INTERVAL));
            circuit.timers.teleport = None;
            if let Some(throttle) = self.throttle {
                let _ignored = circuit.send_agent_throttle(&throttle, now);
            }
        }
        self.teleport = TeleportPhase::Idle;
        self.refused_teleport = None;
        self.state = SessionState::Active;
        if let Some((sim, circuit)) = self
            .circuit
            .as_ref()
            .map(|circuit| (circuit.sim_addr, circuit.id))
        {
            // The region's capability went with it, and the reckonings were
            // of the avatars there.
            self.avatar_render_info.leave_region();
            self.events.push_back(Event::RegionChanged {
                region_handle,
                sim,
                circuit,
                world_reset: pending.world_reset,
            });
        }
        // The destination's own statement of where it put us, pushed **after** the
        // region change so a consumer has already switched regions when it reads
        // the arrival pose. A teleport re-places the agent (the simulator turns it
        // to the requested facing), so this is the facing to apply at once.
        self.arrival_position = Some(Vector::from(pose.position));
        self.events.push_back(Event::AgentArrived {
            region_handle,
            position: pose.position,
            look_at: pose.look_at,
            // Which reach of teleport this was is the same question the
            // `RegionChanged` above answers with `world_reset`: a neighbour /
            // already-connected destination kept the world, a distant one threw
            // it away.
            arrival: if pending.world_reset {
                Arrival::DistantTeleport
            } else {
                Arrival::NearTeleport
            },
        });
        // The destination's version, as the root arm surfaces its own: the
        // About window's line would otherwise go on naming the region left.
        self.events
            .push_back(Event::SimulatorVersion(simulator_version));
    }

    /// Drop an in-flight teleport handover, leaving the session in its **source**
    /// region. The destination circuit is removed and its cached objects / coarse
    /// dots reaped — whether it was a circuit opened *just* for this teleport or a
    /// pre-existing neighbour child. The simulator
    /// removes the destination child agent when a teleport to it fails or is
    /// cancelled (`UpdateAgent failed … Removing child agent …` on OpenSim), so
    /// keeping it here would strand a **zombie child** the sim no longer tracks —
    /// the source of the "stale presence on the minimap where there is no region"
    /// after a failed teleport, and a dead circuit we would go on driving. The
    /// caller resets `state` / `teleport` / the teleport timer. A no-op when no
    /// handover is pending. If the destination was a genuine neighbour, the sim
    /// re-advertises it with `EnableSimulator` (or it is re-established the next
    /// time we transfer there); we do not fabricate a child the sim has dropped.
    fn abort_pending_handover(&mut self, now: Instant) {
        let Some(pending) = self.pending_handover.take() else {
            return;
        };
        self.retire_child(pending.dest, NeighborRetirement::TransferAbandoned, now);
    }

    /// Keeps `circuit`, to a region the agent has left, going at the transport
    /// level only ([`Session::departed`]): its region timers stop, its acks,
    /// resends and keep-alive ping go on.
    ///
    /// `disabled` is whether the region has already sent `DisableSimulator`
    /// (a neighbour retired by one), which ends its hold on the region but not
    /// the circuit.
    fn depart_circuit(
        &mut self,
        sim: SocketAddr,
        mut circuit: Circuit,
        disabled: bool,
        now: Instant,
    ) {
        circuit.timers.agent_update = None;
        circuit.timers.logout = None;
        circuit.timers.teleport = None;
        circuit.timers.sit = None;
        // A circuit that was not pinging yet (a child dropped before arrival)
        // starts now: its liveness is judged by the answers.
        if circuit.timers.ping.is_none() {
            circuit.timers.ping = Some(deadline(now, PING_INTERVAL));
        }
        tracing::debug!(%sim, "keeping the circuit to a region left behind");
        let _replaced = self.departed.insert(
            sim,
            DepartedCircuit {
                circuit,
                alive_until: deadline(now, DEPARTED_CIRCUIT_TIMEOUT),
                disabled,
            },
        );
    }

    /// Takes back the departed circuit to `sim`, if one is still open, under a
    /// fresh circuit id: the region it reaches is a new visit, and its
    /// region-local ids must not resolve against anything from the last one.
    /// Its sequence numbers carry on, as the reference viewer's do on a
    /// circuit it opens again.
    fn reclaim_departed(&mut self, sim: SocketAddr, now: Instant) -> Option<Circuit> {
        let mut circuit = self.departed.remove(&sim)?.circuit;
        circuit.id = self.mint_circuit_id();
        // The inactivity clock restarts with the visit: what the circuit heard
        // while kept was judged by its pings, not by this timer.
        circuit.note_received(now);
        // The simulator answers the new visit's `UseCircuitCode` with a
        // circuit of its own, numbered from 1 again (seen on aditi: its pings
        // restart at 1). The numbers seen on the last visit say nothing about
        // this one; kept, they made the arrival's reliable `RegionHandshake`
        // and `AgentMovementComplete` read as duplicates.
        circuit.forget_seen();
        tracing::debug!(%sim, "reusing the circuit kept from an earlier visit");
        Some(circuit)
    }

    /// Takes in a datagram from a simulator whose region the agent has left
    /// ([`Session::departed`]): acks and duplicate suppression as on any
    /// circuit, an answer to its ping, and its acks of our packets. An answer
    /// to our own ping keeps it alive for another
    /// [`DEPARTED_CIRCUIT_TIMEOUT`]. A `DisableSimulator` does not end it, as
    /// it does not end the reference viewer's. Nothing reaches the world: the
    /// region is no longer part of it.
    fn handle_departed_datagram(
        &mut self,
        from: SocketAddr,
        datagram: &[u8],
        now: Instant,
    ) -> Result<(), Error> {
        let parsed = parse_datagram(datagram)?;
        let Some(DepartedCircuit {
            circuit,
            alive_until,
            disabled,
        }) = self.departed.get_mut(&from)
        else {
            return Ok(());
        };
        circuit.note_received(now);
        circuit.record_acks(&parsed.acks);
        if parsed.flags.contains(PacketFlags::RELIABLE) {
            circuit.queue_ack(parsed.sequence, now);
            if !circuit.accept_reliable(parsed.sequence, parsed.flags.contains(PacketFlags::RESENT))
            {
                return Ok(());
            }
        }
        let decoded;
        let body = if parsed.flags.contains(PacketFlags::ZEROCODED) {
            decoded = zero_decode(parsed.body)?;
            decoded.as_slice()
        } else {
            parsed.body
        };
        let mut reader =
            if parsed.flags.contains(PacketFlags::ZEROCODED) && ends_in_zero_run(parsed.body) {
                Reader::with_zero_tail(body)
            } else {
                Reader::new(body)
            };
        let id = MessageId::decode(&mut reader)?;
        let Ok(message) = AnyMessage::decode(id, &mut reader) else {
            return Ok(());
        };
        tracing::trace!(name = message.name(), %from, "inbound message on a departed circuit");
        match message {
            AnyMessage::StartPingCheck(ping) => {
                circuit.send_complete_ping_check(PingId(ping.ping_id.ping_id), now)?;
            }
            AnyMessage::CompletePingCheck(reply) => {
                if circuit
                    .record_ping_reply(PingId(reply.ping_id.ping_id), now)
                    .is_some()
                {
                    *alive_until = deadline(now, DEPARTED_CIRCUIT_TIMEOUT);
                }
            }
            AnyMessage::PacketAck(ack) => {
                for packet in &ack.packets {
                    circuit.record_acks(&[SequenceNumber(packet.id)]);
                }
            }
            AnyMessage::DisableSimulator(_) => {
                tracing::debug!(%from, "a region left behind disabled its simulator; keeping the circuit");
                *disabled = true;
            }
            _ => {}
        }
        Ok(())
    }

    /// Services the circuits to regions left behind: drops one whose pings
    /// have gone unanswered for [`DEPARTED_CIRCUIT_TIMEOUT`], and otherwise
    /// flushes its owed acks, resends, and pings it on the same cadence as a
    /// live circuit.
    fn run_departed_circuit_timers(&mut self, now: Instant) {
        self.departed.retain(|sim, departed| {
            let alive = now < departed.alive_until;
            if !alive {
                tracing::debug!(%sim, "dropping a kept circuit whose pings went unanswered");
            }
            alive
        });
        for (sim, DepartedCircuit { circuit, .. }) in &mut self.departed {
            let _exhausted = circuit.process_resends(now);
            if circuit.ack_flush_deadline().is_some_and(|d| now >= d)
                && let Err(error) = circuit.flush_acks(now)
            {
                tracing::warn!(%sim, %error, "failed to flush owed acks on a departed circuit");
            }
            if circuit.timers.ping.is_some_and(|d| now >= d) {
                let _ignored = circuit.send_start_ping_check(now);
                circuit.timers.ping = Some(deadline(now, PING_INTERVAL));
            }
        }
    }

    /// Drops the child circuit to `sim` and everything held for it — its seed,
    /// its objects and coarse dots ([`forget_sim_objects`](Self::forget_sim_objects))
    /// — and reports the region as gone with an [`Event::NeighborRetired`], so a
    /// consumer that mirrors regions can drop its own record of this one. The
    /// event comes last: by the time a consumer reads it, the region's contents
    /// have already been removed one by one.
    ///
    /// A retired region's circuit is kept at the transport level
    /// ([`Session::departed`]), as the reference viewer keeps it, unless it was
    /// retired for going silent.
    ///
    /// A no-op for an address no child circuit is open to.
    fn retire_child(&mut self, sim: SocketAddr, reason: NeighborRetirement, now: Instant) {
        let circuit_id = self.circuit_id_for(sim);
        let Some(retired) = self.children.remove(&sim) else {
            return;
        };
        match reason {
            NeighborRetirement::Disabled => self.depart_circuit(sim, retired, true, now),
            NeighborRetirement::TransferAbandoned => {
                self.depart_circuit(sim, retired, false, now);
            }
            NeighborRetirement::Silent => {}
        }
        self.child_seeds.remove(&sim);
        let Some(circuit) = circuit_id else {
            return;
        };
        let region_handle = self.world.region_handle(circuit);
        self.forget_sim_objects(circuit);
        self.events.push_back(Event::NeighborRetired {
            region_handle,
            sim,
            circuit,
            reason,
        });
    }

    /// Completes the initial login handshake or a teleport handover: arms the
    /// keep-alive `AgentUpdate`, transitions to `Active`, and emits
    /// `RegionHandshakeComplete` (login) or `RegionChanged` (handover). Idempotent
    /// — only acts while still `AwaitingHandshake`, so it may be driven by
    /// whichever of `RegionHandshake` / `AgentMovementComplete` arrives first.
    fn complete_arrival(&mut self, now: Instant) {
        if !matches!(self.state, SessionState::AwaitingHandshake) {
            return;
        }
        if let Some(circuit) = self.circuit.as_mut() {
            circuit.timers.agent_update = Some(deadline(now, AGENT_UPDATE_INTERVAL));
            // Arm the keep-alive ping on the root circuit, matching the reference
            // viewer's periodic circuit ping; the first one goes out one interval
            // from arrival.
            circuit.timers.ping = Some(deadline(now, PING_INTERVAL));
            // Re-advertise the bandwidth throttle on the new root circuit: each
            // region starts with the simulator's conservative defaults until the
            // client tells it otherwise. Best-effort — a wire-encode failure here
            // must not abort arrival.
            if let Some(throttle) = self.throttle {
                let _ignored = circuit.send_agent_throttle(&throttle, now);
            }
        }
        self.state = SessionState::Active;
        match core::mem::replace(&mut self.teleport, TeleportPhase::Idle) {
            TeleportPhase::Handover {
                region_handle,
                world_reset,
            } => {
                if let Some((sim, circuit)) = self.circuit.as_ref().map(|c| (c.sim_addr, c.id)) {
                    // Record the destination region for the (now root) circuit so
                    // `region_handle` is correct after a crossing, mirroring
                    // `commit_handover` for a teleport.
                    self.world.note_region(circuit, region_handle);
                    self.avatar_render_info.leave_region();
                    self.events.push_back(Event::RegionChanged {
                        region_handle,
                        sim,
                        circuit,
                        world_reset,
                    });
                }
            }
            TeleportPhase::Idle | TeleportPhase::Requested { .. } => {
                self.events.push_back(Event::RegionHandshakeComplete);
            }
        }
    }

    /// Opens a child-agent circuit to a neighbouring simulator `sim`: a fresh
    /// circuit reusing the agent identity and circuit code, with `UseCircuitCode`
    /// sent but **not** `CompleteAgentMovement` (so it stays a child agent). A
    /// no-op if `sim` is already the root or an existing child, or if there is no
    /// root circuit yet to copy the identity from.
    fn open_child_circuit(&mut self, sim: SocketAddr, now: Instant) -> Result<(), Error> {
        if self.circuit.as_ref().map(|c| c.sim_addr) == Some(sim)
            || self.children.contains_key(&sim)
        {
            return Ok(());
        }
        let Some(root) = self.circuit.as_ref() else {
            return Ok(());
        };
        let (agent_id, session_id, code) = (root.agent_id, root.session_id, root.code);
        // A simulator whose region we left keeps the circuit we had to it
        // ([`Session::departed`]); a new visit carries on over it, as the
        // reference viewer's does, and still announces itself with
        // `UseCircuitCode`.
        let mut child = match self.reclaim_departed(sim, now) {
            Some(kept) => kept,
            None => {
                let circuit_id = self.mint_circuit_id();
                Circuit::new(
                    circuit_id,
                    sim,
                    agent_id,
                    session_id,
                    code,
                    self.draw_distance.clone(),
                    now,
                )
            }
        };
        child.send_use_circuit_code(now)?;
        // Advertise the throttle on the child too, so the neighbour opens up its
        // object stream to this child agent (it otherwise uses conservative
        // defaults). Best-effort — a wire-encode failure must not abort.
        if let Some(throttle) = self.throttle {
            let _ignored = child.send_agent_throttle(&throttle, now);
        }
        // Drive the child agent with periodic `AgentUpdate`s (camera/interest) so
        // the neighbour streams its scene objects to this child circuit, the same
        // way the root circuit is kept advertised. Send one immediately and arm
        // the cadence.
        let controls = self.controls.bits();
        let agent_flags = self.agent_update_flags();
        let body = self.body_rotation.clone();
        let head = self.head_rotation.clone();
        let _ignored =
            child.send_agent_update(controls, agent_flags, body, head, &self.camera, now);
        child.timers.agent_update = Some(deadline(now, AGENT_UPDATE_INTERVAL));
        // Arm the keep-alive ping on the child circuit too, so the link to the
        // neighbour is measured the same way as the root (the first ping goes out
        // one interval from now).
        child.timers.ping = Some(deadline(now, PING_INTERVAL));
        self.children.insert(sim, child);
        tracing::debug!("opened child-agent circuit to neighbour {sim}");
        Ok(())
    }

    /// Acts on a neighbour announcement (`EnableSimulator`, over UDP or the
    /// event queue): pre-opens a child-agent circuit to it, so the neighbour
    /// holds the agent's presence before the avatar crosses the border, and
    /// reports it with an [`Event::NeighborDiscovered`].
    ///
    /// Only a neighbour that is *new* is reported. Second Life announces the
    /// neighbours it already announced again every minute; the circuit is open
    /// and nothing about the region has changed, so there is nothing to tell a
    /// consumer — and the root's own region, which a simulator may also name,
    /// is no neighbour at all.
    fn announce_neighbour(&mut self, info: NeighborInfo, now: Instant) -> Result<(), Error> {
        let is_root = self.circuit.as_ref().map(|circuit| circuit.sim_addr) == Some(info.sim);
        let known = self.children.contains_key(&info.sim);
        self.open_child_circuit(info.sim, now)?;
        if let Some(circuit_id) = self.circuit_id_for(info.sim) {
            self.world.note_region(circuit_id, info.region_handle);
        }
        if !is_root && !known {
            self.events.push_back(Event::NeighborDiscovered(info));
        }
        Ok(())
    }

    /// Handle an inbound region crossing (`CrossedRegion`) with **overlap
    /// safety**. The simulator has physically moved the agent to `dest`, so we
    /// must promote that region to root — but a previous transfer may still be in
    /// flight. Finalize or abort it first, then promote:
    ///
    /// - `Active`: promote directly (the common case).
    /// - `AwaitingHandshake`: a previous crossing is still finalizing — force it
    ///   to complete (we are already root there; only its confirming handshake is
    ///   late), then promote. This is the classic **double crossing on a vehicle
    ///   near a region corner**: two `CrossedRegion`s in quick succession.
    /// - `Teleporting`: a teleport handover is pending, but the sim has moved us
    ///   across a border — the crossing wins, so abort the pending teleport and
    ///   promote from a clean `Active` state.
    /// - login / logging out / closed: ignore.
    fn begin_crossing(
        &mut self,
        dest: SocketAddr,
        region_handle: RegionHandle,
        seed: Option<url::Url>,
        now: Instant,
    ) -> Result<(), Error> {
        match self.state {
            SessionState::Active => {}
            SessionState::AwaitingHandshake => self.complete_arrival(now),
            SessionState::Teleporting => {
                self.abort_pending_handover(now);
                if let Some(circuit) = self.circuit.as_mut() {
                    circuit.timers.teleport = None;
                }
                self.teleport = TeleportPhase::Idle;
                self.state = SessionState::Active;
            }
            SessionState::New | SessionState::LoggingOut | SessionState::Closed => {
                return Ok(());
            }
        }
        self.promote_child_to_root(dest, region_handle, seed, now)
    }

    /// Promotes a child-agent circuit at `dest` to the root after the avatar
    /// crosses a region border (`CrossedRegion`): completes the agent movement so
    /// the neighbour makes us a root agent, swaps it in as the active circuit
    /// (demoting the old root to a child), drops the now-stale neighbour
    /// circuits, records the new seed, and awaits arrival (so `complete_arrival`
    /// emits `RegionChanged`). Falls back to a fresh circuit if no child was
    /// pre-opened.
    fn promote_child_to_root(
        &mut self,
        dest: SocketAddr,
        region_handle: RegionHandle,
        seed: Option<url::Url>,
        now: Instant,
    ) -> Result<(), Error> {
        let Some(root) = self.circuit.as_ref() else {
            return Ok(());
        };
        let (agent_id, session_id, code) = (root.agent_id, root.session_id, root.code);
        // Prefer the seed from `CrossedRegion`; fall back to the one cached from
        // the child's `EstablishAgentCommunication`.
        let seed = seed.or_else(|| self.child_seeds.get(&dest).cloned());
        // A pre-opened child keeps its own circuit id (same connection instance);
        // only the fresh fallback circuit needs a newly minted one.
        let fallback_id = self.mint_circuit_id();
        let mut new_root = self.children.remove(&dest).unwrap_or_else(|| {
            Circuit::new(
                fallback_id,
                dest,
                agent_id,
                session_id,
                code,
                self.draw_distance.clone(),
                now,
            )
        });
        self.child_seeds.remove(&dest);
        new_root.send_complete_agent_movement(now)?;
        // The old root becomes a child agent of the new region. The *other*
        // children stay open: a neighbour of the old region is often also a
        // neighbour of the new one (regions can border on every side), so
        // tearing them down would be wrong. The simulator retires the ones that
        // no longer apply via `DisableSimulator`; any that go silent expire on
        // inactivity, and the new region announces any genuinely new neighbours
        // via `EnableSimulator`.
        let old_root = self.circuit.replace(new_root);
        if let Some(old) = old_root {
            self.children.insert(old.sim_addr, old);
        }
        if seed.is_some() {
            self.seed_capability = seed;
        }
        // A crossing keeps the whole world (objects / terrain / regions) and only
        // re-bases it onto the new root, so no `world_reset` for the driver.
        self.teleport = TeleportPhase::Handover {
            region_handle,
            world_reset: false,
        };
        self.state = SessionState::AwaitingHandshake;
        Ok(())
    }

    /// The XML-RPC login request the driver must perform, or `None` once login
    /// has already been answered. After a login redirect re-armed the session
    /// (see [`handle_login_response`](Self::handle_login_response)), this is
    /// the follow-up request aimed at the redirect's `next_url`/`next_method`.
    #[must_use]
    pub fn login_http_request(&self) -> Option<LoginHttpRequest> {
        if matches!(self.state, SessionState::New) {
            let body = match &self.login_method {
                Some(method) => {
                    sl_wire::build_login_request_with_method(&self.login.request, method)
                }
                None => build_login_request(&self.login.request),
            };
            Some(LoginHttpRequest {
                url: self.login.login_uri.clone(),
                body,
                user_agent: self.login.request.user_agent(),
            })
        } else {
            None
        }
    }

    /// Feeds back the parsed login response, bootstrapping the circuit on
    /// success or closing the session on failure.
    ///
    /// A [`sl_wire::LoginResponse::Redirect`] (`login = "indeterminate"`)
    /// keeps the session in its fresh state and re-arms
    /// [`login_http_request`](Self::login_http_request) with the redirect's
    /// `next_url`/`next_method`, so the driver simply performs the login HTTP
    /// request again (bounding the number of hops is the driver's job).
    ///
    /// # Errors
    ///
    /// Returns [`Error::SessionClosed`] if the session has already reached its
    /// terminal closed/disconnected state, or [`Error::AlreadyLoggedIn`] if it
    /// is already logged in — login is answered only once, from the freshly
    /// constructed state (redirects re-arm rather than answer it), so a
    /// relogin must use a fresh [`Session`]. Returns [`Error::Wire`] if a
    /// bootstrap packet fails to encode.
    pub fn handle_login_response(
        &mut self,
        response: sl_wire::LoginResponse,
        now: Instant,
    ) -> Result<(), Error> {
        // Login is valid exactly once, from the freshly-constructed `New` state.
        // Any other state means a relogin, which must build a fresh `Session`:
        // a terminal closed session is never revived, and a live one would have
        // its circuit torn down and half-rebuilt, stranding stale per-session
        // state (e.g. `script_grants` / `taken_controls`, which carry no `close`
        // hook precisely because a session is never reused). Reject either way.
        match self.state {
            SessionState::New => {}
            SessionState::Closed => return Err(Error::SessionClosed),
            SessionState::AwaitingHandshake
            | SessionState::Active
            | SessionState::Teleporting
            | SessionState::LoggingOut => return Err(Error::AlreadyLoggedIn),
        }
        match response {
            sl_wire::LoginResponse::Failure(failure) => {
                self.close(DisconnectReason::refused(failure));
            }
            // A driver performs the interactive MFA retry during its login
            // phase; if a challenge reaches the session it is treated as a
            // login failure.
            sl_wire::LoginResponse::MfaChallenge(challenge) => {
                self.close(DisconnectReason::LoginFailed {
                    reason: "mfa_challenge".to_owned(),
                    message: challenge.message,
                    message_id: challenge.message_id,
                    message_args: BTreeMap::new(),
                    error_code: None,
                });
            }
            // A login redirect: stay in the fresh state and aim the pending
            // login request at the new endpoint; the driver re-POSTs it.
            sl_wire::LoginResponse::Redirect(redirect) => {
                self.login.login_uri = redirect.next_url;
                self.login_method = Some(redirect.next_method);
            }
            sl_wire::LoginResponse::Success(success) => {
                self.login_success = Some(success.clone());
                let sim_addr = SocketAddr::new(IpAddr::V4(success.sim_ip), success.sim_port);
                let circuit_id = self.mint_circuit_id();
                let mut circuit = Circuit::new(
                    circuit_id,
                    sim_addr,
                    success.agent_id,
                    success.session_id,
                    success.circuit_code,
                    self.draw_distance.clone(),
                    now,
                );
                circuit.send_use_circuit_code(now)?;
                self.circuit = Some(circuit);
                // Retain the secure session id so a legacy asset upload can
                // predict its stored asset id (`combine(transaction,
                // secure_session)`) before the upload completes.
                self.secure_session_id = success.secure_session_id;
                // Number this login's `Xfer`s from its session id rather than
                // from 1: OpenSim keeps its pending transfers by id alone,
                // across every client of the region, so a fresh login's id 1
                // collides with a transfer an earlier one left unfinished and
                // is never answered. The reference draws a random id per
                // transfer (`LLXferManager::getNextID`); the session id is the
                // grid's random number for this login.
                self.transfers.seed_xfer_ids(success.session_id);
                // Defer `CompleteAgentMovement` until the region's capabilities have
                // been fetched (the seed-caps request advertises our animesh support
                // via the `ObjectAnimation` capability). The simulator gates object
                // streaming — including each animesh's one-shot `ObjectAnimation` —
                // on `CompleteAgentMovement`, so sending it before the sim knows we
                // support animesh makes it stream (and never re-send) the scene
                // without animations. The driver calls
                // [`notify_capabilities_ready`](Self::notify_capabilities_ready) once
                // caps are in; a timeout fallback in `run_timeout` sends it anyway so
                // login proceeds (degraded) if caps genuinely fail. The fetch is
                // bounded by the driver's HTTP timeout, so no session timer is needed.
                self.pending_complete_movement = true;
                // A fresh session: discard any objects and terrain from a
                // previous login.
                self.world.reset();
                // Seed the root region's handle from the login response's global
                // `region_x` / `region_y` so it is known before any object update
                // arrives — in particular for the `RegionHandshake`, which does
                // not itself carry the handle.
                if let (Some(region_x), Some(region_y)) = (success.region_x, success.region_y) {
                    self.world
                        .note_region(circuit_id, RegionHandle::from_global(region_x, region_y));
                }
                self.seed_capability = Some(success.seed_capability.clone());
                self.agent_appearance_service
                    .clone_from(&success.agent_appearance_service);
                self.map_server_url.clone_from(&success.map_server_url);
                self.openid_url.clone_from(&success.openid_url);
                self.openid_token.clone_from(&success.openid_token);
                self.inventory.set_agent_root(success.inventory_root);
                self.inventory.set_library_root(success.library_root);
                self.inventory
                    .set_library_owner(success.library_owner.map(OwnerKey::Agent));
                self.state = SessionState::AwaitingHandshake;
                self.events.push_back(Event::CircuitEstablished {
                    sim: sim_addr,
                    circuit: circuit_id,
                });
                let account = LoginAccount {
                    home: success.home,
                    look_at: success.look_at,
                    agent_access: Maturity::from_login_access(success.agent_access.as_deref()),
                    agent_access_max: Maturity::from_login_access(
                        success.agent_access_max.as_deref(),
                    ),
                    // `Maturity::from_login_access` maps an unrecognised code to
                    // `Unknown`, which is the wrong answer for a field a whole
                    // grid family omits: absent has to stay distinguishable from
                    // present-but-unparsable, because absent has a defined
                    // fallback (the ceiling) and unparsable does not.
                    preferred_maturity: success
                        .agent_region_access
                        .as_deref()
                        .map(|access| Maturity::from_login_access(Some(access))),
                    account_type: success.account_type.clone(),
                    benefits: benefits_of(success.account_level_benefits.as_ref()),
                    packages: packages_of(success.premium_packages.as_ref()),
                    max_agent_groups: success.max_agent_groups,
                    library_root: success.library_root,
                    library_owner: success.library_owner,
                    currency: success.currency.clone(),
                    response_fields: success.response_fields.clone(),
                };
                // Nothing held from an earlier login of this session: another
                // viewer may have changed the stored set since.
                self.agent_preferences = account
                    .preferred_maturity
                    .and_then(Maturity::to_login_access)
                    .map(|max_access_pref| sl_wire::AgentPreferences {
                        max_access_pref: Some(max_access_pref.to_owned()),
                        ..sl_wire::AgentPreferences::default()
                    });
                self.login_account = Some(account.clone());
                self.events.push_back(Event::Account(Box::new(account)));
                if !success.library_skeleton.is_empty() {
                    let library: Vec<InventoryFolder> = success
                        .library_skeleton
                        .iter()
                        .map(skeleton_folder)
                        .collect();
                    // Seed the held model with the Library skeleton under the
                    // `Library` owner: each folder lands `Unknown` carrying its
                    // authoritative skeleton version, queryable and cacheable apart
                    // from the agent tree.
                    for folder in &library {
                        self.inventory
                            .cache_folder(folder.clone(), InventoryOwner::Library);
                    }
                    self.events.push_back(Event::LibraryInventory(library));
                }
                if !success.inventory_skeleton.is_empty() {
                    let folders: Vec<InventoryFolder> = success
                        .inventory_skeleton
                        .iter()
                        .map(skeleton_folder)
                        .collect();
                    // Seed the held inventory model with the skeleton: each
                    // folder lands `Unknown` (contents unfetched) carrying its
                    // authoritative skeleton version, linked into the index.
                    for folder in &folders {
                        self.inventory
                            .cache_folder(folder.clone(), InventoryOwner::Agent);
                    }
                    self.events.push_back(Event::InventorySkeleton(folders));
                }
                if !success.gestures.is_empty() {
                    // The gestures the account left active: the one place
                    // either grid states them to a viewer that did not toggle
                    // them this session (Second Life keeps no item flag for
                    // it), and the list the reference starts its gesture
                    // manager from (`llstartup.cpp`).
                    self.events.push_back(Event::ActiveGestures(
                        success
                            .gestures
                            .iter()
                            .map(|gesture| GestureActivation {
                                item_id: gesture.item_id,
                                asset_id: gesture.asset_id,
                            })
                            .collect(),
                    ));
                }
                if !success.buddy_list.is_empty() {
                    let friends: Vec<Friend> = success.buddy_list.iter().map(friend).collect();
                    // Seed the buddy-list cache from the same `friend()`-mapped
                    // data; `online` stays empty (the buddy list carries rights,
                    // not presence — that arrives later as notifications).
                    self.friends = friends.iter().map(|f| (f.id, *f)).collect();
                    self.events.push_back(Event::FriendList(friends));
                }
            }
        }
        Ok(())
    }

    /// Signal that the region's capabilities have been fetched (or the fetch has
    /// failed), releasing the initial-login `CompleteAgentMovement` that was
    /// deferred until the seed-caps request advertised our animesh support.
    ///
    /// A driver must call this once, after its seed-caps fetch settles, on both the
    /// success and failure paths — on failure the message is still sent so login
    /// proceeds without caps rather than hanging. Idempotent and a no-op when
    /// `CompleteAgentMovement` was not deferred (already sent, or a teleport
    /// handover that sends it immediately), so it is safe to call unconditionally.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Wire`] if `CompleteAgentMovement` fails to encode.
    pub fn notify_capabilities_ready(&mut self, now: Instant) -> Result<(), Error> {
        self.send_deferred_complete_movement(now)
    }

    /// Whether the initial-login `CompleteAgentMovement` is still deferred waiting on
    /// the region's capabilities — i.e. login has not yet been released by
    /// [`notify_capabilities_ready`](Self::notify_capabilities_ready). A driver uses
    /// this to distinguish an initial-login cap-fetch failure (fail the login, via
    /// [`fail_no_capabilities`](Self::fail_no_capabilities)) from a later region
    /// change's cap failure (the session is already established, so ignore it).
    #[must_use]
    pub const fn is_awaiting_initial_capabilities(&self) -> bool {
        self.pending_complete_movement
    }

    /// Abort login because the region served no capabilities: close the session with
    /// a [`DisconnectReason::LoginFailed`] carrying `message`. The deferred
    /// `CompleteAgentMovement` is never sent, so the agent never fully arrives. A
    /// driver calls this when its initial cap fetch fails while
    /// [`is_awaiting_initial_capabilities`](Self::is_awaiting_initial_capabilities).
    pub fn fail_no_capabilities(&mut self, message: String) {
        self.pending_complete_movement = false;
        self.close(DisconnectReason::login_failed("no_capabilities", message));
    }

    /// Send the deferred initial-login `CompleteAgentMovement` if one is pending,
    /// then clear the pending state. A no-op when nothing is deferred, so it is safe
    /// to call unconditionally / more than once.
    fn send_deferred_complete_movement(&mut self, now: Instant) -> Result<(), Error> {
        if !core::mem::take(&mut self.pending_complete_movement) {
            return Ok(());
        }
        if let Some(circuit) = self.circuit.as_mut() {
            circuit.send_complete_agent_movement(now)?;
        }
        Ok(())
    }

    /// Processes an inbound datagram received from `from` at `now`.
    ///
    /// A message whose body fails to decode, or whose handler rejects what it
    /// carries, is dropped — logged, and surfaced as a [`Diagnostic`] — and the
    /// session carries on: one bad message is not a reason to end the circuit.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Wire`] if the datagram's packet framing cannot be parsed
    /// (header, zero-coding or message id). That too spoils only this datagram;
    /// the session stays usable.
    pub fn handle_datagram(
        &mut self,
        from: SocketAddr,
        datagram: &[u8],
        now: Instant,
    ) -> Result<(), Error> {
        if matches!(self.state, SessionState::Closed | SessionState::New) {
            return Ok(());
        }
        // Accept traffic from the root circuit or any open child circuit; ignore
        // anything else.
        let Some(role) = self.circuit_role(from) else {
            if self.departed.contains_key(&from) {
                return self.handle_departed_datagram(from, datagram, now);
            }
            return Ok(());
        };

        let parsed = parse_datagram(datagram)?;

        let withhold_acks = matches!(self.circuit_probe, CircuitProbe::WithholdAcks);
        let process = {
            let Some(circuit) = self.circuit_in_role(role, from) else {
                return Ok(());
            };
            circuit.note_received(now);
            circuit.record_acks(&parsed.acks);
            if parsed.flags.contains(PacketFlags::RELIABLE) {
                if !withhold_acks {
                    circuit.queue_ack(parsed.sequence, now);
                }
                circuit.accept_reliable(parsed.sequence, parsed.flags.contains(PacketFlags::RESENT))
            } else {
                true
            }
        };
        if self.circuit_probe.observes() && self.diagnostics_enabled {
            self.push_diagnostic(Diagnostic::Datagram {
                at: now,
                from,
                child: matches!(role, CircuitRole::Child),
                flags: parsed.flags,
                sequence: parsed.sequence,
                acks: parsed.acks.len(),
                len: datagram.len(),
                name: datagram_message_name(&parsed),
                duplicate: !process,
            });
        }
        if !process {
            return Ok(());
        }

        let decoded;
        let zerocoded = parsed.flags.contains(PacketFlags::ZEROCODED);
        let body = if zerocoded {
            decoded = zero_decode(parsed.body)?;
            decoded.as_slice()
        } else {
            parsed.body
        };

        // A zero-coded body ending in a zero run may decode short: Second
        // Life's simulators encode that final run short, and the
        // reference reader zero-fills what is missing. Only that shape is read
        // leniently; any other short message still fails to decode.
        let mut reader = if zerocoded && ends_in_zero_run(parsed.body) {
            Reader::with_zero_tail(body)
        } else {
            Reader::new(body)
        };
        let id = MessageId::decode(&mut reader)?;
        // Unrecognized messages (and bodies that fail to decode) are dropped
        // rather than failing the datagram, but surfaced as a diagnostic.
        let message = match AnyMessage::decode(id, &mut reader) {
            Ok(message) => message,
            Err(error) => {
                let name = message_name(id);
                tracing::warn!(?id, name, %error, "dropping undecodable inbound message");
                self.push_diagnostic(Diagnostic::DecodeFailed {
                    id,
                    name,
                    error,
                    // Capture the (post zero-decode) body only when diagnostics
                    // are on, so the normal path pays nothing.
                    raw: if self.diagnostics_enabled {
                        body.to_vec()
                    } else {
                        Vec::new()
                    },
                    failed_offset: reader.position(),
                });
                return Ok(());
            }
        };
        if reader.zero_filled() > 0 {
            tracing::warn!(
                ?id,
                name = message.name(),
                zero_filled = reader.zero_filled(),
                body_len = body.len(),
                "inbound message ran past the end of its data; read the missing \
                 trailing bytes as zeros, as the reference viewer does"
            );
        }
        tracing::trace!(?id, name = message.name(), %from, "inbound message");
        // The message as the grid sent it, every block and field, before the
        // session reads anything out of it — what a gridspec probe greps for a
        // reply's exact shape (`RUST_LOG=sl_proto::wire=trace`).
        tracing::trace!(target: "sl_proto::wire", name = message.name(), %from, ?message, "UDP message");
        let handled = match role {
            CircuitRole::Root => self.dispatch(from, parsed.sequence, &message, now),
            CircuitRole::Child => self.dispatch_child(from, parsed.sequence, &message, now),
        };
        if let Err(error) = handled {
            let name = message.name();
            tracing::error!(
                ?id,
                name,
                %from,
                %error,
                "an inbound message failed in its handler; dropped it and kept the session"
            );
            self.push_diagnostic(Diagnostic::HandlerFailed {
                id,
                name,
                error: error.to_string(),
                child: role == CircuitRole::Child,
            });
        }
        Ok(())
    }

    /// Which circuit the simulator address `from` speaks on, or `None` when it
    /// is neither the root simulator nor an open child — traffic from anywhere
    /// else is not ours and is ignored.
    fn circuit_role(&self, from: SocketAddr) -> Option<CircuitRole> {
        if self.circuit.as_ref().map(|circuit| circuit.sim_addr) == Some(from) {
            Some(CircuitRole::Root)
        } else if self.children.contains_key(&from) {
            Some(CircuitRole::Child)
        } else {
            None
        }
    }

    /// The circuit `from` speaks on, looked up in whichever place the resolved
    /// [`CircuitRole`] keeps it.
    fn circuit_in_role(&mut self, role: CircuitRole, from: SocketAddr) -> Option<&mut Circuit> {
        match role {
            CircuitRole::Root => self.circuit.as_mut(),
            CircuitRole::Child => self.children.get_mut(&from),
        }
    }

    /// Handles a message whose treatment is the same on the root circuit and on
    /// a child-agent circuit, returning whether it was one of them.
    ///
    /// A child agent is not a bookkeeping stub: the neighbour streams it a real
    /// slice of its region — the object updates, the animations that move them,
    /// the appearances that texture them, the spatial sounds, the parcel
    /// overlay, the coarse (minimap) dots — and the link underneath it has to
    /// answer the same pings and acks the root circuit does. Every one of those
    /// arms therefore has to exist twice. They used to exist twice *literally*,
    /// hand-copied from [`Session::dispatch`] into
    /// [`Session::dispatch_child`], and the copies had already drifted: a root
    /// `RegionHandshake` outside `AwaitingHandshake` was silently dropped while
    /// the child arm answered it unconditionally, so a region restart left the
    /// root region's flags stale and the simulator retrying.
    ///
    /// They live here once instead, parameterised by the [`CircuitRole`] the
    /// message arrived on. The role decides exactly three things — which
    /// circuit answers, how [`Event::Ping`] is tagged, and whether the arrival
    /// transition runs after a handshake — and everything else is identical for
    /// both, which is the point: a fix to a shared arm is one edit again.
    ///
    /// [`Session::dispatch_child`] calls this up front. [`Session::dispatch`]
    /// calls it from its fallback arm instead, **after** its own arms have had
    /// their chance, so a root-only refinement of a message that is otherwise
    /// shared still wins: the `emptymutelist` and experience `GenericMessage`
    /// features are the agent's, not a region's, and only the region hosting
    /// the agent has them to report.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Wire`] if a reply fails to encode or a region handshake
    /// carries an undecodable body.
    fn dispatch_shared(
        &mut self,
        role: CircuitRole,
        from: SocketAddr,
        message: &AnyMessage,
        now: Instant,
    ) -> Result<bool, Error> {
        match message {
            AnyMessage::StartPingCheck(ping) => {
                if let Some(circuit) = self.circuit_in_role(role, from) {
                    circuit.send_complete_ping_check(PingId(ping.ping_id.ping_id), now)?;
                }
            }
            AnyMessage::CompletePingCheck(reply) => {
                // The simulator's answer to our keep-alive `StartPingCheck` on
                // this circuit: surface the round-trip time when it matches the
                // ping in flight, tagged with the circuit it was measured on.
                if let Some((sim, rtt)) = self.circuit_in_role(role, from).and_then(|circuit| {
                    circuit
                        .record_ping_reply(PingId(reply.ping_id.ping_id), now)
                        .map(|rtt| (circuit.sim_addr, rtt))
                }) {
                    self.events.push_back(Event::Ping {
                        sim,
                        child: role.is_child(),
                        rtt,
                    });
                }
            }
            AnyMessage::PacketAck(ack) => {
                if let Some(circuit) = self.circuit_in_role(role, from) {
                    for packet in &ack.packets {
                        circuit.record_acks(&[SequenceNumber(packet.id)]);
                    }
                }
            }
            AnyMessage::RegionHandshake(handshake) => {
                // A simulator re-sends `RegionHandshake` outside login too — on a
                // region restart, an estate change or a terrain-texture change —
                // and keeps retrying until it is answered, so reply and refresh
                // the region's identity/flags whatever the session state (the
                // reference viewer's `process_region_handshake` is likewise
                // ungated).
                let flags = self.handshake_reply_flags;
                if let Some(circuit) = self.circuit_in_role(role, from) {
                    circuit.send_region_handshake_reply(flags, now)?;
                }
                // Surface the region's identity (terrain textures + elevation
                // bands, flags, maturity, …) keyed by this circuit's region
                // handle. On a child that is the neighbour's identity, so a
                // viewer can shade neighbour terrain with its own textures.
                let region_handle = self
                    .circuit_id_for(from)
                    .and_then(|circuit_id| self.world.region_handle(circuit_id))
                    .unwrap_or(RegionHandle(0));
                let identity = region_identity(handshake, region_handle)?;
                if let Some(circuit_id) = self.circuit_id_for(from) {
                    self.note_region_flags(circuit_id, identity.flags());
                    self.world.note_region_id(circuit_id, identity.region_id);
                }
                self.events
                    .push_back(Event::RegionInfoHandshake(Box::new(identity)));
                if role == CircuitRole::Root {
                    // Only the *arrival* transition is once-only, and
                    // `complete_arrival` guards itself. A neighbour's handshake
                    // is never an arrival — the crossing into a child region is
                    // driven by `CrossedRegion` on the root circuit.
                    self.complete_arrival(now);
                }
            }
            // The region's parcel overlay (Second Life pushes it to a child on
            // establishment; OpenSim on parcel changes), tagged with this
            // circuit's region so the minimap can draw neighbour property lines
            // as well as our own.
            AnyMessage::ParcelOverlay(overlay) => {
                let region_handle = self
                    .circuit_id_for(from)
                    .and_then(|circuit_id| self.world.region_handle(circuit_id))
                    .unwrap_or(RegionHandle(0));
                self.events
                    .push_back(Event::ParcelOverlay(ParcelOverlayInfo {
                        sequence_id: overlay.parcel_data.sequence_id,
                        data: overlay.parcel_data.data.clone(),
                        region_handle,
                    }));
            }
            // An avatar's currently-playing animations, pushed whenever its
            // animation set changes. The list is the complete current set, not a
            // delta — a stopped animation simply drops out of a later update.
            // Without this on a child circuit a neighbour-region avatar stays
            // frozen at its rest pose even though its geometry renders.
            AnyMessage::AvatarAnimation(animation) => {
                self.events.push_back(Event::AvatarAnimation {
                    avatar_id: AgentKey::from(animation.sender.id),
                    animations: avatar_animations(animation),
                    physical_events: animation
                        .physical_avatar_event_list
                        .iter()
                        .map(|block| block.type_data.clone())
                        .collect(),
                });
            }
            // The full authoritative set of animations now signalled on an
            // animated-mesh (animesh) object; the object analogue of
            // `AvatarAnimation`, and frozen on a neighbour for the same reason.
            AnyMessage::ObjectAnimation(animation) => {
                self.events.push_back(Event::ObjectAnimation {
                    object_id: ObjectKey::from(animation.sender.id),
                    animations: animation
                        .animation_list
                        .iter()
                        .map(|block| ObjectPlayingAnimation {
                            anim_id: AnimationKey::from(block.anim_id),
                            sequence_id: block.anim_sequence_id,
                        })
                        .collect(),
                });
            }
            // An avatar's appearance (baked textures + visual params), pushed
            // when it comes into range or restyles. Decoded for both the modern
            // server-side bake (the texture entry names the server's bakes) and
            // the legacy client-side bake. Without this on a child circuit a
            // neighbour-region avatar renders **grey**: its body spawns from the
            // object stream but no baked texture is ever ingested, since the
            // bake ingest only fires on this event.
            AnyMessage::AvatarAppearance(appearance) => {
                self.events
                    .push_back(Event::AvatarAppearance(Box::new(avatar_appearance(
                        appearance,
                    ))));
            }
            // A one-shot spatial sound played at a fixed region-local position
            // (a scripted `llTriggerSound`, a collision sound, …). May originate
            // in a neighbouring region, so it carries its own region handle. The
            // wire `ParentID` is nil when the triggering object is itself the
            // root, which we surface as `None`.
            AnyMessage::SoundTrigger(trigger) => {
                let block = &trigger.sound_data;
                self.events.push_back(Event::SoundTrigger {
                    sound_id: block.sound_id,
                    owner_id: block.owner_id,
                    object_id: ObjectKey::from(block.object_id),
                    parent_id: (!block.parent_id.is_nil())
                        .then_some(ObjectKey::from(block.parent_id)),
                    region_handle: RegionHandle(block.handle),
                    position: block.position.clone(),
                    gain: block.gain,
                });
            }
            // A looping or one-shot sound bound to an in-world object (a scripted
            // `llPlaySound`/`llLoopSound`); the `STOP` flag stops it instead.
            AnyMessage::AttachedSound(sound) => {
                let block = &sound.data_block;
                self.events.push_back(Event::AttachedSound {
                    sound_id: block.sound_id,
                    object_id: ObjectKey::from(block.object_id),
                    owner_id: block.owner_id,
                    gain: block.gain,
                    flags: SoundFlags(block.flags),
                });
            }
            // A volume change for a sound already attached to an object.
            AnyMessage::AttachedSoundGainChange(change) => {
                let block = &change.data_block;
                self.events.push_back(Event::AttachedSoundGainChange {
                    object_id: ObjectKey::from(block.object_id),
                    gain: block.gain,
                });
            }
            // A hint to pre-fetch sound assets the simulator is about to play.
            AnyMessage::PreloadSound(preload) => {
                self.events.push_back(Event::PreloadSound {
                    sounds: preload
                        .data_block
                        .iter()
                        .map(|block| SoundPreload {
                            sound_id: block.sound_id,
                            object_id: ObjectKey::from(block.object_id),
                            owner_id: block.owner_id,
                        })
                        .collect(),
                });
            }
            // Coarse (minimap) positions of nearby avatars. The location and
            // agent-data blocks are parallel arrays; `you`/`prey` index into them
            // (a negative index means "none"). A neighbour region's dots arrive
            // on its child circuit, and are tagged with its region so a consumer
            // can place them into world space (R24).
            AnyMessage::CoarseLocationUpdate(update) => {
                let event = self.coarse_location_event(from, update);
                self.events.push_back(event);
            }
            // An alert from the region — among them its refusal of a sit on one
            // of its objects ("Try moving closer"), which a neighbour is as
            // entitled to send as the root region is.
            AnyMessage::AlertMessage(alert) => self.handle_alert_message(from, alert),
            // A generic method-name + parameter envelope used for a grab-bag of
            // loosely-coupled features keyed by `Method`; the parameter blobs are
            // surfaced verbatim for the consumer to parse. A neighbour region is
            // entitled to speak a `GenericMessage` feature at a child agent, and
            // dropping one would be the same kind of gap the coarse locations,
            // the parcel overlay and the neighbour sounds each close: the
            // consumer never learns the region next door said anything.
            AnyMessage::GenericMessage(generic) => {
                self.events.push_back(Event::GenericMessage(GenericMessage {
                    method: trimmed_string(&generic.method_data.method),
                    invoice: InvoiceId::from(generic.method_data.invoice),
                    params: generic
                        .param_list
                        .iter()
                        .map(|block| block.parameter.clone())
                        .collect(),
                }));
            }
            // The same envelope as `GenericMessage`, but with a larger per-param
            // size limit (real grids carry it over HTTP rather than UDP).
            AnyMessage::LargeGenericMessage(generic) => {
                self.events
                    .push_back(Event::LargeGenericMessage(GenericMessage {
                        method: trimmed_string(&generic.method_data.method),
                        invoice: InvoiceId::from(generic.method_data.invoice),
                        params: generic
                            .param_list
                            .iter()
                            .map(|block| block.parameter.clone())
                            .collect(),
                    }));
            }
            // Local chat. A region sends a line to whoever is in earshot of
            // it, and that includes an avatar standing just over its border:
            // OpenSim sends that avatar the line down the child circuit its
            // viewer holds to the speaker's region (`chat-border`,
            // `book/src/gridspec/chat.md`). The line's position is in the
            // coordinates of the region that sent it.
            AnyMessage::ChatFromSimulator(chat) => {
                let data = &chat.chat_data;
                match ChatType::from_u8(data.chat_type) {
                    // A typing animation trigger carries no text; surface it as a
                    // distinct typing signal rather than an empty chat line.
                    chat_type @ (ChatType::StartTyping | ChatType::StopTyping) => {
                        self.events.push_back(Event::ChatTyping {
                            from_name: trimmed_string(&data.from_name),
                            source_id: data.source_id,
                            typing: matches!(chat_type, ChatType::StartTyping),
                            audible: ChatAudible::from_u8(data.audible),
                            position: RegionCoordinates::new(
                                data.position.x,
                                data.position.y,
                                data.position.z,
                            ),
                        });
                    }
                    _ => self
                        .events
                        .push_back(Event::ChatReceived(Box::new(chat_message(data)))),
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Handles a message that arrived on a child-agent circuit. Children carry
    /// limited traffic: the neighbour region's scene stream and the link's own
    /// keep-alives, all of which the root circuit carries too and
    /// [`Session::dispatch_shared`] therefore handles for both, plus the two
    /// signals that mean something only to a child — the confirmation of a
    /// deferred teleport handover, and the circuit's retirement. The crossing
    /// into a child region is driven by `CrossedRegion` on the root circuit.
    /// `sequence` is the number of the packet that carried `message`.
    fn dispatch_child(
        &mut self,
        from: SocketAddr,
        sequence: SequenceNumber,
        message: &AnyMessage,
        now: Instant,
    ) -> Result<(), Error> {
        // A child agent still receives the neighbour region's object stream;
        // cache it so a roaming/proximity bot sees adjacent regions too.
        if self.try_dispatch_object(from, sequence, message, now)? {
            return Ok(());
        }
        // Everything a child shares with the root circuit, handled once for
        // both. Unlike the root dispatcher this runs *before* the arms below
        // rather than after them: a child has no refinement of a shared message
        // to match ahead of it.
        if self.dispatch_shared(CircuitRole::Child, from, message, now)? {
            return Ok(());
        }
        match message {
            AnyMessage::AgentMovementComplete(complete) => {
                // The only child circuit we ever send `CompleteAgentMovement` to
                // is a **pending teleport destination**, so its
                // `AgentMovementComplete` confirms our arrival there: commit the
                // deferred handover (promote it to root, tear down the source). A
                // no-op if `from` is not the pending destination. The message's
                // own `Data.RegionHandle` is the authoritative arrival region —
                // the pending handover's handle can be a guess (a lure's true
                // destination is unknowable up front: OpenSim encodes the handle
                // in the lure id, but Second Life's lure id is opaque, so the
                // parsed value is garbage there).
                let pose = ArrivalPose::from_movement_complete(&complete.data);
                let version = trimmed_string(&complete.sim_data.channel_version);
                self.commit_handover(from, pose, version, now);
            }
            // A logout during a handover also goes to the destination, which
            // may already hold the agent.
            AnyMessage::LogoutReply(_)
                if matches!(self.state, SessionState::LoggingOut)
                    && self.pending_handover.as_ref().map(|pending| pending.dest) == Some(from) =>
            {
                self.logged_out();
            }
            AnyMessage::DisableSimulator(_) => {
                // The simulator is retiring this child circuit: its objects
                // and coarse (minimap) dots go, and the region is reported as
                // gone.
                self.retire_child(from, NeighborRetirement::Disabled, now);
            }
            _ => {
                self.push_diagnostic(Diagnostic::UnhandledMessage {
                    id: message.id(),
                    name: message.name(),
                    status: message.status(),
                    child: true,
                });
            }
        }
        Ok(())
    }

    /// Builds the client-facing [`Event::CoarseLocationUpdate`] from a
    /// `CoarseLocationUpdate` received on the circuit `from`, tagged with that
    /// circuit's source region. The same message arrives on the root circuit and
    /// on each child (neighbour) circuit; its `x`/`y` are region-local, so the
    /// region handle lets a consumer place a neighbour region's dots into world
    /// space (R24). The region resolves to [`RegionHandle(0)`] if the circuit is
    /// not (yet) associated with a region.
    fn coarse_location_event(
        &self,
        from: SocketAddr,
        update: &sl_wire::messages::CoarseLocationUpdate,
    ) -> Event {
        let locations = update
            .agent_data
            .iter()
            .zip(update.location.iter())
            .map(|(agent, location)| CoarseLocation {
                agent_id: AgentKey::from(agent.agent_id),
                x: location.x,
                y: location.y,
                z: u16::from(location.z).saturating_mul(4),
            })
            .collect();
        let region_handle = self
            .circuit_id_for(from)
            .and_then(|circuit_id| self.world.region_handle(circuit_id))
            .unwrap_or(RegionHandle(0));
        Event::CoarseLocationUpdate {
            locations,
            you: index_into(update.index.you),
            prey: index_into(update.index.prey),
            region_handle,
        }
    }

    /// Starts the [`ObjectStreamBatch`] of a message of `form` that came from
    /// `from`, to be emitted ahead of whatever events the message's objects
    /// give rise to.
    fn open_object_batch(
        &self,
        from: SocketAddr,
        form: ObjectUpdateForm,
        region_handle: RegionHandle,
    ) -> OpenObjectBatch {
        OpenObjectBatch {
            at: self.events.len(),
            circuit: self.circuit_id_for(from),
            child: self.children.contains_key(&from),
            form,
            region_handle,
            entries: Vec::new(),
        }
    }

    /// Handles the object/scene-graph messages (full / compressed / cached /
    /// terse updates, `KillObject`, `ObjectProperties`) and the per-object
    /// replies and script requests (`PayPriceReply`, `ObjectPropertiesFamily`,
    /// `ScriptRunningReply`, `ScriptDialog`, `ScriptQuestion`) that arrive on the
    /// root *and* child circuits, keyed by the source simulator `from`. Returns `true`
    /// if `message` was an object message (and thus fully handled here).
    ///
    /// `sequence`, the number of the packet carrying `message`, orders an
    /// update against a kill of the same object: an update the region sent
    /// before its `KillObject` is dropped
    /// ([`update_predates_kill`](Self::update_predates_kill)).
    fn try_dispatch_object(
        &mut self,
        from: SocketAddr,
        sequence: SequenceNumber,
        message: &AnyMessage,
        now: Instant,
    ) -> Result<bool, Error> {
        match message {
            AnyMessage::ObjectUpdate(update) => {
                let region_handle = RegionHandle(update.region_data.region_handle);
                self.note_time_dilation(from, region_handle, update.region_data.time_dilation);
                let mut batch = self.open_object_batch(from, ObjectUpdateForm::Full, region_handle);
                for block in &update.object_data {
                    let local_id = RegionLocalObjectId(block.id);
                    batch.name(self, local_id);
                    if self.update_predates_kill(from, sequence, local_id, now) {
                        continue;
                    }
                    self.upsert_object(from, now, object_from_full_update(block, region_handle)?);
                }
                batch.close(self);
            }
            AnyMessage::ObjectUpdateCompressed(update) => {
                let region_handle = RegionHandle(update.region_data.region_handle);
                self.note_time_dilation(from, region_handle, update.region_data.time_dilation);
                let mut batch =
                    self.open_object_batch(from, ObjectUpdateForm::Compressed, region_handle);
                for block in &update.object_data {
                    if let Some(object) = crate::object_update::compressed_object(
                        &block.data,
                        region_handle,
                        block.update_flags,
                    ) {
                        batch.name(self, object.local_id);
                        if self.update_predates_kill(from, sequence, object.local_id, now) {
                            continue;
                        }
                        self.upsert_object(from, now, object);
                    }
                }
                batch.close(self);
            }
            AnyMessage::ObjectUpdateCached(update) => {
                self.note_time_dilation(
                    from,
                    RegionHandle(update.region_data.region_handle),
                    update.region_data.time_dilation,
                );
                // We keep no persistent object cache across sessions, so any entry
                // not already held with a matching CRC is a miss; fetch the full
                // update for the misses (a full `ObjectUpdate` follows).
                let cached = self
                    .circuit_id_for(from)
                    .and_then(|circuit_id| self.world.objects_in(circuit_id));
                let mut entries = Vec::with_capacity(update.object_data.len());
                let mut misses = Vec::new();
                let mut reflagged = Vec::new();
                for block in &update.object_data {
                    let local_id = RegionLocalObjectId(block.id);
                    let held = cached.and_then(|sim| sim.get(&local_id));
                    let hit = held.is_some_and(|object| object.crc == block.crc);
                    if !hit {
                        misses.push(local_id);
                    }
                    // A hit still carries the object's update flags, which
                    // the CRC does not cover: the agent-relative bits (you
                    // own it, may modify, copy) can change while the object
                    // does not, and the reference loads them on every hit
                    // (`LLViewerRegion::probeCache` → `loadFlags`). All ones
                    // is its "invalid" marker and is ignored, as there.
                    if hit
                        && block.update_flags != u32::MAX
                        && held.is_some_and(|object| object.update_flags != block.update_flags)
                    {
                        reflagged.push((local_id, block.update_flags));
                    }
                    entries.push(ObjectStreamEntry {
                        local_id,
                        known: held.is_some(),
                        crc: Some(block.crc),
                        cache_hit: Some(hit),
                    });
                }
                let mut batch = self.open_object_batch(
                    from,
                    ObjectUpdateForm::Cached,
                    RegionHandle(update.region_data.region_handle),
                );
                batch.entries = entries;
                if let Some(circuit_id) = self.circuit_id_for(from) {
                    for (local_id, flags) in reflagged {
                        let Some(object) = self
                            .world
                            .objects_in_mut(circuit_id)
                            .and_then(|sim| sim.get_mut(&local_id))
                        else {
                            continue;
                        };
                        tracing::debug!(
                            local_id = local_id.0,
                            full_id = %object.full_id.uuid(),
                            was = format_args!("{:#010x}", object.update_flags),
                            now = format_args!("{flags:#010x}"),
                            "a cache hit changed an object's update flags"
                        );
                        object.update_flags = flags;
                        let changed = Box::new(object.clone());
                        self.events.push_back(Event::ObjectUpdated(changed));
                    }
                }
                batch.close(self);
                // A probe sent before the object's kill must not fetch it back.
                misses
                    .retain(|&local_id| !self.update_predates_kill(from, sequence, local_id, now));
                self.request_object_ids(from, &misses, now);
            }
            AnyMessage::ImprovedTerseObjectUpdate(update) => {
                self.note_time_dilation(
                    from,
                    RegionHandle(update.region_data.region_handle),
                    update.region_data.time_dilation,
                );
                // Terse updates carry only motion. Apply to known objects; for
                // unknown ones (which lack identity here), fetch the full update.
                let mut misses = Vec::new();
                let mut batch = self.open_object_batch(
                    from,
                    ObjectUpdateForm::Terse,
                    RegionHandle(update.region_data.region_handle),
                );
                for block in &update.object_data {
                    let Some(terse) = crate::object_update::terse_update(&block.data) else {
                        continue;
                    };
                    let local_id = terse.local_id;
                    batch.name(self, local_id);
                    let texture_entry =
                        crate::object_update::terse_texture_entry(&block.texture_entry);
                    if !self.apply_terse_update(from, terse, texture_entry) {
                        misses.push(local_id);
                    }
                }
                batch.close(self);
                // A killed object is no longer held, so its late motion would
                // otherwise read as a miss and fetch it back.
                misses
                    .retain(|&local_id| !self.update_predates_kill(from, sequence, local_id, now));
                self.request_object_ids(from, &misses, now);
            }
            AnyMessage::KillObject(kill) => {
                let Some(circuit_id) = self.circuit_id_for(from) else {
                    return Ok(true);
                };
                let region_handle = self
                    .world
                    .region_handle(circuit_id)
                    .unwrap_or(RegionHandle(0));
                let mut batch = self.open_object_batch(from, ObjectUpdateForm::Kill, region_handle);
                for block in &kill.object_data {
                    batch.name(self, RegionLocalObjectId(block.id));
                }
                batch.close(self);
                // A kill names what the simulator stops telling the viewer
                // about, and Second Life names a linkset's root alone when the
                // linkset goes out of range: everything hanging off the root
                // goes with it, as in the reference viewer. Left behind, the
                // children would answer the simulator's cache probes when the
                // linkset comes back, and stand in the scene without a root
                // meanwhile.
                let mut going: Vec<RegionLocalObjectId> = Vec::new();
                for block in &kill.object_data {
                    let id = RegionLocalObjectId(block.id);
                    for dependent in self
                        .world
                        .dependents_of(ScopedObjectId::new(circuit_id, id))
                    {
                        if !going.contains(&dependent) {
                            going.push(dependent);
                        }
                    }
                    if !going.contains(&id) {
                        going.push(id);
                    }
                }
                for id in going {
                    // Remembered so an update the region sent before this kill,
                    // arriving behind it as a resend, cannot bring it back.
                    self.world
                        .note_kill(ScopedObjectId::new(circuit_id, id), sequence, now);
                    let removed = self
                        .world
                        .remove_object(ScopedObjectId::new(circuit_id, id));
                    let region_handle = removed
                        .as_ref()
                        .map_or(RegionHandle(0), |object| object.region_handle);
                    // The object (or detached attachment, whose detach echoes a
                    // `KillObject`) is gone; drop any permission grants on it.
                    if let Some(full_id) = removed.as_ref().map(|object| object.full_id) {
                        self.script_grants
                            .retain(|holder, _| holder.task_id != full_id);
                    }
                    self.events.push_back(Event::ObjectRemoved {
                        region_handle,
                        local_id: ScopedObjectId::new(circuit_id, id),
                    });
                }
            }
            AnyMessage::ObjectProperties(props) => {
                let circuit_id = self.circuit_id_for(from);
                for block in &props.object_data {
                    let properties = object_properties(block)?;
                    if let Some(object) = circuit_id
                        .and_then(|circuit_id| self.world.objects_in_mut(circuit_id))
                        .and_then(|sim| {
                            sim.values_mut()
                                .find(|object| object.full_id == properties.object_id)
                        })
                    {
                        object.properties = Some(properties.clone());
                    }
                    self.events
                        .push_back(Event::ObjectProperties(Box::new(properties)));
                }
            }
            AnyMessage::LayerData(layer) => {
                self.dispatch_terrain(from, layer.layer_id.r#type, &layer.layer_data.data);
            }
            // A GLTF (PBR) material override for an object in this sim, pushed as
            // a `GenericStreamingMessage`. Only the override method is ours;
            // other streaming methods are ignored (but still consumed here).
            AnyMessage::GenericStreamingMessage(message)
                if message.method_data.method == GLTF_MATERIAL_OVERRIDE_METHOD =>
            {
                if let Ok(decoded) = parse_gltf_material_override(&message.data_block.data) {
                    let circuit_id = self.circuit_id_for(from).unwrap_or_default();
                    let region_handle = self
                        .world
                        .region_handle(circuit_id)
                        .unwrap_or(RegionHandle(0));
                    self.events.push_back(Event::GltfMaterialOverride {
                        region_handle,
                        local_id: ScopedObjectId::new(circuit_id, decoded.local_id),
                        faces: decoded.faces,
                        overrides: decoded.overrides,
                    });
                }
            }
            // Replies about one object — its pay layout, its condensed
            // properties, a script's running state — come from the simulator
            // that was asked, which for an object in a neighbour region is that
            // neighbour's child circuit (see `Session::circuit_for_object`).
            // An object's pay-button layout, in reply to a `RequestPayPrice`.
            AnyMessage::PayPriceReply(reply) => {
                self.events.push_back(Event::PayPriceReply {
                    object_id: ObjectKey::from(reply.object_data.object_id),
                    default_pay_price: reply.object_data.default_pay_price,
                    pay_buttons: reply
                        .button_data
                        .iter()
                        .map(|button| button.pay_button)
                        .collect(),
                });
            }
            // An object's condensed broadcast properties, in reply to a
            // `RequestObjectPropertiesFamily`.
            AnyMessage::ObjectPropertiesFamily(reply) => {
                let data = &reply.object_data;
                self.events.push_back(Event::ObjectPropertiesFamily {
                    properties: ObjectPropertiesFamily {
                        request_flags: data.request_flags,
                        object_id: ObjectKey::from(data.object_id),
                        owner: crate::types::object_owner_from_wire(data.owner_id, data.group_id),
                        group: crate::types::group_from_wire(data.group_id),
                        permissions: Permissions5 {
                            base: Permissions::from_bits(data.base_mask),
                            owner: Permissions::from_bits(data.owner_mask),
                            group: Permissions::from_bits(data.group_mask),
                            everyone: Permissions::from_bits(data.everyone_mask),
                            next_owner: Permissions::from_bits(data.next_owner_mask),
                        },
                        ownership_cost: crate::types::linden_from_wire(
                            "OwnershipCost",
                            data.ownership_cost,
                        )?,
                        sale_type: data.sale_type,
                        sale_price: crate::types::linden_price_from_wire(
                            data.sale_type != 0,
                            "SalePrice",
                            data.sale_price,
                        )?,
                        category: data.category,
                        last_owner_id: data.last_owner_id,
                        name: trimmed_string(&data.name),
                        description: trimmed_string(&data.description),
                    },
                });
            }
            AnyMessage::ScriptRunningReply(reply) => {
                let script = &reply.script;
                self.events.push_back(Event::ScriptRunning {
                    object_id: ObjectKey::from(script.object_id),
                    item_id: InventoryKey::from(script.item_id),
                    running: script.running,
                });
            }
            // A script's dialog and permission question come from the region
            // the scripted object is in — a neighbour's on its child circuit —
            // and the answer must go back to that simulator, so the arrival
            // circuit is remembered per object for the reply.
            AnyMessage::ScriptDialog(dialog) => {
                let dialog = script_dialog(dialog);
                self.note_script_request_circuit(from, dialog.object_id);
                self.events.push_back(Event::ScriptDialog(Box::new(dialog)));
            }
            AnyMessage::ScriptQuestion(question) => {
                let request = script_permission_request(question);
                self.note_script_request_circuit(from, request.task_id);
                self.events
                    .push_back(Event::ScriptPermissionRequest(Box::new(request)));
            }
            // Transient HUD effects from other avatars (look-at / point-at gaze,
            // beams, …). Each effect's `TypeData` is decoded into a typed
            // `ViewerEffectData` (unknown layouts stay raw). Second Life sends
            // the effects of avatars standing in a neighbouring region down
            // that region's child circuit; their positions are global, so they
            // need no region to be read.
            AnyMessage::ViewerEffect(effect) => {
                let effects = effect
                    .effect
                    .iter()
                    .map(|block| {
                        let effect_type = ViewerEffectType::from_code(block.r#type);
                        ViewerEffect {
                            id: block.id,
                            agent_id: AgentKey::from(block.agent_id),
                            effect_type,
                            duration: block.duration,
                            color: block.color,
                            data: ViewerEffectData::from_wire(effect_type, &block.type_data),
                        }
                    })
                    .collect();
                self.events.push_back(Event::ViewerEffect(effects));
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Decodes a `LayerData` payload received from simulator `from`, caching each
    /// patch (keyed by layer and grid position) and emitting the message whole
    /// as an [`Event::TerrainLayerBatch`] followed by an
    /// [`Event::TerrainPatch`] per patch. `message_layer` is the message's own
    /// `LayerID.Type`. Best-effort: a malformed group header is ignored.
    fn dispatch_terrain(&mut self, from: SocketAddr, message_layer: u8, data: &[u8]) {
        let Some((stride, patch_size, _code)) = terrain::group_header(data) else {
            return;
        };
        let Some((layer, patches)) = terrain::decode_layer(data) else {
            return;
        };
        let Some(circuit_id) = self.circuit_id_for(from) else {
            return;
        };
        let region_handle = self
            .world
            .region_handle(circuit_id)
            .unwrap_or(RegionHandle(0));
        let batch = TerrainLayerBatch {
            region_handle,
            child: self.children.contains_key(&from),
            message_layer: TerrainLayerType::from_code(message_layer),
            layer,
            stride,
            patch_size,
            payload_len: data.len(),
            patches: patches
                .iter()
                .map(|decoded| TerrainPatchHeader {
                    patch_x: decoded.patch_x,
                    patch_y: decoded.patch_y,
                    prequant: decoded.prequant,
                    word_bits: decoded.word_bits,
                    dc_offset: decoded.dc_offset,
                    range: decoded.range,
                })
                .collect(),
        };
        let cache = self.world.terrain_in_or_default(circuit_id);
        let mut emit = Vec::with_capacity(patches.len());
        let wind_layer = matches!(
            layer,
            TerrainLayerType::Wind | TerrainLayerType::WindExtended
        );
        for (index, decoded) in patches.into_iter().enumerate() {
            let patch = terrain::into_terrain_patch(decoded, layer, region_handle);
            // A wind message's patches share a position and differ by their
            // place in it (see `SimTerrain`).
            let component = if wind_layer {
                u8::try_from(index).unwrap_or(u8::MAX)
            } else {
                0
            };
            cache.insert(
                (layer.code(), patch.patch_x, patch.patch_y, component),
                patch.clone(),
            );
            emit.push(patch);
        }
        let wind = wind_layer
            .then(|| RegionWind::from_patches(region_handle, &emit))
            .flatten();
        self.events
            .push_back(Event::TerrainLayerBatch(Box::new(batch)));
        for patch in emit {
            self.events.push_back(Event::TerrainPatch(Box::new(patch)));
        }
        if let Some(wind) = wind {
            self.events.push_back(Event::RegionWind(Box::new(wind)));
        }
    }

    /// Records the `RegionData.TimeDilation` carried by an object-update message
    /// from simulator `from`, emitting [`Event::TimeDilation`] when the raw value
    /// differs from the last one seen for that sim (so a steady region does not
    /// re-emit on every update). `raw` is the 16-bit wire value; the event carries
    /// the `0.0`..=`1.0` fraction.
    fn note_time_dilation(&mut self, from: SocketAddr, region_handle: RegionHandle, raw: u16) {
        let Some(circuit_id) = self.circuit_id_for(from) else {
            return;
        };
        if !self.world.note_time_dilation(circuit_id, raw) {
            return;
        }
        self.events.push_back(Event::TimeDilation {
            region_handle,
            dilation: f32::from(raw) / f32::from(u16::MAX),
        });
    }

    /// Keeps the sit state in step with the agent's own avatar object from
    /// the root region, as the reference viewer does by its avatar's parent
    /// (`LLViewerObject::processUpdateMessage` seating or unseating it as
    /// the `ParentID` changes): a simulator that stands the agent up itself
    /// — a script's `llUnSit`, the seat gone, a teleport — says so only by
    /// sending the avatar with no parent, and one that seats it without a
    /// request (`llSitOnLink`) only by sending it as the seat's child. A
    /// pending request is left to its `AvatarSitResponse`.
    fn follow_own_parent(&mut self, circuit_id: CircuitId, object: &Object) {
        if self
            .circuit
            .as_ref()
            .is_none_or(|root| root.id != circuit_id)
        {
            return;
        }
        match self.sit {
            SitState::Seated { .. } if object.parent_id == RegionLocalObjectId(0) => {
                self.sit = SitState::NotSitting;
            }
            SitState::NotSitting if object.parent_id != RegionLocalObjectId(0) => {
                if let Some(seat) = self
                    .world
                    .object(ScopedObjectId::new(circuit_id, object.parent_id))
                {
                    self.sit = SitState::Seated { on: seat.full_id };
                }
            }
            SitState::NotSitting | SitState::AwaitingResponse { .. } | SitState::Seated { .. } => {}
        }
    }

    /// Inserts or refreshes a scene object in the cache for simulator `from`,
    /// emitting [`Event::ObjectAdded`] for a newly seen local id or
    /// [`Event::ObjectUpdated`] for one already cached. Any previously merged
    /// [`properties`](Object::properties) are preserved across a refresh that
    /// does not carry its own.
    fn upsert_object(&mut self, from: SocketAddr, now: Instant, mut object: Object) {
        let Some(circuit_id) = self.circuit_id_for(from) else {
            return;
        };
        // Stamp the object with the circuit it was learned on so a caller can
        // build a [`ScopedObjectId`] from it (via [`Object::scoped_id`]).
        object.circuit = circuit_id;
        // Remember this circuit's region handle so terrain patches (whose
        // `LayerData` message carries no handle) can be labelled with it.
        if object.region_handle != RegionHandle(0) {
            self.world.note_region(circuit_id, object.region_handle);
        }
        // Record our own avatar's region-local id the first time its object is
        // seen on this circuit, so attachments (objects parented to it) can later
        // be recognised when classifying script-permission holders.
        if object.pcode == crate::types::pcode::AVATAR
            && self
                .agent_id()
                .is_some_and(|agent| agent.uuid() == object.full_id.uuid())
        {
            self.note_own_avatar(circuit_id, object.local_id);
            self.follow_own_parent(circuit_id, &object);
        }
        // This object arrived: clear any outstanding parent-request for it (a
        // child waiting on it can now resolve, and a later re-orphan re-requests).
        self.world.forget_parent_request(object.scoped_id());
        // Whether it references a parent we do not (yet) track — an out-of-order
        // or dropped root update, which would otherwise strand every child of that
        // root (worn attachments never resolve their wearer and never render).
        let parent_local = object.parent_id;
        let parent_missing = parent_local != RegionLocalObjectId(0)
            && self
                .world
                .object(ScopedObjectId::new(circuit_id, parent_local))
                .is_none();
        match self.world.object(object.scoped_id()) {
            Some(existing) => {
                if object.properties.is_none() {
                    object.properties.clone_from(&existing.properties);
                }
                let _previous = self.world.insert_object(circuit_id, object.clone());
                self.events
                    .push_back(Event::ObjectUpdated(Box::new(object)));
            }
            None => {
                // The same object cached on another circuit has **moved** here
                // (an avatar and its attachments on a neighbour teleport or a
                // crossing): the old copy is superseded — the reference's
                // full-id-keyed object list just moves it. The arrival is
                // announced before the stale copy's removal, so a consumer
                // keyed by the object itself (an avatar, by its agent) sees it
                // continue under the new id rather than vanish and respawn.
                let stale = self
                    .world
                    .copy_elsewhere(object.full_id, circuit_id)
                    .and_then(|stale| Some((stale, self.world.supersede(stale)?)));
                let _previous = self.world.insert_object(circuit_id, object.clone());
                self.events.push_back(Event::ObjectAdded(Box::new(object)));
                if let Some((stale, removed)) = stale {
                    self.events.push_back(Event::ObjectRemoved {
                        region_handle: removed.region_handle,
                        local_id: stale,
                    });
                }
            }
        }
        // Ask the simulator to (re)send the unknown parent so the child's linkset /
        // attachment chain can resolve. The reference viewer only files such a
        // child as an orphan (`LLViewerObjectList::orphanize`) and waits for the
        // parent to turn up on its own; asking outright is what got a worn
        // attachment whose root update was lost to render at all. Only the first
        // request goes out here: a repeat of the same child must not flood a
        // region streaming many children of one missing root, and the re-asks
        // belong to the timer loop (`reask_missing_parents`), which also reaches
        // the children that never update again.
        if parent_missing {
            let parent = ScopedObjectId::new(circuit_id, parent_local);
            if self.world.request_parent(parent, now) {
                self.request_object_ids(from, &[parent_local], now);
            }
        }
    }

    /// Re-asks for every parent object that is due again
    /// ([`ParentRequest::next_ask`]) and that a tracked child still names, one
    /// `RequestMultipleObjects` per circuit; forgets a parent no tracked object
    /// names any more, since nothing is left waiting on it.
    ///
    /// Says so once, at [`PARENT_REQUEST_WARN_ATTEMPTS`], when a parent keeps
    /// going unanswered: everything hanging off it stays invisible meanwhile,
    /// and the count of its orphans is what tells a stray prim from a whole
    /// outfit.
    fn reask_missing_parents(&mut self, now: Instant) {
        let due = self.world.parent_requests_due(now);
        if due.is_empty() {
            return;
        }
        let mut asks: BTreeMap<CircuitId, Vec<RegionLocalObjectId>> = BTreeMap::new();
        for parent in due {
            let orphans = self.world.orphans_of(parent);
            if orphans == 0 {
                self.world.forget_parent_request(parent);
                continue;
            }
            let Some(request) = self.world.parent_request_mut(parent) else {
                continue;
            };
            request.asked = now;
            request.attempts = request.attempts.saturating_add(1);
            if request.attempts == PARENT_REQUEST_WARN_ATTEMPTS {
                tracing::warn!(
                    %parent,
                    orphans,
                    "parent object still not sent after {PARENT_REQUEST_WARN_ATTEMPTS} requests; \
                     its children stay unresolved"
                );
            }
            asks.entry(parent.circuit).or_default().push(parent.id);
        }
        for (circuit_id, local_ids) in asks {
            if let Some(addr) = self.circuit_addr_of(circuit_id) {
                self.request_object_ids(addr, &local_ids, now);
            }
        }
    }

    /// The earliest instant [`Self::reask_missing_parents`] has a parent to ask
    /// for again, merged into [`Self::poll_timeout`].
    fn next_parent_reask(&self) -> Option<Instant> {
        self.world.next_parent_reask()
    }

    /// The simulator address of the live circuit (root or child) whose instance
    /// is `circuit_id`, if one is.
    fn circuit_addr_of(&self, circuit_id: CircuitId) -> Option<SocketAddr> {
        self.circuit
            .iter()
            .chain(self.children.values())
            .find(|circuit| circuit.id == circuit_id)
            .map(|circuit| circuit.sim_addr)
    }

    /// Records the agent's own avatar region-local id for circuit `circuit_id`
    /// the first time it is observed (set-once): a region-local id is stable for
    /// the life of a circuit, so a later observation never overwrites it. Fed by
    /// the object-update path ([`Session::upsert_object`]) and the
    /// `AgentMovementComplete` backstop.
    fn note_own_avatar(&mut self, circuit_id: CircuitId, local_id: RegionLocalObjectId) {
        self.world.note_own_avatar(circuit_id, local_id);
    }

    /// Scans circuit `circuit_id`'s object cache for the agent's own avatar
    /// object — an avatar (`pcode::AVATAR`) whose `full_id` is the agent's id —
    /// returning its region-local id if present. Used by the
    /// `AgentMovementComplete` backstop, which carries no region-local id of its
    /// own, to learn the own-avatar id from an avatar object that was cached
    /// before the slot could be filled.
    fn cached_own_avatar_local_id(&self, circuit_id: CircuitId) -> Option<RegionLocalObjectId> {
        let agent = self.agent_id()?;
        self.world
            .objects_in(circuit_id)?
            .values()
            .find_map(|object| {
                (object.pcode == crate::types::pcode::AVATAR
                    && object.full_id.uuid() == agent.uuid())
                .then_some(object.local_id)
            })
    }

    /// Finds a cached object by its persistent global id ([`ObjectKey`]),
    /// scanning every circuit's cache (there is no by-`full_id` index; only
    /// nearby objects are cached, so the scan is small). Used by
    /// [`Session::holder_kind`] to classify a script-permission holder.
    fn object_by_full_id(&self, full_id: ObjectKey) -> Option<&Object> {
        self.world
            .objects()
            .find(|object| object.full_id == full_id)
    }

    /// Classifies the holder of a script-permission grant from the object cache:
    /// whether the holding object `task_id` is one of *this* agent's attachments
    /// or an in-world object, plus the circuit it was found on (for reset
    /// scoping).
    ///
    /// A holder is an [`HolderKind::Attachment`] iff its cached object is an
    /// attachment ([`Object::attachment_point`] is set) *and* it is parented, on
    /// the same circuit, to our own avatar (the B1.5 cached own-avatar
    /// region-local id). Anything else — an in-world prim, another avatar's
    /// attachment, or a holder not in the cache — is [`HolderKind::InWorld`], the
    /// conservative default (it is then cleared on the next teleport rather than
    /// kept forever).
    fn holder_kind(&self, task_id: ObjectKey) -> (HolderKind, Option<CircuitId>) {
        let Some(object) = self.object_by_full_id(task_id) else {
            return (HolderKind::InWorld, None);
        };
        let circuit = object.circuit;
        let parented_to_us = object.parent_id != RegionLocalObjectId(0)
            && self.world.own_avatar(circuit) == Some(object.parent_id);
        let kind = if object.attachment_point().is_some() && parented_to_us {
            HolderKind::Attachment
        } else {
            HolderKind::InWorld
        };
        (kind, Some(circuit))
    }

    /// Drops every in-world script-permission grant, keeping the attachment
    /// grants. Called at the two real-teleport unseat sites (a left-behind
    /// in-world object is in the old simulator and unreachable; an attachment
    /// crosses the border with the avatar). Mirrors the [`SitState`] reset
    /// precedent — only the real-teleport sites call this, not a sit/stand.
    fn drop_inworld_grants(&mut self) {
        self.script_grants
            .retain(|_, grant| matches!(grant.kind, HolderKind::Attachment));
    }

    /// Folds one `ScriptControlChange` block into the session-global
    /// taken-controls tracker: a [`ScriptControlAction::Take`] increments each
    /// named control bit's count, a [`ScriptControlAction::Release`] saturating-
    /// decrements it (the key removed at zero). The `pass_to_agent` flag selects
    /// the map, mirroring the viewer's two counts. A release for an untracked bit
    /// is a no-op (never goes negative). Touches no grant — "permission granted"
    /// (the registry) and "controls currently taken" stay separate concerns.
    fn note_taken_controls(
        &mut self,
        action: ScriptControlAction,
        controls: ControlFlags,
        pass_to_agent: bool,
    ) {
        let counts = if pass_to_agent {
            &mut self.taken_controls.passed_on
        } else {
            &mut self.taken_controls.consumed
        };
        for bit in iter_bits(controls) {
            match action {
                ScriptControlAction::Take => {
                    let count = counts.entry(bit).or_insert(0);
                    *count = count.saturating_add(1);
                }
                ScriptControlAction::Release => {
                    if let Some(count) = counts.get_mut(&bit) {
                        *count = count.saturating_sub(1);
                        if *count == 0 {
                            counts.remove(&bit);
                        }
                    }
                }
            }
        }
    }

    /// Applies a terse update to an object already cached for simulator `from`,
    /// emitting [`Event::ObjectUpdated`]. Carries the object's new motion and
    /// state, plus the trailing raw `TextureEntry` blob when the simulator flagged
    /// the update with a texture/colour change (`texture_entry`, otherwise `None`,
    /// which leaves the cached entry untouched). Returns `false` if the object is
    /// not cached (the caller should fetch its full update).
    fn apply_terse_update(
        &mut self,
        from: SocketAddr,
        update: crate::object_update::TerseUpdate,
        texture_entry: Option<Vec<u8>>,
    ) -> bool {
        let Some(circuit_id) = self.circuit_id_for(from) else {
            return false;
        };
        let Some(object) = self
            .world
            .objects_in_mut(circuit_id)
            .and_then(|sim| sim.get_mut(&update.local_id))
        else {
            return false;
        };
        object.state = update.state;
        object.motion = update.motion;
        if let Some(texture_entry) = texture_entry {
            object.texture_entry = texture_entry;
        }
        let snapshot = object.clone();
        self.events
            .push_back(Event::ObjectUpdated(Box::new(snapshot)));
        true
    }

    /// Whether an update for `local_id` from the region at `from`, carried by
    /// the packet numbered `sequence`, was sent before that region killed the
    /// object — a resend of a lost packet overtaken by the kill, or a reordered
    /// one. Such an update is dropped — the guard Firestorm carries compiled
    /// out (`IGNORE_DEAD` in `llviewerobjectlist.cpp`). Left in, it would put
    /// the killed object back in the scene with nothing to remove it again.
    fn update_predates_kill(
        &mut self,
        from: SocketAddr,
        sequence: SequenceNumber,
        local_id: RegionLocalObjectId,
        now: Instant,
    ) -> bool {
        let Some(circuit) = self.circuit_id_for(from) else {
            return false;
        };
        let stale =
            self.world
                .sent_before_kill(ScopedObjectId::new(circuit, local_id), sequence, now);
        if stale {
            tracing::debug!(
                %from,
                ?local_id,
                %sequence,
                "dropping an object update the region sent before killing the object"
            );
        }
        stale
    }

    /// Sends a `RequestMultipleObjects` (full cache-miss) for the given local ids
    /// on the circuit at `from` (root or child). Best-effort: a missing circuit or
    /// encode failure is ignored (these are speculative fetches driven by the
    /// simulator's stream).
    fn request_object_ids(
        &mut self,
        from: SocketAddr,
        local_ids: &[RegionLocalObjectId],
        now: Instant,
    ) {
        // A copy superseded by the same object's arrival elsewhere is not asked
        // for again: re-sent, it would supersede the live copy in turn.
        let local_ids: Vec<RegionLocalObjectId> = match self.circuit_id_for(from) {
            Some(circuit_id) => local_ids
                .iter()
                .copied()
                .filter(|id| {
                    !self
                        .world
                        .is_superseded(ScopedObjectId::new(circuit_id, *id))
                })
                .collect(),
            None => local_ids.to_vec(),
        };
        if local_ids.is_empty() {
            return;
        }
        if let Some(circuit) = self.circuit_mut(from) {
            let _ignored = circuit.send_request_multiple_objects(&local_ids, now);
        }
    }

    /// Returns a mutable reference to the circuit at `addr`, whether it is the
    /// root or a child circuit.
    fn circuit_mut(&mut self, addr: SocketAddr) -> Option<&mut Circuit> {
        if self.circuit.as_ref().map(|c| c.sim_addr) == Some(addr) {
            self.circuit.as_mut()
        } else {
            self.children.get_mut(&addr)
        }
    }

    /// Mints a fresh [`CircuitId`] for a newly established circuit instance,
    /// advancing the monotonic counter (skipping the zero sentinel on the
    /// astronomically unlikely wrap).
    fn mint_circuit_id(&mut self) -> CircuitId {
        let id = self.next_circuit_id;
        self.next_circuit_id = self.next_circuit_id.checked_add(1).unwrap_or(1);
        CircuitId(id)
    }

    /// The [`CircuitId`] of the circuit at `addr` (root or child), if one is
    /// live. Used to key the per-circuit caches from an inbound message's
    /// source address.
    fn circuit_id_for(&self, addr: SocketAddr) -> Option<CircuitId> {
        if let Some(root) = self.circuit.as_ref()
            && root.sim_addr == addr
        {
            return Some(root.id);
        }
        self.children.get(&addr).map(|child| child.id)
    }

    /// A mutable reference to the live circuit (root or child) with the given
    /// [`CircuitId`], or `None` if no such circuit is established (a stale id
    /// from a torn-down circuit).
    fn circuit_by_id_mut(&mut self, id: CircuitId) -> Option<&mut Circuit> {
        if let Some(root) = self.circuit.as_mut()
            && root.id == id
        {
            return Some(root);
        }
        self.children.values_mut().find(|child| child.id == id)
    }

    /// The circuit an **object-addressed** send goes out on: the circuit of the
    /// region the object is streamed from — the reference's
    /// `objectp->getRegion()->getHost()` — so an object in a neighbour region
    /// is asked on that neighbour's child circuit, whose simulator is the only
    /// one that knows the object. An object this session has not streamed (or
    /// whose circuit has since gone) falls back to the root circuit, the region
    /// the agent is in.
    fn circuit_for_object(&mut self, object: ObjectKey) -> Result<&mut Circuit, Error> {
        let scope = self.object_by_full_id(object).map(|object| object.circuit);
        self.circuit_or_root(scope)
    }

    /// Which region's simulator answers for `object`: the region it is streamed
    /// from — the reference's `objectp->getRegion()` — so a driver can send an
    /// object-addressed **capability** request (`GetObjectCost`,
    /// `GetObjectPhysicsData`, `ResourceCostSelected`) to that region's
    /// capability map rather than the root's, as
    /// the object-addressed UDP requests are. An object this session
    /// has not streamed, or whose neighbour circuit has since gone, is
    /// answered by the root region, the one the agent is in.
    #[must_use]
    pub fn object_region(&self, object: ObjectKey) -> ObjectRegion {
        let Some(circuit) = self.object_by_full_id(object).map(|object| object.circuit) else {
            return ObjectRegion::Root;
        };
        self.children
            .values()
            .find(|child| child.id == circuit)
            .map_or(ObjectRegion::Root, |child| {
                ObjectRegion::Neighbour(child.sim_addr)
            })
    }

    /// Whether a child circuit to the neighbouring simulator at `sim` is still
    /// established — lets a driver drop state it keeps per neighbour (such as
    /// its capability map) once the neighbour is gone.
    #[must_use]
    pub fn has_neighbour(&self, sim: SocketAddr) -> bool {
        self.children.contains_key(&sim)
    }

    /// The circuit a **reply to a script's request** goes out on: the circuit
    /// the request (`ScriptDialog` / `ScriptQuestion`) arrived on — the
    /// reference's `LLHost(notification["payload"]["sender"])` — so a
    /// neighbour region's script hears its answer. A request this session has
    /// no record of falls back to the object's own region, then to the root.
    fn circuit_for_script_reply(&mut self, object: ObjectKey) -> Result<&mut Circuit, Error> {
        let scope = self
            .world
            .script_request_circuit(object)
            .or_else(|| self.object_by_full_id(object).map(|object| object.circuit));
        self.circuit_or_root(scope)
    }

    /// Remembers that `object`'s script request arrived from simulator `from`,
    /// for [`Session::circuit_for_script_reply`].
    fn note_script_request_circuit(&mut self, from: SocketAddr, object: ObjectKey) {
        if let Some(circuit) = self.circuit_id_for(from) {
            self.world.note_script_request_circuit(object, circuit);
        }
    }

    /// The live circuit `scope` names, or the root circuit when `scope` is
    /// `None` or names a circuit that is no longer established.
    fn circuit_or_root(&mut self, scope: Option<CircuitId>) -> Result<&mut Circuit, Error> {
        let live = scope.filter(|id| {
            self.circuit.as_ref().is_some_and(|root| root.id == *id)
                || self.children.values().any(|child| child.id == *id)
        });
        match live {
            Some(id) => self.circuit_by_id_mut(id).ok_or(Error::UnknownCircuit),
            None => self.circuit.as_mut().ok_or(Error::NoCircuit),
        }
    }

    /// Groups a batch of [`ScopedObjectId`]s by the circuit each belongs to, in
    /// first-seen order, so a batch request that spans a region border goes
    /// out as one message per region — the reference's
    /// `LLSelectMgr::sendListToRegions`. Every circuit is checked before any
    /// message is sent, so a stale id fails the whole batch rather than half of
    /// it. An empty batch is an empty list.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] when no circuit is established at all, or
    /// [`Error::UnknownCircuit`] when an id names a circuit since torn down.
    fn group_by_circuit(
        &self,
        scoped: &[ScopedObjectId],
    ) -> Result<Vec<(CircuitId, Vec<RegionLocalObjectId>)>, Error> {
        let mut groups: Vec<(CircuitId, Vec<RegionLocalObjectId>)> = Vec::new();
        for entry in scoped {
            match groups
                .iter_mut()
                .find(|(circuit, _)| *circuit == entry.circuit)
            {
                Some((_, ids)) => ids.push(entry.id),
                None => groups.push((entry.circuit, vec![entry.id])),
            }
        }
        if groups.is_empty() {
            return Ok(groups);
        }
        let Some(root) = self.circuit.as_ref() else {
            return Err(Error::NoCircuit);
        };
        for (circuit, _) in &groups {
            if root.id != *circuit && !self.children.values().any(|child| child.id == *circuit) {
                return Err(Error::UnknownCircuit);
            }
        }
        Ok(groups)
    }

    /// Resolves the circuit a [`ScopedObjectId`] / [`ScopedParcelId`] is scoped
    /// to, for a send. Returns [`Error::NoCircuit`] when no circuit is
    /// established at all (not logged in — so the existing `# Errors` docs hold),
    /// or [`Error::UnknownCircuit`] when a circuit exists but none matches the
    /// scoped id — i.e. the id is stale (captured on a circuit since torn down by
    /// a teleport, region crossing, relogin, or `DisableSimulator`).
    fn circuit_for_scope(&mut self, circuit: CircuitId) -> Result<&mut Circuit, Error> {
        if self.circuit.is_none() {
            return Err(Error::NoCircuit);
        }
        self.circuit_by_id_mut(circuit).ok_or(Error::UnknownCircuit)
    }

    /// The circuit an **avatar-addressed** moderation send goes out on: the
    /// one of the region at `region`, the reference's
    /// `pAgentRegion->getHost()`, or the root circuit for `None`. A region no
    /// live circuit reaches is [`Error::UnknownCircuit`] rather than a fall
    /// back to the root, whose simulator does not know the avatar.
    fn circuit_for_region(&mut self, region: Option<RegionHandle>) -> Result<&mut Circuit, Error> {
        let root = self.circuit.as_ref().ok_or(Error::NoCircuit)?.id;
        let id = match region {
            None => root,
            Some(region) => std::iter::once(root)
                .chain(self.children.values().map(|child| child.id))
                .find(|id| self.world.region_handle(*id) == Some(region))
                .ok_or(Error::UnknownCircuit)?,
        };
        self.circuit_by_id_mut(id).ok_or(Error::UnknownCircuit)
    }

    /// The [`CircuitId`] of the current root circuit, if login has established
    /// one. A driver pairs it with a region-local id to build a
    /// [`ScopedObjectId`] / [`ScopedParcelId`] for the region the agent is in.
    #[must_use]
    pub fn root_circuit_id(&self) -> Option<CircuitId> {
        self.circuit.as_ref().map(|circuit| circuit.id)
    }

    /// The [`RegionHandle`] of the current root region, if login has established
    /// a root circuit. Seeded from the login response's global `region_x` /
    /// `region_y` at login (so it is known before any object update arrives) and
    /// kept current as the root circuit changes region; a driver pairs it with a
    /// region-local position to issue an intra-region
    /// [`Command::Teleport`](crate::Command::Teleport). `None` before login.
    #[must_use]
    pub fn region_handle(&self) -> Option<RegionHandle> {
        self.root_circuit_id()
            .and_then(|circuit| self.world.region_handle(circuit))
    }

    /// The agent's **own** avatar object on the current root circuit, as a
    /// [`ScopedObjectId`], once that avatar's object has been observed (its
    /// `ObjectUpdate` cached, or read back at `AgentMovementComplete`); `None`
    /// before then or when not logged in.
    ///
    /// The region-local id is learned per circuit and is stable for the life of
    /// that circuit (a fresh one is assigned in each region). The session uses it
    /// internally to recognise the agent's own attachments — objects parented to
    /// this avatar — when classifying script-permission holders; a driver may
    /// also pair it with the region's circuit to act on its own avatar object.
    #[must_use]
    pub fn own_avatar_id(&self) -> Option<ScopedObjectId> {
        let circuit = self.circuit.as_ref()?;
        self.world
            .own_avatar(circuit.id)
            .map(|local_id| ScopedObjectId::new(circuit.id, local_id))
    }

    /// The agent's own position in its current region, in region-local
    /// metres, as the reference's `gAgent.getPositionAgent()` reads it: its
    /// own avatar object on the root circuit, composed with the object it sits
    /// on, or — before that object has arrived in the region — where the last
    /// `AgentMovementComplete` placed it. `None` before either is known, or
    /// while the seat it sits on is not cached.
    pub(crate) fn own_region_position(&self) -> Option<Vector> {
        let Some(own) = self.own_avatar_id() else {
            return self.arrival_position.clone();
        };
        let mut object = self.world.object(own)?;
        let mut position = object.motion.position.clone();
        // A seated avatar's position is relative to its parent: walk the chain
        // to the root, rotating each offset into its parent's frame. The bound
        // only guards a malformed cycle; a real chain is one link deep.
        for _ in 0..MAX_PARENT_CHAIN {
            if object.parent_id == RegionLocalObjectId(0) {
                return Some(position);
            }
            object = self
                .world
                .object(ScopedObjectId::new(own.circuit(), object.parent_id))?;
            position = add_vectors(
                &object.motion.position,
                &rotate_vector(&position, &object.motion.rotation),
            );
        }
        None
    }

    /// The position an outgoing instant message with `dialog` states as its
    /// sender's: the agent's own ([`Session::own_region_position`]) for the
    /// dialogs the reference sends it with, zero for the conversational ones it
    /// sends without ([`ImDialog::states_sender_position`]), and zero while the
    /// agent's position is not known.
    pub(crate) fn im_sender_position(&self, dialog: ImDialog) -> Vector {
        dialog
            .states_sender_position()
            .then(|| self.own_region_position())
            .flatten()
            .unwrap_or(ZERO_VECTOR)
    }

    /// Records the flags the region on `circuit` last stated — in its
    /// `RegionHandshake`, a `RegionInfo` or a `SimStats` — so
    /// [`Session::region_blocks_fly`] reads the current region's fly setting
    /// as it stands, not as it stood on arrival.
    fn note_region_flags(&mut self, circuit: CircuitId, flags: RegionFlags) {
        self.world.note_region_flags(circuit, flags);
    }

    /// Whether `region_id`, as a capability reply names it, is a region other
    /// than the one the agent is in. `false` when either side is unknown: a
    /// reply naming no region, or a root region whose handshake has not been
    /// seen, gives nothing to compare.
    fn is_another_regions(&self, region_id: uuid::Uuid) -> bool {
        !region_id.is_nil()
            && self
                .root_circuit_id()
                .and_then(|circuit| self.world.region_id(circuit))
                .is_some_and(|current| !current.is_nil() && current != region_id)
    }

    /// Folds a `ParcelProperties` into the per-circuit parcel cache for `circuit`,
    /// keyed by the parcel's region-local id.
    fn note_parcel(&mut self, circuit: CircuitId, parcel: &ParcelInfo) {
        self.world.note_parcel(circuit, parcel);
    }

    /// Whether the agent's current region blocks flying region-wide (the
    /// `REGION_FLAGS_BLOCK_FLY` bit of the region's flags as last stated — the
    /// region half of the reference viewer's `LLAgent::canFly`). `false` before
    /// the root region's handshake has been seen (flags unknown).
    #[must_use]
    pub fn region_blocks_fly(&self) -> bool {
        self.root_circuit_id()
            .and_then(|circuit| self.world.region_flags(circuit))
            .is_some_and(|flags| flags.contains(RegionFlags::BLOCK_FLY))
    }

    /// The parcel the agent's own avatar currently stands on, resolved from the
    /// own-avatar object's region-local position and each known parcel's
    /// membership [`bitmap`](ParcelInfo::bitmap) (one bit per 4×4 m block).
    /// `None` before the own-avatar object or the covering parcel is known (the
    /// simulator pushes the agent's parcel on region entry / parcel crossing).
    #[must_use]
    pub fn current_parcel(&self) -> Option<&ParcelInfo> {
        let circuit = self.circuit.as_ref()?;
        let local_id = self.world.own_avatar(circuit.id)?;
        let object = self
            .world
            .object(ScopedObjectId::new(circuit.id, local_id))?;
        let parcels = self.world.parcels_in(circuit.id)?;
        let position = &object.motion.position;
        parcels
            .values()
            .find(|parcel| parcel.contains_point(position.x, position.y))
    }

    /// Whether the agent may **start** flying where it currently stands, mirroring
    /// the reference viewer's `LLAgent::canFly`: `false` if the region blocks fly
    /// ([`region_blocks_fly`](Self::region_blocks_fly)), otherwise the current
    /// parcel's `ALLOW_FLY` ([`ParcelInfo::allow_fly`]).
    ///
    /// Unlike the reference (which denies when it has no agent parcel), this is
    /// **permissive** when the parcel is not yet resolved — a take-off should not
    /// be blocked in the window before the simulator's parcel push arrives. Only
    /// a positively-known block (region flag set, or a resolved parcel that
    /// disallows fly) returns `false`.
    #[must_use]
    pub fn can_fly(&self) -> bool {
        if self.region_blocks_fly() {
            return false;
        }
        self.current_parcel().is_none_or(ParcelInfo::allow_fly)
    }

    /// Drops every cached object for the circuit instance `circuit_id` (it has
    /// gone away — retired by `DisableSimulator` or expired on inactivity),
    /// emitting an [`Event::ObjectRemoved`] for each so consumers can prune, plus
    /// an empty [`Event::CoarseLocationUpdate`] for its region so a consumer drops
    /// that region's coarse (minimap) avatar dots too (R24). Both callers rely on
    /// this, so a silently-timed-out neighbour prunes exactly like a cleanly
    /// disabled one.
    fn forget_sim_objects(&mut self, circuit_id: CircuitId) {
        // Capture the region before the handle cache is cleared below, so the
        // coarse-dot prune can name it.
        let region_handle = self.world.region_handle(circuit_id);
        // Reconcile this region's coarse set to nothing so no stale minimap dot
        // is left behind once the region is gone.
        if let Some(region_handle) = region_handle {
            self.events.push_back(Event::CoarseLocationUpdate {
                locations: Vec::new(),
                you: None,
                prey: None,
                region_handle,
            });
        }
        // Drop any permission grants scoped to this retiring (child/neighbour)
        // circuit; the root is never retired this way, so attachment grants
        // (root-scoped) are never dropped here. The grants are the session's,
        // not the world's — everything the cache holds for this circuit goes
        // with `forget_circuit`.
        self.script_grants
            .retain(|_, grant| grant.circuit != Some(circuit_id));
        for object in self.world.forget_circuit(circuit_id).into_values() {
            self.events.push_back(Event::ObjectRemoved {
                region_handle: object.region_handle,
                local_id: ScopedObjectId::new(circuit_id, object.local_id),
            });
        }
    }

    /// Acts on a decoded inbound message received on the root circuit `from`,
    /// carried by the packet numbered `sequence`.
    fn dispatch(
        &mut self,
        from: SocketAddr,
        sequence: SequenceNumber,
        message: &AnyMessage,
        now: Instant,
    ) -> Result<(), Error> {
        // Object/scene-graph updates arrive on the root *and* child circuits;
        // handle them uniformly, keyed by the source sim.
        if self.try_dispatch_object(from, sequence, message, now)? {
            return Ok(());
        }
        match message {
            AnyMessage::AgentMovementComplete(complete) => {
                // After a teleport handover the destination promotes us to root
                // and confirms with AgentMovementComplete; it may not re-send a
                // RegionHandshake, so complete the arrival here too (idempotent).
                self.complete_arrival(now);
                // Where the simulator says it placed us. This path is the initial
                // login or a **crossing** — a teleport is confirmed on the
                // destination's child circuit and commits there — so the arrival
                // is not a re-placement: the agent carried its facing over the
                // border, and `teleport` says so.
                let pose = ArrivalPose::from_movement_complete(&complete.data);
                self.arrival_position = Some(Vector::from(pose.position));
                self.events.push_back(Event::AgentArrived {
                    region_handle: pose.region_handle,
                    position: pose.position,
                    look_at: pose.look_at,
                    arrival: Arrival::Continued,
                });
                // Surface the root region simulator's version/channel string
                // (About-window data).
                self.events.push_back(Event::SimulatorVersion(
                    trimmed_string(&complete.sim_data.channel_version),
                ));
                // Backstop the own-avatar id for attachment detection: the
                // message carries no region-local id, so read it from our own
                // avatar object if it was already cached on this circuit.
                if let Some(circuit_id) = self.circuit_id_for(from)
                    && let Some(local_id) = self.cached_own_avatar_local_id(circuit_id)
                {
                    self.note_own_avatar(circuit_id, local_id);
                }
            }
            // A region's settings changed (or were asked for): its flags as
            // they stand now — the handshake's are as they stood on arrival.
            AnyMessage::RegionInfo(info) => {
                let limits = region_limits(info)?;
                if let Some(circuit_id) = self.circuit_id_for(from) {
                    self.note_region_flags(circuit_id, limits.flags());
                }
                self.events.push_back(Event::RegionLimits(limits));
            }
            AnyMessage::UUIDNameReply(reply) => {
                self.events
                    .push_back(Event::AvatarNames(avatar_names(reply)));
            }
            AnyMessage::UUIDGroupNameReply(reply) => {
                self.events
                    .push_back(Event::GroupNames(group_names(reply)));
            }
            AnyMessage::MoneyBalanceReply(reply) => {
                self.events
                    .push_back(Event::MoneyBalance(money_balance(reply)?));
            }
            AnyMessage::EconomyData(data) => {
                self.events
                    .push_back(Event::EconomyData(Box::new(economy_data(data)?)));
            }
            AnyMessage::ParcelProperties(props) => {
                let parcel = parcel_info(props)?;
                if let Some(circuit_id) = self.circuit_id_for(from) {
                    self.note_parcel(circuit_id, &parcel);
                }
                self.events
                    .push_back(Event::ParcelProperties(Box::new(parcel)));
            }
            // A scripted parcel-media control (`llParcelMediaCommandList`): the
            // simulator tells viewers to play/pause/stop/loop the parcel's
            // streaming media, or carries a new URL/texture/time/size. Each set
            // bit in `flags` marks a field of this message as meaningful.
            AnyMessage::ParcelMediaCommandMessage(command) => {
                let block = &command.command_block;
                self.events.push_back(Event::ParcelMediaCommand {
                    flags: block.flags,
                    command: ParcelMediaCommand::from_u32(block.command),
                    time: block.time,
                });
            }
            // The parcel's media settings changed (`ParcelMediaUpdate`): the new
            // media URL / texture id / type / dimensions for the streaming media
            // surface. The extended block carries the MIME type and size.
            AnyMessage::ParcelMediaUpdate(update) => {
                let data = &update.data_block;
                let extended = &update.data_block_extended;
                self.events
                    .push_back(Event::ParcelMediaUpdate(ParcelMediaUpdateInfo {
                        media_url: sl_wire::optional_url_from_wire(
                            "MediaURL",
                            &trimmed_string(&data.media_url),
                        )?,
                        media_id: crate::types::optional_key_from_wire(data.media_id),
                        media_auto_scale: data.media_auto_scale != 0,
                        media_type: trimmed_string(&extended.media_type),
                        media_desc: trimmed_string(&extended.media_desc),
                        media_width: crate::types::optional_i32_from_wire(extended.media_width),
                        media_height: crate::types::optional_i32_from_wire(extended.media_height),
                        media_loop: extended.media_loop != 0,
                    }));
            }
            AnyMessage::ParcelDwellReply(reply) => {
                let circuit = self.circuit_id_for(from).unwrap_or_default();
                self.events.push_back(Event::ParcelDwell {
                    local_id: ScopedParcelId::new(
                        circuit,
                        RegionLocalParcelId(reply.data.local_id),
                    ),
                    parcel_id: ParcelKey::from(reply.data.parcel_id),
                    dwell: reply.data.dwell,
                });
            }
            AnyMessage::ParcelAccessListReply(reply) => {
                let circuit = self.circuit_id_for(from).unwrap_or_default();
                self.events.push_back(Event::ParcelAccessList {
                    local_id: ScopedParcelId::new(
                        circuit,
                        RegionLocalParcelId(reply.data.local_id),
                    ),
                    scope: ParcelAccessScope::from_u32(reply.data.flags),
                    // A simulator represents an *empty* list as a single
                    // nil-agent placeholder block (never as zero blocks), so a
                    // nil id is the empty-list sentinel rather than a real member
                    // — the reference viewer skips it, and so do we.
                    entries: reply
                        .list
                        .iter()
                        .filter(|entry| !entry.id.is_nil())
                        .map(|entry| ParcelAccessEntry {
                            id: entry.id,
                            time: entry.time,
                            flags: ParcelAccessFlags(entry.flags),
                        })
                        .collect(),
                });
            }
            AnyMessage::ParcelObjectOwnersReply(reply) => {
                // The reply names no parcel, so the circuit is what ties it to
                // the question (`Event::ParcelObjectOwners`).
                let circuit = self.circuit_id_for(from).unwrap_or_default();
                self.events.push_back(Event::ParcelObjectOwners {
                    circuit,
                    part: ParcelObjectOwnersPart::Packet,
                    owners: reply
                        .data
                        .iter()
                        // A nil owner is a placeholder row, not somebody's
                        // objects; the reference skips it
                        // (`LLPanelLandObjects::processParcelObjectOwnersReply`).
                        .filter(|owner| !owner.owner_id.is_nil())
                        .map(|owner| ParcelObjectOwner {
                            owner: crate::types::owner_key_from_wire(
                                owner.owner_id,
                                owner.is_group_owned,
                            ),
                            count: owner.count,
                            online_status: owner.online_status,
                            // The UDP template has no `DataExtended` block.
                            most_recent: None,
                        })
                        .collect(),
                });
            }
            AnyMessage::LandStatReply(reply) => {
                let report_type = LandStatReportType::from_u32(reply.request_data.report_type);
                self.events.push_back(Event::LandStatReply {
                    report_type,
                    request_flags: reply.request_data.request_flags,
                    total_object_count: reply.request_data.total_object_count,
                    items: reply
                        .report_data
                        .iter()
                        .map(|item| LandStatItem {
                            task_local_id: RegionLocalObjectId(item.task_local_id),
                            task_id: ObjectKey::from(item.task_id),
                            location: RegionCoordinates::new(item.location_x, item.location_y, item.location_z),
                            score: LandStatScore::from_wire(report_type, item.score),
                            task_name: trimmed_string(&item.task_name),
                            owner_name: trimmed_string(&item.owner_name),
                            // The UDP message's template has no `DataExtended`
                            // block; only the event-queue form carries one.
                            extended: None,
                        })
                        .collect(),
                });
            }
            AnyMessage::ParcelInfoReply(reply) => {
                let data = &reply.data;
                let flags = ParcelListingFlags::from_bits(data.flags);
                self.events.push_back(Event::ParcelDetails(ParcelDetails {
                    parcel_id: ParcelKey::from(data.parcel_id),
                    owner_id: data.owner_id,
                    name: trimmed_string(&data.name),
                    description: trimmed_string(&data.desc),
                    actual_area: crate::types::land_area_from_wire("ActualArea", data.actual_area)?,
                    billable_area: crate::types::land_area_from_wire(
                        "BillableArea",
                        data.billable_area,
                    )?,
                    flags,
                    global_position: GlobalCoordinates::new(
                        f64::from(data.global_x),
                        f64::from(data.global_y),
                        f64::from(data.global_z),
                    ),
                    sim_name: sl_wire::region_name_from_wire(
                        "SimName",
                        &trimmed_string(&data.sim_name),
                    )?,
                    snapshot_id: crate::types::optional_key_from_wire(data.snapshot_id),
                    dwell: data.dwell,
                    // The field is filled whether or not the parcel is for sale
                    // (a parcel off the market still carries its last price), so
                    // only the listing's own for-sale bit makes it a price.
                    sale_price: crate::types::linden_price_from_wire(
                        flags.is_for_sale(),
                        "SalePrice",
                        data.sale_price,
                    )?,
                    auction_id: data.auction_id,
                }));
            }
            AnyMessage::EstateOwnerMessage(message) => {
                match trimmed_string(&message.method_data.method).as_str() {
                    "estateupdateinfo" => {
                        if let Some(info) = estate_info_from_params(&message.param_list)? {
                            self.events.push_back(Event::EstateInfo(Box::new(info)));
                        }
                    }
                    "setaccess" => {
                        if let Some(event) = estate_access_from_params(&message.param_list) {
                            self.events.push_back(event);
                        }
                    }
                    _ => {}
                }
            }
            AnyMessage::EstateCovenantReply(reply) => {
                let data = &reply.data;
                self.events.push_back(Event::EstateCovenant(EstateCovenant {
                    covenant_id: (!data.covenant_id.is_nil()).then_some(data.covenant_id),
                    covenant_timestamp: data.covenant_timestamp,
                    estate_name: trimmed_string(&data.estate_name),
                    estate_owner_id: data.estate_owner_id,
                }));
            }
            AnyMessage::TelehubInfo(info) => {
                let block = &info.telehub_block;
                self.events.push_back(Event::TelehubInfo(TelehubInfo {
                    object_id: crate::types::optional_key_from_wire(block.object_id),
                    object_name: trimmed_string(&block.object_name),
                    position: block.telehub_pos.clone(),
                    rotation: block.telehub_rot.clone(),
                    spawn_points: info
                        .spawn_point_block
                        .iter()
                        .map(|spawn| spawn.spawn_point_pos.clone())
                        .collect(),
                }));
            }
            AnyMessage::ImprovedInstantMessage(im) => {
                let block = &im.message_block;
                match ImDialog::from_u8(block.dialog) {
                    // Typing notifications carry no real text; surface them as a
                    // distinct signal rather than an empty instant message.
                    dialog @ (ImDialog::TypingStart | ImDialog::TypingStop) => {
                        let from_agent_id = AgentKey::from(im.agent_data.agent_id);
                        let typing = matches!(dialog, ImDialog::TypingStart);
                        // The wire carries the session id but no `from_group`, so
                        // resolve by the registry: a tracked group / conference
                        // keyed by `block.id`, otherwise a 1:1 keyed by the peer
                        // (`from_agent_id` always identifies the typer — the 1:1
                        // `id` field is not reliably the XOR id across senders).
                        let group_kind = ChatSessionKind::Group {
                            group_id: GroupKey::from(block.id),
                        };
                        let conference_kind = ChatSessionKind::Conference {
                            id: ImSessionId::from(block.id),
                        };
                        let kind = if self.chat_session(group_kind).is_some() {
                            group_kind
                        } else if self.chat_session(conference_kind).is_some() {
                            conference_kind
                        } else {
                            ChatSessionKind::Direct {
                                peer: from_agent_id,
                            }
                        };
                        // Typing never opens a session (a non-creating lookup):
                        // if it is not already open, the event still fires but
                        // nothing is stored.
                        if let Some(chat_session) = self.chat_session_get_mut(kind) {
                            chat_session.note_typing(from_agent_id, typing, now);
                        }
                        self.events.push_back(Event::ImTyping {
                            from_agent_id,
                            from_agent_name: trimmed_string(&block.from_agent_name),
                            session_id: block.id,
                            typing,
                        });
                    }
                    // Group IM session traffic (the session id is the group id).
                    // Inbound traffic means we are effectively a participant, so
                    // open/track the session (the registry mirrors live sessions).
                    ImDialog::SessionSend if self.reads_as_group(block.id, block.from_group) => {
                        let group_id = GroupKey::from(block.id);
                        let from_agent_id = AgentKey::from(im.agent_data.agent_id);
                        let from_name = trimmed_string(&block.from_agent_name);
                        let message = trimmed_string(&block.message);
                        self.log_inbound_message(
                            ChatSessionKind::Group { group_id },
                            SessionMessage {
                                sender: from_agent_id,
                                dialog: ImDialog::SessionSend,
                                text: message.clone(),
                                timestamp: crate::types::optional_u32_from_wire(block.timestamp),
                            },
                            &from_name,
                            now,
                        );
                        self.events.push_back(Event::GroupSessionMessage {
                            group_id,
                            from_agent_id,
                            from_name,
                            message,
                            im: Box::new(instant_message(&im.agent_data, block)),
                        });
                    }
                    dialog @ (ImDialog::SessionAdd | ImDialog::SessionLeave)
                        if self.reads_as_group(block.id, block.from_group) =>
                    {
                        let group_id = GroupKey::from(block.id);
                        let agent_id = AgentKey::from(im.agent_data.agent_id);
                        let joined = matches!(dialog, ImDialog::SessionAdd);
                        // Participant traffic also opens the session (it is
                        // "joined" traffic — the A4 rule), then folds the roster.
                        let chat_session =
                            self.chat_session_mut(ChatSessionKind::Group { group_id }, now);
                        chat_session.note_participant(agent_id, joined);
                        self.events.push_back(Event::GroupSessionParticipant {
                            group_id,
                            agent_id,
                            joined,
                        });
                    }
                    // Ad-hoc conference session traffic mirrors the group-session
                    // arms above but with `from_group` clear (#28); the session id
                    // is the conference id, not a group id.
                    ImDialog::SessionSend => {
                        let id = ImSessionId::from(block.id);
                        let from_agent_id = AgentKey::from(im.agent_data.agent_id);
                        let from_name = trimmed_string(&block.from_agent_name);
                        let message = trimmed_string(&block.message);
                        self.log_inbound_message(
                            ChatSessionKind::Conference { id },
                            SessionMessage {
                                sender: from_agent_id,
                                dialog: ImDialog::SessionSend,
                                text: message.clone(),
                                timestamp: crate::types::optional_u32_from_wire(block.timestamp),
                            },
                            &from_name,
                            now,
                        );
                        self.events.push_back(Event::ConferenceSessionMessage {
                            session_id: block.id,
                            from_agent_id,
                            from_name,
                            message,
                            im: Box::new(instant_message(&im.agent_data, block)),
                        });
                    }
                    dialog @ (ImDialog::SessionAdd | ImDialog::SessionLeave) => {
                        let id = ImSessionId::from(block.id);
                        let agent_id = AgentKey::from(im.agent_data.agent_id);
                        let joined = matches!(dialog, ImDialog::SessionAdd);
                        // Conference participant traffic mirrors the group arm:
                        // open the session, then fold the roster.
                        let chat_session =
                            self.chat_session_mut(ChatSessionKind::Conference { id }, now);
                        chat_session.note_participant(agent_id, joined);
                        self.events.push_back(Event::ConferenceSessionParticipant {
                            session_id: block.id,
                            agent_id,
                            joined,
                        });
                    }
                    // They accepted *our* friendship offer: the `from_agent_id`
                    // is the new friend. Add them to the buddy cache with the
                    // default `CAN_SEE_ONLINE` both ways (OpenSim/SL write that
                    // for both directions and push no `ChangeUserRights`), then
                    // surface the IM unchanged. (We accepting *their* offer takes
                    // the `accept_friendship` path instead — no IM is sent to the
                    // accepter.)
                    ImDialog::FriendshipAccepted => {
                        let friend_id = FriendKey::from(im.agent_data.agent_id);
                        self.add_friend(friend_id);
                        self.events
                            .push_back(Event::InstantMessageReceived(Box::new(instant_message(
                                &im.agent_data,
                                block,
                            ))));
                    }
                    // An ordinary 1:1 instant message opens/tracks the direct
                    // session keyed by the peer (the sender), then surfaces the IM
                    // unchanged. Only `Message` does this — the other non-session
                    // dialogs (offers, lures, system notices) carry no session.
                    ImDialog::Message => {
                        let peer = AgentKey::from(im.agent_data.agent_id);
                        let received = instant_message(&im.agent_data, block);
                        self.log_inbound_message(
                            ChatSessionKind::Direct { peer },
                            SessionMessage {
                                sender: peer,
                                dialog: ImDialog::Message,
                                text: received.message.clone(),
                                timestamp: received.timestamp,
                            },
                            &received.from_agent_name,
                            now,
                        );
                        self.events
                            .push_back(Event::InstantMessageReceived(Box::new(received)));
                    }
                    _ => self
                        .events
                        .push_back(Event::InstantMessageReceived(Box::new(instant_message(
                            &im.agent_data,
                            block,
                        )))),
                }
            }
            AnyMessage::AvatarSitResponse(response) => {
                // Only act on a response to our own AgentRequestSit; complete the
                // sit with an AgentSit and surface the result.
                if matches!(self.sit, SitState::AwaitingResponse { .. }) {
                    let sit_object = ObjectKey::from(response.sit_object.id);
                    self.sit = SitState::Seated { on: sit_object };
                    if let Some(circuit) = self.circuit.as_mut() {
                        circuit.timers.sit = None;
                        circuit.send_agent_sit(now)?;
                    }
                    let transform = &response.sit_transform;
                    self.events.push_back(Event::SitResult {
                        sit_object,
                        autopilot: transform.auto_pilot,
                        sit_position: transform.sit_position.clone(),
                        sit_rotation: transform.sit_rotation.clone(),
                        camera_eye_offset: transform.camera_eye_offset.clone(),
                        camera_at_offset: transform.camera_at_offset.clone(),
                        force_mouselook: transform.force_mouselook,
                    });
                }
            }
            AnyMessage::AvatarPropertiesReply(reply) => {
                let udp = avatar_properties(reply.agent_data.avatar_id, &reply.properties_data);
                let profile = match self.profiles_awaiting_presence.remove(&udp.avatar_id) {
                    Some(profile) => super::profile_caps::with_presence(profile, &udp),
                    None => udp,
                };
                self.events
                    .push_back(Event::AvatarProperties(Box::new(profile)));
            }
            AnyMessage::AvatarInterestsReply(reply) => {
                self.events
                    .push_back(Event::AvatarInterests(Box::new(avatar_interests(
                        reply.agent_data.avatar_id,
                        &reply.properties_data,
                    ))));
            }
            AnyMessage::AvatarGroupsReply(reply) => {
                self.events.push_back(Event::AvatarGroups {
                    avatar_id: AgentKey::from(reply.agent_data.avatar_id),
                    groups: reply.group_data.iter().map(avatar_group).collect(),
                    list_in_profile: reply.new_group_data.list_in_profile,
                });
            }
            AnyMessage::AvatarPicksReply(reply) => {
                self.events.push_back(Event::AvatarPicks {
                    target_id: reply.agent_data.target_id,
                    picks: reply
                        .data
                        .iter()
                        .map(|pick| AvatarPick {
                            pick_id: PickKey::from(pick.pick_id),
                            name: trimmed_string(&pick.pick_name),
                        })
                        .collect(),
                });
            }
            AnyMessage::AvatarNotesReply(reply) => {
                self.events.push_back(Event::AvatarNotes {
                    target_id: reply.data.target_id,
                    notes: trimmed_string(&reply.data.notes),
                });
            }
            AnyMessage::AvatarClassifiedReply(reply) => {
                self.events.push_back(Event::AvatarClassifieds {
                    target_id: reply.agent_data.target_id,
                    classifieds: reply
                        .data
                        .iter()
                        .map(|classified| AvatarClassified {
                            classified_id: ClassifiedKey::from(classified.classified_id),
                            name: trimmed_string(&classified.name),
                        })
                        .collect(),
                });
            }
            AnyMessage::PickInfoReply(reply) => {
                self.events
                    .push_back(Event::PickInfo(Box::new(pick_info(&reply.data)?)));
            }
            AnyMessage::ClassifiedInfoReply(reply) => {
                self.events
                    .push_back(Event::ClassifiedInfo(Box::new(classified_info(&reply.data)?)));
            }
            AnyMessage::InventoryDescendents(reply) => {
                // OpenSim emits a single nil-id placeholder `FolderData` block for
                // an empty folder (an LLUDP "stuffing" quirk a real viewer
                // ignores); a nil folder/item id is never a real descendent, so
                // drop it here — otherwise the background crawl would mark the
                // phantom folder `Fetching` forever and an explicit crawl would
                // hang fetching it. Mirrors `bulk_update_inventory_from_llsd`.
                let folders: Vec<InventoryFolder> = reply
                    .folder_data
                    .iter()
                    .map(inventory_folder)
                    .filter(|folder| !folder.folder_id.uuid().is_nil())
                    .collect();
                let items: Vec<InventoryItem> = reply
                    .item_data
                    .iter()
                    .map(inventory_item)
                    .collect::<Result<Vec<_>, _>>()?
                    .into_iter()
                    .filter(|item| !item.item_id.uuid().is_nil())
                    .collect();
                let folder_id = InventoryFolderKey::from(reply.agent_data.folder_id);
                // Route into the tree the target folder belongs to (agent or
                // Library), so a UDP Library fetch stays in the Library tree.
                let owner = self.inventory_reply_owner(folder_id);
                // A large folder comes in several of these, each with part of
                // the contents, so none of them may prune what it omits.
                let partial = DescendentsReply {
                    folder: folder_id,
                    version: reply.agent_data.version,
                    folders: &folders,
                    items: &items,
                    complete: false,
                };
                if self.fold_descendents(partial, owner, now) {
                    self.events.push_back(Event::InventoryDescendents {
                        folder_id,
                        version: reply.agent_data.version,
                        descendents: reply.agent_data.descendents,
                        folders,
                        items,
                    });
                }
            }
            // A single item the simulator created or whose asset it replaced
            // (the reply to `CreateInventoryItem`, or an accepted inventory
            // offer). Merge it into the cache.
            AnyMessage::UpdateCreateInventoryItem(reply) => {
                // The `InventoryData` block is repeatable: the simulator can batch
                // several created/updated items into one message, so surface every
                // entry (and cache each), not just the first.
                for data in &reply.inventory_data {
                    let mut item = inventory_item_from_create(data)?;
                    self.file_unplaced_item(&mut item, now)?;
                    self.cache_inventory_item(item.clone());
                    let callback_id = crate::types::optional_u32_from_wire(data.callback_id)
                        .map(InventoryCallbackId);
                    self.events.push_back(Event::InventoryItemCreated {
                        sim_approved: reply.agent_data.sim_approved,
                        transaction_id: reply.agent_data.transaction_id,
                        callback_id,
                        item,
                    });
                }
            }
            // The answer to the legacy per-item `FetchInventory`
            // (`Session::request_inventory_items`). Each item folds into the tree
            // its folder belongs to, so a Library item stays in the Library, and
            // the batch surfaces as the same bulk update the capability reply
            // becomes (nil transaction id: the fetch has none).
            AnyMessage::FetchInventoryReply(reply) => {
                let items: Vec<InventoryItem> = reply
                    .inventory_data
                    .iter()
                    .map(inventory_item_from_fetch_reply)
                    .collect::<Result<Vec<_>, _>>()?
                    .into_iter()
                    .filter(|item| !item.item_id.uuid().is_nil())
                    .collect();
                if !items.is_empty() {
                    let (library, agent): (Vec<InventoryItem>, Vec<InventoryItem>) =
                        items.iter().cloned().partition(|item| {
                            self.inventory_reply_owner(item.folder_id) == InventoryOwner::Library
                        });
                    self.cache_inventory(&[], &agent, InventoryOwner::Agent);
                    self.cache_inventory(&[], &library, InventoryOwner::Library);
                    self.events.push_back(Event::InventoryBulkUpdate {
                        transaction_id: Uuid::nil(),
                        folders: Vec::new(),
                        items,
                        item_callbacks: Vec::new(),
                    });
                }
            }
            // A batch update the simulator pushed (after a copy, give, or
            // server-side change). Merge folders and items into the cache.
            AnyMessage::BulkUpdateInventory(update) => {
                let folders: Vec<InventoryFolder> =
                    update.folder_data.iter().map(bulk_update_folder).collect();
                let items: Vec<InventoryItem> = update
                    .item_data
                    .iter()
                    .map(bulk_update_item)
                    .collect::<Result<_, _>>()?;
                // Carry each item's async `CallbackID` (when non-zero) so a client
                // that issued a create/copy can correlate the returned callback id
                // to the resulting item even though the reply arrived here rather
                // than as an `UpdateCreateInventoryItem`.
                let item_callbacks: Vec<(InventoryKey, InventoryCallbackId)> = update
                    .item_data
                    .iter()
                    .filter(|data| data.callback_id != 0)
                    .map(|data| {
                        (
                            InventoryKey::from(data.item_id),
                            InventoryCallbackId(data.callback_id),
                        )
                    })
                    .collect();
                self.cache_inventory(&folders, &items, InventoryOwner::Agent);
                self.events.push_back(Event::InventoryBulkUpdate {
                    transaction_id: update.agent_data.transaction_id,
                    folders,
                    items,
                    item_callbacks,
                });
            }
            AnyMessage::EnableSimulator(sim) => {
                let info = neighbor_info(&sim.simulator_info);
                self.announce_neighbour(info, now)?;
            }
            AnyMessage::MapBlockReply(reply) => {
                for (index, data) in reply.data.iter().enumerate() {
                    if let Some(region) = map_region_info(data, reply.size.get(index))? {
                        self.events.push_back(Event::MapBlock(Box::new(region)));
                    }
                }
                self.events
                    .push_back(Event::MapBlockBatch(Box::new(map_block_batch(reply))));
            }
            AnyMessage::MapItemReply(reply) => {
                self.events.push_back(Event::MapItems {
                    item_type: MapItemType::from_u32(reply.request_data.item_type),
                    flags: MapRequestFlags(reply.agent_data.flags),
                    items: reply.data.iter().map(map_item).collect(),
                });
            }
            AnyMessage::MapLayerReply(reply) => {
                self.events.push_back(Event::MapLayers {
                    flags: MapRequestFlags(reply.agent_data.flags),
                    layers: reply.layer_data.iter().map(map_layer).collect(),
                });
            }
            AnyMessage::TeleportStart(start) => {
                // A teleport we requested is already `Teleporting`. One we did
                // not — `llTeleportAgent`, a god/estate "teleport home", a
                // grid-side push — starts here: the reference viewer enters
                // `TELEPORT_START` on a remote `TeleportStart` ("Teleport
                // initiated by remote TeleportStart message"), and the
                // simulator's `TeleportFinish` that follows would otherwise be
                // ignored and strand the session in a region it has left.
                // (A physical crossing never sends `TeleportStart` — OpenSim's
                // `EntityTransferModule` sends it on its two teleport paths
                // only — so nothing here misfires for a crossing.)
                //
                // A start shortly after a teleport ended ahead of its own start
                // belongs to the ended one: Second Life sends the start over
                // UDP and the failure over the event queue, a cancel can
                // overtake it, and a resent datagram can arrive after a later
                // one. Taking it as the grid's own would begin a teleport that
                // nothing ends (see `expect_late_teleport_start`). The
                // reference viewer has the same exposure
                // (`process_teleport_start` enters `TELEPORT_START` from
                // `TELEPORT_NONE` unconditionally).
                if matches!(self.state, SessionState::Teleporting) {
                    self.teleport_start_arrived();
                    self.events.push_back(Event::TeleportStarted {
                        flags: TeleportFlags(start.info.teleport_flags),
                    });
                } else if self.late_teleport_start_until.is_some_and(|until| now < until) {
                    tracing::debug!(
                        flags = start.info.teleport_flags,
                        "ignoring a TeleportStart that arrived after its teleport failed"
                    );
                } else if self.enter_remote_teleport(now) {
                    self.teleport_start_arrived();
                    self.events.push_back(Event::TeleportStarted {
                        flags: TeleportFlags(start.info.teleport_flags),
                    });
                } else {
                    tracing::debug!("ignoring TeleportStart in state {:?}", self.state);
                }
            }
            AnyMessage::TeleportProgress(progress) => {
                if matches!(self.state, SessionState::Teleporting) {
                    self.events.push_back(Event::TeleportProgress {
                        // The wire string is NUL-terminated; strip it like
                        // every other text field.
                        message: trimmed_string(&progress.info.message),
                        teleport_flags: progress.info.teleport_flags,
                    });
                }
            }
            AnyMessage::TeleportLocal(local) => {
                // An intra-region teleport: no new circuit, just resume activity.
                if matches!(self.state, SessionState::Teleporting) {
                    self.state = SessionState::Active;
                    // A teleport (even a local one) unseats the agent and leaves
                    // in-world objects behind; drop their permission grants.
                    self.sit = SitState::NotSitting;
                    self.drop_inworld_grants();
                    if let Some(circuit) = self.circuit.as_mut() {
                        circuit.timers.teleport = None;
                    }
                }
                // One with no teleport started — OpenSim's `osLocalTeleportAgent`
                // sends it unasked — moves the avatar all the same, as the
                // reference viewer's `process_teleport_local` applies it in any
                // teleport state.
                self.events.push_back(Event::TeleportLocal {
                    position: RegionCoordinates::new(
                        local.info.position.x,
                        local.info.position.y,
                        local.info.position.z,
                    ),
                    look_at: local.info.look_at.clone(),
                    flags: TeleportFlags(local.info.teleport_flags),
                });
            }
            AnyMessage::TeleportFailed(failed) => {
                // The wire strings are NUL-terminated; strip them like every
                // other text field.
                self.teleport_refused(
                    trimmed_string(&failed.info.reason),
                    failed.alert_info.first().map(|block| AlertInfo {
                        message: trimmed_string(&block.message),
                        extra_params: trimmed_string(&block.extra_params),
                    }),
                    TeleportFailedVia::Udp,
                    now,
                );
            }
            AnyMessage::TeleportFinish(finish) => {
                // The UDP TeleportFinish path (grids without an event queue).
                // OpenSim normally delivers TeleportFinish over the CAPS event
                // queue instead; see `handle_caps_event`. A finish without a
                // start (the reference viewer's "Teleport 'finish' message
                // without 'start'") is a teleport the simulator decided on;
                // it cannot be ignored, the server already moved us.
                if matches!(self.state, SessionState::Teleporting) || self.enter_remote_teleport(now)
                {
                    let info = &finish.info;
                    // IPPORT is big-endian on the wire; the generated decoder
                    // reads it little-endian, so swap back to host order.
                    let port = info.sim_port.swap_bytes();
                    let dest = SocketAddr::new(IpAddr::V4(Ipv4Addr::from(info.sim_ip)), port);
                    // An empty inline seed is the "absent" sentinel and falls back
                    // to the seed cached from the child's
                    // `EstablishAgentCommunication`; a non-empty but unparsable one
                    // is a hard error (drops the datagram) rather than masked.
                    let seed = sl_wire::optional_url_from_wire(
                        "seed-capability",
                        String::from_utf8_lossy(&info.seed_capability).as_ref(),
                    )?;
                    self.events.push_back(Event::TeleportFinished {
                        region_handle: RegionHandle(info.region_handle),
                        sim: dest,
                        maturity: Maturity::from_sim_access(info.sim_access),
                        flags: TeleportFlags(info.teleport_flags),
                    });
                    self.begin_handover(dest, RegionHandle(info.region_handle), seed, now)?;
                }
            }
            AnyMessage::CrossedRegion(crossed) => {
                // The avatar walked across a region border; the source region
                // hands us the destination's details. Promote the pre-opened
                // child circuit there to root — `begin_crossing` first finalizes
                // or aborts any transfer still in flight (the corner
                // double-crossing / a racing teleport).
                let region = &crossed.region_data;
                // IPPORT is big-endian on the wire; the generated decoder reads it
                // little-endian, so swap back to host order.
                let port = region.sim_port.swap_bytes();
                let dest = SocketAddr::new(IpAddr::V4(Ipv4Addr::from(region.sim_ip)), port);
                // As in `TeleportFinish`: an empty inline seed falls back to the
                // cached child seed during promotion; a non-empty but unparsable
                // one is a hard error.
                let seed = sl_wire::optional_url_from_wire(
                    "seed-capability",
                    String::from_utf8_lossy(&region.seed_capability).as_ref(),
                )?;
                self.begin_crossing(dest, RegionHandle(region.region_handle), seed, now)?;
            }
            AnyMessage::MuteListUpdate(update) => {
                // The mute list changed; download the named file over Xfer.
                let filename = trimmed_string(&update.mute_data.filename);
                if filename.is_empty() {
                    self.note_mute_list(Vec::new());
                } else {
                    self.start_xfer_download(XferPurpose::MuteList, &filename, now)?;
                }
            }
            AnyMessage::UseCachedMuteList(_) => {
                self.events.push_back(Event::MuteListUnchanged);
            }
            AnyMessage::InitiateDownload(initiate) => {
                // The simulator has a file ready for us (today only the region
                // terrain RAW download): it names the server-side Xfer file
                // (`sim_filename`) and echoes back the viewer filename we asked
                // for. Kick off the Xfer download that streams the bytes, tagged
                // so completion surfaces as `Event::ServerFileDownloaded`. Mirrors
                // the reference viewer's `process_initiate_download`.
                if self.agent_id().map(|a| a.uuid()) == Some(initiate.agent_data.agent_id) {
                    let sim_filename = trimmed_string(&initiate.file_data.sim_filename);
                    let viewer_filename = trimmed_string(&initiate.file_data.viewer_filename);
                    if !sim_filename.is_empty() {
                        self.start_xfer_download(
                            XferPurpose::ServerInitiated { viewer_filename },
                            &sim_filename,
                            now,
                        )?;
                    }
                }
            }
            AnyMessage::SendXferPacket(packet) => {
                let xfer_id = XferId(packet.xfer_id.id);
                let packet_id = XferPacketId::from_raw(packet.xfer_id.packet);
                let Some(download) = self.transfers.xfer_downloads.get(&xfer_id) else {
                    return Ok(());
                };
                let (expected, buffered, declared_so_far) =
                    (download.next_packet, download.buffer.len(), download.declared_len);
                let chunk = decode_xfer_chunk(packet_id, &packet.data_packet.data);

                // `Xfer` is a strictly ordered, one-packet-in-flight stream, so
                // a packet that is not the expected one carries bytes that do
                // not belong at the end of the buffer. The reference makes the
                // same two distinctions: a repeat of the packet just taken is
                // the sender not having seen our confirmation, so confirm it
                // again and drop the bytes; anything else is a gap, and is
                // ignored (a later retransmission of the packet we are waiting
                // for puts the stream back on track, and the stall timeout
                // catches a stream that never does).
                if packet_id.sequence() != expected {
                    let reconfirm = expected
                        .checked_sub(1)
                        .is_some_and(|previous| packet_id.sequence() == previous);
                    tracing::warn!(
                        xfer_id = xfer_id.get(),
                        packet = packet_id.sequence(),
                        expected,
                        reconfirm,
                        "out-of-order Xfer download packet ignored"
                    );
                    if reconfirm && let Some(circuit) = self.circuit.as_mut() {
                        circuit.send_confirm_xfer_packet(xfer_id, packet_id.raw(), now)?;
                    }
                    return Ok(());
                }

                // The stream may not deliver more bytes than packet 0 said it
                // would — the sender's own contract, which both the reference
                // (`LLXfer_Mem::setXferSize` allocates exactly that much) and
                // OpenSim (`LLClientView.SendXferPacket` writes the real
                // `XferData.Length`) honour exactly — nor, if it declared
                // nothing, more than any real file. Either way the assembled
                // bytes would be wrong, so the download is refused rather than
                // completed from a buffer that grew past what it was told to
                // expect.
                //
                // A declared length of **zero** is read as "declared nothing"
                // rather than as an empty file: a genuinely empty file carries
                // no payload and so never reaches the bound anyway, while a
                // sender that simply did not fill the prefix in would otherwise
                // have its whole stream refused. Such a stream still stops at
                // [`MAX_XFER_DOWNLOAD_BYTES`].
                let declared = chunk
                    .declared_len
                    .filter(|len| *len != 0)
                    .map(|len| usize::try_from(len).unwrap_or(usize::MAX))
                    .or(declared_so_far);
                let limit = declared.map_or(MAX_XFER_DOWNLOAD_BYTES, |len| {
                    len.min(MAX_XFER_DOWNLOAD_BYTES)
                });
                let assembled = buffered.saturating_add(chunk.payload.len());
                if assembled > limit {
                    tracing::warn!(
                        xfer_id = xfer_id.get(),
                        assembled,
                        limit,
                        "Xfer download ran past the length it may occupy"
                    );
                    let _download = self.transfers.xfer_downloads.remove(&xfer_id);
                    self.abandon_xfer(xfer_id, "download", XFER_REFUSED_RESULT, now);
                    return Ok(());
                }

                if let Some(download) = self.transfers.xfer_downloads.get_mut(&xfer_id) {
                    download.buffer.extend_from_slice(chunk.payload);
                    download.next_packet = download.next_packet.saturating_add(1);
                    download.last_progress = now;
                    download.declared_len = declared;
                }
                if let Some(circuit) = self.circuit.as_mut() {
                    circuit.send_confirm_xfer_packet(xfer_id, packet_id.raw(), now)?;
                }
                if packet_id.is_last()
                    && let Some(download) = self.transfers.xfer_downloads.remove(&xfer_id)
                {
                    self.finish_xfer_download(xfer_id, download)?;
                }
            }
            AnyMessage::RequestXfer(request) => {
                // The simulator is asking us to stream up a file it named — the
                // answer to a client upload trigger (today only the region
                // terrain RAW upload). It picks the `XferId`. Only honour it for
                // a file we explicitly offered (mirrors the reference viewer's
                // `expectFileForTransfer` gate), then send the first packet.
                let filename = trimmed_string(&request.xfer_id.filename);
                // A named-file upload (terrain RAW), or — when the filename is
                // empty — an asset upload the simulator pulls by its `VFileID`
                // (the predicted `combine(transaction, secure_session)` id an
                // oversized [`Session::save_inventory_asset`] registered).
                let offered = self.transfers.pending_xfer_uploads.remove(&filename).or_else(|| {
                    self.transfers.pending_asset_uploads.remove(&request.xfer_id.v_file_id)
                });
                if let Some(offer) = offered {
                    let xfer_id = XferId(request.xfer_id.id);
                    self.transfers.xfer_uploads.insert(
                        xfer_id,
                        XferUpload {
                            viewer_filename: filename,
                            data: offer.data,
                            sent: 0,
                            next_sequence: 0,
                            last_sent: false,
                            last_progress: now,
                        },
                    );
                    self.send_next_xfer_upload_packet(xfer_id, now)?;
                }
            }
            AnyMessage::AssetUploadComplete(complete) => {
                // The simulator stored (or rejected) a legacy asset upload — the
                // completion of a [`Session::save_inventory_asset`]. Surface it so
                // an editor can confirm its Save landed, named by the transaction
                // it started: the completion carries only the stored asset, and
                // the registry is what turns that back into the caller's token.
                let asset_id = complete.asset_block.uuid;
                let transaction_id = self.transfers
                    .pending_inventory_saves
                    .remove(&asset_id)
                    .map(|save| save.transaction_id);
                self.events.push_back(Event::InventoryAssetSaved {
                    transaction_id,
                    asset_id,
                    success: complete.asset_block.success,
                });
            }
            AnyMessage::ConfirmXferPacket(confirm) => {
                // The simulator confirmed the packet we last sent for an outbound
                // upload; release the next one, or finish if that was the final
                // packet. `Xfer` upload is strictly one-packet-at-a-time.
                let xfer_id = XferId(confirm.xfer_id.id);
                if let Some(upload) = self.transfers.xfer_uploads.get_mut(&xfer_id) {
                    upload.last_progress = now;
                    let finished = upload.last_sent;
                    if finished {
                        if let Some(upload) = self.transfers.xfer_uploads.remove(&xfer_id) {
                            self.events.push_back(Event::XferUploaded {
                                xfer_id,
                                viewer_filename: upload.viewer_filename,
                                byte_count: upload.data.len(),
                            });
                        }
                    } else {
                        self.send_next_xfer_upload_packet(xfer_id, now)?;
                    }
                }
            }
            AnyMessage::AbortXfer(abort) => {
                // Either side can abort an in-flight transfer. Drop any matching
                // upload or download and surface the reason so a caller waiting on
                // completion is not left hanging.
                let xfer_id = XferId(abort.xfer_id.id);
                let aborted = self.transfers.xfer_uploads.remove(&xfer_id).is_some()
                    || self.transfers.xfer_downloads.remove(&xfer_id).is_some();
                if aborted {
                    self.events.push_back(Event::XferAborted {
                        xfer_id,
                        result: abort.xfer_id.result,
                    });
                }
            }
            AnyMessage::TransferInfo(info) => {
                // The header of a legacy UDP asset Transfer we requested: a
                // non-`Ok` status is the refusal (asset missing, no
                // permission); `Ok` records the declared size and the packets
                // follow (or already arrived — packet buffering handles either
                // order).
                let transfer_id = TransferId::new(info.transfer_info.transfer_id);
                if self.transfers.transfer_downloads.contains_key(&transfer_id) {
                    let status = TransferStatus::from_code(info.transfer_info.status);
                    if matches!(status, TransferStatus::Ok) {
                        if let Some(download) = self.transfers.transfer_downloads.get_mut(&transfer_id) {
                            download.expected_size = usize::try_from(info.transfer_info.size).ok();
                            download.last_progress = now;
                        }
                    } else {
                        let download = self.transfers.transfer_downloads.remove(&transfer_id);
                        self.events.push_back(Event::TransferFailed {
                            transfer_id,
                            item: download.and_then(|download| download.purpose.item()),
                            status,
                        });
                    }
                }
            }
            AnyMessage::TransferPacket(packet) => {
                // One chunk of a legacy UDP asset Transfer. Packets are
                // buffered by index (out-of-order arrival is legal); the
                // `Done`-status packet marks the last index, and the assembled
                // bytes are routed once the stream is contiguous.
                let transfer_id = TransferId::new(packet.transfer_data.transfer_id);
                // A negative index is not a packet of ours: the wire field is
                // signed, and taking it for zero would overwrite the real first
                // packet with a stranger's bytes.
                let index = u32::try_from(packet.transfer_data.packet).ok();
                let status = TransferStatus::from_code(packet.transfer_data.status);
                let progress = if let Some(index) = index
                    && let Some(download) = self.transfers.transfer_downloads.get_mut(&transfer_id)
                {
                    download.insert_chunk(index, packet.transfer_data.data.clone());
                    download.last_progress = now;
                    if matches!(status, TransferStatus::Done) {
                        download.note_last_packet(index);
                    }
                    download.progress()
                } else {
                    TransferProgress::Incomplete
                };
                match progress {
                    TransferProgress::Incomplete => {}
                    TransferProgress::Complete => {
                        if let Some(download) = self.transfers.transfer_downloads.remove(&transfer_id) {
                            let data = download.assemble();
                            match download.purpose {
                                TransferPurpose::TaskInventoryItem { task, item } => {
                                    self.events.push_back(Event::TaskItemAssetReceived {
                                        transfer_id,
                                        task,
                                        item,
                                        asset_type: download.asset_type,
                                        data,
                                    });
                                }
                                TransferPurpose::InventoryItem { item } => {
                                    self.events.push_back(Event::InventoryItemAssetReceived {
                                        transfer_id,
                                        item,
                                        asset_type: download.asset_type,
                                        data,
                                    });
                                }
                                TransferPurpose::EstateCovenant => {
                                    self.events.push_back(Event::EstateCovenantAssetReceived {
                                        transfer_id,
                                        data,
                                    });
                                }
                            }
                        }
                    }
                    TransferProgress::Failed(reason) => {
                        // The bytes on hand are not the asset, so fail the
                        // fetch rather than hand a caller a corrupt one — and
                        // tell the simulator to stop serving it, as the
                        // reference does when it gives up on a transfer.
                        let download = self.transfers.transfer_downloads.remove(&transfer_id);
                        tracing::warn!(%transfer_id, "abandoning a UDP asset transfer: {reason}");
                        if let Some(circuit) = self.circuit.as_mut() {
                            let _ignored = circuit.send_transfer_abort(transfer_id, now);
                        }
                        self.events.push_back(Event::TransferFailed {
                            transfer_id,
                            item: download.and_then(|download| download.purpose.item()),
                            status: TransferStatus::Error,
                        });
                    }
                }
            }
            AnyMessage::ImageData(image) => {
                // The first packet of a UDP texture download: the codec/size/
                // packet-count header plus packet 0's data.
                let id = image.image_id.id;
                let completed = if let Some(download) = self.transfers.texture_downloads.get_mut(&id) {
                    download.note_header(
                        ImageCodec::from_code(image.image_id.codec),
                        image.image_id.packets,
                        image.image_data.data.clone(),
                    );
                    download.note_progress(now);
                    download.is_complete()
                } else {
                    false
                };
                if completed && let Some(download) = self.transfers.texture_downloads.remove(&id) {
                    let texture = Texture {
                        id: TextureKey::from(id),
                        codec: download.codec,
                        data: download.assemble(),
                    };
                    self.events
                        .push_back(Event::TextureReceived(Box::new(texture)));
                }
            }
            AnyMessage::ImagePacket(image) => {
                // A follow-on packet of a UDP texture download (packets 1..).
                let id = image.image_id.id;
                let packet_index = image.image_id.packet;
                let completed = if let Some(download) = self.transfers.texture_downloads.get_mut(&id) {
                    download.insert_chunk(packet_index, image.image_data.data.clone());
                    download.note_progress(now);
                    download.is_complete()
                } else {
                    false
                };
                if completed && let Some(download) = self.transfers.texture_downloads.remove(&id) {
                    let texture = Texture {
                        id: TextureKey::from(id),
                        codec: download.codec,
                        data: download.assemble(),
                    };
                    self.events
                        .push_back(Event::TextureReceived(Box::new(texture)));
                }
            }
            AnyMessage::ImageNotInDatabase(missing) => {
                let id = missing.image_id.id;
                self.transfers.texture_downloads.remove(&id);
                self.events
                    .push_back(Event::TextureNotFound(TextureKey::from(id)));
            }
            // The agent's own current wearables, pushed at login and after every
            // wearable change (or in reply to `AgentWearablesRequest`).
            AnyMessage::AgentWearablesUpdate(update) => {
                let wearables = update
                    .wearable_data
                    .iter()
                    .map(|block| {
                        let item_id = InventoryKey::from(block.item_id);
                        let mut asset_id = crate::types::optional_uuid_from_wire(block.asset_id);
                        // Some grids (OpenSim) echo a just-worn item without
                        // resolving its asset id — a freshly added layer arrives with
                        // a nil asset id and would be dropped from the client-side
                        // bake (which fetches per asset id), so the added garment
                        // never composites. Resolve it from the inventory cache the
                        // item was fetched into, matching the reference viewer, which
                        // keys the worn set on inventory items, not the wire echo.
                        if asset_id.is_none_or(|id| id.is_nil())
                            && let Some(item) = self.inventory.item(item_id)
                            && !item.asset_id.is_nil()
                        {
                            asset_id = Some(item.asset_id);
                        }
                        Wearable {
                            item_id,
                            asset_id,
                            wearable_type: WearableType::from_code(block.wearable_type),
                        }
                    })
                    .collect();
                self.events.push_back(Event::AgentWearables {
                    serial: update.agent_data.serial_num,
                    wearables,
                });
            }
            // The simulator could not find one of the agent's temporary baked
            // textures and is asking the viewer to rebake and re-upload it.
            AnyMessage::RebakeAvatarTextures(rebake) => {
                self.events.push_back(Event::RebakeAvatarTextures {
                    texture_id: TextureKey::from(rebake.texture_data.texture_id),
                });
            }
            // The simulator informs this agent that a friendship has ended; the
            // agent's own id in `AgentData` is redundant, only the former
            // friend (`ExBlock.OtherID`) matters.
            AnyMessage::TerminateFriendship(terminate) => {
                let other = FriendKey::from(terminate.ex_block.other_id);
                // A former friend must never linger as online or in the roster.
                self.friends.remove(&other);
                self.online.remove(&other);
                self.events.push_back(Event::FriendshipTerminated { other });
            }
            // Another agent offered this agent their calling card (a reference
            // card to that avatar, not a friendship request). `AgentData.AgentID`
            // is the offering agent; `AgentBlock.DestID` is this agent and is
            // dropped.
            AnyMessage::OfferCallingCard(offer) => {
                self.events.push_back(Event::CallingCardOffered {
                    offering_agent: AgentKey::from(offer.agent_data.agent_id),
                    transaction: TransactionId::from(offer.agent_block.transaction_id),
                });
            }
            // A calling card this agent offered was accepted. `AgentData.AgentID`
            // is the accepting agent; the `FolderData` destination folder is the
            // accepter's own inventory and is dropped.
            AnyMessage::AcceptCallingCard(accept) => {
                self.events.push_back(Event::CallingCardAccepted {
                    agent: AgentKey::from(accept.agent_data.agent_id),
                    transaction: TransactionId::from(accept.transaction_block.transaction_id),
                });
            }
            // A calling card this agent offered was declined.
            AnyMessage::DeclineCallingCard(decline) => {
                self.events.push_back(Event::CallingCardDeclined {
                    agent: AgentKey::from(decline.agent_data.agent_id),
                    transaction: TransactionId::from(decline.transaction_block.transaction_id),
                });
            }
            // The simulator removed inventory items server-side (e.g. a delete
            // made from another session). The echoed `AgentData.AgentID` is
            // dropped; a client mirroring inventory drops these items.
            AnyMessage::RemoveInventoryItem(remove) => {
                let items: Vec<InventoryKey> = remove
                    .inventory_data
                    .iter()
                    .map(|block| InventoryKey::from(block.item_id))
                    .collect();
                self.grid_removed_inventory(&[], &items);
                self.events.push_back(Event::InventoryItemsRemoved { items });
            }
            // The simulator removed inventory folders server-side.
            AnyMessage::RemoveInventoryFolder(remove) => {
                let folders: Vec<InventoryFolderKey> = remove
                    .folder_data
                    .iter()
                    .map(|block| InventoryFolderKey::from(block.folder_id))
                    .collect();
                self.grid_removed_inventory(&folders, &[]);
                self.events.push_back(Event::InventoryFoldersRemoved { folders });
            }
            // The simulator removed a mixed set of folders and items server-side
            // in one message.
            AnyMessage::RemoveInventoryObjects(remove) => {
                let folders: Vec<InventoryFolderKey> = remove
                    .folder_data
                    .iter()
                    .map(|block| InventoryFolderKey::from(block.folder_id))
                    .collect();
                let items: Vec<InventoryKey> = remove
                    .item_data
                    .iter()
                    .map(|block| InventoryKey::from(block.item_id))
                    .collect();
                self.grid_removed_inventory(&folders, &items);
                self.events
                    .push_back(Event::InventoryObjectsRemoved { folders, items });
            }
            // The simulator re-parented (and optionally renamed) inventory items
            // server-side. An empty `NewName` means the move does not rename.
            AnyMessage::MoveInventoryItem(move_item) => {
                self.events.push_back(Event::InventoryItemsMoved {
                    stamp: move_item.agent_data.stamp,
                    moves: move_item
                        .inventory_data
                        .iter()
                        .map(|block| {
                            let new_name = trimmed_string(&block.new_name);
                            InventoryItemMove {
                                item: InventoryKey::from(block.item_id),
                                folder: InventoryFolderKey::from(block.folder_id),
                                new_name: if new_name.is_empty() {
                                    None
                                } else {
                                    Some(new_name)
                                },
                            }
                        })
                        .collect(),
                });
            }
            // The contents serial and Xfer filename of an in-world object's task
            // inventory, in reply to a `RequestTaskInventory`.
            AnyMessage::ReplyTaskInventory(reply) => {
                let task = ObjectKey::from(reply.inventory_data.task_id);
                let serial = reply.inventory_data.serial;
                let filename = trimmed_string(&reply.inventory_data.filename);
                self.events
                    .push_back(Event::TaskInventoryReply(TaskInventoryReply {
                        task,
                        serial,
                        filename: filename.clone(),
                    }));
                // If `fetch_task_inventory` asked for this object's parsed
                // contents, follow the reply to its `Xfer` file (or emit an empty
                // listing directly when the task inventory is empty).
                let claimed = self.transfers.pending_task_inventory.remove(&task).is_some()
                    || self.transfers.pending_task_inventory_unresolved.pop_front().is_some();
                let held = self.transfers.held_task_serials.remove(&task);
                if claimed {
                    if held == Some(serial) {
                        // The listing the caller holds is the prim's: there
                        // is nothing to download.
                        self.events
                            .push_back(Event::TaskInventoryUnchanged { task, serial });
                    } else if filename.is_empty() {
                        self.events.push_back(Event::TaskInventoryContents {
                            task,
                            serial,
                            items: Vec::new(),
                        });
                    } else {
                        self.start_xfer_download(
                            XferPurpose::TaskInventory { task, serial },
                            &filename,
                            now,
                        )?;
                    }
                }
            }
            // The agent's own account contact preferences, in reply to a
            // `UserInfoRequest`. The echoed `AgentData.AgentID` is dropped.
            AnyMessage::UserInfoReply(reply) => {
                self.events.push_back(Event::UserInfo(UserInfo {
                    im_via_email: reply.user_data.im_via_e_mail,
                    directory_visibility: DirectoryVisibility::from_wire(&trimmed_string(
                        &reply.user_data.directory_visibility,
                    )),
                    email: trimmed_string(&reply.user_data.e_mail),
                }));
            }
            // A delayed derez succeeded with no inventory created on the viewer
            // (e.g. a save into task inventory); correlate via the transaction id.
            AnyMessage::DeRezAck(ack) => {
                self.events.push_back(Event::DeRezAck {
                    transaction: TransactionId::from(ack.transaction_data.transaction_id),
                    success: ack.transaction_data.success,
                });
            }
            // The simulator forced this agent's object selection. The region-local
            // ids are scoped to the originating circuit.
            AnyMessage::ForceObjectSelect(force) => {
                if let Some(circuit_id) = self.circuit_id_for(from) {
                    self.events.push_back(Event::ForceObjectSelect {
                        reset_list: force.header.reset_list,
                        objects: force
                            .data
                            .iter()
                            .map(|block| {
                                ScopedObjectId::new(circuit_id, RegionLocalObjectId(block.local_id))
                            })
                            .collect(),
                    });
                }
            }
            // The simulator granted (or revoked, with level 0) this agent's
            // god-like powers. The wire `Token` is checked on the sim and ignored
            // by the viewer, so it is dropped.
            AnyMessage::GrantGodlikePowers(grant) => {
                self.events.push_back(Event::GodlikePowersGranted {
                    god_level: grant.grant_data.god_level,
                });
            }
            // The reply to a baked-texture cache query (`AgentCachedTexture`).
            AnyMessage::AgentCachedTextureResponse(response) => {
                self.events.push_back(Event::CachedTextureResponse {
                    serial: response.agent_data.serial_num,
                    textures: response
                        .wearable_data
                        .iter()
                        .map(|block| (block.texture_index, block.texture_id))
                        .collect(),
                });
            }
            // Periodic region performance telemetry (~1 Hz). `RegionX`/`RegionY`
            // carry the region's map-tile indices (grid coordinates); the
            // 64-bit extended flags are absent when the sim sends no
            // `RegionInfo` block.
            AnyMessage::SimStats(stats) => {
                let region_flags_extended = stats
                    .region_info
                    .first()
                    .map(|info| RegionFlags::from_bits(info.region_flags_extended));
                // The only message that tells of a Debug-tab change
                // (`setregiondebug` sends no `RegionInfo`): keep the flags it
                // carries as the region's current ones.
                if let Some(circuit_id) = self.circuit_id_for(from) {
                    self.note_region_flags(
                        circuit_id,
                        region_flags_extended
                            .unwrap_or_else(|| RegionFlags::from_legacy(stats.region.region_flags)),
                    );
                }
                self.events.push_back(Event::SimStats(Box::new(RegionStats {
                    grid_coordinates: GridCoordinates::new(
                        stats.region.region_x,
                        stats.region.region_y,
                    ),
                    region_flags: RegionFlags::from_legacy(stats.region.region_flags),
                    object_capacity: stats.region.object_capacity,
                    region_flags_extended,
                    stats: stats
                        .stat
                        .iter()
                        .map(|block| (SimStatId::from_id(block.stat_id), block.stat_value))
                        .collect(),
                })));
            }
            // The simulator's world clock and sun state, so the viewer can
            // resynchronise its day cycle.
            AnyMessage::SimulatorViewerTimeMessage(time) => {
                self.events
                    .push_back(Event::SimulatorTime(Box::new(SimulatorTime {
                        usec_since_start: time.time_info.usec_since_start,
                        sec_per_day: time.time_info.sec_per_day,
                        sec_per_year: time.time_info.sec_per_year,
                        sun_direction: time.time_info.sun_direction.clone(),
                        sun_phase: time.time_info.sun_phase,
                        sun_ang_velocity: time.time_info.sun_ang_velocity.clone(),
                    })));
            }
            // The reply to a `FindAgent` lookup: the located global positions.
            AnyMessage::FindAgent(find) => {
                self.events.push_back(Event::FindAgentReply {
                    hunter: find.agent_block.hunter,
                    prey: find.agent_block.prey,
                    locations: find
                        .location_block
                        .iter()
                        .map(|block| (block.global_x, block.global_y))
                        .collect(),
                });
            }
            // The people results of a `DirFindQuery` (people search).
            AnyMessage::DirPeopleReply(reply) => {
                self.events.push_back(Event::DirPeopleReply {
                    query_id: reply.query_data.query_id,
                    results: reply
                        .query_replies
                        .iter()
                        .map(|block| DirPeopleResult {
                            agent_id: AgentKey::from(block.agent_id),
                            first_name: trimmed_string(&block.first_name),
                            last_name: trimmed_string(&block.last_name),
                            group: trimmed_string(&block.group),
                            online: block.online,
                            reputation: block.reputation,
                        })
                        .collect(),
                });
            }
            // The group results of a `DirFindQuery` (group search).
            AnyMessage::DirGroupsReply(reply) => {
                self.events.push_back(Event::DirGroupsReply {
                    query_id: reply.query_data.query_id,
                    results: reply
                        .query_replies
                        .iter()
                        .map(|block| DirGroupResult {
                            group_id: GroupKey::from(block.group_id),
                            group_name: trimmed_string(&block.group_name),
                            members: block.members,
                            search_order: block.search_order,
                        })
                        .collect(),
                });
            }
            // The event results of a `DirFindQuery` (event search).
            AnyMessage::DirEventsReply(reply) => {
                self.events.push_back(Event::DirEventsReply {
                    query_id: reply.query_data.query_id,
                    results: reply
                        .query_replies
                        .iter()
                        .map(|block| DirEventResult {
                            owner_id: block.owner_id,
                            name: trimmed_string(&block.name),
                            event_id: EventId::new(block.event_id),
                            date: trimmed_string(&block.date),
                            unix_time: block.unix_time,
                            event_flags: block.event_flags,
                        })
                        .collect(),
                    status: reply
                        .status_data
                        .first()
                        .map_or(0, |status| status.status),
                });
            }
            // The results of a `DirClassifiedQuery`.
            AnyMessage::DirClassifiedReply(reply) => {
                self.events.push_back(Event::DirClassifiedReply {
                    query_id: reply.query_data.query_id,
                    results: reply
                        .query_replies
                        .iter()
                        .map(|block| {
                            Ok(DirClassifiedResult {
                                classified_id: ClassifiedKey::from(block.classified_id),
                                name: trimmed_string(&block.name),
                                classified_flags: block.classified_flags,
                                creation_date: block.creation_date,
                                expiration_date: block.expiration_date,
                                price_for_listing: crate::types::linden_from_wire(
                                    "PriceForListing",
                                    block.price_for_listing,
                                )?,
                            })
                        })
                        .collect::<Result<_, sl_wire::WireError>>()?,
                    status: reply
                        .status_data
                        .first()
                        .map_or(0, |status| status.status),
                });
            }
            // The results of a `DirPlacesQuery`.
            AnyMessage::DirPlacesReply(reply) => {
                self.events.push_back(Event::DirPlacesReply {
                    query_id: reply
                        .query_data
                        .first()
                        .map_or_else(Uuid::nil, |query| query.query_id),
                    results: reply
                        .query_replies
                        .iter()
                        .map(|block| DirPlaceResult {
                            parcel_id: ParcelKey::from(block.parcel_id),
                            name: trimmed_string(&block.name),
                            for_sale: block.for_sale,
                            auction: block.auction,
                            dwell: block.dwell,
                        })
                        .collect(),
                    status: reply
                        .status_data
                        .first()
                        .map_or(0, |status| status.status),
                });
            }
            // The results of a `DirLandQuery`.
            AnyMessage::DirLandReply(reply) => {
                self.events.push_back(Event::DirLandReply {
                    query_id: reply.query_data.query_id,
                    results: reply
                        .query_replies
                        .iter()
                        .map(|block| {
                            Ok(DirLandResult {
                                parcel_id: ParcelKey::from(block.parcel_id),
                                name: trimmed_string(&block.name),
                                auction: block.auction,
                                for_sale: block.for_sale,
                                sale_price: crate::types::linden_price_from_wire(
                                    block.for_sale,
                                    "SalePrice",
                                    block.sale_price,
                                )?,
                                actual_area: crate::types::land_area_from_wire(
                                    "ActualArea",
                                    block.actual_area,
                                )?,
                                // The UDP template leaves the SKU out.
                                product_sku: None,
                            })
                        })
                        .collect::<Result<_, sl_wire::WireError>>()?,
                });
            }
            // The results of an `AvatarPickerRequest` (name autocomplete).
            AnyMessage::AvatarPickerReply(reply) => {
                self.events.push_back(Event::AvatarPickerReply {
                    query_id: reply.agent_data.query_id,
                    results: reply
                        .data
                        .iter()
                        .map(|block| AvatarPickerResult {
                            avatar_id: AgentKey::from(block.avatar_id),
                            first_name: trimmed_string(&block.first_name),
                            last_name: trimmed_string(&block.last_name),
                            // The legacy message carries no username / display
                            // name; only the capability does.
                            username: String::new(),
                            display_name: String::new(),
                        })
                        .collect(),
                });
            }
            // The results of a `PlacesQuery` (land holdings).
            AnyMessage::PlacesReply(reply) => {
                self.events.push_back(Event::PlacesReply {
                    query_id: reply.agent_data.query_id,
                    transaction_id: reply.transaction_data.transaction_id,
                    results: reply
                        .query_data
                        .iter()
                        .map(|block| {
                            Ok(PlacesResult {
                                owner_id: block.owner_id,
                                name: trimmed_string(&block.name),
                                description: trimmed_string(&block.desc),
                                actual_area: crate::types::land_area_from_wire(
                                    "ActualArea",
                                    block.actual_area,
                                )?,
                                billable_area: crate::types::land_area_from_wire(
                                    "BillableArea",
                                    block.billable_area,
                                )?,
                                flags: block.flags,
                                global_position: GlobalCoordinates::new(
                                    f64::from(block.global_x),
                                    f64::from(block.global_y),
                                    f64::from(block.global_z),
                                ),
                                sim_name: sl_wire::region_name_from_wire(
                                    "SimName",
                                    &trimmed_string(&block.sim_name),
                                )?,
                                snapshot_id: crate::types::optional_key_from_wire(block.snapshot_id),
                                dwell: block.dwell,
                                price: crate::types::linden_from_wire("Price", block.price)?,
                                // The UDP template leaves the SKU out.
                                product_sku: None,
                            })
                        })
                        .collect::<Result<_, sl_wire::WireError>>()?,
                });
            }
            // The full detail of an event, in reply to an `EventInfoRequest`.
            AnyMessage::EventInfoReply(reply) => {
                let data = &reply.event_data;
                let [global_x, global_y, global_z] = data.global_pos;
                self.events.push_back(Event::EventInfoReply {
                    info: EventInfo {
                        event_id: EventId::new(data.event_id),
                        creator: AgentKey::from(parse_uuid_string("Creator", &data.creator)?),
                        name: trimmed_string(&data.name),
                        category: trimmed_string(&data.category),
                        description: trimmed_string(&data.desc),
                        date: trimmed_string(&data.date),
                        date_utc: data.date_utc,
                        duration: data.duration,
                        cover: data.cover,
                        amount: crate::types::linden_cover_from_wire(data.cover, data.amount),
                        sim_name: sl_wire::region_name_from_wire(
                            "SimName",
                            &trimmed_string(&data.sim_name),
                        )?,
                        global_position: GlobalCoordinates::new(global_x, global_y, global_z),
                        flags: data.event_flags,
                    },
                });
            }
            // A classified's click counts, which Second Life sends with every
            // `ClassifiedInfoReply`.
            AnyMessage::GenericMessage(generic)
                if trimmed_string(&generic.method_data.method) == "classifiedclickthrough" =>
            {
                let params: Vec<Vec<u8>> = generic
                    .param_list
                    .iter()
                    .map(|block| block.parameter.clone())
                    .collect();
                match super::profile_caps::classified_click_through(&params) {
                    Some(event) => self.events.push_back(event),
                    None => tracing::warn!(
                        "a classifiedclickthrough generic message did not read as click counts"
                    ),
                }
            }
            AnyMessage::GenericMessage(generic)
                // The sim NUL-terminates the method name on the wire.
                if trimmed_string(&generic.method_data.method) == "emptymutelist" =>
            {
                self.note_mute_list(Vec::new());
            }
            // An experience pushing an environment at this agent
            // (`llSetEnvironment`) — the one live environment change in the
            // protocol, and the only `GenericMessage` feature here that both
            // envelopes carry: the reference dispatches `GenericMessage` and
            // `LargeGenericMessage` through one handler, and a partial push
            // carrying a whole sky fragment is exactly the payload the large
            // envelope exists for.
            AnyMessage::GenericMessage(generic)
                if trimmed_string(&generic.method_data.method)
                    == sl_wire::PUSH_EXP_ENVIRONMENT_METHOD =>
            {
                let params: Vec<Vec<u8>> = generic
                    .param_list
                    .iter()
                    .map(|block| block.parameter.clone())
                    .collect();
                self.push_environment_push(generic.method_data.invoice, params, false);
            }
            AnyMessage::LargeGenericMessage(generic)
                if trimmed_string(&generic.method_data.method)
                    == sl_wire::PUSH_EXP_ENVIRONMENT_METHOD =>
            {
                let params: Vec<Vec<u8>> = generic
                    .param_list
                    .iter()
                    .map(|block| block.parameter.clone())
                    .collect();
                self.push_environment_push(generic.method_data.invoice, params, true);
            }
            // An experience reporting, after the fact, a permission it exercised
            // on this agent. Like the environment push it is dispatched off both
            // envelopes, because the reference routes both through the one
            // `gGenericDispatcher` the handler is registered on.
            AnyMessage::GenericMessage(generic)
                if trimmed_string(&generic.method_data.method)
                    == sl_wire::EXPERIENCE_EVENT_METHOD =>
            {
                let params: Vec<Vec<u8>> = generic
                    .param_list
                    .iter()
                    .map(|block| block.parameter.clone())
                    .collect();
                self.push_experience_event(generic.method_data.invoice, params, false);
            }
            AnyMessage::LargeGenericMessage(generic)
                if trimmed_string(&generic.method_data.method)
                    == sl_wire::EXPERIENCE_EVENT_METHOD =>
            {
                let params: Vec<Vec<u8>> = generic
                    .param_list
                    .iter()
                    .map(|block| block.parameter.clone())
                    .collect();
                self.push_experience_event(generic.method_data.invoice, params, true);
            }
            // An optimised streaming envelope: a numeric method id plus a single
            // opaque data blob (e.g. a GLTF material override), surfaced verbatim.
            AnyMessage::GenericStreamingMessage(streaming) => {
                self.events
                    .push_back(Event::GenericStreamingMessage(GenericStreamingMessage {
                        method: streaming.method_data.method,
                        data: streaming.data_block.data.clone(),
                    }));
            }
            // A generic UDP error report: an HTTP-like code plus an originating
            // system path and human-readable message, surfaced verbatim. The
            // `id` correlation field is deliberately polymorphic on the wire, so
            // it stays a raw `Uuid`; the binary `data` blob is kept verbatim.
            AnyMessage::Error(error) => {
                self.events.push_back(Event::ServerError(Box::new(ServerError {
                    agent: AgentKey::from(error.agent_data.agent_id),
                    code: error.data.code,
                    token: trimmed_string(&error.data.token),
                    id: error.data.id,
                    system: trimmed_string(&error.data.system),
                    message: trimmed_string(&error.data.message),
                    data: error.data.data.clone(),
                })));
            }
            // A notice that a feature the agent asked for is unavailable.
            AnyMessage::FeatureDisabled(disabled) => {
                self.events.push_back(Event::FeatureDisabled(FeatureDisabled {
                    message: trimmed_string(&disabled.failure_info.error_message),
                    agent: AgentKey::from(disabled.failure_info.agent_id),
                    transaction: TransactionId::from(disabled.failure_info.transaction_id),
                }));
            }
            // A server-initiated forced logout: surface the kick details, then
            // drive the session to its terminal `Disconnected` state (the
            // routing target address / echoed session id carry nothing useful).
            AnyMessage::KickUser(kick) => {
                let reason = trimmed_string(&kick.user_info.reason);
                self.events.push_back(Event::Kicked(Kick {
                    agent: AgentKey::from(kick.user_info.agent_id),
                    reason: reason.clone(),
                }));
                self.close(DisconnectReason::Kicked { message: reason });
            }
            AnyMessage::ScriptControlChange(change) => {
                // Fold every block into the session-global taken-controls tracker
                // before surfacing the event (the driver still routes the actual
                // inputs from the unchanged event). A take/release pair can arrive
                // in one message; they are applied in order.
                for block in &change.data {
                    self.note_taken_controls(
                        ScriptControlAction::from_take_controls(block.take_controls),
                        ControlFlags::from_bits(block.controls),
                        block.pass_to_agent,
                    );
                }
                let controls = change
                    .data
                    .iter()
                    .map(|block| ScriptControl {
                        action: ScriptControlAction::from_take_controls(block.take_controls),
                        controls: ControlFlags::from_bits(block.controls),
                        pass_to_agent: block.pass_to_agent,
                    })
                    .collect();
                self.events.push_back(Event::ScriptControlChange(controls));
            }
            AnyMessage::SetFollowCamProperties(properties) => {
                let object_id = ObjectKey::from(properties.object_data.object_id);
                let properties = properties
                    .camera_property
                    .iter()
                    .map(|block| FollowCamPropertyValue {
                        property: FollowCamProperty::from_i32(block.r#type),
                        value: block.value,
                    })
                    .collect();
                self.events.push_back(Event::SetFollowCamProperties {
                    object_id,
                    properties,
                });
            }
            AnyMessage::ClearFollowCamProperties(clear) => {
                self.events.push_back(Event::ClearFollowCamProperties {
                    object_id: ObjectKey::from(clear.object_data.object_id),
                });
            }
            AnyMessage::SaveAssetIntoInventory(saved) => {
                if self.agent_id().map(|agent| agent.uuid()) == Some(saved.agent_data.agent_id) {
                    self.events.push_back(Event::AssetSavedIntoInventory {
                        item_id: InventoryKey::from(saved.inventory_data.item_id),
                        new_asset_id: saved.inventory_data.new_asset_id,
                    });
                } else {
                    tracing::warn!(
                        agent = %saved.agent_data.agent_id,
                        "a SaveAssetIntoInventory for another agent; dropped"
                    );
                }
            }
            AnyMessage::AgentAlertMessage(alert) => {
                let message = trimmed_string(&alert.alert_data.message);
                let notice = crate::RegionRestartNotice::from_text(&message);
                self.events.push_back(Event::AgentAlertMessage {
                    agent_id: AgentKey::from(alert.agent_data.agent_id),
                    modal: alert.alert_data.modal,
                    message,
                });
                if let Some(notice) = notice {
                    self.events.push_back(Event::RegionRestart(notice));
                }
            }
            AnyMessage::MeanCollisionAlert(alert) => {
                let collisions = alert
                    .mean_collision
                    .iter()
                    .map(|block| MeanCollision {
                        victim: block.victim,
                        perp: block.perp,
                        time: block.time,
                        magnitude: block.mag,
                        collision_type: MeanCollisionType::from_u8(block.r#type),
                    })
                    .collect();
                self.events.push_back(Event::MeanCollisionAlert(collisions));
            }
            AnyMessage::HealthMessage(health) => {
                self.events.push_back(Event::HealthMessage {
                    health: health.health_data.health,
                });
            }
            AnyMessage::CameraConstraint(constraint) => {
                self.events.push_back(Event::CameraConstraint {
                    plane: constraint.camera_collide_plane.plane,
                });
            }
            AnyMessage::ViewerFrozenMessage(frozen) => {
                self.events.push_back(Event::ViewerFrozen {
                    frozen: frozen.frozen_data.data,
                });
            }
            AnyMessage::LoadURL(load) => {
                let data = &load.data;
                self.events
                    .push_back(Event::LoadUrl(Box::new(LoadUrlRequest {
                        object_name: trimmed_string(&data.object_name),
                        object_id: ObjectKey::from(data.object_id),
                        owner: crate::types::owner_key_from_wire(
                            data.owner_id,
                            data.owner_is_group,
                        ),
                        message: trimmed_string(&data.message),
                        url: sl_wire::url_from_wire("URL", &trimmed_string(&data.url))?,
                    })));
            }
            AnyMessage::ScriptTeleportRequest(request) => {
                let data = &request.data;
                self.events
                    .push_back(Event::ScriptTeleport(Box::new(ScriptTeleportRequest {
                        object_name: trimmed_string(&data.object_name),
                        region_name: sl_wire::region_name_from_wire(
                            "SimName",
                            &trimmed_string(&data.sim_name),
                        )?,
                        position: RegionCoordinates::new(
                            data.sim_position.x,
                            data.sim_position.y,
                            data.sim_position.z,
                        ),
                        look_at: Direction::new(data.look_at.x, data.look_at.y, data.look_at.z),
                        flags: request
                            .options
                            .first()
                            .map(|option| ScriptTeleportFlags(option.flags)),
                    })));
            }
            AnyMessage::AgentDataUpdate(update) => {
                self.events
                    .push_back(Event::ActiveGroupChanged(Box::new(active_group(
                        &update.agent_data,
                    ))));
            }
            AnyMessage::AgentGroupDataUpdate(update) => {
                let event = Event::GroupMemberships(
                    update
                        .group_data
                        .iter()
                        .map(group_membership)
                        .collect::<Result<_, _>>()?,
                );
                self.note_memberships(&event);
                self.events.push_back(event);
            }
            AnyMessage::GroupMembersReply(reply) => {
                self.events.push_back(Event::GroupMembers {
                    group_id: GroupKey::from(reply.group_data.group_id),
                    request_id: reply.group_data.request_id,
                    member_count: reply.group_data.member_count,
                    // A reply with no members (Second Life's to an outsider)
                    // carries one block naming nobody; the reference skips it.
                    members: reply
                        .member_data
                        .iter()
                        .filter(|member| !member.agent_id.is_nil())
                        .map(group_member)
                        .collect::<Result<_, _>>()?,
                });
            }
            AnyMessage::GroupRoleDataReply(reply) => {
                self.events.push_back(Event::GroupRoleData {
                    group_id: GroupKey::from(reply.group_data.group_id),
                    request_id: reply.group_data.request_id,
                    role_count: reply.group_data.role_count,
                    // A reply with no roles (Second Life's to an outsider)
                    // carries one nameless block for no role.
                    roles: reply
                        .role_data
                        .iter()
                        .filter(|role| {
                            !(role.role_id.is_nil() && role.name.iter().all(|byte| *byte == 0))
                        })
                        .map(group_role)
                        .collect(),
                });
            }
            AnyMessage::GroupRoleMembersReply(reply) => {
                self.events.push_back(Event::GroupRoleMembers {
                    group_id: GroupKey::from(reply.agent_data.group_id),
                    request_id: reply.agent_data.request_id,
                    total_pairs: reply.agent_data.total_pairs,
                    pairs: reply
                        .member_data
                        .iter()
                        .map(|pair| GroupRoleMember {
                            role_id: crate::types::optional_key_from_wire(pair.role_id),
                            member_id: AgentKey::from(pair.member_id),
                        })
                        .collect(),
                });
            }
            AnyMessage::GroupTitlesReply(reply) => {
                self.events.push_back(Event::GroupTitles {
                    group_id: GroupKey::from(reply.agent_data.group_id),
                    request_id: reply.agent_data.request_id,
                    titles: reply.group_data.iter().map(group_title).collect(),
                });
            }
            AnyMessage::GroupProfileReply(reply) => {
                self.events
                    .push_back(Event::GroupProfileReceived(Box::new(group_profile(
                        &reply.group_data,
                    )?)));
            }
            AnyMessage::GroupNoticesListReply(reply) => {
                self.events.push_back(Event::GroupNotices {
                    group_id: GroupKey::from(reply.agent_data.group_id),
                    // A group without notices is answered with one entry of
                    // no id ("No notices."), which the reference shows as the
                    // list's empty text rather than as a notice.
                    notices: reply
                        .data
                        .iter()
                        .filter(|notice| !notice.notice_id.is_nil())
                        .map(group_notice)
                        .collect(),
                });
            }
            AnyMessage::GroupAccountSummaryReply(reply) => {
                self.events
                    .push_back(Event::GroupAccountSummary(group_account_summary(reply)?));
            }
            AnyMessage::GroupAccountDetailsReply(reply) => {
                self.events
                    .push_back(Event::GroupAccountDetails(group_account_details(reply)));
            }
            AnyMessage::GroupAccountTransactionsReply(reply) => {
                self.events
                    .push_back(Event::GroupAccountTransactions(group_account_transactions(
                        reply,
                    )));
            }
            AnyMessage::GroupActiveProposalItemReply(reply) => {
                self.events.push_back(Event::GroupActiveProposals {
                    group_id: GroupKey::from(reply.agent_data.group_id),
                    transaction_id: reply.transaction_data.transaction_id,
                    total_num_items: reply.transaction_data.total_num_items,
                    proposals: reply
                        .proposal_data
                        .iter()
                        .map(group_active_proposal_item)
                        .collect(),
                });
            }
            AnyMessage::GroupVoteHistoryItemReply(reply) => {
                self.events.push_back(Event::GroupVoteHistory {
                    group_id: GroupKey::from(reply.agent_data.group_id),
                    transaction_id: reply.transaction_data.transaction_id,
                    total_num_items: reply.transaction_data.total_num_items,
                    item: group_vote_history_item(reply),
                });
            }
            AnyMessage::CreateGroupReply(reply) => {
                self.events.push_back(Event::CreateGroupResult {
                    group_id: GroupKey::from(reply.reply_data.group_id),
                    success: reply.reply_data.success,
                    message: trimmed_string(&reply.reply_data.message),
                });
            }
            AnyMessage::JoinGroupReply(reply) => {
                let event = Event::JoinGroupResult {
                    group_id: GroupKey::from(reply.group_data.group_id),
                    success: reply.group_data.success,
                };
                self.note_memberships(&event);
                self.events.push_back(event);
            }
            AnyMessage::LeaveGroupReply(reply) => {
                let event = Event::LeaveGroupResult {
                    group_id: GroupKey::from(reply.group_data.group_id),
                    success: reply.group_data.success,
                };
                self.note_memberships(&event);
                self.events.push_back(event);
            }
            AnyMessage::AgentDropGroup(drop) => {
                let event = Event::DroppedFromGroup {
                    group_id: GroupKey::from(drop.agent_data.group_id),
                };
                self.note_memberships(&event);
                self.events.push_back(event);
            }
            AnyMessage::EjectGroupMemberReply(reply) => {
                self.events.push_back(Event::EjectGroupMemberResult {
                    group_id: GroupKey::from(reply.group_data.group_id),
                    success: reply.eject_data.success,
                });
            }
            AnyMessage::OnlineNotification(notification) => {
                let ids = notification
                    .agent_block
                    .iter()
                    .map(|block| FriendKey::from(block.agent_id))
                    .collect::<Vec<_>>();
                // Record presence: this is one of the only two handlers that
                // mutate `online` (the other is the offline removal below, plus
                // a terminated friendship). No IM / chat path ever touches it.
                self.online.extend(ids.iter().copied());
                if !ids.is_empty() {
                    self.events.push_back(Event::FriendsOnline(ids));
                }
            }
            AnyMessage::OfflineNotification(notification) => {
                let ids = notification
                    .agent_block
                    .iter()
                    .map(|block| FriendKey::from(block.agent_id))
                    .collect::<Vec<_>>();
                for id in &ids {
                    self.online.remove(id);
                    // Presence-driven auto-reset (A7): an offlined friend can no
                    // longer be typing, and a friend who crashed without a
                    // `SessionLeave` would otherwise linger in every group /
                    // conference roster. Drop them from `typing` and
                    // `participants` in each session — the fast path for friends
                    // that grant see-online, layering with the sim's
                    // `SessionLeave` (which covers non-friends too) and the 9 s
                    // typing expiry. No session is removed and no per-session
                    // "offline" marker is stored: a 1:1 persists to logout (its
                    // peer-offline state is `!is_online(peer)`), so `FriendsOnline`
                    // needs no chat action. The `FriendKey` and the roster's
                    // `AgentKey` share the same `Key` identity.
                    let agent = AgentKey(id.0);
                    // An offlined friend can no longer be voice-connected
                    // either (B8): the voice roster is dropped on the same
                    // fan-out, idempotent with the agent-list voice updates.
                    for chat_session in self.chat_sessions.values_mut() {
                        chat_session.forget_agent(agent);
                    }
                }
                if !ids.is_empty() {
                    self.events.push_back(Event::FriendsOffline(ids));
                }
            }
            AnyMessage::ChangeUserRights(change) => {
                // The AgentData id distinguishes the direction: when it is our
                // own id, each rights block echoes a change *we* made to a
                // friend (`agent_related` is the friend); otherwise the friend
                // (`AgentData.AgentID`) changed the rights they grant us, and
                // `agent_related` is our own id.
                let own = self
                    .circuit
                    .as_ref()
                    .map_or_else(Uuid::nil, |circuit| circuit.agent_id.uuid());
                for block in &change.rights {
                    let granted_to_us = change.agent_data.agent_id != own;
                    let friend_id = FriendKey::from(if granted_to_us {
                        change.agent_data.agent_id
                    } else {
                        block.agent_related
                    });
                    let rights = FriendRights(block.related_rights);
                    // Update the cached friend's rights by direction:
                    // `granted_to_us` ⇒ the rights the friend grants us
                    // (`rights_received`); otherwise the echo of our own grant
                    // (`rights_granted`). An unknown friend (a rights change
                    // racing ahead of the add signal) is ignored rather than
                    // synthesising a half-known entry.
                    if let Some(cached) = self.friends.get_mut(&friend_id) {
                        if granted_to_us {
                            cached.rights_received = rights;
                        } else {
                            cached.rights_granted = rights;
                        }
                    }
                    self.events.push_back(Event::FriendRightsChanged {
                        friend_id,
                        rights,
                        granted_to_us,
                    });
                }
            }
            AnyMessage::LogoutReply(_) => self.logged_out(),
            _ => {
                // Everything the root circuit shares with a child-agent circuit
                // is handled once, for both, in `dispatch_shared`. It runs
                // *after* the arms above rather than before them, so a root-only
                // refinement of a shared message — the `emptymutelist` and
                // experience `GenericMessage` features, which are the agent's
                // and not a region's — still matches first.
                if !self.dispatch_shared(CircuitRole::Root, from, message, now)? {
                    self.push_diagnostic(Diagnostic::UnhandledMessage {
                        id: message.id(),
                        name: message.name(),
                        status: message.status(),
                        child: false,
                    });
                }
            }
        }
        Ok(())
    }

    /// Advances all timers to `now`, sending keep-alives, retransmissions, and
    /// acknowledgements and detecting timeouts.
    pub fn handle_timeout(&mut self, now: Instant) {
        if self.run_timeout(now).is_err() {
            self.close(DisconnectReason::ProtocolError);
        }
    }

    /// The fallible body of [`Self::handle_timeout`].
    ///
    /// One tick is a fixed sequence of phases, each its own method below. Only
    /// the two that can *end* the session ([`Self::expire_link`] and
    /// [`Self::expire_root_resends`]) cut the tick short, and they do it by
    /// saying so with [`Liveness::Ended`] rather than returning from the middle
    /// of a long body: every other phase runs on every tick, whatever the ones
    /// before it found. A timed-out teleport used to return here too, which cost
    /// that tick its retransmissions, its owed acks, its agent update and the
    /// whole child-circuit loop.
    fn run_timeout(&mut self, now: Instant) -> Result<(), Error> {
        if matches!(self.state, SessionState::Closed) {
            return Ok(());
        }

        self.expire_typing(now);
        self.expire_inventory_fetches(now);
        // Re-issue, and eventually abandon, asset streams that stopped making
        // progress. Every one of these registries is insert-on-request,
        // remove-on-success, so without this a stalled stream strands its
        // partial buffer — and its caller — for the session's life.
        self.expire_asset_transfers(now);
        // Re-ask for linkset roots a tracked child still names but the simulator
        // has not sent: without it a child that never updates again (a worn
        // shoe) waits on one unanswered request for the session's life.
        self.reask_missing_parents(now);

        if self.expire_link(now) == Liveness::Ended {
            return Ok(());
        }
        self.expire_teleport(now);
        if self.expire_root_resends(now) == Liveness::Ended {
            return Ok(());
        }
        self.expire_sit(now);
        self.run_root_circuit_timers(now)?;
        self.run_child_circuit_timers(now);
        self.run_departed_circuit_timers(now);

        Ok(())
    }

    /// Prunes stale "X is typing…" entries: a lost `TypingStop` would otherwise
    /// strand the indicator. The accessor stays `now`-free by pruning here on
    /// the timed loop (an explicit `TypingStop` still clears immediately).
    fn expire_typing(&mut self, now: Instant) {
        for chat_session in self.chat_sessions.values_mut() {
            chat_session
                .typing
                .retain(|_, last_seen| now.saturating_duration_since(*last_seen) < TYPING_TIMEOUT);
        }
    }

    /// Releases inventory folder fetches whose reply never came: a lost UDP
    /// request or a CAPS POST that errored out would otherwise hold its folder
    /// `Fetching` for the session's life, and a full budget of such folders
    /// would pin the background crawl's slots at zero. Each stalled folder
    /// returns to `Unknown` for the next sweep to re-issue, until its retry
    /// budget is spent and the crawl gives up on it.
    fn expire_inventory_fetches(&mut self, now: Instant) {
        for (folder, state) in self.inventory.expire_stalled_fetches(now) {
            if matches!(state, FolderState::Failed) {
                tracing::warn!(
                    %folder,
                    "giving up on inventory folder contents after \
                     {INVENTORY_FETCH_MAX_ATTEMPTS} stalled fetches"
                );
                self.push_diagnostic(Diagnostic::ExpectedReplyMissing {
                    request: Diagnostic::INVENTORY_DESCENDENTS_REQUEST.to_owned(),
                    sequence: None,
                });
            } else {
                tracing::debug!(%folder, "inventory folder contents fetch stalled; requeued");
            }
        }
    }

    /// The two root-circuit deadlines that end the session: a link that has gone
    /// silent past [`INACTIVITY_TIMEOUT`], and a `LogoutRequest` whose
    /// `LogoutReply` never came.
    fn expire_link(&mut self, now: Instant) -> Liveness {
        if self
            .circuit
            .as_ref()
            .is_some_and(|c| now >= c.inactivity_deadline())
        {
            self.close(DisconnectReason::Timeout);
            return Liveness::Ended;
        }

        if self
            .circuit
            .as_ref()
            .and_then(|c| c.timers.logout)
            .is_some_and(|d| now >= d)
        {
            tracing::warn!("logout timed out waiting for LogoutReply");
            self.push_diagnostic(Diagnostic::ExpectedReplyMissing {
                request: Diagnostic::LOGOUT_REQUEST.to_owned(),
                sequence: None,
            });
            self.state = SessionState::Closed;
            self.events.push_back(Event::LoggedOut);
            return Liveness::Ended;
        }

        Liveness::Alive
    }

    /// Fails a teleport whose confirmation never arrived, in place: the session
    /// keeps running where it already is.
    fn expire_teleport(&mut self, now: Instant) {
        if !matches!(self.state, SessionState::Teleporting)
            || !self
                .circuit
                .as_ref()
                .and_then(|c| c.timers.teleport)
                .is_some_and(|d| now >= d)
        {
            return;
        }
        // A handover in flight left the source region live (deferred teardown):
        // drop only the pending destination and stay put, so a lost confirmation
        // fails the teleport in place rather than stranding the session with its
        // child circuits torn down.
        self.abort_pending_handover(now);
        self.state = SessionState::Active;
        self.teleport = TeleportPhase::Idle;
        if let Some(circuit) = self.circuit.as_mut() {
            circuit.timers.teleport = None;
        }
        tracing::warn!("teleport timed out: the grid neither carried it out nor refused it");
        self.push_diagnostic(Diagnostic::ExpectedReplyMissing {
            request: Diagnostic::TELEPORT_REQUEST.to_owned(),
            sequence: None,
        });
        self.events.push_back(Event::TeleportFailed {
            reason: "teleport timed out".to_owned(),
            alert_info: None,
        });
    }

    /// Retransmits what is due on the root circuit, and surfaces what has run
    /// out of retransmissions.
    ///
    /// A packet that gives up is surfaced, but only the ones that establish the
    /// session on the circuit are fatal: a lost `ObjectSelect` or chat line
    /// costs that one action, and the dead link it might hint at is the
    /// inactivity timeout's job to declare.
    fn expire_root_resends(&mut self, now: Instant) -> Liveness {
        let exhausted = self
            .circuit
            .as_mut()
            .map_or_else(Vec::new, |c| c.process_resends(now));
        let mut handshake_lost = false;
        for packet in exhausted {
            tracing::warn!(
                sequence = packet.sequence.get(),
                message = packet.name.unwrap_or("?"),
                "reliable packet exhausted its retransmission budget"
            );
            self.push_diagnostic(Diagnostic::ExpectedReplyMissing {
                request: packet
                    .name
                    .map_or_else(|| "reliable packet".to_owned(), str::to_owned),
                sequence: Some(packet.sequence),
            });
            handshake_lost |= matches!(packet.severity, ReliableSeverity::SessionCritical);
        }
        if handshake_lost {
            self.close(DisconnectReason::HandshakeFailed);
            return Liveness::Ended;
        }
        Liveness::Alive
    }

    /// Surfaces a sit request whose `AvatarSitResponse` never arrived. The
    /// session keeps running — sit is best-effort.
    fn expire_sit(&mut self, now: Instant) {
        if !self
            .circuit
            .as_ref()
            .and_then(|c| c.timers.sit)
            .is_some_and(|d| now >= d)
        {
            return;
        }
        if let Some(circuit) = self.circuit.as_mut() {
            circuit.timers.sit = None;
        }
        // Only a sit still pending went unanswered; one a teleport or a stand
        // already ended is not a missing reply.
        if matches!(self.sit, SitState::AwaitingResponse { .. }) {
            self.sit = SitState::NotSitting;
            tracing::warn!("sit timed out waiting for AvatarSitResponse");
            self.push_diagnostic(Diagnostic::ExpectedReplyMissing {
                request: Diagnostic::SIT_REQUEST.to_owned(),
                sequence: None,
            });
        }
    }

    /// The periodic sends the root circuit owes the simulator: the owed-ack
    /// flush, the agent update (which carries the camera the interest list is
    /// built from) and the keep-alive ping.
    fn run_root_circuit_timers(&mut self, now: Instant) -> Result<(), Error> {
        if self
            .circuit
            .as_ref()
            .and_then(|c| c.ack_flush_deadline())
            .is_some_and(|d| now >= d)
            && let Some(circuit) = self.circuit.as_mut()
        {
            circuit.flush_acks(now)?;
        }

        if self
            .circuit
            .as_ref()
            .and_then(|c| c.timers.agent_update)
            .is_some_and(|d| now >= d)
        {
            let controls = self.controls.bits();
            let agent_flags = self.agent_update_flags();
            let body = self.body_rotation.clone();
            let head = self.head_rotation.clone();
            let camera = self.camera.clone();
            if let Some(circuit) = self.circuit.as_mut() {
                circuit.send_agent_update(controls, agent_flags, body, head, &camera, now)?;
                circuit.timers.agent_update = Some(deadline(now, AGENT_UPDATE_INTERVAL));
            }
        }

        // Send the periodic keep-alive ping on the root circuit; the matching
        // `CompletePingCheck` surfaces as an `Event::Ping` with the round-trip
        // time. Best-effort — a wire-encode failure must not abort the timer loop.
        if self
            .circuit
            .as_ref()
            .and_then(|c| c.timers.ping)
            .is_some_and(|d| now >= d)
            && let Some(circuit) = self.circuit.as_mut()
        {
            let _ignored = circuit.send_start_ping_check(now);
            circuit.timers.ping = Some(deadline(now, PING_INTERVAL));
        }

        Ok(())
    }

    /// Keeps child circuits healthy: flush owed acks, retransmit, advertise the
    /// agent (camera/interest) so the neighbour streams its objects, and drop
    /// any that have gone silent.
    ///
    /// Nothing here fails the session: a dead neighbour, an unflushable ack
    /// batch and a failed agent-update encode are all reported and stepped over,
    /// because returning would skip the remaining children and the dead-child
    /// sweep below — and, through [`Self::handle_timeout`], would close the
    /// session over a circuit it can live without.
    fn run_child_circuit_timers(&mut self, now: Instant) {
        let controls = self.controls.bits();
        let agent_flags = self.agent_update_flags();
        let body = self.body_rotation.clone();
        let head = self.head_rotation.clone();
        let camera = self.camera.clone();
        let mut dead = Vec::new();
        let mut child_exhausted = Vec::new();
        for (addr, child) in &mut self.children {
            if now >= child.inactivity_deadline() {
                dead.push(*addr);
                continue;
            }
            // A child circuit never fails the session, but a reliable packet
            // exhausting its budget there is still worth surfacing.
            child_exhausted.extend(child.process_resends(now));
            // A child's owed acks are its own business: `flush_acks` already
            // sends every `PacketAck` it can, so the error is informational.
            if child.ack_flush_deadline().is_some_and(|d| now >= d)
                && let Err(error) = child.flush_acks(now)
            {
                tracing::warn!(%addr, %error, "failed to flush owed acks on a child circuit");
            }
            if child.timers.agent_update.is_some_and(|d| now >= d) {
                if let Err(error) = child.send_agent_update(
                    controls,
                    agent_flags,
                    body.clone(),
                    head.clone(),
                    &camera,
                    now,
                ) {
                    tracing::warn!(%addr, %error, "failed to send an agent update on a child circuit");
                }
                child.timers.agent_update = Some(deadline(now, AGENT_UPDATE_INTERVAL));
            }
            // Ping the neighbour too, the same cadence as the root; its
            // `CompletePingCheck` surfaces a child-circuit `Event::Ping`. The
            // reply is recorded when it arrives (in `dispatch_child`), so nothing
            // is emitted here. Best-effort — a wire-encode failure is ignored.
            if child.timers.ping.is_some_and(|d| now >= d) {
                let _ignored = child.send_start_ping_check(now);
                child.timers.ping = Some(deadline(now, PING_INTERVAL));
            }
        }
        for packet in child_exhausted {
            tracing::warn!(
                sequence = packet.sequence.get(),
                message = packet.name.unwrap_or("?"),
                "reliable packet on a child circuit exhausted its retransmission budget"
            );
            self.push_diagnostic(Diagnostic::ExpectedReplyMissing {
                request: packet
                    .name
                    .map_or_else(|| "reliable packet".to_owned(), str::to_owned),
                sequence: Some(packet.sequence),
            });
        }
        for addr in dead {
            self.retire_child(addr, NeighborRetirement::Silent, now);
        }
    }

    /// Advances every asset-transfer registry to `now`: re-issues what the
    /// reference viewer re-issues, and drops what has gone quiet for too long.
    ///
    /// Each of these registries is filled when a request goes out and emptied
    /// when the answer completes, with no third path — so a lost reply, a
    /// simulator that stops streaming, or an upload offer that is silently
    /// declined would otherwise hold its buffers (whole asset payloads, for an
    /// upload) until the session ends, and leave whoever asked waiting on an
    /// event that can never arrive.
    fn expire_asset_transfers(&mut self, now: Instant) {
        self.expire_texture_downloads(now);
        self.expire_transfer_downloads(now);
        self.expire_xfers(now);
        self.expire_upload_offers(now);
        self.expire_task_inventory_claims(now);
    }

    /// Re-issues the `RequestImage` of every legacy UDP texture download whose
    /// packet stream has stalled, resuming at the first index still missing, and
    /// gives up on one that has been re-issued
    /// [`TEXTURE_DOWNLOAD_MAX_ATTEMPTS`] times without a packet.
    fn expire_texture_downloads(&mut self, now: Instant) {
        let mut retry = Vec::new();
        let mut abandoned = Vec::new();
        for (id, download) in &mut self.transfers.texture_downloads {
            if now.saturating_duration_since(download.last_progress)
                < TEXTURE_DOWNLOAD_STALL_TIMEOUT
            {
                continue;
            }
            download.last_progress = now;
            if download.attempts >= TEXTURE_DOWNLOAD_MAX_ATTEMPTS {
                abandoned.push(*id);
            } else {
                download.attempts = download.attempts.saturating_add(1);
                retry.push((
                    *id,
                    download.discard_level,
                    download.priority,
                    download.next_missing_packet(),
                ));
            }
        }
        for (id, discard_level, priority, packet) in retry {
            tracing::debug!(%id, packet, "UDP texture download stalled; re-requesting");
            // Best-effort: an encode failure must not abort the timer loop, and
            // the next stall re-tries it anyway.
            if let Some(circuit) = self.circuit.as_mut() {
                let _ignored = circuit.send_request_image(
                    TextureKey::from(id),
                    discard_level,
                    priority,
                    u32::from(packet),
                    0,
                    now,
                );
            }
        }
        for id in abandoned {
            let _download = self.transfers.texture_downloads.remove(&id);
            tracing::warn!(
                %id,
                "giving up on a UDP texture download after \
                 {TEXTURE_DOWNLOAD_MAX_ATTEMPTS} stalled requests"
            );
            self.push_diagnostic(Diagnostic::ExpectedReplyMissing {
                request: Diagnostic::TEXTURE_REQUEST.to_owned(),
                sequence: None,
            });
            self.events
                .push_back(Event::TextureNotFound(TextureKey::from(id)));
        }
    }

    /// Abandons every legacy UDP asset Transfer whose packet stream has been
    /// quiet for [`ASSET_TRANSFER_TIMEOUT`], telling the simulator to stop
    /// serving it and failing the fetch so its caller is not left waiting.
    fn expire_transfer_downloads(&mut self, now: Instant) {
        let expired: Vec<TransferId> = self
            .transfers
            .transfer_downloads
            .iter()
            .filter(|(_, download)| {
                now.saturating_duration_since(download.last_progress) >= ASSET_TRANSFER_TIMEOUT
            })
            .map(|(transfer_id, _)| *transfer_id)
            .collect();
        for transfer_id in expired {
            let download = self.transfers.transfer_downloads.remove(&transfer_id);
            // Best-effort, like every other send on the timer loop.
            if let Some(circuit) = self.circuit.as_mut() {
                let _ignored = circuit.send_transfer_abort(transfer_id, now);
            }
            tracing::warn!(%transfer_id, "giving up on a stalled UDP asset transfer");
            self.push_diagnostic(Diagnostic::ExpectedReplyMissing {
                request: Diagnostic::TRANSFER_REQUEST.to_owned(),
                sequence: None,
            });
            self.events.push_back(Event::TransferFailed {
                transfer_id,
                item: download.and_then(|download| download.purpose.item()),
                status: TransferStatus::Abort,
            });
        }
    }

    /// Abandons every in-flight `Xfer` — inbound download or outbound upload —
    /// that has gone [`XFER_STALL_TIMEOUT`] without a packet or a confirmation,
    /// sending the `AbortXfer` the reference viewer sends in the same situation.
    fn expire_xfers(&mut self, now: Instant) {
        let stalled = |last_progress: Instant| {
            now.saturating_duration_since(last_progress) >= XFER_STALL_TIMEOUT
        };
        // The two registries are keyed independently — download ids are minted
        // here, upload ids by the simulator — so they are swept separately: one
        // sweep over the union could drop an unrelated live transfer that
        // happens to share an id.
        let downloads: Vec<XferId> = self
            .transfers
            .xfer_downloads
            .iter()
            .filter(|(_, download)| stalled(download.last_progress))
            .map(|(xfer_id, _)| *xfer_id)
            .collect();
        for xfer_id in downloads {
            let _download = self.transfers.xfer_downloads.remove(&xfer_id);
            self.abandon_xfer(xfer_id, "download", XFER_TIMEOUT_RESULT, now);
        }
        let uploads: Vec<XferId> = self
            .transfers
            .xfer_uploads
            .iter()
            .filter(|(_, upload)| stalled(upload.last_progress))
            .map(|(xfer_id, _)| *xfer_id)
            .collect();
        for xfer_id in uploads {
            let _upload = self.transfers.xfer_uploads.remove(&xfer_id);
            self.abandon_xfer(xfer_id, "upload", XFER_TIMEOUT_RESULT, now);
        }
    }

    /// Tells the simulator this side has given up on `xfer_id` and surfaces the
    /// give-up, so a caller waiting on the transfer's completion is not left
    /// hanging. `direction` only labels the log line; `result` is the
    /// `LLTErrorCode` the `AbortXfer` and the surfaced event carry, which says
    /// *why* this side gave up.
    fn abandon_xfer(&mut self, xfer_id: XferId, direction: &str, result: i32, now: Instant) {
        // Best-effort, like every other send on the timer loop.
        if let Some(circuit) = self.circuit.as_mut() {
            let _ignored = circuit.send_abort_xfer(xfer_id, result, now);
        }
        tracing::warn!(
            xfer_id = xfer_id.get(),
            direction,
            result,
            "giving up on an Xfer"
        );
        self.push_diagnostic(Diagnostic::ExpectedReplyMissing {
            request: Diagnostic::XFER_REQUEST.to_owned(),
            sequence: None,
        });
        self.events
            .push_back(Event::XferAborted { xfer_id, result });
    }

    /// Withdraws every upload offer the simulator never picked up, dropping the
    /// held payload. An asset offer additionally fails its
    /// [`Session::save_inventory_asset`], whose completion event would otherwise
    /// never come.
    fn expire_upload_offers(&mut self, now: Instant) {
        let expired_files: Vec<String> = self
            .transfers
            .pending_xfer_uploads
            .iter()
            .filter(|(_, offer)| now >= offer.expires)
            .map(|(filename, _)| filename.clone())
            .collect();
        for filename in expired_files {
            let _offer = self.transfers.pending_xfer_uploads.remove(&filename);
            tracing::warn!(%filename, "offered Xfer upload was never requested; withdrawn");
            self.push_diagnostic(Diagnostic::ExpectedReplyMissing {
                request: Diagnostic::XFER_REQUEST.to_owned(),
                sequence: None,
            });
        }
        let expired_assets: Vec<Uuid> = self
            .transfers
            .pending_asset_uploads
            .iter()
            .filter(|(_, offer)| now >= offer.expires)
            .map(|(asset_id, _)| *asset_id)
            .collect();
        for asset_id in expired_assets {
            let _offer = self.transfers.pending_asset_uploads.remove(&asset_id);
            tracing::warn!(%asset_id, "offered asset upload was never pulled; withdrawn");
            self.push_diagnostic(Diagnostic::ExpectedReplyMissing {
                request: Diagnostic::ASSET_UPLOAD_REQUEST.to_owned(),
                sequence: None,
            });
            // The offer expiring *is* this save's answer, so its registration
            // goes with it rather than waiting out the longer save timeout and
            // reporting the same failure twice.
            let transaction_id = self
                .transfers
                .pending_inventory_saves
                .remove(&asset_id)
                .map(|save| save.transaction_id);
            self.events.push_back(Event::InventoryAssetSaved {
                transaction_id,
                asset_id,
                success: false,
            });
        }
        // A save the simulator neither pulled nor answered. An inlined payload
        // has no offer to expire, so without this the caller waits forever.
        let expired_saves: Vec<Uuid> = self
            .transfers
            .pending_inventory_saves
            .iter()
            .filter(|(_, save)| now >= save.expires)
            .map(|(asset_id, _)| *asset_id)
            .collect();
        for asset_id in expired_saves {
            let transaction_id = self
                .transfers
                .pending_inventory_saves
                .remove(&asset_id)
                .map(|save| save.transaction_id);
            tracing::warn!(%asset_id, "inventory asset save was never completed; giving up");
            self.push_diagnostic(Diagnostic::ExpectedReplyMissing {
                request: Diagnostic::ASSET_UPLOAD_REQUEST.to_owned(),
                sequence: None,
            });
            self.events.push_back(Event::InventoryAssetSaved {
                transaction_id,
                asset_id,
                success: false,
            });
        }
    }

    /// Drops task-inventory claims whose `ReplyTaskInventory` never arrived.
    ///
    /// The unresolved queue is the one that matters: its entries are positional,
    /// so a claim left standing is filled by the next *unrelated* reply — an
    /// object whose contents nobody asked to read would be downloaded and parsed
    /// on a stale claim's behalf.
    fn expire_task_inventory_claims(&mut self, now: Instant) {
        for task in self.transfers.expire_task_claims(now) {
            tracing::warn!("task inventory reply never arrived; claim dropped");
            self.push_diagnostic(Diagnostic::ExpectedReplyMissing {
                request: Diagnostic::TASK_INVENTORY_REQUEST.to_owned(),
                sequence: None,
            });
            // Whoever asked is told, so that it can stop waiting.
            self.events
                .push_back(Event::TaskInventoryUnanswered { task });
        }
    }

    /// The earliest instant at which [`Self::expire_asset_transfers`] has work
    /// to do, merged into [`Self::poll_timeout`] so an otherwise idle shell
    /// still wakes for a stalled stream.
    fn next_asset_transfer_deadline(&self) -> Option<Instant> {
        self.transfers.next_deadline()
    }

    /// Enqueues an application message for delivery.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the message fails to encode.
    pub fn enqueue(
        &mut self,
        message: AnyMessage,
        reliability: Reliability,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send(&message, reliability, now)?;
        Ok(())
    }

    /// Sends local chat via `ChatFromViewer`. `chat_type` selects the range
    /// (whisper / normal / shout); `channel` is `0` for ordinary local chat or a
    /// non-zero channel for scripted listeners. Incoming chat is surfaced as
    /// [`Event::ChatReceived`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the message fails to encode.
    pub fn say(
        &mut self,
        message: &str,
        chat_type: ChatType,
        channel: ChatChannel,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_chat_from_viewer(message, chat_type, channel, now)?;
        Ok(())
    }

    /// Broadcasts a local-chat typing indicator via `ChatFromViewer`: a
    /// `StartTyping` message when `typing`, otherwise `StopTyping` (both with no
    /// text). Nearby viewers show or clear the typing animation; the counterpart
    /// is surfaced to other clients as [`Event::ChatTyping`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the message fails to encode.
    pub fn set_typing(&mut self, typing: bool, now: Instant) -> Result<(), Error> {
        let chat_type = if typing {
            ChatType::StartTyping
        } else {
            ChatType::StopTyping
        };
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_chat_from_viewer("", chat_type, ChatChannel(0), now)?;
        Ok(())
    }

    /// The agent's legacy name (`"First Last"`), used as the `FromAgentName` of
    /// outgoing instant messages.
    fn agent_name(&self) -> String {
        format!(
            "{} {}",
            self.login.request.first_name, self.login.request.last_name
        )
    }

    /// Sends a direct (1:1) instant message to `to_agent_id` via
    /// `ImprovedInstantMessage`. Incoming IMs are surfaced as
    /// [`Event::InstantMessageReceived`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the message fails to encode.
    pub fn send_instant_message(
        &mut self,
        to_agent_id: AgentKey,
        message: &str,
        now: Instant,
    ) -> Result<(), Error> {
        let from_name = self.agent_name();
        let own_agent = self.agent_id();
        let sender_position = self.im_sender_position(ImDialog::Message);
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_instant_message_raw(
            to_agent_id,
            ImDialog::Message,
            message,
            &from_name,
            sender_position,
            now,
        )?;
        // Sending a 1:1 IM opens/tracks the direct session keyed by the peer and
        // logs our own message (timestamp `None` — the sans-IO layer has no clock).
        if let Some(sender) = own_agent {
            self.log_outbound_message(
                ChatSessionKind::Direct { peer: to_agent_id },
                SessionMessage {
                    sender,
                    dialog: ImDialog::Message,
                    text: message.to_owned(),
                    timestamp: None,
                },
                now,
            );
        }
        Ok(())
    }

    /// Sends an **automatic reply** to `to_agent_id` — the Do Not Disturb /
    /// autorespond / away canned answer — as an `ImprovedInstantMessage` with the
    /// [`ImDialog::DoNotDisturbAutoResponse`] dialog. It is deliberately *not*
    /// recorded in the chat log as an outbound message: the reference viewer keeps
    /// the canned reply out of the transcript proper and shows a separate
    /// "autoresponse sent" notice instead, and a recipient's client must never
    /// answer an auto-reply with an auto-reply.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the message fails to encode.
    pub fn send_auto_response(
        &mut self,
        to_agent_id: AgentKey,
        message: &str,
        now: Instant,
    ) -> Result<(), Error> {
        let from_name = self.agent_name();
        let sender_position = self.im_sender_position(ImDialog::DoNotDisturbAutoResponse);
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_instant_message_raw(
            to_agent_id,
            ImDialog::DoNotDisturbAutoResponse,
            message,
            &from_name,
            sender_position,
            now,
        )?;
        Ok(())
    }

    /// Sends an instant-message typing indicator to `to_agent_id`: an
    /// `IM_TYPING_START` message when `typing`, otherwise `IM_TYPING_STOP`. The
    /// counterpart is surfaced to other clients as [`Event::ImTyping`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the message fails to encode.
    pub fn send_im_typing(
        &mut self,
        to_agent_id: AgentKey,
        typing: bool,
        now: Instant,
    ) -> Result<(), Error> {
        let dialog = if typing {
            ImDialog::TypingStart
        } else {
            ImDialog::TypingStop
        };
        let from_name = self.agent_name();
        let sender_position = self.im_sender_position(dialog);
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        // The viewer sends the literal text "typing" with a typing IM.
        circuit.send_instant_message_raw(
            to_agent_id,
            dialog,
            "typing",
            &from_name,
            sender_position,
            now,
        )?;
        Ok(())
    }

    /// Offers friendship to `to_agent_id` via an `ImprovedInstantMessage` with
    /// the `IM_FRIENDSHIP_OFFERED` dialog. The recipient sees it as an
    /// [`Event::InstantMessageReceived`] with [`ImDialog::FriendshipOffered`] and
    /// replies with [`Session::accept_friendship`] or
    /// [`Session::decline_friendship`], echoing the offer's
    /// [`InstantMessage::id`](crate::InstantMessage::id) as the transaction id.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the message fails to encode.
    pub fn send_friendship_offer(
        &mut self,
        to_agent_id: AgentKey,
        message: &str,
        now: Instant,
    ) -> Result<(), Error> {
        let from_name = self.agent_name();
        let sender_position = self.im_sender_position(ImDialog::FriendshipOffered);
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_instant_message_raw(
            to_agent_id,
            ImDialog::FriendshipOffered,
            message,
            &from_name,
            sender_position,
            now,
        )?;
        Ok(())
    }

    /// Sends an `AgentUpdate` immediately with the current control state, plus the
    /// transient `extra` control bits (e.g. a one-shot `STAND_UP`). The extra bits
    /// are not persisted, so the next keep-alive clears them.
    fn send_agent_update_now(&mut self, extra: ControlFlags, now: Instant) -> Result<(), Error> {
        let controls = self.controls.union(extra).bits();
        let agent_flags = self.agent_update_flags();
        let body = self.body_rotation.clone();
        let head = self.head_rotation.clone();
        let camera = self.camera.clone();
        if let Some(circuit) = self.circuit.as_mut() {
            circuit.send_agent_update(controls, agent_flags, body, head, &camera, now)?;
        } else {
            return Err(Error::NoCircuit);
        }
        Ok(())
    }

    /// Sets the agent control flags advertised in `AgentUpdate`s and sends one
    /// immediately. The simulator moves the agent accordingly (e.g.
    /// [`ControlFlags::AT_POS`] walks forward in the body-rotation direction,
    /// `| `[`ControlFlags::FLY`] flies); pass [`ControlFlags::empty`] to stop.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the message fails to encode.
    pub fn set_controls(&mut self, controls: ControlFlags, now: Instant) -> Result<(), Error> {
        self.controls = controls;
        self.send_agent_update_now(ControlFlags::empty(), now)
    }

    /// Sets the bandwidth throttle (`AgentThrottle`) advertised to the simulator
    /// and sends it immediately on the root circuit. The [`Throttle`] is
    /// remembered and re-sent automatically on every region change (each new
    /// root region starts with the simulator's conservative defaults, which
    /// starve the bulk object / terrain / texture streams). Use a
    /// [`Throttle::preset_1000`]-style preset or a custom split as a starting
    /// point.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the message fails to encode.
    pub fn set_throttle(&mut self, throttle: Throttle, now: Instant) -> Result<(), Error> {
        self.throttle = Some(throttle);
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_agent_throttle(&throttle, now)?;
        // Also advertise it on the child circuits so neighbour regions open up
        // their object streams. Best-effort per child.
        for child in self.children.values_mut() {
            let _ignored = child.send_agent_throttle(&throttle, now);
        }
        Ok(())
    }

    /// Sets the agent's body and head rotation (facing) advertised in
    /// `AgentUpdate`s and sends one immediately. This steers the direction the
    /// agent walks/flies under [`ControlFlags::AT_POS`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the message fails to encode.
    pub fn set_rotation(
        &mut self,
        body_rotation: Rotation,
        head_rotation: Rotation,
        now: Instant,
    ) -> Result<(), Error> {
        self.body_rotation = body_rotation;
        self.head_rotation = head_rotation;
        self.send_agent_update_now(ControlFlags::empty(), now)
    }

    /// Sets the agent's camera viewpoint (position and look axes) advertised in
    /// `AgentUpdate`s and sends one immediately on the root circuit and every
    /// child circuit. The simulator uses it to build the agent's *interest list*
    /// — which objects, avatars and regions it streams — so this steers what the
    /// agent receives toward where it looks rather than the region origin. The
    /// viewpoint is remembered and re-sent on every keep-alive (root and
    /// children) and survives region changes, like the movement controls. Use
    /// [`Camera::looking_at`] to aim at a target, or build a [`Camera`]
    /// directly. The draw distance is set separately with
    /// [`Session::set_draw_distance`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the message fails to encode.
    pub fn set_camera(&mut self, camera: Camera, now: Instant) -> Result<(), Error> {
        self.camera = camera;
        let controls = self.controls.bits();
        let agent_flags = self.agent_update_flags();
        let body = self.body_rotation.clone();
        let head = self.head_rotation.clone();
        let camera = self.camera.clone();
        // Advertise on the child circuits too, so neighbour regions update the
        // interest list for this agent. Best-effort per child — a wire-encode
        // failure must not abort the root send.
        for child in self.children.values_mut() {
            let _ignored = child.send_agent_update(
                controls,
                agent_flags,
                body.clone(),
                head.clone(),
                &camera,
                now,
            );
        }
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_agent_update(controls, agent_flags, body, head, &camera, now)?;
        Ok(())
    }

    /// The agent's current camera viewpoint advertised in `AgentUpdate`s
    /// (defaults to [`Camera::region_center`] until [`Session::set_camera`] is
    /// called).
    #[must_use]
    pub const fn camera(&self) -> &Camera {
        &self.camera
    }

    /// Stands the agent up (from sitting), sending one `AgentUpdate` with the
    /// transient `STAND_UP` control bit. Does not change the persistent controls.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the message fails to encode.
    pub fn stand(&mut self, now: Instant) -> Result<(), Error> {
        self.sit = SitState::NotSitting;
        self.send_agent_update_now(ControlFlags::STAND_UP, now)
    }

    /// Tells the simulator the agent's own landing or pre-jump animation has run
    /// out, sending one `AgentUpdate` with the transient `FINISH_ANIM` control
    /// bit. Does not change the persistent controls.
    ///
    /// A Second Life simulator waits, after a hard landing (`standup`) and
    /// around a jump (`pre_jump`, `land`, `medium_land`), for the viewer to
    /// report that the animation finished playing — which only the viewer can
    /// know, because only it plays the motion. The reference viewer's
    /// `LLAgent::onAnimStop` raises the same bit. OpenSim ignores it.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the message fails to encode.
    pub fn finish_animation(&mut self, now: Instant) -> Result<(), Error> {
        self.send_agent_update_now(ControlFlags::FINISH_ANIM, now)
    }

    /// The object the agent is currently seated on, or [`None`] if it is not
    /// seated on an object (standing, ground-sitting, or a sit request still
    /// awaiting its `AvatarSitResponse`). Set once a [`sit_on`](Self::sit_on)
    /// completes and cleared by [`stand`](Self::stand).
    #[must_use]
    pub const fn seat(&self) -> Option<ObjectKey> {
        match self.sit {
            SitState::Seated { on } => Some(on),
            SitState::NotSitting | SitState::AwaitingResponse { .. } => None,
        }
    }

    /// Sits the agent on the ground where it stands, sending one `AgentUpdate`
    /// with the transient `SIT_ON_GROUND` control bit.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the message fails to encode.
    pub fn sit_on_ground(&mut self, now: Instant) -> Result<(), Error> {
        self.send_agent_update_now(ControlFlags::SIT_ON_GROUND, now)
    }

    /// Requests to sit on the object `target` at the given region-local `offset`
    /// via `AgentRequestSit`. The simulator replies with an `AvatarSitResponse`,
    /// which the session completes with an `AgentSit` and surfaces as
    /// [`Event::SitResult`].
    ///
    /// The request goes to the region the object is streamed from, as the
    /// reference's `object->getRegion()->sendReliableMessage()` does. For an
    /// object in a neighbour region that simulator refuses (a child agent
    /// cannot sit) with an alert — Second Life's `SitFailNotSameRegion`, "Try
    /// moving closer" — surfaced as [`Event::AlertMessage`]. A refusal ends the
    /// pending sit rather than leaving it to time out.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn sit_on(&mut self, target: ObjectKey, offset: Vector, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit_for_object(target)?;
        circuit.send_agent_request_sit(target.uuid(), offset, now)?;
        let circuit = circuit.id;
        // The wait is the agent's, not the region's: its deadline lives on the
        // root circuit whichever region was asked.
        let root = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        root.timers.sit = Some(deadline(now, SIT_TIMEOUT));
        self.sit = SitState::AwaitingResponse { circuit };
        Ok(())
    }

    /// Ends a pending sit that `alert`, arriving on `circuit`, refuses.
    ///
    /// Three alerts are refusals: one of the named sit refusals
    /// ([`SIT_REFUSAL_ALERTS`]) from any region — Second Life names them —,
    /// one worded as OpenSim words its own ([`SIT_REFUSAL_TEXTS`]), and any
    /// alert from the neighbour region the request went to, since a child
    /// agent's sit can only be refused (OpenSim sends that refusal as bare
    /// text, with no name). Without this the alert shows and the sit then also
    /// times out as a request that was never answered.
    fn end_sit_refused_by(&mut self, circuit: CircuitId, alert: &sl_wire::messages::AlertMessage) {
        let SitState::AwaitingResponse { circuit: asked } = self.sit else {
            return;
        };
        let asked_a_neighbour = self.circuit.as_ref().is_some_and(|root| root.id != asked);
        let named_refusal = alert
            .alert_info
            .iter()
            .any(|info| SIT_REFUSAL_ALERTS.contains(&trimmed_string(&info.message).as_str()));
        let worded_refusal =
            SIT_REFUSAL_TEXTS.contains(&trimmed_string(&alert.alert_data.message).trim());
        if !(named_refusal || worded_refusal || (asked_a_neighbour && circuit == asked)) {
            return;
        }
        self.sit = SitState::NotSitting;
        if let Some(root) = self.circuit.as_mut() {
            root.timers.sit = None;
        }
    }

    /// Surfaces an `AlertMessage` from the simulator at `from` — the root or a
    /// neighbour region, as the reference's `process_alert_message` takes
    /// either — and ends a pending sit it refuses.
    fn handle_alert_message(&mut self, from: SocketAddr, alert: &sl_wire::messages::AlertMessage) {
        if let Some(circuit) = self.circuit_id_for(from) {
            self.end_sit_refused_by(circuit, alert);
        }
        self.events.push_back(Event::AlertMessage {
            message: trimmed_string(&alert.alert_data.message),
            alert_info: alert
                .alert_info
                .iter()
                .map(|block| AlertInfo {
                    message: trimmed_string(&block.message),
                    extra_params: trimmed_string(&block.extra_params),
                })
                .collect(),
            agents: alert
                .agent_info
                .iter()
                .map(|block| block.agent_id)
                .collect(),
        });
        let alert_info: Vec<AlertInfo> = alert
            .alert_info
            .iter()
            .map(|block| AlertInfo {
                message: trimmed_string(&block.message),
                extra_params: trimmed_string(&block.extra_params),
            })
            .collect();
        if let Some(notice) = crate::RegionRestartNotice::from_alert(
            &trimmed_string(&alert.alert_data.message),
            &alert_info,
        ) {
            self.events.push_back(Event::RegionRestart(notice));
        }
    }

    /// Walks the agent to the global coordinates `(global_x, global_y, z)` using
    /// the simulator's server-side autopilot (a `GenericMessage` with method
    /// `autopilot`). The X/Y are global metres (region south-west corner plus the
    /// region-local offset — see [`handle_to_global`](crate::handle_to_global));
    /// Z is the region-local height. Movement happens without the client needing
    /// any scene knowledge.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the message fails to encode.
    pub fn autopilot_to(
        &mut self,
        global_x: f64,
        global_y: f64,
        z: f64,
        now: Instant,
    ) -> Result<(), Error> {
        let params = [global_x.to_string(), global_y.to_string(), z.to_string()];
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_generic_message("autopilot", &params, now)?;
        Ok(())
    }

    /// Requests the profile of the avatar `target` via `AvatarPropertiesRequest`.
    /// The simulator replies with [`Event::AvatarProperties`], and usually also
    /// [`Event::AvatarInterests`] and [`Event::AvatarGroups`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_avatar_properties(
        &mut self,
        target: AgentKey,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_avatar_properties_request(target.uuid(), now)?;
        Ok(())
    }

    /// Whether a read of `avatar`'s profile over `AgentProfile` should go
    /// out now: `false` while one is already out, as the reference suppresses
    /// a duplicate request (`isPendingRequest`). A runtime calls this before
    /// each GET; the answer ends the read.
    pub fn begin_profile_read(&mut self, avatar: AgentKey) -> bool {
        self.profile_reads.insert(avatar)
    }

    /// Ends every profile read that is out: a runtime calls this when an
    /// `AgentProfile` GET failed, which does not say whose it was, so that the
    /// next read of any profile goes out again.
    pub fn profile_reads_failed(&mut self) {
        self.profile_reads.clear();
    }

    /// Requests the picks of the avatar `target` (a `GenericMessage`
    /// `avatarpicksrequest`). The reply arrives as [`Event::AvatarPicks`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_avatar_picks(&mut self, target: AgentKey, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_generic_message("avatarpicksrequest", &[target.uuid().to_string()], now)?;
        Ok(())
    }

    /// Requests the agent's private notes about the avatar `target` (a
    /// `GenericMessage` `avatarnotesrequest`). The reply arrives as
    /// [`Event::AvatarNotes`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_avatar_notes(&mut self, target: AgentKey, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_generic_message("avatarnotesrequest", &[target.uuid().to_string()], now)?;
        Ok(())
    }

    /// Requests the classified ads of the avatar `target` (a `GenericMessage`
    /// `avatarclassifiedsrequest`). The reply arrives as
    /// [`Event::AvatarClassifieds`]; fetch a classified's full details with
    /// [`Session::request_classified_info`]. (#29)
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_avatar_classifieds(
        &mut self,
        target: AgentKey,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_generic_message(
            "avatarclassifiedsrequest",
            &[target.uuid().to_string()],
            now,
        )?;
        Ok(())
    }

    /// Requests the full details of one pick (a `GenericMessage`
    /// `pickinforequest`). `creator_id` is the avatar that owns the pick (the
    /// `target_id` from [`Event::AvatarPicks`]) and `pick_id` the pick's id. The
    /// reply arrives as [`Event::PickInfo`]. (#29)
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_pick_info(
        &mut self,
        creator_id: AgentKey,
        pick_id: PickKey,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_generic_message(
            "pickinforequest",
            &[creator_id.to_string(), pick_id.to_string()],
            now,
        )?;
        Ok(())
    }

    /// Requests the full details of one classified ad (`ClassifiedInfoRequest`).
    /// The reply arrives as [`Event::ClassifiedInfo`]. (#29)
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_classified_info(
        &mut self,
        classified_id: ClassifiedKey,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_classified_info_request(classified_id, now)?;
        Ok(())
    }

    /// Replaces the agent's own profile via `AvatarPropertiesUpdate` (#29). This
    /// overwrites every field, so read the current values with
    /// [`Session::request_avatar_properties`] first and build the
    /// [`ProfileUpdate`] from there.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn update_profile(&mut self, update: &ProfileUpdate, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_avatar_properties_update(update, now)?;
        Ok(())
    }

    /// Replaces the agent's own interests via `AvatarInterestsUpdate` (#29).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn update_interests(
        &mut self,
        update: &InterestsUpdate,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_avatar_interests_update(update, now)?;
        Ok(())
    }

    /// Sets the agent's private notes about the avatar `target` via
    /// `AvatarNotesUpdate` (#29). Read the current notes with
    /// [`Session::request_avatar_notes`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn update_avatar_notes(
        &mut self,
        target: AgentKey,
        notes: &str,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_avatar_notes_update(target.uuid(), notes, now)?;
        Ok(())
    }

    /// Creates or edits one of the agent's picks via `PickInfoUpdate` (#29).
    /// Supply a fresh [`PickUpdate::pick_id`] to create a pick, or an existing
    /// one to edit it.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn update_pick(&mut self, update: &PickUpdate, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_pick_info_update(update, now)?;
        Ok(())
    }

    /// Deletes one of the agent's picks via `PickDelete` (#29).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn delete_pick(&mut self, pick_id: PickKey, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_pick_delete(pick_id, now)?;
        Ok(())
    }

    /// Deletes any agent's pick via `PickGodDelete` (god-only). `query_id` lets
    /// the dataserver resend the affected agent's pick list. (#29)
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn god_delete_pick(
        &mut self,
        pick_id: PickKey,
        query_id: QueryId,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_pick_god_delete(pick_id, query_id.get(), now)?;
        Ok(())
    }

    /// Creates or edits one of the agent's classifieds via
    /// `ClassifiedInfoUpdate` (#29). Supply a fresh
    /// [`ClassifiedUpdate::classified_id`] to create a classified, or an
    /// existing one to edit it.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn update_classified(
        &mut self,
        update: &ClassifiedUpdate,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_classified_info_update(update, now)?;
        Ok(())
    }

    /// Deletes one of the agent's classifieds via `ClassifiedDelete` (#29).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn delete_classified(
        &mut self,
        classified_id: ClassifiedKey,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_classified_delete(classified_id, now)?;
        Ok(())
    }

    /// Deletes any agent's classified via `ClassifiedGodDelete` (god-only).
    /// `query_id` lets the dataserver resend the affected agent's classified
    /// list. (#29)
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn god_delete_classified(
        &mut self,
        classified_id: ClassifiedKey,
        query_id: QueryId,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_classified_god_delete(classified_id, query_id.get(), now)?;
        Ok(())
    }

    /// Sets the friendship rights this agent grants the friend `target` via
    /// `GrantUserRights`. `rights` is a [`FriendRights`] bitfield (combine the
    /// `FriendRights::CAN_*` flags). The simulator echoes the change back as an
    /// [`Event::FriendRightsChanged`] with `granted_to_us = false`.
    ///
    /// The agent's friend list (with the current rights) arrives at login as
    /// [`Event::FriendList`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn grant_user_rights(
        &mut self,
        target: FriendKey,
        rights: FriendRights,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_grant_user_rights(target, rights.0, now)?;
        Ok(())
    }

    /// Ends the friendship with `other` via `TerminateFriendship`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn terminate_friendship(&mut self, other: FriendKey, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_terminate_friendship(other, now)?;
        Ok(())
    }

    /// Accepts a friendship offer via `AcceptFriendship`. The `transaction_id`
    /// is the [`InstantMessage::id`](crate::InstantMessage::id) of the incoming
    /// [`ImDialog::FriendshipOffered`] IM; `friend_id` is the offering agent (the
    /// `from_agent_id` of that same offer IM the driver is answering);
    /// `calling_card_folder` is the inventory folder to place the new friend's
    /// calling card in (use the Calling Cards system folder, or the inventory
    /// root).
    ///
    /// The accepter receives no `FriendshipAccepted` IM (the simulator sends it
    /// only to the original offerer), so the new friend is added to the buddy
    /// cache here, with the default `CAN_SEE_ONLINE` both ways, from the
    /// caller-supplied `friend_id` rather than a presence signal.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn accept_friendship(
        &mut self,
        transaction_id: TransactionId,
        friend_id: FriendKey,
        calling_card_folder: InventoryFolderKey,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_accept_friendship(transaction_id.get(), calling_card_folder.uuid(), now)?;
        self.add_friend(friend_id);
        Ok(())
    }

    /// Notes a friendship this agent accepted over the
    /// [`AcceptFriendship`](crate::CAP_ACCEPT_FRIENDSHIP) capability rather
    /// than [`Session::accept_friendship`]: the runtime sends the request, and
    /// the friend is added to the buddy cache as the UDP accept adds it.
    pub fn note_friendship_accepted(&mut self, friend_id: FriendKey) {
        self.add_friend(friend_id);
    }

    /// Inserts a freshly-formed friendship into the buddy cache with the default
    /// `CAN_SEE_ONLINE` grant in both directions (the rights a new friendship is
    /// born with on OpenSim and SL; any later `ChangeUserRights` corrects a
    /// divergence). Used by both live-add paths — we accepting their offer
    /// ([`Session::accept_friendship`]) and them accepting ours (the inbound
    /// `FriendshipAccepted` IM). Does not touch `online`: a new friendship is
    /// not a presence signal.
    fn add_friend(&mut self, friend_id: FriendKey) {
        let default_rights = FriendRights(FriendRights::CAN_SEE_ONLINE);
        self.friends.insert(
            friend_id,
            Friend {
                id: friend_id,
                rights_granted: default_rights,
                rights_received: default_rights,
            },
        );
    }

    /// The buddy-list cache: every current friend, with the friendship rights in
    /// both directions. Live for the whole session (seeded from login, kept up
    /// to date by the friendship add/remove/rights signals). Iteration is
    /// deterministic (ordered by friend id).
    pub fn friends(&self) -> impl Iterator<Item = Friend> + '_ {
        self.friends.values().copied()
    }

    /// Looks up a single friend in the buddy cache, or `None` if `id` is not a
    /// current friend.
    #[must_use]
    pub fn friend(&self, id: FriendKey) -> Option<Friend> {
        self.friends.get(&id).copied()
    }

    /// Whether `friend` is currently **known-online** via an authoritative
    /// presence notification. Absence is *not* provable offline — a friend who
    /// does not grant us `CAN_SEE_ONLINE` never generates a notification, so
    /// read `false` as "offline or not visible to us", never "definitely
    /// offline".
    #[must_use]
    pub fn is_online(&self, friend: FriendKey) -> bool {
        self.online.contains(&friend)
    }

    /// The friends currently known to be online (see [`Session::is_online`] for
    /// the visibility caveat). Iteration is deterministic (ordered by id).
    pub fn online_friends(&self) -> impl Iterator<Item = FriendKey> + '_ {
        self.online.iter().copied()
    }

    /// Get-or-create the chat session for `kind`, stamping its `last_activity` to
    /// `now`, and return it for the caller to mutate. The single lazy-open
    /// primitive: every site that observes traffic for a session (an outbound
    /// send, an inbound session message / participant change, a 1:1 IM) routes
    /// through here, so the open semantics live in one place. A freshly-created
    /// session starts empty (`ChatSession::new`).
    fn chat_session_mut(&mut self, kind: ChatSessionKind, now: Instant) -> &mut ChatSession {
        let session = self
            .chat_sessions
            .entry(kind)
            .or_insert_with(|| ChatSession::new(now));
        // Every site routing through here observes real session traffic (an
        // outbound send, an inbound message / participant change, an accept's
        // roster), which is the "joined" signal: promote a pending `Invited`
        // entry to `Joined` (a no-op for an already-joined session). Typing,
        // which must not open or join a session, uses the non-creating
        // `chat_session_get_mut` instead and so never reaches this promotion.
        session.note_joined(now);
        session
    }

    /// Get-or-create the chat session for `kind` as a pending **invitation**,
    /// stamping its `last_activity` to `now` and recording `invite`. Unlike
    /// [`Self::chat_session_mut`] this does **not** promote to `Joined`: it is the
    /// sole path that sets [`ChatSessionLifecycle::Invited`]. An entry that is
    /// already `Joined` (we have since seen traffic / accepted) is left joined —
    /// an invitation never demotes a live session; only a fresh or still-invited
    /// entry takes the invite payload.
    fn mark_chat_session_invited(
        &mut self,
        kind: ChatSessionKind,
        invite: PendingInvite,
        now: Instant,
    ) {
        match self.chat_sessions.entry(kind) {
            std::collections::btree_map::Entry::Occupied(mut existing) => {
                existing.get_mut().note_reinvited(invite, now);
            }
            std::collections::btree_map::Entry::Vacant(slot) => {
                slot.insert(ChatSession::invited(invite, now));
            }
        }
    }

    /// Logs an inbound conversation message into `kind`'s history, opening the
    /// session if needed, and bumps its unread count; our own echo is not
    /// logged, its send was. Shared by the 1:1, group, and conference inbound
    /// arms and the offline-IM drain.
    ///
    /// A line from a sender whose text chat [`Session::mutes`] blocks is not
    /// logged and opens no session: neither grid holds such a line back
    /// (`book/src/gridspec/friends.md`, § Mute list), and the reference
    /// neither creates nor feeds a session for it (`LLIMMgr::addMessage`). The
    /// event still goes out, for a consumer to judge by its own list.
    fn log_inbound_message(
        &mut self,
        kind: ChatSessionKind,
        message: SessionMessage,
        sender_name: &str,
        now: Instant,
    ) {
        if self.mutes.text_muted(message.sender.uuid(), sender_name) {
            return;
        }
        let own_agent = self.agent_id();
        self.chat_session_mut(kind, now)
            .log_inbound(message, own_agent);
    }

    /// Logs one of our own outbound messages into `kind`'s history, opening the
    /// session if needed, and clears its unread count. Shared by the 1:1, group,
    /// and conference send paths.
    fn log_outbound_message(
        &mut self,
        kind: ChatSessionKind,
        message: SessionMessage,
        now: Instant,
    ) {
        // A session our own message opens is one the grid has not yet said we
        // are in: its backlog waits for a start reply (see
        // [`ServerHistoryState::AwaitingStart`]).
        let fresh = !self.chat_sessions.contains_key(&kind);
        let session = self.chat_session_mut(kind, now);
        if fresh {
            session.note_server_history(ServerHistoryState::AwaitingStart);
        }
        session.log_outbound(message);
    }

    /// Mutable access to an *already-open* chat session, **without** creating one
    /// — the non-opening counterpart to [`Self::chat_session_mut`]. Used by the
    /// typing fold, which must never conjure a session: a stray "typing…" then
    /// cancelled would otherwise pollute the registry with an empty session.
    /// Returns `None` if no session is open for `kind`.
    fn chat_session_get_mut(&mut self, kind: ChatSessionKind) -> Option<&mut ChatSession> {
        self.chat_sessions.get_mut(&kind)
    }

    /// Read-only access to an already-open chat session, or `None` if none is
    /// open for `kind`. Backs the roster / typing accessors and the typing fold's
    /// session resolution.
    fn chat_session(&self, kind: ChatSessionKind) -> Option<&ChatSession> {
        self.chat_sessions.get(&kind)
    }

    /// Folds a membership answer into [`Session::member_groups`]: a list
    /// replaces it, a join adds the group, a leave or a drop takes it away.
    fn note_memberships(&mut self, event: &Event) {
        match event {
            Event::GroupMemberships(groups) => {
                self.member_groups = groups.iter().map(|group| group.group_id).collect();
                let joined: Vec<GroupKey> = self.member_groups.iter().copied().collect();
                for group_id in joined {
                    self.move_conference_to_group(group_id);
                }
            }
            Event::JoinGroupResult {
                group_id,
                success: true,
            } => {
                self.member_groups.insert(*group_id);
                self.move_conference_to_group(*group_id);
            }
            Event::LeaveGroupResult {
                group_id,
                success: true,
            }
            | Event::DroppedFromGroup { group_id }
            | Event::AgentDroppedFromGroup { group: group_id } => {
                self.member_groups.remove(group_id);
            }
            _ => {}
        }
    }

    /// Moves a conference session opened under `group_id` onto that group's
    /// session, now that the agent is known to be in the group. Second Life
    /// sends group chat with `from_group` clear, so a line or invitation that
    /// arrived before the membership list was filed as a conference; left
    /// there, one conversation would run on in two sessions for the rest of
    /// the login. A group session already open absorbs it. Queues
    /// [`Event::ChatSessionMovedToGroup`] when anything moved.
    fn move_conference_to_group(&mut self, group_id: GroupKey) {
        let conference = ChatSessionKind::Conference {
            id: ImSessionId::from(group_id.uuid()),
        };
        let Some(earlier) = self.chat_sessions.remove(&conference) else {
            return;
        };
        match self
            .chat_sessions
            .entry(ChatSessionKind::Group { group_id })
        {
            std::collections::btree_map::Entry::Occupied(mut existing) => {
                existing.get_mut().absorb_earlier(earlier);
            }
            std::collections::btree_map::Entry::Vacant(slot) => {
                let _session = slot.insert(earlier);
            }
        }
        self.events
            .push_back(Event::ChatSessionMovedToGroup { group_id });
    }

    /// Whether session traffic under `session` is a group session's: it says
    /// so (`from_group`, as OpenSim sends it), or the id is a group the agent
    /// is in or has a group session open with (Second Life sends group chat
    /// with `from_group` clear; the reference asks `gAgent.isInGroup`).
    fn reads_as_group(&self, session: Uuid, from_group: bool) -> bool {
        let group_id = GroupKey::from(session);
        from_group
            || self.member_groups.contains(&group_id)
            || self
                .chat_sessions
                .contains_key(&ChatSessionKind::Group { group_id })
    }

    /// Moves the optimistic conference entry we opened under the id we minted
    /// onto the id the grid answered with (`ChatterBoxSessionStartReply`),
    /// merging into an entry that already exists under the real id — the grid
    /// can invite us into our own conference before the reply lands. A reply
    /// whose two ids match (a group session, or a grid that keeps ours) only
    /// stamps activity; a **failed** start drops the optimistic entry, since no
    /// such session exists to talk into.
    fn rekey_started_session(
        &mut self,
        temp_session_id: ImSessionId,
        session_id: ImSessionId,
        success: bool,
        error: String,
        now: Instant,
    ) {
        // A 1:1 call's start (`start p2p voice`) is answered under the 1:1
        // session's id: that reply is the conversation's, and must not open a
        // conference of the same id beside it. A call waiting on it now asks
        // for its channel, as the reference starts the call once the session
        // is initialised; a refused start ends the join.
        if let Some(own) = self.agent_id()
            && let Some((&kind, direct)) = self.chat_sessions.iter_mut().find(|(kind, _)| {
                matches!(kind, ChatSessionKind::Direct { .. })
                    && kind.canonical_session_id(own) == temp_session_id.get()
            })
        {
            if direct.voice_request == VoiceRequestState::AwaitingStart {
                if success {
                    direct.voice_request = VoiceRequestState::Due(SessionVoiceRequest::Call);
                } else {
                    direct.note_voice_left();
                    self.events.push_back(Event::SessionVoiceFailed {
                        session: kind,
                        reason: SessionVoiceFailure::StartFailed { error },
                    });
                }
            }
            return;
        }
        // A group session's start is answered too, under the group's id: that
        // reply is the group session's, and must not open a conference of the
        // same id beside it. A successful one puts the agent in the session,
        // so a backlog waiting on it is now due; a failed one (Second Life's
        // `unverified`, its refusal of an agent it does not count a member)
        // drops it.
        let group = ChatSessionKind::Group {
            group_id: GroupKey::from(temp_session_id.get()),
        };
        if let Some(started) = self.chat_sessions.get_mut(&group) {
            if !success {
                let _dropped = self.chat_sessions.remove(&group);
            } else if started.server_history_state == ServerHistoryState::AwaitingStart {
                started.note_server_history(ServerHistoryState::Unfetched);
            }
            return;
        }
        let from = ChatSessionKind::Conference {
            id: temp_session_id,
        };
        if !success {
            let _dropped = self.chat_sessions.remove(&from);
            return;
        }
        let to = ChatSessionKind::Conference { id: session_id };
        if from == to {
            let _session = self.chat_session_mut(to, now);
            return;
        }
        let Some(started) = self.chat_sessions.remove(&from) else {
            return;
        };
        match self.chat_sessions.entry(to) {
            std::collections::btree_map::Entry::Occupied(mut existing) => {
                // The invitation beat the reply: keep the entry the inbound
                // traffic built and fold our optimistic side into it.
                let session = existing.get_mut();
                session.extend_participants(started.participants);
                session.note_joined(now);
            }
            std::collections::btree_map::Entry::Vacant(slot) => {
                slot.insert(started).note_joined(now);
            }
        }
    }

    /// Resolves a wire IM-session uuid to the [`ChatSessionKind`] of an *already-
    /// open* session, by matching each registered session's canonical wire id
    /// against `session_id`. Used by CAPS pushes (the voice agent-list updates)
    /// that carry only the bare session uuid with no group/conference
    /// discriminator. Returns `None` when no open session matches (the update is
    /// for a session we are not tracking).
    fn chat_session_kind_for_session_id(&self, session_id: Uuid) -> Option<ChatSessionKind> {
        let own_agent = self.agent_id()?;
        self.chat_sessions
            .keys()
            .copied()
            .find(|kind| kind.canonical_session_id(own_agent) == session_id)
    }

    /// The currently-open chat sessions (1:1 direct, group, ad-hoc conference),
    /// ordered **newest-first** by last activity (the most recently active
    /// session leads), with the typed [`ChatSessionKind`] breaking ties for a
    /// deterministic order. A session opens lazily on the first inbound *or*
    /// outbound traffic and is removed on an explicit `SessionLeave` (1:1 has no
    /// leave, so it persists to logout); the store is grid-level and survives
    /// teleport.
    pub fn chat_sessions(&self) -> impl Iterator<Item = ChatSessionKind> {
        let mut entries: Vec<(ChatSessionKind, Instant)> = self
            .chat_sessions
            .iter()
            .map(|(&kind, session)| (kind, session.last_activity))
            .collect();
        entries.sort_by(|(left_kind, left_at), (right_kind, right_at)| {
            right_at
                .cmp(left_at)
                .then_with(|| left_kind.cmp(right_kind))
        });
        entries.into_iter().map(|(kind, _)| kind)
    }

    /// The participants of `session`: the simulator-reported roster for a group
    /// or conference (which includes self once we have joined), or the implicit
    /// `{ peer }` synthesised from a `Direct` key (a 1:1's roster is never
    /// materialised — its members are `{ self, peer }`). Returns an empty
    /// iterator for a group / conference that is not open.
    pub fn participants(&self, session: ChatSessionKind) -> impl Iterator<Item = AgentKey> {
        let participants: Vec<AgentKey> = match session {
            ChatSessionKind::Direct { peer } => vec![peer],
            group_or_conference => self
                .chat_session(group_or_conference)
                .map(|chat_session| chat_session.participants.iter().copied().collect())
                .unwrap_or_default(),
        };
        participants.into_iter()
    }

    /// The avatars currently typing in `session` (remote typers only — our own
    /// outbound typing is never mirrored). Stale entries are pruned on the timed
    /// loop, so this read is `now`-free; an unopened session yields nothing.
    pub fn typing(&self, session: ChatSessionKind) -> impl Iterator<Item = AgentKey> {
        let typing: Vec<AgentKey> = self
            .chat_session(session)
            .map(|chat_session| chat_session.typing.keys().copied().collect())
            .unwrap_or_default();
        typing.into_iter()
    }

    /// The logged conversation history of `session`, oldest-first (insertion
    /// order is the sequence), bounded to the most recent `HISTORY_CAP` messages.
    /// Yields nothing for a session that is not open.
    pub fn history(&self, session: ChatSessionKind) -> impl Iterator<Item = &SessionMessage> {
        self.chat_session(session)
            .into_iter()
            .flat_map(|chat_session| chat_session.history.iter())
    }

    /// The server-side chat backlog of `session`, oldest-first, as stored by the
    /// last `fetch history` reply — already de-duplicated against the live ring
    /// and separate from [`Self::history`]. Yields nothing for a session that is
    /// not open, was never fetched, or on a grid without the capability.
    pub fn server_history(
        &self,
        session: ChatSessionKind,
    ) -> impl Iterator<Item = &ServerHistoryMessage> {
        self.chat_session(session)
            .into_iter()
            .flat_map(|chat_session| chat_session.server_history.iter())
    }

    /// The number of unread inbound messages in `session` (zero if the session is
    /// not open). Reset by our own outbound send and by [`Self::mark_session_read`].
    #[must_use]
    pub fn unread(&self, session: ChatSessionKind) -> u32 {
        self.chat_session(session)
            .map_or(0, |chat_session| chat_session.unread)
    }

    /// The total unread message count across every open chat session — the badge
    /// number a viewer shows on its conversations button. Saturates rather than
    /// overflowing.
    #[must_use]
    pub fn total_unread(&self) -> u32 {
        self.chat_sessions
            .values()
            .map(|chat_session| chat_session.unread)
            .fold(0, u32::saturating_add)
    }

    /// Marks `session` as read, resetting its unread count to zero. A no-op if no
    /// session is open for `session` (nothing has been received to read). Backs
    /// [`Command::MarkSessionRead`](crate::Command::MarkSessionRead).
    pub fn mark_session_read(&mut self, session: ChatSessionKind) {
        if let Some(chat_session) = self.chat_session_get_mut(session) {
            chat_session.mark_read();
        }
    }

    /// The lifecycle of `session` — whether it is a still-pending invitation
    /// ([`ChatSessionLifecycle::Invited`], carrying the
    /// [`PendingInvite`](crate::PendingInvite)) or one we have joined
    /// ([`ChatSessionLifecycle::Joined`]) — or `None` if no session is open for
    /// `session`. The pending invitations are exactly the open sessions whose
    /// lifecycle is `Invited`.
    #[must_use]
    pub fn chat_session_lifecycle(
        &self,
        session: ChatSessionKind,
    ) -> Option<&ChatSessionLifecycle> {
        self.chat_session(session)
            .map(|chat_session| &chat_session.lifecycle)
    }

    /// Builds the light [`ChatSessionInfo`] snapshot of one session, composing the
    /// lower-level lifecycle / participant / typing / unread accessors. History
    /// and the activity stamp are deliberately left out (see [`ChatSessionInfo`]).
    fn chat_session_info(&self, kind: ChatSessionKind) -> ChatSessionInfo {
        let lifecycle = self
            .chat_session_lifecycle(kind)
            .map_or(ChatLifecycleView::Joined, ChatLifecycleView::from_lifecycle);
        ChatSessionInfo {
            kind,
            lifecycle,
            participants: self.participants(kind).collect(),
            typing: self.typing(kind).collect(),
            unread: self.unread(kind),
            has_voice: self.session_has_voice(kind),
            voice_joined: self.session_voice_joined(kind),
            voice_members: self.session_voice_members(kind).collect(),
        }
    }

    /// A light snapshot of every open chat session, ordered **newest-first** by
    /// last activity (the same order as [`Self::chat_sessions`]) and carrying no
    /// history — the read-out behind
    /// [`Command::QueryChatSessions`](crate::Command::QueryChatSessions) /
    /// [`Event::ChatSessions`](crate::Event::ChatSessions). A bevy system reads
    /// this directly off the borrowed `Session`; the tokio / REPL runtimes pull it
    /// over the query/reply bridge. The per-session history is fetched separately
    /// and one bounded page at a time via [`Self::history_page`].
    pub fn chat_sessions_info(&self) -> impl Iterator<Item = ChatSessionInfo> + '_ {
        self.chat_sessions()
            .map(|kind| self.chat_session_info(kind))
    }

    /// A snapshot of the buddy cache paired with each friend's live online flag —
    /// the read-out behind [`Command::QueryFriends`](crate::Command::QueryFriends)
    /// / [`Event::FriendsSnapshot`](crate::Event::FriendsSnapshot). Iteration is
    /// deterministic (ordered by friend id). `online` carries the
    /// [`Self::is_online`] visibility caveat.
    pub fn friends_presence(&self) -> impl Iterator<Item = FriendPresence> + '_ {
        self.friends().map(|friend| FriendPresence {
            online: self.is_online(friend.id),
            friend,
        })
    }

    /// The number of messages currently retained in `session`'s **in-memory**
    /// history ring (`0` for an unknown session). The runtime's file-backed paging
    /// uses it as the boundary between the in-memory tail and the on-disk archive:
    /// a [`MessageCursor`] whose count reaches this length has exhausted memory and
    /// continues from the transcript.
    #[must_use]
    pub fn history_len(&self, session: ChatSessionKind) -> usize {
        self.chat_session(session)
            .map_or(0, |chat| chat.history.len())
    }

    /// One bounded, **newest-first** page of `session`'s in-memory conversation
    /// history, plus a `prev` cursor for the next (older) page — the read-out
    /// behind [`Command::QueryChatHistoryPage`](crate::Command::QueryChatHistoryPage)
    /// / [`Event::ChatHistoryPage`](crate::Event::ChatHistoryPage).
    ///
    /// `before` is `None` for the newest page, or a `prev` cursor returned by an
    /// earlier call to continue older. At most `limit` messages are yielded,
    /// newest first; the returned cursor is `Some` while older in-memory messages
    /// remain and `None` once the window reaches the oldest retained message (the
    /// runtime's on-disk chat log continues older pages from there). The iterator
    /// borrows the session, so a bevy reader pages with zero copies; the channel
    /// runtimes clone the bounded window into an `Arc<[_]>`.
    pub fn history_page(
        &self,
        session: ChatSessionKind,
        before: Option<MessageCursor>,
        limit: usize,
    ) -> (
        impl Iterator<Item = &SessionMessage> + '_,
        Option<MessageCursor>,
    ) {
        let consumed = before.map_or(0, MessageCursor::consumed);
        let history = self.chat_session(session).map(|chat| &chat.history);
        let len = history.map_or(0, VecDeque::len);
        let take = len.saturating_sub(consumed).min(limit);
        let next = consumed.saturating_add(take);
        let prev = (next < len).then(|| MessageCursor::new(next));
        let page = history
            .into_iter()
            .flat_map(|entries| entries.iter().rev())
            .skip(consumed)
            .take(take);
        (page, prev)
    }

    /// Accepts a pending chat-session invitation, promoting its registry entry to
    /// [`Joined`](ChatSessionLifecycle::Joined) (get-or-creating it as joined if
    /// it is somehow absent). This is the pure-state half of the accept; for a
    /// group or a conference the runtime additionally POSTs `{ "method": "accept
    /// invitation", "session-id" }` to the `ChatSessionRequest` capability when
    /// present (whose reply roster seeds the participants), and on a grid
    /// without the cap relies on the optimistic local join (the simulator added
    /// us when it routed the invite). A 1:1 voice call is accepted with no POST,
    /// as the reference accepts one (`LLIncomingCallDialog::processCallResponse`
    /// opens the P2P session and starts the call). `session` is the
    /// [`Event::ConferenceInvited`](crate::Event::ConferenceInvited)'s.
    pub fn accept_chat_invite(&mut self, session: ChatSessionKind, now: Instant) {
        // `chat_session_mut` stamps activity and promotes `Invited` → `Joined`.
        let _session = self.chat_session_mut(session, now);
    }

    /// Declines a pending chat-session invitation, **removing** its registry
    /// entry (the registry tracks only live sessions). This is the pure-state
    /// half of the decline; the runtime additionally POSTs `decline invitation`
    /// (a group or a conference) or `decline p2p voice` (a 1:1 call) to the
    /// `ChatSessionRequest` capability when present, or sends a UDP
    /// `SessionLeave` for a group or a conference on a grid without the cap.
    /// `session` is the [`Event::ConferenceInvited`](crate::Event::ConferenceInvited)'s.
    ///
    /// A declined 1:1 call leaves a conversation already open with that
    /// avatar in place: only the call was refused, and its offer is cleared.
    pub fn decline_chat_invite(&mut self, session: ChatSessionKind, _now: Instant) {
        if let ChatSessionKind::Direct { .. } = session
            && let Some(chat_session) = self.chat_sessions.get_mut(&session)
            && chat_session.lifecycle == ChatSessionLifecycle::Joined
        {
            chat_session.note_voice_declined();
            return;
        }
        let _removed = self.chat_sessions.remove(&session);
    }

    /// Folds the reply to a `ChatSessionRequest` POST into the session it was
    /// posted for, which the runtime carries in [`ChatSessionReply::session`]
    /// (the reply names no session of its own).
    ///
    /// An [`Answer`](ChatSessionRequestPurpose::Answer)'s reply carries the
    /// session's current roster when it accepted, which is folded into the
    /// participants (the modern equivalent of replaying the `SessionAdd`
    /// stream), and a voice accept's also a `voice_channel_info` block, which
    /// records the channel coordinates and that the session offers voice. A
    /// decline's reply and OpenSim's stubbed `<llsd>true</llsd>` carry neither,
    /// and then nothing changes — nor is a session opened for them.
    ///
    /// A [`FetchHistory`](ChatSessionRequestPurpose::FetchHistory) reply is the
    /// session's server-side backlog, de-duplicated against the live ring on
    /// store (the message that triggered a lazy-open fetch arrives both ways)
    /// and surfaced as [`Event::SessionServerHistory`] when non-empty; it is
    /// never written to the on-disk transcript.
    ///
    /// A refused answer or fetch changes nothing (a refused fetch is not asked
    /// again). A [`VoiceCall`](ChatSessionRequestPurpose::VoiceCall) or
    /// [`StartP2pVoice`](ChatSessionRequestPurpose::StartP2pVoice) reply
    /// advances the voice join that asked for it (see
    /// [`Self::join_session_voice`]).
    pub fn handle_chat_session_reply(&mut self, reply: &ChatSessionReply, now: Instant) {
        let ChatSessionReply {
            session: kind,
            purpose,
            body,
            ..
        } = reply;
        match purpose {
            // An answer's and a backlog's refusal carry no roster and no
            // backlog: the session keeps what it had, and a refused fetch
            // stays `Requested`, so it is not asked again.
            ChatSessionRequestPurpose::Answer | ChatSessionRequestPurpose::FetchHistory
                if !reply.succeeded() => {}
            ChatSessionRequestPurpose::VoiceCall | ChatSessionRequestPurpose::StartP2pVoice => {
                self.handle_session_voice_reply(reply);
            }
            ChatSessionRequestPurpose::Answer => {
                let roster = chat_session_roster_from_llsd(body);
                let voice = body.get("voice_channel_info");
                if !roster.is_empty() || voice.is_some() {
                    let session = self.chat_session_mut(*kind, now);
                    session.extend_participants(roster);
                    if let Some(voice) = voice {
                        session.note_voice_offered(voice_channel_info_from_llsd(voice));
                        self.announce_voice_channel(*kind);
                    }
                }
            }
            ChatSessionRequestPurpose::FetchHistory => {
                let messages = session_history_from_llsd(body);
                let session = self.chat_session_mut(*kind, now);
                session.store_server_history(messages);
                let stored = session.server_history.clone();
                if !stored.is_empty() {
                    self.events.push_back(Event::SessionServerHistory {
                        kind: *kind,
                        messages: stored,
                    });
                }
            }
        }
    }

    /// Records that we have joined `session`'s voice channel — the pure-state half
    /// of [`Command::JoinSessionVoice`](crate::Command::JoinSessionVoice), set
    /// **optimistically** at the signalling level (there is no audio ack, exactly
    /// as the text [`Joined`](ChatSessionLifecycle::Joined) lifecycle is
    /// optimistic). Get-or-creates the session (joining voice implies an active
    /// conversation — a 1:1 P2P call may have no text traffic yet) and sets both
    /// `voice.joined` and `voice.has_voice`. The runtime then asks for the
    /// channel via `ChatSessionRequest` where it is not known; it provisions
    /// no voice account, since under WebRTC the channel is provisioned with
    /// the caller's JSEP offer once it is known, which
    /// [`Event::SessionVoiceChannelReady`] reports — here already, when the
    /// session knows its channel.
    ///
    /// It also records what the grid must be asked for the session's voice
    /// channel, which the runtime takes from
    /// [`Self::next_session_voice_requests`]: nothing when the session already
    /// knows its channel (an invitation carried it), a
    /// [`call`](crate::CHAT_SESSION_CALL) for a group or a conference, and for
    /// a 1:1 call a [`start p2p voice`](crate::CHAT_SESSION_START_P2P_VOICE)
    /// whose `ChatterBoxSessionStartReply` is then followed by the `call` —
    /// the reference's path under WebRTC, which relays no 1:1 call itself
    /// and runs one as a two-person ad-hoc channel.
    pub fn join_session_voice(&mut self, session: ChatSessionKind, now: Instant) {
        let chat_session = self.chat_session_mut(session, now);
        chat_session.note_voice_joined();
        chat_session.request_voice_channel(session);
        self.announce_voice_channel(session);
    }

    /// Surfaces [`Event::SessionVoiceChannelReady`] for `session` when its
    /// voice join has a channel it has not reported yet — the point at which
    /// the caller's WebRTC engine provisions the channel.
    fn announce_voice_channel(&mut self, session: ChatSessionKind) {
        if let Some(channel) = self
            .chat_session_get_mut(session)
            .and_then(ChatSession::take_voice_channel_to_announce)
        {
            self.events
                .push_back(Event::SessionVoiceChannelReady { session, channel });
        }
    }

    /// The `ChatSessionRequest` POSTs the sessions' voice joins are waiting
    /// on, each with the session it is for, marked as posted so each is
    /// returned once. The runtime POSTs each one's
    /// [`body`](SessionVoiceRequest::body) under its
    /// [`purpose`](SessionVoiceRequest::purpose) and hands the reply to
    /// [`Self::handle_chat_session_reply`]. Called only where the region
    /// grants `ChatSessionRequest`: on a grid without it (OpenSim) the
    /// requests stay due and nothing is posted.
    pub fn next_session_voice_requests(&mut self) -> Vec<(ChatSessionKind, SessionVoiceRequest)> {
        self.chat_sessions
            .iter_mut()
            .filter_map(|(kind, chat_session)| {
                let VoiceRequestState::Due(request) = chat_session.voice_request else {
                    return None;
                };
                chat_session.voice_request = match request {
                    SessionVoiceRequest::Call => VoiceRequestState::AwaitingChannel,
                    SessionVoiceRequest::StartP2pVoice { .. } => VoiceRequestState::AwaitingStart,
                };
                Some((*kind, request))
            })
            .collect()
    }

    /// Folds the reply to a voice join's `call` or `start p2p voice`. A
    /// `call`'s `voice_credentials` become the session's channel; a `start
    /// p2p voice` that succeeded waits on for the session's start reply. The
    /// channel a `call` gets is reported as
    /// [`Event::SessionVoiceChannelReady`]. A
    /// refusal, or a `call` with no channel in it, ends the join with
    /// [`Event::SessionVoiceFailed`], as the reference deactivates the
    /// channel. A reply for a join since left is dropped.
    fn handle_session_voice_reply(&mut self, reply: &ChatSessionReply) {
        let ChatSessionReply {
            session: kind,
            purpose,
            status,
            body,
        } = reply;
        let Some(chat_session) = self.chat_session_get_mut(*kind) else {
            return;
        };
        let (awaited, request) = match (purpose, kind) {
            (ChatSessionRequestPurpose::StartP2pVoice, ChatSessionKind::Direct { peer }) => (
                VoiceRequestState::AwaitingStart,
                SessionVoiceRequest::StartP2pVoice { peer: *peer },
            ),
            _ => (
                VoiceRequestState::AwaitingChannel,
                SessionVoiceRequest::Call,
            ),
        };
        if chat_session.voice_request != awaited {
            return;
        }
        let failure = if !reply.succeeded() {
            Some(if *status == 403 && request == SessionVoiceRequest::Call {
                SessionVoiceFailure::NotAllowed
            } else {
                SessionVoiceFailure::Refused {
                    request,
                    status: *status,
                }
            })
        } else if request == SessionVoiceRequest::Call {
            match body.get("voice_credentials") {
                Some(credentials @ Llsd::Map(_)) => {
                    chat_session.note_voice_offered(voice_channel_info_from_llsd(credentials));
                    chat_session.voice_request = VoiceRequestState::Idle;
                    self.announce_voice_channel(*kind);
                    return;
                }
                _ => Some(SessionVoiceFailure::NoChannel),
            }
        } else {
            None
        };
        if let Some(reason) = failure {
            chat_session.note_voice_left();
            self.events.push_back(Event::SessionVoiceFailed {
                session: *kind,
                reason,
            });
        }
    }

    /// Records that we have left `session`'s voice channel — the pure-state half of
    /// [`Command::LeaveSessionVoice`](crate::Command::LeaveSessionVoice). Clears
    /// `voice.joined` (optimistically), leaving the rest of the session — its text
    /// channel, history, and roster — intact: leaving voice is not leaving the
    /// conversation. A no-op if no session is open for `session`. The runtime
    /// additionally signals the voice decline / logout on the wire.
    ///
    /// A 1:1 call's channel is forgotten with it, as the reference voids a
    /// two-person ad-hoc channel when it is left, so that calling again asks
    /// for a new one and rings the other side again; a group's or a
    /// conference's channel is kept.
    pub fn leave_session_voice(&mut self, session: ChatSessionKind) {
        if let Some(chat_session) = self.chat_session_get_mut(session) {
            chat_session.note_voice_left();
            if matches!(session, ChatSessionKind::Direct { .. }) {
                chat_session.voice.channel = None;
            }
        }
    }

    /// Whether `session` offers a voice channel (signalling only) — `false` for a
    /// session that is not open or has seen no voice invite / accept / join.
    #[must_use]
    pub fn session_has_voice(&self, session: ChatSessionKind) -> bool {
        self.chat_session(session)
            .is_some_and(|chat_session| chat_session.voice.has_voice)
    }

    /// The voice-channel coordinates of `session` (the room uri / credentials /
    /// backend / handle), or `None` when the session is not open or carries no
    /// known channel coordinates yet.
    #[must_use]
    pub fn session_voice_channel(&self, session: ChatSessionKind) -> Option<&VoiceChannelInfo> {
        self.chat_session(session)
            .and_then(|chat_session| chat_session.voice.channel.as_ref())
    }

    /// Whether *we* have joined `session`'s voice channel (optimistic, at the
    /// signalling level) — `false` for a session that is not open.
    #[must_use]
    pub fn session_voice_joined(&self, session: ChatSessionKind) -> bool {
        self.chat_session(session)
            .is_some_and(|chat_session| chat_session.voice.joined)
    }

    /// The avatars currently voice-connected in `session` (never the speaking
    /// state). For a `Direct` 1:1 the implicit voice pair is `{ self, peer }` once
    /// we have joined; for a group / conference it is the subset the agent-list
    /// voice updates report. Empty for a session that is not open or has no voice
    /// members.
    pub fn session_voice_members(
        &self,
        session: ChatSessionKind,
    ) -> impl Iterator<Item = AgentKey> {
        let members: Vec<AgentKey> = match session {
            // A 1:1 P2P voice call's members are implicitly { self, peer } once we
            // have joined; the agent-list updates never materialise a roster for a
            // direct session.
            ChatSessionKind::Direct { peer } => self
                .chat_session(session)
                .filter(|chat_session| chat_session.voice.joined)
                .map(|_| {
                    let mut pair = vec![peer];
                    if let Some(own) = self.agent_id() {
                        pair.push(own);
                    }
                    pair
                })
                .unwrap_or_default(),
            group_or_conference => self
                .chat_session(group_or_conference)
                .map(|chat_session| chat_session.voice.members.iter().copied().collect())
                .unwrap_or_default(),
        };
        members.into_iter()
    }

    /// Declines a friendship offer via `DeclineFriendship`. The `transaction_id`
    /// is the [`InstantMessage::id`](crate::InstantMessage::id) of the incoming
    /// [`ImDialog::FriendshipOffered`] IM.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn decline_friendship(
        &mut self,
        transaction_id: TransactionId,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_decline_friendship(transaction_id.get(), now)?;
        Ok(())
    }

    /// Offers this agent's calling card to `to_agent_id` via `OfferCallingCard`
    /// — a reference card to this avatar, filed in the recipient's Calling Cards
    /// folder (this is *not* a friendship request; use
    /// [`Session::send_friendship_offer`] for that). The recipient sees it as an
    /// [`Event::CallingCardOffered`] and replies with
    /// [`Session::accept_calling_card`] or [`Session::decline_calling_card`],
    /// echoing `transaction_id`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn offer_calling_card(
        &mut self,
        to_agent_id: AgentKey,
        transaction_id: TransactionId,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_offer_calling_card(to_agent_id, transaction_id.get(), now)?;
        Ok(())
    }

    /// Accepts a calling-card offer via `AcceptCallingCard`. The `transaction_id`
    /// is the one echoed by the incoming [`Event::CallingCardOffered`];
    /// `calling_card_folder` is the inventory folder to file the new card in (use
    /// the Calling Cards system folder, or the inventory root). The offering
    /// agent sees an [`Event::CallingCardAccepted`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn accept_calling_card(
        &mut self,
        transaction_id: TransactionId,
        calling_card_folder: InventoryFolderKey,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_accept_calling_card(transaction_id.get(), calling_card_folder.uuid(), now)?;
        Ok(())
    }

    /// Declines a calling-card offer via `DeclineCallingCard`. The
    /// `transaction_id` is the one echoed by the incoming
    /// [`Event::CallingCardOffered`]. The offering agent sees an
    /// [`Event::CallingCardDeclined`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn decline_calling_card(
        &mut self,
        transaction_id: TransactionId,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_decline_calling_card(transaction_id.get(), now)?;
        Ok(())
    }

    /// Sets the agent's active group (`ActivateGroup`): `Some(group)` makes that
    /// group active, `None` clears the active group (sent as the nil group id on
    /// the wire). The simulator confirms with an [`Event::ActiveGroupChanged`]
    /// whose [`active_group_id`](crate::ActiveGroup::active_group_id) mirrors the
    /// `Option`. The agent's memberships arrive at login as
    /// [`Event::GroupMemberships`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn activate_group(
        &mut self,
        group_id: Option<GroupKey>,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        // The nil group id is the wire convention for "no active group".
        let group_id = group_id.unwrap_or_else(|| GroupKey::from(Uuid::nil()));
        circuit.send_activate_group(group_id, now)?;
        Ok(())
    }

    /// Requests a group's member roster (`GroupMembersRequest`). The reply
    /// arrives as [`Event::GroupMembers`] (the simulator may split large rosters
    /// across several events).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_group_members(&mut self, group_id: GroupKey, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_group_members_request(group_id, now)?;
        Ok(())
    }

    /// Requests a group's roles (`GroupRoleDataRequest`). The reply arrives as
    /// [`Event::GroupRoleData`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_group_roles(&mut self, group_id: GroupKey, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_group_role_data_request(group_id, now)?;
        Ok(())
    }

    /// Requests a group's role↔member pairings (`GroupRoleMembersRequest`). The
    /// reply arrives as [`Event::GroupRoleMembers`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_group_role_members(
        &mut self,
        group_id: GroupKey,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_group_role_members_request(group_id, now)?;
        Ok(())
    }

    /// Requests the agent's selectable titles in a group (`GroupTitlesRequest`).
    /// The reply arrives as [`Event::GroupTitles`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_group_titles(&mut self, group_id: GroupKey, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_group_titles_request(group_id, now)?;
        Ok(())
    }

    /// Requests a group's profile (`GroupProfileRequest`). The reply arrives as
    /// [`Event::GroupProfileReceived`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_group_profile(&mut self, group_id: GroupKey, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_group_profile_request(group_id, now)?;
        Ok(())
    }

    /// Requests a group's notice list (`GroupNoticesListRequest`). The reply
    /// arrives as [`Event::GroupNotices`] (headers only; fetch a notice's body
    /// with [`Session::request_group_notice`]).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_group_notices(&mut self, group_id: GroupKey, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_group_notices_list_request(group_id, now)?;
        Ok(())
    }

    /// Requests a single group notice's full body and attachment
    /// (`GroupNoticeRequest`); the notice is delivered as an
    /// [`Event::InstantMessageReceived`] with the `GroupNotice` dialog.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_group_notice(
        &mut self,
        notice_id: GroupNoticeKey,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_group_notice_request(notice_id, now)?;
        Ok(())
    }

    /// Creates a new group (`CreateGroupRequest`). The result arrives as
    /// [`Event::CreateGroupResult`] (with the new group id on success). Note the
    /// grid may charge an L$ creation fee.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn create_group(&mut self, params: &CreateGroupParams, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_create_group_request(params, now)?;
        Ok(())
    }

    /// Edits an existing group's profile (`UpdateGroupInfo`): charter, insignia,
    /// search visibility, membership fee, enrollment, and publish flags. The
    /// agent must hold the group's change-identity power. A group cannot be
    /// renamed, so [`UpdateGroupInfoParams`] carries no name.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn update_group_info(
        &mut self,
        params: &UpdateGroupInfoParams,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_update_group_info(params, now)?;
        Ok(())
    }

    /// Sets the agent's active title within a group (`GroupTitleUpdate`): the
    /// title shown above the avatar's name is the one carried by `title_role_id`
    /// (a group role the agent belongs to; query the choices with
    /// [`Session::request_group_titles`]).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn update_group_title(
        &mut self,
        group_id: GroupKey,
        title_role_id: GroupRoleKey,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_group_title_update(group_id, title_role_id, now)?;
        Ok(())
    }

    /// Joins an open-enrollment group (`JoinGroupRequest`). The result arrives as
    /// [`Event::JoinGroupResult`]. Closed groups require an invitation instead
    /// (see [`Session::invite_to_group`]).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn join_group(&mut self, group_id: GroupKey, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_join_group_request(group_id, now)?;
        Ok(())
    }

    /// Leaves a group (`LeaveGroupRequest`). The result arrives as
    /// [`Event::LeaveGroupResult`], followed by an [`Event::DroppedFromGroup`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn leave_group(&mut self, group_id: GroupKey, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_leave_group_request(group_id, now)?;
        Ok(())
    }

    /// Invites agents to a group (`InviteGroupRequest`). Each invitee is an
    /// `(invitee_id, role_id)` pair; use [`Uuid::nil`] for the role to assign the
    /// default "Everyone" role. Invitees receive a group-invitation IM.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn invite_to_group(
        &mut self,
        group_id: GroupKey,
        invitees: &[(AgentKey, GroupRoleKey)],
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_invite_group_request(group_id, invitees, now)?;
        Ok(())
    }

    /// Accepts a received group-membership invitation
    /// ([`ImDialog::GroupInvitation`]) — the reference `send_join_group_response`
    /// with `accept=true` — by sending an `IM_GROUP_INVITATION_ACCEPT` IM back to
    /// the group. `group_id` and `transaction_id` are the
    /// [`GroupInvitationReceived::group_id`](crate::GroupInvitationReceived::group_id)
    /// and
    /// [`transaction_id`](crate::GroupInvitationReceived::transaction_id) decoded
    /// from the invitation IM. The simulator enrolls the agent (charging any
    /// membership fee) and pushes an updated `AgentGroupDataUpdate`; the reply
    /// itself carries no fee — the simulator resolves it from the stored invite.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the message fails to encode.
    pub fn accept_group_invitation(
        &mut self,
        group_id: GroupKey,
        transaction_id: TransactionId,
        now: Instant,
    ) -> Result<(), Error> {
        self.reply_group_invitation(
            group_id,
            transaction_id,
            ImDialog::GroupInvitationAccept,
            now,
        )
    }

    /// Declines a received group-membership invitation
    /// ([`ImDialog::GroupInvitation`]) — the reference `send_join_group_response`
    /// with `accept=false` — by sending an `IM_GROUP_INVITATION_DECLINE` IM back
    /// to the group. `group_id` and `transaction_id` are the decoded
    /// [`GroupInvitationReceived`](crate::GroupInvitationReceived) fields.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the message fails to encode.
    pub fn decline_group_invitation(
        &mut self,
        group_id: GroupKey,
        transaction_id: TransactionId,
        now: Instant,
    ) -> Result<(), Error> {
        self.reply_group_invitation(
            group_id,
            transaction_id,
            ImDialog::GroupInvitationDecline,
            now,
        )
    }

    /// The shared body of [`accept_group_invitation`](Self::accept_group_invitation)
    /// / [`decline_group_invitation`](Self::decline_group_invitation): send the
    /// group-invitation reply IM (the given accept/decline `dialog`) addressed to
    /// the group, echoing the invitation's `transaction_id` as the IM session id
    /// so the simulator matches it to the pending invite. The message/name are
    /// unread by the simulator; the agent's own name rides along as the sender.
    fn reply_group_invitation(
        &mut self,
        group_id: GroupKey,
        transaction_id: TransactionId,
        dialog: ImDialog,
        now: Instant,
    ) -> Result<(), Error> {
        let from_name = self.agent_name();
        let sender_position = self.im_sender_position(dialog);
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_im(
            &OutgoingIm {
                to_agent_id: group_id.uuid(),
                from_group: false,
                dialog,
                id: transaction_id.get(),
                message: "",
                from_name: &from_name,
                binary_bucket: Vec::new(),
            },
            sender_position,
            now,
        )?;
        Ok(())
    }

    /// Sets whether the agent accepts notices from a group and lists it in their
    /// profile (`SetGroupAcceptNotices`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn set_group_accept_notices(
        &mut self,
        group_id: GroupKey,
        accept_notices: bool,
        list_in_profile: bool,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_set_group_accept_notices(group_id, accept_notices, list_in_profile, now)?;
        Ok(())
    }

    /// Sets the agent's L$ contribution to a group (`SetGroupContribution`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn set_group_contribution(
        &mut self,
        group_id: GroupKey,
        contribution: i32,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_set_group_contribution(group_id, contribution, now)?;
        Ok(())
    }

    /// Starts (joins) a group's IM session (`ImprovedInstantMessage`,
    /// `IM_SESSION_GROUP_START`), so the agent receives the group's chat. Group
    /// messages arrive as [`Event::GroupSessionMessage`]. Sending a message with
    /// [`Session::send_group_message`] also joins the session implicitly.
    /// A session the start opens fetches its server-side backlog only once the
    /// grid's `ChatterBoxSessionStartReply` succeeds
    /// ([`Session::next_server_history_fetches`]).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the message fails to encode.
    pub fn start_group_session(&mut self, group_id: GroupKey, now: Instant) -> Result<(), Error> {
        let from_name = self.agent_name();
        let sender_position = self.im_sender_position(ImDialog::SessionGroupStart);
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_group_session_im(
            group_id,
            ImDialog::SessionGroupStart,
            "",
            &from_name,
            sender_position,
            now,
        )?;
        // Starting a group session opens/tracks it (keyed by the group id). A
        // session the start opens fetches its backlog only once the grid's
        // `ChatterBoxSessionStartReply` says the agent is in it, as the
        // reference does; one already open keeps the state it has.
        let kind = ChatSessionKind::Group { group_id };
        let fresh = !self.chat_sessions.contains_key(&kind);
        let session = self.chat_session_mut(kind, now);
        if fresh {
            session.note_server_history(ServerHistoryState::AwaitingStart);
        }
        Ok(())
    }

    /// Sends a message to a group's IM session (`ImprovedInstantMessage`,
    /// `IM_SESSION_SEND`, session id = group id). Other members receive it as
    /// [`Event::GroupSessionMessage`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the message fails to encode.
    pub fn send_group_message(
        &mut self,
        group_id: GroupKey,
        message: &str,
        now: Instant,
    ) -> Result<(), Error> {
        let from_name = self.agent_name();
        let own_agent = self.agent_id();
        let sender_position = self.im_sender_position(ImDialog::SessionSend);
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_group_session_im(
            group_id,
            ImDialog::SessionSend,
            message,
            &from_name,
            sender_position,
            now,
        )?;
        // Sending into a group session opens/tracks it (keyed by the group id) and
        // logs our own message.
        if let Some(sender) = own_agent {
            self.log_outbound_message(
                ChatSessionKind::Group { group_id },
                SessionMessage {
                    sender,
                    dialog: ImDialog::SessionSend,
                    text: message.to_owned(),
                    timestamp: None,
                },
                now,
            );
        }
        Ok(())
    }

    /// Leaves a group's IM session (`ImprovedInstantMessage`,
    /// `IM_SESSION_LEAVE`), so the agent stops receiving the group's chat without
    /// leaving the group itself.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the message fails to encode.
    pub fn leave_group_session(&mut self, group_id: GroupKey, now: Instant) -> Result<(), Error> {
        let from_name = self.agent_name();
        let sender_position = self.im_sender_position(ImDialog::SessionLeave);
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_group_session_im(
            group_id,
            ImDialog::SessionLeave,
            "",
            &from_name,
            sender_position,
            now,
        )?;
        // Leaving removes the entry — the registry tracks only live sessions.
        self.chat_sessions
            .remove(&ChatSessionKind::Group { group_id });
        Ok(())
    }

    // -- Group management edits (#31) --------------------------------------

    /// Creates, updates, or deletes group roles (`GroupRoleUpdate`), one
    /// [`GroupRoleEdit`] per role. Each edit's [`update_type`] selects whether
    /// the role is created, has its data/powers updated, or is deleted; the
    /// `powers` bitfield is built from the [`group_powers`](crate::group_powers)
    /// constants. The agent needs the matching role-management powers (e.g.
    /// [`group_powers::ROLE_CREATE`](crate::group_powers::ROLE_CREATE)). There is
    /// no direct reply; re-request the roles with
    /// [`Session::request_group_roles`] to observe the change.
    ///
    /// [`update_type`]: GroupRoleEdit::update_type
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn update_group_roles(
        &mut self,
        group_id: GroupKey,
        roles: &[GroupRoleEdit],
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_group_role_update(group_id, roles, now)?;
        Ok(())
    }

    /// Adds members to or removes members from group roles (`GroupRoleChanges`),
    /// one [`GroupRoleMemberChange`] per assignment. The agent needs the
    /// matching powers (e.g.
    /// [`group_powers::ROLE_ASSIGN_MEMBER`](crate::group_powers::ROLE_ASSIGN_MEMBER)).
    /// There is no direct reply; re-request the role members with
    /// [`Session::request_group_role_members`] to observe the change.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn change_group_role_members(
        &mut self,
        group_id: GroupKey,
        changes: &[GroupRoleMemberChange],
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_group_role_changes(group_id, changes, now)?;
        Ok(())
    }

    /// Ejects each agent in `member_ids` from `group_id`
    /// (`EjectGroupMemberRequest`). The agent needs
    /// [`group_powers::MEMBER_EJECT`](crate::group_powers::MEMBER_EJECT). The
    /// result arrives as [`Event::EjectGroupMemberResult`]. An agent cannot eject
    /// itself (use [`Session::leave_group`] instead).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn eject_group_members(
        &mut self,
        group_id: GroupKey,
        member_ids: &[AgentKey],
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_eject_group_members(group_id, member_ids, now)?;
        Ok(())
    }

    /// Marks each gesture in `gestures` active for this session
    /// (`ActivateGestures`), so the simulator preloads them and they fire on
    /// their trigger words/keys. The gesture assets are uploaded separately;
    /// this only toggles which are live. There is no reply.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn activate_gestures(
        &mut self,
        gestures: &[GestureActivation],
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_activate_gestures(gestures, now)?;
        Ok(())
    }

    /// Marks each gesture named in `item_ids` inactive for this session
    /// (`DeactivateGestures`). There is no reply.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn deactivate_gestures(
        &mut self,
        item_ids: &[InventoryKey],
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        let wire: Vec<Uuid> = item_ids.iter().map(InventoryKey::uuid).collect();
        circuit.send_deactivate_gestures(&wire, now)?;
        Ok(())
    }

    /// Chooses whether the avatar runs or walks for ground movement
    /// (`SetAlwaysRun`). There is no reply.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn set_always_run(&mut self, mode: MovementMode, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_set_always_run(mode, now)?;
        Ok(())
    }

    /// Tells the simulator the viewer has stalled and is not reading the network
    /// (`AgentPause`), so it stops streaming updates until [`Session::resume_agent`].
    /// There is no reply.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn pause_agent(&mut self, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_agent_pause(now)?;
        Ok(())
    }

    /// Tells the simulator the viewer has resumed reading the network
    /// (`AgentResume`) after a [`Session::pause_agent`]. There is no reply.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn resume_agent(&mut self, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_agent_resume(now)?;
        Ok(())
    }

    /// Updates the agent's vertical field of view (`AgentFOV`), in radians; the
    /// simulator uses it for interest-list culling. There is no reply.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn set_agent_fov(&mut self, vertical_angle: f32, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_agent_fov(vertical_angle, now)?;
        Ok(())
    }

    /// Updates the agent's viewport size in pixels (`AgentHeightWidth`), sent
    /// when the viewer window is created or resized. There is no reply.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn set_agent_size(&mut self, height: u16, width: u16, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_agent_height_width(height, width, now)?;
        Ok(())
    }

    /// Forcibly releases any agent movement controls a script has taken
    /// (`ForceScriptControlRelease`), reversing a
    /// [`Event::ScriptControlChange`](crate::Event::ScriptControlChange). There
    /// is no reply.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn release_script_controls(&mut self, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_force_script_control_release(now)?;
        // Clear the taken-controls mirror to empty on send, not on the echo:
        // OpenSim's echo is `Controls = 0xFFFFFFFF, PassToAgent = false`, which
        // would decrement only `consumed` and leak the `passed_on` counts. The
        // later echo's clamped decrement from an already-empty map is a harmless
        // no-op. The `TAKE_CONTROLS` *grant* persists (a script may re-take), so
        // `script_grants` is untouched.
        self.taken_controls.consumed.clear();
        self.taken_controls.passed_on.clear();
        Ok(())
    }

    /// Requests a group's financial summary (`GroupAccountSummaryRequest`) for
    /// the accounting interval selected by `interval_days`/`current_interval` (0 =
    /// current, 1 = previous). The reply arrives as
    /// [`Event::GroupAccountSummary`]. The `request_id` is echoed back for
    /// correlation. The agent needs group accountability powers.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_group_account_summary(
        &mut self,
        group_id: GroupKey,
        request_id: GroupRequestId,
        interval_days: i32,
        current_interval: i32,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_group_account_summary_request(
            group_id,
            request_id.get(),
            interval_days,
            current_interval,
            now,
        )?;
        Ok(())
    }

    /// Requests a group's itemised accounting detail
    /// (`GroupAccountDetailsRequest`). The reply arrives as
    /// [`Event::GroupAccountDetails`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_group_account_details(
        &mut self,
        group_id: GroupKey,
        request_id: GroupRequestId,
        interval_days: i32,
        current_interval: i32,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_group_account_details_request(
            group_id,
            request_id.get(),
            interval_days,
            current_interval,
            now,
        )?;
        Ok(())
    }

    /// Requests a group's transaction log (`GroupAccountTransactionsRequest`). The
    /// reply arrives as [`Event::GroupAccountTransactions`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_group_account_transactions(
        &mut self,
        group_id: GroupKey,
        request_id: GroupRequestId,
        interval_days: i32,
        current_interval: i32,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_group_account_transactions_request(
            group_id,
            request_id.get(),
            interval_days,
            current_interval,
            now,
        )?;
        Ok(())
    }

    /// Requests a group's active proposals (`GroupActiveProposalsRequest`). The
    /// reply arrives as [`Event::GroupActiveProposals`]. The `transaction_id` is
    /// echoed back for correlation.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_group_active_proposals(
        &mut self,
        group_id: GroupKey,
        transaction_id: TransactionId,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_group_active_proposals_request(group_id, transaction_id.get(), now)?;
        Ok(())
    }

    /// Requests a group's vote history (`GroupVoteHistoryRequest`). Each finished
    /// proposal arrives as [`Event::GroupVoteHistory`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_group_vote_history(
        &mut self,
        group_id: GroupKey,
        transaction_id: TransactionId,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_group_vote_history_request(group_id, transaction_id.get(), now)?;
        Ok(())
    }

    /// Starts a new group proposal/vote (`StartGroupProposal`): `quorum` votes are
    /// required for the result to count, `majority` (0.0–1.0) to pass, voting open
    /// for `duration` seconds. It then appears in the group's active proposals.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn start_group_proposal(
        &mut self,
        group_id: GroupKey,
        quorum: i32,
        majority: f32,
        duration: i32,
        proposal_text: &str,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_start_group_proposal(
            group_id,
            quorum,
            majority,
            duration,
            proposal_text,
            now,
        )?;
        Ok(())
    }

    /// Casts a vote on an active group proposal (`GroupProposalBallot`):
    /// `vote_cast` is the choice (e.g. `"yes"`/`"no"`/`"abstain"`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn cast_group_proposal_ballot(
        &mut self,
        proposal_id: ProposalVoteId,
        group_id: GroupKey,
        vote_cast: &str,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_group_proposal_ballot(proposal_id, group_id, vote_cast, now)?;
        Ok(())
    }

    /// Posts a group notice (`ImprovedInstantMessage`, `IM_GROUP_NOTICE`). The
    /// `subject` and `message` are joined with a `|` on the wire, as the viewer
    /// sends. An optional [`GroupNoticeAttachment`] attaches an inventory item
    /// (which must be copy+transfer); it is packed into the binary bucket as the
    /// viewer's `<? LLSD/XML ?>` `{ item_id, owner_id }` stream, with the empty
    /// bucket sent when there is no attachment. The agent needs
    /// [`group_powers::NOTICES_SEND`](crate::group_powers::NOTICES_SEND). The
    /// grid relays the notice to every member who accepts notices.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the message fails to encode.
    pub fn send_group_notice(
        &mut self,
        group_id: GroupKey,
        subject: &str,
        message: &str,
        attachment: Option<GroupNoticeAttachment>,
        now: Instant,
    ) -> Result<(), Error> {
        let from_name = self.agent_name();
        // The viewer joins subject and message with a single '|'.
        let subject_and_message = format!("{subject}|{message}");
        // An attachment is the LLSD bucket; otherwise the one-byte empty bucket.
        let binary_bucket = attachment.map_or_else(
            || vec![0_u8],
            |attachment| build_group_notice_bucket(attachment.item_id, attachment.owner_id),
        );
        let sender_position = self.im_sender_position(ImDialog::GroupNotice);
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_im(
            &OutgoingIm {
                to_agent_id: group_id.uuid(),
                from_group: false,
                dialog: ImDialog::GroupNotice,
                id: Uuid::nil(),
                message: &subject_and_message,
                from_name: &from_name,
                binary_bucket,
            },
            sender_position,
            now,
        )?;
        Ok(())
    }

    // -- Complete the IM surface (#28) -------------------------------------

    /// Offers a teleport ("lure") to each agent in `targets` via `StartLure`.
    /// Each recipient receives an [`Event::InstantMessageReceived`] with
    /// [`ImDialog::LureUser`]; its [`InstantMessage::id`](crate::InstantMessage::id) is the lure id they
    /// pass to [`Session::accept_teleport_lure`] to teleport to this agent (or
    /// to [`Session::decline_teleport_lure`] to refuse).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the message fails to encode.
    pub fn offer_teleport(
        &mut self,
        targets: &[AgentKey],
        message: &str,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        let targets: Vec<Uuid> = targets.iter().map(AgentKey::uuid).collect();
        circuit.send_start_lure(&targets, message, now)?;
        Ok(())
    }

    /// Accepts a teleport lure via `TeleportLureRequest`, teleporting this agent
    /// to the location the lure describes. `lure_id` is the
    /// [`InstantMessage::id`](crate::InstantMessage::id) of the received [`ImDialog::LureUser`] IM. This
    /// drives the same teleport handover as
    /// [`Session::teleport_to`](crate::Session::teleport_to): on success the
    /// session re-establishes at the destination and emits
    /// [`Event::RegionChanged`]; on failure it emits [`Event::TeleportFailed`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NotActive`] if the session is not active,
    /// [`Error::NoCircuit`] if no circuit is established, or [`Error::Wire`] if
    /// the request fails to encode.
    pub fn accept_teleport_lure(&mut self, lure_id: LureId, now: Instant) -> Result<(), Error> {
        if !matches!(self.state, SessionState::Active) {
            return Err(Error::NotActive);
        }
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_teleport_lure_request(
            lure_id.get(),
            TeleportFlags(TeleportFlags::VIA_LURE),
            now,
        )?;
        circuit.timers.teleport = Some(deadline(now, TELEPORT_TIMEOUT));
        // Best-effort destination hint: OpenSim encodes the offerer's region in
        // the lure id, Second Life's is opaque and yields `None`. Either way the
        // TeleportFinish carries the authoritative handle.
        self.teleport = TeleportPhase::Requested {
            target: parse_lure_region_handle(lure_id.get()),
            start_seen: false,
        };
        self.state = SessionState::Teleporting;
        Ok(())
    }

    /// Declines a teleport lure via an `IM_LURE_DECLINED` instant message to the
    /// offerer. `from_agent_id` is the offer IM's [`InstantMessage::from_agent_id`](crate::InstantMessage::from_agent_id)
    /// and `lure_id` its [`InstantMessage::id`](crate::InstantMessage::id).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the message fails to encode.
    pub fn decline_teleport_lure(
        &mut self,
        from_agent_id: AgentKey,
        lure_id: LureId,
        now: Instant,
    ) -> Result<(), Error> {
        let from_name = self.agent_name();
        let sender_position = self.im_sender_position(ImDialog::LureDeclined);
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_im(
            &OutgoingIm {
                to_agent_id: from_agent_id.uuid(),
                from_group: false,
                dialog: ImDialog::LureDeclined,
                id: lure_id.get(),
                message: "",
                from_name: &from_name,
                binary_bucket: Vec::new(),
            },
            sender_position,
            now,
        )?;
        Ok(())
    }

    /// Requests a teleport from `to_agent_id` (asks them to offer this agent a
    /// teleport) via an `IM_TELEPORT_REQUEST` instant message.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the message fails to encode.
    pub fn request_teleport(
        &mut self,
        to_agent_id: AgentKey,
        message: &str,
        now: Instant,
    ) -> Result<(), Error> {
        let from_name = self.agent_name();
        let sender_position = self.im_sender_position(ImDialog::TeleportRequest);
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_im(
            &OutgoingIm {
                to_agent_id: to_agent_id.uuid(),
                from_group: false,
                dialog: ImDialog::TeleportRequest,
                id: Uuid::nil(),
                message,
                from_name: &from_name,
                binary_bucket: Vec::new(),
            },
            sender_position,
            now,
        )?;
        Ok(())
    }

    /// Offers an inventory item to `to_agent_id` over IM (`IM_INVENTORY_OFFERED`).
    /// `transaction_id` is a fresh, caller-chosen id the recipient echoes back
    /// when accepting or declining. The recipient sees an
    /// [`Event::InstantMessageReceived`] with [`ImDialog::InventoryOffered`];
    /// decode the offer with [`InstantMessage::inventory_offer`](crate::InstantMessage::inventory_offer).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the message fails to encode.
    pub fn give_inventory(
        &mut self,
        to_agent_id: AgentKey,
        item_id: InventoryKey,
        asset_type: AssetType,
        item_name: &str,
        transaction_id: TransactionId,
        now: Instant,
    ) -> Result<(), Error> {
        let from_name = self.agent_name();
        let bucket = inventory_offer_bucket(asset_type, item_id.uuid())?;
        let sender_position = self.im_sender_position(ImDialog::InventoryOffered);
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_im(
            &OutgoingIm {
                to_agent_id: to_agent_id.uuid(),
                from_group: false,
                dialog: ImDialog::InventoryOffered,
                id: transaction_id.get(),
                message: item_name,
                from_name: &from_name,
                binary_bucket: bucket,
            },
            sender_position,
            now,
        )?;
        Ok(())
    }

    /// Offers an inventory folder to `to_agent_id` over IM (`IM_INVENTORY_OFFERED`,
    /// the binary bucket led by [`AssetType::Folder`]). `transaction_id` is a
    /// fresh, caller-chosen id echoed back on accept/decline.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the message fails to encode.
    pub fn give_inventory_folder(
        &mut self,
        to_agent_id: AgentKey,
        folder_id: InventoryFolderKey,
        folder_name: &str,
        transaction_id: TransactionId,
        now: Instant,
    ) -> Result<(), Error> {
        let from_name = self.agent_name();
        let bucket = inventory_offer_bucket(AssetType::Folder, folder_id.uuid())?;
        let sender_position = self.im_sender_position(ImDialog::InventoryOffered);
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_im(
            &OutgoingIm {
                to_agent_id: to_agent_id.uuid(),
                from_group: false,
                dialog: ImDialog::InventoryOffered,
                id: transaction_id.get(),
                message: folder_name,
                from_name: &from_name,
                binary_bucket: bucket,
            },
            sender_position,
            now,
        )?;
        Ok(())
    }

    /// Accepts an inventory offer received over IM (`IM_INVENTORY_ACCEPTED`,
    /// or `IM_TASK_INVENTORY_ACCEPTED` for an object's offer), filing the
    /// offered item/folder into `folder_id`. The `offer` is the
    /// decoded [`InventoryOffer`] from the incoming
    /// [`InstantMessage::inventory_offer`](crate::InstantMessage::inventory_offer).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the message fails to encode.
    pub fn accept_inventory_offer(
        &mut self,
        offer: &InventoryOffer,
        folder_id: InventoryFolderKey,
        now: Instant,
    ) -> Result<(), Error> {
        let from_name = self.agent_name();
        let sender_position = self.im_sender_position(offer.accept_dialog());
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_im(
            &OutgoingIm {
                to_agent_id: offer.from_agent_id.uuid(),
                from_group: false,
                dialog: offer.accept_dialog(),
                id: offer.transaction_id,
                message: "",
                from_name: &from_name,
                binary_bucket: folder_id.uuid().as_bytes().to_vec(),
            },
            sender_position,
            now,
        )?;
        Ok(())
    }

    /// Declines an inventory offer received over IM (`IM_INVENTORY_DECLINED`,
    /// or `IM_TASK_INVENTORY_DECLINED` for an object's offer); the simulator routes the offered item/folder into `trash_folder_id`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the message fails to encode.
    pub fn decline_inventory_offer(
        &mut self,
        offer: &InventoryOffer,
        trash_folder_id: InventoryFolderKey,
        now: Instant,
    ) -> Result<(), Error> {
        let from_name = self.agent_name();
        let sender_position = self.im_sender_position(offer.decline_dialog());
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_im(
            &OutgoingIm {
                to_agent_id: offer.from_agent_id.uuid(),
                from_group: false,
                dialog: offer.decline_dialog(),
                id: offer.transaction_id,
                message: "",
                from_name: &from_name,
                binary_bucket: trash_folder_id.uuid().as_bytes().to_vec(),
            },
            sender_position,
            now,
        )?;
        Ok(())
    }

    /// Starts (or adds invitees to) an ad-hoc conference IM session
    /// (`IM_SESSION_CONFERENCE_START`). `session_id` is a fresh, caller-chosen id
    /// naming the session; `invitees` are packed into the binary bucket as raw
    /// 16-byte ids. Call again with the same `session_id` and further invitees to
    /// invite more people. Conference messages arrive as
    /// [`Event::ConferenceSessionMessage`], joins/leaves as
    /// [`Event::ConferenceSessionParticipant`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the message fails to encode.
    pub fn start_conference(
        &mut self,
        session_id: ImSessionId,
        invitees: &[AgentKey],
        message: &str,
        now: Instant,
    ) -> Result<(), Error> {
        let from_name = self.agent_name();
        let invitee_ids: Vec<Uuid> = invitees.iter().map(AgentKey::uuid).collect();
        let bucket = pack_uuids(&invitee_ids);
        let to_agent_id = invitee_ids
            .first()
            .copied()
            .unwrap_or_else(|| session_id.get());
        let sender_position = self.im_sender_position(ImDialog::SessionConferenceStart);
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_im(
            &OutgoingIm {
                to_agent_id,
                from_group: false,
                dialog: ImDialog::SessionConferenceStart,
                id: session_id.get(),
                message,
                from_name: &from_name,
                binary_bucket: bucket,
            },
            sender_position,
            now,
        )?;
        // Starting a conference opens/tracks it (keyed by the minted session id)
        // with the people we named in it.
        self.open_conference(session_id, invitees, now);
        Ok(())
    }

    /// Opens (or re-stamps) the conference session `session_id` **without**
    /// sending anything — the pure-state half of a conference start driven over
    /// the modern `ChatSessionRequest` `"start conference"` capability, whose
    /// POST the runtime makes instead of the deprecated
    /// [`Self::start_conference`] instant message. `invitees` seed the roster
    /// optimistically, exactly as the UDP path's binary bucket does.
    ///
    /// The id is the **temporary** one; the grid's
    /// [`Event::ChatSessionStarted`] moves the entry onto the real one.
    pub fn open_conference(
        &mut self,
        session_id: ImSessionId,
        invitees: &[AgentKey],
        now: Instant,
    ) {
        let kind = ChatSessionKind::Conference { id: session_id };
        // A conference *we* are opening has no backlog: nothing was said in it
        // before this moment. Marking it so keeps the auto-fetch sweep off the
        // one session guaranteed to answer nothing — where the grid replies
        // with an error, not an empty page. A session we are merely adding
        // people to already has its own state and keeps it.
        let fresh = !self.chat_sessions.contains_key(&kind);
        let session = self.chat_session_mut(kind, now);
        if fresh {
            session.note_server_history(ServerHistoryState::NothingToFetch);
        }
        session.extend_participants(invitees.iter().copied());
    }

    /// Sends a message into an ad-hoc conference / multi-party IM session
    /// (`IM_SESSION_SEND`, session id = `session_id`). Other participants receive
    /// it as [`Event::ConferenceSessionMessage`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the message fails to encode.
    pub fn send_conference_message(
        &mut self,
        session_id: ImSessionId,
        message: &str,
        now: Instant,
    ) -> Result<(), Error> {
        let from_name = self.agent_name();
        let own_agent = self.agent_id();
        let sender_position = self.im_sender_position(ImDialog::SessionSend);
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_im(
            &OutgoingIm {
                to_agent_id: session_id.get(),
                from_group: false,
                dialog: ImDialog::SessionSend,
                id: session_id.get(),
                message,
                from_name: &from_name,
                binary_bucket: EMPTY_BINARY_BUCKET.to_vec(),
            },
            sender_position,
            now,
        )?;
        // Sending into a conference opens/tracks it (keyed by the session id) and
        // logs our own message.
        if let Some(sender) = own_agent {
            self.log_outbound_message(
                ChatSessionKind::Conference { id: session_id },
                SessionMessage {
                    sender,
                    dialog: ImDialog::SessionSend,
                    text: message.to_owned(),
                    timestamp: None,
                },
                now,
            );
        }
        Ok(())
    }

    /// Leaves an ad-hoc conference / multi-party IM session (`IM_SESSION_LEAVE`),
    /// so the agent stops receiving its chat.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the message fails to encode.
    pub fn leave_conference(&mut self, session_id: ImSessionId, now: Instant) -> Result<(), Error> {
        let from_name = self.agent_name();
        let sender_position = self.im_sender_position(ImDialog::SessionLeave);
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_im(
            &OutgoingIm {
                to_agent_id: session_id.get(),
                from_group: false,
                dialog: ImDialog::SessionLeave,
                id: session_id.get(),
                message: "",
                from_name: &from_name,
                binary_bucket: EMPTY_BINARY_BUCKET.to_vec(),
            },
            sender_position,
            now,
        )?;
        // Leaving removes the entry — the registry tracks only live sessions.
        self.chat_sessions
            .remove(&ChatSessionKind::Conference { id: session_id });
        Ok(())
    }

    /// Requests the agent's stored offline instant messages over the legacy UDP
    /// trigger (`RetrieveInstantMessages`). The simulator re-delivers each as an
    /// ordinary [`Event::InstantMessageReceived`] with [`InstantMessage::offline`](crate::InstantMessage::offline)
    /// set. The modern Second Life path is the `ReadOfflineMsgs` capability
    /// (driven from the runtimes), decoded into the same events.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the message fails to encode.
    pub fn retrieve_instant_messages(&mut self, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_retrieve_instant_messages(now)?;
        Ok(())
    }

    /// Replies to a scripted-object dialog (`ScriptDialogReply`): the chosen
    /// `button_index`/`button_label` (from the [`Event::ScriptDialog`]'s
    /// [`ScriptDialog::buttons`](crate::ScriptDialog::buttons)) is sent back to `object_id` on the dialog's
    /// hidden `chat_channel`. For an `llTextBox`, pass the typed text as
    /// `button_label` with `button_index` `0`. A label longer than the field
    /// carries is cut to it ([`ScriptDialog::fit_reply`](crate::ScriptDialog::fit_reply)),
    /// as the reference viewer's message system cuts it.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the reply fails to encode.
    pub fn reply_script_dialog(
        &mut self,
        object_id: ObjectKey,
        chat_channel: ChatChannel,
        button_index: i32,
        button_label: &str,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_script_reply(object_id)?;
        circuit.send_script_dialog_reply(
            object_id,
            chat_channel,
            button_index,
            crate::ScriptDialog::fit_reply(button_label),
            now,
        )?;
        Ok(())
    }

    /// Answers a scripted-object permission request (`ScriptAnswerYes`) from the
    /// [`Event::ScriptPermissionRequest`]: grants the `permissions` bitfield (a
    /// subset of those requested) to the script `item_id` in object `task_id`.
    /// Pass [`ScriptPermissions::default`] (an empty set) to deny everything.
    ///
    /// `experience_id` is the experience the answered request was made under
    /// (from the [`ScriptPermissionRequest`](crate::ScriptPermissionRequest), or
    /// `None` outside an experience):
    /// the session keeps no outstanding-request state, so the driver passes it
    /// back from the request it is answering, to record on the grant.
    ///
    /// The answer is recorded into the session's permission mirror after the wire
    /// send (the mirror follows the wire): a non-empty `permissions` records a
    /// grant, and an empty set records an explicit *deny* (distinct from a
    /// never-asked holder — see [`Session::script_permission_status`]); either
    /// replaces any prior answer for the holder. The simulator stays
    /// authoritative — the mirror is an API convenience read via
    /// [`Session::granted_permissions`] / [`Session::script_permission_status`] /
    /// [`Session::script_grants`], never a security boundary.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the reply fails to encode.
    pub fn answer_script_permissions(
        &mut self,
        task_id: ObjectKey,
        item_id: InventoryKey,
        permissions: ScriptPermissions,
        experience_id: Option<ExperienceKey>,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_script_reply(task_id)?;
        circuit.send_script_answer_yes(task_id, item_id.uuid(), permissions.0, now)?;
        // Record the answer into the mirror after the send (it follows the
        // wire). An empty answer is an explicit *deny* (recorded as such, distinct
        // from never-asked); a non-empty answer is a grant. Either way the entry
        // replaces any prior one for the holder and carries the holder kind /
        // circuit so the region-leave resets treat a denial like a grant.
        let holder = ScriptHolder { task_id, item_id };
        let status = if permissions.0 == 0 {
            GrantStatus::Denied
        } else {
            GrantStatus::Granted(permissions)
        };
        let (kind, circuit) = self.holder_kind(task_id);
        self.script_grants.insert(
            holder,
            ScriptGrant {
                status,
                kind,
                circuit,
                experience_id,
            },
        );
        Ok(())
    }

    /// The script permissions currently granted to the script `item_id` in
    /// object `task_id`, as recorded in the permission mirror. Returns an empty
    /// [`ScriptPermissions`] when there is no grant (a denied or never-answered
    /// request both read as empty — the mirror records only live grants).
    ///
    /// The simulator stays authoritative; this is an API-convenience mirror of
    /// what the agent granted, not a security boundary.
    #[must_use]
    pub fn granted_permissions(
        &self,
        task_id: ObjectKey,
        item_id: InventoryKey,
    ) -> ScriptPermissions {
        self.script_grants
            .get(&ScriptHolder { task_id, item_id })
            .map_or(ScriptPermissions(0), |grant| match grant.status {
                GrantStatus::Granted(permissions) => permissions,
                GrantStatus::Denied => ScriptPermissions(0),
            })
    }

    /// The tri-state status of the script `item_id` in object `task_id`:
    /// [`ScriptPermissionStatus::NeverAsked`] when the mirror holds no entry,
    /// [`ScriptPermissionStatus::Denied`] when the agent answered with no
    /// permissions, or [`ScriptPermissionStatus::Granted`] with the granted
    /// subset. Distinguishes a never-asked script from an explicitly denied one
    /// (which [`Session::granted_permissions`] cannot, both reading empty).
    ///
    /// The simulator stays authoritative; this is an API-convenience mirror of
    /// the agent's recorded answer, not a security boundary.
    #[must_use]
    pub fn script_permission_status(
        &self,
        task_id: ObjectKey,
        item_id: InventoryKey,
    ) -> ScriptPermissionStatus {
        self.script_grants
            .get(&ScriptHolder { task_id, item_id })
            .map_or(ScriptPermissionStatus::NeverAsked, |grant| {
                match grant.status {
                    GrantStatus::Denied => ScriptPermissionStatus::Denied,
                    GrantStatus::Granted(permissions) => {
                        ScriptPermissionStatus::Granted(permissions)
                    }
                }
            })
    }

    /// Every recorded answer in the mirror, as read-only [`ScriptGrantInfo`]
    /// views (deterministic order). Includes explicit denials (`denied` set,
    /// `granted` empty); a never-asked script is absent. Empty when the mirror
    /// holds no entry.
    ///
    /// The simulator stays authoritative; this mirrors what the agent answered,
    /// never a security boundary.
    pub fn script_grants(&self) -> impl Iterator<Item = ScriptGrantInfo> + '_ {
        self.script_grants
            .iter()
            .map(|(holder, grant)| ScriptGrantInfo {
                task_id: holder.task_id,
                item_id: holder.item_id,
                granted: match grant.status {
                    GrantStatus::Granted(permissions) => permissions,
                    GrantStatus::Denied => ScriptPermissions(0),
                },
                denied: matches!(grant.status, GrantStatus::Denied),
                is_attachment: matches!(grant.kind, HolderKind::Attachment),
                experience_id: grant.experience_id,
            })
    }

    /// Returns which movement controls scripts are currently holding, split by
    /// `PassToAgent` (see [`ScriptControlsInfo`]).
    ///
    /// The session tracks this from the inbound `ScriptControlChange` (a
    /// `llTakeControls` adds, a `llReleaseControls` removes) and clears it on
    /// [`Session::release_script_controls`]. It is **not** reset on a region
    /// change — controls are agent-global and the viewer keeps them across a
    /// teleport. The simulator stays authoritative; this is an API-convenience
    /// mirror.
    #[must_use]
    pub fn script_controls(&self) -> ScriptControlsInfo {
        let union = |counts: &BTreeMap<u32, u32>| {
            counts.keys().fold(ControlFlags::empty(), |acc, &bit| {
                acc | ControlFlags::from_bits(bit)
            })
        };
        ScriptControlsInfo {
            taken: union(&self.taken_controls.consumed),
            passed_to_agent: union(&self.taken_controls.passed_on),
        }
    }

    /// A complete snapshot of the script-permission mirror: every recorded grant
    /// or denial ([`Session::script_grants`]) bundled with the currently-held
    /// movement controls ([`Session::script_controls`]).
    ///
    /// This is the read-out behind
    /// [`Command::QueryScriptPermissions`](crate::Command::QueryScriptPermissions):
    /// a runtime builds this in reply to that command and surfaces it as
    /// [`Event::ScriptPermissionState`]. The simulator stays authoritative; this
    /// is an API-convenience mirror, not a security boundary.
    #[must_use]
    pub fn script_permission_state(&self) -> ScriptPermissionState {
        ScriptPermissionState {
            grants: self.script_grants().collect(),
            controls: self.script_controls(),
        }
    }

    /// Registers a new inbound `Xfer` download for `filename` with the given
    /// routing `purpose` and queues the `RequestXfer` that starts it. Returns the
    /// allocated [`XferId`] correlating the transfer.
    ///
    /// The registry entry is made **after** the request is on the wire:
    /// registering first would leave a caller waiting on a download whose
    /// request never went out, and strand its entry for the session's life.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    fn start_xfer_download(
        &mut self,
        purpose: XferPurpose,
        filename: &str,
        now: Instant,
    ) -> Result<XferId, Error> {
        let xfer_id = self.transfers.mint_xfer_id();
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_request_xfer(xfer_id, filename, now)?;
        self.transfers.xfer_downloads.insert(
            xfer_id,
            XferDownload {
                purpose,
                buffer: Vec::new(),
                next_packet: 0,
                declared_len: None,
                last_progress: now,
            },
        );
        Ok(xfer_id)
    }

    /// Routes a completed inbound `Xfer` download's assembled bytes to the typed
    /// event named by its [`XferPurpose`].
    fn finish_xfer_download(
        &mut self,
        xfer_id: XferId,
        download: XferDownload,
    ) -> Result<(), Error> {
        match download.purpose {
            XferPurpose::MuteList => match parse_mute_list(&download.buffer) {
                Ok(entries) => self.note_mute_list(entries),
                Err(error) => self.xfer_decode_failed(xfer_id, XferListing::MuteList, error),
            },
            XferPurpose::TaskInventory { task, serial } => {
                match parse_task_inventory(&download.buffer) {
                    Ok(items) => self.events.push_back(Event::TaskInventoryContents {
                        task,
                        serial,
                        items,
                    }),
                    Err(error) => self.xfer_decode_failed(
                        xfer_id,
                        XferListing::TaskInventory { task, serial },
                        error,
                    ),
                }
            }
            XferPurpose::Generic => {
                self.events.push_back(Event::XferDownloaded {
                    xfer_id,
                    data: download.buffer,
                });
            }
            XferPurpose::ServerInitiated { viewer_filename } => {
                self.events.push_back(Event::ServerFileDownloaded {
                    viewer_filename,
                    data: download.buffer,
                });
            }
        }
        Ok(())
    }

    /// Reports a downloaded `Xfer` file that failed to parse: loudly, because it
    /// means the grid wrote something the parser does not read yet, and as an
    /// [`Event::XferDecodeFailed`] so the requester is not left waiting — but not
    /// as an error, which would end the session over one file.
    fn xfer_decode_failed(&mut self, xfer_id: XferId, file: XferListing, error: WireError) {
        tracing::error!(?xfer_id, ?file, %error, "a downloaded Xfer file failed to parse");
        self.events.push_back(Event::XferDecodeFailed {
            xfer_id,
            file,
            error,
        });
    }

    /// Streams the next chunk of the in-flight outbound `Xfer` upload `xfer_id`
    /// as a `SendXferPacket`, framed by the shared [`sl_wire::xfer`] codec
    /// (size prefix on sequence 0, EOF flag on the last packet). A no-op if
    /// the upload is already gone or fully sent. Advances the upload's cursor
    /// so the next `ConfirmXferPacket` sends the following chunk.
    fn send_next_xfer_upload_packet(&mut self, xfer_id: XferId, now: Instant) -> Result<(), Error> {
        let Some(upload) = self.transfers.xfer_uploads.get_mut(&xfer_id) else {
            return Ok(());
        };
        let sequence = upload.next_sequence;
        let Some(packet) = next_xfer_chunk(&upload.data, upload.sent, sequence) else {
            return Ok(());
        };
        upload.sent = packet.sent;
        upload.last_sent = packet.id.is_last();
        upload.next_sequence = sequence.wrapping_add(1);
        upload.last_progress = now;
        if let Some(circuit) = self.circuit.as_mut() {
            circuit.send_xfer_packet(xfer_id, packet.id.raw(), &packet.payload, now)?;
        }
        Ok(())
    }

    /// Downloads an arbitrary named file over the legacy `Xfer` path
    /// (`RequestXfer`), surfacing the assembled bytes as
    /// [`Event::XferDownloaded`] tagged with the returned [`XferId`]. This is the
    /// generic building block the mute-list and task-inventory consumers
    /// specialize; use it directly when a message hands you a raw `Xfer`
    /// `filename` (for example a [`TaskInventoryReply`](crate::TaskInventoryReply)
    /// `filename` you want the bytes of without the parsed listing).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_xfer(&mut self, filename: &str, now: Instant) -> Result<XferId, Error> {
        if self.circuit.is_none() {
            return Err(Error::NoCircuit);
        }
        self.start_xfer_download(XferPurpose::Generic, filename, now)
    }

    /// Starts a legacy UDP asset Transfer (`TransferRequest`) with the given
    /// routing `purpose`, `source_type` and packed `params`, registering the
    /// reassembly state under a fresh [`TransferId`].
    ///
    /// As in [`start_xfer_download`](Self::start_xfer_download) the registry
    /// entry is made only once the request is on the wire.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    fn start_transfer_download(
        &mut self,
        purpose: TransferPurpose,
        asset_type: AssetType,
        source_type: i32,
        params: Vec<u8>,
        now: Instant,
    ) -> Result<TransferId, Error> {
        let transfer_id = self.transfers.mint_transfer_id();
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_transfer_request(transfer_id, source_type, params, now)?;
        self.transfers.transfer_downloads.insert(
            transfer_id,
            TransferDownload {
                purpose,
                asset_type,
                expected_size: None,
                chunks: BTreeMap::new(),
                buffered_bytes: 0,
                last_packet: None,
                last_progress: now,
            },
        );
        Ok(transfer_id)
    }

    /// Fetches a task-inventory item's asset — a script or notecard body out
    /// of a prim's contents — over the legacy UDP Transfer path
    /// (`TransferRequest`, source `SimInvItem`), the only path for this asset
    /// source on both grids (the `ViewerAsset` HTTP capability does not cover
    /// task-inventory items). Pass the ids a
    /// [`Event::TaskInventoryContents`](crate::Event::TaskInventoryContents)
    /// listing reported for the item (a nil/absent `asset_id` there means the
    /// simulator redacted it and the fetch will be refused). The assembled
    /// bytes surface as [`Event::TaskItemAssetReceived`]; a refusal surfaces
    /// as [`Event::TransferFailed`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn fetch_task_item_asset(
        &mut self,
        task: ObjectKey,
        item_id: InventoryKey,
        asset_id: AssetKey,
        asset_type: AssetType,
        now: Instant,
    ) -> Result<TransferId, Error> {
        if self.circuit.is_none() {
            return Err(Error::NoCircuit);
        }
        let agent_id = self.agent_id().map_or_else(Uuid::nil, |a| a.uuid());
        let params = sl_wire::TransferSourceParamsInvItem {
            agent_id,
            session_id: self.session_id().unwrap_or_else(Uuid::nil),
            // The reference viewer passes the item's owner; the simulator
            // authorizes by agent/session, so the requesting agent is used.
            owner_id: agent_id,
            task_id: task.uuid(),
            item_id: item_id.uuid(),
            asset_id: asset_id.uuid(),
            asset_type: asset_type.to_code(),
        }
        .encode();
        self.start_transfer_download(
            TransferPurpose::TaskInventoryItem {
                task,
                item: item_id,
            },
            asset_type,
            sl_wire::TRANSFER_SOURCE_SIM_INV_ITEM,
            params,
            now,
        )
    }

    /// Fetches an item of the agent's own inventory's asset over the legacy
    /// UDP Transfer path (`TransferRequest`, source `SimInvItem` with no
    /// task) — the road the reference reads a notecard by
    /// (`LLAssetStorage::getInvItemAsset`), and on Second Life the only one:
    /// its `ViewerAsset` capability refuses a notecard `503`
    /// (`book/src/gridspec/inventory.md` § Notecards and gestures). The
    /// simulator checks the agent may read the item, so the item's id, not
    /// only its asset's, is what is asked for. The assembled bytes surface as
    /// [`Event::InventoryItemAssetReceived`]; a refusal as
    /// [`Event::TransferFailed`] naming the item.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn fetch_inventory_item_asset(
        &mut self,
        item_id: InventoryKey,
        asset_id: AssetKey,
        asset_type: AssetType,
        now: Instant,
    ) -> Result<TransferId, Error> {
        if self.circuit.is_none() {
            return Err(Error::NoCircuit);
        }
        let agent_id = self.agent_id().map_or_else(Uuid::nil, |a| a.uuid());
        let params = sl_wire::TransferSourceParamsInvItem {
            agent_id,
            session_id: self.session_id().unwrap_or_else(Uuid::nil),
            owner_id: agent_id,
            task_id: Uuid::nil(),
            item_id: item_id.uuid(),
            asset_id: asset_id.uuid(),
            asset_type: asset_type.to_code(),
        }
        .encode();
        self.start_transfer_download(
            TransferPurpose::InventoryItem { item: item_id },
            asset_type,
            sl_wire::TRANSFER_SOURCE_SIM_INV_ITEM,
            params,
            now,
        )
    }

    /// Fetches the estate covenant notecard's asset over the legacy UDP
    /// Transfer path (`TransferRequest`, source `SimEstate`), the only path
    /// for estate assets on both grids. Request the covenant metadata first
    /// via [`request_estate_covenant`](Self::request_estate_covenant) — the
    /// [`Event::EstateCovenant`](crate::Event::EstateCovenant) reply carries
    /// the covenant's asset id (nil when the estate has none); this call then
    /// fetches the notecard body itself, surfacing it as
    /// [`Event::EstateCovenantAssetReceived`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn fetch_estate_covenant_asset(&mut self, now: Instant) -> Result<TransferId, Error> {
        if self.circuit.is_none() {
            return Err(Error::NoCircuit);
        }
        let params = sl_wire::TransferSourceParamsEstate {
            agent_id: self.agent_id().map_or_else(Uuid::nil, |a| a.uuid()),
            session_id: self.session_id().unwrap_or_else(Uuid::nil),
            estate_asset_type: sl_wire::ESTATE_ASSET_COVENANT,
        }
        .encode();
        self.start_transfer_download(
            TransferPurpose::EstateCovenant,
            AssetType::Notecard,
            sl_wire::TRANSFER_SOURCE_SIM_ESTATE,
            params,
            now,
        )
    }

    /// Aborts an in-flight legacy UDP asset Transfer (`TransferAbort`),
    /// dropping its reassembly state. No completion or failure event follows.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the abort fails to encode.
    pub fn abort_transfer(&mut self, transfer_id: TransferId, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_transfer_abort(transfer_id, now)?;
        let _download = self.transfers.transfer_downloads.remove(&transfer_id);
        Ok(())
    }

    /// Requests the agent's mute (block) list (`MuteListRequest` with a zero
    /// CRC, forcing a fresh download). The simulator replies with the list (the
    /// file is downloaded over the `Xfer` path and surfaced as
    /// [`Event::MuteList`]), or with [`Event::MuteListUnchanged`] /
    /// [`Event::MuteList`]`([])` for an unchanged or empty list.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_mute_list(&mut self, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_mute_list_request(0, now)?;
        Ok(())
    }

    /// Records a mute list the simulator served in [`Session::mutes`] and
    /// surfaces it as [`Event::MuteList`] — the one way a received list enters
    /// the session, so the model and the event can never disagree (an empty
    /// list is a list too: it clears whatever was blocked before).
    fn note_mute_list(&mut self, entries: Vec<MuteEntry>) {
        self.mutes.replace(entries.clone());
        self.events.push_back(Event::MuteList(entries));
    }

    /// The agent's mute (block) list as this session knows it — the received
    /// list plus every mute/unmute sent since.
    ///
    /// The simulator serves the list only when asked, so this is empty until
    /// [`Session::request_mute_list`] has been called and the reply has
    /// arrived; a consumer that never asks blocks nothing.
    #[must_use]
    pub const fn mutes(&self) -> &MuteList {
        &self.mutes
    }

    /// Mutes (blocks) an entity (`UpdateMuteListEntry`). `mute_type` selects what
    /// is muted (use [`MuteType::Agent`] for an avatar); `name` is its display
    /// name (required, especially for [`MuteType::ByName`] where `id` is nil);
    /// `flags` are the per-aspect *exceptions* (use [`MuteFlags::default`] to mute
    /// everything). The entry is recorded in [`Session::mutes`] as it goes out, so
    /// a block takes effect here without waiting for a list re-request.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn mute(
        &mut self,
        id: Uuid,
        name: &str,
        mute_type: MuteType,
        flags: MuteFlags,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_update_mute_list_entry(id, name, mute_type.to_i32(), flags.0, now)?;
        self.mutes.note_mute(MuteEntry {
            id,
            name: name.to_owned(),
            mute_type,
            flags,
        });
        Ok(())
    }

    /// Removes a mute (`RemoveMuteListEntry`). `id` and `name` must match the
    /// existing entry (from [`Event::MuteList`]). The entry leaves
    /// [`Session::mutes`] as the removal goes out.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn unmute(&mut self, id: Uuid, name: &str, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_remove_mute_list_entry(id, name, now)?;
        self.mutes.note_unmute(id, name);
        Ok(())
    }

    /// Requests a texture by asset id over the legacy UDP image path
    /// (`RequestImage`). The simulator streams it back as an `ImageData` header
    /// packet plus `ImagePacket` follow-ups, which are reassembled and surfaced
    /// as [`Event::TextureReceived`] (or [`Event::TextureNotFound`] if the asset
    /// does not exist). `discard_level` selects the level of detail (0 = full
    /// resolution; higher values request a coarser, smaller image); `priority`
    /// orders concurrent fetches (a larger value is fetched sooner). The modern
    /// alternative is the HTTP `GetTexture` capability (a runtime `FetchTexture`
    /// command), which is preferred on the Second Life grid.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_texture(
        &mut self,
        texture_id: TextureKey,
        discard_level: i8,
        priority: f32,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        // `type` 0 is the normal image channel; start at packet 0.
        circuit.send_request_image(texture_id, discard_level, priority, 0, 0, now)?;
        // A fresh download buffer; a repeat request just restarts it. Registered
        // only once the request is on the wire, so a failed send leaves no entry
        // behind for a caller to wait on.
        self.transfers.texture_downloads.insert(
            texture_id.uuid(),
            TextureDownload {
                codec: ImageCodec::J2c,
                packets: 0,
                chunks: BTreeMap::new(),
                discard_level,
                priority,
                last_progress: now,
                attempts: 0,
            },
        );
        Ok(())
    }

    /// Asks the simulator to (re-)send the agent's own current wearables via
    /// `AgentWearablesRequest`. The reply arrives as [`Event::AgentWearables`].
    /// The simulator also pushes one unsolicited at login and after every
    /// wearable change, so a passive client need not call this.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_wearables(&mut self, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_agent_wearables_request(now)?;
        Ok(())
    }

    /// Sets the agent's outfit via `AgentIsNowWearing`: the complete set of
    /// wearables the agent should now be wearing (only the
    /// [`item_id`](Wearable::item_id) and
    /// [`wearable_type`](Wearable::wearable_type) are sent). Each wearable item
    /// must already be in the agent's inventory (see
    /// [`Session::request_folder_contents`]). The simulator acknowledges by
    /// pushing a fresh [`Event::AgentWearables`].
    ///
    /// Note this changes which wearables are *worn*; the avatar's rendered
    /// appearance is only refreshed once the baked textures are recomputed and
    /// advertised with [`Session::set_appearance`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn set_wearing(&mut self, wearables: &[Wearable], now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_agent_is_now_wearing(wearables, now)?;
        Ok(())
    }

    /// Attaches the in-world object `local_id` to the avatar via `ObjectAttach`,
    /// worn at `attachment_point` and rotated by `rotation`. `mode` chooses
    /// whether the object is added to the point alongside anything already there
    /// or replaces it. To wear an item straight from inventory instead, use
    /// [`Session::rez_attachment`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn attach_object(
        &mut self,
        local_id: ScopedObjectId,
        attachment_point: AttachmentPoint,
        mode: AttachmentMode,
        rotation: &Rotation,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(local_id.circuit)?;
        let local_id = local_id.id;
        circuit.send_object_attach(local_id, attachment_point, mode, rotation, now)?;
        Ok(())
    }

    /// Detaches the attachments `local_ids` back to inventory via `ObjectDetach`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn detach_objects(
        &mut self,
        local_ids: &[ScopedObjectId],
        now: Instant,
    ) -> Result<(), Error> {
        for (scope, local_ids) in self.group_by_circuit(local_ids)? {
            let circuit = self.circuit_for_scope(scope)?;
            circuit.send_object_detach(&local_ids, now)?;
        }
        Ok(())
    }

    /// Drops the attachments `local_ids` from the avatar onto the ground via
    /// `ObjectDrop` (they become ordinary in-world objects).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn drop_attachments(
        &mut self,
        local_ids: &[ScopedObjectId],
        now: Instant,
    ) -> Result<(), Error> {
        for (scope, local_ids) in self.group_by_circuit(local_ids)? {
            let circuit = self.circuit_for_scope(scope)?;
            circuit.send_object_drop(&local_ids, now)?;
        }
        Ok(())
    }

    /// Wears the inventory item described by `rez` as an attachment via
    /// `RezSingleAttachmentFromInv`. To attach an object already rezzed in-world,
    /// use [`Session::attach_object`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn rez_attachment(&mut self, rez: &RezAttachment, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_rez_single_attachment(rez, now)?;
        Ok(())
    }

    /// Wears several inventory items as attachments in one compound message via
    /// `RezMultipleAttachmentsFromInv`. `compound_id` is a fresh caller-chosen id
    /// correlating the message's parts; `detach` says whether to detach
    /// everything currently worn first.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn rez_attachments(
        &mut self,
        compound_id: TransactionId,
        detach: DetachOrder,
        attachments: &[RezAttachment],
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_rez_multiple_attachments(compound_id.get(), detach, attachments, now)?;
        Ok(())
    }

    /// Sends one or more viewer effects via `ViewerEffect` (look-at / point-at
    /// gaze hints, the editing/touch beam, and other transient HUD effects other
    /// viewers render). The effects are batched into a single message.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn send_viewer_effect(
        &mut self,
        effects: &[ViewerEffect],
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_viewer_effect(effects, now)?;
        Ok(())
    }

    /// Asks the simulator to track `prey_id`'s position via `TrackAgent`; the
    /// tracked agent's coarse location is then streamed back in
    /// `CoarseLocationUpdate` (surfaced as
    /// [`Event::CoarseLocationUpdate`](crate::Event::CoarseLocationUpdate)).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn track_agent(&mut self, prey_id: AgentKey, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_track_agent(prey_id, now)?;
        Ok(())
    }

    /// Asks the simulator for `prey`'s global position via `FindAgent` (an
    /// estate/god lookup, sent on behalf of `hunter` — usually the agent's own
    /// id). The simulator answers with a `FindAgent` carrying the found
    /// positions, surfaced as
    /// [`Event::FindAgentReply`](crate::Event::FindAgentReply).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn find_agent(
        &mut self,
        hunter: AgentKey,
        prey: AgentKey,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_find_agent(hunter.uuid(), prey.uuid(), now)?;
        Ok(())
    }

    /// Runs a directory people / groups / events search via `DirFindQuery`.
    /// `flags` selects what is searched ([`DirFindFlags::PEOPLE`] /
    /// [`DirFindFlags::GROUPS`] / [`DirFindFlags::EVENTS`]) and how the results
    /// are sorted/filtered; `query_start` pages the results. The reply arrives as
    /// [`Event::DirPeopleReply`] / [`Event::DirGroupsReply`] /
    /// [`Event::DirEventsReply`], correlated by `query_id`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn dir_find_query(
        &mut self,
        query_id: QueryId,
        query_text: &str,
        flags: DirFindFlags,
        query_start: i32,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_dir_find_query(query_id.get(), query_text, flags, query_start, now)?;
        Ok(())
    }

    /// Searches the places directory via `DirPlacesQuery`. The reply arrives as
    /// [`Event::DirPlacesReply`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    #[expect(clippy::too_many_arguments, reason = "mirrors the wire query block")]
    pub fn dir_places_query(
        &mut self,
        query_id: QueryId,
        query_text: &str,
        flags: DirFindFlags,
        category: ParcelCategory,
        sim_name: &str,
        query_start: i32,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_dir_places_query(
            query_id.get(),
            query_text,
            flags,
            category,
            sim_name,
            query_start,
            now,
        )?;
        Ok(())
    }

    /// Searches the land-for-sale directory via `DirLandQuery`. The reply arrives
    /// as [`Event::DirLandReply`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    #[expect(clippy::too_many_arguments, reason = "mirrors the wire query block")]
    pub fn dir_land_query(
        &mut self,
        query_id: QueryId,
        flags: DirFindFlags,
        search_type: LandSearchType,
        price: i32,
        area: i32,
        query_start: i32,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_dir_land_query(
            query_id.get(),
            flags,
            search_type,
            price,
            area,
            query_start,
            now,
        )?;
        Ok(())
    }

    /// Searches the classifieds directory via `DirClassifiedQuery`. The reply
    /// arrives as [`Event::DirClassifiedReply`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn dir_classified_query(
        &mut self,
        query_id: QueryId,
        query_text: &str,
        flags: ClassifiedQueryFlags,
        category: ClassifiedCategory,
        query_start: i32,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_dir_classified_query(
            query_id.get(),
            query_text,
            flags,
            category,
            query_start,
            now,
        )?;
        Ok(())
    }

    /// Autocompletes avatar names via `AvatarPickerRequest`. The reply arrives as
    /// [`Event::AvatarPickerReply`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn avatar_picker_request(
        &mut self,
        query_id: QueryId,
        name: &str,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_avatar_picker_request(query_id.get(), name, now)?;
        Ok(())
    }

    /// Looks up an agent's or group's land holdings via `PlacesQuery` (the
    /// land-holdings panels, distinct from the directory search). The reply
    /// arrives as [`Event::PlacesReply`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    #[expect(clippy::too_many_arguments, reason = "mirrors the wire query block")]
    pub fn places_query(
        &mut self,
        query_id: QueryId,
        transaction_id: TransactionId,
        query_text: &str,
        flags: DirFindFlags,
        category: ParcelCategory,
        sim_name: &str,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_places_query(
            query_id.get(),
            transaction_id.get(),
            query_text,
            flags,
            category,
            sim_name,
            now,
        )?;
        Ok(())
    }

    /// Requests the full detail of an in-world event via `EventInfoRequest`,
    /// using the `event_id` from an events [`Event::DirEventsReply`] (or the
    /// events directory). The reply arrives as [`Event::EventInfoReply`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn event_info_request(&mut self, event_id: EventId, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_event_info_request(event_id, now)?;
        Ok(())
    }

    /// Subscribes to a reminder for an in-world event via
    /// `EventNotificationAddRequest`. There is no direct reply.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn event_notification_add_request(
        &mut self,
        event_id: EventId,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_event_notification_add_request(event_id, now)?;
        Ok(())
    }

    /// Cancels a previously-added event reminder via
    /// `EventNotificationRemoveRequest`. There is no direct reply.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn event_notification_remove_request(
        &mut self,
        event_id: EventId,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_event_notification_remove_request(event_id, now)?;
        Ok(())
    }

    /// Buys one or more in-world objects offered for sale via `ObjectBuy`. The
    /// sale type and price in each [`ObjectBuyItem`] must match what the object
    /// advertises (see [`Session::request_object_properties_family`]); a derezed
    /// purchase is placed in `category_id`.
    ///
    /// The local ids are valid on one region's circuit: `scope`, or the root
    /// circuit (the agent's region) when `None`. The reference sends a purchase
    /// to the region the object is in (`LLSelectMgr::sendBuy`), which need not
    /// be the agent's.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet,
    /// [`Error::UnknownCircuit`] if `scope` names a circuit the session does
    /// not hold, or [`Error::Wire`] if the request fails to encode.
    pub fn buy_object(
        &mut self,
        scope: Option<CircuitId>,
        group_id: GroupKey,
        category_id: Uuid,
        objects: &[ObjectBuyItem],
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = match scope {
            Some(scope) => self.circuit_for_scope(scope)?,
            None => self.circuit.as_mut().ok_or(Error::NoCircuit)?,
        };
        circuit.send_object_buy(group_id, category_id, objects, now)?;
        Ok(())
    }

    /// Buys a single item out of an object's contents via `BuyObjectInventory`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn buy_object_inventory(
        &mut self,
        object_id: ObjectKey,
        item_id: InventoryKey,
        folder_id: InventoryFolderKey,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_object(object_id)?;
        circuit.send_buy_object_inventory(object_id, item_id.uuid(), folder_id.uuid(), now)?;
        Ok(())
    }

    /// Requests an object's pay-button layout via `RequestPayPrice`. The reply
    /// arrives as [`Event::PayPriceReply`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_pay_price(&mut self, object_id: ObjectKey, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit_for_object(object_id)?;
        circuit.send_request_pay_price(object_id, now)?;
        Ok(())
    }

    /// Requests an object's condensed broadcast properties via
    /// `RequestObjectPropertiesFamily`. The reply arrives as
    /// [`Event::ObjectPropertiesFamily`]. Unlike
    /// [`Session::request_object_properties`] this needs no prior selection.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_object_properties_family(
        &mut self,
        request_flags: u32,
        object_id: ObjectKey,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_object(object_id)?;
        circuit.send_request_object_properties_family(request_flags, object_id, now)?;
        Ok(())
    }

    /// Begins an interactive spin (rotate) of an object via `ObjectSpinStart`;
    /// pairs with [`Session::spin_object_update`] / [`Session::spin_object_stop`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn spin_object_start(&mut self, object_id: ObjectKey, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit_for_object(object_id)?;
        circuit.send_object_spin_start(object_id, now)?;
        Ok(())
    }

    /// Updates an in-progress object spin with the latest rotation via
    /// `ObjectSpinUpdate`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn spin_object_update(
        &mut self,
        object_id: ObjectKey,
        rotation: Rotation,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_object(object_id)?;
        circuit.send_object_spin_update(object_id, rotation, now)?;
        Ok(())
    }

    /// Ends an interactive object spin via `ObjectSpinStop`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn spin_object_stop(&mut self, object_id: ObjectKey, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit_for_object(object_id)?;
        circuit.send_object_spin_stop(object_id, now)?;
        Ok(())
    }

    /// Duplicates objects, dropping the copies against the surface a ray hits,
    /// via `ObjectDuplicateOnRay`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    #[expect(
        clippy::too_many_arguments,
        clippy::fn_params_excessive_bools,
        reason = "mirrors the ObjectDuplicateOnRay wire block one-to-one"
    )]
    pub fn duplicate_objects_on_ray(
        &mut self,
        local_ids: &[ScopedObjectId],
        group_id: Option<GroupKey>,
        ray_start: Vector,
        ray_end: Vector,
        bypass_raycast: bool,
        ray_end_is_intersection: bool,
        copy_centers: bool,
        copy_rotates: bool,
        ray_target_id: Option<ObjectKey>,
        duplicate_flags: u32,
        now: Instant,
    ) -> Result<(), Error> {
        for (scope, local_ids) in self.group_by_circuit(local_ids)? {
            let circuit = self.circuit_for_scope(scope)?;
            circuit.send_object_duplicate_on_ray(
                &local_ids,
                group_id,
                ray_start.clone(),
                ray_end.clone(),
                bypass_raycast,
                ray_end_is_intersection,
                copy_centers,
                copy_rotates,
                ray_target_id,
                duplicate_flags,
                now,
            )?;
        }
        Ok(())
    }

    /// Restores an inventory item to the world at its last in-world position via
    /// `RezRestoreToWorld` (a `UDPDeprecated` message a viewer may still send).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn rez_restore_to_world(&mut self, item: &RestoreItem, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_rez_restore_to_world(item, now)?;
        Ok(())
    }

    /// Rezzes an object embedded in a notecard asset via `RezObjectFromNotecard`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn rez_object_from_notecard(
        &mut self,
        rez: &NotecardRez,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_rez_object_from_notecard(rez, now)?;
        Ok(())
    }

    /// Rezzes the inventory item `params.item` into the world as a new object via
    /// `RezObject`. The ray fields of `params` place the object exactly as
    /// [`Session::rez_object`] (the new-prim `ObjectAdd` path) does; the new
    /// object arrives as an [`Event::ObjectAdded`]. To rez objects embedded in a
    /// notecard instead, use [`Session::rez_object_from_notecard`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn rez_object_from_inventory(
        &mut self,
        params: &RezObjectParams,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_rez_object(params, now)?;
        Ok(())
    }

    /// Drops the script inventory item `params.item` into the task inventory of
    /// the in-world object `target` via `RezScript`, optionally rezzed already
    /// running ([`RezScriptParams::enabled`]).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn rez_script(
        &mut self,
        target: ScopedObjectId,
        params: &RezScriptParams,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(target.circuit)?;
        circuit.send_rez_script(target.id, params, now)?;
        Ok(())
    }

    /// Revokes the named LSL script `permissions` previously granted to the
    /// object `object_id` via `RevokePermissions` (the inverse of
    /// [`Session::answer_script_permissions`]). Passing
    /// [`ScriptPermissions::default`] (an empty set) revokes nothing; a full set
    /// revokes every previously granted permission.
    ///
    /// The full requested bitfield goes on the wire, but the mirror only follows
    /// what the simulator actually honours for this message: the animation bits
    /// (`TRIGGER_ANIMATION` / `OVERRIDE_ANIMATIONS`). Those bits are cleared from
    /// every grant on `object_id` (object-scoped, so possibly several scripts);
    /// a grant left empty is removed. The other bits (e.g. `TELEPORT`) the
    /// simulator keeps enforcing, so the conservative mirror leaves them; control
    /// grants are released via [`Session::release_script_controls`], not here.
    ///
    /// Naming the **current region's id** instead of an object revokes from every
    /// script in the region, the agent's own attachments included — the
    /// reference viewer's *Stop Avatar Animations & Revoke Permissions*
    /// (`LLAgent::sendRevokePermissions` with the region id; OpenSim's
    /// `ScenePresence.HandleRevokePermissions` walks every object group in the
    /// scene). The mirror then clears the honoured bits from every grant it
    /// holds on the root circuit, from its attachments, and from the in-world
    /// grants it could not place on a circuit; a grant held in a neighbour
    /// region keeps them.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn revoke_script_permissions(
        &mut self,
        object_id: ObjectKey,
        permissions: ScriptPermissions,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_revoke_permissions(object_id, permissions, now)?;
        let root = circuit.id;
        let region_wide = self
            .world
            .region_id(root)
            .is_some_and(|region_id| !region_id.is_nil() && region_id == object_id.uuid());
        // Mirror only the bits the simulator honours for `RevokePermissions`.
        let honoured = permissions.0
            & (ScriptPermissions::TRIGGER_ANIMATION | ScriptPermissions::OVERRIDE_ANIMATIONS);
        if honoured != 0 {
            self.script_grants.retain(|holder, grant| {
                // Only a grant the revoke reaches loses the honoured bits: one on
                // this object, or for a region-wide revoke one in this region.
                // Denials and the grants it does not reach are untouched. A grant
                // emptied by the revoke is dropped (a denial is always kept).
                let reached = if region_wide {
                    matches!(grant.kind, HolderKind::Attachment)
                        || grant.circuit.is_none_or(|circuit| circuit == root)
                } else {
                    holder.task_id == object_id
                };
                if let GrantStatus::Granted(ref mut granted) = grant.status {
                    if reached {
                        granted.0 &= !honoured;
                    }
                    return granted.0 != 0;
                }
                true
            });
        }
        Ok(())
    }

    /// Detaches the worn attachment whose inventory item is `item_id` back into
    /// inventory via `DetachAttachmentIntoInv`. Unlike [`Session::detach_objects`]
    /// this names the inventory item, not the rezzed object's region-local id, so
    /// it works without first having seen the object rez.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn detach_attachment_into_inventory(
        &mut self,
        item_id: InventoryKey,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_detach_attachment_into_inv(item_id, now)?;
        Ok(())
    }

    /// Requests the task (object) inventory listing of the in-world object
    /// `target` via `RequestTaskInventory`. The simulator answers with a
    /// `ReplyTaskInventory`, surfaced as
    /// [`Event::TaskInventoryReply`](crate::Event::TaskInventoryReply); the full
    /// contents are then downloaded over the Xfer path named by its `filename`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::UnknownCircuit`] if `target`'s circuit has gone away, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_task_inventory(
        &mut self,
        target: ScopedObjectId,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(target.circuit)?;
        circuit.send_request_task_inventory(target.id, now)?;
        Ok(())
    }

    /// Requests and *reads* the task (object) inventory of `target`: sends the
    /// same `RequestTaskInventory` as
    /// [`request_task_inventory`](Self::request_task_inventory), but then follows
    /// the `ReplyTaskInventory` to its `Xfer` file, downloads it, and parses the
    /// listing — surfacing the parsed items as
    /// [`Event::TaskInventoryContents`] (an empty list when the inventory is
    /// empty). The lower-level [`Event::TaskInventoryReply`] is still emitted
    /// first, so a caller that only wants the serial can ignore the contents.
    ///
    /// The reply is correlated to `target` by the object's full id, resolved
    /// from the object cache at request time; if the object is not yet cached
    /// the fetch falls back to matching the next otherwise-unclaimed reply, which
    /// cannot disambiguate concurrent uncached fetches.
    ///
    /// `held_serial` is the serial of the listing the caller already holds. A
    /// reply stating the same serial is surfaced as
    /// [`Event::TaskInventoryUnchanged`] and its file is not downloaded. It
    /// is honoured only for an object the cache holds.
    ///
    /// This is the UDP road. A runtime takes the `RequestTaskInventory`
    /// capability instead where the region grants it.
    ///
    /// # Errors
    ///
    /// Returns [`Error::UnknownCircuit`] if `target`'s circuit has gone away, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn fetch_task_inventory(
        &mut self,
        target: ScopedObjectId,
        held_serial: Option<i16>,
        now: Instant,
    ) -> Result<(), Error> {
        match self.resolve_object_key(target) {
            Some(task) => {
                let _previous = self.transfers.pending_task_inventory.insert(task, now);
                match held_serial {
                    Some(serial) => {
                        let _previous = self.transfers.held_task_serials.insert(task, serial);
                    }
                    None => {
                        let _previous = self.transfers.held_task_serials.remove(&task);
                    }
                }
            }
            None => self
                .transfers
                .pending_task_inventory_unresolved
                .push_back(now),
        }
        let circuit = self.circuit_for_scope(target.circuit)?;
        circuit.send_request_task_inventory(target.id, now)?;
        Ok(())
    }

    /// Resolves a [`ScopedObjectId`] to the cached object's full [`ObjectKey`],
    /// or `None` when that object is not (yet) in the scene-graph cache.
    ///
    /// A runtime asks before a
    /// [`Command::FetchTaskInventory`](crate::Command::FetchTaskInventory):
    /// the `RequestTaskInventory` capability names a prim by its full id, so
    /// a prim the cache does not hold is read over UDP, which names it by its
    /// local one.
    #[must_use]
    pub fn resolve_object_key(&self, target: ScopedObjectId) -> Option<ObjectKey> {
        self.world.object(target).map(|object| object.full_id)
    }

    /// Writes the inventory item `item` into the task inventory of the in-world
    /// object `target` via `UpdateTaskInventory`, adding a new item or replacing
    /// the existing one the simulator matches by `key` (item id vs. asset id).
    ///
    /// # Errors
    ///
    /// Returns [`Error::UnknownCircuit`] if `target`'s circuit has gone away, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn update_task_inventory(
        &mut self,
        target: ScopedObjectId,
        key: TaskInventoryKey,
        item: &RestoreItem,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(target.circuit)?;
        circuit.send_update_task_inventory(target.id, key, item, now)?;
        Ok(())
    }

    /// Moves the task inventory item `item_id` out of the in-world object
    /// `target` into the agent inventory folder `folder_id` via
    /// `MoveTaskInventory`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::UnknownCircuit`] if `target`'s circuit has gone away, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn move_task_inventory(
        &mut self,
        target: ScopedObjectId,
        folder_id: InventoryFolderKey,
        item_id: InventoryKey,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(target.circuit)?;
        circuit.send_move_task_inventory(target.id, folder_id, item_id, now)?;
        Ok(())
    }

    /// Removes the task inventory item `item_id` from the in-world object
    /// `target` via `RemoveTaskInventory`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::UnknownCircuit`] if `target`'s circuit has gone away, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn remove_task_inventory(
        &mut self,
        target: ScopedObjectId,
        item_id: InventoryKey,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(target.circuit)?;
        circuit.send_remove_task_inventory(target.id, item_id, now)?;
        Ok(())
    }

    /// Asks whether the script `item_id` inside the task `object_id` is running
    /// via `GetScriptRunning`. The reply arrives as [`Event::ScriptRunning`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_script_running(
        &mut self,
        object_id: ObjectKey,
        item_id: InventoryKey,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_object(object_id)?;
        circuit.send_get_script_running(object_id, item_id.uuid(), now)?;
        Ok(())
    }

    /// Starts or stops the script `item_id` inside the task `object_id` via
    /// `SetScriptRunning` (`running` selects run vs. stop).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn set_script_running(
        &mut self,
        object_id: ObjectKey,
        item_id: InventoryKey,
        running: bool,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_object(object_id)?;
        circuit.send_set_script_running(object_id, item_id.uuid(), running, now)?;
        Ok(())
    }

    /// Resets the script `item_id` inside the task `object_id` to its initial
    /// state via `ScriptReset`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn reset_script(
        &mut self,
        object_id: ObjectKey,
        item_id: InventoryKey,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_object(object_id)?;
        circuit.send_script_reset(object_id, item_id.uuid(), now)?;
        Ok(())
    }

    /// Advertises the agent's own appearance to the simulator (and, through it,
    /// to other viewers) via `AgentSetAppearance`: its bounding-box `size`
    /// (metres), the packed `texture_entry` blob carrying the baked-texture ids,
    /// the `visual_params` bytes (one quantized byte per parameter, in the
    /// reference viewer's order), and the per-baked-slot `wearable_cache` hashes
    /// (`(cache id, texture slot index)`; see the [`avatar_texture`](crate::avatar_texture) constants).
    /// `serial` must strictly increase across calls (0 resets the simulator's
    /// counter).
    ///
    /// Computing the baked textures and visual parameters is the avatar-baking
    /// step (it normally requires uploading the bakes — the upload pipeline is a
    /// separate feature); this method is the wire surface that publishes an
    /// already-computed appearance.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn set_appearance(
        &mut self,
        serial: u32,
        size: Vector,
        texture_entry: &[u8],
        visual_params: &[u8],
        wearable_cache: &[(Uuid, u8)],
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_agent_set_appearance(
            serial,
            size,
            texture_entry,
            visual_params,
            wearable_cache,
            now,
        )?;
        Ok(())
    }

    /// Starts and/or stops several of the agent's own animations at once via
    /// `AgentAnimation`. Each `(anim_id, start)` pair starts the animation when
    /// `start` is `true` and stops it when `false`. `anim_id` is a built-in
    /// animation UUID or an uploaded animation asset id. Other viewers observe
    /// the result as an [`Event::AvatarAnimation`] for this agent.
    ///
    /// For a single animation prefer the
    /// [`play_animation`](Session::play_animation) /
    /// [`stop_animation`](Session::stop_animation) convenience wrappers.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn set_animations(
        &mut self,
        animations: &[(AnimationKey, bool)],
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        let wire: Vec<(Uuid, bool)> = animations
            .iter()
            .map(|(anim_id, start)| (anim_id.uuid(), *start))
            .collect();
        circuit.send_agent_animation(&wire, now)?;
        Ok(())
    }

    /// Starts one of the agent's own animations via `AgentAnimation`. `anim_id`
    /// is a built-in animation UUID or an uploaded animation asset id. Convenience
    /// for [`set_animations`](Session::set_animations) with a single starting
    /// animation.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn play_animation(&mut self, anim_id: AnimationKey, now: Instant) -> Result<(), Error> {
        self.set_animations(&[(anim_id, true)], now)
    }

    /// Stops one of the agent's own animations via `AgentAnimation`. Convenience
    /// for [`set_animations`](Session::set_animations) with a single stopping
    /// animation.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn stop_animation(&mut self, anim_id: AnimationKey, now: Instant) -> Result<(), Error> {
        self.set_animations(&[(anim_id, false)], now)
    }

    /// Queries the simulator's baked-texture cache via `AgentCachedTexture`: for
    /// each queried slot (`(cache id, texture slot index)`; see the
    /// [`avatar_texture`](crate::avatar_texture) constants) the simulator reports whether it already has
    /// a matching bake, in an [`Event::CachedTextureResponse`]. A viewer uses
    /// this before baking to skip re-uploading textures the grid already has.
    /// `serial` is echoed back in the reply.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_cached_textures(
        &mut self,
        serial: i32,
        slots: &[(Uuid, u8)],
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_agent_cached_texture(serial, slots, now)?;
        Ok(())
    }

    /// The agent's own id, once login has established the circuit. Useful as the
    /// `owner_id` for inventory fetches and for recognising the client's own
    /// messages.
    #[must_use]
    pub fn agent_id(&self) -> Option<AgentKey> {
        self.circuit.as_ref().map(|circuit| circuit.agent_id)
    }

    /// Build the economy helper request for `call`: its XML-RPC body with the
    /// agent and secure session ids and the login's viewer version, and what
    /// the runtime needs to find the helper (the current region's
    /// `currency-base-uri`, the login URI).
    ///
    /// # Errors
    ///
    /// [`EconomyRequestError::NotLoggedIn`](crate::EconomyRequestError::NotLoggedIn)
    /// before login has established the circuit.
    pub fn economy_request(
        &self,
        call: &crate::EconomyCall,
    ) -> Result<crate::EconomyHttpRequest, crate::EconomyRequestError> {
        let agent = self
            .agent_id()
            .ok_or(crate::EconomyRequestError::NotLoggedIn)?;
        if self.secure_session_id.is_nil() {
            return Err(crate::EconomyRequestError::NotLoggedIn);
        }
        let viewer =
            crate::viewer_version_info(&self.login.request.channel, &self.login.request.version);
        Ok(crate::EconomyHttpRequest {
            kind: call.kind(),
            region_helper: self.region_currency_base.clone(),
            login_uri: self.login.login_uri.clone(),
            body: crate::economy_request_body(call, agent.uuid(), self.secure_session_id, &viewer),
            user_agent: self.login.request.user_agent(),
        })
    }

    /// The agent's legacy name (`"First Last"`) from the login request — the same
    /// `FromAgentName` carried by outgoing instant messages. Available before the
    /// circuit is up (it comes from the login parameters), so a runtime can derive
    /// its per-account chat-log directory and label its own outbound lines without
    /// waiting on a server round-trip.
    #[must_use]
    pub fn agent_legacy_name(&self) -> String {
        self.agent_name()
    }

    /// The session id, once login has established the circuit. The companion to
    /// [`Session::agent_id`] for a driver that wants to symbolize the session in
    /// its logs.
    #[must_use]
    pub const fn session_id(&self) -> Option<Uuid> {
        match self.circuit.as_ref() {
            Some(circuit) => Some(circuit.session_id),
            None => None,
        }
    }

    /// The circuit code, once login has established the circuit. The companion to
    /// [`Session::agent_id`] for a driver that wants to symbolize the circuit in
    /// its logs.
    #[must_use]
    pub const fn circuit_code(&self) -> Option<CircuitCode> {
        match self.circuit.as_ref() {
            Some(circuit) => Some(circuit.code),
            None => None,
        }
    }

    /// The agent's inventory root ("My Inventory") folder id, from the login
    /// response, or `None` if the grid did not provide it. Use it as the starting
    /// point for [`Session::request_folder_contents`].
    #[must_use]
    pub const fn inventory_root(&self) -> Option<InventoryFolderKey> {
        self.inventory.agent_root()
    }

    /// The shared Library root folder id, from the login response, or `None` if
    /// the grid did not provide it. The read-only Library tree hangs off this
    /// root (held under [`InventoryOwner::Library`]); see also
    /// [`Session::login_account`].
    #[must_use]
    pub const fn library_root(&self) -> Option<InventoryFolderKey> {
        self.inventory.library_root()
    }

    /// The shared Library owner id, from the login response, or `None` if the grid
    /// did not provide it. Library folder fetches are addressed to this owner (over
    /// [`CAP_FETCH_LIBRARY`](crate::CAP_FETCH_LIBRARY) on Second Life, or the UDP
    /// `FetchInventoryDescendents` path on OpenSim) rather than the agent id; the
    /// same id is also reachable via [`Session::login_account`].
    #[must_use]
    pub const fn library_owner(&self) -> Option<OwnerKey> {
        self.inventory.library_owner()
    }

    /// Account-level facts from the login response (home, start look-at, maturity
    /// ratings, group limit, and the shared Library roots), or `None` before
    /// login. The same data is also emitted once as [`Event::Account`].
    #[must_use]
    pub const fn login_account(&self) -> Option<&LoginAccount> {
        self.login_account.as_ref()
    }

    /// The whole parsed login response, or `None` before login: every section
    /// the grid sent — gestures, login flags, the category lists, the UI
    /// config, … — including the ones the session does not act on. Its
    /// identifiers (session ids, circuit code) are this session's own.
    #[must_use]
    pub fn login_success(&self) -> Option<&sl_wire::LoginSuccess> {
        self.login_success.as_deref()
    }

    /// Which tree — the agent's own inventory ([`InventoryOwner::Agent`]) or the
    /// shared Library ([`InventoryOwner::Library`]) — the held model files the
    /// item `item_id` in, or `None` if the item, or the folder it names, is not
    /// in the model.
    #[must_use]
    pub fn inventory_item_owner(&self, item_id: InventoryKey) -> Option<InventoryOwner> {
        let item = self.inventory.item(item_id)?;
        self.inventory.folder_owner(item.folder_id)
    }

    /// Splits a per-item fetch of `items` into one [`ItemFetchRequest`] per
    /// tree, in the order agent then Library, leaving out a tree none of the
    /// items belongs to (so an empty `items` yields no request at all).
    ///
    /// An item the held model files in the Library is fetched from the Library,
    /// addressed to the Library owner; every other item — including one the
    /// model does not hold yet, which is the usual reason to fetch it — from the
    /// agent's tree, addressed to the agent. That is the reference's
    /// `fetchItemsFromServer` split, which goes by the item's owner. A Library
    /// item while the login named no Library owner stays with the agent's
    /// request, since there is no one else to address it to.
    ///
    /// The runtime POSTs each request's [`body`](ItemFetchRequest::body) to its
    /// [`capability`](ItemFetchRequest::capability) where the region grants it
    /// and feeds the reply to [`Session::handle_caps_event`] under the same
    /// name, which merges the items and surfaces them as an
    /// [`Event::InventoryBulkUpdate`]. Where the region does not grant it, the
    /// runtime sends the same request over UDP with
    /// [`Session::request_inventory_items`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] before login, when there is no agent id to
    /// address the request with.
    pub fn item_fetch_requests(
        &self,
        items: &[InventoryKey],
    ) -> Result<Vec<ItemFetchRequest>, Error> {
        let agent_id = self.agent_id().ok_or(Error::NoCircuit)?.uuid();
        let library_owner = self.inventory.library_owner().map(|owner| owner.uuid());
        let mut agent = Vec::new();
        let mut library = Vec::new();
        for &item_id in items {
            match (self.inventory_item_owner(item_id), library_owner) {
                (Some(InventoryOwner::Library), Some(owner_id)) => {
                    library.push(sl_wire::FetchItemRef { owner_id, item_id });
                }
                _ => agent.push(sl_wire::FetchItemRef {
                    owner_id: agent_id,
                    item_id,
                }),
            }
        }
        Ok([
            (InventoryOwner::Agent, agent),
            (InventoryOwner::Library, library),
        ]
        .into_iter()
        .filter(|(_, items)| !items.is_empty())
        .map(|(tree, items)| ItemFetchRequest {
            tree,
            agent_id,
            items,
        })
        .collect())
    }

    /// Sends `request` as the legacy UDP `FetchInventory`, the per-item fetch
    /// of a region that grants neither `FetchInventory2` nor `FetchLib2`. The
    /// region answers with a `FetchInventoryReply`, which the session merges
    /// into the tree each item's folder belongs to and surfaces as an
    /// [`Event::InventoryBulkUpdate`] — the same event the capability reply
    /// becomes. OpenSim answers it; Second Life, which always grants the
    /// capabilities, does not.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_inventory_items(
        &mut self,
        request: &ItemFetchRequest,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_fetch_inventory(&request.items, now)?;
        Ok(())
    }

    /// Requests the contents (sub-folders and items) of the inventory folder
    /// `folder_id` via `FetchInventoryDescendents`. The reply arrives as
    /// [`Event::InventoryDescendents`]. The folder structure as a whole is also
    /// available upfront from [`Event::InventorySkeleton`] (login).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_folder_contents(
        &mut self,
        folder_id: InventoryFolderKey,
        now: Instant,
    ) -> Result<(), Error> {
        // A Library folder is fetched with the Library owner id; the agent's own
        // folders with the agent id (the circuit default).
        let owner_id = match self.inventory.folder_owner(folder_id) {
            Some(InventoryOwner::Library) => {
                self.inventory.library_owner().map(|owner| owner.uuid())
            }
            _ => None,
        };
        {
            let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
            let owner_id = owner_id.unwrap_or_else(|| circuit.agent_id.uuid());
            circuit.send_fetch_inventory_descendents(folder_id.uuid(), owner_id, now)?;
        }
        // Track the in-flight request in the model so the background scheduler
        // does not re-pick this folder and the completion query reflects it, and
        // arm its stall deadline so a lost reply frees the slot again.
        self.inventory.mark_folder_fetching(folder_id, now);
        Ok(())
    }

    /// The next batch of folders the background crawler should fetch — a
    /// breadth-first sweep over [`Unknown`](FolderState::Unknown) folders bounded
    /// by `max_in_flight` (minus those already in flight), flipping each returned
    /// folder to [`Fetching`](FolderState::Fetching). Returns an **empty** batch
    /// when the background inventory crawl is disabled (the default — see
    /// [`Session::set_background_inventory_fetch`]), so a consumer that never reads
    /// inventory pays nothing.
    ///
    /// The runtime shell POSTs a `FetchInventoryDescendents2` for each returned
    /// folder ([`INVENTORY_FETCH_MAX_IN_FLIGHT`](crate::INVENTORY_FETCH_MAX_IN_FLIGHT)
    /// is the conventional bound); the reply folds in and flips the folder
    /// [`Loaded`](FolderState::Loaded), seeding its children `Unknown` for the next
    /// sweep. The explicit pulls ([`Session::request_folder_contents`],
    /// [`Command::FetchInventoryFolders`](crate::Command::FetchInventoryFolders))
    /// work regardless of the flag.
    ///
    /// `now` arms each issued folder's stall deadline
    /// ([`INVENTORY_FETCH_TIMEOUT`](crate::INVENTORY_FETCH_TIMEOUT)): a reply
    /// that never lands releases its in-flight slot on the session's timed loop
    /// ([`Session::handle_timeout`]) instead of pinning the budget at zero and
    /// deadlocking the crawl.
    pub fn next_inventory_fetch_batch(
        &mut self,
        max_in_flight: usize,
        now: Instant,
    ) -> Vec<InventoryFolderKey> {
        if !self.background_inventory_fetch {
            return Vec::new();
        }
        self.inventory.next_fetch_batch(max_in_flight, now)
    }

    /// Enables or disables the automatic background inventory crawl (default
    /// **disabled**). While disabled, [`Session::next_inventory_fetch_batch`]
    /// returns empty and nothing auto-enqueues, so a consumer that ignores
    /// inventory issues no folder fetches. The explicit pull paths
    /// ([`Session::request_folder_contents`],
    /// [`Command::FetchInventoryFolders`](crate::Command::FetchInventoryFolders))
    /// stay available either way.
    pub const fn set_background_inventory_fetch(&mut self, enabled: bool) {
        self.background_inventory_fetch = enabled;
    }

    /// Whether the automatic background inventory crawl is enabled (see
    /// [`Session::set_background_inventory_fetch`]).
    #[must_use]
    pub const fn background_inventory_fetch(&self) -> bool {
        self.background_inventory_fetch
    }

    /// The group / conference sessions whose server-side chat backlog should be
    /// fetched now — every `Joined` group / conference session not yet swept,
    /// each flipped to `Requested` so it is returned exactly once per login.
    /// Returns an **empty** batch while the auto-fetch is disabled
    /// ([`Session::set_fetch_server_chat_history`], default **enabled**).
    ///
    /// The runtime shell calls this once per loop iteration **only while the
    /// `ChatSessionRequest` capability is known** (the defer-until-cap
    /// convention, exactly like the inventory crawl) and POSTs a
    /// [`CHAT_SESSION_FETCH_HISTORY`](crate::CHAT_SESSION_FETCH_HISTORY) for
    /// each returned kind; the reply folds in via [`Session::handle_caps_event`]
    /// and surfaces as [`Event::SessionServerHistory`]. On a grid without the
    /// capability (stock OpenSim) the runtime never calls this, so nothing is
    /// ever marked `Requested` there. `Direct` sessions never schedule (the
    /// reference fetches no 1:1 backlog), nor do still-`Invited` sessions, nor
    /// a conference **this client started** — it has no backlog by
    /// construction ([`Session::open_conference`]) — nor a session this client
    /// opened by starting it or sending into it until the grid's
    /// `ChatterBoxSessionStartReply` to its own start succeeds, as the reference
    /// fetches only then or for a session an inbound message opens (asked
    /// earlier, Second Life answers `403` "You cannot join chat").
    pub fn next_server_history_fetches(&mut self) -> Vec<ChatSessionKind> {
        if !self.fetch_server_chat_history.is_enabled() {
            return Vec::new();
        }
        self.chat_sessions
            .iter_mut()
            .filter(|(kind, chat_session)| {
                !matches!(kind, ChatSessionKind::Direct { .. })
                    && matches!(chat_session.lifecycle, ChatSessionLifecycle::Joined)
                    && matches!(
                        chat_session.server_history_state,
                        ServerHistoryState::Unfetched
                    )
            })
            .map(|(kind, chat_session)| {
                chat_session.note_server_history(ServerHistoryState::Requested);
                *kind
            })
            .collect()
    }

    /// Starts (or stops) the `AvatarRenderInfo` cadence for the region whose
    /// capabilities just arrived: a driver calls this with whether the region
    /// granted the capability, each time it installs a region's capability map.
    /// Granted, the statement is due at once and the first report five seconds
    /// later, as the reference schedules a region it has just found; not
    /// granted (OpenSim), nothing is ever due. The application's report is
    /// kept: it was set for the avatars of the region just arrived in.
    pub fn start_avatar_render_info(&mut self, granted: bool, now: Instant) {
        self.avatar_render_info.start(granted, now);
    }

    /// Replaces the report the session sends next: the application's
    /// reckoning of each avatar in the agent's region — its complexity, and
    /// whether that is past the application's limit. As the reference does, an
    /// avatar the application has no complexity for yet is left out, and the
    /// agent's own avatar is reported like any other.
    pub fn set_avatar_render_reports(&mut self, reports: Vec<sl_wire::AvatarRenderReport>) {
        self.avatar_render_info.set_reports(reports);
    }

    /// What of `AvatarRenderInfo` is due now, advancing the timers past it:
    /// the statement every 15 seconds, the report every 60 seconds plus two
    /// for each avatar it names (Firestorm `llavatarrenderinfoaccountant.cpp`).
    /// A report with no avatar is not sent, but its timer still moves on, as
    /// the reference's does. Nothing is ever due while the region grants no
    /// `AvatarRenderInfo` ([`Self::start_avatar_render_info`]).
    pub fn next_avatar_render_info(&mut self, now: Instant) -> super::AvatarRenderInfoDue {
        self.avatar_render_info.next_due(now)
    }

    /// Marks `session`'s server-history fetch cycle `Requested` without waiting
    /// for the scheduler — the explicit
    /// [`Command::FetchSessionHistory`](crate::Command::FetchSessionHistory)
    /// path calls this when it POSTs, so a manual fetch also suppresses a later
    /// duplicate auto-fetch of the same session. A no-op for an unopened
    /// session.
    pub fn note_server_history_requested(&mut self, session: ChatSessionKind) {
        if let Some(chat_session) = self.chat_session_get_mut(session) {
            chat_session.note_server_history(ServerHistoryState::Requested);
        }
    }

    /// Enables or disables the automatic server-side chat-backlog fetch for
    /// newly joined group / conference sessions (default **enabled**, matching
    /// the reference viewer's `FetchGroupChatHistory`). While disabled,
    /// [`Session::next_server_history_fetches`] returns empty; the explicit
    /// [`Command::FetchSessionHistory`](crate::Command::FetchSessionHistory)
    /// works regardless.
    pub const fn set_fetch_server_chat_history(&mut self, enabled: bool) {
        self.fetch_server_chat_history = ServerHistoryFetch::from_enabled(enabled);
    }

    /// Whether the automatic server-side chat-backlog fetch is enabled (see
    /// [`Session::set_fetch_server_chat_history`]).
    #[must_use]
    pub const fn fetch_server_chat_history(&self) -> bool {
        self.fetch_server_chat_history.is_enabled()
    }

    /// Whether the `owner` inventory tree is fully fetched — no folder under it is
    /// [`Unknown`](FolderState::Unknown) or [`Fetching`](FolderState::Fetching).
    /// The background-crawl completion signal (vacuously true before any folder of
    /// that owner is known).
    #[must_use]
    pub fn inventory_fully_loaded(&self, owner: InventoryOwner) -> bool {
        self.inventory.fully_loaded(owner)
    }

    // ---- Inventory cache (#30) ---------------------------------------------

    /// A cached inventory folder by id, if known (from the login skeleton, a
    /// folder-contents fetch, a simulator push, or the agent's own mutations).
    #[must_use]
    pub fn inventory_folder(&self, folder_id: InventoryFolderKey) -> Option<&InventoryFolder> {
        self.inventory.folder(folder_id)
    }

    /// A cached inventory item by id, if known (from a folder-contents fetch, a
    /// simulator push, or the agent's own mutations).
    #[must_use]
    pub fn inventory_item(&self, item_id: InventoryKey) -> Option<&InventoryItem> {
        self.inventory.item(item_id)
    }

    /// All cached inventory folders whose metadata is present, in key order. A
    /// folder that is known to exist but whose metadata has not yet arrived is
    /// not yielded; query its [`Session::folder_fetch_state`] to observe it.
    pub fn inventory_folders(&self) -> impl Iterator<Item = &InventoryFolder> {
        self.inventory.folders_iter()
    }

    /// Owning [`FolderInfo`] snapshots of every cached folder in the agent's own
    /// tree — each with its resolved [`FolderType`] and fetch [`FolderState`] — in
    /// key order. The login skeleton seeds the whole agent folder structure into
    /// the held model at login, so this is populated (types and all) before any
    /// contents fetch. The `Arc`-friendly, channel-crossing counterpart of
    /// [`Session::inventory_folders`] behind the
    /// [`Command`](crate::Command)/[`Event`](crate::Event) pull-bridge (the reply
    /// to [`Command::QueryInventoryFolders`](crate::Command::QueryInventoryFolders));
    /// the read-only Library tree is excluded (query its root via
    /// [`Session::library_root`]).
    #[must_use]
    pub fn inventory_folder_infos(&self) -> Vec<FolderInfo> {
        self.inventory
            .folders_iter()
            .filter(|folder| {
                self.inventory.folder_owner(folder.folder_id) != Some(InventoryOwner::Library)
            })
            .map(|folder| {
                let state = self
                    .inventory
                    .folder_state(folder.folder_id)
                    .unwrap_or(FolderState::Unknown);
                FolderInfo::from_folder(folder, state)
            })
            .collect()
    }

    /// All cached inventory items, in key order.
    pub fn inventory_items(&self) -> impl Iterator<Item = &InventoryItem> {
        self.inventory.items_iter()
    }

    /// The cached immediate children of `folder_id` as a borrowed [`Child`]
    /// iterator — its sub-folders first (in key order), then the items directly
    /// inside it — resolved O(children) through the parent→children index. This is
    /// the zero-copy tree-walk surface (bevy reads it directly via `&Session`);
    /// the owning, `Arc`-friendly, paginated counterpart is
    /// [`Session::inventory_folder_page`]. Only as complete as the cache (fetch
    /// the folder with [`Session::request_folder_contents`], or the modern AIS3
    /// CAPS path, to populate it).
    pub fn inventory_children(
        &self,
        folder_id: InventoryFolderKey,
    ) -> impl Iterator<Item = Child<'_>> {
        self.inventory.children_iter(folder_id)
    }

    /// One page of `folder_id`'s children as owning snapshots: a window over the
    /// **combined** child sequence — its sub-folders first, then its items, in
    /// parent→children-index order — so a single page can span the folder/item
    /// boundary of one mixed folder. Returns the [`FolderInfo`] and [`ItemInfo`]
    /// snapshots in that window plus the cursor for the next page (`None` when the
    /// folder is exhausted). Pass `None` for `before` to start at the beginning,
    /// then feed each returned cursor back as the next call's `before`.
    ///
    /// The owning, `Arc`-friendly counterpart of the borrowed
    /// [`Session::inventory_children`] walk — the snapshot read surface behind the
    /// [`Command`](crate::Command)/[`Event`](crate::Event) pull-bridge for the
    /// channel-based runtimes (mirrors [`Session::history_page`]).
    #[must_use]
    pub fn inventory_folder_page(
        &self,
        folder_id: InventoryFolderKey,
        before: Option<InventoryCursor>,
        limit: usize,
    ) -> (Vec<FolderInfo>, Vec<ItemInfo>, Option<InventoryCursor>) {
        let (folders, items) = self.inventory.children(folder_id);
        let total = folders.len().saturating_add(items.len());
        let start = before.map_or(0, InventoryCursor::consumed);
        let mut folder_infos = Vec::new();
        let mut item_infos = Vec::new();
        let combined = folders
            .iter()
            .copied()
            .map(Child::Folder)
            .chain(items.iter().copied().map(Child::Item));
        for child in combined.skip(start).take(limit) {
            match child {
                Child::Folder(folder) => {
                    let state = self
                        .inventory
                        .folder_state(folder.folder_id)
                        .unwrap_or(FolderState::Unknown);
                    folder_infos.push(FolderInfo::from_folder(folder, state));
                }
                Child::Item(item) => item_infos.push(ItemInfo::from_item(item)),
            }
        }
        let consumed = folder_infos.len().saturating_add(item_infos.len());
        let next_pos = start.saturating_add(consumed);
        let next = (next_pos < total).then(|| InventoryCursor::new(next_pos));
        (folder_infos, item_infos, next)
    }

    /// The contents [`FolderState`] of `folder_id` (`Unknown` / `Fetching` /
    /// `Loaded { version }` / `Failed`), or `None` if the folder is not in the
    /// model. A skeleton folder is `Unknown` until its contents are fetched in
    /// their own right; a descendents reply for the folder flips it to `Loaded`,
    /// and a fetch that stalls past its retry budget leaves it `Failed`.
    #[must_use]
    pub fn folder_fetch_state(&self, folder_id: InventoryFolderKey) -> Option<FolderState> {
        self.inventory.folder_state(folder_id)
    }

    /// Marks `folder_id` as having a contents fetch in flight, flipping it to
    /// [`Fetching`](FolderState::Fetching) so the background crawl scheduler does
    /// not also pick it and [`Session::folder_fetch_state`] reflects the pending
    /// request. The UDP [`Session::request_folder_contents`] does this
    /// internally; a runtime that instead issues the fetch over the modern CAPS
    /// path (`FetchInventoryDescendents2` / `FetchLibDescendents2`, which Second
    /// Life requires) calls this so the in-flight bookkeeping matches either way.
    ///
    /// `now` arms the request's stall deadline
    /// ([`INVENTORY_FETCH_TIMEOUT`](crate::INVENTORY_FETCH_TIMEOUT)), so a reply
    /// that never arrives returns the folder to `Unknown` rather than holding an
    /// in-flight slot for the session's life. A folder the crawl had given up on
    /// ([`Failed`](FolderState::Failed)) gets a fresh retry budget — this path is
    /// caller-driven, so it is a new decision to fetch.
    pub fn mark_folder_fetching(&mut self, folder_id: InventoryFolderKey, now: Instant) {
        self.inventory.mark_folder_fetching(folder_id, now);
    }

    /// Which tree — the agent's own inventory ([`InventoryOwner::Agent`]) or the
    /// read-only shared Library ([`InventoryOwner::Library`]) — the known folder
    /// `folder_id` belongs to, or `None` if it is not in the model.
    #[must_use]
    pub fn inventory_owner(&self, folder_id: InventoryFolderKey) -> Option<InventoryOwner> {
        self.inventory.folder_owner(folder_id)
    }

    // ---- Inventory disk cache (sans-I/O core) -------------------------------

    /// Serialises the cacheable snapshot of one tree (`owner`) to the un-gzipped
    /// disk-cache bytes: a 4-byte big-endian version header
    /// ([`INVENTORY_CACHE_VERSION`](crate::INVENTORY_CACHE_VERSION), matching
    /// Firestorm) followed by a binary-LLSD `{ categories, items }` map. Only
    /// fully-fetched ([`Loaded`](FolderState::Loaded)) folders and the items in
    /// them are written. The runtime shell gzips the result and writes it to
    /// `<agent-uuid>.inv.llsd.gz` (or `.lib.inv.llsd.gz` for
    /// [`InventoryOwner::Library`]).
    ///
    /// # Errors
    ///
    /// Returns [`Error::Wire`] if an item fails to serialise.
    pub fn inventory_cache_bytes(&self, owner: InventoryOwner) -> Result<Vec<u8>, Error> {
        Ok(super::inventory_cache::inventory_to_cache_bytes(
            &self.inventory,
            owner,
        )?)
    }

    /// Loads a disk cache (the un-gzipped bytes the runtime shell read back) into
    /// the held model under `owner`, **before** the login skeleton arrives: every
    /// cached folder lands [`Loaded`](FolderState::Loaded) at its stored version,
    /// to be confirmed or invalidated by the later
    /// [`Session::merge_inventory_skeleton`]. Returns `true` if a version-valid
    /// cache was loaded, `false` if the bytes were cold (wrong/short version
    /// header) and nothing was loaded — in which case the skeleton merge will
    /// refetch the whole tree.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Wire`] if a version-valid payload is not decodable binary
    /// LLSD.
    pub fn load_inventory_cache(
        &mut self,
        owner: InventoryOwner,
        bytes: &[u8],
    ) -> Result<bool, Error> {
        match super::inventory_cache::inventory_from_cache_bytes(bytes)
            .map_err(sl_wire::WireError::from)?
        {
            Some(cached) => {
                super::inventory_cache::load_cached_into(&mut self.inventory, &cached, owner);
                Ok(true)
            }
            None => Ok(false),
        }
    }

    /// Reconciles the held `owner` tree against the authoritative login skeleton,
    /// returning the folders that still need a contents fetch (the initial
    /// background-fetch queue). Run once per owner after
    /// [`Session::load_inventory_cache`]: a cached folder whose version matches the
    /// skeleton keeps its loaded contents; a mismatch, a skeleton-only folder, or
    /// a server-deleted folder is invalidated (its stale cached contents dropped),
    /// mirroring Firestorm's `loadSkeleton`.
    pub fn merge_inventory_skeleton(
        &mut self,
        owner: InventoryOwner,
        skeleton: &[InventoryFolder],
    ) -> Vec<InventoryFolderKey> {
        self.inventory.merge_skeleton(skeleton, owner)
    }

    /// Whether the held inventory model has cacheable changes since the last
    /// [`Session::clear_inventory_dirty`] — set by every fold/mutation that can
    /// alter the cacheable snapshot. The runtime cache shell's optional
    /// dirty/idle save checks this to skip a no-op rewrite (the cache is
    /// otherwise written only at logout, mirroring Firestorm's shutdown-only
    /// save).
    #[must_use]
    pub const fn inventory_dirty(&self) -> bool {
        self.inventory.is_dirty()
    }

    /// Clears the inventory dirty flag, called by the runtime cache shell once it
    /// has persisted the cache (or right after the post-login load+merge, to reset
    /// the baseline so the first idle tick does not re-save an unchanged model).
    pub const fn clear_inventory_dirty(&mut self) {
        self.inventory.clear_dirty();
    }

    /// Inserts/updates a folder in the held model (agent tree), maintaining the
    /// index and fetch state. A version of `0` (as carried by a descendents
    /// reply's sub-folders, which omit it) does not clobber a known version from
    /// the login skeleton.
    fn cache_inventory_folder(&mut self, folder: InventoryFolder) {
        self.inventory.cache_folder(folder, InventoryOwner::Agent);
    }

    /// Merges a batch of folders and items into the held model under `owner` (from
    /// a descendents fetch or a simulator push). The agent's own mutations and
    /// bulk updates fold under [`InventoryOwner::Agent`]; a descendents reply folds
    /// under the tree its target folder belongs to (so a Library fetch stays in the
    /// Library tree).
    fn cache_inventory(
        &mut self,
        folders: &[InventoryFolder],
        items: &[InventoryItem],
        owner: InventoryOwner,
    ) {
        for folder in folders {
            self.inventory.cache_folder(folder.clone(), owner);
        }
        for item in items {
            self.inventory.cache_item(item.clone(), owner);
        }
    }

    /// Folds one folder's descendents reply into the held model, returning
    /// whether it was taken. A reply older than what the model holds is
    /// dropped ([`Inventory::fold_descendents`]), and the caller surfaces
    /// nothing for it: a consumer that read it would put back what was removed.
    ///
    /// A folder the refusal leaves [`Unknown`](FolderState::Unknown) is
    /// fetched again by the background crawl. With the crawl off, nothing
    /// else would fetch it, and a consumer waiting on the folder would wait
    /// forever, so the session asks for it itself.
    fn fold_descendents(
        &mut self,
        reply: DescendentsReply<'_>,
        owner: InventoryOwner,
        now: Instant,
    ) -> bool {
        match self.inventory.fold_descendents(reply, owner) {
            DescendentsFold::Applied => true,
            DescendentsFold::Stale => {
                tracing::debug!(
                    folder = %reply.folder,
                    version = reply.version,
                    "dropping an inventory descendents reply older than the held folder"
                );
                if !self.background_inventory_fetch
                    && self.inventory.folder_state(reply.folder) == Some(FolderState::Unknown)
                    && let Err(error) = self.request_folder_contents(reply.folder, now)
                {
                    tracing::warn!(
                        folder = %reply.folder,
                        %error,
                        "could not fetch an inventory folder again after a stale reply"
                    );
                }
                false
            }
        }
    }

    /// The tree a descendents reply for `folder_id` belongs to — the owner already
    /// recorded for that folder (seeded from the agent or Library skeleton), or
    /// [`InventoryOwner::Agent`] if the folder is somehow unknown.
    fn inventory_reply_owner(&self, folder_id: InventoryFolderKey) -> InventoryOwner {
        self.inventory
            .folder_owner(folder_id)
            .unwrap_or(InventoryOwner::Agent)
    }

    /// Drops what the grid says it removed from the held model, as the
    /// reference's `process_remove_inventory_*` handlers delete it from
    /// `gInventory`: without this an item the grid took away (a no-copy object
    /// restored to its last position, a delete made from another session)
    /// stays in every local view of inventory until its folder is fetched
    /// again. A key the model does not hold is ignored.
    fn grid_removed_inventory(&mut self, folders: &[InventoryFolderKey], items: &[InventoryKey]) {
        for item in items {
            self.inventory.remove_item(*item);
        }
        for folder in folders {
            self.inventory.remove_folder(*folder);
        }
    }

    /// Inserts/updates an item in the held model (agent tree), maintaining the
    /// index.
    fn cache_inventory_item(&mut self, item: InventoryItem) {
        self.inventory.cache_item(item, InventoryOwner::Agent);
    }

    /// Files an announced item that names no folder, as the reference's
    /// `LLInventoryModel::updateItem` does: into the agent root's system
    /// folder for its asset type (or the root), and tells the grid with a
    /// `MoveInventoryItem` (`updateParentOnServer`, no restamp). Second Life
    /// announces the item it makes for an object worn from the world this
    /// way, nil `FolderID` and all (`wear_live`, 2026-12-19); left there, the
    /// item sat in a phantom folder whose fetch AIS answers 404, and no view
    /// of the inventory ever showed it. An item that names its folder, or one
    /// announced before the agent root is known, is left as it is.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Wire`] if the move cannot be encoded.
    fn file_unplaced_item(&mut self, item: &mut InventoryItem, now: Instant) -> Result<(), Error> {
        if !item.folder_id.uuid().is_nil() {
            return Ok(());
        }
        let asset_type = crate::AssetType::from_code(i32::from(item.item_type));
        let Some(folder) = self.inventory.default_agent_folder_for(asset_type) else {
            return Ok(());
        };
        item.folder_id = folder;
        if let Some(circuit) = self.circuit.as_mut() {
            circuit.send_move_inventory_items(
                &[(item.item_id.uuid(), folder.uuid(), String::new())],
                false,
                now,
            )?;
        }
        Ok(())
    }

    /// Files the item a capability upload just **created** into the held model,
    /// as [`uploaded_inventory_item`](crate::uploaded_inventory_item) assembled
    /// it from the upload's request and completion.
    ///
    /// The upload path is the one inventory mutation the grid never announces —
    /// neither flavour pushes anything after a `NewFileAgentInventory`
    /// completion — so without this the item is on the grid and missing from
    /// every local view of inventory until something re-fetches its folder.
    /// This is the driver's hook for that: the runtime calls it as the
    /// completion comes back, before delivering
    /// [`Event::AssetUploaded`](crate::Event::AssetUploaded), so a consumer that
    /// re-reads the folder on that event sees the new item in the page.
    pub fn cache_uploaded_item(&mut self, item: InventoryItem) {
        self.cache_inventory_item(item);
    }

    /// Points a held item at the asset an **in-place save** just wrote, as the
    /// `Update*Inventory` capability's completion named it. Returns whether the
    /// item was held (an item this session has never fetched cannot be rebound).
    ///
    /// The save's sibling of [`cache_uploaded_item`](Self::cache_uploaded_item),
    /// and needed for the same reason: a grid may not say a word about it. An
    /// upload that *rewrites* an item is announced by Second Life (the legacy
    /// `UpdateCreateInventoryItem` follows the completion) and by **OpenSim not
    /// at all** — its `CapsUpdateInventoryItemAsset` stores the asset, rebinds
    /// the item server-side and returns, with the client notify commented out.
    /// So on that grid the completion is the only word there is, and a session
    /// that does not fold it in keeps an item naming **the asset the save
    /// replaced** for the rest of the login: every later read of that item —
    /// including the page a folder query is answered from — hands back the old
    /// asset, and re-opening a just-saved notecard fetches the body from before
    /// the save (on OpenSim, a fresh notecard's one-NUL-byte placeholder, which
    /// reads as an empty notecard).
    ///
    /// The runtime calls this as the completion comes back, before delivering
    /// [`Event::AssetUploaded`](crate::Event::AssetUploaded) /
    /// [`Event::ScriptUploaded`](crate::Event::ScriptUploaded), so a consumer
    /// that re-reads the folder on that event sees the new asset in the page.
    /// It is deliberately idempotent against the grid that *does* announce:
    /// Second Life's push carries the same binding and simply overwrites it.
    pub fn rebind_saved_item_asset(&mut self, item: InventoryKey, new_asset: Uuid) -> bool {
        self.inventory.rebind_item_asset(item, new_asset)
    }

    /// Allocates the next async inventory `CallbackID` (never zero).
    fn next_inventory_callback(&mut self) -> InventoryCallbackId {
        self.inventory.next_callback()
    }

    // ---- Inventory mutation over UDP (#30) ---------------------------------

    /// Creates a new inventory folder `folder_id` (a fresh, caller-chosen id)
    /// named `name` of [`FolderType`] under `parent_id`, via
    /// `CreateInventoryFolder`, returning the new folder's key for symmetry with
    /// the read accessors. The simulator sends no reply, so the folder is added to
    /// the local cache optimistically. On Second Life the modern AIS3 CAPS path
    /// (or the `CreateInventoryCategory` cap) returns a confirmed result instead.
    ///
    /// `sl-proto` is sans-IO and mints no UUIDs: the caller allocates the fresh v4
    /// `folder_id` (the protocol lets the client choose *folder* ids; the
    /// simulator allocates *item* ids and echoes a callback id). The id is
    /// validated rather than generated.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInventoryOperation`] if `folder_id` is nil or
    /// already present in the held model (which would clobber an existing folder),
    /// [`Error::NoCircuit`] if no circuit is established, or [`Error::Wire`] on an
    /// encode failure.
    pub fn create_inventory_folder(
        &mut self,
        folder_id: InventoryFolderKey,
        parent_id: InventoryFolderKey,
        folder_type: FolderType,
        name: &str,
        now: Instant,
    ) -> Result<InventoryFolderKey, Error> {
        if folder_id.uuid().is_nil() {
            return Err(Error::InvalidInventoryOperation(
                "a new inventory folder id must not be nil".into(),
            ));
        }
        if self.inventory.folder_state(folder_id).is_some() {
            return Err(Error::InvalidInventoryOperation(
                "an inventory folder with this id already exists".into(),
            ));
        }
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_create_inventory_folder(
            folder_id.uuid(),
            parent_id.uuid(),
            folder_type.to_code(),
            name,
            now,
        )?;
        let folder = InventoryFolder {
            folder_id,
            parent_id: crate::types::optional_key_from_wire(parent_id.uuid()),
            name: name.to_owned(),
            folder_type: folder_type.to_code(),
            version: 1,
        };
        self.cache_inventory_folder(folder.clone());
        // The UDP create keeps the id the caller chose.
        self.events.push_back(Event::InventoryFolderCreated {
            requested: folder_id,
            folder,
        });
        Ok(folder_id)
    }

    /// Renames / re-types / re-parents the existing folder `folder_id` via
    /// `UpdateInventoryFolder` (an all-fields overwrite). The cache is updated
    /// optimistically. To change a single attribute without risking a clobber of
    /// the others, prefer the focused [`Session::rename_inventory_folder`] /
    /// [`Session::retype_inventory_folder`] helpers.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established, or
    /// [`Error::Wire`] on an encode failure.
    pub fn update_inventory_folder(
        &mut self,
        folder_id: InventoryFolderKey,
        parent_id: InventoryFolderKey,
        folder_type: FolderType,
        name: &str,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_update_inventory_folder(
            folder_id.uuid(),
            parent_id.uuid(),
            folder_type.to_code(),
            name,
            now,
        )?;
        self.update_inventory_folder_local(folder_id, parent_id, folder_type, name);
        Ok(())
    }

    /// Applies an update of folder `folder_id` — its parent, type and name — to
    /// the cache only, for a runtime that sends the change another way (an AIS3
    /// `PATCH` on Second Life, where the reference renames a folder through
    /// AIS3).
    pub fn update_inventory_folder_local(
        &mut self,
        folder_id: InventoryFolderKey,
        parent_id: InventoryFolderKey,
        folder_type: FolderType,
        name: &str,
    ) {
        self.cache_inventory_folder(InventoryFolder {
            folder_id,
            parent_id: crate::types::optional_key_from_wire(parent_id.uuid()),
            name: name.to_owned(),
            folder_type: folder_type.to_code(),
            version: self
                .inventory
                .folder(folder_id)
                .map_or(1, |folder| folder.version),
        });
    }

    /// Renames the folder `folder_id` to `name` without touching its parent or
    /// type — a clobber-free wrapper over the all-fields
    /// [`Session::update_inventory_folder`] that reads the untouched fields from
    /// the cached folder, so a rename cannot accidentally re-parent or re-type it.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInventoryOperation`] if the folder's metadata is
    /// not in the held model (nothing to read the other fields from),
    /// [`Error::NoCircuit`] if no circuit is established, or [`Error::Wire`] on an
    /// encode failure.
    pub fn rename_inventory_folder(
        &mut self,
        folder_id: InventoryFolderKey,
        name: &str,
        now: Instant,
    ) -> Result<(), Error> {
        let parent = self.cached_folder_parent(folder_id)?;
        let folder_type = self.cached_folder_type(folder_id)?;
        self.update_inventory_folder(folder_id, parent, folder_type, name, now)
    }

    /// Re-types the folder `folder_id` to `folder_type` without touching its name
    /// or parent — the clobber-free type-only companion of
    /// [`Session::rename_inventory_folder`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInventoryOperation`] if the folder's metadata is
    /// not in the held model, [`Error::NoCircuit`] if no circuit is established,
    /// or [`Error::Wire`] on an encode failure.
    pub fn retype_inventory_folder(
        &mut self,
        folder_id: InventoryFolderKey,
        folder_type: FolderType,
        now: Instant,
    ) -> Result<(), Error> {
        let parent = self.cached_folder_parent(folder_id)?;
        let name = self
            .inventory
            .folder(folder_id)
            .map(|folder| folder.name.clone())
            .ok_or_else(|| {
                Error::InvalidInventoryOperation(
                    "the folder to re-type is not in the inventory model".into(),
                )
            })?;
        self.update_inventory_folder(folder_id, parent, folder_type, &name, now)
    }

    /// The cached parent key of `folder_id` (the inventory root's nil key for a
    /// top-level folder), or an error if the folder is not in the model.
    fn cached_folder_parent(
        &self,
        folder_id: InventoryFolderKey,
    ) -> Result<InventoryFolderKey, Error> {
        let folder = self.inventory.folder(folder_id).ok_or_else(|| {
            Error::InvalidInventoryOperation("the folder is not in the inventory model".into())
        })?;
        Ok(folder
            .parent_id
            .unwrap_or_else(|| InventoryFolderKey::from(Uuid::nil())))
    }

    /// The cached [`FolderType`] of `folder_id`, or an error if the folder is not
    /// in the model.
    fn cached_folder_type(&self, folder_id: InventoryFolderKey) -> Result<FolderType, Error> {
        let folder = self.inventory.folder(folder_id).ok_or_else(|| {
            Error::InvalidInventoryOperation("the folder is not in the inventory model".into())
        })?;
        Ok(FolderType::from_code(folder.folder_type))
    }

    /// Re-parents the folder `folder_id` under `parent_id` via
    /// `MoveInventoryFolder` (without re-timestamping its children). Use
    /// [`Session::move_inventory_folders`] to move several at once.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established, or
    /// [`Error::Wire`] on an encode failure.
    pub fn move_inventory_folder(
        &mut self,
        folder_id: InventoryFolderKey,
        parent_id: InventoryFolderKey,
        now: Instant,
    ) -> Result<(), Error> {
        self.move_inventory_folders(&[(folder_id, parent_id)], false, now)
    }

    /// Re-parents several folders in one `MoveInventoryFolder` (each a
    /// `(folder, new_parent)` pair). `stamp` asks the simulator to re-timestamp
    /// the moved children. The cache is updated optimistically.
    ///
    /// Each move is checked O(1) against the held parent→children index *before*
    /// anything is sent: the target parent must be in the model, and the move
    /// must not make a folder its own ancestor. If **any** move fails the check,
    /// none is sent and the model is left unchanged.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInventoryOperation`] if a target parent is not in
    /// the held model, or a move would form a cycle (a folder into itself or one
    /// of its descendants); [`Error::NoCircuit`] if no circuit is established; or
    /// [`Error::Wire`] on an encode failure.
    pub fn move_inventory_folders(
        &mut self,
        moves: &[(InventoryFolderKey, InventoryFolderKey)],
        stamp: bool,
        now: Instant,
    ) -> Result<(), Error> {
        self.check_folder_moves(moves)?;
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        let wire: Vec<(Uuid, Uuid)> = moves
            .iter()
            .map(|(folder_id, parent_id)| (folder_id.uuid(), parent_id.uuid()))
            .collect();
        circuit.send_move_inventory_folders(&wire, stamp, now)?;
        self.move_inventory_folders_local(moves)
    }

    /// Re-parents folders in the local inventory cache **without** any wire
    /// message — the local half of [`Self::move_inventory_folders`], which
    /// sends the UDP move on every grid (Second Life's AIS3 refuses one,
    /// `book/src/gridspec/inventory.md` § Fetching). Checked exactly as that
    /// checks, so a move it would refuse is refused here too.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInventoryOperation`] if a target parent is not in
    /// the held model, or a move would form a cycle; nothing is changed then.
    pub fn move_inventory_folders_local(
        &mut self,
        moves: &[(InventoryFolderKey, InventoryFolderKey)],
    ) -> Result<(), Error> {
        self.check_folder_moves(moves)?;
        for &(folder_id, parent_id) in moves {
            self.inventory.reparent_folder(folder_id, parent_id);
        }
        Ok(())
    }

    /// The pre-send check of a batch of folder moves: every target parent is
    /// held, and no move makes a folder its own ancestor.
    fn check_folder_moves(
        &self,
        moves: &[(InventoryFolderKey, InventoryFolderKey)],
    ) -> Result<(), Error> {
        for &(folder_id, parent_id) in moves {
            if !self.inventory.contains_folder(parent_id) {
                return Err(Error::InvalidInventoryOperation(
                    "the move target parent is not in the inventory model".into(),
                ));
            }
            if self.inventory.is_self_or_descendant(folder_id, parent_id) {
                return Err(Error::InvalidInventoryOperation(
                    "moving a folder into itself or a descendant would form a cycle".into(),
                ));
            }
        }
        Ok(())
    }

    /// Deletes folders (moved to the trash server-side) via
    /// `RemoveInventoryFolder`, dropping them and their cached descendents.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established, or
    /// [`Error::Wire`] on an encode failure.
    pub fn remove_inventory_folders(
        &mut self,
        folder_ids: &[InventoryFolderKey],
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        let wire: Vec<Uuid> = folder_ids.iter().map(InventoryFolderKey::uuid).collect();
        circuit.send_remove_inventory_folders(&wire, now)?;
        self.remove_inventory_folders_local(folder_ids);
        Ok(())
    }

    /// Drop folders and their cached descendents from the local inventory cache
    /// **without** any wire message — the local half of a deletion whose server
    /// side is an AIS3 `DELETE /category/<id>` (Second Life), mirroring
    /// [`Self::remove_inventory_folders`]. The AIS3 reply lists what it removed
    /// but carries no folder payload, so nothing else takes them out.
    pub fn remove_inventory_folders_local(&mut self, folder_ids: &[InventoryFolderKey]) {
        for folder_id in folder_ids {
            self.inventory.remove_folder(*folder_id);
        }
    }

    /// Creates a new inventory item via `CreateInventoryItem`, returning the
    /// async callback id the simulator echoes in its `UpdateCreateInventoryItem`
    /// reply ([`Event::InventoryItemCreated`]). The simulator allocates the
    /// item's id.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established, or
    /// [`Error::Wire`] on an encode failure.
    pub fn create_inventory_item(
        &mut self,
        new: &NewInventoryItem,
        now: Instant,
    ) -> Result<InventoryCallbackId, Error> {
        let callback_id = self.next_inventory_callback();
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_create_inventory_item(new, callback_id, now)?;
        Ok(callback_id)
    }

    /// Creates a new **script** inventory item via `CreateInventoryItem`,
    /// returning the async callback id echoed in the simulator's
    /// `UpdateCreateInventoryItem` reply ([`Event::InventoryItemCreated`]).
    ///
    /// The item is created empty of a client-supplied asset (nil transaction id),
    /// so **the simulator fills it with its default script body** — a compilable
    /// starter, never an empty (non-compiling) script — selecting the LSL or Lua
    /// default from `language` (carried as the item's subtype, exactly as the
    /// viewer's "New Script" does). To then replace the body with custom source
    /// and compile it, follow up with
    /// [`Command::UploadScript`](crate::Command::UploadScript) once the item id
    /// arrives. A Lua item only takes on a Lua default on a SLua-capable grid;
    /// elsewhere the simulator falls back to the LSL default.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established, or
    /// [`Error::Wire`] on an encode failure.
    pub fn create_script(
        &mut self,
        folder_id: InventoryFolderKey,
        name: &str,
        description: &str,
        next_owner_mask: Permissions,
        language: ScriptLanguage,
        now: Instant,
    ) -> Result<InventoryCallbackId, Error> {
        let callback_id = self.next_inventory_callback();
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_create_script_item(
            folder_id,
            name,
            description,
            next_owner_mask,
            language.subtype(),
            callback_id,
            now,
        )?;
        Ok(callback_id)
    }

    /// Creates an inventory **link** to an existing item or folder via
    /// `LinkInventoryItem`, returning the async callback id the simulator echoes
    /// in its `UpdateCreateInventoryItem` reply ([`Event::InventoryItemCreated`]).
    /// The simulator allocates the link item's id. A link is a lightweight
    /// pointer; removing it leaves the linked target intact.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established, or
    /// [`Error::Wire`] on an encode failure.
    pub fn link_inventory_item(
        &mut self,
        new: &NewInventoryLink,
        now: Instant,
    ) -> Result<InventoryCallbackId, Error> {
        let callback_id = self.next_inventory_callback();
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_link_inventory_item(new, callback_id, now)?;
        Ok(callback_id)
    }

    /// Rewrites an item's metadata / permissions via `UpdateInventoryItem`. A
    /// non-nil `transaction_id` binds a freshly uploaded asset to the item. The
    /// cache is updated optimistically.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established, or
    /// [`Error::Wire`] on an encode failure.
    pub fn update_inventory_item(
        &mut self,
        item: &InventoryItem,
        transaction_id: TransactionId,
        now: Instant,
    ) -> Result<(), Error> {
        let callback_id = self.next_inventory_callback();
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_update_inventory_item(item, transaction_id.get(), callback_id, now)?;
        self.update_inventory_item_local(item);
        Ok(())
    }

    /// Applies an update of `item` to the cache only, for a runtime that sends
    /// it another way (an AIS3 `PATCH` on Second Life, where the reference
    /// updates an item through AIS3).
    pub fn update_inventory_item_local(&mut self, item: &InventoryItem) {
        self.cache_inventory_item(item.clone());
    }

    /// Notes a folder create a runtime sends through AIS3 — `requested` is the
    /// id the caller asked for, which the grid will not keep — so that the
    /// answer naming the folder under `parent_id` and `name` surfaces as
    /// [`Event::InventoryFolderCreated`] with both ids.
    pub fn note_folder_create(
        &mut self,
        requested: InventoryFolderKey,
        parent_id: InventoryFolderKey,
        name: &str,
    ) {
        self.pending_folder_creates
            .push_back((requested, parent_id, name.to_owned()));
    }

    /// Answers the noted folder creates an AIS3 reply's
    /// `_created_categories` names, oldest request first, with an
    /// [`Event::InventoryFolderCreated`] each.
    fn answer_folder_creates(&mut self, body: &Llsd, folders: &[InventoryFolder]) {
        let created: Vec<Uuid> = body
            .get("_created_categories")
            .and_then(Llsd::as_array)
            .map(|ids| {
                ids.iter()
                    .filter_map(|id| match id {
                        Llsd::Uuid(id) => Some(*id),
                        Llsd::String(text) => Uuid::parse_str(text.trim()).ok(),
                        _other => None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        for folder in folders
            .iter()
            .filter(|folder| created.contains(&folder.folder_id.uuid()))
        {
            let Some(index) =
                self.pending_folder_creates
                    .iter()
                    .position(|(_requested, parent, name)| {
                        Some(*parent) == folder.parent_id && *name == folder.name
                    })
            else {
                continue;
            };
            if let Some((requested, _parent, _name)) = self.pending_folder_creates.remove(index) {
                self.events.push_back(Event::InventoryFolderCreated {
                    requested,
                    folder: folder.clone(),
                });
            }
        }
    }

    /// Saves fresh asset bytes onto an **existing** inventory item over the
    /// legacy transaction upload path — the reference viewer's
    /// `LLAgentWearables::saveWearable` shape, used to persist an edited wearable
    /// (or any asset without a dedicated `Update*AgentInventory` capability)
    /// back onto its own item without minting a new one.
    ///
    /// It sends an `AssetUploadRequest` carrying `transaction_id` (the bytes
    /// inline when they fit a single packet, else an `Xfer` fallback keyed by the
    /// predicted asset id), then an `UpdateInventoryItem` carrying the same
    /// `transaction_id` so the simulator binds the just-stored asset — whose id
    /// it derives as `combine(transaction_id, secure_session_id)` — to the item.
    /// The caller generates a fresh `transaction_id`. Completion surfaces as
    /// [`Event::InventoryAssetSaved`](crate::Event::InventoryAssetSaved).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established, or
    /// [`Error::Wire`] on an encode failure.
    pub fn save_inventory_asset(
        &mut self,
        item: &InventoryItem,
        asset_type: AssetType,
        data: Vec<u8>,
        transaction_id: TransactionId,
        now: Instant,
    ) -> Result<(), Error> {
        let callback_id = self.next_inventory_callback();
        self.send_transaction_upload(transaction_id, asset_type, data, now)?;
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_update_inventory_item(item, transaction_id.get(), callback_id, now)?;
        self.cache_inventory_item(item.clone());
        Ok(())
    }

    /// The upload half of [`Self::save_inventory_asset`], for a runtime that
    /// binds the upload to `item` over AIS3 instead of the UDP
    /// `UpdateInventoryItem`: it sends the `AssetUploadRequest` carrying
    /// `transaction_id` (inline, or held for an `Xfer` pull) and records `item`
    /// in the local cache, as [`Self::update_inventory_item_local`] does. The
    /// caller then sends AIS3's `PATCH /item/<id>` with the transaction as
    /// `hash_id` (`ais_item_update_body`), which is what the reference's
    /// `update_inventory_item` sends wherever AIS3 is granted. Second Life
    /// binds such a save as it binds the UDP one (`book/src/gridspec/assets.md`
    /// § Saving). Completion surfaces as
    /// [`Event::InventoryAssetSaved`](crate::Event::InventoryAssetSaved).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established, or
    /// [`Error::Wire`] on an encode failure.
    pub fn upload_inventory_asset(
        &mut self,
        item: &InventoryItem,
        asset_type: AssetType,
        data: Vec<u8>,
        transaction_id: TransactionId,
        now: Instant,
    ) -> Result<(), Error> {
        self.send_transaction_upload(transaction_id, asset_type, data, now)?;
        self.update_inventory_item_local(item);
        Ok(())
    }

    /// Creates a **new** inventory item holding fresh asset bytes over the
    /// legacy transaction upload path — the reference viewer's
    /// `LLAgentWearables::createWearable` shape (`LLViewerWearable::saveNewAsset`
    /// followed at once by `create_inventory_wearable`), used for a new
    /// wearable or a wearable's copy. Second Life's `NewFileAgentInventory`
    /// takes a body part or clothing only at a price (L$ 10, refused as
    /// `Upload_UploadPriceDiffers` when the client states 0); this road is free
    /// on both grids.
    ///
    /// It sends an `AssetUploadRequest` carrying `new.transaction_id` (inlined or
    /// held for an `Xfer` pull, as [`Self::save_inventory_asset`] does), then a
    /// `CreateInventoryItem` naming the same transaction, so the simulator
    /// creates the item on the asset it derives as
    /// `combine(transaction_id, secure_session_id)`. The caller mints a fresh,
    /// non-nil transaction id. The item arrives as
    /// [`Event::InventoryItemCreated`] echoing that transaction and the returned
    /// callback id; the upload's own completion surfaces as
    /// [`Event::InventoryAssetSaved`](crate::Event::InventoryAssetSaved), whose
    /// failure is the only word a refused upload gets — the simulator then
    /// creates nothing.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInventoryOperation`] for a nil transaction id
    /// (which would ask for an empty item instead), [`Error::NoCircuit`] if no
    /// circuit is established, or [`Error::Wire`] on an encode failure.
    pub fn create_inventory_item_with_asset(
        &mut self,
        new: &NewInventoryItem,
        data: Vec<u8>,
        now: Instant,
    ) -> Result<InventoryCallbackId, Error> {
        if new.transaction_id.is_nil() {
            return Err(Error::InvalidInventoryOperation(
                "an item created on an upload needs the upload's transaction id".into(),
            ));
        }
        let callback_id = self.next_inventory_callback();
        self.send_transaction_upload(
            TransactionId::from(new.transaction_id),
            new.asset_type,
            data,
            now,
        )?;
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_create_inventory_item(new, callback_id, now)?;
        Ok(callback_id)
    }

    /// Sends the `AssetUploadRequest` half of a legacy transaction upload and
    /// registers its completion — the part [`Self::save_inventory_asset`] and
    /// [`Self::create_inventory_item_with_asset`] share; each then names the
    /// transaction in its own inventory message.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established, or
    /// [`Error::Wire`] on an encode failure.
    fn send_transaction_upload(
        &mut self,
        transaction_id: TransactionId,
        asset_type: AssetType,
        data: Vec<u8>,
        now: Instant,
    ) -> Result<(), Error> {
        // The predicted stored asset id — the `VFileID` an `Xfer` fallback is
        // matched by, and the id the simulator will bind to the item.
        let asset_id = combine_uuids(transaction_id.get(), self.secure_session_id);
        let type_code = i8::try_from(asset_type.to_code()).unwrap_or_default();
        // Inline the bytes when they fit a single reliable packet; otherwise send
        // an empty `AssetData` and hold the bytes for the simulator's Xfer pull.
        let inline = data.len() <= ASSET_UPLOAD_INLINE_LIMIT;
        let inline_data = if inline { data.clone() } else { Vec::new() };
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_asset_upload_request(
            transaction_id.get(),
            type_code,
            false,
            false,
            inline_data,
            now,
        )?;
        // Register the upload under the id its completion will name, so the
        // result can be handed back to *this* caller rather than to whoever
        // happens to be waiting when some other upload completes.
        let _prev = self.transfers.pending_inventory_saves.insert(
            asset_id,
            PendingInventorySave {
                transaction_id,
                expires: deadline(now, INVENTORY_SAVE_TIMEOUT),
            },
        );
        if !inline {
            let _prev = self.transfers.pending_asset_uploads.insert(
                asset_id,
                OfferedUpload {
                    data,
                    expires: deadline(now, XFER_OFFER_TIMEOUT),
                },
            );
        }
        Ok(())
    }

    /// Renames the item `item_id` to `name` without touching any other field — a
    /// clobber-free wrapper over the all-fields [`Session::update_inventory_item`]
    /// that reads the rest of the item from the cache, so a rename cannot
    /// accidentally re-parent, re-asset, or reset its permissions. No asset
    /// transaction is bound (the transaction id is nil).
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInventoryOperation`] if the item is not in the held
    /// model, [`Error::NoCircuit`] if no circuit is established, or
    /// [`Error::Wire`] on an encode failure.
    pub fn rename_inventory_item(
        &mut self,
        item_id: InventoryKey,
        name: &str,
        now: Instant,
    ) -> Result<(), Error> {
        let mut item = self.cached_item(item_id)?;
        name.clone_into(&mut item.name);
        self.update_inventory_item(&item, TransactionId::from(Uuid::nil()), now)
    }

    /// Replaces the permission masks of item `item_id` without touching any other
    /// field — the clobber-free permissions-only companion of
    /// [`Session::rename_inventory_item`] (reads the rest from the cache). No
    /// asset transaction is bound.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInventoryOperation`] if the item is not in the held
    /// model, [`Error::NoCircuit`] if no circuit is established, or
    /// [`Error::Wire`] on an encode failure.
    pub fn set_inventory_item_permissions(
        &mut self,
        item_id: InventoryKey,
        permissions: Permissions5,
        now: Instant,
    ) -> Result<(), Error> {
        let mut item = self.cached_item(item_id)?;
        item.permissions = permissions;
        self.update_inventory_item(&item, TransactionId::from(Uuid::nil()), now)
    }

    /// A clone of the cached [`InventoryItem`] `item_id`, or an error if it is not
    /// in the held model — the read step shared by the clobber-free item helpers.
    fn cached_item(&self, item_id: InventoryKey) -> Result<InventoryItem, Error> {
        self.inventory.item(item_id).cloned().ok_or_else(|| {
            Error::InvalidInventoryOperation("the item is not in the inventory model".into())
        })
    }

    /// Moves the item `item_id` into folder `folder_id`, optionally renaming it
    /// (an empty `new_name` keeps the current name), via `MoveInventoryItem`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established, or
    /// [`Error::Wire`] on an encode failure.
    pub fn move_inventory_item(
        &mut self,
        item_id: InventoryKey,
        folder_id: InventoryFolderKey,
        new_name: &str,
        now: Instant,
    ) -> Result<(), Error> {
        self.move_inventory_items(&[(item_id, folder_id, new_name.to_owned())], false, now)
    }

    /// Moves several items in one `MoveInventoryItem` (each `(item, folder,
    /// new_name)`; an empty `new_name` keeps the name). `stamp` asks the
    /// simulator to re-timestamp. The cache is updated optimistically.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established, or
    /// [`Error::Wire`] on an encode failure.
    pub fn move_inventory_items(
        &mut self,
        moves: &[(InventoryKey, InventoryFolderKey, String)],
        stamp: bool,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        let wire: Vec<(Uuid, Uuid, String)> = moves
            .iter()
            .map(|(item_id, folder_id, new_name)| {
                (item_id.uuid(), folder_id.uuid(), new_name.clone())
            })
            .collect();
        circuit.send_move_inventory_items(&wire, stamp, now)?;
        self.move_inventory_items_local(moves);
        Ok(())
    }

    /// Move items in the local inventory cache **without** any wire message —
    /// the local half of a move whose server side is an AIS3
    /// `PATCH /item/<id>` (Second Life), mirroring
    /// [`Self::move_inventory_items`].
    ///
    /// Without it a Second Life Delete (a move to the Trash) left the item
    /// listed where it was: the folder page the caller re-reads straight after
    /// is built from this cache, and the reply, arriving later, re-files the
    /// item but prompts no re-read of the folder it left.
    pub fn move_inventory_items_local(
        &mut self,
        moves: &[(InventoryKey, InventoryFolderKey, String)],
    ) {
        for (item_id, folder_id, new_name) in moves {
            self.inventory.move_item(*item_id, *folder_id, new_name);
        }
    }

    /// Copies the item `old_item_id` (owned by `old_agent_id`) into
    /// `new_folder_id` under `new_name`, via `CopyInventoryItem`. The simulator
    /// answers with a `BulkUpdateInventory` for the new item
    /// ([`Event::InventoryBulkUpdate`]); the returned callback id correlates it.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established, or
    /// [`Error::Wire`] on an encode failure.
    pub fn copy_inventory_item(
        &mut self,
        old_agent_id: AgentKey,
        old_item_id: InventoryKey,
        new_folder_id: InventoryFolderKey,
        new_name: &str,
        now: Instant,
    ) -> Result<InventoryCallbackId, Error> {
        let callback_id = self.next_inventory_callback();
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_copy_inventory_item(
            old_agent_id,
            old_item_id.uuid(),
            new_folder_id.uuid(),
            new_name,
            callback_id,
            now,
        )?;
        Ok(callback_id)
    }

    /// Deletes items via `RemoveInventoryItem`, dropping them from the cache.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established, or
    /// [`Error::Wire`] on an encode failure.
    pub fn remove_inventory_items(
        &mut self,
        item_ids: &[InventoryKey],
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        let wire: Vec<Uuid> = item_ids.iter().map(InventoryKey::uuid).collect();
        circuit.send_remove_inventory_items(&wire, now)?;
        for item_id in item_ids {
            self.inventory.remove_item(*item_id);
        }
        Ok(())
    }

    /// Optimistically drop `item_ids` from the local inventory cache **without** any
    /// wire message — the local half of a removal whose server side is performed
    /// over the AIS3 `DELETE /item/<id>` capability (Second Life). Mirrors the cache
    /// effect of [`Self::remove_inventory_items`] so the model reflects a take-off /
    /// detach immediately (the item's Current Outfit link vanishes and it stops
    /// reading as worn), while the AIS3 reply reconverges the folder authoritatively.
    pub fn remove_inventory_items_local(&mut self, item_ids: &[InventoryKey]) {
        for item_id in item_ids {
            self.inventory.remove_item(*item_id);
        }
    }

    /// Rewrites the flags of item `item_id` via `ChangeInventoryItemFlags`. The
    /// cache is updated optimistically.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established, or
    /// [`Error::Wire`] on an encode failure.
    pub fn change_inventory_item_flags(
        &mut self,
        item_id: InventoryKey,
        flags: u32,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_change_inventory_item_flags(item_id.uuid(), flags, now)?;
        self.inventory.set_item_flags(item_id, flags);
        Ok(())
    }

    /// Empties a folder's contents (e.g. the Trash) via
    /// `PurgeInventoryDescendents`, dropping its cached descendents.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established, or
    /// [`Error::Wire`] on an encode failure.
    pub fn purge_inventory_descendents(
        &mut self,
        folder_id: InventoryFolderKey,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_purge_inventory_descendents(folder_id.uuid(), now)?;
        self.purge_inventory_descendents_local(folder_id);
        Ok(())
    }

    /// Drop a folder's cached descendents **without** any wire message — the
    /// local half of an emptying whose server side is an AIS3
    /// `DELETE /category/<id>/children` (Second Life), mirroring
    /// [`Self::purge_inventory_descendents`]. Without it an emptied Trash on
    /// Second Life kept listing everything it had held.
    pub fn purge_inventory_descendents_local(&mut self, folder_id: InventoryFolderKey) {
        self.inventory.purge_descendents(folder_id);
    }

    /// Deletes a mixed set of folders and items in one `RemoveInventoryObjects`,
    /// dropping them (and the folders' descendents) from the cache.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established, or
    /// [`Error::Wire`] on an encode failure.
    pub fn remove_inventory_objects(
        &mut self,
        folder_ids: &[InventoryFolderKey],
        item_ids: &[InventoryKey],
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        let folder_wire: Vec<Uuid> = folder_ids.iter().map(InventoryFolderKey::uuid).collect();
        let item_wire: Vec<Uuid> = item_ids.iter().map(InventoryKey::uuid).collect();
        circuit.send_remove_inventory_objects(&folder_wire, &item_wire, now)?;
        for folder_id in folder_ids {
            self.inventory.remove_folder(*folder_id);
        }
        for item_id in item_ids {
            self.inventory.remove_item(*item_id);
        }
        Ok(())
    }

    /// Requests the region's info (agent and object limits) via
    /// `RequestRegionInfo`. The reply arrives as an [`Event::RegionLimits`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_region_info(&mut self, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_request_region_info(now)?;
        Ok(())
    }

    /// Resolves agent ids to their legacy names via `UUIDNameRequest`. Replies
    /// arrive as [`Event::AvatarNames`]; a single request may be answered by
    /// several replies, and each reply may batch several ids. The session does
    /// not resolve or cache names itself — this is the primitive a caller uses to
    /// turn the UUIDs that pervade the protocol (object owners, estate managers,
    /// inventory creators, …) into legacy names on demand.
    ///
    /// `ids` is split into MTU-sized batches automatically; an empty slice sends
    /// nothing. Duplicate ids are sent as-is (the simulator de-duplicates).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if a request fails to encode.
    pub fn request_avatar_names(&mut self, ids: &[AgentKey], now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        let ids: Vec<Uuid> = ids.iter().map(AgentKey::uuid).collect();
        for batch in ids.chunks(UUID_NAMES_PER_REQUEST) {
            circuit.send_uuid_name_request(batch, now)?;
        }
        Ok(())
    }

    /// Resolves group ids to their names via `UUIDGroupNameRequest`. Replies
    /// arrive as [`Event::GroupNames`]. See [`Self::request_avatar_names`] for the
    /// batching and caching semantics.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if a request fails to encode.
    pub fn request_group_names(&mut self, ids: &[GroupKey], now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        let ids: Vec<Uuid> = ids.iter().map(GroupKey::uuid).collect();
        for batch in ids.chunks(UUID_NAMES_PER_REQUEST) {
            circuit.send_uuid_group_name_request(batch, now)?;
        }
        Ok(())
    }

    /// Requests the agent's current L$ balance via `MoneyBalanceRequest`. The
    /// reply arrives as an [`Event::MoneyBalance`]. The simulator also pushes a
    /// `MoneyBalanceReply` unsolicited whenever a transaction changes the balance.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_money_balance(&mut self, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_money_balance_request(now)?;
        Ok(())
    }

    /// Requests the grid's economy data (upload/claim/group prices and region
    /// object capacity) via `EconomyDataRequest`. The reply arrives as an
    /// [`Event::EconomyData`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_economy_data(&mut self, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_economy_data_request(now)?;
        Ok(())
    }

    /// Pays `amount` L$ to another avatar or object via `MoneyTransferRequest`.
    /// `kind` selects the transaction type (e.g. [`MoneyTransactionType::Gift`]
    /// for a direct avatar payment, [`MoneyTransactionType::PayObject`] for a
    /// scripted object); `description` annotates the transaction. The grid pushes
    /// a fresh [`Event::MoneyBalance`] once the transfer settles. The amount is
    /// clamped to the `i32` wire range.
    ///
    /// `payee` says what `dest` is, as the reference's `give_money` does: a
    /// group's payment carries [`crate::TransactionFlags::DEST_GROUP`], and an
    /// object's goes to the region the object is streamed from (the agent's
    /// region when it is not known), where a resident's and a group's go to the
    /// agent's.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn send_money_transfer(
        &mut self,
        dest: Uuid,
        payee: MoneyPayee,
        amount: LindenAmount,
        kind: MoneyTransactionType,
        description: &str,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = match payee {
            MoneyPayee::Object => self.circuit_for_object(ObjectKey::from(dest))?,
            MoneyPayee::Agent | MoneyPayee::Group => {
                self.circuit.as_mut().ok_or(Error::NoCircuit)?
            }
        };
        let amount = i32::try_from(amount.0).unwrap_or(i32::MAX);
        circuit.send_money_transfer(
            dest,
            payee.flags(),
            amount,
            kind.to_i32(),
            description,
            now,
        )?;
        Ok(())
    }

    /// Requests `ParcelProperties` for the parcel overlapping `rect`, a
    /// region-local metre rectangle. `sequence_id` is echoed back in the reply
    /// ([`Event::ParcelProperties`]) so callers can match outstanding queries.
    ///
    /// `snap_selection` asks the simulator to answer for the **whole** parcel
    /// the rectangle lands in rather than the rectangle as drawn. It is echoed
    /// back on the reply as [`ParcelInfo::snap_selection`], where a viewer that
    /// sent `true` replaces its selection rectangle with the reply's
    /// [`aabb_min`](ParcelInfo::aabb_min) / [`aabb_max`](ParcelInfo::aabb_max).
    /// The reference viewer sends `true` for a click that should select a whole
    /// parcel and `false` for a land drag-select, which keeps its rectangle.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_parcel_properties(
        &mut self,
        rect: ParcelRect,
        sequence_id: i32,
        snap_selection: bool,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_parcel_properties_request(rect, sequence_id, snap_selection, now)?;
        Ok(())
    }

    /// Requests `ParcelProperties` for the parcel identified by its region-local
    /// id via `ParcelPropertiesRequestByID` (rather than by a metre rectangle as
    /// [`request_parcel_properties`](Self::request_parcel_properties) does).
    /// `sequence_id` is echoed back in the reply ([`Event::ParcelProperties`]) so
    /// callers can match outstanding queries.
    ///
    /// # Errors
    ///
    /// Returns [`Error::UnknownCircuit`] if `local_id`'s circuit has gone away,
    /// or [`Error::Wire`] if the request fails to encode.
    pub fn request_parcel_properties_by_id(
        &mut self,
        local_id: ScopedParcelId,
        sequence_id: i32,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(local_id.circuit)?;
        circuit.send_parcel_properties_request_by_id(local_id.id, sequence_id, now)?;
        Ok(())
    }

    /// Sets the parcel `local_id`'s auto-return time for other people's objects
    /// via `ParcelSetOtherCleanTime`. `clean_time` is rounded down to whole
    /// minutes; [`Duration::ZERO`](std::time::Duration) disables auto-return.
    /// Requires parcel ownership / land edit rights.
    ///
    /// # Errors
    ///
    /// Returns [`Error::UnknownCircuit`] if `local_id`'s circuit has gone away,
    /// or [`Error::Wire`] if the request fails to encode.
    pub fn set_parcel_other_clean_time(
        &mut self,
        local_id: ScopedParcelId,
        clean_time: std::time::Duration,
        now: Instant,
    ) -> Result<(), Error> {
        let minutes = i32::try_from(clean_time.as_secs() / 60).unwrap_or(i32::MAX);
        let circuit = self.circuit_for_scope(local_id.circuit)?;
        circuit.send_parcel_set_other_clean_time(local_id.id, minutes, now)?;
        Ok(())
    }

    /// Terraforms a piece of land via `ModifyLand`, applying a single brush
    /// stroke described by `edit` to the agent's current region. Requires land
    /// edit rights on the affected parcel(s).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn modify_land(&mut self, edit: &LandEdit, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_modify_land(edit, now)?;
        Ok(())
    }

    /// Undoes the agent's last terraform edit in the current region via
    /// `UndoLand`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn undo_land(&mut self, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_undo_land(now)?;
        Ok(())
    }

    /// Edits a parcel's settings via `ParcelPropertiesUpdate`. Build the
    /// [`ParcelUpdate`] from [`ParcelUpdate::default`], setting `local_id` (from
    /// [`Event::ParcelProperties`]) and the fields to change. Requires the agent
    /// to own the parcel or hold estate/god powers.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn update_parcel(&mut self, update: &ParcelUpdate, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_parcel_properties_update(update, now)?;
        Ok(())
    }

    /// Requests a parcel's allow or ban list via `ParcelAccessListRequest`. The
    /// reply arrives as [`Event::ParcelAccessList`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_parcel_access_list(
        &mut self,
        local_id: ScopedParcelId,
        scope: ParcelAccessScope,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(local_id.circuit)?;
        let local_id = local_id.id;
        circuit.send_parcel_access_list_request(local_id, scope.to_u32(), now)?;
        Ok(())
    }

    /// Replaces a parcel's allow or ban list via `ParcelAccessListUpdate`. An
    /// empty `entries` clears the list. Requires parcel ownership / land edit
    /// rights.
    ///
    /// `transaction_id` groups the packets of one logical update; it must be
    /// unique per update (the runtime mints a fresh one), because the reference
    /// simulator only clears the existing entries before applying the new ones
    /// when the id differs from the previous update's — reusing a stale or nil id
    /// *appends* to the list instead of replacing it.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn update_parcel_access_list(
        &mut self,
        local_id: ScopedParcelId,
        scope: ParcelAccessScope,
        entries: &[ParcelAccessEntry],
        transaction_id: Uuid,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(local_id.circuit)?;
        let local_id = local_id.id;
        circuit.send_parcel_access_list_update(
            local_id,
            scope.to_u32(),
            entries,
            transaction_id,
            now,
        )?;
        Ok(())
    }

    /// Requests a parcel's dwell (traffic) value via `ParcelDwellRequest`. The
    /// reply arrives as [`Event::ParcelDwell`]. Dwell is public — no ownership
    /// required.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_parcel_dwell(
        &mut self,
        local_id: ScopedParcelId,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(local_id.circuit)?;
        let local_id = local_id.id;
        circuit.send_parcel_dwell_request(local_id, now)?;
        Ok(())
    }

    /// Buys a parcel via `ParcelBuy` for `price` L$ covering `area` m². Pass a
    /// `group_id` with `is_group_owned` to buy on a group's behalf. The
    /// reference viewer sends the buyer's **active** group as `group_id` on a
    /// personal purchase too (`is_group_owned` false), and OpenSim makes it
    /// the bought land's group (`book/src/gridspec/land.md` § Transactions).
    /// `remove_contribution` takes the buyer's land contribution to the
    /// parcel's group back with the purchase.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    #[expect(
        clippy::too_many_arguments,
        reason = "one argument per field of the ParcelBuy message's data blocks"
    )]
    pub fn buy_parcel(
        &mut self,
        local_id: ScopedParcelId,
        price: i32,
        area: i32,
        group_id: Option<GroupKey>,
        is_group_owned: bool,
        remove_contribution: bool,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(local_id.circuit)?;
        let local_id = local_id.id;
        circuit.send_parcel_buy(
            local_id,
            ParcelBuyTerms {
                price,
                area,
                group_id,
                is_group_owned,
                remove_contribution,
            },
            now,
        )?;
        Ok(())
    }

    /// Returns objects on a parcel via `ParcelReturnObjects`. `return_type`
    /// selects which objects (owner/group/other/for-sale — combine
    /// [`ParcelReturnType`] constants); `owner_ids`/`task_ids` optionally scope it
    /// (use [`ParcelReturnType::LIST`] with `task_ids` to return specific
    /// objects). Requires parcel ownership / land rights.
    ///
    /// A `task_ids` list longer than one datagram holds is split into MTU-sized
    /// batches, each sent as its own message with the same parcel and return
    /// type — the shape the region's top-objects return needs, where the list is
    /// as long as the report. An **empty**
    /// `task_ids` still sends exactly one message: "every object of this type",
    /// which is a different request, not an empty one.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn return_parcel_objects(
        &mut self,
        local_id: ScopedParcelId,
        return_type: ParcelReturnType,
        owner_ids: &[OwnerKey],
        task_ids: &[ObjectKey],
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(local_id.circuit)?;
        let local_id = local_id.id;
        let owner_ids: Vec<Uuid> = owner_ids.iter().map(OwnerKey::uuid).collect();
        if task_ids.is_empty() {
            circuit.send_parcel_return_objects(local_id, return_type.0, &owner_ids, &[], now)?;
            return Ok(());
        }
        for batch in task_ids.chunks(TASK_IDS_PER_REQUEST) {
            circuit.send_parcel_return_objects(local_id, return_type.0, &owner_ids, batch, now)?;
        }
        Ok(())
    }

    /// Asks the simulator to highlight objects on a parcel via
    /// `ParcelSelectObjects`; it answers with `ForceObjectSelect`.
    /// `return_type` picks the class of objects; pass
    /// [`ParcelReturnType::LIST`] with `owner_ids` to highlight those owners'
    /// objects — the message's `ReturnIDs` are owner ids, as the reference's
    /// owner list sends them and OpenSim's `SendForceObjectSelect` reads them.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn select_parcel_objects(
        &mut self,
        local_id: ScopedParcelId,
        return_type: ParcelReturnType,
        owner_ids: &[OwnerKey],
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(local_id.circuit)?;
        let local_id = local_id.id;
        let owner_ids: Vec<Uuid> = owner_ids.iter().map(OwnerKey::uuid).collect();
        circuit.send_parcel_select_objects(local_id, return_type.0, &owner_ids, now)?;
        Ok(())
    }

    /// Deeds a parcel to a group via `ParcelDeedToGroup`. Requires parcel
    /// ownership and membership of `group_id`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn deed_parcel_to_group(
        &mut self,
        local_id: ScopedParcelId,
        group_id: GroupKey,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(local_id.circuit)?;
        let local_id = local_id.id;
        circuit.send_parcel_deed_to_group(local_id, group_id, now)?;
        Ok(())
    }

    /// Reclaims a parcel to the estate via `ParcelReclaim` (estate-manager
    /// operation).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn reclaim_parcel(&mut self, local_id: ScopedParcelId, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(local_id.circuit)?;
        let local_id = local_id.id;
        circuit.send_parcel_reclaim(local_id, now)?;
        Ok(())
    }

    /// Releases (abandons) a parcel back to the estate via `ParcelRelease`.
    /// Requires parcel ownership.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn release_parcel(&mut self, local_id: ScopedParcelId, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(local_id.circuit)?;
        let local_id = local_id.id;
        circuit.send_parcel_release(local_id, now)?;
        Ok(())
    }

    /// Joins all owned, leased parcels within the metre rectangle into one parcel
    /// via `ParcelJoin`. Requires land rights over every parcel in the rectangle.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn join_parcels(
        &mut self,
        west: f32,
        south: f32,
        east: f32,
        north: f32,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_parcel_join(west, south, east, north, now)?;
        Ok(())
    }

    /// Subdivides a parcel via `ParcelDivide`: the metre rectangle (a subsection
    /// of exactly one parcel) becomes a new parcel. Requires land rights over the
    /// parcel.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn divide_parcel(
        &mut self,
        west: f32,
        south: f32,
        east: f32,
        north: f32,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_parcel_divide(west, south, east, north, now)?;
        Ok(())
    }

    /// Requests the per-owner object tallies for a parcel via
    /// `ParcelObjectOwnersRequest`. The reply arrives as
    /// [`Event::ParcelObjectOwners`]. Requires parcel ownership / land rights.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_parcel_object_owners(
        &mut self,
        local_id: ScopedParcelId,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(local_id.circuit)?;
        let local_id = local_id.id;
        circuit.send_parcel_object_owners_request(local_id, now)?;
        Ok(())
    }

    /// Buys a temporary access pass to a parcel via `ParcelBuyPass` at its
    /// configured pass price.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn buy_parcel_pass(&mut self, local_id: ScopedParcelId, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(local_id.circuit)?;
        let local_id = local_id.id;
        circuit.send_parcel_buy_pass(local_id, now)?;
        Ok(())
    }

    /// Disables (stops) scripted objects on a parcel via `ParcelDisableObjects`.
    /// `return_type` selects which objects; pass [`ParcelReturnType::LIST`] with
    /// `task_ids` to disable specific objects. Requires parcel ownership / land
    /// rights.
    ///
    /// `task_ids` batches exactly as [`Self::return_parcel_objects`]'s does.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn disable_parcel_objects(
        &mut self,
        local_id: ScopedParcelId,
        return_type: ParcelReturnType,
        owner_ids: &[OwnerKey],
        task_ids: &[ObjectKey],
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(local_id.circuit)?;
        let local_id = local_id.id;
        let owner_ids: Vec<Uuid> = owner_ids.iter().map(OwnerKey::uuid).collect();
        if task_ids.is_empty() {
            circuit.send_parcel_disable_objects(local_id, return_type.0, &owner_ids, &[], now)?;
            return Ok(());
        }
        for batch in task_ids.chunks(TASK_IDS_PER_REQUEST) {
            circuit.send_parcel_disable_objects(local_id, return_type.0, &owner_ids, batch, now)?;
        }
        Ok(())
    }

    /// Requests a parcel's basic listing by its grid-wide parcel id via
    /// `ParcelInfoRequest`. The reply arrives as [`Event::ParcelDetails`]. Resolve
    /// the parcel id from a region location first with the runtimes'
    /// `RequestRemoteParcelId` command (the `RemoteParcelRequest` capability).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_parcel_info(&mut self, parcel_id: ParcelKey, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_parcel_info_request(parcel_id, now)?;
        Ok(())
    }

    /// Requests the region's (or a parcel's) **top scripts / top colliders**
    /// report via a UDP `LandStatRequest`. The reply arrives as
    /// [`Event::LandStatReply`]. `report_type` selects the report;
    /// `parcel_local_id` scopes it to a parcel (`0` for the whole region);
    /// `filter` narrows it to objects/owners whose name contains the string (empty
    /// for none); `request_flags` is passed through verbatim. Requires
    /// estate-manager rights.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_land_stat(
        &mut self,
        report_type: LandStatReportType,
        request_flags: u32,
        filter: &str,
        parcel_local_id: ScopedParcelId,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(parcel_local_id.circuit)?;
        let parcel_local_id = parcel_local_id.id;
        circuit.send_land_stat_request(
            report_type.to_u32(),
            request_flags,
            filter,
            parcel_local_id,
            now,
        )?;
        Ok(())
    }

    /// Requests the current region's estate configuration and access lists via
    /// `EstateOwnerMessage`/`getinfo`. The reply arrives as an
    /// [`Event::EstateInfo`] plus one or more [`Event::EstateAccessList`].
    /// Requires the agent to be the estate owner or a manager.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_estate_info(&mut self, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_estate_owner_message("getinfo", &[], now)?;
        Ok(())
    }

    /// Requests a download of the current region's terrain as an LL **RAW**
    /// heightmap file, via `EstateOwnerMessage`/`terrain` with the
    /// `["download filename", <viewer_filename>]` parameters. The simulator
    /// serialises the region heightmap to a RAW file and offers it back over the
    /// legacy `Xfer` path: it first sends an `InitiateDownload` naming the file,
    /// which this session follows to download the bytes automatically, surfacing
    /// them as [`Event::ServerFileDownloaded`] (tagged with `viewer_filename`).
    ///
    /// `viewer_filename` is the local name the download is labelled with; it is
    /// echoed back verbatim on the event and is otherwise opaque to the
    /// simulator (the reference viewer uses the save-dialog path, e.g.
    /// `terrain.raw`). The command is region-owner/god gated — a non-owner gets
    /// no reply. There is no capability for this on either grid, so it always
    /// rides `Xfer`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_region_terrain_download(
        &mut self,
        viewer_filename: &str,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        let params = ["download filename".to_owned(), viewer_filename.to_owned()];
        circuit.send_estate_owner_message("terrain", &params, now)?;
        Ok(())
    }

    /// Uploads `data` as the current region's terrain, an LL **RAW** heightmap,
    /// over the legacy `Xfer` path. Sends an `EstateOwnerMessage`/`terrain` with
    /// the `["upload filename", <viewer_filename>]` parameters and registers the
    /// bytes as an offered upload; the simulator answers with a `RequestXfer`
    /// naming that filename, which this session follows to stream the RAW up one
    /// `SendXferPacket` at a time (each released by the previous packet's
    /// `ConfirmXferPacket`). When the final packet is confirmed the upload
    /// surfaces as [`Event::XferUploaded`]; the simulator then loads the
    /// heightmap and re-broadcasts the changed terrain as
    /// [`Event::TerrainPatch`](crate::Event::TerrainPatch)es.
    ///
    /// `viewer_filename` is the local name the upload is labelled with; the
    /// simulator echoes it back in its `RequestXfer` (the reference viewer passes
    /// the picked file's path, e.g. `terrain.raw`). The command is
    /// region-owner/god gated — a non-owner gets no `RequestXfer`. There is no
    /// capability for this on either grid, so it always rides `Xfer`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_region_terrain_upload(
        &mut self,
        viewer_filename: &str,
        data: Vec<u8>,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        let params = ["upload filename".to_owned(), viewer_filename.to_owned()];
        circuit.send_estate_owner_message("terrain", &params, now)?;
        let _previous = self.transfers.pending_xfer_uploads.insert(
            viewer_filename.to_owned(),
            OfferedUpload {
                data,
                expires: deadline(now, XFER_OFFER_TIMEOUT),
            },
        );
        Ok(())
    }

    /// Adds or removes an agent/group from one of the estate's access lists
    /// (allowed agents/groups, bans, managers) via `estateaccessdelta`. The
    /// updated list arrives as [`Event::EstateAccessList`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn update_estate_access(
        &mut self,
        delta: EstateAccessDelta,
        target: OwnerKey,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        let params = [
            circuit.agent_id.to_string(),
            delta.to_u32().to_string(),
            target.uuid().to_string(),
        ];
        circuit.send_estate_owner_message("estateaccessdelta", &params, now)?;
        Ok(())
    }

    /// Bans `targets` from the estate, taking each off its allowed list, as the
    /// reference viewer's per-avatar Estate Ban does: one `estateaccessdelta`
    /// per target carrying both changes and `scope`, every one but the last
    /// asking for no reply, so the updated lists arrive once
    /// ([`Event::EstateAccessList`]).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if a request fails to encode.
    pub fn ban_from_estate(
        &mut self,
        targets: &[AgentKey],
        scope: EstateAccessScope,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        let ban = EstateAccessDelta::BannedAgentAdd.to_u32()
            | EstateAccessDelta::AllowedAgentRemove.to_u32()
            | scope.to_u32();
        let mut remaining = targets.iter().peekable();
        while let Some(target) = remaining.next() {
            let flags = if remaining.peek().is_some() {
                ban | ESTATE_ACCESS_NO_REPLY
            } else {
                ban
            };
            let params = [
                circuit.agent_id.to_string(),
                flags.to_string(),
                target.uuid().to_string(),
            ];
            circuit.send_estate_owner_message("estateaccessdelta", &params, now)?;
        }
        Ok(())
    }

    /// Kicks (ejects) an agent from the region at `region` (`None`: the
    /// agent's own) via `EstateOwnerMessage`/`kickestate`. The agent is sent
    /// home.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet,
    /// [`Error::UnknownCircuit`] if none reaches `region`, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn kick_estate_user(
        &mut self,
        target: AgentKey,
        region: Option<RegionHandle>,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_region(region)?;
        circuit.send_estate_owner_message("kickestate", &[target.uuid().to_string()], now)?;
        Ok(())
    }

    /// Teleports an agent in the region at `region` (`None`: the agent's own)
    /// home via `EstateOwnerMessage`/`teleporthomeuser`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet,
    /// [`Error::UnknownCircuit`] if none reaches `region`, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn teleport_home_user(
        &mut self,
        target: AgentKey,
        region: Option<RegionHandle>,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_region(region)?;
        let params = [circuit.agent_id.to_string(), target.uuid().to_string()];
        circuit.send_estate_owner_message("teleporthomeuser", &params, now)?;
        Ok(())
    }

    /// Teleports every agent in the region home via `EstateOwnerMessage`/
    /// `teleporthomeallusers`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn teleport_home_all_users(&mut self, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_estate_owner_message("teleporthomeallusers", &[], now)?;
        Ok(())
    }

    /// Schedules a region restart in `seconds` via `EstateOwnerMessage`/
    /// `restart`. Pass `-1` to push a pending restart out by an hour (the
    /// reference viewer's "cancel restart").
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn restart_region(&mut self, seconds: i32, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_estate_owner_message("restart", &[seconds.to_string()], now)?;
        Ok(())
    }

    /// Sends a notice to everyone in the region via `EstateOwnerMessage`/
    /// `simulatormessage`, the reference's "Send message to region".
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn send_region_message(&mut self, message: &str, now: Instant) -> Result<(), Error> {
        let name = self.agent_name();
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        // ParamList: grid_x, grid_y (unused, "-1"), sender id, sender name, body.
        let params = [
            "-1".to_owned(),
            "-1".to_owned(),
            circuit.agent_id.to_string(),
            name,
            message.to_owned(),
        ];
        circuit.send_estate_owner_message("simulatormessage", &params, now)?;
        Ok(())
    }

    /// Sends a notice to everyone in every region of the estate via
    /// `EstateOwnerMessage`/`instantmessage`, the reference's "Send message to
    /// estate".
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn send_estate_message(&mut self, message: &str, now: Instant) -> Result<(), Error> {
        let name = self.agent_name();
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        // ParamList: sender name, body (the reference's `onMessageCommit`).
        let params = [name, message.to_owned()];
        circuit.send_estate_owner_message("instantmessage", &params, now)?;
        Ok(())
    }

    /// Points the estate at a new covenant notecard via `EstateOwnerMessage`/
    /// `estatechangecovenantid`; `None` clears the covenant (the reference's
    /// Reset, which sends the nil id).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn set_estate_covenant(
        &mut self,
        covenant: Option<AssetKey>,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        let id = covenant.map_or_else(Uuid::nil, |asset| asset.uuid());
        circuit.send_estate_owner_message("estatechangecovenantid", &[id.to_string()], now)?;
        Ok(())
    }

    /// Updates the region's settings (maturity, agent limit, object bonus, the
    /// terraform/fly/damage/land-resell/push/parcel-change toggles) via
    /// `EstateOwnerMessage`/`setregioninfo`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn set_region_info(
        &mut self,
        update: &RegionInfoUpdate,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        let yn = |flag: bool| if flag { "Y" } else { "N" }.to_owned();
        let params = [
            yn(update.block_terraform),
            yn(update.block_fly),
            yn(update.allow_damage),
            yn(update.allow_land_resell),
            format!("{:.6}", f64::from(update.agent_limit)),
            format!("{:.6}", update.object_bonus),
            update.maturity.to_sim_access().to_string(),
            yn(update.restrict_pushobject),
            yn(update.allow_parcel_changes),
        ];
        circuit.send_estate_owner_message("setregioninfo", &params, now)?;
        Ok(())
    }

    /// Updates the region's debug toggles (disable scripts / collisions /
    /// physics region-wide) via `EstateOwnerMessage`/`setregiondebug`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn set_region_debug(
        &mut self,
        update: &RegionDebugUpdate,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        let yn = |flag: bool| if flag { "Y" } else { "N" }.to_owned();
        let params = [
            yn(update.disable_scripts),
            yn(update.disable_collisions),
            yn(update.disable_physics),
        ];
        circuit.send_estate_owner_message("setregiondebug", &params, now)?;
        Ok(())
    }

    /// Updates the region's terrain settings (water height, terrain raise/lower
    /// limits, the four ground detail textures, and the per-corner elevation
    /// bands) via the reference viewer's four `EstateOwnerMessage`s:
    /// `setregionterrain`, `texturedetail`, `textureheights`, `texturecommit`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if any of the requests fails to encode.
    pub fn set_region_terrain(
        &mut self,
        update: &RegionTerrainUpdate,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        let yn = |flag: bool| if flag { "Y" } else { "N" }.to_owned();
        // setregionterrain: water/raise/lower, region sun, then the estate-sun
        // fields (the reference resets these to the estate default).
        let terrain = [
            format!("{:.6}", update.water_height),
            format!("{:.6}", update.terrain_raise_limit),
            format!("{:.6}", update.terrain_lower_limit),
            yn(update.use_estate_sun),
            yn(update.fixed_sun),
            format!("{:.6}", update.sun_hour),
            "Y".to_owned(),
            "N".to_owned(),
            "0.000000".to_owned(),
        ];
        circuit.send_estate_owner_message("setregionterrain", &terrain, now)?;
        // texturedetail: one "index uuid" per detail texture.
        let detail: Vec<String> = update
            .detail_textures
            .iter()
            .enumerate()
            .map(|(index, texture)| format!("{index} {texture}"))
            .collect();
        circuit.send_estate_owner_message("texturedetail", &detail, now)?;
        // textureheights: one "index start range" per corner.
        let heights: Vec<String> = update
            .start_heights
            .iter()
            .zip(update.height_ranges.iter())
            .enumerate()
            .map(|(index, (start, range))| format!("{index} {start:.6} {range:.6}"))
            .collect();
        circuit.send_estate_owner_message("textureheights", &heights, now)?;
        // texturecommit: apply.
        circuit.send_estate_owner_message("texturecommit", &[], now)?;
        Ok(())
    }

    /// Bakes the region's **current** heightmap as its revert baseline via
    /// `EstateOwnerMessage`/`terrain` (`["bake"]`), so a later
    /// [`LandBrushAction::Revert`] brush stroke ([`modify_land`]) restores the
    /// ground to how it stands now.
    ///
    /// Region-owner / estate-manager gated, and **region-wide**: the `bake`
    /// estate message carries no rectangle, so unlike the six brush actions
    /// there is no per-area form of it. A successful bake is answered with
    /// silence — the simulator sends no confirmation and no terrain re-broadcast
    /// (the heights are unchanged; only the baseline moved).
    ///
    /// [`LandBrushAction::Revert`]: crate::LandBrushAction::Revert
    /// [`modify_land`]: Self::modify_land
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn bake_region_terrain(&mut self, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_estate_owner_message("terrain", &["bake".to_owned()], now)?;
        Ok(())
    }

    /// Updates the estate settings (the access / limit / voice / teleport flags
    /// and the fixed-sun hour) via `EstateOwnerMessage`/`estatechangeinfo`. The
    /// `flags` field is the whole estate flag bitfield, so build it from the
    /// current flags and the toggles with [`RegionFlags::with`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn set_estate_info(
        &mut self,
        update: &EstateInfoUpdate,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        // Params: estate name, flags (u32), sun hour scaled by 1024 (the wire
        // fixed-point the reference viewer sends).
        let sun = (update.sun_hour * 1024.0).round();
        let params = [
            update.estate_name.clone(),
            update.flags.legacy_bits().to_string(),
            format!("{sun:.0}"),
        ];
        circuit.send_estate_owner_message("estatechangeinfo", &params, now)?;
        Ok(())
    }

    /// Requests the estate's covenant summary via `EstateCovenantRequest`. The
    /// reply arrives as [`Event::EstateCovenant`]; fetch the covenant notecard
    /// asset separately with its `covenant_id`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_estate_covenant(&mut self, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_estate_covenant_request(now)?;
        Ok(())
    }

    /// Requests the region's telehub configuration via `EstateOwnerMessage`/
    /// `telehub` (`info ui`). The reply arrives as [`Event::TelehubInfo`].
    /// Requires the agent to be the estate owner or a god.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_telehub_info(&mut self, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_estate_owner_message("telehub", &["info ui".to_owned()], now)?;
        Ok(())
    }

    /// Connects the given in-region object as the region's telehub via
    /// `EstateOwnerMessage`/`telehub` (`connect`). The updated configuration
    /// arrives as [`Event::TelehubInfo`]. Requires estate-owner or god rights.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn connect_telehub(
        &mut self,
        object_local_id: ScopedObjectId,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(object_local_id.circuit)?;
        let object_local_id = object_local_id.id;
        let params = ["connect".to_owned(), object_local_id.to_string()];
        circuit.send_estate_owner_message("telehub", &params, now)?;
        Ok(())
    }

    /// Removes the region's telehub via `EstateOwnerMessage`/`telehub`
    /// (`delete`). The updated configuration arrives as [`Event::TelehubInfo`].
    /// Requires estate-owner or god rights.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn disconnect_telehub(&mut self, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_estate_owner_message("telehub", &["delete".to_owned()], now)?;
        Ok(())
    }

    /// Adds a telehub spawn point at the given in-region object's position via
    /// `EstateOwnerMessage`/`telehub` (`spawnpoint add`). The updated
    /// configuration arrives as [`Event::TelehubInfo`]. Requires estate-owner or
    /// god rights.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn add_telehub_spawn_point(
        &mut self,
        object_local_id: ScopedObjectId,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(object_local_id.circuit)?;
        let object_local_id = object_local_id.id;
        let params = ["spawnpoint add".to_owned(), object_local_id.to_string()];
        circuit.send_estate_owner_message("telehub", &params, now)?;
        Ok(())
    }

    /// Removes a telehub spawn point by index via `EstateOwnerMessage`/`telehub`
    /// (`spawnpoint remove`). The updated configuration arrives as
    /// [`Event::TelehubInfo`]. Requires estate-owner or god rights.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn remove_telehub_spawn_point(
        &mut self,
        spawn_index: u32,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        let params = ["spawnpoint remove".to_owned(), spawn_index.to_string()];
        circuit.send_estate_owner_message("telehub", &params, now)?;
        Ok(())
    }

    /// Kicks, freezes or unfreezes `target` with god powers via a UDP
    /// `GodKickUser`. Unlike [`Session::kick_estate_user`] this needs god
    /// powers, not just estate rights. Where the region grants
    /// `UntrustedSimulatorMessage` the reference posts the same message there
    /// instead: see [`Session::god_kick_user_request`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn god_kick_user(
        &mut self,
        target: GodKickTarget,
        action: GodKickAction,
        reason: &str,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_god_kick_user(target.to_wire(), action.to_wire(), reason, now)?;
        Ok(())
    }

    /// The `GodKickUser` this agent would send for `target`, `action` and
    /// `reason`, for a runtime to post to the `UntrustedSimulatorMessage`
    /// capability ([`sl_wire::build_god_kick_user_untrusted`]).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if the session has no agent yet.
    pub fn god_kick_user_request(
        &self,
        target: GodKickTarget,
        action: GodKickAction,
        reason: &str,
    ) -> Result<sl_wire::GodKickUserRequest, Error> {
        let circuit = self.circuit.as_ref().ok_or(Error::NoCircuit)?;
        Ok(sl_wire::GodKickUserRequest {
            god: circuit.agent_id,
            god_session: circuit.session_id,
            target: target.to_wire(),
            kick_flags: action.to_wire(),
            reason: reason.to_owned(),
        })
    }

    /// Sends a `GodlikeMessage` with the given method and string parameters — the
    /// generic god-level admin command channel. Needs grid-god rights.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn send_godlike_message(
        &mut self,
        method: &str,
        params: &[&str],
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        let params: Vec<String> = params.iter().map(|param| (*param).to_owned()).collect();
        circuit.send_godlike_message(method, &params, now)?;
        Ok(())
    }

    /// Requests world-map blocks for the inclusive grid-coordinate rectangle
    /// `[min_x, max_x] x [min_y, max_y]` (region indices). Each region in range
    /// arrives as an [`Event::MapBlock`], giving its name, coordinates, and
    /// maturity, and each reply whole as an [`Event::MapBlockBatch`].
    /// Coordinates are clamped to the protocol's 16-bit range. `flags` is what
    /// the request says about itself: the reference viewer sends
    /// [`MapRequestFlags::LAYER`], and [`MapRequestFlags::RETURN_NULL_SIMS`]
    /// instead when it wants an empty cell reported rather than passed over.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_map_blocks(
        &mut self,
        (min_x, max_x): (u32, u32),
        (min_y, max_y): (u32, u32),
        flags: MapRequestFlags,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        let clamp = |value: u32| u16::try_from(value).unwrap_or(u16::MAX);
        circuit.send_map_block_request(
            (clamp(min_x), clamp(max_x)),
            (clamp(min_y), clamp(max_y)),
            flags,
            now,
        )?;
        Ok(())
    }

    /// Searches the world map for regions whose name matches `name` via
    /// `MapNameRequest`. Each match arrives as an [`Event::MapBlock`] (the same
    /// reply as [`Session::request_map_blocks`]). Useful for resolving a region
    /// name to its handle/coordinates without knowing where it sits on the grid.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_map_by_name(&mut self, name: &str, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_map_name_request(name, now)?;
        Ok(())
    }

    /// Requests world-map overlay items of the given [`MapItemType`] (avatar
    /// locations, telehubs, land for sale, events) via `MapItemRequest`.
    /// `region_handle` of 0 targets the current region; any other handle targets
    /// that region. The reply arrives as an [`Event::MapItems`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_map_items(
        &mut self,
        item_type: MapItemType,
        region_handle: RegionHandle,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_map_item_request(item_type.to_u32(), region_handle.0, now)?;
        Ok(())
    }

    /// Requests the world-map image-tile layers via `MapLayerRequest`. The reply
    /// arrives as an [`Event::MapLayers`], giving the textures and the grid
    /// rectangles they cover (complementing the per-region detail from
    /// [`Session::request_map_blocks`]).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_map_layer(&mut self, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_map_layer_request(now)?;
        Ok(())
    }

    /// Files an abuse / bug report over the legacy `UserReport` UDP message.
    /// Fire-and-forget; there is no reply. On Second Life prefer the
    /// `SendUserReport` capability ([`Command::SendAbuseReportViaCaps`](crate::Command::SendAbuseReportViaCaps),
    /// driven by the runtimes); the UDP path is the fallback (and the only path
    /// OpenSim implements).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the report fails to encode.
    pub fn send_abuse_report(&mut self, report: &AbuseReport, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_user_report(report, now)?;
        Ok(())
    }

    /// Emails a snapshot postcard over the `SendPostcard` UDP message (the
    /// referenced snapshot asset must already be uploaded). Fire-and-forget;
    /// there is no reply.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the postcard fails to encode.
    pub fn send_postcard(&mut self, postcard: &Postcard, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_postcard(postcard, now)?;
        Ok(())
    }

    /// All cached scene objects across the current region *and* every
    /// neighbouring region a child circuit is streaming (from `ObjectUpdate` /
    /// `ObjectUpdateCompressed`, kept current by motion updates). Each
    /// [`Object`] carries its [`region_handle`](Object::region_handle); a sim's
    /// objects are dropped when its circuit goes away.
    pub fn objects(&self) -> impl Iterator<Item = &Object> {
        self.world.objects()
    }

    /// All cached scene objects in the region identified by `region_handle`.
    pub fn objects_in_region(&self, region_handle: RegionHandle) -> impl Iterator<Item = &Object> {
        self.objects()
            .filter(move |object| object.region_handle == region_handle)
    }

    /// Looks up a cached scene object by its [`ScopedObjectId`] — the
    /// region-local id paired with the circuit it belongs to. Resolves against
    /// that exact circuit instance (the current region *or* any neighbour a
    /// child circuit is streaming), so an id captured on a now-torn-down circuit
    /// returns `None` rather than aliasing whatever shares its numeric id on the
    /// current circuit. Build one from an [`Object`] via
    /// [`Object::scoped_id`](crate::Object::scoped_id), or from
    /// [`Session::root_circuit_id`] plus a raw id.
    #[must_use]
    pub fn object(&self, id: ScopedObjectId) -> Option<&Object> {
        self.world.object(id)
    }

    /// Whether the cached object with global id `key` is a **temporary**
    /// attachment — one a script attached rather than one worn from inventory
    /// ([`Object::is_temp_attachment`]).
    ///
    /// `false` for an object this session has never streamed, which is the
    /// reference's answer too: its own test starts from a viewer-object lookup
    /// and treats a miss as "not excluded" (`llviewermessage.cpp`'s
    /// `(!chatter) || …` or-chain).
    #[must_use]
    pub fn is_temp_attachment(&self, key: ObjectKey) -> bool {
        self.object_by_full_id(key)
            .is_some_and(Object::is_temp_attachment)
    }

    /// All cached terrain patches across the current region *and* every
    /// neighbouring region a child circuit is streaming (decoded from
    /// `LayerData`). Includes every layer (LAND/WATER/WIND/CLOUD); filter on
    /// [`TerrainPatch::layer`] for a specific one. A sim's patches are dropped
    /// when its circuit goes away.
    pub fn terrain_patches(&self) -> impl Iterator<Item = &TerrainPatch> {
        self.world.terrain_patches()
    }

    /// All cached terrain patches in the region identified by `region_handle`.
    pub fn terrain_patches_in_region(
        &self,
        region_handle: RegionHandle,
    ) -> impl Iterator<Item = &TerrainPatch> {
        self.terrain_patches()
            .filter(move |patch| patch.region_handle == region_handle)
    }

    /// The ground height (metres) at region-local cell (`x`, `y`) in the region
    /// the agent is currently in (the root circuit), from the cached LAND
    /// terrain, or `None` if that patch has not been received. `x`/`y` are
    /// integer metres within the region (`0..region_size`). Standard regions use
    /// 16-metre LAND patches; for variable ("extended") regions use
    /// [`Session::terrain_patches`] and each patch's own [`TerrainPatch::size`].
    #[must_use]
    pub fn terrain_height(&self, x: u32, y: u32) -> Option<f32> {
        let root = self.circuit.as_ref().map(|circuit| circuit.id)?;
        let cache = self.world.terrain_in(root)?;
        // LAND patches on a standard region are 16×16; locate the patch by its
        // grid position then the cell within it (16 is a non-zero literal).
        let patch = cache.get(&(TerrainLayerType::Land.code(), x / 16, y / 16, 0))?;
        patch.value(x % 16, y % 16)
    }

    /// Re-emits [`Event::ObjectUpdated`] for each cached object named, with no
    /// wire traffic.
    ///
    /// The session keeps every streamed [`Object`] and keeps it current from the
    /// motion updates that arrive regardless of what a consumer chose to render,
    /// so a consumer that dropped part of its own scene mirror on purpose — a
    /// client-side derender or render filter being switched off — can rebuild it
    /// from here instead of asking the simulator again. That matters beyond the
    /// saved round trip: `RequestMultipleObjects` is resolved against **prims**,
    /// so it cannot bring an **avatar** back, while this can.
    ///
    /// Ids with no cached object (a circuit that went away, an object the
    /// simulator killed) are skipped.
    pub fn resend_cached_objects(&mut self, local_ids: &[ScopedObjectId]) {
        for id in local_ids {
            let Some(object) = self.object(*id).cloned() else {
                continue;
            };
            self.events
                .push_back(Event::ObjectUpdated(Box::new(object)));
        }
    }

    /// Requests the full `ObjectUpdate` for the given region-local ids via
    /// `RequestMultipleObjects` (a "full" cache miss). Useful to (re)fetch
    /// objects seen only as cached/terse stubs, or to repopulate after a gap.
    ///
    /// Simulators resolve this against **prims only**, so it cannot restore an
    /// avatar — see [`Session::resend_cached_objects`] above.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_objects(
        &mut self,
        local_ids: &[ScopedObjectId],
        now: Instant,
    ) -> Result<(), Error> {
        for (scope, local_ids) in self.group_by_circuit(local_ids)? {
            let circuit = self.circuit_for_scope(scope)?;
            circuit.send_request_multiple_objects(&local_ids, now)?;
        }
        Ok(())
    }

    /// Requests an object's extended properties by selecting it (`ObjectSelect`).
    /// The simulator replies with `ObjectProperties`, surfaced as
    /// [`Event::ObjectProperties`] (and merged into the cached [`Object`]). Pair
    /// with [`Session::deselect_objects`] to release the selection afterwards.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_object_properties(
        &mut self,
        local_ids: &[ScopedObjectId],
        now: Instant,
    ) -> Result<(), Error> {
        for (scope, local_ids) in self.group_by_circuit(local_ids)? {
            let circuit = self.circuit_for_scope(scope)?;
            circuit.send_object_select(&local_ids, now)?;
        }
        Ok(())
    }

    /// Deselects objects previously selected with
    /// [`Session::request_object_properties`] (`ObjectDeselect`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn deselect_objects(
        &mut self,
        local_ids: &[ScopedObjectId],
        now: Instant,
    ) -> Result<(), Error> {
        for (scope, local_ids) in self.group_by_circuit(local_ids)? {
            let circuit = self.circuit_for_scope(scope)?;
            circuit.send_object_deselect(&local_ids, now)?;
        }
        Ok(())
    }

    // Object interaction & editing (#17) -----------------------------------
    //
    // An object is named by its [`ScopedObjectId`] (from [`Session::objects`] /
    // an object event), which carries the [`CircuitId`] of the circuit it was
    // learned on. These ops are sent on *that* circuit — the root region or a
    // neighbour's child circuit — so they work on objects across a region
    // border just as in the region the avatar stands in (this is what the
    // viewer does: it grabs/edits on the object's own region). Operations that
    // create rather than name an existing object (e.g. [`Session::rez_object`])
    // act on the current (root) region instead. Each sends a single reliable
    // message. Edit and rez operations require the appropriate object/parcel
    // permissions on the grid; the simulator silently ignores a request the
    // agent is not allowed to make.

    /// Touches (left-clicks) the object `local_id`: sends an `ObjectGrab` and an
    /// immediate `ObjectDeGrab` with no drag in between, which is what triggers
    /// a script's `touch_start`/`touch_end` (and a `CLICK_ACTION_*` such as buy
    /// or pay). For a press-drag-release interaction use [`Session::grab_object`],
    /// [`Session::grab_object_update`], and [`Session::degrab_object`] instead.
    ///
    /// `surface` says where on the object the touch landed — a renderer that
    /// picked the object with a ray passes it so the script's `llDetectedTouch*`
    /// functions have something to report; a caller that only knows the object's
    /// id (a scripted touch, a test) passes [`None`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if a request fails to encode.
    pub fn touch_object(
        &mut self,
        local_id: ScopedObjectId,
        surface: Option<&SurfaceInfo>,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(local_id.circuit)?;
        let local_id = local_id.id;
        circuit.send_object_grab(local_id, ZERO_VECTOR, surface, now)?;
        circuit.send_object_degrab(local_id, surface, now)?;
        Ok(())
    }

    /// Begins grabbing the object `local_id` (an `ObjectGrab`) with the given
    /// grab offset from the object's centre. Follow with
    /// [`Session::grab_object_update`] to drag and [`Session::degrab_object`] to
    /// release. `surface` is the picked point, as for [`Session::touch_object`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn grab_object(
        &mut self,
        local_id: ScopedObjectId,
        grab_offset: Vector,
        surface: Option<&SurfaceInfo>,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(local_id.circuit)?;
        let local_id = local_id.id;
        circuit.send_object_grab(local_id, grab_offset, surface, now)?;
        Ok(())
    }

    /// Updates an in-progress grab (an `ObjectGrabUpdate`) as the avatar drags
    /// the object identified by its persistent `object_id` (not its local id) to
    /// `grab_position`. `time_since_last` is milliseconds since the previous
    /// update, and `surface` is the *current* picked point — the reference viewer
    /// re-picks it on every drag step, so a script watching `llDetectedTouchST`
    /// during `touch` sees the cursor move across the surface.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn grab_object_update(
        &mut self,
        object_id: ObjectKey,
        grab_offset_initial: Vector,
        grab_position: Vector,
        time_since_last: u32,
        surface: Option<&SurfaceInfo>,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_object(object_id)?;
        circuit.send_object_grab_update(
            object_id,
            grab_offset_initial,
            grab_position,
            time_since_last,
            surface,
            now,
        )?;
        Ok(())
    }

    /// Releases a grab on the object `local_id` (an `ObjectDeGrab`), reporting the
    /// point the release landed on in `surface` (as for [`Session::touch_object`]).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn degrab_object(
        &mut self,
        local_id: ScopedObjectId,
        surface: Option<&SurfaceInfo>,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(local_id.circuit)?;
        let local_id = local_id.id;
        circuit.send_object_degrab(local_id, surface, now)?;
        Ok(())
    }

    /// Rezzes (creates) a new primitive described by `shape` (an `ObjectAdd`);
    /// `group_id` is the group the new object is set to (`None` for none). The
    /// new object arrives as an [`Event::ObjectAdded`]. Build `shape`
    /// from [`PrimShape::cube`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn rez_object(
        &mut self,
        shape: &PrimShape,
        group_id: Option<GroupKey>,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_object_add(shape, group_id, now)?;
        Ok(())
    }

    /// Duplicates the objects `local_ids` (an `ObjectDuplicate`), offsetting the
    /// copies by `offset` metres; `group_id` is the group the copies are set to.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn duplicate_objects(
        &mut self,
        local_ids: &[ScopedObjectId],
        offset: Vector,
        group_id: Option<GroupKey>,
        now: Instant,
    ) -> Result<(), Error> {
        for (scope, local_ids) in self.group_by_circuit(local_ids)? {
            let circuit = self.circuit_for_scope(scope)?;
            circuit.send_object_duplicate(&local_ids, offset.clone(), group_id, now)?;
        }
        Ok(())
    }

    /// Force-deletes the objects `local_ids` (an `ObjectDelete`). This is the
    /// reference viewer's *force-delete* path (its only use of `ObjectDelete`)
    /// and generally needs estate/god powers; many simulators — including stock
    /// OpenSim, which has no `ObjectDelete` handler — ignore it. For an ordinary,
    /// portable delete-to-trash use [`Session::derez_objects`] with
    /// [`DeRezDestination::Trash`] and the agent's trash folder id (from the
    /// login inventory skeleton). Removed objects arrive as
    /// [`Event::ObjectRemoved`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn delete_objects(
        &mut self,
        local_ids: &[ScopedObjectId],
        now: Instant,
    ) -> Result<(), Error> {
        for (scope, local_ids) in self.group_by_circuit(local_ids)? {
            let circuit = self.circuit_for_scope(scope)?;
            circuit.send_object_delete(&local_ids, now)?;
        }
        Ok(())
    }

    /// Derezzes the objects `local_ids` (a `DeRezObject`) to `destination` (take
    /// to inventory, return, trash, …). The `destination` carries its own target
    /// folder, item, or task id where one applies; `transaction_id` is a
    /// caller-chosen id correlating any resulting inventory update; `group_id` is
    /// the active group (use [`Uuid::nil`] for none).
    ///
    /// A take of more than 250 objects goes out in several packets, each naming
    /// the transaction, the packet count and its own number, as the reference
    /// sends it.
    ///
    /// # Errors
    ///
    /// Returns [`Error::MixedCircuits`] if `local_ids` are in more than one
    /// region (the simulator acts only on its own objects, and the reference
    /// refuses the same way), [`Error::NoCircuit`] if no circuit is established
    /// yet, or [`Error::Wire`] if the request fails to encode — including a take
    /// of more objects than the 254 packets one take may span carry
    /// ([`WireError::TooManyBlocks`](sl_wire::WireError::TooManyBlocks)).
    pub fn derez_objects(
        &mut self,
        local_ids: &[ScopedObjectId],
        destination: DeRezDestination,
        transaction_id: TransactionId,
        group_id: Option<GroupKey>,
        now: Instant,
    ) -> Result<(), Error> {
        let Some((scope, local_ids)) = split_scoped_object_ids(local_ids)? else {
            return Ok(());
        };
        let circuit = self.circuit_for_scope(scope)?;
        circuit.send_derez_object(&local_ids, destination, transaction_id.get(), group_id, now)?;
        Ok(())
    }

    /// Moves, rotates, and/or scales the object `local_id` (a
    /// `MultipleObjectUpdate`) according to `transform`. Only the components set
    /// in `transform` are changed. The resulting motion arrives as an
    /// [`Event::ObjectUpdated`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn update_object(
        &mut self,
        local_id: ScopedObjectId,
        transform: &ObjectTransform,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(local_id.circuit)?;
        let local_id = local_id.id;
        circuit.send_multiple_object_update(local_id, transform, now)?;
        Ok(())
    }

    /// Moves the object `local_id` to the region-local `position`. A convenience
    /// wrapper over [`Session::update_object`]; `group` moves the whole linkset.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn set_object_position(
        &mut self,
        local_id: ScopedObjectId,
        position: Vector,
        group: bool,
        now: Instant,
    ) -> Result<(), Error> {
        self.update_object(
            local_id,
            &ObjectTransform {
                position: Some(position),
                group,
                ..ObjectTransform::default()
            },
            now,
        )
    }

    /// Rotates the object `local_id` to `rotation`. A convenience wrapper over
    /// [`Session::update_object`]; `group` rotates the whole linkset.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn set_object_rotation(
        &mut self,
        local_id: ScopedObjectId,
        rotation: Rotation,
        group: bool,
        now: Instant,
    ) -> Result<(), Error> {
        self.update_object(
            local_id,
            &ObjectTransform {
                rotation: Some(rotation),
                group,
                ..ObjectTransform::default()
            },
            now,
        )
    }

    /// Resizes the object `local_id` to `scale` metres. A convenience wrapper
    /// over [`Session::update_object`]; `group` scales the whole linkset and
    /// `uniform` scales proportionally about the centre.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn set_object_scale(
        &mut self,
        local_id: ScopedObjectId,
        scale: Vector,
        group: bool,
        uniform: bool,
        now: Instant,
    ) -> Result<(), Error> {
        self.update_object(
            local_id,
            &ObjectTransform {
                scale: Some(scale),
                group,
                uniform,
                ..ObjectTransform::default()
            },
            now,
        )
    }

    /// Renames the object `local_id` (an `ObjectName`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn set_object_name(
        &mut self,
        local_id: ScopedObjectId,
        name: &str,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(local_id.circuit)?;
        let local_id = local_id.id;
        circuit.send_object_name(local_id, name, now)?;
        Ok(())
    }

    /// Re-describes the object `local_id` (an `ObjectDescription`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn set_object_description(
        &mut self,
        local_id: ScopedObjectId,
        description: &str,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(local_id.circuit)?;
        let local_id = local_id.id;
        circuit.send_object_description(local_id, description, now)?;
        Ok(())
    }

    /// Sets the left-click behaviour of the object `local_id` (an
    /// `ObjectClickAction`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn set_object_click_action(
        &mut self,
        local_id: ScopedObjectId,
        action: ClickAction,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(local_id.circuit)?;
        let local_id = local_id.id;
        circuit.send_object_click_action(local_id, action, now)?;
        Ok(())
    }

    /// Sets the physical material of the object `local_id` (an `ObjectMaterial`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn set_object_material(
        &mut self,
        local_id: ScopedObjectId,
        material: Material,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(local_id.circuit)?;
        let local_id = local_id.id;
        circuit.send_object_material(local_id, material, now)?;
        Ok(())
    }

    /// Sets the physics/temporary/phantom flags of the object `local_id` (an
    /// `ObjectFlagUpdate`), and with `physics` its physics shape type and
    /// material: the message's `ExtraPhysics` block, the reference's
    /// `LLViewerObject::updateFlags(true)`. OpenSim applies that block
    /// **instead of** the flags when it is present, so a physics edit should
    /// carry the flags the object already has.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn set_object_flags(
        &mut self,
        local_id: ScopedObjectId,
        flags: &ObjectFlagSettings,
        physics: Option<&ObjectPhysicsData>,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(local_id.circuit)?;
        let local_id = local_id.id;
        circuit.send_object_flag_update(local_id, flags, physics, now)?;
        Ok(())
    }

    /// Sets the path/profile geometry of the object `local_id` (an `ObjectShape`).
    /// The `shape` fields are the quantized wire values (see [`PrimShapeParams`]);
    /// read an object's current geometry from
    /// [`Object::shape`](crate::Object::shape).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn set_object_shape(
        &mut self,
        local_id: ScopedObjectId,
        shape: &PrimShapeParams,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(local_id.circuit)?;
        let local_id = local_id.id;
        circuit.send_object_shape(local_id, shape, now)?;
        Ok(())
    }

    /// Sets the per-face textures of the object `local_id` (an `ObjectImage`).
    /// `texture_entry` is the new [`TextureEntry`] — build one with a single
    /// [`TextureFace`](crate::TextureFace) to retexture every face uniformly, or
    /// one face per prim face to set them individually. `media_url` is the legacy
    /// parcel-media URL ([`None`] for none).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn set_object_image(
        &mut self,
        local_id: ScopedObjectId,
        media_url: Option<&str>,
        texture_entry: &TextureEntry,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(local_id.circuit)?;
        let local_id = local_id.id;
        circuit.send_object_image(local_id, media_url.unwrap_or(""), texture_entry, now)?;
        Ok(())
    }

    /// Sets the complete extra-parameter state of the object `local_id` (an
    /// `ObjectExtraParams`): flexi/light/sculpt/mesh/light-image/render-material/
    /// reflection-probe. Every known subtype is sent, in-use when `params` carries
    /// it — so a subtype left [`None`] (or, for render materials, empty) in
    /// `params` is *cleared* on the object. Passing
    /// [`ObjectExtraParams::default`](crate::ObjectExtraParams) clears them all.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn set_object_extra_params(
        &mut self,
        local_id: ScopedObjectId,
        params: &ObjectExtraParams,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(local_id.circuit)?;
        let local_id = local_id.id;
        circuit.send_object_extra_params(local_id, params, now)?;
        Ok(())
    }

    /// Sets the group the objects `local_ids` are set to (an `ObjectGroup`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn set_object_group(
        &mut self,
        local_ids: &[ScopedObjectId],
        group_id: GroupKey,
        now: Instant,
    ) -> Result<(), Error> {
        for (scope, local_ids) in self.group_by_circuit(local_ids)? {
            let circuit = self.circuit_for_scope(scope)?;
            circuit.send_object_group(&local_ids, group_id, now)?;
        }
        Ok(())
    }

    /// Deeds the objects `local_ids` to the group `group_id` (an `ObjectOwner`
    /// with a nil owner and no god-override — the ordinary-resident deed). The
    /// simulator makes the group the owner; each object must already be *set*
    /// to that group ([`set_object_group`](Self::set_object_group)), owned by
    /// the agent, and transferable — deeding is **irreversible** for a plain
    /// resident.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn deed_objects_to_group(
        &mut self,
        local_ids: &[ScopedObjectId],
        group_id: GroupKey,
        now: Instant,
    ) -> Result<(), Error> {
        for (scope, local_ids) in self.group_by_circuit(local_ids)? {
            let circuit = self.circuit_for_scope(scope)?;
            circuit.send_object_owner(&local_ids, None, Some(group_id), now)?;
        }
        Ok(())
    }

    /// Makes `owner` the owner of the objects `local_ids`, whoever owns them
    /// now, setting them to `group_id` (an `ObjectOwner` with `Override` set:
    /// the reference's god Force Owner). A grid acts on it only for an agent in
    /// god mode.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn force_object_owner(
        &mut self,
        local_ids: &[ScopedObjectId],
        owner: AgentKey,
        group_id: Option<GroupKey>,
        now: Instant,
    ) -> Result<(), Error> {
        for (scope, local_ids) in self.group_by_circuit(local_ids)? {
            let circuit = self.circuit_for_scope(scope)?;
            circuit.send_object_owner(&local_ids, Some(owner), group_id, now)?;
        }
        Ok(())
    }

    /// Sets or clears the `mask` permission bits of the `field` mask on the
    /// objects `local_ids` (an `ObjectPermissions`). The `mask` is a typed
    /// [`Permissions`] set (e.g. [`Permissions::COPY`]` | `[`Permissions::MODIFY`]);
    /// `set` adds those bits when true and removes them when false.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn set_object_permissions(
        &mut self,
        local_ids: &[ScopedObjectId],
        field: PermissionField,
        set: bool,
        mask: Permissions,
        now: Instant,
    ) -> Result<(), Error> {
        for (scope, local_ids) in self.group_by_circuit(local_ids)? {
            let circuit = self.circuit_for_scope(scope)?;
            circuit.send_object_permissions(&local_ids, field, set, mask, now)?;
        }
        Ok(())
    }

    /// Sets the sale type and price of the object `local_id` (an
    /// `ObjectSaleInfo`). A price of 0 with [`SaleType::NotForSale`] takes it off
    /// sale.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn set_object_for_sale(
        &mut self,
        local_id: ScopedObjectId,
        sale_type: SaleType,
        sale_price: Option<LindenAmount>,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(local_id.circuit)?;
        let local_id = local_id.id;
        circuit.send_object_sale_info(local_id, sale_type, sale_price, now)?;
        Ok(())
    }

    /// Sets the search/category code of the object `local_id` (an
    /// `ObjectCategory`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn set_object_category(
        &mut self,
        local_id: ScopedObjectId,
        category: u32,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(local_id.circuit)?;
        let local_id = local_id.id;
        circuit.send_object_category(local_id, category, now)?;
        Ok(())
    }

    /// Toggles whether the object `local_id` is listed in search (an
    /// `ObjectIncludeInSearch`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn set_object_include_in_search(
        &mut self,
        local_id: ScopedObjectId,
        include: bool,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(local_id.circuit)?;
        let local_id = local_id.id;
        circuit.send_object_include_in_search(local_id, include, now)?;
        Ok(())
    }

    /// Links the objects `local_ids` into one linkset (an `ObjectLink`). The
    /// first id becomes the root prim; the rest become its children. A linkset
    /// larger than one message carries is linked in several, each opening with
    /// the root.
    ///
    /// # Errors
    ///
    /// Returns [`Error::MixedCircuits`] if `local_ids` are in more than one
    /// region (the simulator acts only on its own objects, and the reference
    /// refuses the same way), [`Error::NoCircuit`] if no circuit is established
    /// yet, or [`Error::Wire`] if the request fails to encode.
    pub fn link_objects(
        &mut self,
        local_ids: &[ScopedObjectId],
        now: Instant,
    ) -> Result<(), Error> {
        let Some((scope, local_ids)) = split_scoped_object_ids(local_ids)? else {
            return Ok(());
        };
        let circuit = self.circuit_for_scope(scope)?;
        circuit.send_object_link(&local_ids, now)?;
        Ok(())
    }

    /// Unlinks the objects `local_ids` from their linksets (an `ObjectDelink`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established yet, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn delink_objects(
        &mut self,
        local_ids: &[ScopedObjectId],
        now: Instant,
    ) -> Result<(), Error> {
        for (scope, local_ids) in self.group_by_circuit(local_ids)? {
            let circuit = self.circuit_for_scope(scope)?;
            circuit.send_object_delink(&local_ids, now)?;
        }
        Ok(())
    }

    /// Resolves region-local object ids to their persistent full ids
    /// ([`ObjectKey`]) from `scope`'s object cache, skipping any not currently
    /// cached. Used by the object undo / redo sends, whose wire form
    /// (`Undo` / `Redo`) addresses objects by full id rather than region-local
    /// id (mirroring the reference's `packObjectID`, which packs `mID`).
    fn resolve_full_ids(&self, scope: CircuitId, ids: &[RegionLocalObjectId]) -> Vec<ObjectKey> {
        let Some(cache) = self.world.objects_in(scope) else {
            return Vec::new();
        };
        ids.iter()
            .filter_map(|id| cache.get(id).map(|object| object.full_id))
            .collect()
    }

    /// Undoes the last edit on `local_ids` via `Undo`: the simulator keeps a
    /// per-object edit history and reverts each named object one step. There is
    /// no client-side undo ledger — this matches the reference viewer's
    /// `LLSelectMgr::undo`, which likewise only sends the object ids. Objects not
    /// currently in the cache are skipped; if none resolve, nothing is sent.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established,
    /// [`Error::UnknownCircuit`] if an id is stale, or [`Error::Wire`] if the
    /// request fails to encode. Objects in several regions are sent one
    /// message per region.
    pub fn undo_objects(
        &mut self,
        local_ids: &[ScopedObjectId],
        now: Instant,
    ) -> Result<(), Error> {
        for (scope, ids) in self.group_by_circuit(local_ids)? {
            let object_ids = self.resolve_full_ids(scope, &ids);
            if object_ids.is_empty() {
                continue;
            }
            let circuit = self.circuit_for_scope(scope)?;
            circuit.send_undo(&object_ids, now)?;
        }
        Ok(())
    }

    /// Redoes the last undone edit on `local_ids` via `Redo` — the inverse of
    /// [`Session::undo_objects`], again driven entirely by the simulator's
    /// per-object history.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established,
    /// [`Error::UnknownCircuit`] if an id is stale, or [`Error::Wire`] if the
    /// request fails to encode. Objects in several regions are sent one
    /// message per region.
    pub fn redo_objects(
        &mut self,
        local_ids: &[ScopedObjectId],
        now: Instant,
    ) -> Result<(), Error> {
        for (scope, ids) in self.group_by_circuit(local_ids)? {
            let object_ids = self.resolve_full_ids(scope, &ids);
            if object_ids.is_empty() {
                continue;
            }
            let circuit = self.circuit_for_scope(scope)?;
            circuit.send_redo(&object_ids, now)?;
        }
        Ok(())
    }

    /// Enters a teleport the **simulator** initiated (a remote `TeleportStart`
    /// or a `TeleportFinish` with no request of ours): arms the teleport
    /// timeout and moves to `Teleporting` with an unknown target, so the
    /// finish that follows is honoured exactly like one we asked for. Only an
    /// `Active` session (or one whose crossing is still finalizing) can enter;
    /// returns whether it did.
    fn enter_remote_teleport(&mut self, now: Instant) -> bool {
        match self.state {
            SessionState::Active => {}
            SessionState::AwaitingHandshake => self.complete_arrival(now),
            _ => return false,
        }
        let Some(circuit) = self.circuit.as_mut() else {
            return false;
        };
        circuit.timers.teleport = Some(deadline(now, TELEPORT_TIMEOUT));
        self.teleport = TeleportPhase::Requested {
            target: None,
            start_seen: false,
        };
        self.state = SessionState::Teleporting;
        true
    }

    /// Records that the teleport in flight has had its `TeleportStart`, so
    /// that a failure after it opens no window for a straggler.
    const fn teleport_start_arrived(&mut self) {
        if let TeleportPhase::Requested { start_seen, .. } = &mut self.teleport {
            *start_seen = true;
        }
    }

    /// Whether a `TeleportFinish` naming `destination` belongs to a teleport
    /// just refused over UDP. A finish with no destination, or for any other
    /// region, may be the grid really moving the agent and is never taken for
    /// the refused one.
    fn is_refused_teleports_finish(&self, destination: Option<RegionHandle>, now: Instant) -> bool {
        !matches!(self.state, SessionState::Teleporting)
            && self
                .refused_teleport
                .is_some_and(|refused| now < refused.until && destination == Some(refused.target))
    }

    /// Notes that a cancel went to the grid and may yet be answered.
    fn note_unanswered_cancel(&mut self, now: Instant) {
        let count = self
            .unanswered_cancels
            .filter(|cancels| now < cancels.until)
            .map_or(0, |cancels| cancels.count);
        self.unanswered_cancels = Some(UnansweredCancels {
            count: count.saturating_add(1),
            until: deadline(now, LATE_TELEPORT_START_WINDOW),
        });
    }

    /// Counts one cancel as answered; `false` if none was outstanding.
    fn take_unanswered_cancel(&mut self, now: Instant) -> bool {
        let Some(cancels) = self.unanswered_cancels.take() else {
            return false;
        };
        if now >= cancels.until {
            return false;
        }
        let count = cancels.count.saturating_sub(1);
        if count > 0 {
            self.unanswered_cancels = Some(UnansweredCancels { count, ..cancels });
        }
        true
    }

    /// Called as a teleport ends by failure or cancel, before its phase is
    /// cleared. If its `TeleportStart` has not arrived, that start may still be
    /// on its way, so watch for it: it must not begin a teleport of the grid's
    /// own that nothing ends. A teleport that ends after its start, or with
    /// none in flight, has no straggler, and the next start is a real one.
    fn expect_late_teleport_start(&mut self, now: Instant) {
        if matches!(self.state, SessionState::Teleporting)
            && matches!(
                self.teleport,
                TeleportPhase::Requested {
                    start_seen: false,
                    ..
                }
            )
        {
            self.late_teleport_start_until = Some(deadline(now, LATE_TELEPORT_START_WINDOW));
        }
    }

    /// The simulator refused or gave up on a teleport (`TeleportFailed`, over
    /// UDP or the event queue): leaves the teleporting state, drops a handover
    /// that was already under way and surfaces [`Event::TeleportFailed`]. The
    /// event is surfaced even with no teleport in flight, since a simulator
    /// also sends the message for a teleport it started itself.
    ///
    /// The answer to an earlier cancel is not about the teleport now in flight,
    /// so it leaves that teleport running and surfaces nothing.
    fn teleport_refused(
        &mut self,
        reason: String,
        alert_info: Option<AlertInfo>,
        via: TeleportFailedVia,
        now: Instant,
    ) {
        let answers_a_cancel = alert_info
            .as_ref()
            .is_some_and(|alert| alert.message.trim() == TELEPORT_CANCELLED_ALERT)
            && self.take_unanswered_cancel(now);
        if answers_a_cancel && matches!(self.state, SessionState::Teleporting) {
            tracing::debug!("the grid answered an earlier cancel; the current teleport goes on");
            return;
        }
        self.refused_teleport = match self.teleport {
            TeleportPhase::Requested {
                target: Some(target),
                ..
            } if via == TeleportFailedVia::Udp
                && matches!(self.state, SessionState::Teleporting)
                && self.pending_handover.is_none() =>
            {
                Some(RefusedTeleport {
                    target,
                    until: deadline(now, LATE_TELEPORT_START_WINDOW),
                })
            }
            _ => None,
        };
        self.expect_late_teleport_start(now);
        if matches!(self.state, SessionState::Teleporting) {
            self.abort_pending_handover(now);
            self.state = SessionState::Active;
            self.teleport = TeleportPhase::Idle;
            if let Some(circuit) = self.circuit.as_mut() {
                circuit.timers.teleport = None;
            }
        }
        self.events
            .push_back(Event::TeleportFailed { reason, alert_info });
    }

    /// Requests an in-world teleport to `position` (region-local) in the region
    /// identified by `region_handle`, looking towards `look_at`. On success the
    /// session re-establishes its circuit at the destination simulator and emits
    /// [`Event::RegionChanged`]; on failure it emits [`Event::TeleportFailed`]
    /// and stays connected to the current region.
    ///
    /// If a teleport is already in progress, this **supersedes** it: the
    /// in-flight teleport is cancelled ([`Session::cancel_teleport`]) before the
    /// new one is requested, matching the reference viewer's "a new teleport
    /// replaces the current one" behaviour.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NotActive`] if the session is neither active nor already
    /// teleporting (e.g. mid-handover), [`Error::NoCircuit`] if no circuit is
    /// established, or [`Error::Wire`] if the request fails to encode.
    pub fn teleport_to(
        &mut self,
        region_handle: RegionHandle,
        position: RegionCoordinates,
        look_at: Vector,
        now: Instant,
    ) -> Result<(), Error> {
        match self.state {
            SessionState::Active => {}
            // A new teleport request supersedes an in-progress one (the reference
            // viewer lets a fresh teleport replace the current one): cancel the old
            // cleanly first — `TeleportCancel` to the simulator, disarm the timeout,
            // drop the pending destination, reset the phase to idle — then request
            // the new one from the now-active state. Without this the second
            // request would be rejected and the first would linger.
            //
            // Unlike a plain cancel this also gives up a handover whose
            // destination has not confirmed: the reference viewer lets a new
            // teleport through in that state because it is the way out of a
            // stuck one.
            SessionState::Teleporting => self.abandon_teleport(now)?,
            // A crossing (or login) is still finalizing (`AwaitingHandshake`).
            // Force it to complete — the destination circuit is already the root
            // and the confirming handshake was merely lost — then teleport from
            // the now-`Active` state, so a teleport issued the instant after a
            // crossing is not spuriously rejected.
            SessionState::AwaitingHandshake => self.complete_arrival(now),
            _ => return Err(Error::NotActive),
        }
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        // The wire `TeleportLocationRequest` carries a plain vector; unwrap the
        // typed region-local coordinates at the codec boundary.
        let position = Vector {
            x: position.x(),
            y: position.y(),
            z: position.z(),
        };
        circuit.send_teleport_location_request(region_handle.0, position, look_at, now)?;
        circuit.timers.teleport = Some(deadline(now, TELEPORT_TIMEOUT));
        self.teleport = TeleportPhase::Requested {
            target: Some(region_handle),
            start_seen: false,
        };
        self.state = SessionState::Teleporting;
        Ok(())
    }

    /// Requests a teleport to a landmark (`TeleportLandmarkRequest`). `landmark`
    /// is the landmark inventory item's *asset* id, or `None` to teleport to the
    /// agent's home location (the wire `LandmarkID` is then nil). On success the
    /// session re-establishes its circuit at the destination simulator and emits
    /// [`Event::RegionChanged`]; on failure it emits [`Event::TeleportFailed`].
    /// The destination region handle is unknown until the `TeleportFinish`
    /// arrives, so the in-flight teleport phase carries no target hint.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NotActive`] if the session is not in the active state,
    /// [`Error::NoCircuit`] if no circuit is established, or [`Error::Wire`] if
    /// the request fails to encode.
    pub fn teleport_via_landmark(
        &mut self,
        landmark: Option<AssetKey>,
        now: Instant,
    ) -> Result<(), Error> {
        if !matches!(self.state, SessionState::Active) {
            return Err(Error::NotActive);
        }
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_teleport_landmark_request(landmark, now)?;
        circuit.timers.teleport = Some(deadline(now, TELEPORT_TIMEOUT));
        // A landmark teleport's destination is resolved sim-side; the
        // authoritative handle arrives with the TeleportFinish.
        self.teleport = TeleportPhase::Requested {
            target: None,
            start_seen: false,
        };
        self.state = SessionState::Teleporting;
        Ok(())
    }

    /// Cancels an in-progress teleport (`TeleportCancel`). If the session is
    /// currently teleporting it returns to the active state and disarms the
    /// teleport timeout; if no teleport is in flight the message is still sent
    /// but has no local effect.
    ///
    /// Once the `TeleportFinish` has arrived this does nothing. The grid has
    /// already moved the agent and does not check for a cancel after that, so
    /// staying behind would strand the session in a region the agent has left,
    /// and the reference viewer offers no Cancel at that point either. The
    /// teleport timeout still guards a destination that never confirms.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn cancel_teleport(&mut self, now: Instant) -> Result<(), Error> {
        if self.pending_handover.is_some() {
            tracing::debug!("not cancelling a teleport the grid has already carried out");
            return Ok(());
        }
        self.abandon_teleport(now)
    }

    /// Tells the grid the teleport in flight is off and returns to the source
    /// region, dropping any handover that was under way.
    fn abandon_teleport(&mut self, now: Instant) -> Result<(), Error> {
        // Send `TeleportCancel` on the (still-live source) root circuit.
        self.circuit
            .as_mut()
            .ok_or(Error::NoCircuit)?
            .send_teleport_cancel(now)?;
        self.expect_late_teleport_start(now);
        if matches!(self.state, SessionState::Teleporting) {
            self.note_unanswered_cancel(now);
            self.abort_pending_handover(now);
            if let Some(circuit) = self.circuit.as_mut() {
                circuit.timers.teleport = None;
            }
            self.teleport = TeleportPhase::Idle;
            self.state = SessionState::Active;
        }
        Ok(())
    }

    /// Records a start location (`SetStartLocationRequest`): stores `position`
    /// and `look_at` (region-local) as the named [`StartLocationSlot`]. The
    /// everyday use is [`StartLocationSlot::Home`] ("set home to here"). The
    /// simulator fills in the region name, so none is taken here.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn set_start_location(
        &mut self,
        slot: StartLocationSlot,
        position: RegionCoordinates,
        look_at: Vector,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        // The wire blocks carry plain vectors; unwrap the typed region-local
        // coordinates at the codec boundary.
        let position = Vector {
            x: position.x(),
            y: position.y(),
            z: position.z(),
        };
        circuit.send_set_start_location_request(slot, position, look_at, now)?;
        Ok(())
    }

    /// Polls for a fresh `AgentDataUpdate` (`AgentDataUpdateRequest`) without
    /// changing any agent data. The reply arrives as the already-handled
    /// active-group update.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_agent_data_update(&mut self, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_agent_data_update_request(now)?;
        Ok(())
    }

    /// Quits the session leaving the agent's in-world objects behind
    /// (`AgentQuitCopy`) — the "crash quit" the reference viewer sends so a
    /// subsequent login can recover rezzed objects. Sends the message only; the
    /// caller still drives the local shutdown (e.g. [`Session::initiate_logout`]
    /// is the clean alternative).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn quit_copy(&mut self, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_agent_quit_copy(now)?;
        Ok(())
    }

    /// Toggles simulator-side velocity interpolation of object motion
    /// (`VelocityInterpolateOn` / `VelocityInterpolateOff`): when enabled the
    /// simulator smooths object positions between updates from their velocities.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn set_velocity_interpolation(&mut self, enabled: bool, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        if enabled {
            circuit.send_velocity_interpolate_on(now)?;
        } else {
            circuit.send_velocity_interpolate_off(now)?;
        }
        Ok(())
    }

    /// Requests the agent's own account contact preferences
    /// (`UserInfoRequest`). The reply arrives as [`Event::UserInfo`] carrying the
    /// IM-via-email flag, directory visibility, and the email address on file.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_user_info(&mut self, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_user_info_request(now)?;
        Ok(())
    }

    /// Updates the agent's account contact preferences (`UpdateUserInfo`):
    /// whether offline instant messages are forwarded to email (`im_via_email`)
    /// and the directory/search visibility (`directory_visibility`). Mirrors the
    /// writable fields of [`Event::UserInfo`]; the email address itself is not
    /// settable over UDP (the wire message carries no email field), so it is
    /// left unchanged.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn update_user_info(
        &mut self,
        im_via_email: bool,
        directory_visibility: DirectoryVisibility,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_update_user_info(im_via_email, directory_visibility.to_wire(), now)?;
        Ok(())
    }

    /// Triggers a one-shot spatial sound (`SoundTrigger`): plays `sound` at
    /// `position` (region-local to `region_handle`) with linear `gain`
    /// (`0.0`..=`1.0`). This is the viewer→sim counterpart of the inbound
    /// [`Event::SoundTrigger`]; the simulator fills in the owner/object ids, so
    /// only the asset, gain, and location are supplied. Sent unreliably, as the
    /// reference viewer does.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn trigger_sound(
        &mut self,
        sound: AssetKey,
        gain: f32,
        region_handle: RegionHandle,
        position: RegionCoordinates,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        // The wire block carries a plain vector; unwrap the typed region-local
        // coordinates at the codec boundary.
        let position = Vector {
            x: position.x(),
            y: position.y(),
            z: position.z(),
        };
        circuit.send_sound_trigger(sound, gain, region_handle.0, position, now)?;
        Ok(())
    }

    /// Requests that the simulator grant (`godlike = true`) or drop (`false`)
    /// god powers for this agent via `RequestGodlikePowers`. The grant arrives
    /// as [`Event::GodlikePowersGranted`]. The agent must actually hold god
    /// rights on the grid for the request to succeed.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn request_godlike_powers(&mut self, godlike: bool, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_request_godlike_powers(godlike, now)?;
        Ok(())
    }

    /// Ejects `target` from the agent's land via `EjectUser`, optionally also
    /// banning them from the parcel (`action`). The agent must own or manage
    /// the land the target is standing on, in the region at `region` (`None`:
    /// the agent's own).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established,
    /// [`Error::UnknownCircuit`] if none reaches `region`, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn eject_user(
        &mut self,
        target: AgentKey,
        action: EjectAction,
        region: Option<RegionHandle>,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_region(region)?;
        circuit.send_eject_user(target.uuid(), action.to_wire(), now)?;
        Ok(())
    }

    /// Freezes or unfreezes `target` on the agent's land via `FreezeUser`
    /// (`action`). A frozen avatar cannot move or act until unfrozen (or until
    /// the freeze times out). The agent must own or manage the land, in the
    /// region at `region` (`None`: the agent's own).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established,
    /// [`Error::UnknownCircuit`] if none reaches `region`, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn freeze_user(
        &mut self,
        target: AgentKey,
        action: FreezeAction,
        region: Option<RegionHandle>,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_region(region)?;
        circuit.send_freeze_user(target.uuid(), action.to_wire(), now)?;
        Ok(())
    }

    /// Deletes (or returns) the objects `owner` has across the whole region via
    /// `SimWideDeletes`, filtered by `flags`. Needs estate-manager or god
    /// rights.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn sim_wide_deletes(
        &mut self,
        owner: AgentKey,
        flags: SimWideDeleteFlags,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_sim_wide_deletes(owner.uuid(), flags.to_wire(), now)?;
        Ok(())
    }

    /// Pushes god-tools region parameters via `GodUpdateRegionInfo` (`update`):
    /// the region name, estate ids, region flags, billing factor, land price,
    /// and teleport-redirect grid. The simulator overwrites these wholesale.
    /// Needs grid-god rights.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn god_update_region_info(
        &mut self,
        update: &GodRegionUpdate,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_god_update_region_info(update, now)?;
        Ok(())
    }

    /// Force-reassigns the ownership of the parcel `parcel` to `owner` via
    /// `ParcelGodForceOwner`. Needs grid-god rights.
    ///
    /// # Errors
    ///
    /// Returns [`Error::UnknownCircuit`] if `parcel`'s circuit has gone away, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn parcel_god_force_owner(
        &mut self,
        parcel: ScopedParcelId,
        owner: OwnerKey,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(parcel.circuit)?;
        circuit.send_parcel_god_force_owner(parcel.id, owner.uuid(), now)?;
        Ok(())
    }

    /// Marks the parcel `parcel` (and the content on it) as owned by the
    /// governor/maintenance account via `ParcelGodMarkAsContent`. Needs
    /// grid-god rights.
    ///
    /// # Errors
    ///
    /// Returns [`Error::UnknownCircuit`] if `parcel`'s circuit has gone away, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn parcel_god_mark_as_content(
        &mut self,
        parcel: ScopedParcelId,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(parcel.circuit)?;
        circuit.send_parcel_god_mark_as_content(parcel.id, now)?;
        Ok(())
    }

    /// Deletes the events-directory listing `event` and re-runs the search via
    /// `EventGodDelete`. The `query_id` / `query_text` / `flags` / `query_start`
    /// arguments carry the current events search so the simulator can return the
    /// refreshed result page (correlated by `query_id`, exactly as
    /// [`dir_find_query`](Self::dir_find_query) does). Needs grid-god rights.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn event_god_delete(
        &mut self,
        event: EventId,
        query_id: QueryId,
        query_text: &str,
        flags: DirFindFlags,
        query_start: i32,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_event_god_delete(
            event.get(),
            query_id.get(),
            query_text,
            flags,
            query_start,
            now,
        )?;
        Ok(())
    }

    /// Saves the region (world) state to `filename` via `StateSave`. An empty
    /// `filename` lets the simulator pick the autosave name, exactly as the
    /// reference viewer does. Needs grid-god rights.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if no circuit is established, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn state_save(&mut self, filename: &str, now: Instant) -> Result<(), Error> {
        let circuit = self.circuit.as_mut().ok_or(Error::NoCircuit)?;
        circuit.send_state_save(filename, now)?;
        Ok(())
    }

    /// Starts a land auction on the parcel `parcel` via `ViewerStartAuction`,
    /// optionally advertised by the `snapshot` texture (`None` for none). Needs
    /// grid-god rights.
    ///
    /// # Errors
    ///
    /// Returns [`Error::UnknownCircuit`] if `parcel`'s circuit has gone away, or
    /// [`Error::Wire`] if the request fails to encode.
    pub fn viewer_start_auction(
        &mut self,
        parcel: ScopedParcelId,
        snapshot: Option<TextureKey>,
        now: Instant,
    ) -> Result<(), Error> {
        let circuit = self.circuit_for_scope(parcel.circuit)?;
        circuit.send_viewer_start_auction(parcel.id, snapshot, now)?;
        Ok(())
    }

    /// Begins a clean logout: queues a `LogoutRequest` and arms the logout
    /// timeout. Does nothing if the session is already closing or closed.
    pub fn initiate_logout(&mut self, now: Instant) {
        if matches!(self.state, SessionState::Closed | SessionState::LoggingOut) {
            return;
        }
        // During a handover the grid may already hold the agent at the
        // destination, so that region is told as well.
        let destination = self.pending_handover.as_ref().map(|pending| pending.dest);
        match self.circuit.as_mut() {
            Some(circuit) => {
                if circuit.send_logout_request(now).is_err() {
                    self.close(DisconnectReason::ProtocolError);
                    return;
                }
                circuit.timers.logout = Some(deadline(now, self.logout_timeout));
                self.state = SessionState::LoggingOut;
                if let Some(child) = destination.and_then(|sim| self.children.get_mut(&sim))
                    && child.send_logout_request(now).is_err()
                {
                    self.close(DisconnectReason::ProtocolError);
                }
            }
            None => self.close(DisconnectReason::ProtocolError),
        }
    }

    /// The grid confirmed the logout. With a handover in flight both regions
    /// may answer, and only the first ends the session.
    fn logged_out(&mut self) {
        if matches!(self.state, SessionState::Closed) {
            return;
        }
        self.state = SessionState::Closed;
        self.events.push_back(Event::LoggedOut);
    }

    /// The next datagram to transmit, if any: the root circuit's queue first,
    /// then each child circuit's, so the driver can multiplex all circuits onto
    /// one socket using [`Transmit::destination`].
    ///
    /// Taking a datagram is also what starts the retransmission clock of the
    /// reliable packet it carries: until the driver collects it the datagram has
    /// not left the host, and waiting on a backed-up driver must not be counted
    /// against the simulator as silence. A driver that stops calling this
    /// therefore stops retransmitting rather than retransmitting into its own
    /// backlog.
    pub fn poll_transmit(&mut self) -> Option<Transmit> {
        if matches!(self.circuit_probe, CircuitProbe::Silent) {
            // Collected and thrown away rather than left queued: the
            // retransmission clocks run as they would on a link that loses
            // everything, and nothing is waiting to burst out when the probe
            // ends.
            while self.next_transmit().is_some() {}
            return None;
        }
        self.next_transmit()
    }

    /// The next queued datagram of any circuit, root first.
    fn next_transmit(&mut self) -> Option<Transmit> {
        if let Some(circuit) = self.circuit.as_mut()
            && let Some(payload) = circuit.pop_outbound()
        {
            return Some(Transmit {
                destination: circuit.sim_addr,
                payload,
            });
        }
        for circuit in self.children.values_mut().chain(
            self.departed
                .values_mut()
                .map(|departed| &mut departed.circuit),
        ) {
            if let Some(payload) = circuit.pop_outbound() {
                return Some(Transmit {
                    destination: circuit.sim_addr,
                    payload,
                });
            }
        }
        None
    }

    /// The earliest instant at which [`Self::handle_timeout`] should next run.
    ///
    /// Every deadline [`Self::handle_timeout`] services is merged here, and
    /// none of them is conditional on the root circuit: a session without one
    /// still owes its inventory fetches, its asset transfers and its child
    /// circuits a wakeup, and a driver that sleeps on this would otherwise
    /// never give them a tick.
    #[must_use]
    pub fn poll_timeout(&self) -> Option<Instant> {
        if matches!(self.state, SessionState::Closed) {
            return None;
        }
        let mut earliest = None;
        if let Some(circuit) = self.circuit.as_ref() {
            merge_deadline(&mut earliest, Some(circuit.inactivity_deadline()));
            merge_deadline(&mut earliest, circuit.ack_flush_deadline());
            merge_deadline(&mut earliest, circuit.timers.agent_update);
            merge_deadline(&mut earliest, circuit.timers.logout);
            merge_deadline(&mut earliest, circuit.timers.teleport);
            merge_deadline(&mut earliest, circuit.timers.sit);
            merge_deadline(&mut earliest, circuit.timers.ping);
            merge_deadline(&mut earliest, circuit.next_resend_deadline());
        }
        // The inventory fetch deadlines are session-scoped rather than
        // per-circuit, but an idle shell still has to wake for them or a stalled
        // folder sits `Fetching` until some other timer happens to fire.
        merge_deadline(&mut earliest, self.inventory.next_fetch_deadline());
        // Likewise the asset-transfer stall deadlines: without them a download
        // that goes quiet is only noticed the next time some other timer fires.
        merge_deadline(&mut earliest, self.next_asset_transfer_deadline());
        // And the parent re-asks, for a child that is otherwise quiet.
        merge_deadline(&mut earliest, self.next_parent_reask());
        // And the region's `AvatarRenderInfo` cadence, which a driver serves
        // from `next_avatar_render_info` on the same wake.
        merge_deadline(&mut earliest, self.avatar_render_info.next_deadline());
        // A child circuit's timers are serviced on the same tick as the root's,
        // so they are merged the same way: the agent update and the ping are
        // sent per child, not piggybacked on the root's wake.
        for child in self.children.values() {
            merge_deadline(&mut earliest, Some(child.inactivity_deadline()));
            merge_deadline(&mut earliest, child.ack_flush_deadline());
            merge_deadline(&mut earliest, child.timers.agent_update);
            merge_deadline(&mut earliest, child.timers.ping);
            merge_deadline(&mut earliest, child.next_resend_deadline());
        }
        // And the circuits kept to regions left behind.
        for DepartedCircuit {
            circuit,
            alive_until,
            ..
        } in self.departed.values()
        {
            merge_deadline(&mut earliest, Some(*alive_until));
            merge_deadline(&mut earliest, circuit.ack_flush_deadline());
            merge_deadline(&mut earliest, circuit.timers.ping);
            merge_deadline(&mut earliest, circuit.next_resend_deadline());
        }
        earliest
    }

    /// The next high-level event, if any.
    pub fn poll_event(&mut self) -> Option<Event> {
        self.events.pop_front()
    }

    /// Returns `true` once the session has reached its terminal state.
    #[must_use]
    pub const fn is_closed(&self) -> bool {
        matches!(self.state, SessionState::Closed)
    }

    /// Transitions to the closed state, emitting a disconnect event once.
    fn close(&mut self, reason: DisconnectReason) {
        if !matches!(self.state, SessionState::Closed) {
            self.state = SessionState::Closed;
            self.events.push_back(Event::Disconnected(reason));
        }
    }
}

/// The name of the message a parsed datagram carries, read without decoding
/// the body: what a [`Diagnostic::Datagram`] reports, and all it can report of
/// a retransmission the session will not decode a second time.
///
/// `None` for a body whose zero-coding cannot be undone, whose id cannot be
/// read, or whose id names no message this client knows.
fn datagram_message_name(parsed: &ParsedDatagram<'_>) -> Option<&'static str> {
    let decoded;
    let body = if parsed.flags.contains(PacketFlags::ZEROCODED) {
        decoded = zero_decode(parsed.body).ok()?;
        decoded.as_slice()
    } else {
        parsed.body
    };
    let id = MessageId::decode(&mut Reader::new(body)).ok()?;
    message_name(id)
}
