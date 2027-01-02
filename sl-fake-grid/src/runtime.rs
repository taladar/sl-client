//! The grid orchestrator: the builder, the running [`FakeGrid`], and the
//! per-login session bring-up shared by the HTTP endpoints.

use std::collections::{BTreeMap, HashMap};
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use bytes::Bytes;
use sl_proto::{
    ArrivalPlacement, EnvironmentSettings, Maturity, OpenSimExtras, ProductType, RegionHandle,
    RegionIdentity, RegionLocalObjectId, SimSession, SimulatorFeatures, Uuid,
    install_preset_day_cycle, region_name_from_wire,
};
use sl_types::key::{AgentKey, ObjectKey};
use sl_types::lsl::Vector;
use sl_types::map::RegionCoordinates;
use sl_wire::{
    GridInfo, KEY_ECONOMY, KEY_GRIDNAME, KEY_GRIDNICK, KEY_LOGIN, KEY_MESSAGE, KEY_PLATFORM,
    LoginGates, LoginSuccess, MapTileRef, SkeletonFolder,
};
use tokio::net::{TcpListener, UdpSocket};
use tokio::sync::{Mutex, broadcast, watch};

use crate::accounts::{Account, AccountConfig};
use crate::assets::{GridAssets, ObjectAssetPolicy};
use crate::bakes::BakePolicy;
use crate::driver::{SharedSim, SimState, new_shared_sim, run_timer, run_udp_pump};
use crate::economy_policy::{EconomyConfig, EconomyEvent};
use crate::error::Error;
use crate::heartbeat::{HeartbeatConfig, Tick};
use crate::imitates::ImitatedGrid;
use crate::inventory::{InventoryAnnouncement, LegacyUdpInventory, UploadAnnouncements};
use crate::map_tiles::MapTileStore;
use crate::neighbours::NeighbourPolicy;
use crate::scenario::Scenario;
use crate::script_syntax::LslSyntaxPolicy;
use crate::terrain::TerrainFixture;
use crate::time::{Now, system_clock};
use crate::uploads::UpdateCompletionItem;
use crate::voice::VoiceBackend;
use crate::world::AVATAR_CENTRE_ABOVE_GROUND_M;

/// How the grid describes itself in `get_grid_info` and the login message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GridIdentity {
    /// The human-readable grid name (`gridname`).
    pub name: String,
    /// The short nickname (`gridnick`).
    pub nick: String,
    /// The message of the day (`message`, also the login response message).
    pub message: String,
    /// The platform name (`platform`); `OpenSim` makes Firestorm's grid
    /// manager treat the grid as an OpenSim one.
    pub platform: String,
}

impl Default for GridIdentity {
    /// "Fake Grid" / `fakegrid`, platform `OpenSim`.
    fn default() -> Self {
        Self {
            name: "Fake Grid".to_owned(),
            nick: "fakegrid".to_owned(),
            message: "Welcome to the fake grid".to_owned(),
            platform: "OpenSim".to_owned(),
        }
    }
}

/// What the simulator reports as its channel/version in
/// `AgentMovementComplete` — the string a viewer shows as the region's server
/// build. The fake grid names itself (and its version) so a capture taken
/// against it is never mistaken for one taken against a real simulator.
pub(crate) const SERVER_CHANNEL_VERSION: &str = concat!("sl-fake-grid ", env!("CARGO_PKG_VERSION"));

/// One region a [`FakeGridBuilder`] defines.
#[derive(Debug, Clone)]
pub struct RegionConfig {
    /// The region name (shown in the viewer, matched by
    /// [`AccountConfig::start_region`](crate::AccountConfig)).
    pub name: String,
    /// The region's grid X index (metres are `grid_x * 256`).
    pub grid_x: u32,
    /// The region's grid Y index.
    pub grid_y: u32,
    /// A fixed region id, or `None` to mint one when the grid starts.
    pub region_id: Option<Uuid>,
    /// The region's maturity rating.
    pub maturity: Maturity,
    /// The region's water height, in metres.
    pub water_height: f32,
    /// The region's ground: the heights streamed as `LayerData` on arrival
    /// and served as the estate RAW download, the wind and cloud fields, and
    /// the detail-texture composition the `RegionHandshake` carries.
    pub terrain: TerrainFixture,
    /// Environment settings (day cycle, day length, sky-track altitudes) the
    /// `ExtEnvironment` capability serves for the region, or `None` for the
    /// session's stock four-hour day. The `parcel_id` says what they apply to
    /// (`-1` = the whole region).
    pub environment: Option<EnvironmentSettings>,
    /// A scenario overriding the grid-wide one for this region.
    pub scenario: Option<Scenario>,
    /// Which other regions this one announces to a newly rooted agent, so the
    /// client opens a child circuit to each and can walk over the border into
    /// them ([`crate::neighbours`]).
    pub neighbours: NeighbourPolicy,
    /// Capabilities this region does not grant (`sl_proto::CAP_*` names), as a
    /// simulator too old for a feature leaves it out of the seed reply — the
    /// only way a viewer learns a region cannot do something. Empty: every
    /// capability the session serves.
    pub withheld_caps: Vec<String>,
    /// The channel and version the region's simulator reports in
    /// `AgentMovementComplete` (the About window's simulator line), or `None`
    /// for the fake grid's own name and version. Two regions given two
    /// versions are how a test sees the line follow a teleport.
    pub simulator_version: Option<String>,
    /// Which product the region is — a Full Region, a Homestead or an
    /// Openspace. On a grid that has products it decides what the region holds
    /// ([`ImitatedGrid::region_capacity`]).
    pub product: ProductType,
    /// What the region holds, when it is not its product's usual: Second
    /// Life's Full Regions share one product name over a range of land impact
    /// and agent limits. `None` for the product's own on the imitated grid.
    pub capacity: Option<crate::imitates::RegionCapacity>,
    /// How the region's clock ticks ([`crate::heartbeat`]): every
    /// [`DEFAULT_STEP`](crate::heartbeat::DEFAULT_STEP) by itself unless a test
    /// asks for a coarser clock, a finer one, or one it steps by hand.
    pub heartbeat: HeartbeatConfig,
    /// The region's `[OSSL]` settings — which of OpenSim's own functions a
    /// script may call, and who — or [`None`] for the stock
    /// `osslDefaultEnable.ini` the local OpenSim runs. Read by the OpenSim
    /// flavour's engine; Second Life compiles none of the functions.
    pub ossl: Option<sl_lsl_runtime::vm::ossl::Settings>,
    /// The avatars the grid logs in to this region itself and drives from a
    /// script of their own ([`crate::scripted_avatars`]): the second party a
    /// script that asks an avatar something needs. Their accounts are
    /// registered when the grid starts, starting here; none by default.
    pub scripted_avatars: Vec<crate::scripted_avatars::ScriptedAvatar>,
    /// How long a minute is to the region's objects (`crate::returns`): a
    /// temporary object's life, the unit of a parcel's auto-return time and
    /// the scale of OpenSim's sweeps, all sixty seconds on a live grid. A
    /// test shortens it, since a minute is too long for `cargo test`.
    pub object_minute: Duration,
}

impl RegionConfig {
    /// Make sure a day *position* can select a sky in this region, installing
    /// the four legacy WindLight presets over its sky schedule when it cannot,
    /// and say whether that was necessary.
    ///
    /// A region's stock environment is deliberately **one keyframe**
    /// ([`EnvironmentSettings::default_region`]): a cycle with one frame does
    /// not move with the region clock, which is what makes two captures minutes
    /// apart comparable. The price is that "photograph this scene at dusk" has
    /// no answer here — every position renders the same sky — so a run that
    /// wants to choose a sun has to be given a cycle that holds one, and this is
    /// where it is given.
    ///
    /// Done on the **grid** rather than in a viewer on purpose. Either viewer
    /// could synthesise a cycle of its own when the region's cannot be sampled,
    /// and then the two would be photographing two different skies while
    /// agreeing that they had honoured the same request — which is the one
    /// failure a cross-check must not be able to produce. A region that serves
    /// the schedule serves it to both of them.
    ///
    /// A scene that already carries a samplable cycle is left exactly as it is:
    /// its author chose those frames.
    pub fn ensure_day_cycle_can_be_sampled(&mut self) -> bool {
        let environment = self
            .environment
            .get_or_insert_with(EnvironmentSettings::default_region);
        if environment.day_position_moves_the_sky(0.0) {
            return false;
        }
        install_preset_day_cycle(environment);
        true
    }
}

impl Default for RegionConfig {
    /// A general-rated 256 m region called "Fake Region" at grid
    /// `(1000, 1000)` with the stock water height and the stock ground
    /// ([`TerrainFixture::default`]: flat at
    /// [`STOCK_TERRAIN_HEIGHT_M`](crate::scenario::STOCK_TERRAIN_HEIGHT_M)).
    fn default() -> Self {
        Self {
            name: "Fake Region".to_owned(),
            grid_x: 1000,
            grid_y: 1000,
            region_id: None,
            maturity: Maturity::Pg,
            water_height: 20.0,
            terrain: TerrainFixture::default(),
            environment: None,
            scenario: None,
            neighbours: NeighbourPolicy::default(),
            withheld_caps: Vec::new(),
            simulator_version: None,
            product: ProductType::FullRegion,
            capacity: None,
            heartbeat: HeartbeatConfig::default(),
            ossl: None,
            scripted_avatars: Vec::new(),
            object_minute: Duration::from_secs(60),
        }
    }
}

/// What a session was opened as, which decides what its circuit is handed the
/// moment it opens.
///
/// A [`Root`](Self::Root) session waits for the client's
/// `CompleteAgentMovement` and then pushes the full arrival burst — the agent's
/// own avatar first of all. A [`Child`](Self::Child) session was announced as a
/// neighbour: it streams the region's scene as soon as the circuit is open, and
/// rezzes no avatar at all, because the agent is standing next door.
///
/// This is how the session *started*, not where the agent is now: a child
/// promoted by a crossing pushes the arrival burst on its `AgentArrived` like
/// any other root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SessionRole {
    /// The agent's own circuit: the login region, or a teleport / crossing
    /// destination it is about to be rooted in.
    Root,
    /// A neighbouring region announced to the client, streaming its scene to a
    /// child agent.
    Child,
}

/// A registered region after the grid started: its config, minted id,
/// effective scenario, and the one world its sessions share.
pub(crate) struct RegionEntry {
    /// The builder-supplied region data.
    pub(crate) config: RegionConfig,
    /// The region id (fixed or minted once at start).
    pub(crate) region_id: Uuid,
    /// The scenario sessions in this region are seeded with.
    scenario: Scenario,
    /// The region's live world: the scenario's [`SceneFixtures`] behind one
    /// lock, shared by every session here rather than cloned into each.
    ///
    /// This is what makes a rez or a take a change to the *region*: the
    /// scenario states what the region starts as, and this is what it has
    /// become. Two grids never share one, and neither do two regions.
    ///
    /// [`SceneFixtures`]: crate::world::SceneFixtures
    pub(crate) world: crate::world::RegionWorld,
    /// Publishes every change a session makes to [`world`](Self::world), so
    /// the region's *other* sessions can stream it to their viewers.
    pub(crate) changes: broadcast::Sender<crate::world::RegionUpdate>,
    /// The region's own clock and the loop that ticks it
    /// ([`crate::heartbeat`]).
    pub(crate) heartbeat: crate::heartbeat::Heartbeat,
}

impl RegionEntry {
    /// The region handle derived from the grid coordinates.
    pub(crate) const fn handle(&self) -> RegionHandle {
        RegionHandle::from_grid(self.config.grid_x, self.config.grid_y)
    }

    /// The identity of the region as `core` runs it, for what a script reads
    /// of it.
    pub(crate) fn script_identity(&self, core: &GridCore) -> RegionIdentity {
        self.identity(
            core.estate_owner,
            core.region_protocols,
            &core.arrival_policy,
        )
    }

    /// Builds the identity the automatic `RegionHandshake` carries.
    ///
    /// `estate_owner` is the grid's own ([`GridCore::estate_owner`]): a region
    /// is owned by whoever holds its estate, and a region owned by nobody is
    /// one whose About Land and Region/Estate floaters both name "(nobody)".
    /// `region_protocols` is the grid's own too
    /// ([`GridCore::region_protocols`]): what a region claims to speak is a
    /// property of the grid running it, not of the patch of land.
    fn identity(
        &self,
        estate_owner: AgentKey,
        region_protocols: u64,
        arrival: &crate::imitates::ArrivalPolicy,
    ) -> RegionIdentity {
        let handle = self.handle();
        RegionIdentity {
            sim_name: region_name_from_wire("fake-grid", &self.config.name)
                .ok()
                .flatten(),
            region_id: self.region_id,
            region_handle: handle,
            grid_coordinates: sl_types::map::GridCoordinates::new(
                self.config.grid_x,
                self.config.grid_y,
            ),
            region_flags: sl_proto::RegionFlags::from_legacy(crate::imitates::STOCK_REGION_FLAGS),
            region_flags_extended: Some(sl_proto::RegionFlags::from_legacy(
                crate::imitates::STOCK_REGION_FLAGS,
            )),
            region_protocols,
            maturity: self.config.maturity,
            product: self.config.product,
            // The name is what a viewer classifies the product from. A region
            // configured as a Homestead or an Openspace says so on either
            // flavour; the stock Full Region takes the imitated grid's own
            // words, which on OpenSim are none at all.
            product_sku: match self.config.product {
                ProductType::Homestead | ProductType::Openspace => "",
                _ => arrival.product_sku,
            }
            .to_owned(),
            product_name: match self.config.product {
                ProductType::Homestead => "Estate / Homestead",
                ProductType::Openspace => "Estate / Openspace",
                _ => arrival.product_name,
            }
            .to_owned(),
            colo_name: arrival.colo_name.to_owned(),
            cpu_class_id: arrival.cpu_class_id,
            cpu_ratio: 1,
            sim_owner: estate_owner.uuid(),
            // Per session, not per region: set by the caller from the account's
            // own estate power.
            is_estate_manager: false,
            water_height: self.config.water_height,
            billable_factor: arrival.billable_factor,
            terrain: self.config.terrain.composition,
        }
    }
}

/// The identity a login mints once and every circuit of that login shares:
/// the client opens each circuit (the login region, a teleport destination)
/// with the same `UseCircuitCode` triple, and the legacy asset upload path
/// derives asset ids from the secure session id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SessionIds {
    /// The session id the client echoes in every message.
    pub(crate) session_id: Uuid,
    /// The secure session id (asset-upload entropy).
    pub(crate) secure_session_id: Uuid,
    /// The circuit code.
    pub(crate) circuit_code: sl_wire::CircuitCode,
}

impl SessionIds {
    /// Mints a fresh identity for a login.
    fn mint(minter: &IdMinter) -> Self {
        Self {
            session_id: minter.uuid(),
            secure_session_id: minter.uuid(),
            circuit_code: sl_wire::CircuitCode(minter.circuit_code()),
        }
    }
}

/// The grid's one source of minted identifiers — session ids, capability
/// tokens, circuit codes, defaulted agent and region ids.
///
/// By default it is as random as [`Uuid::new_v4`] ever was. Seeded
/// ([`FakeGridBuilder::deterministic`]), it is a xorshift stream instead, so
/// two grids built from the same seed mint the same identifiers in the same
/// order — which is what lets two runs of a scenario produce comparable
/// records. The minted uuids still carry the v4 version and variant bits, so
/// nothing downstream can tell them from random ones.
#[derive(Clone, Debug, Default)]
pub(crate) struct IdMinter {
    /// The xorshift state behind a lock, or `None` for OS randomness.
    seeded: Option<std::sync::Arc<std::sync::Mutex<u64>>>,
}

impl IdMinter {
    /// A deterministic minter: the same seed yields the same stream.
    pub(crate) fn seeded(seed: u64) -> Self {
        Self {
            // Zero is xorshift's fixed point; nudge it off.
            seeded: Some(std::sync::Arc::new(std::sync::Mutex::new(seed.max(1)))),
        }
    }

    /// The next 64 raw bits of the stream.
    fn next_bits(&self) -> Option<u64> {
        let state = self.seeded.as_ref()?;
        let mut guard = state.lock().ok()?;
        // Marsaglia xorshift64.
        let mut x = *guard;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *guard = x;
        drop(guard);
        Some(x)
    }

    /// The next uuid: seeded stream bits shaped as a v4, or a real v4.
    pub(crate) fn uuid(&self) -> Uuid {
        match (self.next_bits(), self.next_bits()) {
            (Some(high), Some(low)) => {
                let raw = (u128::from(high) << 64) | u128::from(low);
                let versioned =
                    (raw & !(0xf000 << 48) & !(0xc0 << 56)) | (0x4000 << 48) | (0x80 << 56);
                Uuid::from_u128(versioned)
            }
            _unseeded => Uuid::new_v4(),
        }
    }

    /// A non-zero circuit code.
    pub(crate) fn circuit_code(&self) -> u32 {
        let low = self.uuid().as_u128() & u128::from(u32::MAX);
        u32::try_from(low).unwrap_or(1).max(1)
    }
}

/// A record of one completed inter-region teleport, published on
/// [`FakeGrid::teleports`]: the agent now lives in session `to_seq`, and
/// session `from_seq` has been retired.
#[derive(Debug, Clone)]
pub struct TeleportNotice {
    /// The teleported agent.
    pub agent_id: AgentKey,
    /// The retired source session's sequence number.
    pub from_seq: u64,
    /// The destination session's sequence number.
    pub to_seq: u64,
    /// The destination region's name.
    pub region_name: String,
}

/// A record of one completed border crossing, published on
/// [`FakeGrid::crossings`]: the agent now lives in session `to_seq`, and
/// session `from_seq` — unlike a teleport's source — is **still open**, as the
/// child circuit of the region the avatar walked out of.
#[derive(Debug, Clone)]
pub struct CrossingNotice {
    /// The agent that crossed.
    pub agent_id: AgentKey,
    /// The session the agent was rooted in, now a child.
    pub from_seq: u64,
    /// The session the agent is now rooted in.
    pub to_seq: u64,
    /// The name of the region walked into.
    pub region_name: String,
}

/// A record of one successful login, published on
/// [`FakeGrid::logins`].
#[derive(Debug, Clone)]
pub struct LoginNotice {
    /// The sequence number identifying the new session.
    pub session_seq: u64,
    /// The logged-in agent.
    pub agent_id: AgentKey,
    /// The avatar's first name.
    pub first_name: String,
    /// The avatar's last name.
    pub last_name: String,
    /// The region logged into.
    pub region_name: String,
}

