#![doc = include_str!("../README.md")]

mod abuse_report;
mod agent_preferences;
mod avatar_render_info;
mod circuit_code;
mod control_flags;
mod display_name;
mod economy_helper;
mod endian;
mod environment_push;
mod error;
mod estate_access;
mod experience;
mod experience_event;
mod fake_parcel_id;
mod field;
mod geometry;
mod gesture;
mod grid_info;
mod header;
mod home_location;
mod interest_list;
mod inventory;
mod landmark;
mod llsd;
mod login;
mod login_llsd;
mod lsl_syntax;
mod map_tile;
mod material;
mod message;
/// Generated LLUDP message types and their (de)serialization, produced at build
/// time from the vendored `message_template.msg`.
pub mod messages;
mod object_cost;
mod object_physics;
mod parcel_flags;
mod permissions;
mod reflection_probe_flags;
mod region_caps;
mod region_handle;
mod region_local_id;
mod region_name;
mod remote_parcel;
mod resource_report;
mod sequence_number;
mod sim_features;
mod transfer;
mod untrusted_message;
mod url;
mod user_info;
mod voice;
mod xfer;
pub mod xmlrpc;
mod zerocode;

pub use abuse_report::{
    AbuseReport, AbuseReportType, build_send_user_report, parse_send_user_report,
};
pub use agent_preferences::{
    AgentPreferences, ObjectPermMasks, agent_preferences_to_llsd, build_agent_preferences_request,
    build_agent_preferences_response, parse_agent_preferences,
};
pub use avatar_render_info::{
    AvatarRenderInfo, AvatarRenderReport, RenderLimitCounts, build_avatar_render_info_response,
    build_avatar_render_report_request, build_avatar_render_report_response,
    parse_avatar_render_info, parse_avatar_render_report_request,
};
pub use circuit_code::CircuitCode;
pub use control_flags::ControlFlags;
pub use display_name::{
    AVATAR_PICKER_PAGE_SIZE, DisplayName, avatar_picker_search_query,
    build_avatar_picker_search_response, build_display_names_response, display_names_query,
    parse_avatar_picker_search, parse_avatar_picker_search_query, parse_display_names,
    parse_display_names_query,
};
pub use economy_helper::{
    ADITI_HELPER_URI, AGNI_HELPER_URI, BUY_CURRENCY_METHOD, BUY_LAND_PREP_METHOD,
    BuyCurrencyRequest, CURRENCY_HELPER_PATH, CurrencyQuote, CurrencyQuoteRequest,
    GET_CURRENCY_QUOTE_METHOD, HelperFailure, HelperOutcome, HelperSource, LAND_TOOL_HELPER_PATH,
    LandPrep, LandPrepRequest, LandUseRequirement, MembershipLevel, MembershipRequirement,
    PREFLIGHT_BUY_LAND_PREP_METHOD, ViewerVersionInfo, build_buy_currency_request,
    build_buy_currency_response, build_buy_land_prep_request, build_buy_land_prep_response,
    build_currency_quote_request, build_currency_quote_response, build_preflight_land_prep_request,
    build_preflight_land_prep_response, economy_helper_uri, helper_script_url,
    parse_buy_currency_request, parse_buy_currency_response, parse_buy_land_prep_request,
    parse_buy_land_prep_response, parse_currency_quote_request, parse_currency_quote_response,
    parse_preflight_land_prep_request, parse_preflight_land_prep_response,
};
pub use environment_push::{
    EnvironmentPushAction, ExperienceEnvironmentPush, PUSH_EXP_ENVIRONMENT_METHOD,
    build_environment_push_params, parse_environment_push,
};
pub use error::WireError;
pub use estate_access::{
    EstateAccessLists, EstateAccessStyle, EstateBan, build_estate_access_response,
    parse_estate_access,
};
pub use experience::{
    ExperienceInfo, ExperienceLocation, ExperiencePermission, ExperienceProperties,
    ExperienceSearchPage, ExperienceUpdate, PROPERTY_DISABLED, PROPERTY_GRID, PROPERTY_INVALID,
    PROPERTY_PRIVATE, PROPERTY_PRIVILEGED, PROPERTY_SUSPENDED, RegionExperienceLists,
    SEARCH_PAGE_SIZE, build_experience_ids_response, build_experience_infos_response,
    build_experience_permissions_response, build_experience_query_response,
    build_experience_search_response, build_experience_status_response,
    build_region_experiences_request, build_region_experiences_response,
    build_set_experience_permission_request, build_update_experience_request, experience_id_query,
    experience_info_query, experience_query, find_experience_query, forget_experience_query,
    group_experiences_query, parse_experience_id_query, parse_experience_ids,
    parse_experience_info_query, parse_experience_infos, parse_experience_permissions,
    parse_experience_query, parse_experience_query_reply, parse_experience_search_page,
    parse_experience_status, parse_find_experience_query, parse_forget_experience_query,
    parse_group_experiences_query, parse_region_experiences, parse_region_experiences_request,
    parse_set_experience_permission_request, parse_update_experience_request,
};
pub use experience_event::{
    EXPERIENCE_EVENT_METHOD, ExperienceEvent, ExperienceEventPermission,
    build_experience_event_params, parse_experience_event,
};
pub use fake_parcel_id::FakeParcelId;
pub use field::{Reader, Writer};
pub use geometry::{Direction, GlobalCoordinates};
pub use gesture::{AnimationStepFlags, GestureAsset, GestureKey, GestureStep, WaitStepFlags};
pub use grid_info::{
    GRID_INFO_METHOD, GRID_INFO_PATH, GridInfo, KEY_ABOUT, KEY_ECONOMY, KEY_GATEKEEPER,
    KEY_GRIDNAME, KEY_GRIDNICK, KEY_HELP, KEY_HELPERURI, KEY_LOGIN, KEY_MESSAGE, KEY_PASSWORD,
    KEY_PLATFORM, KEY_PROFILEURI, KEY_REGISTER, KEY_SEARCH, KEY_UAS, KEY_WEB_PROFILE_URL,
    KEY_WELCOME, build_grid_info_xml, build_grid_info_xmlrpc_response, parse_grid_info_xml,
    parse_grid_info_xmlrpc_response,
};
pub use header::{PacketFlags, ParsedDatagram, encode_datagram, parse_datagram};
pub use home_location::{
    HomeLocationAnswer, HomeLocationRequest, HomeLocationSuccessForm, build_home_location_answer,
    build_home_location_request, parse_home_location_answer, parse_home_location_request,
};
pub use interest_list::{
    InterestListMode, InterestListReply, build_interest_list_reply, build_interest_list_request,
    parse_interest_list_reply, parse_interest_list_request,
};
pub use inventory::{
    AIS_CURRENT_OUTFIT_LINKS_PATH, AIS_MAX_FOLDER_DEPTH, AIS_ORPHANS_PATH, AisCategoryCreate,
    AisItemUpdate, AisLinkCreate, AisUpdate, CreateInventoryCategoryRequest,
    ais_category_children_fetch_url, ais_category_children_subset_url, ais_category_children_url,
    ais_category_links_url, ais_category_url, ais_copy_library_category_url,
    ais_create_category_url, ais_current_outfit_links_url, ais_item_url, ais_orphans_url,
    ais_update_to_llsd, build_ais_create_category_body, build_ais_create_link_body,
    build_ais_move_body, build_ais_rename_category_body, build_ais_update_item_body,
    build_ais_update_response, build_create_inventory_category_request,
    build_create_inventory_category_response, is_ais_current_outfit_links_url, is_ais_orphans_url,
    parse_ais_category_children_fetch_url, parse_ais_category_children_subset,
    parse_ais_category_children_url, parse_ais_category_links_url, parse_ais_category_url,
    parse_ais_create_category_body, parse_ais_create_category_url, parse_ais_create_link_body,
    parse_ais_item_url, parse_ais_move_body, parse_ais_rename_category_body, parse_ais_slam_body,
    parse_ais_update_item_body, parse_create_inventory_category_request,
};
pub use landmark::{LandmarkAsset, landmark_to_wire, parse_landmark};
pub use llsd::{
    AssetUploadResponse, EventQueueEvent, EventQueueRequest, EventQueueResponse,
    FetchInventoryFolderRequest, FetchInventoryItemsRequest, FetchItemRef, Llsd, LlsdEncoding,
    LlsdError, MEDIA_PERM_ALL, MEDIA_PERM_ANYONE, MEDIA_PERM_GROUP, MEDIA_PERM_NONE,
    MEDIA_PERM_OWNER, MediaEntry, NewFileAgentInventoryRequest, ObjectMediaNavigateRequest,
    ObjectMediaRequest, ObjectMediaResponse, UpdateScriptAgentRequest, UpdateScriptTaskRequest,
    UpdateTaskItemAssetRequest, UploadGrantedPermissions, build_asset_upload_response,
    build_event_queue_request, build_event_queue_response, build_fetch_inventory_items_request,
    build_fetch_inventory_request, build_group_member_data_request, build_group_notice_bucket,
    build_new_file_agent_inventory_request, build_object_media_get_request,
    build_object_media_navigate_request, build_object_media_update_request, build_seed_request,
    build_seed_response, build_update_avatar_appearance_request, build_update_item_asset_request,
    build_update_script_agent_request, build_update_script_task_request,
    build_update_task_item_asset_request, build_upload_baked_texture_request,
    parse_asset_upload_response, parse_event_queue_request, parse_event_queue_response,
    parse_fetch_inventory_items_request, parse_fetch_inventory_request, parse_llsd_binary,
    parse_llsd_binary_prefix, parse_llsd_notation, parse_llsd_serialized, parse_llsd_xml,
    parse_new_file_agent_inventory_request, parse_object_media_navigate_request,
    parse_object_media_request, parse_seed_request, parse_seed_response,
    parse_update_avatar_appearance_request, parse_update_item_asset_request,
    parse_update_script_agent_request, parse_update_script_task_request,
    parse_update_task_item_asset_request, to_llsd_serialized,
};
pub use login::{
    BuddyListEntry, Credential, GestureEntry, GlobalTextures, HomeLocation, InitialOutfit,
    LoginCategory, LoginFailure, LoginFlags, LoginGates, LoginList, LoginRedirect, LoginRejectKind,
    LoginRequest, LoginResponse, LoginServer, LoginSuccess, MfaChallenge, MfaPolicy, NewUserConfig,
    ParsedLoginRequest, SkeletonFolder, StartLocation, StartLocationParseError, TutorialSetting,
    UiConfig, VoiceConfig, build_login_request, build_login_request_with_method,
    build_login_response, parse_login_request, parse_login_response, password_hash,
};
pub use login_llsd::{
    build_login_request_llsd, build_login_response_llsd, parse_login_request_llsd,
    parse_login_response_llsd,
};
pub use lsl_syntax::{build_lsl_syntax_document, parse_lsl_syntax, second_life_unserved_syntax};
pub use map_tile::{MAP_TILE_CONTENT_TYPE, MAP_TILE_MAX_ZOOM, MAP_TILE_MIN_ZOOM, MapTileRef};
pub use material::{
    FaceMaterialPut, FaceMaterialTaken, GLTF_MATERIAL_OVERRIDE_METHOD, GltfMaterialOverride,
    LegacyMaterial, MaterialOverrideUpdate, RenderMaterialEntry, build_gltf_material_override,
    build_modify_material_params_request, build_modify_material_params_response,
    build_render_materials_put_request, build_render_materials_put_response,
    build_render_materials_request, build_render_materials_response, parse_gltf_material_override,
    parse_modify_material_params_request, parse_render_materials_envelope,
    parse_render_materials_put_request, parse_render_materials_put_response,
    parse_render_materials_request, parse_render_materials_response,
};
pub use message::{Message, MessageId, MessageStatus};
pub use messages::{AnyMessage, message_name, message_status};
pub use object_cost::{
    ObjectCost, SelectedCostKind, SelectedResourceCost, build_get_object_cost_request,
    build_get_object_cost_response, build_resource_cost_selected_request,
    build_resource_cost_selected_response, parse_get_object_cost, parse_get_object_cost_request,
    parse_resource_cost_selected, parse_resource_cost_selected_request,
    resource_cost_selected_llsd,
};
pub use object_physics::{
    ObjectPhysicsData, PhysicsShapeType, build_get_object_physics_data_request,
    build_get_object_physics_data_response, build_object_physics_properties,
    parse_get_object_physics_data, parse_get_object_physics_data_request,
    parse_object_physics_properties,
};
pub use parcel_flags::{ParcelFlags, RegionFlags, sim_access};
pub use permissions::{Permissions, Permissions5};
pub use reflection_probe_flags::ReflectionProbeFlags;
pub use region_caps::{
    ModifyRegionAnswer, RegionInfoDispatch, RegionSchedule, RestartDays, RestartWhen,
    TERRAIN_MATERIAL_SLOTS, TerrainMaterialOverrides, build_dispatch_region_info_request,
    build_modify_region_answer, build_modify_region_request, build_region_schedule,
    parse_dispatch_region_info_request, parse_modify_region_answer, parse_modify_region_request,
    parse_region_schedule,
};
pub use region_handle::RegionHandle;
pub use region_local_id::{RegionLocalObjectId, RegionLocalParcelId};
pub use region_name::{region_name_from_wire, region_name_to_wire};
pub use remote_parcel::{
    RemoteParcelAnswer, RemoteParcelRequest, build_remote_parcel_request,
    build_remote_parcel_response, parse_remote_parcel_answer, parse_remote_parcel_reply,
    parse_remote_parcel_request, stamp_remote_parcel_request,
};
pub use resource_report::{
    AttachmentLocation, AttachmentResourcesReport, LandResourcesUrls, ParcelScriptResources,
    ResourceAmount, ResourceSummary, ScriptedObjectInfo, ScriptedObjectResources,
    build_attachment_resources_response, build_land_resource_detail_response,
    build_land_resource_summary_response, build_land_resources_request,
    build_land_resources_response, parse_attachment_resources, parse_land_resource_detail,
    parse_land_resource_summary, parse_land_resources_reply, parse_land_resources_request,
};
pub use sequence_number::SequenceNumber;
pub use sim_features::{
    AnimatedObjects, DynamicMenus, OpenSimExtras, PhysicsShapeTypes, SimulatorFeatures,
    build_simulator_features_response, parse_simulator_features,
};
pub use xmlrpc::{
    XmlRpcCall, XmlRpcResponse, build_fault, build_method_call, build_method_response,
    parse_method_call, parse_method_response,
};
// Re-export the `sl-lsl` symbol-table types the `LSLSyntax` decoder produces, so
// a consumer of `sl-wire` reaches them the same way it reaches `SimulatorFeatures`.
pub use sl_lsl::{
    LSL_SYNTAX_VERSION, LslArgument, LslConstant, LslEvent, LslFunction, LslKeyword, LslSyntax,
    SymbolKind,
};
pub use transfer::{
    ESTATE_ASSET_COVENANT, TRANSFER_CHANNEL_ASSET, TRANSFER_SOURCE_ASSET,
    TRANSFER_SOURCE_SIM_ESTATE, TRANSFER_SOURCE_SIM_INV_ITEM, TransferSourceParamsAsset,
    TransferSourceParamsEstate, TransferSourceParamsInvItem,
};
pub use untrusted_message::{
    ALL_AGENTS, GOD_KICK_USER_MESSAGE, GodKickUserRequest, UntrustedMessage,
    build_god_kick_user_untrusted, parse_untrusted_message,
};
pub use url::{optional_url_from_wire, optional_url_to_wire, url_from_wire, url_to_wire};
pub use user_info::{
    UserInfoCapReply, UserInfoUpdate, build_user_info_ack, build_user_info_reply,
    build_user_info_update, parse_user_info_reply, parse_user_info_update,
};
pub use voice::{
    IceCandidate, ParcelVoiceInfo, VOICE_CHANNEL_TYPE_LOCAL, VOICE_CHANNEL_TYPE_MULTIAGENT,
    VOICE_SERVER_TYPE_VIVOX, VOICE_SERVER_TYPE_WEBRTC, VoiceAccountInfo, VoiceChannelUri,
    VoiceProvisionRequest, build_parcel_voice_info_request, build_parcel_voice_info_response,
    build_provision_voice_account_request, build_provision_voice_account_response,
    build_voice_signaling_request, parse_provision_voice_account_request,
    parse_voice_signaling_request,
};
pub use xfer::{
    XFER_CHUNK_SIZE, XFER_EOF_FLAG, XferChunk, XferOutgoingPacket, XferPacketId, decode_xfer_chunk,
    encode_xfer_chunk, next_xfer_chunk,
};
pub use zerocode::{
    decode as zero_decode, encode as zero_encode, encode_short_tail as zero_encode_short_tail,
    ends_in_zero_run,
};

