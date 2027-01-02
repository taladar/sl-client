//! The offline grid: an in-process [`sl_fake_grid`] a conformance case runs
//! against with no network, no credentials file and no cooldown.
//!
//! Every other grid in [`Grid`] is something an operator prepares and the
//! harness merely logs into. This one the harness *starts*: a
//! [`FakeGridHarness`] binds a pair of ephemeral ports, dresses its regions
//! from the shared fixture catalogue, registers three accounts and hands out
//! the login URI it bound — as synthesised [`Credentials`], so the login path
//! below it is the same one a live grid takes, down to the XML-RPC round trip.
//!
//! Two things follow from that, and they are the whole point of the module:
//!
//! - **The cases in [`OFFLINE_CASES`] are asserted on every `cargo test`.** They
//!   assert protocol *shape* — a handshake, a ping, a throttle, a parcel record
//!   — against fixtures that are all present offline, so nothing about them
//!   needs a grid session someone has to remember to run. See
//!   [`run_offline_case`].
//! - **A case can speak as the simulator.** A border crossing and a
//!   grid-initiated teleport are decisions a region makes, and a fake grid
//!   simulates no movement to make them with; [`FakeControl`] is the handle a
//!   case reaches for through [`TestContext::fake`] to make them itself. Only a
//!   fake-grid-only case may: on a live grid there is nothing to hold.
//!
//! # Two of them
//!
//! The fake grid can be either live grid where the two disagree, so it is two
//! entries in [`Grid`]: [`Grid::FakeSl`] and [`Grid::FakeOpensim`]. The flavour
//! is *the grid*, not a setting on the run — [`FakeGridHarness::start`] takes
//! it, a case declares the flavours it is meaningful on in
//! [`GridTest::grids`], and [`run_offline_case`] runs it on one of them.
//!
//! **Every offline case declares both.** The fake grid exists to be each live
//! grid in turn, so a case that only ever ran against one flavour would leave
//! the other free to drift from what it imitates. A case that is meaningful on
//! one flavour only is named in [`SINGLE_FLAVOUR`] with the reason, and the
//! registry test holds the list to exactly those. Where the answer differs by
//! flavour the case states both live answers as a
//! [`Measured`](crate::measured::Measured) and each flavour is held to the grid
//! it imitates.
//!
//! [`Credentials`]: sl_repl::Credentials

use std::sync::Arc;
use std::time::Duration;

use sl_client_tokio::{AgentKey, ClassifiedKey, GroupKey, Uuid};
use sl_repl::{Avatar, Credentials};

use crate::context::{Session, TestContext, TestFailure};
use crate::fixtures::Fixtures;
use crate::grid::Grid;
use crate::metrics::Metrics;
use crate::record::Completeness;
use crate::registry::GridTest;

/// The seed every fake conformance grid is built with, so the ids a failing
/// run reports are the same ids the next run mints.
const SEED: u64 = 0x5C_C0_4F_A6;

/// The last name every fake account shares.
const LAST_NAME: &str = "Tester";

/// The password every fake account shares. The login endpoint checks it, so it
/// cannot be empty; nothing else cares what it is.
const PASSWORD: &str = "conformance";

/// The credentials-file labels and first names of the three accounts a fake
/// grid registers, in the order the runner resolves them (primary, secondary,
/// tertiary).
///
/// Three because that is the most any registered case asks for
/// ([`GridTest::accounts`]); registering them all costs one login-endpoint
/// entry each and nothing at run time, since an account nobody logs in as is
/// never minted a session.
/// A first name is a word none of the runner's own strings holds: the probe
/// runner writes every first name into a transcript as a placeholder, and
/// "Conformance" turned its `sl-conformance` user agent and item descriptions
/// into `sl-<first>` on the fake grids alone.
/// The agent ids are **fixed** rather than minted, so the harness can name one
/// before anybody has logged in — which is what supplying the "other avatar"
/// fixture ([`Fixtures::with_other_avatar`]) needs.
const ACCOUNTS: [(&str, &str, u128); 3] = [
    ("primary", "Quill", 0xC0_4F_A6_00_01),
    ("secondary", "Bystander", 0xC0_4F_A6_00_02),
    ("tertiary", "Onlooker", 0xC0_4F_A6_00_03),
];

/// The agent id of the account a case reaches for as "some other avatar": the
/// secondary, which is registered but rarely logged in.
fn other_avatar_id() -> AgentKey {
    let (_label, _first_name, id) = ACCOUNTS[1];
    AgentKey::from(Uuid::from_u128(id))
}

/// The `[OSSL]` settings of the regions the probes run in and cross into:
/// the stock ones, with `osTeleportObject` allowed to everyone, as the local
/// OpenSim is configured for the `events/os-teleport-crossing` probe (stock
/// allows it the estate's owner and managers, and the probes' owner is
/// neither). The Second Life flavour compiles none of OpenSim's functions.
fn probe_ossl() -> sl_lsl_runtime::vm::ossl::Settings {
    let mut settings = sl_lsl_runtime::vm::ossl::Settings::stock();
    let _stock = settings.permits.insert(
        "osTeleportObject".to_owned(),
        sl_lsl_runtime::vm::ossl::Permit {
            everyone: true,
            ..sl_lsl_runtime::vm::ossl::Permit::default()
        },
    );
    settings
}

/// The group a fake grid holds from its start, owned by the primary with the
/// secondary a member: the census group of the `groups` case
/// ([`Fixtures::with_census_group`]), as a live grid's is a group an
/// operator founded once.
const CENSUS_GROUP: u128 = 0xC0_4F_A6_00_6E;

/// The name of [`CENSUS_GROUP`].
const CENSUS_GROUP_NAME: &str = "Conformance Census";

/// The charter of [`CENSUS_GROUP`]: the one the `groups` case's charter leg
/// writes, which is what a live census group reads after any earlier run.
const CENSUS_GROUP_CHARTER: &str = "gr-2-charter";

/// The credentials-file label of the account the fake grid registers as an
/// **estate manager**.
///
/// The primary, matching what a live OpenSim run has to do by hand (`--avatar
/// estate-owner`): an estate command from an agent without the power is
/// silently dropped, so a case that provokes one has nothing to observe unless
/// the avatar it runs as holds it. The other two stay ordinary residents, so
/// the check is a check.
const ESTATE_MANAGER: &str = "primary";

