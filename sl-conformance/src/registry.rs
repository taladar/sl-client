//! The [`GridTest`] trait and the curated registry of conformance tests.
//!
//! A test names itself, declares the grids it is meaningful on and how many
//! avatars it needs, and exposes an async body that drives a [`TestContext`].
//! The runner looks tests up by name; there is deliberately no facility to run
//! them all at once.

use std::time::Duration;

use crate::context::TestContext;
pub use crate::context::TestFailure;
use crate::grid::Grid;
use crate::isolate::DEFAULT_CASE_TIMEOUT;

/// The boxed future returned by a test body.
pub type TestFuture<'a> =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), TestFailure>> + Send + 'a>>;

/// One conformance test: a named, grid-scoped feature exercise.
pub trait GridTest: Send + Sync {
    /// The stable kebab-case identifier; also the record file stem.
    fn name(&self) -> &'static str;

    /// A one-line human description, shown by `list`.
    fn description(&self) -> &'static str;

    /// The grids on which this test is meaningful.
    ///
    /// The fake grid is two of them — [`Grid::FakeSl`] and
    /// [`Grid::FakeOpensim`] — because it can be either live grid where the two
    /// disagree. A case that runs offline names **both**, so each flavour is
    /// held to the live grid it imitates; the few meaningful on one flavour
    /// only are listed, with the reason, in
    /// [`SINGLE_FLAVOUR`](crate::fake::SINGLE_FLAVOUR).
    fn grids(&self) -> &'static [Grid];

    /// How many distinct logged-in avatars the test needs (1, 2, or 3).
    fn accounts(&self) -> u8 {
        1
    }

    /// How many avatars the test needs on `grid`: [`accounts`](Self::accounts)
    /// unless a grid gives a second avatar nothing to do — a case whose
    /// second avatar owns the land, on a grid where we hold none.
    fn accounts_on(&self, _grid: Grid) -> u8 {
        self.accounts()
    }

    /// Whether the primary session should run with the inventory disk cache
    /// enabled (default `false`). The runner then supplies a cleared per-case
    /// cache directory so the case starts cold and can observe the cache being
    /// reused across a relogin (the `inventory-cache-skip` case).
    fn inventory_cache(&self) -> bool {
        false
    }

    /// Whether the primary session's circuits are probed from the first
    /// datagram on (default `false`): the only way a case sees a region's
    /// arrival burst datagram by datagram, since the burst is over before the
    /// case body could ask for it.
    fn probes_arrival(&self) -> bool {
        false
    }

