//! What the Appearance window's answered prompts send: a new outfit saved, one
//! renamed, saved into and deleted.

use super::*;
use crate::outfits::tests::{COF, MY_OUTFITS, OFFICE, SUMMER, TRASH, folder_key, inventory};
use pretty_assertions::assert_eq;
use sl_client_bevy::{InventoryFolder, InventoryItemOrFolderKey};
use sl_viewer_notifications::NotificationManager;

/// A boxed error so a test can use `?` rather than `unwrap`.
type TestError = Box<dyn core::error::Error>;

/// The commands written, in order.
#[derive(Resource, Debug, Default)]
struct Sent(Vec<Command>);

/// Record every command written this frame.
fn record(mut commands: MessageReader<SlCommand>, mut sent: ResMut<Sent>) {
    sent.0
        .extend(commands.read().map(|SlCommand(command)| command.clone()));
}

/// An app answering prompts over the outfits' fixtures, *Summer* worn.
fn app() -> App {
    let mut app = App::new();
    app.insert_resource(inventory())
        .init_resource::<OutfitPrompts>()
        .init_resource::<Sent>()
        .add_message::<SlCommand>()
        .add_message::<SlEvent>()
        .add_message::<NotificationResponse>()
        .add_systems(
            Update,
            (answer_outfit_prompts, fill_saved_outfit, record).chain(),
        );
    app
}

/// Answer `prompt` with `button` and `input`, and give back what was sent.
fn answer(
    app: &mut App,
    prompt: TemplateRef<OkCancel>,
    button: OkCancel,
    input: Option<&str>,
) -> Vec<Command> {
    app.world_mut().write_message(NotificationResponse {
        id: NotificationManager::default().allocate_id(),
        template: prompt.name(),
        button: Some(button.name().into()),
        ignored: false,
        input: input.map(str::to_owned),
    });
    app.update();
    sent(app)
}

/// The commands sent since the last call.
fn sent(app: &mut App) -> Vec<Command> {
    std::mem::take(&mut app.world_mut().resource_mut::<Sent>().0)
}

/// Open `prompt` in `app`.
fn open(app: &mut App, prompt: Prompt) {
    app.world_mut().resource_mut::<OutfitPrompts>().open = Some(prompt);
}

/// How many links `commands` make in the folder `id`.
fn links_into(commands: &[Command], id: InventoryFolderKey) -> usize {
    commands
        .iter()
        .filter(
            |command| matches!(command, Command::LinkInventoryItem(link) if link.folder_id == id),
        )
        .count()
}

/// Save As makes an outfit folder under My Outfits and, once the grid made it
/// under its own id, links everything worn into it and names it as worn.
#[test]
fn save_as_makes_and_fills_an_outfit() -> Result<(), TestError> {
    let mut app = app();
    let commands = answer(&mut app, SAVE_OUTFIT_AS, OkCancel::Ok, Some(" Beach "));
    let requested = commands
        .iter()
        .find_map(|command| match command {
            Command::CreateInventoryFolder {
                folder_id,
                parent_id,
                folder_type: FolderType::Outfit,
                name,
            } if *parent_id == folder_key(MY_OUTFITS) && name == "Beach" => Some(*folder_id),
            _other => None,
        })
        .ok_or_else(|| format!("no outfit folder made: {commands:?}"))?;
    let made = folder_key(0x500);
    app.world_mut()
        .write_message(SlEvent(SlSessionEvent::InventoryFolderCreated {
            requested,
            folder: InventoryFolder {
                folder_id: made,
                parent_id: Some(folder_key(MY_OUTFITS)),
                name: "Beach".to_owned(),
                folder_type: 47,
                version: 1,
            },
        }));
    app.update();
    let commands = sent(&mut app);
    assert_eq!(links_into(&commands, made), 4, "{commands:?}");
    let named = commands.iter().any(|command| {
        matches!(
            command,
            Command::LinkInventoryItem(link)
                if link.folder_id == folder_key(COF)
                    && link.linked_id == InventoryItemOrFolderKey::Folder(made)
        )
    });
    assert!(named, "the new outfit is the one worn: {commands:?}");
    Ok(())
}

/// A cancelled or blank Save As makes nothing.
#[test]
fn a_cancelled_save_as_makes_nothing() {
    let mut app = app();
    let cancelled = answer(&mut app, SAVE_OUTFIT_AS, OkCancel::Cancel, Some("Beach"));
    assert_eq!(cancelled.len(), 0);
    let blank = answer(&mut app, SAVE_OUTFIT_AS, OkCancel::Ok, Some("  "));
    assert_eq!(blank.len(), 0);
}