/// The shared core the HTTP endpoints and the public handle both hold.
pub(crate) struct GridCore {
    /// The registered accounts.
    pub(crate) accounts: Vec<Account>,
    /// The friendships between accounts and what is pending between them
    /// ([`crate::social`]).
    pub(crate) social: parking_lot::Mutex<crate::social::Social>,
    /// How friendship runs ([`ImitatedGrid::friends_policy`]).
    pub(crate) friends_policy: crate::social::FriendsPolicy,
    /// The lures the grid holds and what it counts of each sender
    /// ([`crate::messages`]).
    pub(crate) messages: parking_lot::Mutex<crate::messages::Messages>,
    /// How instant messages are passed on ([`ImitatedGrid::im_policy`]).
    pub(crate) im_policy: crate::messages::ImPolicy,
    /// The gifts held for avatars that were away ([`crate::gifts`]).
    pub(crate) gifts: parking_lot::Mutex<crate::gifts::Gifts>,
    /// How gifts are handed over ([`ImitatedGrid::gift_policy`]).
    pub(crate) gift_policy: crate::gifts::GiftPolicy,
    /// The groups and what is pending in them ([`crate::groups`]).
    pub(crate) groups: parking_lot::Mutex<crate::groups::GroupStore>,
    /// Each account's home, once it has set one
    /// ([`crate::agent_requests::Homes`]): shared with every session, which
    /// stores a Set-Home into it.
    pub(crate) homes: crate::agent_requests::Homes,
    /// Which regions each login session has arrived in
    /// ([`crate::arrival_preferences`]), shared with every session.
    pub(crate) arrivals: crate::arrival_preferences::ArrivalRecord,
    /// What every account wears as its last session left it, which a login
    /// puts back on ([`crate::attachments::WornOutfits`]).
    pub(crate) worn_outfits: crate::attachments::WornOutfits,
    /// Every account's inventory as its last session left it
    /// ([`crate::inventory::Inventories`]).
    pub(crate) inventories: crate::inventory::Inventories,
    /// Each account's active gestures ([`crate::notecards::ActiveGestures`]):
    /// shared with every session, which files its activations into it, and
    /// read at each login.
    pub(crate) active_gestures: crate::notecards::ActiveGestures,
    /// How groups run ([`ImitatedGrid::groups_policy`]).
    pub(crate) groups_policy: crate::groups::GroupsPolicy,
    /// The grid's group chats and conferences ([`crate::chat_sessions`]).
    pub(crate) chat_sessions: parking_lot::Mutex<crate::chat_sessions::ChatSessions>,
    /// Every avatar's profile, picks and classifieds ([`crate::profiles`]).
    pub(crate) profiles: parking_lot::Mutex<crate::profiles::ProfileStore>,
    /// How profiles run ([`ImitatedGrid::profiles_policy`]).
    pub(crate) profiles_policy: crate::profiles::ProfilesPolicy,
    /// Every avatar's mute list ([`crate::mutes`]).
    pub(crate) mutes: parking_lot::Mutex<crate::mutes::MuteStore>,
    /// How the mute list is kept and served ([`ImitatedGrid::mutes_policy`]).
    pub(crate) mutes_policy: crate::mutes::MutesPolicy,
    /// The rest of the grid a search index knows of ([`crate::directory`]).
    pub(crate) directory: crate::directory::DirectoryListings,
    /// How search is answered ([`ImitatedGrid::directory_policy`]).
    pub(crate) directory_policy: crate::directory::DirectoryPolicy,
    /// The agent every region reports as its owner: the first account
    /// registered with estate powers, or the nil key when no account has any.
    ///
    /// A grid whose regions are owned by nobody is one whose About Land and
    /// Region/Estate floaters both name "(nobody)", and whose estate replies
    /// disagree with the account actually issuing the commands — so the owner
    /// is an account rather than a placeholder wherever there is one to name.
    pub(crate) estate_owner: AgentKey,
    /// The registered regions (first entry = default start region).
    regions: Vec<RegionEntry>,
    /// The login policy gates applied to every account.
    pub(crate) gates: LoginGates,
    /// Whether a stale presence is waiting to be evicted: the next login that
    /// would otherwise succeed is refused as already-logged-in, and the
    /// refusal clears it (see
    /// [`FakeGridBuilder::stale_presence`](crate::FakeGridBuilder::stale_presence)).
    pub(crate) stale_presence: AtomicBool,
    /// Whether the login response is trimmed to the request's `options`.
    pub(crate) honor_options: bool,
    /// The identifier source every login and capability grant draws from.
    pub(crate) minter: IdMinter,
    /// The **grid-wide** binary asset store: every region's fixture assets
    /// folded into one, because an asset id names a blob the whole grid knows
    /// (see [`crate::assets`]).
    pub(crate) assets: GridAssets,
    /// Which live grid this one imitates for a taken object's asset — the one
    /// class where Second Life and OpenSim disagree about whether a viewer may
    /// see an asset at all ([`ObjectAssetPolicy`]).
    pub(crate) object_assets: ObjectAssetPolicy,
    /// Whether `SimulatorFeatures` carries the `OpenSimExtras` block.
    pub(crate) open_sim_extras: bool,
    /// The `SimulatorFeatures` document a stock region of the imitated grid
    /// serves ([`ImitatedGrid::stock_simulator_features`]), before this grid's
    /// own addresses and names go into it.
    pub(crate) stock_features: SimulatorFeatures,
    /// The script syntax every region advertises and serves
    /// ([`ImitatedGrid::lsl_syntax`]).
    pub(crate) lsl_syntax: LslSyntaxPolicy,
    /// The subscription packages the login response describes, when this grid
    /// describes any ([`account_entitlements`](Self::account_entitlements)).
    pub(crate) packages: BTreeMap<String, sl_proto::AccountBenefits>,
    /// Whether the login response describes what the account is entitled to:
    /// the benefits package, its subscription name, and the maturity
    /// preference. Also decides whether the two maturity fields both grids send
    /// mean anything per account, or are OpenSim's hard-coded `M`/`A`
    /// ([`ImitatedGrid::describes_account_entitlements`]).
    pub(crate) account_entitlements: bool,
    /// The login response's fields that differ by flavour whatever the
    /// `options` list asked for ([`ImitatedGrid::login_fields`]).
    pub(crate) login_fields: crate::imitates::LoginFields,
    /// How a login is refused, and what a second login of an avatar in world
    /// does ([`ImitatedGrid::login_refusals`]).
    pub(crate) login_refusals: crate::imitates::LoginRefusals,
    /// The capabilities the imitated grid's seed refuses
    /// ([`ImitatedGrid::withheld_capabilities`]).
    pub(crate) withheld_capabilities: &'static [&'static str],
    /// How the region answers the About Land traffic
    /// ([`ImitatedGrid::parcel_policy`]).
    pub(crate) parcel_policy: crate::imitates::ParcelPolicy,
    /// How the region answers a sit request
    /// ([`ImitatedGrid::sit_policy`]).
    pub(crate) sit_policy: crate::imitates::SitPolicy,
    /// How the region answers a viewer's animations
    /// ([`ImitatedGrid::animation_policy`]).
    pub(crate) animation_policy: crate::animations::AnimationPolicy,
    /// How the region answers the estate
    /// ([`ImitatedGrid::estate_policy`]).
    pub(crate) estate_policy: crate::imitates::EstatePolicy,
    /// How the asset-delivery capabilities answer as HTTP
    /// ([`ImitatedGrid::asset_http_policy`]).
    pub(crate) asset_http: sl_proto::AssetHttpPolicy,
    /// How `NewFileAgentInventory` answers
    /// ([`ImitatedGrid::new_file_policy`]).
    pub(crate) new_file: sl_proto::NewFilePolicy,
    /// How `GetDisplayNames` answers, as the imitated grid's people service.
    pub(crate) display_name_style: sl_proto::DisplayNameStyle,
    /// The land products `ProductInfoRequest` lists.
    pub(crate) land_products: Vec<sl_proto::LandProduct>,
    /// How `AgentPreferences` and `UpdateAgentInformation` answer
    /// ([`ImitatedGrid::preferences_style`]).
    pub(crate) preferences_style: sl_proto::PreferencesStyle,
    /// How `ServerReleaseNotes` redirects
    /// ([`ImitatedGrid::release_notes_style`]).
    pub(crate) release_notes_style: sl_proto::ReleaseNotesStyle,
    /// Every account's balance, where the grid keeps them, starting at
    /// [`ImitatedGrid::upload_funds`] ([`crate::money`]).
    pub(crate) ledger: parking_lot::Mutex<crate::money::Ledger>,
    /// How a payment and a purchase are answered
    /// ([`ImitatedGrid::money_policy`]).
    pub(crate) money_policy: crate::money::MoneyPolicy,
    /// The grid's asset host, where the imitated grid has one
    /// ([`ImitatedGrid::asset_host`]): the one surface every session is
    /// granted, served by a listener of its own.
    pub(crate) asset_host: Option<sl_proto::AssetCaps>,
    /// How the grid answers the world map
    /// ([`ImitatedGrid::map_policy`]).
    pub(crate) map_policy: crate::imitates::MapPolicy,
    /// What an accepted environment set or reset is answered with
    /// ([`ImitatedGrid::environment_change_reply`]).
    pub(crate) environment_change_reply: crate::imitates::EnvironmentChangeReply,
    /// How the `AttachmentResources` answer is labelled
    /// ([`ImitatedGrid::attachment_resources_label`]).
    pub(crate) attachment_resources_label: sl_proto::LlsdLabel,
    /// Whether a logout is answered ([`ImitatedGrid::logout_reply`]).
    pub(crate) logout_reply: crate::imitates::LogoutReply,
    /// How a circuit is run ([`ImitatedGrid::circuit_policy`]).
    pub(crate) circuit_policy: crate::imitates::CircuitPolicy,
    /// What a region says of itself on arrival and after
    /// ([`ImitatedGrid::arrival_policy`]).
    pub(crate) arrival_policy: crate::imitates::ArrivalPolicy,
    /// How a teleport runs and is refused
    /// ([`ImitatedGrid::teleport_policy`]).
    pub(crate) teleport_policy: crate::imitates::TeleportPolicy,
    /// Which neighbours an agent is held in and how it is handed to one
    /// ([`ImitatedGrid::neighbour_policy`]).
    pub(crate) neighbour_policy: crate::imitates::NeighbourViewPolicy,
    /// What one region holds, by product ([`ImitatedGrid::region_capacity`]).
    pub(crate) imitated: ImitatedGrid,
    /// How a region's default day is labelled ([`ImitatedGrid::stock_day`]).
    pub(crate) stock_day: crate::imitates::StockDay,
    /// The spatial-voice backend every region serves ([`VoiceBackend`]).
    pub(crate) voice_backend: VoiceBackend,
    /// The clock every session machine is stamped from.
    pub(crate) clock: Now,
    /// The calendar time the grid stamps, counted on [`Self::clock`].
    pub(crate) wall: crate::time::WallClock,
    /// How long an empty `EventQueueGet` poll is held before the 502.
    pub(crate) eq_hold: Duration,
    /// How long a datagram spends on the way to or from a client
    /// ([`FakeGridBuilder::link_latency`]).
    pub(crate) link_latency: Duration,
    /// Overrides how long the grid waits for a client to complete its movement
    /// into a handover destination, or `None` for each path's own budget
    /// ([`TELEPORT_ARRIVAL_TIMEOUT`](crate::TELEPORT_ARRIVAL_TIMEOUT),
    /// [`CROSSING_ARRIVAL_TIMEOUT`](crate::CROSSING_ARRIVAL_TIMEOUT)).
    pub(crate) handover_timeout: Option<Duration>,
    /// The bound HTTP port (fixed after `start`).
    pub(crate) http_port: u16,
    /// The login URI (`http://127.0.0.1:<port>/`), parsed once at start.
    pub(crate) login_uri: url::Url,
    /// The grid's self-description.
    pub(crate) identity: GridIdentity,
    /// The `get_grid_info` document, derived once at start.
    pub(crate) grid_info: GridInfo,
    /// The economy helper policy.
    pub(crate) economy: EconomyConfig,
    /// How every session answers the deprecated UDP inventory fetch
    /// ([`LegacyUdpInventory`]).
    pub(crate) legacy_udp_inventory: LegacyUdpInventory,
    /// How a session announces an inventory item it just created
    /// ([`InventoryAnnouncement`]).
    pub(crate) inventory_announcement: InventoryAnnouncement,
    /// How a session announces an item a capability upload created or rewrote
    /// ([`UploadAnnouncements`]) — a different question from a take, with the
    /// two live grids on the opposite sides of one half of it and agreeing on
    /// the other.
    pub(crate) upload_announcements: UploadAnnouncements,
    /// Whether an update capability's completion names the item it rewrote
    /// ([`UpdateCompletionItem`]).
    pub(crate) update_completion_item: UpdateCompletionItem,
    /// Which grid's inventory answers each session gives
    /// ([`ImitatedGrid::inventory_dialect`]).
    pub(crate) inventory_dialect: sl_proto::InventoryDialect,
    /// Who composites this grid's avatars ([`BakePolicy`]): the appearance
    /// service, the central-bake protocol bit, the `AppearanceData` block and
    /// the `UpdateAvatarAppearance` capability all follow it.
    pub(crate) bakes: BakePolicy,
    /// The grid's central bake service ([`crate::bake_service`]), used where
    /// [`bakes`](Self::bakes) is [`BakePolicy::ServerSide`].
    pub(crate) bake_service: crate::bake_service::BakeService,
    /// The `RegionProtocols` field every region handshake carries: the bake
    /// policy's bit 0 and whatever else the imitated grid claims.
    pub(crate) region_protocols: u64,
    /// The world-map tiles served under the login URI.
    pub(crate) map_tiles: MapTileStore,
    /// The world-map region catalogue every session answers map requests
    /// from, derived once from [`regions`](Self::regions) at start.
    map: Arc<[sl_proto::MapRegionInfo]>,
    /// Every region's world by its handle, for the one answer a session gives
    /// about regions not its own: who stands where on the world map.
    worlds: Arc<[(RegionHandle, crate::world::RegionWorld)]>,
    /// Live sessions by sequence number.
    pub(crate) sessions: Mutex<HashMap<u64, SharedSim>>,
    /// Mints session sequence numbers.
    next_session: AtomicU64,
    /// Flipped to `true` on shutdown.
    pub(crate) shutdown_tx: watch::Sender<bool>,
    /// Publishes successful logins.
    pub(crate) logins_tx: broadcast::Sender<LoginNotice>,
    /// Publishes accepted economy-helper purchases.
    pub(crate) economy_tx: broadcast::Sender<EconomyEvent>,
    /// Publishes completed inter-region teleports.
    pub(crate) teleports_tx: broadcast::Sender<TeleportNotice>,
    /// Publishes completed border crossings.
    pub(crate) crossings_tx: broadcast::Sender<CrossingNotice>,
    /// Who is told of every script's run-time error, in every region
    /// ([`FakeGrid::script_faults`]). Unbounded and lossless, unlike the
    /// notices above: a harness that lost one would pass a broken script.
    script_faults: Taps<crate::scripts::ScriptFault>,
    /// Who is told of every call a script makes to a stubbed library
    /// function, in every region ([`FakeGrid::stubbed_calls`]).
    stubbed_calls: Taps<crate::scripts::StubbedCall>,
    /// Each experience's key-value store, by the experience's key: the
    /// grid's, so every object of an experience in every region shares one
    /// and it outlives them all. Taken by a region's script tick under the
    /// region's lock, and by nothing else.
    pub(crate) experience_stores:
        parking_lot::Mutex<BTreeMap<String, sl_lsl_runtime::vm::KeyValueStore>>,
    /// The scripts' HTTP: the URLs granted and the requests and answers on
    /// their way ([`crate::script_http`]).
    pub(crate) script_http: parking_lot::Mutex<crate::script_http::ScriptHttp>,
}

/// Everything a successful login mints before the response is built. The
/// enriched [`LoginSuccess`] is returned alongside (the login server
/// consumes it), so this struct only carries what activation needs.
pub(crate) struct PreparedSession {
    /// The session's sequence number (also its CAPS path component).
    pub(crate) seq: u64,
    /// The index of the region the session lives in, for the region-change
    /// subscription activation opens.
    pub(crate) region_index: usize,
    /// The shared driver handle (not yet registered or pumped).
    pub(crate) shared: SharedSim,
    /// The region the session lives in (for the notices).
    pub(crate) region_name: String,
    /// The session's seed capability URL.
    pub(crate) seed_url: url::Url,
    /// The session's loopback UDP address.
    pub(crate) udp_addr: SocketAddr,
}

impl GridCore {
    /// Tells every subscriber of [`FakeGrid::script_faults`] of `fault`.
    pub(crate) fn tell_script_fault(&self, fault: &crate::scripts::ScriptFault) {
        self.script_faults.tell(fault);
    }

    /// Tells every subscriber of [`FakeGrid::stubbed_calls`] of `call`.
    pub(crate) fn tell_stubbed_call(&self, call: &crate::scripts::StubbedCall) {
        self.stubbed_calls.tell(call);
    }

    /// The buddy list of `agent`'s login response: every account it is
    /// friends with, and the rights each grants the other.
    pub(crate) fn buddies_of(&self, agent: AgentKey) -> Vec<sl_wire::BuddyListEntry> {
        self.social.lock().buddies_of(agent)
    }

    /// The index of the region an account starts in.
    pub(crate) fn start_region(&self, account: &Account) -> Option<usize> {
        match &account.config.start_region {
            Some(name) => self.region_by_name(name),
            None => (!self.regions.is_empty()).then_some(0),
        }
    }

    /// The grid's default day for the region keyed `region_id`, labelled as
    /// the imitated grid labels it: what a region nobody gave an environment
    /// serves, and what one whose environment was dropped serves again.
    pub(crate) fn stock_environment(&self, region_id: uuid::Uuid) -> EnvironmentSettings {
        let mut stock = EnvironmentSettings::default_region();
        self.stock_day.name.clone_into(&mut stock.day_cycle.name);
        stock.env_version = self.stock_day.env_version;
        stock.region_id = region_id;
        stock
    }

    /// The region at `index` (indices come from the lookups below and from
    /// [`SimState::region`]).
    pub(crate) fn region(&self, index: usize) -> Option<&RegionEntry> {
        self.regions.get(index)
    }

    /// Every region the grid simulates, in builder order.
    pub(crate) fn regions(&self) -> impl Iterator<Item = &RegionEntry> {
        self.regions.iter()
    }

    /// Where a login asking to start at `start` lands: the region and spot a
    /// `uri:` start names, as both live grids honour it, or the account's
    /// start region (`fallback`) with no placement of its own for `last`,
    /// `home`, a malformed start or a region this grid does not serve.
    ///
    /// The avatar stands on the ground at the named spot whatever height it
    /// names. That is where a live grid's physics leaves it — dropped onto
    /// the ground from above, pushed out of it from below — so landing there
    /// directly is the same end without a fall's animations in every login
    /// that names a height a little off the terrain. A prim at the spot does
    /// not hold it up: the avatar controller lets an avatar out of a prim it
    /// stands in ([`crate::movement`]).
    pub(crate) fn login_arrival(
        &self,
        start: &Result<sl_wire::StartLocation, String>,
        fallback: usize,
    ) -> (usize, Option<ArrivalPlacement>) {
        let Ok(sl_wire::StartLocation::Region { region, position }) = start else {
            return (fallback, None);
        };
        let Some((index, entry)) = self
            .regions
            .iter()
            .enumerate()
            .find(|(_index, entry)| entry.config.name.eq_ignore_ascii_case(region))
        else {
            return (fallback, None);
        };
        let ground = entry
            .world
            .lock()
            .edits
            .ground(&entry.config.terrain)
            .height_at(position.x(), position.y())
            + AVATAR_CENTRE_ABOVE_GROUND_M;
        let placement = ArrivalPlacement {
            position: RegionCoordinates::new(position.x(), position.y(), ground),
            look_at: ArrivalPlacement::default().look_at,
        };
        (index, Some(placement))
    }

    /// The index of the region called `name`.
    pub(crate) fn region_by_name(&self, name: &str) -> Option<usize> {
        self.regions
            .iter()
            .position(|entry| entry.config.name == name)
    }

    /// The index of the region called `name`, matched without regard to
    /// case, as OpenSim's grid service finds a region by name.
    pub(crate) fn region_named(&self, name: &str) -> Option<usize> {
        self.regions
            .iter()
            .position(|entry| entry.config.name.to_lowercase() == name.to_lowercase())
    }

    /// The index of the region with the given handle.
    pub(crate) fn region_by_handle(&self, handle: RegionHandle) -> Option<usize> {
        self.regions
            .iter()
            .position(|entry| entry.handle() == handle)
    }

    /// The index of the region whose south-west corner is at `corner`, in
    /// global metres (`llTeleportAgentGlobalCoords`), to within half a metre.
    pub(crate) fn region_at_corner(&self, corner: (f64, f64)) -> Option<usize> {
        self.regions.iter().position(|entry| {
            let (x, y) = entry.handle().global_coordinates();
            (f64::from(x) - corner.0).abs() < 0.5 && (f64::from(y) - corner.1).abs() < 0.5
        })
    }

    /// The index of the region with the given id.
    pub(crate) fn region_by_id(&self, region_id: Uuid) -> Option<usize> {
        self.regions
            .iter()
            .position(|entry| entry.region_id == region_id)
    }

    /// The indices of the regions the region at `index` announces as
    /// neighbours, in builder order (see [`NeighbourPolicy`]). Empty for an
    /// unknown index.
    pub(crate) fn neighbours_of(&self, index: usize) -> Vec<usize> {
        let Some(entry) = self.region(index) else {
            return Vec::new();
        };
        match &entry.config.neighbours {
            NeighbourPolicy::None => Vec::new(),
            NeighbourPolicy::Adjacent => {
                let here = (entry.config.grid_x, entry.config.grid_y);
                self.regions
                    .iter()
                    .enumerate()
                    .filter(|(_index, other)| {
                        crate::neighbours::touches(here, (other.config.grid_x, other.config.grid_y))
                    })
                    .map(|(index, _other)| index)
                    .collect()
            }
            NeighbourPolicy::Named(names) => names
                .iter()
                .filter_map(|name| self.region_by_name(name))
                .filter(|other| *other != index)
                .collect(),
        }
    }