    /// The `start` location every avatar of this test logs in at, as the wire
    /// string a grid expects (`"last"`, `"home"`, or `"uri:Region&x&y&z"`).
    ///
    /// Defaults to `"last"` (resume where the avatar logged out), which is right
    /// for almost every case. A case overrides it when it must be co-located
    /// with a fixed in-world resource — e.g. the Phase 8/9 object and scripting
    /// cases, whose rezzed OAR object lives in the OpenSim "Default Region", so
    /// they force a login there rather than trusting the avatar's last position.
    /// The `grid` is passed so an override can be OpenSim-specific (a named
    /// OpenSim region is meaningless on Second Life, where `"last"` is kept).
    fn start_location(&self, _grid: Grid) -> &'static str {
        "last"
    }

    /// Whether this case rezzes objects, and so must log in where building is
    /// allowed.
    ///
    /// When it does and the grid's fixtures name a
    /// [`build_location`](crate::fixtures::Fixtures::build_location), the runner
    /// logs in there instead of [`start_location`](Self::start_location): on
    /// Second Life the last location is often land that refuses a rez. Defaults
    /// to `false`.
    fn rezzes_objects(&self) -> bool {
        false
    }

    /// Whether the case runs a selection of the LSL probe corpus, which the
    /// runner's `--probe` narrows ([`TestContext::probe_selection`]). The
    /// runner refuses `--probe` for any other case. Defaults to `false`.
    fn selects_probes(&self) -> bool {
        false
    }

    /// Whether the runner keeps the credentials' `estate-owner` avatar on
    /// call for the case ([`TestContext::estate`]): logged in only when the
    /// case asks, for what only an estate manager may do (a region restart),
    /// so that it does not stand in the region for the rest. The runner
    /// keeps none when the credentials name none. Defaults to `false`.
    fn estate_on_call(&self) -> bool {
        false
    }

    /// Who holds which rights on a fake grid this case runs on: which account
    /// owns the estate, which is a grid god, and whether the estate owner
    /// holds the start region's land. A live run takes the accounts the
    /// operator names instead. Defaults to
    /// [`Roles::STANDARD`](crate::fake::Roles::STANDARD).
    fn fake_roles(&self) -> crate::fake::Roles {
        crate::fake::Roles::STANDARD
    }

    /// How long a fake grid this case runs on lets a client go silent before
    /// it drops the circuit, or `None` for the imitated grid's own measured
    /// timeout (100 s on Second Life, 60 s on OpenSim).
    ///
    /// For a case that makes a client vanish to see what the others are told,
    /// where the timeout is only the wait before it: a shorter one runs the
    /// same leg in seconds. A case that measures the timeout itself keeps the
    /// default. Defaults to `None`.
    fn fake_inactivity_timeout(&self) -> Option<std::time::Duration> {
        None
    }

    /// The overall wall-clock budget the runner gives this case's body before
    /// cancelling it as hung ([`crate::isolate::run_isolated`]).
    ///
    /// Defaults to [`DEFAULT_CASE_TIMEOUT`], which is far above any case's own
    /// internal waits: this is a backstop against a body that loops forever
    /// waiting for a reply that never comes, not a performance assertion. A case
    /// that legitimately runs longer (a large upload, say) raises it; the
    /// operator can override either with `--timeout`.
    fn timeout(&self) -> Duration {
        DEFAULT_CASE_TIMEOUT
    }

    /// Run the exercise against the (already logged-in) context.
    fn run<'a>(&'a self, ctx: &'a mut TestContext) -> TestFuture<'a>;
}

