//! The world-map floater: pan and zoom across the whole grid with region tile
//! imagery, per-region info and item markers, and a region-name search.
//!
//! The reference viewer's world map (Firestorm `llfloaterworldmap.cpp` /
//! `llworldmapview.cpp` / `llworldmapmessage.cpp`, read-only reference) has two
//! zoom regimes: a grid-wide regime showing composited map tiles alone, and a
//! region-detail regime (tile level ≤ 3) that additionally requests per-region
//! map blocks (names, access, agent counts) and per-region item markers
//! (avatars, telehubs, land for sale, events). The same thresholds drive this
//! implementation (the pure math lives in [`crate::world_map_math`]).
//!
//! Tile imagery comes from the grid's map-tile service over HTTP through the
//! shared `sl-map-apis` fetch / disk cache on a worker thread
//! ([`crate::world_map_tiles`]); the base URL pairs per grid (login
//! `map-server-url`, then a region's `SimulatorFeatures`, then the Second
//! Life CDN for the main grid). The protocol side — `MapBlockRequest`,
//! `MapNameRequest`, `MapItemRequest` and their replies — is the long-done
//! `protocol-12` surface, reached through [`SlCommand`] / [`SlEvent`].
//!
//! Like the minimap, the surface is **one CPU-composited image** in a single
//! [`ImageNode`], recomposited only when an input changed; region-name labels
//! are a pooled set of `Text` nodes overlaid on the surface (text does not
//! rasterise into the image). Search results are rows in a side panel; picking
//! one recentres the map on that region.
//!
//! Single-clicking the map places the shared [`MapTracking`] beacon at the clicked
//! spot (the reference's world-map click → `LLTracker::trackLocation`, the easiest
//! way to set an in-world beacon) and selects the region (feeding the X/Y/Z fields
//! and the Teleport button). Double-clicking a region additionally **teleports**
//! there (`viewer-world-map-tracking-teleport`) through the shared
//! [`issue_teleport`] backend, so the map, minimap, and in-world double-click all
//! drive the same teleport + progress path.
//!
//! A friend or a landmark is tracked from the two combos over the search field
//! (the `track` module), an event or a parcel for sale by a click on its marker.

//!
//! A script's `llMapDestination` tracks a place too, and opens the map there
//! (the `script_destination` module).

mod script_destination;
mod track;

use std::collections::{HashMap, HashSet};

use bevy::asset::{RenderAssetUsages, uuid_handle};
use bevy::input_focus::InputFocus;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};
use bevy::text::{EditableText, FontCx, LayoutCx};
use bevy::ui::RelativeCursorPosition;
use bevy::ui::{Checked, InteractionDisabled};
use bevy::ui_widgets::{Activate, ValueChange};
use bevy::window::PrimaryWindow;
use bevy_flair::style::components::ClassList;
use sl_client_bevy::{
    Command, GlobalCoordinates, GridCoordinates, MapBlockBatch, MapBlockKind, MapItem, MapItemType,
    MapRegionInfo, MapRequestFlags, Maturity, RegionCoordinates, RegionHandle, SlCommand, SlEvent,
    SlIdentity, SlSessionEvent, Vector,
};
use sl_settings::{Scope, SettingValue};
use sl_types::map::RegionName;

use crate::clipboard::copy_to_clipboard;
use crate::floater::{
    DeferredFloaterContent, Floater, FloaterCaps, FloaterCommand, FloaterHandle, FloaterSpec,
    show_floater, spawn_floater,
};
use crate::i18n::{TransArgs, Translated, Translator};
use crate::intents::{BeginTeleportFlow, OpenWorldMap, TeleportTarget, issue_teleport};
use crate::inventory::inventory::{InventoryModel, LandmarkRequest};
use crate::menu::{MenuCommand, MenuDef, MenuItemDef, OpenContextMenu};
use crate::minimap::{moved_visibly, place_tooltip, set_shown};
use crate::minimap_math::{self, REGION_WIDTH_METRES, Rgba, Surface};
use crate::settings::{AccountContext, ViewerSettings};
use crate::social::{MapTracking, TrackTarget, TrackedPlace};
use crate::track_friend::TrackFriendPlugin;
use crate::ui::{UiPanelShown, UiRoot, UiScaffoldSystems, column};
use crate::ui_checkbox::{CheckboxSpec, spawn_checkbox};
use crate::ui_combo::{ComboChanged, ComboSystems, SetComboOptions};
use crate::ui_element::{ElementCx, UiAction};
use crate::ui_font::UiFont;
use crate::ui_search::{SearchFieldSpec, spawn_search_field};
use crate::ui_spawn::{self, ButtonKind, ButtonSpec, UiLabel};
use crate::ui_spinner::{SpinStep, SpinnerSpec, spawn_spinner};
use crate::ui_text::set_editor_text;
use crate::ui_text_input::{TextInputKind, TextInputSpec};
use crate::world_api::rlv_display::RlvDisplayFilter;
use crate::world_api::rlv_gate::RlvRefusals;
use crate::world_api::{AvatarState, MaturityCeiling, highest_shown_maturity};
use crate::world_map_math::{
    self, TileRaster, WorldMapView, tile_corner, tile_level, tile_span_regions,
};
use crate::world_map_tiles::{TileKey, TileState, WorldMapTiles};
use sl_viewer_ui_core::double_click::DoubleClickWindow;
use sl_viewer_ui_core::scrollbar::{ScrollTarget, spawn_scrollbar};
use sl_viewer_ui_core::semantic::LabelledBy;
use sl_viewer_ui_core::skin::{self, LIST_ROW_CLASS, SELECTED_CLASS, text_role};
use sl_viewer_ui_core::skin_palette::SkinPalette;
use sl_viewer_ui_widgets::ui_tab::TabViewport;

/// The `element` tag the world map attributes its [`UiAction`]s to.
pub(crate) const WORLD_MAP_ELEMENT: &str = "worldmap";

/// What one arrow step of the X / Y teleport coordinate does — the reference
/// `teleport_coordinate_x` / `_y` spinners: a metre, within the region the
/// location names (a teleport target's horizontal range here).
const COORD_HORIZONTAL_STEP: SpinStep = SpinStep::new(1.0, 0.0, 255.0, 0);

/// What one arrow step of the Z teleport coordinate does — the reference
/// `teleport_coordinate_z`: a metre, up to the height a location carries.
const COORD_HEIGHT_STEP: SpinStep = SpinStep::new(1.0, 0.0, 4095.0, 0);

/// The world-map floater's stable [`crate::floater::Floater::id`], the key the
/// openers (toolbar, menu bar) look the panel up by.
pub const WORLD_MAP_FLOATER_ID: &str = "worldmap";

/// The settings section every world-map setting registers under.
const WORLD_MAP_SECTION: &[&str] = &["worldmap"];

/// The map scale setting (pixels per 256 m region).
const SETTING_SCALE: &str = "WorldMapScale";

// The layer toggles the preferences floater binds controls to live in
// `sl-viewer-settings`, the layer beneath both this crate and the panel; the
// defaults and descriptions stay here. The unshared toggles below keep their
// names here, private to this module.
pub use sl_viewer_settings::keys::world_map::{
    SETTING_EVENTS, SETTING_INFOHUBS, SETTING_KEEP_OPEN, SETTING_LAND_SALE, SETTING_PEOPLE,
    SETTING_REGION_NAMES, SETTING_SCRIPTS_SHOW,
};

/// Layer toggle: Moderate event markers.
const SETTING_MATURE_EVENTS: &str = "WorldMapShowMatureEvents";

/// Layer toggle: Adult event markers.
const SETTING_ADULT_EVENTS: &str = "WorldMapShowAdultEvents";

/// Register every world-map setting (called from
/// [`crate::settings::ViewerSettings`]'s `FromWorld`).
pub fn register_settings(settings: &mut ViewerSettings) {
    settings.register_in(
        WORLD_MAP_SECTION,
        SETTING_SCALE,
        SettingValue::F32(world_map_math::WORLD_MAP_SCALE_DEFAULT),
        "setting-desc-WorldMapScale",
    );
    settings.register_in(
        WORLD_MAP_SECTION,
        SETTING_PEOPLE,
        SettingValue::Bool(true),
        "setting-desc-WorldMapShowPeople",
    );
    settings.register_in(
        WORLD_MAP_SECTION,
        SETTING_INFOHUBS,
        SettingValue::Bool(true),
        "setting-desc-WorldMapShowInfohubs",
    );
    settings.register_in(
        WORLD_MAP_SECTION,
        SETTING_LAND_SALE,
        SettingValue::Bool(true),
        "setting-desc-WorldMapShowLandForSale",
    );
    settings.register_in(
        WORLD_MAP_SECTION,
        SETTING_EVENTS,
        SettingValue::Bool(true),
        "setting-desc-WorldMapShowEvents",
    );
    settings.register_in(
        WORLD_MAP_SECTION,
        SETTING_MATURE_EVENTS,
        SettingValue::Bool(false),
        "setting-desc-WorldMapShowMatureEvents",
    );
    settings.register_in(
        WORLD_MAP_SECTION,
        SETTING_ADULT_EVENTS,
        SettingValue::Bool(false),
        "setting-desc-WorldMapShowAdultEvents",
    );
    settings.register_in(
        WORLD_MAP_SECTION,
        SETTING_REGION_NAMES,
        SettingValue::Bool(true),
        "setting-desc-WorldMapShowRegionNames",
    );
    settings.register_in(
        WORLD_MAP_SECTION,
        SETTING_KEEP_OPEN,
        SettingValue::Bool(false),
        "setting-desc-FSDoNotHideMapOnTeleport",
    );
    settings.register_in(
        WORLD_MAP_SECTION,
        SETTING_SCRIPTS_SHOW,
        SettingValue::Bool(true),
        "setting-desc-ScriptsCanShowUI",
    );
}

// ---------------------------------------------------------------------------
// Resources.
// ---------------------------------------------------------------------------

/// The world-map floater's entity handles.
#[derive(Resource)]
pub(crate) struct WorldMapUi {
    /// The floater root (carries [`UiPanelShown`]).
    root: Entity,
    /// The map surface node (the [`ImageNode`], the input target).
    surface: Entity,
    /// The composited surface image.
    image: Handle<Image>,
    /// The hover tooltip panel.
    tooltip: Entity,
    /// The hover tooltip's text node.
    tooltip_text: Entity,
    /// The search field (carries [`EditableText`]).
    search_field: Entity,
    /// The search-result rows' parent column.
    results: Entity,
    /// The selected-location readout line.
    location_text: Entity,
    /// The selected location's region-local X input field.
    field_x: Entity,
    /// The selected location's region-local Y input field.
    field_y: Entity,
    /// The selected location's altitude (Z) input field.
    field_z: Entity,
    /// The combo of friends to track.
    friends_combo: Entity,
    /// The combo of landmarks to track.
    landmarks_combo: Entity,
    /// The pooled region-name label nodes (wrapper, text), grown on demand.
    labels: Vec<(Entity, Entity)>,
}

/// A layer-filter checkbox: which setting it mirrors, and the [`UiAction`] a
/// toggle raises (the one the window's menu raises too).
#[derive(Component)]
struct WorldMapCheckbox {
    /// The action that flips the setting.
    action: &'static str,
    /// The `[worldmap]` setting the box shows.
    setting: &'static str,
    /// The setting's declared default.
    default: bool,
}

/// A search-result row: the region it recentres on when clicked.
#[derive(Component)]
struct WorldMapResultRow {
    /// The region's grid x.
    grid_x: u32,
    /// The region's grid y.
    grid_y: u32,
}

/// The line under the search field that says a search found nothing — the
/// reference list's comment text (`worldmap_results_none_found`). A fresh set
/// of results despawns it with the rows.
#[derive(Component)]
struct WorldMapResultsNote;

/// What the grid said about a cell a click asked about
/// ([`CellCheck::verdict`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CellVerdict {
    /// A region that is up: the click selects it and may teleport there.
    Region,
    /// No region, or one that is down: nothing to select or go to.
    Empty,
}

/// A click into a cell the map knows no region in, waiting on the grid.
///
/// The reference's world map does not take an unknown cell for a place: it
/// asks about the one cell with the null-sims flag
/// (`LLFloaterWorldMap::trackLocation` → `sendMapBlockRequest(…, true)`), shows
/// "Loading..." at the spot meanwhile and "Invalid Location" once the grid
/// names no region there, and tracks or teleports only once a region is
/// confirmed (`book/src/gridspec/world-map.md`: both grids answer such a
/// request with one nameless entry).
#[derive(Debug, Clone, Copy, PartialEq)]
struct CellCheck {
    /// The cell asked about (grid coordinates).
    cell: (u32, u32),
    /// The clicked spot, in global metres (east, north).
    spot: (f64, f64),
    /// The clicked spot, region-local.
    local: (u8, u8),
    /// A double-click asked to teleport there once the region is confirmed.
    teleport: bool,
    /// What the grid answered, or `None` while the answer is outstanding.
    verdict: Option<CellVerdict>,
}

/// One drawn marker, kept for hover hit-testing.
#[derive(Debug, Clone)]
struct MarkerInfo {
    /// The marker's surface position, in image pixels.
    view: Vec2,
    /// The item's own spot, in global metres (east, north).
    spot: (f64, f64),
    /// The item's kind.
    kind: MapItemType,
    /// The item's name.
    name: String,
    /// Type-specific context (agent count / parcel area / event id).
    extra: i32,
    /// Type-specific context (hub kind / sale price / event flags).
    extra2: i32,
}

/// The world-map data mirror: known regions, item layers, and the request
/// bookkeeping that keeps the map from re-asking every frame.
#[derive(Resource, Default)]
pub(crate) struct WorldMapModel {
    /// Known regions, keyed by grid coordinates.
    regions: HashMap<(u32, u32), MapRegionInfo>,
    /// Sent map-block request chunks → seconds timestamp.
    block_requests: HashMap<(u32, u32, u32, u32), f64>,
    /// Sent item requests (region handle, item-type code) → seconds timestamp.
    item_requests: HashMap<(u64, u32), f64>,
    /// Received items, keyed by (region handle, item-type code).
    items: HashMap<(u64, u32), Vec<MapItem>>,
    /// Bumped whenever regions or items change (a composite-stamp input).
    revision: u64,
}

/// Reads what the world map knows — the regions the grid named, the items it
/// reported, how its tiles fared: the reader the viewer registers for the
/// automation's world-map probe.
#[must_use]
pub fn world_map_readout(world: &mut World) -> sl_automation_proto::WorldMapReadout {
    use sl_automation_proto::{MapItemLayerReadout, MapItemReadout, MapRegionReadout};
    let mut readout = sl_automation_proto::WorldMapReadout::default();
    if let Some(model) = world.get_resource::<WorldMapModel>() {
        readout.regions = model
            .regions
            .iter()
            .filter_map(|((x, y), info)| {
                Some(MapRegionReadout {
                    name: info.name.as_ref()?.to_string(),
                    grid: [*x, *y],
                })
            })
            .collect();
        readout.regions.sort_by_key(|region| region.grid);
        readout.items = model
            .items
            .iter()
            .map(|((handle, code), items)| {
                let cell = GridCoordinates::from(RegionHandle(*handle));
                let agents = MapItemType::from_u32(*code) == MapItemType::AgentLocations;
                let width = f64::from(REGION_WIDTH_METRES);
                MapItemLayerReadout {
                    grid: [cell.x(), cell.y()],
                    kind: *code,
                    items: items
                        .iter()
                        .map(|item| MapItemReadout {
                            at: [
                                item.position.x() - f64::from(cell.x()) * width,
                                item.position.y() - f64::from(cell.y()) * width,
                            ],
                            extra: item.extra,
                            extra2: item.extra2,
                            // The same test `gather_markers` draws by.
                            drawn: !(agents && item.extra <= 0),
                        })
                        .collect(),
                }
            })
            .collect();
        readout.items.sort_by_key(|layer| (layer.grid, layer.kind));
    }
    if let Some(tiles) = world.get_resource::<WorldMapTiles>() {
        readout.tile_server = tiles.base_url().map(str::to_owned);
        (
            readout.tiles_ready,
            readout.tiles_pending,
            readout.tiles_absent,
        ) = tiles.counts();
    }
    readout
}

/// The region-name search's state: what was asked, what the grid finished,
/// and the rows the side panel shows.
#[derive(Debug, Default)]
struct MapSearch {
    /// The live search-field text (trimmed).
    query: String,
    /// `Enter` in the field or the Find button asked for a search.
    commit: bool,
    /// The last query sent to the grid: the search the result rows are for.
    sent: Option<String>,
    /// The texts of the searches the grid has finished since the last one was
    /// sent, lower-cased: the closing entry of a name search carries its text.
    ended: HashSet<String>,
    /// The current result rows (name, grid x, grid y).
    results: Vec<(String, u32, u32)>,
    /// The result list says the search found nothing.
    none_found: bool,
    /// The result rows must be rebuilt.
    dirty: bool,
    /// A text waiting to be put into the search field.
    fill: Option<String>,
}

impl MapSearch {
    /// Turn to a search for `name` that somebody else sent: the field and the
    /// result rows are about it from now on.
    fn take_over(&mut self, name: &str) {
        name.clone_into(&mut self.query);
        self.fill = Some(name.to_owned());
        self.sent = Some(name.to_owned());
        self.ended.clear();
        self.commit = false;
        self.dirty = true;
    }
}

/// The world-map floater's live view / interaction state.
#[derive(Resource)]
struct WorldMapState {
    /// The runtime scale (pixels per region); mirrored to the persisted
    /// setting, debounced by [`scale_save_timer`](Self::scale_save_timer).
    scale: f32,
    /// Whether [`scale`](Self::scale) was seeded from the setting yet.
    scale_loaded: bool,
    /// Seconds until the changed scale is written back, or `None`.
    scale_save_timer: Option<f32>,
    /// The view centre, in global metres (east, north).
    center: (f64, f64),
    /// Whether the map centred itself on the avatar once after login.
    centered: bool,
    /// This frame's world↔surface transform.
    view: WorldMapView,
    /// The composited image size, in pixels.
    surface_px: UVec2,
    /// Image pixels per logical pixel of the surface node.
    px_per_logical: f32,
    /// The cursor position over the surface, in image pixels.
    cursor: Option<Vec2>,
    /// The cursor position over the surface, in logical node pixels.
    cursor_node: Option<Vec2>,
    /// The own avatar's global position, once known.
    agent: Option<(f64, f64)>,
    /// The map-server base URL from `SimulatorFeatures`, when announced.
    features_map_url: Option<String>,
    /// Bumped when tile answers arrive (a composite-stamp input).
    tiles_revision: u64,
    /// The stamp of the last composited frame; recomposite when it changes.
    last_stamp: Option<WorldMapStamp>,
    /// The in-flight background compose, if any. At most one runs at a time —
    /// a stamp change while it runs coalesces into the next spawn.
    pending: Option<Task<Vec<u8>>>,
    /// The stamp the in-flight compose was spawned for, promoted to
    /// [`last_stamp`](Self::last_stamp) when its surface is applied.
    pending_stamp: Option<WorldMapStamp>,
    /// This frame's markers (hover hit-testing).
    markers: Vec<MarkerInfo>,
    /// The region-name search.
    search: MapSearch,
    /// The selected region (grid coordinates), if any.
    selected: Option<(u32, u32)>,
    /// The selection's region-local coordinates, parsed from the X/Y/Z fields.
    selected_local: (u8, u8, u16),
    /// Click-selected local coordinates waiting to be pushed into the fields.
    pending_local: Option<(u8, u8)>,
    /// The altitude of a tracked place waiting to be pushed into the Z field.
    pending_height: Option<u16>,
    /// Where what is tracked is, in global metres (east, north), once known.
    tracked: Option<(f64, f64)>,
    /// The cell and the region-local spot of what is tracked, as last selected.
    followed: Option<((u32, u32), (u8, u8))>,
    /// Centre the map on what is tracked once its place is known.
    show_tracked: bool,
    /// The cursor position at the last primary press (click-vs-drag test).
    press_cursor: Option<Vec2>,
    /// The time and cursor of the last single click, for double-click detection.
    last_click: Option<(f64, Vec2)>,
    /// The click into an unknown cell the grid is being asked about, or whose
    /// answer was that nothing is there.
    cell_check: Option<CellCheck>,
}

impl Default for WorldMapState {
    fn default() -> Self {
        Self {
            scale: world_map_math::WORLD_MAP_SCALE_DEFAULT,
            scale_loaded: false,
            scale_save_timer: None,
            center: (0.0, 0.0),
            centered: false,
            view: WorldMapView {
                center_east: 0.0,
                center_north: 0.0,
                scale: world_map_math::WORLD_MAP_SCALE_DEFAULT,
                size: Vec2::new(64.0, 64.0),
            },
            surface_px: UVec2::new(64, 64),
            px_per_logical: 1.0,
            cursor: None,
            cursor_node: None,
            agent: None,
            features_map_url: None,
            tiles_revision: 0,
            last_stamp: None,
            pending: None,
            pending_stamp: None,
            markers: Vec::new(),
            search: MapSearch::default(),
            selected: None,
            selected_local: (128, 128, 0),
            pending_local: None,
            pending_height: None,
            tracked: None,
            followed: None,
            show_tracked: false,
            press_cursor: None,
            last_click: None,
            cell_check: None,
        }
    }
}

