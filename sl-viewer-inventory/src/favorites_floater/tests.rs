//! What the Favorite Wearables window sends: its folders made, renamed and
//! deleted by the prompts, favorites removed and assigned, and the lock.

use super::*;
use crate::favorites::tests::{
    BEACH, FAVORITES, HAT_LINK, SHAPE_LINK, SHIRT_LINK, WORK, with_favorites,
};
use crate::outfits::tests::{HAT, TRASH, folder_key, item_key};
use pretty_assertions::assert_eq;
use sl_client_bevy::{InventoryFolder, InventoryItemOrFolderKey};
use sl_viewer_notifications::NotificationManager;

/// A boxed error so a test can use `?` rather than `unwrap`.
type TestError = Box<dyn core::error::Error>;

/// The commands written, in order.
#[derive(Resource, Debug, Default)]
struct Sent(Vec<Command>);

/// The notifications shown, by name.
#[derive(Resource, Debug, Default)]
struct Shown(Vec<String>);

/// Record every command and notification written this frame.
fn record(
    mut commands: MessageReader<SlCommand>,
    mut notices: MessageReader<ShowNotification>,
    mut sent: ResMut<Sent>,
    mut shown: ResMut<Shown>,
) {
    sent.0
        .extend(commands.read().map(|SlCommand(command)| command.clone()));
    shown
        .0
        .extend(notices.read().map(|notice| notice.template.to_string()));
}

/// An app answering prompts over the favorites' fixtures.
fn app() -> App {
    let mut app = App::new();
    app.insert_resource(with_favorites())
        .init_resource::<FolderPrompts>()
        .init_resource::<ShownFolder>()
        .init_resource::<Sent>()
        .init_resource::<Shown>()
        .add_message::<SlCommand>()
        .add_message::<SlEvent>()
        .add_message::<ShowNotification>()
        .add_message::<NotificationResponse>()
        .add_systems(
            Update,
            (answer_folder_prompts, select_created_folder, record).chain(),
        );
    app
}

/// Open `about`, answer `prompt` with `button` and `input`, and give back what
/// was sent.
fn answer(
    app: &mut App,
    about: Prompt,
    prompt: TemplateRef<OkCancel>,
    button: OkCancel,
    input: Option<&str>,
) -> Vec<Command> {
    app.world_mut().resource_mut::<FolderPrompts>().open = Some(about);
    app.world_mut().write_message(NotificationResponse {
        id: NotificationManager::default().allocate_id(),
        template: prompt.name(),
        button: Some(button.name().into()),
        ignored: false,
        input: input.map(str::to_owned),
    });
    app.update();
    std::mem::take(&mut app.world_mut().resource_mut::<Sent>().0)
}

/// A new folder is made among the favorites and shown once the grid made it,
/// under whatever id that gave it.
#[test]
fn a_new_folder_is_made_and_shown() -> Result<(), TestError> {
    let mut app = app();
    let commands = answer(
        &mut app,
        Prompt::New,
        NEW_FOLDER,
        OkCancel::Ok,
        Some(" Party "),
    );
    let requested = commands
        .iter()
        .find_map(|command| match command {
            Command::CreateInventoryFolder {
                folder_id,
                parent_id,
                folder_type: FolderType::None,
                name,
            } if *parent_id == folder_key(FAVORITES) && name == "Party" => Some(*folder_id),
            _other => None,
        })
        .ok_or_else(|| format!("no folder made: {commands:?}"))?;
    let made = folder_key(0x500);
    app.world_mut()
        .write_message(SlEvent(SlSessionEvent::InventoryFolderCreated {
            requested,
            folder: InventoryFolder {
                folder_id: made,
                parent_id: Some(folder_key(FAVORITES)),
                name: "Party".to_owned(),
                folder_type: -1,
                version: 1,
            },
        }));
    app.update();
    assert_eq!(app.world().resource::<ShownFolder>().0, Some(made));
    let model = app.world().resource::<InventoryModel>();
    assert!(
        model
            .child_folders_of(folder_key(FAVORITES))
            .contains(&made)
    );
    Ok(())
}

/// A cancelled or blank name makes nothing, and one with a slash is refused
/// aloud.
#[test]
fn a_bad_name_makes_nothing() {
    let mut app = app();
    for (button, name) in [
        (OkCancel::Cancel, "Party"),
        (OkCancel::Ok, "  "),
        (OkCancel::Ok, "a/b"),
        (OkCancel::Ok, "a\\b"),
    ] {
        let commands = answer(&mut app, Prompt::New, NEW_FOLDER, button, Some(name));
        assert_eq!(commands.len(), 0, "{name}: {commands:?}");
    }
    assert_eq!(
        app.world().resource::<Shown>().0,
        vec![INVALID_NAME.to_owned(), INVALID_NAME.to_owned()]
    );
}

/// A rename keeps the folder where it is.
#[test]
fn a_rename_keeps_the_folder_in_place() {
    let mut app = app();
    let commands = answer(
        &mut app,
        Prompt::Rename(folder_key(WORK)),
        RENAME_FOLDER,
        OkCancel::Ok,
        Some("Office"),
    );
    let renamed = commands.iter().any(|command| {
        matches!(
            command,
            Command::UpdateInventoryFolder {
                folder_id,
                parent_id,
                name,
                ..
            } if *folder_id == folder_key(WORK)
                && *parent_id == folder_key(FAVORITES)
                && name == "Office"
        )
    });
    assert!(renamed, "{commands:?}");
}

