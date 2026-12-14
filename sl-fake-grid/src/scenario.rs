//! Scriptable content: what a region's sessions are seeded with and what
//! greets an arriving avatar.
//!
//! A [`Scenario`] is the fake grid's whole content model — everything else
//! in this crate is protocol glue. The `setup` closure runs against a fresh
//! [`SimSession`] before the login response is built, populating the fixture
//! stores the CAPS and UDP surfaces serve (inventory, parcels, simulator
//! features, display names, …); the `setup_for_agent` closure runs immediately
//! after it with the avatar the session belongs to, for the fixtures that have
//! to name the logged-in agent (which `setup` cannot: the circuit is not open
//! yet, so the session has no agent); the `on_agent_arrived` closure runs right
//! after the agent's movement completes and the arrival world burst went
//! out (content pushed at the arriving client); the asset store backs the binary asset-delivery caps
//! (`GetTexture`, `GetMesh`, `ViewerAsset`) and every save that lands in
//! them (`uploads.rs`); the [`UdpAssetFixtures`] back what is left of
//! the legacy UDP asset paths (`Xfer`, the estate covenant, the estate
//! terrain RAW file); the [`SceneFixtures`] are the parcels and
//! objects pushed at an arriving agent and replayed on request; the
//! `on_event` hook sees every drained [`ServerEvent`] for behaviour the
//! stock fixtures do not cover; and the [`Timeline`] is the one part that acts
//! on its own, running scripted steps once the agent has arrived.

use std::sync::Arc;
use std::time::{Duration, Instant};

use sl_proto::{
    AssetKey, AssetType, ChatSource, ChatType, InventoryFolder, InventoryItem, InventoryType,
    LindenAmount, ParcelVoiceInfo, Permissions, Permissions5, RegionLocalObjectId,
    RegionLocalParcelId, SaleType, ServerEvent, SimSession, TaskInventoryItem, VoiceChannelUri,
    Wearable,
};
use sl_types::key::{AgentKey, InventoryFolderKey, InventoryKey, ObjectKey, OwnerKey, ParcelKey};

use crate::timeline::Timeline;
use crate::udp_assets::UdpAssetFixtures;
use crate::world::{
    AvatarIdentity, ObjectCost, SceneFixtures, TaskInventory, box_prim, region_wide_parcel,
};

/// A hook run under the session lock against the machine (fixture setup,
/// on-arrival content pushes), stamped with the grid's clock
/// ([`crate::time::Now`]) so a hook that sends never has to reach for
/// [`Instant::now`] itself.
pub type SimHook = Arc<dyn Fn(&mut SimSession, Instant) + Send + Sync>;

/// A hook run under the session lock for every drained [`ServerEvent`],
/// after the stock fixture behaviour answered it, with the same stamp the
/// stock behaviour used.
pub type SimEventHook = Arc<dyn Fn(&mut SimSession, &ServerEvent, Instant) + Send + Sync>;

/// A hook run under the session lock right after [`Scenario::setup`], with the
/// **avatar this session belongs to** — the fixture seeding that cannot be
/// written down until the grid knows who logged in.
///
/// [`setup`](Scenario::setup) runs against a session that has no agent yet:
/// [`SimSession::agent_id`](sl_proto::SimSession::agent_id) is `None` until the
/// circuit opens, so a fixture that states a *relationship* between the agent
/// and something — an experience it owns, a parcel it holds, a group it is in —
/// has nothing to name on either side. This hook is the same seeding, one step
/// later: the login has been matched to an account, so the identity is real,
/// and a fixture written here can put the logged-in avatar's own id in the
/// record rather than a stand-in's.
pub type AgentHook = Arc<dyn Fn(&mut SimSession, &AvatarIdentity, Instant) + Send + Sync>;

/// The scripted content for one region.
#[derive(Clone)]
pub struct Scenario {
    /// Seeds a fresh session's fixture stores before login completes.
    pub setup: SimHook,
    /// Seeds the part of the fixture set that names the **agent**, right after
    /// [`setup`](Self::setup) — see [`AgentHook`].
    pub setup_for_agent: Option<AgentHook>,
    /// Runs after the arrival world burst when the agent's movement completes.
    pub on_agent_arrived: Option<SimHook>,
    /// Runs for every drained [`ServerEvent`], after the stock behaviour.
    pub on_event: Option<SimEventHook>,
    /// The binary assets this region's content references, folded into the
    /// **grid-wide** store when the grid starts (`assets.rs`).
    ///
    /// A region states what its own content needs; it does not own a store.
    /// An asset id names a blob the whole grid knows, and a viewer fetches
    /// every one of them over its root region's capability — including the
    /// textures of the neighbour it can see across a border.
    pub assets: sl_proto::InMemoryAssetSource,
    /// The content behind the legacy UDP asset paths.
    pub udp_assets: UdpAssetFixtures,
    /// The parcels and objects of the region (pushed on arrival, replayed on
    /// request).
    pub world: SceneFixtures,
    /// What happens to a session here because **time passed**: the scripted
    /// steps run from the moment the agent arrives ([`crate::timeline`]).
    ///
    /// Empty by default. Everything else in a scenario answers something a
    /// client asked for; this is the only part that acts on its own.
    pub timeline: Timeline,
    /// The objects the region's prims hold in their contents and their scripts
    /// can rez, each the linkset an object item stands for
    /// ([`HeldObject`]), folded into the grid when it starts.
    pub held_objects: Vec<HeldObject>,
}

/// An object a prim holds in its contents, as the linkset its object item
/// stands for: what `llRezObject` puts in the world, scripts and all.
///
/// A grid rezzes an object item's scripts back only from a linkset it took
/// itself (`crate::assets`), and no object body carries a script in a form a
/// rez could run. So a fixture whose script rezzes something states what it
/// rezzes here, and the grid files it as though it had taken it: the scripts
/// come back fresh, with `on_rez` and the start parameter they were rezzed
/// with.
#[derive(Debug, Clone)]
pub struct HeldObject {
    /// The object item, in some prim's contents, the linkset stands for.
    pub item: InventoryKey,
    /// Its prims, root first: each record (the root's position is replaced
    /// by where it is rezzed, a child's is its offset from the root) and its
    /// contents, if anything is in it.
    pub prims: Vec<(sl_proto::Object, Option<TaskInventory>)>,
}