    /// The neighbours of the region at `index` that a draw distance of `far`
    /// metres reaches, for an avatar standing at `avatar` in that region — the
    /// flavour's rule ([`crate::imitates::NeighbourViewPolicy::reaches`]).
    ///
    /// The rule reads grid coordinates, so it decides among the regions that
    /// are neighbours *by* their coordinates. A region wired up by name
    /// ([`NeighbourPolicy::Named`]) is a neighbour because a fixture said so,
    /// wherever it lies, and is held at any draw distance.
    pub(crate) fn neighbours_in_view(
        &self,
        index: usize,
        far: f32,
        avatar: (f32, f32),
    ) -> Vec<usize> {
        let neighbours = self.neighbours_of(index);
        let Some(entry) = self.region(index) else {
            return neighbours;
        };
        if !matches!(entry.config.neighbours, NeighbourPolicy::Adjacent) {
            return neighbours;
        }
        let slot = |here: u32, there: u32| {
            i16::try_from(i64::from(there).saturating_sub(i64::from(here))).ok()
        };
        neighbours
            .into_iter()
            .filter(|neighbour| {
                self.region(*neighbour).is_some_and(|other| {
                    let slots = slot(entry.config.grid_x, other.config.grid_x)
                        .zip(slot(entry.config.grid_y, other.config.grid_y));
                    slots.is_some_and(|slots| self.neighbour_policy.reaches(far, avatar, slots))
                })
            })
            .collect()
    }

    /// Every account of the grid.
    pub(crate) fn accounts(&self) -> impl Iterator<Item = &Account> {
        self.accounts.iter()
    }

    /// The registered account owning `agent_id`.
    pub(crate) fn account_by_agent(&self, agent_id: AgentKey) -> Option<&Account> {
        self.accounts
            .iter()
            .find(|account| account.agent_id == agent_id)
    }

    /// Creates the session machinery for a login: a fresh identity, the
    /// region session, and the enriched [`LoginSuccess`]. Nothing is
    /// registered yet — the caller only activates the session when the login
    /// server actually answers success.
    pub(crate) async fn prepare_session(
        self: &Arc<Self>,
        account: &Account,
        region_index: usize,
        arrival: Option<ArrivalPlacement>,
    ) -> Result<(PreparedSession, Box<LoginSuccess>), Error> {
        let ids = SessionIds::mint(&self.minter);
        let region = self.region(region_index).ok_or(Error::UnknownRegion {
            region: region_index.to_string(),
        })?;
        // The inventory as the account's last session left it: logged out, or
        // kicked by this login.
        let inventory = self.inventories.get(account.agent_id);
        let prepared = self
            .prepare_region_session(account, region_index, ids, arrival, SessionRole::Root)
            .await?;
        let mut success = Box::new(LoginSuccess::minimal(
            account.agent_id,
            ids.session_id,
            ids.secure_session_id,
            ids.circuit_code,
            Ipv4Addr::LOCALHOST,
            prepared.udp_addr.port(),
            prepared.seed_url.clone(),
        ));
        {
            let mut state = prepared.shared.state.lock().await;
            // A login puts back on what the account last wore, as both grids
            // do; a teleport or a crossing carries it instead.
            state.rewear_on_arrival = true;
            state.arrived_by = Some(crate::object_crossing::AgentArrival::Login);
            // What it made, the outfit folder as it wrote it, every folder's
            // version as the last session left it (the Current Outfit
            // Folder's, which `IncrementCOFVersion` moves, included), and the
            // outfit as it last stated it.
            if let Some(kept) = inventory {
                kept.restore(&mut state.sim);
            }
            // Every account, not only the agent's own: a grid's people service
            // names anyone with an account — a friend in the buddy list, say.
            for known in &self.accounts {
                register_account_display_name(&mut state.sim, known);
            }
            // What was given while the avatar was away, filed when it was
            // given as far as the giver could tell.
            crate::gifts::file_held(self, account.agent_id, &mut state.sim);
            // The gestures the account left active; a grid that honours the
            // request's options drops them unless they were asked for.
            success.gestures = self.active_gestures.entries(account.agent_id);
            enrich_success(
                &mut success,
                account,
                region,
                &state.sim,
                LoginPolicy {
                    account_entitlements: self.account_entitlements,
                    fields: self.login_fields,
                    packages: &self.packages,
                    home: self.homes.get(account.agent_id).and_then(|home| {
                        self.region_by_id(home.region_id)
                            .and_then(|index| self.region(index))
                            .map(|region| (region.handle(), home))
                    }),
                    seconds_since_epoch: i64::try_from(self.wall.unix_seconds())
                        .unwrap_or(i64::MAX),
                },
            );
        }
        success.message = Some(self.identity.message.clone());
        success.map_server_url = Some(self.login_uri.clone());
        // The grid's avatar-baking service, on a grid that bakes. Naming it is
        // half of a pair: a viewer that has decided an avatar is server-baked
        // and finds no URL here leaves every avatar a cloud -- silently,
        // because `getImageURL` returns an empty string rather than a failing
        // request -- so the rest of `BakePolicy` moves with this field, and a
        // client-baking grid tells the viewer to bake instead. See
        // `crate::http_service::appearance_texture_id` for why it is mounted
        // per session.
        if self.bakes.advertises_appearance_service() {
            success.agent_appearance_service = self
                .login_uri
                .join(&format!("sim/{}/appearance/", prepared.seq))
                .ok();
        }
        success.currency.clone_from(&self.economy.currency_symbol);
        Ok((prepared, success))
    }

    /// Creates one region session for an agent: binds the session's UDP
    /// socket, seeds a fresh [`SimSession`] with the region's scenario under
    /// the login's identity, and mints its CAPS surface. Shared by the login
    /// (the start region), a teleport (the destination, with the arrival
    /// placed where the teleport asked) and a neighbour announcement (a
    /// [`SessionRole::Child`] with no placement of its own). Nothing is
    /// registered yet.
    pub(crate) async fn prepare_region_session(
        self: &Arc<Self>,
        account: &Account,
        region_index: usize,
        ids: SessionIds,
        arrival: Option<ArrivalPlacement>,
        role: SessionRole,
    ) -> Result<PreparedSession, Error> {
        let region = self.region(region_index).ok_or(Error::UnknownRegion {
            region: region_index.to_string(),
        })?;
        let socket = Arc::new(UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await?);
        let udp_addr = socket.local_addr()?;
        let seq = self.next_session.fetch_add(1, Ordering::Relaxed);

        let now = (self.clock)();
        let mut sim = SimSession::new(region.handle(), now);
        sim.set_channel_version(
            region
                .config
                .simulator_version
                .as_deref()
                .unwrap_or(SERVER_CHANNEL_VERSION)
                .as_bytes(),
        );
        sim.set_secure_session_id(ids.secure_session_id);
        sim.set_region_id(region.region_id);
        sim.set_other_regions(
            self.regions
                .iter()
                .filter(|other| other.region_id != region.region_id)
                .map(|other| (other.region_id, other.handle()))
                .collect(),
        );
        sim.set_update_completion_names_item(self.update_completion_item.names_item());
        sim.set_money_balance(self.ledger.lock().balance(account.agent_id));
        sim.set_parcel_dialect(self.parcel_policy.wire_types);
        sim.set_inventory_dialect(self.inventory_dialect);
        sim.set_withholds_logout_reply(matches!(
            self.logout_reply,
            crate::imitates::LogoutReply::Withheld
        ));
        // A resident's change of the region's experience lists is refused, as
        // Second Life refuses it; OpenSim grants no experience capability.
        sim.set_region_experiences_writable(account.config.estate_manager);
        // A group's session and a conference span avatars no one session
        // knows: the grid keeps them (`crate::chat_sessions`).
        sim.set_chat_sessions_kept_by_driver(true);
        let telemetry_identity = region.identity(
            self.estate_owner,
            self.region_protocols,
            &self.arrival_policy,
        );
        sim.set_region_telemetry(
            Some(
                self.arrival_policy.telemetry(
                    &telemetry_identity,
                    self.imitated
                        .region_capacity(region.config.product)
                        .land_impact,
                    self.wall.unix_micros(),
                ),
            ),
            now,
        );
        // `SimStats` states the region's flags as its record does — without
        // the estate's on OpenSim, and as an estate manager last left them.
        sim.set_region_stats_flags(region.world.lock().limits(&telemetry_identity).flags());
        // The wind runs on the region's clock, down a root and a child circuit
        // alike.
        sim.set_wind_feed(
            self.imitated
                .terrain_policy()
                .wind_feed(region.config.terrain.wind_patches(region.handle())),
            now,
        );
        // The maturity preference a grid with entitlements reports at login is
        // the one its preferences capability starts from, and the one a
        // teleport is checked against.
        if self.account_entitlements {
            let ceiling = account.config.maturity_ceiling;
            let preference = match account.config.preferred_maturity {
                Some(preference) if preference.permitted_by(ceiling) => preference,
                _clamped_or_unset => ceiling,
            };
            sim.merge_agent_preferences(&sl_wire::AgentPreferences {
                max_access_pref: preference.to_login_access().map(str::to_owned),
                ..sl_wire::AgentPreferences::default()
            });
        }
        sim.set_link_tuning(self.circuit_policy.link, now);
        sim.set_timeout_kick(self.circuit_policy.timeout_kick.map(str::to_owned));
        sim.set_short_zero_tails(self.circuit_policy.short_zero_tails);
        // Every session mints its ids from a range of its own: an item one
        // session copies stays in the inventory the next one starts from.
        sim.seed_serials(self.minter.uuid().as_u128() & SERIAL_BASE_MASK);
        // A worn or a dropped object states no owner, and nothing does without
        // a sound (`attachments`, 2026-10-20).
        sim.set_update_owner(self.imitated.attachment_policy().update_owner);
        sim.set_owner_modify_to_others(
            self.imitated.attachment_policy().others_told_owner_modifies,
        );
        sim.set_bare_environment_replies(matches!(
            self.environment_change_reply,
            crate::imitates::EnvironmentChangeReply::Bare
        ));
        sim.set_attachment_resources_label(self.attachment_resources_label);
        let arrival = arrival.map(|arrival| route_login(region, arrival));
        if let Some(arrival) = arrival {
            sim.set_arrival_position(arrival.position, arrival.look_at);
        } else {
            // A login with no placement of its own lands at the region centre,
            // and `ArrivalPlacement::default` puts that at z = 30 -- which is
            // the legacy default *camera* viewpoint, not a ground position. The
            // fake grid runs no physics, so nothing then pulls the avatar down:
            // it stands wherever it was rezzed, several metres above the
            // ground, out of frame for a camera aimed at the region's content
            // and casting its shadow from nowhere.
            //
            // Place it on the ground instead, at the same offset the NPC
            // fixtures use -- an avatar's position is its centre, so half its
            // 1.9 m height above the terrain.
            let center = sl_proto::Camera::region_center().center;
            let ground = region
                .world
                .lock()
                .edits
                .ground(&region.config.terrain)
                .height_at(center.x, center.y);
            let arrival = route_login(
                region,
                ArrivalPlacement {
                    position: sl_types::map::RegionCoordinates::new(
                        center.x,
                        center.y,
                        ground + AVATAR_CENTRE_ABOVE_GROUND_M,
                    ),
                    look_at: Vector {
                        x: 1.0,
                        y: 0.0,
                        z: 0.0,
                    },
                },
            );
            sim.set_arrival_position(arrival.position, arrival.look_at);
        }
        // The region's environment: the scene's own, or the stock day labelled
        // as the imitated grid labels its default. Either names its region, as
        // a live grid's always does.
        let stock = self.stock_environment(region.region_id);
        let environment = region
            .config
            .environment
            .clone()
            .unwrap_or_else(|| stock.clone());
        sim.set_environment(EnvironmentSettings {
            region_id: if environment.region_id.is_nil() {
                region.region_id
            } else {
                environment.region_id
            },
            ..environment
        });
        (region.scenario.setup)(&mut sim, now);
        // What a script or a viewer set since the region started outranks
        // what the scene installed.
        region
            .world
            .lock()
            .edits
            .serve_environments(&mut sim, &stock, account.agent_id);
        if account.config.dressed {
            crate::scenario::dress(&mut sim);
        }
        // The identity half of the seeding, run here because here is the first
        // place that knows who logged in: the scenario's `setup` above ran
        // against a session whose circuit is not open, so `SimSession::agent_id`
        // is still `None` there and a fixture stating a relationship *to the
        // agent* would have to invent the agent. The login has been matched to
        // an account by now, so it does not have to.
        let avatar = crate::world::AvatarIdentity::new(
            account.agent_id,
            &account.config.first_name,
            &account.config.last_name,
        );
        if let Some(setup_for_agent) = region.scenario.setup_for_agent.as_ref() {
            setup_for_agent(&mut sim, &avatar, now);
        }
        crate::scenario::own_stock_folders(&mut sim, account.agent_id);
        // The parcel covers the `RemoteParcelRequest` capability resolves a
        // location against, one set per parcel the scene's fixtures carry a
        // grid-wide listing for. Registered here rather than stated by the
        // scenario so a cover and the listing behind it cannot name different
        // parcels: both come out of the one fixture, as a live grid's both
        // come out of its one land record. A divide or a join replaces them
        // (`crate::parcel_edits`, the driver's overlay push).
        let covers = region.world.lock().parcel_covers();
        sim.set_parcels(covers);
        region.scenario.udp_assets.register_xfer_files(&mut sim);
        // The scenario's setup gets first refusal on the voice backend: it may
        // have enabled one itself, and a region that speaks a backend of its
        // own choosing outranks the flavour. Otherwise the grid installs the
        // one the imitated grid runs.
        if sim.voice().advertised_server_type().is_none() {
            match self.voice_backend {
                VoiceBackend::WebRtc => sim
                    .voice_mut()
                    .enable_webrtc(sl_proto::WebRtcStub::default()),
                VoiceBackend::Silent => {}
            }
        }
        if *sim.simulator_features() == SimulatorFeatures::default() {
            // The scenario left the feature document untouched: advertise the
            // grid-wide URLs the way an OpenSim region does through
            // `OpenSimExtras`, and the voice backend that ended up enabled
            // (`VoiceServerType`). A silent region advertises neither — which
            // is exactly the pair of things a stock OpenSim region does not
            // send.
            let mut features = self.simulator_features();
            features.voice_server_type = sim.voice().advertised_server_type().map(str::to_owned);
            sim.set_simulator_features(features);
        }
        // The script syntax goes in after the feature document, which it
        // writes its id into — unless the scenario advertised one of its own.
        if let LslSyntaxPolicy::Serve(document) = &self.lsl_syntax
            && sim.simulator_features().lsl_syntax_id.is_none()
        {
            let mut features = sim.simulator_features().clone();
            features.lsl_syntax_version = document.version().map(str::to_owned);
            sim.set_simulator_features(features);
            sim.set_lsl_syntax_document(document.id(), document.shared_text());
        }

        let base_url: url::Url =
            format!("http://127.0.0.1:{}/sim/{seq}", self.http_port).parse()?;
        let caps = {
            let minter = self.minter.clone();
            let mut caps =
                sl_proto::SimCaps::new(base_url, self.minter.uuid(), move || minter.uuid())
                    .with_asset_http_policy(self.asset_http)
                    .with_new_file_policy(self.new_file)
                    .with_display_name_style(self.display_name_style)
                    .with_land_products(self.land_products.clone())
                    .with_preferences_style(self.preferences_style)
                    .with_release_notes_style(self.release_notes_style);
            if let Some(surface) = &self.asset_host {
                caps = caps.with_asset_surface(surface.clone());
            }
            if !self.bakes.grants_bake_capability() {
                // A grid that does not central-bake offers no trigger to bake
                // with, and a viewer that finds none composites the avatar
                // itself and uploads the result -- which is the whole of what a
                // stock OpenSim region does about appearance.
                let _withheld = caps.withhold(sl_proto::CAP_UPDATE_AVATAR_APPEARANCE);
            }
            // What the imitated grid refuses, whether or not this grid serves
            // it at all — a name it never served is simply already absent.
            for name in self.withheld_capabilities {
                let _withheld = caps.withhold(name);
            }
            // A region with no syntax to serve registers no handler for it
            // (OpenSim's `SimulatorFeaturesModule.RegisterCaps`).
            if self.lsl_syntax == LslSyntaxPolicy::Withhold {
                let _withheld = caps.withhold(sl_proto::CAP_LSL_SYNTAX);
            }
            for name in &region.config.withheld_caps {
                if !caps.withhold(name) {
                    tracing::warn!(
                        "region {} withholds the {name} capability, which it never served",
                        region.config.name
                    );
                }
            }
            caps
        };
        let seed_url = caps.seed_url();

        // A scenario that names no RAW heightmap serves the region's own
        // ground as it stands at the download, so the estate download matches
        // what the viewer stands on (`udp_assets::answer_from_fixtures`).
        let udp_assets = region.scenario.udp_assets.clone();

        let state = SimState {
            sim,
            caps,
            assets: self.assets.clone(),
            object_assets: self.object_assets,
            parcel_policy: self.parcel_policy,
            sit_policy: self.sit_policy,
            animation_policy: self.animation_policy,
            animations: crate::animations::AnimationSet::arriving(),
            movement_policy: self.imitated.movement_policy(),
            speed: 1.0,
            parcel_environments_need_estate: self.imitated.parcel_environments_need_estate(),
            motion: crate::movement::Motion::default(),
            estate_policy: self.estate_policy,
            map_policy: self.map_policy,
            inventory_announcement: self.inventory_announcement,
            upload_announcements: self.upload_announcements,
            bakes: self.bakes,
            bake_service: self.bake_service.clone(),
            identity: {
                let mut identity = region.identity(
                    self.estate_owner,
                    self.region_protocols,
                    &self.arrival_policy,
                );
                identity.is_estate_manager = account.config.estate_manager;
                identity
            },
            arrival: self.arrival_policy,
            arrivals: self.arrivals.clone(),
            own_appearance_owed: false,
            published_bakes: crate::bakes::PublishedBakes::default(),
            worn_outfits: self.worn_outfits.clone(),
            inventories: self.inventories.clone(),
            active_gestures: self.active_gestures.clone(),
            groups: self
                .groups
                .lock()
                .agent_groups_at_login(account.agent_id, &self.groups_policy),
            groups_policy: self.groups_policy,
            terrain_policy: self.imitated.terrain_policy(),
            on_agent_arrived: region.scenario.on_agent_arrived.clone(),
            on_event: region.scenario.on_event.clone(),
            udp_assets,
            terrain: region.config.terrain.clone(),
            world: Arc::clone(&region.world),
            changes: region.changes.clone(),
            minter: self.minter.clone(),
            economy: self.economy.prices.clone(),
            policy: crate::agent_requests::AgentPolicy {
                // The account's own rights, or a place among the estate's
                // managers an estate owner gave it since the grid started.
                estate_manager: account.config.estate_manager
                    || region
                        .world
                        .lock()
                        .estate
                        .list(sl_proto::EstateAccessKind::Managers)
                        .contains(&account.agent_id.uuid()),
                legacy_udp_inventory: self.legacy_udp_inventory,
                wearables_reply: self.imitated.wearables_reply(),
            },
            home_policy: self.imitated.home_policy(),
            item_names: self.imitated.item_names(),
            home_told: None,
            frozen: None,
            homes: self.homes.clone(),
            god_powers: self.imitated.god_powers(),
            untrusted_style: self.imitated.untrusted_message_style(),
            mark_content_refusal: self.imitated.mark_content_refusal(),
            god_mode: crate::god_powers::GodMode::at_login(
                self.imitated.god_powers(),
                account.config.god_level,
                account.agent_id == self.estate_owner,
            ),
            avatar,
            selection: crate::object_edits::Selection::new(),
            camera_at: None,
            access: crate::parcel_access::AccessWatch::default(),
            hidden: std::collections::BTreeSet::new(),
            interest: crate::interest::Interest::default(),
            rewear_on_arrival: false,
            arrived_at: None,
            arrived_by: None,
            seq,
            region: region_index,
            ids,
            role,
            seed_url: seed_url.clone(),
            udp_addr,
            map: Arc::clone(&self.map),
            worlds: Arc::clone(&self.worlds),
            timeline: region.scenario.timeline.steps.clone(),
            timeline_cursor: 0,
            timeline_generation: 0,
        };
        let shared = new_shared_sim(
            state,
            socket,
            self.shutdown_tx.subscribe(),
            Arc::clone(&self.clock),
            self.link_latency,
        );
        Ok(PreparedSession {
            seq,
            region_index,
            shared,
            region_name: region.config.name.clone(),
            seed_url,
            udp_addr,
        })
    }

