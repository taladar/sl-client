//! The map's lists, its following what is tracked, and its closing.

use pretty_assertions::assert_eq;
use sl_client_bevy::{
    AssetType, FolderInfo, FolderState, FolderType, Friend, FriendKey, FriendRights, InventoryType,
    ItemInfo, MapItemType, OwnerKey, Permissions5, RegionCoordinates, RegionHandle, SaleInfo,
    SlIdentity, Uuid, Vector,
};

use super::*;
use crate::social::{FoundAvatar, TrackedPlace};
use crate::world_api::{AvatarState, TerrainState};
use crate::world_map::{MarkerInfo, click_tracks, marker_at, world_map_math};

/// A boxed error so a test can use `?` rather than `unwrap`.
type TestError = Box<dyn core::error::Error>;

/// The Landmarks folder.
const LANDMARKS: u128 = 0x2;

/// The avatar `number`.
fn agent(number: u128) -> AgentKey {
    AgentKey::from(Uuid::from_u128(number))
}

/// Friends who are online and grant the map right, by number.
fn friends(numbers: &[u128]) -> FriendsModel {
    let mut model = FriendsModel::default();
    let keys: Vec<FriendKey> = numbers
        .iter()
        .map(|number| FriendKey::from(Uuid::from_u128(*number)))
        .collect();
    let entries: Vec<Friend> = keys
        .iter()
        .map(|id| Friend {
            id: *id,
            rights_granted: FriendRights(0),
            rights_received: FriendRights(FriendRights::CAN_SEE_ON_MAP),
        })
        .collect();
    model.note_friends(&entries);
    model.set_online(&keys, true);
    model
}

/// The landmark item `id`.
fn landmark(id: u128, name: &str) -> ItemInfo {
    ItemInfo {
        item_id: InventoryKey::from(Uuid::from_u128(id)),
        folder_id: InventoryFolderKey::from(Uuid::from_u128(LANDMARKS)),
        name: name.to_owned(),
        description: String::new(),
        asset_id: Uuid::from_u128(id.wrapping_add(0x1000)),
        asset_type: AssetType::Landmark,
        inv_type: InventoryType::Landmark,
        flags: 0,
        creation_date: 0,
        owner: OwnerKey::Agent(agent(1)),
        last_owner_id: Uuid::nil(),
        creator_id: agent(1),
        group: None,
        permissions: Permissions5::default(),
        sale: SaleInfo::default(),
    }
}

/// An app with the map's tracking over a stand-in window with its two combos.
fn app() -> App {
    let mut inventory = InventoryModel::default();
    let folder = InventoryFolderKey::from(Uuid::from_u128(LANDMARKS));
    inventory.merge_folders(
        &[FolderInfo {
            folder_id: folder,
            parent_id: None,
            name: "Landmarks".to_owned(),
            folder_type: FolderType::Landmark,
            version: 1,
            state: FolderState::Loaded { version: 1 },
        }],
        false,
    );
    inventory.set_items(folder, &[landmark(0x11, "Shop"), landmark(0x10, "beach")]);
    let mut settings = ViewerSettings::from_store_for_test(sl_settings::SettingsStore::new());
    crate::world_map::register_settings(&mut settings);
    let mut app = App::new();
    crate::i18n::install_untranslated(&mut app);
    app.init_resource::<WorldMapState>()
        .init_resource::<MapTracking>()
        .init_resource::<AvatarState>()
        .init_resource::<TerrainState>()
        .init_resource::<SlIdentity>()
        .insert_resource(inventory)
        .insert_resource(friends(&[2]))
        .insert_resource(settings)
        .add_message::<ComboChanged>()
        .add_message::<SetComboOptions>()
        .add_message::<LandmarkRequest>()
        .add_message::<SlCommand>()
        .add_systems(
            Update,
            (
                pick_tracked,
                follow_tracked,
                fill_track_lists,
                close_on_teleport,
            )
                .chain(),
        );
    let world = app.world_mut();
    let root = world.spawn(UiPanelShown(true)).id();
    let (friends_combo, landmarks_combo) = spawn_track_combos(&mut world.commands(), root, 12.0);
    world.flush();
    world.insert_resource(WorldMapUi {
        root,
        surface: Entity::PLACEHOLDER,
        image: Handle::default(),
        tooltip: Entity::PLACEHOLDER,
        tooltip_text: Entity::PLACEHOLDER,
        search_field: Entity::PLACEHOLDER,
        results: Entity::PLACEHOLDER,
        location_text: Entity::PLACEHOLDER,
        field_x: Entity::PLACEHOLDER,
        field_y: Entity::PLACEHOLDER,
        field_z: Entity::PLACEHOLDER,
        friends_combo,
        landmarks_combo,
        labels: Vec::new(),
    });
    app.update();
    app
}

