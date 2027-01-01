//! The high-level [`Event`] enum surfaced to the driver/application.

use std::borrow::Cow;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use super::{
    ActiveGroup, AlertInfo, Asset, AssetType, AvatarAppearance, AvatarClassified,
    AvatarGroupMembership, AvatarInterests, AvatarName, AvatarPick, AvatarPickerResult,
    AvatarProperties, ChatAudible, ChatMessage, ClassifiedClickStats, ClassifiedInfo,
    CoarseLocation, DirClassifiedResult, DirEventResult, DirGroupResult, DirLandResult,
    DirPeopleResult, DirPlaceResult, DisconnectReason, DisplayNameUpdate, EconomyData,
    EnvironmentSettings, EstateAccessKind, EstateCovenant, EstateInfo, EventInfo, FeatureDisabled,
    FolderInfo, FollowCamPropertyValue, Friend, FriendRights, GenericMessage,
    GenericStreamingMessage, GestureActivation, GroupAccountDetails, GroupAccountSummary,
    GroupAccountTransactions, GroupActiveProposalItem, GroupBan, GroupMember, GroupMembership,
    GroupName, GroupNotice, GroupProfile, GroupRole, GroupRoleMember, GroupTitle,
    GroupVoteHistoryItem, ImDialog, InstantMessage, InventoryCursor, InventoryFolder,
    InventoryItem, InventoryItemMove, ItemInfo, Kick, LandProduct, LandStatItem,
    LandStatReportType, LoadUrlRequest, LoginAccount, MapBlockBatch, MapItem, MapItemType,
    MapLayer, MapRegionInfo, MapRequestFlags, Maturity, MeanCollision, MeshUploadStatus,
    MoneyBalance, MuteEntry, NavMeshStatus, NeighborInfo, NeighborRetirement, Object,
    ObjectPlayingAnimation, ObjectProperties, ObjectPropertiesFamily, ObjectStreamBatch,
    OpenRegionInfo, ParcelAccessEntry, ParcelAccessScope, ParcelDetails, ParcelInfo,
    ParcelMediaCommand, ParcelMediaUpdateInfo, ParcelObjectOwner, ParcelObjectOwnersPart,
    ParcelOverlayInfo, PickInfo, PlacesResult, PlayingAnimation, ProfileImage, RegionIdentity,
    RegionLimits, RegionStats, RegionWind, RequiredVoiceVersion, ScriptCompileError, ScriptControl,
    ScriptDialog, ScriptPermissionRequest, ScriptPermissionState, ScriptTeleportRequest,
    ServerError, SetDisplayNameReply, SimulatorTime, SoundFlags, SoundPreload, TaskInventoryItem,
    TaskInventoryReply, TelehubInfo, TeleportFlags, TerrainLayerBatch, TerrainPatch, Texture,
    ThumbnailTarget, TransferStatus, UserInfo, ViewerEffect, Wearable,
};
use crate::FolderState;
use crate::bookkeeping_ids::ImSessionId;
use crate::economy_helper::EconomyReply;
use crate::marketplace::{
    Listing, ListingId, MarketplaceApiError, MarketplaceOperation, MerchantStatus,
};
use crate::region_restart::RegionRestartNotice;
use sl_types::key::{
    AgentKey, ExperienceKey, FriendKey, GroupKey, InventoryFolderKey, InventoryKey, ObjectKey,
    ParcelKey, TextureKey,
};
use sl_types::lsl::Rotation;
use sl_types::lsl::Vector;
use sl_types::map::RegionCoordinates;
use sl_wire::DisplayName;
use sl_wire::EstateAccessLists;
use sl_wire::ExperienceEnvironmentPush;
use sl_wire::ExperienceEvent;
use sl_wire::LandResourcesUrls;
use sl_wire::LslSyntax;
use sl_wire::MediaEntry;
use sl_wire::ObjectCost;
use sl_wire::ObjectPhysicsData;
use sl_wire::ParcelScriptResources;
use sl_wire::ParcelVoiceInfo;
use sl_wire::RegionHandle;
use sl_wire::RenderMaterialEntry;
use sl_wire::ResourceSummary;
use sl_wire::SelectedResourceCost;
use sl_wire::SimulatorFeatures;
use sl_wire::VoiceAccountInfo;
use sl_wire::WireError;
use sl_wire::{AgentPreferences, InterestListReply};
use sl_wire::{AttachmentResourcesReport, AvatarRenderInfo};
use sl_wire::{ExperienceInfo, ExperienceSearchPage};
use uuid::Uuid;

use crate::bookkeeping_ids::{InventoryCallbackId, TransactionId, TransferId, XferId};
use crate::scoped_id::{CircuitId, ScopedObjectId, ScopedParcelId};
use crate::{
    ChatSessionAgentUpdate, ChatSessionInfo, ChatSessionKind, FriendPresence, InviteChannel,
    MessageCursor, NearbyHistoryLine, ServerHistoryMessage, SessionMessage, SessionVoiceFailure,
    VoiceChannelInfo,
};

/// How the agent came to be in the region an [`Event::AgentArrived`] reports —
/// whether anything **re-placed** it there, and whether the world it arrived in
/// is a fresh one.
///
/// Both questions are asked of the same arrival and have different answers: a
/// teleport always re-places the agent (the simulator turns it to the requested
/// facing), but only a *distant* one throws the previous region's world away.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Arrival {
    /// The initial login, or a region **crossing**: nothing re-placed the agent.
    /// It walked over the border carrying its facing — the simulator does not
    /// turn it (OpenSim's `m_gotCrossUpdate` suppresses its `RotateToLookAt`) —
    /// and the world was re-based rather than replaced.
    Continued,
    /// A **teleport that kept the world**: the destination was already a child
    /// circuit or positionally adjacent, so its scene was re-based and the
    /// source region demoted to a child, exactly as a crossing does. The agent
    /// *was* re-placed (apply the stated facing), but everything anchored to the
    /// old scene — a camera framing the destination, a focused object — still
    /// means what it meant.
    NearTeleport,
    /// A **distant teleport**: a fresh circuit to an unconnected region, with
    /// the session's world caches cleared (the [`Event::RegionChanged`]
    /// `world_reset`). Nothing that referred to the old scene survives it, and
    /// region-local coordinates carry no meaning across the jump.
    DistantTeleport,
}

impl Arrival {
    /// Whether this arrival **re-placed** the agent — a teleport of either
    /// reach, which the simulator answers with a facing of its own choosing
    /// rather than the one the avatar walked in with.
    #[must_use]
    pub const fn is_teleport(self) -> bool {
        matches!(self, Self::NearTeleport | Self::DistantTeleport)
    }
}

/// Which file an [`Event::XferDecodeFailed`] could not read: the `Xfer`
/// downloads the session parses itself rather than handing over as bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum XferListing {
    /// The agent's mute list, requested with
    /// [`Session::request_mute_list`](crate::Session::request_mute_list); it
    /// would have been an [`Event::MuteList`].
    MuteList,
    /// An in-world object's task inventory, fetched with
    /// [`Command::FetchTaskInventory`](crate::Command::FetchTaskInventory); it
    /// would have been an [`Event::TaskInventoryContents`].
    TaskInventory {
        /// The in-world object (task) whose inventory the file lists.
        task: ObjectKey,
        /// The contents serial the listing was fetched at.
        serial: i16,
    },
}