/// Combines two UUIDs the way Second Life derives a legacy upload's asset id:
/// `MD5(a's 16 bytes ++ b's 16 bytes)` (LL's `LLUUID::combine` /
/// libomv's `UUID.Combine`). The simulator computes the stored asset's UUID as
/// `combine(transaction_id, secure_session_id)`, so a client can predict it (and
/// match the simulator's `RequestXfer`, whose `VFileID` is this asset id) before
/// the upload completes.
#[must_use]
pub fn combine_uuids(a: uuid::Uuid, b: uuid::Uuid) -> uuid::Uuid {
    let mut input = Vec::with_capacity(32);
    input.extend_from_slice(a.as_bytes());
    input.extend_from_slice(b.as_bytes());
    uuid::Uuid::from_bytes(md5::compute(&input).0)
}

#[cfg(test)]
mod test {
    use pretty_assertions::assert_eq;

    use super::{
        AssetUploadResponse, MediaEntry, MessageId, MessageStatus, NewFileAgentInventoryRequest,
        ObjectMediaRequest, ObjectMediaResponse, PacketFlags, Permissions, Reader, SequenceNumber,
        UploadGrantedPermissions, WireError, Writer, build_asset_upload_response,
        build_group_notice_bucket, build_new_file_agent_inventory_request,
        build_object_media_get_request, build_object_media_navigate_request,
        build_object_media_update_request, build_update_avatar_appearance_request,
        build_update_item_asset_request, build_update_script_agent_request,
        build_update_script_task_request, build_update_task_item_asset_request, combine_uuids,
        encode_datagram, ends_in_zero_run, message_name, message_status,
        parse_asset_upload_response, parse_datagram, parse_llsd_xml,
        parse_new_file_agent_inventory_request, parse_object_media_navigate_request,
        parse_object_media_request, parse_update_avatar_appearance_request,
        parse_update_item_asset_request, parse_update_script_agent_request,
        parse_update_script_task_request, parse_update_task_item_asset_request, zero_decode,
        zero_encode, zero_encode_short_tail,
    };

