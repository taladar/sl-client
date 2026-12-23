//! The CAPS event tag space, as a type.
//!
//! Everything the client learns over HTTP rather than UDP arrives at
//! [`Session::handle_caps_event`](crate::Session::handle_caps_event) as a
//! `(&str, Llsd)` pair: either an event-queue message (`ParcelProperties`,
//! `TeleportFinish`, …) or the name of the capability whose POST the driver
//! performed on the session's behalf, standing in for "this is the answer to
//! that request" (`GetObjectCost`, `InventoryAPIv3`, …). A handful of
//! capabilities answer more than one kind of request, so those carry a stamped
//! sub-tag instead ([`AVATAR_PICKER_SEARCH_TAG`],
//! [`EXPERIENCE_QUERY_TAG`], …).
//!
//! Matching that space as raw `&str` made every tag a spelling the compiler
//! never checked: a mistyped arm silently fell through to "unknown CAPS event"
//! at runtime. [`CapsEvent`] names it once, [`CapsEvent::from_tag`] is the only
//! place a wire string is compared, and the handler's match over it is
//! exhaustive — so a new tag cannot be added without the handler being told.

use super::{
    AIS3_FETCH_INVENTORY_TAG, AIS3_FETCH_LIBRARY_TAG, AVATAR_PICKER_SEARCH_TAG,
    CAP_AGENT_EXPERIENCES, CAP_AGENT_PREFERENCES, CAP_AGENT_PROFILE, CAP_ATTACHMENT_RESOURCES,
    CAP_AVATAR_RENDER_INFO, CAP_CREATE_INVENTORY_CATEGORY, CAP_DISPATCH_REGION_INFO,
    CAP_ESTATE_ACCESS, CAP_EXPERIENCE_PREFERENCES, CAP_EXT_ENVIRONMENT, CAP_FETCH_INVENTORY,
    CAP_FETCH_INVENTORY_ITEM, CAP_FETCH_LIBRARY, CAP_FETCH_LIBRARY_ITEM,
    CAP_FIND_EXPERIENCE_BY_NAME, CAP_GET_ADMIN_EXPERIENCES, CAP_GET_CREATOR_EXPERIENCES,
    CAP_GET_DISPLAY_NAMES, CAP_GET_EXPERIENCE_INFO, CAP_GET_EXPERIENCES, CAP_GET_METADATA,
    CAP_GET_OBJECT_COST, CAP_GET_OBJECT_PHYSICS_DATA, CAP_GROUP_API_V1, CAP_GROUP_MEMBER_DATA,
    CAP_HOME_LOCATION, CAP_INCREMENT_COF_VERSION, CAP_INTEREST_LIST, CAP_INVENTORY_API_V3,
    CAP_LAND_RESOURCES, CAP_LIBRARY_API_V3, CAP_LSL_SYNTAX, CAP_MODIFY_MATERIAL_PARAMS,
    CAP_MODIFY_REGION, CAP_OBJECT_MEDIA, CAP_PARCEL_VOICE_INFO, CAP_PRODUCT_INFO_REQUEST,
    CAP_PROVISION_VOICE_ACCOUNT, CAP_READ_OFFLINE_MSGS, CAP_REGION_EXPERIENCES,
    CAP_REGION_SCHEDULE, CAP_REMOTE_PARCEL_REQUEST, CAP_REQUEST_TASK_INVENTORY,
    CAP_RESOURCE_COST_SELECTED, CAP_SEARCH_STAT_REQUEST, CAP_SIMULATOR_FEATURES,
    CAP_UPDATE_AGENT_INFORMATION, CAP_UPDATE_AVATAR_APPEARANCE, CAP_UPDATE_EXPERIENCE,
    CAP_UPLOAD_AGENT_PROFILE_IMAGE, CAP_USER_INFO, EXPERIENCE_QUERY_TAG, LAND_RESOURCE_DETAIL_TAG,
    LAND_RESOURCE_SUMMARY_TAG, MODIFY_REGION_WRITE_TAG,
};