impl std::fmt::Debug for Scenario {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Scenario")
            .field("setup", &"<closure>")
            .field(
                "setup_for_agent",
                &self.setup_for_agent.as_ref().map(|_| "<closure>"),
            )
            .field(
                "on_agent_arrived",
                &self.on_agent_arrived.as_ref().map(|_| "<closure>"),
            )
            .field("on_event", &self.on_event.as_ref().map(|_| "<closure>"))
            .field("udp_assets", &self.udp_assets)
            .field("world", &self.world)
            .field("timeline", &self.timeline)
            .field("held_objects", &self.held_objects)
            .finish_non_exhaustive()
    }
}

impl Scenario {
    /// An empty scenario: no fixtures, no arrival content, no assets.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            setup: Arc::new(|_, _| {}),
            setup_for_agent: None,
            on_agent_arrived: None,
            on_event: None,
            assets: sl_proto::InMemoryAssetSource::new(),
            udp_assets: UdpAssetFixtures::new(),
            world: SceneFixtures::new(),
            timeline: Timeline::new(),
            held_objects: Vec::new(),
        }
    }
}

impl Default for Scenario {
    /// The stock scenario: a small standard inventory and library, one
    /// region-wide parcel, the agent's own experience relationships
    /// (`default_agent_setup`), a chat greeting on arrival, the stock assets
    /// ([`default_assets`]), the stock UDP asset fixtures
    /// ([`default_udp_assets`]), and the stock world ([`default_world`]: the
    /// region-wide parcel's record and the scripted object as a visible box).
    fn default() -> Self {
        Self {
            setup: Arc::new(default_setup),
            setup_for_agent: Some(Arc::new(default_agent_setup)),
            on_agent_arrived: Some(Arc::new(default_arrival)),
            on_event: None,
            assets: default_assets(),
            udp_assets: default_udp_assets(),
            world: default_world(),
            timeline: Timeline::new(),
            held_objects: Vec::new(),
        }
    }
}

/// The stock asset store: the **library** assets a viewer asks any grid for
/// before it has been told about a single fixture — one JPEG2000 solid per
/// default Linden terrain detail texture, one stand-in per built-in sky, water
/// and prim texture ([`sl_test_assets::builtin::library_textures`]), and one
/// Ogg Vorbis tone per built-in UI sound
/// ([`sl_test_assets::builtin::library_sounds`]).
///
/// A fake grid is a grid *with a library*, so answering a Linden library id
/// under its real UUID is honest — and not answering is expensive: each of the
/// twelve is otherwise a fetch that burns its whole retry budget on every
/// arrival, and the ground shades flat, the sky has no sun in it, and every
/// prim nobody textured is a hole — which is *every* prim this grid makes,
/// since [`box_prim`] and the rez path both name the
/// default prim texture. The sounds cost no retries (a sound is
/// asked for once and then given up on) but cost every one of the viewer's own
/// events its voice: no typing chirp, no money chime, no teleport whoosh.
///
/// A texture that cannot be encoded is simply not registered (none of these
/// can fail: they are all small, non-empty and four-component).
#[must_use]
pub fn default_assets() -> sl_proto::InMemoryAssetSource {
    let mut assets = sl_proto::InMemoryAssetSource::new();
    match sl_test_assets::terrain_detail_solids() {
        Ok(solids) => {
            for (id, j2c) in solids {
                let _previous = assets.insert(AssetKey::from(id), j2c);
            }
        }
        Err(error) => tracing::warn!("encoding the terrain detail textures failed: {error}"),
    }
    match sl_test_assets::builtin::library_textures() {
        Ok(builtins) => {
            for (id, j2c) in builtins {
                let _previous = assets.insert(AssetKey::from(id), j2c);
            }
        }
        Err(error) => tracing::warn!("encoding the built-in library textures failed: {error}"),
    }
    // The built-in UI sounds, for the same reason and with the same honesty:
    // they are library ids, no viewer ships one, and a grid that answers none
    // of them makes every one of a viewer's own events silent.
    match sl_test_assets::builtin::library_sounds() {
        Ok(sounds) => {
            for (id, ogg) in sounds {
                let _previous = assets.insert(AssetKey::from(id), ogg);
            }
        }
        Err(error) => tracing::warn!("encoding the built-in UI sounds failed: {error}"),
    }
    // The four library body parts the stock account is dressed in. A viewer
    // that ships them answers them locally and never asks -- but anything
    // else reading the account's outfit (a conformance case pulling a worn
    // asset over `ViewerAsset`) fetches them like any other asset, and a grid
    // that dresses an avatar in an asset it will not serve is lying about what
    // it has.
    for (id, wearable) in sl_test_assets::builtin::library_wearables() {
        let _previous = assets.insert(AssetKey::from(id), wearable);
    }
    // What a dressed account wears over its body parts ([`dress`]).
    for worn in sl_test_assets::inventory::worn_clothing() {
        let _previous = assets.insert(AssetKey::from(worn.asset_id), worn.body);
    }
    // The assets Second Life's placeholder wearables reply names, which it
    // serves as wearables of their types (`outfits` and `asset-fetch-http`,
    // aditi): a stand-in of each type under each id.
    for placeholder in crate::agent_requests::WearablesReply::Placeholders.stated(&[]) {
        if let Some(id) = placeholder.asset_id {
            let wearable = sl_test_assets::builtin::stand_in_wearable(
                placeholder.wearable_type,
                "Placeholder",
            );
            let _previous = assets.insert(AssetKey::from(id), wearable);
        }
    }
    // One real body per inventory class the stock account is seeded with. The
    // ids are the fixture table's own, so the id in the item and the id in the
    // store are the same id by construction rather than by two places agreeing
    // -- which is the whole point: an asset id a grid hands out has to name
    // bytes that grid can serve.
    match sl_test_assets::inventory::seeded_assets() {
        Ok(fixtures) => {
            for fixture in fixtures {
                let _previous = assets.insert(AssetKey::from(fixture.asset_id), fixture.body);
            }
        }
        Err(error) => tracing::warn!("writing the seeded inventory bodies failed: {error}"),
    }
    // The stock scripted object's script, which used to be stated as task-item
    // bytes and is now an ordinary asset like every other -- a task item
    // resolves through its own `asset_id` against this store.
    let _previous = assets.insert(
        AssetKey::from(uuid::Uuid::from_u128(SCRIPT_ASSET)),
        STOCK_SCRIPT_BODY.to_vec(),
    );
    let _previous = assets.insert(
        AssetKey::from(uuid::Uuid::from_u128(BROKEN_SCRIPT_ASSET)),
        STOCK_BROKEN_SCRIPT_BODY.to_vec(),
    );
    assets
}

