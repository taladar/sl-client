//! Assets, textures, and transfer value types.

use sl_types::key::{InventoryKey, ObjectKey, TextureKey};
use uuid::Uuid;

// ---------------------------------------------------------------------------
// Asset & texture pipeline (#19): asset/texture fetch value types.
// ---------------------------------------------------------------------------

/// `AT_LINK`: an inventory item that points at another **item** rather than
/// owning an asset of its own — how the Current Outfit Folder records what is
/// worn, and how Favorites and outfit folders record their contents. A link's
/// `asset_id` is the linked item's *item* id.
///
/// Deliberately a code and not an [`AssetType`] variant: there is no asset
/// behind a link, so every question `AssetType` exists to answer (which fetch
/// cap serves it, which query parameter names it, what its type name is on the
/// wire) has no meaningful answer for one. It classifies as
/// [`AssetType::Other`].
pub const ASSET_CODE_LINK: i32 = 24;

/// `AT_LINK_FOLDER`: an inventory item that points at a **folder** — how an
/// outfit link inside the Current Outfit Folder names the outfit folder it
/// came from. See [`ASSET_CODE_LINK`] for why this is a code rather than an
/// [`AssetType`] variant.
pub const ASSET_CODE_LINK_FOLDER: i32 = 25;

/// The Second Life asset class (`LLAssetType` / `AT_*`), identifying what kind
/// of asset a UUID names. Used to pick the
/// [`ViewerAsset`](crate::CAP_VIEWER_ASSET) HTTP fetch query parameter.
///
/// Each variant's doc says whether `sl-test-assets`' fixture table
/// (`sl_test_assets::inventory::seeded_assets`) carries a body of the class,
/// and if not, why not; the table's `unsupported_classes` repeats the reasons
/// and a test holds every variant to exactly one of the two.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub enum AssetType {
    /// A texture (`AT_TEXTURE`, a JPEG-2000 / `.j2c` image).
    ///
    /// Fixture: `Fixture Texture`, a checker encoded by `sl-texture`.
    Texture,
    /// A sound clip (`AT_SOUND`, Ogg Vorbis).
    ///
    /// Fixture: `Fixture Sound`, a marker tone.
    Sound,
    /// A calling card (`AT_CALLINGCARD`).
    ///
    /// No fixture, deliberately: a calling card has **no asset**. The
    /// reference creates one with a nil asset id (`create_inventory_item` in
    /// `llfriendcard.cpp`) and so does OpenSim (`CallingCardModule`, `AssetID =
    /// UUID.Zero`); the avatar it names is the item's creator, or, for one a
    /// resident made, the id in its description. A test of calling cards needs
    /// an inventory item, not a body.
    CallingCard,
    /// A landmark (`AT_LANDMARK`).
    ///
    /// Fixture: `Fixture Landmark`, written by `sl_wire::landmark_to_wire`.
    Landmark,
    /// A wearable clothing layer (`AT_CLOTHING`).
    ///
    /// Fixture: `Fixture Shirt`.
    Clothing,
    /// An object / coalesced object (`AT_OBJECT`).
    ///
    /// Fixture: `Fixture Object`, written by `sl-object-asset`, which reads and
    /// writes both grids' forms (Second Life's nested-block text and OpenSim's
    /// `<SceneObjectGroup>` XML) — neither is the `ObjectUpdate` wire form an
    /// in-world object travels as.
    Object,
    /// A notecard (`AT_NOTECARD`).
    ///
    /// Fixture: `Fixture Notecard`, written by `sl-notecard`.
    Notecard,
    /// Script source text — LSL or Lua/SLua (`AT_LSL_TEXT`; both languages share
    /// this asset type, distinguished by the inventory item's language subtype).
    ///
    /// Fixture: `Fixture Script`.
    ScriptText,
    /// Compiled script bytecode (`AT_LSL_BYTECODE`).
    ///
    /// No fixture, deliberately: a grid compiles and runs scripts itself, so no
    /// viewer fetches or sends bytecode (the reference gives the class an icon
    /// and nothing else), `sl-lsl` has no use for it, and Second Life's uploader
    /// does not know the class (`Upload_ServerError`, a `500`; upload-http).
    ScriptBytecode,
    /// A TGA texture (`AT_TEXTURE_TGA`).
    ///
    /// No fixture, deliberately: vestigial. Nothing in the reference reads or
    /// writes the class beyond a group-notice icon, every texture path is
    /// JPEG 2000, and Second Life's uploader does not know it (a `500`).
    TextureTga,
    /// A wearable body part (`AT_BODYPART`).
    ///
    /// Fixture: `Fixture Shape`, beside the library body parts
    /// `sl_test_assets::builtin` stands in for.
    Bodypart,
    /// A WAV sound (`AT_SOUND_WAV`).
    ///
    /// Despite the name, a body of this class is **Ogg Vorbis**. The reference
    /// encodes an uploaded WAV itself and sends `sound`, never this class; but
    /// Second Life's uploader takes `snd_wav` at a sound's price, refuses WAV
    /// bytes with the same `Internal error from verifier.` as for `sound`, and
    /// files Ogg sent as one under **class 17** with inventory class sound
    /// (aditi, upload-http, 2026-12-12). OpenSim files the same upload as an
    /// ordinary sound (class 1). So an item of this class exists wherever
    /// another client made one.
    ///
    /// Fixture: `Fixture WAV-Class Sound`, an Ogg tone.
    SoundWav,
    /// A TGA image (`AT_IMAGE_TGA`).
    ///
    /// No fixture, deliberately: the reference writes one only in the god-only
    /// land-auction floater, over the legacy UDP asset upload and beside a
    /// JPEG 2000 of the same snapshot, and never reads one back; Second Life's
    /// uploader does not know the class (a `500`).
    ImageTga,
    /// A JPEG image (`AT_IMAGE_JPEG`).
    ///
    /// No fixture, deliberately: the class is a postcard's snapshot, sent
    /// through `SendPostcard` (`Command::SendPostcardViaCaps`) and never filed in
    /// inventory or fetched. Second Life's `NewFileAgentInventory` names it as
    /// another uploader's (`Upload_InvalidAssetType`), and the upload-http
    /// census carries its own JPEG for the postcard legs.
    ImageJpeg,
    /// An animation (`AT_ANIMATION`).
    ///
    /// Fixture: `Fixture Animation`, the chest-twist motion.
    Animation,
    /// A gesture (`AT_GESTURE`).
    ///
    /// Fixture: `Fixture Gesture`, written by `sl_wire::GestureAsset`.
    Gesture,
    /// A mesh (`AT_MESH`).
    ///
    /// Fixture: `Fixture Mesh`, the unit cube.
    Mesh,
    /// A settings asset (`AT_SETTINGS`).
    ///
    /// Fixture: `Fixture Settings`, a noon sky.
    Settings,
    /// A render material (`AT_MATERIAL`), an LLSD-wrapped GLTF 2.0 material
    /// document.
    ///
    /// Fixture: `Fixture Material`.
    Material,
    /// A glTF document (`AT_GLTF`), a whole glTF scene, distinct from a
    /// [`Material`](Self::Material).
    ///
    /// No fixture, deliberately: the class is live in the reference but
    /// switched off on both grids. It is the asset of a *glTF scene object* — a
    /// prim whose sculpt parameters name it with sculpt type 6
    /// (`LL_SCULPT_TYPE_GLTF`, `gltfscenemanager.cpp`) — and the reference
    /// shows, uploads and edits those only where the region's simulator
    /// features say `GLTFEnabled`. Second Life sends it `false` and OpenSim not
    /// at all (gridspec region arrival), and Second Life's
    /// `NewFileAgentInventory` names the class as another uploader's
    /// (`Upload_InvalidAssetType`). Worth a fixture, beside the mesh ones, once
    /// a grid turns it on.
    Gltf,
    /// A glTF binary buffer (`AT_GLTF_BIN`), one buffer of a
    /// [`Gltf`](Self::Gltf) document, named by its URI.
    ///
    /// No fixture, deliberately, for the reasons [`Gltf`](Self::Gltf) has.
    GltfBin,
    /// An inventory folder / category (`AT_CATEGORY`), used as the leading
    /// byte of an inventory-offer binary bucket when a whole folder is offered.
    ///
    /// No fixture: a folder is not an asset, and nothing has a body of the
    /// class.
    Folder,
    /// Any other / unrecognised asset class, carrying the raw `AT_*` code.
    ///
    /// No fixture: there is no class to write a body of.
    Other(i32),
}

