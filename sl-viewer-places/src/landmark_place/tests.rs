//! The lookups, step by step, and the landmark already there.

use super::*;
use crate::landmark_rows::tests::{LANDMARKS, TRASH, inventory, landmark};
use pretty_assertions::assert_eq;
use sl_client_bevy::{Asset, TextureKey};

/// A boxed error so a test can use `?` rather than `unwrap`.
type TestError = Box<dyn core::error::Error>;

/// The region the landmarks point into.
const REGION: u128 = 0x77;

/// A landmark's body at `x`.
fn body(x: f32) -> LandmarkAsset {
    LandmarkAsset {
        region_id: Uuid::from_u128(REGION),
        position: (x, 64.0, 22.0),
    }
}

/// The SLurl uses the maps-URL form, escapes the region name and clamps
/// out-of-range coordinates.
#[test]
fn slurls_format_and_clamp() -> Result<(), TestError> {
    let name = RegionName::try_new("Da Boom")?;
    assert_eq!(
        place_slurl(&name, (128.4, 64.6, 22.0)),
        "https://maps.secondlife.com/secondlife/Da%20Boom/128/65/22"
    );
    assert_eq!(
        place_slurl(&name, (999.0, -3.0, 9999.0)),
        "https://maps.secondlife.com/secondlife/Da%20Boom/255/0/4095"
    );
    Ok(())
}

/// A landmark is of a spot to the nearest metre, in its own region only, and
/// one in the Trash does not count.
#[test]
fn the_landmark_already_there_is_found() {
    let kept = landmark(0x10, LANDMARKS, "Beach");
    let binned = landmark(0x11, TRASH, "Old");
    let model = inventory(&[kept.clone(), binned.clone()]);
    let bodies = LandmarkBodies::of([(kept.asset_id, body(10.2)), (binned.asset_id, body(90.0))]);
    let at = |region: u128, x: f32| {
        landmark_at(&model, &bodies, Uuid::from_u128(region), (x, 64.0, 22.0))
            .map(|item| item.item_id)
    };
    assert_eq!(at(REGION, 9.8), Some(kept.item_id));
    assert_eq!(at(REGION, 10.6), None);
    assert_eq!(at(REGION + 1, 10.0), None);
    assert_eq!(at(REGION, 90.0), None);
    assert!(landmarks_known(&model, &bodies));
    assert!(!landmarks_known(&model, &LandmarkBodies::default()));
}

/// An app with the module's plugin.
fn app() -> App {
    let mut app = App::new();
    app.init_resource::<Time>()
        .insert_resource(Clipboard::in_process())
        .add_plugins(LandmarkPlacePlugin);
    app
}

/// The messages of kind `M` written in the last frame.
fn written<M: Message + Clone>(app: &App) -> Vec<M> {
    app.world()
        .resource::<Messages<M>>()
        .iter_current_update_messages()
        .cloned()
        .collect()
}

/// Ask `action` of a landmark and answer everything asked, with a parcel whose
/// anchor is at the region's (1000, 1000) corner.
fn ask(app: &mut App, action: LandmarkAction) -> Result<(), TestError> {
    let item = landmark(0x10, LANDMARKS, "Beach");
    app.world_mut().write_message(LandmarkRequest {
        item: item.clone(),
        action,
    });
    app.update();
    let place = RegionCoordinates::new(10.0, 64.0, 22.0);
    let parcel = ParcelKey::from(Uuid::from_u128(0x99));
    let answers = [
        SlSessionEvent::AssetReceived(Box::new(Asset {
            id: item.asset_id,
            asset_type: AssetType::Landmark,
            data: format!(
                "Landmark version 2\nregion_id {}\nlocal_pos 10 64 22\n",
                Uuid::from_u128(REGION)
            )
            .into_bytes(),
        })),
        SlSessionEvent::RemoteParcelId {
            parcel_id: parcel,
            location: place,
            region_id: Uuid::from_u128(REGION),
            region_handle: RegionHandle::new(0),
        },
        SlSessionEvent::ParcelDetails(ParcelDetails {
            parcel_id: parcel,
            sim_name: Some(RegionName::try_new("Sample Region")?),
            snapshot_id: Some(TextureKey::from(Uuid::from_u128(0x55))),
            global_position: GlobalCoordinates::new(256_002.0, 256_002.0, 0.0),
            ..ParcelDetails::default()
        }),
    ];
    for answer in answers {
        app.world_mut().write_message(SlEvent(answer));
        app.update();
    }
    Ok(())
}

