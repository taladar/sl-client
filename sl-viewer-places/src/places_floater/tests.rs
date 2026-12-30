//! What the Places window's rows, menus and actions do.

use super::*;
use crate::landmark_rows::tests::{
    FAVORITES, LANDMARKS, SHOPS, TRASH, folder_key, inventory, landmark,
};
use pretty_assertions::assert_eq;
use sl_client_bevy::Uuid;

/// The row of the landmark `id`.
fn item(id: u128) -> PlaceKey {
    PlaceKey::Landmark(LandmarkRowKey::Item(InventoryKey::from(Uuid::from_u128(
        id,
    ))))
}

/// The row of the folder `id`.
fn folder(id: u128) -> PlaceKey {
    PlaceKey::Landmark(LandmarkRowKey::Folder(folder_key(id)))
}

/// A visited place.
fn visit(title: &str) -> HistoryEntry {
    HistoryEntry {
        title: title.to_owned(),
        region: "Sample Region".to_owned(),
        grid: (1000, 1000),
        position: [10.0, 20.0, 30.0],
        visited: 1,
        id: 0,
    }
}

/// An app with the window's action systems, `page` listed and `selected`
/// selected, over one landmark in each folder and one visited place.
fn app(page: PlacesPage, selected: Vec<PlaceKey>) -> App {
    let mut app = App::new();
    let mut history = TeleportHistory::default();
    history.visit(visit("Pier"));
    app.init_resource::<Time>()
        .insert_resource(inventory(&[
            landmark(0x10, LANDMARKS, "Beach"),
            landmark(0x11, SHOPS, "Shoes"),
            landmark(0x12, FAVORITES, "Home"),
        ]))
        .insert_resource(history)
        .insert_resource(Clipboard::in_process())
        .insert_resource(PlacesList {
            rows: Vec::new(),
            built: Some(ViewStamp {
                page,
                filter: String::new(),
                options: PlacesOptions::read(None),
                hour: 0,
            }),
        })
        .insert_resource(SelectedPlaces {
            keys: selected,
            next: None,
        })
        .init_resource::<MoveFolders>()
        .init_resource::<OpenQuestion>()
        .init_resource::<OpenRows>()
        .init_resource::<NewLandmarkFolder>()
        .add_message::<UiAction>()
        .add_message::<MenuDynamicPick>()
        .add_message::<OpenPlaceInfo>()
        .add_message::<OpenAboutLandmark>()
        .add_message::<OpenWorldMap>()
        .add_message::<LandmarkRequest>()
        .add_message::<PickPlace>()
        .add_message::<CreateLandmarkHere>()
        .add_message::<BeginTeleportFlow>()
        .add_message::<SlCommand>()
        .add_message::<ShowNotification>()
        .add_message::<NotificationResponse>()
        .add_systems(
            Update,
            (handle_places_actions, answer_questions, move_to_folder).chain(),
        );
    app
}

/// Run `action`.
fn act(app: &mut App, action: &'static str) {
    app.world_mut().write_message(UiAction {
        element: PLACES_ELEMENT,
        action,
    });
    app.update();
}

/// The messages of kind `M` written in the last frame.
fn written<M: Message + Clone>(app: &App) -> Vec<M> {
    app.world()
        .resource::<Messages<M>>()
        .iter_current_update_messages()
        .cloned()
        .collect()
}

/// The notifications of the last frame.
fn told(app: &App) -> Vec<&'static str> {
    written::<ShowNotification>(app)
        .into_iter()
        .map(|note| note.template)
        .collect()
}

/// Answer the question `template` with OK and `input`.
fn answer(app: &mut App, template: &'static str, input: Option<&str>) {
    app.world_mut().write_message(NotificationResponse {
        id: sl_viewer_notifications::NotificationManager::default().allocate_id(),
        template,
        button: Some("OK".into()),
        ignored: false,
        input: input.map(str::to_owned),
    });
    app.update();
}