impl AssetType {
    /// The numeric `LLAssetType` code for this asset class, as sent in a
    /// `TransferRequest` `Params` block.
    #[must_use]
    pub const fn to_code(self) -> i32 {
        match self {
            Self::Texture => 0,
            Self::Sound => 1,
            Self::CallingCard => 2,
            Self::Landmark => 3,
            Self::Clothing => 5,
            Self::Object => 6,
            Self::Notecard => 7,
            Self::ScriptText => 10,
            Self::ScriptBytecode => 11,
            Self::TextureTga => 12,
            Self::Bodypart => 13,
            Self::SoundWav => 17,
            Self::ImageTga => 18,
            Self::ImageJpeg => 19,
            Self::Animation => 20,
            Self::Gesture => 21,
            Self::Mesh => 49,
            Self::Settings => 56,
            Self::Material => 57,
            Self::Gltf => 58,
            Self::GltfBin => 59,
            Self::Folder => 8,
            Self::Other(code) => code,
        }
    }

    /// Classifies an `LLAssetType` code (unknown codes become
    /// [`Other`](Self::Other)).
    #[must_use]
    pub const fn from_code(code: i32) -> Self {
        match code {
            0 => Self::Texture,
            1 => Self::Sound,
            2 => Self::CallingCard,
            3 => Self::Landmark,
            5 => Self::Clothing,
            6 => Self::Object,
            7 => Self::Notecard,
            10 => Self::ScriptText,
            11 => Self::ScriptBytecode,
            12 => Self::TextureTga,
            13 => Self::Bodypart,
            17 => Self::SoundWav,
            18 => Self::ImageTga,
            19 => Self::ImageJpeg,
            20 => Self::Animation,
            21 => Self::Gesture,
            49 => Self::Mesh,
            56 => Self::Settings,
            57 => Self::Material,
            58 => Self::Gltf,
            59 => Self::GltfBin,
            8 => Self::Folder,
            other => Self::Other(other),
        }
    }