/// The stock agent inventory root folder id.
const AGENT_ROOT: u128 = 0xFA01;
/// The stock "Clothing" folder under the agent root.
const AGENT_CLOTHING: u128 = 0xFA02;
/// The standard system folders every account has, as `(folder type, name)`.
///
/// A real grid creates these when the account is made, and the reference
/// viewer requires them: `LLInventoryModel::validate` calls the ten
/// asset-type folders (textures, sounds, objects, notecards, scripts, body
/// parts, photo album, lost and found, animations, gestures) **fatal** when
/// absent, because the viewer cannot create those itself — only the grid can.
/// The remainder it will create over AIS if missing, but seeding them keeps a
/// fresh login from generating a burst of folder-creation traffic that has
/// nothing to do with what a test is looking at.
///
/// Ids are `AGENT_SYSTEM_FOLDER_BASE + folder type`, so each is stable and
/// derivable rather than another hand-maintained constant per folder.
///
/// Types are `LLFolderType::EType` (`indra/llinventory/llfoldertype.h`).
const AGENT_SYSTEM_FOLDERS: &[(i8, &str)] = &[
    (0, "Textures"),
    (1, "Sounds"),
    (2, "Calling Cards"),
    (3, "Landmarks"),
    (6, "Objects"),
    (7, "Notecards"),
    (10, "Scripts"),
    (13, "Body Parts"),
    (14, "Trash"),
    (15, "Photo Album"),
    (16, "Lost And Found"),
    (20, "Animations"),
    (21, "Gestures"),
    (23, "Favorites"),
    (46, "Current Outfit"),
    (48, "My Outfits"),
    // `FT_MESH`. Seeded because the stock account holds a mesh, and without a
    // folder of its class it falls back to the agent root -- which leaves the
    // root holding one child the reference viewer's model does not, and its
    // descendent count disagreeing with the grid's for the whole session.
    (49, "Meshes"),
    (50, "Received Items"),
    (56, "Settings"),
    (57, "Materials"),
];

/// The id base for the [`AGENT_SYSTEM_FOLDERS`]; each folder's id is this plus
/// its folder type. Chosen clear of the other `0xFAxx` fixture ids.
const AGENT_SYSTEM_FOLDER_BASE: u128 = 0xFA80;

/// Whether `folder` is one of the stock folders [`default_setup`] seeds with
/// the same id for every agent.
fn is_stock_folder(folder: InventoryFolderKey) -> bool {
    let id = folder.uuid().as_u128();
    id == AGENT_ROOT
        || id == AGENT_CLOTHING
        || AGENT_SYSTEM_FOLDERS.iter().any(|&(folder_type, _name)| {
            u128::try_from(folder_type)
                .is_ok_and(|offset| id == AGENT_SYSTEM_FOLDER_BASE.saturating_add(offset))
        })
}

/// Makes the stock folders `agent`'s own: each gets an id of its own,
/// derived from the agent's, as every account's folders have on a live grid.
/// Run once every fixture has been seeded, so whatever a fixture filed in a
/// stock folder ([`class_folder`]) follows it. Without it two avatars logged
/// in together have one Calling Cards folder between them, and nothing that
/// names a folder can say whose it is.
///
/// The agent's id is turned half way round before it is mixed in: the stock
/// ids and a fake grid's agent ids are both small numbers, and mixed in as
/// they are one agent's root could come out as another agent's Clothing.
/// Turned, the agent's half and the folder's half do not overlap.
pub(crate) fn own_stock_folders(sim: &mut SimSession, agent: sl_types::key::AgentKey) {
    let salt = agent.uuid().as_u128().rotate_left(64);
    sim.agent_inventory_mut().rename_folders(|folder| {
        if is_stock_folder(folder) {
            InventoryFolderKey::from(uuid::Uuid::from_u128(folder.uuid().as_u128() ^ salt))
        } else {
            folder
        }
    });
}

/// The id base for the seeded per-class fixture items; each item's id is this
/// plus its `LLAssetType` code, so an item id names its class the way its asset
/// id does ([`sl_test_assets::inventory::fixture_id`]).
const AGENT_FIXTURE_ITEM_BASE: u128 = 0xFA_E000;

/// The inventory item id for the seeded fixture of `asset_type`.
///
/// Public because a test that saves over one of these items has to name it, and
/// re-deriving the same id from the fixture id base on the far side would be
/// the fixture's layout written down twice.
#[must_use]
pub fn fixture_item_id(asset_type: AssetType) -> InventoryKey {
    let code = u128::try_from(asset_type.to_code()).unwrap_or(0);
    InventoryKey::from(uuid::Uuid::from_u128(
        AGENT_FIXTURE_ITEM_BASE.saturating_add(code),
    ))
}

/// The system folder an item of `asset_type` belongs in.
///
/// A real grid files an item by its class, and the reference viewer's inventory
/// validation complains about one filed in the wrong place. The folder *type*
/// is the class's own code for every class that has a folder — LL uses one
/// numbering for both — and a class with no folder of its own (a wearable
/// layer, a material) falls back to the agent root, as it does on a real grid.
#[must_use]
pub fn class_folder(asset_type: AssetType) -> InventoryFolderKey {
    let code = asset_type.to_code();
    if AGENT_SYSTEM_FOLDERS
        .iter()
        .any(|&(folder_type, _name)| i32::from(folder_type) == code)
    {
        return folder_key(
            AGENT_SYSTEM_FOLDER_BASE.saturating_add(u128::try_from(code).unwrap_or(0)),
        );
    }
    // A clothing layer lives in Clothing, which is not a system folder here but
    // is the folder the stock tree has always had.
    if matches!(asset_type, AssetType::Clothing) {
        return folder_key(AGENT_CLOTHING);
    }
    folder_key(AGENT_ROOT)
}

