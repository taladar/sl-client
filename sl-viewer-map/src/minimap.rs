//! The minimap ("net map") floater: a top-down view of the region around the
//! camera.
//!
//! The reference viewer's net map (Firestorm `llnetmap.cpp` /
//! `llfloatermap.cpp`, read-only reference) composites a terrain backdrop, a
//! cached "untextured objects" raster, a cached parcel-overlay raster, avatar
//! dots, the camera frustum wedge and optional chat-range rings, under eight
//! compass labels — with SHIFT-drag panning, wheel zoom, double-click teleport
//! and a right-click context menu.
//!
//! This implementation keeps the same layer architecture (cached object /
//! parcel rasters on their own refresh triggers — the geometry lives in
//! [`crate::minimap_math`]) but composites everything into **one CPU image**
//! shown by a single [`ImageNode`], recomposited only when an input changed
//! (camera pose, pan / zoom, a regenerated layer, a moved dot, the hover
//! cursor). Rotation is baked into the world↔surface transform exactly as the
//! reference bakes it into `globalPosToView`, so dots, hit-tests and the
//! backdrop always agree.
//!
//! Deliberate deviations from the reference, pending other roadmap tasks: the
//! terrain backdrop is shaded from our own terrain mirror (heights + splat
//! weights) on every grid — the OpenSim world-map-tile backdrop belongs to the
//! world-map floater's shared tile fetcher (`viewer-world-map-floater`); the
//! collision ("banned parcel") fill has no data source yet; and a neighbour
//! region whose circuit has not delivered a parcel overlay yet (OpenSim only
//! pushes them on parcel changes) draws its full border outline instead of
//! property lines.

use std::collections::HashMap;
use std::sync::Arc;

use bevy::asset::{RenderAssetUsages, uuid_handle};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};
use bevy::ui::RelativeCursorPosition;
use bevy::window::PrimaryWindow;
use sl_client_bevy::{
    AgentKey, Command, MuteType, OwnerKey, ParcelOverlayGrid, ParcelOwnership, RegionCoordinates,
    RegionHandle, SlCommand, SlCurrentRegion, SlEvent, SlIdentity, SlParcel, SlParcelOverlay,
    SlRegion, SlRegionIdentity, SlSessionEvent, TerrainLayerType, TerrainPatch, Vector,
};
use sl_settings::{Scope, SettingValue};
use sl_terrain::TerrainComposition;

use crate::coords::bevy_to_sl_vec;
/// The region a global position lies in. Shared with the in-world
/// double-click teleport and the radar.
pub use crate::coords::region_handle_at;
use crate::floater::{FloaterCaps, FloaterSpec, spawn_floater};
use crate::i18n::{TransArgs, Translated, Translator};
use crate::intents::OpenAddToContactSet;
use crate::intents::OpenAvatarProfile;
use crate::intents::RequestBlock;
use crate::intents::RequestFriendship;
use crate::intents::{ConversationKey, OpenConversation};
use crate::intents::{ModerationAction, RequestModeration};
use crate::menu::{
    MenuCommand, MenuDef, MenuDynamicPick, MenuItemDef, OpenContextMenu, SetMenuDynamicLabels,
};
use crate::minimap_math::{
    self, COLOR_AVATAR, COLOR_AVATAR_FRIEND, COLOR_AVATAR_LINDEN, COLOR_AVATAR_MUTED,
    COLOR_AVATAR_SELF, COLOR_CHAT_RING, COLOR_FRUSTUM, COLOR_PARCEL_LINE, COLOR_SHOUT_RING,
    COLOR_TRACK, COLOR_WHISPER_RING, DoubleClickAction, LayerRaster, MapView, ObjectAccents,
    ParcelCell, Rgba, Surface,
};
use crate::moderation::{AvatarModeration, action_named, menu_command};
use crate::settings::ViewerSettings;
use crate::skin_colors;
use crate::social::MuteModel;
use crate::social::{FriendsModel, MapTracking, TrackTarget};
use crate::ui::{UiPanelShown, UiRoot, UiScaffoldSystems};
use crate::ui_element::{ElementCx, UiAction};
use crate::ui_font::UiFont;
use crate::water::{DEFAULT_WATER_HEIGHT, WaterState};
use crate::world_api::AvatarState;
use crate::world_api::ObjectDebugInfo;
use crate::world_api::ObjectState;
use crate::world_api::TerrainState;
use crate::world_api::rlv_display::RlvDisplayFilter;
use crate::world_api::rlv_gate::RlvRefusals;
use crate::world_api::{CameraMode, ViewerCamera};
use sl_viewer_ui_core::double_click::DoubleClickWindow;
use sl_viewer_ui_core::skin;

/// The `element` tag the minimap attributes its [`UiAction`]s to.
pub(crate) const MINIMAP_ELEMENT: &str = "minimap";

/// The minimap floater's stable [`crate::floater::Floater::id`], the key the
/// openers (toolbar, menu bar) look the panel up by.
pub const MINIMAP_FLOATER_ID: &str = "minimap";

/// The settings section every minimap setting registers under.
const MINIMAP_SECTION: &[&str] = &["minimap"];

// The names the preferences floater binds controls to live in
// `sl-viewer-settings`, the layer beneath both this crate and the panel; the
// defaults, sections and descriptions stay here with the behaviour. The
// unshared knobs below keep their names here, private to this module.
pub use sl_viewer_settings::keys::minimap::{
    SETTING_AUTO_CENTER, SETTING_CHAT_RING, SETTING_FOR_SALE, SETTING_OBJECTS, SETTING_OPACITY,
    SETTING_PROPERTY_LINES, SETTING_ROTATE, SETTING_SCALE,
};

/// Accent toggle: highlight physical objects.
const SETTING_PHYSICAL: &str = "NetMapPhysical";

/// Accent toggle: highlight scripted objects.
const SETTING_SCRIPTED: &str = "NetMapScripted";

/// Accent toggle: highlight temp-on-rez objects.
const SETTING_TEMP_ON_REZ: &str = "NetMapTempOnRez";

/// Phantom-object dot opacity, in percent.
const SETTING_PHANTOM_OPACITY: &str = "NetMapPhantomOpacity";

/// Per-ring toggle: the whisper-range ring.
const SETTING_WHISPER_RING: &str = "MiniMapWhisperRing";

/// Per-ring toggle: the say-range ring.
const SETTING_SAY_RING: &str = "MiniMapSayRing";

/// Per-ring toggle: the shout-range ring.
const SETTING_SHOUT_RING: &str = "MiniMapShoutRing";

/// What a double-click does (0 none, 1 world map, 2 teleport).
const SETTING_DOUBLE_CLICK: &str = "NetMapDoubleClickAction";

/// The hover pick radius, as a multiple of the dot radius.
const SETTING_PICK_SCALE: &str = "MinimapPickScale";

/// The largest radius (metres) an object rasterises at.
const SETTING_PRIM_MAX_RADIUS: &str = "MiniMapPrimMaxRadius";

/// The vertical cull distance (metres) for the object layer.
const SETTING_PRIM_MAX_VERT: &str = "MiniMapPrimMaxVertDistance";

/// Register every minimap setting (called from
/// [`crate::settings::ViewerSettings`]'s `FromWorld`).
pub fn register_settings(settings: &mut ViewerSettings) {
    settings.register_in(
        MINIMAP_SECTION,
        SETTING_SCALE,
        SettingValue::F32(minimap_math::MAP_SCALE_MEDIUM),
        "setting-desc-MiniMapScale",
    );
    settings.register_in(
        MINIMAP_SECTION,
        SETTING_ROTATE,
        SettingValue::Bool(true),
        "setting-desc-MiniMapRotate",
    );
    settings.register_in(
        MINIMAP_SECTION,
        SETTING_AUTO_CENTER,
        SettingValue::Bool(true),
        "setting-desc-MiniMapAutoCenter",
    );
    settings.register_in(
        MINIMAP_SECTION,
        SETTING_OPACITY,
        SettingValue::F32(DEFAULT_OPACITY),
        "setting-desc-MiniMapOpacity",
    );
    settings.register_in(
        MINIMAP_SECTION,
        SETTING_OBJECTS,
        SettingValue::Bool(true),
        "setting-desc-MiniMapObjects",
    );
    settings.register_in(
        MINIMAP_SECTION,
        SETTING_PHYSICAL,
        SettingValue::Bool(false),
        "setting-desc-NetMapPhysical",
    );
    settings.register_in(
        MINIMAP_SECTION,
        SETTING_SCRIPTED,
        SettingValue::Bool(false),
        "setting-desc-NetMapScripted",
    );
    settings.register_in(
        MINIMAP_SECTION,
        SETTING_TEMP_ON_REZ,
        SettingValue::Bool(false),
        "setting-desc-NetMapTempOnRez",
    );
    settings.register_in(
        MINIMAP_SECTION,
        SETTING_PHANTOM_OPACITY,
        SettingValue::U32(100),
        "setting-desc-NetMapPhantomOpacity",
    );
    settings.register_in(
        MINIMAP_SECTION,
        SETTING_PROPERTY_LINES,
        SettingValue::Bool(true),
        "setting-desc-MiniMapShowPropertyLines",
    );
    settings.register_in(
        MINIMAP_SECTION,
        SETTING_FOR_SALE,
        SettingValue::Bool(true),
        "setting-desc-MiniMapForSaleParcels",
    );
    settings.register_in(
        MINIMAP_SECTION,
        SETTING_CHAT_RING,
        SettingValue::Bool(false),
        "setting-desc-MiniMapChatRing",
    );
    settings.register_in(
        MINIMAP_SECTION,
        SETTING_WHISPER_RING,
        SettingValue::Bool(true),
        "setting-desc-MiniMapWhisperRing",
    );
    settings.register_in(
        MINIMAP_SECTION,
        SETTING_SAY_RING,
        SettingValue::Bool(true),
        "setting-desc-MiniMapSayRing",
    );
    settings.register_in(
        MINIMAP_SECTION,
        SETTING_SHOUT_RING,
        SettingValue::Bool(true),
        "setting-desc-MiniMapShoutRing",
    );
    settings.register_in(
        MINIMAP_SECTION,
        SETTING_DOUBLE_CLICK,
        SettingValue::I32(2),
        "setting-desc-NetMapDoubleClickAction",
    );
    settings.register_in(
        MINIMAP_SECTION,
        SETTING_PICK_SCALE,
        SettingValue::F32(3.0),
        "setting-desc-MinimapPickScale",
    );
    settings.register_in(
        MINIMAP_SECTION,
        SETTING_PRIM_MAX_RADIUS,
        SettingValue::F32(16.0),
        "setting-desc-MiniMapPrimMaxRadius",
    );
    settings.register_in(
        MINIMAP_SECTION,
        SETTING_PRIM_MAX_VERT,
        SettingValue::F32(256.0),
        "setting-desc-MiniMapPrimMaxVertDistance",
    );
}

// ---------------------------------------------------------------------------
// Resources.
// ---------------------------------------------------------------------------

/// The minimap floater's entity handles.
#[derive(Resource)]
pub(crate) struct MinimapUi {
    /// The floater root (carries [`UiPanelShown`]).
    root: Entity,
    /// The map surface node (the [`ImageNode`], the input target).
    surface: Entity,
    /// The composited surface image.
    image: Handle<Image>,
    /// The eight compass label wrapper nodes, in [`COMPASS_POINTS`] order.
    compass: [Entity; 8],
    /// The hover tooltip panel.
    tooltip: Entity,
    /// The hover tooltip's text node.
    tooltip_text: Entity,
}

/// One avatar dot as composited this frame — the hover / context-menu
/// hit-testing data.
#[derive(Debug, Clone, Copy)]
struct DotInfo {
    /// The avatar.
    agent: AgentKey,
    /// Its surface position, in image pixels.
    view: Vec2,
    /// Its distance from the own avatar, in metres (3-D).
    distance: f32,
    /// Whether its altitude is the coarse "unknown" sentinel.
    altitude_unknown: bool,
}

/// The view inputs the object layer was last rasterised for, used by the
/// stationary throttle: when none of these move, a truly static scene needs no
/// object-layer rebuild (the world-anchored raster is still correctly centred).
/// A real object change is tracked separately by
/// [`objects_dirty_pending`](MinimapState::objects_dirty_pending), so the
/// throttle only ever skips a rebuild that would draw the same pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ObjectPose {
    /// The camera's global position (metres east / north) and altitude.
    camera: (f64, f64, f32),
    /// The camera heading in radians.
    heading: f32,
    /// The own avatar's global position, when known.
    agent: Option<(f64, f64, f32)>,
    /// The number of connected regions (a new neighbour changes the object set).
    regions: usize,
}

impl ObjectPose {
    /// Whether `self` is close enough to `other` that the object raster built
    /// for `other` still applies — same region set, and camera / avatar within
    /// sub-metre and heading within a fraction of a degree.
    fn is_stationary_from(&self, other: &Self) -> bool {
        /// The largest horizontal / vertical move (metres) treated as unmoved.
        const POS_EPS: f64 = 0.25;
        /// The largest altitude move (metres) treated as unmoved.
        const Z_EPS: f32 = 0.25;
        /// The largest heading change (radians, ≈0.6°) treated as unturned.
        const HEADING_EPS: f32 = 0.01;
        /// Whether two optional avatar positions are the same to `POS_EPS`.
        fn agent_close(a: Option<(f64, f64, f32)>, b: Option<(f64, f64, f32)>) -> bool {
            match (a, b) {
                (None, None) => true,
                (Some(a), Some(b)) => {
                    (a.0 - b.0).abs() < POS_EPS
                        && (a.1 - b.1).abs() < POS_EPS
                        && (a.2 - b.2).abs() < Z_EPS
                }
                _mismatch => false,
            }
        }
        self.regions == other.regions
            && (self.camera.0 - other.camera.0).abs() < POS_EPS
            && (self.camera.1 - other.camera.1).abs() < POS_EPS
            && (self.camera.2 - other.camera.2).abs() < Z_EPS
            && (self.heading - other.heading).abs() < HEADING_EPS
            && agent_close(self.agent, other.agent)
    }
}

/// The right-click context captured when the menu opened.
#[derive(Debug, Clone, Default)]
struct MenuContext {
    /// The closest avatar dot under the click, if any.
    agent: Option<AgentKey>,
    /// Every avatar dot within pick radius of the click — the order the
    /// **View Profiles** lines were filled in, so a pick's index resolves
    /// against it.
    agents: Vec<AgentKey>,
    /// Whether a name of one of [`agents`](Self::agents) was still unresolved
    /// when the menu opened, so the lines are re-labelled as the names land
    /// (`refresh_minimap_menu_names`). Cleared once every name is known.
    names_pending: bool,
}

/// The minimap's live state: the view transform inputs, the cached content
/// layers, the composited-frame stamp, and the interaction state.
#[expect(
    clippy::struct_excessive_bools,
    reason = "the flags are genuinely independent one-shot latches (scale seeded, re-centring, \
              dragging, per-layer dirty), not a state machine in disguise"
)]
#[derive(Resource)]
struct MinimapState {
    /// The runtime scale (pixels per region); mirrored to the persisted
    /// setting, debounced by [`scale_save_timer`](Self::scale_save_timer).
    scale: f32,
    /// Whether [`scale`](Self::scale) was seeded from the setting yet.
    scale_loaded: bool,
    /// Seconds until the changed scale is written back to the settings store,
    /// or `None` when nothing is pending.
    scale_save_timer: Option<f32>,
    /// The pan offset (surface pixels, the reference's `mCurPan`).
    pan: Vec2,
    /// A "re-center" was requested: ease back even with auto-centre off.
    centering: bool,
    /// A SHIFT-drag pan is in progress (suspends auto-centring).
    dragging: bool,
    /// This frame's world↔surface transform.
    view: MapView,
    /// The camera heading (`atan2(at_east, at_north)`), kept for the north-up
    /// frustum wedge.
    heading: f32,
    /// The camera's global position (metres east / north) and altitude.
    camera: (f64, f64, f32),
    /// The scene origin region the Bevy world is anchored to.
    origin: Option<RegionHandle>,
    /// The own avatar's global position, once known.
    agent: Option<(f64, f64, f32)>,
    /// The composited image size, in pixels.
    surface_px: UVec2,
    /// The cursor position over the surface, in image pixels.
    cursor: Option<Vec2>,
    /// The cursor position over the surface, in logical node pixels (for
    /// placing the tooltip).
    cursor_node: Option<Vec2>,
    /// The object layer raster. `Arc`-shared so the background compositor
    /// ([`composite_minimap`]) can snapshot it into its job for the price of a
    /// refcount bump — [`regen_minimap_layers`] rebuilds it into a fresh `Arc`.
    object_layer: Arc<LayerRaster>,
    /// The object layer's capture centre (global metres east / north).
    object_center: (f64, f64),
    /// The object layer's texels per metre at capture.
    object_tpm: f32,
    /// Seconds since the object layer was last regenerated.
    object_elapsed: f32,
    /// The object layer must regenerate now (scale / resize / toggle).
    object_dirty: bool,
    /// A real object change (`ObjectState` mutated) has landed since the object
    /// layer was last rasterised — the stationary throttle must not skip a
    /// rebuild while this is set. Cleared when an object rebuild is spawned.
    objects_dirty_pending: bool,
    /// The view pose the object layer was last rasterised for; the stationary
    /// throttle compares the current pose against it.
    object_pose: Option<ObjectPose>,
    /// The in-flight object-layer rasterisation, built off the frame thread.
    /// Only one runs at a time; a change that lands while it runs coalesces into
    /// the next spawn, exactly like [`pending`](Self::pending).
    object_task: Option<Task<LayerRaster>>,
    /// The capture centre the [`object_task`](Self::object_task) is rasterising
    /// for, promoted to [`object_center`](Self::object_center) when it finishes.
    object_pending_center: (f64, f64),
    /// The texels per metre the [`object_task`](Self::object_task) is
    /// rasterising for, promoted to [`object_tpm`](Self::object_tpm) on finish.
    object_pending_tpm: f32,
    /// The parcel layer raster. `Arc`-shared for the same reason as
    /// [`object_layer`](Self::object_layer).
    parcel_layer: Arc<LayerRaster>,
    /// The parcel layer's capture centre (global metres east / north).
    parcel_center: (f64, f64),
    /// The parcel layer's texels per metre at capture.
    parcel_tpm: f32,
    /// The parcel layer must regenerate now (overlay change / toggle).
    parcel_dirty: bool,
    /// The in-flight parcel-layer rasterisation, built off the frame thread
    /// (coalesced like [`object_task`](Self::object_task)).
    parcel_task: Option<Task<LayerRaster>>,
    /// The capture centre the [`parcel_task`](Self::parcel_task) is rasterising
    /// for, promoted to [`parcel_center`](Self::parcel_center) when it finishes.
    parcel_pending_center: (f64, f64),
    /// The texels per metre the [`parcel_task`](Self::parcel_task) is
    /// rasterising for, promoted to [`parcel_tpm`](Self::parcel_tpm) on finish.
    parcel_pending_tpm: f32,
    /// Per-region shaded terrain backdrops (256×256, one texel per metre,
    /// bottom-up rows like every layer raster). `Arc`-shared as a whole so the
    /// background compositor snapshots the entire set with one refcount bump.
    terrain_maps: Arc<HashMap<RegionHandle, LayerRaster>>,
    /// The [`TerrainState::map_revision`] the backdrops were built at.
    terrain_revision: Option<u64>,
    /// Seconds since the terrain backdrops were last rebuilt (throttles the
    /// rebuild while patches stream in).
    terrain_elapsed: f32,
    /// The in-flight terrain-backdrop rasterisation, built off the frame thread
    /// (coalesced like [`object_task`](Self::object_task)).
    terrain_task: Option<Task<HashMap<RegionHandle, LayerRaster>>>,
    /// The stamp of the last *applied* composite; recomposite when the frame's
    /// stamp differs from this.
    last_stamp: Option<CompositeStamp>,
    /// The in-flight background composite, if one is rendering. Only one runs at
    /// a time — changes that land while it runs coalesce into the next spawn, so
    /// the minimap trails the world by however long one render takes rather than
    /// blocking the frame.
    pending: Option<Task<Vec<u8>>>,
    /// The stamp the [`pending`](Self::pending) task is rendering, promoted to
    /// [`last_stamp`](Self::last_stamp) when it is applied.
    pending_stamp: Option<CompositeStamp>,
    /// This frame's avatar dots (hover / context-menu hit-testing).
    dots: Vec<DotInfo>,
    /// The double-click tracker: the time and position of the last click.
    last_click: Option<(f64, Vec2)>,
    /// The context captured by the last right-click.
    menu: MenuContext,
}

impl Default for MinimapState {
    fn default() -> Self {
        Self {
            scale: minimap_math::MAP_SCALE_MEDIUM,
            scale_loaded: false,
            scale_save_timer: None,
            pan: Vec2::ZERO,
            centering: false,
            dragging: false,
            view: MapView {
                scale: minimap_math::MAP_SCALE_MEDIUM,
                rotation: 0.0,
                pan: Vec2::ZERO,
                size: Vec2::new(64.0, 64.0),
            },
            heading: 0.0,
            camera: (0.0, 0.0, 0.0),
            origin: None,
            agent: None,
            surface_px: UVec2::new(64, 64),
            cursor: None,
            cursor_node: None,
            object_layer: Arc::new(LayerRaster::default()),
            object_center: (0.0, 0.0),
            object_tpm: 1.0,
            object_elapsed: 0.0,
            object_dirty: true,
            objects_dirty_pending: true,
            object_pose: None,
            object_task: None,
            object_pending_center: (0.0, 0.0),
            object_pending_tpm: 1.0,
            parcel_layer: Arc::new(LayerRaster::default()),
            parcel_center: (0.0, 0.0),
            parcel_tpm: 1.0,
            parcel_dirty: true,
            parcel_task: None,
            parcel_pending_center: (0.0, 0.0),
            parcel_pending_tpm: 1.0,
            terrain_maps: Arc::new(HashMap::new()),
            terrain_revision: None,
            terrain_elapsed: 1.0,
            terrain_task: None,
            last_stamp: None,
            pending: None,
            pending_stamp: None,
            dots: Vec::new(),
            last_click: None,
            menu: MenuContext::default(),
        }
    }
}

