//! Finding and making the folders of `#Firestorm`: one at a time, however
//! many features ask, and under the id the grid gives them.

use super::*;
use crate::outfits::tests::{folder, folder_key};
use pretty_assertions::assert_eq;

/// My Inventory.
const ROOT: u128 = 0x100;

/// A boxed error so a test can use `?` rather than `unwrap`.
type TestError = Box<dyn core::error::Error>;

/// The folders asked for, as (requested id, parent, name).
#[derive(Resource, Debug, Default)]
struct Asked(Vec<(InventoryFolderKey, InventoryFolderKey, String)>);

/// Record every folder asked for.
fn record(mut commands: MessageReader<SlCommand>, mut asked: ResMut<Asked>) {
    for SlCommand(command) in commands.read() {
        if let Command::CreateInventoryFolder {
            folder_id,
            parent_id,
            name,
            ..
        } = command
        {
            asked.0.push((*folder_id, *parent_id, name.clone()));
        }
    }
}

/// Two features looking for their folder.
fn look(
    model: Res<InventoryModel>,
    mut folders: ResMut<FirestormFolders>,
    mut commands: MessageWriter<SlCommand>,
) {
    let _one = folders.find_or_create(&model, "#One", &mut commands);
    let _two = folders.find_or_create(&model, "#Two", &mut commands);
}

/// An app with two features looking for their folder in an inventory of
/// `folders`.
fn app(folders: &[FolderInfo]) -> App {
    let mut model = InventoryModel::default();
    model.merge_folders(folders, false);
    let mut app = App::new();
    add_firestorm_folders(&mut app);
    // As a second feature does.
    add_firestorm_folders(&mut app);
    app.insert_resource(model)
        .init_resource::<Asked>()
        .add_systems(Update, (look, record).chain().after(FirestormFolderSet));
    app
}

/// The one folder asked for since the last call.
fn asked(app: &mut App) -> Result<(InventoryFolderKey, InventoryFolderKey, String), TestError> {
    let mut all = std::mem::take(&mut app.world_mut().resource_mut::<Asked>().0);
    if all.len() != 1 {
        return Err(format!("not one folder asked for: {all:?}").into());
    }
    all.pop().ok_or_else(|| "none".into())
}

/// Have the grid make the folder asked for as `requested`, under the id `id`.
fn made(
    app: &mut App,
    requested: InventoryFolderKey,
    id: u128,
    parent: InventoryFolderKey,
    name: &str,
) {
    app.world_mut()
        .write_message(SlEvent(SlSessionEvent::InventoryFolderCreated {
            requested,
            folder: InventoryFolder {
                folder_id: folder_key(id),
                parent_id: Some(parent),
                name: name.to_owned(),
                folder_type: -1,
                version: 1,
            },
        }));
}

/// `#Firestorm` is made once for both, then each feature's folder in it, each
/// once the one before is there.
#[test]
fn the_folders_are_made_one_at_a_time() -> Result<(), TestError> {
    let mut app = app(&[folder(
        ROOT,
        None,
        "My Inventory",
        FolderType::RootInventory,
    )]);
    app.update();
    app.update();
    let (requested, parent, name) = asked(&mut app)?;
    assert_eq!((parent, name.as_str()), (folder_key(ROOT), "#Firestorm"));
    made(&mut app, requested, 0x200, parent, &name);
    app.update();
    app.update();
    let (requested, parent, name) = asked(&mut app)?;
    assert_eq!((parent, name.as_str()), (folder_key(0x200), "#One"));
    made(&mut app, requested, 0x201, parent, &name);
    app.update();
    let (requested, parent, name) = asked(&mut app)?;
    assert_eq!((parent, name.as_str()), (folder_key(0x200), "#Two"));
    made(&mut app, requested, 0x202, parent, &name);
    app.update();
    app.update();
    assert_eq!(app.world().resource::<Asked>().0.len(), 0);
    let model = app.world().resource::<InventoryModel>();
    assert_eq!(
        child_named(model, folder_key(0x200), "#Two"),
        Some(folder_key(0x202))
    );
    Ok(())
}

/// Nothing is made while the root's contents are unknown: `#Firestorm` may be
/// among them.
#[test]
fn nothing_is_made_before_the_root_is_known() {
    let mut app = app(&[FolderInfo {
        state: FolderState::Unknown,
        ..folder(ROOT, None, "My Inventory", FolderType::RootInventory)
    }]);
    app.update();
    app.update();
    assert_eq!(app.world().resource::<Asked>().0.len(), 0);
}