    /// Registers a prepared session and starts its pump, timer, teleport
    /// responder and reaper tasks — called only once the login server
    /// answered success (or a teleport destination is about to be announced).
    pub(crate) async fn activate_session(self: &Arc<Self>, prepared: &PreparedSession) {
        self.sessions
            .lock()
            .await
            .insert(prepared.seq, prepared.shared.clone());
        tokio::spawn(run_udp_pump(prepared.shared.clone()));
        tokio::spawn(run_timer(prepared.shared.clone()));
        tokio::spawn(crate::teleport::run_teleport_responder(
            Arc::clone(self),
            prepared.shared.clone(),
        ));
        tokio::spawn(crate::social::run_social_responder(
            Arc::clone(self),
            prepared.shared.clone(),
        ));
        tokio::spawn(crate::messages::run_im_responder(
            Arc::clone(self),
            prepared.shared.clone(),
        ));
        tokio::spawn(crate::groups::run_groups_responder(
            Arc::clone(self),
            prepared.shared.clone(),
        ));
        tokio::spawn(crate::chat_sessions::run_chat_session_responder(
            Arc::clone(self),
            prepared.shared.clone(),
        ));
        tokio::spawn(crate::profiles::run_profiles_responder(
            Arc::clone(self),
            prepared.shared.clone(),
        ));
        tokio::spawn(crate::mutes::run_mutes_responder(
            Arc::clone(self),
            prepared.shared.clone(),
        ));
        tokio::spawn(crate::estate_actions::run_estate_responder(
            Arc::clone(self),
            prepared.shared.clone(),
        ));
        tokio::spawn(crate::directory::run_directory_responder(
            Arc::clone(self),
            prepared.shared.clone(),
        ));
        tokio::spawn(crate::money::run_money_responder(
            Arc::clone(self),
            prepared.shared.clone(),
        ));
        tokio::spawn(crate::neighbours::run_neighbour_announcer(
            Arc::clone(self),
            prepared.shared.clone(),
        ));
        // Spawned for every session, script or none: a session that arrives
        // with an empty timeline parks on its hand-over notification, which is
        // what lets a teleport or a crossing walk a script into a region whose
        // own scenario declared one.
        tokio::spawn(crate::timeline::run_timeline(
            Arc::clone(self),
            prepared.shared.clone(),
        ));
        // Subscribed here rather than at prepare time because a session that
        // is not yet activated has no circuit to stream a change down: the
        // world it will be shown is the one `push_arrival_world` reads, and
        // that runs after this.
        if let Some(region) = self.region(prepared.region_index) {
            tokio::spawn(crate::driver::run_region_watcher(
                Arc::clone(self),
                prepared.shared.clone(),
                prepared.seq,
                region.changes.subscribe(),
            ));
        }
        tokio::spawn(reap_closed_session(
            Arc::clone(self),
            prepared.seq,
            prepared.shared.clone(),
        ));
    }

    /// Looks a live session up by its sequence number.
    pub(crate) async fn session(&self, seq: u64) -> Option<SharedSim> {
        self.sessions.lock().await.get(&seq).cloned()
    }

    /// Forgets a session (its CAPS paths stop resolving); the pumps exit on
    /// the machine's own closed state.
    pub(crate) async fn remove_session(&self, seq: u64) {
        self.sessions.lock().await.remove(&seq);
    }

    /// The live **root** session of `agent_id` — where the avatar currently
    /// is — if it is logged in.
    ///
    /// A closed session is skipped even in the window before its reaper
    /// pruned it: `SimSession` never resets `agent_presence` on close, so a
    /// logged-out circuit still reports itself a root agent, and after a
    /// relogin `HashMap` order would otherwise decide which of the two a lure
    /// teleport targets.
    pub(crate) async fn root_session_of(&self, agent_id: AgentKey) -> Option<SharedSim> {
        let sessions: Vec<SharedSim> = self.sessions.lock().await.values().cloned().collect();
        for shared in sessions {
            if shared.is_closed() {
                continue;
            }
            let state = shared.state.lock().await;
            if state.avatar.agent_id == agent_id && state.sim.is_root_agent() {
                drop(state);
                return Some(shared);
            }
        }
        None
    }

    /// Every live (not closed) session of `agent_id`, root and child alike.
    pub(crate) async fn sessions_of(&self, agent_id: AgentKey) -> Vec<SharedSim> {
        let sessions: Vec<SharedSim> = self.sessions.lock().await.values().cloned().collect();
        let mut owned = Vec::new();
        for shared in sessions {
            if shared.is_closed() {
                continue;
            }
            let mine = shared.state.lock().await.avatar.agent_id == agent_id;
            if mine {
                owned.push(shared);
            }
        }
        owned
    }

    /// The agent's live session in `region_index`, root or child, if it has
    /// one. What makes an announcement idempotent and a crossing reuse the
    /// child circuit the client already holds.
    pub(crate) async fn session_of(
        &self,
        agent_id: AgentKey,
        region_index: usize,
    ) -> Option<SharedSim> {
        for shared in self.sessions_of(agent_id).await {
            let here = shared.state.lock().await.region == region_index;
            if here {
                return Some(shared);
            }
        }
        None
    }

    /// The stock `SimulatorFeatures` document: the one a stock region of the
    /// imitated grid serves, with — on a grid that sends the block at all —
    /// the `OpenSimExtras` addresses and names pointing back at this grid.
    ///
    /// A Second-Life-flavoured grid omits the block entirely, as Second Life
    /// does. Nothing goes missing with it: the map-tile server is in the login
    /// response's `map-server-url` and the currency helper base in
    /// `get_grid_info`'s `economy` key — the routes
    /// the reference viewer reads when no extras block overrode them.
    fn simulator_features(&self) -> SimulatorFeatures {
        let mut features = self.stock_features.clone();
        // A grid told to send the block its flavour does not
        // ([`FakeGridBuilder::open_sim_extras`]) sends OpenSim's.
        let stock_extras = features.open_sim_extras.take().or_else(|| {
            ImitatedGrid::OpenSim
                .stock_simulator_features()
                .open_sim_extras
        });
        features.open_sim_extras =
            stock_extras
                .filter(|_extras| self.open_sim_extras)
                .map(|extras| OpenSimExtras {
                    map_server_url: Some(self.login_uri.clone()),
                    grid_url: Some(self.login_uri.clone()),
                    grid_name: Some(self.identity.name.clone()),
                    grid_nick: Some(self.identity.nick.clone()),
                    // Stock OpenSim puts `currency-base-uri` in this block and no
                    // symbol beside it, so this follows the economy's own answer
                    // rather than forcing one: a grid that announces no symbol
                    // announces none here either.
                    currency: self.economy.currency_symbol.clone(),
                    currency_base_uri: Some(self.login_uri.clone()),
                    ..extras
                });
        features
    }
}

/// Prunes a session from the grid's table once its machine closes — logout,
/// inactivity, retirement after a teleport away, or abandonment — or the grid
/// shuts down.
///
/// Without it every login leaks its UDP socket, its clone of the scenario's
/// assets and its terrain for the life of the process, and
/// [`GridCore::root_session_of`] can hand a lure teleport a circuit whose
/// client is long gone.
async fn reap_closed_session(core: Arc<GridCore>, seq: u64, shared: SharedSim) {
    let mut closed_rx = shared.closed_tx.subscribe();
    let mut shutdown_rx = shared.shutdown_rx.clone();
    while !*closed_rx.borrow_and_update() {
        tokio::select! {
            changed = closed_rx.changed() => {
                if changed.is_err() {
                    break;
                }
            }
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    break;
                }
            }
        }
    }
    // Gone from the region: off its seat, and what it wore taken out with
    // it, as a logout takes them on both grids — unless the agent stands in
    // the region again under a newer session, as it does after a login that
    // never logged the last one out.
    let (region, agent) = {
        let state = shared.state.lock().await;
        (state.region, state.avatar.agent_id)
    };
    let back_again = match core.root_session_of(agent).await {
        Some(newer) if !Arc::ptr_eq(&newer.state, &shared.state) => {
            newer.state.lock().await.region == region
        }
        _other => false,
    };
    if !back_again && let Some(entry) = core.region(region) {
        let changes = crate::seating::leave(&mut entry.world.lock(), agent);
        for change in changes {
            // A region nobody is left in has nobody to tell.
            drop(entry.changes.send(crate::world::RegionUpdate {
                source: crate::scripts::REGION_SOURCE,
                change,
            }));
        }
    }
    core.remove_session(seq).await;
}

/// The bits of a session's serial base a minted id supplies: all but the low
/// 32, which the session counts up through.
const SERIAL_BASE_MASK: u128 = !0xFFFF_FFFF;

/// Where the region at `index` in the grid's table starts minting
/// region-local ids: the first region where its scene leaves off, every later
/// one a million ids further on.
fn region_id_base(index: usize) -> RegionLocalObjectId {
    let index = u32::try_from(index).unwrap_or(u32::MAX);
    RegionLocalObjectId(index.saturating_mul(REGION_ID_SPAN))
}

/// How many region-local ids apart two regions of a grid start minting
/// ([`region_id_base`]).
const REGION_ID_SPAN: u32 = 1 << 20;

/// Where a login asking for `arrival` lands in `region`: at the spawn point
/// its telehub routes a login to, where it routes one
/// ([`crate::telehubs::routed_arrival`]), stood on the ground where that is
/// below it; where it asked otherwise.
fn route_login(region: &RegionEntry, arrival: ArrivalPlacement) -> ArrivalPlacement {
    let world = region.world.lock();
    let aim = arrival.position;
    let Some(spawn) = crate::telehubs::routed_arrival(
        &world,
        &Vector {
            x: aim.x(),
            y: aim.y(),
            z: aim.z(),
        },
    ) else {
        return arrival;
    };
    let ground = world
        .edits
        .ground(&region.config.terrain)
        .height_at(spawn.x, spawn.y)
        + AVATAR_CENTRE_ABOVE_GROUND_M;
    drop(world);
    ArrivalPlacement {
        position: sl_types::map::RegionCoordinates::new(spawn.x, spawn.y, spawn.z.max(ground)),
        look_at: arrival.look_at,
    }
}

/// Derives the `get_grid_info` document: the login URI doubles as the
/// economy helper URI (the helper scripts live next to the login endpoint).
fn grid_info_of(identity: &GridIdentity, login_uri: &url::Url) -> GridInfo {
    GridInfo::new()
        .with(KEY_PLATFORM, identity.platform.clone())
        .with(KEY_LOGIN, login_uri.as_str())
        .with(KEY_GRIDNAME, identity.name.clone())
        .with(KEY_GRIDNICK, identity.nick.clone())
        .with(KEY_ECONOMY, login_uri.as_str())
        .with(KEY_MESSAGE, identity.message.clone())
}

/// Registers an account with the session's people-service store, so the
/// `GetDisplayNames` capability can resolve its id — the agent's own, and
/// every other account's.
///
/// Without this the capability answers correctly but unhelpfully: the id lands
/// in `bad_ids`, and the reference viewer renders the name tag as
/// `(???) (???)` and caches that for an hour
/// (`LLAvatarNameResponder::result N unresolved ids`). An account the grid just
/// authenticated is precisely an id it should be able to name.
///
/// The record is the shape a grid sends for an agent who has never set a custom
/// display name: `display_name` equal to the legacy name and
/// `is_display_name_default` true. `username` is the SLID form — dotted and
/// lowercase, with the `Resident` last name elided, as Second Life does.
fn register_account_display_name(sim: &mut SimSession, account: &Account) {
    sim.set_display_name(
        crate::world::AvatarIdentity::new(
            account.agent_id,
            &account.config.first_name,
            &account.config.last_name,
        )
        .display_name_record(),
    );
}

/// The Current Outfit Folder's preferred type.
const FOLDER_TYPE_CURRENT_OUTFIT: i8 = 46;

/// What the flavour decides about a login response, resolved once at start.
#[derive(Debug, Clone)]
struct LoginPolicy<'grid> {
    /// Whether the response describes the account's entitlements
    /// ([`ImitatedGrid::describes_account_entitlements`]).
    account_entitlements: bool,
    /// The fields sent or omitted whatever was asked for
    /// ([`ImitatedGrid::login_fields`]).
    fields: crate::imitates::LoginFields,
    /// Every subscription package the grid describes.
    packages: &'grid BTreeMap<String, sl_proto::AccountBenefits>,
    /// The home the account set, and its region's handle; `None` until it
    /// has set one.
    home: Option<(sl_wire::RegionHandle, crate::agent_requests::StoredHome)>,
    /// The grid's calendar time, as whole UNIX seconds.
    seconds_since_epoch: i64,
}

/// Fills the optional login-response fields the fixtures can answer:
/// names, region placement, and the inventory/library skeletons derived
/// from the session's trees.
fn enrich_success(
    success: &mut LoginSuccess,
    account: &Account,
    region: &RegionEntry,
    sim: &SimSession,
    policy: LoginPolicy<'_>,
) {
    let LoginPolicy {
        account_entitlements,
        fields,
        packages,
        home,
        seconds_since_epoch,
    } = policy;
    success.first_name = Some(account.config.first_name.clone());
    success.last_name = Some(account.config.last_name.clone());
    success.region_x = region.config.grid_x.checked_mul(256);
    success.region_y = region.config.grid_y.checked_mul(256);
    if fields.region_size {
        success.region_size_x = Some(256);
        success.region_size_y = Some(256);
    }
    // Both grids send the facing at the start location, and OpenSim also
    // names home: the one the account set, and until it has, the spot it
    // lands on when nothing else was asked for.
    let arrival = sim.arrival_position();
    let facing = sl_wire::Direction::new(arrival.look_at.x, arrival.look_at.y, arrival.look_at.z);
    success.look_at = Some(facing);
    if fields.home {
        success.home = Some(home.map_or_else(
            || sl_wire::HomeLocation {
                region_handle: region.handle(),
                position: arrival.position,
                look_at: facing,
            },
            |(region_handle, home)| sl_wire::HomeLocation {
                region_handle,
                position: home.position,
                look_at: sl_wire::Direction::new(home.look_at.x, home.look_at.y, home.look_at.z),
            },
        ));
    }
    // Both grids send it, asked for or not: a fixed figure on OpenSim, the
    // account package's own limit on Second Life.
    success.max_agent_groups = fields.max_agent_groups.or_else(|| {
        packages
            .get(&account.config.package)
            .and_then(|benefits| u32::try_from(benefits.group_membership_limit).ok())
    });
    // `agent_access` is **not** the account's preference or its ceiling: aditi
    // sent `M` on three runs whose ceiling *and* preference were both `A`
    // (2026-09-08), and OpenSim's login service hard-codes the same `M` for
    // every avatar. Sending the preference here, which is the reading its name
    // invites, is what the first attempt did and it disagreed with every aditi
    // run.
    //
    // Two readings survive the measurement, and `login-handshake` records the
    // figure that separates them:
    //
    //   * a **clearance** rather than an entitlement — what the account is
    //     cleared for, against what its type permits. A beta account that has
    //     never been age-verified is cleared to Moderate and entitled to Adult,
    //     exactly the measured `M`/`A`, and the same axis carried the pre-2010
    //     Teen Grid restriction.
    //   * the **start region's own rating**, nothing to do with the account.
    //
    // The aditi run cannot tell them apart, because that avatar's start region
    // is itself Mature (`start_region_maturity`, recorded beside the account
    // fields for exactly this reason). What it does rule out is "vestigial
    // constant": the value coincides with something rather than sitting where it
    // was left. A login at a differently-rated region, or an age-verified
    // avatar, separates the two in one run.
    //
    // Under either reading neither grid derives it from the account config, so
    // it is not per-account on either flavour — and if the region reading wins,
    // this should follow `region` rather than the ceiling. Parked rather than
    // chased: roadmap `protocol-agent-access-meaning` (deferred) says what would
    // settle it, and nothing is blocked on the answer.
    let ceiling = account.config.maturity_ceiling;
    if account_entitlements {
        // Second Life: the measured `M`, clamped down when the account could not
        // hold it — `M` beneath a `PG` ceiling is the one pair no grid could
        // produce, whichever rule generates the value.
        let cleared = if Maturity::Mature.permitted_by(ceiling) {
            Maturity::Mature
        } else {
            ceiling
        };
        success.agent_access = cleared.to_login_access().map(str::to_owned);
        success.agent_access_max = ceiling.to_login_access().map(str::to_owned);
        // The preference, which only this flavour sends. A preference above the
        // ceiling is not a state a grid lets exist, so it is clamped rather than
        // forwarded: a test that sets an impossible pair should meet the grid's
        // answer to it, not have the impossible pair handed to the client as if
        // a real grid had sent it.
        let preference = match account.config.preferred_maturity {
            Some(preference) if preference.permitted_by(ceiling) => preference,
            _clamped_or_unset => ceiling,
        };
        success.agent_region_access = preference.to_login_access().map(str::to_owned);

        // What this account may do, and what every other tier would grant. Both
        // are sent: a viewer that got only the account's own package would warn
        // at startup, because the reference parse insists on seeing at least
        // `Base` and `Premium` described.
        success.account_type = Some(account.config.package.clone());
        success.account_level_benefits = packages
            .get(&account.config.package)
            .map(crate::benefits::to_llsd);
        success.premium_packages = Some(crate::benefits::packages_to_llsd(packages));
    } else {
        // OpenSim: literally these two, for every avatar, whatever the account
        // config says. Honouring a ceiling here would model a grid that does not
        // exist and would make a restricted account *look* supported on the
        // flavour that cannot express one.
        success.agent_access = Some("M".to_owned());
        success.agent_access_max = Some("A".to_owned());
    }
    // No `voice-config` section on either flavour: aditi sends none even when
    // the request asks for the option, and a stock OpenSim none at all
    // (`login-options`, 2026-10-04). The backend is named in
    // `SimulatorFeatures` instead.
    success.start_location = Some("last".to_owned());
    success.seconds_since_epoch = Some(seconds_since_epoch);

    let (roots, skeleton) = skeleton_of(sim.agent_inventory());
    success.inventory_root = roots.first().copied();
    success.inventory_skeleton = skeleton;
    let (lib_roots, lib_skeleton) = skeleton_of(sim.library_inventory());
    success.library_root = lib_roots.first().copied();
    success.library_skeleton = lib_skeleton;
    // Both grids name the library's owner, which is who a viewer fetches the
    // library's contents as.
    success.library_owner = Some(crate::scenario::library_owner());
    // The content sections, as each grid was measured sending them. The
    // Current Outfit Folder's version is what Second Life names in
    // `cof_version`.
    let cof_version = success
        .inventory_skeleton
        .iter()
        .find(|folder| folder.type_default == FOLDER_TYPE_CURRENT_OUTFIT)
        .map_or(1, |folder| folder.version);
    let now = success.seconds_since_epoch.unwrap_or(0);
    fields.sections.fill(success, now, cof_version);
}

/// Derives the login-response skeleton from an inventory tree: the root
/// folder ids (parent `None`) and every folder as a [`SkeletonFolder`].
fn skeleton_of(
    tree: &sl_proto::SimInventoryTree,
) -> (Vec<sl_types::key::InventoryFolderKey>, Vec<SkeletonFolder>) {
    let mut roots = Vec::new();
    let mut skeleton = Vec::new();
    for folder in tree.folders() {
        if folder.parent_id.is_none() {
            roots.push(folder.folder_id);
        }
        skeleton.push(SkeletonFolder {
            folder_id: folder.folder_id,
            parent_id: folder
                .parent_id
                .unwrap_or_else(|| sl_types::key::InventoryFolderKey::from(Uuid::nil())),
            name: folder.name.clone(),
            type_default: folder.folder_type,
            version: folder.version,
        });
    }
    (roots, skeleton)
}