/// Everything the composited image depends on, quantised.
#[derive(Debug, Clone, PartialEq)]
struct WorldMapStamp {
    /// The centre, in quarter-metre steps.
    center: (i64, i64),
    /// The scale, in 1/16 px steps.
    scale: i32,
    /// The image size.
    size: UVec2,
    /// The data revision (regions / items).
    data_revision: u64,
    /// The tile revision.
    tiles_revision: u64,
    /// The own-avatar marker position, in quarter-metre steps.
    agent: Option<(i64, i64)>,
    /// The tracked location, in quarter-metre steps.
    tracking: Option<(i64, i64)>,
    /// The layer toggles that pick markers.
    toggles: u32,
    /// The highest rating the account is shown, which the layers are held to.
    highest: Maturity,
    /// The selected location marker, in quarter-metre steps.
    selected: Option<(i64, i64)>,
    /// The beacon / selection colour the frame was drawn in, so retuning it in
    /// the skin (or per account) repaints instead of waiting for a pan.
    track_color: Rgba,
}

// ---------------------------------------------------------------------------
// Plugin and spawn.
// ---------------------------------------------------------------------------

/// The world-map plugin: the floater, the data mirror, the tile service, and
/// the per-frame pipeline.
#[derive(Debug)]
pub struct WorldMapPlugin;

impl Plugin for WorldMapPlugin {
    fn build(&self, app: &mut App) {
        // The viewer's clipboard is Bevy's `ClipboardPlugin`'s, already there
        // in the viewer. Wherever this plugin stands alone it gets a private
        // one, so `handle_world_map_actions` — which reads it — is not skipped
        // for a missing parameter, and a test never touches the OS clipboard.
        crate::clipboard::init_private_clipboard(app.world_mut());
        app.init_resource::<WorldMapState>()
            .init_resource::<WorldMapModel>()
            .init_resource::<WorldMapTiles>()
            .init_resource::<InventoryModel>()
            .init_resource::<script_destination::ScriptDestination>()
            .add_message::<OpenWorldMap>()
            .add_message::<FloaterCommand>()
            .add_message::<LandmarkRequest>()
            .add_message::<ComboChanged>()
            .add_message::<SetComboOptions>()
            .add_plugins(TrackFriendPlugin)
            .add_systems(Startup, spawn_world_map.after(UiScaffoldSystems::SpawnRoot))
            .add_systems(
                Update,
                (
                    handle_open_world_map,
                    ingest_world_map_events,
                    resolve_world_map_cell_check,
                    (
                        script_destination::follow_script_destinations,
                        track::pick_tracked,
                        track::follow_tracked,
                        track::fetch_landmark_folders,
                        track::fill_track_lists.before(ComboSystems::Apply),
                        track::close_on_teleport,
                    )
                        .chain(),
                    drive_world_map_view,
                    drive_world_map_location,
                    request_world_map_data,
                    apply_world_map_surface,
                    spawn_world_map_compose,
                    layout_world_map_labels,
                    update_world_map_hover,
                    enter_to_search_world_map,
                    drive_world_map_search,
                    refresh_world_map_checkboxes,
                    gate_world_map_checkboxes,
                    refresh_world_map_result_selection,
                    handle_world_map_actions,
                )
                    .chain(),
            );
    }
}

/// The floater's default content size, in logical pixels.
const DEFAULT_SIZE: Vec2 = Vec2::new(620.0, 600.0);

/// The smallest content size the resize grip allows.
const MIN_SIZE: Vec2 = Vec2::new(360.0, 260.0);

/// The side panel (search) width, in logical pixels.
const SIDE_WIDTH: f32 = 190.0;

/// The least height of the search results, in logical px.
const RESULTS_LEAST_HEIGHT: f32 = 64.0;

/// The tooltip / results font size.
const PANEL_FONT_SIZE: f32 = 12.0;

/// The region-name label font size.
const LABEL_FONT_SIZE: f32 = 11.0;

/// The most search-result rows shown.
const MAX_RESULTS: usize = 30;

/// The most region-name labels the pool grows to.
const MAX_LABELS: usize = 48;

/// The world-map floater's [`FloaterSpec`] — shared with the `FLOATERS`
/// registry, so the swept window is the one the viewer spawns.
///
/// Its [`position`](FloaterSpec::position) is the **no-window fallback**; the
/// live spawn (`spawn_world_map`) centres the map on the real window instead.
#[must_use]
pub fn world_map_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: WORLD_MAP_FLOATER_ID,
        title: String::from("World Map"),
        position: Vec2::new(120.0, 80.0),
        default_size: Some(DEFAULT_SIZE),
        min_size: Some(MIN_SIZE),
        dock_host: None,
        caps: FloaterCaps {
            resizable: true,
            minimizable: true,
            closable: true,
            dockable: false,
        },
    }
}

/// Startup: build the world-map floater — the surface image node with its
/// input observers and tooltip, and the search side panel.
fn spawn_world_map(
    mut commands: Commands,
    root: Res<UiRoot>,
    windows: Query<&Window, With<PrimaryWindow>>,
) {
    let mut spec = world_map_floater_spec();
    if let Ok(window) = windows.single() {
        spec.position = Vec2::new(
            ((window.width() - DEFAULT_SIZE.x) / 2.0).max(40.0),
            ((window.height() - DEFAULT_SIZE.y) / 2.0 - 40.0).max(40.0),
        );
    }
    let handle = spawn_floater(&mut commands, root.0, spec);
    commands
        .entity(handle.title_text)
        .insert(Translated::new("worldmap-floater-title"));
    let builder = commands.register_system(build_world_map_content);
    commands
        .entity(handle.root)
        .insert(DeferredFloaterContent { builder, handle });
}

/// First-open content build (see the chrome spawn above): the map surface and
/// the search side panel, ending with the [`WorldMapUi`] insert.
fn build_world_map_content(
    In(handle): In<FloaterHandle>,
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
) {
    let image = images.add(blank_surface(64, 64));
    let parts = spawn_world_map_content(
        &mut commands,
        handle.content,
        image.clone(),
        PANEL_FONT_SIZE,
    );
    commands.insert_resource(WorldMapUi {
        root: handle.root,
        surface: parts.surface,
        image,
        tooltip: parts.tooltip,
        tooltip_text: parts.tooltip_text,
        search_field: parts.search_field,
        results: parts.results,
        location_text: parts.location_text,
        field_x: parts.field_x,
        field_y: parts.field_y,
        field_z: parts.field_z,
        friends_combo: parts.friends_combo,
        landmarks_combo: parts.landmarks_combo,
        labels: Vec::new(),
    });
}

/// The world-map content's entities, as [`spawn_world_map_content`] built them.
#[derive(Debug, Clone)]
struct WorldMapParts {
    /// The map surface node (the [`ImageNode`], the input target).
    surface: Entity,
    /// The hover tooltip panel.
    tooltip: Entity,
    /// The hover tooltip's text node.
    tooltip_text: Entity,
    /// The search field (carries [`EditableText`]).
    search_field: Entity,
    /// The search-result rows' parent column.
    results: Entity,
    /// The selected-location readout line.
    location_text: Entity,
    /// The selected location's region-local X input field.
    field_x: Entity,
    /// The selected location's region-local Y input field.
    field_y: Entity,
    /// The selected location's altitude (Z) input field.
    field_z: Entity,
    /// The combo of friends to track.
    friends_combo: Entity,
    /// The combo of landmarks to track.
    landmarks_combo: Entity,
}

/// Build the world map's content into `content`: the map surface showing
/// `image` with its input observers and tooltip, and the side panel — the
/// search field and result list, the selected-location block and the layer
/// filters. Shared by the live floater and its gallery specimen.
fn spawn_world_map_content(
    commands: &mut Commands,
    content: Entity,
    image: Handle<Image>,
    font_size: f32,
) -> WorldMapParts {
    // The content row: the map surface (grows) and the search side panel.
    let content_row = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                column_gap: Val::Px(6.0),
                ..default()
            },
            Name::new("worldmap-content"),
            ChildOf(content),
        ))
        .id();

    let surface = commands
        .spawn((
            Node {
                flex_grow: 1.0,
                min_width: Val::Px(64.0),
                min_height: Val::Px(64.0),
                ..default()
            },
            // The image follows the node's size, never the other way round.
            ImageNode::new(image).with_mode(NodeImageMode::Stretch),
            RelativeCursorPosition::default(),
            Pickable {
                should_block_lower: true,
                is_hoverable: true,
            },
            Name::new("worldmap-surface"),
            ChildOf(content_row),
        ))
        .observe(on_world_map_press)
        .observe(on_world_map_click)
        .observe(on_world_map_drag)
        .observe(on_world_map_scroll)
        .observe(on_world_map_context)
        .id();

    // The shared skinned tip (`skin::tooltip_box`), so the map's hover card
    // looks like every other tooltip and cannot swallow the map's own drag.
    let tooltip = commands
        .spawn((
            skin::tooltip_box(),
            Visibility::Hidden,
            Name::new("worldmap-tooltip"),
            ChildOf(surface),
        ))
        .id();
    let tooltip_text = commands
        .spawn((
            Text::default(),
            UiFont::Sans.at(font_size),
            skin::tooltip_text(),
            Pickable::IGNORE,
            ChildOf(tooltip),
        ))
        .id();

    // The side panel: the lists of what to track, the search field and the
    // result rows, the selected location and the filters. A large font, long
    // translations or a low window make it taller than the window, and then
    // the panel scrolls, by a bar of its own beside it.
    let side_frame = commands
        .spawn((
            Node {
                flex_shrink: 0.0,
                min_height: Val::Px(0.0),
                ..default()
            },
            Name::new("worldmap-side-frame"),
            ChildOf(content_row),
        ))
        .id();
    let side = commands
        .spawn((
            Node {
                width: Val::Px(SIDE_WIDTH),
                flex_shrink: 0.0,
                min_height: Val::Px(0.0),
                overflow: Overflow::scroll_y(),
                ..column(Val::Px(6.0))
            },
            ScrollPosition::default(),
            TabViewport { vertical: true },
            Name::new("worldmap-side"),
            ChildOf(side_frame),
        ))
        .observe(on_side_scroll)
        .id();
    spawn_scrollbar(
        commands,
        side_frame,
        ScrollTarget::Container(side),
        Node::default(),
        "worldmap-side-scrollbar",
    );
    let (friends_combo, landmarks_combo) = track::spawn_track_combos(commands, side, font_size);
    // The field and its Find button: the reference's `location` editor and
    // `DoSearch` button, a search running on either (never as it is typed).
    let search_row = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                column_gap: Val::Px(4.0),
                row_gap: Val::Px(4.0),
                align_items: AlignItems::Center,
                // A long translation of "Find" wraps under the field.
                flex_wrap: FlexWrap::Wrap,
                ..default()
            },
            Name::new("worldmap-search-row"),
            ChildOf(side),
        ))
        .id();
    let search = spawn_search_field(
        commands,
        search_row,
        &SearchFieldSpec {
            font_size,
            min_width: SIDE_WIDTH - 64.0,
            placeholder: String::from("Search regions"),
            ..SearchFieldSpec::new(WORLD_MAP_ELEMENT)
        },
    );
    spawn_panel_button(
        commands,
        search_row,
        "worldmap-button-find",
        "find",
        font_size,
    );
    // The results and their scrollbar share a row that takes the side
    // panel's spare height, and never less than a few rows of it.
    let results_row = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                min_height: Val::Px(RESULTS_LEAST_HEIGHT),
                flex_direction: FlexDirection::Row,
                ..default()
            },
            Name::new("worldmap-results-row"),
            ChildOf(side),
        ))
        .id();
    let results = commands
        .spawn((
            Node {
                flex_grow: 1.0,
                min_width: Val::Px(0.0),
                min_height: Val::Px(0.0),
                overflow: Overflow::scroll_y(),
                ..column(Val::Px(2.0))
            },
            ScrollPosition::default(),
            Name::new("worldmap-results"),
            ChildOf(results_row),
        ))
        .observe(on_side_scroll)
        .id();
    spawn_scrollbar(
        commands,
        results_row,
        ScrollTarget::Container(results),
        Node::default(),
        "worldmap-results-scrollbar",
    );

    // The selected-location block: readout, X/Y/Z fields, action buttons.
    let location_text = commands
        .spawn((
            Text::default(),
            UiFont::Sans.at(font_size),
            text_role(SkinPalette::FALLBACK.text_primary),
            Name::new("worldmap-location"),
            ChildOf(side),
        ))
        .id();
    let coords_row = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                column_gap: Val::Px(4.0),
                row_gap: Val::Px(2.0),
                align_items: AlignItems::Center,
                // Three label + field pairs outgrow the side panel at a large
                // font: the pairs wrap onto a second line rather than spill.
                flex_wrap: FlexWrap::Wrap,
                ..default()
            },
            Name::new("worldmap-coords"),
            ChildOf(side),
        ))
        .id();
    let mut coord_fields: Vec<Entity> = Vec::new();
    for (label, initial, step) in [
        ("X", "128", COORD_HORIZONTAL_STEP),
        ("Y", "128", COORD_HORIZONTAL_STEP),
        ("Z", "0", COORD_HEIGHT_STEP),
    ] {
        // A pair wraps as one, so a label never ends a line its field starts.
        let pair = commands
            .spawn((
                Node {
                    column_gap: Val::Px(4.0),
                    align_items: AlignItems::Center,
                    ..default()
                },
                Name::new("worldmap-coord"),
                ChildOf(coords_row),
            ))
            .id();
        let caption = commands
            .spawn((
                Text::new(label),
                UiFont::Sans.at(font_size),
                text_role(SkinPalette::FALLBACK.text_muted),
                Pickable::IGNORE,
                ChildOf(pair),
            ))
            .id();
        // The axis letter names the field beside it.
        commands.entity(pair).insert(LabelledBy(caption));
        let field = spawn_spinner(
            commands,
            pair,
            &SpinnerSpec {
                input: TextInputSpec {
                    font_size,
                    width_glyphs: 4.0,
                    initial: initial.to_owned(),
                    max_characters: Some(4),
                    ..TextInputSpec::new(WORLD_MAP_ELEMENT, TextInputKind::NonNegativeInteger)
                },
                step,
            },
        )
        .field;
        coord_fields.push(field);
    }
    let (field_x, field_y, field_z) = match coord_fields.as_slice() {
        [x, y, z] => (*x, *y, *z),
        _other => (
            Entity::PLACEHOLDER,
            Entity::PLACEHOLDER,
            Entity::PLACEHOLDER,
        ),
    };
    let buttons_row = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                column_gap: Val::Px(4.0),
                row_gap: Val::Px(4.0),
                // Two long translations outgrow the side panel side by side:
                // the second button wraps under the first rather than spill.
                flex_wrap: FlexWrap::Wrap,
                ..default()
            },
            Name::new("worldmap-buttons"),
            ChildOf(side),
        ))
        .id();
    for (label_key, action) in [
        ("worldmap-button-teleport", "teleport-selected"),
        ("worldmap-button-copy-slurl", "copy-slurl"),
        ("worldmap-button-show-selection", "show-selection"),
        ("worldmap-button-clear", "clear"),
    ] {
        spawn_panel_button(commands, buttons_row, label_key, action, font_size);
    }

    // The layer-filter checkboxes (the reference's info-display toggles).
    let filters = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                ..column(Val::Px(2.0))
            },
            Name::new("worldmap-filters"),
            ChildOf(side),
        ))
        .id();
    for (label_key, action, setting, default) in [
        (
            "worldmap-layer-people",
            "toggle-people",
            SETTING_PEOPLE,
            true,
        ),
        (
            "worldmap-layer-infohubs",
            "toggle-infohubs",
            SETTING_INFOHUBS,
            true,
        ),
        (
            "worldmap-layer-land-sale",
            "toggle-land-sale",
            SETTING_LAND_SALE,
            true,
        ),
        (
            "worldmap-layer-events",
            "toggle-events",
            SETTING_EVENTS,
            true,
        ),
        (
            "worldmap-layer-mature-events",
            "toggle-mature-events",
            SETTING_MATURE_EVENTS,
            false,
        ),
        (
            "worldmap-layer-adult-events",
            "toggle-adult-events",
            SETTING_ADULT_EVENTS,
            false,
        ),
        (
            "worldmap-layer-region-names",
            "toggle-region-names",
            SETTING_REGION_NAMES,
            true,
        ),
    ] {
        spawn_layer_toggle(
            commands, filters, label_key, action, setting, default, font_size,
        );
    }

    WorldMapParts {
        surface,
        tooltip,
        tooltip_text,
        search_field: search.field,
        results,
        location_text,
        field_x,
        field_y,
        field_z,
        friends_combo,
        landmarks_combo,
    }
}

/// One labelled side-panel button emitting a [`UiAction`].
fn spawn_panel_button(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    action: &'static str,
    font_size: f32,
) {
    let button = ui_spawn::spawn_button(
        commands,
        parent,
        ButtonSpec::bordered(UiLabel::key(label_key), format!("worldmap-button:{action}"))
            .kind(ButtonKind::Headless)
            .tab_index(0)
            .padding(7.0, 3.0)
            .font_size(font_size)
            .layout(|node| {
                node.justify_content = JustifyContent::Center;
                node.flex_grow = 1.0;
            }),
    )
    .button;
    commands.entity(button).observe(
        move |_activate: On<Activate>, mut actions: MessageWriter<UiAction>| {
            actions.write(UiAction {
                element: WORLD_MAP_ELEMENT,
                action,
            });
        },
    );
}

/// One layer filter: the shared checkbox widget, captioned `label_key`, whose
/// toggle raises `action` through the shared [`UiAction`] dispatch — the path
/// the window's menu takes — and whose tick [`refresh_world_map_checkboxes`]
/// keeps on the setting. Returns the checkbox.
///
/// Named `worldmap-filter:<action>` like the menu's rows, so a harness finds
/// the filter by what it does.
fn spawn_layer_toggle(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    action: &'static str,
    setting: &'static str,
    default_on: bool,
    font_size: f32,
) -> Entity {
    let checkbox = spawn_checkbox(
        commands,
        parent,
        &CheckboxSpec {
            element: WORLD_MAP_ELEMENT,
            label: label_key.to_owned(),
            tab_index: 0,
            font_size,
            translate_label: true,
        },
    )
    .checkbox;
    commands
        .entity(checkbox)
        .insert((
            Name::new(format!("worldmap-filter:{action}")),
            WorldMapCheckbox {
                action,
                setting,
                default: default_on,
            },
        ))
        .observe(on_layer_toggle);
    if default_on {
        commands.entity(checkbox).insert(Checked);
    }
    checkbox
}

/// A layer filter was toggled — clicked, or `Space` on the focused box: flip
/// its setting through the same action the menu raises.
fn on_layer_toggle(
    change: On<ValueChange<bool>>,
    checkboxes: Query<&WorldMapCheckbox>,
    mut actions: MessageWriter<UiAction>,
) {
    if let Ok(checkbox) = checkboxes.get(change.source) {
        actions.write(UiAction {
            element: WORLD_MAP_ELEMENT,
            action: checkbox.action,
        });
    }
}

/// Keep each layer checkbox's tick on its setting — which the menu and the
/// checkbox itself both flip, so the store is the one truth.
fn refresh_world_map_checkboxes(
    settings: Res<ViewerSettings>,
    boxes: Query<(Entity, &WorldMapCheckbox, Has<Checked>)>,
    mut commands: Commands,
) {
    let store = settings.store();
    for (entity, checkbox, checked) in &boxes {
        let wanted = store.get_bool(checkbox.setting).unwrap_or(checkbox.default);
        if wanted && !checked {
            commands.entity(entity).insert(Checked);
        } else if !wanted && checked {
            commands.entity(entity).remove::<Checked>();
        }
    }
}

/// Disable the rated event layers' checkboxes above the highest rating the
/// account is shown, following a change of the preference. The reference hides
/// them and clears their settings; the choice is kept here, and counts again
/// once the preference allows it.
fn gate_world_map_checkboxes(
    settings: Res<ViewerSettings>,
    ceiling: Option<Res<MaturityCeiling>>,
    boxes: Query<(Entity, &WorldMapCheckbox, Has<InteractionDisabled>)>,
    mut commands: Commands,
) {
    let highest = highest_shown_maturity(Some(&settings), ceiling.as_deref());
    for (entity, checkbox, disabled) in &boxes {
        let rating = match checkbox.setting {
            SETTING_MATURE_EVENTS => Maturity::Mature,
            SETTING_ADULT_EVENTS => Maturity::Adult,
            _unrated => continue,
        };
        let allowed = rating.permitted_by(highest);
        if allowed && disabled {
            commands.entity(entity).remove::<InteractionDisabled>();
        } else if !allowed && !disabled {
            commands.entity(entity).insert(InteractionDisabled);
        }
    }
}