/// Everything the composited image depends on, quantised — when this stamp
/// equals the previous frame's, the image is left untouched.
#[derive(Debug, Clone, PartialEq)]
struct CompositeStamp {
    /// Camera east / north, in 1/16 m steps.
    camera: (i64, i64),
    /// Rotation in milliradian steps.
    rotation: i32,
    /// Pan in 1/4 px steps.
    pan: (i32, i32),
    /// The scale in 1/16 px steps.
    scale: i32,
    /// The image size.
    size: UVec2,
    /// The cursor cell (whole pixels), for the pick-radius circle.
    cursor: Option<(i32, i32)>,
    /// Which layer generations went in (terrain revision, raster sizes and
    /// capture centres).
    layers: (u64, u32, u32, (i64, i64), (i64, i64)),
    /// The dots (agent and rounded position) that went in.
    dots: Vec<(AgentKey, i32, i32)>,
    /// The tracking target that went in (quantised location, or the tracked
    /// avatar's id).
    tracking: Option<(i64, i64, u128)>,
    /// The visibility toggles that pick layers (objects, lines, rings).
    toggles: (bool, bool, bool),
    /// The avatar-mark revision the dot colours were taken at.
    marks: u64,
    /// The friend-list and mute-list revisions the dot colours were taken at.
    /// Both classify dots, so both have to be able to force a repaint —
    /// befriending or blocking someone recolours their dot and moves nothing
    /// else in this stamp.
    classifications: (u64, u64),
    /// The palette the dot colours were taken from, so a skin switch, a hot
    /// reload or a per-account override repaints rather than waiting for the
    /// camera to move.
    palette: DotPalette,
}

/// The resolved minimap dot palette: one colour per avatar classification, plus
/// the tracking beacon's.
///
/// Read through the skin-colour bridge ([`crate::skin_colors`]), so a skin, a
/// theme overlay or a per-account override retunes it; the built-in fallbacks
/// are [`minimap_math`]'s reference constants, and a test pins the two
/// together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DotPalette {
    /// Any other avatar (reference `MapAvatarColor`).
    base: Rgba,
    /// A friend (reference `MapAvatarFriendColor`).
    friend: Rgba,
    /// A blocked resident (reference `MapAvatarMutedColor`).
    muted: Rgba,
    /// The own-avatar marker (reference `MapAvatarSelfColor`).
    own: Rgba,
    /// Grid staff (reference `MapAvatarLindenColor`).
    linden: Rgba,
    /// The tracking beacon (reference `MapTrackColor`).
    track: Rgba,
}

impl Default for DotPalette {
    /// The reference constants, for a composite with no settings store behind
    /// it (the gallery, early startup, tests).
    fn default() -> Self {
        Self {
            base: COLOR_AVATAR,
            friend: COLOR_AVATAR_FRIEND,
            muted: COLOR_AVATAR_MUTED,
            own: COLOR_AVATAR_SELF,
            linden: COLOR_AVATAR_LINDEN,
            track: COLOR_TRACK,
        }
    }
}

impl DotPalette {
    /// Resolve every entry from the settings store: a per-account override
    /// first, else the active skin's token, else the built-in fallback.
    fn from_settings(settings: Option<&ViewerSettings>) -> Self {
        let color = |name: &str| opaque_rgba(skin_colors::setting_color(settings, name));
        Self {
            base: color(skin_colors::SETTING_MINIMAP_AVATAR),
            friend: color(skin_colors::SETTING_MINIMAP_AVATAR_FRIEND),
            muted: color(skin_colors::SETTING_MINIMAP_AVATAR_MUTED),
            own: color(skin_colors::SETTING_MINIMAP_AVATAR_SELF),
            linden: color(skin_colors::SETTING_MINIMAP_AVATAR_LINDEN),
            track: color(skin_colors::SETTING_MINIMAP_TRACK),
        }
    }
}

/// The resolved tracking-beacon colour, for the world map — which draws the
/// same beacon from the same [`MapTracking`] target and must not disagree with
/// the minimap about what colour it is.
pub(crate) fn track_color(settings: Option<&ViewerSettings>) -> Rgba {
    DotPalette::from_settings(settings).track
}

/// A composite-surface colour from a palette entry. The palette is sRGB triples
/// — every dot in the reference is fully opaque — so the alpha is the one this
/// adds.
fn opaque_rgba(color: Color) -> Rgba {
    let [red, green, blue, _] = color.to_srgba().to_u8_array();
    [red, green, blue, u8::MAX]
}

/// A per-avatar map mark set from a context menu (colours the dot).
///
/// Session-scoped and client-only, as in the reference — and set from more than
/// one surface: the minimap's own menu and the radar's row menu
/// (`viewer-radar-multi-select`) write the same marks, exactly as the reference's
/// radar menu writes `LLNetMap`'s.
#[derive(Debug, Resource, Default)]
pub struct MinimapMarks {
    /// The colour each marked avatar carries.
    colors: HashMap<AgentKey, Rgba>,
    /// Bumped on every change, and folded into [`CompositeStamp`] — which is how
    /// a mark set from *any* surface recolours the dots on the next frame. The
    /// alternative (each setter reaching into [`MinimapState`] to invalidate the
    /// composite by hand) only works for the setters that remember to.
    revision: u64,
}

impl MinimapMarks {
    /// The colour `agent` is marked with, if any.
    #[must_use]
    pub fn color_of(&self, agent: AgentKey) -> Option<Rgba> {
        self.colors.get(&agent).copied()
    }

    /// Every mark, for the name tags that take the mark colour too.
    pub fn iter(&self) -> impl Iterator<Item = (AgentKey, Rgba)> + '_ {
        self.colors.iter().map(|(agent, color)| (*agent, *color))
    }

    /// Mark every one of `agents` in `color`.
    pub fn mark(&mut self, agents: &[AgentKey], color: Rgba) {
        for agent in agents {
            self.colors.insert(*agent, color);
        }
        self.touch();
    }

    /// Drop the marks on `agents` (the reference's *Clear Mark(s)*).
    pub fn clear(&mut self, agents: &[AgentKey]) {
        for agent in agents {
            self.colors.remove(agent);
        }
        self.touch();
    }

    /// Drop every mark (the reference's *Clear all Marks*).
    pub fn clear_all(&mut self) {
        self.colors.clear();
        self.touch();
    }

    /// The revision the composite stamps itself with.
    const fn revision(&self) -> u64 {
        self.revision
    }

    /// Note that the marks moved.
    const fn touch(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }
}

/// The chat ranges the rings draw at — the viewer defaults unless the grid's
/// `SimulatorFeatures` extras override them.
#[derive(Resource, Debug, Clone, Copy)]
pub struct ChatRanges {
    /// Whisper range in metres (default 10).
    pub(crate) whisper: f32,
    /// Say range in metres (default 20).
    pub say: f32,
    /// Shout range in metres (default 100).
    pub shout: f32,
}

impl Default for ChatRanges {
    fn default() -> Self {
        Self {
            whisper: 10.0,
            say: 20.0,
            shout: 100.0,
        }
    }
}

// ---------------------------------------------------------------------------
// Plugin and spawn.
// ---------------------------------------------------------------------------

/// The compass points, as (Fluent key, world angle in radians where 0 = east,
/// counter-clockwise) — the label placement adds the map rotation.
const COMPASS_POINTS: [(&str, f32); 8] = [
    ("minimap-compass-east", 0.0),
    ("minimap-compass-north-east", core::f32::consts::FRAC_PI_4),
    ("minimap-compass-north", core::f32::consts::FRAC_PI_2),
    (
        "minimap-compass-north-west",
        3.0 * core::f32::consts::FRAC_PI_4,
    ),
    ("minimap-compass-west", core::f32::consts::PI),
    (
        "minimap-compass-south-west",
        5.0 * core::f32::consts::FRAC_PI_4,
    ),
    ("minimap-compass-south", 3.0 * core::f32::consts::FRAC_PI_2),
    (
        "minimap-compass-south-east",
        7.0 * core::f32::consts::FRAC_PI_4,
    ),
];

/// Which compass points are the four diagonals (hidden on a small map).
const COMPASS_MINOR: [bool; 8] = [false, true, false, true, false, true, false, true];

/// The minimap plugin: the floater, the per-frame surface pipeline, and the
/// context-menu / interaction wiring.
#[derive(Debug)]
pub struct MinimapPlugin;

impl Plugin for MinimapPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MinimapState>()
            .init_resource::<MinimapMarks>()
            .init_resource::<MapTracking>()
            .init_resource::<ChatRanges>()
            .add_systems(Startup, spawn_minimap.after(UiScaffoldSystems::SpawnRoot))
            .add_systems(
                Update,
                (
                    read_chat_ranges,
                    // Clear a reached location beacon before the composite draws
                    // it, so a double-click-teleport target does not linger as a
                    // red "ghost" dot once the agent arrives.
                    clear_reached_location_track,
                    drive_minimap_view,
                    regen_minimap_layers,
                    composite_minimap,
                    apply_minimap_surface,
                    layout_minimap_compass,
                    update_minimap_hover,
                    refresh_minimap_menu_names,
                    handle_minimap_actions,
                    handle_minimap_profile_picks,
                    apply_minimap_mouselook,
                )
                    .chain(),
            );
    }
}

/// The floater's default content size, in logical pixels.
const DEFAULT_SIZE: f32 = 200.0;

/// The smallest content size the resize grip allows.
const MIN_SIZE: f32 = 64.0;

/// The compass label font size.
const COMPASS_FONT_SIZE: f32 = 12.0;

/// The tooltip font size.
const TOOLTIP_FONT_SIZE: f32 = 12.0;

/// The largest composited image side, in pixels (the reference caps its layer
/// rasters at 512 too; a larger widget upscales).
const MAX_SURFACE_PX: u32 = 512;

/// The minimap floater's [`FloaterSpec`] — shared with the `FLOATERS` registry,
/// so the swept window is the one the viewer spawns.
///
/// Its [`position`](FloaterSpec::position) is the **no-window fallback**: the
/// live spawn measures the real window and pushes the map toward the trailing
/// edge instead. The registry sweeps the fallback, which is the placement a
/// window too small to compute one lands on anyway.
#[must_use]
pub fn minimap_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: MINIMAP_FLOATER_ID,
        title: String::from("Mini-map"),
        position: Vec2::new(760.0, 60.0),
        default_size: Some(Vec2::splat(DEFAULT_SIZE)),
        min_size: Some(Vec2::splat(MIN_SIZE)),
        dock_host: None,
        caps: FloaterCaps {
            resizable: true,
            // The default skin's `floater_map.xml` can be minimized; only the
            // Vintage skin's turns it off, and a skin here does not change
            // which buttons a window has.
            minimizable: true,
            closable: true,
            dockable: false,
        },
    }
}

/// Startup: build the minimap floater — surface image node, compass labels,
/// tooltip — and wire the input observers.
fn spawn_minimap(
    mut commands: Commands,
    root: Res<UiRoot>,
    mut images: ResMut<Assets<Image>>,
    windows: Query<&Window, With<PrimaryWindow>>,
) {
    let mut spec = minimap_floater_spec();
    // Vintage-skin placement: free-floating, spawning toward the top-right.
    if let Ok(window) = windows.single() {
        spec.position = Vec2::new((window.width() - DEFAULT_SIZE - 80.0).max(40.0), 60.0);
    }
    let handle = spawn_floater(&mut commands, root.0, spec);
    commands
        .entity(handle.title_text)
        .insert(Translated::new("minimap-floater-title"));

    let image = images.add(blank_surface(64, 64));
    let parts = spawn_minimap_content(&mut commands, handle.content, image.clone());

    commands.insert_resource(MinimapUi {
        root: handle.root,
        surface: parts.surface,
        image,
        compass: parts.compass,
        tooltip: parts.tooltip,
        tooltip_text: parts.tooltip_text,
    });
}

/// The minimap content's entities, as [`spawn_minimap_content`] built them.
#[derive(Debug, Clone, Copy)]
struct MinimapParts {
    /// The map surface node (the [`ImageNode`], the input target).
    surface: Entity,
    /// The eight compass label wrapper nodes, in [`COMPASS_POINTS`] order.
    compass: [Entity; 8],
    /// The hover tooltip panel.
    tooltip: Entity,
    /// The hover tooltip's text node.
    tooltip_text: Entity,
}

/// Build the minimap's content into `content`: the surface image node showing
/// `image` with its input observers, the eight compass labels riding it, and
/// the hover tooltip. Shared by the live floater and its gallery specimen.
fn spawn_minimap_content(
    commands: &mut Commands,
    content: Entity,
    image: Handle<Image>,
) -> MinimapParts {
    let surface = commands
        .spawn((
            Node {
                flex_grow: 1.0,
                width: Val::Percent(100.0),
                min_width: Val::Px(MIN_SIZE),
                min_height: Val::Px(MIN_SIZE),
                ..default()
            },
            ImageNode::new(image),
            RelativeCursorPosition::default(),
            Pickable {
                should_block_lower: true,
                is_hoverable: true,
            },
            Name::new("minimap-surface"),
            ChildOf(content),
        ))
        .observe(on_minimap_click)
        .observe(on_minimap_drag)
        .observe(on_minimap_drag_end)
        .observe(on_minimap_scroll)
        .observe(on_minimap_context)
        .id();

    let compass = COMPASS_POINTS.map(|(key, _angle)| {
        let wrapper = commands
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    top: Val::Px(0.0),
                    ..default()
                },
                Pickable::IGNORE,
                Name::new("minimap-compass"),
                ChildOf(surface),
            ))
            .id();
        commands.spawn((
            Text::default(),
            Translated::new(key),
            UiFont::Sans.at(COMPASS_FONT_SIZE),
            TextColor(Color::srgba(1.0, 1.0, 1.0, 0.7)),
            crate::ui_element::TextSizedByGraphic {
                reason: "a compass point is placed at the map's edge by its size",
            },
            Pickable::IGNORE,
            ChildOf(wrapper),
        ));
        wrapper
    });

    // The shared skinned tip (`skin::tooltip_box`), so the map's hover card
    // looks like every other tooltip and cannot swallow the map's own drag.
    let tooltip = commands
        .spawn((
            skin::tooltip_box(),
            Visibility::Hidden,
            Name::new("minimap-tooltip"),
            ChildOf(surface),
        ))
        .id();
    let tooltip_text = commands
        .spawn((
            Text::default(),
            UiFont::Sans.at(TOOLTIP_FONT_SIZE),
            skin::tooltip_text(),
            Pickable::IGNORE,
            ChildOf(tooltip),
        ))
        .id();

    MinimapParts {
        surface,
        compass,
        tooltip,
        tooltip_text,
    }
}

/// A transparent RGBA surface image of the given size.
fn blank_surface(width: u32, height: u32) -> Image {
    let texels = usize::try_from(width)
        .unwrap_or(0)
        .saturating_mul(usize::try_from(height).unwrap_or(0))
        .saturating_mul(4);
    Image::new(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        vec![0; texels],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    )
}

// ---------------------------------------------------------------------------
// Event intake.
// ---------------------------------------------------------------------------

/// Learn the grid's chat ranges from `SimulatorFeatures` (OpenSim extras);
/// grids without the extras keep the viewer defaults.
fn read_chat_ranges(mut events: MessageReader<SlEvent>, mut ranges: ResMut<ChatRanges>) {
    for event in events.read() {
        if let SlSessionEvent::SimulatorFeatures(features) = &event.0
            && let Some(extras) = &features.open_sim_extras
        {
            let mut next = ChatRanges::default();
            if let Some(value) = extras.whisper_range {
                next.whisper = range_metres(value);
            }
            if let Some(value) = extras.say_range {
                next.say = range_metres(value);
            }
            if let Some(value) = extras.shout_range {
                next.shout = range_metres(value);
            }
            *ranges = next;
        }
    }
}

/// A grid-advertised chat range as metres, clamped to something sane.
fn range_metres(value: i32) -> f32 {
    let clamped = value.clamp(0, 4096);
    f32::from(u16::try_from(clamped).unwrap_or(0))
}

// ---------------------------------------------------------------------------
// Per-frame view state.
// ---------------------------------------------------------------------------

/// Scale a [`Vec2`] by a scalar without the glam `*` operator (the workspace
/// `arithmetic_side_effects` lint trips on operator arithmetic of non-primitive
/// types).
const fn vec2_scale(v: Vec2, s: f32) -> Vec2 {
    Vec2::new(v.x * s, v.y * s)
}

/// Narrow an `f64` metre offset to `f32` (offsets near the camera are small,
/// so the narrowing is exact enough for pixel placement). Shared with the
/// in-world double-click teleport, which resolves a picked point the same way.
#[must_use]
pub const fn narrow(value: f64) -> f32 {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "camera-relative metre offsets are far inside f32 range; sub-millimetre \
                  precision loss is irrelevant at map scales"
    )]
    let out = value as f32;
    out
}

/// The scene origin's global coordinates in metres, as `f64`. Shared with
/// the avatar radar, which samples the same global positions.
#[must_use]
pub fn origin_global(origin: Option<RegionHandle>) -> (f64, f64) {
    let Some(origin) = origin else {
        return (0.0, 0.0);
    };
    let (east, north) = origin.global_coordinates();
    (f64::from(east), f64::from(north))
}

/// A Bevy world translation as global metres (east, north, up). Shared with
/// the avatar radar.
#[must_use]
pub fn global_from_bevy(origin: (f64, f64), translation: Vec3) -> (f64, f64, f32) {
    let sl = bevy_to_sl_vec(translation);
    (origin.0 + f64::from(sl.x), origin.1 + f64::from(sl.y), sl.z)
}

/// The horizontal distance (metres) within which the agent counts as having
/// reached a tracked location, so tracking of it stops — the reference
/// `LLTracker` clears a location track on arrival.
const TRACK_ARRIVAL_RADIUS_M: f64 = 3.0;

/// Whether the agent at global `(agent_east, agent_north)` has reached the
/// tracked location `(east, north)` — within [`TRACK_ARRIVAL_RADIUS_M`]
/// horizontally (altitude ignored, as the reference tracker does for arrival).
fn location_reached(agent_east: f64, agent_north: f64, east: f64, north: f64) -> bool {
    let de = agent_east - east;
    let dn = agent_north - north;
    de * de + dn * dn <= TRACK_ARRIVAL_RADIUS_M * TRACK_ARRIVAL_RADIUS_M
}

/// Stop tracking a fixed **location** once the agent reaches it (within
/// [`TRACK_ARRIVAL_RADIUS_M`] horizontally), matching the reference `LLTracker`,
/// which clears a location track on arrival.
///
/// A double-click-to-teleport on the minimap sets this beacon at the destination
/// ([`on_minimap_click`], "unless already tracking"); without an arrival-clear it
/// lingers as a stale "ghost" mark at the spot after the agent arrives (and
/// teleports on again), in the same crimson the avatar dots use — [`COLOR_TRACK`]
/// is byte-identical to [`COLOR_AVATAR`], as it is in the reference skin. Only
/// the beacon's ring shape keeps the ghost from reading as a resident standing
/// there. An **avatar** track is left alone (it follows its avatar until stopped
/// from the menu).
pub(crate) fn clear_reached_location_track(
    mut tracking: ResMut<MapTracking>,
    identity: Res<SlIdentity>,
    avatars: Res<AvatarState>,
    terrain: Res<TerrainState>,
    transforms: Query<&GlobalTransform>,
) {
    let Some(TrackTarget::Location { east, north, .. }) = tracking.target else {
        return;
    };
    let origin = origin_global(terrain.origin().or(identity.region_handle));
    let Some((agent_east, agent_north, _up)) = identity
        .agent_id
        .and_then(|agent| avatars.root_entity_of(agent))
        .and_then(|entity| transforms.get(entity).ok())
        .map(|transform| global_from_bevy(origin, transform.translation()))
    else {
        return;
    };
    if location_reached(agent_east, agent_north, east, north) {
        debug!("reached tracked location; clearing the map beacon");
        tracking.target = None;
    }
}

/// Where the minimap reads the world, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the terrain the region grid
/// is laid out from, our own agent, the avatar mirror the dots come from, and
/// the transforms their positions are read through.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct MinimapWorld<'w, 's> {
    /// The terrain, for the region grid and the scene origin.
    terrain: Res<'w, TerrainState>,
    /// Our own agent, the map's centre.
    identity: Res<'w, SlIdentity>,
    /// The avatar mirror the dots are drawn from.
    avatars: Res<'w, AvatarState>,
    /// World transforms, for each dot's position.
    transforms: Query<'w, 's, &'static GlobalTransform>,
    /// The viewer camera, whose heading the map is oriented to.
    cameras: Query<'w, 's, &'static GlobalTransform, With<ViewerCamera>>,
}

/// What says where the pointer is over the map, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the panel's laid-out box,
/// the cursor's position within it, and whether the panel is shown at all.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct MinimapPointer<'w, 's> {
    /// The panel's laid-out box, which the cursor position is relative to.
    computed: Query<'w, 's, &'static ComputedNode>,
    /// Where the cursor is within it.
    cursors: Query<'w, 's, &'static RelativeCursorPosition>,
    /// Whether the panel is shown; a hidden minimap draws nothing.
    panels: Query<'w, 's, &'static UiPanelShown>,
}

