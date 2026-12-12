#![doc = include_str!("../README.md")]

pub mod accounts;
pub mod agent_requests;
pub mod animations;
mod arrival_preferences;
pub mod assets;
pub mod attachments;
mod bake_service;
pub mod bakes;
pub mod benefits;
mod caps_endpoint;
mod changes;
pub mod chat;
pub mod chat_sessions;
pub mod client_run;
pub mod crossing;
pub mod directory;
mod driver;
mod economy_endpoint;
pub mod economy_policy;
pub mod error;
pub mod estate;
mod estate_actions;
pub mod experiences;
pub mod fixtures;
pub mod gifts;
pub mod god_powers;
mod god_tools;
mod grabs;
pub mod groups;
pub mod heartbeat;
mod http_answer;
mod http_service;
pub mod imitates;
pub mod interest;
pub mod inventory;
mod keyframes;
mod land_sales;
mod land_shapes;
mod link_sets;
mod login_endpoint;
pub mod login_sections;
mod map_tiles;
pub mod marker;
pub mod messages;
pub mod money;
pub mod movement;
pub mod mutes;
pub mod neighbours;
mod notecards;
mod object_crossing;
mod object_edits;
mod object_materials;
mod object_media;
mod object_rights;
pub mod parcel_access;
mod parcel_edits;
pub mod physics;
pub(crate) mod prim_state;
pub mod profiles;
mod region_edits;
pub mod relays;
mod render_info;
mod returns;
pub mod runtime;
pub mod scenario;
pub mod scene_store;
pub mod script_compile;
pub mod script_http;
mod script_physics;
pub mod script_syntax;
pub mod scripted_avatars;
pub mod scripts;
mod seating;
pub mod social;
mod task_contents;
pub mod telehubs;
mod teleport;
mod temporary;
mod terraform;
pub mod terrain;
pub mod time;
pub mod timeline;
pub mod touches;
pub mod udp_assets;
pub mod updates;
mod uploads;
mod vehicles;
pub mod voice;
pub mod world;
mod world_map;