/// An `LLAssetType` / `LLInventoryType` code narrowed to the `i8` an inventory
/// item's wire block carries, falling back to LL's own "none" sentinel.
fn narrow_class(code: i32) -> i8 {
    i8::try_from(code).unwrap_or(-1)
}

/// The id base for the body-part inventory items; each item's id is this plus
/// its wearable type.
const AGENT_BODY_PART_ITEM_BASE: u128 = 0xFA_C000;

/// The id base for the Current Outfit Folder links to those items.
const AGENT_COF_LINK_BASE: u128 = 0xFA_D000;

/// `AT_BODYPART`: the asset and inventory type a body-part wearable carries.
const ASSET_TYPE_BODYPART: i8 = 13;

/// `AT_LINK`: the type of a Current Outfit Folder link. A link's `asset_id` is
/// the **item** it points at, not an asset.
const ASSET_TYPE_LINK: i8 = 24;

/// `FT_BODYPART`, the folder the wearables themselves live in.
const FOLDER_TYPE_BODY_PARTS: i8 = 13;

/// `FT_CURRENT_OUTFIT`, the folder whose links say what is being worn.
const FOLDER_TYPE_CURRENT_OUTFIT: i8 = 46;
/// The stock library root folder id.
const LIB_ROOT: u128 = 0xFB01;
/// The stock library item inside the library root — one of the library body
/// parts the account wears, under Linden's own id, which the grid also serves.
const LIB_TEXTURE: u128 = 0xFB11;
/// The stock library's sub-folder: a small folder of library body parts, as
/// both grids' libraries hold folders of a few items a viewer copies whole.
const LIB_BODY_PARTS: u128 = 0xFB02;
/// The first of the items in [`LIB_BODY_PARTS`].
const LIB_BODY_PART_BASE: u128 = 0xFB21;
/// The stock region-wide parcel id.
const PARCEL: u128 = 0xFC01;
/// The stock creator/owner agent id used for fixture items.
const FIXTURE_CREATOR: u128 = 0xFD01;

/// The agent that owns the seeded library — the fixture creator, who owns
/// every stock item — which the login response names as
/// `inventory-lib-owner`.
pub(crate) fn library_owner() -> AgentKey {
    AgentKey::from(uuid::Uuid::from_u128(FIXTURE_CREATOR))
}

/// The stock scripted object's full key.
const SCRIPTED_OBJECT: u128 = 0xFE01;
/// The stock scripted object's region-local id.
pub const STOCK_SCRIPTED_OBJECT_LOCAL_ID: RegionLocalObjectId = RegionLocalObjectId(0xF0);
/// The stock script item inside the scripted object.
const SCRIPT_ITEM: u128 = 0xFE11;
/// The stock script item's asset id.
const SCRIPT_ASSET: u128 = 0xFE21;
/// The stock script item that does not compile, inside the scripted object.
const BROKEN_SCRIPT_ITEM: u128 = 0xFE12;
/// The asset id of the script that does not compile.
const BROKEN_SCRIPT_ASSET: u128 = 0xFE22;
/// The stock task-inventory serial.
const SCRIPTED_OBJECT_SERIAL: i16 = 1;
/// The stock named `Xfer` file.
pub const STOCK_XFER_FILE: &str = "motd.txt";
/// The stock named `Xfer` file's contents.
pub const STOCK_XFER_FILE_BODY: &[u8] = b"Welcome to the fake grid.\n";
/// The stock script item's source text.
pub const STOCK_SCRIPT_BODY: &[u8] =
    b"default\n{\n    state_entry()\n    {\n        llSay(0, \"Hello, fake grid!\");\n    }\n}\n";
/// The source of the stock script that does not compile: a missing
/// expression on line 5, so that a Save of it in a viewer's editor is answered
/// with the compile error, and a viewer's error list has something to show.
pub const STOCK_BROKEN_SCRIPT_BODY: &[u8] =
    b"default\n{\n    state_entry()\n    {\n        integer x = ;\n    }\n}\n";
/// The stock estate covenant notecard body.
pub const STOCK_COVENANT_BODY: &[u8] = b"Fake grid covenant: be excellent to each other.\n";
/// The stock flat terrain height, in metres.
pub const STOCK_TERRAIN_HEIGHT_M: u8 = 25;

/// The stock scripted object's key.
#[must_use]
pub fn stock_scripted_object() -> ObjectKey {
    ObjectKey::from(uuid::Uuid::from_u128(SCRIPTED_OBJECT))
}

/// The stock script item (the first entry of the scripted object's task
/// inventory, whose source is [`STOCK_SCRIPT_BODY`]).
#[must_use]
pub fn stock_script_item() -> TaskInventoryItem {
    let creator = AgentKey::from(uuid::Uuid::from_u128(FIXTURE_CREATOR));
    TaskInventoryItem {
        item_id: InventoryKey::from(uuid::Uuid::from_u128(SCRIPT_ITEM)),
        parent_task: stock_scripted_object(),
        permissions: Permissions5 {
            base: Permissions::from_bits(0x7fff_ffff),
            owner: Permissions::from_bits(0x7fff_ffff),
            group: Permissions::from_bits(0),
            everyone: Permissions::from_bits(0),
            next_owner: Permissions::from_bits(0x0008_e000),
        },
        creator_id: creator,
        last_owner_id: creator,
        owner: OwnerKey::Agent(creator),
        group: None,
        group_owned: false,
        asset_id: Some(AssetKey::from(uuid::Uuid::from_u128(SCRIPT_ASSET))),
        asset_type: AssetType::ScriptText,
        inv_type: InventoryType::Script,
        flags: 0,
        sale_type: SaleType::NotForSale,
        sale_price: LindenAmount(0),
        name: "Hello Script".to_owned(),
        description: String::new(),
        creation_date: 1_700_000_000,
    }
}

/// The stock script that does not compile ([`STOCK_BROKEN_SCRIPT_BODY`]),
/// the scripted object's second item: the fixture a Save's error path is
/// exercised on, offline and by anyone opening it in a viewer.
#[must_use]
pub fn stock_broken_script_item() -> TaskInventoryItem {
    TaskInventoryItem {
        item_id: InventoryKey::from(uuid::Uuid::from_u128(BROKEN_SCRIPT_ITEM)),
        asset_id: Some(AssetKey::from(uuid::Uuid::from_u128(BROKEN_SCRIPT_ASSET))),
        name: "Broken Script".to_owned(),
        ..stock_script_item()
    }
}