/// The curated set of conformance tests, in display order.
#[must_use]
pub fn registry() -> Vec<Box<dyn GridTest>> {
    vec![
        Box::new(crate::cases::login_handshake::LoginHandshake),
        Box::new(crate::cases::login_options::LoginOptions),
        Box::new(crate::cases::login_refusals::LoginRefusals),
        Box::new(crate::cases::login_buddy_list::LoginBuddyList),
        Box::new(crate::cases::inventory_fetch::InventoryFetch),
        Box::new(crate::cases::inventory_mutations::InventoryMutations),
        Box::new(crate::cases::inventory_offers::InventoryOffers),
        Box::new(crate::cases::inventory_tree_crawl::InventoryTreeCrawl),
        Box::new(crate::cases::library_tree_fetch::LibraryTreeFetch),
        Box::new(crate::cases::inventory_item_ops::InventoryItemOps),
        Box::new(crate::cases::inventory_item_fetch::InventoryItemFetch),
        Box::new(crate::cases::inventory_cache_skip::InventoryCacheSkip),
        Box::new(crate::cases::give_inventory::GiveInventory),
        Box::new(crate::cases::ais3_folder_lifecycle::Ais3FolderLifecycle),
        Box::new(crate::cases::asset_decode::AssetDecode),
        Box::new(crate::cases::avatar_properties::AvatarProperties),
        Box::new(crate::cases::avatar_notes::AvatarNotes),
        Box::new(crate::cases::avatar_picker::AvatarPicker),
        Box::new(crate::cases::dir_find_people_groups_events::DirFindPeopleGroupsEvents),
        Box::new(crate::cases::dir_places_land_classified::DirPlacesLandClassified),
        Box::new(crate::cases::event_info::EventInfo),
        Box::new(crate::cases::experience_admin_contributor::ExperienceAdminContributor),
        Box::new(crate::cases::experience_info::ExperienceInfo),
        Box::new(crate::cases::experience_permissions::ExperiencePermissions),
        Box::new(crate::cases::profile_edit_roundtrip::ProfileEditRoundtrip),
        Box::new(crate::cases::picks_classifieds::PicksClassifieds),
        Box::new(crate::cases::display_names::DisplayNames),
        Box::new(crate::cases::profiles::Profiles),
        Box::new(crate::cases::search_directory::SearchDirectory),
        Box::new(crate::cases::region_info::RegionInfo),
        Box::new(crate::cases::logout_clean::LogoutClean),
        Box::new(crate::cases::logout_seated::LogoutSeated),
        Box::new(crate::cases::sit_stand::SitStand),
        Box::new(crate::cases::avatar_presence::AvatarPresence),
        Box::new(crate::cases::keepalive_ping::KeepalivePing),
        Box::new(crate::cases::throttle_set::ThrottleSet),
        Box::new(crate::cases::circuit_unacked_resend::CircuitUnackedResend),
        Box::new(crate::cases::circuit_silence::CircuitSilence),
        Box::new(crate::cases::region_arrival::RegionArrival),
        Box::new(crate::cases::draw_distance::DrawDistance),
        Box::new(crate::cases::chat_self_echo::ChatSelfEcho),
        Box::new(crate::cases::chat_hear_other::ChatHearOther),
        Box::new(crate::cases::chat_whisper_shout_range::ChatWhisperShoutRange),
        Box::new(crate::cases::typing_indicator::TypingIndicator),
        Box::new(crate::cases::local_chat::LocalChat),
        Box::new(crate::cases::chat_border::ChatBorder),
        Box::new(crate::cases::instant_messages::InstantMessages),
        Box::new(crate::cases::im_1to1::Im1to1),
        Box::new(crate::cases::im_typing::ImTyping),
        Box::new(crate::cases::group_session_message::GroupSessionMessage),
        Box::new(crate::cases::group_accounting::GroupAccounting),
        Box::new(crate::cases::group_create_activate::GroupCreateActivate),
        Box::new(crate::cases::group_join_leave::GroupJoinLeave),
        Box::new(crate::cases::group_notice::GroupNotice),
        Box::new(crate::cases::group_roster::GroupRoster),
        Box::new(crate::cases::group_admin::GroupAdmin),
        Box::new(crate::cases::chat_invite_accept_decline::ChatInviteAcceptDecline),
        Box::new(crate::cases::session_mark_read::SessionMarkRead),
        Box::new(crate::cases::offline_msg_fetch::OfflineMsgFetch),
        Box::new(crate::cases::friends_presence::FriendsPresence),
        Box::new(crate::cases::groups::Groups),
        Box::new(crate::cases::group_chat::GroupChat),
        Box::new(crate::cases::friendship_offer_accept::FriendshipOfferAccept),
        Box::new(crate::cases::friendship_terminate::FriendshipTerminate),
        Box::new(crate::cases::presence_online_offline::PresenceOnlineOffline),
        Box::new(crate::cases::grant_user_rights::GrantUserRights),
        Box::new(crate::cases::calling_card::CallingCard),
        Box::new(crate::cases::mute_list::MuteList),
        Box::new(crate::cases::object_update_decode::ObjectUpdateDecode),
        Box::new(crate::cases::object_handshake_flags::ObjectHandshakeFlags),
        Box::new(crate::cases::object_properties::ObjectProperties),
        Box::new(crate::cases::object_select_scene::ObjectSelectScene),
        Box::new(crate::cases::object_rez_derez::ObjectRezDerez),
        Box::new(crate::cases::object_rez_land::ObjectRezLand),
        Box::new(crate::cases::object_asset_format::ObjectAssetFormat),
        Box::new(crate::cases::object_touch_grab::ObjectTouchGrab),
        Box::new(crate::cases::effects_sounds::EffectsSounds),
        Box::new(crate::cases::object_media::ObjectMedia),
        Box::new(crate::cases::materials::Materials),
        Box::new(crate::cases::object_link_delink::ObjectLinkDelink),
        Box::new(crate::cases::object_link_stranger::ObjectLinkStranger),
        Box::new(crate::cases::object_edit::ObjectEdit),
        Box::new(crate::cases::object_edit_stranger::ObjectEditStranger),
        Box::new(crate::cases::parcel_edit::ParcelEdit),
        Box::new(crate::cases::parcel_crossing::ParcelCrossing),
        Box::new(crate::cases::parcel_edit_refused::ParcelEditRefused),
        Box::new(crate::cases::task_inventory::TaskInventory),
        Box::new(crate::cases::task_inventory_stranger::TaskInventoryStranger),
        Box::new(crate::cases::asset_round_trip::AssetRoundTrip),
        Box::new(crate::cases::script_dialog::ScriptDialog),
        Box::new(crate::cases::script_permissions::ScriptPermissionsCase),
        Box::new(crate::cases::script_running::ScriptRunning),
        Box::new(crate::cases::lsl_probes::LslProbes),
        Box::new(crate::cases::lsl_probes::XEngineProbes),
        Box::new(crate::cases::script_upload::ScriptUpload),
        Box::new(crate::cases::script_compile::ScriptCompile),
        Box::new(crate::cases::parcel_properties::ParcelProperties),
        Box::new(crate::cases::parcel_info_dwell::ParcelInfoDwell),
        Box::new(crate::cases::parcel_access_list::ParcelAccessList),
        Box::new(crate::cases::parcel_ban_enforcement::ParcelBanEnforcement),
        Box::new(crate::cases::parcel_privacy::ParcelPrivacy),
        Box::new(crate::cases::parcel_ban_line::ParcelBanLine),
        Box::new(crate::cases::ban_line_trigger::BanLineTrigger),
        Box::new(crate::cases::modify_land::ModifyLand),
        Box::new(crate::cases::parcel_divide_join::ParcelDivideJoin),
        Box::new(crate::cases::parcel_divide_join_refused::ParcelDivideJoinRefused),
        Box::new(crate::cases::parcel_object_owners::ParcelObjectOwners),
        Box::new(crate::cases::land_transactions::LandTransactions),
        Box::new(crate::cases::estate::Estate),
        Box::new(crate::cases::simulator_features::SimulatorFeaturesCase),
        Box::new(crate::cases::seed_capabilities::SeedCapabilities),
        Box::new(crate::cases::environment::Environment),
        Box::new(crate::cases::open_region_info::OpenRegionInfoCase),
        Box::new(crate::cases::marketplace_direct_delivery::MarketplaceDirectDelivery),
        Box::new(crate::cases::landmarks_home::LandmarksHome),
        Box::new(crate::cases::maturity_preference::MaturityPreference),
        Box::new(crate::cases::server_release_notes::ReleaseNotesCensus),
        Box::new(crate::cases::estate_info::EstateInfoCase),
        Box::new(crate::cases::estate_access::EstateAccess),
        Box::new(crate::cases::map_blocks_items::MapBlocksItems),
        Box::new(crate::cases::terrain_composition::TerrainComposition),
        Box::new(crate::cases::terrain_editing::TerrainEditing),
        Box::new(crate::cases::god_tools::GodTools),
        Box::new(crate::cases::money::Money),
        Box::new(crate::cases::animations::Animations),
        Box::new(crate::cases::appearance_baking::AppearanceBaking),
        Box::new(crate::cases::attachments::Attachments),
        Box::new(crate::cases::outfits::Outfits),
        Box::new(crate::cases::avatar_render_info::AvatarRenderInfo),
        Box::new(crate::cases::terrain_raw_download::TerrainRawDownload),
        Box::new(crate::cases::terrain_raw_upload::TerrainRawUpload),
        Box::new(crate::cases::terrain_layerdata::TerrainLayerData),
        Box::new(crate::cases::teleport_local_phases::TeleportLocalPhases),
        Box::new(crate::cases::teleport_failed::TeleportFailed),
        Box::new(crate::cases::teleport_cross_region::TeleportCrossRegion),
        Box::new(crate::cases::teleport_cancel::TeleportCancel),
        Box::new(crate::cases::teleport_access_refused::TeleportAccessRefused),
        Box::new(crate::cases::teleport_offer_accept::TeleportOfferAccept),
        Box::new(crate::cases::teleport_offer_decline::TeleportOfferDecline),
        Box::new(crate::cases::teleport_request::TeleportRequest),
        Box::new(crate::cases::teleport_lure_unknown::TeleportLureUnknown),
        Box::new(crate::cases::teleport_lure_offline::TeleportLureOffline),
        Box::new(crate::cases::teleport_lure_rated::TeleportLureRated),
        Box::new(crate::cases::neighbour_child_circuits::NeighbourChildCircuits),
        Box::new(crate::cases::region_crossing::RegionCrossing),
        Box::new(crate::cases::region_entry_refused::RegionEntryRefused),
        Box::new(crate::cases::seated_crossing::SeatedCrossing),
        Box::new(crate::cases::seated_crossing::SeatedCornerCrossing),
        Box::new(crate::cases::agent_movement::AgentMovement),
        Box::new(crate::cases::texture_fetch_http::TextureFetchHttp),
        Box::new(crate::cases::mesh_fetch_http::MeshFetchHttp),
        Box::new(crate::cases::asset_fetch_http::AssetFetchHttp),
        Box::new(crate::cases::asset_http::AssetHttp),
        Box::new(crate::cases::asset_upload::AssetUpload),
        Box::new(crate::cases::upload_http::UploadHttp),
        Box::new(crate::cases::notecard_create_update::NotecardCreateUpdate),
        Box::new(crate::cases::notecards_gestures::NotecardsGestures),
        Box::new(crate::cases::asset_save::AssetSave),
        Box::new(crate::cases::baked_texture_upload::BakedTextureUpload),
        Box::new(crate::cases::server_appearance_bake::ServerAppearanceBake),
        Box::new(crate::cases::avatar_appearance_npc::AvatarAppearanceNpc),
        Box::new(crate::cases::wearables_request::WearablesRequest),
        Box::new(crate::cases::current_outfit_folder::CurrentOutfitFolder),
        Box::new(crate::cases::set_appearance::SetAppearance),
        Box::new(crate::cases::attach_detach::AttachDetach),
        Box::new(crate::cases::animation_play_stop::AnimationPlayStop),
        Box::new(crate::cases::gestures::Gestures),
        Box::new(crate::cases::economy_data::EconomyDataCase),
        Box::new(crate::cases::money_balance::MoneyBalanceCase),
        Box::new(crate::cases::money_transfer::MoneyTransfer),
        Box::new(crate::cases::server_error::ServerErrorCase),
        Box::new(crate::cases::kick_user::KickUser),
        Box::new(crate::cases::agent_alert::AgentAlert),
    ]
}

/// Find a registered test by name.
#[must_use]
pub fn find(name: &str) -> Option<Box<dyn GridTest>> {
    registry().into_iter().find(|test| test.name() == name)
}

#[cfg(test)]
mod tests {
    use super::{find, registry};
    use pretty_assertions::assert_eq;

    /// Every registered test has a unique name and at least one grid.
    #[test]
    fn registry_is_well_formed() {
        let tests = registry();
        let mut names: Vec<&str> = tests.iter().map(|test| test.name()).collect();
        names.sort_unstable();
        let unique = {
            let mut copy = names.clone();
            copy.dedup();
            copy.len()
        };
        assert_eq!(unique, names.len(), "test names must be unique");
        for test in &tests {
            assert!(
                !test.grids().is_empty(),
                "{} must apply to at least one grid",
                test.name()
            );
        }
        assert!(find("inventory-fetch").is_some());
        assert!(find("does-not-exist").is_none());
    }
}