/// A rename keeps the folder an outfit where it is.
#[test]
fn a_rename_keeps_the_outfit_an_outfit() {
    let mut app = app();
    open(&mut app, Prompt::Rename(folder_key(OFFICE)));
    let commands = answer(&mut app, RENAME_OUTFIT, OkCancel::Ok, Some("Work"));
    let renamed = commands.iter().any(|command| {
        matches!(
            command,
            Command::UpdateInventoryFolder {
                folder_id,
                parent_id,
                folder_type: FolderType::Outfit,
                name,
            } if *folder_id == folder_key(OFFICE)
                && *parent_id == folder_key(MY_OUTFITS)
                && name == "Work"
        )
    });
    assert!(renamed, "{commands:?}");
}

/// Saving into another outfit rewrites it, and only once confirmed.
#[test]
fn an_overwrite_waits_for_its_confirmation() {
    let mut app = app();
    open(&mut app, Prompt::Overwrite(folder_key(OFFICE)));
    let refused = answer(&mut app, CONFIRM_OVERWRITE, OkCancel::Cancel, None);
    assert_eq!(refused.len(), 0);
    open(&mut app, Prompt::Overwrite(folder_key(OFFICE)));
    let commands = answer(&mut app, CONFIRM_OVERWRITE, OkCancel::Ok, None);
    assert_eq!(
        links_into(&commands, folder_key(OFFICE)),
        3,
        "all but the red shirt it held: {commands:?}"
    );
}

/// Deleting moves the outfits to the Trash, but never the one worn.
#[test]
fn a_delete_spares_the_outfit_worn() {
    let mut app = app();
    open(
        &mut app,
        Prompt::Delete(vec![folder_key(OFFICE), folder_key(SUMMER)]),
    );
    let moved: Vec<(InventoryFolderKey, InventoryFolderKey)> =
        answer(&mut app, DELETE_OUTFITS, OkCancel::Ok, None)
            .into_iter()
            .filter_map(|command| match command {
                Command::MoveInventoryFolder {
                    folder_id,
                    parent_id,
                } => Some((folder_id, parent_id)),
                _other => None,
            })
            .collect();
    assert_eq!(moved, vec![(folder_key(OFFICE), folder_key(TRASH))]);
}

/// A press on a layer's arrow swaps it with the next layer and reads the
/// folder back, which is how the list and the bake see the new order.
#[test]
fn an_arrow_moves_the_layer() -> Result<(), TestError> {
    use bevy::camera::NormalizedRenderTarget;
    use bevy::picking::backend::HitData;
    use bevy::picking::pointer::{Location, PointerId};

    let mut app = app();
    app.add_message::<MoveLayer>()
        .add_systems(Update, move_layers.before(record));
    let red_shirt = crate::outfits::tests::item_key(0x42);
    let row = app
        .world_mut()
        .spawn(BoundRow(Some(AppearanceRowKey::Item(red_shirt))))
        .id();
    let mut commands = app.world_mut().commands();
    let cell = commands.spawn_empty().id();
    spawn_layer_arrows(&mut commands, cell, row);
    app.world_mut().flush();
    let mut arrows = app.world_mut().query::<(Entity, &LayerArrow)>();
    let outward = arrows
        .iter(app.world())
        .find(|(_entity, arrow)| arrow.direction == LayerMove::Outward)
        .map(|(entity, _arrow)| entity)
        .ok_or("no outward arrow")?;
    app.world_mut().trigger(PointerPress {
        entity: outward,
        pointer: Pointer::new(
            PointerId::Mouse,
            Location {
                target: NormalizedRenderTarget::None {
                    width: 800,
                    height: 600,
                },
                position: Vec2::ZERO,
            },
        ),
        button: PointerButton::Primary,
        hit: HitData::new(Entity::PLACEHOLDER, 0.0, None, None),
        count: 1,
    });
    app.update();
    let commands = sent(&mut app);
    let tokens: Vec<(InventoryKey, &str)> = commands
        .iter()
        .filter_map(|command| match command {
            Command::UpdateInventoryItem { item, .. } => {
                Some((item.item_id, item.description.as_str()))
            }
            _other => None,
        })
        .collect();
    assert_eq!(
        tokens,
        vec![
            (crate::outfits::tests::item_key(0x43), "@400"),
            (red_shirt, "@401"),
        ]
    );
    let reread = matches!(
        commands.last(),
        Some(Command::QueryInventoryFolder { folder, .. }) if *folder == folder_key(COF)
    );
    assert!(reread, "{commands:?}");
    Ok(())
}