    /// The query-parameter name the OpenSim/Second Life `GetAsset` capability
    /// expects for this asset class (e.g. `"texture_id"`, `"sound_id"`), or
    /// `None` for classes the cap does not serve by UUID.
    #[must_use]
    pub const fn get_asset_query_key(self) -> Option<&'static str> {
        match self {
            Self::Texture => Some("texture_id"),
            Self::Sound => Some("sound_id"),
            Self::CallingCard => Some("callcard_id"),
            Self::Landmark => Some("landmark_id"),
            Self::Clothing => Some("clothing_id"),
            Self::Object => Some("object_id"),
            Self::Notecard => Some("notecard_id"),
            Self::ScriptText => Some("lsltext_id"),
            Self::ScriptBytecode => Some("lslbyte_id"),
            Self::TextureTga => Some("txtr_tga_id"),
            Self::Bodypart => Some("bodypart_id"),
            Self::SoundWav => Some("snd_wav_id"),
            Self::ImageTga => Some("img_tga_id"),
            Self::ImageJpeg => Some("jpeg_id"),
            Self::Animation => Some("animatn_id"),
            Self::Gesture => Some("gesture_id"),
            Self::Mesh => Some("mesh_id"),
            Self::Settings => Some("settings_id"),
            // Second Life serves materials over the `ViewerAsset` cap by
            // `material_id`; the legacy `RenderMaterials` cap is the OpenSim path.
            Self::Material => Some("material_id"),
            Self::Gltf | Self::GltfBin | Self::Folder | Self::Other(_) => None,
        }
    }

    /// The asset class a `GetAsset` / `ViewerAsset` query-parameter name
    /// selects — the inverse of [`get_asset_query_key`](Self::get_asset_query_key),
    /// used by the *server* side to classify an incoming
    /// `?<class>_id=<uuid>` request. `None` for an unrecognised key.
    ///
    /// The pairing is pinned by a round-trip test: every key
    /// [`get_asset_query_key`](Self::get_asset_query_key) produces maps back
    /// to its class here.
    #[must_use]
    pub fn from_asset_query_key(key: &str) -> Option<Self> {
        match key {
            "texture_id" => Some(Self::Texture),
            "sound_id" => Some(Self::Sound),
            "callcard_id" => Some(Self::CallingCard),
            "landmark_id" => Some(Self::Landmark),
            "clothing_id" => Some(Self::Clothing),
            "object_id" => Some(Self::Object),
            "notecard_id" => Some(Self::Notecard),
            "lsltext_id" => Some(Self::ScriptText),
            "lslbyte_id" => Some(Self::ScriptBytecode),
            "txtr_tga_id" => Some(Self::TextureTga),
            "bodypart_id" => Some(Self::Bodypart),
            "snd_wav_id" => Some(Self::SoundWav),
            "img_tga_id" => Some(Self::ImageTga),
            "jpeg_id" => Some(Self::ImageJpeg),
            "animatn_id" => Some(Self::Animation),
            "gesture_id" => Some(Self::Gesture),
            "mesh_id" => Some(Self::Mesh),
            "settings_id" => Some(Self::Settings),
            "material_id" => Some(Self::Material),
            _ => None,
        }
    }

    /// The short asset-type name the CAPS upload (`NewFileAgentInventory`)
    /// expects for this asset class (LL's `LLAssetType` `mTypeName`, e.g.
    /// `"texture"`, `"animatn"`, `"lsltext"`), or `None` for classes that are not
    /// uploaded by this capability.
    #[must_use]
    pub const fn caps_asset_name(self) -> Option<&'static str> {
        match self {
            Self::Texture => Some("texture"),
            Self::Sound => Some("sound"),
            Self::CallingCard => Some("callcard"),
            Self::Landmark => Some("landmark"),
            Self::Clothing => Some("clothing"),
            Self::Object => Some("object"),
            Self::Notecard => Some("notecard"),
            Self::ScriptText => Some("lsltext"),
            Self::ScriptBytecode => Some("lslbyte"),
            Self::TextureTga => Some("txtr_tga"),
            Self::Bodypart => Some("bodypart"),
            Self::SoundWav => Some("snd_wav"),
            Self::ImageTga => Some("img_tga"),
            Self::ImageJpeg => Some("jpeg"),
            Self::Animation => Some("animatn"),
            Self::Gesture => Some("gesture"),
            Self::Mesh => Some("mesh"),
            Self::Settings => Some("settings"),
            Self::Material => Some("material"),
            Self::Gltf => Some("gltf"),
            Self::GltfBin => Some("glbin"),
            Self::Folder | Self::Other(_) => None,
        }
    }

    /// Classifies a short asset-type name (LL's `LLAssetType` `mTypeName`, the
    /// inverse of [`caps_asset_name`](Self::caps_asset_name)) as written into a
    /// task-inventory `Xfer` listing by `Utils.AssetTypeToString`. The legacy
    /// `"script"` (the deprecated `AT_SCRIPT` bytecode, code 4) has no enum
    /// variant, so it maps to [`Other(4)`](Self::Other); any unrecognised name
    /// maps to the [`Other(-1)`](Self::Other) sentinel.
    #[must_use]
    pub fn from_type_name(name: &str) -> Self {
        match name {
            "texture" => Self::Texture,
            "sound" => Self::Sound,
            "callcard" => Self::CallingCard,
            "landmark" => Self::Landmark,
            "clothing" => Self::Clothing,
            "object" => Self::Object,
            "notecard" => Self::Notecard,
            "lsltext" => Self::ScriptText,
            "lslbyte" => Self::ScriptBytecode,
            "txtr_tga" => Self::TextureTga,
            "bodypart" => Self::Bodypart,
            "snd_wav" => Self::SoundWav,
            "img_tga" => Self::ImageTga,
            "jpeg" => Self::ImageJpeg,
            "animatn" => Self::Animation,
            "gesture" => Self::Gesture,
            "mesh" => Self::Mesh,
            "settings" => Self::Settings,
            "material" => Self::Material,
            "gltf" => Self::Gltf,
            "glbin" => Self::GltfBin,
            "category" | "root" => Self::Folder,
            "script" => Self::Other(4),
            _ => Self::Other(-1),
        }
    }

    /// The short asset-type name written into a task-inventory `Xfer` listing
    /// (OpenSim's `Utils.AssetTypeToString`, the total inverse of
    /// [`from_type_name`](Self::from_type_name)). The legacy `AT_SCRIPT`
    /// bytecode ([`Other(4)`](Self::Other)) maps back to `"script"`; any other
    /// [`Other`](Self::Other) code has no name and writes the `"unknown"`
    /// sentinel (which parses back to `Other(-1)`).
    #[must_use]
    pub const fn to_type_name(self) -> &'static str {
        match self {
            Self::Texture => "texture",
            Self::Sound => "sound",
            Self::CallingCard => "callcard",
            Self::Landmark => "landmark",
            Self::Clothing => "clothing",
            Self::Object => "object",
            Self::Notecard => "notecard",
            Self::ScriptText => "lsltext",
            Self::ScriptBytecode => "lslbyte",
            Self::TextureTga => "txtr_tga",
            Self::Bodypart => "bodypart",
            Self::SoundWav => "snd_wav",
            Self::ImageTga => "img_tga",
            Self::ImageJpeg => "jpeg",
            Self::Animation => "animatn",
            Self::Gesture => "gesture",
            Self::Mesh => "mesh",
            Self::Settings => "settings",
            Self::Material => "material",
            Self::Gltf => "gltf",
            Self::GltfBin => "glbin",
            Self::Folder => "category",
            Self::Other(4) => "script",
            Self::Other(_) => "unknown",
        }
    }

    /// The name of the capability that updates an *existing* inventory item's
    /// asset for this asset class (the modern in-place edit path:
    /// `UpdateGestureAgentInventory`, `UpdateNotecardAgentInventory`,
    /// `UpdateScriptAgent`, `UpdateSettingsAgentInventory`), or `None` for classes
    /// with no such capability (use the
    /// [`new-asset upload`](Self::caps_asset_name) path instead).
    #[must_use]
    pub const fn update_item_cap(self) -> Option<&'static str> {
        match self {
            Self::Gesture => Some("UpdateGestureAgentInventory"),
            Self::Notecard => Some("UpdateNotecardAgentInventory"),
            Self::ScriptText => Some("UpdateScriptAgent"),
            Self::Settings => Some("UpdateSettingsAgentInventory"),
            Self::Material => Some("UpdateMaterialAgentInventory"),
            _ => None,
        }
    }

    /// Whether this is a script asset class ([`ScriptText`](Self::ScriptText) or
    /// [`ScriptBytecode`](Self::ScriptBytecode)). Scripts do not travel the
    /// generic asset-upload commands — they go through
    /// [`Command::UploadScript`](crate::Command::UploadScript) so compile results
    /// are surfaced — so the generic upload dispatch rejects a script class.
    #[must_use]
    pub const fn is_script(self) -> bool {
        matches!(self, Self::ScriptText | Self::ScriptBytecode)
    }
}