/// Configures and starts a [`FakeGrid`].
pub struct FakeGridBuilder {
    /// The accounts allowed to log in.
    accounts: Vec<AccountConfig>,
    /// The regions the grid serves (first = default start region).
    regions: Vec<RegionConfig>,
    /// The grid-wide scenario, unless a region overrides it.
    scenario: Scenario,
    /// The login policy gates.
    gates: LoginGates,
    /// Whether the grid starts holding a stale presence (see the builder
    /// method).
    stale_presence: bool,
    /// The `EventQueueGet` hold before the 502 re-poll answer.
    eq_hold: Duration,
    /// See [`FakeGridBuilder::link_latency`].
    link_latency: Duration,
    /// An override for the handover arrival budget (see the builder method).
    handover_timeout: Option<Duration>,
    /// An override for the circuit inactivity timeout (see the builder
    /// method).
    inactivity_timeout: Option<Duration>,
    /// The TCP port to bind, `0` for an ephemeral one.
    http_port: u16,
    /// The grid's self-description.
    identity: GridIdentity,
    /// The economy helper policy and price list, or `None` to follow
    /// [`imitates`](Self::imitates).
    economy: Option<EconomyConfig>,
    /// The subscription packages described at login, or `None` for the measured
    /// Second Life table.
    packages: Option<BTreeMap<String, sl_proto::AccountBenefits>>,
    /// The live grid this one imitates, which every knob below that is `None`
    /// takes its answer from ([`ImitatedGrid`]).
    imitates: ImitatedGrid,
    /// What a take's object asset is worth to a viewer, or `None` to follow
    /// [`imitates`](Self::imitates).
    object_assets: Option<ObjectAssetPolicy>,
    /// Whether the login response is trimmed to the request's `options`, or
    /// `None` to follow [`imitates`](Self::imitates).
    honor_options: Option<bool>,
    /// Whether `SimulatorFeatures` carries the `OpenSimExtras` block, or
    /// `None` to follow [`imitates`](Self::imitates).
    open_sim_extras: Option<bool>,
    /// The script syntax every region advertises and serves, or `None` to
    /// follow [`imitates`](Self::imitates).
    lsl_syntax: Option<LslSyntaxPolicy>,
    /// The spatial-voice backend every region serves, or `None` to follow
    /// [`imitates`](Self::imitates).
    voice_backend: Option<VoiceBackend>,
    /// How the deprecated UDP inventory fetch is answered, or `None` to follow
    /// [`imitates`](Self::imitates).
    legacy_udp_inventory: Option<LegacyUdpInventory>,
    /// Whether an update completion names the item it rewrote, or `None` to
    /// follow [`imitates`](Self::imitates).
    update_completion_item: Option<UpdateCompletionItem>,
    /// How a created inventory item is announced, or `None` to follow
    /// [`imitates`](Self::imitates).
    inventory_announcement: Option<InventoryAnnouncement>,
    /// How an uploaded item is announced, or `None` to follow
    /// [`imitates`](Self::imitates).
    upload_announcements: Option<UploadAnnouncements>,
    /// Who composites this grid's avatars, or `None` to follow
    /// [`imitates`](Self::imitates).
    bakes: Option<BakePolicy>,
    /// Where the central bake service reads the character assets, or `None`
    /// for the vendored directory.
    character_dir: Option<PathBuf>,
    /// Builder-registered map tiles.
    map_tiles: MapTileStore,
    /// What answers a script's HTTP request off the grid.
    http_responder: Arc<dyn crate::script_http::HttpResponder>,
    /// The friendships between accounts, each pair of `First Last` names.
    friendships: Vec<[(String, String); 2]>,
    /// The groups the grid holds from its start.
    groups: Vec<crate::groups::GroupConfig>,
    /// The rest of the grid a search index knows of
    /// ([`directory`](Self::directory)).
    directory: crate::directory::DirectoryListings,
    /// The identifier source (random unless seeded).
    minter: IdMinter,
    /// The clock every session machine is stamped from (the system clock
    /// unless [`FakeGridBuilder::clock`] replaced it).
    clock: Now,
    /// The calendar instant the grid's wall clock starts at, when one was
    /// named ([`FakeGridBuilder::epoch`]) or the grid is seeded; the
    /// machine's time at the start otherwise.
    epoch: Option<std::time::SystemTime>,
}

impl std::fmt::Debug for FakeGridBuilder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeGridBuilder")
            .field("accounts", &self.accounts)
            .field("regions", &self.regions)
            .field("scenario", &self.scenario)
            .field("gates", &self.gates)
            .field("stale_presence", &self.stale_presence)
            .field("imitates", &self.imitates)
            // The derived knobs print as `None` until something overrides one,
            // which is what to look at first when a grid behaves like the other
            // one: an override outranks the flavour above.
            .field("honor_options", &self.honor_options)
            .field("object_assets", &self.object_assets)
            .field("open_sim_extras", &self.open_sim_extras)
            .field(
                "lsl_syntax",
                &self.lsl_syntax.as_ref().map(|policy| match policy {
                    LslSyntaxPolicy::Serve(document) => Some(document.id()),
                    LslSyntaxPolicy::Withhold => None,
                }),
            )
            .field("voice_backend", &self.voice_backend)
            .field("legacy_udp_inventory", &self.legacy_udp_inventory)
            .field("inventory_announcement", &self.inventory_announcement)
            .field("upload_announcements", &self.upload_announcements)
            .field("bakes", &self.bakes)
            .field("eq_hold", &self.eq_hold)
            .field("link_latency", &self.link_latency)
            .field("handover_timeout", &self.handover_timeout)
            .field("inactivity_timeout", &self.inactivity_timeout)
            .field("http_port", &self.http_port)
            .field("identity", &self.identity)
            .field("economy", &self.economy)
            .field("legacy_udp_inventory", &self.legacy_udp_inventory)
            .field("map_tiles", &self.map_tiles)
            .field("http_responder", &self.http_responder)
            .field("minter", &self.minter)
            .field("clock", &"<closure>")
            .finish()
    }
}

impl Default for FakeGridBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeGridBuilder {
    /// Mint every identifier — session ids, capability tokens, circuit codes,
    /// defaulted agent and region ids — from a seeded stream, so two grids
    /// built from the same seed and content produce the same identifiers in
    /// the same order.
    #[must_use]
    pub fn deterministic(mut self, seed: u64) -> Self {
        self.minter = IdMinter::seeded(seed);
        // The calendar too: a time read off the machine would be the one
        // stamp two runs never agreed on.
        if self.epoch.is_none() {
            self.epoch = std::time::UNIX_EPOCH
                .checked_add(Duration::from_secs(crate::time::SEEDED_EPOCH_SECONDS));
        }
        self
    }

    /// Starts the grid's wall clock at `epoch`: the calendar time it stamps
    /// into a login, a time message, an instant message, a group notice and
    /// an access pass, from which it moves as the grid's clock does
    /// ([`crate::time::WallClock`]). The machine's time at the start unless
    /// named, or [`crate::time::SEEDED_EPOCH_SECONDS`] on a seeded grid.
    #[must_use]
    pub const fn epoch(mut self, epoch: std::time::SystemTime) -> Self {
        self.epoch = Some(epoch);
        self
    }

    /// Draws every grid-side instant from `clock` instead of the system one.
    ///
    /// A test that pauses tokio's timer passes
    /// [`crate::time::tokio_clock`], so the session machines stamp their
    /// deadlines on the same clock the timer tasks sleep on.
    #[must_use]
    pub fn clock(mut self, clock: Now) -> Self {
        self.clock = clock;
        self
    }

    /// A builder with no accounts, no regions, the stock scenario, no login
    /// gates, and a 30 s event-queue hold on an ephemeral port — imitating
    /// [`ImitatedGrid`]'s default, which is Second Life.
    #[must_use]
    pub fn new() -> Self {
        Self {
            accounts: Vec::new(),
            regions: Vec::new(),
            scenario: Scenario::default(),
            minter: IdMinter::default(),
            clock: system_clock(),
            epoch: None,
            gates: LoginGates::default(),
            stale_presence: false,
            eq_hold: Duration::from_secs(30),
            link_latency: Duration::ZERO,
            handover_timeout: None,
            inactivity_timeout: None,
            http_port: 0,
            identity: GridIdentity::default(),
            economy: None,
            packages: None,
            imitates: ImitatedGrid::default(),
            object_assets: None,
            honor_options: None,
            open_sim_extras: None,
            lsl_syntax: None,
            voice_backend: None,
            legacy_udp_inventory: None,
            update_completion_item: None,
            inventory_announcement: None,
            upload_announcements: None,
            bakes: None,
            character_dir: None,
            map_tiles: MapTileStore::default(),
            http_responder: Arc::new(crate::script_http::NoResponder),
            friendships: Vec::new(),
            groups: Vec::new(),
            directory: crate::directory::DirectoryListings::default(),
        }
    }

    /// Adds an account.
    #[must_use]
    pub fn account(mut self, account: AccountConfig) -> Self {
        self.accounts.push(account);
        self
    }

    /// Grants estate powers to the already-added account named
    /// `first` / `last`, answering whether one was found.
    ///
    /// Not `#[must_use]`-chained like the rest of the builder because it
    /// *addresses* an account rather than adding one: a caller building the
    /// account itself says [`AccountConfig::estate_manager`] there, and this is
    /// for the caller that only has a name (the binary's `--estate-manager`).
    pub fn grant_estate_powers(&mut self, first: &str, last: &str) -> bool {
        let mut granted = false;
        for account in &mut self.accounts {
            if account.first_name == first && account.last_name == last {
                account.estate_manager = true;
                granted = true;
            }
        }
        granted
    }

    /// Makes the accounts `first last` and `other_first other_last` friends,
    /// each letting the other see it online and on the map: each one's login
    /// response lists the other in its `buddy-list`.
    ///
    /// The friendship is where the grid's friendship service starts from:
    /// each is told when the other comes and goes, and may end it
    /// ([`crate::social`]).
    #[must_use]
    pub fn friends(
        mut self,
        (first, last): (&str, &str),
        (other_first, other_last): (&str, &str),
    ) -> Self {
        self.friendships.push([
            (first.to_owned(), last.to_owned()),
            (other_first.to_owned(), other_last.to_owned()),
        ]);
        self
    }

    /// Adds a group the grid holds from its start: founded by its founder,
    /// who owns it, with its other members in its Everyone role.
    #[must_use]
    pub fn group(mut self, group: crate::groups::GroupConfig) -> Self {
        self.groups.push(group);
        self
    }

    /// Lists the rest of the grid: the residents, groups, regions, parcels
    /// and events a grid-wide search index knows of that this grid simulates
    /// nothing of. A grid whose search has such an index
    /// ([`DirectoryPolicy::rest_of_grid`](crate::DirectoryPolicy::rest_of_grid))
    /// finds them in search, shows their regions on the world map and answers
    /// a listing request for their parcels; one without never sees them.
    /// A later call replaces an earlier one.
    #[must_use]
    pub fn directory(mut self, listings: crate::directory::DirectoryListings) -> Self {
        self.directory = listings;
        self
    }

    /// Adds a region.
    #[must_use]
    pub fn region(mut self, region: RegionConfig) -> Self {
        self.regions.push(region);
        self
    }

    /// Replaces the grid-wide scenario.
    #[must_use]
    pub fn scenario(mut self, scenario: Scenario) -> Self {
        self.scenario = scenario;
        self
    }

    /// Sets the login policy gates (ToS, critical message, redirect,
    /// already-logged-in).
    #[must_use]
    pub fn gates(mut self, gates: LoginGates) -> Self {
        self.gates = gates;
        self
    }

    /// Starts the grid holding **one stale presence**: the next login that
    /// would otherwise succeed is refused as already-logged-in, and the
    /// refusal itself clears it, so the attempt after that goes through.
    ///
    /// Distinct from [`LoginGates::already_logged_in`], which refuses *every*
    /// login and is the genuinely-online duplicate. This is the ghost: a prior
    /// session that did not log out cleanly leaves a presence record behind,
    /// and OpenSim's login service marks the grid-user logged out on its way to
    /// returning the rejection — so a client that retries gets in. That
    /// self-clearing refusal is the whole reason a driver may retry an
    /// [`AlreadyLoggedIn`](sl_wire::LoginRejectKind::AlreadyLoggedIn)
    /// rejection at all, and a grid that only ever refuses or only ever accepts
    /// cannot exercise the retry.
    #[must_use]
    pub const fn stale_presence(mut self) -> Self {
        self.stale_presence = true;
        self
    }

    /// Sets the live grid this one imitates where the two disagree
    /// ([`ImitatedGrid`], default Second Life).
    ///
    /// This is the setting to reach for: every divergent behaviour takes its
    /// default from it, so a grid is one grid rather than a mixture. The
    /// per-behaviour setters below still win where they are called — the
    /// flavour is what an unset knob falls back to, not a lock — which is what
    /// a test wanting one deliberate deviation needs.
    #[must_use]
    pub const fn imitates(mut self, grid: ImitatedGrid) -> Self {
        self.imitates = grid;
        self
    }

    /// Overrides whether login responses are trimmed to the request's `options`
    /// list, which otherwise follows [`imitates`](Self::imitates): Second Life
    /// honours the list, OpenSim sends every field whatever was asked for.
    #[must_use]
    pub const fn honor_options(mut self, honor: bool) -> Self {
        self.honor_options = Some(honor);
        self
    }

    /// Overrides whether `SimulatorFeatures` carries the `OpenSimExtras`
    /// block, which otherwise follows [`imitates`](Self::imitates): OpenSim
    /// always sends it, Second Life has no such key.
    ///
    /// Turning it off hides no URL. The map-tile server and the currency
    /// helper base each reach a viewer by a route both grids serve — the login
    /// response's `map-server-url` and `get_grid_info`'s `economy` key.
    #[must_use]
    pub const fn open_sim_extras(mut self, advertise: bool) -> Self {
        self.open_sim_extras = Some(advertise);
        self
    }

    /// Overrides the script syntax every region advertises and serves, which
    /// otherwise follows [`imitates`](Self::imitates): each grid's own
    /// document under the id it advertised for it. A test of how a viewer
    /// copes with no syntax, or with a document it must refuse, sets
    /// [`LslSyntaxPolicy::Withhold`] or a
    /// [`LslSyntaxDocument::at_schema_version`](crate::LslSyntaxDocument::at_schema_version).
    #[must_use]
    pub fn lsl_syntax(mut self, policy: LslSyntaxPolicy) -> Self {
        self.lsl_syntax = Some(policy);
        self
    }

    /// Overrides the spatial-voice backend every region serves, which
    /// otherwise follows [`imitates`](Self::imitates): Second Life is WebRTC,
    /// a stock OpenSim region is [`VoiceBackend::Silent`].
    ///
    /// A scenario whose `setup` enables a backend itself outranks this — the
    /// grid only installs one into a session whose voice store is still empty.
    #[must_use]
    pub const fn voice_backend(mut self, backend: VoiceBackend) -> Self {
        self.voice_backend = Some(backend);
        self
    }

    /// Sets how long an empty `EventQueueGet` poll is held before the 502.
    #[must_use]
    pub const fn event_queue_hold(mut self, hold: Duration) -> Self {
        self.eq_hold = hold;
        self
    }

    /// Delays every datagram by `latency` in **each** direction, so a client
    /// measures a ping round trip of twice that. Zero — the default — delays
    /// nothing.
    ///
    /// A loopback grid answers in a fraction of a millisecond, which no real
    /// grid does: Second Life's beta grid was measured at about 170 ms from
    /// this workspace (`book/src/gridspec/session.md` § Circuits). Everything
    /// a viewer does on a timer the round trip feeds — its retransmission
    /// timeout above all — has only ever run at its floor against a loopback
    /// grid. The capabilities are not delayed: they are HTTP, and their
    /// latency is a different one.
    #[must_use]
    pub const fn link_latency(mut self, latency: Duration) -> Self {
        self.link_latency = latency;
        self
    }

    /// Overrides how long the grid waits for the client to complete its
    /// movement into a teleport destination or across a border, replacing
    /// **both** [`TELEPORT_ARRIVAL_TIMEOUT`](crate::TELEPORT_ARRIVAL_TIMEOUT)
    /// and [`CROSSING_ARRIVAL_TIMEOUT`](crate::CROSSING_ARRIVAL_TIMEOUT).
    ///
    /// For a test that exercises the **failure** path: the real budgets are
    /// tens of seconds, which is right for a viewer on a slow link and wrong
    /// for a suite, and a test nobody runs proves nothing. It changes only how
    /// long the grid is willing to wait, never what it does when the wait ends.
    #[must_use]
    pub const fn handover_timeout(mut self, timeout: Duration) -> Self {
        self.handover_timeout = Some(timeout);
        self
    }

    /// Overrides how long a circuit may go without hearing from its client
    /// before the grid drops it, replacing the value of the imitated grid's
    /// [`circuit_policy`](ImitatedGrid::circuit_policy) (100 s on Second Life,
    /// 60 s on OpenSim).
    ///
    /// For a test that makes a client vanish and waits to see what the grid
    /// tells the others: the measured timeout is the right wait for a census
    /// of the timeout itself and a minute or more of nothing for every other
    /// test. It changes only when the circuit is dropped, never what the grid
    /// does when it is; a client that keeps answering the grid's pings is not
    /// silent, however short the timeout.
    #[must_use]
    pub const fn inactivity_timeout(mut self, timeout: Duration) -> Self {
        self.inactivity_timeout = Some(timeout);
        self
    }

    /// Binds the HTTP listener to a fixed port instead of an ephemeral one.
    #[must_use]
    pub const fn http_port(mut self, port: u16) -> Self {
        self.http_port = port;
        self
    }

    /// Sets how the grid describes itself in `get_grid_info`.
    #[must_use]
    pub fn grid_identity(mut self, identity: GridIdentity) -> Self {
        self.identity = identity;
        self
    }

    /// Overrides the economy helper policy (currency symbol, L$ rate, site
    /// state, upgrade requirements, confirm token) **and the simulator's price
    /// list**, which otherwise follows [`imitates`](Self::imitates).
    ///
    /// The two travel together because they are one
    /// [`EconomyConfig`], so setting this replaces the
    /// flavour's prices as well. To change only the helper half, build from
    /// [`EconomyConfig::for_grid`](crate::EconomyConfig::for_grid) with the
    /// same flavour rather than from
    /// [`EconomyConfig::default`](crate::EconomyConfig::default) — the default
    /// is Second Life's, so `..Default::default()` on an OpenSim-flavoured grid
    /// would quietly hand it Second Life's prices.
    #[must_use]
    pub fn economy(mut self, economy: EconomyConfig) -> Self {
        self.economy = Some(economy);
        self
    }

    /// Overrides the subscription packages the login response describes, which
    /// otherwise are the five `sl-conformance` measured on aditi
    /// ([`second_life_packages`](crate::second_life_packages)).
    ///
    /// Ignored entirely on a grid whose flavour describes no entitlements: an
    /// OpenSim-flavoured grid sends no packages however this is set, because no
    /// OpenSim grid has ever sent any.
    #[must_use]
    pub fn packages(mut self, packages: BTreeMap<String, sl_proto::AccountBenefits>) -> Self {
        self.packages = Some(packages);
        self
    }

    /// Overrides how every session answers the deprecated UDP inventory fetch,
    /// which otherwise follows [`imitates`](Self::imitates): OpenSim serves it
    /// out of the session's inventory tree, Second Life does not have the path
    /// and this grid refuses it out loud.
    #[must_use]
    pub const fn legacy_udp_inventory(mut self, policy: LegacyUdpInventory) -> Self {
        self.legacy_udp_inventory = Some(policy);
        self
    }

    /// Overrides whether an update capability's completion names the item it
    /// rewrote, which otherwise follows [`imitates`](Self::imitates): OpenSim
    /// echoes it, Second Life answers with `new_asset` alone.
    ///
    /// Second Life's is the stricter answer and the default, because a client
    /// that works against a grid which never echoes works against both — and one
    /// that depends on the echo has to fail here rather than in front of a
    /// person. Set it to [`UpdateCompletionItem::Echoed`] to be the lenient grid
    /// on purpose, which is what a run imitating OpenSim wants.
    #[must_use]
    pub const fn update_completion_item(mut self, policy: UpdateCompletionItem) -> Self {
        self.update_completion_item = Some(policy);
        self
    }

    /// Overrides how a created inventory item is announced, which otherwise
    /// follows [`imitates`](Self::imitates): both live grids send the legacy
    /// UDP `UpdateCreateInventoryItem` for a derez, so this is how a test asks
    /// for a `BulkUpdateInventory` over the event queue instead.
    #[must_use]
    pub const fn inventory_announcement(mut self, announcement: InventoryAnnouncement) -> Self {
        self.inventory_announcement = Some(announcement);
        self
    }

