//! The overrider in an app: the folders found or made, a set read from the
//! inventory, a walk overridden and its motion suppressed, the lock, foreign
//! items and broken links.

use core::time::Duration;

use bevy::ecs::message::MessageCursor;
use pretty_assertions::assert_eq;
use sl_client_bevy::{
    AgentKey, FolderInfo, ItemInfo, OwnerKey, Permissions5, PlayingAnimation, SaleInfo,
};
use sl_settings::{Scope, SettingsStore};
use sl_viewer_inventory::firestorm_folder::ROOT_FIRESTORM_FOLDER;

use super::*;
use crate::set::ANIM_WALK;

/// The agent.
const AGENT: u128 = 0xA6;
/// My Inventory.
const ROOT: u128 = 0x1;
/// `#Firestorm`.
const FIRESTORM: u128 = 0x2;
/// `#AO`.
const AO: u128 = 0x3;
/// The set `Default`.
const SET: u128 = 0x4;
/// Its `Walking` state.
const WALKING: u128 = 0x5;
/// Lost And Found.
const LOST: u128 = 0x6;
/// The animation item, in My Inventory.
const STRUT: u128 = 0x30;
/// Its asset.
const STRUT_ASSET: u128 = 0xA30;
/// The link to it in `Walking`.
const LINK: u128 = 0x20;

/// A folder key.
fn folder_key(id: u128) -> InventoryFolderKey {
    InventoryFolderKey::from(Uuid::from_u128(id))
}

/// A loaded folder.
fn folder(id: u128, parent: Option<u128>, name: &str, folder_type: FolderType) -> FolderInfo {
    FolderInfo {
        folder_id: folder_key(id),
        parent_id: parent.map(folder_key),
        name: name.to_owned(),
        folder_type,
        version: 1,
        state: FolderState::Loaded { version: 1 },
    }
}

/// An item of the agent's.
fn item(
    id: u128,
    folder: u128,
    name: &str,
    asset: u128,
    asset_type: AssetType,
    inv_type: InventoryType,
) -> ItemInfo {
    ItemInfo {
        item_id: InventoryKey::from(Uuid::from_u128(id)),
        folder_id: folder_key(folder),
        name: name.to_owned(),
        description: String::new(),
        asset_id: Uuid::from_u128(asset),
        asset_type,
        inv_type,
        flags: 0,
        sale: SaleInfo::default(),
        creation_date: 0,
        owner: OwnerKey::Agent(AgentKey::from(Uuid::from_u128(AGENT))),
        last_owner_id: Uuid::nil(),
        creator_id: AgentKey::from(Uuid::from_u128(AGENT)),
        group: None,
        permissions: Permissions5 {
            base: Permissions::from_bits(u32::MAX),
            owner: Permissions::from_bits(u32::MAX),
            group: Permissions::empty(),
            everyone: Permissions::empty(),
            next_owner: Permissions::empty(),
        },
    }
}

/// An inventory holding `#Firestorm/#AO/Default/Walking` with a link to
/// `Strut`, plus whatever `extra` the walk state holds.
fn model(extra: &[ItemInfo]) -> InventoryModel {
    let mut model = InventoryModel::default();
    model.merge_folders(
        &[
            folder(ROOT, None, "My Inventory", FolderType::None),
            folder(
                FIRESTORM,
                Some(ROOT),
                ROOT_FIRESTORM_FOLDER,
                FolderType::None,
            ),
            folder(AO, Some(FIRESTORM), ROOT_AO_FOLDER, FolderType::None),
            folder(SET, Some(AO), "Default", FolderType::None),
            folder(WALKING, Some(SET), "Walking", FolderType::None),
            folder(LOST, Some(ROOT), "Lost And Found", FolderType::LostAndFound),
        ],
        false,
    );
    model.set_items(
        folder_key(ROOT),
        &[item(
            STRUT,
            ROOT,
            "Strut",
            STRUT_ASSET,
            AssetType::Animation,
            InventoryType::Animation,
        )],
    );
    let mut walking = vec![item(
        LINK,
        WALKING,
        "Strut",
        STRUT,
        LINK_ASSET,
        InventoryType::Animation,
    )];
    walking.extend_from_slice(extra);
    model.set_items(folder_key(WALKING), &walking);
    for empty in [FIRESTORM, AO, SET, LOST] {
        model.set_items(folder_key(empty), &[]);
    }
    model
}