/// The asset classes whose *existing* inventory item can have its asset replaced
/// through the generic `Update*AgentInventory` capability path
/// ([`Command::UpdateInventoryAsset`](crate::Command::UpdateInventoryAsset)) — a
/// **script-excluding** narrowing of [`AssetType`].
///
/// Scripts are deliberately absent: an LSL/Lua script must be uploaded via
/// [`Command::UploadScript`](crate::Command::UploadScript) so the simulator's
/// compile result (success and any compiler errors) is surfaced rather than
/// silently discarded as a plain asset write. Because there is no script variant
/// here, updating a script through the generic path is unrepresentable — a
/// compile error, not a runtime check. Widen to an [`AssetType`] with
/// [`From`]/[`Into`]; narrow a raw [`AssetType`] with [`TryFrom`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub enum UpdatableAssetType {
    /// A gesture (`UpdateGestureAgentInventory`).
    Gesture,
    /// A notecard (`UpdateNotecardAgentInventory`).
    Notecard,
    /// A settings asset (`UpdateSettingsAgentInventory`).
    Settings,
    /// A render material (`UpdateMaterialAgentInventory`).
    Material,
}

impl UpdatableAssetType {
    /// The capability that updates an existing **agent-inventory** item's asset
    /// for this class. Unlike [`AssetType::update_item_cap`] this is **total** —
    /// every [`UpdatableAssetType`] has an agent-inventory update capability.
    #[must_use]
    pub const fn cap(self) -> &'static str {
        match self {
            Self::Gesture => "UpdateGestureAgentInventory",
            Self::Notecard => "UpdateNotecardAgentInventory",
            Self::Settings => "UpdateSettingsAgentInventory",
            Self::Material => "UpdateMaterialAgentInventory",
        }
    }

    /// The capability that updates the asset of an item of this class living
    /// inside an in-world object's **task inventory** — the `Update*TaskInventory`
    /// sibling of [`cap`](Self::cap), selected when an
    /// [`AssetUpdateLocation::TaskInventory`] save is dispatched.
    ///
    /// The names follow the grid's `Update{Class}TaskInventory` convention. Only
    /// [`Notecard`](Self::Notecard) is exercised and requested today (the
    /// notecard editor's Save Back to Object); the rest are provided for
    /// completeness and resolve at runtime only if the grid grants the cap.
    #[must_use]
    pub const fn task_cap(self) -> &'static str {
        match self {
            Self::Gesture => "UpdateGestureTaskInventory",
            Self::Notecard => "UpdateNotecardTaskInventory",
            Self::Settings => "UpdateSettingsTaskInventory",
            Self::Material => "UpdateMaterialTaskInventory",
        }
    }
}

/// **Where** an inventory item whose asset is being replaced
/// ([`Command::UpdateInventoryAsset`](crate::Command::UpdateInventoryAsset))
/// lives — the agent's own inventory, or an in-world object's task inventory —
/// mirroring [`ScriptUploadLocation`](crate::ScriptUploadLocation) for the
/// generic (non-script) asset-update path. The location selects the capability
/// ([`UpdatableAssetType::cap`] vs [`task_cap`](UpdatableAssetType::task_cap))
/// and the shape of the uploader's metadata body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum AssetUpdateLocation {
    /// An item in the agent's own inventory — the body carries just the
    /// `item_id`.
    AgentInventory {
        /// The inventory item whose asset is being replaced.
        item_id: InventoryKey,
    },
    /// An item inside an in-world object's task inventory — the body carries the
    /// holding object's `task_id` and the `item_id` within it.
    TaskInventory {
        /// The object (task) holding the item.
        task_id: ObjectKey,
        /// The item within that object's inventory.
        item_id: InventoryKey,
    },
}