/// The image the minimap is painted into, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct MinimapImages<'w, 's> {
    /// The image store the composed map lives in.
    images: ResMut<'w, Assets<Image>>,
    /// The panel's image node, repointed when the map is re-allocated.
    image_nodes: Query<'w, 's, &'static mut ImageNode>,
}

/// What the minimap's layers are regenerated from, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the object model and its
/// poses / debug info, the parcel overlay, the regions the grid is laid out
/// from, the terrain, and the learned sea levels.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct LayerSources<'w, 's> {
    /// The object model the prim layer is drawn from.
    objects: Res<'w, ObjectState>,
    /// World transforms, for each object's place on the map.
    transforms: Query<'w, 's, &'static GlobalTransform>,
    /// The per-object debug info the layer keys its colour off.
    infos: Query<'w, 's, &'static ObjectDebugInfo>,
    /// The parcel overlay, for the property lines.
    overlay: Res<'w, SlParcelOverlay>,
    /// The regions the grid is laid out from, and which one is current.
    regions: Query<'w, 's, (&'static SlRegion, Option<&'static SlCurrentRegion>)>,
    /// The terrain the heights are read from.
    terrain: Res<'w, TerrainState>,
    /// The learned sea levels. Optional: they are `WaterPlugin`'s, and the
    /// minimap is a UI panel a host may add without the water surface. Absent,
    /// every region falls back to the grid default water height — the same
    /// answer this already gives for a region whose handshake has not arrived.
    water: Option<Res<'w, WaterState>>,
}

/// What decides each dot's colour and ring, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): our own agent and the avatar
/// mirror, the friend roster and mute list a dot is coloured by, the manual
/// marks, the tracking target, the chat ranges the rings are drawn at, and the
/// regions the dots are placed on.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct DotFacts<'w, 's> {
    /// Our own agent, the map's centre.
    identity: Res<'w, SlIdentity>,
    /// The avatar mirror the dots come from.
    avatars: Res<'w, AvatarState>,
    /// The friend roster, for the friend colour (absent before login).
    friends: Option<Res<'w, FriendsModel>>,
    /// The mute list, for the muted colour.
    mutes: Option<Res<'w, MuteModel>>,
    /// The manual per-avatar marks.
    marks: Res<'w, MinimapMarks>,
    /// The tracking target, drawn with its beacon.
    tracking: Res<'w, MapTracking>,
    /// The chat ranges the rings are drawn at.
    ranges: Res<'w, ChatRanges>,
    /// The regions the dots are placed on, and which one is current.
    regions: Query<'w, 's, (&'static SlRegion, Option<&'static SlCurrentRegion>)>,
    /// What RLV hides: a resident whose name `@shownames` hides is drawn in
    /// the plain dot colour, which would otherwise say "friend" or "marked".
    rlv: Option<Res<'w, crate::world_api::rlv::RlvDisplayRules>>,
}

/// What a hover is resolved through, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the avatar mirror a hovered
/// dot is named from, and the region / parcel records under the cursor.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct HoverLookup<'w, 's> {
    /// The avatar mirror, for a hovered dot's name.
    avatars: Res<'w, AvatarState>,
    /// The regions and their identities.
    regions: Query<'w, 's, (&'static SlRegion, Option<&'static SlRegionIdentity>)>,
    /// The parcels and the region each hangs under.
    parcels: Query<'w, 's, (&'static SlParcel, &'static ChildOf)>,
    /// The region handles those parcels resolve against.
    region_handles: Query<'w, 's, &'static SlRegion>,
    /// What RLV's `@shownames` and `@showloc` leave of a hovered name or
    /// place (`LLNetMap::handleToolTip`).
    display: RlvDisplayFilter<'w, 's>,
}

/// The hover label's own nodes, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct HoverLabels<'w, 's> {
    /// The label's box, positioned by the cursor.
    nodes: Query<'w, 's, &'static mut Node>,
    /// Its visibility.
    visibilities: Query<'w, 's, &'static mut Visibility>,
    /// Its text.
    texts: Query<'w, 's, &'static mut Text>,
}

/// What a minimap click acts on, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the terrain the clicked
/// point is resolved in, our own agent, and the tracking target it sets.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct ClickWorld<'w> {
    /// The terrain the clicked map point is resolved against.
    terrain: Res<'w, TerrainState>,
    /// Our own agent, the map's centre.
    identity: Res<'w, SlIdentity>,
    /// The tracking target a click sets.
    tracking: ResMut<'w, MapTracking>,
}

/// What a minimap click raises, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the wire, the teleport flow
/// a double-click begins, and the world map an expand opens.
#[derive(bevy::ecs::system::SystemParam)]
struct ClickOut<'w> {
    /// The wire.
    commands: MessageWriter<'w, SlCommand>,
    /// The teleport flow a double-click begins.
    begin: MessageWriter<'w, crate::intents::BeginTeleportFlow>,
    /// The world map an expand opens.
    world_map: MessageWriter<'w, crate::intents::OpenWorldMap>,
}

/// The names a minimap context menu labels itself with, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the avatar mirror (which
/// also requests a name it has not seen) and the translator that renders a
/// placeholder meanwhile.
#[derive(bevy::ecs::system::SystemParam)]
struct MinimapNames<'w, 's> {
    /// The avatar mirror, which also requests an unseen name.
    avatars: ResMut<'w, AvatarState>,
    /// The translator, for a placeholder while a name resolves.
    translator: Translator<'w>,
    /// What RLV hides: under `@shownames` the name entries are disabled and
    /// the View Profiles list is not offered.
    rlv: Option<Res<'w, crate::world_api::rlv::RlvDisplayRules>>,
    /// Whom the agent may moderate, for the More Options entries.
    moderation: AvatarModeration<'w, 's>,
}

/// What a minimap right-click opens, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct MinimapMenuOut<'w> {
    /// The context menu itself.
    menus: MessageWriter<'w, OpenContextMenu>,
    /// The per-agent labels its entries carry.
    labels: MessageWriter<'w, SetMenuDynamicLabels>,
}

/// Everything a minimap menu action raises, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct MinimapActionOut<'w> {
    /// The wire.
    commands: MessageWriter<'w, SlCommand>,
    /// A Block.
    blocks: MessageWriter<'w, RequestBlock>,
    /// An Add Friend.
    friendships: MessageWriter<'w, RequestFriendship>,
    /// An IM conversation.
    conversations: MessageWriter<'w, OpenConversation>,
    /// The profile floater.
    profiles: MessageWriter<'w, OpenAvatarProfile>,
    /// The add-to-set floater.
    contact_sets: MessageWriter<'w, OpenAddToContactSet>,
    /// A Freeze, an Eject or one of the Estate entries.
    moderations: MessageWriter<'w, RequestModeration>,
}

/// Update the per-frame view state: seed the scale from its setting, size the
/// surface image to the node, read the camera pose and cursor, ease the pan.
fn drive_minimap_view(
    ui: Option<Res<MinimapUi>>,
    mut state: ResMut<MinimapState>,
    mut settings: ResMut<ViewerSettings>,
    time: Res<Time>,
    world: MinimapWorld,
    pointer: MinimapPointer,
    paint: MinimapImages,
) {
    let MinimapWorld {
        terrain,
        identity,
        avatars,
        transforms,
        cameras,
    } = world;
    let MinimapPointer {
        computed,
        cursors,
        panels,
    } = pointer;
    let MinimapImages {
        mut images,
        mut image_nodes,
    } = paint;
    let Some(ui) = ui else {
        return;
    };
    if !state.scale_loaded {
        if let Ok(scale) = settings.store().get_f32(SETTING_SCALE) {
            state.scale = minimap_math::clamp_scale(scale);
        }
        state.scale_loaded = true;
    }
    // Debounced write-back of a wheel-changed scale.
    if let Some(timer) = state.scale_save_timer {
        let next = timer - time.delta_secs();
        if next <= 0.0 {
            let value = state.scale;
            settings.set(Scope::Global, SETTING_SCALE, SettingValue::F32(value));
            state.scale_save_timer = None;
        } else {
            state.scale_save_timer = Some(next);
        }
    }

    if !panels.get(ui.root).is_ok_and(|shown| shown.0) {
        return;
    }

    // Surface sizing: match the composited image to the laid-out node, capped.
    if let Ok(node) = computed.get(ui.surface) {
        let size = node.size();
        let width = surface_dimension(size.x);
        let height = surface_dimension(size.y);
        if width >= 16 && height >= 16 && UVec2::new(width, height) != state.surface_px {
            state.surface_px = UVec2::new(width, height);
            if images
                .insert(ui.image.id(), blank_surface(width, height))
                .is_err()
            {
                warn!("minimap: could not resize the surface image");
            }
            state.object_dirty = true;
            state.parcel_dirty = true;
            state.last_stamp = None;
        }
        // The cursor, in image pixels and in logical node pixels.
        let logical = vec2_scale(size, node.inverse_scale_factor());
        state.cursor = None;
        state.cursor_node = None;
        if let Ok(relative) = cursors.get(ui.surface)
            && let Some(normalized) = relative.normalized
            && normalized.x.abs() <= 0.5
            && normalized.y.abs() <= 0.5
        {
            state.cursor = Some(Vec2::new(
                (normalized.x + 0.5) * minimap_math::u32_to_f32(state.surface_px.x),
                (normalized.y + 0.5) * minimap_math::u32_to_f32(state.surface_px.y),
            ));
            state.cursor_node = Some(Vec2::new(
                (normalized.x + 0.5) * logical.x,
                (normalized.y + 0.5) * logical.y,
            ));
        }
    }

    // Surface opacity.
    let opacity = settings
        .store()
        .get_f32(SETTING_OPACITY)
        .unwrap_or(DEFAULT_OPACITY);
    if let Ok(mut node) = image_nodes.get_mut(ui.surface) {
        let tint = surface_tint(opacity);
        if node.color != tint {
            node.color = tint;
        }
    }

    // Camera pose → global position and map rotation.
    state.origin = terrain.origin().or(identity.region_handle);
    let origin = origin_global(state.origin);
    if let Ok(camera) = cameras.single() {
        state.camera = global_from_bevy(origin, camera.translation());
        let rotate = settings.store().get_bool(SETTING_ROTATE).unwrap_or(true);
        let at = bevy_to_sl_vec(camera.forward().as_vec3());
        state.heading = minimap_math::rotation_for_camera(at.x, at.y);
        state.view.rotation = if rotate { state.heading } else { 0.0 };
    }

    // The own avatar's position (the marker, rings, distance readouts).
    state.agent = identity
        .agent_id
        .and_then(|agent| avatars.root_entity_of(agent))
        .and_then(|entity| transforms.get(entity).ok())
        .map(|transform| global_from_bevy(origin, transform.translation()));

    // Pan easing: auto-centre (or an explicit re-centre) eases back to zero.
    let auto = settings
        .store()
        .get_bool(SETTING_AUTO_CENTER)
        .unwrap_or(true);
    if (auto || state.centering) && !state.dragging {
        state.pan = minimap_math::auto_center_step(state.pan, time.delta_secs());
        if state.pan == Vec2::ZERO {
            state.centering = false;
        }
    }

    state.view.scale = state.scale;
    state.view.pan = state.pan;
    state.view.size = Vec2::new(
        minimap_math::u32_to_f32(state.surface_px.x),
        minimap_math::u32_to_f32(state.surface_px.y),
    );

    state.object_elapsed += time.delta_secs();
    state.terrain_elapsed += time.delta_secs();
}

/// The surface's opacity when `MiniMapOpacity` is unset.
const DEFAULT_OPACITY: f32 = 0.66;

/// The surface image tint for a `MiniMapOpacity` value: white, at that alpha
/// (floored so the map never vanishes entirely).
const fn surface_tint(opacity: f32) -> Color {
    Color::srgba(1.0, 1.0, 1.0, opacity.clamp(0.05, 1.0))
}

/// A laid-out node dimension as a surface pixel count, capped.
fn surface_dimension(value: f32) -> u32 {
    let clamped = value.clamp(0.0, 4096.0);
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to [0, 4096] just above"
    )]
    let out = (clamped.round() as u32).min(MAX_SURFACE_PX);
    out
}

// ---------------------------------------------------------------------------
// Layer regeneration.
// ---------------------------------------------------------------------------

/// The reference's object-layer refresh period, in seconds.
const OBJECT_LAYER_PERIOD: f32 = 0.5;

/// The parcel layer regenerates when the map centre moves more than this many
/// metres (squared test, the reference's 3 m).
const PARCEL_MOVE_METRES: f64 = 3.0;

/// One object's contribution to the object layer, snapshotted on the main
/// thread so the disc-plotting loop runs on the background compute pool.
struct ObjectSample {
    /// East offset from the layer capture centre, in metres.
    rel_east: f32,
    /// North offset from the layer capture centre, in metres.
    rel_north: f32,
    /// The object's altitude, in metres (for the above / below-water colour).
    up: f32,
    /// The object's combined `PrimFlags` (own bits OR-ed with the root's).
    flags: u32,
    /// The object's scale, in metres.
    scale: [f32; 3],
    /// The water height at the object, in metres.
    water_height: f32,
}

/// Everything the object-layer rasteriser needs, moved into the background task.
struct ObjectLayerInput {
    /// The raster side, in texels.
    raster_size: u32,
    /// The layer texels per metre.
    tpm: f32,
    /// The accent toggles (physical / scripted / temp-on-rez / phantom).
    accents: ObjectAccents,
    /// The largest radius (metres) an object draws with.
    max_radius: f32,
    /// The objects that passed the on-map / vertical-cull filter.
    objects: Vec<ObjectSample>,
}

/// Rasterise the object layer from its snapshot — the O(objects) disc-plotting
/// loop, run on the background compute pool so it never blocks the frame.
fn build_object_layer(input: &ObjectLayerInput) -> LayerRaster {
    let mut raster = LayerRaster::new(input.raster_size);
    for object in &input.objects {
        let color = minimap_math::object_map_color(
            object.flags,
            object.up >= object.water_height,
            input.accents,
        );
        let radius = minimap_math::object_map_radius(
            object.scale,
            object.flags,
            input.accents,
            input.max_radius,
        );
        minimap_math::render_object_point(
            &mut raster,
            input.tpm,
            object.rel_east,
            object.rel_north,
            color,
            radius,
        );
    }
    raster
}

/// One region's parcel overlay, snapshotted for the background rasteriser.
struct ParcelRegionSample {
    /// The region's south-west corner east offset from the capture centre (m).
    origin_east: f32,
    /// The region's south-west corner north offset from the capture centre (m).
    origin_north: f32,
    /// The region's decoded overlay grid, when its circuit delivered one.
    grid: Option<ParcelOverlayGrid>,
}

/// Everything the parcel-layer rasteriser needs, moved into the background task.
struct ParcelLayerInput {
    /// The raster side, in texels.
    raster_size: u32,
    /// The layer texels per metre.
    tpm: f32,
    /// Whether for-sale / auction parcels are filled.
    show_sale: bool,
    /// The regions to draw.
    regions: Vec<ParcelRegionSample>,
}

/// Rasterise the parcel layer from its snapshot, on the background compute pool.
fn build_parcel_layer(input: &ParcelLayerInput) -> LayerRaster {
    let mut raster = LayerRaster::new(input.raster_size);
    for region in &input.regions {
        let grid = region.grid.as_ref();
        let cell = |row: usize, col: usize| -> Option<ParcelCell> {
            let cell = grid?.cell(row, col)?;
            let fill = match cell.ownership {
                ParcelOwnership::ForSale => Some(minimap_math::ParcelFill::ForSale),
                ParcelOwnership::Auction => Some(minimap_math::ParcelFill::Auction),
                _other => None,
            };
            Some(ParcelCell {
                fill,
                west_line: cell.west_line,
                south_line: cell.south_line,
            })
        };
        let grids_per_edge = grid.map_or(0, ParcelOverlayGrid::grids_per_edge);
        minimap_math::render_parcel_region(
            &mut raster,
            &minimap_math::ParcelRegionSpec {
                texels_per_metre: input.tpm,
                origin_east: region.origin_east,
                origin_north: region.origin_north,
                region_width: minimap_math::REGION_WIDTH_METRES,
                line_color: COLOR_PARCEL_LINE,
                show_for_sale: input.show_sale,
                // A region without a decoded overlay (a neighbour) draws its
                // full outline, since no edge cells supply its south / west
                // lines.
                full_border: grid.is_none(),
                grids_per_edge,
            },
            &cell,
        );
    }
    raster
}

/// One region's terrain inputs, snapshotted for the background rasteriser.
struct TerrainRegionSample {
    /// The region handle (the backdrop map key).
    handle: RegionHandle,
    /// The region's decoded land patches.
    patches: Vec<TerrainPatch>,
    /// The region's terrain composition, once its handshake was seen.
    composition: Option<TerrainComposition>,
    /// The region's water height, in metres.
    water_height: f32,
}

/// Rasterise every region's terrain backdrop from its snapshot, on the
/// background compute pool.
fn build_terrain_maps(regions: &[TerrainRegionSample]) -> HashMap<RegionHandle, LayerRaster> {
    let mut maps = HashMap::new();
    for region in regions {
        maps.insert(
            region.handle,
            build_terrain_map(
                &region.patches,
                region.composition.as_ref(),
                region.water_height,
            ),
        );
    }
    maps
}

/// Regenerate the cached content layers on their own triggers, off the frame
/// thread: the object raster on a 0.5 s timer (or dirty), the parcel raster on
/// overlay change / centre movement, the terrain backdrops on terrain revision
/// change. Each layer's heavy rasterisation runs on the background compute pool
/// (mirroring [`composite_minimap`]): this system snapshots the layer's inputs
/// into owned `Send` data, spawns one task, and publishes the finished `Arc`
/// (bumping [`last_stamp`](MinimapState::last_stamp) to force a recomposite)
/// when it lands. Only one task per layer is ever in flight — a change that
/// arrives while it runs coalesces into the next spawn.
fn regen_minimap_layers(
    ui: Option<Res<MinimapUi>>,
    mut state: ResMut<MinimapState>,
    settings: Res<ViewerSettings>,
    sources: LayerSources,
    panels: Query<&UiPanelShown>,
) {
    let LayerSources {
        objects,
        transforms,
        infos,
        overlay,
        regions,
        terrain,
        water,
    } = sources;
    let Some(ui) = ui else {
        return;
    };
    if overlay.is_changed() {
        state.parcel_dirty = true;
    }
    // Accumulate a real object change (rez / move / removal) across frames, so
    // the stationary throttle never skips a rebuild for one that landed between
    // timer fires. `ObjectState` is only marked changed when an object event is
    // actually applied, so a truly idle scene leaves this clear.
    if objects.is_changed() {
        state.objects_dirty_pending = true;
    }

    // Publish any layer whose background rasterisation finished, promoting its
    // capture geometry together with the raster so the compositor always samples
    // a raster against the centre / tpm it was built for.
    let object_ready = state
        .object_task
        .as_mut()
        .and_then(|task| block_on(poll_once(task)));
    if let Some(raster) = object_ready {
        state.object_task = None;
        state.object_layer = Arc::new(raster);
        state.object_center = state.object_pending_center;
        state.object_tpm = state.object_pending_tpm;
        state.last_stamp = None;
    }
    let parcel_ready = state
        .parcel_task
        .as_mut()
        .and_then(|task| block_on(poll_once(task)));
    if let Some(raster) = parcel_ready {
        state.parcel_task = None;
        state.parcel_layer = Arc::new(raster);
        state.parcel_center = state.parcel_pending_center;
        state.parcel_tpm = state.parcel_pending_tpm;
        state.last_stamp = None;
    }
    let terrain_ready = state
        .terrain_task
        .as_mut()
        .and_then(|task| block_on(poll_once(task)));
    if let Some(maps) = terrain_ready {
        state.terrain_task = None;
        state.terrain_maps = Arc::new(maps);
        state.last_stamp = None;
    }

    if !panels.get(ui.root).is_ok_and(|shown| shown.0) {
        return;
    }
    let store = settings.store();

    // The shared layer raster geometry.
    let raster_size = minimap_math::layer_raster_size(state.view.size);
    let tpm = minimap_math::layer_texels_per_metre(raster_size, state.view.size, state.view.scale);

    // Terrain backdrops: spawn a rebuild (throttled) when the terrain data moved
    // on and none is already in flight. Already data-gated, so an idle scene
    // never re-rasterises it.
    if state.terrain_task.is_none()
        && state.terrain_revision != Some(terrain.map_revision())
        && state.terrain_elapsed >= 0.5
    {
        state.terrain_elapsed = 0.0;
        state.terrain_revision = Some(terrain.map_revision());
        let mut samples: Vec<TerrainRegionSample> = Vec::new();
        for (region, _current) in &regions {
            let handle = region.handle;
            samples.push(TerrainRegionSample {
                handle,
                patches: terrain.land_patches_of(handle).cloned().collect(),
                composition: terrain.composition_of(handle).copied(),
                water_height: water
                    .as_deref()
                    .and_then(|water| water.height_of(handle))
                    .unwrap_or(DEFAULT_WATER_HEIGHT),
            });
        }
        let task = AsyncComputeTaskPool::get().spawn(async move { build_terrain_maps(&samples) });
        state.terrain_task = Some(task);
    }

    // Object layer: a 0.5 s timer (or an explicit dirty), gated by the
    // stationary throttle and coalesced to one task in flight.
    let show_objects = store.get_bool(SETTING_OBJECTS).unwrap_or(true);
    if show_objects
        && state.object_task.is_none()
        && (state.object_dirty || state.object_elapsed >= OBJECT_LAYER_PERIOD)
    {
        let pose = ObjectPose {
            camera: state.camera,
            heading: state.heading,
            agent: state.agent,
            regions: regions.iter().count(),
        };
        // Skip only when nothing that changes the raster moved: no explicit
        // dirty, no real object change, and an unchanged view pose. A real move,
        // a new neighbour region, or a rez all keep `stationary` false and force
        // the rebuild — so currentness is never traded away, only idle churn.
        let stationary = !state.object_dirty
            && !state.objects_dirty_pending
            && state
                .object_pose
                .as_ref()
                .is_some_and(|prev| pose.is_stationary_from(prev));
        if !stationary {
            let accents = ObjectAccents {
                physical: store.get_bool(SETTING_PHYSICAL).unwrap_or(false),
                scripted: store.get_bool(SETTING_SCRIPTED).unwrap_or(false),
                temp_on_rez: store.get_bool(SETTING_TEMP_ON_REZ).unwrap_or(false),
                phantom_alpha: phantom_alpha(store.get_u32(SETTING_PHANTOM_OPACITY).unwrap_or(100)),
            };
            let max_radius = store.get_f32(SETTING_PRIM_MAX_RADIUS).unwrap_or(16.0);
            let max_vert = store.get_f32(SETTING_PRIM_MAX_VERT).unwrap_or(256.0);
            let center = (state.camera.0, state.camera.1);
            let origin = origin_global(state.origin);
            let agent_z = state.agent.map_or(state.camera.2, |agent| agent.2);
            // Snapshot the surviving objects on the main thread (cheap: a
            // transform read plus the on-map / vertical-cull filter), leaving
            // the disc-plotting loop — the 66 ms spike — to the background task.
            let mut samples: Vec<ObjectSample> = Vec::new();
            for (entity, flags) in objects.minimap_objects() {
                let Ok(transform) = transforms.get(entity) else {
                    continue;
                };
                let scale = infos
                    .get(entity)
                    .map_or([1.0, 1.0, 1.0], ObjectDebugInfo::scale);
                if !minimap_math::object_on_map(flags, scale, accents) {
                    continue;
                }
                let (east, north, up) = global_from_bevy(origin, transform.translation());
                if max_vert > 0.0 && (up - agent_z).abs() > max_vert {
                    continue;
                }
                samples.push(ObjectSample {
                    rel_east: narrow(east - center.0),
                    rel_north: narrow(north - center.1),
                    up,
                    flags,
                    scale,
                    water_height: region_water_height(water.as_deref(), east, north),
                });
            }
            let input = ObjectLayerInput {
                raster_size,
                tpm,
                accents,
                max_radius,
                objects: samples,
            };
            let task = AsyncComputeTaskPool::get().spawn(async move { build_object_layer(&input) });
            state.object_task = Some(task);
            state.object_pending_center = center;
            state.object_pending_tpm = tpm;
            state.object_dirty = false;
            state.object_elapsed = 0.0;
            state.objects_dirty_pending = false;
            state.object_pose = Some(pose);
        }
    }

    // Parcel layer: an explicit dirty or the centre moved > 3 m — already the
    // stationary gate (a still map never moves the centre), coalesced to one
    // task in flight.
    let show_lines = store.get_bool(SETTING_PROPERTY_LINES).unwrap_or(true);
    let centre_moved = {
        let de = state.camera.0 - state.parcel_center.0;
        let dn = state.camera.1 - state.parcel_center.1;
        de * de + dn * dn > PARCEL_MOVE_METRES * PARCEL_MOVE_METRES
    };
    if show_lines && state.parcel_task.is_none() && (state.parcel_dirty || centre_moved) {
        state.parcel_dirty = false;
        let center = (state.camera.0, state.camera.1);
        let show_sale = store.get_bool(SETTING_FOR_SALE).unwrap_or(true);
        let mut samples: Vec<ParcelRegionSample> = Vec::new();
        for (region, _current) in &regions {
            let (region_east, region_north) = region.handle.global_coordinates();
            samples.push(ParcelRegionSample {
                origin_east: narrow(f64::from(region_east) - center.0),
                origin_north: narrow(f64::from(region_north) - center.1),
                // Each region's own decoded overlay (current region always;
                // neighbours once their child circuit delivered one — Second
                // Life pushes them on child establishment, OpenSim on parcel
                // changes).
                grid: overlay.grid_of(region.handle).cloned(),
            });
        }
        let input = ParcelLayerInput {
            raster_size,
            tpm,
            show_sale,
            regions: samples,
        };
        let task = AsyncComputeTaskPool::get().spawn(async move { build_parcel_layer(&input) });
        state.parcel_task = Some(task);
        state.parcel_pending_center = center;
        state.parcel_pending_tpm = tpm;
    }
}