    #[test]
    fn group_notice_bucket_has_llsd_header() -> Result<(), WireError> {
        let item = sl_types::key::InventoryKey::from(uuid::Uuid::from_u128(0x4001));
        let owner = uuid::Uuid::from_u128(0x4002);
        let bucket = build_group_notice_bucket(item, owner);
        // OpenSim strips exactly 15 bytes of LLSD pre-header before parsing the
        // remaining map, so it must lead with the viewer's `<? LLSD/XML ?>\n`.
        let header = b"<? LLSD/XML ?>\n";
        assert_eq!(header.len(), 15);
        assert_eq!(bucket.get(..15), Some(header.as_slice()));
        // The remaining bytes are a parseable LLSD map carrying both ids.
        let body = String::from_utf8_lossy(bucket.get(15..).ok_or(WireError::ShortHeader)?);
        let parsed = parse_llsd_xml(&body).map_err(|_e| WireError::ShortHeader)?;
        assert!(body.contains(&item.to_string()));
        assert!(body.contains(&owner.to_string()));
        // Sanity: it really is a map.
        assert!(matches!(parsed, super::Llsd::Map(_)));
        Ok(())
    }

    #[test]
    fn field_round_trip() -> Result<(), WireError> {
        let mut w = Writer::new();
        w.put_u8(0x12);
        w.put_bool(true);
        w.put_u16(0xABCD);
        w.put_u32(0x0123_4567);
        w.put_u64(0x0011_2233_4455_6677);
        w.put_i16(-5);
        w.put_i32(-100_000);
        w.put_f32(1.5);
        w.put_f64(-2.25);
        w.put_variable1(b"hello")?;
        w.put_variable2(b"world")?;
        let bytes = w.into_bytes();

        let mut r = Reader::new(&bytes);
        assert_eq!(r.u8()?, 0x12);
        assert!(r.bool()?);
        assert_eq!(r.u16()?, 0xABCD);
        assert_eq!(r.u32()?, 0x0123_4567);
        assert_eq!(r.u64()?, 0x0011_2233_4455_6677);
        assert_eq!(r.i16()?, -5);
        assert_eq!(r.i32()?, -100_000);
        assert_eq!(r.f32()?.to_bits(), 1.5_f32.to_bits());
        assert_eq!(r.f64()?.to_bits(), (-2.25_f64).to_bits());
        assert_eq!(r.variable1()?, b"hello");
        assert_eq!(r.variable2()?, b"world");
        assert!(r.is_empty());
        Ok(())
    }