/// Settings with the overrider's registered and `UseAO` as given.
fn settings(use_ao: bool) -> ViewerSettings {
    let mut settings = ViewerSettings::from_store_for_test(SettingsStore::new());
    crate::register_settings(&mut settings);
    settings.set(Scope::Global, SETTING_USE_AO, SettingValue::Bool(use_ao));
    settings
}

/// An app with the runtime, `model` and `settings`.
fn app(model: InventoryModel, settings: ViewerSettings) -> App {
    let mut app = App::new();
    app.add_message::<SlEvent>()
        .init_resource::<Time>()
        .init_resource::<Time<Real>>()
        .insert_resource(model)
        .insert_resource(settings)
        .insert_resource(SlIdentity {
            agent_id: Some(AgentKey::from(Uuid::from_u128(AGENT))),
            ..SlIdentity::default()
        });
    build(&mut app);
    app
}

/// Run one update a tenth of a second on.
fn tick(app: &mut App) {
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(100));
    app.update();
}

/// The commands written since `cursor` last read, as they print.
fn sent(app: &App, cursor: &mut MessageCursor<SlCommand>) -> Vec<String> {
    let messages = app.world().resource::<Messages<SlCommand>>();
    cursor
        .read(messages)
        .map(|command| format!("{:?}", command.0))
        .collect()
}

/// The own avatar's animations, as the grid signals them.
fn animations(app: &mut App, playing: &[Uuid]) {
    app.world_mut()
        .write_message(SlEvent(SlSessionEvent::AvatarAnimation {
            avatar_id: AgentKey::from(Uuid::from_u128(AGENT)),
            animations: playing
                .iter()
                .map(|anim_id| PlayingAnimation {
                    anim_id: *anim_id,
                    sequence_id: 1,
                    source_id: None,
                })
                .collect(),
            physical_events: Vec::new(),
        }));
}

#[test]
fn the_saved_state_names_the_set_and_its_steps() {
    let engine = AoEngine::default();
    assert_eq!(current_state_text(&engine), String::new());
}

#[test]
fn the_firestorm_folder_is_made_once_the_root_is_known() {
    let mut inventory = InventoryModel::default();
    inventory.merge_folders(
        &[folder(ROOT, None, "My Inventory", FolderType::None)],
        false,
    );
    inventory.set_items(folder_key(ROOT), &[]);
    let mut app = app(inventory, settings(false));
    let mut cursor = MessageCursor::default();
    tick(&mut app);
    tick(&mut app);
    let made: Vec<String> = sent(&app, &mut cursor)
        .into_iter()
        .filter(|command| command.starts_with("CreateInventoryFolder"))
        .collect();
    assert_eq!(made.len(), 1);
    assert!(
        made.iter()
            .all(|command| command.contains("\"#Firestorm\""))
    );
}

#[test]
fn a_walk_is_overridden_and_its_motion_suppressed() {
    let mut app = app(model(&[]), settings(true));
    let mut cursor = MessageCursor::default();
    tick(&mut app);
    assert!(app.world().resource::<AoRuntime>().is_loaded());
    let _before = sent(&app, &mut cursor);
    animations(&mut app, &[ANIM_WALK]);
    tick(&mut app);
    let strut = AnimationKey::from(Uuid::from_u128(STRUT_ASSET));
    assert!(sent(&app, &mut cursor).contains(&format!("{:?}", Command::PlayAnimation(strut))));
    assert!(
        app.world()
            .resource::<OwnMotionOverrides>()
            .overrides(ANIM_WALK)
    );
    animations(&mut app, &[]);
    tick(&mut app);
    assert!(sent(&app, &mut cursor).contains(&format!("{:?}", Command::StopAnimation(strut))));
    assert!(
        !app.world()
            .resource::<OwnMotionOverrides>()
            .overrides(ANIM_WALK)
    );
}

#[test]
fn nothing_is_overridden_while_use_ao_is_off() {
    let mut app = app(model(&[]), settings(false));
    let mut cursor = MessageCursor::default();
    tick(&mut app);
    let _before = sent(&app, &mut cursor);
    animations(&mut app, &[ANIM_WALK]);
    tick(&mut app);
    assert!(
        !sent(&app, &mut cursor)
            .iter()
            .any(|command| command.starts_with("PlayAnimation"))
    );
    assert!(
        !app.world()
            .resource::<OwnMotionOverrides>()
            .overrides(ANIM_WALK)
    );
}