/// The stock UDP asset fixtures: the `motd.txt` `Xfer` file and the covenant
/// notecard.
///
/// Neither the *listing* the stock script item appears in nor its *bytes* are
/// here any more. The listing is the region's, stated by [`default_world`]
/// beside the object that holds it; the bytes are an ordinary asset in the
/// grid-wide store ([`default_assets`]), reached through the item's own
/// `asset_id` — which is what lets an item written into a prim at runtime be
/// read back at all. The covenant stays because it belongs to no item: it is
/// addressed by estate asset type, and the estate's covenant id is served from
/// the store only where the store holds it — a covenant set from a notecard
/// saved on the grid — so this body stands in for an id named without one.
///
/// No terrain RAW heightmap: a session whose scenario names none serves the
/// region's own ground
/// ([`RegionConfig::terrain`](crate::RegionConfig::terrain)), so the estate
/// download matches what the viewer is standing on. Name one
/// ([`UdpAssetFixtures::with_terrain_raw`], e.g. from
/// [`flat_terrain_raw`](crate::flat_terrain_raw)) to serve a heightmap that
/// deliberately differs.
#[must_use]
pub fn default_udp_assets() -> UdpAssetFixtures {
    UdpAssetFixtures::new()
        .with_xfer_file(STOCK_XFER_FILE, STOCK_XFER_FILE_BODY)
        .with_estate_covenant(STOCK_COVENANT_BODY)
}

/// The stock parcel's name.
pub const STOCK_PARCEL_NAME: &str = "Fake Grid Parcel";
/// How much script time the stock scripted object is reported to have used —
/// what a top-scripts report scores it by.
pub const STOCK_SCRIPT_TIME: Duration = Duration::from_millis(1_250);
/// How much script memory the stock scripted object is reported to hold, in
/// bytes — the `DataExtended` half of its report row.
pub const STOCK_SCRIPT_MEMORY_BYTES: f32 = 8_192.0;
/// The stock scripted object's region-local position (a box resting on
/// the flat stock terrain, a few metres from the arrival point).
pub const STOCK_SCRIPTED_OBJECT_POSITION: sl_types::lsl::Vector = sl_types::lsl::Vector {
    x: 132.0,
    y: 128.0,
    z: 25.5,
};

/// The stock world: one region-wide public parcel owned by the fixture
/// creator ([`STOCK_PARCEL_LOCAL_ID`], [`STOCK_PARCEL_NAME`]) — the same
/// parcel the stock setup registers for `RemoteParcelRequest` and voice —
/// and the stock scripted object ([`stock_scripted_object`],
/// [`STOCK_SCRIPTED_OBJECT_LOCAL_ID`]) rezzed as a 1 m box at
/// [`STOCK_SCRIPTED_OBJECT_POSITION`], holding [`stock_script_item`] in its
/// task inventory — so the listing describes an object the viewer can
/// actually see and click, and the two are stated in one place.
#[must_use]
pub fn default_world() -> SceneFixtures {
    let creator = AgentKey::from(uuid::Uuid::from_u128(FIXTURE_CREATOR));
    let mut world = SceneFixtures::new();
    world.add_parcel(
        region_wide_parcel(
            STOCK_PARCEL_LOCAL_ID,
            OwnerKey::Agent(creator),
            STOCK_PARCEL_NAME,
        ),
        stock_parcel_id(),
        STOCK_PARCEL_DWELL,
    );
    world.objects.push(box_prim(
        STOCK_SCRIPTED_OBJECT_LOCAL_ID,
        stock_scripted_object(),
        creator,
        STOCK_SCRIPTED_OBJECT_POSITION,
        sl_types::lsl::Vector {
            x: 1.0,
            y: 1.0,
            z: 1.0,
        },
    ));
    if world
        .add_task_inventory(
            STOCK_SCRIPTED_OBJECT_LOCAL_ID,
            TaskInventory::stated(
                SCRIPTED_OBJECT_SERIAL,
                vec![stock_script_item(), stock_broken_script_item()],
            ),
        )
        .is_err()
    {
        tracing::error!("the stock scripted object is not in the stock region");
    }
    // A seat a test sits on, its sitter where a fixture seat puts one.
    if let Some(seat) = world
        .objects
        .seat_settings_mut(STOCK_SCRIPTED_OBJECT_LOCAL_ID)
    {
        *seat = crate::world::fixture_seat();
    }
    // The object holds a script, so the region's top-scripts report is about
    // it. Its script is stopped, so it costs the region's engine nothing, and
    // the report states a cost instead: without it the stock grid answers every
    // top-objects request with an empty list, which exercises one line of a
    // viewer's window and none of the rest.
    if world
        .objects
        .set_cost(
            STOCK_SCRIPTED_OBJECT_LOCAL_ID,
            ObjectCost::scripted(STOCK_SCRIPT_TIME).with_resources(STOCK_SCRIPT_MEMORY_BYTES, 1),
        )
        .is_err()
    {
        tracing::error!("the stock scripted object is not in the stock region");
    }
    world
}

/// An [`InventoryFolderKey`] from a small fixture constant.
fn folder_key(id: u128) -> InventoryFolderKey {
    InventoryFolderKey::from(uuid::Uuid::from_u128(id))
}

/// A minimal deterministic inventory item for the stock fixtures.
fn stock_item(id: u128, folder: InventoryFolderKey, name: &str) -> InventoryItem {
    InventoryItem {
        item_id: InventoryKey::from(uuid::Uuid::from_u128(id)),
        folder_id: folder,
        name: name.to_owned(),
        description: String::new(),
        asset_id: uuid::Uuid::from_u128(id.wrapping_add(0x1000)),
        item_type: 0,
        inv_type: 0,
        flags: 0,
        sale_type: 0,
        sale_price: None,
        creation_date: 0,
        owner: OwnerKey::Agent(AgentKey::from(uuid::Uuid::from_u128(FIXTURE_CREATOR))),
        last_owner_id: uuid::Uuid::nil(),
        creator_id: AgentKey::from(uuid::Uuid::from_u128(FIXTURE_CREATOR)),
        group: None,
        permissions: sl_proto::Permissions5::default(),
    }
}

