//! Wearing an outfit by name in an app: an own folder, a Library folder over
//! AIS3 and item by item, the fetch it waits for, the name found nowhere and
//! the timeout.

use super::*;
use crate::outfits::tests as outfit;
use core::time::Duration;
use pretty_assertions::assert_eq;
use sl_client_bevy::{
    AssetType, FolderInfo, FolderState, InventoryFolder, InventoryItem, InventoryKey, Permissions5,
    SaleInfo, Wearable, WearableType,
};

/// A boxed error so a test can use `?` rather than `unwrap`.
type TestError = Box<dyn core::error::Error>;

/// My Inventory.
const ROOT: u128 = 0x100;
/// The Clothing folder.
const CLOTHING: u128 = 0x101;
/// The Gestures folder.
const GESTURES: u128 = 0x102;
/// The Trash.
const TRASH: u128 = 0x103;
/// The Library's root.
const LIBRARY: u128 = 0x200;
/// The Library's copy of the male outfit.
const LIBRARY_MALE: u128 = 0x201;
/// The Library's owner.
const LIBRARY_OWNER: u128 = 0x2aa;
/// Our own agent.
const ME: u128 = 0x0a;

/// The folder key `id`.
fn key(id: u128) -> InventoryFolderKey {
    InventoryFolderKey::from(Uuid::from_u128(id))
}

/// A folder `id` named `name` under `parent`, its contents loaded or not.
fn folder(
    id: u128,
    parent: Option<u128>,
    name: &str,
    folder_type: FolderType,
    loaded: bool,
) -> FolderInfo {
    FolderInfo {
        folder_id: key(id),
        parent_id: parent.map(key),
        name: name.to_owned(),
        folder_type,
        version: 1,
        state: if loaded {
            FolderState::Loaded { version: 1 }
        } else {
            FolderState::Unknown
        },
    }
}

/// A wearable of `slot`, keyed `id`, in `folder`, owned by `owner`.
fn wearable(id: u128, folder: u128, slot: WearableType, owner: u128) -> ItemInfo {
    ItemInfo {
        item_id: InventoryKey::from(Uuid::from_u128(id)),
        folder_id: key(folder),
        name: format!("item {id}"),
        description: String::new(),
        asset_id: Uuid::from_u128(id | 0xa000),
        asset_type: if slot.is_body_part() {
            AssetType::Bodypart
        } else {
            AssetType::Clothing
        },
        inv_type: InventoryType::Wearable,
        flags: u32::from(slot.to_code()),
        sale: SaleInfo::default(),
        creation_date: 0,
        owner: OwnerKey::Agent(AgentKey::from(Uuid::from_u128(owner))),
        last_owner_id: Uuid::nil(),
        creator_id: AgentKey::from(Uuid::from_u128(owner)),
        group: None,
        permissions: Permissions5::empty(),
    }
}

/// A gesture keyed `id` in `folder`.
fn gesture(id: u128, folder: u128) -> ItemInfo {
    let mut item = wearable(id, folder, WearableType::Shape, LIBRARY_OWNER);
    item.inv_type = InventoryType::Gesture;
    item.asset_type = AssetType::Gesture;
    item.flags = 0;
    item
}

/// The wire form of `item`, as a bulk update carries it.
fn wire_item(item: &ItemInfo) -> InventoryItem {
    InventoryItem {
        item_id: item.item_id,
        folder_id: item.folder_id,
        name: item.name.clone(),
        description: String::new(),
        asset_id: item.asset_id,
        item_type: 13,
        inv_type: 18,
        flags: item.flags,
        sale_type: 0,
        sale_price: None,
        creation_date: 0,
        owner: item.owner,
        last_owner_id: Uuid::nil(),
        creator_id: item.creator_id,
        group: None,
        permissions: Permissions5::empty(),
    }
}