    /// Overrides how an item a **capability upload** created or rewrote is
    /// announced, which otherwise follows [`imitates`](Self::imitates): both
    /// live grids say nothing after a creation, and after an in-place save
    /// Second Life pushes the legacy UDP `UpdateCreateInventoryItem` while
    /// OpenSim still says nothing.
    ///
    /// Two answers rather than one, because the paths are answered differently
    /// on the same grid;
    /// [`UploadAnnouncements::uniform`](crate::UploadAnnouncements::uniform) is
    /// the shorthand for a grid that should treat them alike.
    ///
    /// Not the same knob as
    /// [`inventory_announcement`](Self::inventory_announcement), and not the
    /// same answer: the two grids swap sides between a take and a save — see
    /// the [`inventory`](crate::inventory) module docs.
    #[must_use]
    pub const fn upload_announcements(mut self, announcements: UploadAnnouncements) -> Self {
        self.upload_announcements = Some(announcements);
        self
    }

    /// Overrides what a take's object asset is worth to a viewer, which
    /// otherwise follows [`imitates`](Self::imitates): Second Life files the
    /// item under a **nil** asset id and leaves the body unfetchable, OpenSim
    /// names a minted id and serves the body under it. Rezzing the item back
    /// into the world works either way.
    #[must_use]
    pub const fn object_assets(mut self, policy: ObjectAssetPolicy) -> Self {
        self.object_assets = Some(policy);
        self
    }

    /// Overrides who composites this grid's avatars, which otherwise follows
    /// [`imitates`](Self::imitates): Second Life central-bakes, a stock OpenSim
    /// region leaves it to each viewer.
    ///
    /// All four advertisements move together ([`BakePolicy`]) — the appearance
    /// service, the central-bake protocol bit, the `AppearanceData` block and
    /// the `UpdateAvatarAppearance` capability — because a grid that moves
    /// fewer than all four leaves avatars cloud-shaped without saying so.
    #[must_use]
    pub const fn bakes(mut self, policy: BakePolicy) -> Self {
        self.bakes = Some(policy);
        self
    }

