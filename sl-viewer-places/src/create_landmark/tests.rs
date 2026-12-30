//! Making a landmark: when there is one, when the parcel forbids it, and what
//! the window's OK saves.

use super::*;
use crate::inventory_properties::LandmarkAsset;
use crate::landmark_rows::tests::{LANDMARKS, SHOPS, folder_key, inventory, landmark};
use crate::teleport_history::tests::{hidden_location, identity};
use pretty_assertions::assert_eq;
use sl_client_bevy::{ItemInfo, RegionHandle, Vector};

/// A boxed error so a test can use `?` rather than `unwrap`.
type TestError = Box<dyn core::error::Error>;

/// Where the agent stands.
const HERE: (f32, f32, f32) = (10.0, 20.0, 30.0);

/// An app with the making systems, the agent standing at [`HERE`] with the
/// landmarks `items`, each of which is of the paired spot.
fn app(items: &[(ItemInfo, (f32, f32, f32))]) -> App {
    let mut app = App::new();
    let held: Vec<ItemInfo> = items.iter().map(|(item, _spot)| item.clone()).collect();
    let bodies = items.iter().map(|(item, position)| {
        (
            item.asset_id,
            LandmarkAsset {
                region_id: identity().0.region_id,
                position: *position,
            },
        )
    });
    app.init_resource::<Time>()
        .insert_resource(inventory(&held))
        .insert_resource(LandmarkBodies::of(bodies))
        .init_resource::<LandmarkCreation>()
        .insert_resource(AgentRegionPosition::at(
            RegionHandle::from_grid(1000, 1000),
            Vector {
                x: HERE.0,
                y: HERE.1,
                z: HERE.2,
            },
        ))
        .add_message::<CreateLandmarkHere>()
        .add_message::<FloaterCommand>()
        .add_message::<ShowNotification>()
        .add_message::<SlCommand>()
        .add_systems(Update, (start_landmark, make_landmark).chain());
    app.world_mut().spawn((SlCurrentRegion, identity()));
    app
}

/// Ask for a landmark, and what was asked of the grid and told the user.
fn ask(app: &mut App) -> (Vec<NewInventoryItem>, Vec<&'static str>) {
    app.world_mut().write_message(CreateLandmarkHere::default());
    app.update();
    let made = app
        .world()
        .resource::<Messages<SlCommand>>()
        .iter_current_update_messages()
        .filter_map(|command| match &command.0 {
            Command::CreateInventoryItem(item) => Some(item.clone()),
            _other => None,
        })
        .collect();
    let told = app
        .world()
        .resource::<Messages<ShowNotification>>()
        .iter_current_update_messages()
        .map(|note| note.template)
        .collect();
    (made, told)
}

/// A landmark goes into the Landmarks folder, named for the region where the
/// parcel is not known, and only one is asked for at a time.
#[test]
fn a_landmark_is_made() {
    let mut app = app(&[]);
    let (made, told) = ask(&mut app);
    let asked: Vec<(InventoryFolderKey, String)> = made
        .into_iter()
        .map(|item| (item.folder_id, item.name))
        .collect();
    assert_eq!(
        asked,
        vec![(
            folder_key(LANDMARKS),
            "Sample Region (10, 20, 30)".to_owned()
        )]
    );
    assert_eq!(told, Vec::<&str>::new());
    assert_eq!(ask(&mut app).0.len(), 0);
}

/// Where there is a landmark already, none is made and it is said; one of
/// another spot is no hindrance.
#[test]
fn a_spot_has_one_landmark() {
    let there = landmark(0x10, SHOPS, "Beach");
    let (made, told) = ask(&mut app(&[(there.clone(), (10.3, 19.8, 30.0))]));
    assert_eq!((made.len(), told), (0, vec!["LandmarkAlreadyExists"]));
    let (made, told) = ask(&mut app(&[(there, (50.0, 20.0, 30.0))]));
    assert_eq!((made.len(), told.len()), (1, 0));
}

/// While the landmarks are not all known the grid is not asked, but not for
/// ever.
#[test]
fn unknown_landmarks_are_waited_for() {
    let mut app = app(&[(landmark(0x10, SHOPS, "Beach"), HERE)]);
    app.insert_resource(LandmarkBodies::default());
    assert_eq!(ask(&mut app), (Vec::new(), Vec::new()));
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(core::time::Duration::from_secs_f64(CHECK_SECONDS));
    app.update();
    let asked = app
        .world()
        .resource::<Messages<SlCommand>>()
        .iter_current_update_messages()
        .count();
    assert_eq!(asked, 1);
}

/// Nothing is made while RLV hides the location.
#[test]
fn a_hidden_location_has_no_landmark() -> Result<(), TestError> {
    let mut app = app(&[]);
    app.insert_resource(hidden_location()?);
    assert_eq!(ask(&mut app), (Vec::new(), Vec::new()));
    Ok(())
}

/// The landmark as the grid makes it.
fn made() -> InventoryItem {
    InventoryItem {
        item_id: InventoryKey::from(Uuid::from_u128(0x30)),
        folder_id: folder_key(LANDMARKS),
        name: "Beach".to_owned(),
        description: String::new(),
        asset_id: Uuid::from_u128(0x1030),
        item_type: 3,
        inv_type: 3,
        flags: 0,
        sale_type: 0,
        sale_price: None,
        creation_date: 0,
        owner: OwnerKey::Agent(AgentKey::from(Uuid::from_u128(0xA9))),
        last_owner_id: Uuid::nil(),
        creator_id: AgentKey::from(Uuid::from_u128(0xA9)),
        group: None,
        permissions: sl_client_bevy::Permissions5::default(),
    }
}

