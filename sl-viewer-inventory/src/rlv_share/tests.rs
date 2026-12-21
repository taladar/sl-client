use std::collections::HashMap;

use bevy::ecs::message::MessageCursor;
use bevy::prelude::*;
use pretty_assertions::assert_eq;
use sl_client_bevy::{
    AgentKey, AssetType, Command, FolderInfo, FolderState, FolderType, InventoryFolder,
    InventoryFolderKey, InventoryKey, InventoryType, ItemInfo, OwnerKey, Permissions, Permissions5,
    SaleInfo, SlCommand, SlEvent, SlSessionEvent, Uuid,
};

use super::{RlvGiveAccepted, RlvSharePlugin, rename_commands};
use crate::inventory::InventoryModel;
use crate::inventory_actions::{ActiveGestures, WornAttachments};
use crate::world_api::rlv_inventory::{RlvNotifyLine, RlvRenameOnWear};

/// A boxed error so tests can use `?` instead of the disallowed `unwrap`.
type TestError = Box<dyn core::error::Error>;

/// Shorthand for a folder key.
fn key(id: u128) -> InventoryFolderKey {
    InventoryFolderKey::from(Uuid::from_u128(id))
}

/// A folder of the skeleton.
fn folder(id: u128, parent: u128, name: &str) -> FolderInfo {
    FolderInfo {
        folder_id: key(id),
        parent_id: (parent != 0).then(|| key(parent)),
        name: name.to_owned(),
        folder_type: if parent == 0 {
            FolderType::RootInventory
        } else {
            FolderType::None
        },
        version: 1,
        state: FolderState::Loaded { version: 1 },
    }
}

/// An object item in `folder`.
fn object(id: u128, folder: u128, name: &str) -> ItemInfo {
    ItemInfo {
        item_id: InventoryKey::from(Uuid::from_u128(id)),
        folder_id: key(folder),
        name: name.to_owned(),
        description: String::new(),
        asset_id: Uuid::from_u128(id.wrapping_add(0x1_0000)),
        asset_type: AssetType::Object,
        inv_type: InventoryType::Object,
        flags: 0,
        sale: SaleInfo::default(),
        creation_date: 0,
        owner: OwnerKey::Agent(AgentKey::from(Uuid::from_u128(0))),
        last_owner_id: Uuid::from_u128(0),
        creator_id: AgentKey::from(Uuid::from_u128(0)),
        group: None,
        permissions: Permissions5 {
            owner: Permissions::MODIFY,
            ..Permissions5::default()
        },
    }
}

/// An app with the share plugin over `model`, the mirror rebuilt ahead of it.
fn app(model: InventoryModel) -> App {
    let mut app = App::new();
    app.add_message::<SlEvent>()
        .add_message::<SlCommand>()
        .init_resource::<Time>()
        .init_resource::<WornAttachments>()
        .init_resource::<ActiveGestures>()
        .insert_resource(model)
        .add_plugins(RlvSharePlugin)
        .add_systems(Update, crate::rlv_outfit::publish_rlv_inventory);
    app
}

/// The commands written since `cursor` last read.
fn sent(app: &App, cursor: &mut MessageCursor<SlCommand>) -> Vec<String> {
    let messages = app.world().resource::<Messages<SlCommand>>();
    cursor
        .read(messages)
        .map(|command| format!("{:?}", command.0))
        .collect()
}

/// The `@notify` lines written since `cursor` last read.
fn notified(app: &App, cursor: &mut MessageCursor<RlvNotifyLine>) -> Vec<String> {
    let messages = app.world().resource::<Messages<RlvNotifyLine>>();
    cursor.read(messages).map(|line| line.0.clone()).collect()
}

#[test]
fn an_objects_folder_is_filed_where_its_name_says() -> Result<(), TestError> {
    let mut model = InventoryModel::default();
    model.merge_folders(&[folder(1, 0, "My Inventory"), folder(2, 1, "#RLV")], false);
    let mut app = app(model);
    let mut commands = MessageCursor::<SlCommand>::default();
    let mut notices = MessageCursor::<RlvNotifyLine>::default();

    app.world_mut()
        .resource_mut::<Messages<RlvGiveAccepted>>()
        .write(RlvGiveAccepted {
            offer_id: Uuid::from_u128(0x99),
            folder: None,
            name: "#RLV/~cuffs/left".to_owned(),
            from_object: true,
        });
    app.update();
    assert!(
        sent(&app, &mut commands).is_empty(),
        "nothing to file before the folder arrives"
    );

    // Second Life files it with the accept, under an id of its own.
    app.world_mut()
        .resource_mut::<InventoryModel>()
        .merge_folders(&[folder(0x60, 2, "#RLV/~cuffs/left")], false);
    app.update();
    let first = sent(&app, &mut commands);
    let [create] = first.as_slice() else {
        return Err(format!("expected one create, got {first:?}").into());
    };
    assert!(create.starts_with("CreateInventoryFolder"), "{create}");
    assert!(
        create.contains(&format!("parent_id: {:?}", key(2))),
        "{create}"
    );
    assert!(create.contains("name: \"~cuffs\""), "{create}");

    // The grid made it under an id of its own; the given folder follows.
    let requested = app
        .world()
        .resource::<super::PendingGives>()
        .gives
        .iter()
        .find_map(|give| match &give.step {
            super::GiveStep::Creating { requested, .. } => Some(*requested),
            _ => None,
        })
        .ok_or("not creating")?;
    app.world_mut()
        .resource_mut::<Messages<SlEvent>>()
        .write(SlEvent(SlSessionEvent::InventoryFolderCreated {
            requested,
            folder: InventoryFolder {
                folder_id: key(0x70),
                parent_id: Some(key(2)),
                name: "~cuffs".to_owned(),
                folder_type: -1,
                version: 1,
            },
        }));
    app.update();
    let moves = sent(&app, &mut commands);
    assert!(
        moves.iter().any(|command| command
            == &format!(
                "MoveInventoryFolder {{ folder_id: {:?}, parent_id: {:?} }}",
                key(0x60),
                key(0x70)
            )),
        "{moves:?}"
    );
    assert!(
        moves
            .iter()
            .any(|command| command.starts_with("UpdateInventoryFolder")
                && command.contains("name: \"left\"")),
        "{moves:?}"
    );
    assert!(
        notified(&app, &mut notices).is_empty(),
        "not before it is there"
    );

    // Once the inventory shows it there, the object is told.
    app.world_mut()
        .resource_mut::<InventoryModel>()
        .merge_folders(
            &[folder(0x70, 2, "~cuffs"), folder(0x60, 0x70, "left")],
            false,
        );
    app.update();
    assert_eq!(
        notified(&app, &mut notices),
        vec!["accepted_in_rlv inv_offer ~cuffs/left".to_owned()]
    );
    assert!(
        app.world()
            .resource::<super::PendingGives>()
            .gives
            .is_empty()
    );
    Ok(())
}