/// The items moved in the last frame, with where to and under which name.
fn moves(app: &App) -> Vec<(u128, u128, String)> {
    written::<SlCommand>(app)
        .into_iter()
        .filter_map(|command| match command.0 {
            Command::MoveInventoryItem {
                item_id,
                folder_id,
                new_name,
            } => Some((
                item_id.uuid().as_u128(),
                folder_id.uuid().as_u128(),
                new_name,
            )),
            _other => None,
        })
        .collect()
}

/// A teleport asks first, about a landmark and a visited place each in its own
/// words, and goes only on OK.
#[test]
fn a_teleport_asks_first() {
    let mut app = app(PlacesPage::Landmarks, vec![item(0x10)]);
    act(&mut app, "teleport");
    assert_eq!(told(&app), vec!["TeleportFromLandmark"]);
    assert_eq!(written::<SlCommand>(&app).len(), 0);
    answer(&mut app, "TeleportFromLandmark", None);
    let asked: Vec<Option<AssetKey>> = written::<SlCommand>(&app)
        .into_iter()
        .filter_map(|command| match command.0 {
            Command::TeleportViaLandmark { landmark } => Some(landmark),
            _other => None,
        })
        .collect();
    assert_eq!(asked, vec![Some(AssetKey::from(Uuid::from_u128(0x1010)))]);

    let mut app = self::app(PlacesPage::History, vec![PlaceKey::Visit(0)]);
    act(&mut app, "teleport");
    assert_eq!(told(&app), vec!["TeleportToHistoryEntry"]);
    answer(&mut app, "TeleportToHistoryEntry", None);
    assert!(written::<SlCommand>(&app).iter().any(
        |command| matches!(&command.0, Command::Teleport { region_handle, .. }
                if *region_handle == visit("Pier").region_handle())
    ));
}

/// Deleting moves landmarks and folders to the Trash; a folder the grid uses
/// stays, and nothing is deleted from the grid outright.
#[test]
fn deleting_goes_to_the_trash() {
    let mut app = app(PlacesPage::Landmarks, vec![item(0x10), folder(SHOPS)]);
    act(&mut app, "delete");
    assert_eq!(moves(&app), vec![(0x10, TRASH, String::new())]);
    let folders: Vec<InventoryFolderKey> = written::<SlCommand>(&app)
        .into_iter()
        .filter_map(|command| match command.0 {
            Command::MoveInventoryFolder { folder_id, .. } => Some(folder_id),
            _other => None,
        })
        .collect();
    assert_eq!(folders, vec![folder_key(SHOPS)]);

    let mut app = self::app(PlacesPage::Landmarks, vec![folder(LANDMARKS)]);
    act(&mut app, "delete");
    assert_eq!(written::<SlCommand>(&app).len(), 0);
}

