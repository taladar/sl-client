//! The runtime in an app: the login's gestures loaded once the region says
//! how, a chat line's trigger played, the inventory's Play, the switch, and a
//! gesture that failed to load said.

use core::time::Duration;

use bevy::ecs::message::MessageCursor;
use bevy::prelude::*;
use pretty_assertions::assert_eq;
use sl_client_bevy::{
    AnimationKey, AnimationStepFlags, Asset, AssetKey, AssetType, CAP_VIEWER_ASSET, ChatChannel,
    ChatType, Command, GestureActivation, GestureAsset, GestureKey, GestureStep, InventoryKey,
    RegionCoordinates, RegionHandle, SlCommand, SlEvent, SlGrantedCapabilities, SlSessionEvent,
    TransferStatus, Uuid, Vector, WaitStepFlags,
};
use sl_settings::{Scope, SettingValue, SettingsStore};
use sl_viewer_intents::{ActivateGesturesOfOutfit, PlayGesture};
use sl_viewer_notifications::ShowNotification;
use sl_viewer_settings::ViewerSettings;
use sl_viewer_world_api::{
    AgentRegionPosition, GestureKeyBindings, GestureKeyInput, KeyChord, KeyMask,
};

use super::{
    ChatGestures, GestureSaved, GesturesPlugin, PreviewGesture, SETTING_GESTURES_ENABLED,
    register_settings, run_gestures, split_channel,
};
use crate::manager::GestureManager;

/// The gesture's item.
const ITEM: u128 = 0x1;
/// The gesture's asset.
const ASSET: u128 = 0x10;
/// The animation it starts.
const WAVE: u128 = 0xA;
/// The sound it plays.
const SOUND: u128 = 0x5;

/// The gesture's item key.
fn item() -> InventoryKey {
    InventoryKey::from(Uuid::from_u128(ITEM))
}

/// The gesture's asset key.
fn asset() -> AssetKey {
    AssetKey::from(Uuid::from_u128(ASSET))
}

/// The region the agent stands in.
fn region() -> RegionHandle {
    RegionHandle::from_global(256_000, 256_000)
}

/// The "/hey" gesture: wave, say on channel 5, play a sound.
fn hey_body() -> Vec<u8> {
    GestureAsset {
        key: GestureKey::NONE,
        mask: 0,
        trigger: "/hey".to_owned(),
        replacement: "Hey!".to_owned(),
        steps: vec![
            GestureStep::Animation {
                name: "wave".to_owned(),
                asset_id: Uuid::from_u128(WAVE),
                flags: AnimationStepFlags::START,
            },
            GestureStep::Chat {
                text: "/5 ping".to_owned(),
                flags: 0,
            },
            GestureStep::Sound {
                name: "hey".to_owned(),
                asset_id: Uuid::from_u128(SOUND),
                flags: 0,
            },
        ],
    }
    .to_bytes()
    .unwrap_or_default()
}

/// The line a test says through [`ChatGestures`], and what it said.
#[derive(Resource, Debug, Default)]
struct Chat {
    /// The line to say on the next update.
    line: Option<String>,
    /// What the gestures made of each line said.
    said: Vec<String>,
}

/// Say the [`Chat`] line through [`ChatGestures`].
fn say(mut chat: ResMut<Chat>, mut gestures: ChatGestures) {
    if let Some(line) = chat.line.take() {
        let revised = gestures.revise(&line);
        chat.said.push(revised);
    }
}

/// An app with the runtime, the agent standing in [`region`], and `settings`.
fn app(settings: ViewerSettings) -> App {
    let mut app = App::new();
    app.add_message::<SlEvent>()
        .add_message::<SlCommand>()
        .init_resource::<Time>()
        .init_resource::<Chat>()
        .insert_resource(settings)
        .insert_resource(AgentRegionPosition::at(
            region(),
            Vector {
                x: 10.0,
                y: 20.0,
                z: 30.0,
            },
        ))
        .add_plugins(GesturesPlugin)
        .add_systems(Update, say.before(run_gestures));
    app
}

/// Settings with the gesture switch registered and at its default.
fn settings() -> ViewerSettings {
    let mut settings = ViewerSettings::from_store_for_test(SettingsStore::new());
    register_settings(&mut settings);
    settings
}

/// Run one update a tenth of a second on.
fn tick(app: &mut App) {
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(100));
    app.update();
}

/// The commands written since `cursor` last read.
fn sent(app: &App, cursor: &mut MessageCursor<SlCommand>) -> Vec<Command> {
    let messages = app.world().resource::<Messages<SlCommand>>();
    cursor
        .read(messages)
        .map(|command| command.0.clone())
        .collect()
}

