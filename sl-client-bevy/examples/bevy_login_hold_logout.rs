//! A headless Bevy app that logs in to a Second Life / OpenSim grid, holds the
//! session alive past the server inactivity timeout, then logs out cleanly.
//!
//! Configure via the same environment variables as the tokio example:
//!   `SL_LOGIN_URI`, `SL_FIRST`, `SL_LAST`, `SL_PASSWORD`, `SL_START`,
//!   `SL_CHANNEL`, `SL_VERSION`, `SL_HOLD_SECS`.

use std::time::{Duration, Instant};

use bevy::app::ScheduleRunnerPlugin;
use bevy::prelude::*;
use sl_client_bevy::{
    ChatLogConfig, ClientDirectories, Command, InventoryCacheConfig, LoginParams, LoginRequest,
    SessionDisconnectReason, SlClientPlugin, SlCommand, SlEvent, SlSessionEvent,
};
use tracing::{info, warn};

/// Tracks when to request logout after the handshake completes.
#[derive(Resource)]
struct HoldState {
    /// How long to stay connected after the handshake.
    hold: Duration,
    /// When to request logout, set once the handshake completes.
    logout_at: Option<Instant>,
    /// Whether the logout has already been requested.
    requested: bool,
}

/// Reads an environment variable or returns the given default.
fn env_or(name: &str, default: &str) -> String {
    std::env::var(name).unwrap_or_else(|_ignored| default.to_owned())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt::init();

    let login_uri: url::Url = env_or("SL_LOGIN_URI", "http://127.0.0.1:9000/").parse()?;
    let first = std::env::var("SL_FIRST")?;
    let last = std::env::var("SL_LAST")?;
    let password = std::env::var("SL_PASSWORD")?;
    let start = env_or("SL_START", "last").parse::<sl_client_bevy::StartLocation>()?;
    let channel = env_or("SL_CHANNEL", "sl-client-bevy-example");
    let version = env_or("SL_VERSION", env!("CARGO_PKG_VERSION"));
    let hold_secs: u64 = env_or("SL_HOLD_SECS", "90").parse()?;

    let params = LoginParams {
        login_uri,
        request: LoginRequest::new(first, last, password, start, channel, version),
    };

    info!("starting Bevy session");
    let _exit = App::new()
        .add_plugins(MinimalPlugins.set(ScheduleRunnerPlugin::run_loop(Duration::from_millis(10))))
        .add_plugins(SlClientPlugin {
            params: Some(params),
            diagnostics: false,
            circuit_probe: sl_client_bevy::CircuitProbe::Off,
            region_handshake_reply_flags: sl_client_bevy::RegionHandshakeReplyFlags::CLIENT_DEFAULT,
            chat_log_config: ChatLogConfig::default(),
            directories: ClientDirectories::default(),
            account_dirs: None,
            inventory_cache_config: InventoryCacheConfig::default(),
            background_inventory_fetch: false,
            fetch_server_chat_history: true,
            offline: false,
            requested_capabilities: None,
            task_inventory_reply_grace: None,
            logout_timeout: None,
        })
        .insert_resource(HoldState {
            hold: Duration::from_secs(hold_secs),
            logout_at: None,
            requested: false,
        })
        .add_systems(Update, (on_events, maybe_logout))
        .run();
    Ok(())
}