/// The god level of an account a case's [`Roles`] names a grid god: the
/// local OpenSim's `grid-god` account's user level.
const GRID_GOD_LEVEL: u8 = 250;

/// Who holds which rights on a fake grid a case runs on.
///
/// On a live grid the operator picks the accounts for a case on the command
/// line (`--avatar grid-god --secondary resident --tertiary estate-owner`); a
/// fake grid registers its accounts before any login, so a case that needs
/// other roles than [`Roles::STANDARD`] states them
/// ([`GridTest::fake_roles`]) and the harness registers the accounts that way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Roles {
    /// The credentials label of the account that holds the estate: its owner,
    /// and so the regions' owner, and an estate manager.
    pub estate_owner: &'static str,
    /// The label of the account that is a grid god, at the local OpenSim's
    /// `grid-god` account's level (250), if any.
    pub grid_god: Option<&'static str>,
    /// Whether the estate owner holds the start region's land too, as the
    /// local OpenSim's estate owner holds the Default Region's.
    pub owner_holds_start_land: bool,
}

impl Roles {
    /// What every case runs with unless it says otherwise: the primary holds
    /// the estate, nobody is a god, and the start
    /// region's land is the catalogue's.
    pub const STANDARD: Self = Self {
        estate_owner: ESTATE_MANAGER,
        grid_god: None,
        owner_holds_start_land: false,
    };
}

/// The name of the region a fake grid's accounts start in: the shared prim
/// catalogue, the same scene the full-stack viewer harness photographs.
pub const START_REGION: &str = "Fake Region";

/// How long a minute is to the objects of [`START_REGION`]: a temporary
/// object's life and the unit of a parcel's auto-return time, which are a
/// minute on a live grid. A tenth of one, so that the cases that wait out
/// those minutes (`object-rez-derez`, `object-rez-land`) run offline in
/// seconds; a case judges what it measured against this rather than a
/// minute on a fake grid. Only the start region's: the probe corpus's own
/// region keeps the live grid's minute.
pub const OBJECT_MINUTE: Duration = Duration::from_secs(6);

/// The region-local id of the telehub an OpenSim-flavoured [`START_REGION`]
/// has ([`live_default_region_telehub`]): clear of the catalogue's.
const TELEHUB_LOCAL_ID: u32 = 0x7E10;

/// The full id of that telehub.
const TELEHUB_ID: u128 = 0x7E1E_0000_0001;

/// The telehub the live OpenSim's Default Region has, given to an
/// OpenSim-flavoured [`START_REGION`]: a half-metre box called `Object` where
/// the local OpenSim's stands, on the fake region's higher ground, with its
/// one spawn point (`regionsettings.TelehubObject` and `spawn_points` in its
/// `OpenSim.db`, 2026-12-08). It stands on the region's one parcel, so anybody
/// may set home anywhere in the region there, as the `estate` census's B does
/// on the live grid; and its estate allows direct teleport, so it routes
/// nobody.
fn live_default_region_telehub(world: &mut sl_fake_grid::world::SceneFixtures) {
    let object = sl_client_tokio::ObjectKey::from(Uuid::from_u128(TELEHUB_ID));
    let half = sl_client_tokio::Vector {
        x: 0.5,
        y: 0.5,
        z: 0.5,
    };
    let ground = f32::from(sl_fake_grid::scenario::STOCK_TERRAIN_HEIGHT_M);
    world.objects.push(
        sl_fake_grid::PrimFixture::boxed(
            sl_client_tokio::RegionLocalObjectId(TELEHUB_LOCAL_ID),
            object,
            sl_fake_grid::fixtures::catalogue::CATALOGUE_OWNER_ID,
            sl_client_tokio::Vector {
                x: 129.886_26,
                y: 128.691_2,
                z: ground + 0.25,
            },
            half,
        )
        .build(),
    );
    world.telehub = Some(sl_fake_grid::Telehub {
        object,
        spawn_points: vec![sl_fake_grid::SpawnPoint {
            yaw: -0.793_452_2,
            pitch: 0.0,
            distance: 3.775_838,
        }],
    });
}

/// The name of the region east of [`START_REGION`], announced as its
/// neighbour: the border scene, whose marker pillar stands just past the
/// shared edge.
///
/// It exists so the handover cases have somewhere to go offline: here
/// `region-crossing` crosses into it and `neighbour-child-circuits` names the
/// object it streams, where a live run takes whatever regions the avatar
/// stands next to.
pub const EAST_REGION: &str = "Fake Region East";

/// The name of the region east of [`EAST_REGION`], rated Moderate: a border an
/// agent whose maturity preference is General is kept at on a grid that checks
/// (`region-entry-refused`). Two regions from [`START_REGION`], so that it is
/// nobody's neighbour there.
pub const RATED_REGION: &str = "Fake Region Rated";

/// How many regions east of [`START_REGION`] [`RATED_REGION`] lies.
const RATED_REGION_OFFSET: u32 = 2;

/// The name of a region far from [`START_REGION`], rated Moderate: somewhere a
/// teleport is a distant one, and somewhere an agent whose maturity preference
/// is General is not let into on a grid that checks (`teleport-access-refused`).
pub const FAR_REGION: &str = "Fake Region Far";

/// How many regions east of [`START_REGION`] [`FAR_REGION`] lies: well past any
/// neighbour.
const FAR_REGION_OFFSET: u32 = 10;

/// The name of a region north of [`START_REGION`], far from it, holding the
/// scripts scene ([`sl_fake_grid::fixtures::scripts_scene`]): one prim per
/// scripted behaviour, each script running from the start.
///
/// It is where a script case provokes what a live grid's fixture prim raises on
/// its own (`script-dialog` touches its dialog prim), and far enough from the
/// others that no handover case meets it as a neighbour.
pub const SCRIPTS_REGION: &str = "Fake Region Scripts";

/// How many regions north of [`START_REGION`] [`SCRIPTS_REGION`] lies.
const SCRIPTS_REGION_OFFSET: u32 = 10;

