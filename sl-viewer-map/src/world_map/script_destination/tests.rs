//! What the map does when a script points at a place.

use bevy::text::{EditableText, FontCx, LayoutCx};
use pretty_assertions::assert_eq;
use sl_client_bevy::{
    Direction, GridCoordinates, MapBlockBatch, MapBlockRecord, MapRequestFlags, Maturity,
    RegionHandle, SlIdentity, TextureKey, Uuid,
};
use sl_settings::{Scope, SettingValue};
use sl_types::map::RegionName;

use super::*;
use crate::world_api::{AvatarState, TerrainState};
use crate::world_map::track::follow_tracked;
use crate::world_map::{WorldMapUi, drive_world_map_search, ingest_world_map_events};

/// A boxed error so a test can use `?` rather than `unwrap`.
type TestError = Box<dyn core::error::Error>;

/// What the map's systems sent.
#[derive(Resource, Debug, Default)]
struct Sent {
    /// The names searched for.
    searches: Vec<String>,
    /// How often a window was brought to the front.
    raises: usize,
}

/// Keep what the map's systems sent.
fn keep_sent(
    mut commands: MessageReader<SlCommand>,
    mut raises: MessageReader<FloaterCommand>,
    mut sent: ResMut<Sent>,
) {
    for command in commands.read() {
        if let Command::RequestMapByName { name } = &command.0 {
            sent.searches.push(name.clone());
        }
    }
    sent.raises = sent.raises.saturating_add(raises.read().count());
}

/// The map's closed window and its search field.
#[derive(Debug, Clone, Copy)]
struct Window {
    /// The window.
    root: Entity,
    /// The search field.
    field: Entity,
}