/// The region-local id of the stock region-wide parcel.
pub const STOCK_PARCEL_LOCAL_ID: RegionLocalParcelId = RegionLocalParcelId(1);

/// The dwell the stock parcel reports: none, as a region nobody has visited.
pub const STOCK_PARCEL_DWELL: f32 = 0.0;

/// The grid-wide id of the stock region-wide parcel — the id a
/// `RemoteParcelRequest` resolves a location on it to, and the one its dwell
/// and search listing are keyed on.
#[must_use]
pub fn stock_parcel_id() -> ParcelKey {
    ParcelKey::from(uuid::Uuid::from_u128(PARCEL))
}

/// The first item id the clothing a dressed account wears takes, one per slot
/// above it.
const WORN_CLOTHING_ITEM_BASE: u128 = 0x5EED_C107_1000_0000_0000_0000_0000_0000;

/// The first id its Current Outfit Folder links take, one per slot above it.
const WORN_CLOTHING_LINK_BASE: u128 = 0x5EED_C107_2000_0000_0000_0000_0000_0000;

/// Dresses the session's agent in clothing over its body parts — a pair of
/// pants and a pair of shoes ([`sl_test_assets::inventory::worn_clothing`]): each an
/// item in the Clothing folder, linked from the Current Outfit Folder under
/// the reference's order token (`@` and the slot's code × 100 + its index),
/// and named in the outfit the region holds — what a live account that wears
/// two clothing layers has (`outfits`, 2026-10-20).
pub(crate) fn dress(sim: &mut SimSession) {
    let cof_folder = folder_key(
        AGENT_SYSTEM_FOLDER_BASE
            .saturating_add(u128::try_from(FOLDER_TYPE_CURRENT_OUTFIT).unwrap_or(0)),
    );
    let mut worn = sim.agent_wearables().1.to_vec();
    for clothing in sl_test_assets::inventory::worn_clothing() {
        let slot = u128::from(clothing.wearable_type.to_code());
        let item_id = InventoryKey::from(uuid::Uuid::from_u128(
            WORN_CLOTHING_ITEM_BASE.saturating_add(slot),
        ));
        let mut item = stock_item(0, folder_key(AGENT_CLOTHING), clothing.name);
        item.item_id = item_id;
        item.asset_id = clothing.asset_id;
        item.item_type = narrow_class(AssetType::Clothing.to_code());
        item.inv_type = narrow_class(InventoryType::Wearable.to_code());
        item.flags = u32::from(clothing.wearable_type.to_code());
        sim.agent_inventory_mut().insert_item(item);
        let mut link = stock_item(0, cof_folder, clothing.name);
        link.item_id = InventoryKey::from(uuid::Uuid::from_u128(
            WORN_CLOTHING_LINK_BASE.saturating_add(slot),
        ));
        link.asset_id = item_id.uuid();
        link.item_type = ASSET_TYPE_LINK;
        link.inv_type = ASSET_TYPE_LINK;
        link.description = format!("@{}", slot.saturating_mul(100));
        sim.agent_inventory_mut().insert_item(link);
        worn.push(Wearable {
            item_id,
            asset_id: Some(clothing.asset_id),
            wearable_type: clothing.wearable_type,
        });
    }
    sim.set_agent_wearables(worn);
}