/// Open the floater centred on a requested global position (the minimap's
/// double-click "world map" hand-off, a link, a Show on Map). The window is
/// found by its id, as its content, and with it [`WorldMapUi`], is built only
/// on the first opening, which this may be.
fn handle_open_world_map(
    mut requests: MessageReader<OpenWorldMap>,
    mut state: ResMut<WorldMapState>,
    floaters: Query<(Entity, &Floater)>,
    mut panels: Query<&mut UiPanelShown>,
) {
    for request in requests.read() {
        state.center = (request.east, request.north);
        state.centered = true;
        show_floater(&floaters, &mut panels, WORLD_MAP_FLOATER_ID);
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

/// Fold map replies into the model (always running, so replies landing while
/// the floater is closed are not lost) and note the grid's tile base URL from
/// `SimulatorFeatures`.
fn ingest_world_map_events(
    mut events: MessageReader<SlEvent>,
    mut model: ResMut<WorldMapModel>,
    mut state: ResMut<WorldMapState>,
) {
    for event in events.read() {
        match &event.0 {
            SlSessionEvent::MapBlock(info) => {
                let key = (info.grid_coordinates.x(), info.grid_coordinates.y());
                let changed = model.regions.get(&key) != Some(info.as_ref());
                if changed {
                    model.regions.insert(key, info.as_ref().clone());
                    model.revision = model.revision.saturating_add(1);
                    state.search.dirty = true;
                }
            }
            SlSessionEvent::MapBlockBatch(batch) => {
                for block in &batch.blocks {
                    if block.kind() == MapBlockKind::Terminator {
                        let _new = state.search.ended.insert(search_key(&block.name));
                        state.search.dirty = true;
                    }
                }
                if let Some(check) = state.cell_check.as_mut()
                    && check.verdict.is_none()
                    && let Some(verdict) = cell_verdict(batch, check.cell)
                {
                    check.verdict = Some(verdict);
                }
            }
            SlSessionEvent::MapItems {
                item_type, items, ..
            } => {
                fold_items(&mut model.items, *item_type, items);
                model.revision = model.revision.saturating_add(1);
            }
            SlSessionEvent::SimulatorFeatures(features) => {
                if let Some(url) = features
                    .open_sim_extras
                    .as_ref()
                    .and_then(|extras| extras.map_server_url.as_ref())
                {
                    state.features_map_url = Some(url.as_str().to_owned());
                }
            }
            _other => {}
        }
    }
}

/// The `Access` byte of a region that is down (the reference's
/// `SIM_ACCESS_DOWN`): named, but not a place a click selects.
const ACCESS_DOWN: u8 = 254;

/// What a `MapBlockReply` says about `cell`, or `None` when it says nothing
/// about it: a region that is up, or no region — a nameless entry, or a
/// region that is down, as the reference's `LLWorldMap::insertRegion` tells
/// them apart.
fn cell_verdict(batch: &MapBlockBatch, cell: (u32, u32)) -> Option<CellVerdict> {
    let block = batch.blocks.iter().find(|block| {
        block.kind() != MapBlockKind::Terminator
            && (block.grid_coordinates.x(), block.grid_coordinates.y()) == cell
    })?;
    Some(
        if block.kind() == MapBlockKind::Region && block.access != ACCESS_DOWN {
            CellVerdict::Region
        } else {
            CellVerdict::Empty
        },
    )
}

/// A search text as the map compares it with the one a search's closing
/// entry carries: trimmed and lower-cased (both grids ignore case).
fn search_key(text: &str) -> String {
    text.trim().to_lowercase()
}

/// Act on a cell check the grid has answered: a region is tracked (and gone
/// to, when a double-click asked), as the reference's `processMapBlockReply`
/// does once the tracked spot turns out valid. An empty cell's check stays,
/// so the readout can say the spot is no place.
fn resolve_world_map_cell_check(
    mut state: ResMut<WorldMapState>,
    model: Res<WorldMapModel>,
    mut tracking: ResMut<MapTracking>,
    mut commands: MessageWriter<SlCommand>,
    mut begin: MessageWriter<BeginTeleportFlow>,
    mut rlv: RlvRefusals,
) {
    let Some(check) = state.cell_check else {
        return;
    };
    if check.verdict != Some(CellVerdict::Region) {
        return;
    }
    state.cell_check = None;
    let (east, north) = check.spot;
    tracking.target = Some(TrackTarget::Location {
        east,
        north,
        up: f32::from(state.selected_local.2),
    });
    if check.teleport {
        let look_at = map_look_at(state.agent, east, north);
        teleport_to_spot(
            (&mut commands, &mut begin),
            &mut rlv,
            &model,
            check.cell,
            check.local,
            look_at,
        );
    }
}

/// Teleport to a clicked spot of `cell` (altitude 0 → the destination ground,
/// which is all the map knows), labelled with the region's name once known.
fn teleport_to_spot(
    (commands, begin): (
        &mut MessageWriter<SlCommand>,
        &mut MessageWriter<BeginTeleportFlow>,
    ),
    rlv: &mut RlvRefusals,
    model: &WorldMapModel,
    cell: (u32, u32),
    local: (u8, u8),
    look_at: Vector,
) {
    let (grid_x, grid_y) = cell;
    let label = model
        .regions
        .get(&cell)
        .and_then(|info| info.name.as_ref().map(ToString::to_string))
        .unwrap_or_else(|| format!("({grid_x}, {grid_y})"));
    let region_handle = RegionHandle::from_grid(grid_x, grid_y);
    let position = RegionCoordinates::new(f32::from(local.0), f32::from(local.1), 0.0);
    if !rlv.check_teleport_to(region_handle, &position) {
        return;
    }
    issue_teleport(
        commands,
        begin,
        TeleportTarget {
            region_handle,
            position,
            look_at,
        },
        Some(label),
    );
}

/// Folds one `MapItemReply` into the item layers, keyed by the region each
/// item actually sits in.
///
/// Agent locations are a region's whole answer in one reply, so they replace
/// what was known about that region. Every other kind is added to: Second
/// Life answers a telehub or land-for-sale request for the whole grid, across
/// a few hundred replies in which one region's items are not together, and
/// OpenSim sends a region's telehub and land again with every agent-location
/// answer — so a reply is neither the whole of a region's layer nor new.
fn fold_items(
    layers: &mut HashMap<(u64, u32), Vec<MapItem>>,
    item_type: MapItemType,
    items: &[MapItem],
) {
    let code = item_type.to_u32();
    let mut grouped: HashMap<u64, Vec<MapItem>> = HashMap::new();
    for item in items {
        let Some(handle) = item.region_handle() else {
            continue;
        };
        grouped.entry(handle.0).or_default().push(item.clone());
    }
    for (handle, group) in grouped {
        if item_type == MapItemType::AgentLocations {
            layers.insert((handle, code), group);
            continue;
        }
        let layer = layers.entry((handle, code)).or_default();
        for item in group {
            if !layer.contains(&item) {
                layer.push(item);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Per-frame view state.
// ---------------------------------------------------------------------------

/// Scale a [`Vec2`] by a scalar without the glam `*` operator (the workspace
/// `arithmetic_side_effects` lint trips on operator arithmetic of
/// non-primitive types).
const fn vec2_scale(v: Vec2, s: f32) -> Vec2 {
    Vec2::new(v.x * s, v.y * s)
}

/// Where the world map reads the world, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): our own agent, the avatar
/// mirror, the terrain the grid is laid out from, and the transforms positions
/// are read through.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct WorldMapWorld<'w, 's> {
    /// Our own agent, the map's "you are here".
    identity: Res<'w, SlIdentity>,
    /// The avatar mirror, for the dots.
    avatars: Res<'w, AvatarState>,
    /// The terrain the region grid is laid out from.
    terrain: Res<'w, crate::world_api::TerrainState>,
    /// World transforms, for each dot's position.
    transforms: Query<'w, 's, &'static GlobalTransform>,
}

/// What says where the pointer is over the map, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the panel's laid-out box,
/// the cursor's position within it, and whether the panel is shown at all.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct WorldMapPointer<'w, 's> {
    /// The panel's laid-out box, which the cursor position is relative to.
    computed: Query<'w, 's, &'static ComputedNode>,
    /// Where the cursor is within it.
    cursors: Query<'w, 's, &'static RelativeCursorPosition>,
    /// Whether the panel is shown; a hidden map draws nothing.
    panels: Query<'w, 's, &'static UiPanelShown>,
}

/// The location bar's widgets, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the editable fields, the
/// labels beside them, and parley's two contexts a programmatic rewrite needs.
#[derive(bevy::ecs::system::SystemParam)]
struct LocationWidgets<'w, 's> {
    /// The coordinate fields.
    fields: Query<'w, 's, &'static mut EditableText>,
    /// The labels beside them.
    texts: Query<'w, 's, &'static mut Text>,
    /// Parley's font context, for a programmatic field rewrite.
    font_cx: ResMut<'w, FontCx>,
    /// Parley's layout context, likewise.
    layout_cx: ResMut<'w, LayoutCx>,
}

/// Who the map's fetches are made as, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the settings that gate the
/// tile fetch, our own agent, and the account context a tile URL is signed with.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct MapFetchAs<'w> {
    /// The settings that gate the tile fetch.
    settings: Res<'w, ViewerSettings>,
    /// Our own agent, the map's centre.
    identity: Res<'w, SlIdentity>,
    /// The account's entitlement, which the rated item layers are held to.
    ceiling: Option<Res<'w, MaturityCeiling>>,
    /// The account context a tile URL is signed with; absent before login.
    context: Option<Res<'w, AccountContext>>,
    /// Where this viewer caches the tiles; absent, they go to the temp dir.
    paths: Option<Res<'w, crate::paths::ViewerPaths>>,
}

/// What picks the item layers, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): their toggles, and the
/// account's entitlement, which the rated layers are held to.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct MapLayerChoice<'w> {
    /// The layer toggles, and the content rating preference.
    settings: Res<'w, ViewerSettings>,
    /// The account's entitlement; absent before login.
    ceiling: Option<Res<'w, MaturityCeiling>>,
}

/// The map's own model and tile cache, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct WorldMapData<'w> {
    /// The region records the map is drawn from.
    model: ResMut<'w, WorldMapModel>,
    /// The fetched map tiles.
    tiles: ResMut<'w, WorldMapTiles>,
}

/// The filter for the result list's lines: its rows and the "none found" note.
type ResultLines = Or<(With<WorldMapResultRow>, With<WorldMapResultsNote>)>;

/// The search box's widgets, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the query field with what
/// writing it takes, the panel's show / hide switch, and the result rows a
/// fresh search despawns.
#[derive(bevy::ecs::system::SystemParam)]
struct WorldMapSearchWidgets<'w, 's> {
    /// The search query field.
    fields: Query<'w, 's, &'static mut EditableText>,
    /// Parley's font context, for a programmatic field rewrite.
    font_cx: ResMut<'w, FontCx>,
    /// Parley's layout context, likewise.
    layout_cx: ResMut<'w, LayoutCx>,
    /// Whether the panel is shown; a hidden map searches nothing.
    panels: Query<'w, 's, &'static UiPanelShown>,
    /// The result rows (and the "none found" line) a fresh search despawns.
    rows: Query<'w, 's, Entity, ResultLines>,
}

/// The label layer's nodes, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the laid-out map box the
/// labels are placed within, the panel's show / hide switch, and each label's
/// box, visibility and text.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct MapLabels<'w, 's> {
    /// The laid-out boxes, for the map's own size.
    computed: Query<'w, 's, &'static ComputedNode>,
    /// Whether the panel is shown; a hidden map lays out nothing.
    panels: Query<'w, 's, &'static UiPanelShown>,
    /// Each label's box, positioned over its region.
    nodes: Query<'w, 's, &'static mut Node>,
    /// Its visibility.
    visibilities: Query<'w, 's, &'static mut Visibility>,
    /// Its text.
    texts: Query<'w, 's, &'static mut Text>,
}