/// One recognised CAPS event tag.
///
/// The variants are named after the wire tag, not after what the handler does
/// with them, so the mapping in [`CapsEvent::from_tag`] reads as a table.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum CapsEvent {
    /// A parcel's full properties, pushed over the event queue.
    ParcelProperties,
    /// The region's (or the parcel's) environment settings.
    ExtEnvironment,
    /// A task script's run state, in place of the UDP `ScriptRunningReply`.
    ScriptRunningReply,
    /// The region's top-scripts / top-colliders report.
    LandStatReply,
    /// A parcel's object-owner tally.
    ParcelObjectOwnersReply,
    /// The results of a land search.
    DirLandReply,
    /// The event-queue form of a land holdings lookup's answer.
    PlacesReply,
    /// The answer to a `ProductInfoRequest` GET: the land products.
    ProductInfoRequest,
    /// The destination region of a teleport that is going through.
    TeleportFinish,
    /// A teleport the simulator refused or gave up on, in place of the UDP
    /// `TeleportFailed` (Second Life answers this way; OpenSim uses UDP).
    TeleportFailed,
    /// A neighbour region the simulator wants a child circuit to.
    EnableSimulator,
    /// The child-agent endpoint for a neighbour, with its seed capability.
    EstablishAgentCommunication,
    /// A physical region border crossing handing the agent to a neighbour.
    CrossedRegion,
    /// A `FetchInventoryDescendents2` folder-contents reply.
    FetchInventoryDescendents,
    /// A `FetchLibDescendents2` folder-contents reply (the Library tree).
    FetchLibraryDescendents,
    /// A `FetchInventory2` per-item reply.
    FetchInventoryItem,
    /// A `FetchLib2` per-item reply (the Library tree).
    FetchLibraryItem,
    /// A bulk inventory update delivered over the event queue.
    BulkUpdateInventory,
    /// Folders and items the simulator removed, over the event queue (Second
    /// Life's word that a restore took a no-copy item away).
    RemoveInventoryObjects,
    /// The reply to an AIS3 operation on the agent's tree.
    InventoryApiV3,
    /// The reply to an AIS3 operation on the Library tree.
    LibraryApiV3,
    /// The reply to an AIS3 *fetch* of a folder of the agent's tree.
    Ais3FetchInventory,
    /// The reply to an AIS3 *fetch* of a folder of the Library tree.
    Ais3FetchLibrary,
    /// The folder a `CreateInventoryCategory` POST created.
    CreateInventoryCategory,
    /// The agent's group memberships.
    AgentGroupDataUpdate,
    /// A group's member roster.
    GroupMemberData,
    /// The answer of the `GroupAPIv1` capability: a group's ban list.
    GroupApiV1,
    /// An `AgentProfile` GET answer: one avatar's whole profile.
    AgentProfile,
    /// The outcome of an `UploadAgentProfileImage` upload, as the runtime
    /// stamps it.
    UploadAgentProfileImage,
    /// A `SearchStatRequest` answer, stamped with its classified.
    SearchStatRequest,
    /// The server's answer to an appearance (baked-texture) update.
    UpdateAvatarAppearance,
    /// The current-outfit folder's new version.
    IncrementCofVersion,
    /// An object's media (`MOAP`) faces.
    ObjectMedia,
    /// The reply to a GLTF material-parameter edit.
    ModifyMaterialParams,
    /// The voice account credentials for this session.
    ProvisionVoiceAccount,
    /// The voice channel of the parcel the agent stands on.
    ParcelVoiceInfo,
    /// A display-name lookup reply.
    GetDisplayNames,
    /// An avatar-picker search reply, stamped with its query id.
    AvatarPickerSearchReply,
    /// A parcel id looked up from a region handle and a position.
    RemoteParcelRequest,
    /// The region's feature/limit advertisement.
    SimulatorFeatures,
    /// The region's LSL syntax definition (for the script editor).
    LslSyntax,
    /// The account's server-side viewer preferences.
    AgentPreferences,
    /// The maturity preference the grid stored, answering an
    /// `UpdateAgentInformation` POST.
    UpdateAgentInformation,
    /// The interest-list mode the simulator switched to.
    InterestList,
    /// A prim's contents listing, stamped with the prim asked about.
    RequestTaskInventory,
    /// A prim's contents are still at the serial the request named.
    TaskInventoryUnchanged,
    /// A prim's contents could not be read over the capability.
    TaskInventoryFailed,
    /// A script's experience, stamped with the prim and the script.
    GetMetadata,
    /// Whether the agent may upload mesh.
    MeshUploadFlag,
    /// The page of the simulator's release notes, as a runtime read it off
    /// the capability's redirect.
    ServerReleaseNotes,
    /// The account's email address and its verification state.
    UserInfo,
    /// The land-impact cost of a set of objects.
    GetObjectCost,
    /// The land-impact cost of the current selection.
    ResourceCostSelected,
    /// The physics shape parameters of a set of objects.
    GetObjectPhysicsData,
    /// An object's physics shape type / material, pushed over the event queue.
    ObjectPhysicsProperties,
    /// The script resources an attachment uses.
    AttachmentResources,
    /// The region's statement of each avatar's complexity.
    AvatarRenderInfo,
    /// A parcel's script-resource report (the request's own reply).
    LandResources,
    /// A parcel's script-resource summary, fetched from the report's URL.
    LandResourceSummary,
    /// A parcel's per-object script-resource detail, likewise.
    LandResourceDetail,
    /// Experience metadata for a set of experience keys.
    GetExperienceInfo,
    /// An experience search page.
    FindExperienceByName,
    /// The experiences the agent has admin/contributor rights over.
    GetExperiences,
    /// The agent's per-experience allow/block preferences.
    ExperiencePreferences,
    /// The experiences the agent has accepted.
    AgentExperiences,
    /// The experiences the agent administers.
    GetAdminExperiences,
    /// The experiences the agent created.
    GetCreatorExperiences,
    /// The experience an update POST wrote back.
    UpdateExperience,
    /// The experiences allowed, blocked or trusted in this region.
    RegionExperiences,
    /// The estate's four access lists.
    EstateAccess,
    /// The answer to a region-settings write.
    DispatchRegionInfo,
    /// The region's restart schedule.
    RegionSchedule,
    /// The region's PBR terrain overrides, answering a read.
    ModifyRegion,
    /// The answer to a write of the region's PBR terrain overrides.
    ModifyRegionWrite,
    /// The answer to a "Set Home to Here".
    HomeLocation,
    /// The experience a parcel runs, stamped with the queried parcel.
    ExperienceQueryReply,
    /// The offline IMs queued since the last login.
    ReadOfflineMsgs,
    /// An invitation into a group or conference IM session.
    ChatterBoxInvitation,
    /// The confirmation that a chat session has started.
    ChatterBoxSessionStartReply,
    /// The grid's answer to something said or done in a chat session.
    ChatterBoxSessionEventReply,
    /// The grid closing a chat session on the agent.
    ForceCloseChatterBoxSession,
    /// A chat session's participant roster, as a delta.
    ChatterBoxSessionAgentListUpdates,
    /// The agent's god level, flying-allowed and similar region-scoped state.
    AgentStateUpdate,
    /// The region's navmesh (pathfinding) bake state.
    NavMeshStatusUpdate,
    /// A group the agent was dropped from.
    AgentDropGroup,
    /// Another agent's display name changed.
    DisplayNameUpdate,
    /// The reply to this agent's own display-name change.
    SetDisplayNameReply,
    /// The region asking the viewer to re-read its environment.
    WindLightRefresh,
    /// The output of a `SimConsole` command.
    SimConsoleResponse,
    /// The voice server version the region requires.
    RequiredVoiceVersion,
    /// OpenSim's region-wide viewer limits (`OpenRegionInfo`).
    OpenRegionInfo,
}