/// The name of a region south of [`START_REGION`], far from it, held whole by
/// a group, "Public Sandbox Group": the sandbox ([`sl_fake_grid::fixtures::sandbox`]), a
/// stand-in for the aditi sandbox `land-transactions` is taken to on Second
/// Life, where neither avatar holds land.
///
/// Only the Second-Life-flavoured grid has it: on OpenSim the census divides
/// its plot off land the primary holds, and no OpenSim-flavoured case needs
/// somebody else's parcel.
pub const SANDBOX_REGION: &str = "Fake Region Sandbox";

/// How many regions south of [`START_REGION`] [`SANDBOX_REGION`] lies.
const SANDBOX_REGION_OFFSET: u32 = 10;

/// The group holding [`SANDBOX_REGION`]'s parcel, founded by the tertiary so
/// that neither avatar a two-avatar case logs in is a member.
const SANDBOX_GROUP: u128 = 0xC0_4F_A6_00_5A;

/// The name of [`SANDBOX_GROUP`]: the aditi sandbox's group, as the pass's
/// balance reply names it.
const SANDBOX_GROUP_NAME: &str = "Public Sandbox Group";

/// The name of a region west of [`START_REGION`], far from it, with a small
/// parcel that keeps strangers out ([`sl_fake_grid::fixtures::closed_parcel`]):
/// the stand-in for the closed aditi parcel `parcel-ban-line` walks into,
/// which the fake grid's fixtures name as the region to look in
/// ([`FakeGridHarness::fixtures`]).
///
/// The tertiary holds the land, so neither avatar a two-avatar case logs in
/// is let in. On the Second-Life-flavoured grid the parcel lets its group in
/// beside its list, as the aditi parcel did, and the group is the sandbox's,
/// which neither of them is in; OpenSim was measured with an allow list
/// alone.
pub const CLOSED_REGION: &str = "Fake Region Closed";

/// How many regions west of [`START_REGION`] [`CLOSED_REGION`] lies.
const CLOSED_REGION_OFFSET: u32 = 10;

/// The name of a region two west of [`START_REGION`], touching no other
/// region: the stand-in for the local OpenSim's Far West Region, where the
/// `events/os-teleport-far` probe teleports an object to a region that does
/// not touch its own.
pub const TWO_WEST_REGION: &str = "Fake Region Two West";

/// How many regions west of [`START_REGION`] [`TWO_WEST_REGION`] lies.
const TWO_WEST_REGION_OFFSET: u32 = 2;

/// The cases that run against the fake grid on every `cargo test`.
///
/// Two rules decide membership. Each case's fixtures must all be **offline** —
/// it asserts protocol *shape* (a handshake, a ping, a throttle, a parcel
/// record, the world map), not grid semantics — and each must **bite**: a case
/// that passes here only by recording `partial` costs suite time to assert
/// nothing, so a case joins the list when the grid can answer it, not when it
/// stops erroring. [`run_offline_case`] enforces the second rule rather than
/// trusting it: a partial run is a failure here.
///
/// The list is asserted against the registry in both directions (each name
/// resolves and declares *a* fake grid; no case declares one without being
/// listed), so it cannot drift into naming a case that does not exist or
/// missing one that opted in. Each case is run once per flavour it declares,
/// and it declares both unless it is in [`SINGLE_FLAVOUR`].
pub const OFFLINE_CASES: &[&str] = &[
    "login-handshake",
    "login-options",
    "login-refusals",
    "keepalive-ping",
    "throttle-set",
    "circuit-unacked-resend",
    "circuit-silence",
    "region-arrival",
    "simulator-features",
    "seed-capabilities",
    "object-update-decode",
    "object-handshake-flags",
    "parcel-properties",
    "environment",
    "terrain-raw-transfer-download",
    "terrain-layerdata",
    "map-blocks-items",
    "teleport-local-phases",
    "teleport-cross-region",
    "teleport-failed",
    "teleport-cancel",
    "teleport-access-refused",
    "teleport-lure-unknown",
    "region-crossing",
    "region-entry-refused",
    "neighbour-child-circuits",
    "draw-distance",
    "avatar-appearance-npc",
    "server-appearance-bake",
    "texture-fetch-http",
    "asset-fetch-http",
    "asset-http",
    "asset-upload",
    "upload-http",
    "economy-data",
    "money-balance",
    "money-transfer",
    "money",
    "parcel-info-dwell",
    "agent-alert",
    "chat-self-echo",
    "chat-hear-other",
    "chat-whisper-shout-range",
    "local-chat",
    "chat-border",
    "server-error",
    "task-inventory",
    "task-inventory-stranger",
    "asset-round-trip",
    "object-asset-format",
    "object-edit",
    "object-edit-stranger",
    "object-link-delink",
    "object-link-stranger",
    "object-media",
    "materials",
    "object-properties",
    "object-select-scene",
    "object-touch-grab",
    "effects-sounds",
    "animations",
    "appearance-baking",
    "animation-play-stop",
    "object-rez-derez",
    "object-rez-land",
    "parcel-edit",
    "parcel-access-list",
    "parcel-divide-join",
    "parcel-divide-join-refused",
    "parcel-crossing",
    "parcel-privacy",
    "parcel-ban-enforcement",
    "parcel-ban-line",
    "land-transactions",
    "region-info",
    "terrain-editing",
    "estate-info",
    "estate-access",
    "estate",
    "god-tools",
    "logout-clean",
    "logout-seated",
    "attachments",
    "outfits",
    "sit-stand",
    "agent-movement",
    "avatar-presence",
    "friends-presence",
    "groups",
    "group-chat",
    "display-names",
    "profiles",
    "experience-info",
    "experience-permissions",
    "experience-admin-contributor",
    "marketplace-direct-delivery",
    "instant-messages",
    "mute-list",
    "search-directory",
    "teleport-offer-accept",
    "teleport-offer-decline",
    "teleport-request",
    "teleport-lure-offline",
    "teleport-lure-rated",
    "inventory-fetch",
    "inventory-mutations",
    "inventory-offers",
    "notecards-gestures",
    "avatar-render-info",
    "landmarks-home",
    "maturity-preference",
    "server-release-notes",
    "script-compile",
    "script-upload",
    "script-running",
    "script-dialog",
    "script-permissions",
];