impl From<UpdatableAssetType> for AssetType {
    /// Infallible widening — every [`UpdatableAssetType`] is an [`AssetType`].
    fn from(value: UpdatableAssetType) -> Self {
        match value {
            UpdatableAssetType::Gesture => Self::Gesture,
            UpdatableAssetType::Notecard => Self::Notecard,
            UpdatableAssetType::Settings => Self::Settings,
            UpdatableAssetType::Material => Self::Material,
        }
    }
}

/// The error from narrowing an [`AssetType`] that has no generic in-place update
/// capability (a script — use
/// [`Command::UploadScript`](crate::Command::UploadScript) — or any class the
/// `Update*AgentInventory` path does not serve) into an [`UpdatableAssetType`].
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, thiserror::Error, serde::Serialize, serde::Deserialize,
)]
#[error("asset type {0:?} has no generic inventory-update capability")]
pub struct NotUpdatableAssetType(pub AssetType);

impl TryFrom<AssetType> for UpdatableAssetType {
    type Error = NotUpdatableAssetType;

    /// Fallible narrowing — a script (or any non-updatable class) is rejected.
    fn try_from(value: AssetType) -> Result<Self, Self::Error> {
        match value {
            AssetType::Gesture => Ok(Self::Gesture),
            AssetType::Notecard => Ok(Self::Notecard),
            AssetType::Settings => Ok(Self::Settings),
            AssetType::Material => Ok(Self::Material),
            other => Err(NotUpdatableAssetType(other)),
        }
    }
}

/// The Second Life inventory-item class (`LLInventoryType` / `IT_*`), describing
/// how an inventory item behaves (as opposed to [`AssetType`], which describes
/// the underlying asset bytes). One asset class can map to several inventory
/// types — a `Texture` asset can be an ordinary [`Texture`](Self::Texture) or a
/// [`Snapshot`](Self::Snapshot); a `Clothing`/`Bodypart` asset is a
/// [`Wearable`](Self::Wearable). Used to build the CAPS upload
/// (`NewFileAgentInventory`) request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub enum InventoryType {
    /// A texture (`IT_TEXTURE`).
    Texture,
    /// A sound clip (`IT_SOUND`).
    Sound,
    /// A calling card (`IT_CALLINGCARD`).
    CallingCard,
    /// A landmark (`IT_LANDMARK`).
    Landmark,
    /// An object / attachment (`IT_OBJECT`).
    Object,
    /// A notecard (`IT_NOTECARD`).
    Notecard,
    /// A folder / category (`IT_CATEGORY`).
    Category,
    /// An LSL script (`IT_LSL`).
    Script,
    /// A snapshot photo (`IT_SNAPSHOT`).
    Snapshot,
    /// A worn attachment (`IT_ATTACHMENT`).
    Attachment,
    /// A wearable (clothing or body part) (`IT_WEARABLE`).
    Wearable,
    /// An animation (`IT_ANIMATION`).
    Animation,
    /// A gesture (`IT_GESTURE`).
    Gesture,
    /// A mesh (`IT_MESH`).
    Mesh,
    /// A settings asset (`IT_SETTINGS`).
    Settings,
    /// A render material (`IT_MATERIAL`).
    Material,
    /// Any other / unrecognised inventory type, carrying the raw `IT_*` code.
    Other(i32),
}

impl InventoryType {
    /// The numeric `LLInventoryType` code for this inventory class.
    #[must_use]
    pub const fn to_code(self) -> i32 {
        match self {
            Self::Texture => 0,
            Self::Sound => 1,
            Self::CallingCard => 2,
            Self::Landmark => 3,
            Self::Object => 6,
            Self::Notecard => 7,
            Self::Category => 8,
            Self::Script => 10,
            Self::Snapshot => 15,
            Self::Attachment => 17,
            Self::Wearable => 18,
            Self::Animation => 19,
            Self::Gesture => 20,
            Self::Mesh => 22,
            Self::Settings => 25,
            // `IT_MATERIAL` is 26 — the *inventory*-type code, distinct from the
            // *asset*-type `AT_MATERIAL` (57, [`AssetType::Material`]). They do
            // not share a number, unlike most types.
            Self::Material => 26,
            Self::Other(code) => code,
        }
    }

    /// Classifies an `LLInventoryType` code (unknown codes become
    /// [`Other`](Self::Other)).
    #[must_use]
    pub const fn from_code(code: i32) -> Self {
        match code {
            0 => Self::Texture,
            1 => Self::Sound,
            2 => Self::CallingCard,
            3 => Self::Landmark,
            6 => Self::Object,
            7 => Self::Notecard,
            8 => Self::Category,
            10 => Self::Script,
            15 => Self::Snapshot,
            17 => Self::Attachment,
            18 => Self::Wearable,
            19 => Self::Animation,
            20 => Self::Gesture,
            22 => Self::Mesh,
            25 => Self::Settings,
            // `IT_MATERIAL` (26), *not* the asset-type 57 ([`AssetType::Material`]).
            26 => Self::Material,
            other => Self::Other(other),
        }
    }