/// The inventory: My Inventory with Clothing, Gestures and the Trash, and the
/// Library holding the male outfit (a shape and a shirt, not yet fetched).
fn inventory() -> InventoryModel {
    let mut model = InventoryModel::default();
    model.merge_folders(
        &[
            folder(ROOT, None, "My Inventory", FolderType::RootInventory, true),
            folder(CLOTHING, Some(ROOT), "Clothing", FolderType::Clothing, true),
            folder(GESTURES, Some(ROOT), "Gestures", FolderType::Gesture, true),
            folder(TRASH, Some(ROOT), "Trash", FolderType::Trash, true),
        ],
        false,
    );
    model.merge_folders(
        &[
            folder(LIBRARY, None, "Library", FolderType::RootInventory, true),
            folder(
                LIBRARY_MALE,
                Some(LIBRARY),
                MALE_TEST_OUTFIT,
                FolderType::None,
                false,
            ),
        ],
        true,
    );
    model
}

/// The commands written, in order.
#[derive(Resource, Debug, Default)]
struct Sent(Vec<Command>);

/// Record every command written this frame.
fn record(mut commands: MessageReader<SlCommand>, mut sent: ResMut<Sent>) {
    sent.0
        .extend(commands.read().map(|SlCommand(command)| command.clone()));
}

/// An app running the wear over `model`, as our own agent.
fn app(model: InventoryModel) -> App {
    let mut app = App::new();
    app.init_resource::<Time>()
        .insert_resource(model)
        .init_resource::<WornAttachments>()
        .init_resource::<ActiveGestures>()
        .insert_resource(SlIdentity {
            agent_id: Some(AgentKey::from(Uuid::from_u128(ME))),
            ..SlIdentity::default()
        })
        .init_resource::<Sent>()
        .add_plugins(WearOutfitByNamePlugin)
        .add_systems(PostUpdate, record);
    app
}

/// Ask `app` to wear `name` and run a frame.
fn wear(app: &mut App, name: &str) {
    app.world_mut().write_message(WearOutfitByName {
        name: name.to_owned(),
    });
    app.update();
}

/// Hand `app` an event from the grid and run a frame.
fn hear(app: &mut App, event: SlSessionEvent) {
    app.world_mut().write_message(SlEvent(event));
    app.update();
}

/// The commands sent since the last call.
fn sent(app: &mut App) -> Vec<Command> {
    std::mem::take(&mut app.world_mut().resource_mut::<Sent>().0)
}

/// The wear-set the last `SetWearing` among `commands` named, as
/// (slot, item).
fn worn_set(commands: &[Command]) -> Option<Vec<(WearableType, InventoryKey)>> {
    commands.iter().rev().find_map(|command| match command {
        Command::SetWearing(set) => Some(
            set.iter()
                .map(
                    |Wearable {
                         wearable_type,
                         item_id,
                         ..
                     }| (*wearable_type, *item_id),
                )
                .collect(),
        ),
        _other => None,
    })
}

/// The item key `id`.
fn item_key(id: u128) -> InventoryKey {
    InventoryKey::from(Uuid::from_u128(id))
}

/// The own folder is preferred to the Library's, one in the Trash is not
/// looked at, and a name found nowhere finds nothing.
#[test]
fn the_own_folder_comes_first_and_the_trash_is_skipped() {
    let mut model = inventory();
    assert_eq!(
        find_outfit(&model, MALE_TEST_OUTFIT),
        Some(Found::Library(key(LIBRARY_MALE)))
    );
    model.merge_folders(
        &[folder(
            0x300,
            Some(TRASH),
            MALE_TEST_OUTFIT,
            FolderType::None,
            true,
        )],
        false,
    );
    assert_eq!(
        find_outfit(&model, MALE_TEST_OUTFIT),
        Some(Found::Library(key(LIBRARY_MALE)))
    );
    model.merge_folders(
        &[folder(
            0x301,
            Some(CLOTHING),
            MALE_TEST_OUTFIT,
            FolderType::None,
            true,
        )],
        false,
    );
    assert_eq!(
        find_outfit(&model, MALE_TEST_OUTFIT),
        Some(Found::Own(key(0x301)))
    );
    assert_eq!(find_outfit(&model, FEMALE_TEST_OUTFIT), None);
}