/// The cases that run on the fake grid through the runner alone
/// (`sl-conformance run --grid fake-sl|fake-opensim <case>`), never in
/// `cargo test`, each with the reason.
///
/// A case belongs here when it is too long for the test suite, not when it
/// fails there: the fake grid runs in real time, and a case whose live run
/// takes an hour takes one here too.
pub const RUNNER_ONLY: &[(&str, &str)] = &[(
    "lsl-probes",
    "the probe corpus runs in real time, about an hour a flavour; its fake \
     transcripts are written by the runner and compared with the live grids' \
     (`compare-probes`), and `cargo test` replays the probes in the VM instead",
)];

/// The offline cases meaningful on **one** fake flavour only, each with the
/// reason — every other case in [`OFFLINE_CASES`] declares both.
///
/// An exemption is a claim that the other flavour has nothing to assert, not
/// that it fails: a case that fails on one flavour is a fake grid that does not
/// yet imitate its live grid, and the fix is the fake grid (or a
/// [`Measured`](crate::measured::Measured) answer per grid), not a line here.
pub const SINGLE_FLAVOUR: &[(&str, Grid, &str)] = &[
    (
        "asset-round-trip",
        Grid::FakeOpensim,
        "its last leg reads back the asset a take authored, which only OpenSim \
         lets a viewer do; a Second-Life-flavoured grid withholds it, as aditi does",
    ),
    (
        "money-transfer",
        Grid::FakeSl,
        "OpenSim's stock money module drops every transfer, so there the case \
         can only find the echo missing and mark itself partial",
    ),
    (
        "parcel-privacy",
        Grid::FakeOpensim,
        "it needs land of the avatars' own to hide, which they hold on OpenSim \
         alone; on aditi the case never runs, and a Second-Life-flavoured grid \
         has no measured answer to hold it to",
    ),
    (
        "parcel-ban-enforcement",
        Grid::FakeOpensim,
        "it bans a resident from land the primary holds, which the test \
         avatars hold on OpenSim alone; on aditi the case never runs, and a \
         Second-Life-flavoured grid has no measured answer to hold it to",
    ),
    (
        "teleport-lure-rated",
        Grid::FakeSl,
        "OpenSim checks no maturity preference for any teleport and rates no \
         offer, so a lure into a rated region has nothing to refuse there",
    ),
];

/// The grid-side half of a fake-grid run: the simulator a case may talk to as
/// well as through.
///
/// Handed to the case body on a fake grid only (see
/// [`TestContext::fake`]). It carries the grid itself — region handles, region
/// names, the neighbour graph — and the live session handle for the primary
/// avatar, which is what the handover calls
/// ([`FakeGrid::cross_agent`](sl_fake_grid::FakeGrid::cross_agent),
/// [`FakeGrid::teleport_agent`](sl_fake_grid::FakeGrid::teleport_agent)) take.
#[expect(
    clippy::module_name_repetitions,
    reason = "the name is read at its use sites (`TestContext::fake`, a case's \
              `ctx.fake()`), where a bare `Control` would say nothing about which \
              grid it controls"
)]
#[derive(Debug, Clone)]
pub struct FakeControl {
    /// The running grid, shared with the harness that started it.
    grid: Arc<sl_fake_grid::FakeGrid>,
    /// The grid-side session handle for the primary avatar.
    agent: sl_fake_grid::FakeAgent,
}

impl FakeControl {
    /// The running grid.
    #[must_use]
    pub fn grid(&self) -> &sl_fake_grid::FakeGrid {
        &self.grid
    }

    /// The grid-side session handle for the primary avatar, as it was when the
    /// case started.
    ///
    /// A handover retires this session and opens another, so a case that
    /// crosses or teleports keeps the handle the call returns rather than
    /// asking again.
    #[must_use]
    pub const fn agent(&self) -> &sl_fake_grid::FakeAgent {
        &self.agent
    }
}

/// A started fake grid plus the credentials that reach it.
///
/// Owns the grid, so dropping the harness shuts every session and socket down.
/// The tokio runtime it was started on must outlive it, as it must for any
/// [`sl_fake_grid::FakeGrid`].
#[expect(
    clippy::module_name_repetitions,
    reason = "the runner and the offline tests both name it unqualified; `fake::Harness` \
              would not say what it is a harness for"
)]
#[derive(Debug)]
pub struct FakeGridHarness {
    /// The running grid.
    grid: Arc<sl_fake_grid::FakeGrid>,
    /// Which fake grid this is — the flavour it was started with, carried so
    /// every session and record it produces is filed under the grid the case
    /// was actually run against rather than under "fake" in general.
    flavour: Grid,
    /// The synthesised accounts, each naming the URI the grid bound.
    credentials: Credentials,
    /// Login notices, subscribed before any login, so the grid-side session
    /// handle for an avatar can be picked up after it logs in.
    logins: tokio::sync::Mutex<tokio::sync::broadcast::Receiver<sl_fake_grid::LoginNotice>>,
}