pub use accounts::AccountConfig;
pub use agent_requests::{AgentPolicy, WearablesReply};
pub use assets::ObjectAssetPolicy;
pub use bakes::{BakePolicy, REGION_PROTOCOL_BAKES_ON_MESH, REGION_PROTOCOL_SERVER_BAKES};
pub use benefits::{DEFAULT_PACKAGE, second_life_packages};
pub use chat_sessions::{ChatPolicy, HistoryReads, SessionLines, StartRoster};
pub use client_run::{RunningClient, run_client};
pub use crossing::CROSSING_ARRIVAL_TIMEOUT;
pub use directory::{
    CapPicker, DirectoryListings, DirectoryPolicy, GroupSearch, ListedEvent, ListedGroup,
    ListedParcel, ListedRegion, ListedResident, PeopleSearch, UdpPicker,
};
pub use economy_policy::{
    EconomyConfig, EconomyEvent, LandHelper, open_sim_prices, second_life_prices,
};
pub use error::Error;
pub use estate::EstateFixture;
pub use fixtures::{
    CatalogueEntry, FaceStyle, Landmark, NamedScenario, NpcAppearance, NpcBake, NpcFixture,
    PrimFixture, RegionFixture, SculptKind, catalogue, linkset,
};
pub use gifts::{AwayGift, GiftAnnouncement, GiftAnswers, GiftPolicy, OfferId};
pub use groups::{GroupConfig, GroupsPolicy, InvitationForm, StockRoles};
pub use heartbeat::{DEFAULT_STEP, HeartbeatConfig, HeartbeatMode, Tick, TickStats};
pub use imitates::{
    AbsentTile, ChildSale, ContentsAudience, ContentsPolicy, CopiedSerial, DerezKill, DotName,
    EditEcho, EditPolicy, EmptyCells, EnvironmentChangeReply, EstatePolicy, GroupObjectTrash,
    HomeNotice, HomeNotices, HomePolicy, ImitatedGrid, JoinCount, LandAdminRefusal, LandOrigin,
    LandmarkBody, LastOwner, LinkPolicy, LoginFields, LoginRefusals, LogoutReply, MapLayerAnswer,
    MapPolicy, MaskRules, NameMatch, Newcomers, NoBuildAlert, OPENSIM_ALL_PERMISSIONS,
    OPENSIM_FOLDED_BITS, OPENSIM_MAX_AGENT_GROUPS, ObjectDelete, OutOfWorld, ParcelPolicy,
    Placement, PlainSeat, PrimResent, Promoted, PropertiesPolicy, RayAtNothing, RecordTextures,
    RegionCapacity, RemovedItem, RestartNoticeForm, RestartRecall, RestoreToWorld, ReturnNotice,
    ReturnNotices, RezPolicy, RootRecord, SECOND_LIFE_PLAIN_REACH_M, SELECTED_PARCEL_SEQUENCE_ID,
    SIT_TARGET_RAISE_M, SaveTold, ScriptStart, SecondLogin, SentOrder, SitPolicy, SitRefusal,
    StockDay, StoppedScript, StoredText, Sweeps, TakenItemMasks, TelehubItems, TerrainPolicy,
    TrashFolder, WindStart,
};
pub use inventory::{
    InventoryAnnouncement, LegacyUdpInventory, UploadAnnouncement, UploadAnnouncements,
};
pub use map_tiles::{BLANK_TILE_JPEG, STOCK_TILE_JPEG};
pub use marker::{
    MARKER_METHOD, NEIGHBOUR_MARKER_PREFIX, marker, marker_name, neighbour_marker,
    neighbour_marker_region,
};
pub use messages::{AwayAutoResponse, ImPolicy, Lures, Statement};
pub use movement::{MovementPolicy, Posture, UpdateCadence};
pub use mutes::{MuteKeying, MutesPolicy};
pub use neighbours::NeighbourPolicy;
pub use prim_state::{path_profile_faces, path_profile_textures};
pub use profiles::{
    ClassifiedRecord, ListingPrice, MemberSince, PickPlace, ProfileSeed, ProfilesPolicy,
};
pub use relays::{
    EffectsSent, EffectsVetting, OPENSIM_GAZE_RANGE_M, OPENSIM_SOUND_RANGE_M, RelayPolicy,
};
pub use runtime::{
    CrossingNotice, FakeAgent, FakeGrid, FakeGridBuilder, GridIdentity, LoginNotice, RegionConfig,
    RiddenCrossing, TeleportNotice,
};
pub use scenario::{HeldObject, Scenario, SimEventHook, SimHook};
pub use script_compile::{
    CompileOutcome, CompilePolicy, FailedScript, ScriptCompiler, TaskNewAsset, compile_source,
};
pub use script_syntax::{LslSyntaxDocument, LslSyntaxPolicy};
pub use scripted_avatars::{
    AnswerPolicy, AvatarAction, AvatarStep, DialogAnswer, DialogChoice, HeardLine, PaymentAnswer,
    PermissionAnswer, Progress, ScriptedAvatar, ScriptedAvatarHandle, Target, Telling, Transcript,
};
pub use scripts::{REGION_SOURCE, RegionScripts, ScriptFault, StubbedCall};
pub use telehubs::{SpawnPoint, Telehub};
pub use teleport::TELEPORT_ARRIVAL_TIMEOUT;
pub use terrain::{Heightfield, TerrainFixture};
pub use time::{Now, SEEDED_EPOCH_SECONDS, WallClock, system_clock, tokio_clock};
pub use timeline::{
    Action, At, EventPredicate, ObjectEdit, ParcelEdit, RegionEdit, Step, Timeline,
};
pub use udp_assets::{UdpAssetFixtures, flat_terrain_raw};
pub use uploads::UpdateCompletionItem;
pub use voice::VoiceBackend;
pub use world::{
    AVATAR_CENTRE_ABOVE_GROUND_M, AvatarIdentity, ParcelAccessLists, ParcelListing, RegionChange,
    RegionUpdate, RegionWorld, SceneFixtures, TaskInventory, avatar_prim, box_prim,
    default_object_properties, prim_from_shape, rect_parcel, region_limits, region_wide_parcel,
};