/// The phantom accent alpha from its percent setting.
fn phantom_alpha(percent: u32) -> u8 {
    let clamped = percent.min(100);
    u8::try_from(clamped.saturating_mul(255).wrapping_div(100)).unwrap_or(255)
}

/// The water height at a global position, from the containing region's
/// handshake ([`DEFAULT_WATER_HEIGHT`], the grid default, when unknown — which
/// includes a host running without the water surface at all).
fn region_water_height(water: Option<&WaterState>, east: f64, north: f64) -> f32 {
    region_handle_at(east, north)
        .zip(water)
        .and_then(|(handle, water)| water.height_of(handle))
        .unwrap_or(DEFAULT_WATER_HEIGHT)
}

/// Build one region's shaded terrain backdrop: 256×256 texels (one per metre,
/// bottom-up rows), coloured from the decoded height patches and splat
/// weights, hill-shaded, and tinted toward water below the water height.
/// Cells with no decoded patch stay transparent. Takes an owned snapshot
/// (patches / composition / water height) so it can run on the background pool.
fn build_terrain_map(
    patches: &[TerrainPatch],
    composition: Option<&TerrainComposition>,
    water_height: f32,
) -> LayerRaster {
    /// The backdrop side, in texels (one per metre of a classic region).
    const SIDE: usize = 256;
    let mut heights = vec![f32::NAN; SIDE * SIDE];
    for patch in patches {
        let size = usize::try_from(patch.size).unwrap_or(16);
        let base_x = usize::try_from(patch.patch_x)
            .unwrap_or(0)
            .saturating_mul(size);
        let base_y = usize::try_from(patch.patch_y)
            .unwrap_or(0)
            .saturating_mul(size);
        for sy in 0..size {
            for sx in 0..size {
                let x = base_x.saturating_add(sx);
                let y = base_y.saturating_add(sy);
                if x >= SIDE || y >= SIDE {
                    continue;
                }
                let value = patch
                    .value(
                        u32::try_from(sx).unwrap_or(0),
                        u32::try_from(sy).unwrap_or(0),
                    )
                    .unwrap_or(f32::NAN);
                if let Some(slot) = heights.get_mut(y.saturating_mul(SIDE).saturating_add(x)) {
                    *slot = value;
                }
            }
        }
    }
    let mut raster = LayerRaster::new(256);
    let height_at = |x: usize, y: usize| -> f32 {
        heights
            .get(
                y.min(SIDE - 1)
                    .saturating_mul(SIDE)
                    .saturating_add(x.min(SIDE - 1)),
            )
            .copied()
            .unwrap_or(f32::NAN)
    };
    for y in 0..SIDE {
        for x in 0..SIDE {
            let height = height_at(x, y);
            if !height.is_finite() {
                continue;
            }
            let east = height_at(x.saturating_add(1), y);
            let north = height_at(x, y.saturating_add(1));
            let gradient_east = if east.is_finite() { east - height } else { 0.0 };
            let gradient_north = if north.is_finite() {
                north - height
            } else {
                0.0
            };
            let x_f = minimap_math::u32_to_f32(u32::try_from(x).unwrap_or(0));
            let y_f = minimap_math::u32_to_f32(u32::try_from(y).unwrap_or(0));
            let weights = composition.map_or([0.25, 0.25, 0.25, 0.25], |composition| {
                composition.blend_weights(x_f, y_f, height)
            });
            let color = minimap_math::terrain_texel_color(
                height,
                weights,
                gradient_east,
                gradient_north,
                water_height,
            );
            raster.put(
                i32::try_from(x).unwrap_or(0),
                i32::try_from(y).unwrap_or(0),
                color,
            );
        }
    }
    raster
}

// ---------------------------------------------------------------------------
// Compositing.
// ---------------------------------------------------------------------------

/// The background colour where no region terrain is known (the void).
const VOID_COLOR: Rgba = [24, 28, 34, 255];

/// The neighbouring-region tint (the current region draws untinted).
const NEIGHBOUR_TINT: f32 = 0.8;

/// One avatar dot resolved to everything the background render needs — its
/// surface position, colour, and altitude glyph — so the pixel loop never
/// touches the ECS ([`AvatarState`], [`FriendsModel`], …).
struct ResolvedDot {
    /// Surface position, in image pixels.
    view: Vec2,
    /// The dot colour (mark / Linden / friend / default).
    color: Rgba,
    /// The above / level / below / unknown altitude glyph.
    glyph: minimap_math::HeightGlyph,
}

/// A self-contained snapshot of everything one minimap composite draws,
/// gathered from the ECS on the main thread and moved into the background task.
///
/// The layer rasters are `Arc`-shared, so building this is a handful of
/// refcount bumps plus the (small) resolved-dot list — cheap enough to do every
/// time the composite stamp changes, which is what keeps the heavy pixel loop
/// (up to 512×512) off the frame's critical path.
struct CompositeJob {
    /// The output image size, in pixels.
    surface_px: UVec2,
    /// This frame's world↔surface transform.
    view: MapView,
    /// The camera's global position (metres east / north).
    camera: (f64, f64),
    /// Per-region terrain backdrops.
    terrain_maps: Arc<HashMap<RegionHandle, LayerRaster>>,
    /// The region the avatar is in (drawn untinted; neighbours are tinted).
    current_region: Option<RegionHandle>,
    /// The object layer raster and its capture geometry.
    object_layer: Arc<LayerRaster>,
    /// The object layer's capture centre (global metres east / north).
    object_center: (f64, f64),
    /// The object layer's texels per metre at capture.
    object_tpm: f32,
    /// The parcel layer raster and its capture geometry.
    parcel_layer: Arc<LayerRaster>,
    /// The parcel layer's capture centre (global metres east / north).
    parcel_center: (f64, f64),
    /// The parcel layer's texels per metre at capture.
    parcel_tpm: f32,
    /// Whether the object layer is composited.
    show_objects: bool,
    /// Whether the parcel-line layer is composited.
    show_lines: bool,
    /// The frustum wedge apex (surface pixels).
    wedge_centre: Vec2,
    /// The wedge length in pixels.
    wedge_radius: f32,
    /// The wedge bearing in radians (0 with rotate-on; `-heading` north-up).
    wedge_direction: f32,
    /// The wedge half-angle (horizontal FOV) in radians.
    fov_width: f32,
    /// The own-avatar surface position, once known (self marker + chat rings).
    self_view: Option<Vec2>,
    /// The enabled chat rings as `(radius_px, colour)`, drawn at `self_view`.
    chat_rings: Vec<(f32, Rgba)>,
    /// The cursor pick circle as `(centre, radius_px)`, when the cursor is over
    /// the surface.
    cursor_ring: Option<(Vec2, f32)>,
    /// The avatar-dot radius in pixels.
    dot_radius: f32,
    /// The avatar dots.
    dots: Vec<ResolvedDot>,
    /// The tracking beacon surface position, when tracking.
    tracking_view: Option<Vec2>,
    /// The resolved palette, for the two marks whose colour is not already
    /// baked into a [`ResolvedDot`]: the self marker and the beacon.
    palette: DotPalette,
}

/// Gather the composite inputs on the main thread and, when they changed since
/// the last *applied* frame, spawn the pixel work on the background compute
/// pool. Only one render runs at a time: while it is in flight this returns
/// early, so changes coalesce into the next spawn. The finished pixels are
/// uploaded by [`apply_minimap_surface`].
///
/// This is deliberately split from the render so the heavy loop never holds
/// [`Assets<Image>`] (which almost every other viewer system also touches) —
/// holding it across the loop serialised the whole frame and stalled the main
/// thread for the render's full duration.
fn composite_minimap(
    ui: Option<Res<MinimapUi>>,
    mut state: ResMut<MinimapState>,
    settings: Res<ViewerSettings>,
    dots: DotFacts,
    transforms: Query<&GlobalTransform>,
    cameras: Query<&Projection, With<ViewerCamera>>,
    panels: Query<&UiPanelShown>,
) {
    let DotFacts {
        identity,
        avatars,
        friends,
        mutes,
        marks,
        tracking,
        ranges,
        regions,
        rlv,
    } = dots;
    let own_id = identity.agent_id.map(|own| own.uuid()).unwrap_or_default();
    let name_shown = |agent: AgentKey| {
        rlv.as_deref()
            .is_none_or(|rules| rules.can_show_name(agent.uuid(), own_id))
    };
    // The dot colours depend on the rules, which the stamp does not hold.
    if rlv.as_ref().is_some_and(DetectChanges::is_changed) {
        state.last_stamp = None;
    }
    let Some(ui) = ui else {
        return;
    };
    if !panels.get(ui.root).is_ok_and(|shown| shown.0) {
        return;
    }
    let store = settings.store();
    let show_objects = store.get_bool(SETTING_OBJECTS).unwrap_or(true);
    let show_lines = store.get_bool(SETTING_PROPERTY_LINES).unwrap_or(true);
    let rings_on = store.get_bool(SETTING_CHAT_RING).unwrap_or(false);
    let origin = origin_global(state.origin);

    // Gather this frame's dots first — they are part of the change stamp.
    let mut dots: Vec<DotInfo> = Vec::new();
    let mut altitudes: Vec<f32> = Vec::new();
    let own = identity.agent_id;
    for avatar in avatars.map_avatars() {
        if Some(avatar.agent) == own {
            continue;
        }
        let Ok(transform) = transforms.get(avatar.anchor) else {
            continue;
        };
        let (east, north, up) = global_from_bevy(origin, transform.translation());
        let view = state.view.view_from_rel(
            narrow(east - state.camera.0),
            narrow(north - state.camera.1),
        );
        let altitude_unknown = avatar
            .coarse_z
            .is_some_and(minimap_math::coarse_altitude_unknown);
        let distance = state
            .agent
            .map_or(0.0, |(agent_east, agent_north, agent_up)| {
                let de = narrow(east - agent_east);
                let dn = narrow(north - agent_north);
                let du = up - agent_up;
                (de * de + dn * dn + du * du).sqrt()
            });
        dots.push(DotInfo {
            agent: avatar.agent,
            view,
            distance,
            altitude_unknown,
        });
        altitudes.push(up - state.camera.2);
    }

    let palette = DotPalette::from_settings(Some(&settings));

    let stamp = CompositeStamp {
        camera: (
            quantise(state.camera.0, 16.0),
            quantise(state.camera.1, 16.0),
        ),
        rotation: minimap_math::round_i32(state.view.rotation * 1000.0),
        pan: (
            minimap_math::round_i32(state.pan.x * 4.0),
            minimap_math::round_i32(state.pan.y * 4.0),
        ),
        scale: minimap_math::round_i32(state.scale * 16.0),
        size: state.surface_px,
        cursor: state.cursor.map(|cursor| {
            (
                minimap_math::round_i32(cursor.x),
                minimap_math::round_i32(cursor.y),
            )
        }),
        layers: (
            state.terrain_revision.unwrap_or(0),
            state.object_layer.size,
            state.parcel_layer.size,
            (
                quantise(state.object_center.0, 16.0),
                quantise(state.object_center.1, 16.0),
            ),
            (
                quantise(state.parcel_center.0, 16.0),
                quantise(state.parcel_center.1, 16.0),
            ),
        ),
        dots: dots
            .iter()
            .map(|dot| {
                (
                    dot.agent,
                    minimap_math::round_i32(dot.view.x),
                    minimap_math::round_i32(dot.view.y),
                )
            })
            .collect(),
        tracking: tracking.target.map(|target| match target {
            TrackTarget::Location { east, north, .. } => {
                (quantise(east, 4.0), quantise(north, 4.0), 0)
            }
            TrackTarget::Avatar(agent) => (0, 0, agent.uuid().as_u128()),
        }),
        toggles: (show_objects, show_lines, rings_on),
        marks: marks.revision(),
        classifications: (
            friends.as_deref().map_or(0, FriendsModel::revision),
            mutes.as_deref().map_or(0, MuteModel::revision),
        ),
        palette,
    };

    // Keep the hit-test dots current every frame regardless of the render path.
    // Coalesce: never queue a second render while one is in flight, and skip
    // when nothing changed since the last applied frame.
    if state.pending.is_some() || state.last_stamp.as_ref() == Some(&stamp) {
        state.dots = dots;
        return;
    }

    // Resolve every ECS-derived overlay input into plain data for the task.
    let ppm = state.view.pixels_per_metre();
    let dot_radius = minimap_math::dot_radius(ppm);
    let current_region = regions
        .iter()
        .find_map(|(region, current)| current.map(|_| region.handle));

    let centre = state.view.view_from_rel(0.0, 0.0);
    let rotate_on = state.view.rotation.abs() > f32::EPSILON;
    let wedge_direction = if rotate_on { 0.0 } else { -state.heading };
    let (fov_width, far_clip) =
        cameras
            .single()
            .map_or((1.3, 4096.0), |projection| match projection {
                Projection::Perspective(perspective) => {
                    (perspective.fov * perspective.aspect_ratio, perspective.far)
                }
                Projection::Orthographic(_) | Projection::Custom(_) => (1.3, 4096.0),
            });
    let side = state.surface_px.x.max(state.surface_px.y);
    let wedge_radius = (far_clip * ppm).min(minimap_math::u32_to_f32(side) * 1.5);

    let self_view = state.agent.map(|(east, north, _up)| {
        state.view.view_from_rel(
            narrow(east - state.camera.0),
            narrow(north - state.camera.1),
        )
    });

    let mut chat_rings: Vec<(f32, Rgba)> = Vec::new();
    if rings_on && self_view.is_some() {
        for (enabled_setting, range, color) in [
            (SETTING_WHISPER_RING, ranges.whisper, COLOR_WHISPER_RING),
            (SETTING_SAY_RING, ranges.say, COLOR_CHAT_RING),
            (SETTING_SHOUT_RING, ranges.shout, COLOR_SHOUT_RING),
        ] {
            if store.get_bool(enabled_setting).unwrap_or(true) {
                chat_rings.push((range * ppm, color));
            }
        }
    }

    let cursor_ring = state.cursor.map(|cursor| {
        let pick_scale = store.get_f32(SETTING_PICK_SCALE).unwrap_or(3.0);
        (cursor, dot_radius * pick_scale)
    });

    let resolved_dots: Vec<ResolvedDot> = dots
        .iter()
        .zip(altitudes.iter())
        .map(|(dot, altitude)| ResolvedDot {
            view: dot.view,
            // `LLNetMap::draw`: a hidden resident's dot is the plain colour.
            color: if name_shown(dot.agent) {
                avatar_color(
                    dot.agent,
                    friends.as_deref(),
                    mutes.as_deref(),
                    &avatars,
                    &marks,
                    &palette,
                )
            } else {
                palette.base
            },
            glyph: minimap_math::height_glyph(*altitude, dot.altitude_unknown, state.camera.2),
        })
        .collect();

    let tracking_view = tracking.target.and_then(|target| match target {
        TrackTarget::Location { east, north, .. } => Some(state.view.view_from_rel(
            narrow(east - state.camera.0),
            narrow(north - state.camera.1),
        )),
        TrackTarget::Avatar(agent) => avatars
            .root_entity_of(agent)
            .and_then(|entity| transforms.get(entity).ok())
            .map(|transform| {
                let (east, north, _up) = global_from_bevy(origin, transform.translation());
                state.view.view_from_rel(
                    narrow(east - state.camera.0),
                    narrow(north - state.camera.1),
                )
            }),
    });

    let job = CompositeJob {
        surface_px: state.surface_px,
        view: state.view,
        camera: (state.camera.0, state.camera.1),
        terrain_maps: Arc::clone(&state.terrain_maps),
        current_region,
        object_layer: Arc::clone(&state.object_layer),
        object_center: state.object_center,
        object_tpm: state.object_tpm,
        parcel_layer: Arc::clone(&state.parcel_layer),
        parcel_center: state.parcel_center,
        parcel_tpm: state.parcel_tpm,
        show_objects,
        show_lines,
        wedge_centre: centre,
        wedge_radius,
        wedge_direction,
        fov_width,
        self_view,
        chat_rings,
        cursor_ring,
        dot_radius,
        dots: resolved_dots,
        tracking_view,
        palette,
    };

    state.dots = dots;
    let task = AsyncComputeTaskPool::get().spawn(async move { render_minimap_surface(&job) });
    state.pending = Some(task);
    state.pending_stamp = Some(stamp);
}