impl CapsEvent {
    /// The event this wire tag names, or `None` for one the session does not
    /// handle (surfaced as a
    /// [`Diagnostic::UnknownCapsEvent`](crate::Diagnostic::UnknownCapsEvent)).
    pub(crate) fn from_tag(tag: &str) -> Option<Self> {
        Some(match tag {
            "ParcelProperties" => Self::ParcelProperties,
            CAP_EXT_ENVIRONMENT => Self::ExtEnvironment,
            "ScriptRunningReply" => Self::ScriptRunningReply,
            "LandStatReply" => Self::LandStatReply,
            "ParcelObjectOwnersReply" => Self::ParcelObjectOwnersReply,
            "DirLandReply" => Self::DirLandReply,
            "PlacesReply" => Self::PlacesReply,
            CAP_PRODUCT_INFO_REQUEST => Self::ProductInfoRequest,
            "TeleportFinish" => Self::TeleportFinish,
            "TeleportFailed" => Self::TeleportFailed,
            "EnableSimulator" => Self::EnableSimulator,
            "EstablishAgentCommunication" => Self::EstablishAgentCommunication,
            "CrossedRegion" => Self::CrossedRegion,
            CAP_FETCH_INVENTORY => Self::FetchInventoryDescendents,
            CAP_FETCH_LIBRARY => Self::FetchLibraryDescendents,
            CAP_FETCH_INVENTORY_ITEM => Self::FetchInventoryItem,
            CAP_FETCH_LIBRARY_ITEM => Self::FetchLibraryItem,
            "BulkUpdateInventory" => Self::BulkUpdateInventory,
            "RemoveInventoryObjects" => Self::RemoveInventoryObjects,
            CAP_INVENTORY_API_V3 => Self::InventoryApiV3,
            CAP_LIBRARY_API_V3 => Self::LibraryApiV3,
            AIS3_FETCH_INVENTORY_TAG => Self::Ais3FetchInventory,
            AIS3_FETCH_LIBRARY_TAG => Self::Ais3FetchLibrary,
            CAP_CREATE_INVENTORY_CATEGORY => Self::CreateInventoryCategory,
            "AgentGroupDataUpdate" => Self::AgentGroupDataUpdate,
            CAP_GROUP_MEMBER_DATA => Self::GroupMemberData,
            CAP_GROUP_API_V1 => Self::GroupApiV1,
            CAP_AGENT_PROFILE => Self::AgentProfile,
            CAP_UPLOAD_AGENT_PROFILE_IMAGE => Self::UploadAgentProfileImage,
            CAP_SEARCH_STAT_REQUEST => Self::SearchStatRequest,
            CAP_UPDATE_AVATAR_APPEARANCE => Self::UpdateAvatarAppearance,
            CAP_INCREMENT_COF_VERSION => Self::IncrementCofVersion,
            CAP_OBJECT_MEDIA => Self::ObjectMedia,
            CAP_MODIFY_MATERIAL_PARAMS => Self::ModifyMaterialParams,
            CAP_PROVISION_VOICE_ACCOUNT => Self::ProvisionVoiceAccount,
            CAP_PARCEL_VOICE_INFO => Self::ParcelVoiceInfo,
            CAP_GET_DISPLAY_NAMES => Self::GetDisplayNames,
            AVATAR_PICKER_SEARCH_TAG => Self::AvatarPickerSearchReply,
            CAP_REMOTE_PARCEL_REQUEST => Self::RemoteParcelRequest,
            CAP_SIMULATOR_FEATURES => Self::SimulatorFeatures,
            CAP_LSL_SYNTAX => Self::LslSyntax,
            CAP_AGENT_PREFERENCES => Self::AgentPreferences,
            CAP_UPDATE_AGENT_INFORMATION => Self::UpdateAgentInformation,
            CAP_INTEREST_LIST => Self::InterestList,
            CAP_REQUEST_TASK_INVENTORY => Self::RequestTaskInventory,
            crate::TASK_INVENTORY_UNCHANGED_TAG => Self::TaskInventoryUnchanged,
            crate::TASK_INVENTORY_FAILED_TAG => Self::TaskInventoryFailed,
            CAP_GET_METADATA => Self::GetMetadata,
            super::CAP_MESH_UPLOAD_FLAG => Self::MeshUploadFlag,
            super::CAP_SERVER_RELEASE_NOTES => Self::ServerReleaseNotes,
            CAP_USER_INFO => Self::UserInfo,
            CAP_GET_OBJECT_COST => Self::GetObjectCost,
            CAP_RESOURCE_COST_SELECTED => Self::ResourceCostSelected,
            CAP_GET_OBJECT_PHYSICS_DATA => Self::GetObjectPhysicsData,
            "ObjectPhysicsProperties" => Self::ObjectPhysicsProperties,
            CAP_ATTACHMENT_RESOURCES => Self::AttachmentResources,
            CAP_AVATAR_RENDER_INFO => Self::AvatarRenderInfo,
            CAP_LAND_RESOURCES => Self::LandResources,
            LAND_RESOURCE_SUMMARY_TAG => Self::LandResourceSummary,
            LAND_RESOURCE_DETAIL_TAG => Self::LandResourceDetail,
            CAP_GET_EXPERIENCE_INFO => Self::GetExperienceInfo,
            CAP_FIND_EXPERIENCE_BY_NAME => Self::FindExperienceByName,
            CAP_GET_EXPERIENCES => Self::GetExperiences,
            CAP_EXPERIENCE_PREFERENCES => Self::ExperiencePreferences,
            CAP_AGENT_EXPERIENCES => Self::AgentExperiences,
            CAP_GET_ADMIN_EXPERIENCES => Self::GetAdminExperiences,
            CAP_GET_CREATOR_EXPERIENCES => Self::GetCreatorExperiences,
            CAP_UPDATE_EXPERIENCE => Self::UpdateExperience,
            CAP_REGION_EXPERIENCES => Self::RegionExperiences,
            CAP_ESTATE_ACCESS => Self::EstateAccess,
            CAP_DISPATCH_REGION_INFO => Self::DispatchRegionInfo,
            CAP_REGION_SCHEDULE => Self::RegionSchedule,
            CAP_MODIFY_REGION => Self::ModifyRegion,
            MODIFY_REGION_WRITE_TAG => Self::ModifyRegionWrite,
            CAP_HOME_LOCATION => Self::HomeLocation,
            EXPERIENCE_QUERY_TAG => Self::ExperienceQueryReply,
            CAP_READ_OFFLINE_MSGS => Self::ReadOfflineMsgs,
            "ChatterBoxInvitation" => Self::ChatterBoxInvitation,
            "ChatterBoxSessionStartReply" => Self::ChatterBoxSessionStartReply,
            "ChatterBoxSessionEventReply" => Self::ChatterBoxSessionEventReply,
            "ForceCloseChatterBoxSession" => Self::ForceCloseChatterBoxSession,
            "ChatterBoxSessionAgentListUpdates" => Self::ChatterBoxSessionAgentListUpdates,
            "AgentStateUpdate" => Self::AgentStateUpdate,
            "NavMeshStatusUpdate" => Self::NavMeshStatusUpdate,
            "AgentDropGroup" => Self::AgentDropGroup,
            "DisplayNameUpdate" => Self::DisplayNameUpdate,
            "SetDisplayNameReply" => Self::SetDisplayNameReply,
            "WindLightRefresh" => Self::WindLightRefresh,
            "SimConsoleResponse" => Self::SimConsoleResponse,
            "RequiredVoiceVersion" => Self::RequiredVoiceVersion,
            "OpenRegionInfo" => Self::OpenRegionInfo,
            _ => return None,
        })
    }
}