/// The two combos.
fn combos(app: &App) -> (Entity, Entity) {
    let ui = app.world().resource::<WorldMapUi>();
    (ui.friends_combo, ui.landmarks_combo)
}

/// The entry `combo` is on.
fn entry(app: &App, combo: Entity) -> Option<usize> {
    app.world()
        .get::<ComboSelection>(combo)
        .map(|selection| selection.active)
}

/// Pick `active` in `combo`, as the widget reports it.
fn pick(app: &mut App, combo: Entity, active: usize) {
    if let Some(mut selection) = app.world_mut().get_mut::<ComboSelection>(combo) {
        selection.active = active;
    }
    app.world_mut()
        .write_message(ComboChanged { combo, active });
    app.update();
}

/// A picked friend is tracked at once, and selected and shown once the grid
/// says where they are; as they move the selection follows and the map stays;
/// the first entry lets them go.
#[test]
fn a_picked_friend_is_followed() {
    let mut app = app();
    let (friends_combo, _landmarks) = combos(&app);
    pick(&mut app, friends_combo, 1);
    assert_eq!(
        app.world().resource::<MapTracking>().target,
        Some(TrackTarget::Avatar(agent(2)))
    );
    assert_eq!(app.world().resource::<WorldMapState>().selected, None);
    let mut found = FoundAvatar {
        agent: agent(2),
        east: 1010.0 * 256.0 + 30.5,
        north: 1020.0 * 256.0 + 40.5,
        up: 0.0,
    };
    app.world_mut()
        .resource_mut::<MapTracking>()
        .note_found(found);
    app.update();
    let shown = (found.east, found.north);
    let state = app.world().resource::<WorldMapState>();
    assert_eq!(
        (state.selected, state.pending_local, state.center),
        (Some((1010, 1020)), Some((30, 40)), shown)
    );
    assert_eq!(entry(&app, friends_combo), Some(1));

    found.east += 10.0;
    app.world_mut()
        .resource_mut::<MapTracking>()
        .note_found(found);
    app.update();
    let state = app.world().resource::<WorldMapState>();
    assert_eq!(
        (state.pending_local, state.center),
        (Some((40, 40)), shown),
        "the map is the user's to move"
    );

    pick(&mut app, friends_combo, 0);
    assert_eq!(app.world().resource::<MapTracking>().target, None);
}

/// A friend who can no longer be seen on the map leaves the list.
#[test]
fn the_friends_list_holds_who_can_be_seen() {
    let mut app = app();
    let (friends_combo, _landmarks) = combos(&app);
    let listed = |app: &App| {
        app.world()
            .get::<FriendList>(friends_combo)
            .map(|list| (list.keys.clone(), list.labels.len()))
    };
    assert_eq!(listed(&app), Some((vec![agent(2)], 2)));
    app.world_mut()
        .resource_mut::<FriendsModel>()
        .set_online(&[FriendKey::from(Uuid::from_u128(2))], false);
    app.update();
    assert_eq!(listed(&app), Some((Vec::new(), 1)));
}