/// An app with the map's tracking, search and window.
fn app() -> (App, Window) {
    let mut settings = ViewerSettings::from_store_for_test(sl_settings::SettingsStore::new());
    crate::world_map::register_settings(&mut settings);
    let mut app = App::new();
    app.init_resource::<WorldMapState>()
        .init_resource::<WorldMapModel>()
        .init_resource::<MapTracking>()
        .init_resource::<ScriptDestination>()
        .init_resource::<AvatarState>()
        .init_resource::<TerrainState>()
        .init_resource::<SlIdentity>()
        .init_resource::<FontCx>()
        .init_resource::<LayoutCx>()
        .init_resource::<Sent>()
        .insert_resource(settings)
        .add_message::<SlEvent>()
        .add_message::<SlCommand>()
        .add_message::<FloaterCommand>()
        .add_systems(
            Update,
            (
                ingest_world_map_events,
                follow_script_destinations,
                follow_tracked,
                drive_world_map_search,
                keep_sent,
            )
                .chain(),
        );
    let world = app.world_mut();
    let parent = world.spawn_empty().id();
    let root = crate::floater::spawn_floater(
        &mut world.commands(),
        parent,
        crate::world_map::world_map_floater_spec(),
    )
    .root;
    world.flush();
    let results = world.spawn_empty().id();
    let field = world.spawn(EditableText::new("")).id();
    world.insert_resource(WorldMapUi {
        root,
        surface: Entity::PLACEHOLDER,
        image: Handle::default(),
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
    app.update();
    (app, Window { root, field })
}

/// A script's request for `at` in `region`, as the grid delivers it.
fn pointed(region: &str, at: (f32, f32, f32), flags: Option<u32>) -> Result<SlEvent, TestError> {
    Ok(SlEvent(SlSessionEvent::ScriptTeleport(Box::new(
        ScriptTeleportRequest {
            object_name: "Signpost".to_owned(),
            region_name: Some(RegionName::try_new(region)?),
            position: RegionCoordinates::new(at.0, at.1, at.2),
            look_at: Direction::new(0.0, 0.0, 0.0),
            flags: flags.map(ScriptTeleportFlags),
        },
    ))))
}

/// The grid's word that the region `name` is at (1010, 1020).
fn region_reply(name: &str) -> Result<SlEvent, TestError> {
    Ok(SlEvent(SlSessionEvent::MapBlock(Box::new(MapRegionInfo {
        name: Some(RegionName::try_new(name)?),
        grid_coordinates: GridCoordinates::new(1010, 1020),
        region_handle: RegionHandle::from_grid(1010, 1020),
        maturity: Maturity::Pg,
        region_flags: 0,
        size_x: 256,
        size_y: 256,
        agents: 0,
        water_height: 20,
        map_image_id: TextureKey::from(Uuid::nil()),
    }))))
}

/// The closing entry of a search for `name`.
fn search_end(name: &str) -> SlEvent {
    SlEvent(SlSessionEvent::MapBlockBatch(Box::new(MapBlockBatch {
        flags: MapRequestFlags(0),
        blocks: vec![MapBlockRecord {
            grid_coordinates: GridCoordinates::new(0, 0),
            name: name.to_owned(),
            access: 255,
            region_flags: 0,
            water_height: 0,
            agents: 0,
            map_image_id: Uuid::nil(),
            size: None,
        }],
    })))
}

/// Deliver `event` and run a frame.
fn deliver(app: &mut App, event: SlEvent) {
    app.world_mut().write_message(event);
    app.update();
}

/// What is tracked.
fn target(app: &App) -> Option<TrackTarget> {
    app.world().resource::<MapTracking>().target
}

/// Whether the map is open.
fn is_open(app: &App, window: Window) -> Option<bool> {
    app.world()
        .get::<UiPanelShown>(window.root)
        .map(|shown| shown.0)
}

/// Metres `local` into the region `grid`.
fn metres(grid: u32, local: f64) -> f64 {
    f64::from(grid).mul_add(f64::from(REGION_WIDTH_METRES), local)
}

/// The whole metres (10, 20, 30) of the region at (1010, 1020).
fn spot() -> TrackTarget {
    TrackTarget::Location {
        east: metres(1010, 10.0),
        north: metres(1020, 20.0),
        up: 30.0,
    }
}

/// A place in a region the map has not heard of opens the map at once, is
/// looked up by name as a search of the map's, and is tracked, selected and
/// shown once the grid says where the region is, under the region's own name.
#[test]
fn a_place_in_an_unknown_region_is_looked_up_and_tracked() -> Result<(), TestError> {
    let (mut app, window) = app();
    assert_eq!(is_open(&app, window), Some(false));
    deliver(&mut app, pointed("far region", (10.75, 20.25, 30.5), None)?);
    assert_eq!(is_open(&app, window), Some(true));
    assert_eq!(target(&app), None);
    assert_eq!(
        app.world().resource::<Sent>().searches,
        vec!["far region".to_owned()]
    );
    assert_eq!(
        app.world()
            .get::<EditableText>(window.field)
            .map(|field| field.value().to_string()),
        Some("far region".to_owned()),
        "the search field says what is looked for"
    );

    deliver(&mut app, region_reply("Far Region")?);
    assert_eq!(target(&app), Some(spot()));
    let place = app.world().resource::<MapTracking>().place().cloned();
    assert_eq!(place.map(|place| place.name), Some("Far Region".to_owned()));
    let state = app.world().resource::<WorldMapState>();
    assert_eq!(state.selected, Some((1010, 1020)));
    assert_eq!(state.pending_height, Some(30));
    assert_eq!(state.center, (metres(1010, 10.0), metres(1020, 20.0)));
    assert_eq!(
        state.search.results,
        vec![("Far Region".to_owned(), 1010, 1020)]
    );
    Ok(())
}

/// A place in a region the map knows is tracked without asking the grid, in
/// place of what was tracked, and is shown again when a script points there
/// again after the map was moved away.
#[test]
fn a_place_in_a_known_region_is_tracked_at_once() -> Result<(), TestError> {
    let (mut app, _window) = app();
    deliver(&mut app, region_reply("Far Region")?);
    app.world_mut().resource_mut::<MapTracking>().target = Some(TrackTarget::Location {
        east: 1.0,
        north: 2.0,
        up: 3.0,
    });
    for _again in 0..2 {
        deliver(&mut app, pointed("FAR REGION", (10.0, 20.0, 30.0), None)?);
        assert_eq!(target(&app), Some(spot()));
        let mut state = app.world_mut().resource_mut::<WorldMapState>();
        assert_eq!(state.center, (metres(1010, 10.0), metres(1020, 20.0)));
        assert_eq!(state.selected, Some((1010, 1020)));
        state.center = (0.0, 0.0);
        state.selected = None;
    }
    assert_eq!(
        app.world().resource::<Sent>().searches,
        Vec::<String>::new()
    );
    Ok(())
}

/// The request's flags say whether the map opens, and whether one that is
/// open comes to the front. The place is tracked either way.
#[test]
fn the_flags_say_whether_the_map_opens() -> Result<(), TestError> {
    for (flags, opens, raises) in [
        (Some(0), false, 0),
        (Some(ScriptTeleportFlags::FOCUS_MAP), false, 0),
        (Some(ScriptTeleportFlags::SHOW_MAP), true, 0),
        (Some(3), true, 1),
        (None, true, 1),
    ] {
        let (mut app, window) = app();
        deliver(&mut app, region_reply("Far Region")?);
        deliver(&mut app, pointed("Far Region", (10.0, 20.0, 30.0), flags)?);
        assert_eq!(target(&app), Some(spot()), "flags {flags:?}");
        assert_eq!(is_open(&app, window), Some(opens), "flags {flags:?}");
        assert_eq!(
            app.world().resource::<Sent>().raises,
            raises,
            "flags {flags:?}"
        );
    }
    Ok(())
}

/// With `ScriptsCanShowUI` off a script's request does nothing at all.
#[test]
fn the_setting_keeps_scripts_from_the_map() -> Result<(), TestError> {
    let (mut app, window) = app();
    app.world_mut().resource_mut::<ViewerSettings>().set(
        Scope::Global,
        SETTING_SCRIPTS_SHOW,
        SettingValue::Bool(false),
    );
    deliver(&mut app, region_reply("Far Region")?);
    deliver(&mut app, pointed("Far Region", (10.0, 20.0, 30.0), None)?);
    assert_eq!((target(&app), is_open(&app, window)), (None, Some(false)));
    Ok(())
}

/// A region that does not exist leaves what was tracked alone, and the map's
/// search says that it found nothing. A region of that name heard of later is
/// not tracked any more.
#[test]
fn a_region_that_does_not_exist_is_not_tracked() -> Result<(), TestError> {
    let (mut app, _window) = app();
    let before = Some(TrackTarget::Location {
        east: 1.0,
        north: 2.0,
        up: 3.0,
    });
    app.world_mut().resource_mut::<MapTracking>().target = before;
    deliver(&mut app, pointed("Far Region", (10.0, 20.0, 30.0), None)?);
    deliver(&mut app, search_end("far region"));
    assert_eq!(target(&app), before);
    assert!(app.world().resource::<WorldMapState>().search.none_found);
    deliver(&mut app, region_reply("Far Region")?);
    assert_eq!(target(&app), before);
    Ok(())
}

/// Of two places pointed at before the grid answered, the newer is tracked;
/// and neither is, once the user has turned to something else.
#[test]
fn only_the_newest_place_is_awaited() -> Result<(), TestError> {
    let (mut app, _window) = app();
    deliver(&mut app, pointed("Near Region", (1.0, 2.0, 3.0), None)?);
    deliver(&mut app, pointed("Far Region", (10.0, 20.0, 30.0), None)?);
    deliver(&mut app, region_reply("Near Region")?);
    assert_eq!(target(&app), None);
    deliver(&mut app, region_reply("Far Region")?);
    assert_eq!(target(&app), Some(spot()));

    deliver(&mut app, pointed("Third Region", (1.0, 2.0, 3.0), None)?);
    let own = Some(TrackTarget::Location {
        east: 1.0,
        north: 2.0,
        up: 3.0,
    });
    app.world_mut().resource_mut::<MapTracking>().target = own;
    deliver(&mut app, region_reply("Third Region")?);
    assert_eq!(target(&app), own);
    Ok(())
}

/// A place outside its region is taken as it is, and a height the map cannot
/// hold is brought to one that it can.
#[test]
fn a_place_outside_its_region_is_tracked_there() -> Result<(), TestError> {
    let (mut app, _window) = app();
    deliver(&mut app, region_reply("Far Region")?);
    for (at, place) in [
        ((300.0, -20.0, 5000.0), (300.0, -20.0, 4095.0)),
        ((f32::NAN, f32::INFINITY, -30.0), (0.0, 0.0, 0.0)),
    ] {
        deliver(&mut app, pointed("Far Region", at, None)?);
        assert_eq!(
            target(&app),
            Some(TrackTarget::Location {
                east: metres(1010, place.0),
                north: metres(1020, place.1),
                up: place.2,
            })
        );
    }
    Ok(())
}