/// OK writes what was changed and nothing else, and a blank name keeps the old
/// one.
#[test]
fn ok_saves_the_changes() {
    let form = LandmarkForm {
        item: made(),
        listed: true,
        name: Entity::PLACEHOLDER,
        notes: Entity::PLACEHOLDER,
        folder: Entity::PLACEHOLDER,
        folders: Vec::new(),
    };
    let stays = folder_key(LANDMARKS);
    assert!(matches!(
        save_commands(&form, "Beach", "", stays),
        (None, None)
    ));
    assert!(matches!(
        save_commands(&form, "  ", " ", stays),
        (None, None)
    ));
    assert!(matches!(
        save_commands(&form, " Pier ", "By the sea", stays),
        (Some(Command::UpdateInventoryItem { item, .. }), None)
            if item.name == "Pier" && item.description == "By the sea"
    ));
    assert!(matches!(
        save_commands(&form, "Beach", "", folder_key(SHOPS)),
        (Some(Command::MoveInventoryItem { folder_id, new_name, .. }), None)
            if folder_id == folder_key(SHOPS) && new_name.is_empty()
    ));
    // Moved first, and named in its new folder after that.
    assert!(matches!(
        save_commands(&form, "Pier", "", folder_key(SHOPS)),
        (Some(Command::MoveInventoryItem { .. }), Some(item))
            if item.name == "Pier" && item.folder_id == folder_key(SHOPS)
    ));
}

/// The names of the landmarks updated in this frame.
fn updated(app: &mut App) -> Vec<String> {
    app.update();
    app.world()
        .resource::<Messages<SlCommand>>()
        .iter_current_update_messages()
        .filter_map(|command| match &command.0 {
            Command::UpdateInventoryItem { item, .. } => Some(item.name.clone()),
            _other => None,
        })
        .collect()
}

/// A moved landmark is named once the grid says that it has moved, or when it
/// has said nothing for long enough, and only once.
#[test]
fn a_name_waits_for_the_move() {
    let mut app = App::new();
    let save = || LateSave {
        item: InventoryItem {
            name: "Pier".to_owned(),
            ..made()
        },
        deadline: MOVE_SECONDS,
    };
    app.init_resource::<Time>()
        .insert_resource(LateSaves(vec![save()]))
        .add_message::<SlEvent>()
        .add_message::<SlCommand>()
        .add_systems(Update, finish_saves);
    let none: Vec<String> = Vec::new();
    assert_eq!(updated(&mut app), none);
    app.world_mut()
        .write_message(SlEvent(SlSessionEvent::InventoryBulkUpdate {
            transaction_id: Uuid::nil(),
            folders: Vec::new(),
            items: vec![made()],
            item_callbacks: Vec::new(),
        }));
    assert_eq!(updated(&mut app), vec!["Pier".to_owned()]);
    assert_eq!(updated(&mut app), none);
    app.insert_resource(LateSaves(vec![save()]));
    assert_eq!(updated(&mut app), none);
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(core::time::Duration::from_secs_f64(MOVE_SECONDS));
    assert_eq!(updated(&mut app), vec!["Pier".to_owned()]);
}

/// Cancel puts the landmark into the Trash and closes the window.
#[test]
fn cancel_discards_the_landmark() {
    let mut app = App::new();
    app.insert_resource(inventory(&[]))
        .init_resource::<NewLandmarkFolder>()
        .init_resource::<LateSaves>()
        .init_resource::<Time>()
        .add_message::<UiAction>()
        .add_message::<SlCommand>()
        .add_message::<FloaterCommand>()
        .add_message::<ShowNotification>()
        .add_systems(Update, handle_form_actions);
    let window = app
        .world_mut()
        .spawn(LandmarkForm {
            item: made(),
            listed: true,
            name: Entity::PLACEHOLDER,
            notes: Entity::PLACEHOLDER,
            folder: Entity::PLACEHOLDER,
            folders: Vec::new(),
        })
        .id();
    app.world_mut().write_message(UiAction {
        element: ELEMENT,
        action: FormButton::Cancel.action(),
    });
    app.update();
    let trash = app
        .world()
        .resource::<InventoryModel>()
        .folder_by_type(FolderType::Trash);
    assert!(trash.is_some(), "the sample inventory has a Trash");
    let moved: Vec<(InventoryKey, InventoryFolderKey)> = app
        .world()
        .resource::<Messages<SlCommand>>()
        .iter_current_update_messages()
        .filter_map(|command| match &command.0 {
            Command::MoveInventoryItem {
                item_id, folder_id, ..
            } => Some((*item_id, *folder_id)),
            _other => None,
        })
        .collect();
    assert_eq!(
        moved,
        trash
            .map(|trash| (made().item_id, trash))
            .into_iter()
            .collect::<Vec<_>>()
    );
    let closed: Vec<(Entity, FloaterOp)> = app
        .world()
        .resource::<Messages<FloaterCommand>>()
        .iter_current_update_messages()
        .map(|command| (command.floater, command.op))
        .collect();
    assert_eq!(closed, vec![(window, FloaterOp::CloseNow)]);
}

/// The window's landmark is gone once it is in another folder, or no longer
/// listed after it was.
#[test]
fn a_landmark_moved_elsewhere_has_left() {
    let model = inventory(&[landmark(0x30, SHOPS, "Beach")]);
    let id = made().item_id;
    assert!(has_left(&model, id, folder_key(LANDMARKS), false));
    assert!(!has_left(&model, id, folder_key(SHOPS), true));
    let empty = inventory(&[]);
    assert!(!has_left(&empty, id, folder_key(LANDMARKS), false));
    assert!(has_left(&empty, id, folder_key(LANDMARKS), true));
}