#[cfg(test)]
mod test {
    use super::CapsEvent;
    use pretty_assertions::{assert_eq, assert_ne};

    use crate::session::{
        AIS3_FETCH_INVENTORY_TAG, AIS3_FETCH_LIBRARY_TAG, AVATAR_PICKER_SEARCH_TAG,
        CAP_FETCH_LIBRARY, CAP_LIBRARY_API_V3, EXPERIENCE_QUERY_TAG,
    };

    /// The three tag shapes the space is made of all resolve: a bare
    /// event-queue message name, a capability name standing in for the answer
    /// to its POST, and a stamped per-request sub-tag.
    #[test]
    fn each_tag_shape_resolves() {
        assert_eq!(
            CapsEvent::from_tag("TeleportFinish"),
            Some(CapsEvent::TeleportFinish)
        );
        assert_eq!(
            CapsEvent::from_tag(CAP_LIBRARY_API_V3),
            Some(CapsEvent::LibraryApiV3)
        );
        assert_eq!(
            CapsEvent::from_tag(EXPERIENCE_QUERY_TAG),
            Some(CapsEvent::ExperienceQueryReply)
        );
        assert_eq!(
            CapsEvent::from_tag(AVATAR_PICKER_SEARCH_TAG),
            Some(CapsEvent::AvatarPickerSearchReply)
        );
    }