impl FakeGridHarness {
    /// Start a grid serving the catalogue region and its eastern neighbour,
    /// with the three accounts registered, **imitating the live grid `grid`
    /// names** ([`Grid::imitates`]).
    ///
    /// The flavour comes from the grid being run against rather than from a
    /// question put to the case, which is what makes it a *grid* rather than a
    /// per-case setting: a case declares `Grid::FakeOpensim` in
    /// [`GridTest::grids`] the same way it declares `Grid::Aditi`, and the run
    /// is reported and recorded under that name.
    ///
    /// What *is* the case's to say is set up from `case`: the roles its
    /// accounts hold ([`GridTest::fake_roles`]) and how soon a silent client is
    /// dropped ([`GridTest::fake_inactivity_timeout`]).
    ///
    /// # Errors
    ///
    /// Returns [`TestFailure::State`] if `grid` is not a fake grid at all or if
    /// the grid cannot bind its sockets, and [`TestFailure::Auth`] if the
    /// synthesised credentials do not parse (which would be a bug in this
    /// module, not in the caller's input).
    pub async fn start(grid_flavour: Grid, case: &dyn GridTest) -> Result<Self, TestFailure> {
        let roles = case.fake_roles();
        let imitates = grid_flavour.imitates().ok_or_else(|| {
            TestFailure::State(format!(
                "{grid_flavour} is a live grid; there is nothing to start"
            ))
        })?;
        // Seeded for its ids, but on the machine's calendar: it stands in for
        // a live grid, and the cases judge a stamp (an instant message's, a
        // notice's) against the time they sent it, as they do on aditi.
        let mut builder = sl_fake_grid::FakeGridBuilder::new()
            .deterministic(SEED)
            .epoch(std::time::SystemTime::now())
            .imitates(imitates);
        if let Some(timeout) = case.fake_inactivity_timeout() {
            builder = builder.inactivity_timeout(timeout);
        }
        for (label, first_name, agent_id) in ACCOUNTS {
            // Dressed as the live grids' test avatars are, in clothing over
            // their body parts: a census that copies a worn layer needs one.
            let mut account = sl_fake_grid::AccountConfig::new(first_name, LAST_NAME, PASSWORD)
                .with_agent_id(AgentKey::from(Uuid::from_u128(agent_id)))
                .dressed()
                .with_profile(profile_seed(label, imitates));
            if label == roles.estate_owner {
                account = account.estate_manager();
            }
            if roles.grid_god == Some(label) {
                account = account.god_level(GRID_GOD_LEVEL);
            }
            builder = builder.account(account);
        }
        // The live grid's own frame, not the fake grid's coarser default: a
        // census compares what a region raises in its frames with what the
        // live grid was measured to raise in its own (a held touch).
        let heartbeat = sl_fake_grid::HeartbeatConfig::running(imitates.frame_step());
        let start = sl_fake_grid::RegionConfig {
            name: START_REGION.to_owned(),
            heartbeat,
            object_minute: OBJECT_MINUTE,
            ossl: Some(probe_ossl()),
            ..sl_fake_grid::RegionConfig::default()
        };
        let east = sl_fake_grid::RegionConfig {
            name: EAST_REGION.to_owned(),
            heartbeat,
            ossl: Some(probe_ossl()),
            grid_x: sl_fake_grid::RegionConfig::default()
                .grid_x
                .saturating_add(1),
            ..sl_fake_grid::RegionConfig::default()
        };
        let far = sl_fake_grid::RegionConfig {
            name: FAR_REGION.to_owned(),
            heartbeat,
            grid_x: sl_fake_grid::RegionConfig::default()
                .grid_x
                .saturating_add(FAR_REGION_OFFSET),
            maturity: sl_client_tokio::Maturity::Mature,
            ..sl_fake_grid::RegionConfig::default()
        };
        let scripts = sl_fake_grid::RegionConfig {
            name: SCRIPTS_REGION.to_owned(),
            heartbeat,
            grid_y: sl_fake_grid::RegionConfig::default()
                .grid_y
                .saturating_add(SCRIPTS_REGION_OFFSET),
            ..sl_fake_grid::RegionConfig::default()
        };
        let mut start_scene = sl_fake_grid::catalogue();
        if imitates == sl_fake_grid::ImitatedGrid::OpenSim {
            live_default_region_telehub(&mut start_scene.world);
        }
        if roles.owner_holds_start_land
            && let Some((_label, _first_name, owner)) = ACCOUNTS
                .iter()
                .find(|(label, _first_name, _id)| *label == roles.estate_owner)
        {
            let owner = AgentKey::from(Uuid::from_u128(*owner));
            for parcel in &mut start_scene.world.parcels {
                parcel.owner = sl_client_tokio::OwnerKey::Agent(owner);
                parcel.group = None;
            }
        }
        let (_primary, founder, _founder_id) = ACCOUNTS[0];
        let (_secondary, member, _member_id) = ACCOUNTS[1];
        builder = builder
            .group(sl_fake_grid::GroupConfig {
                group_id: GroupKey::from(Uuid::from_u128(CENSUS_GROUP)),
                name: CENSUS_GROUP_NAME.to_owned(),
                charter: CENSUS_GROUP_CHARTER.to_owned(),
                founder: (founder.to_owned(), LAST_NAME.to_owned()),
                members: vec![(member.to_owned(), LAST_NAME.to_owned())],
            })
            // The rest of the grid search lists, as a grid-wide index does;
            // the OpenSim flavour has no such index and never sees it.
            .directory(sl_fake_grid::fixtures::directory::population())
            .region(start_scene.into_region(start))
            .region(sl_fake_grid::fixtures::border::border().into_region(east))
            .region(far)
            .region(sl_fake_grid::fixtures::scripts_scene::region().into_region(scripts));
        // After the others, since the first region is where an account starts.
        let (_tertiary, _holder, holder_id) = ACCOUNTS[2];
        let closed = sl_fake_grid::RegionConfig {
            name: CLOSED_REGION.to_owned(),
            heartbeat,
            grid_x: sl_fake_grid::RegionConfig::default()
                .grid_x
                .saturating_sub(CLOSED_REGION_OFFSET),
            ..sl_fake_grid::RegionConfig::default()
        };
        let closed_group = (imitates == sl_fake_grid::ImitatedGrid::SecondLife)
            .then(|| GroupKey::from(Uuid::from_u128(SANDBOX_GROUP)));
        let two_west = sl_fake_grid::RegionConfig {
            name: TWO_WEST_REGION.to_owned(),
            heartbeat,
            ossl: Some(probe_ossl()),
            grid_x: sl_fake_grid::RegionConfig::default()
                .grid_x
                .saturating_sub(TWO_WEST_REGION_OFFSET),
            ..sl_fake_grid::RegionConfig::default()
        };
        builder = builder
            .region(
                sl_fake_grid::fixtures::closed_parcel::closed_parcel(
                    AgentKey::from(Uuid::from_u128(holder_id)),
                    closed_group,
                )
                .into_region(closed),
            )
            .region(two_west)
            .region(sl_fake_grid::RegionConfig {
                name: RATED_REGION.to_owned(),
                heartbeat,
                grid_x: sl_fake_grid::RegionConfig::default()
                    .grid_x
                    .saturating_add(RATED_REGION_OFFSET),
                maturity: sl_client_tokio::Maturity::Mature,
                ..sl_fake_grid::RegionConfig::default()
            });
        if imitates == sl_fake_grid::ImitatedGrid::SecondLife {
            let (_tertiary, sandbox_founder, _sandbox_founder_id) = ACCOUNTS[2];
            let group = GroupKey::from(Uuid::from_u128(SANDBOX_GROUP));
            let sandbox = sl_fake_grid::RegionConfig {
                name: SANDBOX_REGION.to_owned(),
                heartbeat,
                grid_y: sl_fake_grid::RegionConfig::default()
                    .grid_y
                    .saturating_sub(SANDBOX_REGION_OFFSET),
                ..sl_fake_grid::RegionConfig::default()
            };
            builder = builder
                .group(sl_fake_grid::GroupConfig {
                    group_id: group,
                    name: SANDBOX_GROUP_NAME.to_owned(),
                    charter: String::new(),
                    founder: (sandbox_founder.to_owned(), LAST_NAME.to_owned()),
                    members: Vec::new(),
                })
                .region(sl_fake_grid::fixtures::sandbox::sandbox(group).into_region(sandbox));
        }
        let grid = builder
            .start()
            .await
            .map_err(|error| TestFailure::State(format!("the fake grid did not start: {error}")))?;
        let logins = grid.logins();
        let credentials = credentials_for(&grid.login_uri())?;
        Ok(Self {
            grid: Arc::new(grid),
            flavour: grid_flavour,
            credentials,
            logins: tokio::sync::Mutex::new(logins),
        })
    }