/// A high-level event surfaced to the driver/application.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Event {
    /// The UDP circuit to the simulator has been opened and the bootstrap
    /// packets queued.
    CircuitEstablished {
        /// The simulator's UDP address.
        sim: SocketAddr,
        /// The new root circuit's instance identity. Pair it with a region-local
        /// id to build a [`ScopedObjectId`] / [`ScopedParcelId`] for this region
        /// (and track it as the current circuit for later scoped commands).
        circuit: CircuitId,
    },
    /// The region handshake completed; the session is now fully active.
    RegionHandshakeComplete,
    /// A keep-alive ping round-trip to a simulator completed: the session sent a
    /// periodic `StartPingCheck` and the simulator answered with the matching
    /// `CompletePingCheck`. The root circuit's round-trip is the "ping to sim" a
    /// viewer displays; child-circuit pings measure the link to a neighbouring
    /// region.
    Ping {
        /// The simulator the ping round-tripped to.
        sim: SocketAddr,
        /// Whether the ping was on a child-agent circuit (a neighbouring region)
        /// rather than the root circuit.
        child: bool,
        /// The round-trip time from sending the `StartPingCheck` to receiving its
        /// `CompletePingCheck`.
        rtt: Duration,
    },
    /// The current region's identity, maturity, and product type, parsed from
    /// the `RegionHandshake` (emitted alongside [`Event::RegionHandshakeComplete`]
    /// on entry, and [`Event::RegionChanged`] after a teleport).
    RegionInfoHandshake(Box<RegionIdentity>),
    /// The current (root) region simulator's version/channel string (e.g.
    /// `"OpenSim 0.9.3 …"` or `"Second Life Server 2026-…"`), parsed from the
    /// `AgentMovementComplete` `SimData.ChannelVersion` field — emitted at
    /// login and again after each committed teleport handover. The reference
    /// viewer surfaces this as the "server version" in its About window.
    SimulatorVersion(String),
    /// The current region's agent and object limits, parsed from a `RegionInfo`
    /// reply to [`Session::request_region_info`](crate::Session::request_region_info).
    RegionLimits(RegionLimits),
    /// The region's periodic performance telemetry, parsed from a `SimStats`
    /// message the simulator pushes roughly once a second.
    SimStats(Box<RegionStats>),
    /// The simulator's world time and sun state, parsed from a
    /// `SimulatorViewerTimeMessage`.
    SimulatorTime(Box<SimulatorTime>),
    /// A generic method-name + parameter envelope, parsed from a
    /// `GenericMessage`. The feature is keyed by
    /// [`method`](GenericMessage::method); parameter parsing is left to consumers.
    GenericMessage(GenericMessage),
    /// A generic method-name + parameter envelope with a larger payload limit,
    /// parsed from a `LargeGenericMessage` (the same shape as
    /// [`Event::GenericMessage`]).
    LargeGenericMessage(GenericMessage),
    /// A streamed numeric-method + opaque-data envelope, parsed from a
    /// `GenericStreamingMessage` (e.g. a GLTF material override).
    GenericStreamingMessage(GenericStreamingMessage),
    /// A generic error the simulator reported over UDP, parsed from an `Error`
    /// message (the message carries an HTTP-like code, originating system path,
    /// and a human-readable description).
    ServerError(Box<ServerError>),
    /// A feature the agent requested is disabled, parsed from a
    /// `FeatureDisabled` message.
    FeatureDisabled(FeatureDisabled),
    /// The simulator forced a logout, parsed from a `KickUser` message. The
    /// session also transitions to [`Event::Disconnected`] with
    /// [`DisconnectReason::Kicked`](super::DisconnectReason::Kicked).
    Kicked(Kick),
    /// Legacy avatar names resolved from a `UUIDNameReply` (a reply to
    /// [`Session::request_avatar_names`](crate::Session::request_avatar_names)).
    /// A single reply may batch several ids, and one request may be answered by
    /// several replies.
    AvatarNames(Vec<AvatarName>),
    /// Group names resolved from a `UUIDGroupNameReply` (a reply to
    /// [`Session::request_group_names`](crate::Session::request_group_names)).
    GroupNames(Vec<GroupName>),
    /// Display names resolved from a `GetDisplayNames` capability GET (the reply
    /// to [`Command::RequestDisplayNames`](crate::Command::RequestDisplayNames)):
    /// the mutable display name plus username/SLID and legacy first/last for each
    /// requested id. Ids the grid could not resolve come back as
    /// [`missing`](sl_wire::DisplayName::missing) placeholders.
    DisplayNames(Vec<DisplayName>),
    /// The extended-environment (EEP) sky/water/day-cycle settings for the region
    /// or a parcel, parsed from the `ExtEnvironment` capability (the reply to
    /// [`Command::RequestEnvironment`](crate::Command::RequestEnvironment)).
    Environment(Box<EnvironmentSettings>),
    /// The grid refused an environment change — a
    /// [`Command::SetEnvironment`](crate::Command::SetEnvironment) or
    /// [`Command::ResetEnvironment`](crate::Command::ResetEnvironment) whose
    /// `ExtEnvironment` reply said `success: false`. The reference viewer
    /// shows `message` in its `WLRegionApplyFail` alert.
    EnvironmentChangeRefused {
        /// The grid's reason, empty when it gave none.
        message: String,
    },
    /// An **experience** has pushed an environment at the agent — the
    /// `PushExpEnvironment` generic message an `llSetEnvironment` script sends,
    /// decoded by [`sl_wire::parse_environment_push`].
    ///
    /// Unlike [`Environment`](Self::Environment) this is not an answer to
    /// anything the client asked: it is the one *live* environment change in the
    /// protocol. The settings it carries layer **over** the region's rather than
    /// replacing them, and the
    /// [`Clear`](sl_wire::EnvironmentPushAction::Clear) case takes them away
    /// again — at which point the region's own environment is in force once more
    /// without a refetch.
    ExperienceEnvironmentPush(Box<ExperienceEnvironmentPush>),
    /// An **experience** the agent has joined exercised a permission on them —
    /// the `ExperienceEvent` generic message, decoded by
    /// [`sl_wire::parse_experience_event`].
    ///
    /// An experience runs its scripts without asking, so no `ScriptQuestion`
    /// ever appears for what it does; this is the after-the-fact report that
    /// replaces it, and the only signal in the protocol that says an experience
    /// **attached** something to the agent.
    ExperienceEvent(Box<ExperienceEvent>),
    /// The agent's L$ balance, parsed from a `MoneyBalanceReply` (a reply to
    /// [`Session::request_money_balance`](crate::Session::request_money_balance),
    /// or pushed by the simulator after a transaction changes the balance).
    MoneyBalance(MoneyBalance),
    /// Grid economy prices and region capacity, parsed from an `EconomyData`
    /// reply to [`Session::request_economy_data`](crate::Session::request_economy_data).
    EconomyData(Box<EconomyData>),
    /// A parcel's geometry, flags, and limits, parsed from a `ParcelProperties`
    /// reply to
    /// [`Session::request_parcel_properties`](crate::Session::request_parcel_properties).
    ParcelProperties(Box<ParcelInfo>),
    /// A region parcel-ownership overlay chunk (one of four), parsed from a
    /// `ParcelOverlay`.
    ParcelOverlay(ParcelOverlayInfo),
    /// A scripted control of the parcel's streaming media
    /// (`ParcelMediaCommandMessage` — a `llParcelMediaCommandList` from an
    /// in-world script). The simulator pushes this to tell viewers to
    /// play/pause/stop/loop the parcel media surface, or to carry a new
    /// time/agent target; the richer URL/texture/type/size changes arrive as a
    /// separate [`Event::ParcelMediaUpdate`].
    ParcelMediaCommand {
        /// The raw `Flags` bitfield: each set bit (`1 << command`) marks a
        /// [`ParcelMediaCommand`] whose field is meaningful in this message.
        flags: u32,
        /// The media command being issued.
        command: ParcelMediaCommand,
        /// The command argument, when relevant (the seek offset in seconds for
        /// [`ParcelMediaCommand::Time`]; `0.0` otherwise).
        time: f32,
    },
    /// The parcel's media settings changed (`ParcelMediaUpdate`): the streaming
    /// media surface's new URL, replacement texture, MIME type, and dimensions.
    /// Pushed by the simulator when a parcel's media is reconfigured (e.g. via
    /// the About Land dialog or `llSetPrimMediaParams`-adjacent parcel APIs).
    ParcelMediaUpdate(ParcelMediaUpdateInfo),
    /// A parcel's dwell (traffic) value, from a `ParcelDwellReply` in response to
    /// [`Session::request_parcel_dwell`](crate::Session::request_parcel_dwell).
    ParcelDwell {
        /// The parcel's region-local id, scoped to the circuit it belongs to.
        local_id: ScopedParcelId,
        /// The parcel's persistent id.
        parcel_id: ParcelKey,
        /// The dwell (accumulated traffic) value.
        dwell: f32,
    },
    /// A parcel's access (allow) or ban list, from a `ParcelAccessListReply` in
    /// response to
    /// [`Session::request_parcel_access_list`](crate::Session::request_parcel_access_list).
    ParcelAccessList {
        /// The parcel's region-local id, scoped to the circuit it belongs to.
        local_id: ScopedParcelId,
        /// Which list this is (allow or ban).
        scope: ParcelAccessScope,
        /// The list entries.
        entries: Vec<ParcelAccessEntry>,
    },
    /// A parcel's per-owner object tallies, from a `ParcelObjectOwnersReply` in
    /// response to
    /// [`Session::request_parcel_object_owners`](crate::Session::request_parcel_object_owners).
    ///
    /// The reply names **no parcel** — not its id, not a sequence number — so
    /// the circuit it arrived on is the only thing that says which question it
    /// answers. The event-queue form rides the root region's circuit.
    ParcelObjectOwners {
        /// The circuit the reply arrived on.
        circuit: CircuitId,
        /// Whether this is the whole tally or one packet of it.
        part: ParcelObjectOwnersPart,
        /// One row per owner with objects on the parcel (a simulator's nil-owner
        /// placeholder rows are dropped, as the reference drops them).
        owners: Vec<ParcelObjectOwner>,
    },
    /// A parcel's basic listing, from a `ParcelInfoReply` in response to
    /// [`Session::request_parcel_info`](crate::Session::request_parcel_info).
    ParcelDetails(ParcelDetails),
    /// The grid-wide parcel id covering a region location, from a
    /// `RemoteParcelRequest` capability reply to the runtimes'
    /// [`Command::RequestRemoteParcelId`](crate::Command::RequestRemoteParcelId).
    /// Feed it to [`Session::request_parcel_info`](crate::Session::request_parcel_info).
    ///
    /// The event carries the **question as asked** alongside the answer. The
    /// grid's reply is a bare `{ parcel_id }`, so with two resolves in flight
    /// nothing in it says which is being answered — and giving a caller the
    /// wrong id is worse than giving it none, since a different parcel's name,
    /// owner and traffic are all perfectly plausible. The capability is a
    /// per-request POST, so the runtime holds the question across it and stamps
    /// it into the reply ([`stamp_remote_parcel_request`](crate::stamp_remote_parcel_request));
    /// callers match on [`location`](Self::RemoteParcelId::location) and
    /// [`region_id`](Self::RemoteParcelId::region_id) /
    /// [`region_handle`](Self::RemoteParcelId::region_handle) rather than
    /// serialising their requests.
    RemoteParcelId {
        /// The resolved grid-wide parcel id.
        parcel_id: ParcelKey,
        /// The region-local position that was asked about.
        location: RegionCoordinates,
        /// The region id that was asked about (nil when the request named the
        /// region by handle instead).
        region_id: Uuid,
        /// The region handle that was asked about (zero when the request named
        /// the region by id instead).
        region_handle: RegionHandle,
    },
    /// The region's feature flags and limits, from a `SimulatorFeatures`
    /// capability GET. The runtimes fetch this automatically once the capability
    /// map is known (at login and on each region change), and on demand via
    /// [`Command::RequestSimulatorFeatures`](crate::Command::RequestSimulatorFeatures).
    /// On OpenSim the grid-specific extras arrive in
    /// [`open_sim_extras`](sl_wire::SimulatorFeatures::open_sim_extras); Second
    /// Life leaves that [`None`].
    SimulatorFeatures(Box<SimulatorFeatures>),
    /// The grid's LSL language definition, from an `LSLSyntax` capability GET —
    /// the library functions (with signatures and costs), constants, events and
    /// keywords the grid actually speaks, current for the region the agent is in.
    /// The runtimes fetch it when a region advertises an
    /// [`lsl_syntax_id`](sl_wire::SimulatorFeatures::lsl_syntax_id) that changed,
    /// caching the decoded table by that id; a grid that serves no syntax (older
    /// OpenSim, or the feature disabled) simply never emits this. Consumed by the
    /// LSL editor / language-server tooling for highlighting, tooltips and the
    /// semantic pass.
    LslSyntax(Box<LslSyntax>),
    /// The agent's server-stored preferences (hover height, default object
    /// permission masks, maturity-access ceiling, UI language): the reply to an
    /// `AgentPreferences` capability POST
    /// ([`Command::SetAgentPreferences`](crate::Command::SetAgentPreferences) or
    /// [`Command::RequestAgentPreferences`](crate::Command::RequestAgentPreferences))
    /// or to an `UpdateAgentInformation` one
    /// ([`Command::SetMaturityPreference`](crate::Command::SetMaturityPreference)),
    /// or the session's own answer to a request.
    ///
    /// A reply holds the full stored set, every field `Some`. Until a reply
    /// has come, the session's own answer holds only what the login response
    /// stated, the maturity preference; the other fields are `None`. An
    /// `UpdateAgentInformation` reply that names only the preference (neither
    /// live grid sends one; the reference reads no more) changes only that
    /// field of the set the session holds, and is that field alone where the
    /// session holds none. The set
    /// Second Life pushes on arrival is not this event but the `preferences`
    /// of [`Event::AgentStateUpdate`], because it is not the stored set.
    AgentPreferences(Box<AgentPreferences>),
    /// The simulator's answer to
    /// [`Command::SetInterestListMode`](crate::Command::SetInterestListMode):
    /// the interest-list mode now in force and the one it replaced.
    InterestListMode(InterestListReply),
    /// The land-impact / physics costs of one or more objects, from a
    /// `GetObjectCost` capability reply to
    /// [`Command::RequestObjectCost`](crate::Command::RequestObjectCost). One
    /// entry per object, keyed by object id (sorted by id).
    ObjectCosts(Vec<(ObjectKey, ObjectCost)>),
    /// The summed physics/streaming/simulation cost of the current selection,
    /// from a `ResourceCostSelected` capability reply to
    /// [`Command::RequestSelectedCost`](crate::Command::RequestSelectedCost).
    SelectedResourceCost(SelectedResourceCost),
    /// The physics-material parameters of one or more objects, from a
    /// `GetObjectPhysicsData` capability reply to
    /// [`Command::RequestObjectPhysicsData`](crate::Command::RequestObjectPhysicsData).
    /// One entry per object, keyed by object id (sorted by id).
    ObjectPhysicsData(Vec<(ObjectKey, ObjectPhysicsData)>),
    /// Updated physics-material parameters pushed unsolicited over the event
    /// queue (`ObjectPhysicsProperties`), sent when a prim's physics material
    /// changes. One entry per object, keyed by its scoped region-local id.
    ObjectPhysicsProperties(Vec<(ScopedObjectId, ObjectPhysicsData)>),
    /// The agent's attachment resource report, from an `AttachmentResources`
    /// capability reply to
    /// [`Command::RequestAttachmentResources`](crate::Command::RequestAttachmentResources):
    /// the scripted attachments grouped by attachment point, with a summary.
    AttachmentResources(Box<AttachmentResourcesReport>),
    /// The region's `AvatarRenderInfo` statement, asked for on the reference
    /// cadence ([`Session::next_avatar_render_info`](crate::Session::next_avatar_render_info)):
    /// each avatar's complexity as the region reckons it from the viewers'
    /// reports, and how many of those viewers report on the agent and would
    /// not render it.
    AvatarRenderInfo(Box<AvatarRenderInfo>),
    /// The follow-up capability URLs from a `LandResources` capability reply to
    /// [`Command::RequestLandResources`](crate::Command::RequestLandResources).
    /// The runtimes GET these URLs and then surface [`Event::LandResourceSummary`]
    /// and (when present) [`Event::LandResourceDetail`].
    LandResourcesUrls(LandResourcesUrls),
    /// A parcel's script-resource totals, from the `ScriptResourceSummary`
    /// follow-up cap of a [`Command::RequestLandResources`](crate::Command::RequestLandResources).
    LandResourceSummary(ResourceSummary),
    /// A parcel's per-object script-resource breakdown, from the
    /// `ScriptResourceDetails` follow-up cap of a
    /// [`Command::RequestLandResources`](crate::Command::RequestLandResources)
    /// (only sent when the agent may see detail). One entry per parcel.
    LandResourceDetail(Vec<ParcelScriptResources>),
    /// A region's top-scripts / top-colliders report, from a `LandStatReply` in
    /// response to [`Command::RequestLandStat`](crate::Command::RequestLandStat)
    /// (the estate-tools "Top Scripts" / "Top Colliders" panels).
    LandStatReply {
        /// Which report this is (top scripts or top colliders).
        report_type: LandStatReportType,
        /// The request flags echoed from the request.
        request_flags: u32,
        /// The total number of objects in the report (the report itself may carry
        /// only the top rows).
        total_object_count: u32,
        /// The reported objects, highest-scoring first.
        items: Vec<LandStatItem>,
    },
    /// An estate's configuration, from an `EstateOwnerMessage` `estateupdateinfo`
    /// reply to [`Session::request_estate_info`](crate::Session::request_estate_info).
    EstateInfo(Box<EstateInfo>),
    /// One of an estate's access lists, from an `EstateOwnerMessage` `setaccess`
    /// reply (to [`Session::request_estate_info`](crate::Session::request_estate_info)
    /// or after an [`Session::update_estate_access`](crate::Session::update_estate_access)).
    /// A large list may arrive split across several events.
    EstateAccessList {
        /// The estate id.
        estate_id: u32,
        /// Which list this is.
        kind: EstateAccessKind,
        /// The agent/group ids in this chunk of the list.
        members: Vec<Uuid>,
    },
    /// The estate's four access lists, from the `EstateAccess` capability's
    /// answer to a `RequestEstateAccessLists`: what the `setaccess` replies
    /// carry, plus who banned whom and when. Second Life answers a resident
    /// without estate rights with four empty lists; OpenSim refuses it (a
    /// capability failure), as it refuses its `getinfo` silently.
    EstateAccessLists(Box<EstateAccessLists>),
    /// The region's restart schedule, from the `RegionSchedule` capability's
    /// answer to a [`Command::RequestRegionSchedule`](crate::Command::RequestRegionSchedule)
    /// or a [`Command::SetRegionSchedule`](crate::Command::SetRegionSchedule);
    /// `None` when the region has none.
    RegionSchedule(Option<sl_wire::RegionSchedule>),
    /// The region's PBR terrain overrides, from the `ModifyRegion`
    /// capability's answer to a
    /// [`Command::RequestTerrainMaterialOverrides`](crate::Command::RequestTerrainMaterialOverrides):
    /// the four overrides on success, or the grid's reason.
    TerrainMaterialOverrides(Box<sl_wire::ModifyRegionAnswer>),
    /// The `ModifyRegion` capability's answer to a
    /// [`Command::SetTerrainMaterialOverrides`](crate::Command::SetTerrainMaterialOverrides):
    /// whether the grid took the write (its `overrides` is always `None`).
    /// The reference reads the overrides again once the region's next
    /// handshake says they changed.
    TerrainMaterialOverridesWritten(Box<sl_wire::ModifyRegionAnswer>),
    /// The `HomeLocation` capability's answer to a
    /// [`Command::SetStartLocation`](crate::Command::SetStartLocation): whether
    /// the grid stored the location, and the position it stored. A refusal
    /// carries no reason; the grid sends it as an alert beside the answer. A
    /// region without the capability is asked over UDP and answers with the
    /// alert alone.
    HomeLocationAnswered(sl_wire::HomeLocationAnswer),
    /// A region restart notice — Second Life's keyed `RegionRestartMinutes` /
    /// `RegionRestartSeconds` alert or OpenSim's spelled-out agent alert, read
    /// into one countdown ([`RegionRestartNotice`]). Follows the
    /// [`AlertMessage`](Self::AlertMessage) or
    /// [`AgentAlertMessage`](Self::AgentAlertMessage) it was read from.
    RegionRestart(RegionRestartNotice),
    /// The estate covenant summary, from an `EstateCovenantReply` in response to
    /// [`Session::request_estate_covenant`](crate::Session::request_estate_covenant).
    EstateCovenant(EstateCovenant),
    /// The region's telehub configuration, from a `TelehubInfo` reply to
    /// [`Session::request_telehub_info`](crate::Session::request_telehub_info)
    /// (and after each telehub-management command).
    TelehubInfo(TelehubInfo),
    /// A neighbouring simulator was announced via `EnableSimulator`.
    NeighborDiscovered(NeighborInfo),
    /// A neighbouring region's child-agent seed capability arrived
    /// (`EstablishAgentCommunication`). The driver should POST it (the standard
    /// CAPS seed request) so the neighbour marks the agent's capabilities as sent
    /// and begins streaming that region's scene to the child circuit — without
    /// it, OpenSim withholds the neighbour's object updates (its `SendInitialData`
    /// is gated on `SentSeeds`).
    NeighborSeed {
        /// The neighbouring simulator's UDP address (the child circuit's key).
        sim: SocketAddr,
        /// The neighbour's seed capability URL to POST.
        seed_capability: url::Url,
    },
    /// A neighbouring region's child circuit is gone, and the region with it:
    /// the simulator retired it (`DisableSimulator` — the agent's draw distance
    /// no longer reaches it, or the agent moved away), it went silent, or a
    /// transfer into it was abandoned.
    ///
    /// The region's objects have each been reported removed
    /// ([`Event::ObjectRemoved`]) and its coarse locations emptied before this
    /// arrives; this event is what says the *region* is no longer held, so a
    /// consumer that mirrors regions drops its record of it. The simulator
    /// announces it again ([`Event::NeighborDiscovered`]) if it comes back into
    /// view.
    NeighborRetired {
        /// The region's handle, when the session learned one for the circuit.
        region_handle: Option<RegionHandle>,
        /// The neighbouring simulator's UDP address (the child circuit's key).
        sim: SocketAddr,
        /// The retired child circuit's instance identity; scoped ids minted
        /// on it are stale from here on.
        circuit: CircuitId,
        /// Why the circuit went away.
        reason: NeighborRetirement,
    },
    /// A region was reported by the world map (a `MapBlockReply` entry), giving
    /// its name and grid coordinates. Sent in response to
    /// [`Session::request_map_blocks`](crate::Session::request_map_blocks) and
    /// [`Session::request_map_by_name`](crate::Session::request_map_by_name).
    MapBlock(Box<MapRegionInfo>),
    /// One whole `MapBlockReply`, after the [`Event::MapBlock`] of each region
    /// in it: the flags the grid echoed and every entry, those that are not
    /// regions included — a cell reported empty, the entry that ends a name
    /// search.
    MapBlockBatch(Box<MapBlockBatch>),
    /// World-map overlay items (avatar locations, telehubs, land for sale,
    /// events) from a `MapItemReply`, in response to
    /// [`Session::request_map_items`](crate::Session::request_map_items). All
    /// items share the requested `item_type`.
    MapItems {
        /// The kind of item these are (echoed from the request).
        item_type: MapItemType,
        /// The `Flags` the reply carried.
        flags: MapRequestFlags,
        /// The items returned for the queried region(s).
        items: Vec<MapItem>,
    },
    /// World-map image-tile layers from a `MapLayerReply`, in response to
    /// [`Session::request_map_layer`](crate::Session::request_map_layer). Each
    /// [`MapLayer`] gives the texture covering a rectangular run of regions.
    MapLayers {
        /// The `Flags` the reply carried.
        flags: MapRequestFlags,
        /// The image-tile layers covering the grid.
        layers: Vec<MapLayer>,
    },
    /// A teleport has begun (`TeleportStart`), or the simulator finished one it
    /// never announced.
    TeleportStarted {
        /// The `TeleportStart` flags: how the teleport was asked for, and
        /// whether it may be cancelled
        /// ([`TeleportFlags::DISABLE_CANCEL`]). For a teleport that began with
        /// its `TeleportFinish`, the flags of that finish.
        flags: TeleportFlags,
    },
    /// A progress update during a teleport (`TeleportProgress`).
    TeleportProgress {
        /// The human-readable progress message.
        message: String,
        /// The teleport flags bitfield.
        teleport_flags: u32,
    },
    /// An intra-region teleport completed (`TeleportLocal`); the circuit did not
    /// change, so no [`Event::RegionChanged`] follows. Carries the simulator's
    /// authoritative landing position, which can differ from the requested one
    /// when parcel routing (a landing point / telehub) redirects the teleport.
    TeleportLocal {
        /// The region-local position the agent actually landed at.
        position: RegionCoordinates,
        /// The horizontal direction the simulator turned the agent to face on
        /// arrival (the `TeleportLocal` `Info.LookAt`), in the region frame. A
        /// consumer that renders the avatar should apply this **at once** rather
        /// than waiting for the simulator's echoing `ObjectUpdate`, exactly as
        /// the reference viewer's `process_teleport_local` slams it
        /// (`gAgentCamera.slamLookAt`). May be degenerate (all-zero, or purely
        /// vertical) when the simulator had no facing to state.
        look_at: Vector,
        /// The `TeleportLocal` flags. Second Life adds
        /// [`TeleportFlags::WITHIN_REGION`] to the flags of the request;
        /// OpenSim sends the request's alone.
        flags: TeleportFlags,
    },
    /// A teleport failed (`TeleportFailed` or a teleport timeout); the session
    /// remains connected to the current region.
    TeleportFailed {
        /// The failure reason (the plain, server-supplied message string).
        reason: String,
        /// The structured alert, if the simulator attached one (`AlertInfo`): a
        /// localizable message *key* plus its substitution parameters, which a
        /// localized client looks up instead of showing the raw
        /// [`reason`](Self::TeleportFailed::reason). `None` for the timeout path
        /// and for simulators that send no alert block.
        alert_info: Option<AlertInfo>,
    },
    /// A teleport completed at the protocol level (`TeleportFinish`, delivered
    /// over UDP or the CAPS event queue): the destination region's identity,
    /// maturity rating, and the flags describing how and why the teleport
    /// happened arrived. The circuit handover then proceeds; once the
    /// destination handshake completes an [`Event::RegionChanged`] follows.
    TeleportFinished {
        /// The destination region handle.
        region_handle: RegionHandle,
        /// The destination simulator's UDP address.
        sim: SocketAddr,
        /// The destination region's maturity / content rating (`SimAccess`).
        maturity: Maturity,
        /// How and why the teleport happened (`TeleportFlags`): lure, landmark,
        /// login, telehub, home, and so on.
        flags: TeleportFlags,
    },
    /// A teleport handover completed: the destination region's handshake
    /// arrived and the circuit is now active there.
    RegionChanged {
        /// The destination region handle.
        region_handle: RegionHandle,
        /// The destination simulator's UDP address.
        sim: SocketAddr,
        /// The new root circuit's instance identity (a child promoted across the
        /// border keeps its id; a teleport handover with no pre-opened child
        /// mints a fresh one). Track it as the current circuit for later scoped
        /// object/parcel commands.
        circuit: CircuitId,
        /// Whether the session **cleared** its world caches (objects / terrain /
        /// regions / neighbours) as part of this handover — `true` only for a
        /// **distant** teleport that minted a fresh circuit to an unconnected
        /// region. A region *crossing* and a teleport to an *already-connected*
        /// (neighbour) region both keep and re-base the world (`false`), so a
        /// consumer that mirrors the scene must **purge** its own mirror when this
        /// is `true` (the cache clearing emits no per-object removals), and keep +
        /// re-base it when `false`.
        world_reset: bool,
    },
    /// The simulator confirmed the agent's arrival in a region
    /// (`AgentMovementComplete`) and stated the **pose it placed the agent at**:
    /// where the avatar stands and which way it faces, before any `ObjectUpdate`
    /// echoes either back.
    ///
    /// Emitted at login, after a region crossing, and after a teleport handover;
    /// `arrival` says which. A consumer that renders the avatar should apply the
    /// arrival facing **immediately** on a teleport — the reference viewer slams
    /// its agent frame to it (`process_agent_movement_complete` →
    /// `gAgentCamera.slamLookAt`) rather than letting the avatar stand at its
    /// pre-teleport facing until the destination's first `ObjectUpdate` turns it.
    AgentArrived {
        /// The region the agent arrived in (`Data.RegionHandle`).
        region_handle: RegionHandle,
        /// The region-local position the simulator placed the agent at.
        position: RegionCoordinates,
        /// The horizontal direction the simulator says the agent faces on arrival
        /// (`Data.LookAt`), in the region frame. May be degenerate (all-zero, or
        /// purely vertical): OpenSim substitutes the agent's velocity and then a
        /// fixed east-ish default when it has no facing to state, and a simulator
        /// that never tracked one sends zero.
        look_at: Vector,
        /// How the agent came to be here — whether anything re-placed it, and
        /// whether the world it arrived in is a fresh one.
        arrival: Arrival,
    },
    /// Local chat was received (`ChatFromSimulator`): a nearby agent or object
    /// spoke, or the region/system sent a message. Sent in response to nearby
    /// activity once the session is active. Typing-only messages are surfaced as
    /// [`Event::ChatTyping`] instead.
    ChatReceived(Box<ChatMessage>),
    /// A nearby agent started or stopped typing in local chat (a
    /// `ChatFromSimulator` with a `StartTyping`/`StopTyping` type and no text).
    ChatTyping {
        /// The typist's display name.
        from_name: String,
        /// The typist's id (agent id).
        source_id: Uuid,
        /// `true` when typing started, `false` when it stopped.
        typing: bool,
        /// Whether the simulator says the typist is audible at the listener.
        /// The reference viewer shows nothing of a typist that is not
        /// [`ChatAudible::Fully`].
        audible: ChatAudible,
        /// Where the simulator says the typist is, region-local metres.
        position: RegionCoordinates,
    },
    /// An instant message was received (`ImprovedInstantMessage`): a 1:1 IM, a
    /// group/conference message, an inventory/teleport/group/friendship offer, an
    /// object IM, and so on — the [`InstantMessage::dialog`] distinguishes the
    /// sub-type. Typing notifications are surfaced as [`Event::ImTyping`] instead.
    InstantMessageReceived(Box<InstantMessage>),
    /// A correspondent started or stopped typing in an instant-message session
    /// (an `ImprovedInstantMessage` with an `IM_TYPING_START`/`IM_TYPING_STOP`
    /// dialog).
    ImTyping {
        /// The typist's id (agent id).
        from_agent_id: AgentKey,
        /// The typist's display name.
        from_agent_name: String,
        /// The IM session id the typing belongs to.
        session_id: Uuid,
        /// `true` when typing started, `false` when it stopped.
        typing: bool,
    },
    /// An avatar's profile properties (`AvatarPropertiesReply`), in response to
    /// [`Session::request_avatar_properties`](crate::Session::request_avatar_properties).
    AvatarProperties(Box<AvatarProperties>),
    /// An avatar's interests (`AvatarInterestsReply`), sent alongside
    /// [`Event::AvatarProperties`].
    AvatarInterests(Box<AvatarInterests>),
    /// The groups shown in an avatar's profile (`AvatarGroupsReply`), sent
    /// alongside [`Event::AvatarProperties`].
    AvatarGroups {
        /// The avatar whose groups these are.
        avatar_id: AgentKey,
        /// The groups listed in the profile.
        groups: Vec<AvatarGroupMembership>,
        /// Whether the avatar lists groups in their profile.
        list_in_profile: bool,
    },
    /// An avatar's picks (`AvatarPicksReply`), in response to
    /// [`Session::request_avatar_picks`](crate::Session::request_avatar_picks).
    AvatarPicks {
        /// The avatar whose picks these are.
        target_id: Uuid,
        /// The picks (id and name only; fetch details separately).
        picks: Vec<AvatarPick>,
    },
    /// The agent's private notes about an avatar (`AvatarNotesReply`), in response
    /// to [`Session::request_avatar_notes`](crate::Session::request_avatar_notes).
    AvatarNotes {
        /// The avatar the notes are about.
        target_id: Uuid,
        /// The note text.
        notes: String,
    },
    /// An avatar's classified ads (`AvatarClassifiedReply`), in response to
    /// [`Session::request_avatar_classifieds`](crate::Session::request_avatar_classifieds).
    AvatarClassifieds {
        /// The avatar whose classifieds these are.
        target_id: Uuid,
        /// The classifieds (id and name only; fetch details separately).
        classifieds: Vec<AvatarClassified>,
    },
    /// The full details of one pick (`PickInfoReply`), in response to
    /// [`Session::request_pick_info`](crate::Session::request_pick_info).
    PickInfo(Box<PickInfo>),
    /// The full details of one classified ad (`ClassifiedInfoReply`), in
    /// response to
    /// [`Session::request_classified_info`](crate::Session::request_classified_info).
    ClassifiedInfo(Box<ClassifiedInfo>),
    /// The answer to
    /// [`Command::UploadProfileImage`](crate::Command::UploadProfileImage):
    /// the asset the `UploadAgentProfileImage` capability made of the image
    /// and put into the profile field, or `None` where the upload failed (or
    /// the region has no such capability).
    ProfileImageUploaded {
        /// Which of the two profile images was uploaded.
        image: ProfileImage,
        /// The new image asset, which the profile now names.
        asset_id: Option<TextureKey>,
    },
    /// A classified's click counts, in answer to
    /// [`Command::RequestClassifiedClickStats`](crate::Command::RequestClassifiedClickStats)
    /// over the `SearchStatRequest` capability, or pushed as the older
    /// `classifiedclickthrough` generic message (which Second Life sends with
    /// every `ClassifiedInfoReply`).
    ClassifiedClickStats(ClassifiedClickStats),
    /// Account-level facts from the login response (home, start look-at,
    /// maturity ratings, group limit, and the shared Library roots). Emitted
    /// once, right after [`Event::CircuitEstablished`].
    Account(Box<LoginAccount>),
    /// The agent's inventory folder skeleton (every folder, without item
    /// contents), parsed from the login response. Emitted once, right after
    /// [`Event::CircuitEstablished`], when the login provided it.
    InventorySkeleton(Vec<InventoryFolder>),
    /// The shared Library inventory's folder skeleton (every folder, without
    /// item contents), parsed from the login response (`inventory-skel-lib`).
    /// Emitted once, right after [`Event::CircuitEstablished`], when the login
    /// provided a non-empty library tree. The owning agent is
    /// [`LoginAccount::library_owner`].
    LibraryInventory(Vec<InventoryFolder>),
    /// The contents of an inventory folder (`InventoryDescendents`), in response
    /// to [`Session::request_folder_contents`](crate::Session::request_folder_contents):
    /// its immediate sub-folders and items.
    InventoryDescendents {
        /// The folder whose contents these are.
        folder_id: InventoryFolderKey,
        /// The folder version (for cache validation).
        version: i32,
        /// The total descendent count the simulator reports.
        descendents: i32,
        /// The immediate sub-folders.
        folders: Vec<InventoryFolder>,
        /// The items directly in the folder.
        items: Vec<InventoryItem>,
    },
    /// A single inventory item was created or its asset replaced by the
    /// simulator (`UpdateCreateInventoryItem`) — typically the reply to a
    /// [`Session::create_inventory_item`](crate::Session::create_inventory_item)
    /// or an item the sim materialised (e.g. an accepted inventory offer). The
    /// item is also merged into the session's live inventory cache.
    InventoryItemCreated {
        /// Whether the simulator approved (accepted) the creation.
        sim_approved: bool,
        /// The transaction id echoed from the originating request (nil if none).
        transaction_id: Uuid,
        /// The async callback id echoed from the originating request (`None` if
        /// none — the `0` wire sentinel, e.g. an item the sim materialised
        /// without a client request), used by a client to correlate the reply
        /// with its request.
        callback_id: Option<InventoryCallbackId>,
        /// The created/updated item.
        item: InventoryItem,
    },
    /// A batch inventory update the simulator pushed (`BulkUpdateInventory`),
    /// e.g. after a copy, a give, or a server-side reorganisation. The folders
    /// and items are merged into the session's live inventory cache, keeping the
    /// cached tree current without a re-fetch.
    InventoryBulkUpdate {
        /// The transaction id of the originating operation (nil if none).
        transaction_id: Uuid,
        /// Created or updated folders.
        folders: Vec<InventoryFolder>,
        /// Created or updated items.
        items: Vec<InventoryItem>,
        /// Per-item async callback correlation: `(item_id, callback_id)` pairs for
        /// every updated item carrying a non-zero `CallbackID`. The simulator
        /// echoes the callback id allocated by the originating request (e.g.
        /// [`Session::copy_inventory_item`](crate::Session::copy_inventory_item)),
        /// so a client can match the returned callback id to the resulting item
        /// even when the result arrives as a `BulkUpdateInventory` rather than an
        /// [`Event::InventoryItemCreated`]. Empty for delivery paths that carry no
        /// callback id (the CAPS event-queue / AIS3 forms).
        item_callbacks: Vec<(InventoryKey, InventoryCallbackId)>,
    },
    /// A folder this client asked for exists on the grid, under the id the
    /// grid gave it. Over UDP (`CreateInventoryFolder`) that is the id the
    /// client chose; Second Life's AIS3 mints its own and ignores an id the
    /// request names, so a caller that chains work on a new folder waits for
    /// this event and addresses the work to [`folder`](Self::InventoryFolderCreated::folder)'s id
    /// — as the reference viewer continues in its `createNewCategory`
    /// callback (`book/src/gridspec/inventory.md` § Changing inventory).
    InventoryFolderCreated {
        /// The id the [`Command::CreateInventoryFolder`](crate::Command::CreateInventoryFolder)
        /// asked for.
        requested: InventoryFolderKey,
        /// The folder as the grid made it.
        folder: InventoryFolder,
    },
    /// The agent's friends (the buddy list), parsed from the login response.
    /// Emitted once, right after [`Event::CircuitEstablished`], when the login
    /// provided a non-empty list.
    FriendList(Vec<Friend>),
    /// One or more friends came online (`OnlineNotification`). Only friends who
    /// grant this agent the see-online right are reported.
    FriendsOnline(Vec<FriendKey>),
    /// One or more friends went offline (`OfflineNotification`).
    FriendsOffline(Vec<FriendKey>),
    /// A friendship's rights changed (`ChangeUserRights`): either a friend
    /// changed the rights they grant this agent, or the simulator echoed a
    /// change this agent made to the rights it grants a friend (see
    /// [`granted_to_us`](Event::FriendRightsChanged::granted_to_us)).
    FriendRightsChanged {
        /// The friend the rights pertain to.
        friend_id: FriendKey,
        /// The new rights bitfield.
        rights: FriendRights,
        /// `true` when these are the rights the *friend* now grants this agent;
        /// `false` when they are the rights this agent grants the friend (a
        /// server echo of this agent's own [`Session::grant_user_rights`] call).
        ///
        /// [`Session::grant_user_rights`]: crate::Session::grant_user_rights
        granted_to_us: bool,
    },
    /// A friendship was terminated (`TerminateFriendship`): the simulator
    /// informs this agent that it is no longer a friend of `other` — either the
    /// other party removed this agent, or a removal this agent requested has
    /// been confirmed. A client mirroring the buddy list should drop `other`.
    FriendshipTerminated {
        /// The former friend this agent no longer has a friendship with.
        other: FriendKey,
    },
    /// Another agent offered this agent their calling card
    /// (`OfferCallingCard`) — a reference card to that avatar that, if accepted,
    /// is filed in this agent's Calling Cards inventory folder. This is not a
    /// friendship request. Reply by accepting or declining with the same
    /// [`transaction`](Event::CallingCardOffered::transaction).
    CallingCardOffered {
        /// The agent offering their calling card.
        offering_agent: AgentKey,
        /// Correlation id for the offer; echo it back when accepting or
        /// declining so the simulator can match the reply to this offer.
        transaction: TransactionId,
    },
    /// A calling card this agent offered was accepted (`AcceptCallingCard`).
    /// The accepter's destination inventory folder is theirs, not this agent's,
    /// so it is dropped.
    CallingCardAccepted {
        /// The agent who accepted this agent's calling card offer.
        agent: AgentKey,
        /// Correlation id echoed from the original [`Event::CallingCardOffered`]
        /// this agent sent.
        transaction: TransactionId,
    },
    /// A calling card this agent offered was declined (`DeclineCallingCard`).
    CallingCardDeclined {
        /// The agent who declined this agent's calling card offer.
        agent: AgentKey,
        /// Correlation id echoed from the original [`Event::CallingCardOffered`]
        /// this agent sent.
        transaction: TransactionId,
    },
    /// The simulator removed one or more inventory items server-side
    /// (`RemoveInventoryItem`) — e.g. an item was deleted from another session or
    /// moved to the trash. A client mirroring inventory should drop these items.
    InventoryItemsRemoved {
        /// The inventory items that no longer exist.
        items: Vec<InventoryKey>,
    },
    /// The simulator removed one or more inventory folders server-side
    /// (`RemoveInventoryFolder`). A client mirroring inventory should drop these
    /// folders (and their descendants).
    InventoryFoldersRemoved {
        /// The inventory folders that no longer exist.
        folders: Vec<InventoryFolderKey>,
    },
    /// The simulator removed a mixed set of inventory folders and items
    /// server-side in a single message (`RemoveInventoryObjects`). A client
    /// mirroring inventory should drop all of them.
    InventoryObjectsRemoved {
        /// The inventory folders that no longer exist.
        folders: Vec<InventoryFolderKey>,
        /// The inventory items that no longer exist.
        items: Vec<InventoryKey>,
    },
    /// The simulator re-parented (and optionally renamed) one or more inventory
    /// items server-side (`MoveInventoryItem`). A client mirroring inventory
    /// should apply each move to match.
    InventoryItemsMoved {
        /// Whether the simulator re-timestamped the moved items (`Stamp`).
        stamp: bool,
        /// The item relocations to apply.
        moves: Vec<InventoryItemMove>,
    },
    /// The current contents serial and Xfer filename of an in-world object's
    /// task inventory (`ReplyTaskInventory`), in reply to a
    /// [`Command::RequestTaskInventory`](crate::Command::RequestTaskInventory).
    /// Download the full listing from the filename via the `Xfer` system — or
    /// use [`Command::FetchTaskInventory`](crate::Command::FetchTaskInventory),
    /// which does that download and parse for you and surfaces
    /// [`Event::TaskInventoryContents`].
    TaskInventoryReply(TaskInventoryReply),
    /// The parsed contents of an in-world object's task inventory, in reply to a
    /// [`Command::FetchTaskInventory`](crate::Command::FetchTaskInventory): the
    /// simulator's `ReplyTaskInventory` was followed to its `Xfer` file, which
    /// was downloaded and parsed into the item listing. The `serial` matches the
    /// [`TaskInventoryReply`] that named the file; `items` is empty when the task
    /// inventory is empty.
    TaskInventoryContents {
        /// The in-world object (task) whose inventory this lists.
        task: ObjectKey,
        /// The contents serial the listing was fetched at.
        serial: i16,
        /// The parsed task inventory items.
        items: Vec<TaskInventoryItem>,
    },
    /// The answer to a
    /// [`Command::FetchTaskInventory`](crate::Command::FetchTaskInventory)
    /// that named the serial of a listing the caller holds: the prim is still
    /// at that serial, so the listing held is current and nothing was
    /// downloaded.
    TaskInventoryUnchanged {
        /// The in-world object (task) asked about.
        task: ObjectKey,
        /// The serial it is still at.
        serial: i16,
    },
    /// A
    /// [`Command::FetchTaskInventory`](crate::Command::FetchTaskInventory)
    /// was never answered: the grid said nothing of the prim for as long as
    /// a reply can take, or its capability failed for a prim that has since
    /// left the scene. No listing is coming, and whoever asked can stop
    /// waiting for one.
    TaskInventoryUnanswered {
        /// The prim asked about, or `None` for a request made before the
        /// prim was in the scene-graph cache.
        task: Option<ObjectKey>,
    },
    /// The experience a script in a prim was compiled under, in reply to a
    /// [`Command::RequestScriptExperience`](crate::Command::RequestScriptExperience).
    ScriptExperience {
        /// The prim holding the script.
        task: ObjectKey,
        /// The script.
        item_id: InventoryKey,
        /// The experience, or `None` for a script under none.
        experience: Option<ExperienceKey>,
    },
    /// A caller-initiated raw `Xfer` file download finished
    /// ([`Session::request_xfer`](crate::Session::request_xfer)): the assembled
    /// file bytes, tagged with the [`XferId`] the request returned so concurrent
    /// downloads can be told apart.
    XferDownloaded {
        /// The transfer id [`Session::request_xfer`](crate::Session::request_xfer)
        /// returned for this download.
        xfer_id: XferId,
        /// The complete downloaded file bytes.
        data: Vec<u8>,
    },
    /// A file the simulator offered over `InitiateDownload` finished
    /// downloading over the `Xfer` path. Today the only trigger is the region
    /// **terrain RAW** download (`EstateOwnerMessage`/`terrain`
    /// `["download filename", …]`, see
    /// [`Session::request_region_terrain_download`](crate::Session::request_region_terrain_download)):
    /// the simulator serialises the region heightmap to an LL RAW file and
    /// streams it back, and the assembled bytes surface here.
    ServerFileDownloaded {
        /// The viewer-side filename named in the download request and echoed by
        /// the simulator's `InitiateDownload`.
        viewer_filename: String,
        /// The complete downloaded file bytes.
        data: Vec<u8>,
    },
    /// An outbound `Xfer` file **upload** finished — the simulator confirmed the
    /// final packet. Today the only trigger is the region **terrain RAW** upload
    /// (`EstateOwnerMessage`/`terrain` `["upload filename", …]`, see
    /// [`Session::request_region_terrain_upload`](crate::Session::request_region_terrain_upload)):
    /// the client streams the RAW heightmap up over `Xfer`, the simulator loads
    /// it and re-broadcasts the changed terrain as
    /// [`Event::TerrainPatch`](Event::TerrainPatch)es.
    XferUploaded {
        /// The simulator-assigned transfer id from the `RequestXfer` that started
        /// the upload.
        xfer_id: XferId,
        /// The viewer-side filename the upload was named with.
        viewer_filename: String,
        /// The number of file bytes uploaded.
        byte_count: usize,
    },
    /// A downloaded `Xfer` file the session parses itself — the mute list or a
    /// task inventory listing — failed to parse. The download is the failure of
    /// that one request: the session carries on, and this stands in for the
    /// [`Event::MuteList`] / [`Event::TaskInventoryContents`] the requester was
    /// waiting for. The parse error is also logged at `error` level, since it
    /// means the grid wrote something this parser does not read yet.
    XferDecodeFailed {
        /// The transfer the file arrived on.
        xfer_id: XferId,
        /// Which file it was.
        file: XferListing,
        /// Why it did not parse.
        error: WireError,
    },
    /// An in-flight `Xfer` transfer (upload or download) was aborted, so it will
    /// not complete — either by the simulator (`AbortXfer`) or by this session
    /// giving up on a transfer that stopped making progress for
    /// [`XFER_STALL_TIMEOUT`](crate::XFER_STALL_TIMEOUT), which sends the same
    /// `AbortXfer` the other way. Surfaced so a caller waiting on
    /// [`Event::XferUploaded`](Event::XferUploaded) /
    /// [`Event::ServerFileDownloaded`](Event::ServerFileDownloaded) is not left
    /// hanging.
    XferAborted {
        /// The transfer id that was aborted.
        xfer_id: XferId,
        /// The abort reason code (an `LLTErrorCode`; negative on error, per the
        /// reference viewer). A local give-up on a stalled transfer reports the
        /// reference's `LL_ERR_TCP_TIMEOUT` (`-23016`), which is what
        /// `LLXfer::abort` sends in the same situation; a download refused for
        /// running past the length it may occupy reports
        /// `LL_ERR_CANNOT_OPEN_FILE` (`-42`), which is what
        /// `LLXferManager::processReceiveData` sends when the receiver cannot
        /// take the bytes that arrived.
        result: i32,
    },
    /// A task-inventory item's asset arrived over the legacy UDP Transfer path
    /// (`TransferInfo` + `TransferPacket` stream), in reply to a
    /// [`Session::fetch_task_item_asset`](crate::Session::fetch_task_item_asset)
    /// — how a script or notecard body is read out of a prim's contents (this
    /// source type has no HTTP capability on either grid).
    TaskItemAssetReceived {
        /// The transfer id the fetch returned.
        transfer_id: TransferId,
        /// The prim whose task inventory holds the item.
        task: ObjectKey,
        /// The task-inventory item whose asset this is.
        item: InventoryKey,
        /// The asset type the request named.
        asset_type: AssetType,
        /// The complete asset bytes.
        data: Vec<u8>,
    },
    /// An item of the agent's own inventory's asset arrived over the legacy UDP
    /// Transfer path, in reply to a
    /// [`Session::fetch_inventory_item_asset`](crate::Session::fetch_inventory_item_asset).
    InventoryItemAssetReceived {
        /// The transfer id the fetch returned.
        transfer_id: TransferId,
        /// The inventory item whose asset this is.
        item: InventoryKey,
        /// The asset type the request named.
        asset_type: AssetType,
        /// The complete asset bytes.
        data: Vec<u8>,
    },
    /// The gestures the account left active, from the login answer's
    /// `gestures` array (asked for with the `gestures` login option; Second
    /// Life sends it only then). Sent once per login, and only when the
    /// array names any. Both grids drop a gesture deactivated or removed
    /// since; neither restates the set later in the session.
    ActiveGestures(Vec<GestureActivation>),
    /// The estate covenant notecard's asset arrived over the legacy UDP
    /// Transfer path, in reply to a
    /// [`Session::fetch_estate_covenant_asset`](crate::Session::fetch_estate_covenant_asset)
    /// (estate assets have no HTTP capability on either grid).
    EstateCovenantAssetReceived {
        /// The transfer id the fetch returned.
        transfer_id: TransferId,
        /// The complete notecard asset bytes.
        data: Vec<u8>,
    },
    /// A legacy UDP asset Transfer failed: the `TransferInfo` reported a
    /// non-`Ok` status (e.g. [`UnknownSource`](TransferStatus::UnknownSource)
    /// for a missing asset, or
    /// [`InsufficientPermissions`](TransferStatus::InsufficientPermissions)),
    /// or the stream went quiet for
    /// [`ASSET_TRANSFER_TIMEOUT`](crate::ASSET_TRANSFER_TIMEOUT) and this
    /// session gave up on it ([`Abort`](TransferStatus::Abort)) — either way no
    /// asset bytes will arrive. Distinct from
    /// [`Event::AssetTransferFailed`](Event::AssetTransferFailed), which
    /// reports the modern HTTP fetch path.
    TransferFailed {
        /// The transfer id the fetch returned.
        transfer_id: TransferId,
        /// The inventory item (the agent's, or a task's) the transfer read, or
        /// `None` for one that reads no item (the estate covenant) — so a
        /// consumer that did not keep the transfer id can still tell whose
        /// fetch failed.
        item: Option<InventoryKey>,
        /// The failure status the simulator reported.
        status: TransferStatus,
    },
    /// The agent's own account contact preferences (`UserInfoReply`), in reply
    /// to a `UserInfoRequest`.
    UserInfo(UserInfo),
    /// A delayed-derez of an in-world object succeeded with no inventory created
    /// on the viewer (`DeRezAck`) — e.g. a save into task inventory. Correlate
    /// it back to the originating derez via the
    /// [`transaction`](Event::DeRezAck::transaction).
    DeRezAck {
        /// Correlation id echoed from the originating derez request.
        transaction: TransactionId,
        /// Whether the derez succeeded.
        success: bool,
    },
    /// The simulator forced this agent's object selection (`ForceObjectSelect`),
    /// e.g. when a god or an LSL `llForceMouselook`-style action selects objects
    /// on the agent's behalf.
    ForceObjectSelect {
        /// Whether to clear the agent's current selection before applying
        /// [`objects`](Event::ForceObjectSelect::objects) (`ResetList`).
        reset_list: bool,
        /// The objects the simulator forced into the selection.
        objects: Vec<ScopedObjectId>,
    },
    /// The simulator granted this agent god-like powers (`GrantGodlikePowers`),
    /// in response to a god-level request. The wire `Token` is checked on the
    /// simulator and ignored by the viewer, so it is dropped.
    GodlikePowersGranted {
        /// The granted god level (`0` revokes god mode).
        god_level: u8,
    },
    /// The agent's active group, title, and powers changed (`AgentDataUpdate`):
    /// pushed on login and after [`Session::activate_group`](crate::Session::activate_group).
    ActiveGroupChanged(Box<ActiveGroup>),
    /// The agent's group memberships (`AgentGroupDataUpdate`), pushed on login
    /// and when membership changes.
    GroupMemberships(Vec<GroupMembership>),
    /// A group's member roster (`GroupMembersReply`), in response to
    /// [`Session::request_group_members`](crate::Session::request_group_members).
    GroupMembers {
        /// The group whose members these are.
        group_id: GroupKey,
        /// The request id echoed from the request.
        request_id: Uuid,
        /// The total member count the simulator reports.
        member_count: i32,
        /// The members in this reply.
        members: Vec<GroupMember>,
    },
    /// A group's roles (`GroupRoleDataReply`), in response to
    /// [`Session::request_group_roles`](crate::Session::request_group_roles).
    GroupRoleData {
        /// The group whose roles these are.
        group_id: GroupKey,
        /// The request id echoed from the request.
        request_id: Uuid,
        /// The total role count the simulator reports across all packets of this
        /// (potentially multi-packet) reply, so a client can tell when the role
        /// set is complete.
        role_count: i32,
        /// The roles.
        roles: Vec<GroupRole>,
    },
    /// A group's role↔member pairings (`GroupRoleMembersReply`), in response to
    /// [`Session::request_group_role_members`](crate::Session::request_group_role_members).
    GroupRoleMembers {
        /// The group whose pairings these are.
        group_id: GroupKey,
        /// The request id echoed from the request.
        request_id: Uuid,
        /// The total role↔member pair count the simulator reports across all
        /// packets of this (potentially multi-packet) reply, so a client can tell
        /// when the pairing set is complete.
        total_pairs: u32,
        /// The role↔member pairs in this reply.
        pairs: Vec<GroupRoleMember>,
    },
    /// The agent's selectable titles in a group (`GroupTitlesReply`), in response
    /// to [`Session::request_group_titles`](crate::Session::request_group_titles).
    GroupTitles {
        /// The group whose titles these are.
        group_id: GroupKey,
        /// The request id echoed from the request.
        request_id: Uuid,
        /// The titles.
        titles: Vec<GroupTitle>,
    },
    /// A group's profile (`GroupProfileReply`), in response to
    /// [`Session::request_group_profile`](crate::Session::request_group_profile).
    GroupProfileReceived(Box<GroupProfile>),
    /// A group's notices (`GroupNoticesListReply`), in response to
    /// [`Session::request_group_notices`](crate::Session::request_group_notices).
    GroupNotices {
        /// The group whose notices these are.
        group_id: GroupKey,
        /// The notice headers.
        notices: Vec<GroupNotice>,
    },
    /// A group's ban list, read over the `GroupAPIv1` capability in response
    /// to [`Command::RequestGroupBans`](crate::Command::RequestGroupBans) and
    /// after every [`Command::BanGroupMembers`](crate::Command::BanGroupMembers)
    /// / [`Command::UnbanGroupMembers`](crate::Command::UnbanGroupMembers).
    GroupBans {
        /// The group whose bans these are.
        group_id: GroupKey,
        /// Every avatar banned from it, in id order.
        bans: Vec<GroupBan>,
    },
    /// A group's financial summary (`GroupAccountSummaryReply`), in response to
    /// [`Command::RequestGroupAccountSummary`](crate::Command::RequestGroupAccountSummary).
    GroupAccountSummary(GroupAccountSummary),
    /// A group's itemised accounting detail (`GroupAccountDetailsReply`), in
    /// response to
    /// [`Command::RequestGroupAccountDetails`](crate::Command::RequestGroupAccountDetails).
    GroupAccountDetails(GroupAccountDetails),
    /// A group's transaction log (`GroupAccountTransactionsReply`), in response to
    /// [`Command::RequestGroupAccountTransactions`](crate::Command::RequestGroupAccountTransactions).
    GroupAccountTransactions(GroupAccountTransactions),
    /// A group's active proposals (`GroupActiveProposalItemReply`), in response to
    /// [`Command::RequestGroupActiveProposals`](crate::Command::RequestGroupActiveProposals).
    GroupActiveProposals {
        /// The group the proposals belong to.
        group_id: GroupKey,
        /// The request's transaction id, echoed for correlation.
        transaction_id: Uuid,
        /// The total number of active proposals in the reply set.
        total_num_items: u32,
        /// The proposals in this reply message.
        proposals: Vec<GroupActiveProposalItem>,
    },
    /// One finished proposal from a group's vote history
    /// (`GroupVoteHistoryItemReply`), in response to
    /// [`Command::RequestGroupVoteHistory`](crate::Command::RequestGroupVoteHistory).
    GroupVoteHistory {
        /// The group the proposal belongs to.
        group_id: GroupKey,
        /// The request's transaction id, echoed for correlation.
        transaction_id: Uuid,
        /// The total number of history items in the reply set.
        total_num_items: u32,
        /// The finished proposal and its per-candidate tallies.
        item: GroupVoteHistoryItem,
    },
    /// A message was received in a group IM session (an `ImprovedInstantMessage`
    /// with `from_group` set and the `IM_SESSION_SEND` dialog). The session id is
    /// the group id.
    GroupSessionMessage {
        /// The group (and IM session) the message belongs to.
        group_id: GroupKey,
        /// The sender's agent id.
        from_agent_id: AgentKey,
        /// The sender's display name.
        from_name: String,
        /// The message text.
        message: String,
        /// The whole message as it arrived — its region, place, time, estate
        /// and bucket, which the fields above leave out.
        im: Box<InstantMessage>,
    },
    /// A participant joined or left a group IM session (an
    /// `ImprovedInstantMessage` with the `IM_SESSION_INVITE`/`SessionAdd` or
    /// `IM_SESSION_LEAVE`/`SessionDrop` dialog and `from_group` set).
    GroupSessionParticipant {
        /// The group (and IM session) id.
        group_id: GroupKey,
        /// The participant's agent id.
        agent_id: AgentKey,
        /// `true` when the participant joined, `false` when they left.
        joined: bool,
    },
    /// A message was received in an ad-hoc conference IM session (an
    /// `ImprovedInstantMessage` with the `IM_SESSION_SEND` dialog and
    /// `from_group` clear). The session id distinguishes a conference from a
    /// group session ([`Event::GroupSessionMessage`], where `from_group` is set).
    ConferenceSessionMessage {
        /// The conference's IM session id.
        session_id: Uuid,
        /// The sender's agent id.
        from_agent_id: AgentKey,
        /// The sender's display name.
        from_name: String,
        /// The message text.
        message: String,
        /// The whole message as it arrived — its region, place, time, estate
        /// and bucket, which the fields above leave out.
        im: Box<InstantMessage>,
    },
    /// A participant joined or left an ad-hoc conference IM session (an
    /// `ImprovedInstantMessage` with the `IM_SESSION_INVITE`/`SessionAdd` or
    /// `IM_SESSION_LEAVE` dialog and `from_group` clear).
    ConferenceSessionParticipant {
        /// The conference's IM session id.
        session_id: Uuid,
        /// The participant's agent id.
        agent_id: AgentKey,
        /// `true` when the participant joined, `false` when they left.
        joined: bool,
    },
    /// The agent was invited to an ad-hoc conference / group IM session, delivered
    /// over the CAPS event queue as a `ChatterBoxInvitation` (the modern path).
    /// Join by sending into the session
    /// ([`Session::send_conference_message`](crate::Session::send_conference_message)).
    ConferenceInvited {
        /// The IM session id to join.
        session_id: Uuid,
        /// The inviting agent's id.
        from_agent_id: AgentKey,
        /// The inviting agent's display name.
        from_name: String,
        /// The session kind multiplexed over the invitation (from the
        /// `message_params.type` dialog byte): a group chat
        /// ([`ImDialog::SessionGroupStart`]), an ad-hoc conference
        /// ([`ImDialog::SessionConferenceStart`]), or a plain session add — so a
        /// client can tell a group IM from an ad-hoc conference before joining.
        dialog: ImDialog,
        /// The session the invitation is to: a group IM (whose id is
        /// [`session_id`](Self::ConferenceInvited::session_id)), an ad-hoc
        /// conference, or a 1:1 voice call with the inviter. Read from the
        /// invitation — a voice invitation's `invitation_type` names a 1:1 call,
        /// a text one's `from_group` a group — or as the session reads it:
        /// Second Life invites to a group session with `from_group` clear, so an
        /// invitation under the id of a group the agent is in is the group's
        /// (the reference's `gAgent.isInGroup`).
        session: ChatSessionKind,
        /// The session's human-readable name (the group or conference name),
        /// supplied directly in the event body; for a group IM the same label is
        /// also carried inside
        /// [`binary_bucket`](Self::ConferenceInvited::binary_bucket).
        session_name: String,
        /// The accompanying message text.
        message: String,
        /// Which channel(s) the invitation is to: an `instantmessage` body is a
        /// text invitation (the reference joins it at once), a `voice` body a
        /// voice call (the reference asks the user).
        channel: InviteChannel,
        /// The source region's id (nil if not provided — OpenSim sends nil).
        region_id: Uuid,
        /// The inviting agent's region-local position, in metres.
        position: RegionCoordinates,
        /// The parent estate id of the source.
        parent_estate_id: u32,
        /// The inviting agent's timestamp as a Unix time in seconds (`None` when
        /// unset on the wire — the `0` sentinel).
        timestamp: Option<u32>,
        /// The dialog-dependent binary payload. For a group IM this carries the
        /// group/session name used to label the session; empty for an ordinary
        /// conference invite.
        binary_bucket: Vec<u8>,
    },
    /// The simulator's answer to a session **start** we requested — the CAPS
    /// event-queue `ChatterBoxSessionStartReply`, sent after a
    /// [`Session::start_conference`](crate::Session::start_conference) (or its
    /// modern `ChatSessionRequest` `"start conference"` equivalent) and after a
    /// [`Session::start_group_session`](crate::Session::start_group_session).
    ///
    /// The session id we minted is a **temporary** one: the grid answers with
    /// the id the session actually has, and the two differ for an ad-hoc
    /// conference on Second Life. The session registry is re-keyed onto
    /// [`session_id`](Self::ChatSessionStarted::session_id) before this event is
    /// surfaced, so a driver only has to move whatever *it* keyed by the
    /// temporary id (an open conversation tab, say). A group session's reply
    /// names the group id it already had, so the re-key is then a no-op.
    ChatSessionStarted {
        /// The session id **we** minted and sent the start with.
        temp_session_id: ImSessionId,
        /// The session id the grid gave the session — what every later message,
        /// invite and roster update names it by. Equal to
        /// [`temp_session_id`](Self::ChatSessionStarted::temp_session_id) on a
        /// grid that keeps the client's id (OpenSim's group sessions).
        session_id: ImSessionId,
        /// Whether the session started. On `false` the session was **not**
        /// created and the registry entry for the temporary id is dropped;
        /// [`error`](Self::ChatSessionStarted::error) says why.
        success: bool,
        /// The session's human-readable name from the reply's `session_info`
        /// (empty when the reply carries none, as a failure reply does).
        session_name: String,
        /// Whether the reply's `session_info` advertises a voice channel.
        voice_enabled: bool,
        /// The grid's failure reason (empty on success).
        error: String,
    },
    /// A session opened as an ad-hoc conference turned out to be a group's.
    /// Second Life sends group chat with `from_group` clear, so a group line
    /// (or invitation) that arrives before the agent's group memberships is
    /// read as a conference; when the membership list (or a join) names that
    /// id as a group, the session registry moves the
    /// [`Conference`](ChatSessionKind::Conference) entry onto the
    /// [`Group`](ChatSessionKind::Group) one, merging into a group session
    /// already open, before this event is surfaced. A driver moves whatever
    /// *it* keyed by the conference (an open conversation tab, say). Surfaced
    /// before the membership event that caused it.
    ChatSessionMovedToGroup {
        /// The group, whose id is also the id the conference was opened under.
        group_id: GroupKey,
    },
    /// The grid's answer to something said or done in a group or conference
    /// session — the CAPS event-queue `ChatterBoxSessionEventReply`. The
    /// reference shows the error of a refusal and nothing else.
    ChatSessionEventReply {
        /// The session the answer is about.
        session_id: Uuid,
        /// Whether what was done was taken.
        success: bool,
        /// What was done, as the grid names it.
        event: String,
        /// Why it was refused (empty when taken).
        error: String,
    },
    /// Joining a session's voice
    /// ([`Command::JoinSessionVoice`](crate::Command::JoinSessionVoice)) came to
    /// nothing: the grid refused the request for the session's channel, or
    /// refused to start the 1:1 call it needed. The session's optimistic
    /// `voice.joined` has been cleared; the text conversation is untouched.
    /// The reference deactivates the channel and shows a notice.
    SessionVoiceFailed {
        /// The session whose voice was being joined.
        session: ChatSessionKind,
        /// Why it failed.
        reason: SessionVoiceFailure,
    },
    /// A session whose voice we joined
    /// ([`Command::JoinSessionVoice`](crate::Command::JoinSessionVoice)) now
    /// knows its channel: an invitation or an answer carried it, or the grid
    /// answered the join's `call` with it. Under WebRTC this is where the
    /// reference connects: it provisions the channel with a `multiagent`
    /// `ProvisionVoiceAccountRequest` carrying its JSEP offer and the channel's
    /// id and credentials (`LLVoiceWebRTCAdHocConnection`). The caller's
    /// WebRTC engine, which owns the offer, sends that as
    /// [`Command::RequestVoiceAccount`](crate::Command::RequestVoiceAccount)
    /// with a [`VoiceProvisionRequest::webrtc_channel`](sl_wire::VoiceProvisionRequest::webrtc_channel);
    /// the runtime provisions nothing itself on a join. Surfaced once per
    /// join, and only for a channel with an id.
    SessionVoiceChannelReady {
        /// The session whose voice was joined.
        session: ChatSessionKind,
        /// The channel to connect to.
        channel: VoiceChannelInfo,
    },
    /// The grid closed a group or conference session on the agent — the CAPS
    /// event-queue `ForceCloseChatterBoxSession`.
    ChatSessionForceClosed {
        /// The session.
        session_id: Uuid,
        /// Why, as the grid names it.
        reason: String,
    },
    /// A group or conference session's roster changed — the CAPS event-queue
    /// `ChatterBoxSessionAgentListUpdates` push, which is how Second Life tells
    /// a participant who came in, who left, who moderates and whose text a
    /// moderator took away. The session registry folds each entry's transition
    /// into the session's participants (and the voice flag into its voice
    /// members) before this is surfaced; an update for a session the registry
    /// does not hold is surfaced all the same.
    ChatSessionAgentsUpdated {
        /// The session the update is about, as the grid names it.
        session_id: Uuid,
        /// What the update says of each agent, in agent-id order.
        updates: Vec<ChatSessionAgentUpdate>,
    },
    /// The result of a [`Session::create_group`](crate::Session::create_group)
    /// (`CreateGroupReply`).
    CreateGroupResult {
        /// The new group's id (nil on failure).
        group_id: GroupKey,
        /// Whether creation succeeded.
        success: bool,
        /// The grid's human-readable result message.
        message: String,
    },
    /// The result of a [`Session::join_group`](crate::Session::join_group)
    /// (`JoinGroupReply`).
    JoinGroupResult {
        /// The group joined.
        group_id: GroupKey,
        /// Whether the join succeeded.
        success: bool,
    },
    /// The result of a [`Session::leave_group`](crate::Session::leave_group)
    /// (`LeaveGroupReply`).
    LeaveGroupResult {
        /// The group left.
        group_id: GroupKey,
        /// Whether the leave succeeded.
        success: bool,
    },
    /// The agent was removed from a group (`AgentDropGroup`) — by leaving,
    /// ejection, or the group being dissolved.
    DroppedFromGroup {
        /// The group the agent is no longer in.
        group_id: GroupKey,
    },
    /// The result of an
    /// [`Session::eject_group_members`](crate::Session::eject_group_members)
    /// (`EjectGroupMemberReply`).
    EjectGroupMemberResult {
        /// The group a member was ejected from.
        group_id: GroupKey,
        /// Whether the ejection succeeded.
        success: bool,
    },
    /// A scripted object showed a dialog (`ScriptDialog`, i.e. `llDialog` or
    /// `llTextBox`). Respond with
    /// [`Session::reply_script_dialog`](crate::Session::reply_script_dialog).
    ScriptDialog(Box<ScriptDialog>),
    /// A scripted object requested permissions (`ScriptQuestion`, i.e.
    /// `llRequestPermissions`). Grant a subset with
    /// [`Session::answer_script_permissions`](crate::Session::answer_script_permissions).
    ScriptPermissionRequest(Box<ScriptPermissionRequest>),
    /// A scripted object asked to open a URL (`LoadURL`, i.e. `llLoadURL`). There
    /// is no protocol reply; the client decides whether to open it.
    LoadUrl(Box<LoadUrlRequest>),
    /// A scripted object pointed the agent at a place (`ScriptTeleportRequest`,
    /// i.e. `llMapDestination`), for the client to track and show on its world
    /// map. Nobody is teleported.
    ScriptTeleport(Box<ScriptTeleportRequest>),
    /// A scripted object took or released some of the agent's movement controls
    /// (`ScriptControlChange`, i.e. `llTakeControls`/`llReleaseControls`), after
    /// the agent granted it
    /// [`ScriptPermissions::TAKE_CONTROLS`](crate::ScriptPermissions::TAKE_CONTROLS).
    /// Each entry says which controls and whether they still drive the avatar.
    /// Forcibly release all of them with
    /// [`Session::release_script_controls`](crate::Session::release_script_controls).
    ScriptControlChange(Vec<ScriptControl>),
    /// A snapshot of the session's script-permission mirror, surfaced in reply to
    /// a [`Command::QueryScriptPermissions`](crate::Command::QueryScriptPermissions).
    ///
    /// Unlike every other [`Event`], this is **synthesized locally** — it does
    /// not originate from an inbound message. Each runtime builds it from
    /// [`Session::script_permission_state`](crate::Session::script_permission_state)
    /// when it dispatches the query command, and pushes it onto its event stream.
    ScriptPermissionState(ScriptPermissionState),
    /// The light chat-session list, surfaced in reply to a
    /// [`Command::QueryChatSessions`](crate::Command::QueryChatSessions). Ordered
    /// newest-first and carrying no history (page it separately with
    /// [`Command::QueryChatHistoryPage`](crate::Command::QueryChatHistoryPage)).
    ///
    /// Like [`Event::ScriptPermissionState`], this is **synthesized locally** —
    /// each runtime builds it from
    /// [`Session::chat_sessions_info`](crate::Session::chat_sessions_info) when it
    /// dispatches the query. The payload is an `Arc<[…]>` so handing it across the
    /// channel is an `Arc` clone, never a deep copy.
    ChatSessions(Arc<[ChatSessionInfo]>),
    /// One bounded, newest-first page of a chat session's history, surfaced in
    /// reply to a [`Command::QueryChatHistoryPage`](crate::Command::QueryChatHistoryPage)
    /// and **synthesized locally** from
    /// [`Session::history_page`](crate::Session::history_page). `prev` pages older
    /// when `Some`. The `messages` payload is an `Arc<[…]>` (an `Arc` clone across
    /// the channel, never a deep copy).
    ChatHistoryPage {
        /// Which chat session this page is of (echoes the query).
        session: ChatSessionKind,
        /// The page's messages, newest first, bounded to the requested limit.
        messages: Arc<[SessionMessage]>,
        /// A cursor for the next (older) page, or `None` at the oldest retained
        /// message.
        prev: Option<MessageCursor>,
    },
    /// One bounded, newest-first page of **nearby (local) chat** history, surfaced
    /// in reply to a
    /// [`Command::QueryNearbyChatHistoryPage`](crate::Command::QueryNearbyChatHistoryPage)
    /// and **synthesized locally** by the runtime from the on-disk transcript.
    /// `prev` pages older when `Some`. The `lines` payload is an `Arc<[…]>` (an
    /// `Arc` clone across the channel, never a deep copy).
    ///
    /// Separate from [`ChatHistoryPage`](Self::ChatHistoryPage) because nearby chat
    /// is not a keyed [`ChatSessionKind`] session — see
    /// [`NearbyHistoryLine`](crate::NearbyHistoryLine).
    NearbyChatHistoryPage {
        /// The page's lines, newest first, bounded to the requested limit.
        lines: Arc<[NearbyHistoryLine]>,
        /// A cursor for the next (older) page, or `None` at the oldest line on
        /// disk.
        prev: Option<MessageCursor>,
    },
    /// A group / conference session's **server-side recent-message backlog**,
    /// decoded from a `ChatSessionRequest` `fetch history` reply (auto-issued
    /// when the session is joined, or requested explicitly via
    /// [`Command::FetchSessionHistory`](crate::Command::FetchSessionHistory)).
    /// `messages` is oldest-first and already de-duplicated against the live
    /// ring (the message that triggered a lazy-open fetch arrives both live and
    /// in the backlog) — exactly the buffer
    /// [`Session::server_history`](crate::Session::server_history) then holds.
    /// Emitted only when the de-duplicated backlog is non-empty. Server history
    /// is what was said *before* this client was listening; it is **never
    /// written to the on-disk transcript** (transcript = what this client heard
    /// live). Second-Life only — stock OpenSim has no `ChatSessionRequest`
    /// capability, so this event never fires there.
    SessionServerHistory {
        /// Which chat session the backlog belongs to.
        kind: ChatSessionKind,
        /// The backlog, oldest-first, de-duplicated against the live ring.
        messages: Vec<ServerHistoryMessage>,
    },
    /// The buddy cache with each friend's online flag, surfaced in reply to a
    /// [`Command::QueryFriends`](crate::Command::QueryFriends) and **synthesized
    /// locally** from [`Session::friends_presence`](crate::Session::friends_presence).
    /// The payload is an `Arc<[…]>` (an `Arc` clone across the channel).
    FriendsSnapshot(Arc<[FriendPresence]>),
    /// One bounded page of an inventory folder's held contents, surfaced in reply
    /// to a [`Command::QueryInventoryFolder`](crate::Command::QueryInventoryFolder)
    /// and **synthesized locally** from
    /// [`Session::inventory_folder_page`](crate::Session::inventory_folder_page).
    /// `prev` continues the next page when `Some`. The `folders` / `items`
    /// payloads are `Arc<[…]>` (an `Arc` clone across the channel, never a deep
    /// copy of the window).
    InventoryFolderPage {
        /// Which folder this page is of (echoes the query).
        folder: InventoryFolderKey,
        /// The paged folder's **own** contents state when the page was built
        /// (after any on-demand fetch the query scheduled), or `None` if the
        /// session does not know the folder. A sub-folder's state rides in
        /// `folders`, but nothing else ever reports the paged folder's: a root
        /// has no parent page, and a parent paged before its child finished
        /// loading reported the child as it was then.
        state: Option<FolderState>,
        /// The page's sub-folders (resolved view types), bounded to the limit.
        folders: Arc<[FolderInfo]>,
        /// The page's items (resolved view types), bounded to the limit.
        items: Arc<[ItemInfo]>,
        /// A cursor for the next page, or `None` at the end of the folder.
        prev: Option<InventoryCursor>,
    },
    /// The inventory tree roots — the agent's own root and the read-only Library
    /// root — surfaced in reply to a
    /// [`Command::QueryInventoryRoots`](crate::Command::QueryInventoryRoots) and
    /// **synthesized locally** from
    /// [`Session::inventory_root`](crate::Session::inventory_root) /
    /// [`Session::library_root`](crate::Session::library_root). Both keys are
    /// `Copy`, so the event is trivially cheap (no `Arc`).
    InventoryRoots {
        /// The agent's own inventory root folder, or `None` if not yet known.
        agent_root: Option<InventoryFolderKey>,
        /// The read-only shared Library root folder, or `None` if not present.
        library_root: Option<InventoryFolderKey>,
    },
    /// A snapshot of the agent's known inventory **folders** — each with its
    /// resolved [`FolderType`](crate::FolderType) and fetch
    /// [`FolderState`](crate::FolderState) — surfaced in reply to a
    /// [`Command::QueryInventoryFolders`](crate::Command::QueryInventoryFolders)
    /// and **synthesized locally** from
    /// [`Session::inventory_folder_infos`](crate::Session::inventory_folder_infos).
    /// The login skeleton seeds every folder into the held model at login, so this
    /// carries the whole folder structure (types and all) even before any contents
    /// fetch — the reliable way to locate a system folder such as the Current
    /// Outfit folder by type.
    InventoryFolders(Arc<[FolderInfo]>),
    /// A scripted object set follow-camera parameters (`SetFollowCamProperties`,
    /// i.e. `llSetCameraParams`), after the agent granted it
    /// [`ScriptPermissions::CONTROL_CAMERA`](crate::ScriptPermissions::CONTROL_CAMERA).
    /// Carries the object id and the list of parameter/value pairs.
    SetFollowCamProperties {
        /// The scripted object that set the camera parameters.
        object_id: ObjectKey,
        /// The follow-camera parameters and their values.
        properties: Vec<FollowCamPropertyValue>,
    },
    /// A scripted object cleared its follow-camera parameters
    /// (`ClearFollowCamProperties`, i.e. `llClearCameraParams`), releasing
    /// control of the agent's camera.
    ClearFollowCamProperties {
        /// The scripted object that cleared the camera parameters.
        object_id: ObjectKey,
    },
    /// The simulator saved an object back into the agent's inventory item
    /// (`SaveAssetIntoInventory`): an attachment that came off is stored again,
    /// so wearing the item now wears what was taken off
    /// (`LLInventoryModel::processSaveAssetIntoInventory`). Second Life sends
    /// it on a detach; OpenSim sends none. One addressed to another agent is
    /// dropped.
    AssetSavedIntoInventory {
        /// The inventory item the object was saved into.
        item_id: InventoryKey,
        /// The asset now holding the object.
        new_asset_id: Uuid,
    },
    /// The agent's mute (block) list, in response to
    /// [`Session::request_mute_list`](crate::Session::request_mute_list): the
    /// list was downloaded (via the file-transfer `Xfer` path) and parsed, or is
    /// empty. Edits made with [`Session::mute`](crate::Session::mute) /
    /// [`unmute`](crate::Session::unmute) take effect server-side; re-request to
    /// see the updated list.
    MuteList(Vec<MuteEntry>),
    /// The simulator reported that the agent's cached mute list is still current
    /// (`UseCachedMuteList`), in response to
    /// [`Session::request_mute_list`](crate::Session::request_mute_list) with a
    /// non-zero CRC; no list was re-downloaded.
    MuteListUnchanged,
    /// The simulator answered a sit request (`AvatarSitResponse`) after a
    /// [`Session::sit_on`](crate::Session::sit_on); the session has sent the
    /// completing `AgentSit`.
    SitResult {
        /// The object sat upon.
        sit_object: ObjectKey,
        /// The `AutoPilot` flag: nominally whether the viewer should walk to
        /// the seat first. Second Life and OpenSim both set it on **every**
        /// response, whatever the distance, and both have the avatar on the
        /// seat before an `AgentSit` could arrive, so it says nothing.
        autopilot: bool,
        /// The seat position relative to the object, in metres. Not where to
        /// draw the avatar: Second Life states a scriptless seat's a third of
        /// a metre low and OpenSim a scripted one's as the script's own sit
        /// target, 0.35 m low. The avatar's own object update, a child of
        /// the seat, carries the position both grids mean.
        sit_position: Vector,
        /// The seated orientation relative to the object — which way the avatar
        /// faces once seated.
        sit_rotation: Rotation,
        /// The scripted-sit camera eye position relative to the seat
        /// (`llSetCameraEyeOffset`); the zero vector when the seat's script sets
        /// no custom camera.
        camera_eye_offset: Vector,
        /// The scripted-sit camera focus point relative to the seat
        /// (`llSetCameraAtOffset`); the zero vector when the seat's script sets
        /// no custom camera.
        camera_at_offset: Vector,
        /// Whether sitting forces the avatar into mouselook (set by vehicles and
        /// weapon huds).
        force_mouselook: bool,
    },
    /// An object entered the current region's scene graph: the first
    /// `ObjectUpdate`/`ObjectUpdateCompressed` seen for its local id (or the
    /// first full update after a [`Session::request_objects`](crate::Session::request_objects)
    /// cache-miss fetch). Carries the full decoded [`Object`].
    ObjectAdded(Box<Object>),
    /// A known object changed: a later full/compressed `ObjectUpdate`, or a
    /// motion-only `ImprovedTerseObjectUpdate` (which updates the
    /// [`Object::motion`] of an already-cached object). Carries the merged
    /// [`Object`].
    ObjectUpdated(Box<Object>),
    /// The simulator's frame time-dilation changed (`RegionData.TimeDilation`,
    /// carried by every object-update message). The value is the fraction of
    /// real time the region's physics frame is achieving, `0.0`..=`1.0`: `1.0`
    /// is a healthy, fully-keeping-up region, lower values mean the sim is
    /// lagging and an object's interpolated (dead-reckoned) motion should be
    /// scaled down accordingly between updates. Emitted only when the value
    /// changes for a region (the raw 16-bit value is de-duplicated), not on every
    /// object update.
    TimeDilation {
        /// The region whose time dilation this is.
        region_handle: RegionHandle,
        /// The time dilation, `0.0`..=`1.0` (the raw `u16` divided by `65535`).
        dilation: f32,
    },
    /// A message of the object-update stream arrived: its form and the
    /// objects it named. Emitted once per message, ahead of the per-object
    /// events it gives rise to.
    ObjectStreamBatch(Box<ObjectStreamBatch>),
    /// An object left the scene (`KillObject`): it was removed from the region
    /// cache.
    ObjectRemoved {
        /// The region the object was in (0 if it was never fully cached).
        region_handle: RegionHandle,
        /// The object's region-local id, scoped to the circuit it belonged to.
        local_id: ScopedObjectId,
    },
    /// An object's extended properties (`ObjectProperties`), in response to
    /// [`Session::request_object_properties`](crate::Session::request_object_properties)
    /// (which selects the object). If the object is in the scene cache its
    /// [`Object::properties`] is updated too.
    ObjectProperties(Box<ObjectProperties>),
    /// An object's condensed broadcast properties (`ObjectPropertiesFamily`), in
    /// response to a
    /// [`Command::RequestObjectPropertiesFamily`](crate::Command::RequestObjectPropertiesFamily).
    /// Carries just the owner/permissions/sale summary a viewer shows on hover or
    /// in the pay/report dialogs, without needing the object selected.
    ObjectPropertiesFamily {
        /// The object's condensed properties.
        properties: ObjectPropertiesFamily,
    },
    /// An object's pay-button layout (`PayPriceReply`), in response to a
    /// [`Command::RequestPayPrice`](crate::Command::RequestPayPrice): the default
    /// pay amount and the quick-pay button amounts the viewer offers (a value of
    /// `-1`/`-2` is LL's convention for "hide"/"default" buttons).
    PayPriceReply {
        /// The object queried.
        object_id: ObjectKey,
        /// The default pay amount, in L$ (`-1` if the object sets none).
        default_pay_price: i32,
        /// The quick-pay button amounts, in L$.
        pay_buttons: Vec<i32>,
    },
    /// A task script's run state (`ScriptRunningReply`), in response to a
    /// [`Command::RequestScriptRunning`](crate::Command::RequestScriptRunning).
    ScriptRunning {
        /// The object (task) holding the script.
        object_id: ObjectKey,
        /// The script inventory item inside that task.
        item_id: InventoryKey,
        /// Whether the script is currently running.
        running: bool,
    },
    /// An object's per-face **media-on-a-prim** settings, decoded from an
    /// `ObjectMedia` capability GET reply (the runtime `RequestObjectMedia`
    /// command). Each [`faces`](Event::ObjectMedia::faces) slot is the
    /// [`MediaEntry`] for one prim face, or `None` for a face with no media. Set
    /// it with the `SetObjectMedia` command or navigate a single face with
    /// `NavigateObjectMedia`.
    ObjectMedia {
        /// The object the media belongs to.
        object_id: ObjectKey,
        /// The media version string (`x-mv:<serial>/<uuid>`); the same value the
        /// object's [`Object::media_url`] carries, advanced on every change.
        version: String,
        /// Per-face media, one slot per prim face in order; `None` for a face
        /// that has no media.
        faces: Vec<Option<MediaEntry>>,
    },
    /// A GLTF (PBR) material **override** pushed by the simulator in a
    /// `GenericStreamingMessage` (method `0x4175`): the per-face material
    /// changes layered on an object's base GLTF materials. Per the asset-fetch
    /// scope the per-face GLTF documents are not parsed — each is surfaced as
    /// its raw notation-LLSD bytes in [`overrides`](Event::GltfMaterialOverride::overrides),
    /// positionally correlated with [`faces`](Event::GltfMaterialOverride::faces).
    /// Arrives on the root and neighbouring (child) regions.
    GltfMaterialOverride {
        /// The region the override applies in (the source simulator's handle, or
        /// `0` if not yet known).
        region_handle: RegionHandle,
        /// The scoped region-local id of the overridden object.
        local_id: ScopedObjectId,
        /// The face indices carrying an override, in order.
        faces: Vec<u8>,
        /// The raw per-face override LLSD (notation-encoded), one per face in
        /// [`faces`](Event::GltfMaterialOverride::faces); left undecoded.
        overrides: Vec<Vec<u8>>,
    },
    /// The legacy (normal/specular) materials returned by a `RenderMaterials`
    /// capability POST (the runtime `RequestRenderMaterials` command) — the
    /// path stock OpenSim implements. Each [`RenderMaterialEntry`] pairs a
    /// material id (referenced per face by a `TextureEntry`) with its decoded
    /// `LegacyMaterial`.
    RenderMaterials(Vec<RenderMaterialEntry>),
    /// The reply to a `ModifyMaterialParams` capability POST (the runtime
    /// `ModifyMaterialParams` command, which sets GLTF materials on object
    /// faces): whether the simulator accepted the change, and any message.
    MaterialParamsResult {
        /// Whether the modification succeeded.
        success: bool,
        /// The simulator's status message (empty on success).
        message: String,
    },
    /// The reply to a `ProvisionVoiceAccountRequest` capability POST (the runtime
    /// `RequestVoiceAccount` command): the agent's voice-chat account — either
    /// legacy Vivox SIP credentials or a WebRTC JSEP answer (see
    /// [`VoiceAccountInfo`]). This is the grid-side *signalling* only; opening
    /// the Vivox or WebRTC audio session itself is out of this client's scope.
    VoiceAccountProvisioned(VoiceAccountInfo),
    /// The reply to a `ParcelVoiceInfoRequest` capability POST (the runtime
    /// `RequestParcelVoiceInfo` command): the current parcel's voice channel
    /// (its `channel_uri`, absent when the parcel has no voice).
    ParcelVoiceInfo(ParcelVoiceInfo),
    /// The reply to a `GetExperienceInfo` capability GET (the runtime
    /// `RequestExperienceInfo` command): the metadata for the requested
    /// experiences, with any ids the grid could not resolve folded in as
    /// [`missing`](ExperienceInfo::missing) placeholders.
    ExperienceInfo(Vec<ExperienceInfo>),
    /// The reply to a `FindExperienceByName` capability GET (the runtime
    /// `FindExperiences` command): one page of experiences matching the query,
    /// with the grid's own word on whether a page follows or precedes it (see
    /// [`ExperienceSearchPage`]) — a question a page of results cannot answer
    /// about itself.
    ExperienceSearchResults(ExperienceSearchPage),
    /// The reply to a `GetExperiences` capability GET or an `ExperiencePreferences`
    /// PUT/DELETE (the runtime `RequestExperiencePermissions` /
    /// `SetExperiencePermission` commands): the agent's per-experience preferences
    /// — the experiences it has `allowed` and those it has `blocked`.
    ExperiencePermissions {
        /// The experiences the agent admits.
        allowed: Vec<ExperienceKey>,
        /// The experiences the agent blocks.
        blocked: Vec<ExperienceKey>,
    },
    /// The reply to an `AgentExperiences` capability GET (the runtime
    /// `RequestOwnedExperiences` command): the experiences the agent owns.
    OwnedExperiences(Vec<ExperienceKey>),
    /// The reply to a `GetAdminExperiences` capability GET (the runtime
    /// `RequestAdminExperiences` command): the experiences the agent administers.
    AdminExperiences(Vec<ExperienceKey>),
    /// The reply to a `GetCreatorExperiences` capability GET (the runtime
    /// `RequestCreatorExperiences` command): the experiences the agent created.
    CreatorExperiences(Vec<ExperienceKey>),
    /// The reply to a `GroupExperiences` capability GET (the runtime
    /// `RequestGroupExperiences` command): the experiences the queried
    /// [`group_id`](Self::GroupExperiences::group_id) owns.
    GroupExperiences {
        /// The group the experiences belong to (the queried id, echoed by the
        /// runtime since the cap reply does not carry it).
        group_id: GroupKey,
        /// The experiences the group owns.
        experience_ids: Vec<ExperienceKey>,
    },
    /// The reply to an `IsExperienceAdmin` capability GET (the runtime
    /// `RequestExperienceAdmin` command): whether the agent administers the
    /// queried experience.
    ExperienceAdminStatus {
        /// The queried experience (echoed by the runtime).
        experience_id: ExperienceKey,
        /// Whether the agent is an admin of it.
        is_admin: bool,
    },
    /// The reply to an `IsExperienceContributor` capability GET (the runtime
    /// `RequestExperienceContributor` command): whether the agent contributes to
    /// the queried experience.
    ExperienceContributorStatus {
        /// The queried experience (echoed by the runtime).
        experience_id: ExperienceKey,
        /// Whether the agent is a contributor to it.
        is_contributor: bool,
    },
    /// The reply to an `UpdateExperience` capability POST (the runtime
    /// `UpdateExperience` command): the experience's metadata after the edit.
    ExperienceUpdated(ExperienceInfo),
    /// The reply to a `RegionExperiences` capability GET or POST (the runtime
    /// `RequestRegionExperiences` / `SetRegionExperiences` commands): the region's
    /// experience allow / block / trust lists.
    RegionExperiences {
        /// The experiences the region allows.
        allowed: Vec<ExperienceKey>,
        /// The experiences the region blocks.
        blocked: Vec<ExperienceKey>,
        /// The experiences the region trusts (privileged, key-grid scope).
        trusted: Vec<ExperienceKey>,
        /// The estate's **default experience**, when the reply named one.
        ///
        /// The reference appends it to the trusted list and refuses to remove
        /// it there (`LLPanelRegionExperiences::processResponse` →
        /// `setStickyFunction`), and filters it out of the Allowed and Blocked
        /// pickers. A grid without an estate default omits the key, which is
        /// [`None`] here — the key's absence says nothing about the previous
        /// reply, so a consumer keeps the default it last read.
        default_experience: Option<ExperienceKey>,
    },
    /// The reply to an `ExperienceQuery` capability GET (the runtime
    /// [`Command::QueryParcelExperiences`](crate::Command::QueryParcelExperiences)):
    /// for each queried experience, whether the parcel admits it.
    ///
    /// The parcel is echoed from the request — the reply names only the
    /// experiences — so a viewer that has walked on again can tell this answer
    /// is about land it has already left and ignore it, as the reference does by
    /// re-reading the agent's parcel when its coroutine resumes.
    ParcelExperiences {
        /// The parcel that was asked about, as the region numbers them.
        parcel_id: i32,
        /// Each queried experience and whether that parcel admits it, in id
        /// order.
        experiences: Vec<(ExperienceKey, bool)>,
    },
    /// A decoded terrain (or wind/cloud/water) patch arrived in a `LayerData`
    /// message and was added to or refreshed in the terrain cache. For a
    /// [`Land`](crate::TerrainLayerType::Land) patch the [`values`](TerrainPatch::values)
    /// are ground heights in metres for one 16×16 block of the region; see
    /// [`Session::terrain_height`](crate::Session::terrain_height) and
    /// [`Session::terrain_patches`](crate::Session::terrain_patches).
    TerrainPatch(Box<TerrainPatch>),
    /// A `LayerData` message arrived: what its headers state and the patches
    /// it carried, in order. Emitted once per message, ahead of the
    /// [`Event::TerrainPatch`] of each patch in it.
    TerrainLayerBatch(Box<TerrainLayerBatch>),
    /// A region's wind field arrived: a wind `LayerData` message's two patches
    /// paired into their east-west and north-south components. Emitted after
    /// the message's [`Event::TerrainPatch`]es, which cannot be told apart on
    /// their own (both sit at patch position (0, 0)). A wind message of any
    /// other shape emits none.
    RegionWind(Box<RegionWind>),
    /// A requested texture finished downloading: the reassembled
    /// [`Texture`] from the legacy UDP image path
    /// ([`Session::request_texture`](crate::Session::request_texture)) or the
    /// HTTP `GetTexture` capability (the runtime `FetchTexture` command). The
    /// image bytes are the raw (usually JPEG-2000) codestream, not pixels.
    TextureReceived(Box<Texture>),
    /// A requested texture will not arrive: it does not exist in the asset store
    /// (`ImageNotInDatabase`), its HTTP fetch returned 404 or errored, or its
    /// legacy UDP stream stalled through
    /// [`TEXTURE_DOWNLOAD_MAX_ATTEMPTS`](crate::TEXTURE_DOWNLOAD_MAX_ATTEMPTS)
    /// re-requests and the session gave up on it. Carries the texture's UUID.
    TextureNotFound(TextureKey),
    /// A requested generic asset finished downloading: the [`Asset`] fetched
    /// over the HTTP `ViewerAsset` / `GetMesh` capability (a runtime `FetchAsset`
    /// / `FetchMesh` command).
    AssetReceived(Box<Asset>),
    /// A generic asset fetch (a runtime `FetchAsset` / `FetchMesh` command over
    /// the HTTP `ViewerAsset` / `GetMesh` capability) failed: the asset is
    /// missing (a `404`) or the HTTP request errored.
    AssetTransferFailed {
        /// The asset UUID that was requested.
        asset_id: Uuid,
        /// The asset class that was requested.
        asset_type: AssetType,
        /// The failure status.
        status: TransferStatus,
    },
    /// A CAPS asset upload finished successfully (the modern two-step uploader:
    /// `NewFileAgentInventory`, `UploadBakedTexture`, or one of the
    /// `Update*AgentInventory` capabilities). Carries the newly stored asset's
    /// UUID and, when the upload created or updated an inventory item, that item's
    /// UUID (`None` for a temporary baked texture, which has no inventory item).
    AssetUploaded {
        /// The newly stored asset's UUID (`new_asset`).
        new_asset: Uuid,
        /// The created/updated inventory item's UUID (`new_inventory_item`), or
        /// `None` when the upload produced no inventory item (a baked texture).
        new_inventory_item: Option<Uuid>,
        /// The item a `NewFileAgentInventory` upload **created**, assembled from
        /// the metadata the upload asked for and the ids the completion named
        /// (see [`uploaded_inventory_item`](crate::uploaded_inventory_item)).
        /// `None` for an upload that created no item — a baked texture, or an
        /// `Update*Inventory` save onto an item that already exists.
        ///
        /// It is carried because **no grid announces a created item**: both
        /// Second Life and OpenSim were measured sending nothing after a
        /// capability upload that creates one, so a client that files inventory
        /// only from pushes never learns of its own upload. The runtime has
        /// already folded this item into the session's inventory cache by the
        /// time the event is delivered, so a consumer that keeps its own model
        /// can equally re-read the folder.
        created: Option<Box<InventoryItem>>,
    },
    /// A legacy transaction asset upload finished — the completion of a
    /// [`Session::save_inventory_asset`](crate::Session::save_inventory_asset)
    /// (the `AssetUploadComplete` message). Distinct from
    /// [`AssetUploaded`](Self::AssetUploaded), which reports the modern CAPS
    /// uploader: this reports the UDP path that saves an edited asset back onto
    /// its existing inventory item. The item's asset id is bound separately by
    /// the accompanying `UpdateInventoryItem`, so no inventory-item id is carried.
    ///
    /// An oversized save whose bytes the simulator never pulled also lands here
    /// with `success == false`, once its upload offer expires
    /// ([`XFER_OFFER_TIMEOUT`](crate::XFER_OFFER_TIMEOUT)) — the save has no
    /// other completion path, so without it the caller would wait forever. So
    /// does a save the simulator simply never answers, after
    /// [`INVENTORY_SAVE_TIMEOUT`](crate::INVENTORY_SAVE_TIMEOUT).
    InventoryAssetSaved {
        /// The [`TransactionId`] the save was started with
        /// ([`Session::save_inventory_asset`](crate::Session::save_inventory_asset)),
        /// or `None` for a completion the session has no record of asking for.
        ///
        /// This is the correlation token, and the only one there is: the wire
        /// completion names the stored asset, not the item, so an editor with a
        /// save in flight tells its own result from another save's by the
        /// transaction it minted — without it, whichever save completes first
        /// is reported to whoever is waiting.
        transaction_id: Option<TransactionId>,
        /// The stored asset's UUID (`combine(transaction_id, secure_session_id)`).
        asset_id: Uuid,
        /// Whether the simulator accepted and stored the asset.
        success: bool,
    },
    /// A CAPS asset upload failed: the capability POST returned an error state,
    /// omitted the uploader URL, or the HTTP request failed. Carries a
    /// human-readable reason (the grid's error message when one was supplied).
    AssetUploadFailed {
        /// A description of the failure.
        reason: String,
    },
    /// Whether the agent may upload mesh, in reply to a
    /// [`Command::RequestMeshUploadFlag`](crate::Command::RequestMeshUploadFlag).
    MeshUploadFlag(MeshUploadStatus),
    /// Which page holds the region's simulator release notes, in reply to a
    /// [`Command::RequestServerReleaseNotes`](crate::Command::RequestServerReleaseNotes).
    ServerReleaseNotes(crate::ServerReleaseNotes),
    /// An inventory thumbnail was uploaded
    /// ([`Command::UploadInventoryThumbnail`](crate::Command::UploadInventoryThumbnail))
    /// and the grid set it on its target.
    InventoryThumbnailUploaded {
        /// What the thumbnail is for.
        target: ThumbnailTarget,
        /// The thumbnail's texture asset.
        new_asset: Uuid,
    },
    /// An inventory thumbnail upload failed: the region grants no
    /// `InventoryThumbnailUpload`, the request failed, or the grid refused
    /// the image.
    InventoryThumbnailUploadFailed {
        /// What the thumbnail was for.
        target: ThumbnailTarget,
        /// A description of the failure (the grid's own words where it gave
        /// any).
        reason: String,
    },
    /// A postcard sent over the `SendPostcard` capability
    /// ([`Command::SendPostcardViaCaps`](crate::Command::SendPostcardViaCaps))
    /// was taken by the grid.
    PostcardSent,
    /// A postcard could not be sent: the region grants no `SendPostcard`, the
    /// request failed, or the grid refused it.
    PostcardFailed {
        /// A description of the failure.
        reason: String,
    },
    /// A queued [`Command`](crate::Command) could not be sent — typically
    /// because there is no circuit yet, its scoped id names a region the session
    /// has left, or the request failed to encode. The action did not happen;
    /// the session carries on, since one bad request is not the end of a login.
    ///
    /// Emitted by the tokio driver. The Bevy driver reports the same failure as
    /// its `SlCommandFailed` message, which carries the typed error.
    CommandFailed {
        /// The failing command's variant name, from
        /// [`Command::name`](crate::Command::name) (`"DeleteObjects"` for
        /// [`Command::DeleteObjects`](crate::Command::DeleteObjects)).
        command: Cow<'static, str>,
        /// Why the send failed.
        reason: String,
    },
    /// A script upload ([`Command::UploadScript`](crate::Command::UploadScript))
    /// completed and the **simulator compiled** the source. Distinct from
    /// [`AssetUploaded`](Self::AssetUploaded)/[`AssetUploadFailed`](Self::AssetUploadFailed):
    /// the transport succeeded, so this reports the *compile* outcome.
    /// `compiled == false` with a non-empty [`errors`](Self::ScriptUploaded::errors)
    /// is a successful upload whose source failed to compile (the simulator still
    /// stored the source). A transport-level failure arrives as
    /// [`AssetUploadFailed`](Self::AssetUploadFailed) instead.
    ScriptUploaded {
        /// The stored source asset's UUID (`new_asset`), if the completion
        /// reported one.
        new_asset: Option<Uuid>,
        /// The updated inventory item's UUID (`new_inventory_item`), if reported.
        new_inventory_item: Option<Uuid>,
        /// Whether the simulator compiled the source successfully. When the grid
        /// does not report a `compiled` field but the upload completed, this is
        /// `true`.
        compiled: bool,
        /// The compiler diagnostics, parsed from the response's `errors` array
        /// (empty on a clean compile). Present even when `compiled` is `true`
        /// (some grids report warnings here).
        errors: Vec<ScriptCompileError>,
        /// The script's running state echoed back for a task-inventory upload
        /// (`is_script_running`), or `None` for an agent-inventory upload.
        running: Option<bool>,
    },
    /// Another avatar's appearance arrived (`AvatarAppearance`): its decoded
    /// baked textures and visual parameters, pushed when the avatar comes into
    /// range or restyles. Use the baked texture ids (see [`avatar_texture`](crate::avatar_texture)) with
    /// [`Session::request_texture`](crate::Session::request_texture) to render it.
    AvatarAppearance(Box<AvatarAppearance>),
    /// The agent's own current wearables (`AgentWearablesUpdate`): the simulator's
    /// authoritative view of the outfit, pushed at login and after every wearable
    /// change. Request a refresh with
    /// [`Session::request_wearables`](crate::Session::request_wearables); change
    /// the outfit with [`Session::set_wearing`](crate::Session::set_wearing).
    AgentWearables {
        /// The update's serial number (increments on each change; used to drop
        /// out-of-order updates).
        serial: u32,
        /// The worn wearables.
        wearables: Vec<Wearable>,
    },
    /// The grid's reply to a server-side appearance-bake request (the modern
    /// Second Life `UpdateAvatarAppearance` capability POST; see
    /// [`CAP_UPDATE_AVATAR_APPEARANCE`](crate::CAP_UPDATE_AVATAR_APPEARANCE)).
    /// The baked appearance itself arrives separately as an
    /// [`Event::AvatarAppearance`] over UDP; this only reports whether the bake
    /// request was accepted.
    ServerAppearanceUpdate {
        /// Whether the grid accepted the bake request.
        success: bool,
        /// The grid's error message when [`success`](Event::ServerAppearanceUpdate::success)
        /// is `false`, if any.
        error: Option<String>,
        /// On a Current-Outfit-Folder version mismatch, the COF version the grid
        /// expected — re-request with this version. `None` otherwise.
        expected_cof_version: Option<i32>,
    },
    /// The grid's reply to an `IncrementCOFVersion` capability `GET` (see
    /// [`CAP_INCREMENT_COF_VERSION`](crate::CAP_INCREMENT_COF_VERSION)): the
    /// agent's Current Outfit Folder version after the bump.
    CofVersionIncremented {
        /// The new Current Outfit Folder version, or `None` when the request
        /// failed or its reply named no version — a caller retries, as the
        /// reference does.
        version: Option<i32>,
    },
    /// The simulator's reply to a baked-texture cache query
    /// (`AgentCachedTextureResponse`), in response to
    /// [`Session::request_cached_textures`](crate::Session::request_cached_textures):
    /// for each queried slot, the cached baked texture id the simulator already
    /// has (nil if it has none, meaning that bake must be uploaded).
    CachedTextureResponse {
        /// The serial number echoed from the request.
        serial: i32,
        /// The cached baked textures, as `(texture slot index, cached texture id)`
        /// pairs; a nil id means no cached bake for that slot.
        textures: Vec<(u8, Uuid)>,
    },
    /// The simulator could not find one of the agent's temporary baked-avatar
    /// textures and is asking the viewer to rebake and re-upload it
    /// (`RebakeAvatarTextures`). A baking client should regenerate the named
    /// baked texture and upload it again; a headless bot with no appearance
    /// pipeline can ignore this.
    RebakeAvatarTextures {
        /// The baked texture the simulator is missing and wants re-uploaded.
        texture_id: TextureKey,
    },
    /// Another avatar's currently-playing animations (`AvatarAnimation`),
    /// pushed by the simulator whenever an avatar's animation set changes. The
    /// list is the *complete* set of animations that avatar is now playing — an
    /// animation that stops simply drops out of a later update — so a renderer
    /// or bot should treat each event as the authoritative state, not a delta.
    /// Trigger the agent's own animations with
    /// [`Session::play_animation`](crate::Session::play_animation) /
    /// [`Session::stop_animation`](crate::Session::stop_animation).
    AvatarAnimation {
        /// The avatar whose animation state this describes.
        avatar_id: AgentKey,
        /// The animations that avatar is currently playing.
        animations: Vec<PlayingAnimation>,
        /// The raw `PhysicalAvatarEventList` blocks — one opaque `TypeData`
        /// byte blob per block. These carry physics/ragdoll events; neither
        /// the reference viewer's `process_avatar_animation` nor OpenSim
        /// assigns the payload any documented structure (the viewer ignores
        /// the block and OpenSim never populates it), so the bytes are
        /// surfaced verbatim rather than decoded. Almost always empty.
        physical_events: Vec<Vec<u8>>,
    },
    /// An animated-mesh (animesh) object's currently-signalled animations
    /// (`ObjectAnimation`), pushed by the simulator whenever a scripted object's
    /// animation set changes (e.g. `llStartObjectAnimation`). As with
    /// [`Event::AvatarAnimation`], the list is the *complete* authoritative set
    /// of animations now playing on the object — an animation that stops simply
    /// drops out of a later update — not a delta.
    ObjectAnimation {
        /// The animated object whose animation state this describes.
        object_id: ObjectKey,
        /// The animations the object is currently playing.
        animations: Vec<ObjectPlayingAnimation>,
    },
    /// Coarse (minimap) positions of nearby avatars (`CoarseLocationUpdate`).
    /// The simulator pushes this periodically; each [`CoarseLocation`] gives an
    /// avatar's whole-metre position relative to the region's south-west corner.
    CoarseLocationUpdate {
        /// The nearby avatars' coarse positions.
        locations: Vec<CoarseLocation>,
        /// The index of the agent's own entry in `locations`, if present.
        you: Option<usize>,
        /// The index of the tracked ("prey") agent in `locations`, if any (set
        /// after a [`Command::TrackAgent`](crate::Command::TrackAgent)).
        prey: Option<usize>,
        /// The region these coarse positions belong to — the source circuit's
        /// region. A `CoarseLocationUpdate` arrives on the root circuit *and* on
        /// each child (neighbour) circuit, and its `x`/`y` are relative to *that*
        /// region's south-west corner, so a consumer needs the region handle to
        /// place a neighbour region's dots into world space (R24).
        region_handle: RegionHandle,
    },
    /// Transient HUD effects from nearby avatars (`ViewerEffect`): look-at /
    /// point-at gaze hints, the editing/touch beam, and the other effects a
    /// viewer renders for a short time. A single message may batch several.
    ViewerEffect(Vec<ViewerEffect>),
    /// The reply to a [`Command::FindAgent`](crate::Command::FindAgent) lookup
    /// (`FindAgent`): the located global positions of the queried agent.
    FindAgentReply {
        /// The requesting agent (the "hunter").
        hunter: Uuid,
        /// The located agent (the "prey").
        prey: Uuid,
        /// The found global `(x, y)` positions, in metres.
        locations: Vec<(f64, f64)>,
    },
    /// The people results of a [`Command::DirFindQuery`](crate::Command::DirFindQuery)
    /// run with [`DirFindFlags::PEOPLE`](crate::DirFindFlags::PEOPLE) (`DirPeopleReply`).
    DirPeopleReply {
        /// The query this answers (echoed from the request).
        query_id: Uuid,
        /// The matched people.
        results: Vec<DirPeopleResult>,
    },
    /// The group results of a [`Command::DirFindQuery`](crate::Command::DirFindQuery)
    /// run with [`DirFindFlags::GROUPS`](crate::DirFindFlags::GROUPS) (`DirGroupsReply`).
    DirGroupsReply {
        /// The query this answers (echoed from the request).
        query_id: Uuid,
        /// The matched groups.
        results: Vec<DirGroupResult>,
    },
    /// The event results of a [`Command::DirFindQuery`](crate::Command::DirFindQuery)
    /// run with [`DirFindFlags::EVENTS`](crate::DirFindFlags::EVENTS) (`DirEventsReply`).
    DirEventsReply {
        /// The query this answers (echoed from the request).
        query_id: Uuid,
        /// The matched events.
        results: Vec<DirEventResult>,
        /// The search-status flags (`STATUS_SEARCH_EVENTS_*`); `0` on success.
        status: u32,
    },
    /// The results of a [`Command::DirClassifiedQuery`](crate::Command::DirClassifiedQuery)
    /// (`DirClassifiedReply`).
    DirClassifiedReply {
        /// The query this answers (echoed from the request).
        query_id: Uuid,
        /// The matched classifieds.
        results: Vec<DirClassifiedResult>,
        /// The search-status flags (`STATUS_SEARCH_CLASSIFIEDS_*`); `0` on success.
        status: u32,
    },
    /// The results of a [`Command::DirPlacesQuery`](crate::Command::DirPlacesQuery)
    /// (`DirPlacesReply`).
    DirPlacesReply {
        /// The query this answers (echoed from the request).
        query_id: Uuid,
        /// The matched places.
        results: Vec<DirPlaceResult>,
        /// The search-status flags (`STATUS_SEARCH_PLACES_*`); `0` on success.
        status: u32,
    },
    /// The results of a [`Command::DirLandQuery`](crate::Command::DirLandQuery)
    /// (`DirLandReply`).
    DirLandReply {
        /// The query this answers (echoed from the request).
        query_id: Uuid,
        /// The matched land parcels.
        results: Vec<DirLandResult>,
    },
    /// The land products a land row's
    /// [`product_sku`](crate::DirLandResult::product_sku) names, in answer to
    /// a [`Command::RequestLandProducts`](crate::Command::RequestLandProducts)
    /// over the `ProductInfoRequest` capability.
    LandProducts(Vec<LandProduct>),
    /// The results of an [`Command::AvatarPickerRequest`](crate::Command::AvatarPickerRequest)
    /// name autocomplete (`AvatarPickerReply`).
    AvatarPickerReply {
        /// The query this answers (echoed from the request).
        query_id: Uuid,
        /// The matched names.
        results: Vec<AvatarPickerResult>,
    },
    /// The results of a [`Command::PlacesQuery`](crate::Command::PlacesQuery)
    /// land-holdings lookup (`PlacesReply`).
    PlacesReply {
        /// The query this answers (echoed from the request).
        query_id: Uuid,
        /// The correlation id echoed from the request.
        transaction_id: Uuid,
        /// The matched land holdings.
        results: Vec<PlacesResult>,
    },
    /// The full detail of an in-world event, in response to a
    /// [`Command::EventInfoRequest`](crate::Command::EventInfoRequest)
    /// (`EventInfoReply`).
    EventInfoReply {
        /// The event's full listing.
        info: EventInfo,
    },
    /// A one-shot spatial sound the simulator wants played at a fixed location
    /// (`SoundTrigger` — e.g. a scripted `llTriggerSound`, a collision sound, or
    /// a sound from a neighbouring region). Unlike [`Event::AttachedSound`] this
    /// sound is not bound to an object: it plays once at `position` and is then
    /// forgotten. Fetch the clip with
    /// the HTTP `ViewerAsset` capability (a runtime [`FetchAsset`](crate::Command::FetchAsset) command).
    SoundTrigger {
        /// The sound asset to play.
        sound_id: Uuid,
        /// The owner of the object that triggered the sound.
        owner_id: Uuid,
        /// The object that triggered the sound (nil if none).
        object_id: ObjectKey,
        /// The triggering object's parent (root) id, or `None` when the object
        /// is itself the root (the wire `ParentID` is nil).
        parent_id: Option<ObjectKey>,
        /// The handle of the region the sound plays in. Because a `SoundTrigger`
        /// can originate in a neighbouring region, this need not be the agent's
        /// current region.
        region_handle: RegionHandle,
        /// The sound's position, region-local to `region_handle`.
        position: Vector,
        /// The linear gain (volume), `0.0`..=`1.0`.
        gain: f32,
    },
    /// A looping or one-shot sound attached to an in-world object
    /// (`AttachedSound` — a scripted `llPlaySound`/`llLoopSound`). The sound
    /// follows the object; a later [`Event::AttachedSoundGainChange`] for the
    /// same `object_id` changes its volume, and the object stops the sound by
    /// sending a fresh `AttachedSound` with [`SoundFlags::STOP`]. Fetch the clip
    /// with the HTTP `ViewerAsset` capability (a runtime [`FetchAsset`](crate::Command::FetchAsset) command).
    AttachedSound {
        /// The sound asset to play.
        sound_id: Uuid,
        /// The object the sound is attached to.
        object_id: ObjectKey,
        /// The object owner's id.
        owner_id: Uuid,
        /// The linear gain (volume), `0.0`..=`1.0`.
        gain: f32,
        /// The playback flags (loop / sync / queue / stop).
        flags: SoundFlags,
    },
    /// The volume of a sound already attached to an object changed
    /// (`AttachedSoundGainChange`). Applies to the current [`Event::AttachedSound`]
    /// for the same `object_id`.
    AttachedSoundGainChange {
        /// The object whose attached-sound volume changed.
        object_id: ObjectKey,
        /// The new linear gain (volume), `0.0`..=`1.0`.
        gain: f32,
    },
    /// The simulator asks the viewer to pre-fetch one or more sound assets it is
    /// about to play (`PreloadSound`), so playback is not delayed by the fetch.
    /// A client that wants gap-free audio can fetch each clip up front with
    /// the HTTP `ViewerAsset` capability (a runtime [`FetchAsset`](crate::Command::FetchAsset) command); a client that
    /// does not care can ignore this event.
    PreloadSound {
        /// The sounds to pre-fetch (each with its owning object and owner).
        sounds: Vec<SoundPreload>,
    },
    /// A general notification from the simulator (`AlertMessage`): a plain,
    /// already-localized message string to show the user, optionally accompanied
    /// by structured [`AlertInfo`] keys (which the viewer would look up in its
    /// `alerts.xml` for a localized rendering) and the agent ids the alert is
    /// directed at (usually empty — a region-wide alert).
    AlertMessage {
        /// The human-readable message text (`AlertData.Message`). Empty if the
        /// simulator sent only a keyed [`AlertInfo`].
        message: String,
        /// Structured, localizable alert keys and their substitution parameters
        /// (`AlertInfo`). Empty when the simulator sent only a plain string.
        alert_info: Vec<AlertInfo>,
        /// The agents this alert is directed at (`AgentInfo`). Usually empty.
        agents: Vec<Uuid>,
    },
    /// A notification directed at a specific agent (`AgentAlertMessage`): like
    /// [`AlertMessage`](Self::AlertMessage) but addressed to one agent and with a
    /// `modal` flag saying whether the viewer should block on a dialog.
    AgentAlertMessage {
        /// The agent the alert is addressed to.
        agent_id: AgentKey,
        /// Whether the alert should be shown as a modal (blocking) dialog rather
        /// than a transient notification.
        modal: bool,
        /// The message text.
        message: String,
    },
    /// The simulator reported one or more "mean collisions" (`MeanCollisionAlert`):
    /// the data behind the viewer's "Bumps, Pushes & Hits" panel — avatars
    /// bumped, pushed, or hit with objects.
    MeanCollisionAlert(Vec<MeanCollision>),
    /// The agent's health changed (`HealthMessage`), e.g. in a damage-enabled
    /// region. `100.0` is full health; `0.0` triggers the home teleport.
    HealthMessage {
        /// The agent's current health.
        health: f32,
    },
    /// The simulator constrained the camera distance because of an obstruction
    /// (`CameraConstraint`): a collision plane `[nx, ny, nz, d]` (a unit normal
    /// and a distance) the viewer uses to keep the camera from clipping into
    /// objects.
    CameraConstraint {
        /// The camera collision plane as `[nx, ny, nz, d]`.
        plane: [f32; 4],
    },
    /// An estate manager froze or thawed the agent (`ViewerFrozenMessage`):
    /// `frozen` is `true` when the viewer has been frozen (it should suppress
    /// its own movement and controls) and `false` when it has been thawed. This
    /// is the receive side of the estate-tools freeze / `llFreezeAvatar`.
    ViewerFrozen {
        /// `true` when frozen, `false` when thawed.
        frozen: bool,
    },
    /// The simulator's view of this agent's pathfinding state changed
    /// (`AgentStateUpdate`, pushed over the CAPS event queue on every
    /// arrival). SL-only — OpenSim never sends it.
    AgentStateUpdate {
        /// Whether the agent is currently permitted to rebake (regenerate)
        /// this region's navmesh.
        can_modify_navmesh: bool,
        /// The preferences the push names, if it names any. **Not the stored
        /// set**, which is [`Event::AgentPreferences`]: on a session's first
        /// arrival in a region aditi named General for an Adult account, and
        /// it named a hover height of zero with 0.3 m stored (2026-12-01).
        /// The reference viewer ignores them, and so should
        /// anything that shows, saves or restores a preference.
        preferences: Option<Box<AgentPreferences>>,
    },
    /// A region's navmesh build status changed (`NavMeshStatusUpdate`, pushed
    /// over the CAPS event queue). SL-only — OpenSim never sends it.
    NavMeshStatus(NavMeshStatus),
    /// The simulator dropped this agent from a group (`AgentDropGroup`, pushed
    /// over the CAPS event queue) — e.g. the agent was ejected or the group was
    /// dissolved. The client should drop the group from its cached membership.
    AgentDroppedFromGroup {
        /// The group the agent is no longer a member of.
        group: GroupKey,
    },
    /// An avatar's display name changed (`DisplayNameUpdate`, pushed over the
    /// CAPS event queue), so a client mirroring the name cache can refresh it.
    /// SL-only — OpenSim never pushes it.
    DisplayNameUpdate(Box<DisplayNameUpdate>),
    /// The result of this agent's own set-display-name request
    /// (`SetDisplayNameReply`, pushed over the CAPS event queue). SL-only.
    SetDisplayNameReply(Box<SetDisplayNameReply>),
    /// The simulator asks the client to re-fetch the region's environment
    /// (`WindLightRefresh`, pushed over the CAPS event queue) — e.g. after an
    /// estate-manager change to the region's windlight settings.
    WindLightRefresh {
        /// Whether the client should interpolate the environment transition
        /// (the wire `Interpolate` flag) rather than apply it instantly.
        interpolate: bool,
    },
    /// The reply to a region debug-console command (`SimConsoleResponse`, pushed
    /// over the CAPS event queue), carrying the command's raw text output.
    SimConsoleResponse {
        /// The console command's output text.
        output: String,
    },
    /// The voice protocol version a region requires (`RequiredVoiceVersion`,
    /// pushed over the CAPS event queue when the agent enters the region).
    RequiredVoiceVersion(RequiredVoiceVersion),
    /// OpenSim's extended per-region settings/limits (`OpenRegionInfo`, pushed
    /// over the CAPS event queue). OpenSim-only — Second Life never sends it.
    OpenRegionInfo(Box<OpenRegionInfo>),
    /// The reply to the SLM `GET /merchant` probe (the runtime
    /// `MarketplaceMerchantStatus` command): whether the agent is a
    /// marketplace merchant. Second Life only — OpenSim serves no
    /// `DirectDelivery` capability, so there the runtimes answer with
    /// [`MerchantStatus::ConnectionFailure`].
    MarketplaceMerchantStatus(MerchantStatus),
    /// The reply to an SLM `GET /listings` (the runtime
    /// `MarketplaceListings` command): all of the agent's marketplace
    /// listings. SL-only.
    MarketplaceListings(Vec<Listing>),
    /// The reply to an SLM `GET /listing/<id>` (the runtime
    /// `MarketplaceListing` command): the queried listing (the wire
    /// envelope is an array even for a single listing). SL-only.
    MarketplaceListing(Vec<Listing>),
    /// The reply to an SLM `POST /listings` (the runtime
    /// `MarketplaceCreateListing` command): the created listing(s).
    /// SL-only.
    MarketplaceListingCreated(Vec<Listing>),
    /// The reply to an SLM `PUT /listing/<id>` (the runtime
    /// `MarketplaceUpdateListing` command): the listing(s) after the
    /// update. SL-only.
    MarketplaceListingUpdated(Vec<Listing>),
    /// The reply to an SLM `PUT /associate_inventory/<id>` (the runtime
    /// `MarketplaceAssociateListing` command): the listing(s) after the
    /// association. SL-only.
    MarketplaceInventoryAssociated(Vec<Listing>),
    /// The reply to an SLM `DELETE /listing/<id>` (the runtime
    /// `MarketplaceDeleteListing` command): the ids of the deleted
    /// (archived) listings. SL-only.
    MarketplaceListingDeleted(Vec<ListingId>),
    /// An SLM `GET /listing/<id>` answered HTTP 404: the listing no
    /// longer exists on the marketplace and a client mirroring it
    /// should drop its local record (reference-viewer semantics; not
    /// an error). SL-only.
    MarketplaceListingGone(ListingId),
    /// The answer to an economy helper call (the runtime
    /// `EconomyHelper` command): a currency quote or purchase, a land-buy
    /// preflight or commit — or, when the call got no answer at all (no
    /// helper named, a transport error, an unreadable body), that call's
    /// failure.
    EconomyHelper(EconomyReply),
    /// An SLM request failed: the service answered with an error
    /// status, the reply body did not decode, or the request never
    /// completed (including the missing-`DirectDelivery`-capability
    /// case, e.g. on OpenSim). SL-only.
    MarketplaceError {
        /// The route the failed request belonged to.
        operation: MarketplaceOperation,
        /// The typed error detail.
        error: MarketplaceApiError,
    },
    /// The session logged out cleanly (a `LogoutReply` was received).
    LoggedOut,
    /// The session disconnected for the given reason.
    Disconnected(DisconnectReason),
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{Event, XferListing};
    use crate::bookkeeping_ids::XferId;
    use sl_wire::{LslFunction, LslSyntax, WireError};

    /// Serializes `event` to JSON and reads it back.
    fn round_trip(event: &Event) -> Result<Event, String> {
        let json = serde_json::to_string(event).map_err(|error| error.to_string())?;
        serde_json::from_str(&json).map_err(|error| format!("{error} in {json}"))
    }

    /// The grid's LSL library, the variant that kept `Event` from deriving
    /// serde until `sl-lsl` did, comes back equal.
    #[test]
    fn an_lsl_syntax_event_survives_json() -> Result<(), String> {
        let mut syntax = LslSyntax::default();
        let _prev = syntax.functions.insert(
            "llSay".to_owned(),
            LslFunction {
                energy: Some(10.0),
                tooltip: Some("Says msg on channel.".to_owned()),
                ..LslFunction::default()
            },
        );
        let event = Event::LslSyntax(Box::new(syntax));
        assert_eq!(round_trip(&event)?, event);
        Ok(())
    }

    /// A failed `Xfer` decode carries a `WireError`, whose field label comes
    /// back owned and equal.
    #[test]
    fn an_xfer_decode_failure_survives_json() -> Result<(), String> {
        let event = Event::XferDecodeFailed {
            xfer_id: XferId(42),
            file: XferListing::MuteList,
            error: WireError::InvalidUuid {
                field: "MuteData.MuteID".into(),
                value: "not-a-uuid".to_owned(),
            },
        };
        assert_eq!(round_trip(&event)?, event);
        Ok(())
    }

    /// A command that could not be sent comes back with its variant name.
    #[test]
    fn a_command_failure_survives_json() -> Result<(), String> {
        let event = Event::CommandFailed {
            command: "RequestObjects".into(),
            reason: "the session has no active circuit yet".to_owned(),
        };
        assert_eq!(round_trip(&event)?, event);
        Ok(())
    }
}