/// `commands` as they print, for comparing (a [`Command`] has no equality).
fn shown(commands: &[Command]) -> Vec<String> {
    commands
        .iter()
        .map(|command| format!("{command:?}"))
        .collect()
}

/// Write a session event.
fn event(app: &mut App, event: SlSessionEvent) {
    app.world_mut().write_message(SlEvent(event));
}

/// Log in with the gesture active, grant `ViewerAsset`, deliver its body.
fn logged_in_with_hey(app: &mut App, cursor: &mut MessageCursor<SlCommand>) {
    event(
        app,
        SlSessionEvent::ActiveGestures(vec![GestureActivation {
            item_id: item(),
            asset_id: asset().uuid(),
        }]),
    );
    app.insert_resource(SlGrantedCapabilities::from_names([CAP_VIEWER_ASSET]));
    tick(app);
    let _fetch = sent(app, cursor);
    event(
        app,
        SlSessionEvent::AssetReceived(Box::new(Asset {
            id: asset().uuid(),
            asset_type: AssetType::Gesture,
            data: hey_body(),
        })),
    );
    tick(app);
}

/// The login's gesture is fetched over `ViewerAsset` once the region grants
/// it, and not before.
#[test]
fn a_login_gesture_is_fetched_once_the_capability_is_known() {
    let mut app = app(settings());
    let mut cursor = MessageCursor::default();
    event(
        &mut app,
        SlSessionEvent::ActiveGestures(vec![GestureActivation {
            item_id: item(),
            asset_id: asset().uuid(),
        }]),
    );
    tick(&mut app);
    assert_eq!(shown(&sent(&app, &mut cursor)), Vec::<String>::new());
    app.insert_resource(SlGrantedCapabilities::from_names([CAP_VIEWER_ASSET]));
    tick(&mut app);
    tick(&mut app);
    assert_eq!(
        shown(&sent(&app, &mut cursor)),
        shown(&[Command::FetchAsset {
            asset_id: asset(),
            asset_type: AssetType::Gesture,
            byte_range: None,
        }])
    );
}

/// A region that refuses `ViewerAsset` has the gesture read through its item.
#[test]
fn a_refused_capability_reads_the_gesture_through_its_item() {
    let mut app = app(settings());
    let mut cursor = MessageCursor::default();
    app.insert_resource(SlGrantedCapabilities::from_names(Vec::<String>::new()));
    app.world_mut()
        .write_message(SlCommand(Command::ActivateGestures {
            gestures: vec![GestureActivation {
                item_id: item(),
                asset_id: asset().uuid(),
            }],
        }));
    tick(&mut app);
    tick(&mut app);
    let fetches: Vec<Command> = sent(&app, &mut cursor)
        .into_iter()
        .filter(|command| !matches!(command, Command::ActivateGestures { .. }))
        .collect();
    assert_eq!(
        shown(&fetches),
        shown(&[Command::FetchInventoryItemAsset {
            item_id: item(),
            asset_id: asset(),
            asset_type: AssetType::Gesture,
        }])
    );
}

/// A chat line's trigger plays the gesture, and the line is said revised.
#[test]
fn a_chat_trigger_plays_the_gesture_and_revises_the_line() {
    let mut app = app(settings());
    let mut cursor = MessageCursor::default();
    logged_in_with_hey(&mut app, &mut cursor);
    app.world_mut().resource_mut::<Chat>().line = Some("/HEY  everyone".to_owned());
    tick(&mut app);
    assert_eq!(
        app.world().resource::<Chat>().said,
        vec!["Hey! everyone".to_owned()]
    );
    assert_eq!(
        shown(&sent(&app, &mut cursor)),
        shown(&[
            Command::PlayAnimation(AnimationKey::from(Uuid::from_u128(WAVE))),
            Command::Chat {
                message: "ping".to_owned(),
                chat_type: ChatType::Normal,
                channel: ChatChannel(5),
            },
            Command::TriggerSound {
                sound: AssetKey::from(Uuid::from_u128(SOUND)),
                gain: 1.0,
                region_handle: region(),
                position: RegionCoordinates::new(10.0, 20.0, 30.0),
            },
        ])
    );
}