    #[test]
    fn reader_underflow_is_an_error() {
        let mut r = Reader::new(&[0x01, 0x02]);
        assert!(matches!(r.u32(), Err(WireError::UnexpectedEof { .. })));
    }

    #[test]
    fn reader_position_tracks_consumed_bytes_and_stops_on_failure() -> Result<(), WireError> {
        let mut r = Reader::new(&[0x01, 0x02, 0x03, 0x04]);
        assert_eq!(r.position(), 0);
        let _consumed = r.u16()?;
        assert_eq!(r.position(), 2);
        // A failed read leaves the position at the point decoding stopped, which
        // is what diagnostics surface as a `failed_offset`.
        assert!(matches!(r.u32(), Err(WireError::UnexpectedEof { .. })));
        assert_eq!(r.position(), 2);
        Ok(())
    }

    #[test]
    fn zero_tail_reader_fills_what_is_missing_with_zeros() -> Result<(), WireError> {
        // A `u32` with three of its four bytes, then a variable field whose
        // declared length runs past the end, then reads wholly past the end.
        let mut r = Reader::with_zero_tail(&[0x01, 0x02, 0x03]);
        assert_eq!(r.u32()?, 0x0003_0201);
        assert_eq!(r.zero_filled(), 1);
        assert_eq!(r.variable1_owned()?, Vec::<u8>::new());
        assert_eq!(r.f32()?.to_bits(), 0);
        assert_eq!(r.zero_filled(), 1 + 1 + 4);

        let mut r = Reader::with_zero_tail(&[0x03, 0xAA]);
        assert_eq!(r.variable1_owned()?, vec![0xAA, 0x00, 0x00]);
        assert_eq!(r.zero_filled(), 2);
        Ok(())
    }

    #[test]
    fn a_strict_reader_still_refuses_to_read_past_the_end() {
        let mut r = Reader::new(&[0x03, 0xAA]);
        assert!(matches!(
            r.variable1_owned(),
            Err(WireError::UnexpectedEof { .. })
        ));
        assert_eq!(r.zero_filled(), 0);
    }

    #[test]
    fn a_missing_variable_block_count_is_zero_and_not_zero_filled() {
        for mut r in [Reader::new(&[]), Reader::with_zero_tail(&[])] {
            assert_eq!(r.variable_block_count(), 0);
            assert_eq!(r.zero_filled(), 0);
        }
        assert_eq!(Reader::new(&[0x02]).variable_block_count(), 2);
    }

    #[test]
    fn a_short_tail_drops_one_zero_from_the_final_run() -> Result<(), WireError> {
        // Three trailing zeros are counted as two; the rest is exact.
        let body = [0x07, 0x00, 0x00, 0x09, 0x00, 0x00, 0x00];
        let encoded = zero_encode_short_tail(&body);
        assert_eq!(encoded, vec![0x07, 0x00, 0x02, 0x09, 0x00, 0x02]);
        assert!(ends_in_zero_run(&encoded));
        assert_eq!(
            zero_decode(&encoded)?,
            vec![0x07, 0x00, 0x00, 0x09, 0x00, 0x00]
        );
        // A final run of one cannot be counted short, and a body ending in a
        // literal has no final run: both are encoded exactly.
        assert_eq!(
            zero_encode_short_tail(&[0x07, 0x00]),
            zero_encode(&[0x07, 0x00])
        );
        assert_eq!(
            zero_encode_short_tail(&[0x00, 0x00, 0x07]),
            zero_encode(&[0x00, 0x00, 0x07])
        );
        Ok(())
    }