/// An item-by-item copy goes to Gestures when the first item is a gesture,
/// to Clothing otherwise, and to the root without either.
#[test]
fn an_item_copy_goes_where_its_first_item_belongs() {
    let model = inventory();
    let shape = wearable(1, LIBRARY_MALE, WearableType::Shape, LIBRARY_OWNER);
    let wave = gesture(2, LIBRARY_MALE);
    assert_eq!(
        item_copy_destination(&model, &[wave.clone(), shape.clone()]),
        Some(key(GESTURES))
    );
    assert_eq!(
        item_copy_destination(&model, &[shape, wave]),
        Some(key(CLOTHING))
    );
    assert_eq!(item_copy_destination(&model, &[]), Some(key(CLOTHING)));
    let mut bare = InventoryModel::default();
    bare.merge_folders(
        &[folder(
            ROOT,
            None,
            "My Inventory",
            FolderType::RootInventory,
            true,
        )],
        false,
    );
    assert_eq!(item_copy_destination(&bare, &[]), Some(key(ROOT)));
    assert_eq!(copy_destination(&bare), Some(key(ROOT)));
}

/// An own outfit folder is fetched first and worn in place of the current
/// outfit once its contents are here.
#[test]
fn an_own_folder_is_worn_once_fetched() -> Result<(), TestError> {
    let mut model = inventory();
    model.merge_folders(
        &[folder(
            0x301,
            Some(CLOTHING),
            MALE_TEST_OUTFIT,
            FolderType::None,
            false,
        )],
        false,
    );
    let mut app = app(model);
    wear(&mut app, MALE_TEST_OUTFIT);
    let asked = sent(&mut app);
    assert!(
        asked.iter().any(|command| matches!(
            command,
            Command::QueryInventoryFolder { folder, .. } if *folder == key(0x301)
        )),
        "{asked:?}"
    );
    assert_eq!(worn_set(&asked), None, "worn before the fetch");

    {
        let mut model = app.world_mut().resource_mut::<InventoryModel>();
        model.set_folder_state(key(0x301), FolderState::Loaded { version: 2 });
        model.set_items(
            key(0x301),
            &[
                wearable(0x10, 0x301, WearableType::Shape, ME),
                wearable(0x11, 0x301, WearableType::Shirt, ME),
            ],
        );
    }
    app.update();
    let worn = worn_set(&sent(&mut app)).ok_or("no SetWearing")?;
    assert_eq!(
        worn,
        vec![
            (WearableType::Shape, item_key(0x10)),
            (WearableType::Shirt, item_key(0x11)),
        ]
    );
    assert!(app.world().resource::<PendingOutfitWear>().0.is_none());
    Ok(())
}