/// Deleting a visited place forgets it, and clearing asks before it forgets
/// them all.
#[test]
fn the_history_is_forgotten() {
    let mut app = app(PlacesPage::History, vec![PlaceKey::Visit(0)]);
    app.world_mut()
        .resource_mut::<TeleportHistory>()
        .visit(visit("Shop"));
    act(&mut app, "delete");
    let titles = |app: &App| {
        app.world()
            .resource::<TeleportHistory>()
            .entries()
            .iter()
            .map(|entry| entry.title.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(titles(&app), vec!["Shop"]);
    act(&mut app, "clear-history");
    assert_eq!(told(&app), vec!["ConfirmClearTeleportHistory"]);
    assert_eq!(titles(&app).len(), 1);
    answer(&mut app, "ConfirmClearTeleportHistory", None);
    assert_eq!(titles(&app).len(), 0);
}

/// A rename keeps the landmark where it is; a blank or unchanged name changes
/// nothing.
#[test]
fn a_landmark_is_renamed_in_place() {
    let mut app = app(PlacesPage::Landmarks, vec![item(0x11)]);
    act(&mut app, "rename");
    assert_eq!(told(&app), vec!["RenameLandmark"]);
    answer(&mut app, "RenameLandmark", Some(" Boots "));
    assert_eq!(moves(&app), vec![(0x11, SHOPS, "Boots".to_owned())]);
    for unchanged in ["  ", "Shoes"] {
        act(&mut app, "rename");
        answer(&mut app, "RenameLandmark", Some(unchanged));
        assert_eq!(written::<SlCommand>(&app).len(), 0);
    }
}

/// The folder picked in the menu takes the selected landmarks that are not in
/// it yet.
#[test]
fn landmarks_are_filed_in_a_folder() {
    let mut app = app(PlacesPage::Landmarks, vec![item(0x10), item(0x11)]);
    app.insert_resource(MoveFolders(vec![folder_key(LANDMARKS), folder_key(SHOPS)]));
    app.world_mut().write_message(MenuDynamicPick {
        element: PLACES_ELEMENT,
        slot: SLOT_FOLDERS,
        index: 1,
    });
    app.update();
    assert_eq!(moves(&app), vec![(0x10, SHOPS, String::new())]);
}

/// A new landmark goes beside the selected one, into the selected folder, or
/// into the page's own.
#[test]
fn a_landmark_is_made_where_the_selection_is() {
    for (page, selected, wanted) in [
        (PlacesPage::Landmarks, vec![item(0x11)], SHOPS),
        (PlacesPage::Landmarks, vec![folder(SHOPS)], SHOPS),
        (PlacesPage::Landmarks, Vec::new(), LANDMARKS),
        (PlacesPage::Favorites, Vec::new(), FAVORITES),
    ] {
        let mut app = app(page, selected);
        act(&mut app, "landmark-here");
        assert_eq!(
            written::<CreateLandmarkHere>(&app),
            vec![CreateLandmarkHere {
                folder: Some(folder_key(wanted))
            }]
        );
    }
}

/// The history knows its places, so the map, the SLurl and a pick need no
/// landmark looked up.
#[test]
fn a_visited_place_is_shown_and_shared() {
    let mut app = app(PlacesPage::History, vec![PlaceKey::Visit(0)]);
    act(&mut app, "show-on-map");
    let shown: Vec<(f64, f64)> = written::<OpenWorldMap>(&app)
        .into_iter()
        .map(|map| (map.east, map.north))
        .collect();
    assert_eq!(shown, vec![(256_010.0, 256_020.0)]);
    act(&mut app, "copy-slurl");
    assert_eq!(told(&app), vec!["CopySLURL"]);
    act(&mut app, "create-pick");
    assert_eq!(written::<PickPlace>(&app).len(), 1);
    act(&mut app, "about");
    assert_eq!(written::<OpenPlaceInfo>(&app).len(), 1);
    assert_eq!(written::<LandmarkRequest>(&app).len(), 0);
}

/// Positions and dates are the history's, and only where they are asked for.
#[test]
fn the_columns_follow_the_options() {
    let options = PlacesOptions {
        position: true,
        ..PlacesOptions::read(None)
    };
    let shown = |page: PlacesPage| {
        [COL_NAME, COL_POSITION, COL_DATE].map(|column| options.shows_column(page, column))
    };
    assert_eq!(shown(PlacesPage::History), [true, true, false]);
    assert_eq!(shown(PlacesPage::Landmarks), [true, false, false]);
}

/// Each kind of selection has its own menu, and a heading none.
#[test]
fn the_menu_fits_the_selection() {
    let title = |keys: &[PlaceKey]| rows_menu(keys).map(|menu| menu.items.len());
    assert_eq!(
        title(&[item(1)]),
        Some(LANDMARK_MENU.items.len()),
        "one landmark"
    );
    assert_eq!(title(&[folder(1)]), Some(FOLDER_MENU.items.len()));
    assert_eq!(title(&[item(1), folder(2)]), Some(SEVERAL_MENU.items.len()));
    assert_eq!(title(&[PlaceKey::Visit(1)]), Some(VISIT_MENU.items.len()));
    assert_eq!(
        title(&[PlaceKey::Visit(1), PlaceKey::Visit(2)]),
        Some(VISITS_MENU.items.len())
    );
    assert_eq!(title(&[PlaceKey::Group(AgeGroup::Today)]), None);
}