    /// The fixtures a fake grid supplies for itself: the other avatar and the
    /// census group are accounts and a group it registered, so nobody has to
    /// write them down.
    #[must_use]
    pub fn fixtures() -> Fixtures {
        Fixtures::default()
            .with_other_avatar(other_avatar_id())
            .with_census_group(GroupKey::from(Uuid::from_u128(CENSUS_GROUP)))
            .with_experience(sl_fake_grid::experiences::stranger_experience())
            .with_ban_line_regions(vec![CLOSED_REGION.to_owned()])
    }

    /// The synthesised credentials: three avatars, each naming this grid's
    /// login URI.
    #[must_use]
    pub const fn credentials(&self) -> &Credentials {
        &self.credentials
    }

    /// The running grid.
    #[must_use]
    pub fn grid(&self) -> &sl_fake_grid::FakeGrid {
        &self.grid
    }

    /// The avatar registered under credentials label `label` (`"primary"`,
    /// `"secondary"`, `"tertiary"`).
    ///
    /// # Errors
    ///
    /// Returns [`TestFailure::Auth`] if there is no such account.
    pub fn avatar(&self, label: &str) -> Result<&Avatar, TestFailure> {
        self.credentials
            .select(Some(label))
            .map_err(|error| TestFailure::Auth(error.to_string()))
    }

    /// The grid-side handle onto the session `avatar` just logged in with.
    ///
    /// Drains the login broadcast until it names this avatar, so a run that
    /// logged two accounts in resolves each to its own session rather than to
    /// whichever notice arrived first.
    ///
    /// # Errors
    ///
    /// Returns [`TestFailure::Timeout`] if no login notice for `avatar`
    /// arrives, and [`TestFailure::State`] if the notice names a session the
    /// grid no longer holds.
    pub async fn control_for(&self, avatar: &Avatar) -> Result<FakeControl, TestFailure> {
        // The receiver is borrowed only for the drain: holding it across the
        // session lookup below would make a second `control_for` wait on a lock
        // it does not need.
        let notice = {
            let mut logins = self.logins.lock().await;
            // The harness holds the grid, so the stream never ends by itself:
            // without a deadline a login that was never announced waits for
            // ever.
            let found = tokio::time::timeout(crate::support::REGION_TIMEOUT, async {
                loop {
                    let notice = logins.recv().await.map_err(|error| {
                        TestFailure::Timeout(format!("the fake grid announced no login: {error}"))
                    })?;
                    if notice.first_name == avatar.first() && notice.last_name == avatar.last() {
                        return Ok::<_, TestFailure>(notice);
                    }
                }
            })
            .await
            .map_err(|_elapsed| {
                TestFailure::Timeout("the fake grid announced no login for the avatar".to_owned())
            })??;
            drop(logins);
            found
        };
        let agent = self.grid.agent(&notice).await.ok_or_else(|| {
            TestFailure::State("the fake grid forgot the session it just opened".to_owned())
        })?;
        Ok(FakeControl {
            grid: Arc::clone(&self.grid),
            agent,
        })
    }

    /// Log in as many avatars as `test` needs and assemble the context its body
    /// runs against.
    ///
    /// # Errors
    ///
    /// Returns [`TestFailure::Assertion`] if the case asks for more avatars than
    /// the grid registers, and otherwise propagates the login failures of
    /// [`crate::context::login`] and the lookup failures of
    /// [`avatar`](Self::avatar) / [`control_for`](Self::control_for).
    pub async fn context(&self, test: &dyn GridTest) -> Result<TestContext, TestFailure> {
        let wanted = usize::from(test.accounts_on(self.flavour));
        if wanted == 0 || wanted > ACCOUNTS.len() {
            return Err(TestFailure::Assertion(format!(
                "{} asks for {wanted} avatars; the fake grid registers {}",
                test.name(),
                ACCOUNTS.len()
            )));
        }
        // Never consulted: the fake grid needs no cooldown.
        let cooldown = sl_repl::LoginCooldown::under(std::env::temp_dir());
        let mut sessions: Vec<Session> = Vec::new();
        let mut control: Option<FakeControl> = None;
        for (label, _first_name, _agent_id) in ACCOUNTS.iter().take(wanted) {
            let avatar = self.avatar(label)?;
            sessions.push(
                crate::context::login(crate::context::LoginSpec {
                    grid: self.flavour,
                    avatar,
                    channel: CHANNEL,
                    version: clap::crate_version!(),
                    start_location: test.start_location(self.flavour),
                    cooldown: &cooldown,
                    // Nothing to force: the fake grid rate-limits nothing.
                    force: false,
                    cache_dir: None,
                    probe: if sessions.is_empty() && test.probes_arrival() {
                        sl_client_tokio::CircuitProbe::Observe
                    } else {
                        sl_client_tokio::CircuitProbe::Off
                    },
                    options: None,
                    capabilities: None,
                    handshake_flags: sl_client_tokio::RegionHandshakeReplyFlags::CLIENT_DEFAULT,
                })
                .await?,
            );
            let resolved = self.control_for(avatar).await?;
            control.get_or_insert(resolved);
        }
        let mut sessions = sessions.into_iter();
        let primary = sessions
            .next()
            .ok_or_else(|| TestFailure::Assertion("a case needs at least one avatar".to_owned()))?;
        let context = TestContext::new(
            self.flavour,
            primary,
            sessions.next(),
            sessions.next(),
            Self::fixtures(),
        );
        Ok(match control {
            Some(control) => context.with_fake(control),
            None => context,
        })
    }
}