    /// This inventory class as the reference acts on it for an item of
    /// `asset_type`: itself where the two agree, else the class the asset type
    /// implies. `LLInvFVBridge::createBridge` picks an item's bridge (its menu,
    /// its double-click) by the **asset** type and only warns when the
    /// inventory type does not fit. Second Life's `InventoryAPIv3` states an
    /// object worn straight from the world with `inv_type` 0 (texture) though
    /// its `type` is 6 (object), measured on aditi 2026-12-19; read as stated,
    /// its row offered a texture's menu, with no Detach. A link and an asset
    /// type without a single inventory class keep the stated one.
    #[must_use]
    pub const fn resolved_for(self, asset_type: AssetType) -> Self {
        match (asset_type, self) {
            (AssetType::Texture, Self::Texture | Self::Snapshot)
            | (AssetType::Object, Self::Object | Self::Attachment)
            | (AssetType::Sound, Self::Sound)
            | (AssetType::CallingCard, Self::CallingCard)
            | (AssetType::Landmark, Self::Landmark)
            | (AssetType::Clothing | AssetType::Bodypart, Self::Wearable)
            | (AssetType::Notecard, Self::Notecard)
            | (AssetType::ScriptText | AssetType::ScriptBytecode, Self::Script)
            | (AssetType::Animation, Self::Animation)
            | (AssetType::Gesture, Self::Gesture)
            | (AssetType::Mesh, Self::Mesh)
            | (AssetType::Settings, Self::Settings)
            | (AssetType::Material, Self::Material) => self,
            (AssetType::Texture, _) => Self::Texture,
            (AssetType::Object, _) => Self::Object,
            (AssetType::Sound, _) => Self::Sound,
            (AssetType::CallingCard, _) => Self::CallingCard,
            (AssetType::Landmark, _) => Self::Landmark,
            (AssetType::Clothing | AssetType::Bodypart, _) => Self::Wearable,
            (AssetType::Notecard, _) => Self::Notecard,
            (AssetType::ScriptText | AssetType::ScriptBytecode, _) => Self::Script,
            (AssetType::Animation, _) => Self::Animation,
            (AssetType::Gesture, _) => Self::Gesture,
            (AssetType::Mesh, _) => Self::Mesh,
            (AssetType::Settings, _) => Self::Settings,
            (AssetType::Material, _) => Self::Material,
            _ => self,
        }
    }

    /// The short inventory-type name the CAPS upload (`NewFileAgentInventory`)
    /// expects (LL's `LLInventoryType` `mName`, e.g. `"texture"`, `"wearable"`,
    /// `"script"`), or `None` for [`Other`](Self::Other).
    #[must_use]
    pub const fn caps_name(self) -> Option<&'static str> {
        match self {
            Self::Texture => Some("texture"),
            Self::Sound => Some("sound"),
            Self::CallingCard => Some("callcard"),
            Self::Landmark => Some("landmark"),
            Self::Object => Some("object"),
            Self::Notecard => Some("notecard"),
            Self::Category => Some("category"),
            Self::Script => Some("script"),
            Self::Snapshot => Some("snapshot"),
            Self::Attachment => Some("attach"),
            Self::Wearable => Some("wearable"),
            Self::Animation => Some("animation"),
            Self::Gesture => Some("gesture"),
            Self::Mesh => Some("mesh"),
            Self::Settings => Some("settings"),
            Self::Material => Some("material"),
            Self::Other(_) => None,
        }
    }

    /// Classifies a short inventory-type name (LL's `LLInventoryType` `mName`,
    /// the inverse of [`caps_name`](Self::caps_name)) as written into a
    /// task-inventory `Xfer` listing by `Utils.InventoryTypeToString`. Accepts
    /// `"lsl"` as an alias for the LSL [`Script`](Self::Script) name; any
    /// unrecognised name maps to the [`Other(-1)`](Self::Other) sentinel.
    #[must_use]
    pub fn from_type_name(name: &str) -> Self {
        match name {
            "texture" => Self::Texture,
            "sound" => Self::Sound,
            "callcard" => Self::CallingCard,
            "landmark" => Self::Landmark,
            "object" => Self::Object,
            "notecard" => Self::Notecard,
            "category" => Self::Category,
            "script" | "lsl" => Self::Script,
            "snapshot" => Self::Snapshot,
            "attach" => Self::Attachment,
            "wearable" => Self::Wearable,
            "animation" => Self::Animation,
            "gesture" => Self::Gesture,
            "mesh" => Self::Mesh,
            "settings" => Self::Settings,
            "material" => Self::Material,
            _ => Self::Other(-1),
        }
    }

    /// The short inventory-type name written into a task-inventory `Xfer`
    /// listing (OpenSim's `Utils.InventoryTypeToString`, the total inverse of
    /// [`from_type_name`](Self::from_type_name)). [`Other`](Self::Other) codes
    /// have no name and write the `"unknown"` sentinel (which parses back to
    /// `Other(-1)`).
    #[must_use]
    pub const fn to_type_name(self) -> &'static str {
        match self {
            Self::Texture => "texture",
            Self::Sound => "sound",
            Self::CallingCard => "callcard",
            Self::Landmark => "landmark",
            Self::Object => "object",
            Self::Notecard => "notecard",
            Self::Category => "category",
            Self::Script => "script",
            Self::Snapshot => "snapshot",
            Self::Attachment => "attach",
            Self::Wearable => "wearable",
            Self::Animation => "animation",
            Self::Gesture => "gesture",
            Self::Mesh => "mesh",
            Self::Settings => "settings",
            Self::Material => "material",
            Self::Other(_) => "unknown",
        }
    }
}

/// The image codec of a texture delivered over the legacy UDP image path
/// (`ImageData`'s `Codec` field / `EImageCodec`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub enum ImageCodec {
    /// JPEG 2000 codestream (`IMG_CODEC_J2C`) — the normal Second Life texture
    /// format.
    J2c,
    /// Raw RGB (`IMG_CODEC_RGB`).
    Rgb,
    /// Windows bitmap (`IMG_CODEC_BMP`).
    Bmp,
    /// Targa (`IMG_CODEC_TGA`).
    Tga,
    /// JPEG (`IMG_CODEC_JPEG`).
    Jpeg,
    /// S3TC/DXT compressed (`IMG_CODEC_DXT`).
    Dxt,
    /// PNG (`IMG_CODEC_PNG`).
    Png,
    /// An invalid or unrecognised codec, carrying the raw byte.
    Other(u8),
}

impl ImageCodec {
    /// Classifies an `ImageData` `Codec` byte.
    #[must_use]
    pub const fn from_code(code: u8) -> Self {
        match code {
            2 => Self::J2c,
            1 => Self::Rgb,
            3 => Self::Bmp,
            4 => Self::Tga,
            5 => Self::Jpeg,
            6 => Self::Dxt,
            7 => Self::Png,
            other => Self::Other(other),
        }
    }
}