/// Seeds the stock fixtures on a fresh session: agent inventory (root →
/// Clothing, and one item per writable asset class), a library, one
/// region-wide parcel, and the parcel's estate-wide **voice channel** (its
/// `channel_uri` is the region id, as Second Life sends it), with the agent
/// standing on that parcel.
///
/// The channel is here; the *backend* that serves it is not. Which one a
/// region runs is the grid's ([`VoiceBackend`](crate::VoiceBackend), derived
/// from [`ImitatedGrid`](crate::ImitatedGrid)), so the runtime installs it
/// after this hook has had its say — and a scenario that enables one itself
/// keeps it. A parcel's channel is scene fixture either way: it says where
/// voice happens, not what speaks it.
pub(crate) fn default_setup(sim: &mut SimSession, _now: Instant) {
    sim.agent_inventory_mut().insert_folder(InventoryFolder {
        folder_id: folder_key(AGENT_ROOT),
        parent_id: None,
        name: "My Inventory".to_owned(),
        folder_type: 8,
        version: 1,
    });
    sim.agent_inventory_mut().insert_folder(InventoryFolder {
        folder_id: folder_key(AGENT_CLOTHING),
        parent_id: Some(folder_key(AGENT_ROOT)),
        name: "Clothing".to_owned(),
        folder_type: 5,
        version: 1,
    });
    // The standard system folders. Without them the reference viewer's
    // inventory validation fails with ten fatal errors and it dies in
    // STATE_INVENTORY_CALLBACKS -- see AGENT_SYSTEM_FOLDERS.
    for (folder_type, name) in AGENT_SYSTEM_FOLDERS {
        sim.agent_inventory_mut().insert_folder(InventoryFolder {
            folder_id: folder_key(
                AGENT_SYSTEM_FOLDER_BASE.saturating_add(u128::try_from(*folder_type).unwrap_or(0)),
            ),
            parent_id: Some(folder_key(AGENT_ROOT)),
            name: (*name).to_owned(),
            folder_type: *folder_type,
            version: 1,
        });
    }

    // The worn body parts, the Current Outfit Folder links that say they are
    // worn, and the outfit the simulator itself holds. All three are needed:
    // the items alone leave the wearables in inventory but not on the avatar,
    // the viewer counts what the COF links resolve to, and an
    // `AgentWearablesRequest` is answered from the simulator's own record, not
    // from the folder. Without the first two the agent's own avatar never
    // de-clouds -- see `DEFAULT_BODY_PARTS`.
    let body_parts_folder = folder_key(
        AGENT_SYSTEM_FOLDER_BASE
            .saturating_add(u128::try_from(FOLDER_TYPE_BODY_PARTS).unwrap_or(0)),
    );
    let cof_folder = folder_key(
        AGENT_SYSTEM_FOLDER_BASE
            .saturating_add(u128::try_from(FOLDER_TYPE_CURRENT_OUTFIT).unwrap_or(0)),
    );
    let mut worn = Vec::new();
    for (wearable_type, name, asset) in sl_test_assets::builtin::DEFAULT_BODY_PARTS {
        let offset = u128::from(wearable_type.to_code());
        let item_id = InventoryKey::from(uuid::Uuid::from_u128(
            AGENT_BODY_PART_ITEM_BASE.saturating_add(offset),
        ));

        // The wearable itself, in Body Parts.
        let mut item = stock_item(0, body_parts_folder, name);
        item.item_id = item_id;
        item.asset_id = asset;
        item.item_type = ASSET_TYPE_BODYPART;
        item.inv_type = ASSET_TYPE_BODYPART;
        // `flags` carries the wearable type for a body part, which is how the
        // viewer knows which slot an item fills before fetching its asset.
        item.flags = u32::from(wearable_type.to_code());
        sim.agent_inventory_mut().insert_item(item);

        // The COF link naming it. A link's asset_id is the *item* it points at.
        let mut link = stock_item(0, cof_folder, name);
        link.item_id = InventoryKey::from(uuid::Uuid::from_u128(
            AGENT_COF_LINK_BASE.saturating_add(offset),
        ));
        link.asset_id = item_id.uuid();
        link.item_type = ASSET_TYPE_LINK;
        link.inv_type = ASSET_TYPE_LINK;
        sim.agent_inventory_mut().insert_item(link);

        worn.push(Wearable {
            item_id,
            asset_id: Some(asset),
            wearable_type,
        });
    }
    sim.set_agent_wearables(worn);

    // One item per class the workspace can write a real body for, filed in the
    // system folder its class belongs in. Every one names an asset the grid
    // serves, so each is *openable*: a notecard opens, a shirt can be worn, a
    // sound plays. That is the difference from what these used to be -- a
    // "Party Hat" and a "Library Texture" whose asset ids were their item ids
    // plus a constant, pointing at nothing, and whose declared class was
    // `texture` whatever the name said.
    for fixture in sl_test_assets::inventory::seeded_assets().unwrap_or_else(|error| {
        // Seeding nothing rather than seeding items that name no bytes: an item
        // with an unbacked asset id is the exact failure this whole fixture set
        // exists to prevent, and a missing class fails loudly at the first test
        // that looks for it.
        tracing::warn!("writing the seeded inventory bodies failed: {error}");
        Vec::new()
    }) {
        let mut item = stock_item(0, class_folder(fixture.asset_type), fixture.name);
        item.item_id = fixture_item_id(fixture.asset_type);
        item.asset_id = fixture.asset_id;
        item.item_type = narrow_class(fixture.asset_type.to_code());
        item.inv_type = narrow_class(fixture.inv_type.to_code());
        // A wearable's slot rides in `flags`, which is how a viewer knows which
        // layer an item fills before it fetches the asset.
        if let Some(wearable_type) = fixture.wearable_type {
            item.flags = u32::from(wearable_type.to_code());
        }
        sim.agent_inventory_mut().insert_item(item);
    }
    sim.library_inventory_mut().insert_folder(InventoryFolder {
        folder_id: folder_key(LIB_ROOT),
        parent_id: None,
        name: "Library".to_owned(),
        folder_type: 8,
        version: 1,
    });
    // The library's one item is a *library* asset -- one of the body parts the
    // account is dressed in, under Linden's own id, which the grid also serves
    // (`library_wearables`). A library item pointing at nothing was the same
    // broken promise as the agent tree's.
    if let Some(&(wearable_type, name, asset)) = sl_test_assets::builtin::DEFAULT_BODY_PARTS.first()
    {
        let mut item = stock_item(LIB_TEXTURE, folder_key(LIB_ROOT), name);
        item.asset_id = asset;
        item.item_type = ASSET_TYPE_BODYPART;
        item.inv_type = ASSET_TYPE_BODYPART;
        item.flags = u32::from(wearable_type.to_code());
        sim.library_inventory_mut().insert_item(item);
    }
    // A folder of two more of them: what a Library folder copy (`COPY` on
    // `LibraryAPIv3`) copies.
    sim.library_inventory_mut().insert_folder(InventoryFolder {
        folder_id: folder_key(LIB_BODY_PARTS),
        parent_id: Some(folder_key(LIB_ROOT)),
        name: "Body Parts".to_owned(),
        folder_type: FOLDER_TYPE_BODY_PARTS,
        version: 1,
    });
    for (offset, &(wearable_type, name, asset)) in (0_u128..).zip(
        sl_test_assets::builtin::DEFAULT_BODY_PARTS
            .iter()
            .skip(1)
            .take(2),
    ) {
        let mut item = stock_item(
            LIB_BODY_PART_BASE.saturating_add(offset),
            folder_key(LIB_BODY_PARTS),
            name,
        );
        item.asset_id = asset;
        item.item_type = ASSET_TYPE_BODYPART;
        item.inv_type = ASSET_TYPE_BODYPART;
        item.flags = u32::from(wearable_type.to_code());
        sim.library_inventory_mut().insert_item(item);
    }
    let region_id = sim.region_id();
    sim.voice_mut().set_parcel_voice_info(ParcelVoiceInfo {
        parcel_local_id: STOCK_PARCEL_LOCAL_ID,
        region_name: None,
        channel_uri: Some(VoiceChannelUri::Id(region_id)),
        channel_credentials: None,
    });
    sim.voice_mut()
        .set_agent_parcel(Some(STOCK_PARCEL_LOCAL_ID));
    // The experience catalogue the thirteen experience capabilities answer
    // from. Seeded unconditionally: experiences are a Second Life feature no
    // OpenSim ships, so this is the only grid the Experiences floater can be
    // exercised against without an account and a network (`crate::experiences`).
    crate::experiences::seed_catalogue(sim);
}

/// Seeds the fixtures that name the logged-in avatar: its five experience
/// relationships, and the experiences it owns (`crate::experiences`).
///
/// This is the identity half of [`default_setup`] — see [`AgentHook`] for why
/// it cannot be done there.
pub(crate) fn default_agent_setup(sim: &mut SimSession, agent: &AvatarIdentity, _now: Instant) {
    crate::experiences::seed_for_agent(sim, agent);
}