    #[test]
    fn ends_in_zero_run_recognises_a_final_run_pair() {
        assert!(ends_in_zero_run(&[0x05, 0x00, 0x42]));
        assert!(ends_in_zero_run(&[0x00, 0x01]));
        // Ends in a literal, or is too short to hold a pair.
        assert!(!ends_in_zero_run(&[0x00, 0x03, 0x07]));
        assert!(!ends_in_zero_run(&[0x00]));
        assert!(!ends_in_zero_run(&[]));
        // A dangling marker is malformed, not a run.
        assert!(!ends_in_zero_run(&[0x07, 0x00]));
    }

    #[test]
    fn message_name_resolves_known_ids_across_frequencies() {
        // One id per frequency form, from the message template.
        assert_eq!(message_name(MessageId::High(1)), Some("StartPingCheck"));
        assert_eq!(message_name(MessageId::Low(1)), Some("TestMessage"));
        assert_eq!(
            message_name(MessageId::Fixed(0xFFFF_FFFB)),
            Some("PacketAck")
        );
    }

    #[test]
    fn message_status_carries_the_template_flags() {
        // One message per flag the template uses, plus an unflagged one. These
        // are the values `Message::STATUS` is generated from, so a template
        // update that changes a message's standing changes them here.
        assert_eq!(
            message_status(MessageId::High(1)),
            Some(MessageStatus::Current),
            "StartPingCheck carries no flag"
        );
        assert_eq!(
            message_status(MessageId::High(23)),
            Some(MessageStatus::UdpDeprecated),
            "ParcelProperties is UDPDeprecated (Second Life sends it over CAPS)"
        );
        assert_eq!(
            message_status(MessageId::Medium(4)),
            Some(MessageStatus::Deprecated),
            "ObjectPosition is Deprecated"
        );
        assert_eq!(
            message_status(MessageId::Low(69)),
            Some(MessageStatus::UdpBlackListed),
            "TeleportFinish is UDPBlackListed"
        );
        assert_eq!(message_status(MessageId::High(0)), None);
    }

    #[test]
    fn message_status_labels_read_back_as_template_flags() {
        assert_eq!(MessageStatus::Current.flag(), None);
        assert_eq!(MessageStatus::Current.to_string(), "Current");
        assert_eq!(
            MessageStatus::UdpDeprecated.flag(),
            Some("UDPDeprecated"),
            "the label is the template's own spelling"
        );
        assert!(MessageStatus::Deprecated.is_deprecated());
        assert!(MessageStatus::UdpDeprecated.is_deprecated());
        assert!(!MessageStatus::UdpBlackListed.is_deprecated());
        assert!(MessageStatus::UdpBlackListed.is_udp_blacklisted());
    }

    #[test]
    fn message_name_is_none_for_unknown_ids() {
        // No message uses high id 0 (the 0x00 byte never introduces a message).
        assert_eq!(message_name(MessageId::High(0)), None);
        assert_eq!(message_name(MessageId::Low(0xFFFF)), None);
    }

    #[test]
    fn little_endian_byte_order_on_the_wire() {
        let mut w = Writer::new();
        w.put_u32(0x0102_0304);
        // Little-endian: least significant byte first.
        assert_eq!(w.as_bytes(), &[0x04, 0x03, 0x02, 0x01]);
    }

    #[test]
    fn zerocode_round_trips() -> Result<(), WireError> {
        let cases: &[&[u8]] = &[
            &[],
            &[1, 2, 3],
            &[0, 0, 0, 0],
            &[1, 0, 0, 2, 0, 3],
            &[0xFF, 0x00, 0xFF, 0x00],
        ];
        for original in cases {
            let encoded = zero_encode(original);
            let decoded = zero_decode(&encoded)?;
            assert_eq!(&decoded, original);
        }
        Ok(())
    }

    #[test]
    fn zerocode_long_run_round_trips() -> Result<(), WireError> {
        let original = vec![0u8; 600];
        let encoded = zero_encode(&original);
        assert!(encoded.len() < original.len());
        assert_eq!(zero_decode(&encoded)?, original);
        Ok(())
    }

    #[test]
    fn zerocode_decodes_a_known_run() -> Result<(), WireError> {
        // `0x00 0x03` decodes to three zero bytes around literal data.
        assert_eq!(
            zero_decode(&[0x01, 0x00, 0x03, 0x02])?,
            vec![0x01, 0, 0, 0, 0x02]
        );
        Ok(())
    }

    #[test]
    fn zerocode_truncated_marker_errors() {
        assert!(matches!(
            zero_decode(&[0x01, 0x00]),
            Err(WireError::TruncatedZerocode)
        ));
    }

    #[test]
    fn datagram_header_round_trip() -> Result<(), WireError> {
        let body = [0xDE, 0xAD, 0xBE, 0xEF];
        let datagram = encode_datagram(PacketFlags::RELIABLE, SequenceNumber(0x0001_0203), &body);
        // Sequence number is big-endian in the header.
        assert_eq!(datagram.get(1..5), Some(&[0x00, 0x01, 0x02, 0x03][..]));

        let parsed = parse_datagram(&datagram)?;
        assert_eq!(parsed.flags, PacketFlags::RELIABLE);
        assert_eq!(parsed.sequence, SequenceNumber(0x0001_0203));
        assert!(parsed.extra.is_empty());
        assert!(parsed.acks.is_empty());
        assert_eq!(parsed.body, &body);
        Ok(())
    }

    #[test]
    fn parse_datagram_strips_appended_acks() -> Result<(), WireError> {
        // Hand-build a datagram with the ACK flag and two big-endian acks.
        let mut datagram = vec![PacketFlags::ACK.bits()];
        datagram.extend_from_slice(&[0x00, 0x00, 0x00, 0x09]); // sequence
        datagram.push(0x00); // extra length
        datagram.extend_from_slice(&[0xAA, 0xBB]); // body
        datagram.extend_from_slice(&[0x00, 0x00, 0x00, 0x07]); // ack 7 (big-endian)
        datagram.extend_from_slice(&[0x00, 0x00, 0x00, 0x08]); // ack 8 (big-endian)
        datagram.push(0x02); // ack count

        let parsed = parse_datagram(&datagram)?;
        assert_eq!(parsed.sequence, SequenceNumber(9));
        assert_eq!(parsed.acks, vec![SequenceNumber(7), SequenceNumber(8)]);
        assert_eq!(parsed.body, &[0xAA, 0xBB]);
        Ok(())
    }

    #[test]
    fn short_datagram_is_rejected() {
        assert!(matches!(
            parse_datagram(&[0x00, 0x01]),
            Err(WireError::ShortHeader)
        ));
    }