/// With `LibraryAPIv3`, a Library outfit is copied in one AIS3 `COPY` into
/// Clothing, and the copy is worn once its items are in it.
#[test]
fn a_library_outfit_is_copied_over_ais3_and_the_copy_worn() -> Result<(), TestError> {
    let mut app = app(inventory());
    app.insert_resource(SlGrantedCapabilities::from_names([CAP_LIBRARY_API_V3]));
    wear(&mut app, MALE_TEST_OUTFIT);
    let asked = sent(&mut app);
    assert!(
        asked.iter().any(|command| matches!(
            command,
            Command::Ais3CopyLibraryFolder { source, destination }
                if *source == key(LIBRARY_MALE) && *destination == key(CLOTHING)
        )),
        "{asked:?}"
    );

    // The answer: the copy and its two items.
    let copy = 0x400;
    let items = [
        wearable(0x40, copy, WearableType::Shape, ME),
        wearable(0x41, copy, WearableType::Pants, ME),
    ];
    hear(
        &mut app,
        SlSessionEvent::InventoryBulkUpdate {
            transaction_id: Uuid::nil(),
            folders: vec![InventoryFolder {
                folder_id: key(copy),
                parent_id: Some(key(CLOTHING)),
                name: MALE_TEST_OUTFIT.to_owned(),
                folder_type: -1,
                version: 1,
            }],
            items: items.iter().map(wire_item).collect(),
            item_callbacks: Vec::new(),
        },
    );
    assert_eq!(
        worn_set(&sent(&mut app)),
        None,
        "worn before the model has it"
    );

    {
        let mut model = app.world_mut().resource_mut::<InventoryModel>();
        model.merge_folders(
            &[folder(
                copy,
                Some(CLOTHING),
                MALE_TEST_OUTFIT,
                FolderType::None,
                true,
            )],
            false,
        );
        model.set_items(key(copy), &items);
    }
    app.update();
    let worn = worn_set(&sent(&mut app)).ok_or("no SetWearing")?;
    assert_eq!(
        worn,
        vec![
            (WearableType::Shape, item_key(0x40)),
            (WearableType::Pants, item_key(0x41)),
        ]
    );
    Ok(())
}

/// Without `LibraryAPIv3`, the Library folder is fetched, a folder of its
/// name made in Clothing, each item copied in as the Library's owner, and the
/// copy worn once every item has arrived.
#[test]
fn without_ais3_a_library_outfit_is_copied_item_by_item() -> Result<(), TestError> {
    let mut app = app(inventory());
    app.insert_resource(SlGrantedCapabilities::from_names(["InventoryAPIv3"]));
    wear(&mut app, MALE_TEST_OUTFIT);
    let asked = sent(&mut app);
    assert!(
        asked.iter().any(|command| matches!(
            command,
            Command::QueryInventoryFolder { folder, .. } if *folder == key(LIBRARY_MALE)
        )),
        "{asked:?}"
    );

    let library_items = [
        wearable(0x20, LIBRARY_MALE, WearableType::Shape, LIBRARY_OWNER),
        wearable(0x21, LIBRARY_MALE, WearableType::Shirt, LIBRARY_OWNER),
    ];
    {
        let mut model = app.world_mut().resource_mut::<InventoryModel>();
        model.set_folder_state(key(LIBRARY_MALE), FolderState::Loaded { version: 1 });
        model.set_items(key(LIBRARY_MALE), &library_items);
    }
    app.update();
    let asked = sent(&mut app);
    let requested = asked
        .iter()
        .find_map(|command| match command {
            Command::CreateInventoryFolder {
                folder_id,
                parent_id,
                name,
                ..
            } if *parent_id == key(CLOTHING) && name == MALE_TEST_OUTFIT => Some(*folder_id),
            _other => None,
        })
        .ok_or_else(|| format!("no folder created: {asked:?}"))?;

    // The grid makes the folder under an id of its own.
    let copy = 0x500;
    hear(
        &mut app,
        SlSessionEvent::InventoryFolderCreated {
            requested,
            folder: InventoryFolder {
                folder_id: key(copy),
                parent_id: Some(key(CLOTHING)),
                name: MALE_TEST_OUTFIT.to_owned(),
                folder_type: -1,
                version: 1,
            },
        },
    );
    let copies: Vec<(AgentKey, InventoryKey, InventoryFolderKey)> = sent(&mut app)
        .into_iter()
        .filter_map(|command| match command {
            Command::CopyInventoryItem {
                old_agent_id,
                old_item_id,
                new_folder_id,
                ..
            } => Some((old_agent_id, old_item_id, new_folder_id)),
            _other => None,
        })
        .collect();
    let library_owner = AgentKey::from(Uuid::from_u128(LIBRARY_OWNER));
    assert_eq!(
        copies,
        vec![
            (library_owner, item_key(0x20), key(copy)),
            (library_owner, item_key(0x21), key(copy)),
        ]
    );

    // One copy in: not yet.
    let copied = [
        wearable(0x50, copy, WearableType::Shape, ME),
        wearable(0x51, copy, WearableType::Shirt, ME),
    ];
    app.world_mut()
        .resource_mut::<InventoryModel>()
        .set_items(key(copy), &copied[..1]);
    app.update();
    assert_eq!(worn_set(&sent(&mut app)), None, "worn with a copy missing");

    app.world_mut()
        .resource_mut::<InventoryModel>()
        .set_items(key(copy), &copied);
    app.update();
    let worn = worn_set(&sent(&mut app)).ok_or("no SetWearing")?;
    assert_eq!(
        worn,
        vec![
            (WearableType::Shape, item_key(0x50)),
            (WearableType::Shirt, item_key(0x51)),
        ]
    );
    Ok(())
}