/// Update the per-frame view state: seed the scale from its setting, size the
/// surface image to the node, read the cursor and the own avatar's position,
/// and centre the map once after login.
fn drive_world_map_view(
    ui: Option<Res<WorldMapUi>>,
    mut state: ResMut<WorldMapState>,
    mut settings: ResMut<ViewerSettings>,
    time: Res<Time>,
    world: WorldMapWorld,
    pointer: WorldMapPointer,
    mut images: ResMut<Assets<Image>>,
) {
    let WorldMapWorld {
        identity,
        avatars,
        terrain,
        transforms,
    } = world;
    let WorldMapPointer {
        computed,
        cursors,
        panels,
    } = pointer;
    let Some(ui) = ui else {
        return;
    };
    if !state.scale_loaded {
        if let Ok(scale) = settings.store().get_f32(SETTING_SCALE) {
            state.scale = world_map_math::clamp_world_scale(scale);
        }
        state.scale_loaded = true;
    }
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

    // The own avatar's global position (marker + initial centring).
    let origin = origin_global(terrain.origin().or(identity.region_handle));
    state.agent = identity
        .agent_id
        .and_then(|agent| avatars.root_entity_of(agent))
        .and_then(|entity| transforms.get(entity).ok())
        .map(|transform| {
            let sl = crate::coords::bevy_to_sl_vec(transform.translation());
            (origin.0 + f64::from(sl.x), origin.1 + f64::from(sl.y))
        });

    if !panels.get(ui.root).is_ok_and(|shown| shown.0) {
        return;
    }

    // Centre on the avatar (or the login region) once.
    if !state.centered {
        if let Some((east, north)) = state.agent {
            state.center = (east, north);
            state.centered = true;
        } else if let Some(handle) = identity.region_handle {
            let (east, north) = handle.global_coordinates();
            state.center = (
                f64::from(east) + f64::from(REGION_WIDTH_METRES) / 2.0,
                f64::from(north) + f64::from(REGION_WIDTH_METRES) / 2.0,
            );
            state.centered = true;
        }
    }

    // Surface sizing: match the composited image to the laid-out node, capped.
    if let Ok(node) = computed.get(ui.surface) {
        let size = node.size();
        let image_px = minimap_math::surface_image_size(size);
        if image_px.min_element() >= 16 && image_px != state.surface_px {
            state.surface_px = image_px;
            if images
                .insert(ui.image.id(), blank_surface(image_px.x, image_px.y))
                .is_err()
            {
                warn!("world map: could not resize the surface image");
            }
            state.last_stamp = None;
        }
        let logical = vec2_scale(size, node.inverse_scale_factor());
        state.px_per_logical = minimap_math::surface_px_per_logical(state.surface_px, logical);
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

    state.view = WorldMapView {
        center_east: state.center.0,
        center_north: state.center.1,
        scale: state.scale,
        size: Vec2::new(
            minimap_math::u32_to_f32(state.surface_px.x),
            minimap_math::u32_to_f32(state.surface_px.y),
        ),
    };
}

/// The scene origin's global coordinates in metres, as `f64`.
fn origin_global(origin: Option<RegionHandle>) -> (f64, f64) {
    let Some(origin) = origin else {
        return (0.0, 0.0);
    };
    let (east, north) = origin.global_coordinates();
    (f64::from(east), f64::from(north))
}

/// Keep the selected-location block in step: push a click-selected position
/// into the X/Y fields, parse the fields back into the selection state, and
/// refresh the readout line (region name once known, else grid coordinates).
fn drive_world_map_location(
    ui: Option<Res<WorldMapUi>>,
    mut state: ResMut<WorldMapState>,
    model: Res<WorldMapModel>,
    mut tracking: ResMut<MapTracking>,
    widgets: LocationWidgets,
    panels: Query<&UiPanelShown>,
    (translator, display, mut visibilities): (Translator, RlvDisplayFilter, Query<&mut Visibility>),
) {
    let LocationWidgets {
        mut fields,
        mut texts,
        mut font_cx,
        mut layout_cx,
    } = widgets;
    let Some(ui) = ui else {
        return;
    };
    if !panels.get(ui.root).is_ok_and(|shown| shown.0) {
        return;
    }
    // `@showloc` hides the coordinate fields
    // (`LLFloaterWorldMap::enableTeleportCoordsDisplay`).
    let location_shown = display.can_show_location();
    for field in [ui.field_x, ui.field_y, ui.field_z] {
        if let Ok(mut visibility) = visibilities.get_mut(field) {
            visibility.set_if_neq(if location_shown {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            });
        }
    }
    let (x, y) = state.pending_local.take().unzip();
    for (entity, value) in [
        (ui.field_x, x.map(u16::from)),
        (ui.field_y, y.map(u16::from)),
        (ui.field_z, state.pending_height.take()),
    ] {
        if let Some(value) = value
            && let Ok(mut editable) = fields.get_mut(entity)
        {
            set_editor_text(
                &mut editable,
                &value.to_string(),
                &mut font_cx,
                &mut layout_cx,
            );
        }
    }
    let parse = |entity: Entity, fields: &Query<&mut EditableText>, max: u32| -> Option<u32> {
        let field = fields.get(entity).ok()?;
        field
            .value()
            .to_string()
            .trim()
            .parse::<u32>()
            .ok()
            .map(|value| value.min(max))
    };
    let (old_x, old_y, old_z) = state.selected_local;
    let x = parse(ui.field_x, &fields, 255)
        .map_or(old_x, |value| u8::try_from(value).unwrap_or(u8::MAX));
    let y = parse(ui.field_y, &fields, 255)
        .map_or(old_y, |value| u8::try_from(value).unwrap_or(u8::MAX));
    let z = parse(ui.field_z, &fields, 4095)
        .map_or(old_z, |value| u16::try_from(value).unwrap_or(u16::MAX));
    state.selected_local = (x, y, z);
    // Keep the tracking beacon's altitude (the red/blue seam) in step with the Z
    // field, when the beacon is the selected location — the reference's map
    // altitude control moving the beacon up and down. Only the altitude of a
    // Location beacon at the selected spot is touched (an avatar track, or a beacon
    // set elsewhere, is left alone), and only when it actually changed.
    if let Some((grid_x, grid_y)) = state.selected
        && let Some(TrackTarget::Location { east, north, up }) = tracking.target
    {
        let selected_east = f64::from(grid_x) * f64::from(REGION_WIDTH_METRES) + f64::from(x);
        let selected_north = f64::from(grid_y) * f64::from(REGION_WIDTH_METRES) + f64::from(y);
        let new_up = f32::from(z);
        if (east - selected_east).abs() < BEACON_MATCH_METRES
            && (north - selected_north).abs() < BEACON_MATCH_METRES
            && (up - new_up).abs() > f32::EPSILON
        {
            tracking.target = Some(TrackTarget::Location {
                east,
                north,
                up: new_up,
            });
        }
    }
    // The readout: region name once its map block arrived, else coordinates —
    // or, for a click into a cell the grid is being asked about, what the
    // reference draws at the spot ("Loading...", "Invalid Location").
    let check = state
        .cell_check
        .filter(|check| state.selected == Some(check.cell));
    let line = match (state.selected, check.map(|check| check.verdict)) {
        (None, _) => translator.get("worldmap-location-none"),
        (Some(_), Some(None)) => translator.get("worldmap-location-loading"),
        (Some(_), Some(Some(CellVerdict::Empty))) => translator.get("worldmap-location-invalid"),
        // The location field reads as the hidden region under `@showloc`.
        (Some(_), Some(Some(CellVerdict::Region)) | None) if !location_shown => {
            display.hidden_texts().region
        }
        (Some(selected), Some(Some(CellVerdict::Region)) | None) => {
            location_readout(&model, selected, (x, y, z))
        }
    };
    if let Ok(mut text) = texts.get_mut(ui.location_text)
        && text.0 != line
    {
        text.0 = line;
    }
}

/// The selected-location readout: the region's name once its map block
/// arrived (else its grid coordinates), then the region-local position.
fn location_readout(model: &WorldMapModel, selected: (u32, u32), local: (u8, u8, u16)) -> String {
    let (grid_x, grid_y) = selected;
    let (x, y, z) = local;
    let name = model
        .regions
        .get(&(grid_x, grid_y))
        .and_then(|info| info.name.as_ref())
        .map_or_else(|| format!("({grid_x}, {grid_y})"), ToString::to_string);
    format!("{name} ({x}, {y}, {z})")
}

// ---------------------------------------------------------------------------
// Data requests (tiles, blocks, items).
// ---------------------------------------------------------------------------

/// How long a sent map-block chunk stays fresh before a visible chunk is
/// re-requested (agent counts drift), in seconds.
const BLOCK_REFRESH_SECONDS: f64 = 120.0;

/// How long a region's item layer stays fresh, in seconds.
const ITEM_REFRESH_SECONDS: f64 = 30.0;

/// How long the grid-wide item layers — everything but agent locations —
/// stay fresh, in seconds. Second Life answers land for sale with several
/// thousand items, so this is not asked for often.
const GRID_ITEM_REFRESH_SECONDS: f64 = 300.0;

/// The map-block request chunk edge, in regions: eight, so that a request
/// names the sixty-four regions the reference viewer keeps to. Second Life
/// answers no rectangle of more than 256 cells at all
/// (`book/src/gridspec/world-map.md`), and was measured only where regions
/// are sparse, so this stays well inside it.
const BLOCK_CHUNK: u32 = 8;

/// The most map-block chunks sent per frame.
const MAX_BLOCK_SENDS: usize = 4;

/// The most item requests sent per frame.
const MAX_ITEM_SENDS: usize = 12;

/// The most tiles requested per frame.
const MAX_TILE_REQUESTS: usize = 64;

/// The Second Life main-grid credential keys whose tile base URL falls back
/// to the public CDN when the grid announced none.
const AGNI_GRID_KEYS: [&str; 2] = ["agni", "secondlife"];

/// The effective tile base URL for this grid: a region's `SimulatorFeatures`
/// `map-server-url` wins, then the login response's, then the Second Life CDN
/// on the main grid; `None` disables tile fetching.
fn effective_base_url(
    features_url: Option<&str>,
    login_url: Option<&str>,
    grid: &str,
) -> Option<String> {
    if let Some(url) = features_url {
        return Some(url.to_owned());
    }
    if let Some(url) = login_url {
        return Some(url.to_owned());
    }
    let grid_lower = grid.to_lowercase();
    AGNI_GRID_KEYS
        .iter()
        .any(|key| grid_lower.contains(key))
        .then(|| sl_map_apis::map_tiles::DEFAULT_MAP_TILE_BASE_URL.to_owned())
}

/// Keep the map fed while it is open: run the tile service and request the
/// visible tiles, and — in the detail regime — the visible map blocks and the
/// enabled item layers.
fn request_world_map_data(
    ui: Option<Res<WorldMapUi>>,
    mut state: ResMut<WorldMapState>,
    data: WorldMapData,
    fetch_as: MapFetchAs,
    time: Res<Time>,
    panels: Query<&UiPanelShown>,
    mut commands: MessageWriter<SlCommand>,
) {
    let WorldMapData {
        mut model,
        mut tiles,
    } = data;
    let MapFetchAs {
        settings,
        identity,
        ceiling,
        context,
        paths,
    } = fetch_as;
    let Some(ui) = ui else {
        return;
    };
    // Tile answers keep arriving even while hidden (cheap; keeps reopen warm).
    if tiles.drain() {
        state.tiles_revision = state.tiles_revision.saturating_add(1);
    }
    if !panels.get(ui.root).is_ok_and(|shown| shown.0) {
        return;
    }

    // The tile service pairs with the grid's announced base URL.
    if let Some(context) = &context {
        let login_url = identity
            .map_server_url
            .as_ref()
            .map(|url| url.as_str().to_owned());
        if let Some(base_url) = effective_base_url(
            state.features_map_url.as_deref(),
            login_url.as_deref(),
            &context.grid,
        ) {
            let cache_dir = paths
                .as_ref()
                .and_then(|paths| paths.asset_cache_dir("maptiles"))
                .map_or_else(
                    || std::env::temp_dir().join("sl-client-maptiles"),
                    |dir| dir.join(&context.grid),
                );
            tiles.ensure_service(&base_url, cache_dir);
        }
    }

    let (min_x, max_x, min_y, max_y) = state.view.visible_grid_rect();
    let level = tile_level(state.scale);

    // Visible tiles at the current level.
    if tiles.running() {
        for (x, y) in
            world_map_math::tiles_in_rect(level, min_x, max_x, min_y, max_y, MAX_TILE_REQUESTS)
        {
            tiles.request(TileKey { level, x, y });
        }
    }

    if !world_map_math::detail_regime(state.scale) {
        return;
    }
    let now = time.elapsed_secs_f64();

    // Visible map blocks, chunked.
    let mut block_sends = 0_usize;
    for chunk in world_map_math::request_chunks(min_x, max_x, min_y, max_y, BLOCK_CHUNK, 64) {
        if block_sends >= MAX_BLOCK_SENDS {
            break;
        }
        let fresh = model
            .block_requests
            .get(&chunk)
            .is_some_and(|sent| now - sent < BLOCK_REFRESH_SECONDS);
        if fresh {
            continue;
        }
        model.block_requests.insert(chunk, now);
        commands.write(SlCommand(Command::RequestMapBlocks {
            min_x: chunk.0,
            max_x: chunk.1,
            min_y: chunk.2,
            max_y: chunk.3,
            flags: sl_client_bevy::MapRequestFlags(sl_client_bevy::MapRequestFlags::LAYER),
        }));
        block_sends = block_sends.saturating_add(1);
    }

    // Item layers.
    let store = settings.store();
    let highest = highest_shown_maturity(Some(&settings), ceiling.as_deref());
    let wanted: Vec<MapItemType> = [
        MapItemType::AgentLocations,
        MapItemType::Telehub,
        MapItemType::LandForSale,
        MapItemType::AdultLandForSale,
        MapItemType::PgEvent,
        MapItemType::MatureEvent,
        MapItemType::AdultEvent,
    ]
    .into_iter()
    .filter(|kind| layer_shown(*kind, store, highest))
    .collect();
    // Everything but agent locations is asked for once, of "the region I am
    // in", as the reference viewer does: Second Life answers for the whole
    // grid whichever region is named, and OpenSim for the agent's own.
    let mut item_sends = 0_usize;
    for item_type in wanted
        .iter()
        .filter(|item_type| **item_type != MapItemType::AgentLocations)
    {
        let code = item_type.to_u32();
        let fresh = model
            .item_requests
            .get(&(0, code))
            .is_some_and(|sent| now - sent < GRID_ITEM_REFRESH_SECONDS);
        if fresh {
            continue;
        }
        model.item_requests.insert((0, code), now);
        // The answer is the layer anew, in as many replies as it takes.
        model.items.retain(|(_region, kind), _items| *kind != code);
        model.revision = model.revision.saturating_add(1);
        commands.write(SlCommand(Command::RequestMapItems {
            item_type: *item_type,
            region_handle: RegionHandle(0),
        }));
        item_sends = item_sends.saturating_add(1);
    }
    if !wanted.contains(&MapItemType::AgentLocations) {
        return;
    }

    // Agent locations for the visible, known regions, region by region.
    let code = MapItemType::AgentLocations.to_u32();
    let visible_regions: Vec<RegionHandle> = model
        .regions
        .values()
        .filter(|info| {
            let (x, y) = (info.grid_coordinates.x(), info.grid_coordinates.y());
            x >= min_x && x <= max_x && y >= min_y && y <= max_y
        })
        .map(|info| info.region_handle)
        .collect();
    for handle in visible_regions {
        if item_sends >= MAX_ITEM_SENDS {
            break;
        }
        let key = (handle.0, code);
        let fresh = model
            .item_requests
            .get(&key)
            .is_some_and(|sent| now - sent < ITEM_REFRESH_SECONDS);
        if fresh {
            continue;
        }
        model.item_requests.insert(key, now);
        commands.write(SlCommand(Command::RequestMapItems {
            item_type: MapItemType::AgentLocations,
            region_handle: handle,
        }));
        item_sends = item_sends.saturating_add(1);
    }
}

// ---------------------------------------------------------------------------
// Compositing.
// ---------------------------------------------------------------------------

/// One resolved tile blit for a background compose: a visible tile's grid
/// corner plus the resident raster chosen for it (the tile itself, or the
/// nearest coarser-level tile while it loads).
struct TileBlit {
    /// The tile's south-west grid x.
    corner_x: u32,
    /// The tile's south-west grid y.
    corner_y: u32,
    /// The source raster's tile level.
    src_level: u8,
    /// The source raster's tile x at its level.
    src_x: u32,
    /// The source raster's tile y at its level.
    src_y: u32,
    /// The source raster's pixels (shared with the tile store).
    raster: std::sync::Arc<TileRaster>,
}

/// The owned inputs of one background compose: everything
/// [`run_world_map_compose`] draws, resolved to plain `Send` data on the
/// frame thread so the job never touches ECS state.
struct WorldMapComposeJob {
    /// The world↔surface transform of the composited frame.
    view: WorldMapView,
    /// The surface size, in pixels.
    surface_px: UVec2,
    /// Whether to draw the region-border grid (the detail regime).
    detail_grid: bool,
    /// The markers to draw.
    markers: Vec<MarkerInfo>,
    /// The tracking-beacon position (global metres), if tracking a location.
    tracked: Option<(f64, f64)>,
    /// The selected-location marker position (global metres), if any.
    selected: Option<(f64, f64)>,
    /// The own-avatar marker position (global metres), once known.
    agent: Option<(f64, f64)>,
    /// The resolved tile blits (per-tile best resident source).
    tiles: Vec<TileBlit>,
    /// The resolved beacon / selection colour (the shared minimap token).
    track_color: Rgba,
}

/// Kick off a background composite when any input changed. Gathers this
/// frame's markers first (always — they are hover hit-test data and must stay
/// current even without a recomposite), builds the change stamp, and on a
/// change snapshots every drawing input into an owned [`WorldMapComposeJob`]
/// rendered on the compute pool by [`run_world_map_compose`] — the full-
/// surface pixel work never runs on the frame thread. At most one compose is
/// in flight; a change that arrives while one runs coalesces into the next
/// spawn. The finished surface installs in [`apply_world_map_surface`].
fn spawn_world_map_compose(
    ui: Option<Res<WorldMapUi>>,
    mut state: ResMut<WorldMapState>,
    mut tiles: ResMut<WorldMapTiles>,
    model: Res<WorldMapModel>,
    choice: MapLayerChoice,
    panels: Query<&UiPanelShown>,
) {
    let MapLayerChoice { settings, ceiling } = choice;
    let Some(ui) = ui else {
        return;
    };
    if !panels.get(ui.root).is_ok_and(|shown| shown.0) {
        return;
    }
    let store = settings.store();
    let highest = highest_shown_maturity(Some(&settings), ceiling.as_deref());
    let toggles = layer_toggle_bits(store);

    // Gather this frame's markers (they are hit-test data and stamp input).
    let markers = gather_markers(&state.view, &model, store, highest);

    let tracked = state.tracked;
    // The world map shares the minimap's beacon token: it is the same beacon,
    // set from the same places, and two maps disagreeing about its colour would
    // be a skinning bug rather than a feature.
    let track_color = crate::minimap::track_color(Some(&settings));
    let stamp = WorldMapStamp {
        center: (quantise(state.center.0), quantise(state.center.1)),
        scale: minimap_math::round_i32(state.scale * 16.0),
        size: state.surface_px,
        data_revision: model.revision,
        tiles_revision: state.tiles_revision,
        agent: state
            .agent
            .map(|(east, north)| (quantise(east), quantise(north))),
        tracking: tracked.map(|(east, north)| (quantise(east), quantise(north))),
        toggles,
        highest,
        selected: selection_global(&state).map(|(east, north)| (quantise(east), quantise(north))),
        track_color,
    };
    // Coalesce: never queue a second compose while one is in flight, and skip
    // when nothing changed since the last applied frame.
    if state.pending.is_some() || state.last_stamp.as_ref() == Some(&stamp) {
        state.markers = markers;
        return;
    }

    let job = WorldMapComposeJob {
        view: state.view,
        surface_px: state.surface_px,
        detail_grid: world_map_math::detail_regime(state.scale),
        markers: markers.clone(),
        tracked,
        selected: selection_global(&state),
        agent: state.agent,
        tiles: collect_tile_blits(&state.view, tiles.as_mut()),
        track_color,
    };
    let task = AsyncComputeTaskPool::get().spawn(async move { run_world_map_compose(&job) });
    state.pending = Some(task);
    state.pending_stamp = Some(stamp);
    state.markers = markers;
}

/// Render one compose job into an RGBA surface buffer: the void fill, the
/// tile backdrop, region-border grid lines in the detail regime, the enabled
/// marker layers, the shared tracking beacon, the selection marker, and the
/// own-avatar marker. Pure pixel work over owned data — runs on the compute
/// pool.
fn run_world_map_compose(job: &WorldMapComposeJob) -> Vec<u8> {
    let width = job.surface_px.x;
    let height = job.surface_px.y;
    let mut data = vec![
        0u8;
        usize::try_from(width)
            .unwrap_or(0)
            .saturating_mul(usize::try_from(height).unwrap_or(0))
            .saturating_mul(4)
    ];
    fill(&mut data, world_map_math::COLOR_MAP_VOID);

    blit_tiles(&mut data, &job.view, job.surface_px, &job.tiles);

    let mut surface = Surface {
        width,
        height,
        data: &mut data,
    };

    // Region-border grid lines in the detail regime.
    if job.detail_grid {
        draw_region_grid(&mut surface, &job.view);
    }

    // Markers.
    for marker in &job.markers {
        draw_marker(&mut surface, marker);
    }

    // The shared tracking beacon (set by the minimap today).
    if let Some((east, north)) = job.tracked {
        let position = job.view.view_from_global(east, north);
        minimap_math::draw_tracking(&mut surface, position, job.track_color);
    }

    // The selected-location marker: a thin ring with a centre dot, in the
    // beacon's colour but not the beacon's shape — the beacon is a fat hollow
    // ring, and the two are told apart the same way an avatar dot is.
    if let Some((east, north)) = job.selected {
        let position = job.view.view_from_global(east, north);
        minimap_math::draw_ring(
            &mut surface,
            position.x,
            position.y,
            6.0,
            1.8,
            job.track_color,
        );
        minimap_math::draw_disc(&mut surface, position.x, position.y, 2.0, job.track_color);
    }

    // The own-avatar marker.
    if let Some((east, north)) = job.agent {
        let position = job.view.view_from_global(east, north);
        minimap_math::draw_ring(
            &mut surface,
            position.x,
            position.y,
            5.0,
            1.5,
            [255, 255, 255, 230],
        );
        minimap_math::draw_disc(
            &mut surface,
            position.x,
            position.y,
            3.5,
            world_map_math::COLOR_MAP_SELF,
        );
    }

    data
}

/// Install a finished background composite into the map image and promote its
/// stamp. Cheap: it takes [`Assets<Image>`] only for the O(1) buffer move, so
/// it never stalls the frame.
fn apply_world_map_surface(
    ui: Option<Res<WorldMapUi>>,
    mut state: ResMut<WorldMapState>,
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
        // The image can be resized between a compose being spawned and
        // finishing, leaving this buffer sized for the *old* surface. Writing
        // it would desync the pixel data from the texture descriptor, so only
        // upload when the sizes still match; otherwise drop the stale render
        // and let the next spawn redraw at the new size (its stamp differs,
        // so it re-spawns immediately).
        let expected = image.data.as_ref().map_or(0, Vec::len);
        if data.len() == expected {
            image.data = Some(data);
            state.last_stamp = stamp;
        }
    }
}

/// Quantise a global metre coordinate to quarter-metre steps for the stamp.
fn quantise(value: f64) -> i64 {
    let scaled = (value * 4.0).clamp(-9.0e15, 9.0e15);
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "clamped to well inside i64 just above"
    )]
    let out = scaled as i64;
    out
}

/// The selection's global position (metres east, north), if a location is
/// selected.
fn selection_global(state: &WorldMapState) -> Option<(f64, f64)> {
    let (grid_x, grid_y) = state.selected?;
    let (x, y, _z) = state.selected_local;
    let region_width = f64::from(REGION_WIDTH_METRES);
    Some((
        f64::from(grid_x) * region_width + f64::from(x),
        f64::from(grid_y) * region_width + f64::from(y),
    ))
}

/// The enabled layer toggles as a stamp bitmask.
fn layer_toggle_bits(store: &sl_settings::SettingsStore) -> u32 {
    let mut bits = 0_u32;
    for (index, (setting, default)) in [
        (SETTING_PEOPLE, true),
        (SETTING_INFOHUBS, true),
        (SETTING_LAND_SALE, true),
        (SETTING_EVENTS, true),
        (SETTING_MATURE_EVENTS, false),
        (SETTING_ADULT_EVENTS, false),
        (SETTING_REGION_NAMES, true),
    ]
    .iter()
    .enumerate()
    {
        if store.get_bool(setting).unwrap_or(*default) {
            bits |= 1_u32 << u32::try_from(index).unwrap_or(0);
        }
    }
    bits
}

/// Fill an RGBA byte buffer with one colour.
fn fill(data: &mut [u8], color: Rgba) {
    for texel in data.as_chunks_mut::<4>().0 {
        *texel = color;
    }
}

/// Resolve every visible tile's best resident raster — the tile itself, or
/// the nearest coarser-level tile already resident while it loads. Runs on
/// the frame thread because the [`WorldMapTiles::state`] probes also bump the
/// store's residency LRU; the heavy per-pixel blit happens off-thread in
/// [`blit_tiles`], from the `Arc` clones collected here.
fn collect_tile_blits(view: &WorldMapView, tiles: &mut WorldMapTiles) -> Vec<TileBlit> {
    let level = tile_level(view.scale);
    let (min_x, max_x, min_y, max_y) = view.visible_grid_rect();
    let mut blits = Vec::new();
    for (corner_x, corner_y) in
        world_map_math::tiles_in_rect(level, min_x, max_x, min_y, max_y, 256)
    {
        // The best resident source for this tile: itself, else coarser levels.
        let mut probe_level = level;
        while probe_level <= world_map_math::MAX_TILE_LEVEL {
            let (px, py) = tile_corner(probe_level, corner_x, corner_y);
            if let Some(TileState::Ready(raster)) = tiles.state(TileKey {
                level: probe_level,
                x: px,
                y: py,
            }) {
                blits.push(TileBlit {
                    corner_x,
                    corner_y,
                    src_level: probe_level,
                    src_x: px,
                    src_y: py,
                    raster,
                });
                break;
            }
            probe_level = probe_level.saturating_add(1);
        }
    }
    blits
}

/// Draw the tile backdrop from the pre-resolved blits (part of the background
/// compose job).
fn blit_tiles(data: &mut [u8], view: &WorldMapView, surface_px: UVec2, blits: &[TileBlit]) {
    let level = tile_level(view.scale);
    let span = tile_span_regions(level);
    let region_width = f64::from(REGION_WIDTH_METRES);
    for blit in blits {
        // The tile's view rectangle (top edge = its north edge).
        let tile_min_east = f64::from(blit.corner_x) * region_width;
        let tile_max_north = f64::from(blit.corner_y.saturating_add(span)) * region_width;
        let top_left = view.view_from_global(tile_min_east, tile_max_north);
        let extent = f64::from(span) * region_width * f64::from(view.pixels_per_metre());
        let x0 = minimap_math::round_i32(top_left.x).max(0);
        let y0 = minimap_math::round_i32(top_left.y).max(0);
        let x1 = minimap_math::round_i32(top_left.x + world_map_math::narrow_f64(extent))
            .min(i32::try_from(surface_px.x).unwrap_or(i32::MAX));
        let y1 = minimap_math::round_i32(top_left.y + world_map_math::narrow_f64(extent))
            .min(i32::try_from(surface_px.y).unwrap_or(i32::MAX));
        let mut y = y0;
        while y < y1 {
            let mut x = x0;
            while x < x1 {
                let pixel = Vec2::new(
                    minimap_math::i32_to_f32(x) + 0.5,
                    minimap_math::i32_to_f32(y) + 0.5,
                );
                let (east, north) = view.global_from_view(pixel);
                let texel = blit
                    .raster
                    .sample(blit.src_level, blit.src_x, blit.src_y, east, north);
                if texel[3] > 0 {
                    let offset = usize::try_from(y)
                        .unwrap_or(0)
                        .saturating_mul(usize::try_from(surface_px.x).unwrap_or(0))
                        .saturating_add(usize::try_from(x).unwrap_or(0))
                        .saturating_mul(4);
                    if let Some(slot) = data.get_mut(offset..offset.saturating_add(4)) {
                        slot.copy_from_slice(&[texel[0], texel[1], texel[2], 255]);
                    }
                }
                x = x.saturating_add(1);
            }
            y = y.saturating_add(1);
        }
    }
}

/// Draw the region-border grid lines across the surface.
fn draw_region_grid(surface: &mut Surface<'_>, view: &WorldMapView) {
    let (min_x, max_x, min_y, max_y) = view.visible_grid_rect();
    let region_width = f64::from(REGION_WIDTH_METRES);
    let mut grid_x = min_x;
    while grid_x <= max_x.saturating_add(1) {
        let x = view
            .view_from_global(f64::from(grid_x) * region_width, view.center_north)
            .x;
        world_map_math::draw_vline(surface, x, world_map_math::COLOR_MAP_GRID_LINE);
        let Some(next) = grid_x.checked_add(1) else {
            break;
        };
        grid_x = next;
    }
    let mut grid_y = min_y;
    while grid_y <= max_y.saturating_add(1) {
        let y = view
            .view_from_global(view.center_east, f64::from(grid_y) * region_width)
            .y;
        world_map_math::draw_hline(surface, y, world_map_math::COLOR_MAP_GRID_LINE);
        let Some(next) = grid_y.checked_add(1) else {
            break;
        };
        grid_y = next;
    }
}

/// Whether the layer of `kind` is shown: its toggle is on, and its rating is no
/// higher than `highest`, the highest one the account is shown.
///
/// The reference has no toggle of its own for Adult land for sale; it shows
/// with the other land to an account that may see Adult content.
fn layer_shown(kind: MapItemType, store: &sl_settings::SettingsStore, highest: Maturity) -> bool {
    let (setting, default, rating) = match kind {
        MapItemType::AgentLocations => (SETTING_PEOPLE, true, Maturity::Pg),
        MapItemType::Telehub => (SETTING_INFOHUBS, true, Maturity::Pg),
        MapItemType::LandForSale => (SETTING_LAND_SALE, true, Maturity::Pg),
        MapItemType::AdultLandForSale => (SETTING_LAND_SALE, true, Maturity::Adult),
        MapItemType::PgEvent => (SETTING_EVENTS, true, Maturity::Pg),
        MapItemType::MatureEvent => (SETTING_MATURE_EVENTS, false, Maturity::Mature),
        MapItemType::AdultEvent => (SETTING_ADULT_EVENTS, false, Maturity::Adult),
        _other => return false,
    };
    store.get_bool(setting).unwrap_or(default) && rating.permitted_by(highest)
}