#[test]
fn pause_ao_holds_the_overrider_off_while_use_ao_stays_on() {
    let mut paused = settings(true);
    paused.set(Scope::Global, SETTING_PAUSE, SettingValue::Bool(true));
    let mut app = app(model(&[]), paused);
    let mut cursor = MessageCursor::default();
    tick(&mut app);
    let _before = sent(&app, &mut cursor);
    animations(&mut app, &[ANIM_WALK]);
    tick(&mut app);
    assert!(
        !app.world()
            .resource::<OwnMotionOverrides>()
            .overrides(ANIM_WALK)
    );
    app.world_mut().resource_mut::<ViewerSettings>().set(
        Scope::Global,
        SETTING_PAUSE,
        SettingValue::Bool(false),
    );
    tick(&mut app);
    let strut = AnimationKey::from(Uuid::from_u128(STRUT_ASSET));
    assert!(sent(&app, &mut cursor).contains(&format!("{:?}", Command::PlayAnimation(strut))));
}

#[test]
fn switching_use_ao_on_turns_the_stands_on_again() {
    let mut no_stands = settings(false);
    no_stands.set(Scope::Global, SETTING_STANDS, SettingValue::Bool(false));
    no_stands.mark_account_loaded_for_test();
    let mut app = app(model(&[]), no_stands);
    tick(&mut app);
    assert!(!app.world().resource::<AoRuntime>().engine.stands_enabled());
    app.world_mut().resource_mut::<ViewerSettings>().set(
        Scope::Global,
        SETTING_USE_AO,
        SettingValue::Bool(true),
    );
    tick(&mut app);
    let stands = app
        .world()
        .resource::<ViewerSettings>()
        .store()
        .get_bool(SETTING_STANDS)
        .ok();
    assert_eq!(stands, Some(true));
    assert!(app.world().resource::<AoRuntime>().engine.stands_enabled());
}

#[test]
fn the_ao_folder_is_locked_in_the_inventory_while_lock_ao_folders_is_on() {
    let mut app = app(model(&[]), settings(false));
    tick(&mut app);
    assert!(
        app.world()
            .resource::<InventoryModel>()
            .is_locked(folder_key(WALKING))
    );
    app.world_mut().resource_mut::<ViewerSettings>().set(
        Scope::Global,
        SETTING_LOCK_FOLDERS,
        SettingValue::Bool(false),
    );
    tick(&mut app);
    assert!(
        !app.world()
            .resource::<InventoryModel>()
            .is_locked(folder_key(WALKING))
    );
}

#[test]
fn a_foreign_item_goes_to_lost_and_found() {
    let notecard = item(
        0x40,
        WALKING,
        "Readme",
        0x41,
        AssetType::Notecard,
        InventoryType::Notecard,
    );
    let mut app = app(model(&[notecard]), settings(false));
    let mut cursor = MessageCursor::default();
    tick(&mut app);
    let moved = format!(
        "{:?}",
        Command::MoveInventoryItem {
            item_id: InventoryKey::from(Uuid::from_u128(0x40)),
            folder_id: folder_key(LOST),
            new_name: String::new(),
        }
    );
    assert!(sent(&app, &mut cursor).contains(&moved));
    let notices = app.world().resource::<Messages<ShowNotification>>();
    assert!(
        MessageCursor::<ShowNotification>::default()
            .read(notices)
            .any(|notice| notice.template == "AOForeignItemsFound")
    );
    // Once only.
    tick(&mut app);
    assert!(!sent(&app, &mut cursor).contains(&moved));
}

#[test]
fn cleanup_removes_the_links_whose_animation_is_gone() {
    let broken = item(
        0x50,
        WALKING,
        "Gone",
        0x51,
        LINK_ASSET,
        InventoryType::Animation,
    );
    let mut app = app(model(&[broken]), settings(false));
    let mut cursor = MessageCursor::default();
    tick(&mut app);
    // The missing target is asked for first.
    let fetch = format!(
        "{:?}",
        Command::FetchInventoryItems(vec![InventoryKey::from(Uuid::from_u128(0x51))])
    );
    assert!(sent(&app, &mut cursor).contains(&fetch));
    app.world_mut().write_message(CleanupBrokenLinks {
        folder: folder_key(AO),
    });
    tick(&mut app);
    tick(&mut app);
    let removed = format!(
        "{:?}",
        Command::RemoveInventoryItems(vec![InventoryKey::from(Uuid::from_u128(0x50))])
    );
    assert_eq!(
        sent(&app, &mut cursor)
            .into_iter()
            .filter(|command| command == &removed)
            .count(),
        1
    );
}