/// The heavy pixel work, run on the background compute pool: terrain backdrop,
/// object and parcel layers, frustum wedge, chat rings, pick-radius circle,
/// avatar dots, self marker, and the tracking beacon. Pure — it reads only its
/// snapshot [`CompositeJob`], so it touches no ECS state or `Assets<Image>`.
fn render_minimap_surface(job: &CompositeJob) -> Vec<u8> {
    let width = job.surface_px.x;
    let height = job.surface_px.y;
    let mut data = vec![
        0u8;
        usize::try_from(width)
            .unwrap_or(0)
            .saturating_mul(usize::try_from(height).unwrap_or(0))
            .saturating_mul(4)
    ];

    // The inverse transform, incrementally: rel(x, y) = rel00 + x·dx + y·dy.
    let (rel00_e, rel00_n) = job.view.rel_from_view(Vec2::new(0.5, 0.5));
    let (rel10_e, rel10_n) = job.view.rel_from_view(Vec2::new(1.5, 0.5));
    let (rel01_e, rel01_n) = job.view.rel_from_view(Vec2::new(0.5, 1.5));
    let (dx_e, dx_n) = (rel10_e - rel00_e, rel10_n - rel00_n);
    let (dy_e, dy_n) = (rel01_e - rel00_e, rel01_n - rel00_n);

    let region_width = f64::from(minimap_math::REGION_WIDTH_METRES);

    let mut offset = 0usize;
    let mut row_e = rel00_e;
    let mut row_n = rel00_n;
    for _y in 0..height {
        let mut rel_e = row_e;
        let mut rel_n = row_n;
        for _x in 0..width {
            let global_e = job.camera.0 + f64::from(rel_e);
            let global_n = job.camera.1 + f64::from(rel_n);
            let mut pixel = VOID_COLOR;
            if global_e >= 0.0 && global_n >= 0.0 {
                let region_e = (global_e / region_width).floor() * region_width;
                let region_n = (global_n / region_width).floor() * region_width;
                if let Some(handle) = region_handle_at(global_e, global_n)
                    && let Some(map) = job.terrain_maps.get(&handle)
                {
                    let local_x = minimap_math::round_i32(narrow(global_e - region_e) - 0.5);
                    let local_y = minimap_math::round_i32(narrow(global_n - region_n) - 0.5);
                    let texel = map.get(local_x, local_y);
                    if texel[3] > 0 {
                        pixel = if Some(handle) == job.current_region {
                            texel
                        } else {
                            region_tint(texel, NEIGHBOUR_TINT)
                        };
                    }
                }
            }
            if job.show_objects && job.object_layer.size > 0 {
                let sample = sample_layer(
                    &job.object_layer,
                    job.object_tpm,
                    job.object_center,
                    global_e,
                    global_n,
                );
                pixel = minimap_math::blend_over(pixel, sample);
            }
            if job.show_lines && job.parcel_layer.size > 0 {
                let sample = sample_layer(
                    &job.parcel_layer,
                    job.parcel_tpm,
                    job.parcel_center,
                    global_e,
                    global_n,
                );
                pixel = minimap_math::blend_over(pixel, sample);
            }
            if let Some(slot) = data.get_mut(offset..offset.saturating_add(4)) {
                slot.copy_from_slice(&pixel);
            }
            offset = offset.saturating_add(4);
            rel_e += dx_e;
            rel_n += dx_n;
        }
        row_e += dy_e;
        row_n += dy_n;
    }

    let mut surface = Surface {
        width,
        height,
        data: &mut data,
    };

    // Camera frustum wedge, from the (pan-adjusted) camera point.
    minimap_math::draw_wedge(
        &mut surface,
        job.wedge_centre.x,
        job.wedge_centre.y,
        job.wedge_radius,
        job.wedge_direction,
        job.fov_width,
        COLOR_FRUSTUM,
    );

    // Chat rings around the self marker.
    if let Some(self_view) = job.self_view {
        for &(radius, color) in &job.chat_rings {
            minimap_math::draw_ring(&mut surface, self_view.x, self_view.y, radius, 2.0, color);
        }
    }

    // Pick-radius circle at the cursor.
    if let Some((cursor, radius)) = job.cursor_ring {
        minimap_math::draw_ring(
            &mut surface,
            cursor.x,
            cursor.y,
            radius,
            1.5,
            [255, 255, 255, 40],
        );
    }

    // Avatar dots.
    for dot in &job.dots {
        minimap_math::draw_avatar_glyph(
            &mut surface,
            dot.view.x,
            dot.view.y,
            job.dot_radius,
            dot.glyph,
            dot.color,
        );
    }

    // The tracking beacon.
    if let Some(position) = job.tracking_view {
        minimap_math::draw_tracking(&mut surface, position, job.palette.track);
    }

    // The self marker: a yellow dot with a white outline, at the avatar.
    if let Some(self_view) = job.self_view {
        minimap_math::draw_ring(
            &mut surface,
            self_view.x,
            self_view.y,
            job.dot_radius + 1.0,
            1.5,
            [255, 255, 255, 230],
        );
        minimap_math::draw_disc(
            &mut surface,
            self_view.x,
            self_view.y,
            job.dot_radius,
            job.palette.own,
        );
    }

    data
}

/// Upload a finished background composite into the minimap image and promote
/// its stamp. Cheap: it takes [`Assets<Image>`] only for the O(1) buffer move,
/// never across the render, so it never stalls the frame.
fn apply_minimap_surface(
    ui: Option<Res<MinimapUi>>,
    mut state: ResMut<MinimapState>,
    mut images: ResMut<Assets<Image>>,
) {
    let Some(ui) = ui else {
        return;
    };
    let ready = if let Some(task) = state.pending.as_mut() {
        block_on(poll_once(task))
    } else {
        return;
    };
    let Some(data) = ready else {
        return;
    };
    state.pending = None;
    let stamp = state.pending_stamp.take();
    if let Some(mut image) = images.get_mut(ui.image.id()) {
        // The image can be resized (`drive_minimap_view` replaces it with a
        // fresh `blank_surface`) between a render being spawned and finishing,
        // leaving this buffer sized for the *old* surface. Writing it would
        // desync the pixel data from the texture descriptor and make wgpu read
        // past the buffer, so only upload when the sizes still match; otherwise
        // drop the stale render and let `composite_minimap` redraw at the new
        // size (its stamp differs, so it re-spawns next frame).
        let expected = image.data.as_ref().map_or(0, Vec::len);
        if data.len() == expected {
            image.data = Some(data);
            state.last_stamp = stamp;
        }
    }
}

/// Quantise a global metre coordinate to `1/step` steps for the stamp.
fn quantise(value: f64, step: f64) -> i64 {
    let scaled = (value * step).clamp(-9.0e15, 9.0e15);
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "clamped to well inside i64 just above"
    )]
    let out = scaled as i64;
    out
}

/// Sample a world-anchored layer raster at a global position.
fn sample_layer(
    layer: &LayerRaster,
    tpm: f32,
    center: (f64, f64),
    global_e: f64,
    global_n: f64,
) -> Rgba {
    let half = minimap_math::u32_to_f32(layer.size) / 2.0;
    let x = minimap_math::round_i32(narrow(global_e - center.0) * tpm + half - 0.5);
    let y = minimap_math::round_i32(narrow(global_n - center.1) * tpm + half - 0.5);
    layer.get(x, y)
}

/// Multiply a colour's RGB by a tint factor (the neighbour-region dim).
fn region_tint(color: Rgba, factor: f32) -> Rgba {
    let scale = |channel: u8| -> u8 {
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a 0..=255 channel scaled by a 0..=1 factor stays in 0..=255"
        )]
        let out = (f32::from(channel) * factor).round().clamp(0.0, 255.0) as u8;
        out
    };
    [scale(color[0]), scale(color[1]), scale(color[2]), color[3]]
}

/// The dot colour for an avatar: a context-menu mark wins, then Linden /
/// friend, then blocked, then Linden classification, then the base colour.
///
/// The order is the reference's `LGGContactSets::colorize`, which tests friend
/// before blocked and blocked before Linden, and applies a context-menu mark
/// last of all (so a mark wins over every classification — here that is the
/// early return). Blocking someone the viewer also classifies as a Linden
/// therefore greys their dot; befriending them keeps it green.
fn avatar_color(
    agent: AgentKey,
    friends: Option<&FriendsModel>,
    mutes: Option<&MuteModel>,
    avatars: &AvatarState,
    marks: &MinimapMarks,
    palette: &DotPalette,
) -> Rgba {
    if let Some(mark) = marks.color_of(agent) {
        return mark;
    }
    if friends.is_some_and(|friends| friends.is_friend(agent)) {
        return palette.friend;
    }
    if mutes.is_some_and(|mutes| mutes.is_muted(agent.uuid())) {
        return palette.muted;
    }
    if let Some(name) = avatars.name_of(agent)
        && name.ends_with(" Linden")
    {
        return palette.linden;
    }
    palette.base
}

// ---------------------------------------------------------------------------
// Compass labels.
// ---------------------------------------------------------------------------

/// Reposition the eight compass labels on the surface edge every frame, and
/// hide the diagonals when the map is small.
fn layout_minimap_compass(
    ui: Option<Res<MinimapUi>>,
    state: Res<MinimapState>,
    computed: Query<&ComputedNode>,
    mut nodes: Query<&mut Node>,
    mut visibilities: Query<&mut Visibility>,
    panels: Query<&UiPanelShown>,
) {
    let Some(ui) = ui else {
        return;
    };
    if !panels.get(ui.root).is_ok_and(|shown| shown.0) {
        return;
    }
    let Ok(surface) = computed.get(ui.surface) else {
        return;
    };
    // Unrounded sizes, both: a node's rounded size depends on where its edges
    // fall on the pixel grid, i.e. on the very position computed from it
    // here, and feeding it back moved every compass letter by a fraction of a
    // pixel on every frame — a re-layout of the minimap sixty times a second
    // with the map standing still.
    let surface_logical = vec2_scale(surface.unrounded_size(), surface.inverse_scale_factor());
    if surface_logical.x < 1.0 || surface_logical.y < 1.0 {
        return;
    }
    for (index, wrapper) in ui.compass.iter().enumerate() {
        let label_logical = computed
            .get(*wrapper)
            .map_or(Vec2::new(12.0, 12.0), |node| {
                vec2_scale(node.unrounded_size(), node.inverse_scale_factor())
            });
        let Some(placement) =
            compass_label_placement(index, surface_logical, label_logical, state.view.rotation)
        else {
            continue;
        };
        let minor = COMPASS_MINOR.get(index).copied().unwrap_or(false);
        // Through `set_if_neq`, as the insets below: a diagonal's visibility
        // changes only when the map is resized across the threshold, and an
        // unconditional write marked all four `Changed` every frame, re-running
        // visibility propagation and UI extraction for them.
        if minor && let Ok(visibility) = visibilities.get_mut(*wrapper) {
            set_shown(visibility, placement.shown);
        }
        if let Ok(mut node) = nodes.get_mut(*wrapper) {
            let left = Val::Px(placement.top_left.x);
            let top = Val::Px(placement.top_left.y);
            // Write through change detection only on a real move: this system
            // runs every frame, but the offsets change only when the map
            // rotates or resizes. An unconditional write would mark `Node`
            // `Changed` every frame, tripping the PostUpdate layout gate
            // (`ui_perf::ui_layout_dirty`) into a full-tree relayout on every
            // frame the minimap is open — the dominant per-frame cost measured
            // while rezzing with the minimap up.
            //
            // "A real move" is at least a tenth of a pixel: the map rotation
            // follows the camera heading, which drifts by sub-pixel amounts on
            // every frame without anyone turning, and each drift written was a
            // re-layout of the minimap for a change nobody could see.
            if moved_visibly(node.left, left) || moved_visibly(node.top, top) {
                node.left = left;
                node.top = top;
            }
        }
    }
}

/// The smallest map-label move, in logical pixels, worth a re-layout.
const LABEL_MOVE_EPSILON: f32 = 0.1;

/// Whether an inset moving from `current` to `wanted` is a move anyone could
/// see: a change of kind, or of more than [`LABEL_MOVE_EPSILON`] pixels.
///
/// The minimap's compass labels and the world map's region labels both gate
/// their per-frame `Node` writes on it.
pub(crate) fn moved_visibly(current: Val, wanted: Val) -> bool {
    match (current, wanted) {
        (Val::Px(from), Val::Px(to)) => (from - to).abs() > LABEL_MOVE_EPSILON,
        (from, to) => from != to,
    }
}

/// Where one compass label sits on the surface.
#[derive(Debug, Clone, Copy)]
struct CompassPlacement {
    /// The label wrapper's top-left corner, in the surface's logical pixels.
    top_left: Vec2,
    /// Whether a diagonal label has room to show (the cardinals always do).
    shown: bool,
}

/// Place compass label `index` (in [`COMPASS_POINTS`] order) of `label` logical
/// size on the edge of a `surface` of that logical size, for a map turned by
/// `rotation` — the labels ride the rotating map. `None` for an index past the
/// eight points.
fn compass_label_placement(
    index: usize,
    surface: Vec2,
    label: Vec2,
    rotation: f32,
) -> Option<CompassPlacement> {
    let (_key, base_angle) = COMPASS_POINTS.get(index)?;
    let half = vec2_scale(surface, 0.5);
    // The label direction is the world direction turned by the map rotation.
    let angle = base_angle + rotation;
    let padding = label.x / 2.0;
    let offset = minimap_math::compass_label_offset(
        angle,
        (half.x - label.x / 2.0 - padding).max(4.0),
        (half.y - label.y / 2.0 - padding).max(4.0),
    );
    Some(CompassPlacement {
        top_left: Vec2::new(
            half.x + offset.x - label.x / 2.0,
            half.y + offset.y - label.y / 2.0,
        ),
        shown: minimap_math::minor_directions_visible(label.y, surface),
    })
}

// ---------------------------------------------------------------------------
// Hover and tooltip.
// ---------------------------------------------------------------------------

/// The closest dot within the pick radius of a cursor, plus every dot inside
/// the radius.
fn dots_near(
    dots: &[DotInfo],
    cursor: Vec2,
    pick_radius: f32,
) -> (Option<AgentKey>, Vec<AgentKey>) {
    let mut closest: Option<(AgentKey, f32)> = None;
    let mut all = Vec::new();
    for dot in dots {
        let distance = dot.view.distance(cursor);
        if distance <= pick_radius {
            all.push(dot.agent);
            if closest.is_none_or(|(_, best)| distance < best) {
                closest = Some((dot.agent, distance));
            }
        }
    }
    (closest.map(|(agent, _)| agent), all)
}

/// Update the hover tooltip: an avatar's name and distance when a dot is
/// under the cursor, otherwise the region (and, with property lines on, the
/// parcel) under the cursor plus the double-click hint.
fn update_minimap_hover(
    ui: Option<Res<MinimapUi>>,
    state: Res<MinimapState>,
    settings: Res<ViewerSettings>,
    translator: Translator,
    lookup: HoverLookup,
    panels: Query<&UiPanelShown>,
    labels: HoverLabels,
) {
    let HoverLookup {
        avatars,
        regions,
        parcels,
        region_handles,
        display,
    } = lookup;
    let HoverLabels {
        mut nodes,
        mut visibilities,
        mut texts,
    } = labels;
    let Some(ui) = ui else {
        return;
    };
    let shown = panels.get(ui.root).is_ok_and(|shown| shown.0);
    let store = settings.store();
    let mut lines: Vec<String> = Vec::new();
    if shown && let (Some(cursor), Some(cursor_node)) = (state.cursor, state.cursor_node) {
        let ppm = state.view.pixels_per_metre();
        let pick_scale = store.get_f32(SETTING_PICK_SCALE).unwrap_or(3.0);
        let pick_radius = minimap_math::dot_radius(ppm) * pick_scale;
        let (closest, _all) = dots_near(&state.dots, cursor, pick_radius);
        if let Some(agent) = closest {
            let name = avatars
                .shown_name_of(agent)
                .map_or_else(|| agent.uuid().to_string(), ToOwned::to_owned);
            let name = display.avatar_name(&avatars, agent, &name).into_owned();
            let dot = state.dots.iter().find(|dot| dot.agent == agent);
            let unknown = dot.is_some_and(|dot| dot.altitude_unknown);
            let distance = dot.map_or(0.0, |dot| dot.distance);
            let key = if unknown {
                "minimap-tooltip-avatar-far"
            } else {
                "minimap-tooltip-avatar"
            };
            let shown_distance = if unknown { 4096.0 } else { distance };
            lines.push(
                translator.format(
                    key,
                    &TransArgs::new()
                        .text("name", &name)
                        .int("distance", metres_int(shown_distance)),
                ),
            );
        } else {
            // The region (and parcel) under the cursor.
            let (rel_east, rel_north) = state.view.rel_from_view(cursor);
            let global_e = state.camera.0 + f64::from(rel_east);
            let global_n = state.camera.1 + f64::from(rel_north);
            if let Some(handle) = region_handle_at(global_e, global_n) {
                if let Some(name) = regions.iter().find_map(|(region, identity)| {
                    (region.handle == handle)
                        .then(|| {
                            identity.and_then(|identity| {
                                identity.0.sim_name.as_ref().map(ToString::to_string)
                            })
                        })
                        .flatten()
                }) {
                    lines.push(translator.format(
                        "minimap-tooltip-region",
                        &TransArgs::new().text("name", &display.region_name(&name)),
                    ));
                }
                if store.get_bool(SETTING_PROPERTY_LINES).unwrap_or(true) {
                    let (region_east, region_north) = handle.global_coordinates();
                    let local_x = narrow(global_e - f64::from(region_east));
                    let local_y = narrow(global_n - f64::from(region_north));
                    if let Some(info) =
                        parcel_at(&parcels, &region_handles, handle, local_x, local_y)
                    {
                        parcel_tooltip_lines(&translator, &avatars, &display, info, &mut lines);
                    }
                }
            }
            match double_click_action(store) {
                DoubleClickAction::Teleport => {
                    lines.push(translator.get("minimap-tooltip-hint-teleport"));
                }
                DoubleClickAction::WorldMap => {
                    lines.push(translator.get("minimap-tooltip-hint-map"));
                }
                DoubleClickAction::Nothing => {}
            }
        }
        if let Ok(node) = nodes.get_mut(ui.tooltip) {
            place_tooltip(node, cursor_node);
        }
    }
    let visible = !lines.is_empty();
    if let Ok(visibility) = visibilities.get_mut(ui.tooltip) {
        set_shown(visibility, visible);
    }
    if visible && let Ok(mut text) = texts.get_mut(ui.tooltip_text) {
        let joined = lines.join("\n");
        if text.0 != joined {
            text.0 = joined;
        }
    }
}

/// How far below and right of the cursor a map's hover tooltip sits, in
/// logical pixels.
const TOOLTIP_CURSOR_OFFSET: f32 = 12.0;

/// Move a map's hover tooltip `node` beside a cursor at `cursor_node` (in the
/// surface's logical pixels), writing it only on a visible move.
///
/// The hover systems run every frame, and a resting cursor is the common case:
/// a `Node` written each frame marks it `Changed`, which trips the UI layout
/// gate (`ui_perf::ui_layout_dirty`) into a full-tree relayout and text reshape
/// on every frame the cursor rests on the map. The minimap and the world map
/// share it.
pub(crate) fn place_tooltip(mut node: Mut<'_, Node>, cursor_node: Vec2) {
    let left = Val::Px(cursor_node.x + TOOLTIP_CURSOR_OFFSET);
    let top = Val::Px(cursor_node.y + TOOLTIP_CURSOR_OFFSET);
    if moved_visibly(node.left, left) || moved_visibly(node.top, top) {
        node.left = left;
        node.top = top;
    }
}

/// Show or hide a map label — a hover tooltip or a minimap compass diagonal —
/// writing its `Visibility` only when that changes, so a frame that keeps it as
/// it was marks nothing `Changed`.
pub(crate) fn set_shown(mut visibility: Mut<'_, Visibility>, visible: bool) {
    let _changed = visibility.set_if_neq(if visible {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    });
}

/// A distance in metres as a whole number for the tooltip.
const fn metres_int(value: f32) -> i64 {
    let clamped = value.clamp(0.0, 1.0e9);
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "clamped to [0, 1e9] just above"
    )]
    let out = clamped.round() as i64;
    out
}

/// The double-click action from its setting.
fn double_click_action(store: &sl_settings::SettingsStore) -> DoubleClickAction {
    DoubleClickAction::from_setting(store.get_i32(SETTING_DOUBLE_CLICK).unwrap_or(2))
}

/// The parcel containing a region-local point, from the parcel mirror (today
/// only the current region's visited parcels are known).
fn parcel_at<'world>(
    parcels: &'world Query<(&SlParcel, &ChildOf)>,
    region_handles: &Query<&SlRegion>,
    handle: RegionHandle,
    local_x: f32,
    local_y: f32,
) -> Option<&'world ParcelInfoRef> {
    parcels.iter().find_map(|(parcel, child_of)| {
        let region = region_handles.get(child_of.parent()).ok()?;
        (region.handle == handle && parcel.0.contains_point(local_x, local_y)).then_some(&parcel.0)
    })
}

/// The parcel-info alias [`parcel_at`] returns (the mirror's stored type).
type ParcelInfoRef = sl_client_bevy::ParcelInfo;

/// Append the parcel lines (name, owner, for-sale price and area) to the
/// tooltip.
fn parcel_tooltip_lines(
    translator: &Translator,
    avatars: &AvatarState,
    display: &RlvDisplayFilter,
    info: &ParcelInfoRef,
    lines: &mut Vec<String>,
) {
    if !info.name.is_empty() {
        lines.push(translator.format(
            "minimap-tooltip-parcel",
            &TransArgs::new().text("name", &display.parcel_name(&info.name)),
        ));
    }
    if let OwnerKey::Agent(agent) = info.owner
        && let Some(name) = avatars.shown_name_of(agent)
    {
        lines.push(translator.format(
            "minimap-tooltip-owner",
            &TransArgs::new().text("name", &display.avatar_name(avatars, agent, name)),
        ));
    }
    if let Some(price) = &info.sale_price {
        lines.push(
            translator.format(
                "minimap-tooltip-sale",
                &TransArgs::new()
                    .int("price", i64::try_from(price.0).unwrap_or(0))
                    .int("area", i64::from(info.area.0)),
            ),
        );
    }
}

// ---------------------------------------------------------------------------
// Input observers.
// ---------------------------------------------------------------------------