/// Gather the shown, on-surface markers from the item layers.
fn gather_markers(
    view: &WorldMapView,
    model: &WorldMapModel,
    store: &sl_settings::SettingsStore,
    highest: Maturity,
) -> Vec<MarkerInfo> {
    if !world_map_math::detail_regime(view.scale) {
        return Vec::new();
    }
    let mut markers = Vec::new();
    for ((_region, type_code), items) in &model.items {
        let kind = MapItemType::from_u32(*type_code);
        if !layer_shown(kind, store, highest) {
            continue;
        }
        for item in items {
            // OpenSim answers an agent-locations request for a region without
            // *other* avatars with a single count-0 sentinel item at the
            // region corner — not a dot to draw.
            if kind == MapItemType::AgentLocations && item.extra <= 0 {
                continue;
            }
            let position = view.view_from_global(item.position.x(), item.position.y());
            if position.x < -8.0
                || position.y < -8.0
                || position.x > view.size.x + 8.0
                || position.y > view.size.y + 8.0
            {
                continue;
            }
            markers.push(MarkerInfo {
                view: position,
                spot: (item.position.x(), item.position.y()),
                kind,
                name: item.name.clone(),
                extra: item.extra,
                extra2: item.extra2,
            });
        }
    }
    markers
}

/// Draw one marker glyph by kind.
fn draw_marker(surface: &mut Surface<'_>, marker: &MarkerInfo) {
    let (x, y) = (marker.view.x, marker.view.y);
    match marker.kind {
        MapItemType::AgentLocations => {
            // Slightly larger with more avatars at the same spot.
            let count = minimap_math::i32_to_f32(marker.extra.clamp(1, 10));
            let radius = 2.5 + count * 0.4;
            minimap_math::draw_disc(surface, x, y, radius, world_map_math::COLOR_MAP_AGENT);
        }
        MapItemType::Telehub => {
            minimap_math::draw_ring(surface, x, y, 4.0, 1.8, world_map_math::COLOR_MAP_TELEHUB);
        }
        MapItemType::LandForSale => {
            world_map_math::draw_square(surface, x, y, 3.0, world_map_math::COLOR_MAP_LAND_SALE);
        }
        MapItemType::AdultLandForSale => {
            world_map_math::draw_square(
                surface,
                x,
                y,
                3.0,
                world_map_math::COLOR_MAP_LAND_SALE_ADULT,
            );
        }
        MapItemType::PgEvent => {
            minimap_math::draw_disc(surface, x, y, 3.0, world_map_math::COLOR_MAP_EVENT);
        }
        MapItemType::MatureEvent => {
            minimap_math::draw_disc(surface, x, y, 3.0, world_map_math::COLOR_MAP_EVENT_MATURE);
        }
        MapItemType::AdultEvent => {
            minimap_math::draw_disc(surface, x, y, 3.0, world_map_math::COLOR_MAP_EVENT_ADULT);
        }
        _other => {}
    }
}

// ---------------------------------------------------------------------------
// Region-name labels.
// ---------------------------------------------------------------------------

/// Overlay pooled region-name labels on the surface in the detail regime.
fn layout_world_map_labels(
    mut commands: Commands,
    ui: Option<ResMut<WorldMapUi>>,
    state: Res<WorldMapState>,
    model: Res<WorldMapModel>,
    settings: Res<ViewerSettings>,
    labels: MapLabels,
    rlv: Option<Res<crate::world_api::rlv::RlvDisplayRules>>,
) {
    let MapLabels {
        computed,
        panels,
        mut nodes,
        mut visibilities,
        mut texts,
    } = labels;
    let Some(mut ui) = ui else {
        return;
    };
    let shown = panels.get(ui.root).is_ok_and(|shown| shown.0);
    let names_on = settings
        .store()
        .get_bool(SETTING_REGION_NAMES)
        .unwrap_or(true)
        && state.scale >= world_map_math::REGION_NAME_MIN_SCALE
        // `@showloc` draws no region names at all (`LLWorldMapView::draw`).
        && rlv
            .as_deref()
            .is_none_or(|rules| rules.can_show_location());
    let Ok(surface_node) = computed.get(ui.surface) else {
        return;
    };
    let logical = vec2_scale(surface_node.size(), surface_node.inverse_scale_factor());
    let to_logical = Vec2::new(
        logical.x / minimap_math::u32_to_f32(state.surface_px.x.max(1)),
        logical.y / minimap_math::u32_to_f32(state.surface_px.y.max(1)),
    );

    let mut used = 0_usize;
    if shown && names_on {
        let (min_x, max_x, min_y, max_y) = state.view.visible_grid_rect();
        for ((grid_x, grid_y), info) in &model.regions {
            if used >= MAX_LABELS {
                break;
            }
            if *grid_x < min_x || *grid_x > max_x || *grid_y < min_y || *grid_y > max_y {
                continue;
            }
            let Some(name) = &info.name else {
                continue;
            };
            let anchor = region_label_anchor(&state.view, *grid_x, *grid_y);
            let position = Vec2::new(anchor.x * to_logical.x + 3.0, anchor.y * to_logical.y + 2.0);
            if position.x < -80.0
                || position.y < -20.0
                || position.x > logical.x
                || position.y > logical.y
            {
                continue;
            }
            // Grow the pool on demand.
            if ui.labels.len() <= used {
                let label = spawn_region_label(&mut commands, ui.surface);
                ui.labels.push(label);
            }
            let Some((wrapper, text)) = ui.labels.get(used).copied() else {
                break;
            };
            // Every write below goes through change detection only when the
            // value differs. This system runs every frame the map is open, and
            // any `Changed<Node>` on a visible UI entity trips the PostUpdate
            // layout gate (`ui_perf::ui_layout_dirty`) into a full-tree
            // relayout and text reshape — on a map nobody is moving, every
            // frame, for every label.
            if let Ok(mut node) = nodes.get_mut(wrapper) {
                let left = Val::Px(position.x);
                let top = Val::Px(position.y);
                if moved_visibly(node.left, left) || moved_visibly(node.top, top) {
                    node.left = left;
                    node.top = top;
                }
            }
            let name: &str = name.as_ref();
            if let Ok(mut label) = texts.get_mut(text)
                && label.0 != name
            {
                name.clone_into(&mut label.0);
            }
            if let Ok(mut visibility) = visibilities.get_mut(wrapper) {
                visibility.set_if_neq(Visibility::Inherited);
            }
            used = used.saturating_add(1);
        }
    }
    for (wrapper, _text) in ui.labels.iter().skip(used) {
        if let Ok(mut visibility) = visibilities.get_mut(*wrapper) {
            visibility.set_if_neq(Visibility::Hidden);
        }
    }
}

/// A region-name label's anchor on the surface, in image pixels: the region's
/// north-west corner (the label is inset a little from it).
fn region_label_anchor(view: &WorldMapView, grid_x: u32, grid_y: u32) -> Vec2 {
    let region_width = f64::from(REGION_WIDTH_METRES);
    view.view_from_global(
        f64::from(grid_x) * region_width,
        f64::from(grid_y.saturating_add(1)) * region_width,
    )
}

/// One pooled region-name label over `surface`: its positioned wrapper and
/// its (empty) text node.
fn spawn_region_label(commands: &mut Commands, surface: Entity) -> (Entity, Entity) {
    let wrapper = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                ..default()
            },
            Pickable::IGNORE,
            Name::new("worldmap-region-label"),
            ChildOf(surface),
        ))
        .id();
    let text = commands
        .spawn((
            Text::default(),
            UiFont::Sans.at(LABEL_FONT_SIZE),
            TextColor(Color::srgba(1.0, 1.0, 1.0, 0.85)),
            crate::ui_element::TextSizedByGraphic {
                reason: "a region name labels a map tile, whose size is the zoom's",
            },
            Pickable::IGNORE,
            ChildOf(wrapper),
        ))
        .id();
    (wrapper, text)
}

// ---------------------------------------------------------------------------
// Hover and tooltip.
// ---------------------------------------------------------------------------

/// The marker hover pick radius, in surface pixels.
const MARKER_PICK_RADIUS: f32 = 8.0;

/// The marker under `cursor`: the nearest one of a kind `wanted` takes, within
/// [`MARKER_PICK_RADIUS`].
fn marker_at(
    markers: &[MarkerInfo],
    cursor: Vec2,
    wanted: impl Fn(MapItemType) -> bool,
) -> Option<&MarkerInfo> {
    markers
        .iter()
        .filter(|marker| wanted(marker.kind) && marker.view.distance(cursor) <= MARKER_PICK_RADIUS)
        .min_by(|a, b| a.view.distance(cursor).total_cmp(&b.view.distance(cursor)))
}

/// Whether a click on a marker of `kind` tracks the item it stands for: the
/// events and the land for sale, the items `LLWorldMapView::checkItemHit`
/// tests a click against.
const fn click_tracks(kind: MapItemType) -> bool {
    matches!(
        kind,
        MapItemType::PgEvent
            | MapItemType::MatureEvent
            | MapItemType::AdultEvent
            | MapItemType::LandForSale
            | MapItemType::AdultLandForSale
    )
}

/// The cell a global spot is in, and its whole metres within that region.
fn cell_and_local((east, north): (f64, f64)) -> ((u32, u32), (u8, u8)) {
    let grid_x = world_map_math::grid_index(east);
    let grid_y = world_map_math::grid_index(north);
    let local = |value: f64, corner: u32| -> u8 {
        let offset = value - f64::from(corner) * f64::from(REGION_WIDTH_METRES);
        let clamped = offset.clamp(0.0, 255.0);
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped to [0, 255] just above"
        )]
        let out = clamped as u8;
        out
    };
    (
        (grid_x, grid_y),
        (local(east, grid_x), local(north, grid_y)),
    )
}

/// Centre the map on `spot`, zooming in where the map is too far out to show
/// a region.
const fn show_spot(state: &mut WorldMapState, spot: (f64, f64)) {
    state.center = spot;
    state.centered = true;
    if state.scale < world_map_math::WORLD_MAP_SCALE_FAR {
        state.scale = world_map_math::WORLD_MAP_SCALE_MEDIUM;
        state.scale_save_timer = Some(0.0);
    }
}

/// Update the hover tooltip: the marker under the cursor, otherwise the region
/// under the cursor (name, rating, agent count).
fn update_world_map_hover(
    ui: Option<Res<WorldMapUi>>,
    state: Res<WorldMapState>,
    model: Res<WorldMapModel>,
    settings: Option<Res<ViewerSettings>>,
    ceiling: Option<Res<MaturityCeiling>>,
    (translator, display): (Translator, RlvDisplayFilter),
    labels: MapLabels,
) {
    let MapLabels {
        panels,
        mut nodes,
        mut visibilities,
        mut texts,
        ..
    } = labels;
    let Some(ui) = ui else {
        return;
    };
    let shown = panels.get(ui.root).is_ok_and(|shown| shown.0);
    let mut lines: Vec<String> = Vec::new();
    if shown && let (Some(cursor), Some(cursor_node)) = (state.cursor, state.cursor_node) {
        if let Some(marker) = marker_at(&state.markers, cursor, |_kind| true) {
            marker_tooltip_lines(&translator, marker, &mut lines);
        } else {
            let (east, north) = state.view.global_from_view(cursor);
            let key = (
                world_map_math::grid_index(east),
                world_map_math::grid_index(north),
            );
            if let Some(info) = model.regions.get(&key) {
                let highest = highest_shown_maturity(settings.as_deref(), ceiling.as_deref());
                region_tooltip_lines(&translator, &display, info, highest, &mut lines);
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

/// Append a marker's tooltip lines.
fn marker_tooltip_lines(translator: &Translator, marker: &MarkerInfo, lines: &mut Vec<String>) {
    match marker.kind {
        MapItemType::AgentLocations => {
            lines.push(translator.format(
                "worldmap-tooltip-agents",
                &TransArgs::new().int("count", i64::from(marker.extra)),
            ));
        }
        MapItemType::Telehub => {
            let key = if marker.extra2 == 1 {
                "worldmap-tooltip-infohub"
            } else {
                "worldmap-tooltip-telehub"
            };
            lines.push(translator.format(key, &TransArgs::new().text("name", &marker.name)));
        }
        MapItemType::LandForSale | MapItemType::AdultLandForSale => {
            lines.push(
                translator.format(
                    "worldmap-tooltip-land-sale",
                    &TransArgs::new()
                        .text("name", &marker.name)
                        .int("price", i64::from(marker.extra2))
                        .int("area", i64::from(marker.extra)),
                ),
            );
        }
        MapItemType::PgEvent | MapItemType::MatureEvent | MapItemType::AdultEvent => {
            lines.push(translator.format(
                "worldmap-tooltip-event",
                &TransArgs::new().text("name", &marker.name),
            ));
        }
        _other => {}
    }
}

/// Append a region's tooltip lines: its name, its rating (and that it is above
/// `highest`, the highest one the account is shown, when it is), its agent
/// count.
///
/// The region itself is drawn like any other, as in the reference: the map is
/// of the whole grid, and a rating above the preference is one the resident may
/// raise it for.
fn region_tooltip_lines(
    translator: &Translator,
    display: &RlvDisplayFilter,
    info: &MapRegionInfo,
    highest: Maturity,
    lines: &mut Vec<String>,
) {
    if let Some(name) = &info.name {
        // `LLWorldMapView::handleToolTip` under `@showloc`: the hidden-region
        // text in the name's place.
        lines.push(translator.format(
            "worldmap-tooltip-region",
            &TransArgs::new().text("name", &display.region_name(name.as_ref())),
        ));
    }
    let maturity_key = match info.maturity {
        Maturity::Pg => Some("worldmap-maturity-general"),
        Maturity::Mature => Some("worldmap-maturity-moderate"),
        Maturity::Adult => Some("worldmap-maturity-adult"),
        _other => None,
    };
    if let Some(key) = maturity_key {
        lines.push(translator.get(key));
        if !info.maturity.permitted_by(highest) {
            lines.push(translator.get("worldmap-maturity-above-preference"));
        }
    }
    if info.agents > 0 {
        lines.push(translator.format(
            "worldmap-tooltip-region-agents",
            &TransArgs::new().int("count", i64::from(info.agents)),
        ));
    }
}

// ---------------------------------------------------------------------------
// Input observers.
// ---------------------------------------------------------------------------

/// A primary press records the cursor, so a later click can tell a genuine
/// click from the release of a pan drag.
///
/// Its state is optional so a gallery specimen's surface, pressed in an app
/// without the map's session state, is inert rather than a failed observer —
/// as are the other surface and result-row observers.
fn on_world_map_press(press: On<PointerPress>, state: Option<ResMut<WorldMapState>>) {
    if press.button == PointerButton::Primary
        && let Some(mut state) = state
    {
        state.press_cursor = state.cursor;
    }
}

/// Pixels of cursor travel between press and release below which a release
/// still reads as a click (above it, it was a pan drag).
const CLICK_SLOP: f32 = 4.0;

/// How close (metres) a Location beacon must be to the selected map location for
/// the Z field to be treated as its altitude control — the beacon's east/north come
/// from the continuous click cursor while the selection's come from the quantised
/// X/Y fields, so they agree only within a metre or so.
const BEACON_MATCH_METRES: f64 = 2.0;

/// A primary click on the map selects the location under the cursor: the
/// region plus its region-local coordinates, which the X/Y fields take over
/// (the reference's map click driving the location spinners).
fn on_world_map_click(
    click: On<PointerClick>,
    double_click: DoubleClickWindow,
    state: Option<ResMut<WorldMapState>>,
    model: Option<Res<WorldMapModel>>,
    tracking: Option<ResMut<MapTracking>>,
    (commands, begin): (
        Option<MessageWriter<SlCommand>>,
        Option<MessageWriter<BeginTeleportFlow>>,
    ),
    mut rlv: RlvRefusals,
) {
    let (Some(mut state), Some(model), Some(mut tracking), Some(mut commands), Some(mut begin)) =
        (state, model, tracking, commands, begin)
    else {
        return;
    };
    if click.button != PointerButton::Primary {
        return;
    }
    let (Some(cursor), Some(pressed)) = (state.cursor, state.press_cursor) else {
        return;
    };
    if cursor.distance(pressed) > CLICK_SLOP {
        return;
    }
    // An event or a parcel for sale is taken for the place it marks.
    let item = marker_at(&state.markers, cursor, click_tracks)
        .map(|marker| (marker.spot, marker.name.clone()));
    let (east, north) = item.as_ref().map_or_else(
        || state.view.global_from_view(cursor),
        |(spot, _name)| *spot,
    );
    let ((grid_x, grid_y), (local_x, local_y)) = cell_and_local((east, north));
    // A single click selects the region (feeding the X/Y/Z fields) and places the
    // shared tracking beacon at the clicked spot — the reference's world-map click
    // → `LLTracker::trackLocation`, the easiest way to set an in-world beacon. A
    // double-click also teleports, matching the minimap.
    state.selected = Some((grid_x, grid_y));
    state.pending_local = Some((local_x, local_y));

    let now = double_click.now_secs();
    let double = state
        .last_click
        .is_some_and(|(at, position)| double_click.holds_at(now - at, position.distance(cursor)));
    state.last_click = if double { None } else { Some((now, cursor)) };

    let cell = (grid_x, grid_y);
    if item.is_none() && !model.regions.contains_key(&cell) {
        // No region known there: ask the grid about the one cell, as the
        // reference does, and act once it answers
        // ([`resolve_world_map_cell_check`]). The beacon goes meanwhile, as the
        // reference's `LLTracker::stopTracking` takes it.
        tracking.stop();
        match state.cell_check.as_mut() {
            // The second click of a double-click on a cell still being asked
            // about: go there once it is known to be a region.
            Some(check) if double && check.cell == cell && check.verdict.is_none() => {
                check.teleport = true;
            }
            // A double-click on a cell already known to be empty goes nowhere.
            Some(check) if double && check.cell == cell => {}
            _other => {
                state.cell_check = Some(CellCheck {
                    cell,
                    spot: (east, north),
                    local: (local_x, local_y),
                    teleport: false,
                    verdict: None,
                });
                commands.write(SlCommand(Command::RequestMapBlocks {
                    min_x: grid_x,
                    max_x: grid_x,
                    min_y: grid_y,
                    max_y: grid_y,
                    flags: MapRequestFlags(MapRequestFlags::RETURN_NULL_SIMS),
                }));
            }
        }
        return;
    }
    state.cell_check = None;
    // Track the clicked spot at the altitude currently in the Z field — the
    // reference's map altitude control moves the beacon's red/blue seam; the field
    // stays put across clicks, so a click adopts the height the user set, and
    // [`drive_world_map_location`] keeps the beacon's `up` in step as the field is
    // edited afterwards.
    let up = f32::from(state.selected_local.2);
    if let Some((_spot, name)) = item {
        tracking.track_place(TrackedPlace {
            east,
            north,
            up,
            name,
            landmark: None,
        });
    } else {
        tracking.stop();
        tracking.target = Some(TrackTarget::Location { east, north, up });
    }
    if double {
        // Teleport to the clicked point, aimed from the agent toward it.
        let look_at = map_look_at(state.agent, east, north);
        teleport_to_spot(
            (&mut commands, &mut begin),
            &mut rlv,
            &model,
            cell,
            (local_x, local_y),
            look_at,
        );
    }
}

/// A level arrival look-at aimed from the agent's global position toward a target
/// global position, or east when the agent's position is unknown or coincident.
fn map_look_at(agent: Option<(f64, f64)>, target_east: f64, target_north: f64) -> Vector {
    let default = Vector {
        x: 1.0,
        y: 0.0,
        z: 0.0,
    };
    let Some((agent_east, agent_north)) = agent else {
        return default;
    };
    let de = target_east - agent_east;
    let dn = target_north - agent_north;
    let length = de.hypot(dn);
    if length <= 0.001 {
        return default;
    }
    Vector {
        x: world_map_math::narrow_f64(de / length),
        y: world_map_math::narrow_f64(dn / length),
        z: 0.0,
    }
}

/// A primary drag pans the map (the world map has no auto-centre; plain drag,
/// no modifier, as in the reference).
fn on_world_map_drag(drag: On<PointerDrag>, state: Option<ResMut<WorldMapState>>) {
    let Some(mut state) = state else {
        return;
    };
    if drag.button != PointerButton::Primary {
        return;
    }
    let ppm = f64::from(state.view.pixels_per_metre());
    if ppm <= 0.0 {
        return;
    }
    // The view is in image pixels, the drag in logical ones.
    let travel = vec2_scale(drag.delta, state.px_per_logical);
    state.center.0 -= f64::from(travel.x) / ppm;
    state.center.1 += f64::from(travel.y) / ppm;
}

/// A scroll wheel over the surface zooms toward the cursor.
fn on_world_map_scroll(mut event: On<PointerScroll>, state: Option<ResMut<WorldMapState>>) {
    let Some(mut state) = state else {
        return;
    };
    let old_scale = state.scale;
    let new_scale = world_map_math::wheel_world_scale(old_scale, event.y);
    if (new_scale - old_scale).abs() < f32::EPSILON {
        event.propagate(false);
        return;
    }
    if let Some(cursor) = state.cursor {
        let (center_east, center_north) =
            world_map_math::zoom_center(&state.view, cursor, new_scale);
        state.center = (center_east, center_north);
    }
    state.scale = new_scale;
    state.scale_save_timer = Some(1.0);
    event.propagate(false);
}

/// A right-click (secondary press) opens the context menu with the layer
/// toggles and zoom presets.
fn on_world_map_context(
    mut press: On<PointerPress>,
    settings: Option<Res<ViewerSettings>>,
    ceiling: Option<Res<MaturityCeiling>>,
    state: Option<Res<WorldMapState>>,
    ui: Option<Res<WorldMapUi>>,
    menus: Option<MessageWriter<OpenContextMenu>>,
) {
    let (Some(settings), Some(state), Some(mut menus)) = (settings, state, menus) else {
        return;
    };
    if press.button != PointerButton::Secondary {
        return;
    }
    let Some(_ui) = ui else {
        return;
    };
    let store = settings.store();
    let mut conditions: Vec<&'static str> = Vec::new();
    for (condition, setting, default) in [
        (COND_SHOW_PEOPLE, SETTING_PEOPLE, true),
        (COND_SHOW_INFOHUBS, SETTING_INFOHUBS, true),
        (COND_SHOW_LAND_SALE, SETTING_LAND_SALE, true),
        (COND_SHOW_EVENTS, SETTING_EVENTS, true),
        (COND_SHOW_MATURE_EVENTS, SETTING_MATURE_EVENTS, false),
        (COND_SHOW_ADULT_EVENTS, SETTING_ADULT_EVENTS, false),
        (COND_SHOW_REGION_NAMES, SETTING_REGION_NAMES, true),
    ] {
        if store.get_bool(setting).unwrap_or(default) {
            conditions.push(condition);
        }
    }
    let highest = highest_shown_maturity(Some(&settings), ceiling.as_deref());
    for (condition, rating) in [
        (COND_SEES_MATURE, Maturity::Mature),
        (COND_SEES_ADULT, Maturity::Adult),
    ] {
        if rating.permitted_by(highest) {
            conditions.push(condition);
        }
    }
    for (condition, preset) in [
        (COND_ZOOM_CLOSE, world_map_math::WORLD_MAP_SCALE_CLOSE),
        (COND_ZOOM_MEDIUM, world_map_math::WORLD_MAP_SCALE_MEDIUM),
        (COND_ZOOM_FAR, world_map_math::WORLD_MAP_SCALE_FAR),
        (COND_ZOOM_GRID, world_map_math::WORLD_MAP_SCALE_GRID),
    ] {
        if (state.scale - preset).abs() < 0.5 {
            conditions.push(condition);
        }
    }
    menus.write(OpenContextMenu {
        menu: &WORLD_MAP_MENU,
        at: press.pointer.position,
        element: WORLD_MAP_ELEMENT,
        conditions,
    });
    press.propagate(false);
}

// ---------------------------------------------------------------------------
// Search.
// ---------------------------------------------------------------------------

/// Run a region search when `Enter` is pressed in the search field — the
/// reference's field commit (`WMap.Location`), which its Find button raises
/// too ([`handle_world_map_actions`]).
fn enter_to_search_world_map(
    mut keyboard: ResMut<ButtonInput<KeyCode>>,
    focus: Option<Res<InputFocus>>,
    ui: Option<Res<WorldMapUi>>,
    mut state: ResMut<WorldMapState>,
) {
    let (Some(focus), Some(ui)) = (focus, ui) else {
        return;
    };
    if focus.get() != Some(ui.search_field) {
        return;
    }
    for key in [KeyCode::Enter, KeyCode::NumpadEnter] {
        if keyboard.just_pressed(key) {
            state.search.commit = true;
            keyboard.clear_just_pressed(key);
        }
    }
}

/// Drive the region-name search: send a `MapNameRequest` for the field's text
/// when a search is asked for (`Enter`, the Find button — never as it is
/// typed, as in the reference, so OpenSim's alert for a search that matches
/// nothing comes once for a search that was asked for, not once per pause in
/// the typing), and rebuild the result rows when the matches change.
///
/// The rows are the known regions matching the search sent. Once the grid has
/// finished that search — its reply's closing entry carries the text — and
/// nothing matches, the list says so, as the reference's `updateSims` does.
fn drive_world_map_search(
    mut commands: Commands,
    ui: Option<Res<WorldMapUi>>,
    mut state: ResMut<WorldMapState>,
    model: Res<WorldMapModel>,
    search: WorldMapSearchWidgets,
    mut sl_commands: MessageWriter<SlCommand>,
) {
    let WorldMapSearchWidgets {
        mut fields,
        mut font_cx,
        mut layout_cx,
        panels,
        rows,
    } = search;
    let Some(ui) = ui else {
        return;
    };
    if !panels.get(ui.root).is_ok_and(|shown| shown.0) {
        return;
    }
    if let Some(text) = state.search.fill.take()
        && let Ok(mut field) = fields.get_mut(ui.search_field)
    {
        set_editor_text(&mut field, &text, &mut font_cx, &mut layout_cx);
    }
    // Mirror the field text; emptying the field (its clear button, `Escape`)
    // drops the search and its rows.
    if let Ok(field) = fields.get(ui.search_field) {
        let text = field.value().to_string().trim().to_owned();
        if text != state.search.query {
            if text.is_empty() {
                state.search.sent = None;
                state.search.dirty = true;
            }
            state.search.query = text;
        }
    }
    if std::mem::take(&mut state.search.commit) && !state.search.query.is_empty() {
        let query = state.search.query.clone();
        sl_commands.write(SlCommand(Command::RequestMapByName {
            name: query.clone(),
        }));
        state.search.sent = Some(query);
        state.search.ended.clear();
        state.search.dirty = true;
    }
    // Rebuild the result rows when the matches changed.
    if !state.search.dirty {
        return;
    }
    state.search.dirty = false;
    let (results, none_found) = state.search.sent.as_deref().map_or_else(
        || (Vec::new(), false),
        |query| {
            let results = search_results(query, model.regions.values());
            let ended = state.search.ended.contains(&search_key(query));
            let none_found = ended && results.is_empty();
            (results, none_found)
        },
    );
    if results == state.search.results && none_found == state.search.none_found {
        return;
    }
    state.search.results = results;
    state.search.none_found = none_found;
    for row in &rows {
        commands.entity(row).despawn();
    }
    for (name, grid_x, grid_y) in &state.search.results {
        spawn_result_row(
            &mut commands,
            ui.results,
            name,
            (*grid_x, *grid_y),
            PANEL_FONT_SIZE,
        );
    }
    if none_found {
        commands.spawn((
            Text::default(),
            Translated::new("worldmap-results-none-found"),
            UiFont::Sans.at(PANEL_FONT_SIZE),
            text_role(SkinPalette::FALLBACK.text_muted),
            Pickable::IGNORE,
            WorldMapResultsNote,
            Name::new("worldmap-results-none-found"),
            ChildOf(ui.results),
        ));
    }
}

/// One search-result row under `results`: the region's name at `font_size`,
/// recentring the map on the region at `grid` when clicked. Returns the row.
fn spawn_result_row(
    commands: &mut Commands,
    results: Entity,
    name: &str,
    grid: (u32, u32),
    font_size: f32,
) -> Entity {
    let (grid_x, grid_y) = grid;
    let row = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                padding: UiRect::axes(Val::Px(4.0), Val::Px(2.0)),
                ..default()
            },
            BackgroundColor(Color::NONE),
            // A list row the skin paints: its face, its hover and — through
            // `refresh_world_map_result_selection` — the selected region's.
            ClassList::new_with_classes([LIST_ROW_CLASS]),
            Pickable {
                should_block_lower: true,
                is_hoverable: true,
            },
            WorldMapResultRow { grid_x, grid_y },
            Name::new("worldmap-result"),
            ChildOf(results),
        ))
        .observe(on_result_click)
        .id();
    commands.spawn((
        Text::new(name.to_owned()),
        UiFont::Sans.at(font_size),
        text_role(SkinPalette::FALLBACK.text_primary),
        Pickable::IGNORE,
        ChildOf(row),
    ));
    row
}

/// The regions matching a query, prefix matches first then alphabetical,
/// capped at [`MAX_RESULTS`]. An empty query yields no rows.
fn search_results<'model>(
    query: &str,
    regions: impl Iterator<Item = &'model MapRegionInfo>,
) -> Vec<(String, u32, u32)> {
    let query = search_key(query);
    if query.is_empty() {
        return Vec::new();
    }
    let mut matches: Vec<(bool, String, u32, u32)> = regions
        .filter_map(|info| {
            let name = info.name.as_ref()?.to_string();
            let lower = name.to_lowercase();
            lower.contains(&query).then(|| {
                (
                    !lower.starts_with(&query),
                    name,
                    info.grid_coordinates.x(),
                    info.grid_coordinates.y(),
                )
            })
        })
        .collect();
    matches.sort_unstable();
    matches.dedup();
    matches
        .into_iter()
        .take(MAX_RESULTS)
        .map(|(_suffix, name, x, y)| (name, x, y))
        .collect()
}