/// The map is centred on the landmark's own spot, not on the parcel's anchor.
#[test]
fn the_map_shows_the_spot() -> Result<(), TestError> {
    let mut app = app();
    ask(&mut app, LandmarkAction::ShowOnMap)?;
    let shown: Vec<(f64, f64)> = written::<OpenWorldMap>(&app)
        .into_iter()
        .map(|map| (map.east, map.north))
        .collect();
    assert_eq!(shown, vec![(256_010.0, 256_064.0)]);
    assert_eq!(tracked(&app), Some(("Beach".to_owned(), true)));
    Ok(())
}

/// The tracked place's name, and whether it is the tests' landmark.
fn tracked(app: &App) -> Option<(String, bool)> {
    let place = app.world().resource::<MapTracking>().place()?;
    Some((place.name.clone(), place.landmark == Some(sought())))
}

/// The landmark [`ask`] asks about, as the map tracks it.
fn sought() -> TrackedLandmark {
    let item = landmark(0x10, LANDMARKS, "Beach");
    TrackedLandmark {
        item: item.item_id,
        asset: AssetKey::from(item.asset_id),
    }
}

/// A landmark picked on the map is tracked once found, unless the user turned
/// to something else meanwhile.
#[test]
fn a_sought_landmark_is_tracked() -> Result<(), TestError> {
    let mut app = app();
    ask(&mut app, LandmarkAction::Track)?;
    assert_eq!(tracked(&app), None);
    app.world_mut()
        .resource_mut::<MapTracking>()
        .seek_landmark(sought());
    ask(&mut app, LandmarkAction::Track)?;
    assert_eq!(tracked(&app), Some(("Beach".to_owned(), true)));
    Ok(())
}

/// A sought landmark whose place does not come is given up and told.
#[test]
fn a_landmark_that_is_nowhere_is_given_up() {
    let mut app = app();
    app.world_mut()
        .resource_mut::<MapTracking>()
        .seek_landmark(sought());
    app.world_mut().write_message(LandmarkRequest {
        item: landmark(0x10, LANDMARKS, "Beach"),
        action: LandmarkAction::Track,
    });
    app.update();
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(core::time::Duration::from_secs(16));
    app.update();
    assert_eq!(app.world().resource::<MapTracking>().seeking(), None);
    assert_eq!(written::<ShowNotification>(&app).len(), 1);
}

/// The SLurl goes to the clipboard, and is told.
#[test]
fn the_slurl_is_copied() -> Result<(), TestError> {
    let mut app = app();
    ask(&mut app, LandmarkAction::CopySlurl)?;
    let told: Vec<&'static str> = written::<ShowNotification>(&app)
        .into_iter()
        .map(|note| note.template)
        .collect();
    assert_eq!(told, vec!["CopySLURL"]);
    Ok(())
}

/// A pick takes the landmark's name and the parcel's id and picture.
#[test]
fn a_pick_is_asked_for() -> Result<(), TestError> {
    let mut app = app();
    ask(&mut app, LandmarkAction::CreatePick)?;
    assert_eq!(
        written::<CreatePick>(&app),
        vec![CreatePick {
            name: "Beach".to_owned(),
            description: String::new(),
            parcel_id: ParcelKey::from(Uuid::from_u128(0x99)),
            snapshot_id: Some(TextureKey::from(Uuid::from_u128(0x55))),
            position: GlobalCoordinates::new(256_010.0, 256_064.0, 22.0),
        }]
    );
    Ok(())
}

/// A question left unanswered ends in a notice, once.
#[test]
fn an_unanswered_lookup_is_told() {
    let mut app = app();
    app.world_mut().write_message(PickPlace {
        name: "Beach".to_owned(),
        region: RegionHandle::from_grid(1000, 1000),
        position: RegionCoordinates::new(1.0, 2.0, 3.0),
    });
    app.update();
    let asked = written::<SlCommand>(&app)
        .iter()
        .filter(|command| {
            matches!(
                &command.0,
                Command::RequestRemoteParcelId { region_id, region_handle, .. }
                    if region_id.is_nil() && *region_handle == RegionHandle::from_grid(1000, 1000)
            )
        })
        .count();
    assert_eq!(asked, 1);
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(core::time::Duration::from_secs(16));
    app.update();
    let told = |app: &App| {
        written::<ShowNotification>(app)
            .iter()
            .filter(|note| note.template == "LandmarkLocationUnknown")
            .count()
    };
    assert_eq!(told(&app), 1);
    app.update();
    assert_eq!(told(&app), 0);
}