    #[test]
    fn parse_never_panics_on_arbitrary_bytes() {
        // Poke the parser with many short/odd inputs; it must always return
        // (Ok or Err), never panic, under the no-panic lints.
        for seed in 0usize..=2000 {
            let len = seed % 23;
            let bytes: Vec<u8> = (0..len)
                .map(|i| u8::try_from(seed.wrapping_add(i) % 256).unwrap_or(0))
                .collect();
            let _result = parse_datagram(&bytes);
            let _decoded = zero_decode(&bytes);
        }
    }

    #[test]
    fn combine_uuids_matches_md5_of_concatenated_bytes() {
        // `combine(a, b)` is MD5 of a's 16 bytes followed by b's 16 bytes (LL's
        // `LLUUID::combine`). Check against a hand-computed digest.
        let a = uuid::Uuid::from_u128(1);
        let b = uuid::Uuid::from_u128(3);
        let mut input = Vec::with_capacity(32);
        input.extend_from_slice(a.as_bytes());
        input.extend_from_slice(b.as_bytes());
        let expected = uuid::Uuid::from_bytes(md5::compute(&input).0);
        assert_eq!(combine_uuids(a, b), expected);
    }

    #[test]
    fn new_file_agent_inventory_request_carries_metadata() {
        let folder = sl_types::key::InventoryFolderKey::from(uuid::Uuid::from_u128(0x00f0_1de7));
        let body = build_new_file_agent_inventory_request(&NewFileAgentInventoryRequest {
            folder_id: folder,
            asset_type: "texture".to_owned(),
            inventory_type: "texture".to_owned(),
            name: "My Pic".to_owned(),
            description: "a desc".to_owned(),
            next_owner_mask: 0x0008_e000,
            group_mask: 0,
            everyone_mask: 0,
            expected_upload_cost: 0,
        });
        assert!(body.contains(&format!("<uuid>{folder}</uuid>")));
        assert!(body.contains("<key>asset_type</key><string>texture</string>"));
        assert!(body.contains("<key>inventory_type</key><string>texture</string>"));
        assert!(body.contains("<key>name</key><string>My Pic</string>"));
        assert!(body.contains("<key>expected_upload_cost</key><integer>0</integer>"));
    }

    #[test]
    fn upload_response_parses_both_steps_and_failure() -> Result<(), WireError> {
        // Step 1: the uploader URL.
        let step1 = parse_asset_upload_response(
            "<llsd><map><key>state</key><string>upload</string>\
             <key>uploader</key><string>http://sim/up/42</string></map></llsd>",
        )?;
        assert_eq!(step1.state, "upload");
        assert_eq!(step1.uploader.as_deref(), Some("http://sim/up/42"));
        assert_eq!(step1.new_asset, None);

        // Step 2: completion with new_asset (string) + new_inventory_item (uuid).
        let asset = uuid::Uuid::from_u128(0x000a_55e7);
        let item = uuid::Uuid::from_u128(0x17e3);
        let step2 = parse_asset_upload_response(&format!(
            "<llsd><map><key>state</key><string>complete</string>\
             <key>new_asset</key><string>{asset}</string>\
             <key>new_inventory_item</key><uuid>{item}</uuid></map></llsd>"
        ))?;
        assert_eq!(step2.new_asset, Some(asset));
        assert_eq!(step2.new_inventory_item, Some(item));

        // A baked-texture completion has a nil inventory item → None.
        let baked = parse_asset_upload_response(&format!(
            "<llsd><map><key>state</key><string>complete</string>\
             <key>new_asset</key><string>{asset}</string>\
             <key>new_inventory_item</key>\
             <uuid>00000000-0000-0000-0000-000000000000</uuid></map></llsd>"
        ))?;
        assert_eq!(baked.new_asset, Some(asset));
        assert_eq!(baked.new_inventory_item, None);

        // An error response surfaces the message.
        let failed = parse_asset_upload_response(
            "<llsd><map><key>state</key><string>error</string>\
             <key>error</key><string>insufficient funds</string></map></llsd>",
        )?;
        assert_eq!(failed.state, "error");
        assert_eq!(failed.uploader, None);
        assert_eq!(failed.error.as_deref(), Some("insufficient funds"));
        Ok(())
    }

    #[test]
    fn upload_completion_reports_the_permissions_it_granted() -> Result<(), WireError> {
        let asset = uuid::Uuid::from_u128(0x000a_55e7);
        let item = uuid::Uuid::from_u128(0x17e3);
        let granted = parse_asset_upload_response(&format!(
            "<llsd><map><key>state</key><string>complete</string>\
             <key>new_asset</key><string>{asset}</string>\
             <key>new_inventory_item</key><uuid>{item}</uuid>\
             <key>new_next_owner_mask</key><integer>581632</integer>\
             <key>new_group_mask</key><integer>0</integer>\
             <key>new_everyone_mask</key><integer>32768</integer>\
             <key>inventory_flags</key><integer>7</integer></map></llsd>"
        ))?;
        assert_eq!(
            granted.granted,
            Some(UploadGrantedPermissions {
                next_owner: Permissions::from_bits(0x0008_e000),
                group: Permissions::NONE,
                everyone: Permissions::COPY,
            })
        );
        assert_eq!(granted.inventory_flags, Some(7));

        // A completion that names none of them says nothing about them: the
        // client falls back to the reference's assumption rather than reading
        // zeros as "no permissions granted".
        let silent = parse_asset_upload_response(&format!(
            "<llsd><map><key>state</key><string>complete</string>\
             <key>new_asset</key><string>{asset}</string>\
             <key>new_inventory_item</key><uuid>{item}</uuid></map></llsd>"
        ))?;
        assert_eq!(silent.granted, None);
        assert_eq!(silent.inventory_flags, None);

        // OpenSim spells the flags field `inventory_item_flags`
        // (`LLSDAssetUploadComplete.cs`), which no stock viewer reads.
        let opensim = parse_asset_upload_response(&format!(
            "<llsd><map><key>state</key><string>complete</string>\
             <key>new_asset</key><string>{asset}</string>\
             <key>inventory_item_flags</key><integer>3</integer></map></llsd>"
        ))?;
        assert_eq!(opensim.inventory_flags, Some(3));
        Ok(())
    }