/// A wheel over the result list or the side panel scrolls it (`bevy_ui` clips
/// an `Overflow::scroll` node but does not itself move it — the app owns the
/// wheel, as in [`crate::gallery`]). A list with nothing to scroll leaves the
/// wheel to the panel around it.
fn on_side_scroll(
    mut event: On<PointerScroll>,
    mut lists: Query<(&mut ScrollPosition, &ComputedNode)>,
) {
    /// Logical pixels one wheel notch scrolls.
    const LINE_SCROLL_PIXELS: f32 = 24.0;
    if let Ok((mut position, node)) = lists.get_mut(event.entity) {
        let most = (node.content_size.y - node.size.y).max(0.0) * node.inverse_scale_factor;
        if most > 0.0 {
            position.0.y = (position.0.y - event.y * LINE_SCROLL_PIXELS).clamp(0.0, most);
            event.propagate(false);
        }
    }
}

/// A click on a search result recentres the map on that region (zooming in to
/// the detail regime when currently zoomed far out) and **selects** it — the
/// region becomes the Teleport / Copy SLURL target at its centre, as picking
/// a reference search result tracks the region.
fn on_result_click(
    click: On<PointerClick>,
    rows: Query<&WorldMapResultRow>,
    state: Option<ResMut<WorldMapState>>,
    tracking: Option<ResMut<MapTracking>>,
) {
    let Some(mut state) = state else {
        return;
    };
    if click.button != PointerButton::Primary {
        return;
    }
    let Ok(row) = rows.get(click.entity) else {
        return;
    };
    // An avatar tracked, or a landmark about to be, would take the selection
    // back.
    if let Some(mut tracking) = tracking
        && (tracking.seeking().is_some() || matches!(tracking.target, Some(TrackTarget::Avatar(_))))
    {
        tracking.stop();
    }
    let region_width = f64::from(REGION_WIDTH_METRES);
    show_spot(
        &mut state,
        (
            (f64::from(row.grid_x) + 0.5) * region_width,
            (f64::from(row.grid_y) + 0.5) * region_width,
        ),
    );
    state.selected = Some((row.grid_x, row.grid_y));
    state.pending_local = Some((128, 128));
    state.cell_check = None;
}

/// Highlight the selected search-result row (the region the Teleport / Copy
/// SLURL target sits in).
fn refresh_world_map_result_selection(
    state: Res<WorldMapState>,
    mut rows: Query<(&WorldMapResultRow, &mut ClassList)>,
) {
    for (row, mut classes) in &mut rows {
        let selected = state.selected == Some((row.grid_x, row.grid_y));
        skin::set_state_class(&mut classes, SELECTED_CLASS, selected);
    }
}

// ---------------------------------------------------------------------------
// The context menu.
// ---------------------------------------------------------------------------

/// Condition: avatar markers are shown.
const COND_SHOW_PEOPLE: &str = "worldmap-show-people";

/// Condition: telehub markers are shown.
const COND_SHOW_INFOHUBS: &str = "worldmap-show-infohubs";

/// Condition: land-for-sale markers are shown.
const COND_SHOW_LAND_SALE: &str = "worldmap-show-land-sale";

/// Condition: PG event markers are shown.
const COND_SHOW_EVENTS: &str = "worldmap-show-events";

/// Condition: Moderate event markers are shown.
const COND_SHOW_MATURE_EVENTS: &str = "worldmap-show-mature-events";

/// Condition: Adult event markers are shown.
const COND_SHOW_ADULT_EVENTS: &str = "worldmap-show-adult-events";

/// Condition: the account is shown Moderate content.
const COND_SEES_MATURE: &str = "worldmap-sees-mature";

/// Condition: the account is shown Adult content.
const COND_SEES_ADULT: &str = "worldmap-sees-adult";

/// Condition: region-name labels are shown.
const COND_SHOW_REGION_NAMES: &str = "worldmap-show-region-names";

/// Condition: the scale matches the Close preset.
const COND_ZOOM_CLOSE: &str = "worldmap-zoom-close";

/// Condition: the scale matches the Medium preset.
const COND_ZOOM_MEDIUM: &str = "worldmap-zoom-medium";

/// Condition: the scale matches the Far preset.
const COND_ZOOM_FAR: &str = "worldmap-zoom-far";

/// Condition: the scale matches the Grid preset.
const COND_ZOOM_GRID: &str = "worldmap-zoom-grid";

/// The Show submenu (marker layer toggles).
static WORLD_MAP_SHOW_MENU: MenuDef = MenuDef {
    label_key: "menu-world-map-show",
    items: &[
        MenuItemDef::Command(
            MenuCommand::new("menu-world-map-people", "toggle-people")
                .checked_when(COND_SHOW_PEOPLE),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-world-map-telehubs", "toggle-infohubs")
                .checked_when(COND_SHOW_INFOHUBS),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-world-map-land-for-sale", "toggle-land-sale")
                .checked_when(COND_SHOW_LAND_SALE),
        ),
        MenuItemDef::Separator,
        MenuItemDef::Command(
            MenuCommand::new("menu-world-map-events", "toggle-events")
                .checked_when(COND_SHOW_EVENTS),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-world-map-moderate-events", "toggle-mature-events")
                .checked_when(COND_SHOW_MATURE_EVENTS)
                .enabled_when(COND_SEES_MATURE),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-world-map-adult-events", "toggle-adult-events")
                .checked_when(COND_SHOW_ADULT_EVENTS)
                .enabled_when(COND_SEES_ADULT),
        ),
        MenuItemDef::Separator,
        MenuItemDef::Command(
            MenuCommand::new("menu-world-map-region-names", "toggle-region-names")
                .checked_when(COND_SHOW_REGION_NAMES),
        ),
    ],
};

/// The Zoom submenu (radio checks on the preset in effect).
static WORLD_MAP_ZOOM_MENU: MenuDef = MenuDef {
    label_key: "menu-world-map-zoom",
    items: &[
        MenuItemDef::Command(
            MenuCommand::new("menu-world-map-close", "zoom-close").checked_when(COND_ZOOM_CLOSE),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-world-map-medium", "zoom-medium").checked_when(COND_ZOOM_MEDIUM),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-world-map-far", "zoom-far").checked_when(COND_ZOOM_FAR),
        ),
        MenuItemDef::Command(
            MenuCommand::new("menu-world-map-whole-grid", "zoom-grid").checked_when(COND_ZOOM_GRID),
        ),
    ],
};

/// The world-map context menu.
static WORLD_MAP_MENU: MenuDef = MenuDef {
    label_key: "menu-world-map-world-map",
    items: &[
        MenuItemDef::Command(MenuCommand::new(
            "menu-world-map-center-on-me",
            "center-self",
        )),
        MenuItemDef::Separator,
        MenuItemDef::Submenu(&WORLD_MAP_ZOOM_MENU),
        MenuItemDef::Submenu(&WORLD_MAP_SHOW_MENU),
    ],
};

/// Dispatch the world map's context-menu and side-panel picks.
fn handle_world_map_actions(
    mut actions: MessageReader<UiAction>,
    mut state: ResMut<WorldMapState>,
    mut settings: ResMut<ViewerSettings>,
    model: Res<WorldMapModel>,
    (mut clipboard, mut tracking): (ResMut<Clipboard>, ResMut<MapTracking>),
    (mut commands, mut begin): (MessageWriter<SlCommand>, MessageWriter<BeginTeleportFlow>),
    mut rlv: RlvRefusals,
) {
    for action in actions.read() {
        if action.element != WORLD_MAP_ELEMENT {
            continue;
        }
        match action.action {
            "center-self" => {
                if let Some((east, north)) = state.agent {
                    state.center = (east, north);
                }
            }
            "find" => state.search.commit = true,
            "show-selection" => {
                if let Some(spot) = state.tracked.or_else(|| selection_global(&state)) {
                    show_spot(&mut state, spot);
                }
            }
            "clear" => {
                tracking.stop();
                state.selected = None;
                state.cell_check = None;
                state.tracked = None;
                if let Some(agent) = state.agent {
                    state.center = agent;
                }
            }
            "teleport-selected" => {
                if let Some(landmark) = track::selected_landmark(&state, &tracking) {
                    let RlvRefusals {
                        gate,
                        commands: world,
                    } = &mut rlv;
                    if gate.check_landmark_teleport(world) {
                        commands.write(SlCommand(Command::TeleportViaLandmark {
                            landmark: Some(landmark.asset),
                        }));
                    }
                    continue;
                }
                // A spot the grid has not confirmed as a region is no place
                // to go: the readout says it is loading, or invalid.
                if let Some((grid_x, grid_y)) = state.selected
                    && state
                        .cell_check
                        .is_none_or(|check| check.cell != (grid_x, grid_y))
                {
                    let (x, y, z) = state.selected_local;
                    let label = model
                        .regions
                        .get(&(grid_x, grid_y))
                        .and_then(|info| info.name.as_ref().map(ToString::to_string))
                        .unwrap_or_else(|| format!("({grid_x}, {grid_y})"));
                    let region_handle = RegionHandle::from_grid(grid_x, grid_y);
                    let position = RegionCoordinates::new(f32::from(x), f32::from(y), f32::from(z));
                    if !rlv.check_teleport_to(region_handle, &position) {
                        continue;
                    }
                    issue_teleport(
                        &mut commands,
                        &mut begin,
                        TeleportTarget {
                            region_handle,
                            position,
                            look_at: Vector {
                                x: 1.0,
                                y: 0.0,
                                z: 0.0,
                            },
                        },
                        Some(label),
                    );
                }
            }
            "copy-slurl" => {
                if let Some(slurl) = selection_slurl(&state, &model) {
                    copy_to_clipboard(&mut clipboard, &slurl);
                }
            }
            "zoom-close" => set_scale(&mut state, world_map_math::WORLD_MAP_SCALE_CLOSE),
            "zoom-medium" => set_scale(&mut state, world_map_math::WORLD_MAP_SCALE_MEDIUM),
            "zoom-far" => set_scale(&mut state, world_map_math::WORLD_MAP_SCALE_FAR),
            "zoom-grid" => set_scale(&mut state, world_map_math::WORLD_MAP_SCALE_GRID),
            "toggle-people" => toggle_setting(&mut settings, SETTING_PEOPLE, true),
            "toggle-infohubs" => toggle_setting(&mut settings, SETTING_INFOHUBS, true),
            "toggle-land-sale" => toggle_setting(&mut settings, SETTING_LAND_SALE, true),
            "toggle-events" => toggle_setting(&mut settings, SETTING_EVENTS, true),
            "toggle-mature-events" => {
                toggle_setting(&mut settings, SETTING_MATURE_EVENTS, false);
            }
            "toggle-adult-events" => toggle_setting(&mut settings, SETTING_ADULT_EVENTS, false),
            "toggle-region-names" => toggle_setting(&mut settings, SETTING_REGION_NAMES, true),
            _other => {}
        }
        if action.action.starts_with("toggle-") {
            state.last_stamp = None;
        }
    }
}

/// Set the map scale from a zoom preset (persisted immediately).
const fn set_scale(state: &mut WorldMapState, scale: f32) {
    state.scale = world_map_math::clamp_world_scale(scale);
    state.scale_save_timer = Some(0.0);
}

/// Flip a boolean setting in the global scope.
fn toggle_setting(settings: &mut ViewerSettings, name: &str, default: bool) {
    let current = settings.store().get_bool(name).unwrap_or(default);
    settings.set(Scope::Global, name, SettingValue::Bool(!current));
}

/// The SLURL for the selected location, once its region's name is known (the
/// shared `sl-types` `Location` maps-URL form).
fn selection_slurl(state: &WorldMapState, model: &WorldMapModel) -> Option<String> {
    let (grid_x, grid_y) = state.selected?;
    let name = model
        .regions
        .get(&(grid_x, grid_y))
        .and_then(|info| info.name.clone())?;
    let (x, y, z) = state.selected_local;
    Some(sl_types::map::Location::new(name, x, y, z.min(4095)).as_maps_url())
}

// ---------------------------------------------------------------------------
// Gallery specimen.
// ---------------------------------------------------------------------------

/// The specimen's surface image. A fixed handle, so the content builder can
/// show it before the composite lands: the specimen holds only [`Commands`],
/// and installs the pixels from a queued command.
const SPECIMEN_SURFACE: Handle<Image> = uuid_handle!("0af65954-42d6-4c4a-9894-13ef59b5d147");

/// The specimen's centre region, in grid coordinates.
const SPECIMEN_GRID: (u32, u32) = (1000, 1000);