    /// Where the central bake service reads the character assets
    /// (`avatar_lad.xml`, `avatar_skeleton.xml` and the static layer TGAs of a
    /// Linden `character/` directory), which otherwise are the vendored
    /// `viewer-assets/character/` this crate was built beside. A directory
    /// that does not hold them leaves the grid baking its fixture's solid
    /// placeholders, with a warning.
    #[must_use]
    pub fn character_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.character_dir = Some(dir.into());
        self
    }

    /// Registers a world-map tile served at `map-<zoom>-<x>-<y>-objects.jpg`
    /// under the login URI. Every configured region gets a stock zoom-1 tile
    /// unless one is registered here.
    #[must_use]
    pub fn map_tile(mut self, tile: MapTileRef, jpeg: impl Into<Bytes>) -> Self {
        self.map_tiles.insert(tile, jpeg.into());
        self
    }

    /// What answers a script's `llHTTPRequest` to an address that is not one
    /// of the grid's own URLs: by default [`crate::script_http::NoResponder`],
    /// which fails every one, saying why, so nothing leaves the process.
    #[must_use]
    pub fn http_responder(mut self, responder: Arc<dyn crate::script_http::HttpResponder>) -> Self {
        self.http_responder = responder;
        self
    }

    /// Starts the grid: binds the HTTP listener, registers accounts and
    /// regions, and spawns the accept loop.
    ///
    /// # Errors
    ///
    /// Returns a [`Error`] when the configuration is inconsistent
    /// (no regions, duplicate names, unknown start region) or the listener
    /// cannot bind.
    pub async fn start(mut self) -> Result<FakeGrid, Error> {
        if self.regions.is_empty() {
            return Err(Error::NoRegions);
        }
        // A scripted avatar is an account like any other, registered after
        // the builder's own so a seeded grid mints those the ids it did before.
        let mut scripted = Vec::new();
        for region in &mut self.regions {
            for mut avatar in std::mem::take(&mut region.scripted_avatars) {
                if avatar.account.start_region.is_none() {
                    avatar.account.start_region = Some(region.name.clone());
                }
                self.accounts.push(avatar.account.clone());
                scripted.push(avatar);
            }
        }
        check_duplicates(&self.accounts, &self.regions)?;
        check_heartbeats(&self.regions)?;
        let minter = self.minter.clone();
        let wall = crate::time::WallClock::starting_at(
            Arc::clone(&self.clock),
            self.epoch.unwrap_or_else(std::time::SystemTime::now),
        );
        for account in &self.accounts {
            if let Some(region) = &account.start_region
                && !self.regions.iter().any(|entry| entry.name == *region)
            {
                return Err(Error::UnknownStartRegion {
                    account: format!("{} {}", account.first_name, account.last_name),
                    region: region.clone(),
                });
            }
        }

        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, self.http_port)).await?;
        let http_port = listener.local_addr()?.port();
        // The asset host: a second listener, since its root is the URL and
        // the first listener's root is the login.
        let asset_listener = match self.imitates.asset_host() {
            crate::imitates::AssetHost::ItsOwn => {
                Some(TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?)
            }
            crate::imitates::AssetHost::TheSimulators => None,
        };
        let asset_host = match &asset_listener {
            Some(listener) => {
                let authority = format!("127.0.0.1:{}", listener.local_addr()?.port());
                let surface =
                    sl_proto::AssetCaps::at_the_root(format!("http://{authority}/").parse()?)
                        .with_http_policy(self.imitates.asset_http_policy());
                Some(surface)
            }
            None => None,
        };
        let login_uri: url::Url = format!("http://127.0.0.1:{http_port}/").parse()?;
        let (shutdown_tx, _) = watch::channel(false);
        let (logins_tx, _) = broadcast::channel(LOGINS_CHANNEL_CAPACITY);
        let (economy_tx, _) = broadcast::channel(LOGINS_CHANNEL_CAPACITY);
        let (teleports_tx, _) = broadcast::channel(LOGINS_CHANNEL_CAPACITY);
        let (crossings_tx, _) = broadcast::channel(LOGINS_CHANNEL_CAPACITY);
        let mut map_tiles = self.map_tiles;
        map_tiles.imitate(&self.imitates.map_policy());
        for region in &self.regions {
            map_tiles.seed_region(region.grid_x, region.grid_y);
        }
        let grid_info = grid_info_of(&self.identity, &login_uri);

        let regions = self
            .regions
            .into_iter()
            .enumerate()
            .map(|(index, config)| {
                let region_id = config.region_id.unwrap_or_else(|| minter.uuid());
                let scenario = config
                    .scenario
                    .clone()
                    .unwrap_or_else(|| self.scenario.clone());
                let mut fixtures = scenario.world.clone();
                for parcel in &mut fixtures.parcels {
                    self.imitates.parcel_policy().dress(parcel);
                }
                let capacity = config
                    .capacity
                    .unwrap_or_else(|| self.imitates.region_capacity(config.product));
                capacity.allot(&mut fixtures.parcels);
                fixtures.capacity = Some(capacity);
                fixtures.properties = self.imitates.properties_policy();
                fixtures.rez = self.imitates.rez_policy();
                fixtures.sits = self.imitates.sit_policy();
                fixtures.edit = self.imitates.edit_policy();
                fixtures.linking = self.imitates.link_policy();
                fixtures.contents = self.imitates.contents_policy();
                fixtures.media = self.imitates.media_policy();
                fixtures.material = self.imitates.material_policy();
                fixtures.changes = self.imitates.change_policy();
                fixtures.crossing.policy = self.imitates.object_crossing_policy();
                fixtures.relays = self.imitates.relay_policy();
                fixtures.presence = self.imitates.presence_policy();
                fixtures.stream = self.imitates.object_stream_policy();
                // What the region starts with has stood unchanged as long as
                // the region has, for all a viewer can tell.
                crate::updates::settle(&mut fixtures);
                fixtures.attachments = self.imitates.attachment_policy();
                // Each region mints from a range of its own, as a live grid's
                // regions do not share one: an object that moves between two
                // is not handed the number it had in the other by chance.
                fixtures.mint_above(region_id_base(index));
                fixtures.scripts = self.imitates.script_compile_policy();
                fixtures.chat = self.imitates.chat_policy();
                fixtures.region_info = self.imitates.region_info_policy();
                fixtures.touches = crate::touches::Touches::new(self.imitates.touch_policy());
                fixtures.physics = crate::physics::Physics::new(self.imitates.physics_policy());
                fixtures.wall = wall.clone();
                fixtures.script_instances = crate::scripts::RegionScripts::new(
                    config.heartbeat.step,
                    self.imitates.script_engine(),
                    // The region's id, minted from the grid's seed: a seeded
                    // grid's scripts draw the same numbers, and the seeded
                    // id stream is not moved on by a draw of its own.
                    u64::try_from(region_id.as_u128() & u128::from(u64::MAX)).unwrap_or(1),
                );
                if let Some(ossl) = &config.ossl {
                    for ignored in &ossl.ignored {
                        tracing::warn!(region = %config.name, %ignored, "an [OSSL] setting OpenSim would ignore");
                    }
                    fixtures.script_instances.set_ossl(ossl.clone());
                }
                let world = Arc::new(parking_lot::Mutex::new(fixtures));
                let (changes, _) = broadcast::channel(REGION_CHANGES_CHANNEL_CAPACITY);
                let heartbeat = crate::heartbeat::Heartbeat::new(
                    config.heartbeat,
                    self.imitates.arrival_policy().stats_interval,
                    (self.clock)(),
                );
                RegionEntry {
                    config,
                    region_id,
                    scenario,
                    world,
                    changes,
                    heartbeat,
                }
            })
            .collect::<Vec<RegionEntry>>();
        // One asset store for the whole grid, folded from every region's
        // fixture in builder order (a later region wins a colliding id). A
        // viewer fetches every asset over its **root** region's capability,
        // including ids only a neighbour's content references, so a per-region
        // store would 404 exactly the textures a border crossing needs.
        let assets = GridAssets::default();
        for region in &regions {
            assets.extend(&region.scenario.assets);
            for held in &region.scenario.held_objects {
                assets.insert_held_object(held, (self.clock)());
            }
        }
        // The world map is the same catalogue for every session, and the
        // region table never changes after start, so it is built once here
        // rather than per login.
        let directory_policy = self.imitates.directory_policy();
        let mut map = crate::world_map::catalogue(&regions);
        if directory_policy.rest_of_grid {
            map.extend(self.directory.map_blocks());
        }
        let map: Arc<[sl_proto::MapRegionInfo]> = map.into();
        let worlds: Arc<[(RegionHandle, crate::world::RegionWorld)]> = regions
            .iter()
            .map(|region| (region.handle(), Arc::clone(&region.world)))
            .collect();
        let accounts: Vec<Account> = self
            .accounts
            .into_iter()
            .map(|config| Account::register(config, &minter))
            .collect();
        let friendships = self
            .friendships
            .iter()
            .map(|pair| {
                let [one, other] = pair.clone().map(|(first, last)| {
                    accounts
                        .iter()
                        .find(|account| {
                            account.config.first_name == first && account.config.last_name == last
                        })
                        .map(|account| account.agent_id)
                        .ok_or(Error::UnknownFriend {
                            account: format!("{first} {last}"),
                        })
                });
                Ok((one?, other?))
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let agent_named = |(first, last): &(String, String)| {
            accounts
                .iter()
                .find(|account| {
                    account.config.first_name == *first && account.config.last_name == *last
                })
                .map(|account| account.agent_id)
                .ok_or(Error::UnknownGroupMember {
                    account: format!("{first} {last}"),
                })
        };
        let stock_groups = self
            .groups
            .into_iter()
            .map(|group| {
                let founder = agent_named(&group.founder)?;
                let members = group
                    .members
                    .iter()
                    .map(agent_named)
                    .collect::<Result<Vec<_>, Error>>()?;
                Ok((group, founder, members))
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let groups_policy = self.imitates.groups_policy();
        let groups = {
            let minter = minter.clone();
            crate::groups::GroupStore::with_groups(stock_groups, &groups_policy, &move || {
                minter.uuid()
            })
        };
        let estate_owner = accounts
            .iter()
            .find(|account| account.config.estate_manager)
            .map_or_else(|| AgentKey::from(Uuid::nil()), |account| account.agent_id);
        let bakes = self.bakes.unwrap_or_else(|| self.imitates.bakes());
        // Only a grid that bakes reads the character assets.
        let bake_service = if bakes == BakePolicy::ServerSide {
            crate::bake_service::BakeService::new(
                &self
                    .character_dir
                    .clone()
                    .unwrap_or_else(crate::bake_service::default_character_dir),
            )
        } else {
            crate::bake_service::BakeService::default()
        };
        let profiles = crate::profiles::ProfileStore::with_accounts(&accounts);
        let core = Arc::new(GridCore {
            accounts,
            social: parking_lot::Mutex::new(crate::social::Social::with_friendships(&friendships)),
            friends_policy: self.imitates.friends_policy(),
            messages: parking_lot::Mutex::new(crate::messages::Messages::default()),
            im_policy: self.imitates.im_policy(),
            gifts: parking_lot::Mutex::new(crate::gifts::Gifts::default()),
            gift_policy: self.imitates.gift_policy(),
            groups: parking_lot::Mutex::new(groups),
            homes: crate::agent_requests::Homes::default(),
            arrivals: crate::arrival_preferences::ArrivalRecord::default(),
            worn_outfits: crate::attachments::WornOutfits::default(),
            inventories: crate::inventory::Inventories::default(),
            active_gestures: crate::notecards::ActiveGestures::default(),
            groups_policy,
            chat_sessions: parking_lot::Mutex::default(),
            profiles: parking_lot::Mutex::new(profiles),
            profiles_policy: self.imitates.profiles_policy(),
            mutes: parking_lot::Mutex::new(crate::mutes::MuteStore::default()),
            mutes_policy: self.imitates.mutes_policy(),
            directory_policy,
            directory: self.directory,
            estate_owner,
            regions,
            gates: self.gates,
            stale_presence: AtomicBool::new(self.stale_presence),
            // Each derived knob resolves here, once: an explicit setter wins,
            // and anything left unset is whatever the grid being imitated does.
            honor_options: self
                .honor_options
                .unwrap_or_else(|| self.imitates.honors_login_options()),
            minter: minter.clone(),
            assets,
            object_assets: self
                .object_assets
                .unwrap_or_else(|| self.imitates.object_assets()),
            open_sim_extras: self
                .open_sim_extras
                .unwrap_or_else(|| self.imitates.advertises_open_sim_extras()),
            stock_features: self.imitates.stock_simulator_features(),
            lsl_syntax: self
                .lsl_syntax
                .unwrap_or_else(|| self.imitates.lsl_syntax()),
            account_entitlements: self.imitates.describes_account_entitlements(),
            login_fields: self.imitates.login_fields(),
            login_refusals: self.imitates.login_refusals(),
            withheld_capabilities: self.imitates.withheld_capabilities(),
            parcel_policy: self.imitates.parcel_policy(),
            sit_policy: self.imitates.sit_policy(),
            animation_policy: self.imitates.animation_policy(),
            estate_policy: self.imitates.estate_policy(),
            asset_http: self.imitates.asset_http_policy(),
            new_file: self.imitates.new_file_policy(),
            display_name_style: self.imitates.display_name_style(),
            land_products: self.imitates.land_products(),
            preferences_style: self.imitates.preferences_style(),
            release_notes_style: self.imitates.release_notes_style(),
            ledger: parking_lot::Mutex::new(crate::money::Ledger::new(
                self.imitates.upload_funds(),
            )),
            money_policy: self.imitates.money_policy(),
            asset_host,
            map_policy: self.imitates.map_policy(),
            environment_change_reply: self.imitates.environment_change_reply(),
            attachment_resources_label: self.imitates.attachment_resources_label(),
            logout_reply: self.imitates.logout_reply(),
            circuit_policy: {
                let mut policy = self.imitates.circuit_policy();
                if let Some(timeout) = self.inactivity_timeout {
                    policy.link.inactivity_timeout = timeout;
                }
                policy
            },
            arrival_policy: self.imitates.arrival_policy(),
            teleport_policy: self.imitates.teleport_policy(),
            neighbour_policy: self.imitates.neighbour_policy(),
            imitated: self.imitates,
            stock_day: self.imitates.stock_day(),
            packages: self
                .packages
                .unwrap_or_else(crate::benefits::second_life_packages),
            voice_backend: self
                .voice_backend
                .unwrap_or_else(|| self.imitates.voice_backend()),
            wall,
            clock: self.clock,
            eq_hold: self.eq_hold,
            link_latency: self.link_latency,
            handover_timeout: self.handover_timeout,
            http_port,
            login_uri,
            identity: self.identity,
            grid_info,
            economy: self
                .economy
                .unwrap_or_else(|| EconomyConfig::for_grid(self.imitates)),
            legacy_udp_inventory: self
                .legacy_udp_inventory
                .unwrap_or_else(|| self.imitates.legacy_udp_inventory()),
            update_completion_item: self
                .update_completion_item
                .unwrap_or_else(|| self.imitates.update_completion_item()),
            inventory_dialect: self.imitates.inventory_dialect(),
            inventory_announcement: self
                .inventory_announcement
                .unwrap_or_else(|| self.imitates.inventory_announcement()),
            upload_announcements: self
                .upload_announcements
                .unwrap_or_else(|| self.imitates.upload_announcements()),
            bakes,
            bake_service,
            // The two halves of `RegionProtocols` compose: the bake policy
            // claims the central-bake bit (and an explicit `bakes` override
            // moves it), the flavour claims everything else it sets — today
            // OpenSim's "more than 6 baked textures".
            region_protocols: self.imitates.region_protocol_bits() | bakes.region_protocol_bits(),
            map_tiles,
            map,
            worlds,
            sessions: Mutex::new(HashMap::new()),
            next_session: AtomicU64::new(1),
            shutdown_tx,
            logins_tx,
            economy_tx,
            teleports_tx,
            crossings_tx,
            script_faults: Taps::default(),
            stubbed_calls: Taps::default(),
            experience_stores: parking_lot::Mutex::new(BTreeMap::new()),
            script_http: parking_lot::Mutex::new(crate::script_http::ScriptHttp::new(
                self.http_responder,
            )),
        });
        tokio::spawn(crate::http_service::run_http(
            Arc::clone(&core),
            listener,
            crate::http_service::Host::Grid,
        ));
        if let Some(asset_listener) = asset_listener {
            tokio::spawn(crate::http_service::run_http(
                Arc::clone(&core),
                asset_listener,
                crate::http_service::Host::Assets,
            ));
        }
        // Where each region's fellows lie, for an object crossing to one.
        for index in 0..core.regions.len() {
            let offsets = crate::object_crossing::region_offsets(&core, index);
            if let Some(region) = core.region(index) {
                region.world.lock().crossing.regions = offsets;
            }
        }
        // Every region ticks from the start, with or without anybody in it.
        for index in 0..core.regions.len() {
            tokio::spawn(crate::heartbeat::run_heartbeat(Arc::clone(&core), index));
        }
        let scripted = scripted
            .into_iter()
            .map(|avatar| crate::scripted_avatars::spawn(Arc::clone(&core), avatar))
            .collect();
        Ok(FakeGrid { core, scripted })
    }
}

/// Subscribers each told every one of a kind of record, losslessly: unlike a
/// broadcast, a subscriber that falls behind loses nothing, which is what a
/// harness judging a run by them needs.
struct Taps<T>(parking_lot::Mutex<Vec<tokio::sync::mpsc::UnboundedSender<T>>>);

impl<T> Default for Taps<T> {
    fn default() -> Self {
        Self(parking_lot::Mutex::new(Vec::new()))
    }
}

impl<T: Clone> Taps<T> {
    /// A new subscriber, told of every record from now on.
    fn subscribe(&self) -> tokio::sync::mpsc::UnboundedReceiver<T> {
        let (tell, told) = tokio::sync::mpsc::unbounded_channel();
        self.0.lock().push(tell);
        told
    }

    /// Tells every subscriber of `record`, letting go of those whose
    /// receiver has gone.
    fn tell(&self, record: &T) {
        self.0
            .lock()
            .retain(|tell| tell.send(record.clone()).is_ok());
    }
}

/// Broadcast capacity for login notices.
const LOGINS_CHANNEL_CAPACITY: usize = 32;

/// Broadcast capacity for one region's world changes.
///
/// Generous, because a lagging subscriber loses the *oldest* changes and a
/// lost `KillObject` leaves a ghost object standing in one viewer for good.
/// The watchers only ever fall behind a burst of rezzes, and this is deeper
/// than any burst a fixture makes.
const REGION_CHANGES_CHANNEL_CAPACITY: usize = 256;

/// Rejects a region whose clock would never advance: a zero step.
fn check_heartbeats(regions: &[RegionConfig]) -> Result<(), Error> {
    match regions
        .iter()
        .find(|region| region.heartbeat.step.is_zero())
    {
        Some(region) => Err(Error::ZeroHeartbeatStep {
            region: region.name.clone(),
        }),
        None => Ok(()),
    }
}

/// Rejects duplicate account and region names.
fn check_duplicates(accounts: &[AccountConfig], regions: &[RegionConfig]) -> Result<(), Error> {
    let mut seen = std::collections::HashSet::new();
    for account in accounts {
        let name = format!("{} {}", account.first_name, account.last_name);
        if !seen.insert(name.clone()) {
            return Err(Error::Duplicate {
                kind: "account",
                name,
            });
        }
    }
    let mut seen = std::collections::HashSet::new();
    for region in regions {
        if !seen.insert(region.name.clone()) {
            return Err(Error::Duplicate {
                kind: "region",
                name: region.name.clone(),
            });
        }
    }
    Ok(())
}

/// A running loopback fake grid.
pub struct FakeGrid {
    /// The shared core the HTTP endpoints also hold.
    core: Arc<GridCore>,
    /// The avatars the grid logged in itself, in the order their regions
    /// stated them.
    scripted: Vec<crate::scripted_avatars::ScriptedAvatarHandle>,
}

impl FakeGrid {
    /// The avatars the grid logged in itself
    /// ([`RegionConfig::scripted_avatars`]), in the order their regions and
    /// the regions themselves were stated.
    #[must_use]
    pub fn scripted_avatars(&self) -> &[crate::scripted_avatars::ScriptedAvatarHandle] {
        &self.scripted
    }

    /// The scripted avatar called `name` (`First Last`), or `None`.
    #[must_use]
    pub fn scripted_avatar(
        &self,
        name: &str,
    ) -> Option<&crate::scripted_avatars::ScriptedAvatarHandle> {
        self.scripted.iter().find(|avatar| avatar.name() == name)
    }

    /// Every URL the grid's scripts hold (`llRequestURL`), in no particular
    /// order: what a test sends a request from outside to.
    #[must_use]
    pub fn script_urls(&self) -> Vec<String> {
        self.core
            .script_http
            .lock()
            .urls
            .values()
            .map(|granted| granted.url.clone())
            .collect()
    }

    /// The login URI to point a client at (`http://127.0.0.1:<port>/`).
    #[must_use]
    pub fn login_uri(&self) -> url::Url {
        self.core.login_uri.clone()
    }

    /// The bound HTTP port.
    #[must_use]
    pub fn http_port(&self) -> u16 {
        self.core.http_port
    }

    /// The stable agent id minted for an account, if it exists.
    #[must_use]
    pub fn account_agent_id(&self, first_name: &str, last_name: &str) -> Option<AgentKey> {
        self.core
            .accounts
            .iter()
            .find(|account| {
                account.config.first_name == first_name && account.config.last_name == last_name
            })
            .map(|account| account.agent_id)
    }

    /// Subscribes to successful-login notices.
    #[must_use]
    pub fn logins(&self) -> broadcast::Receiver<LoginNotice> {
        self.core.logins_tx.subscribe()
    }

    /// Subscribes to accepted economy-helper purchases.
    #[must_use]
    pub fn economy_events(&self) -> broadcast::Receiver<EconomyEvent> {
        self.core.economy_tx.subscribe()
    }

    /// Every run-time error a script hits in any region from now on, with
    /// the line it happened on ([`crate::scripts::ScriptFault`]) — told
    /// whether or not its error lines were said, so Second Life's flood limit
    /// hides none. Nothing is dropped; the subscription goes with its
    /// receiver.
    #[must_use]
    pub fn script_faults(
        &self,
    ) -> tokio::sync::mpsc::UnboundedReceiver<crate::scripts::ScriptFault> {
        self.core.script_faults.subscribe()
    }

    /// Every call a script makes to a library function this grid only stubs
    /// from now on, in any region ([`crate::scripts::StubbedCall`]): a default
    /// answered in place of what the live grid would do. Nothing is dropped;
    /// the subscription goes with its receiver.
    #[must_use]
    pub fn stubbed_calls(
        &self,
    ) -> tokio::sync::mpsc::UnboundedReceiver<crate::scripts::StubbedCall> {
        self.core.stubbed_calls.subscribe()
    }

    /// Opens an ad-hoc conference called `name` under `session`, `host` in
    /// it and `invitees` invited by it, as a `start conference` of `host`'s
    /// would, but telling nobody: what a test that sends the invitation
    /// itself starts from ([`crate::chat_sessions`]).
    pub fn open_conference(
        &self,
        session: sl_proto::ImSessionId,
        name: &str,
        host: AgentKey,
        invitees: &[AgentKey],
    ) {
        self.core
            .chat_sessions
            .lock()
            .open_conference(session.get(), name, host, invitees);
    }

    /// Whether `agent` has joined the group session or conference `session`
    /// the grid keeps ([`crate::chat_sessions`]).
    #[must_use]
    pub fn has_joined_chat_session(&self, session: sl_proto::ImSessionId, agent: AgentKey) -> bool {
        self.core
            .chat_sessions
            .lock()
            .has_joined(session.get(), agent)
    }

    /// Every line said in the region called `region` from now on, by an
    /// avatar or an object, on every channel and at any distance
    /// ([`crate::chat::Listens::tap`]): what no one avatar hears all of. A
    /// line told one avatar alone — an owner-say, `llRegionSayTo`, an
    /// instant message — is that avatar's, and not here.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownRegion`] when the grid has no region by that name.
    pub fn overhear(
        &self,
        region: &str,
    ) -> Result<tokio::sync::mpsc::UnboundedReceiver<crate::chat::Line>, Error> {
        let index = self.region_index(region)?;
        let entry = self
            .core
            .region(index)
            .ok_or_else(|| Error::UnknownRegion {
                region: region.to_owned(),
            })?;
        Ok(entry.world.lock().listens.tap())
    }

    /// Runs `f` over the region called `region` as it is now — its objects,
    /// their contents, its avatars — under the region's lock: what a test
    /// harness reads the end of a run from.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownRegion`] when the grid has no region by that name.
    pub fn with_region_world<R>(
        &self,
        region: &str,
        f: impl FnOnce(&crate::world::SceneFixtures) -> R,
    ) -> Result<R, Error> {
        let index = self.region_index(region)?;
        let entry = self
            .core
            .region(index)
            .ok_or_else(|| Error::UnknownRegion {
                region: region.to_owned(),
            })?;
        let world = entry.world.lock();
        Ok(f(&world))
    }

    /// The `get_grid_info` document the grid serves.
    #[must_use]
    pub fn grid_info(&self) -> &GridInfo {
        &self.core.grid_info
    }

    /// How the grid describes itself.
    #[must_use]
    pub fn identity(&self) -> &GridIdentity {
        &self.core.identity
    }

    /// The live session handle for a login notice.
    pub async fn agent(&self, notice: &LoginNotice) -> Option<FakeAgent> {
        self.agent_by_seq(notice.session_seq).await
    }

    /// The live session handle for a session sequence number (a
    /// [`LoginNotice::session_seq`] or a [`TeleportNotice::to_seq`]).
    pub async fn agent_by_seq(&self, seq: u64) -> Option<FakeAgent> {
        let shared = self.core.session(seq).await?;
        let agent_id = shared.state.lock().await.avatar.agent_id;
        Some(FakeAgent { shared, agent_id })
    }

    /// Subscribes to completed inter-region teleports (both the automatic
    /// answers to client requests and [`FakeGrid::teleport_agent`]).
    #[must_use]
    pub fn teleports(&self) -> broadcast::Receiver<TeleportNotice> {
        self.core.teleports_tx.subscribe()
    }

    /// The names of the grid's regions, in builder order.
    #[must_use]
    pub fn region_names(&self) -> Vec<String> {
        self.core
            .regions
            .iter()
            .map(|entry| entry.config.name.clone())
            .collect()
    }

    /// The handle of the region called `name`, if it exists.
    #[must_use]
    pub fn region_handle(&self, name: &str) -> Option<RegionHandle> {
        self.core
            .region_by_name(name)
            .and_then(|index| self.core.region(index))
            .map(RegionEntry::handle)
    }

    /// The id of the region called `name`, if it exists (what a landmark
    /// fixture names).
    #[must_use]
    pub fn region_id(&self, name: &str) -> Option<Uuid> {
        self.core
            .region_by_name(name)
            .and_then(|index| self.core.region(index))
            .map(|entry| entry.region_id)
    }

    /// Teleports a logged-in agent to `region_name` — the grid-initiated
    /// counterpart of a client request (what a lure or a scripted push does):
    /// `TeleportStart`, the destination session, the `TeleportFinish` naming
    /// it, and the source's retirement once the destination confirms the
    /// arrival.
    /// Returns the handle onto the destination session; a same-region request
    /// finishes as a `TeleportLocal` and returns `agent` itself.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownRegion`] for a region the grid does not serve,
    /// [`Error::NotRootAgent`] when the agent has not arrived in its current
    /// region, [`Error::TeleportTimedOut`] when the client never completed
    /// its movement into the destination (the client was told
    /// `timeout_tport`), and socket errors binding the destination.
    pub async fn teleport_agent(
        &self,
        agent: &FakeAgent,
        region_name: &str,
        position: RegionCoordinates,
        look_at: Vector,
    ) -> Result<FakeAgent, Error> {
        let region = self
            .core
            .region_by_name(region_name)
            .ok_or_else(|| Error::UnknownRegion {
                region: region_name.to_owned(),
            })?;
        let request = crate::teleport::TeleportRequest {
            region,
            arrival: ArrivalPlacement { position, look_at },
            flags: sl_types::map::TeleportFlags::VIA_LOCATION,
            kind_line: None,
            client_requested: false,
        };
        match crate::teleport::teleport_session(&self.core, &agent.shared, request).await? {
            // A teleport the grid decides on is never refused or cancelled.
            crate::teleport::TeleportOutcome::Local | crate::teleport::TeleportOutcome::Refused => {
                Ok(agent.clone())
            }
            crate::teleport::TeleportOutcome::Moved(shared) => Ok(FakeAgent {
                shared,
                agent_id: agent.agent_id,
            }),
        }
    }

    /// Every live session in the region called `name`, in no particular order
    /// — root and child alike.
    ///
    /// How a test asks the structural questions a handover raises, which are
    /// otherwise invisible from the client side: that a teleport into a region
    /// the agent already holds a child circuit in leaves **one** session there
    /// and not two, that a failed teleport took its own destination back down,
    /// and that it left a neighbour's alone.
    pub async fn sessions_in(&self, name: &str) -> Vec<FakeAgent> {
        let Some(region) = self.core.region_by_name(name) else {
            return Vec::new();
        };
        let sessions: Vec<SharedSim> = self.core.sessions.lock().await.values().cloned().collect();
        let mut here = Vec::new();
        for shared in sessions {
            if shared.is_closed() {
                continue;
            }
            let (mine, agent_id) = {
                let state = shared.state.lock().await;
                (state.region == region, state.avatar.agent_id)
            };
            if mine {
                here.push(FakeAgent { shared, agent_id });
            }
        }
        here
    }

    /// Subscribes to completed border crossings ([`FakeGrid::cross_agent`]).
    #[must_use]
    pub fn crossings(&self) -> broadcast::Receiver<CrossingNotice> {
        self.core.crossings_tx.subscribe()
    }

    /// The neighbouring regions of the region called `name`, in builder order
    /// — what an agent rooted there is announced ([`NeighbourPolicy`]), and
    /// therefore what [`cross_agent`](Self::cross_agent) will accept. Empty for
    /// a region the grid does not serve.
    #[must_use]
    pub fn neighbours_of(&self, name: &str) -> Vec<String> {
        self.core
            .region_by_name(name)
            .map(|index| self.core.neighbours_of(index))
            .unwrap_or_default()
            .into_iter()
            .filter_map(|index| self.core.region(index))
            .map(|entry| entry.config.name.clone())
            .collect()
    }

    /// Walks a logged-in agent over the border into `region_name`, landing at
    /// `position` with `velocity` — the scripted stand-in for movement the fake
    /// grid does not simulate (see [`crate::crossing`]).
    ///
    /// Unlike [`teleport_agent`](Self::teleport_agent) there is no teleport
    /// screen and no torn-down scene: the client promotes the child circuit it
    /// already holds for the neighbour, keeps every object and patch it has,
    /// and re-bases them onto the new origin. `agent`'s own session stays open
    /// as a child of the region it walked out of, so the handle passed in
    /// remains usable — the returned handle is the one the avatar is now in.
    ///
    /// `velocity` is the agent's motion across the border, in metres per
    /// second. It travels in the `CrossedRegion` event's `LookAt` field,
    /// because that is where OpenSim puts it (see
    /// [`CrossedRegionInfo::look_at`](sl_proto::CrossedRegionInfo::look_at));
    /// pass a zero vector for an agent that is being placed rather than moved.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownRegion`] for a region the grid does not serve,
    /// [`Error::NotAdjacent`] when it is not a neighbour of the one the agent
    /// is in, [`Error::NotRootAgent`] when the agent has not arrived in its
    /// current region, [`Error::EntryRefused`] when the region is rated above
    /// the agent's maturity preference on a grid that checks (the agent is
    /// told why), [`Error::CrossingTimedOut`] when the client never
    /// completed its movement across the border, and socket errors binding a
    /// destination that had not been announced.
    pub async fn cross_agent(
        &self,
        agent: &FakeAgent,
        region_name: &str,
        position: RegionCoordinates,
        velocity: Vector,
    ) -> Result<FakeAgent, Error> {
        let region = crate::neighbours::region_index(&self.core, region_name)?;
        let shared =
            crate::crossing::cross_session(&self.core, &agent.shared, region, position, velocity)
                .await?;
        Ok(FakeAgent {
            shared,
            agent_id: agent.agent_id,
        })
    }

    /// Carries a vehicle over the border into `region_name` with `agent`
    /// riding it — [`cross_agent`](Self::cross_agent) for an agent that is
    /// sitting, in the order the imitated grid hands a vehicle over
    /// ([`NeighbourViewPolicy::vehicle_handover`](crate::imitates::NeighbourViewPolicy::vehicle_handover)).
    ///
    /// The vehicle keeps its full ids and takes the destination's
    /// region-local ones, which is what a rider's seat has to survive. The
    /// destination inherits the sit, so the agent's arrival sends it seated;
    /// the region left forgets the vehicle and sends no kill. An agent that
    /// holds no child circuit to the destination yet has no session there to
    /// inherit the sit: it arrives standing, and is seated once the vehicle
    /// has followed it.
    ///
    /// # Errors
    ///
    /// As [`cross_agent`](Self::cross_agent).
    pub async fn cross_vehicle(
        &self,
        agent: &FakeAgent,
        region_name: &str,
        position: RegionCoordinates,
        velocity: Vector,
        ridden: RiddenCrossing,
    ) -> Result<FakeAgent, Error> {
        let region = crate::neighbours::region_index(&self.core, region_name)?;
        // Before the vehicle is handed over, which for some grids is before
        // its rider is.
        crate::crossing::check_rating(&self.core, &agent.shared, region).await?;
        let RiddenCrossing {
            vehicle,
            riders,
            leaving,
            seat,
        } = ridden;
        let seat_key = vehicle
            .iter()
            .find(|prim| prim.local_id == seat)
            .map(|prim| prim.full_id);
        let ahead = self
            .core
            .session_of(agent.agent_id, region)
            .await
            .map(|shared| FakeAgent {
                shared,
                agent_id: agent.agent_id,
            });
        let mut owed = Some((vehicle, riders));
        if let Some(child) = &ahead
            && let Some((vehicle, riders)) = owed.take()
        {
            match self.core.neighbour_policy.vehicle_handover {
                crate::imitates::VehicleHandover::VehicleFirst => {
                    child.receive_crossing(vehicle, riders).await;
                }
                // Into the region's world unsent: the arrival burst sends it,
                // ahead of the seated agent.
                crate::imitates::VehicleHandover::WithArrival => {
                    child
                        .with_world(|world, _sim| {
                            world.objects.extend(vehicle);
                            world.npcs.extend(riders);
                        })
                        .await;
                }
            }
            if let Some(key) = seat_key {
                child.with_sim(|sim| sim.seat_agent(key)).await;
            }
        }
        let destination = self
            .cross_agent(agent, region_name, position, velocity)
            .await?;
        if let Some((vehicle, riders)) = owed.take() {
            destination.receive_crossing(vehicle, riders).await;
            destination
                .seat_on(seat, crate::world::SIT_TARGET_OFFSET)
                .await;
        }
        agent
            .with_world(|world, _sim| {
                world
                    .objects
                    .retain(|object| !leaving.contains(&object.local_id));
                world.npcs.retain(|npc| !leaving.contains(&npc.local_id));
            })
            .await;
        Ok(destination)
    }

    /// Runs one tick of the region called `region` ([`crate::heartbeat`]) and
    /// says what it did — how a test moves a
    /// [stepped](crate::heartbeat::HeartbeatMode::Stepped) region's clock.
    ///
    /// A running region can be ticked this way too; the tick is one more of
    /// its own, in order with the rest.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownRegion`] when the grid has no region by that name.
    pub async fn advance_one_tick(&self, region: &str) -> Result<Tick, Error> {
        let index = self.region_index(region)?;
        crate::heartbeat::beat(&self.core, index)
            .await
            .ok_or_else(|| Error::UnknownRegion {
                region: region.to_owned(),
            })
    }

    /// Restarts the scripts of the region called `region` as a region restart
    /// does, the region down for `down`: every script is saved and brought
    /// back as its engine does it — its globals, state, timer, listens and
    /// queue kept, `changed(CHANGED_REGION_START)` raised, and on Second Life
    /// the time down counted against a sleep and the timer
    /// ([`crate::scripts`]).
    ///
    /// Only the scripts: a restart counted down in the region, an estate
    /// manager's or a script's, kicks its avatars as well
    /// (`region_edits::Countdown`).
    ///
    /// # Errors
    ///
    /// [`Error::UnknownRegion`] when the grid has no region by that name.
    pub fn restart_region(&self, region: &str, down: Duration) -> Result<(), Error> {
        let index = self.region_index(region)?;
        let entry = self
            .core
            .region(index)
            .ok_or_else(|| Error::UnknownRegion {
                region: region.to_owned(),
            })?;
        entry.world.lock().script_instances.restart(down);
        Ok(())
    }

    /// Make the region called `region` leave its ground (the LAND layer) out
    /// of what it streams to every agent arriving from now on, or stream it
    /// again — what a test of a viewer's ground *before* the region's terrain
    /// has streamed holds that window open with. Agents already there keep
    /// what they were sent.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownRegion`] when the grid has no region by that name.
    pub fn set_withholds_ground(&self, region: &str, withhold: bool) -> Result<(), Error> {
        let index = self.region_index(region)?;
        let entry = self
            .core
            .region(index)
            .ok_or_else(|| Error::UnknownRegion {
                region: region.to_owned(),
            })?;
        entry.world.lock().withholds_ground = withhold;
        Ok(())
    }

    /// Watches the ticks of the region called `region`: the receiver holds
    /// the latest, and is told of every one after.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownRegion`] when the grid has no region by that name.
    pub fn ticks(&self, region: &str) -> Result<watch::Receiver<Tick>, Error> {
        let index = self.region_index(region)?;
        self.core
            .region(index)
            .map(|entry| entry.heartbeat.subscribe())
            .ok_or_else(|| Error::UnknownRegion {
                region: region.to_owned(),
            })
    }

    /// The index of the region called `region`.
    fn region_index(&self, region: &str) -> Result<usize, Error> {
        self.core
            .region_by_name(region)
            .ok_or_else(|| Error::UnknownRegion {
                region: region.to_owned(),
            })
    }

    /// Shuts the grid down: the accept loop, every session pump, and every
    /// timer task exit.
    pub fn shutdown(&self) {
        self.core.shutdown_tx.send_replace(true);
    }
}

impl std::fmt::Debug for FakeGrid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeGrid")
            .field("login_uri", &self.core.login_uri)
            .finish_non_exhaustive()
    }
}