    #[test]
    fn upload_completion_round_trips_through_the_builder() -> Result<(), WireError> {
        let response = AssetUploadResponse {
            state: "complete".to_owned(),
            uploader: None,
            new_asset: Some(uuid::Uuid::from_u128(0xa55e7)),
            new_inventory_item: Some(uuid::Uuid::from_u128(0x17e3)),
            error: None,
            compiled: None,
            errors: Vec::new(),
            granted: Some(UploadGrantedPermissions {
                next_owner: Permissions::ITEM_UNRESTRICTED,
                group: Permissions::NONE,
                everyone: Permissions::COPY,
            }),
            // The reserved top bit has no positive `i32`; it still survives the
            // trip through the wire's signed encoding.
            inventory_flags: Some(Permissions::RESERVED.bits()),
        };
        assert_eq!(
            parse_asset_upload_response(&build_asset_upload_response(&response))?,
            response
        );
        Ok(())
    }

    #[test]
    fn update_item_asset_request_carries_item_id() {
        let item = sl_types::key::InventoryKey::from(uuid::Uuid::from_u128(0x17e3));
        let body = build_update_item_asset_request(item);
        assert!(body.contains(&format!("<key>item_id</key><uuid>{item}</uuid>")));
    }

    #[test]
    fn update_task_item_asset_request_carries_task_and_item() {
        let task = sl_types::key::ObjectKey::from(uuid::Uuid::from_u128(0x7a5c));
        let item = sl_types::key::InventoryKey::from(uuid::Uuid::from_u128(0x17e3));
        let body = build_update_task_item_asset_request(task, item);
        assert!(body.contains(&format!("<key>task_id</key><uuid>{task}</uuid>")));
        assert!(body.contains(&format!("<key>item_id</key><uuid>{item}</uuid>")));
        // A notecard task update carries no compile target (unlike a script).
        assert!(!body.contains("<key>target</key>"));
        assert!(!body.contains("is_script_running"));
    }

    #[test]
    fn upload_response_parses_script_compile_result() -> Result<(), WireError> {
        let asset = uuid::Uuid::from_u128(0x5c_1b7);
        // A clean compile: compiled = true, no errors.
        let ok = parse_asset_upload_response(&format!(
            "<llsd><map><key>state</key><string>complete</string>\
             <key>new_asset</key><uuid>{asset}</uuid>\
             <key>compiled</key><boolean>true</boolean>\
             <key>errors</key><array /></map></llsd>"
        ))?;
        assert_eq!(ok.compiled, Some(true));
        assert!(ok.errors.is_empty());

        // A failed compile: compiled = false with diagnostic strings.
        let bad = parse_asset_upload_response(
            "<llsd><map><key>state</key><string>complete</string>\
             <key>compiled</key><boolean>false</boolean>\
             <key>errors</key><array>\
             <string>(3, 5): ERROR: Syntax error</string>\
             <string>(4, 1): ERROR: missing }</string>\
             </array></map></llsd>",
        )?;
        assert_eq!(bad.compiled, Some(false));
        assert_eq!(
            bad.errors,
            vec![
                "(3, 5): ERROR: Syntax error".to_owned(),
                "(4, 1): ERROR: missing }".to_owned(),
            ]
        );

        // A non-script upload carries neither field.
        let plain = parse_asset_upload_response(
            "<llsd><map><key>state</key><string>complete</string></map></llsd>",
        )?;
        assert_eq!(plain.compiled, None);
        assert!(plain.errors.is_empty());
        Ok(())
    }

    #[test]
    fn update_script_requests_carry_target_and_fields() {
        let item = sl_types::key::InventoryKey::from(uuid::Uuid::from_u128(0x17e3));
        let task = sl_types::key::ObjectKey::from(uuid::Uuid::from_u128(0x7a5c));
        let exp = sl_types::key::ExperienceKey::from(uuid::Uuid::from_u128(0xe0e0));

        let agent = build_update_script_agent_request(item, "luau");
        assert!(agent.contains(&format!("<key>item_id</key><uuid>{item}</uuid>")));
        assert!(agent.contains("<key>target</key><string>luau</string>"));

        // Task upload with a running script under an experience.
        let with_exp = build_update_script_task_request(task, item, true, "mono", Some(exp));
        assert!(with_exp.contains(&format!("<key>task_id</key><uuid>{task}</uuid>")));
        assert!(with_exp.contains("<key>is_script_running</key><integer>1</integer>"));
        assert!(with_exp.contains("<key>target</key><string>mono</string>"));
        assert!(with_exp.contains(&format!("<key>experience</key><uuid>{exp}</uuid>")));

        // Not running, no experience → the experience key is omitted, flag is 0.
        let no_exp = build_update_script_task_request(task, item, false, "lsl2", None);
        assert!(no_exp.contains("<key>is_script_running</key><integer>0</integer>"));
        assert!(!no_exp.contains("<key>experience</key>"));
    }

    #[test]
    fn object_media_get_and_navigate_requests_carry_fields() {
        let object = sl_types::key::ObjectKey::from(uuid::Uuid::from_u128(0x000b_1ec7));
        let raw = object.uuid();
        let get = build_object_media_get_request(object);
        assert!(get.contains("<key>verb</key><string>GET</string>"));
        assert!(get.contains(&format!("<key>object_id</key><uuid>{raw}</uuid>")));

        let navigate = build_object_media_navigate_request(object, 3, "https://example.com/a&b");
        assert!(navigate.contains(&format!("<key>object_id</key><uuid>{raw}</uuid>")));
        // The URL is XML-escaped.
        assert!(
            navigate.contains("<key>current_url</key><string>https://example.com/a&amp;b</string>")
        );
        assert!(navigate.contains("<key>texture_index</key><integer>3</integer>"));
    }