/// The specimen's sample regions: a name and a grid offset from
/// [`SPECIMEN_GRID`], a 3×3 block around it.
const SPECIMEN_REGIONS: [(&str, i32, i32); 9] = [
    ("Sample Bay", 0, 0),
    ("Sample Cove", 1, 0),
    ("Sample Heights", 0, 1),
    ("Example Point", -1, 0),
    ("Test Downs", 0, -1),
    ("Demo Harbour", 1, 1),
    ("Mock Meadow", -1, 1),
    ("Placeholder", 1, -1),
    ("Specimen Ridge", -1, -1),
];

/// The world map for the gallery / harness, built by the live content builder
/// and filled through the live helpers: a sample region block's names as the
/// region-name labels, the search field holding a query with its result rows
/// (the selected region's row highlighted), the selected-location readout,
/// and the layer checkboxes at their defaults. The surface is composited by
/// the live renderer (`run_world_map_compose`) from the sample markers
/// (avatars, a telehub, land for sale, an event), the tracking beacon, the
/// selection and the own-avatar marker, over the region grid. Its tile
/// imagery needs the grid's map-tile service, so the backdrop is the void the
/// live map shows until tiles arrive.
pub fn spawn_world_map_specimen(commands: &mut Commands, parent: Entity, cx: ElementCx) -> Entity {
    let parts = spawn_world_map_content(commands, parent, SPECIMEN_SURFACE, cx.font_size);
    let model = sample_world_map_model(cx);
    let view = specimen_view();

    // Each filter already ticks at its default: what the specimen shows is
    // what the live window opens with before the store says otherwise.

    // The search: a query every sample name shares a prefix with, and the
    // rows the live search builds for it.
    let query: String = model
        .regions
        .get(&SPECIMEN_GRID)
        .and_then(|info| info.name.as_ref())
        .map(|name| name.to_string().chars().take(3).collect())
        .unwrap_or_default();
    let selected = SPECIMEN_GRID;
    for (name, grid_x, grid_y) in search_results(&query, model.regions.values()) {
        let row = spawn_result_row(
            commands,
            parts.results,
            &name,
            (grid_x, grid_y),
            cx.font_size,
        );
        if (grid_x, grid_y) == selected {
            commands.entity(row).insert(ClassList::new_with_classes([
                LIST_ROW_CLASS,
                SELECTED_CLASS,
            ]));
        }
    }
    let readout = location_readout(&model, selected, (128, 128, 0));
    commands
        .entity(parts.location_text)
        .insert(Text::new(readout));

    // The region-name labels, at their live anchors — as percentages of the
    // surface, so a resized specimen keeps them on their regions.
    let size = view.size;
    let (min_x, max_x, min_y, max_y) = view.visible_grid_rect();
    for ((grid_x, grid_y), info) in model.regions.iter().take(MAX_LABELS) {
        if *grid_x < min_x || *grid_x > max_x || *grid_y < min_y || *grid_y > max_y {
            continue;
        }
        let Some(name) = &info.name else {
            continue;
        };
        let anchor = region_label_anchor(&view, *grid_x, *grid_y);
        let position = Vec2::new(anchor.x + 3.0, anchor.y + 2.0);
        if position.x < 0.0 || position.y < 0.0 || position.x > size.x || position.y > size.y {
            continue;
        }
        let (wrapper, text) = spawn_region_label(commands, parts.surface);
        commands.entity(wrapper).insert(Node {
            position_type: PositionType::Absolute,
            left: Val::Percent(position.x / size.x * 100.0),
            top: Val::Percent(position.y / size.y * 100.0),
            ..default()
        });
        commands.entity(text).insert(Text::new(name.to_string()));
    }

    let search_field = parts.search_field;
    commands.queue(move |world: &mut World| {
        if let Some(mut field) = world.get_mut::<EditableText>(search_field) {
            field.editor.set_text(&query);
        }
        // The headless layout harness has no image store and draws nothing, so
        // there is nothing to composite for.
        let Some(mut images) = world.get_resource_mut::<Assets<Image>>() else {
            return;
        };
        let mut image = blank_surface(view_px(&view).x, view_px(&view).y);
        image.data = Some(sample_world_map_surface(&view, &model, selected));
        if let Err(error) = images.insert(SPECIMEN_SURFACE.id(), image) {
            warn!("world map specimen: the sample surface was not installed: {error}");
        }
    });
    parent
}

/// The world map as a gallery **element**: [`spawn_world_map_specimen`] in a
/// box the size of the floater's default content, which is what the map
/// surface grows into in the viewer — an element card is a column of auto
/// height, where the surface would shrink to its least height.
pub fn spawn_world_map_element(commands: &mut Commands, parent: Entity, cx: ElementCx) -> Entity {
    let host = commands
        .spawn((
            Node {
                width: Val::Px(DEFAULT_SIZE.x),
                height: Val::Px(DEFAULT_SIZE.y),
                flex_direction: FlexDirection::Column,
                ..default()
            },
            Name::new("worldmap-element"),
            ChildOf(parent),
        ))
        .id();
    spawn_world_map_specimen(commands, host, cx);
    host
}

/// The specimen's view: centred on the middle of [`SPECIMEN_GRID`] at the
/// default scale, sized like the surface of the floater at its default size.
fn specimen_view() -> WorldMapView {
    let region_width = f64::from(REGION_WIDTH_METRES);
    let image_px = minimap_math::surface_image_size(Vec2::new(
        DEFAULT_SIZE.x - SIDE_WIDTH - 6.0,
        DEFAULT_SIZE.y,
    ));
    WorldMapView {
        center_east: (f64::from(SPECIMEN_GRID.0) + 0.5) * region_width,
        center_north: (f64::from(SPECIMEN_GRID.1) + 0.5) * region_width,
        scale: world_map_math::WORLD_MAP_SCALE_DEFAULT,
        size: Vec2::new(
            minimap_math::u32_to_f32(image_px.x),
            minimap_math::u32_to_f32(image_px.y),
        ),
    }
}

/// A view's surface size, in whole pixels.
fn view_px(view: &WorldMapView) -> UVec2 {
    minimap_math::surface_image_size(view.size)
}

/// The specimen's region records and item layers, as the map-block and
/// map-item replies would have folded them in.
fn sample_world_map_model(cx: ElementCx) -> WorldMapModel {
    let mut model = WorldMapModel::default();
    for (name, dx, dy) in SPECIMEN_REGIONS {
        let grid_x = SPECIMEN_GRID.0.saturating_add_signed(dx);
        let grid_y = SPECIMEN_GRID.1.saturating_add_signed(dy);
        let grid_coordinates = GridCoordinates::new(grid_x, grid_y);
        let info = MapRegionInfo {
            name: RegionName::try_new(cx.text(name))
                .or_else(|_transformed| RegionName::try_new(name))
                .ok(),
            grid_coordinates,
            region_handle: RegionHandle::from(grid_coordinates),
            maturity: Maturity::Pg,
            region_flags: 0,
            size_x: 256,
            size_y: 256,
            agents: 0,
            water_height: 20,
            map_image_id: sl_types::key::TextureKey::from(sl_client_bevy::Uuid::nil()),
        };
        model.regions.insert((grid_x, grid_y), info);
    }
    let items = [
        (MapItemType::AgentLocations, (0, 0), (60.0, 80.0), 3, 0, ""),
        (MapItemType::AgentLocations, (1, 0), (120.0, 40.0), 1, 0, ""),
        (
            MapItemType::AgentLocations,
            (-1, 1),
            (200.0, 30.0),
            5,
            0,
            "",
        ),
        (
            MapItemType::Telehub,
            (0, 0),
            (128.0, 128.0),
            0,
            0,
            "Sample Telehub",
        ),
        (
            MapItemType::LandForSale,
            (0, -1),
            (64.0, 190.0),
            1024,
            500,
            "Test Parcel",
        ),
        (
            MapItemType::PgEvent,
            (1, 1),
            (100.0, 100.0),
            0,
            0,
            "Sample Event",
        ),
    ];
    let region_width = f64::from(REGION_WIDTH_METRES);
    for (kind, (dx, dy), (local_x, local_y), extra, extra2, name) in items {
        let grid_x = SPECIMEN_GRID.0.saturating_add_signed(dx);
        let grid_y = SPECIMEN_GRID.1.saturating_add_signed(dy);
        let handle = RegionHandle::from_grid(grid_x, grid_y);
        model
            .items
            .entry((handle.0, kind.to_u32()))
            .or_default()
            .push(MapItem {
                position: GlobalCoordinates::new(
                    f64::from(grid_x) * region_width + local_x,
                    f64::from(grid_y) * region_width + local_y,
                    0.0,
                ),
                id: None,
                extra,
                extra2,
                name: cx.text(name),
            });
    }
    model
}

/// Composite the specimen's surface through the live pipeline: the markers
/// [`gather_markers`] picks at the default layer toggles, and the frame through
/// [`run_world_map_compose`] — with no tiles, since those need the grid.
fn sample_world_map_surface(
    view: &WorldMapView,
    model: &WorldMapModel,
    selected: (u32, u32),
) -> Vec<u8> {
    let region_width = f64::from(REGION_WIDTH_METRES);
    let corner = |dx: i32, dy: i32, local: (f64, f64)| {
        (
            f64::from(SPECIMEN_GRID.0.saturating_add_signed(dx)) * region_width + local.0,
            f64::from(SPECIMEN_GRID.1.saturating_add_signed(dy)) * region_width + local.1,
        )
    };
    let job = WorldMapComposeJob {
        view: *view,
        surface_px: view_px(view),
        detail_grid: world_map_math::detail_regime(view.scale),
        markers: gather_markers(
            view,
            model,
            &sl_settings::SettingsStore::new(),
            Maturity::Pg,
        ),
        tracked: Some(corner(-1, -1, (180.0, 60.0))),
        selected: Some((
            f64::from(selected.0) * region_width + 128.0,
            f64::from(selected.1) * region_width + 128.0,
        )),
        agent: Some(corner(0, 0, (140.0, 100.0))),
        tiles: Vec::new(),
        track_color: crate::minimap::track_color(None),
    };
    run_world_map_compose(&job)
}

#[cfg(test)]
mod tests {
    use bevy::prelude::App;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{MapItemType, MapRegionInfo, Maturity, RegionHandle, Uuid};
    use sl_types::map::GridCoordinates;

    use super::{
        MenuDef, MenuItemDef, WORLD_MAP_MENU, WorldMapPlugin, effective_base_url, search_results,
    };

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

    /// The actions [`super::handle_world_map_actions`] dispatches explicitly.
    const HANDLED: &[&str] = &[
        "center-self",
        "find",
        "teleport-selected",
        "copy-slurl",
        "show-selection",
        "clear",
        "zoom-close",
        "zoom-medium",
        "zoom-far",
        "zoom-grid",
        "toggle-people",
        "toggle-infohubs",
        "toggle-land-sale",
        "toggle-events",
        "toggle-mature-events",
        "toggle-adult-events",
        "toggle-region-names",
    ];

    #[test]
    fn every_menu_action_has_a_handler() {
        let mut actions = Vec::new();
        collect_actions(&WORLD_MAP_MENU, &mut actions);
        for action in actions {
            assert!(
                HANDLED.contains(&action),
                "menu action {action:?} has no handler arm"
            );
        }
    }

    /// The map shares the viewer's clipboard, which is a resource of another
    /// plugin — so this pins that the map, standing alone, still has one.
    /// Without the resource, Bevy would not fail loudly: it would skip
    /// [`super::handle_world_map_actions`] for an unresolved parameter, and with
    /// it every world-map menu pick, not just Copy SLURL.
    #[test]
    fn the_plugin_registers_the_shared_clipboard() {
        let mut app = App::new();
        app.add_plugins(WorldMapPlugin);
        assert!(
            app.world()
                .contains_resource::<bevy::clipboard::Clipboard>(),
            "WorldMapPlugin must register the shared clipboard its action \
             handler reads"
        );
    }

    #[test]
    fn base_url_prefers_features_then_login_then_agni_cdn() {
        assert_eq!(
            effective_base_url(Some("http://f/"), Some("http://l/"), "localhost"),
            Some("http://f/".to_owned())
        );
        assert_eq!(
            effective_base_url(None, Some("http://l/"), "localhost"),
            Some("http://l/".to_owned())
        );
        assert_eq!(effective_base_url(None, None, "localhost"), None);
        assert_eq!(effective_base_url(None, None, "aditi"), None);
        assert_eq!(
            effective_base_url(None, None, "agni"),
            Some(sl_map_apis::map_tiles::DEFAULT_MAP_TILE_BASE_URL.to_owned())
        );
    }

    /// A region info fixture with just a name and grid coordinates.
    fn region(name: &str, x: u32, y: u32) -> MapRegionInfo {
        let grid_coordinates = GridCoordinates::new(x, y);
        MapRegionInfo {
            name: sl_types::map::RegionName::try_new(name).ok(),
            grid_coordinates,
            region_handle: RegionHandle::from(grid_coordinates),
            maturity: Maturity::Pg,
            region_flags: 0,
            size_x: 256,
            size_y: 256,
            agents: 0,
            water_height: 20,
            map_image_id: sl_types::key::TextureKey::from(Uuid::nil()),
        }
    }

    #[test]
    fn search_matches_prefix_first_then_alphabetical() {
        let regions = [
            region("Dunes", 1000, 1000),
            region("Da Boom", 1001, 1000),
            region("Sandy Dune", 1002, 1000),
            region("Elsewhere", 1003, 1000),
        ];
        let results = search_results("dun", regions.iter());
        let names: Vec<&str> = results.iter().map(|(name, _x, _y)| name.as_str()).collect();
        // Prefix match ("Dunes") first, then the substring match.
        assert_eq!(names, vec!["Dunes", "Sandy Dune"]);
        // A short query is a search like any other (Second Life runs one of
        // two letters); only an empty one yields nothing.
        assert_eq!(search_results("du", regions.iter()).len(), 2);
        assert_eq!(search_results("  ", regions.iter()).len(), 0);
    }

    /// A rated layer shows only up to the highest rating the account is shown,
    /// whatever its toggle says; Adult land goes by the rating alone.
    #[test]
    fn rated_layers_are_held_to_the_highest_rating_shown() {
        let mut store = sl_settings::SettingsStore::new();
        for name in [super::SETTING_MATURE_EVENTS, super::SETTING_ADULT_EVENTS] {
            store
                .register(name, sl_settings::SettingValue::Bool(true), "layer")
                .ok();
        }
        let shown = |highest| {
            [
                MapItemType::LandForSale,
                MapItemType::PgEvent,
                MapItemType::MatureEvent,
                MapItemType::AdultEvent,
                MapItemType::AdultLandForSale,
            ]
            .map(|kind| super::layer_shown(kind, &store, highest))
        };
        assert_eq!(shown(Maturity::Pg), [true, true, false, false, false]);
        assert_eq!(shown(Maturity::Mature), [true, true, true, false, false]);
        assert_eq!(shown(Maturity::Adult), [true; 5]);
    }

    /// Every sample marker passes the live marker filter at the default layer
    /// toggles and lands on the specimen's surface, and the specimen's query
    /// finds the selected region among its results.
    #[test]
    fn the_specimen_sample_reaches_the_live_helpers() {
        let cx = sl_viewer_ui_core::ui_element::ElementCx::new();
        let model = super::sample_world_map_model(cx);
        let view = super::specimen_view();
        let markers = super::gather_markers(
            &view,
            &model,
            &sl_settings::SettingsStore::new(),
            Maturity::Pg,
        );
        assert_eq!(markers.len(), 6);
        let results = search_results("Sam", model.regions.values());
        assert!(
            results
                .iter()
                .any(|(_name, x, y)| (*x, *y) == super::SPECIMEN_GRID),
            "the selected region is not a result: {results:?}"
        );
        let pixels = super::sample_world_map_surface(&view, &model, super::SPECIMEN_GRID);
        let px = super::view_px(&view);
        assert_eq!(
            pixels.len(),
            usize::try_from(px.x.saturating_mul(px.y).saturating_mul(4)).unwrap_or(0)
        );
    }

    /// A map item at `(x, y)` global metres.
    fn item(x: f64, y: f64, extra: i32) -> sl_client_bevy::MapItem {
        sl_client_bevy::MapItem {
            position: sl_client_bevy::GlobalCoordinates::new(x, y, 0.0),
            id: None,
            extra,
            extra2: 0,
            name: String::new(),
        }
    }

    /// Agent locations are a region's whole answer and replace what was
    /// known; any other kind arrives spread over many replies, and repeated,
    /// so it is added to and never doubled.
    #[test]
    fn item_replies_fold_by_kind() {
        use sl_client_bevy::MapItemType;
        let mut layers = std::collections::HashMap::new();
        let here = RegionHandle::from_grid(1000, 1000).0;
        let agents = MapItemType::AgentLocations;
        super::fold_items(&mut layers, agents, &[item(256_010.0, 256_010.0, 2)]);
        super::fold_items(&mut layers, agents, &[item(256_020.0, 256_020.0, 1)]);
        assert_eq!(
            layers.get(&(here, agents.to_u32())),
            Some(&vec![item(256_020.0, 256_020.0, 1)]),
            "the later answer is the region's dots"
        );

        let land = MapItemType::LandForSale;
        super::fold_items(&mut layers, land, &[item(256_010.0, 256_010.0, 16)]);
        super::fold_items(
            &mut layers,
            land,
            &[
                item(256_030.0, 256_030.0, 32),
                item(256_010.0, 256_010.0, 16),
            ],
        );
        assert_eq!(
            layers.get(&(here, land.to_u32())),
            Some(&vec![
                item(256_010.0, 256_010.0, 16),
                item(256_030.0, 256_030.0, 32)
            ]),
            "a second reply adds its parcels and repeats none"
        );
    }

    /// The probe's readout names each region by its cell and tells an agent
    /// location that counts nobody — the grids' "this region is empty" —
    /// from one that is drawn.
    #[test]
    fn the_readout_says_which_items_are_drawn() {
        /// An item layer as the test reads it: its kind, and where each item
        /// is and whether it is drawn.
        type Layer = (u32, Vec<([f64; 2], bool)>);
        use sl_client_bevy::MapItemType;
        let mut app = App::new();
        let mut model = super::WorldMapModel::default();
        let _previous = model
            .regions
            .insert((1000, 1000), region("Home", 1000, 1000));
        let here = RegionHandle::from_grid(1000, 1000).0;
        let agents = MapItemType::AgentLocations;
        super::fold_items(
            &mut model.items,
            agents,
            &[item(256_128.0, 256_064.0, 2), item(256_001.0, 256_001.0, 0)],
        );
        super::fold_items(
            &mut model.items,
            MapItemType::Telehub,
            &[item(256_010.0, 256_010.0, 0)],
        );
        assert!(model.items.contains_key(&(here, agents.to_u32())));
        app.insert_resource(model);
        let readout = super::world_map_readout(app.world_mut());
        assert_eq!(
            readout
                .regions
                .iter()
                .map(|region| (region.name.as_str(), region.grid))
                .collect::<Vec<_>>(),
            vec![("Home", [1000, 1000])]
        );
        let layers: Vec<Layer> = readout
            .items
            .iter()
            .map(|layer| {
                (
                    layer.kind,
                    layer
                        .items
                        .iter()
                        .map(|item| (item.at, item.drawn))
                        .collect(),
                )
            })
            .collect();
        assert_eq!(
            layers,
            vec![
                // A telehub's `Extra` is always zero, and it is drawn.
                (1, vec![([10.0, 10.0], true)]),
                (6, vec![([128.0, 64.0], true), ([1.0, 1.0], false)]),
            ]
        );
    }

    /// A `MapBlockReply` entry at `cell` named `name` with the `Access` byte
    /// `access` (a terminator at `(0, 0)`, an empty cell with no name).
    fn record(cell: (u32, u32), name: &str, access: u8) -> sl_client_bevy::MapBlockRecord {
        sl_client_bevy::MapBlockRecord {
            grid_coordinates: GridCoordinates::new(cell.0, cell.1),
            name: name.to_owned(),
            access,
            region_flags: 0,
            water_height: 0,
            agents: 0,
            map_image_id: Uuid::nil(),
            size: None,
        }
    }

    /// One reply holding `blocks`, as the session delivers it.
    fn batch(blocks: Vec<sl_client_bevy::MapBlockRecord>) -> sl_client_bevy::SlEvent {
        sl_client_bevy::SlEvent(sl_client_bevy::SlSessionEvent::MapBlockBatch(Box::new(
            sl_client_bevy::MapBlockBatch {
                flags: sl_client_bevy::MapRequestFlags(0),
                blocks,
            },
        )))
    }

    /// A reply's region entry as the session also delivers it, one region
    /// at a time.
    fn block(name: &str, x: u32, y: u32) -> sl_client_bevy::SlEvent {
        sl_client_bevy::SlEvent(sl_client_bevy::SlSessionEvent::MapBlock(Box::new(region(
            name, x, y,
        ))))
    }

