#![doc = include_str!("../README.md")]

mod ack_flush;
mod appearance;
mod asset_caps;
mod asset_keys;
mod asset_source;
mod bookkeeping_ids;
mod chat_log;
mod command;
mod economy_helper;
mod error;
mod extra_params;
pub mod j2c;
mod link;
mod marketplace;
mod maturity_caps;
pub mod mesh_lod;
mod mute;
mod neighbour_caps;
mod object_update;
mod parcel_caps;
mod particles;
mod region_restart;
mod release_notes_caps;
mod scoped_id;
mod session;
mod sim_agent_profile;
mod sim_bake;
mod sim_caps;
mod sim_experiences;
mod sim_groups;
mod sim_inventory;
mod sim_model_cost;
mod sim_mutes;
mod sim_new_file;
mod sim_notecard;
mod sim_profiles;
mod sim_session;
mod sim_voice;
mod split;
mod task_caps;
mod terrain;
mod types;
mod unacked;

pub use appearance::{MAX_FACES, decode_texture_entry, encode_texture_entry};
pub use asset_caps::{AssetCapHandler, AssetCaps, AssetHttpPolicy, RangeReading};
pub use asset_keys::{AnimationKey, AssetKey};
pub use asset_source::{AssetSource, InMemoryAssetSource};
pub use bookkeeping_ids::{
    GroupRequestId, ImSessionId, InventoryCallbackId, InvoiceId, LureId, PingId, QueryId,
    TransactionId, TransferId, XferId,
};
pub use chat_log::{
    CONVERSATION_LOG_RETENTION_DAYS, ChatLogConfig, ClientDirectories, ClockStyle,
    ConversationKind, InventoryCacheConfig, LOG_RECALL_SIZE, LogLineTime, LoggedChatType,
    ParsedLogLine, SYSTEM_SENDER_NAME, TimestampFormat, clean_file_name, conference_log_file_name,
    conversation_log_file, conversation_log_line, conversation_log_unix, format_log_line,
    group_log_file_name, im_log_file_name, nearby_log_file_name, parse_log_lines,
};
pub use command::Command;
pub use economy_helper::{
    EconomyCall, EconomyCallKind, EconomyHttpRequest, EconomyReply, EconomyRequestError,
    NO_ECONOMY_HELPER, economy_failure_event, economy_reply_event, economy_request_body,
    viewer_version_info,
};
pub use error::Error;
pub use extra_params::{decode_extra_params, encode_extra_params};
pub use j2c::{DiscardLevel, MAX_DISCARD_LEVEL};
pub use link::LinkTuning;
pub use marketplace::{
    AssociateInventory, CreateListing, Listing, ListingId, MarketplaceApiError,
    MarketplaceApiErrorKind, MarketplaceAssociateInventoryInfo, MarketplaceBuildRequestError,
    MarketplaceInventoryInfo, MarketplaceMethod, MarketplaceOperation, MarketplaceRequest,
    MerchantStatus, UpdateListing, associate_inventory_request, create_listing_request,
    delete_listing_request, listing_request, listings_request, marketplace_failure_event,
    marketplace_reply_event, merchant_status_request, parse_deleted_ids, parse_listings_response,
    parse_merchant_status, update_listing_request,
};
pub use maturity_caps::{CapPost, maturity_preference_post};
pub use mesh_lod::{DEFAULT_LOD_FACTOR, MESH_LOD_COUNT, MeshLod};
pub use mute::{
    ByNameFlagsField, MUTE_LIST_LIMIT, MuteList, chat_text_muted, mute_list_crc, mute_list_file,
};
pub use neighbour_caps::{
    CapRequest, CapRoute, NEIGHBOUR_CAPS_WAIT, NeighbourCaps, ObjectCapsCommand, ObjectRegion,
    Unroutable, UnroutableReason, merge_selected_cost_replies,
};
pub use object_update::{
    TerseUpdate, encode_compressed_object, encode_object_motion, encode_terse_object_data,
    encode_terse_texture_entry, object_checksum,
};
pub use parcel_caps::{
    ParcelUpdateBodyError, build_parcel_properties_update_request,
    parse_parcel_properties_update_request,
};
pub use particles::{
    decode_particle_system, decode_texture_anim, encode_particle_system, encode_texture_anim,
};
pub use region_restart::{REGION_RESTART_MINUTES, REGION_RESTART_SECONDS, RegionRestartNotice};
pub use release_notes_caps::{
    ServerReleaseNotes, server_release_notes_answer, server_release_notes_failure,
};
pub use scoped_id::{CircuitId, ScopedObjectId, ScopedParcelId};
pub use session::conversions::parse_task_inventory;
pub use session::{
    AIS3_FETCH_INVENTORY_TAG, AIS3_FETCH_LIBRARY_TAG, ASSET_TRANSFER_TIMEOUT,
    AVATAR_PICKER_SEARCH_TAG, AvatarRenderInfoDue, CAP_ACCEPT_FRIENDSHIP, CAP_ACCEPT_GROUP_INVITE,
    CAP_AGENT_EXPERIENCES, CAP_AGENT_PREFERENCES, CAP_AGENT_PROFILE, CAP_ATTACHMENT_RESOURCES,
    CAP_AVATAR_PICKER_SEARCH, CAP_AVATAR_RENDER_INFO, CAP_CHAT_SESSION_REQUEST,
    CAP_COPY_INVENTORY_FROM_NOTECARD, CAP_CREATE_INVENTORY_CATEGORY, CAP_DECLINE_FRIENDSHIP,
    CAP_DECLINE_GROUP_INVITE, CAP_DIRECT_DELIVERY, CAP_DISPATCH_REGION_INFO, CAP_ESTATE_ACCESS,
    CAP_EXPERIENCE_PREFERENCES, CAP_EXPERIENCE_QUERY, CAP_EXT_ENVIRONMENT, CAP_FETCH_INVENTORY,
    CAP_FETCH_INVENTORY_ITEM, CAP_FETCH_LIBRARY, CAP_FETCH_LIBRARY_ITEM,
    CAP_FIND_EXPERIENCE_BY_NAME, CAP_GET_ADMIN_EXPERIENCES, CAP_GET_CREATOR_EXPERIENCES,
    CAP_GET_DISPLAY_NAMES, CAP_GET_EXPERIENCE_INFO, CAP_GET_EXPERIENCES, CAP_GET_MESH,
    CAP_GET_MESH2, CAP_GET_METADATA, CAP_GET_OBJECT_COST, CAP_GET_OBJECT_PHYSICS_DATA,
    CAP_GET_TEXTURE, CAP_GROUP_API_V1, CAP_GROUP_EXPERIENCES, CAP_GROUP_MEMBER_DATA,
    CAP_HOME_LOCATION, CAP_INCREMENT_COF_VERSION, CAP_INTEREST_LIST, CAP_INVENTORY_API_V3,
    CAP_INVENTORY_THUMBNAIL_UPLOAD, CAP_IS_EXPERIENCE_ADMIN, CAP_IS_EXPERIENCE_CONTRIBUTOR,
    CAP_LAND_RESOURCES, CAP_LIBRARY_API_V3, CAP_LSL_SYNTAX, CAP_MESH_UPLOAD_FLAG,
    CAP_MODIFY_MATERIAL_PARAMS, CAP_MODIFY_REGION, CAP_NEW_FILE_AGENT_INVENTORY,
    CAP_OBJECT_ANIMATION, CAP_OBJECT_MEDIA, CAP_OBJECT_MEDIA_NAVIGATE,
    CAP_PARCEL_PROPERTIES_UPDATE, CAP_PARCEL_VOICE_INFO, CAP_PRODUCT_INFO_REQUEST,
    CAP_PROVISION_VOICE_ACCOUNT, CAP_READ_OFFLINE_MSGS, CAP_REGION_EXPERIENCES,
    CAP_REGION_SCHEDULE, CAP_REMOTE_PARCEL_REQUEST, CAP_RENDER_MATERIALS,
    CAP_REQUEST_TASK_INVENTORY, CAP_RESOURCE_COST_SELECTED, CAP_SEARCH_STAT_REQUEST,
    CAP_SEND_POSTCARD, CAP_SEND_USER_REPORT, CAP_SEND_USER_REPORT_WITH_SCREENSHOT,
    CAP_SERVER_RELEASE_NOTES, CAP_SET_DISPLAY_NAME, CAP_SIMULATOR_FEATURES,
    CAP_UNTRUSTED_SIMULATOR_MESSAGE, CAP_UPDATE_AGENT_INFORMATION, CAP_UPDATE_AVATAR_APPEARANCE,
    CAP_UPDATE_EXPERIENCE, CAP_UPDATE_GESTURE_AGENT_INVENTORY, CAP_UPDATE_GESTURE_TASK_INVENTORY,
    CAP_UPDATE_MATERIAL_AGENT_INVENTORY, CAP_UPDATE_MATERIAL_TASK_INVENTORY,
    CAP_UPDATE_NOTECARD_AGENT_INVENTORY, CAP_UPDATE_NOTECARD_TASK_INVENTORY,
    CAP_UPDATE_SCRIPT_AGENT, CAP_UPDATE_SCRIPT_TASK, CAP_UPDATE_SETTINGS_AGENT_INVENTORY,
    CAP_UPDATE_SETTINGS_TASK_INVENTORY, CAP_UPLOAD_AGENT_PROFILE_IMAGE, CAP_UPLOAD_BAKED_TEXTURE,
    CAP_USER_INFO, CAP_VIEWER_ASSET, CAP_VOICE_SIGNALING, CHAT_SESSION_ACCEPT, CHAT_SESSION_CALL,
    CHAT_SESSION_DECLINE, CHAT_SESSION_DECLINE_P2P_VOICE, CHAT_SESSION_FETCH_HISTORY,
    CHAT_SESSION_INVITE, CHAT_SESSION_MUTE_UPDATE, CHAT_SESSION_START_CONFERENCE,
    CHAT_SESSION_START_P2P_VOICE, ChatLifecycleView, ChatSessionAgentUpdate, ChatSessionInfo,
    ChatSessionKind, ChatSessionLifecycle, ChatSessionReply, ChatSessionRequestPurpose,
    CrossedRegionInfo, EXPERIENCE_QUERY_TAG, FolderState, FriendPresence, INVENTORY_CACHE_VERSION,
    INVENTORY_FETCH_MAX_ATTEMPTS, INVENTORY_FETCH_MAX_IN_FLIGHT, INVENTORY_FETCH_TIMEOUT,
    INVENTORY_SAVE_TIMEOUT, InventoryOwner, InviteChannel, ItemFetchRequest,
    LAND_RESOURCE_DETAIL_TAG, LAND_RESOURCE_SUMMARY_TAG, LEGACY_DAY_SKY_FRAME_PREFIX,
    LEGACY_DAY_WATER_FRAME_PREFIX, LEGACY_DAY_WATER_PRESET, LOGOUT_TIMEOUT, LegacyDayCycleError,
    LegacyPresetError, MODIFY_REGION_WRITE_TAG, MessageCursor, NearbyHistoryLine,
    OFFLINE_DRAIN_CAPABILITIES, PendingInvite, RECV_BUFFER_SIZE, REQUESTED_CAPABILITIES,
    STANDARD_REGION_SIZE_METRES, ServerHistoryMessage, Session, SessionMessage, SessionTransition,
    SessionVoiceFailure, SessionVoiceRequest, TELEPORT_FINISH_LOCATION_ID,
    TELEPORT_FINISH_LOCATION_ID_SECOND_LIFE, TEXTURE_DOWNLOAD_MAX_ATTEMPTS,
    TEXTURE_DOWNLOAD_STALL_TIMEOUT, TeleportFinishInfo, VoiceChannelInfo, VoiceChannelState,
    XFER_OFFER_TIMEOUT, XFER_STALL_TIMEOUT, agent_drop_group_to_llsd, agent_list_updates_to_llsd,
    agent_profile_notes_body, agent_profile_put_body, agent_profile_url,
    agent_state_update_to_llsd, ais_category_children_reply_to_llsd,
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
    land_products_body, land_stat_reply_to_caps_llsd, legacy_day_cycle_from_bytes,
    legacy_preset_from_bytes, legacy_preset_name, nav_mesh_status_to_llsd,
    offline_messages_to_llsd, open_region_info_to_llsd, parcel_info_to_llsd,
    parcel_object_owners_to_caps_llsd, parse_profile_image_upload_body,
    parse_search_stat_request_body, parse_set_display_name_body, places_reply_to_caps_llsd,
    profile_image_upload_body, profile_image_upload_outcome, required_voice_version_to_llsd,
    search_stat_answer_body, search_stat_request_body, server_appearance_update_to_llsd,
    session_history_to_llsd, set_display_name_body, set_display_name_reply_to_llsd,
    sim_console_response_to_llsd, sky_settings_from_asset, sky_settings_from_legacy_preset,
    sky_with_blended_values, sky_with_pushed_values, stamp_search_stat_answer,
    teleport_failed_to_caps_llsd, teleport_finish_to_llsd, update_inventory_item_message,
    voice_channel_info_to_llsd, water_settings_from_asset, water_settings_from_legacy_preset,
    water_with_blended_values, water_with_pushed_values, windlight_refresh_to_llsd,
};
pub use sim_agent_profile::{
    AgentProfileAnswer, AgentProfilePick, AgentProfileWrite, agent_profile_answer_llsd,
    agent_profile_response, agent_profile_unknown_response, agent_profile_written_response,
    parse_agent_profile_write,
};
pub use sim_bake::{BakedItem, BakedOutfit, BakedSlot, WEARABLE_TYPE_COUNT};
pub use sim_caps::{
    CapHandler, CapsDispatch, CapsRequest, CapsResponse, ChatSessionAnswer, ChatSessionAsk,
    CopyFromNotecardAnswer, DisplayNameStyle, HomeLocationOutcome, HomeLocationStyle,
    LLSD_XML_CONTENT_TYPE, LlsdLabel, MaterialParamsAnswer, MaterialParamsFault,
    ModifyRegionOutcome, OPENSIM_RELEASE_NOTES_PAGE, ObjectMediaAnswer, ObjectMediaCall,
    ObjectMediaFault, PreferencesStyle, ReleaseNotesStyle, RenderMaterialsAnswer,
    RenderMaterialsCall, RenderMaterialsUnreadable, ScriptUploadAnswer, SimCaps, TaskItemUploadAsk,
    UntrustedMessageOutcome, UntrustedMessageStyle, UploadedScript, UploadedScriptItem,
};
pub use sim_experiences::SimExperiences;
pub use sim_groups::{
    group_ban_request_from_llsd, group_bans_to_llsd, group_invite_answer_from_llsd,
    group_member_data_request_from_llsd,
};
pub use sim_inventory::SimInventoryTree;
pub use sim_new_file::{NewFilePolicy, UploadPrices};
pub use sim_session::{
    AgentPresence, AgentUpdateInfo, ArrivalPlacement, CachedObject, CapsUploadMetadata,
    CoarseRounding, FlowMirrorStatus, KeptMessage, MoneyTransferOrder, ObjectGrabMoved,
    ObjectGrabbed, ObjectReleased, PARCEL_OVERLAY_CHUNK_BYTES, RegionTelemetry, RejectionReason,
    SESSION_FLOW_COVERAGE, ScriptDialogAnswer, ServerEvent, SimChatSession, SimChatSessionKind,
    SimParcel, SimSession, SitTransform, TerrainStream, TransferRequestSource, UpdateOwner,
    UpdatedInventoryItem, UserRightsEntry, WindFeed, coarse_location, teleport_strings,
};
pub use sim_voice::{
    SimVoice, VoiceChannel, VoiceConnection, VoiceProvisionOutcome, VoiceProvisionRefusal,
    WebRtcStub,
};
pub use task_caps::{
    ScriptMetadata, TASK_INVENTORY_FAILED_TAG, TASK_INVENTORY_UNCHANGED_TAG, TaskInventoryCapQuery,
    TaskInventoryCapReply, build_get_metadata_reply, build_get_metadata_request,
    build_task_inventory_cap_reply, parse_get_metadata_reply, parse_get_metadata_request,
    parse_task_inventory_cap_query, parse_task_inventory_cap_reply, parse_task_inventory_failed,
    parse_task_inventory_unchanged, stamp_get_metadata_reply, stamp_task_inventory_cap_reply,
    task_inventory_cap_url, task_inventory_failed_body, task_inventory_unchanged_body,
};
pub use terrain::{encode_layer, encode_layer_messages, encode_layer_with};
pub use types::{
    ASSET_CODE_LINK, ASSET_CODE_LINK_FOLDER, AccountBenefits, ActiveGroup, AddPrimParams,
    AdultListingBits, AgentOrObjectKey, AlertInfo, Arrival, Asset, AssetType, AssetUpdateLocation,
    AttachmentMode, AttachmentPoint, AvatarAppearance, AvatarAttachment, AvatarClassified,
    AvatarGroupMembership, AvatarInterests, AvatarName, AvatarPick, AvatarPickerResult,
    AvatarProperties, BUILTIN_BUMPMAP_TEXTURES, BUILTIN_ENVIRONMENT_TEXTURES, BUILTIN_UI_SOUNDS,
    BUILTIN_VIEWER_TEXTURES, BUILTIN_WATER_PLANE_TEXTURES, Camera, CameraError, ChatAudible,
    ChatMessage, ChatSource, ChatSourceType, ChatType, ChatTypeNotAVolume, Child, CircuitProbe,
    ClassifiedCategory, ClassifiedClickStats, ClassifiedInfo, ClassifiedQueryFlags,
    ClassifiedSearchClicks, ClassifiedUpdate, ClickAction, CloudPosDensity, CoarseLocation, Color,
    ColorAlpha, ColumnUnit, CreateGroupParams, DEFAULT_BLOOM_TEXTURE, DEFAULT_CLOUD_TEXTURE,
    DEFAULT_GRIDS_PER_EDGE, DEFAULT_HALO_TEXTURE, DEFAULT_LSL_SCRIPT, DEFAULT_LUAU_SCRIPT,
    DEFAULT_MOON_TEXTURE, DEFAULT_PRIM_TEXTURE, DEFAULT_RAINBOW_TEXTURE, DEFAULT_SKY_FRAME,
    DEFAULT_SUN_TEXTURE, DEFAULT_TERRAIN_DETAIL_TEXTURES, DEFAULT_WATER_FRAME,
    DEFAULT_WATER_NORMAL_TEXTURE, DayCycle, DayCycleFrame, DayNames, DayTrack, DeRezDestination,
    DensityLayer, DetachOrder, Diagnostic, DirClassifiedResult, DirEventResult, DirFindFlags,
    DirGroupResult, DirLandResult, DirPeopleResult, DirPlaceResult, DirectoryVisibility,
    DisconnectReason, DisplayNameUpdate, ESTATE_ACCESS_NO_REPLY, EconomyData, EjectAction,
    EnvironmentAsset, EnvironmentSettings, EnvironmentUpdate, EstateAccessDelta, EstateAccessKind,
    EstateAccessScope, EstateCovenant, EstateInfo, EstateInfoUpdate, Event, EventId, EventInfo,
    ExtendedMesh, FeatureDisabled, FlatPatches, FlexibleData, FolderInfo, FolderType,
    FollowCamProperty, FollowCamPropertyValue, FreezeAction, Friend, FriendRights, GenericMessage,
    GenericStreamingMessage, GestureActivation, Glow, GodKickAction, GodKickTarget,
    GodRegionUpdate, GroupAccountDetails, GroupAccountDetailsEntry, GroupAccountSummary,
    GroupAccountTransaction, GroupAccountTransactions, GroupActiveProposalItem, GroupBan,
    GroupBanAction, GroupInvitationReceived, GroupMember, GroupMembership, GroupName, GroupNotice,
    GroupNoticeAttachment, GroupNoticeItem, GroupNoticeKey, GroupNoticeReceived, GroupProfile,
    GroupRole, GroupRoleChange, GroupRoleEdit, GroupRoleKey, GroupRoleMember,
    GroupRoleMemberChange, GroupRoleUpdateType, GroupTitle, GroupVote, GroupVoteHistoryItem,
    IMG_ALPHA_GRAD, IMG_ALPHA_GRAD_2D, ImDialog, ImageCodec, InstantMessage, InterestsUpdate,
    InventoryCursor, InventoryDialect, InventoryFolder, InventoryItem, InventoryItemMove,
    InventoryItemOrFolderKey, InventoryListing, InventoryListingChildren, InventoryOffer,
    InventoryType, ItemInfo, KEYFRAME_SLOP, Kick, Kilobits, LandArea, LandBrushAction,
    LandBrushRadius, LandBrushSize, LandEdit, LandImpact, LandProduct, LandSearchType,
    LandStatExtended, LandStatItem, LandStatReportType, LandStatScore, LandingType, LayerEncoding,
    LayerPacking, LightData, LightImage, LindenBalance, LoadUrlRequest, LoginAccount,
    LoginHttpRequest, LoginParams, LookAtType, LureDestination, MIN_2K_TEXTURE_AREA, MapBlockBatch,
    MapBlockKind, MapBlockRecord, MapItem, MapItemType, MapLayer, MapRegionInfo, MapRequestFlags,
    Material, Maturity, MeanCollision, MeanCollisionType, MeshKey, MeshUploadStatus, MoneyBalance,
    MoneyPayee, MoneyTransaction, MoneyTransactionType, MovementMode, MuteEntry, MuteFlags,
    MuteType, NameValue, NavMeshBuildStatus, NavMeshStatus, NegativeBalanceError, NeighborInfo,
    NeighborRetirement, NewInventoryItem, NewInventoryLink, NotUpdatableAssetType, NotecardRez,
    Object, ObjectBuyItem, ObjectExtraParams, ObjectFlagSettings, ObjectMotion,
    ObjectPlayingAnimation, ObjectProperties, ObjectPropertiesFamily, ObjectStreamBatch,
    ObjectStreamEntry, ObjectTransform, ObjectUpdateForm, OpenRegionInfo,
    PARCEL_ACCESS_ENTRIES_PER_PACKET, PARCEL_GRID_STEP_METRES, ParcelAccessEntry,
    ParcelAccessFlags, ParcelAccessScope, ParcelCategory, ParcelCollision, ParcelDetails,
    ParcelInfo, ParcelListingFlags, ParcelLlsdDialect, ParcelMediaCommand, ParcelMediaData,
    ParcelMediaSharing, ParcelMediaUpdateInfo, ParcelObjectOwner, ParcelObjectOwnersPart,
    ParcelOverlayCell, ParcelOverlayError, ParcelOverlayGrid, ParcelOverlayInfo, ParcelOwnership,
    ParcelRect, ParcelRequestResult, ParcelReturnType, ParcelStatus, ParcelUpdate, ParticleSystem,
    PermissionField, PermissionRole, PickInfo, PickKey, PickUpdate, PlacesResult, PlayingAnimation,
    PointAtType, Postcard, PrimShape, PrimShapeParams, ProductType, ProfileImage, ProfileUpdate,
    ProposalCandidateId, ProposalVoteId, ReflectionProbe, RegionChatSettings, RegionCombatSettings,
    RegionDebugUpdate, RegionHandshakeReplyFlags, RegionIdentity, RegionInfoUpdate, RegionLimits,
    RegionLoad, RegionStats, RegionTerrainComposition, RegionTerrainUpdate, RegionWind,
    Reliability, RenderMaterialRef, RequiredVoiceVersion, RestoreItem, RezAttachment,
    RezObjectParams, RezScriptParams, SKY_TRACK_COUNT, SaleInfo, SaleType, Scale,
    ScriptCompileError, ScriptControl, ScriptControlAction, ScriptControlsInfo, ScriptDialog,
    ScriptGrantInfo, ScriptLanguage, ScriptPermissionRequest, ScriptPermissionState,
    ScriptPermissionStatus, ScriptPermissions, ScriptTarget, ScriptTeleportFlags,
    ScriptTeleportRequest, ScriptUploadLocation, SculptData, SculptOrMeshKey, ServerError,
    SetDisplayNameReply, SettingsKind, SimStatId, SimWideDeleteFlags, SimulatorTime, SkySettings,
    SoundFlags, SoundPreload, StartLocationSlot, SurfaceInfo, TRACK_MAX, TaskInventoryItem,
    TaskInventoryKey, TaskInventoryReply, TelehubInfo, TeleportFlags, TerraformArea,
    TerrainLayerBatch, TerrainLayerType, TerrainPatch, TerrainPatchHeader, Texture,
    TextureAnimation, TextureEntry, TextureFace, Throttle, ThrottleBuilder, ThrottleError,
    ThumbnailTarget, TimeDilation, TransactionFlags, TransferStatus, Transmit, TriggeredSound,
    UI_SOUND_ALERT, UI_SOUND_CLICK, UI_SOUND_IM_OR_OFFER, UI_SOUND_INVALID_OP, UI_SOUND_MONEY_DOWN,
    UI_SOUND_MONEY_UP, UI_SOUND_NEARBY_CHAT, UI_SOUND_SNAPSHOT, UI_SOUND_TELEPORT_OUT,
    UI_SOUND_TYPING, UI_SOUND_WINDOW_CLOSE, UI_SOUND_WINDOW_OPEN, UpdatableAssetType,
    UpdateGroupInfoParams, UploadClass, UserInfo, ViewerEffect, ViewerEffectData, ViewerEffectType,
    WaterSettings, Wearable, WearableType, XferListing, attachment_state_from_point,
    avatar_texture, azimuth_altitude_to_rotation, build_postcard_request,
    build_thumbnail_upload_request, expected_upload_cost, global_to_handle, grid_to_handle,
    group_powers, handle_to_global, handle_to_grid, hexdump, packages_from_llsd,
    parse_postcard_request, parse_thumbnail_upload_request, particle_pattern, pcode, prim_flags,
    rotation_to_azimuth_altitude, saved_item_rebinding, texture_anim_mode, uploaded_inventory_item,
};
pub use types::{
    MIDDAY, MIDNIGHT, PRESET_DAY_CYCLE_NAME, PRESET_DAY_KEYFRAMES, SUNRISE, SUNSET, SkyPreset,
    install_preset_day_cycle, preset_day_cycle, preset_sky_schedule, sky_settings_from,
};