/// A line without a trigger is said as it was typed.
#[test]
fn a_line_without_trigger_is_left_alone() {
    let mut app = app(settings());
    let mut cursor = MessageCursor::default();
    logged_in_with_hey(&mut app, &mut cursor);
    app.world_mut().resource_mut::<Chat>().line = Some("hey  there".to_owned());
    tick(&mut app);
    assert_eq!(
        app.world().resource::<Chat>().said,
        vec!["hey  there".to_owned()]
    );
    assert_eq!(shown(&sent(&app, &mut cursor)), Vec::<String>::new());
}

/// With gestures switched off a trigger neither fires nor is revised.
#[test]
fn switched_off_gestures_fire_nothing() {
    let mut off = settings();
    off.set(
        Scope::Global,
        SETTING_GESTURES_ENABLED,
        SettingValue::Bool(false),
    );
    let mut app = app(off);
    let mut cursor = MessageCursor::default();
    logged_in_with_hey(&mut app, &mut cursor);
    app.world_mut().resource_mut::<Chat>().line = Some("/hey".to_owned());
    tick(&mut app);
    assert_eq!(app.world().resource::<Chat>().said, vec!["/hey".to_owned()]);
    assert_eq!(shown(&sent(&app, &mut cursor)), Vec::<String>::new());
}

/// The inventory's Play plays an inactive gesture once loaded, and a second
/// Play stops what it started.
#[test]
fn the_inventory_play_toggles_the_gesture() {
    let mut app = app(settings());
    let mut cursor = MessageCursor::default();
    app.insert_resource(SlGrantedCapabilities::from_names([CAP_VIEWER_ASSET]));
    app.world_mut().write_message(PlayGesture {
        item_id: item(),
        asset_id: asset(),
    });
    tick(&mut app);
    tick(&mut app);
    assert_eq!(
        shown(&sent(&app, &mut cursor)),
        shown(&[Command::FetchAsset {
            asset_id: asset(),
            asset_type: AssetType::Gesture,
            byte_range: None,
        }])
    );
    event(
        &mut app,
        SlSessionEvent::AssetReceived(Box::new(Asset {
            id: asset().uuid(),
            asset_type: AssetType::Gesture,
            data: hey_body(),
        })),
    );
    tick(&mut app);
    let started = shown(&sent(&app, &mut cursor));
    assert_eq!(
        started.first(),
        shown(&[Command::PlayAnimation(AnimationKey::from(Uuid::from_u128(
            WAVE
        )))])
        .first()
    );
    app.world_mut().write_message(PlayGesture {
        item_id: item(),
        asset_id: asset(),
    });
    tick(&mut app);
    assert_eq!(
        shown(&sent(&app, &mut cursor)),
        shown(&[Command::StopAnimation(AnimationKey::from(Uuid::from_u128(
            WAVE
        )))])
    );
}

/// Deactivating a playing gesture stops its animation.
#[test]
fn deactivating_stops_the_gesture() {
    let mut app = app(settings());
    let mut cursor = MessageCursor::default();
    logged_in_with_hey(&mut app, &mut cursor);
    app.world_mut().resource_mut::<Chat>().line = Some("/hey".to_owned());
    tick(&mut app);
    let _played = sent(&app, &mut cursor);
    app.world_mut()
        .write_message(SlCommand(Command::DeactivateGestures {
            item_ids: vec![item()],
        }));
    tick(&mut app);
    let stops: Vec<Command> = sent(&app, &mut cursor)
        .into_iter()
        .filter(|command| matches!(command, Command::StopAnimation(_)))
        .collect();
    assert_eq!(
        shown(&stops),
        shown(&[Command::StopAnimation(AnimationKey::from(Uuid::from_u128(
            WAVE
        )))])
    );
}

/// A gesture the grid has no asset for is said missing, by its name or id.
#[test]
fn a_missing_gesture_is_said() {
    let mut app = app(settings());
    let mut cursor = MessageCursor::default();
    let mut notices = MessageCursor::<ShowNotification>::default();
    app.insert_resource(SlGrantedCapabilities::from_names([CAP_VIEWER_ASSET]));
    event(
        &mut app,
        SlSessionEvent::ActiveGestures(vec![GestureActivation {
            item_id: item(),
            asset_id: asset().uuid(),
        }]),
    );
    tick(&mut app);
    let _fetch = sent(&app, &mut cursor);
    event(
        &mut app,
        SlSessionEvent::AssetTransferFailed {
            asset_id: asset().uuid(),
            asset_type: AssetType::Gesture,
            status: TransferStatus::UnknownSource,
        },
    );
    tick(&mut app);
    let messages = app.world().resource::<Messages<ShowNotification>>();
    let raised: Vec<(&str, Vec<(String, String)>)> = notices
        .read(messages)
        .map(|notice| (notice.template, notice.args.pairs().to_vec()))
        .collect();
    assert_eq!(
        raised,
        vec![(
            "GestureMissing",
            vec![("NAME".to_owned(), Uuid::from_u128(ITEM).to_string())]
        )]
    );
}