/// A folder is deleted once confirmed, by way of the Trash, from which alone
/// OpenSim deletes.
#[test]
fn a_delete_waits_for_its_confirmation() {
    let mut app = app();
    let about = Prompt::Delete(folder_key(WORK));
    let refused = answer(&mut app, about, DELETE_FOLDER, OkCancel::Cancel, None);
    assert_eq!(refused.len(), 0);
    let commands = answer(&mut app, about, DELETE_FOLDER, OkCancel::Ok, None);
    let moved = commands.iter().position(|command| {
        matches!(
            command,
            Command::MoveInventoryFolder { folder_id, parent_id }
                if *folder_id == folder_key(WORK) && *parent_id == folder_key(TRASH)
        )
    });
    let removed = commands.iter().position(|command| {
        matches!(
            command,
            Command::RemoveInventoryFolders(folders) if *folders == vec![folder_key(WORK)]
        )
    });
    assert!(moved.is_some() && moved < removed, "{commands:?}");
    // The page of its parent, read after that, takes it out of the model.
    let read = commands.iter().position(|command| {
        matches!(
            command,
            Command::QueryInventoryFolder { folder, .. } if *folder == folder_key(FAVORITES)
        )
    });
    assert!(removed < read, "{commands:?}");
}

/// Removing takes out the links only, and reads the folders they were in
/// again.
#[test]
fn removing_takes_out_the_links() {
    let mut app = App::new();
    app.insert_resource(with_favorites())
        .init_resource::<Sent>()
        .init_resource::<Shown>()
        .add_message::<SlCommand>()
        .add_message::<ShowNotification>()
        .add_systems(
            Update,
            (
                |model: Res<InventoryModel>, mut commands: MessageWriter<SlCommand>| {
                    remove_favorites(
                        &model,
                        &[item_key(SHAPE_LINK), item_key(SHIRT_LINK)],
                        &mut commands,
                    );
                },
                record,
            )
                .chain(),
        );
    app.update();
    let commands = &app.world().resource::<Sent>().0;
    let removed: Vec<InventoryKey> = commands
        .iter()
        .filter_map(|command| match command {
            Command::RemoveInventoryItems(items) => Some(items.clone()),
            _other => None,
        })
        .flatten()
        .collect();
    assert_eq!(removed, vec![item_key(SHAPE_LINK), item_key(SHIRT_LINK)]);
    let read: Vec<InventoryFolderKey> = commands
        .iter()
        .filter_map(|command| match command {
            Command::QueryInventoryFolder { folder, .. } => Some(*folder),
            _other => None,
        })
        .collect();
    assert_eq!(read, vec![folder_key(FAVORITES), folder_key(WORK)]);
}

/// A pick under *Assign to Folder* links the selection's item into the folder
/// picked, and leaves it where it is.
#[test]
fn assigning_links_the_item_into_the_folder() {
    let mut app = App::new();
    app.insert_resource(with_favorites())
        .insert_resource(SelectedFavorites(vec![item_key(HAT_LINK)]))
        .insert_resource(AssignFolders(vec![folder_key(BEACH), folder_key(WORK)]))
        .init_resource::<FavoritesList>()
        .init_resource::<WornAttachments>()
        .init_resource::<Sent>()
        .init_resource::<Shown>()
        .add_message::<SlCommand>()
        .add_message::<ShowNotification>()
        .add_message::<MenuDynamicPick>()
        .add_systems(Update, (assign_to_folder, record).chain());
    app.world_mut().write_message(MenuDynamicPick {
        element: FAVORITES_ELEMENT,
        slot: SLOT_FOLDERS,
        index: 0,
    });
    // *Work* holds the hat already.
    app.world_mut().write_message(MenuDynamicPick {
        element: FAVORITES_ELEMENT,
        slot: SLOT_FOLDERS,
        index: 1,
    });
    app.update();
    let commands = &app.world().resource::<Sent>().0;
    let linked: Vec<(InventoryFolderKey, InventoryItemOrFolderKey)> = commands
        .iter()
        .filter_map(|command| match command {
            Command::LinkInventoryItem(link) => Some((link.folder_id, link.linked_id)),
            _other => None,
        })
        .collect();
    assert_eq!(
        linked,
        vec![(
            folder_key(BEACH),
            InventoryItemOrFolderKey::Item(item_key(HAT))
        )]
    );
    assert!(
        !commands
            .iter()
            .any(|command| matches!(command, Command::RemoveInventoryItems(_))),
        "{commands:?}"
    );
}

/// The folder is found, named to the inventory and locked by default.
#[test]
fn the_folder_is_found_and_locked() {
    let mut model = with_favorites();
    model.set_favorites_folder(None);
    let mut app = App::new();
    add_firestorm_folders(&mut app);
    app.insert_resource(model)
        .add_systems(Update, locate_favorites.after(FirestormFolderSet));
    app.update();
    let model = app.world().resource::<InventoryModel>();
    assert_eq!(
        model.favorites_folder(),
        Some((folder_key(FAVORITES), true))
    );
    assert!(model.is_locked(folder_key(WORK)));
}