/// A name found nowhere sends nothing and leaves nothing waiting.
#[test]
fn a_missing_outfit_sends_nothing() {
    let mut app = app(inventory());
    wear(&mut app, FEMALE_TEST_OUTFIT);
    assert_eq!(sent(&mut app).len(), 0);
    assert!(app.world().resource::<PendingOutfitWear>().0.is_none());
}

/// A wear the grid never answers is given up after the timeout.
#[test]
fn an_unanswered_wear_is_given_up() {
    let mut app = app(inventory());
    wear(&mut app, MALE_TEST_OUTFIT);
    assert!(app.world().resource::<PendingOutfitWear>().0.is_some());
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_secs_f32(OUTFIT_WEAR_TIMEOUT_SECS + 1.0));
    app.update();
    assert!(app.world().resource::<PendingOutfitWear>().0.is_none());
}

/// Ask `app` to do `mode` with the outfit folder `id` and run a frame.
fn wear_folder(app: &mut App, id: u128, mode: OutfitWearMode) {
    app.world_mut().write_message(WearOutfitFolder {
        folder: key(id),
        mode,
    });
    app.update();
}

/// The model of the outfits' fixtures, worn as the Current Outfit Folder says.
fn dressed() -> InventoryModel {
    let mut model = outfit::inventory();
    model.set_worn(vec![
        Wearable {
            wearable_type: WearableType::Shape,
            item_id: item_key(outfit::SHAPE),
            asset_id: None,
        },
        Wearable {
            wearable_type: WearableType::Shirt,
            item_id: item_key(outfit::RED_SHIRT),
            asset_id: None,
        },
        Wearable {
            wearable_type: WearableType::Shirt,
            item_id: item_key(outfit::BLUE_SHIRT),
            asset_id: None,
        },
    ]);
    model
}

/// The folders `commands` link into the Current Outfit Folder.
fn linked_folders(commands: &[Command]) -> Vec<InventoryFolderKey> {
    use sl_client_bevy::InventoryItemOrFolderKey;
    commands
        .iter()
        .filter_map(|command| match command {
            Command::LinkInventoryItem(link) => match link.linked_id {
                InventoryItemOrFolderKey::Folder(folder) => Some(folder),
                InventoryItemOrFolderKey::Item(_) => None,
            },
            _other => None,
        })
        .collect()
}

/// A saved outfit is worn by the items its links name, never the links, and
/// becomes the outfit the Current Outfit Folder names.
#[test]
fn a_saved_outfit_wears_the_items_its_links_name() -> Result<(), TestError> {
    let mut app = app(dressed());
    wear_folder(&mut app, outfit::OFFICE, OutfitWearMode::Replace);
    let commands = sent(&mut app);
    assert_eq!(
        worn_set(&commands).ok_or("no SetWearing")?,
        vec![
            (WearableType::Shirt, item_key(outfit::RED_SHIRT)),
            (WearableType::Shape, item_key(outfit::SHAPE)),
        ],
        "the red shirt, and the shape the outfit lacks"
    );
    assert_eq!(linked_folders(&commands), vec![key(outfit::OFFICE)]);
    Ok(())
}