/// The about text the primary's profile holds on an OpenSim-flavoured grid:
/// 23 bytes of its own, as the local OpenSim's test avatar has.
const OPENSIM_PRIMARY_ABOUT: &str = "The OpenSim test avatar";

/// The id of the classified an OpenSim-flavoured grid's primary has listed
/// before any run: the local OpenSim cannot delete a classified, so its test
/// avatar lists those of runs older than the census's fixed ids.
const OPENSIM_EARLIER_CLASSIFIED: u128 = 0xC0_4F_A6_00_C1;

/// What the account labelled `label` has written into its profile when a fake
/// grid imitating `imitates` starts: what the `profiles` census found the live
/// grid's test avatar holding after earlier runs, which a fake account would
/// otherwise start without.
///
/// On Second Life the primary's texts and its notes about the secondary were
/// written empty by an earlier run's clean-up, which the capability tells from
/// never written (`""` against `undef`); on OpenSim the primary has an about
/// text of its own and a classified an earlier run could not delete.
fn profile_seed(label: &str, imitates: sl_fake_grid::ImitatedGrid) -> sl_fake_grid::ProfileSeed {
    let seed = sl_fake_grid::ProfileSeed::default();
    if label != "primary" {
        return seed;
    }
    match imitates {
        sl_fake_grid::ImitatedGrid::SecondLife => sl_fake_grid::ProfileSeed {
            about_text: Some(String::new()),
            fl_about_text: Some(String::new()),
            home_page: Some(String::new()),
            notes: vec![(other_avatar_id(), String::new())],
            ..seed
        },
        sl_fake_grid::ImitatedGrid::OpenSim => sl_fake_grid::ProfileSeed {
            about_text: Some(OPENSIM_PRIMARY_ABOUT.to_owned()),
            classifieds: vec![(
                ClassifiedKey::from(Uuid::from_u128(OPENSIM_EARLIER_CLASSIFIED)),
                "an earlier run's classified".to_owned(),
            )],
            ..seed
        },
    }
}

/// The viewer channel a fake-grid run reports at login.
const CHANNEL: &str = "sl-conformance-fake";

/// The synthesised credentials for a grid bound at `login_uri`.
///
/// Built as TOML and parsed, rather than assembled field by field, because
/// [`Avatar`] deliberately has no public constructor: a credential is something
/// read from a file the operator owns. This is the one place that is not true,
/// and going the long way round keeps it the one place.
fn credentials_for(login_uri: &url::Url) -> Result<Credentials, TestFailure> {
    use core::fmt::Write as _;

    let mut text = String::from("default_avatar = \"primary\"\n");
    for (label, first_name, _agent_id) in ACCOUNTS {
        // Writing into a `String` cannot fail, so the result carries nothing to
        // report; the alternative would be an error path no input can reach.
        let _infallible = write!(
            text,
            "\n[avatars.{label}]\nfirst = \"{first_name}\"\nlast = \"{LAST_NAME}\"\n\
             password = \"{PASSWORD}\"\nlogin_uri = \"{login_uri}\"\n"
        );
    }
    Credentials::from_toml_str(&text).map_err(|error| TestFailure::Auth(error.to_string()))
}

/// Run `test` against a freshly started `flavour` of the fake grid: log every
/// avatar out and shut the grid down afterwards, whatever happened.
///
/// The whole of what an offline case needs, and what the `cargo test` harness
/// calls once per declared flavour of every name in [`OFFLINE_CASES`] — one
/// test per flavour, so a failure names the grid it happened on and the two
/// run side by side. Unlike the runner this writes no record: the assertion
/// *is* the record, re-made on every test run.
///
/// A case that finishes [`Completeness::Partial`] **fails** here, which is the
/// second membership rule enforced rather than documented: a partial run is a
/// case telling you it could not provoke what it came to assert, and the fake
/// grid is the one grid where that is always fixable — every fixture and every
/// policy it meets is one this workspace wrote. On a live grid the same
/// outcome is honest reporting; on this one it is a to-do.
///
/// # Errors
///
/// Returns the failures of [`run_case`] — a flavour `test` does not
/// declare, or a run that could not start — and otherwise the case's own
/// [`TestFailure`], or [`TestFailure::Assertion`] naming the reason it
/// recorded partial.
pub async fn run_offline_case(test: &dyn GridTest, flavour: Grid) -> Result<(), TestFailure> {
    let run = run_case(test, flavour).await?;
    run.outcome?;
    if run.completeness == Completeness::Partial {
        return Err(TestFailure::Assertion(format!(
            "the case recorded partial offline, so it asserted less than it came to: {}",
            run.note.as_deref().unwrap_or("no reason given")
        )));
    }
    Ok(())
}

/// What one run of a case on a fake grid left behind — everything a record's
/// run entry is built from.
#[expect(
    clippy::module_name_repetitions,
    reason = "read beside the live runs a record also holds, where a bare `Run` is \
              the record's own type"
)]
#[derive(Debug)]
pub struct FakeRun {
    /// Whether the case passed, and why it did not.
    pub outcome: Result<(), TestFailure>,
    /// What the case measured while it ran.
    pub metrics: Metrics,
    /// How much of the behaviour the case actually covered.
    pub completeness: Completeness,
    /// The note explaining a less-than-full completeness.
    pub note: Option<String>,
}

/// How long [`run_case`] gives the fake grid's start and its logins, which run
/// outside the case's own timeout. Each logout after the case is bounded by
/// [`Session::logout`] itself.
const OFFLINE_SETUP: Duration = Duration::from_secs(300);