/// A primary click on the surface: track double-clicks and run the configured
/// double-click action (teleport / beacon).
///
/// Every parameter is optional so a gallery specimen's surface, clicked in an
/// app without the map's session state, is inert rather than a failed observer.
fn on_minimap_click(
    click: On<PointerClick>,
    (time, double_click): (Option<Res<Time>>, DoubleClickWindow),
    state: Option<ResMut<MinimapState>>,
    settings: Option<Res<ViewerSettings>>,
    world: Option<ClickWorld>,
    out: Option<ClickOut>,
    mut rlv: RlvRefusals,
) {
    let (Some(time), Some(mut state), Some(settings), Some(world), Some(out)) =
        (time, state, settings, world, out)
    else {
        return;
    };
    let ClickWorld {
        terrain,
        identity,
        mut tracking,
    } = world;
    let ClickOut {
        mut commands,
        mut begin,
        mut world_map,
    } = out;
    if click.button != PointerButton::Primary {
        return;
    }
    let Some(cursor) = state.cursor else {
        return;
    };
    let now = time.elapsed_secs_f64();
    let double = state
        .last_click
        .is_some_and(|(at, position)| double_click.holds_at(now - at, position.distance(cursor)));
    if !double {
        state.last_click = Some((now, cursor));
        return;
    }
    state.last_click = None;
    let action = double_click_action(settings.store());
    if action == DoubleClickAction::Nothing {
        return;
    }
    // Both remaining actions set a tracking beacon first (unless already
    // tracking), as the reference does.
    let (rel_east, rel_north) = state.view.rel_from_view(cursor);
    let global_e = state.camera.0 + f64::from(rel_east);
    let global_n = state.camera.1 + f64::from(rel_north);
    let Some(handle) = region_handle_at(global_e, global_n) else {
        return;
    };
    let (region_east, region_north) = handle.global_coordinates();
    let local_x = narrow(global_e - f64::from(region_east));
    let local_y = narrow(global_n - f64::from(region_north));
    let up = terrain
        .land_height(handle, local_x, local_y)
        .unwrap_or_else(|| state.agent.map_or(state.camera.2, |agent| agent.2));
    if tracking.target.is_none() {
        tracking.target = Some(TrackTarget::Location {
            east: global_e,
            north: global_n,
            up,
        });
    }
    if action == DoubleClickAction::Teleport {
        // Aim the arrival look-at from the agent toward the target.
        let look = state.agent.map_or(
            Vector {
                x: 1.0,
                y: 0.0,
                z: 0.0,
            },
            |(agent_east, agent_north, _up)| {
                let de = narrow(global_e - agent_east);
                let dn = narrow(global_n - agent_north);
                let length = (de * de + dn * dn).sqrt().max(0.001);
                Vector {
                    x: de / length,
                    y: dn / length,
                    z: 0.0,
                }
            },
        );
        let _current = identity.region_handle;
        let label = format!("{local_x:.0}, {local_y:.0}, {up:.0}");
        let position = RegionCoordinates::new(local_x, local_y, up);
        if rlv.check_teleport_to(handle, &position) {
            crate::intents::issue_teleport(
                &mut commands,
                &mut begin,
                crate::intents::TeleportTarget {
                    region_handle: handle,
                    position,
                    look_at: look,
                },
                Some(label),
            );
        }
    }
    if action == DoubleClickAction::WorldMap {
        // Hand off to the world-map floater, centred on the clicked point
        // (the beacon above still places, as in the reference).
        world_map.write(crate::intents::OpenWorldMap {
            east: global_e,
            north: global_n,
        });
    }
}

/// A SHIFT-drag on the surface pans the map (2 px slop via the drag
/// threshold), suspending auto-centring while the button is held.
///
/// Optional parameters: inert on a specimen (see [`on_minimap_click`]).
fn on_minimap_drag(
    drag: On<PointerDrag>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    state: Option<ResMut<MinimapState>>,
) {
    let (Some(keys), Some(mut state)) = (keys, state) else {
        return;
    };
    if drag.button != PointerButton::Primary {
        return;
    }
    if !(keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight)) {
        return;
    }
    state.dragging = true;
    state.centering = false;
    // Screen y grows downward; the pan's frame has +y toward the top edge.
    state.pan.x += drag.delta.x;
    state.pan.y -= drag.delta.y;
}

/// The end of a drag re-enables auto-centring. Inert on a specimen (see
/// [`on_minimap_click`]).
fn on_minimap_drag_end(drag: On<PointerDragEnd>, state: Option<ResMut<MinimapState>>) {
    if drag.button == PointerButton::Primary
        && let Some(mut state) = state
    {
        state.dragging = false;
    }
}

/// A scroll wheel over the surface zooms (4 % per notch), toward the cursor
/// when auto-centring is off.
///
/// Optional parameters: inert on a specimen (see [`on_minimap_click`]).
fn on_minimap_scroll(
    mut event: On<PointerScroll>,
    state: Option<ResMut<MinimapState>>,
    settings: Option<Res<ViewerSettings>>,
) {
    let (Some(mut state), Some(settings)) = (state, settings) else {
        return;
    };
    let old_scale = state.scale;
    // Wheel up (positive y) zooms in: the reference's reversed "clicks".
    let new_scale = minimap_math::wheel_scale(old_scale, -event.y);
    if (new_scale - old_scale).abs() < f32::EPSILON {
        event.propagate(false);
        return;
    }
    state.scale = new_scale;
    state.pan = minimap_math::rescale_pan(state.pan, old_scale, new_scale);
    let auto = settings
        .store()
        .get_bool(SETTING_AUTO_CENTER)
        .unwrap_or(true);
    if !auto && let Some(cursor) = state.cursor {
        state.pan = minimap_math::zoom_to_cursor_pan(
            state.pan,
            cursor,
            state.view.size,
            old_scale,
            new_scale,
        );
    }
    state.object_dirty = true;
    state.parcel_dirty = true;
    state.scale_save_timer = Some(1.0);
    event.propagate(false);
}

/// A right-click (secondary press) on the surface opens the context menu,
/// snapshotting the dot under the cursor and the checked/enabled conditions.
///
/// With **several** dots inside the pick radius the menu grows the reference's
/// multi-avatar shape: the single-avatar entries stand down and a *View
/// Profiles* list takes their place, one line per avatar, labelled with whatever
/// name is known now and re-labelled as the rest arrive
/// (`refresh_minimap_menu_names`).
///
/// Optional parameters: inert on a specimen (see [`on_minimap_click`]).
fn on_minimap_context(
    mut press: On<PointerPress>,
    state: Option<ResMut<MinimapState>>,
    settings: Option<Res<ViewerSettings>>,
    tracking: Option<Res<MapTracking>>,
    names: Option<MinimapNames>,
    ui: Option<Res<MinimapUi>>,
    out: Option<MinimapMenuOut>,
) {
    let (Some(mut state), Some(settings), Some(tracking), Some(names), Some(out)) =
        (state, settings, tracking, names, out)
    else {
        return;
    };
    let MinimapNames {
        mut avatars,
        translator,
        rlv,
        moderation,
    } = names;
    let names_shown = rlv.as_deref().is_none_or(|rules| !rules.names_hidden());
    let MinimapMenuOut {
        mut menus,
        mut labels,
    } = out;
    if press.button != PointerButton::Secondary {
        return;
    }
    let Some(_ui) = ui else {
        return;
    };
    let store = settings.store();
    let cursor = state.cursor.unwrap_or(Vec2::ZERO);
    let ppm = state.view.pixels_per_metre();
    let pick_radius =
        minimap_math::dot_radius(ppm) * store.get_f32(SETTING_PICK_SCALE).unwrap_or(3.0);
    let (closest, all) = dots_near(&state.dots, cursor, pick_radius);
    // The list is only worth having when it says something the single entries
    // do not: one avatar under the cursor is the plain case.
    let listed = if all.len() > 1 && names_shown {
        all.clone()
    } else {
        Vec::new()
    };
    let (names, pending) = menu_agent_labels(&listed, &mut avatars, &translator);
    state.menu = MenuContext {
        agent: closest,
        agents: all,
        names_pending: pending,
    };
    labels.write(SetMenuDynamicLabels {
        slot: SLOT_PROFILES,
        labels: names,
    });

    let mut conditions: Vec<&'static str> = Vec::new();
    if let Some(agent) = state.menu.agent {
        conditions.push(COND_AVATAR);
        conditions.extend(moderation.conditions(&avatars, &[agent]));
    }
    if state.menu.agents.len() == 1 {
        conditions.push(COND_ONE_AVATAR);
    }
    if state.menu.agents.len() > 1 {
        conditions.push(COND_MANY_AVATARS);
    }
    if tracking.target.is_some() {
        conditions.push(COND_TRACKING);
    }
    if names_shown {
        conditions.push(COND_NAMES_SHOWN);
    }
    for (condition, preset) in [
        (COND_ZOOM_VERY_CLOSE, minimap_math::MAP_SCALE_VERY_CLOSE),
        (COND_ZOOM_CLOSE, minimap_math::MAP_SCALE_CLOSE),
        (COND_ZOOM_MEDIUM, minimap_math::MAP_SCALE_MEDIUM),
        (COND_ZOOM_FAR, minimap_math::MAP_SCALE_FAR),
    ] {
        if (state.scale - preset).abs() < 0.5 {
            conditions.push(condition);
        }
    }
    if store.get_bool(SETTING_ROTATE).unwrap_or(true) {
        conditions.push(COND_CAMERA_UP);
    } else {
        conditions.push(COND_NORTH_UP);
    }
    if store.get_bool(SETTING_AUTO_CENTER).unwrap_or(true) {
        conditions.push(COND_AUTO_CENTER);
    }
    if state.pan != Vec2::ZERO && !store.get_bool(SETTING_AUTO_CENTER).unwrap_or(true) {
        conditions.push(COND_CAN_RECENTER);
    }
    for (condition, setting, default) in [
        (COND_SHOW_OBJECTS, SETTING_OBJECTS, true),
        (COND_SHOW_PHYSICAL, SETTING_PHYSICAL, false),
        (COND_SHOW_SCRIPTED, SETTING_SCRIPTED, false),
        (COND_SHOW_TEMP, SETTING_TEMP_ON_REZ, false),
        (COND_SHOW_LINES, SETTING_PROPERTY_LINES, true),
        (COND_SHOW_SALE, SETTING_FOR_SALE, true),
        (COND_RING, SETTING_CHAT_RING, false),
        (COND_RING_WHISPER, SETTING_WHISPER_RING, true),
        (COND_RING_SAY, SETTING_SAY_RING, true),
        (COND_RING_SHOUT, SETTING_SHOUT_RING, true),
    ] {
        if store.get_bool(setting).unwrap_or(default) {
            conditions.push(condition);
        }
    }

    menus.write(OpenContextMenu {
        menu: &MINIMAP_MENU,
        at: press.pointer.position,
        element: MINIMAP_ELEMENT,
        conditions,
    });
    press.propagate(false);
}

/// The labels for the **View Profiles** lines of `agents`, and whether any of
/// them is still a placeholder.
///
/// A name that is not known yet is *asked for* and drawn as the reference's
/// `LoadingData` placeholder rather than as a UUID: the list exists to say who
/// is under the cursor, and a key says nothing. The pending flag is what keeps
/// `refresh_minimap_menu_names` running only until the answers arrive.
///
/// Shared with the radar's multi-selection menu
/// (`viewer-radar-multi-select`), whose **View Profiles** lines want exactly
/// this — a name where one is known, the placeholder plus a request where one is
/// not.
pub fn menu_agent_labels(
    agents: &[AgentKey],
    avatars: &mut AvatarState,
    translator: &Translator,
) -> (Vec<String>, bool) {
    let mut pending = false;
    let labels = agents
        .iter()
        .map(|agent| match avatars.shown_name_of(*agent) {
            Some(name) => name.to_owned(),
            None => {
                pending = true;
                avatars.request_name(*agent);
                translator.get("minimap-menu-name-loading")
            }
        })
        .collect();
    (labels, pending)
}

/// Re-label the open **View Profiles** lines as the names land — the reference's
/// `LLNetMap::setAvatarProfileLabel`, which writes each item's label from the
/// name-cache callback rather than leaving the placeholder up.
///
/// Runs only while a right-click left names outstanding, and stops the moment
/// they are all in.
fn refresh_minimap_menu_names(
    mut state: ResMut<MinimapState>,
    mut avatars: ResMut<AvatarState>,
    translator: Translator,
    mut labels: MessageWriter<SetMenuDynamicLabels>,
) {
    if !state.menu.names_pending {
        return;
    }
    let agents = state.menu.agents.clone();
    let (names, pending) = menu_agent_labels(&agents, &mut avatars, &translator);
    state.menu.names_pending = pending;
    labels.write(SetMenuDynamicLabels {
        slot: SLOT_PROFILES,
        labels: names,
    });
}

// ---------------------------------------------------------------------------
// The context menu.
// ---------------------------------------------------------------------------

/// The dynamic slot the **View Profiles** lines come from — one per avatar
/// under the right-click, in [`MenuContext::agents`] order.
const SLOT_PROFILES: &str = "minimap-profiles";

/// Condition: an avatar dot is under the right-click.
const COND_AVATAR: &str = "minimap-avatar";

/// Condition: exactly one avatar dot is within pick radius — the single-avatar
/// entries (View Profile, More Options) are the reference's `size() == 1` case.
const COND_ONE_AVATAR: &str = "minimap-one-avatar";

/// Condition: several avatar dots are within pick radius, so the entries that
/// act on all of them (Add to Set) take over.
const COND_MANY_AVATARS: &str = "minimap-many-avatars";

/// Condition: a tracking beacon is active.
const COND_TRACKING: &str = "minimap-tracking";

/// No `@shownames` is held: the entries that would say or act on who an avatar
/// is are enabled (`LLNetMap::handleRightMouseDown`'s `can_show_names`).
const COND_NAMES_SHOWN: &str = "minimap-names-shown";

/// Condition: the scale matches the Very Close preset.
const COND_ZOOM_VERY_CLOSE: &str = "minimap-zoom-very-close";

/// Condition: the scale matches the Close preset.
const COND_ZOOM_CLOSE: &str = "minimap-zoom-close";

/// Condition: the scale matches the Medium preset.
const COND_ZOOM_MEDIUM: &str = "minimap-zoom-medium";

/// Condition: the scale matches the Far preset.
const COND_ZOOM_FAR: &str = "minimap-zoom-far";

/// Condition: the map is north-up.
const COND_NORTH_UP: &str = "minimap-north-up";

/// Condition: the map rotates with the camera.
const COND_CAMERA_UP: &str = "minimap-camera-up";

/// Condition: auto-centring is on.
const COND_AUTO_CENTER: &str = "minimap-auto-center";

/// Condition: the map is panned off-centre and can be re-centred.
const COND_CAN_RECENTER: &str = "minimap-can-recenter";

/// Condition: the object layer is shown.
const COND_SHOW_OBJECTS: &str = "minimap-show-objects";

/// Condition: the physical-object accent is on.
const COND_SHOW_PHYSICAL: &str = "minimap-show-physical";

/// Condition: the scripted-object accent is on.
const COND_SHOW_SCRIPTED: &str = "minimap-show-scripted";

/// Condition: the temp-on-rez accent is on.
const COND_SHOW_TEMP: &str = "minimap-show-temp";

/// Condition: property lines are shown.
const COND_SHOW_LINES: &str = "minimap-show-lines";

/// Condition: for-sale parcel fills are shown.
const COND_SHOW_SALE: &str = "minimap-show-sale";

/// Condition: the chat-ring master toggle is on.
const COND_RING: &str = "minimap-ring";

/// Condition: the whisper ring is on.
const COND_RING_WHISPER: &str = "minimap-ring-whisper";

/// Condition: the say ring is on.
const COND_RING_SAY: &str = "minimap-ring-say";

/// Condition: the shout ring is on.
const COND_RING_SHOUT: &str = "minimap-ring-shout";

/// The avatar Mark submenu (dot colours fed to [`MinimapMarks`]).
static MINIMAP_MARK_MENU: MenuDef = MenuDef {
    label_key: "menu-minimap-mark",
    items: &[
        MenuItemDef::Command(MenuCommand::new("menu-minimap-mark-red", "mark-red")),
        MenuItemDef::Command(MenuCommand::new("menu-minimap-mark-green", "mark-green")),
        MenuItemDef::Command(MenuCommand::new("menu-minimap-mark-blue", "mark-blue")),
        MenuItemDef::Command(MenuCommand::new("menu-minimap-mark-purple", "mark-purple")),
        MenuItemDef::Command(MenuCommand::new(
            "menu-minimap-mark-light-yellow",
            "mark-yellow",
        )),
        MenuItemDef::Separator,
        MenuItemDef::Command(MenuCommand::new("menu-minimap-clear-mark", "mark-clear")),
        MenuItemDef::Command(MenuCommand::new(
            "menu-minimap-clear-all-marks",
            "mark-clear-all",
        )),
    ],
};

/// The avatar More Options submenu — routed to the same shared actions the
/// avatar pie / people panel use ([`OpenConversation`], [`OpenAvatarProfile`],
/// friendship / teleport-offer / mute commands).
static MINIMAP_MORE_MENU: MenuDef = MenuDef {
    label_key: "menu-minimap-more-options",
    items: &[
        MenuItemDef::Command(
            MenuCommand::new("menu-minimap-im", "im").enabled_when(COND_NAMES_SHOWN),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-minimap-add-friend", "add-friend")
                .enabled_when(COND_NAMES_SHOWN),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-minimap-add-to-set", "add-to-set")
                .enabled_when(COND_NAMES_SHOWN),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-minimap-offer-teleport", "offer-teleport")
                .enabled_when(COND_NAMES_SHOWN),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-minimap-block", "block").enabled_when(COND_NAMES_SHOWN),
        ),
        MenuItemDef::Command(menu_command(ModerationAction::Freeze).enabled_when(COND_NAMES_SHOWN)),
        MenuItemDef::Command(menu_command(ModerationAction::Eject).enabled_when(COND_NAMES_SHOWN)),
        MenuItemDef::Command(
            menu_command(ModerationAction::EstateKick).enabled_when(COND_NAMES_SHOWN),
        ),
        MenuItemDef::Command(
            menu_command(ModerationAction::EstateTeleportHome).enabled_when(COND_NAMES_SHOWN),
        ),
        MenuItemDef::Command(
            menu_command(ModerationAction::EstateBan).enabled_when(COND_NAMES_SHOWN),
        ),
    ],
};

/// The Zoom submenu (radio checks on the preset in effect).
static MINIMAP_ZOOM_MENU: MenuDef = MenuDef {
    label_key: "menu-minimap-zoom",
    items: &[
        MenuItemDef::Command(
            MenuCommand::new("menu-minimap-very-close", "zoom-very-close")
                .checked_when(COND_ZOOM_VERY_CLOSE),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-minimap-close", "zoom-close").checked_when(COND_ZOOM_CLOSE),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-minimap-medium", "zoom-medium").checked_when(COND_ZOOM_MEDIUM),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-minimap-far", "zoom-far").checked_when(COND_ZOOM_FAR),
        ),
    ],
};

/// The Show submenu (layer and accent toggles).
static MINIMAP_SHOW_MENU: MenuDef = MenuDef {
    label_key: "menu-minimap-show",
    items: &[
        MenuItemDef::Command(
            MenuCommand::new("menu-minimap-objects", "toggle-objects")
                .checked_when(COND_SHOW_OBJECTS),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-minimap-physical-objects", "toggle-physical")
                .checked_when(COND_SHOW_PHYSICAL)
                .enabled_when(COND_SHOW_OBJECTS),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-minimap-scripted-objects", "toggle-scripted")
                .checked_when(COND_SHOW_SCRIPTED)
                .enabled_when(COND_SHOW_OBJECTS),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-minimap-temp-on-rez-objects", "toggle-temp")
                .checked_when(COND_SHOW_TEMP)
                .enabled_when(COND_SHOW_OBJECTS),
        ),
        MenuItemDef::Separator,
        MenuItemDef::Command(
            MenuCommand::new("menu-minimap-property-lines", "toggle-lines")
                .checked_when(COND_SHOW_LINES),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-minimap-parcels-for-sale", "toggle-sale")
                .checked_when(COND_SHOW_SALE)
                .enabled_when(COND_SHOW_LINES),
        ),
    ],
};

/// The Chat Distance Rings submenu.
static MINIMAP_RINGS_MENU: MenuDef = MenuDef {
    label_key: "menu-minimap-chat-distance-rings",
    items: &[
        MenuItemDef::Command(
            MenuCommand::new("menu-minimap-show-rings", "toggle-ring").checked_when(COND_RING),
        ),
        MenuItemDef::Separator,
        MenuItemDef::Command(
            MenuCommand::new("menu-minimap-whisper-range", "toggle-ring-whisper")
                .checked_when(COND_RING_WHISPER)
                .enabled_when(COND_RING),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-minimap-chat-range", "toggle-ring-say")
                .checked_when(COND_RING_SAY)
                .enabled_when(COND_RING),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-minimap-shout-range", "toggle-ring-shout")
                .checked_when(COND_RING_SHOUT)
                .enabled_when(COND_RING),
        ),
    ],
};