// Re-export `Uuid`: it appears in public types (chat/IM ids) and command APIs,
// so consumers can name it without depending on `uuid` directly.
pub use uuid::Uuid;

// Re-export the wire-level types a driver needs to build messages and parse
// login responses, so it can depend on `sl-proto` alone.
pub use sl_wire::{
    AVATAR_PICKER_PAGE_SIZE, AbuseReport, AbuseReportType, AgentPreferences, AisCategoryCreate,
    AisItemUpdate, AisUpdate, AnimatedObjects, AnyMessage, AssetUploadResponse, AttachmentLocation,
    AttachmentResourcesReport, AvatarRenderInfo, AvatarRenderReport, CircuitCode, ControlFlags,
    CreateInventoryCategoryRequest, Direction, DisplayName, DynamicMenus, EnvironmentPushAction,
    EstateAccessLists, EstateAccessStyle, EstateBan, EventQueueEvent, EventQueueRequest,
    EventQueueResponse, ExperienceEnvironmentPush, ExperienceEvent, ExperienceEventPermission,
    ExperienceInfo, ExperienceLocation, ExperiencePermission, ExperienceProperties,
    ExperienceSearchPage, ExperienceUpdate, FaceMaterialPut, FaceMaterialTaken, FakeParcelId,
    FetchItemRef, GLTF_MATERIAL_OVERRIDE_METHOD, GestureEntry, GlobalCoordinates, GlobalTextures,
    GltfMaterialOverride, GodKickUserRequest, GridInfo, HomeLocation, HomeLocationAnswer,
    HomeLocationRequest, HomeLocationSuccessForm, IceCandidate, InitialOutfit, InterestListMode,
    InterestListReply, LSL_SYNTAX_VERSION, LandResourcesUrls, LandmarkAsset as WireLandmarkAsset,
    LegacyMaterial, Llsd, LoginCategory, LoginFailure, LoginFlags, LoginGates, LoginRedirect,
    LoginRejectKind, LoginRequest, LoginResponse, LoginServer, LoginSuccess, LslArgument,
    LslConstant, LslEvent, LslFunction, LslKeyword, LslSyntax, MEDIA_PERM_ALL, MEDIA_PERM_ANYONE,
    MEDIA_PERM_GROUP, MEDIA_PERM_NONE, MEDIA_PERM_OWNER, MaterialOverrideUpdate, MediaEntry,
    MessageId, MessageStatus, MfaChallenge, ModifyRegionAnswer, NewFileAgentInventoryRequest,
    NewUserConfig, ObjectCost, ObjectMediaNavigateRequest, ObjectMediaRequest, ObjectMediaResponse,
    ObjectPermMasks, ObjectPhysicsData, OpenSimExtras, PacketFlags, ParcelFlags,
    ParcelScriptResources, ParcelVoiceInfo, Permissions, Permissions5, PhysicsShapeType,
    PhysicsShapeTypes, ReflectionProbeFlags, RegionFlags, RegionHandle, RegionInfoDispatch,
    RegionLocalObjectId, RegionLocalParcelId, RegionSchedule, RemoteParcelAnswer,
    RemoteParcelRequest, RenderLimitCounts, RenderMaterialEntry, ResourceAmount, ResourceSummary,
    RestartDays, RestartWhen, ScriptedObjectInfo, ScriptedObjectResources, SelectedCostKind,
    SelectedResourceCost, SequenceNumber, SimulatorFeatures, StartLocation,
    StartLocationParseError, SymbolKind, TerrainMaterialOverrides, TutorialSetting, UiConfig,
    UntrustedMessage, UploadGrantedPermissions, UserInfoCapReply, UserInfoUpdate,
    VOICE_CHANNEL_TYPE_LOCAL, VOICE_CHANNEL_TYPE_MULTIAGENT, VOICE_SERVER_TYPE_VIVOX,
    VOICE_SERVER_TYPE_WEBRTC, VoiceAccountInfo, VoiceChannelUri, VoiceConfig,
    VoiceProvisionRequest, WireError, ais_category_children_fetch_url, ais_category_children_url,
    ais_category_url, ais_copy_library_category_url, ais_create_category_url, ais_item_url,
    avatar_picker_search_query, build_agent_preferences_request, build_agent_preferences_response,
    build_ais_create_category_body, build_ais_create_link_body, build_ais_move_body,
    build_ais_rename_category_body, build_ais_update_item_body, build_ais_update_response,
    build_asset_upload_response, build_attachment_resources_response,
    build_avatar_picker_search_response, build_avatar_render_report_request,
    build_create_inventory_category_request, build_create_inventory_category_response,
    build_dispatch_region_info_request, build_display_names_response, build_event_queue_request,
    build_event_queue_response, build_experience_ids_response, build_experience_infos_response,
    build_experience_permissions_response, build_experience_query_response,
    build_experience_status_response, build_fetch_inventory_items_request,
    build_fetch_inventory_request, build_get_object_cost_request, build_get_object_cost_response,
    build_get_object_physics_data_request, build_get_object_physics_data_response,
    build_gltf_material_override, build_god_kick_user_untrusted, build_group_member_data_request,
    build_home_location_answer, build_home_location_request, build_interest_list_reply,
    build_interest_list_request, build_land_resource_detail_response,
    build_land_resource_summary_response, build_land_resources_request,
    build_land_resources_response, build_login_request, build_modify_material_params_request,
    build_modify_region_answer, build_modify_region_request,
    build_new_file_agent_inventory_request, build_object_media_get_request,
    build_object_media_navigate_request, build_object_media_update_request,
    build_object_physics_properties, build_parcel_voice_info_request,
    build_parcel_voice_info_response, build_provision_voice_account_request,
    build_provision_voice_account_response, build_region_experiences_request,
    build_region_experiences_response, build_region_schedule, build_remote_parcel_request,
    build_remote_parcel_response, build_render_materials_put_request,
    build_render_materials_put_response, build_render_materials_request,
    build_render_materials_response, build_resource_cost_selected_request,
    build_resource_cost_selected_response, build_seed_request, build_seed_response,
    build_send_user_report, build_set_experience_permission_request,
    build_simulator_features_response, build_update_avatar_appearance_request,
    build_update_experience_request, build_update_item_asset_request,
    build_update_script_agent_request, build_update_script_task_request,
    build_update_task_item_asset_request, build_upload_baked_texture_request, build_user_info_ack,
    build_user_info_reply, build_user_info_update, build_voice_signaling_request, combine_uuids,
    display_names_query, experience_id_query, experience_info_query, experience_query,
    find_experience_query, forget_experience_query, group_experiences_query, landmark_to_wire,
    parse_agent_preferences, parse_ais_category_children_fetch_url,
    parse_ais_category_children_url, parse_ais_category_url, parse_ais_create_category_body,
    parse_ais_create_category_url, parse_ais_item_url, parse_ais_move_body,
    parse_ais_rename_category_body, parse_ais_update_item_body, parse_asset_upload_response,
    parse_attachment_resources, parse_avatar_picker_search, parse_avatar_picker_search_query,
    parse_create_inventory_category_request, parse_dispatch_region_info_request,
    parse_display_names, parse_display_names_query, parse_event_queue_request,
    parse_event_queue_response, parse_experience_id_query, parse_experience_ids,
    parse_experience_info_query, parse_experience_infos, parse_experience_permissions,
    parse_experience_query, parse_experience_query_reply, parse_experience_status,
    parse_find_experience_query, parse_forget_experience_query, parse_get_object_cost,
    parse_get_object_physics_data, parse_get_object_physics_data_request,
    parse_gltf_material_override, parse_grid_info_xml, parse_group_experiences_query,
    parse_home_location_answer, parse_home_location_request, parse_interest_list_reply,
    parse_interest_list_request, parse_land_resource_detail, parse_land_resource_summary,
    parse_land_resources_reply, parse_land_resources_request, parse_landmark, parse_llsd_xml,
    parse_login_response, parse_modify_material_params_request, parse_modify_region_answer,
    parse_modify_region_request, parse_object_physics_properties,
    parse_provision_voice_account_request, parse_region_experiences,
    parse_region_experiences_request, parse_region_schedule, parse_remote_parcel_answer,
    parse_remote_parcel_reply, parse_remote_parcel_request, parse_render_materials_put_response,
    parse_render_materials_response, parse_resource_cost_selected,
    parse_resource_cost_selected_request, parse_seed_request, parse_seed_response,
    parse_send_user_report, parse_set_experience_permission_request, parse_simulator_features,
    parse_untrusted_message, parse_update_experience_request, parse_user_info_reply,
    parse_user_info_update, parse_voice_signaling_request, region_name_from_wire,
    region_name_to_wire, second_life_unserved_syntax, sim_access, stamp_remote_parcel_request,
};
pub use sl_wire::{
    CurrencyQuote, HelperFailure, HelperOutcome, LandPrep, LandUseRequirement, MembershipLevel,
    MembershipRequirement, ViewerVersionInfo,
};
// Re-export the gesture asset codec, which a viewer's gesture runtime plays.
pub use sl_wire::{AnimationStepFlags, GestureAsset, GestureKey, GestureStep, WaitStepFlags};
// Re-export the chat channel type used by the local-chat / script-dialog APIs.
pub use sl_types::chat::ChatChannel;
// Re-export the region-name and map-geometry types used by the region/map/
// teleport reply types. `GridCoordinates` carries a region's grid index pair;
// `RegionCoordinates` carries a region-local position (the teleport target).
pub use sl_types::map::{
    Distance, GridCoordinates, GridRectangle, GridRectangleLike, RegionCoordinates, RegionName,
};
// Re-export the vector and rotation types used by the teleport and movement APIs.
pub use sl_types::lsl::{Rotation, Vector};
// Re-export the L$ amount type used by the money balance/transfer APIs.
pub use sl_types::key::{
    AgentKey, ClassifiedKey, ExperienceKey, FriendKey, GroupKey, InventoryFolderKey, InventoryKey,
    Key, ObjectKey, OwnerKey, ParcelKey, TextureKey,
};
pub use sl_types::money::LindenAmount;