/// A picked landmark, listed by name, is looked up, and selected at its own
/// height and shown once found; Teleport then names the landmark, until a
/// field is edited.
#[test]
fn a_picked_landmark_is_looked_up_and_selected() -> Result<(), TestError> {
    let mut app = app();
    let (_friends, landmarks_combo) = combos(&app);
    pick(&mut app, landmarks_combo, 1);
    let asked: Vec<(String, LandmarkAction)> = app
        .world()
        .resource::<Messages<LandmarkRequest>>()
        .iter_current_update_messages()
        .map(|request| (request.item.name.clone(), request.action))
        .collect();
    assert_eq!(asked, vec![("beach".to_owned(), LandmarkAction::Track)]);
    let sought = app
        .world()
        .resource::<MapTracking>()
        .seeking()
        .ok_or("nothing is sought")?;
    assert_eq!(
        entry(&app, landmarks_combo),
        Some(1),
        "the pick stands while it is looked up"
    );

    let place = TrackedPlace {
        east: 1001.0 * 256.0 + 10.4,
        north: 1002.0 * 256.0 + 20.0,
        up: 33.2,
        name: "beach".to_owned(),
        landmark: Some(sought),
    };
    app.world_mut()
        .resource_mut::<MapTracking>()
        .track_place(place.clone());
    app.update();
    assert_eq!(entry(&app, landmarks_combo), Some(1));
    let mut state = app.world_mut().resource_mut::<WorldMapState>();
    assert_eq!(
        (
            state.selected,
            state.pending_local,
            state.pending_height,
            state.center
        ),
        (
            Some((1001, 1002)),
            Some((10, 20)),
            Some(33),
            (place.east, place.north)
        )
    );
    // What the fields hold once they took the pending values in.
    state.selected_local = (10, 20, 33);
    let chosen = |app: &App| {
        selected_landmark(
            app.world().resource::<WorldMapState>(),
            app.world().resource::<MapTracking>(),
        )
    };
    assert_eq!(chosen(&app), Some(sought));
    app.world_mut()
        .resource_mut::<WorldMapState>()
        .selected_local = (11, 20, 33);
    assert_eq!(chosen(&app), None);
    Ok(())
}

/// A teleport the agent asks for closes the map, unless it is to stay open;
/// other commands leave it.
#[test]
fn a_teleport_closes_the_map() {
    let ask = |app: &mut App, command: Command| {
        let root = app.world().resource::<WorldMapUi>().root;
        if let Some(mut shown) = app.world_mut().get_mut::<UiPanelShown>(root) {
            shown.0 = true;
        }
        app.world_mut().write_message(SlCommand(command));
        app.update();
        app.world().get::<UiPanelShown>(root).map(|shown| shown.0)
    };
    let teleport = || Command::Teleport {
        region_handle: RegionHandle::from_grid(1000, 1000),
        position: RegionCoordinates::new(1.0, 2.0, 3.0),
        look_at: Vector {
            x: 1.0,
            y: 0.0,
            z: 0.0,
        },
    };
    let mut app = app();
    assert_eq!(ask(&mut app, teleport()), Some(false));
    assert_eq!(
        ask(&mut app, Command::TeleportViaLandmark { landmark: None }),
        Some(false)
    );
    assert_eq!(
        ask(&mut app, Command::TrackAgent { prey_id: agent(2) }),
        Some(true)
    );
    app.world_mut().resource_mut::<ViewerSettings>().set(
        sl_settings::Scope::Global,
        SETTING_KEEP_OPEN,
        sl_settings::SettingValue::Bool(true),
    );
    assert_eq!(ask(&mut app, teleport()), Some(true));
}

/// A click near an event is on the event, though an avatar is nearer; one
/// further off is on the map.
#[test]
fn a_click_finds_the_event_under_it() {
    let marker = |x: f32, kind: MapItemType, name: &str| MarkerInfo {
        view: Vec2::new(x, 50.0),
        spot: (0.0, 0.0),
        kind,
        name: name.to_owned(),
        extra: 1,
        extra2: 0,
    };
    let markers = [
        marker(50.0, MapItemType::AgentLocations, "avatars"),
        marker(54.0, MapItemType::PgEvent, "concert"),
        marker(57.0, MapItemType::LandForSale, "parcel"),
    ];
    let hit = |x: f32| {
        marker_at(&markers, Vec2::new(x, 50.0), click_tracks).map(|marker| marker.name.as_str())
    };
    assert_eq!(hit(50.0), Some("concert"));
    assert_eq!(hit(58.0), Some("parcel"));
    assert_eq!(hit(70.0), None);
}

/// A place is shown at a zoom that shows regions, and a closer zoom is kept.
#[test]
fn a_shown_spot_is_seen_up_close() {
    let mut state = WorldMapState {
        scale: world_map_math::WORLD_MAP_SCALE_GRID,
        ..WorldMapState::default()
    };
    show_spot(&mut state, (1.0, 2.0));
    assert!((state.scale - world_map_math::WORLD_MAP_SCALE_MEDIUM).abs() < f32::EPSILON);
    state.scale = world_map_math::WORLD_MAP_SCALE_CLOSE;
    show_spot(&mut state, (1.0, 2.0));
    assert!((state.scale - world_map_math::WORLD_MAP_SCALE_CLOSE).abs() < f32::EPSILON);
}