    #[test]
    fn object_media_update_round_trips_through_a_get_response()
    -> Result<(), Box<dyn std::error::Error>> {
        let object = sl_types::key::ObjectKey::from(uuid::Uuid::from_u128(0x000b_1ec7));
        let entry = MediaEntry {
            current_url: Some(url::Url::parse("https://example.com/stream")?),
            home_url: Some(url::Url::parse("https://example.com/home")?),
            auto_play: true,
            auto_scale: true,
            width_pixels: 1024,
            height_pixels: 512,
            controls: 1,
            perms_interact: super::MEDIA_PERM_OWNER,
            whitelist_enable: true,
            whitelist: vec!["*.example.com".to_owned()],
            ..MediaEntry::default()
        };
        // A two-face update: face 0 has media, face 1 has none (an LLSD undef).
        let body = build_object_media_update_request(object, &[Some(entry.clone()), None]);
        assert!(body.contains("<key>verb</key><string>UPDATE</string>"));
        assert!(body.contains("<undef />"));

        // The UPDATE body is itself valid LLSD with the same `object_id` /
        // `object_media_data` shape the simulator echoes in a GET reply, so
        // decoding it back exercises the per-face serialize → parse round-trip.
        let parsed = parse_llsd_xml(&body)?;
        let response =
            ObjectMediaResponse::from_llsd(&parsed).map_err(|error| format!("{error:?}"))?;
        assert_eq!(response.object_id, object);
        assert_eq!(response.faces.len(), 2);
        assert_eq!(response.faces.first(), Some(&Some(entry)));
        assert_eq!(response.faces.get(1), Some(&None));
        Ok(())
    }

    /// Both grids keep whatever text a navigation hands them, so a face may
    /// state an address that is no URL. It reads as a face with media and no
    /// address, and the other faces are read as they are.
    #[test]
    fn a_media_address_that_is_no_url_costs_only_itself() -> Result<(), Box<dyn std::error::Error>>
    {
        let object = uuid::Uuid::from_u128(0x000b_1ec7);
        let body = format!(
            "<llsd><map><key>object_id</key><uuid>{object}</uuid>\
             <key>object_media_version</key><string>x-mv:0000000004/{object}</string>\
             <key>object_media_data</key><array>\
             <map><key>current_url</key><string>https://not a url</string>\
             <key>home_url</key><string>https://example.com/</string>\
             <key>auto_play</key><boolean>1</boolean></map>\
             <map><key>current_url</key><string>https://example.com/other</string></map>\
             </array></map></llsd>"
        );
        let response = ObjectMediaResponse::from_llsd(&parse_llsd_xml(&body)?)
            .map_err(|error| format!("{error:?}"))?;
        assert_eq!(
            response.faces.first(),
            Some(&Some(MediaEntry {
                current_url: None,
                home_url: Some(url::Url::parse("https://example.com/")?),
                auto_play: true,
                ..MediaEntry::default()
            }))
        );
        assert_eq!(
            response.faces.get(1),
            Some(&Some(MediaEntry {
                current_url: Some(url::Url::parse("https://example.com/other")?),
                ..MediaEntry::default()
            }))
        );
        Ok(())
    }

    #[test]
    fn upload_metadata_requests_round_trip() -> Result<(), WireError> {
        let folder = sl_types::key::InventoryFolderKey::from(uuid::Uuid::from_u128(0xf0));
        let item = sl_types::key::InventoryKey::from(uuid::Uuid::from_u128(0x1e));
        let task = sl_types::key::ObjectKey::from(uuid::Uuid::from_u128(0x7a));
        let exp = sl_types::key::ExperienceKey::from(uuid::Uuid::from_u128(0xe0));

        let request = NewFileAgentInventoryRequest {
            folder_id: folder,
            asset_type: "animatn".to_owned(),
            inventory_type: "animation".to_owned(),
            name: "Wave".to_owned(),
            description: "a wave".to_owned(),
            next_owner_mask: 0x0008_e000,
            group_mask: 4,
            everyone_mask: 2,
            expected_upload_cost: 15,
        };
        let new_file = build_new_file_agent_inventory_request(&request);
        assert_eq!(parse_new_file_agent_inventory_request(&new_file)?, request);

        assert_eq!(
            parse_update_item_asset_request(&build_update_item_asset_request(item))?,
            item
        );

        let task_body = build_update_task_item_asset_request(task, item);
        let task_parsed = parse_update_task_item_asset_request(&task_body)?;
        assert_eq!(task_parsed.task_id, task);
        assert_eq!(task_parsed.item_id, item);

        let script_agent =
            parse_update_script_agent_request(&build_update_script_agent_request(item, "mono"))?;
        assert_eq!(script_agent.item_id, item);
        assert_eq!(script_agent.target, "mono");

        let script_task = parse_update_script_task_request(&build_update_script_task_request(
            task,
            item,
            true,
            "luau",
            Some(exp),
        ))?;
        assert_eq!(script_task.task_id, task);
        assert_eq!(script_task.item_id, item);
        assert!(script_task.is_script_running);
        assert_eq!(script_task.target, "luau");
        assert_eq!(script_task.experience, Some(exp));

        assert_eq!(
            parse_update_avatar_appearance_request(&build_update_avatar_appearance_request(7))?,
            7
        );
        Ok(())
    }

    #[test]
    fn object_media_requests_parse_back() -> Result<(), Box<dyn std::error::Error>> {
        let object = sl_types::key::ObjectKey::from(uuid::Uuid::from_u128(0x000b_1ec7));
        let entry = MediaEntry {
            current_url: Some(url::Url::parse("https://example.com/stream")?),
            ..MediaEntry::default()
        };

        // GET verb.
        let get = parse_llsd_xml(&build_object_media_get_request(object))?;
        assert_eq!(
            parse_object_media_request(&get),
            Ok(ObjectMediaRequest::Get { object_id: object })
        );

        // UPDATE verb, two faces.
        let update = parse_llsd_xml(&build_object_media_update_request(
            object,
            &[Some(entry.clone()), None],
        ))?;
        match parse_object_media_request(&update) {
            Ok(ObjectMediaRequest::Update { object_id, faces }) => {
                assert_eq!(object_id, object);
                assert_eq!(faces, vec![Some(entry), None]);
            }
            other => return Err(format!("expected an Update request, got {other:?}").into()),
        }

        // A verb-less body is unroutable, and says which member is missing
        // rather than only that something was.
        assert_eq!(
            parse_object_media_request(&parse_llsd_xml("<llsd><map /></llsd>")?),
            Err(sl_llsd::LlsdError::MissingField {
                field: "verb".into()
            }
            .into())
        );

        // Navigate.
        let navigate = parse_llsd_xml(&build_object_media_navigate_request(
            object,
            5,
            "https://example.net/",
        ))?;
        let parsed = parse_object_media_navigate_request(&navigate)?;
        assert_eq!(parsed.object_id, object);
        assert_eq!(parsed.face, 5);
        assert_eq!(parsed.url, "https://example.net/");
        Ok(())
    }
}