/// Logs session events and schedules logout once the region handshake lands.
fn on_events(
    mut events: MessageReader<SlEvent>,
    mut hold: ResMut<HoldState>,
    mut exit: MessageWriter<AppExit>,
) {
    for event in events.read() {
        match &event.0 {
            SlSessionEvent::CircuitEstablished { sim, .. } => info!("circuit established to {sim}"),
            SlSessionEvent::RegionHandshakeComplete => {
                info!("region handshake complete; holding for {:?}", hold.hold);
                hold.logout_at = Instant::now().checked_add(hold.hold);
            }
            SlSessionEvent::LoggedOut => {
                info!("logged out cleanly");
                exit.write(AppExit::Success);
            }
            SlSessionEvent::Disconnected(reason) => {
                match reason {
                    SessionDisconnectReason::Timeout => warn!("disconnected: inactivity timeout"),
                    other => warn!("disconnected: {other:?}"),
                }
                exit.write(AppExit::Success);
            }
            SlSessionEvent::ChatReceived(chat) => {
                info!(
                    "chat from {} ({:?}): {}",
                    chat.from_name, chat.chat_type, chat.message
                );
            }
            SlSessionEvent::ChatTyping {
                from_name, typing, ..
            } => {
                info!(
                    "{from_name} {} typing",
                    if *typing { "started" } else { "stopped" }
                );
            }
            SlSessionEvent::InstantMessageReceived(im) => {
                info!(
                    "IM from {} ({:?}): {}",
                    im.from_agent_name, im.dialog, im.message
                );
            }
            SlSessionEvent::ImTyping {
                from_agent_name,
                typing,
                ..
            } => {
                info!(
                    "{from_agent_name} {} typing (IM)",
                    if *typing { "started" } else { "stopped" }
                );
            }
            SlSessionEvent::SitResult {
                sit_object,
                sit_position,
                sit_rotation,
                force_mouselook,
                ..
            } => {
                info!(
                    "sat on {sit_object} at {sit_position:?} facing {sit_rotation:?} \
                     (force_mouselook = {force_mouselook})"
                );
            }
            SlSessionEvent::AvatarProperties(props) => {
                info!(
                    "avatar {} born {}: {}",
                    props.avatar_id, props.born_on, props.about_text
                );
            }
            SlSessionEvent::AvatarPicks { picks, .. } => info!("avatar has {} picks", picks.len()),
            SlSessionEvent::AvatarClassifieds { classifieds, .. } => {
                info!("avatar has {} classifieds", classifieds.len());
            }
            SlSessionEvent::PickInfo(pick) => info!("pick details: {}", pick.name),
            SlSessionEvent::ClassifiedInfo(classified) => {
                info!("classified details: {}", classified.name);
            }
            SlSessionEvent::ProfileImageUploaded { image, asset_id } => {
                info!("profile image {image:?} uploaded: {asset_id:?}");
            }
            SlSessionEvent::ClassifiedClickStats(stats) => {
                info!("classified click counts: {stats:?}");
            }
            SlSessionEvent::LandProducts(products) => {
                info!("{} land product(s)", products.len());
            }
            SlSessionEvent::Account(account) => {
                info!(
                    "account: access {:?}/{:?}, max groups {:?}, home {:?}",
                    account.agent_access,
                    account.agent_access_max,
                    account.max_agent_groups,
                    account.home
                );
            }
            SlSessionEvent::InventorySkeleton(folders) => {
                info!("inventory skeleton: {} folders", folders.len());
            }
            SlSessionEvent::LibraryInventory(folders) => {
                info!("library skeleton: {} folders", folders.len());
            }
            SlSessionEvent::InventoryDescendents { folders, items, .. } => {
                info!(
                    "folder contents: {} sub-folders, {} items",
                    folders.len(),
                    items.len()
                );
            }
            SlSessionEvent::InventoryItemCreated { item, .. } => {
                info!("inventory item created: {}", item.name);
            }
            SlSessionEvent::InventoryFolderCreated { requested, folder } => {
                info!(
                    "inventory folder created: {} (asked for {requested})",
                    folder.folder_id
                );
            }
            SlSessionEvent::InventoryBulkUpdate { folders, items, .. } => {
                info!(
                    "bulk inventory update: {} folder(s), {} item(s)",
                    folders.len(),
                    items.len()
                );
            }
            SlSessionEvent::FriendList(friends) => {
                info!("friend list: {} friend(s)", friends.len());
            }
            SlSessionEvent::FriendsOnline(ids) => info!("{} friend(s) came online", ids.len()),
            SlSessionEvent::FriendsOffline(ids) => info!("{} friend(s) went offline", ids.len()),
            SlSessionEvent::FriendRightsChanged {
                friend_id,
                granted_to_us,
                ..
            } => info!(
                "friend rights changed for {friend_id} ({})",
                if *granted_to_us {
                    "they->us"
                } else {
                    "us->them"
                }
            ),
            SlSessionEvent::ActiveGroupChanged(active) => info!(
                "active group: {} (title {:?})",
                active.group_name, active.group_title
            ),
            SlSessionEvent::GroupMemberships(groups) => {
                info!("member of {} group(s)", groups.len());
            }
            SlSessionEvent::GroupSessionMessage {
                from_name, message, ..
            } => info!("group chat from {from_name}: {message}"),
            SlSessionEvent::ScriptDialog(dialog) => info!(
                "script dialog from {:?}: {:?} [{}]",
                dialog.object_name,
                dialog.message,
                dialog.buttons.join(", ")
            ),
            SlSessionEvent::ScriptPermissionRequest(request) => info!(
                "permission request from {:?} (0x{:x})",
                request.object_name, request.permissions.0
            ),
            SlSessionEvent::LoadUrl(load) => {
                info!("load-url from {:?}: {}", load.object_name, load.url);
            }
            SlSessionEvent::ScriptTeleport(request) => {
                info!("script teleport to {:?}", request.region_name);
            }
            SlSessionEvent::ScriptControlChange(controls) => {
                info!("script control change: {} change(s)", controls.len());
            }
            SlSessionEvent::ScriptPermissionState(state) => {
                info!("script permission state: {} grant(s)", state.grants.len());
            }
            SlSessionEvent::SetFollowCamProperties { object_id, .. } => {
                info!("follow-cam properties set by {object_id}");
            }
            SlSessionEvent::ClearFollowCamProperties { object_id } => {
                info!("follow-cam properties cleared by {object_id}");
            }
            SlSessionEvent::AssetSavedIntoInventory { item_id, .. } => {
                info!("an object was saved into item {item_id}");
            }
            SlSessionEvent::MuteList(entries) => {
                info!("mute list: {} entr(ies)", entries.len());
            }
            SlSessionEvent::MuteListUnchanged => info!("mute list unchanged (cached)"),
            // This demo ignores the remaining profile/region/parcel/teleport/group events.
            SlSessionEvent::GroupMembers { .. }
            | SlSessionEvent::GroupRoleData { .. }
            | SlSessionEvent::GroupRoleMembers { .. }
            | SlSessionEvent::GroupTitles { .. }
            | SlSessionEvent::GroupProfileReceived(_)
            | SlSessionEvent::GroupNotices { .. }
            | SlSessionEvent::GroupBans { .. }
            | SlSessionEvent::GroupSessionParticipant { .. }
            | SlSessionEvent::CreateGroupResult { .. }
            | SlSessionEvent::JoinGroupResult { .. }
            | SlSessionEvent::LeaveGroupResult { .. }
            | SlSessionEvent::DroppedFromGroup { .. }
            | SlSessionEvent::EjectGroupMemberResult { .. }
            | SlSessionEvent::AvatarInterests(_)
            | SlSessionEvent::AvatarGroups { .. }
            | SlSessionEvent::AvatarNotes { .. }
            | SlSessionEvent::RegionInfoHandshake(_)
            | SlSessionEvent::RegionLimits(_)
            | SlSessionEvent::AvatarNames(_)
            | SlSessionEvent::GroupNames(_)
            | SlSessionEvent::DisplayNames(_)
            | SlSessionEvent::DirPeopleReply { .. }
            | SlSessionEvent::DirGroupsReply { .. }
            | SlSessionEvent::DirEventsReply { .. }
            | SlSessionEvent::DirClassifiedReply { .. }
            | SlSessionEvent::DirPlacesReply { .. }
            | SlSessionEvent::DirLandReply { .. }
            | SlSessionEvent::AvatarPickerReply { .. }
            | SlSessionEvent::PlacesReply { .. }
            | SlSessionEvent::EventInfoReply { .. }
            | SlSessionEvent::ObjectPropertiesFamily { .. }
            | SlSessionEvent::PayPriceReply { .. }
            | SlSessionEvent::ScriptRunning { .. }
            | SlSessionEvent::GroupAccountSummary(_)
            | SlSessionEvent::GroupAccountDetails(_)
            | SlSessionEvent::GroupAccountTransactions(_)
            | SlSessionEvent::GroupActiveProposals { .. }
            | SlSessionEvent::GroupVoteHistory { .. }
            | SlSessionEvent::ParcelObjectOwners { .. }
            | SlSessionEvent::ParcelDetails(_)
            | SlSessionEvent::RemoteParcelId { .. }
            | SlSessionEvent::Environment(_)
            | SlSessionEvent::EnvironmentChangeRefused { .. }
            | SlSessionEvent::ExperienceEnvironmentPush(_)
            | SlSessionEvent::ExperienceEvent(_)
            | SlSessionEvent::MoneyBalance(_)
            | SlSessionEvent::EconomyData(_)
            | SlSessionEvent::ParcelProperties(_)
            | SlSessionEvent::ParcelOverlay(_)
            | SlSessionEvent::ParcelMediaCommand { .. }
            | SlSessionEvent::ParcelMediaUpdate(_)
            | SlSessionEvent::ObjectMedia { .. }
            | SlSessionEvent::GltfMaterialOverride { .. }
            | SlSessionEvent::RenderMaterials(_)
            | SlSessionEvent::MaterialParamsResult { .. }
            | SlSessionEvent::NeighborDiscovered(_)
            | SlSessionEvent::NeighborSeed { .. }
            | SlSessionEvent::NeighborRetired { .. }
            | SlSessionEvent::MapBlock(_)
            | SlSessionEvent::MapBlockBatch(_)
            | SlSessionEvent::MapItems { .. }
            | SlSessionEvent::MapLayers { .. }
            | SlSessionEvent::ObjectAdded(_)
            | SlSessionEvent::ObjectUpdated(_)
            | SlSessionEvent::TimeDilation { .. }
            | SlSessionEvent::ObjectRemoved { .. }
            | SlSessionEvent::ObjectStreamBatch(_)
            | SlSessionEvent::ObjectProperties(_)
            | SlSessionEvent::TerrainPatch(_)
            | SlSessionEvent::TerrainLayerBatch(_)
            | SlSessionEvent::RegionWind(_)
            | SlSessionEvent::TextureReceived(_)
            | SlSessionEvent::TextureNotFound(_)
            | SlSessionEvent::AssetReceived(_)
            | SlSessionEvent::AssetTransferFailed { .. }
            | SlSessionEvent::AssetUploaded { .. }
            | SlSessionEvent::InventoryAssetSaved { .. }
            | SlSessionEvent::AssetUploadFailed { .. }
            | SlSessionEvent::ScriptUploaded { .. }
            | SlSessionEvent::MeshUploadFlag(..)
            | SlSessionEvent::ServerReleaseNotes(..)
            | SlSessionEvent::InventoryThumbnailUploaded { .. }
            | SlSessionEvent::InventoryThumbnailUploadFailed { .. }
            | SlSessionEvent::PostcardSent
            | SlSessionEvent::PostcardFailed { .. }
            | SlSessionEvent::CommandFailed { .. }
            | SlSessionEvent::AvatarAppearance(_)
            | SlSessionEvent::AgentWearables { .. }
            | SlSessionEvent::AvatarAnimation { .. }
            | SlSessionEvent::ObjectAnimation { .. }
            | SlSessionEvent::RebakeAvatarTextures { .. }
            | SlSessionEvent::FriendshipTerminated { .. }
            | SlSessionEvent::CallingCardOffered { .. }
            | SlSessionEvent::CallingCardAccepted { .. }
            | SlSessionEvent::CallingCardDeclined { .. }
            | SlSessionEvent::InventoryItemsRemoved { .. }
            | SlSessionEvent::InventoryFoldersRemoved { .. }
            | SlSessionEvent::InventoryObjectsRemoved { .. }
            | SlSessionEvent::InventoryItemsMoved { .. }
            | SlSessionEvent::TaskInventoryReply(..)
            | SlSessionEvent::TaskInventoryContents { .. }
            | SlSessionEvent::TaskInventoryUnchanged { .. }
            | SlSessionEvent::TaskInventoryUnanswered { .. }
            | SlSessionEvent::ScriptExperience { .. }
            | SlSessionEvent::XferDownloaded { .. }
            | SlSessionEvent::ServerFileDownloaded { .. }
            | SlSessionEvent::XferUploaded { .. }
            | SlSessionEvent::XferAborted { .. }
            | SlSessionEvent::XferDecodeFailed { .. }
            | SlSessionEvent::TaskItemAssetReceived { .. }
            | SlSessionEvent::InventoryItemAssetReceived { .. }
            | SlSessionEvent::ActiveGestures(_)
            | SlSessionEvent::EstateCovenantAssetReceived { .. }
            | SlSessionEvent::TransferFailed { .. }
            | SlSessionEvent::UserInfo(..)
            | SlSessionEvent::DeRezAck { .. }
            | SlSessionEvent::ForceObjectSelect { .. }
            | SlSessionEvent::GodlikePowersGranted { .. }
            | SlSessionEvent::CoarseLocationUpdate { .. }
            | SlSessionEvent::ViewerEffect(_)
            | SlSessionEvent::FindAgentReply { .. }
            | SlSessionEvent::SoundTrigger { .. }
            | SlSessionEvent::AttachedSound { .. }
            | SlSessionEvent::AttachedSoundGainChange { .. }
            | SlSessionEvent::PreloadSound { .. }
            | SlSessionEvent::ServerAppearanceUpdate { .. }
            | SlSessionEvent::CofVersionIncremented { .. }
            | SlSessionEvent::CachedTextureResponse { .. }
            | SlSessionEvent::ParcelDwell { .. }
            | SlSessionEvent::ParcelAccessList { .. }
            | SlSessionEvent::EstateInfo(_)
            | SlSessionEvent::EstateAccessList { .. }
            | SlSessionEvent::TeleportStarted { .. }
            | SlSessionEvent::TeleportProgress { .. }
            | SlSessionEvent::TeleportFinished { .. }
            | SlSessionEvent::TeleportLocal { .. }
            | SlSessionEvent::AgentArrived { .. }
            | SlSessionEvent::TeleportFailed { .. }
            | SlSessionEvent::VoiceAccountProvisioned(_)
            | SlSessionEvent::ParcelVoiceInfo(_)
            | SlSessionEvent::RegionChanged { .. }
            | SlSessionEvent::ExperienceInfo(_)
            | SlSessionEvent::ExperienceSearchResults(_)
            | SlSessionEvent::ExperiencePermissions { .. }
            | SlSessionEvent::OwnedExperiences(_)
            | SlSessionEvent::AdminExperiences(_)
            | SlSessionEvent::CreatorExperiences(_)
            | SlSessionEvent::GroupExperiences { .. }
            | SlSessionEvent::ExperienceAdminStatus { .. }
            | SlSessionEvent::ExperienceContributorStatus { .. }
            | SlSessionEvent::ExperienceUpdated(_)
            | SlSessionEvent::RegionExperiences { .. }
            | SlSessionEvent::ParcelExperiences { .. }
            | SlSessionEvent::ConferenceSessionMessage { .. }
            | SlSessionEvent::ConferenceSessionParticipant { .. }
            | SlSessionEvent::ConferenceInvited { .. }
            | SlSessionEvent::ChatSessionStarted { .. }
            | SlSessionEvent::ChatSessionMovedToGroup { .. }
            | SlSessionEvent::ChatSessionAgentsUpdated { .. }
            | SlSessionEvent::ChatSessionEventReply { .. }
            | SlSessionEvent::ChatSessionForceClosed { .. }
            | SlSessionEvent::SessionVoiceFailed { .. }
            | SlSessionEvent::SessionVoiceChannelReady { .. }
            | SlSessionEvent::EstateAccessLists(_)
            | SlSessionEvent::RegionSchedule(_)
            | SlSessionEvent::TerrainMaterialOverrides(_)
            | SlSessionEvent::TerrainMaterialOverridesWritten(_)
            | SlSessionEvent::HomeLocationAnswered(_)
            | SlSessionEvent::RegionRestart(_)
            | SlSessionEvent::EstateCovenant(_)
            | SlSessionEvent::TelehubInfo(_)
            | SlSessionEvent::AlertMessage { .. }
            | SlSessionEvent::AgentAlertMessage { .. }
            | SlSessionEvent::MeanCollisionAlert(_)
            | SlSessionEvent::HealthMessage { .. }
            | SlSessionEvent::CameraConstraint { .. }
            | SlSessionEvent::ViewerFrozen { .. }
            | SlSessionEvent::SimulatorFeatures(_)
            | SlSessionEvent::LslSyntax(_)
            | SlSessionEvent::AgentPreferences(_)
            | SlSessionEvent::InterestListMode(_)
            | SlSessionEvent::ObjectCosts(_)
            | SlSessionEvent::SelectedResourceCost(_)
            | SlSessionEvent::ObjectPhysicsData(_)
            | SlSessionEvent::ObjectPhysicsProperties(_)
            | SlSessionEvent::AttachmentResources(_)
            | SlSessionEvent::AvatarRenderInfo(_)
            | SlSessionEvent::LandResourcesUrls(_)
            | SlSessionEvent::LandResourceSummary(_)
            | SlSessionEvent::LandResourceDetail(_)
            | SlSessionEvent::SimStats(_)
            | SlSessionEvent::SimulatorTime(_)
            | SlSessionEvent::SimulatorVersion(_)
            | SlSessionEvent::GenericMessage(_)
            | SlSessionEvent::LargeGenericMessage(_)
            | SlSessionEvent::GenericStreamingMessage(_)
            | SlSessionEvent::ServerError(_)
            | SlSessionEvent::FeatureDisabled(_)
            | SlSessionEvent::Kicked(_)
            | SlSessionEvent::AgentStateUpdate { .. }
            | SlSessionEvent::NavMeshStatus(_)
            | SlSessionEvent::AgentDroppedFromGroup { .. }
            | SlSessionEvent::DisplayNameUpdate(_)
            | SlSessionEvent::SetDisplayNameReply(_)
            | SlSessionEvent::WindLightRefresh { .. }
            | SlSessionEvent::SimConsoleResponse { .. }
            | SlSessionEvent::RequiredVoiceVersion(_)
            | SlSessionEvent::OpenRegionInfo(_)
            | SlSessionEvent::MarketplaceMerchantStatus(_)
            | SlSessionEvent::MarketplaceListings(_)
            | SlSessionEvent::MarketplaceListing(_)
            | SlSessionEvent::MarketplaceListingCreated(_)
            | SlSessionEvent::MarketplaceListingUpdated(_)
            | SlSessionEvent::MarketplaceInventoryAssociated(_)
            | SlSessionEvent::MarketplaceListingDeleted(_)
            | SlSessionEvent::MarketplaceListingGone(_)
            | SlSessionEvent::EconomyHelper(_)
            | SlSessionEvent::MarketplaceError { .. }
            | SlSessionEvent::ChatSessions(_)
            | SlSessionEvent::ChatHistoryPage { .. }
            | SlSessionEvent::NearbyChatHistoryPage { .. }
            | SlSessionEvent::SessionServerHistory { .. }
            | SlSessionEvent::FriendsSnapshot(_)
            | SlSessionEvent::InventoryFolderPage { .. }
            | SlSessionEvent::InventoryRoots { .. }
            | SlSessionEvent::InventoryFolders(_)
            | SlSessionEvent::Ping { .. }
            | SlSessionEvent::LandStatReply { .. } => {}
        }
    }
}

/// Requests a clean logout once the hold period has elapsed.
fn maybe_logout(mut hold: ResMut<HoldState>, mut commands: MessageWriter<SlCommand>) {
    if hold.requested {
        return;
    }
    if let Some(deadline) = hold.logout_at
        && Instant::now() >= deadline
    {
        info!("hold elapsed; requesting logout");
        commands.write(SlCommand(Command::Logout));
        hold.requested = true;
    }
}