/// The "hold" gesture, bound to `Ctrl+F5`: wave until the key is let go.
fn hold_body() -> Vec<u8> {
    GestureAsset {
        key: GestureKey(0xA5),
        mask: KeyMask::CONTROL.bits(),
        trigger: String::new(),
        replacement: String::new(),
        steps: vec![
            GestureStep::Animation {
                name: "wave".to_owned(),
                asset_id: Uuid::from_u128(WAVE),
                flags: AnimationStepFlags::START,
            },
            GestureStep::Wait {
                seconds: 0.0,
                flags: WaitStepFlags::KEY_RELEASE,
            },
            GestureStep::Animation {
                name: "wave".to_owned(),
                asset_id: Uuid::from_u128(WAVE),
                flags: AnimationStepFlags::STOP,
            },
        ],
    }
    .to_bytes()
    .unwrap_or_default()
}

/// Log in with the "hold" gesture active and loaded.
fn logged_in_with_hold(app: &mut App, cursor: &mut MessageCursor<SlCommand>) {
    event(
        app,
        SlSessionEvent::ActiveGestures(vec![GestureActivation {
            item_id: item(),
            asset_id: asset().uuid(),
        }]),
    );
    app.insert_resource(SlGrantedCapabilities::from_names([CAP_VIEWER_ASSET]));
    tick(app);
    event(
        app,
        SlSessionEvent::AssetReceived(Box::new(Asset {
            id: asset().uuid(),
            asset_type: AssetType::Gesture,
            data: hold_body(),
        })),
    );
    tick(app);
    let _fetch = sent(app, cursor);
}

/// `Ctrl+F5`.
const CTRL_F5: KeyChord = KeyChord {
    key: KeyCode::F5,
    mask: KeyMask::CONTROL,
};

/// The loaded gesture's chord is published, its press plays the gesture, and
/// the release of its key lets it go on past its wait.
#[test]
fn a_gesture_key_plays_until_let_go() {
    let mut app = app(settings());
    let mut cursor = MessageCursor::default();
    logged_in_with_hold(&mut app, &mut cursor);
    assert_eq!(
        *app.world().resource::<GestureKeyBindings>(),
        GestureKeyBindings::new([CTRL_F5])
    );
    app.world_mut().write_message(GestureKeyInput {
        chord: CTRL_F5,
        pressed: true,
    });
    tick(&mut app);
    tick(&mut app);
    let wave = AnimationKey::from(Uuid::from_u128(WAVE));
    assert_eq!(
        shown(&sent(&app, &mut cursor)),
        shown(&[Command::PlayAnimation(wave)])
    );
    app.world_mut().write_message(GestureKeyInput {
        chord: CTRL_F5,
        pressed: false,
    });
    tick(&mut app);
    assert_eq!(
        shown(&sent(&app, &mut cursor)),
        shown(&[Command::StopAnimation(wave)])
    );
}

/// With gestures switched off no key is a gesture's.
#[test]
fn switched_off_gestures_bind_no_key() {
    let mut app = app(settings());
    let mut cursor = MessageCursor::default();
    logged_in_with_hold(&mut app, &mut cursor);
    app.world_mut().resource_mut::<ViewerSettings>().set(
        Scope::Global,
        SETTING_GESTURES_ENABLED,
        SettingValue::Bool(false),
    );
    tick(&mut app);
    assert!(app.world().resource::<GestureKeyBindings>().is_empty());
    app.world_mut().write_message(GestureKeyInput {
        chord: CTRL_F5,
        pressed: true,
    });
    tick(&mut app);
    assert_eq!(shown(&sent(&app, &mut cursor)), Vec::<String>::new());
}