/// The minimap context menu: the avatar group (when a dot is under the
/// cursor), tracking, then the map controls.
///
/// The avatar group has two shapes, as in the reference: with one dot under the
/// cursor it is *that* avatar's entries; with several it becomes the list — one
/// **View Profiles** line per avatar, and an **Add to Set** that files all of
/// them at once. The marks apply to the whole pick radius either way.
static MINIMAP_MENU: MenuDef = MenuDef {
    label_key: "menu-minimap-minimap",
    items: &[
        MenuItemDef::Command(
            MenuCommand::new("menu-minimap-view-profile", "profile")
                .visible_when(COND_ONE_AVATAR)
                .enabled_when(COND_NAMES_SHOWN),
        ),
        MenuItemDef::DynamicSubmenu {
            label_key: "menu-minimap-view-profiles",
            slot: SLOT_PROFILES,
        },
        MenuItemDef::Command(
            MenuCommand::new("menu-minimap-add-to-set", "add-to-set-multiple")
                .visible_when(COND_MANY_AVATARS)
                .enabled_when(COND_NAMES_SHOWN),
        ),
        MenuItemDef::SubmenuWhen(&MINIMAP_MARK_MENU, COND_AVATAR),
        MenuItemDef::SubmenuWhen(&MINIMAP_MORE_MENU, COND_ONE_AVATAR),
        MenuItemDef::Command(
            MenuCommand::new("menu-minimap-start-tracking", "start-tracking")
                .visible_when(COND_AVATAR),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-minimap-stop-tracking", "stop-tracking")
                .visible_when(COND_TRACKING),
        ),
        MenuItemDef::Separator,
        MenuItemDef::Submenu(&MINIMAP_ZOOM_MENU),
        MenuItemDef::Submenu(&MINIMAP_SHOW_MENU),
        MenuItemDef::Submenu(&MINIMAP_RINGS_MENU),
        MenuItemDef::Separator,
        MenuItemDef::Command(
            MenuCommand::new("menu-minimap-north-at-top", "north-at-top")
                .checked_when(COND_NORTH_UP),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-minimap-camera-at-top", "camera-at-top")
                .checked_when(COND_CAMERA_UP),
        ),
        MenuItemDef::Separator,
        MenuItemDef::Command(
            MenuCommand::new("menu-minimap-auto-center-map", "toggle-auto-center")
                .checked_when(COND_AUTO_CENTER),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-minimap-re-center-map", "recenter")
                .enabled_when(COND_CAN_RECENTER),
        ),
    ],
};

/// The mark colours by action name — the one table, shared with every surface
/// that offers the reference's *Mark…* submenu (the radar's row menu writes the
/// same [`MinimapMarks`] with the same five colours).
pub const MARK_COLORS: [(&str, Rgba); 5] = [
    ("mark-red", [255, 64, 64, 255]),
    ("mark-green", [64, 255, 64, 255]),
    ("mark-blue", [64, 96, 255, 255]),
    ("mark-purple", [200, 64, 255, 255]),
    ("mark-yellow", [255, 255, 160, 255]),
];

/// Dispatch the minimap's context-menu picks: settings toggles, zoom presets,
/// marks, tracking, and the avatar actions (routed to the shared avatar
/// action messages / commands).
fn handle_minimap_actions(
    mut actions: MessageReader<UiAction>,
    mut state: ResMut<MinimapState>,
    mut settings: ResMut<ViewerSettings>,
    mut marks: ResMut<MinimapMarks>,
    mut tracking: ResMut<MapTracking>,
    avatars: Res<AvatarState>,
    out: MinimapActionOut,
) {
    let MinimapActionOut {
        mut commands,
        mut blocks,
        mut friendships,
        mut conversations,
        mut profiles,
        mut contact_sets,
        mut moderations,
    } = out;
    for action in actions.read() {
        if action.element != MINIMAP_ELEMENT {
            continue;
        }
        let agent = state.menu.agent;
        if let Some(moderation) = action_named(action.action) {
            if let Some(agent) = agent {
                moderations.write(RequestModeration {
                    action: moderation,
                    targets: vec![agent],
                });
            }
            continue;
        }
        match action.action {
            "profile" => {
                if let Some(agent) = agent {
                    profiles.write(OpenAvatarProfile { agent });
                }
            }
            "im" => {
                if let Some(agent) = agent {
                    conversations.write(OpenConversation {
                        key: ConversationKey::Direct(agent),
                    });
                }
            }
            "add-friend" => {
                if let Some(agent) = agent {
                    // The prompted path (`sl_viewer_people::add_friend`) asks
                    // for the offer's message and confirms the send.
                    friendships.write(RequestFriendship::one(agent));
                }
            }
            "offer-teleport" => {
                if let Some(agent) = agent {
                    commands.write(SlCommand(Command::OfferTeleport {
                        targets: vec![agent],
                        message: String::new(),
                    }));
                }
            }
            "block" => {
                if let Some(agent) = agent {
                    let name = avatars
                        .name_of(agent)
                        .map(ToOwned::to_owned)
                        .unwrap_or_default();
                    blocks.write(RequestBlock::new(agent.uuid(), name, MuteType::Agent));
                }
            }
            "add-to-set" => {
                if let Some(agent) = agent {
                    contact_sets.write(OpenAddToContactSet::one(
                        agent,
                        agent_label(&avatars, agent),
                    ));
                }
            }
            // The multi-avatar entry files everyone under the cursor at once —
            // the floater asks for the one set, as the reference's does.
            "add-to-set-multiple" => {
                let residents = state
                    .menu
                    .agents
                    .iter()
                    .map(|agent| (*agent, agent_label(&avatars, *agent)))
                    .collect();
                contact_sets.write(OpenAddToContactSet::many(residents));
            }
            "start-tracking" => {
                if let Some(agent) = agent {
                    tracking.target = Some(TrackTarget::Avatar(agent));
                }
            }
            "stop-tracking" => {
                tracking.target = None;
            }
            "mark-clear" => {
                marks.clear(&state.menu.agents);
            }
            "mark-clear-all" => {
                marks.clear_all();
            }
            "zoom-very-close" => set_scale(&mut state, minimap_math::MAP_SCALE_VERY_CLOSE),
            "zoom-close" => set_scale(&mut state, minimap_math::MAP_SCALE_CLOSE),
            "zoom-medium" => set_scale(&mut state, minimap_math::MAP_SCALE_MEDIUM),
            "zoom-far" => set_scale(&mut state, minimap_math::MAP_SCALE_FAR),
            "toggle-objects" => toggle_setting(&mut settings, SETTING_OBJECTS, true),
            "toggle-physical" => {
                toggle_setting(&mut settings, SETTING_PHYSICAL, false);
                state.object_dirty = true;
            }
            "toggle-scripted" => {
                toggle_setting(&mut settings, SETTING_SCRIPTED, false);
                state.object_dirty = true;
            }
            "toggle-temp" => {
                toggle_setting(&mut settings, SETTING_TEMP_ON_REZ, false);
                state.object_dirty = true;
            }
            "toggle-lines" => {
                toggle_setting(&mut settings, SETTING_PROPERTY_LINES, true);
                state.parcel_dirty = true;
            }
            "toggle-sale" => {
                toggle_setting(&mut settings, SETTING_FOR_SALE, true);
                state.parcel_dirty = true;
            }
            "toggle-ring" => toggle_setting(&mut settings, SETTING_CHAT_RING, false),
            "toggle-ring-whisper" => toggle_setting(&mut settings, SETTING_WHISPER_RING, true),
            "toggle-ring-say" => toggle_setting(&mut settings, SETTING_SAY_RING, true),
            "toggle-ring-shout" => toggle_setting(&mut settings, SETTING_SHOUT_RING, true),
            "north-at-top" => {
                settings.set(Scope::Global, SETTING_ROTATE, SettingValue::Bool(false));
            }
            "camera-at-top" => {
                settings.set(Scope::Global, SETTING_ROTATE, SettingValue::Bool(true));
            }
            "toggle-auto-center" => toggle_setting(&mut settings, SETTING_AUTO_CENTER, true),
            "recenter" => {
                state.centering = true;
            }
            other => {
                if let Some((_action, color)) =
                    MARK_COLORS.iter().find(|(name, _color)| *name == other)
                {
                    // The mark revision is in the composite stamp, so the dots
                    // recolour on the next frame without invalidating by hand.
                    marks.mark(&state.menu.agents, *color);
                }
            }
        }
        // Any toggle can change what the composite draws.
        if action.action.starts_with("toggle-") {
            state.last_stamp = None;
        }
    }
}

/// The grid name to file `agent` under — what a contact-set entry is stored
/// with, so a set outlives everyone's presence (the alias / display name is a
/// drawing of it, not a record of who it is).
fn agent_label(avatars: &AvatarState, agent: AgentKey) -> String {
    avatars
        .name_of(agent)
        .map(ToOwned::to_owned)
        .unwrap_or_default()
}

/// A pick of one **View Profiles** line: open that avatar's profile.
///
/// The line carries only its index; who it means is the snapshot the right-click
/// kept ([`MenuContext::agents`]), which is exactly how the reference binds the
/// agent id to each generated item.
fn handle_minimap_profile_picks(
    mut picks: MessageReader<MenuDynamicPick>,
    state: Res<MinimapState>,
    mut profiles: MessageWriter<OpenAvatarProfile>,
) {
    for pick in picks.read() {
        if pick.element != MINIMAP_ELEMENT || pick.slot != SLOT_PROFILES {
            continue;
        }
        if let Some(agent) = state.menu.agents.get(pick.index) {
            profiles.write(OpenAvatarProfile { agent: *agent });
        }
    }
}

/// Set the map scale from a zoom preset (persisted immediately — a menu pick
/// is deliberate, unlike wheel spam).
fn set_scale(state: &mut MinimapState, scale: f32) {
    let old = state.scale;
    let clamped = minimap_math::clamp_scale(scale);
    state.scale = clamped;
    state.pan = minimap_math::rescale_pan(state.pan, old, clamped);
    state.object_dirty = true;
    state.parcel_dirty = true;
    state.scale_save_timer = Some(0.0);
}

/// Flip a boolean setting in the global scope.
fn toggle_setting(settings: &mut ViewerSettings, name: &str, default: bool) {
    let current = settings.store().get_bool(name).unwrap_or(default);
    settings.set(Scope::Global, name, SettingValue::Bool(!current));
}

// ---------------------------------------------------------------------------
// Mouselook.
// ---------------------------------------------------------------------------

/// Make the minimap mouse-transparent while in mouselook (the reference's
/// behaviour: the map stays visible but never captures the mouse).
fn apply_minimap_mouselook(
    ui: Option<Res<MinimapUi>>,
    mode: Res<CameraMode>,
    mut pickables: Query<&mut Pickable>,
) {
    let Some(ui) = ui else {
        return;
    };
    if !mode.is_changed() {
        return;
    }
    let transparent = *mode == CameraMode::Mouselook;
    for entity in [ui.root, ui.surface] {
        if let Ok(mut pickable) = pickables.get_mut(entity) {
            *pickable = if transparent {
                Pickable {
                    should_block_lower: false,
                    is_hoverable: false,
                }
            } else {
                Pickable {
                    should_block_lower: true,
                    is_hoverable: true,
                }
            };
        }
    }
}

// ---------------------------------------------------------------------------
// Gallery specimen.
// ---------------------------------------------------------------------------

/// The specimen's surface image. A fixed handle, so the content builder can
/// show it before the composite lands: the specimen holds only [`Commands`],
/// and installs the pixels from a queued command.
const SPECIMEN_SURFACE: Handle<Image> = uuid_handle!("9d6e9b72-6a7f-4788-932b-7835c9b24114");

/// The specimen's surface side, in pixels — the floater's default content size.
const SPECIMEN_SURFACE_PX: u32 = 200;

/// The specimen's current region, in grid coordinates.
const SPECIMEN_GRID: (u32, u32) = (1000, 1000);

/// The specimen map's rotation: rotate-on, with the camera heading due north
/// (the compass labels then sit on the edge midpoints they are anchored to).
const SPECIMEN_ROTATION: f32 = 0.0;

/// The minimap for the gallery / harness, built by the live content builder:
/// its surface is composited by the live renderer (`render_minimap_surface`)
/// from sample layers rasterised by the live layer builders — a hill-shaded
/// terrain backdrop from sample height patches (the current region and two
/// tinted neighbours beside the void), parcel lines with a for-sale parcel, a
/// few objects, one avatar dot per classification, the camera wedge, the self
/// marker and a tracking beacon — under the compass labels at their live
/// placement. The hover tooltip stays hidden, as it does until a hover.
pub fn spawn_minimap_specimen(commands: &mut Commands, parent: Entity, _cx: ElementCx) -> Entity {
    let parts = spawn_minimap_content(commands, parent, SPECIMEN_SURFACE);
    commands.entity(parts.surface).insert(ImageNode {
        color: surface_tint(DEFAULT_OPACITY),
        ..ImageNode::new(SPECIMEN_SURFACE)
    });

    // The compass labels: the live placement, at an estimated label size,
    // anchored to the surface edge each label sits against (or centred on the
    // axis it straddles), in percentages — so a label longer than the estimate
    // grows inward rather than off the map, as the live placement's measured
    // size keeps it inside. The live system re-places them every frame.
    let surface = Vec2::splat(minimap_math::u32_to_f32(SPECIMEN_SURFACE_PX));
    let label = Vec2::new(COMPASS_FONT_SIZE, COMPASS_FONT_SIZE * 1.25);
    for (index, wrapper) in parts.compass.iter().enumerate() {
        let Some(placement) = compass_label_placement(index, surface, label, SPECIMEN_ROTATION)
        else {
            continue;
        };
        let minor = COMPASS_MINOR.get(index).copied().unwrap_or(false);
        let (left, right, justify_content) = specimen_compass_axis(
            placement.top_left.x,
            label.x,
            surface.x,
            JustifyContent::Center,
        );
        let (top, bottom, align_items) =
            specimen_compass_axis(placement.top_left.y, label.y, surface.y, AlignItems::Center);
        commands.entity(*wrapper).insert((
            Node {
                position_type: PositionType::Absolute,
                left,
                right,
                top,
                bottom,
                justify_content: justify_content.unwrap_or_default(),
                align_items: align_items.unwrap_or_default(),
                ..default()
            },
            if minor && !placement.shown {
                Visibility::Hidden
            } else {
                Visibility::Inherited
            },
        ));
    }

    commands.queue(move |world: &mut World| {
        // The headless layout harness has no image store and draws nothing, so
        // there is nothing to composite for.
        let Some(mut images) = world.get_resource_mut::<Assets<Image>>() else {
            return;
        };
        let mut image = blank_surface(SPECIMEN_SURFACE_PX, SPECIMEN_SURFACE_PX);
        image.data = Some(sample_minimap_surface(UVec2::splat(SPECIMEN_SURFACE_PX)));
        if let Err(error) = images.insert(SPECIMEN_SURFACE.id(), image) {
            warn!("minimap specimen: the sample surface was not installed: {error}");
        }
    });
    parent
}

/// One axis of a specimen compass label's anchoring: the (start, end) insets
/// of a label placed at `start` with `extent` on a surface `length` long, as
/// percentages of it — pinned to the nearer edge, or stretched across the axis
/// with `centre` when it straddles the middle.
fn specimen_compass_axis<T>(
    start: f32,
    extent: f32,
    length: f32,
    centre: T,
) -> (Val, Val, Option<T>) {
    let middle = start + extent / 2.0;
    let half = length / 2.0;
    if middle > half + 1.0 {
        (
            Val::Auto,
            Val::Percent((length - start - extent) / length * 100.0),
            None,
        )
    } else if middle < half - 1.0 {
        (Val::Percent(start / length * 100.0), Val::Auto, None)
    } else {
        (Val::Px(0.0), Val::Px(0.0), Some(centre))
    }
}

/// The minimap as a gallery **element**: [`spawn_minimap_specimen`] in a box
/// the size of the floater's default content, which is what the surface fills
/// in the viewer — an element card is a column of auto height, where the
/// surface would shrink to its least height and stretch across the card.
pub fn spawn_minimap_element(commands: &mut Commands, parent: Entity, cx: ElementCx) -> Entity {
    let host = commands
        .spawn((
            Node {
                width: Val::Px(DEFAULT_SIZE),
                height: Val::Px(DEFAULT_SIZE),
                flex_direction: FlexDirection::Column,
                ..default()
            },
            Name::new("minimap-element"),
            ChildOf(parent),
        ))
        .id();
    spawn_minimap_specimen(commands, host, cx);
    host
}

/// Composite the specimen's surface through the live pipeline: the sample
/// layers go through [`build_terrain_maps`], [`build_object_layer`] and
/// [`build_parcel_layer`], and the frame through [`render_minimap_surface`].
fn sample_minimap_surface(surface_px: UVec2) -> Vec<u8> {
    let current = RegionHandle::from_grid(SPECIMEN_GRID.0, SPECIMEN_GRID.1);
    let (region_east, region_north) = current.global_coordinates();
    let camera = (
        f64::from(region_east) + 120.0,
        f64::from(region_north) + 110.0,
    );
    let view = MapView {
        scale: minimap_math::MAP_SCALE_MEDIUM,
        rotation: SPECIMEN_ROTATION,
        pan: Vec2::ZERO,
        size: Vec2::new(
            minimap_math::u32_to_f32(surface_px.x),
            minimap_math::u32_to_f32(surface_px.y),
        ),
    };
    let ppm = view.pixels_per_metre();
    let raster_size = minimap_math::layer_raster_size(view.size);
    let tpm = minimap_math::layer_texels_per_metre(raster_size, view.size, view.scale);

    // The current region and its east and north neighbours; the rest is void.
    let regions = [
        current,
        RegionHandle::from_grid(SPECIMEN_GRID.0.saturating_add(1), SPECIMEN_GRID.1),
        RegionHandle::from_grid(SPECIMEN_GRID.0, SPECIMEN_GRID.1.saturating_add(1)),
    ];
    let terrain: Vec<TerrainRegionSample> = regions
        .iter()
        .map(|handle| TerrainRegionSample {
            handle: *handle,
            patches: sample_terrain_patches(*handle),
            composition: None,
            water_height: DEFAULT_WATER_HEIGHT,
        })
        .collect();

    let objects = [
        (-18.0, 24.0, [12.0, 10.0, 6.0]),
        (-30.0, 30.0, [6.0, 6.0, 3.0]),
        (40.0, -12.0, [16.0, 4.0, 8.0]),
        (22.0, 58.0, [8.0, 8.0, 10.0]),
        (-62.0, -40.0, [20.0, 14.0, 5.0]),
    ]
    .into_iter()
    .map(|(rel_east, rel_north, scale)| ObjectSample {
        rel_east,
        rel_north,
        up: 26.0,
        flags: 0,
        scale,
        water_height: DEFAULT_WATER_HEIGHT,
    })
    .collect();
    let object_layer = build_object_layer(&ObjectLayerInput {
        raster_size,
        tpm,
        accents: ObjectAccents {
            physical: false,
            scripted: false,
            temp_on_rez: false,
            phantom_alpha: phantom_alpha(100),
        },
        max_radius: 16.0,
        objects,
    });

    let parcel_layer = build_parcel_layer(&ParcelLayerInput {
        raster_size,
        tpm,
        show_sale: true,
        regions: regions
            .iter()
            .map(|handle| {
                let (east, north) = handle.global_coordinates();
                ParcelRegionSample {
                    origin_east: narrow(f64::from(east) - camera.0),
                    origin_north: narrow(f64::from(north) - camera.1),
                    // The current region's overlay arrived; the neighbours'
                    // did not, so they draw their full outline.
                    grid: (*handle == current).then(sample_parcel_overlay),
                }
            })
            .collect(),
    });

    let palette = DotPalette::default();
    let camera_z = 30.0;
    let dots = [
        (30.0, 20.0, 29.0, palette.base),
        (-40.0, 35.0, 55.0, palette.friend),
        (15.0, -50.0, 12.0, palette.linden),
        (70.0, 45.0, 30.0, palette.base),
    ]
    .into_iter()
    .map(|(east, north, up, color)| ResolvedDot {
        view: view.view_from_rel(east, north),
        color,
        glyph: minimap_math::height_glyph(up - camera_z, false, camera_z),
    })
    .collect();

    let side = surface_px.x.max(surface_px.y);
    let job = CompositeJob {
        surface_px,
        view,
        camera,
        terrain_maps: Arc::new(build_terrain_maps(&terrain)),
        current_region: Some(current),
        object_layer: Arc::new(object_layer),
        object_center: camera,
        object_tpm: tpm,
        parcel_layer: Arc::new(parcel_layer),
        parcel_center: camera,
        parcel_tpm: tpm,
        show_objects: true,
        show_lines: true,
        wedge_centre: view.view_from_rel(0.0, 0.0),
        wedge_radius: (4096.0 * ppm).min(minimap_math::u32_to_f32(side) * 1.5),
        wedge_direction: 0.0,
        fov_width: 1.3,
        self_view: Some(view.view_from_rel(1.5, 4.0)),
        chat_rings: Vec::new(),
        cursor_ring: None,
        dot_radius: minimap_math::dot_radius(ppm),
        dots,
        tracking_view: Some(view.view_from_rel(-70.0, -60.0)),
        palette,
    };
    render_minimap_surface(&job)
}

/// A region's sample land patches: 16×16 patches of 16×16 cells over rolling
/// hills dipping below the water line, continuous across region borders.
fn sample_terrain_patches(handle: RegionHandle) -> Vec<TerrainPatch> {
    /// The patch edge, in cells.
    const PATCH: u32 = 16;
    // Metres from the south-west corner of the block the specimen draws (one
    // region beyond its current one), small enough for exact `f32` maths.
    let (region_east, region_north) = handle.global_coordinates();
    let block_east = SPECIMEN_GRID
        .0
        .saturating_sub(1)
        .saturating_mul(PATCH * PATCH);
    let block_north = SPECIMEN_GRID
        .1
        .saturating_sub(1)
        .saturating_mul(PATCH * PATCH);
    let origin_east = region_east.saturating_sub(block_east);
    let origin_north = region_north.saturating_sub(block_north);
    let mut patches = Vec::new();
    for patch_y in 0..PATCH {
        for patch_x in 0..PATCH {
            let mut values = Vec::new();
            for y in 0..PATCH {
                for x in 0..PATCH {
                    let east = minimap_math::u32_to_f32(
                        origin_east.saturating_add(patch_x.saturating_mul(PATCH).saturating_add(x)),
                    );
                    let north = minimap_math::u32_to_f32(
                        origin_north
                            .saturating_add(patch_y.saturating_mul(PATCH).saturating_add(y)),
                    );
                    values.push(
                        20.0 + 12.0 * (east / 23.0).sin() * (north / 31.0).cos()
                            + 5.0 * ((east + north) / 61.0).sin(),
                    );
                }
            }
            patches.push(TerrainPatch {
                region_handle: handle,
                layer: TerrainLayerType::Land,
                patch_x,
                patch_y,
                size: PATCH,
                values,
            });
        }
    }
    patches
}