#[test]
fn an_agents_folder_is_filed_by_its_id_and_nobody_is_told() -> Result<(), TestError> {
    let mut model = InventoryModel::default();
    model.merge_folders(
        &[
            folder(1, 0, "My Inventory"),
            folder(2, 1, "#RLV"),
            folder(3, 2, "~cuffs"),
            // A folder of that name already there is not the gift.
            folder(0x50, 1, "#RLV/~cuffs/left"),
            folder(0x60, 1, "#RLV/~cuffs/left"),
        ],
        false,
    );
    let mut app = app(model);
    let mut commands = MessageCursor::<SlCommand>::default();
    let mut notices = MessageCursor::<RlvNotifyLine>::default();
    app.world_mut()
        .resource_mut::<Messages<RlvGiveAccepted>>()
        .write(RlvGiveAccepted {
            offer_id: Uuid::from_u128(0x99),
            folder: Some(key(0x60)),
            name: "#RLV/~cuffs/left".to_owned(),
            from_object: false,
        });
    app.update();
    let moves = sent(&app, &mut commands);
    assert!(
        moves.iter().any(|command| command
            == &format!(
                "MoveInventoryFolder {{ folder_id: {:?}, parent_id: {:?} }}",
                key(0x60),
                key(3)
            )),
        "{moves:?}"
    );
    app.world_mut()
        .resource_mut::<InventoryModel>()
        .merge_folders(&[folder(0x60, 3, "left")], false);
    app.update();
    assert!(notified(&app, &mut notices).is_empty());
    assert!(
        app.world()
            .resource::<super::PendingGives>()
            .gives
            .is_empty()
    );
    Ok(())
}

#[test]
fn a_rename_on_wear_renames_in_place_or_makes_a_folder() -> Result<(), TestError> {
    let mut model = InventoryModel::default();
    model.merge_folders(
        &[
            folder(1, 0, "My Inventory"),
            folder(2, 1, "#RLV"),
            folder(3, 2, "Collar"),
        ],
        false,
    );
    model.set_items(key(3), &[object(0x30, 3, "Collar")]);
    let mut moving = HashMap::new();

    let item = rename_commands(
        &model,
        RlvRenameOnWear::Item {
            item: Uuid::from_u128(0x30),
            name: "Collar (skull)".to_owned(),
        },
        &mut moving,
    );
    let [rename, _page] = item.as_slice() else {
        return Err(format!("expected two commands, got {item:?}").into());
    };
    assert!(
        matches!(rename, Command::MoveInventoryItem { folder_id, new_name, .. }
            if *folder_id == key(3) && new_name == "Collar (skull)"),
        "{rename:?}"
    );

    let folder_rename = rename_commands(
        &model,
        RlvRenameOnWear::Folder {
            folder: Uuid::from_u128(3),
            name: ".(skull)".to_owned(),
        },
        &mut moving,
    );
    assert!(
        matches!(folder_rename.first(), Some(Command::UpdateInventoryFolder { parent_id, name, .. })
            if *parent_id == key(2) && name == ".(skull)"),
        "{folder_rename:?}"
    );

    let made = rename_commands(
        &model,
        RlvRenameOnWear::NewFolder {
            parent: Uuid::from_u128(3),
            name: ".(skull)".to_owned(),
            item: Uuid::from_u128(0x30),
        },
        &mut moving,
    );
    let Some(Command::CreateInventoryFolder {
        folder_id,
        parent_id,
        name,
        ..
    }) = made.first()
    else {
        return Err(format!("expected a create, got {made:?}").into());
    };
    assert_eq!((*parent_id, name.as_str()), (key(3), ".(skull)"));
    assert_eq!(
        moving.get(folder_id),
        Some(&InventoryKey::from(Uuid::from_u128(0x30))),
        "the item follows once the folder exists"
    );
    Ok(())
}