/// The status of a generic asset transfer (`LLTSCode`), reported in a
/// `TransferInfo`/`TransferPacket` on the wire and surfaced (for an HTTP fetch)
/// in [`Event::AssetTransferFailed`](crate::Event::AssetTransferFailed).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub enum TransferStatus {
    /// In progress (`LLTS_OK`).
    Ok,
    /// The transfer completed successfully (`LLTS_DONE`).
    Done,
    /// The source asked to skip (`LLTS_SKIP`).
    Skip,
    /// The transfer was aborted (`LLTS_ABORT`).
    Abort,
    /// A generic error (`LLTS_ERROR`).
    Error,
    /// The asset does not exist — the transfer equivalent of a 404
    /// (`LLTS_UNKNOWN_SOURCE`).
    UnknownSource,
    /// The agent lacks permission to fetch the asset
    /// (`LLTS_INSUFFICIENT_PERMISSIONS`).
    InsufficientPermissions,
    /// Any other / unrecognised status code.
    Other(i32),
}

impl TransferStatus {
    /// Classifies an `LLTSCode` status integer.
    #[must_use]
    pub const fn from_code(code: i32) -> Self {
        match code {
            0 => Self::Ok,
            1 => Self::Done,
            2 => Self::Skip,
            3 => Self::Abort,
            -1 => Self::Error,
            -2 => Self::UnknownSource,
            -3 => Self::InsufficientPermissions,
            other => Self::Other(other),
        }
    }

    /// The `LLTSCode` status integer for this status (the inverse of
    /// [`from_code`](Self::from_code)), as a serving simulator writes it into
    /// a `TransferInfo`/`TransferPacket`.
    #[must_use]
    pub const fn to_code(self) -> i32 {
        match self {
            Self::Ok => 0,
            Self::Done => 1,
            Self::Skip => 2,
            Self::Abort => 3,
            Self::Error => -1,
            Self::UnknownSource => -2,
            Self::InsufficientPermissions => -3,
            Self::Other(code) => code,
        }
    }

    /// Whether this status indicates the transfer succeeded (`LLTS_DONE`).
    #[must_use]
    pub const fn is_success(self) -> bool {
        matches!(self, Self::Done)
    }
}

/// The blank-plywood texture (`IMG_DEFAULT` / `TEXTURE_PLYWOOD`,
/// `indra_constants.cpp`) every freshly rezzed prim wears and every prim face
/// that names no texture of its own falls back to.
///
/// Like the [`BUILTIN_ENVIRONMENT_TEXTURES`](crate::BUILTIN_ENVIRONMENT_TEXTURES)
/// this is an ordinary library asset on both grids — no viewer ships it — so a
/// fake grid has to serve it or every untextured fixture prim is a failed fetch.
pub const DEFAULT_PRIM_TEXTURE: Uuid = Uuid::from_u128(0x8955_6747_24cb_43ed_920b_47ca_ed15_465f);

/// A fetched texture: its asset id, the codec the simulator reported (UDP path)
/// and the raw encoded image bytes (a JPEG-2000 codestream for the usual
/// [`J2c`](ImageCodec::J2c) codec). The bytes are **not** decoded into pixels —
/// see [`crate::j2c`] for header parsing / LOD truncation helpers.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Texture {
    /// The texture's asset UUID.
    pub id: TextureKey,
    /// The codec of [`data`](Self::data). For the HTTP `GetTexture` path this is
    /// always [`J2c`](ImageCodec::J2c) (the cap serves a `.j2c` codestream).
    pub codec: ImageCodec,
    /// The raw encoded image bytes.
    pub data: Vec<u8>,
}

/// A fetched generic asset: its UUID, asset class and raw encoded bytes (a sound
/// clip, animation, notecard, landmark, mesh, …). Delivered over the UDP
/// transfer path or the HTTP `GetAsset`/`GetMesh` capability.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Asset {
    /// The asset's UUID.
    pub id: Uuid,
    /// The asset class.
    pub asset_type: AssetType,
    /// The raw encoded asset bytes.
    pub data: Vec<u8>,
}

#[cfg(test)]
mod tests {
    use super::{AssetType, ImageCodec, InventoryType, Texture, TextureKey};
    use pretty_assertions::assert_eq;
    use uuid::Uuid;

    /// A render material's **inventory** type is `IT_MATERIAL` (26), which is a
    /// different number from its **asset** type `AT_MATERIAL` (57). Conflating
    /// them (decoding an item's `inv_type` 26 with the 57 table) misclassifies
    /// every material item as [`InventoryType::Other`], hiding its icon and
    /// leaving the material picker empty — a real bug this pins.
    #[test]
    fn material_inventory_and_asset_codes_differ() {
        assert_eq!(InventoryType::Material.to_code(), 26);
        assert_eq!(InventoryType::from_code(26), InventoryType::Material);
        assert_eq!(AssetType::Material.to_code(), 57);
        assert_eq!(AssetType::from_code(57), AssetType::Material);
        // The asset-type number must not decode as the Material inventory type.
        assert_eq!(InventoryType::from_code(57), InventoryType::Other(57));
    }