/// The current region's sample parcel overlay: owned parcels split by property
/// lines, and a for-sale parcel in the south-east.
fn sample_parcel_overlay() -> ParcelOverlayGrid {
    /// The overlay squares per region edge.
    const EDGE: usize = 64;
    /// `PARCEL_OWNED`.
    const OWNED: u8 = 1;
    /// `PARCEL_FOR_SALE`.
    const FOR_SALE: u8 = 4;
    /// `PARCEL_WEST_LINE`.
    const WEST_LINE: u8 = 0x40;
    /// `PARCEL_SOUTH_LINE`.
    const SOUTH_LINE: u8 = 0x80;
    let mut bytes = Vec::new();
    for row in 0..EDGE {
        for col in 0..EDGE {
            let east_half = col >= 24;
            let mut byte = if east_half && row < 30 {
                FOR_SALE
            } else {
                OWNED
            };
            if col == 0 || col == 24 {
                byte |= WEST_LINE;
            }
            if row == 0 || (row == 40 && !east_half) || (row == 30 && east_half) {
                byte |= SOUTH_LINE;
            }
            bytes.push(byte);
        }
    }
    let mut grid = ParcelOverlayGrid::new(EDGE);
    if let Err(error) = grid.ingest_chunk(0, &bytes) {
        warn!("minimap specimen: the sample parcel overlay did not fit: {error}");
    }
    grid
}

#[cfg(test)]
mod tests {
    use super::{
        COMPASS_MINOR, COMPASS_POINTS, COND_MANY_AVATARS, COND_ONE_AVATAR, DotPalette, MARK_COLORS,
        MINIMAP_ELEMENT, MINIMAP_MENU, MenuDef, MenuDynamicPick, MenuItemDef, MinimapMarks,
        MinimapState, ObjectLayerInput, ObjectPose, ObjectSample, SLOT_PROFILES, avatar_color,
        handle_minimap_profile_picks, location_reached, phantom_alpha, range_metres,
    };
    use crate::intents::OpenAvatarProfile;
    use crate::minimap_math::{FLAG_YOU_OWNER, ObjectAccents};
    use crate::social::{FriendsModel, MuteModel};
    use crate::world_api::AvatarState;
    use bevy::prelude::*;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{
        AgentKey, Friend, FriendKey, FriendRights, MuteEntry, MuteFlags, MuteType, Uuid,
    };

    /// With no water surface in the app at all — the sea levels belong to
    /// `WaterPlugin`, which the minimap does not pull in — every object is
    /// measured against the grid's default sea level, the same answer a region
    /// that has not handshaked yet gets.
    #[test]
    fn water_height_falls_back_to_the_grid_default() {
        use super::{DEFAULT_WATER_HEIGHT, region_water_height};

        let height = region_water_height(None, 256_128.0, 256_128.0);
        assert!(
            (height - DEFAULT_WATER_HEIGHT).abs() < 1.0e-6,
            "fell back to {height} m, not the grid default"
        );
    }

    /// A tracked location is "reached" only within the arrival radius (3 m),
    /// horizontally — the trigger to clear a double-click-teleport beacon so it
    /// does not linger as a red ghost dot.
    #[test]
    fn location_reached_within_arrival_radius() {
        // Right on it, and just inside 3 m, count as reached.
        assert!(location_reached(1000.0, 1000.0, 1000.0, 1000.0));
        assert!(location_reached(1002.0, 1000.0, 1000.0, 1000.0));
        assert!(location_reached(1000.0, 1002.9, 1000.0, 1000.0));
        // Beyond 3 m is not reached (a beacon a few metres away stays lit).
        assert!(!location_reached(1005.0, 1000.0, 1000.0, 1000.0));
        assert!(!location_reached(1000.0, 1000.0, 1010.0, 1010.0));
    }

    /// The palette's built-in fallbacks and [`minimap_math`]'s reference
    /// constants are the same six colours. They live apart because the colour
    /// bridge is in `sl-viewer-ui-core` and the map maths in `sl-viewer-kit`,
    /// neither of which depends on the other; this crate sees both, so this is
    /// where the two can be held together. A skin that defines only some of the
    /// tokens leaves the rest resolving to the bridge's fallback, which is the
    /// case that would otherwise drift unnoticed.
    #[test]
    fn the_palette_fallbacks_are_the_reference_constants() {
        // No settings store: every entry resolves to its table fallback.
        let fallbacks = DotPalette::from_settings(None);
        assert_eq!(fallbacks, DotPalette::default());
    }

    /// The dot colour follows the reference's classification order: a
    /// context-menu mark first, then friend, then blocked, then Linden, then the
    /// base colour. Blocking someone is the branch the minimap had no answer
    /// for until the viewer mirrored the mute list.
    #[test]
    fn a_blocked_resident_greys_their_dot_unless_they_are_a_friend() {
        let stranger = AgentKey::from(Uuid::from_u128(0x5747));
        let linden = AgentKey::from(Uuid::from_u128(0x11DE));
        let friend = AgentKey::from(Uuid::from_u128(0xF11E));
        let marked = AgentKey::from(Uuid::from_u128(0x3A4C));

        let mut avatars = AvatarState::default();
        avatars.note_legacy_name(linden, "Helpful Linden");

        let mut friends = FriendsModel::default();
        friends.note_friends(&[Friend {
            id: FriendKey::from(friend.uuid()),
            rights_granted: FriendRights(0),
            rights_received: FriendRights(0),
        }]);

        // Everyone above is blocked, so each assertion below measures its own
        // branch against the grey rather than against an absent mute list.
        let mut mutes = MuteModel::default();
        mutes.replace(
            [stranger, linden, friend, marked]
                .into_iter()
                .map(|agent| MuteEntry {
                    id: agent.uuid(),
                    name: String::new(),
                    mute_type: MuteType::Agent,
                    flags: MuteFlags::default(),
                })
                .collect(),
        );

        let mut marks = MinimapMarks::default();
        marks.mark(&[marked], [1, 2, 3, 255]);

        // A palette whose entries are distinguishable from one another, so a
        // wrong branch cannot pass by coincidence — and deliberately not the
        // reference values, which would let the classification silently read a
        // hardcoded constant instead of the palette it was handed.
        let palette = DotPalette {
            base: [10, 0, 0, 255],
            friend: [20, 0, 0, 255],
            muted: [30, 0, 0, 255],
            own: [40, 0, 0, 255],
            linden: [50, 0, 0, 255],
            track: [60, 0, 0, 255],
        };

        let color = |agent| {
            avatar_color(
                agent,
                Some(&friends),
                Some(&mutes),
                &avatars,
                &marks,
                &palette,
            )
        };
        assert_eq!(color(stranger), palette.muted, "blocked stranger");
        assert_eq!(color(linden), palette.muted, "blocked before Linden");
        assert_eq!(color(friend), palette.friend, "friend before blocked");
        assert_eq!(color(marked), [1, 2, 3, 255], "a mark wins over every one");

        // Without a mute list at all, the same avatars keep their old colours —
        // so the grey above is the block and not a mislaid classification.
        let unblocked =
            |agent| avatar_color(agent, Some(&friends), None, &avatars, &marks, &palette);
        assert_eq!(unblocked(stranger), palette.base);
        assert_eq!(unblocked(linden), palette.linden);
    }

    /// Collect every action string reachable from a menu.
    fn collect_actions(menu: &MenuDef, out: &mut Vec<&'static str>) {
        for item in menu.items {
            match item {
                MenuItemDef::Command(command) => out.push(command.action),
                MenuItemDef::Submenu(submenu) | MenuItemDef::SubmenuWhen(submenu, _) => {
                    collect_actions(submenu, out);
                }
                // A dynamic submenu's lines carry no action string: a pick
                // reports its `(slot, index)` instead.
                MenuItemDef::DynamicSubmenu { .. } | MenuItemDef::Separator => {}
            }
        }
    }

    /// The actions [`super::handle_minimap_actions`] dispatches explicitly.
    const HANDLED: &[&str] = &[
        "profile",
        "im",
        "add-friend",
        "add-to-set",
        "add-to-set-multiple",
        "offer-teleport",
        "block",
        "start-tracking",
        "stop-tracking",
        "mark-clear",
        "mark-clear-all",
        "zoom-very-close",
        "zoom-close",
        "zoom-medium",
        "zoom-far",
        "toggle-objects",
        "toggle-physical",
        "toggle-scripted",
        "toggle-temp",
        "toggle-lines",
        "toggle-sale",
        "toggle-ring",
        "toggle-ring-whisper",
        "toggle-ring-say",
        "toggle-ring-shout",
        "north-at-top",
        "camera-at-top",
        "toggle-auto-center",
        "recenter",
    ];

    /// The avatar group has the reference's two shapes: the entries that act on
    /// *one* avatar appear only with exactly one dot under the cursor, the
    /// list and the file-them-all entry only with several.
    #[test]
    fn the_avatar_entries_split_by_how_many_are_under_the_cursor() {
        let single: Vec<&str> = MINIMAP_MENU
            .items
            .iter()
            .filter_map(|item| match item {
                MenuItemDef::Command(command) if command.visible_when == Some(COND_ONE_AVATAR) => {
                    Some(command.action)
                }
                MenuItemDef::SubmenuWhen(submenu, COND_ONE_AVATAR) => Some(submenu.label_key),
                _other => None,
            })
            .collect();
        assert_eq!(
            single,
            vec!["profile", "menu-minimap-more-options"],
            "the single-avatar entries stand down when several are in range"
        );
        let many: Vec<&str> = MINIMAP_MENU
            .items
            .iter()
            .filter_map(|item| match item {
                MenuItemDef::Command(command)
                    if command.visible_when == Some(COND_MANY_AVATARS) =>
                {
                    Some(command.action)
                }
                MenuItemDef::DynamicSubmenu { slot, .. } => Some(slot),
                _other => None,
            })
            .collect();
        assert_eq!(
            many,
            vec![SLOT_PROFILES, "add-to-set-multiple"],
            "the list and the file-them-all entry are the multi-avatar shape"
        );
    }

    /// A **View Profiles** pick names its avatar by index into the snapshot the
    /// right-click kept — the line itself carries no key.
    #[test]
    fn a_profile_pick_opens_the_avatar_at_that_index() {
        let mut app = App::new();
        app.add_message::<MenuDynamicPick>()
            .add_message::<OpenAvatarProfile>()
            .add_systems(Update, handle_minimap_profile_picks);
        let mut state = MinimapState::default();
        state.menu.agents = (1..=3)
            .map(|id| AgentKey::from(Uuid::from_u128(id)))
            .collect();
        app.insert_resource(state);
        app.world_mut().write_message(MenuDynamicPick {
            element: MINIMAP_ELEMENT,
            slot: SLOT_PROFILES,
            index: 2,
        });
        app.update();
        let messages = app.world().resource::<Messages<OpenAvatarProfile>>();
        let mut cursor = messages.get_cursor();
        let opened: Vec<AgentKey> = cursor.read(messages).map(|open| open.agent).collect();
        assert_eq!(opened, vec![AgentKey::from(Uuid::from_u128(3))]);
    }

    #[test]
    fn every_menu_action_has_a_handler() {
        let mut actions = Vec::new();
        collect_actions(&MINIMAP_MENU, &mut actions);
        for action in actions {
            let handled = HANDLED.contains(&action)
                || super::action_named(action).is_some()
                || MARK_COLORS.iter().any(|(name, _color)| *name == action);
            assert!(handled, "menu action {action:?} has no handler arm");
        }
    }

    #[test]
    fn compass_tables_stay_aligned() {
        assert_eq!(COMPASS_POINTS.len(), COMPASS_MINOR.len());
        // The four cardinal points are never minor.
        for (index, (key, _angle)) in COMPASS_POINTS.iter().enumerate() {
            let is_diagonal = key.contains("-north-") || key.contains("-south-");
            assert_eq!(
                COMPASS_MINOR.get(index).copied(),
                Some(is_diagonal),
                "compass minor flag mismatched for {key}"
            );
        }
    }

    #[test]
    fn phantom_alpha_scales_percent() {
        assert_eq!(phantom_alpha(100), 255);
        assert_eq!(phantom_alpha(0), 0);
        assert_eq!(phantom_alpha(50), 127);
        assert_eq!(phantom_alpha(999), 255);
    }

    #[test]
    fn chat_ranges_clamp_to_sane_metres() {
        assert!((range_metres(20) - 20.0).abs() < f32::EPSILON);
        assert!((range_metres(-5) - 0.0).abs() < f32::EPSILON);
        assert!((range_metres(1_000_000) - 4096.0).abs() < f32::EPSILON);
    }

    /// A reference pose the stationary tests perturb.
    fn reference_pose() -> ObjectPose {
        ObjectPose {
            camera: (1000.0, 2000.0, 30.0),
            heading: 0.5,
            agent: Some((1001.0, 2001.0, 25.0)),
            regions: 4,
        }
    }

    #[test]
    fn stationary_when_pose_unchanged() {
        let pose = reference_pose();
        assert!(pose.is_stationary_from(&pose));
        // A sub-epsilon jitter is still stationary (avoids rebuild churn).
        let jittered = ObjectPose {
            camera: (1000.05, 2000.05, 30.05),
            heading: 0.505,
            ..pose
        };
        assert!(jittered.is_stationary_from(&pose));
    }

    #[test]
    fn real_movement_defeats_the_throttle() {
        let pose = reference_pose();
        // A metre of camera travel is a real move.
        let moved = ObjectPose {
            camera: (1001.0, 2000.0, 30.0),
            ..pose
        };
        assert!(!moved.is_stationary_from(&pose));
        // A new neighbour region must force a rebuild.
        let new_region = ObjectPose { regions: 5, ..pose };
        assert!(!new_region.is_stationary_from(&pose));
        // A turn past the heading epsilon must force a rebuild.
        let turned = ObjectPose {
            heading: 1.0,
            ..pose
        };
        assert!(!turned.is_stationary_from(&pose));
        // The avatar moving (even with the camera fixed) must force a rebuild.
        let agent_moved = ObjectPose {
            agent: Some((1005.0, 2001.0, 25.0)),
            ..pose
        };
        assert!(!agent_moved.is_stationary_from(&pose));
    }

    #[test]
    fn appearing_avatar_defeats_the_throttle() {
        let pose = reference_pose();
        let gained_agent = ObjectPose {
            agent: None,
            ..pose
        };
        // Gaining (or losing) a known avatar position is a mismatch, not close.
        assert!(!pose.is_stationary_from(&gained_agent));
        assert!(!gained_agent.is_stationary_from(&pose));
    }

    #[test]
    fn object_layer_plots_owned_object_centre() {
        // A single owned object at the capture centre must colour the middle of
        // the raster (the off-thread builder mirrors the old inline loop).
        let input = ObjectLayerInput {
            raster_size: 64,
            tpm: 1.0,
            accents: ObjectAccents {
                physical: false,
                scripted: false,
                temp_on_rez: false,
                phantom_alpha: 255,
            },
            max_radius: 16.0,
            objects: vec![ObjectSample {
                rel_east: 0.0,
                rel_north: 0.0,
                up: 30.0,
                flags: FLAG_YOU_OWNER,
                scale: [2.0, 2.0, 2.0],
                water_height: 20.0,
            }],
        };
        let raster = super::build_object_layer(&input);
        assert_eq!(raster.size, 64);
        // The centre texel is opaque; a far corner stays transparent.
        assert!(raster.get(32, 32)[3] > 0, "centre dot should be drawn");
        assert_eq!(raster.get(0, 0)[3], 0, "corner should stay clear");
    }

    #[test]
    fn empty_object_layer_is_transparent() {
        let input = ObjectLayerInput {
            raster_size: 32,
            tpm: 1.0,
            accents: ObjectAccents {
                physical: false,
                scripted: false,
                temp_on_rez: false,
                phantom_alpha: 255,
            },
            max_radius: 16.0,
            objects: Vec::new(),
        };
        let raster = super::build_object_layer(&input);
        assert!(raster.data.iter().all(|&byte| byte == 0));
    }

    /// The specimen's surface is a full frame from the live compositor: sized
    /// for its surface, with the terrain backdrop drawn rather than left void
    /// (the sample patches reach the live rasteriser) and the self marker in
    /// the own-avatar colour.
    #[test]
    fn the_specimen_surface_is_a_composited_frame() {
        let side = super::SPECIMEN_SURFACE_PX;
        let pixels = super::sample_minimap_surface(UVec2::splat(side));
        let expected = usize::try_from(side)
            .unwrap_or(0)
            .saturating_mul(usize::try_from(side).unwrap_or(0))
            .saturating_mul(4);
        assert_eq!(pixels.len(), expected);
        let texels = pixels.as_chunks::<4>().0;
        let void = texels
            .iter()
            .filter(|texel| **texel == super::VOID_COLOR)
            .count();
        assert!(
            void < texels.len() / 2,
            "{void} of {} texels are void: the sample terrain was not drawn",
            texels.len()
        );
        let own = DotPalette::default().own;
        assert!(
            texels.contains(&own),
            "the self marker is missing from the frame"
        );
    }

    /// The compass placement keeps every label inside the surface.
    #[test]
    fn compass_labels_sit_inside_the_surface() {
        let surface = Vec2::splat(200.0);
        let label = Vec2::new(12.0, 15.0);
        for index in 0..COMPASS_POINTS.len() {
            let placement = super::compass_label_placement(index, surface, label, 0.3);
            assert!(placement.is_some(), "compass point {index} was not placed");
            let Some(placement) = placement else {
                continue;
            };
            let bottom_right = placement.top_left + label;
            assert!(
                placement.top_left.cmpge(Vec2::ZERO).all() && bottom_right.cmple(surface).all(),
                "compass point {index} at {:?} leaves the surface",
                placement.top_left
            );
        }
        assert!(
            super::compass_label_placement(COMPASS_POINTS.len(), surface, label, 0.3).is_none()
        );
    }

    /// The compass label writes `a_still_minimap_leaves_the_compass_unchanged`
    /// saw in one frame.
    #[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Resource)]
    struct CompassChanges {
        /// Entities whose `Node` was marked changed.
        nodes: usize,
        /// Entities whose `Visibility` was marked changed.
        visibilities: usize,
    }

    /// Count this frame's `Node` and `Visibility` changes, replacing the last
    /// frame's count.
    fn count_compass_changes(
        nodes: Query<(), Changed<Node>>,
        visibilities: Query<(), Changed<Visibility>>,
        mut changes: ResMut<CompassChanges>,
    ) {
        *changes = CompassChanges {
            nodes: nodes.iter().count(),
            visibilities: visibilities.iter().count(),
        };
    }

    /// A minimap that neither turns nor resizes marks no compass label's
    /// `Node` or `Visibility` changed, and a resize across the diagonals'
    /// threshold hides the four diagonals once.
    #[test]
    fn a_still_minimap_leaves_the_compass_unchanged() {
        let mut app = App::new();
        app.init_resource::<MinimapState>()
            .init_resource::<CompassChanges>()
            .add_systems(Update, super::layout_minimap_compass)
            .add_systems(Last, count_compass_changes);
        let world = app.world_mut();
        let root = world.spawn(crate::ui::UiPanelShown(true)).id();
        // 256 px is room for the diagonals of a 15 px label, 128 px is not.
        let surface = world
            .spawn(bevy::ui::ComputedNode {
                size: Vec2::splat(256.0),
                unrounded_size: Vec2::splat(256.0),
                inverse_scale_factor: 1.0,
                ..bevy::ui::ComputedNode::default()
            })
            .id();
        let compass: [Entity; 8] = std::array::from_fn(|_| {
            world
                .spawn((
                    Node::default(),
                    bevy::ui::ComputedNode {
                        size: Vec2::new(12.0, 15.0),
                        unrounded_size: Vec2::new(12.0, 15.0),
                        inverse_scale_factor: 1.0,
                        ..bevy::ui::ComputedNode::default()
                    },
                    Visibility::Inherited,
                ))
                .id()
        });
        world.insert_resource(super::MinimapUi {
            root,
            surface,
            image: Handle::default(),
            compass,
            tooltip: Entity::PLACEHOLDER,
            tooltip_text: Entity::PLACEHOLDER,
        });
        let hidden = |app: &App| {
            compass
                .iter()
                .filter(|label| app.world().get::<Visibility>(**label) == Some(&Visibility::Hidden))
                .count()
        };

        // The first frame places the labels; the later ones leave them be.
        app.update();
        assert_eq!(hidden(&app), 0);
        assert!(
            compass.iter().all(|label| app
                .world()
                .get::<Node>(*label)
                .is_some_and(|node| matches!(node.left, Val::Px(_)))),
            "the first frame left a compass label unplaced"
        );
        for frame in 0..3 {
            app.update();
            assert_eq!(
                *app.world().resource::<CompassChanges>(),
                CompassChanges::default(),
                "still frame {frame} rewrote a compass label"
            );
        }

        // Shrinking the map moves the labels off the corner it is anchored to
        // and hides the four diagonals.
        if let Some(mut node) = app.world_mut().get_mut::<bevy::ui::ComputedNode>(surface) {
            node.size = Vec2::splat(128.0);
            node.unrounded_size = Vec2::splat(128.0);
        }
        app.update();
        assert_eq!(hidden(&app), 4);
        let resized = *app.world().resource::<CompassChanges>();
        assert_eq!(
            resized.visibilities, 4,
            "a resize hides the diagonals, and only them"
        );
        assert!(resized.nodes > 0, "a resize moved no compass label");
        app.update();
        assert_eq!(
            *app.world().resource::<CompassChanges>(),
            CompassChanges::default(),
            "a still frame after the resize rewrote a compass label"
        );
    }
}