impl Drop for FakeGrid {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// A vehicle carried over a border with the agent aboard
/// ([`FakeGrid::cross_vehicle`]).
#[derive(Debug, Clone)]
pub struct RiddenCrossing {
    /// The vehicle's prims as the destination has them: the same full ids,
    /// the destination's own region-local ids.
    pub vehicle: Vec<sl_proto::Object>,
    /// The other riders, seated on the destination's copy.
    pub riders: Vec<crate::fixtures::NpcFixture>,
    /// The region-local ids the vehicle and the other riders had in the
    /// region left, which forgets them.
    pub leaving: Vec<RegionLocalObjectId>,
    /// The destination's region-local id of the prim the agent sits on.
    pub seat: RegionLocalObjectId,
}

/// A handle onto one live session, for tests and tools to drive the grid
/// side of the conversation.
#[derive(Clone)]
pub struct FakeAgent {
    /// The session's shared driver handle.
    shared: SharedSim,
    /// The agent this session belongs to.
    agent_id: AgentKey,
}

impl std::fmt::Debug for FakeAgent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeAgent")
            .field("agent_id", &self.agent_id)
            .finish_non_exhaustive()
    }
}

impl FakeAgent {
    /// The agent id this session belongs to.
    #[must_use]
    pub const fn agent_id(&self) -> AgentKey {
        self.agent_id
    }

    /// The grid's current instant — what a `send_*` call driven from a test
    /// must stamp its message with, so a paused-clock grid is not handed a
    /// real-time deadline.
    #[must_use]
    pub fn now(&self) -> Instant {
        self.shared.now()
    }

    /// When the grid handled this session's arrival — the instant its
    /// timeline's [`At::AfterArrival`](crate::At::AfterArrival) steps are
    /// timed from — or [`None`] while the agent has not arrived.
    ///
    /// The grid's own stamp, which is what a test that times a step has to
    /// measure from: the instant its own task *hears* of the arrival is later
    /// by however long the scheduler took to wake it.
    pub async fn arrived_at(&self) -> Option<Instant> {
        self.shared.state.lock().await.arrived_at
    }

    /// The draw distance this session's viewer last stated in an
    /// `AgentUpdate`, in metres, or [`None`] while it has stated none.
    ///
    /// The grid acts on a new one as it hears it: where it culls
    /// ([`crate::interest`]), the kills of what left the range and the
    /// updates of what came back are on their way before this reads the new
    /// value. So a test that changed the viewer's draw distance waits for
    /// this to read it, rather than giving the grid a fixed time to act.
    pub async fn draw_distance(&self) -> Option<f32> {
        self.shared.state.lock().await.interest.far()
    }

    /// Runs `f` against the live session machine, then flushes transmits,
    /// events, and wakeups — the only sanctioned way to call `send_*` /
    /// `set_*` / `enqueue_*` on it.
    pub async fn with_sim<R>(&self, f: impl FnOnce(&mut SimSession) -> R) -> R {
        self.shared.with_sim(f).await
    }

    /// Makes `call` on a prim's media as this session, through what its
    /// `ObjectMedia` and `ObjectMediaNavigate` capabilities run: the region's
    /// media changed as the grid would, a call taken sent to every viewer in
    /// the region with the prim's new media version, and the answer the
    /// capability would give. What a test drives when another avatar is to
    /// change a prim's media without a viewer of its own doing it.
    pub async fn object_media(
        &self,
        call: &sl_proto::ObjectMediaCall,
    ) -> sl_proto::ObjectMediaAnswer {
        crate::caps_endpoint::object_media_call(&self.shared, call).await
    }

    /// The agent's outfit as the grid last baked it — the bakes its
    /// appearance names, and what the bake trigger answers with — or `None`
    /// where the grid does not bake ([`crate::BakePolicy::ClientSide`]).
    pub async fn baked_outfit(&self) -> Option<sl_proto::BakedOutfit> {
        self.with_sim(|sim| sim.baked_outfit().cloned()).await
    }

    /// The bytes the grid stores under `asset` — what a viewer's fetch of it
    /// would be served, a save it uploaded included — or `None` when it holds
    /// none. How a test reads back what a viewer saved.
    pub async fn stored_asset(&self, asset: sl_proto::AssetKey) -> Option<Vec<u8>> {
        use sl_proto::AssetSource as _;
        let state = self.shared.state.lock().await;
        let bytes = state.assets.read().get(asset).map(<[u8]>::to_vec);
        drop(state);
        bytes
    }

    /// Runs `f` against this session's **region world** and its machine
    /// together, then flushes — how a test changes what a region contains
    /// after it has started.
    ///
    /// The two go together because a change to the world that is not sent is
    /// invisible, and a send that the world does not agree with is undone by
    /// the next refetch: rez an object by pushing it onto
    /// [`SceneFixtures::objects`](crate::SceneFixtures::objects) *and* sending
    /// its `ObjectUpdate`, kill one by dropping it *and* sending the
    /// `KillObject`. Holding both locks over both is what keeps a concurrent
    /// refetch from seeing half of it.
    ///
    /// The world is the **region's**, shared with every session in it, so a
    /// change here is a change the region's other avatars will see on their
    /// next refetch or arrival — but only the `sim` this call hands out is
    /// told about it now. A caller that wants the region's other viewers told
    /// immediately is describing what a client-driven rez does, and should go
    /// through the client rather than through here. Two sessions in
    /// *different* regions still hold different worlds, which is what a
    /// handover needs: the region an object left and the region it arrived in
    /// disagree for a moment by design.
    pub async fn with_world<R>(
        &self,
        f: impl FnOnce(&mut crate::world::SceneFixtures, &mut SimSession) -> R,
    ) -> R {
        let mut guard = self.shared.state.lock().await;
        // The region lock lives in its own scope: it is a synchronous lock, and
        // the flush below awaits.
        let result = {
            let state = &mut *guard;
            let mut world = state.world.lock();
            let answer = f(&mut world, &mut state.sim);
            drop(world);
            answer
        };
        let outcome = self.shared.flush_locked(&mut guard);
        drop(guard);
        self.shared.finish_flush(outcome).await;
        result
    }

    /// Say `line` in this session's region, as an object's `llSay` would:
    /// every avatar in range and every listen that admits it hears it, the
    /// same way as a line an avatar typed ([`crate::chat`]).
    pub async fn say(&self, line: crate::chat::Line) {
        let (world, changes, seq) = {
            let state = self.shared.state.lock().await;
            (Arc::clone(&state.world), state.changes.clone(), state.seq)
        };
        let change = world.lock().say(line);
        // A region whose sessions have all gone has nobody to hear it.
        drop(changes.send(crate::world::RegionUpdate {
            source: seq,
            change,
        }));
    }

    /// Register a listen of the object `listener` in this session's region
    /// for what `filter` admits, as a script's `llListen` would; its id, and
    /// every line it hears.
    pub async fn listen(
        &self,
        listener: ObjectKey,
        filter: crate::chat::ListenFilter,
    ) -> (
        crate::chat::ListenId,
        tokio::sync::mpsc::UnboundedReceiver<crate::chat::Line>,
    ) {
        self.region_world()
            .await
            .lock()
            .listens
            .listen(listener, filter)
    }

    /// Turn a listen off or back on (`llListenControl`); whether there was
    /// one.
    pub async fn set_listen_active(&self, id: crate::chat::ListenId, active: bool) -> bool {
        self.region_world()
            .await
            .lock()
            .listens
            .set_active(id, active)
    }

    /// Remove a listen (`llListenRemove`); whether there was one.
    pub async fn remove_listen(&self, id: crate::chat::ListenId) -> bool {
        self.region_world().await.lock().listens.remove(id)
    }

    /// This session's region world, the session's lock already released.
    async fn region_world(&self) -> crate::world::RegionWorld {
        Arc::clone(&self.shared.state.lock().await.world)
    }

    /// Re-sends this session's own avatar **seated** on `seat` (a region-local
    /// id) at `offset` from it, and records the sit grid-side.
    ///
    /// What a destination simulator does for an agent that arrived riding
    /// something: on the wire a seated avatar is one whose object update
    /// carries its seat's `ParentID` and whose position is the offset from the
    /// seat rather than a place in the region. The seat's **region-local id
    /// differs** either side of a border, which is the whole difficulty a
    /// ridden crossing puts in front of a viewer.
    pub async fn seat_on(&self, seat: RegionLocalObjectId, offset: Vector) {
        let mut guard = self.shared.state.lock().await;
        let now = self.shared.now();
        {
            let state = &mut *guard;
            let mut world = state.world.lock();
            if let Some(riding) = world.object_by_local_id(seat) {
                state.sim.seat_agent(riding.full_id);
            }
            let unturned = sl_types::lsl::Rotation {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                s: 1.0,
            };
            // On its sit target where it has a free one; the region's other
            // readers — a script's `llAvatarOnSitTarget` among them — see the
            // sit as they see one the agent asked for.
            let on_target = world
                .objects
                .get(seat)
                .is_some_and(|prim| crate::seating::place(&world, prim).on_target);
            let _recorded = world.objects.sit(
                state.avatar.agent_id,
                seat,
                (offset.clone(), unturned.clone()),
                on_target,
            );
            if let Some(change) = crate::world::push_seated_avatar(
                &mut world,
                &state.avatar,
                seat,
                (offset, unturned),
                &mut state.sim,
                now,
            ) {
                state.publish(change);
            }
            drop(world);
        }
        let outcome = self.shared.flush_locked(&mut guard);
        drop(guard);
        self.shared.finish_flush(outcome).await;
    }

    /// Brings `objects` and the avatars in `npcs` into this session's region
    /// the way a simulator receives what crossed a border into it: they join
    /// the region's world and are streamed to the client under the region-local
    /// ids they carry here. Pair with a kill on the region they left.
    pub async fn receive_crossing(
        &self,
        objects: Vec<sl_proto::Object>,
        npcs: Vec<crate::fixtures::NpcFixture>,
    ) {
        let mut guard = self.shared.state.lock().await;
        let now = self.shared.now();
        {
            let state = &mut *guard;
            let mut world = state.world.lock();
            crate::world::receive_crossing(
                &mut world,
                objects,
                npcs,
                state.bakes,
                &mut state.sim,
                now,
            );
            drop(world);
        }
        let outcome = self.shared.flush_locked(&mut guard);
        drop(guard);
        self.shared.finish_flush(outcome).await;
    }

    /// Subscribes to the session's [`sl_proto::ServerEvent`] broadcast.
    #[must_use]
    pub fn events(&self) -> broadcast::Receiver<sl_proto::ServerEvent> {
        self.shared.subscribe_events()
    }

    /// This session's sequence number.
    pub async fn session_seq(&self) -> u64 {
        self.shared.state.lock().await.seq
    }

    /// Whether the session has closed (logout, inactivity, or retirement
    /// after a teleport away).
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.shared.is_closed()
    }
}

#[cfg(test)]
mod test {
    use std::net::IpAddr;

    use pretty_assertions::assert_eq;
    use sl_wire::messages::{
        CompleteAgentMovement, CompleteAgentMovementAgentDataBlock, UseCircuitCode,
        UseCircuitCodeCircuitCodeBlock,
    };
    use sl_wire::{AnyMessage, PacketFlags, SequenceNumber, Writer, encode_datagram};

    use super::*;

    /// A boxed error for terse test signatures.
    type TestError = Box<dyn std::error::Error>;

    /// Encodes one client-direction message as an unreliable datagram.
    fn client_datagram(message: &AnyMessage, sequence: u32) -> Result<Vec<u8>, TestError> {
        let mut writer = Writer::new();
        message.id().encode(&mut writer)?;
        message.encode_body(&mut writer)?;
        Ok(encode_datagram(
            PacketFlags::EMPTY,
            SequenceNumber(sequence),
            &writer.into_bytes(),
        ))
    }

    /// Drives a prepared session's machine through the circuit handshake the
    /// way a client does, leaving it hosting the root agent.
    async fn root_the_agent(
        shared: &SharedSim,
        agent_id: AgentKey,
        ids: SessionIds,
    ) -> Result<(), TestError> {
        let from = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 40_001);
        let open = AnyMessage::UseCircuitCode(UseCircuitCode {
            circuit_code: UseCircuitCodeCircuitCodeBlock {
                code: ids.circuit_code.0,
                session_id: ids.session_id,
                id: agent_id.uuid(),
            },
        });
        let complete = AnyMessage::CompleteAgentMovement(CompleteAgentMovement {
            agent_data: CompleteAgentMovementAgentDataBlock {
                agent_id: agent_id.uuid(),
                session_id: ids.session_id,
                circuit_code: ids.circuit_code.0,
            },
        });
        for (sequence, message) in [(1, open), (2, complete)] {
            let datagram = client_datagram(&message, sequence)?;
            shared
                .with_sim(|sim| sim.handle_datagram(from, &datagram, shared.now()))
                .await?;
        }
        Ok(())
    }

    /// A closed session stops being a candidate for a lure the moment it
    /// closes — its `agent_presence` still says root — and is pruned from the
    /// session table rather than leaking its socket and world for the life of
    /// the process.
    #[tokio::test]
    async fn a_closed_session_is_skipped_and_pruned() -> Result<(), TestError> {
        let grid = FakeGridBuilder::new()
            .account(AccountConfig::new("Test", "User", "password"))
            .region(RegionConfig::default())
            .start()
            .await?;
        let core = Arc::clone(&grid.core);
        let account = core.accounts.first().ok_or("no account")?.clone();
        let (prepared, _success) = core.prepare_session(&account, 0, None).await?;
        core.activate_session(&prepared).await;
        let ids = prepared.shared.state.lock().await.ids;
        root_the_agent(&prepared.shared, account.agent_id, ids).await?;

        assert!(
            core.root_session_of(account.agent_id).await.is_some(),
            "the arrived session hosts the agent"
        );

        prepared.shared.with_sim(SimSession::abandon).await;
        assert!(
            prepared.shared.is_closed(),
            "abandoning closes the session machine"
        );
        assert!(
            prepared.shared.state.lock().await.sim.is_root_agent(),
            "a closed session still reports itself a root agent, which is why \
             the closed check is needed",
        );
        assert!(
            core.root_session_of(account.agent_id).await.is_none(),
            "a closed session must never host a lure teleport"
        );

        for _ in 0..100_u32 {
            if core.session(prepared.seq).await.is_none() {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Err("the closed session was never pruned from the table".into())
    }

    /// A client that goes silent on the agent's own circuit, without a
    /// logout, leaves its inventory where the next login finds it: the
    /// folders it made and every folder's version, the Current Outfit
    /// Folder's included — as both live grids keep it
    /// (`inventory-fetch`'s `relogin_` rows, `appearance-baking`'s
    /// `relogin_cof`).
    #[tokio::test]
    async fn a_silent_root_circuit_keeps_the_inventory_for_the_next_login() -> Result<(), TestError>
    {
        let grid = FakeGridBuilder::new()
            .account(AccountConfig::new("Test", "User", "password"))
            .region(RegionConfig::default())
            .start()
            .await?;
        let core = Arc::clone(&grid.core);
        let account = core.accounts.first().ok_or("no account")?.clone();
        let (prepared, _success) = core.prepare_session(&account, 0, None).await?;
        core.activate_session(&prepared).await;
        let ids = prepared.shared.state.lock().await.ids;
        root_the_agent(&prepared.shared, account.agent_id, ids).await?;

        let made = sl_types::key::InventoryFolderKey::from(Uuid::from_u128(0x5eed));
        let cof_version = 41;
        let silent_at = prepared
            .shared
            .now()
            .checked_add(Duration::from_secs(3600))
            .ok_or("an hour from now does not fit an Instant")?;
        let seeded = prepared
            .shared
            .with_sim(|sim| {
                let inventory = sim.agent_inventory_mut();
                let root = inventory
                    .folders()
                    .find(|folder| folder.parent_id.is_none())
                    .map(|folder| folder.folder_id);
                inventory.insert_folder(sl_proto::InventoryFolder {
                    folder_id: made,
                    parent_id: root,
                    name: "Made this session".to_owned(),
                    folder_type: -1,
                    version: 3,
                });
                let seeded = inventory.set_current_outfit_version(cof_version);
                // Long past either flavour's inactivity timeout.
                sim.handle_timeout(silent_at);
                seeded
            })
            .await;
        assert!(seeded, "the account has a Current Outfit Folder");
        assert!(prepared.shared.is_closed(), "the silent circuit was closed");

        let (next, _success) = core.prepare_session(&account, 0, None).await?;
        let inventory = next.shared.state.lock().await.sim.agent_inventory().clone();
        assert_eq!(
            inventory
                .folder(made)
                .map(|folder| (folder.name.as_str(), folder.version)),
            Some(("Made this session", 3)),
            "the folder the silent session made, at its version"
        );
        assert_eq!(inventory.current_outfit_version(), Some(cof_version));
        Ok(())
    }

    /// Whether a circuit of a grid built by `builder` is closed after `silence`
    /// without a word from its client.
    async fn closed_after_silence(
        builder: FakeGridBuilder,
        silence: Duration,
    ) -> Result<bool, TestError> {
        let grid = builder
            .account(AccountConfig::new("Test", "User", "password"))
            .region(RegionConfig::default())
            .start()
            .await?;
        let core = Arc::clone(&grid.core);
        let account = core.accounts.first().ok_or("no account")?.clone();
        let (prepared, _success) = core.prepare_session(&account, 0, None).await?;
        core.activate_session(&prepared).await;
        let ids = prepared.shared.state.lock().await.ids;
        root_the_agent(&prepared.shared, account.agent_id, ids).await?;
        let silent_at = prepared
            .shared
            .now()
            .checked_add(silence)
            .ok_or("the silence does not fit an Instant")?;
        prepared
            .shared
            .with_sim(|sim| sim.handle_timeout(silent_at))
            .await;
        Ok(prepared.shared.is_closed())
    }

    /// [`FakeGridBuilder::inactivity_timeout`] replaces the imitated grid's
    /// timeout: sixteen seconds of silence close a circuit given fifteen, and
    /// leave one on Second Life's measured hundred open.
    #[tokio::test]
    async fn the_inactivity_timeout_override_closes_a_silent_circuit_sooner()
    -> Result<(), TestError> {
        let silence = Duration::from_secs(16);
        assert!(
            closed_after_silence(
                FakeGridBuilder::new().inactivity_timeout(Duration::from_secs(15)),
                silence
            )
            .await?,
            "closed past the override"
        );
        assert!(
            !closed_after_silence(
                FakeGridBuilder::new().imitates(ImitatedGrid::SecondLife),
                silence
            )
            .await?,
            "still open short of the imitated grid's timeout"
        );
        Ok(())
    }

    #[test]
    fn duplicate_names_are_rejected() {
        let account = AccountConfig::new("Test", "User", "pw");
        let result = check_duplicates(&[account.clone(), account], &[RegionConfig::default()]);
        assert!(matches!(
            result,
            Err(Error::Duplicate {
                kind: "account",
                ..
            })
        ));
        let result = check_duplicates(&[], &[RegionConfig::default(), RegionConfig::default()]);
        assert!(matches!(
            result,
            Err(Error::Duplicate { kind: "region", .. })
        ));
    }

    #[test]
    fn skeleton_derives_roots_and_folders() -> Result<(), Box<dyn std::error::Error>> {
        let mut tree = sl_proto::SimInventoryTree::default();
        tree.insert_folder(sl_proto::InventoryFolder {
            folder_id: sl_types::key::InventoryFolderKey::from(Uuid::from_u128(1)),
            parent_id: None,
            name: "Root".to_owned(),
            folder_type: 8,
            version: 1,
        });
        tree.insert_folder(sl_proto::InventoryFolder {
            folder_id: sl_types::key::InventoryFolderKey::from(Uuid::from_u128(2)),
            parent_id: Some(sl_types::key::InventoryFolderKey::from(Uuid::from_u128(1))),
            name: "Child".to_owned(),
            folder_type: -1,
            version: 3,
        });
        let (roots, skeleton) = skeleton_of(&tree);
        assert_eq!(roots.len(), 1);
        assert_eq!(skeleton.len(), 2);
        let child = skeleton
            .iter()
            .find(|folder| folder.name == "Child")
            .ok_or("child folder missing from the skeleton")?;
        assert_eq!(child.version, 3);
        Ok(())
    }
}