    /// Every named [`AssetType`] variant survives a `to_type_name` →
    /// `from_type_name` round-trip, including the two aliased corners: the
    /// legacy `AT_SCRIPT` bytecode (`Other(4)` ⇄ `"script"`) and the
    /// `"unknown"` sentinel every other [`AssetType::Other`] code writes
    /// (which parses back to `Other(-1)`). This is what keeps the server-side
    /// task-inventory listing writer and [`parse_task_inventory`]'s reader in
    /// agreement.
    #[test]
    fn asset_type_name_round_trips() {
        let named = [
            AssetType::Texture,
            AssetType::Sound,
            AssetType::CallingCard,
            AssetType::Landmark,
            AssetType::Clothing,
            AssetType::Object,
            AssetType::Notecard,
            AssetType::ScriptText,
            AssetType::ScriptBytecode,
            AssetType::TextureTga,
            AssetType::Bodypart,
            AssetType::SoundWav,
            AssetType::ImageTga,
            AssetType::ImageJpeg,
            AssetType::Animation,
            AssetType::Gesture,
            AssetType::Mesh,
            AssetType::Settings,
            AssetType::Material,
            AssetType::Gltf,
            AssetType::GltfBin,
            AssetType::Folder,
            AssetType::Other(4),
        ];
        for variant in named {
            assert_eq!(AssetType::from_type_name(variant.to_type_name()), variant);
        }
        assert_eq!(
            AssetType::from_type_name(AssetType::Other(99).to_type_name()),
            AssetType::Other(-1)
        );
    }

    /// Second Life's `InventoryAPIv3` states an object worn from the world as
    /// `inv_type` 0 with `type` 6: the asset type decides, as the reference's
    /// bridge does, while a class that fits (an attachment, a snapshot) and a
    /// link's stated class are kept.
    #[test]
    fn an_inventory_type_that_does_not_fit_its_asset_type_follows_the_asset() {
        assert_eq!(
            InventoryType::Texture.resolved_for(AssetType::Object),
            InventoryType::Object
        );
        assert_eq!(
            InventoryType::Attachment.resolved_for(AssetType::Object),
            InventoryType::Attachment
        );
        assert_eq!(
            InventoryType::Snapshot.resolved_for(AssetType::Texture),
            InventoryType::Snapshot
        );
        assert_eq!(
            InventoryType::Object.resolved_for(AssetType::Bodypart),
            InventoryType::Wearable
        );
        assert_eq!(
            InventoryType::Script.resolved_for(AssetType::ScriptText),
            InventoryType::Script
        );
        assert_eq!(
            InventoryType::Object.resolved_for(AssetType::Other(24)),
            InventoryType::Object
        );
    }

    /// Every asset class that carries a `ViewerAsset` query key survives a
    /// `get_asset_query_key` → `from_asset_query_key` round-trip, and an
    /// unknown key resolves to `None`. This keeps the server-side asset caps'
    /// request classifier in step with the client's fetch-URL builder.
    #[test]
    fn asset_query_key_round_trips() {
        // The exact key each class is fetched by — both directions pinned.
        let pairs = [
            (AssetType::Texture, "texture_id"),
            (AssetType::Sound, "sound_id"),
            (AssetType::CallingCard, "callcard_id"),
            (AssetType::Landmark, "landmark_id"),
            (AssetType::Clothing, "clothing_id"),
            (AssetType::Object, "object_id"),
            (AssetType::Notecard, "notecard_id"),
            (AssetType::ScriptText, "lsltext_id"),
            (AssetType::ScriptBytecode, "lslbyte_id"),
            (AssetType::TextureTga, "txtr_tga_id"),
            (AssetType::Bodypart, "bodypart_id"),
            (AssetType::SoundWav, "snd_wav_id"),
            (AssetType::ImageTga, "img_tga_id"),
            (AssetType::ImageJpeg, "jpeg_id"),
            (AssetType::Animation, "animatn_id"),
            (AssetType::Gesture, "gesture_id"),
            (AssetType::Mesh, "mesh_id"),
            (AssetType::Settings, "settings_id"),
            (AssetType::Material, "material_id"),
        ];
        for (variant, key) in pairs {
            assert_eq!(variant.get_asset_query_key(), Some(key));
            assert_eq!(AssetType::from_asset_query_key(key), Some(variant));
        }
        // A class with no query key, and an unrecognised key, both resolve to
        // `None`.
        assert_eq!(AssetType::Gltf.get_asset_query_key(), None);
        assert_eq!(AssetType::from_asset_query_key("nope_id"), None);
    }

    /// Every named [`InventoryType`] variant survives a `to_type_name` →
    /// `from_type_name` round-trip; an [`InventoryType::Other`] code writes the
    /// `"unknown"` sentinel, which parses back to `Other(-1)`.
    #[test]
    fn inventory_type_name_round_trips() {
        let named = [
            InventoryType::Texture,
            InventoryType::Sound,
            InventoryType::CallingCard,
            InventoryType::Landmark,
            InventoryType::Object,
            InventoryType::Notecard,
            InventoryType::Category,
            InventoryType::Script,
            InventoryType::Snapshot,
            InventoryType::Attachment,
            InventoryType::Wearable,
            InventoryType::Animation,
            InventoryType::Gesture,
            InventoryType::Mesh,
            InventoryType::Settings,
            InventoryType::Material,
        ];
        for variant in named {
            assert_eq!(
                InventoryType::from_type_name(variant.to_type_name()),
                variant
            );
        }
        assert_eq!(
            InventoryType::from_type_name(InventoryType::Other(99).to_type_name()),
            InventoryType::Other(-1)
        );
    }

    /// A [`TextureKey`] is a transparent wrapper over the wire `Uuid`: wrapping a
    /// raw id and reading it back is the identity, so a [`Texture`] keyed by a
    /// `TextureKey` carries the exact same 16 bytes the wire did (the typed key
    /// changes nothing the simulator sees).
    #[test]
    fn texture_key_round_trips_raw_uuid() {
        let raw = Uuid::from_u128(0x89556747_24cb_43ed_920b_47caed15465f);
        assert_eq!(TextureKey::from(raw).uuid(), raw);
        let texture = Texture {
            id: TextureKey::from(raw),
            codec: ImageCodec::J2c,
            data: vec![1, 2, 3],
        };
        assert_eq!(texture.id.uuid(), raw);
        // The default (nil) texture id round-trips too.
        assert_eq!(TextureKey::from(Uuid::nil()).uuid(), Uuid::nil());
    }
}