/// Adding an outfit stacks its clothing on what is worn and leaves the outfit
/// named as it was.
#[test]
fn an_added_outfit_stacks_its_clothing() -> Result<(), TestError> {
    let mut model = dressed();
    let green = 0x7;
    let mut originals = outfit::originals();
    let shirt = outfit::wearable(green, "Green shirt", WearableType::Shirt);
    originals.push(shirt.clone());
    model.set_items(key(outfit::CLOTHING), &originals);
    model.set_items(
        key(outfit::OFFICE),
        &[outfit::link(0x30, outfit::OFFICE, &shirt, "@400")],
    );
    let mut app = app(model);
    wear_folder(&mut app, outfit::OFFICE, OutfitWearMode::Add);
    let commands = sent(&mut app);
    assert_eq!(
        worn_set(&commands).ok_or("no SetWearing")?,
        vec![
            (WearableType::Shape, item_key(outfit::SHAPE)),
            (WearableType::Shirt, item_key(outfit::RED_SHIRT)),
            (WearableType::Shirt, item_key(outfit::BLUE_SHIRT)),
            (WearableType::Shirt, item_key(green)),
        ]
    );
    assert!(
        !commands
            .iter()
            .any(|command| matches!(command, Command::RemoveInventoryItems(_))),
        "nothing worn is unlinked: {commands:?}"
    );
    let layer = commands.iter().find_map(|command| match command {
        Command::LinkInventoryItem(link) => Some(link.description.as_str()),
        _other => None,
    });
    assert_eq!(layer, Some("@402"), "on top of the two shirts");
    assert_eq!(linked_folders(&commands), Vec::new());
    Ok(())
}

/// Removing an outfit takes its clothing off and leaves its body parts on.
#[test]
fn a_removed_outfit_leaves_the_body_parts() -> Result<(), TestError> {
    let mut app = app(dressed());
    wear_folder(&mut app, outfit::SUMMER, OutfitWearMode::Remove);
    assert_eq!(
        worn_set(&sent(&mut app)).ok_or("no SetWearing")?,
        vec![(WearableType::Shape, item_key(outfit::SHAPE))]
    );
    Ok(())
}

/// An outfit whose items are not at hand asks for the rest of the inventory
/// once and is worn when they arrive.
#[test]
fn an_outfit_waits_for_what_its_links_name() -> Result<(), TestError> {
    let mut model = dressed();
    let coat = outfit::wearable(0x8, "Coat", WearableType::Jacket);
    model.merge_folders(
        &[folder(
            0x130,
            Some(outfit::ROOT),
            "Coats",
            FolderType::None,
            false,
        )],
        false,
    );
    model.set_items(
        key(outfit::OFFICE),
        &[outfit::link(0x30, outfit::OFFICE, &coat, "@800")],
    );
    let mut app = app(model);
    let asks = |commands: &[Command]| {
        commands
            .iter()
            .filter(|command| {
                matches!(
                    command,
                    Command::QueryInventoryFolder { folder, .. } if *folder == key(0x130)
                )
            })
            .count()
    };
    wear_folder(&mut app, outfit::OFFICE, OutfitWearMode::Replace);
    app.update();
    let commands = sent(&mut app);
    assert_eq!(asks(&commands), 1, "{commands:?}");
    assert_eq!(worn_set(&commands), None, "worn without the coat");

    {
        let mut model = app.world_mut().resource_mut::<InventoryModel>();
        model.set_folder_state(key(0x130), FolderState::Loaded { version: 1 });
        model.set_items(key(0x130), &[coat]);
    }
    app.update();
    let worn = worn_set(&sent(&mut app)).ok_or("no SetWearing")?;
    assert!(
        worn.contains(&(WearableType::Jacket, item_key(0x8))),
        "{worn:?}"
    );
    Ok(())
}