/// Greets the arriving avatar with a system chat line.
fn default_arrival(sim: &mut SimSession, now: Instant) {
    let position = sl_types::lsl::Vector {
        x: 128.0,
        y: 128.0,
        z: 25.0,
    };
    if let Err(error) = sim.send_chat_from_simulator(
        "Fake Grid",
        ChatSource::System,
        uuid::Uuid::nil(),
        ChatType::Normal,
        1,
        position,
        "Welcome to the fake grid.",
        now,
    ) {
        tracing::warn!("arrival greeting failed: {error}");
    }
}

#[cfg(test)]
mod test {
    use pretty_assertions::assert_eq;

    use super::*;

    /// What a test here returns when a fixture it needs could not be written.
    type TestError = Box<dyn core::error::Error>;

    /// Two agents with neighbouring ids, as a fake grid's are, share no stock
    /// folder id: one's root is never the other's Clothing.
    #[test]
    fn two_agents_stock_folders_share_no_id() {
        let folders_of = |agent: u128| {
            let mut sim =
                SimSession::new(sl_wire::RegionHandle::from_grid(1000, 1000), Instant::now());
            default_setup(&mut sim, Instant::now());
            own_stock_folders(&mut sim, AgentKey::from(uuid::Uuid::from_u128(agent)));
            sim.agent_inventory()
                .folders()
                .map(|folder| folder.folder_id)
                .collect::<std::collections::BTreeSet<_>>()
        };
        for (one, other) in [(1, 2), (0x1, 0x5), (0xa1, 0xa4)] {
            let shared: Vec<_> = folders_of(one)
                .intersection(&folders_of(other))
                .copied()
                .collect();
            assert_eq!(shared, Vec::new(), "agents {one:#x} and {other:#x}");
        }
    }

    #[test]
    fn the_stock_assets_hold_every_default_detail_texture() {
        let assets = default_assets();
        for id in sl_proto::DEFAULT_TERRAIN_DETAIL_TEXTURES {
            assert!(
                assets.contains(AssetKey::from(id)),
                "no asset registered for detail texture {id}"
            );
        }
    }

    /// Every library texture a viewer falls back to is answered, so an arrival
    /// costs no failed fetch — the sky's sun and moon in particular, which are
    /// discs a viewer draws and no viewer ships.
    #[test]
    fn the_stock_assets_hold_every_builtin_library_texture() -> Result<(), TestError> {
        let assets = default_assets();
        for id in sl_proto::BUILTIN_ENVIRONMENT_TEXTURES {
            assert!(
                assets.contains(AssetKey::from(id)),
                "no asset registered for built-in texture {id}"
            );
        }
        assert!(
            assets.contains(AssetKey::from(sl_proto::DEFAULT_PRIM_TEXTURE)),
            "no asset registered for the blank-plywood prim texture"
        );
        // The sets a viewer fetches unconditionally on arrival, whether or not
        // anything in the region uses them.
        for id in sl_proto::BUILTIN_BUMPMAP_TEXTURES {
            assert!(
                assets.contains(AssetKey::from(id)),
                "no asset registered for standard bump map {id}"
            );
        }
        for id in sl_proto::BUILTIN_VIEWER_TEXTURES {
            assert!(
                assets.contains(AssetKey::from(id)),
                "no asset registered for viewer texture {id}"
            );
        }
        for id in sl_proto::BUILTIN_WATER_PLANE_TEXTURES {
            assert!(
                assets.contains(AssetKey::from(id)),
                "no asset registered for water plane texture {id}"
            );
        }
        for id in [
            sl_proto::avatar_texture::IMG_DEFAULT_AVATAR,
            sl_proto::avatar_texture::IMG_INVISIBLE,
        ] {
            assert!(
                assets.contains(AssetKey::from(id)),
                "no asset registered for avatar sentinel {id}"
            );
        }
        for (id, _layer) in sl_proto::avatar_texture::WEARABLE_LAYER_TEXTURES {
            assert!(
                assets.contains(AssetKey::from(id)),
                "no asset registered for wearable layer texture {id}"
            );
        }
        // The four library body parts the stock account is dressed in are
        // served too: a grid that dresses an avatar in an asset it will not
        // serve is lying about what it has.
        for (_wearable_type, name, id) in sl_test_assets::builtin::DEFAULT_BODY_PARTS {
            assert!(
                assets.contains(AssetKey::from(id)),
                "no asset registered for the default {name} body part ({id})"
            );
        }
        // Every seeded inventory item's asset is here too — the id in the item
        // and the id in the store are the same id by construction.
        for fixture in sl_test_assets::inventory::seeded_assets()? {
            assert!(
                assets.contains(AssetKey::from(fixture.asset_id)),
                "no asset registered for the seeded {} ({})",
                fixture.name,
                fixture.asset_id
            );
        }
        // Four terrain solids, seven environment textures, the prim texture,
        // two avatar sentinels, fifteen bump maps, two viewer textures, two
        // water plane textures, five wearable layer textures, four body parts,
        // the four wearables Second Life's placeholder outfit names, the
        // two clothing layers a dressed account wears and twelve UI sounds —
        // the library — plus one body per seeded inventory class and the stock
        // scripted object's two scripts, and nothing else: a stock scenario's
        // store is the library and what its own items name, not a fixture
        // dump.
        let library =
            4 + 7 + 1 + 2 + 15 + 2 + 2 + 5 + 4 + 4 + 2 + sl_proto::BUILTIN_UI_SOUNDS.len();
        let seeded = sl_test_assets::inventory::seeded_assets()?.len();
        assert_eq!(assets.len(), library + seeded + 2);
        Ok(())
    }

    /// Every built-in UI sound is answered, so a viewer's own feedback — the
    /// typing chirp, the money chime, the teleport whoosh — has a voice on the
    /// fake grid instead of failing a fetch and playing nothing.
    #[test]
    fn the_stock_assets_hold_every_builtin_ui_sound() {
        let assets = default_assets();
        for id in sl_proto::BUILTIN_UI_SOUNDS {
            assert!(
                assets.contains(AssetKey::from(id)),
                "no asset registered for built-in UI sound {id}"
            );
        }
    }

    #[test]
    fn the_stock_udp_fixtures_name_no_heightmap() {
        // The region's own ground fills this in per session, so the estate
        // download matches what the viewer stands on.
        assert_eq!(default_udp_assets().terrain_raw, None);
    }
}