/// An outfit's gesture with the logged-in gesture's trigger is activated in
/// one message and, once loaded, turns the other off and names it.
#[test]
fn an_outfit_gesture_turns_off_a_similar_one() {
    let mut app = app(settings());
    let mut cursor = MessageCursor::default();
    let mut notices = MessageCursor::<ShowNotification>::default();
    logged_in_with_hey(&mut app, &mut cursor);
    let _played = sent(&app, &mut cursor);
    let (outfit_item, outfit_asset) = (
        InventoryKey::from(Uuid::from_u128(0x2)),
        AssetKey::from(Uuid::from_u128(0x20)),
    );
    app.world_mut().write_message(ActivateGesturesOfOutfit {
        gestures: vec![(item(), asset()), (outfit_item, outfit_asset)],
    });
    tick(&mut app);
    assert_eq!(
        shown(&sent(&app, &mut cursor)),
        shown(&[
            Command::ActivateGestures {
                gestures: vec![GestureActivation {
                    item_id: outfit_item,
                    asset_id: outfit_asset.uuid(),
                }],
            },
            Command::FetchAsset {
                asset_id: outfit_asset,
                asset_type: AssetType::Gesture,
                byte_range: None,
            },
        ])
    );
    event(
        &mut app,
        SlSessionEvent::AssetReceived(Box::new(Asset {
            id: outfit_asset.uuid(),
            asset_type: AssetType::Gesture,
            data: hey_body(),
        })),
    );
    tick(&mut app);
    assert_eq!(
        shown(&sent(&app, &mut cursor)),
        shown(&[Command::DeactivateGestures {
            item_ids: vec![item()],
        }])
    );
    let messages = app.world().resource::<Messages<ShowNotification>>();
    let raised: Vec<(&str, Vec<(String, String)>)> = notices
        .read(messages)
        .map(|notice| (notice.template, notice.args.pairs().to_vec()))
        .collect();
    assert_eq!(
        raised,
        vec![(
            "DeactivatedGesturesTrigger",
            vec![("NAMES".to_owned(), format!("{}\n", Uuid::from_u128(ITEM)))]
        )]
    );
    assert!(!app.world().resource::<GestureManager>().is_active(item()));
}

/// An editor's preview plays the unsaved gesture and stops on request; a
/// saved gesture's new body is played from then on.
#[test]
fn a_preview_plays_and_a_save_replaces() {
    let mut app = app(settings());
    let mut cursor = MessageCursor::default();
    logged_in_with_hey(&mut app, &mut cursor);
    let _sent = sent(&app, &mut cursor);
    // A preview is not fired by a key, so it waits on time: a key-release
    // wait would be passed over and the gesture end at once.
    let gesture = GestureAsset {
        key: GestureKey(0xA5),
        mask: 0,
        trigger: String::new(),
        replacement: String::new(),
        steps: vec![
            GestureStep::Animation {
                name: "wave".to_owned(),
                asset_id: Uuid::from_u128(WAVE),
                flags: AnimationStepFlags::START,
            },
            GestureStep::Wait {
                seconds: 30.0,
                flags: WaitStepFlags::TIME,
            },
        ],
    };
    let editor = InventoryKey::from(Uuid::from_u128(0x7));
    app.world_mut().write_message(PreviewGesture {
        item_id: editor,
        gesture: Some(gesture.clone()),
    });
    tick(&mut app);
    assert!(
        app.world()
            .resource::<GestureManager>()
            .is_previewing(editor)
    );
    assert_eq!(
        shown(&sent(&app, &mut cursor)),
        shown(&[Command::PlayAnimation(AnimationKey::from(Uuid::from_u128(
            WAVE
        )))])
    );
    app.world_mut().write_message(PreviewGesture {
        item_id: editor,
        gesture: None,
    });
    tick(&mut app);
    assert!(
        !app.world()
            .resource::<GestureManager>()
            .is_previewing(editor)
    );
    assert_eq!(
        shown(&sent(&app, &mut cursor)),
        shown(&[Command::StopAnimation(AnimationKey::from(Uuid::from_u128(
            WAVE
        )))])
    );
    app.world_mut().write_message(GestureSaved {
        item_id: item(),
        asset_id: AssetKey::from(Uuid::from_u128(0x11)),
        gesture,
    });
    tick(&mut app);
    assert_eq!(
        app.world()
            .resource::<GestureManager>()
            .gesture(item())
            .map(|saved| saved.key),
        Some(GestureKey(0xA5))
    );
}

/// A chat step's leading `/<number>` names its channel.
#[test]
fn a_chat_step_names_its_channel() {
    assert_eq!(split_channel("/5 ping"), (ChatChannel(5), "ping"));
    assert_eq!(split_channel("/33foo"), (ChatChannel(33), "foo"));
    assert_eq!(split_channel("/-7 neg"), (ChatChannel(-7), "neg"));
    assert_eq!(split_channel("/me waves"), (ChatChannel(0), "/me waves"));
    assert_eq!(split_channel("hello"), (ChatChannel(0), "hello"));
    assert_eq!(split_channel("/"), (ChatChannel(0), "/"));
}