/// Run `test` once on a freshly started `flavour` of the fake grid and hand
/// back what it measured: the half of [`run_offline_case`] that the runner's
/// `run-offline` shares, so a recorded fake run is the same run the test suite
/// asserts.
///
/// # Errors
///
/// Returns [`TestFailure::Assertion`] if `flavour` is not a fake grid `test`
/// declares, and the failure that stopped the case from starting (the grid,
/// the login, the account resolution). A case that started and failed is an
/// `Ok` whose [`FakeRun::outcome`] is the failure.
pub async fn run_case(test: &dyn GridTest, flavour: Grid) -> Result<FakeRun, TestFailure> {
    if !flavour.is_fake() || !test.grids().contains(&flavour) {
        return Err(TestFailure::Assertion(format!(
            "{} does not declare {flavour}, so running it there would assert nothing it claims",
            test.name()
        )));
    }
    // Outside the case's own timeout, so bounded here: a grid that never
    // binds or a login that never completes would otherwise hold the run.
    // The harness holds the grid up for as long as it is bound.
    let (_harness, mut context) = tokio::time::timeout(OFFLINE_SETUP, async {
        let harness = FakeGridHarness::start(flavour, test).await?;
        let context = harness.context(test).await?;
        Ok::<_, TestFailure>((harness, context))
    })
    .await
    .map_err(|_elapsed| {
        TestFailure::Timeout(format!(
            "the fake grid and its logins were not up {} s after the start",
            OFFLINE_SETUP.as_secs()
        ))
    })??;
    let outcome = crate::isolate::run_and_clear(test, &mut context, test.timeout()).await;
    let (metrics, completeness, note, primary, secondary, tertiary) = context.into_parts();
    for session in [Some(primary), secondary, tertiary].into_iter().flatten() {
        if let Err(error) = session.logout().await {
            tracing::warn!("logout error after the offline case: {error}");
        }
    }
    Ok(FakeRun {
        outcome,
        metrics,
        completeness,
        note,
    })
}

#[cfg(test)]
mod tests {
    use super::{ACCOUNTS, OFFLINE_CASES, RUNNER_ONLY, SINGLE_FLAVOUR, credentials_for};
    use crate::grid::Grid;
    use crate::registry::find;
    use pretty_assertions::assert_eq;

    /// No first name is a word of what the probe runner writes itself, which
    /// its transcripts would otherwise hold as `<first>`.
    #[test]
    fn no_first_name_is_a_word_the_runner_writes() {
        for (_label, first_name, _agent_id) in ACCOUNTS {
            let name = first_name.to_ascii_lowercase();
            for written in ["sl-conformance-probe", "sl-conformance lsl-probes"] {
                assert!(
                    !written
                        .split(|c: char| !c.is_alphanumeric())
                        .any(|word| word == name),
                    "{first_name} is a word of {written:?}"
                );
            }
        }
    }

    /// Every synthesised account resolves under its own label, names the grid's
    /// URI, and is distinct from the others — which is what the runner's
    /// secondary/tertiary resolution walks the file for.
    #[test]
    fn the_synthesised_credentials_name_three_distinct_accounts() -> Result<(), String> {
        let uri: url::Url = "http://127.0.0.1:12345/"
            .parse()
            .map_err(|error| format!("{error}"))?;
        let credentials = credentials_for(&uri).map_err(|error| format!("{error}"))?;
        let mut names = Vec::new();
        for (label, first_name, _agent_id) in ACCOUNTS {
            let avatar = credentials
                .select(Some(label))
                .map_err(|error| format!("{label}: {error}"))?;
            assert_eq!(avatar.first(), first_name);
            assert_eq!(avatar.login_uri(), Some("http://127.0.0.1:12345/"));
            names.push(avatar.first().to_owned());
        }
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), ACCOUNTS.len(), "the accounts are not distinct");
        Ok(())
    }

    /// The offline list and the registry agree: every name resolves, every one
    /// of them declares a fake grid, and no case declares a fake grid without
    /// being listed — offline, or as one the runner alone takes there
    /// ([`RUNNER_ONLY`]). A list that drifted either way would silently stop running
    /// a case the pre-commit suite believes it runs.
    ///
    /// *A* fake grid, not a particular one: which flavours a case declares is
    /// checked by the next test, and a case that moved from one to the other
    /// would otherwise vanish from the offline suite without a word.
    #[test]
    fn the_offline_list_matches_the_registry() {
        for name in OFFLINE_CASES {
            let test = find(name);
            assert!(test.is_some(), "the offline case {name} is not registered");
            assert!(
                test.is_some_and(|test| test.grids().iter().any(|grid| grid.is_fake())),
                "the offline case {name} does not declare any fake grid"
            );
        }
        for (name, _reason) in RUNNER_ONLY {
            assert!(
                !OFFLINE_CASES.contains(name),
                "{name} is both an offline case and one the runner alone takes"
            );
        }
        for test in crate::registry::registry() {
            let listed = OFFLINE_CASES.contains(&test.name())
                || RUNNER_ONLY
                    .iter()
                    .any(|(name, _reason)| *name == test.name());
            assert_eq!(
                test.grids().iter().any(|grid| grid.is_fake()),
                listed,
                "{} declares a fake grid but is not in OFFLINE_CASES or RUNNER_ONLY (or the \
                 reverse)",
                test.name()
            );
        }
    }

    /// Every offline case declares both fake flavours, except exactly the ones
    /// [`SINGLE_FLAVOUR`] names — and those declare the one it says. A case
    /// that quietly dropped a flavour would stop holding that half of the fake
    /// grid to its live grid without anything failing.
    #[test]
    fn every_offline_case_runs_on_both_flavours_unless_exempt() -> Result<(), String> {
        for name in OFFLINE_CASES {
            let test = find(name).ok_or_else(|| format!("{name} is not registered"))?;
            let declared: Vec<Grid> = test
                .grids()
                .iter()
                .copied()
                .filter(|grid| grid.is_fake())
                .collect();
            let expected = SINGLE_FLAVOUR
                .iter()
                .find(|(exempt, _flavour, _reason)| exempt == name)
                .map_or_else(
                    || vec![Grid::FakeSl, Grid::FakeOpensim],
                    |(_exempt, flavour, _reason)| vec![*flavour],
                );
            let mut sorted = declared.clone();
            sorted.sort_by_key(|grid| grid.dir_name());
            let mut expected_sorted = expected;
            expected_sorted.sort_by_key(|grid| grid.dir_name());
            assert_eq!(
                sorted, expected_sorted,
                "{name} declares {declared:?} among the fake grids"
            );
        }
        for (name, _flavour, _reason) in SINGLE_FLAVOUR {
            assert!(
                OFFLINE_CASES.contains(name),
                "{name} is exempted from running on both flavours but is not an offline case"
            );
        }
        Ok(())
    }
}