    /// The agent tree and the Library tree share every fetch shape but are
    /// separate tags, and the handler routes the reply by which one arrived —
    /// so they must not collapse onto one variant.
    #[test]
    fn the_library_tags_are_their_own_events() {
        assert_eq!(
            CapsEvent::from_tag(CAP_FETCH_LIBRARY),
            Some(CapsEvent::FetchLibraryDescendents)
        );
        assert_ne!(
            CapsEvent::from_tag(CAP_FETCH_LIBRARY),
            CapsEvent::from_tag("FetchInventoryDescendents2")
        );
    }

    /// An AIS3 fetch reply is its own event, not the capability's mutation
    /// reply: only a fetch lists a folder completely, so only a fetch may mark
    /// it loaded.
    #[test]
    fn an_ais3_fetch_is_not_an_ais3_mutation() {
        assert_eq!(
            CapsEvent::from_tag(AIS3_FETCH_INVENTORY_TAG),
            Some(CapsEvent::Ais3FetchInventory)
        );
        assert_eq!(
            CapsEvent::from_tag(AIS3_FETCH_LIBRARY_TAG),
            Some(CapsEvent::Ais3FetchLibrary)
        );
        assert_ne!(
            CapsEvent::from_tag(AIS3_FETCH_LIBRARY_TAG),
            CapsEvent::from_tag(CAP_LIBRARY_API_V3)
        );
    }

    /// A tag the session does not handle stays unhandled rather than being
    /// mistaken for a neighbour: the handler surfaces it as a diagnostic.
    #[test]
    fn an_unknown_tag_has_no_event() {
        assert_eq!(CapsEvent::from_tag("NoSuchCapsEvent"), None);
        assert_eq!(CapsEvent::from_tag(""), None);
        // A capability the session POSTs to but whose answer it never feeds
        // back through the event handler.
        assert_eq!(CapsEvent::from_tag("UploadBakedTexture"), None);
    }
}