    /// A cell the grid answers with a region that is up is a place; a
    /// nameless entry, or a region that is down, is not; an answer about
    /// other cells, or a search's closing entry, says nothing about it.
    #[test]
    fn a_reply_says_whether_a_clicked_cell_is_a_place() {
        use super::{CellVerdict, cell_verdict};
        let reply = |blocks| sl_client_bevy::MapBlockBatch {
            flags: sl_client_bevy::MapRequestFlags(0),
            blocks,
        };
        let cell = (1001, 1000);
        assert_eq!(
            cell_verdict(&reply(vec![record(cell, "Neighbour", 13)]), cell),
            Some(CellVerdict::Region)
        );
        assert_eq!(
            cell_verdict(&reply(vec![record(cell, "", 255)]), cell),
            Some(CellVerdict::Empty)
        );
        assert_eq!(
            cell_verdict(&reply(vec![record(cell, "Neighbour", 254)]), cell),
            Some(CellVerdict::Empty),
            "a region that is down is no place to go"
        );
        assert_eq!(
            cell_verdict(
                &reply(vec![
                    record((1000, 1000), "Home", 13),
                    record((0, 0), "x", 255)
                ]),
                cell
            ),
            None
        );
    }

    /// What the search and cell-check tests read the map's commands from.
    #[derive(bevy::prelude::Resource, Default)]
    struct Sent(Vec<sl_client_bevy::Command>);

    /// Keep every command the map sent.
    fn keep_sent(
        mut reader: bevy::prelude::MessageReader<sl_client_bevy::SlCommand>,
        mut sent: bevy::prelude::ResMut<Sent>,
    ) {
        sent.0
            .extend(reader.read().map(|command| command.0.clone()));
    }

    /// An app running the map's event intake, cell-check resolution and
    /// search over a stand-in floater whose search field holds `text`;
    /// answers the app and the field.
    fn map_app(text: &str) -> (App, bevy::prelude::Entity) {
        use bevy::prelude::{Entity, IntoScheduleConfigs as _, Update};
        let mut app = App::new();
        app.add_message::<sl_client_bevy::SlEvent>()
            .add_message::<sl_client_bevy::SlCommand>()
            .add_message::<crate::intents::BeginTeleportFlow>()
            .init_resource::<super::WorldMapState>()
            .init_resource::<super::WorldMapModel>()
            .init_resource::<crate::social::MapTracking>()
            .init_resource::<bevy::text::FontCx>()
            .init_resource::<bevy::text::LayoutCx>()
            .init_resource::<Sent>()
            .add_systems(
                Update,
                (
                    super::ingest_world_map_events,
                    super::resolve_world_map_cell_check,
                    super::drive_world_map_search,
                    keep_sent,
                )
                    .chain(),
            );
        let world = app.world_mut();
        let root = world.spawn(crate::ui::UiPanelShown(true)).id();
        let results = world.spawn_empty().id();
        let field = world.spawn(bevy::text::EditableText::new(text)).id();
        world.insert_resource(super::WorldMapUi {
            root,
            surface: Entity::PLACEHOLDER,
            image: bevy::prelude::Handle::default(),
            tooltip: Entity::PLACEHOLDER,
            tooltip_text: Entity::PLACEHOLDER,
            search_field: field,
            results,
            location_text: Entity::PLACEHOLDER,
            field_x: Entity::PLACEHOLDER,
            field_y: Entity::PLACEHOLDER,
            field_z: Entity::PLACEHOLDER,
            friends_combo: Entity::PLACEHOLDER,
            landmarks_combo: Entity::PLACEHOLDER,
            labels: Vec::new(),
        });
        (app, field)
    }

    /// The region searches the map sent, in order.
    fn searches(app: &App) -> Vec<String> {
        app.world()
            .resource::<Sent>()
            .0
            .iter()
            .filter_map(|command| match command {
                sl_client_bevy::Command::RequestMapByName { name } => Some(name.clone()),
                _other => None,
            })
            .collect()
    }

    /// How many result rows, and "none found" lines, the list holds.
    fn lines(app: &mut App) -> (usize, usize) {
        let world = app.world_mut();
        let rows = world
            .query::<&super::WorldMapResultRow>()
            .iter(world)
            .count();
        let notes = world
            .query::<&super::WorldMapResultsNote>()
            .iter(world)
            .count();
        (rows, notes)
    }

    /// Ask for a search, as `Enter` or the Find button does.
    fn commit(app: &mut App) {
        app.world_mut()
            .resource_mut::<super::WorldMapState>()
            .search
            .commit = true;
    }

    /// A search runs when it is asked for and not as the field is typed in;
    /// the list says "none found" once the grid's closing entry for that
    /// search arrives with no region matching, and not before — nor for a
    /// search that did find its region, nor for an older search's ending.
    #[test]
    fn a_search_runs_when_asked_and_says_when_it_found_nothing() {
        let (mut app, field) = map_app("Nowhere");
        app.update();
        assert_eq!(
            searches(&app),
            Vec::<String>::new(),
            "typing searches nothing"
        );

        commit(&mut app);
        app.update();
        assert_eq!(searches(&app), vec!["Nowhere".to_owned()]);
        assert_eq!(
            lines(&mut app),
            (0, 0),
            "nothing is said before the grid ends it"
        );

        // Both grids end the reply with the searched text at cell (0, 0);
        // case is the grid's to choose.
        app.world_mut()
            .write_message(batch(vec![record((0, 0), "nowhere", 255)]));
        app.update();
        assert_eq!(lines(&mut app), (0, 1), "the finished search found nothing");

        // A new search takes the note away, and an older search's ending
        // arriving late does not bring it back.
        let _old = app
            .world_mut()
            .entity_mut(field)
            .insert(bevy::text::EditableText::new("Neigh"));
        app.update();
        assert_eq!(
            searches(&app).len(),
            1,
            "editing the field searches nothing"
        );
        commit(&mut app);
        app.update();
        app.world_mut()
            .write_message(batch(vec![record((0, 0), "Nowhere", 255)]));
        app.update();
        assert_eq!(lines(&mut app), (0, 0));

        app.world_mut()
            .write_message(block("Neighbour", 1001, 1000));
        app.world_mut().write_message(batch(vec![
            record((1001, 1000), "Neighbour", 13),
            record((0, 0), "Neigh", 255),
        ]));
        app.update();
        assert_eq!(
            searches(&app),
            vec!["Nowhere".to_owned(), "Neigh".to_owned()]
        );
        assert_eq!(lines(&mut app), (1, 0), "a search that found its region");
    }

    /// What [`count_label_changes`] saw in the last frame: how many entities
    /// (region labels, or the hover tooltip) had their `Node`, their
    /// `Visibility` and their text changed.
    #[derive(bevy::prelude::Resource, Default, Debug, PartialEq, Eq)]
    struct LabelChanges {
        /// Wrappers whose `Node` changed.
        nodes: usize,
        /// Wrappers whose `Visibility` changed.
        visibilities: usize,
        /// Label texts that changed.
        texts: usize,
    }

    /// Count this frame's changes to the region labels, in `Last` so every
    /// write of the frame is seen.
    fn count_label_changes(
        nodes: bevy::prelude::Query<(), bevy::prelude::Changed<bevy::prelude::Node>>,
        visibilities: bevy::prelude::Query<(), bevy::prelude::Changed<bevy::prelude::Visibility>>,
        texts: bevy::prelude::Query<(), bevy::prelude::Changed<bevy::prelude::Text>>,
        mut changes: bevy::prelude::ResMut<LabelChanges>,
    ) {
        *changes = LabelChanges {
            nodes: nodes.iter().count(),
            visibilities: visibilities.iter().count(),
            texts: texts.iter().count(),
        };
    }

    /// A world map of nothing but its window and its surface.
    fn ui_of(root: bevy::prelude::Entity, surface: bevy::prelude::Entity) -> super::WorldMapUi {
        use bevy::prelude::{Entity, Handle};
        super::WorldMapUi {
            root,
            surface,
            image: Handle::default(),
            tooltip: Entity::PLACEHOLDER,
            tooltip_text: Entity::PLACEHOLDER,
            search_field: Entity::PLACEHOLDER,
            results: Entity::PLACEHOLDER,
            location_text: Entity::PLACEHOLDER,
            field_x: Entity::PLACEHOLDER,
            field_y: Entity::PLACEHOLDER,
            field_z: Entity::PLACEHOLDER,
            friends_combo: Entity::PLACEHOLDER,
            landmarks_combo: Entity::PLACEHOLDER,
            labels: Vec::new(),
        }
    }

    /// A request for a place opens the map there also where it was never open
    /// before, so that its content is not built yet.
    #[test]
    fn a_request_opens_a_map_that_was_never_open() {
        let mut app = App::new();
        app.add_message::<super::OpenWorldMap>()
            .init_resource::<super::WorldMapState>()
            .add_systems(bevy::prelude::Update, super::handle_open_world_map);
        let world = app.world_mut();
        let root = world.spawn_empty().id();
        let map =
            super::spawn_floater(&mut world.commands(), root, super::world_map_floater_spec()).root;
        world.flush();
        let (east, north) = (1000.5 * 256.0, 1000.25 * 256.0);
        world.write_message(super::OpenWorldMap { east, north });
        app.update();
        let world = app.world();
        assert_eq!(
            world
                .get::<crate::ui::UiPanelShown>(map)
                .map(|shown| shown.0),
            Some(true)
        );
        let state = world.resource::<super::WorldMapState>();
        assert_eq!((state.center, state.centered), ((east, north), true));
    }

    /// The cursor near the top edge of a map taller than the largest image
    /// stands on the spot drawn there: the image is enlarged by one factor in
    /// both directions, so the spot is as far from the centre as that says.
    #[test]
    fn a_cursor_near_the_edge_of_a_tall_world_map_is_on_the_spot_drawn_there() {
        use bevy::prelude::{Assets, Image, UVec2, Update, Vec2};
        let mut app = App::new();
        let center = (1000.5 * 256.0, 1000.5 * 256.0);
        // 128 px a region, so 2 m an image pixel.
        let state = super::WorldMapState {
            center,
            centered: true,
            scale: 128.0,
            scale_loaded: true,
            ..super::WorldMapState::default()
        };
        app.insert_resource(state)
            .insert_resource(crate::settings::ViewerSettings::from_store_for_test(
                sl_settings::SettingsStore::new(),
            ))
            .init_resource::<bevy::prelude::Time>()
            .init_resource::<sl_client_bevy::SlIdentity>()
            .init_resource::<super::AvatarState>()
            .init_resource::<crate::world_api::TerrainState>()
            .init_resource::<Assets<Image>>()
            .add_systems(Update, super::drive_world_map_view);
        let world = app.world_mut();
        let root = world.spawn(crate::ui::UiPanelShown(true)).id();
        // The cursor 100 px right of the centre and 10 px under the top edge.
        let surface = world
            .spawn((
                bevy::ui::ComputedNode {
                    size: Vec2::new(400.0, 590.0),
                    inverse_scale_factor: 1.0,
                    ..bevy::ui::ComputedNode::default()
                },
                bevy::ui::RelativeCursorPosition {
                    cursor_over: true,
                    normalized: Some(Vec2::new(0.25, 10.0 / 590.0 - 0.5)),
                },
            ))
            .id();
        world.insert_resource(ui_of(root, surface));
        app.update();

        let state = app.world().resource::<super::WorldMapState>();
        assert_eq!(state.surface_px, UVec2::new(347, 512));
        let under_cursor = state
            .cursor
            .map(|cursor| state.view.global_from_view(cursor));
        let metres_per_px = 2.0 * 512.0 / 590.0;
        let (east, north) = (
            center.0 + 100.0 * metres_per_px,
            center.1 + 285.0 * metres_per_px,
        );
        // Within a metre: the image's width is rounded to whole pixels.
        assert!(
            under_cursor
                .is_some_and(|spot| (spot.0 - east).abs() < 1.0 && (spot.1 - north).abs() < 1.0),
            "{under_cursor:?}, not ({east}, {north})"
        );
    }

    /// A still world map rewrites none of its region labels: a `Node` written
    /// every frame trips the UI layout gate into a full relayout on every frame
    /// the map is open. A pan still moves the label.
    #[test]
    fn a_still_world_map_leaves_its_region_labels_unchanged() {
        use bevy::prelude::{Last, Node, Update, Val, Vec2};
        let mut app = App::new();
        // A 256 px surface at 128 px a region, centred on the middle of
        // region (1000, 1000), so its north-west corner sits at (64, 64).
        let mut state = super::WorldMapState::default();
        state.view.size = Vec2::new(256.0, 256.0);
        state.view.center_east = 1000.5 * 256.0;
        state.view.center_north = 1000.5 * 256.0;
        state.surface_px = bevy::prelude::UVec2::new(256, 256);
        let mut model = super::WorldMapModel::default();
        let _previous = model
            .regions
            .insert((1000, 1000), region("Home", 1000, 1000));
        app.insert_resource(state)
            .insert_resource(model)
            .insert_resource(crate::settings::ViewerSettings::from_store_for_test(
                sl_settings::SettingsStore::new(),
            ))
            .init_resource::<LabelChanges>()
            .add_systems(Update, super::layout_world_map_labels)
            .add_systems(Last, count_label_changes);
        let world = app.world_mut();
        let root = world.spawn(crate::ui::UiPanelShown(true)).id();
        let surface = world
            .spawn(bevy::ui::ComputedNode {
                size: Vec2::new(256.0, 256.0),
                inverse_scale_factor: 1.0,
                ..bevy::ui::ComputedNode::default()
            })
            .id();
        world.insert_resource(ui_of(root, surface));

        // The first frame grows the pool; the second places and names it.
        app.update();
        app.update();
        // The first pooled label's insets; `None` if the map grew no label.
        let inset = |app: &App| {
            let (wrapper, _text) = *app.world().resource::<super::WorldMapUi>().labels.first()?;
            app.world()
                .get::<Node>(wrapper)
                .map(|node| (node.left, node.top))
        };
        assert_eq!(inset(&app), Some((Val::Px(67.0), Val::Px(66.0))));

        for frame in 0..3 {
            app.update();
            assert_eq!(
                *app.world().resource::<LabelChanges>(),
                LabelChanges::default(),
                "still frame {frame} rewrote a label"
            );
        }

        // A pan of 64 m east is 32 px west on the surface.
        app.world_mut()
            .resource_mut::<super::WorldMapState>()
            .view
            .center_east += 64.0;
        app.update();
        assert_eq!(inset(&app), Some((Val::Px(35.0), Val::Px(66.0))));
        assert_eq!(
            *app.world().resource::<LabelChanges>(),
            LabelChanges {
                nodes: 1,
                visibilities: 0,
                texts: 0,
            },
            "a pan moves the label and touches nothing else"
        );
    }

    /// A cursor resting on the world map rewrites none of the hover tooltip: a
    /// `Node` written every frame trips the UI layout gate into a full relayout
    /// on every frame the cursor rests there, and a `Visibility` written every
    /// frame re-runs its propagation, hovering or not. A cursor that moves
    /// still moves the tooltip, and one that leaves still hides it.
    #[test]
    fn a_resting_cursor_leaves_the_world_map_tooltip_unchanged() {
        use bevy::prelude::{Last, Node, Text, Update, Val, Vec2, Visibility};
        let mut app = App::new();
        crate::i18n::install_untranslated(&mut app);
        // A 256 px surface at 128 px a region, centred on the middle of
        // region (1000, 1000), with the cursor on that middle.
        let mut state = super::WorldMapState::default();
        state.view.size = Vec2::new(256.0, 256.0);
        state.view.center_east = 1000.5 * 256.0;
        state.view.center_north = 1000.5 * 256.0;
        state.cursor = Some(Vec2::new(128.0, 128.0));
        state.cursor_node = Some(Vec2::new(128.0, 128.0));
        let mut model = super::WorldMapModel::default();
        let _previous = model
            .regions
            .insert((1000, 1000), region("Home", 1000, 1000));
        app.insert_resource(state)
            .insert_resource(model)
            .init_resource::<LabelChanges>()
            .add_systems(Update, super::update_world_map_hover)
            .add_systems(Last, count_label_changes);
        let world = app.world_mut();
        let root = world.spawn(crate::ui::UiPanelShown(true)).id();
        let tooltip = world.spawn((Node::default(), Visibility::Hidden)).id();
        let tooltip_text = world.spawn(Text::default()).id();
        world.insert_resource(super::WorldMapUi {
            tooltip,
            tooltip_text,
            ..ui_of(root, bevy::prelude::Entity::PLACEHOLDER)
        });
        let placed = |app: &App| {
            let node = app.world().get::<Node>(tooltip)?;
            let visibility = app.world().get::<Visibility>(tooltip)?;
            Some((node.left, node.top, *visibility))
        };
        let set_cursor = |app: &mut App, cursor: Option<Vec2>| {
            let mut state = app.world_mut().resource_mut::<super::WorldMapState>();
            state.cursor = cursor;
            state.cursor_node = cursor;
        };

        // The first frame places, shows and names the tooltip.
        app.update();
        assert_eq!(
            placed(&app),
            Some((Val::Px(140.0), Val::Px(140.0), Visibility::Inherited))
        );
        for frame in 0..3 {
            app.update();
            assert_eq!(
                *app.world().resource::<LabelChanges>(),
                LabelChanges::default(),
                "resting frame {frame} rewrote the tooltip"
            );
        }

        // A drift too small to see moves nothing either.
        set_cursor(&mut app, Some(Vec2::new(128.05, 128.0)));
        app.update();
        assert_eq!(
            *app.world().resource::<LabelChanges>(),
            LabelChanges::default(),
            "a sub-pixel drift rewrote the tooltip"
        );

        // A real move moves the tooltip, over the same region, so its text and
        // visibility stay as they were.
        set_cursor(&mut app, Some(Vec2::new(133.0, 128.0)));
        app.update();
        assert_eq!(
            placed(&app),
            Some((Val::Px(145.0), Val::Px(140.0), Visibility::Inherited))
        );
        assert_eq!(
            *app.world().resource::<LabelChanges>(),
            LabelChanges {
                nodes: 1,
                visibilities: 0,
                texts: 0,
            },
            "a move moves the tooltip and touches nothing else"
        );

        // Leaving the map hides it, once.
        set_cursor(&mut app, None);
        app.update();
        assert_eq!(
            placed(&app),
            Some((Val::Px(145.0), Val::Px(140.0), Visibility::Hidden))
        );
        assert_eq!(
            *app.world().resource::<LabelChanges>(),
            LabelChanges {
                nodes: 0,
                visibilities: 1,
                texts: 0,
            },
            "leaving the map hides the tooltip and touches nothing else"
        );
        app.update();
        assert_eq!(
            *app.world().resource::<LabelChanges>(),
            LabelChanges::default(),
            "a hidden tooltip was rewritten"
        );
    }

    /// The teleports the map asked for, as (cell, region-local x, y).
    fn teleports(app: &App) -> Vec<(GridCoordinates, f32, f32)> {
        app.world()
            .resource::<Sent>()
            .0
            .iter()
            .filter_map(|command| match command {
                sl_client_bevy::Command::Teleport {
                    region_handle,
                    position,
                    ..
                } => Some((
                    GridCoordinates::from(*region_handle),
                    position.x(),
                    position.y(),
                )),
                _other => None,
            })
            .collect()
    }

    /// A double-clicked cell the map knew no region in is gone to only once
    /// the grid names a region there: an empty cell is neither tracked nor
    /// gone to, and its check stays to say so; a region is tracked at the
    /// clicked spot and gone to.
    #[test]
    fn a_double_clicked_unknown_cell_is_gone_to_only_once_the_grid_names_a_region() {
        use super::{CellCheck, CellVerdict};
        let (mut app, _field) = map_app("");
        let check = |cell: (u32, u32)| CellCheck {
            cell,
            spot: (
                f64::from(cell.0) * 256.0 + 40.0,
                f64::from(cell.1) * 256.0 + 50.0,
            ),
            local: (40, 50),
            teleport: true,
            verdict: None,
        };
        let ocean = (1002, 1000);
        app.world_mut()
            .resource_mut::<super::WorldMapState>()
            .cell_check = Some(check(ocean));
        // An answer about another cell leaves it waiting.
        app.world_mut()
            .write_message(batch(vec![record((1003, 1000), "", 255)]));
        app.update();
        assert_eq!(
            app.world().resource::<super::WorldMapState>().cell_check,
            Some(check(ocean))
        );
        app.world_mut()
            .write_message(batch(vec![record(ocean, "", 255)]));
        app.update();
        assert_eq!(
            app.world()
                .resource::<super::WorldMapState>()
                .cell_check
                .and_then(|check| check.verdict),
            Some(CellVerdict::Empty)
        );
        assert_eq!(
            app.world().resource::<crate::social::MapTracking>().target,
            None
        );
        assert_eq!(teleports(&app), Vec::new(), "an empty cell is gone to");

        let land = (1001, 1000);
        app.world_mut()
            .resource_mut::<super::WorldMapState>()
            .cell_check = Some(check(land));
        app.world_mut()
            .write_message(block("Neighbour", 1001, 1000));
        app.world_mut()
            .write_message(batch(vec![record(land, "Neighbour", 13)]));
        app.update();
        assert_eq!(
            app.world().resource::<super::WorldMapState>().cell_check,
            None
        );
        assert_eq!(
            app.world().resource::<crate::social::MapTracking>().target,
            Some(crate::social::TrackTarget::Location {
                east: 1001.0 * 256.0 + 40.0,
                north: 1000.0 * 256.0 + 50.0,
                up: 0.0,
            })
        );
        assert_eq!(
            teleports(&app),
            vec![(GridCoordinates::new(1001, 1000), 40.0, 50.0)]
        );
    }
}
