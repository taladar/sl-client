//! The command line in an app: a gesture's chat steps said or run, the
//! commands' effects on the settings and the wire, and their reports.

use bevy::prelude::*;
use pretty_assertions::assert_eq;
use sl_client_bevy::{AgentKey, AvatarName, ChatChannel, ChatType, Command, SlCommand, Uuid};
use sl_settings::{Scope, SettingValue, SettingsStore};
use sl_viewer_gestures::GestureChatStep;
use sl_viewer_intents::{ClearNearbyChat, NearbyChatNotice};
use sl_viewer_settings::ViewerSettings;
use sl_viewer_settings::keys::hover_height::SETTING_HOVER_HEIGHT;
use sl_viewer_world_api::{AvatarState, SETTING_USE_AO, SetAoSitOverride};

use crate::parse::{Amount, AoCommand};
use crate::settings::{SETTING_ANNOUNCE_CHANNEL, SETTING_ANNOUNCE_TO_CHANNEL, SETTING_CMD_LINE};
use crate::{
    ChatCommand, ChatCommandsPlugin, CommandRng, RunChatCommand, SETTING_DRAW_DISTANCE,
    SETTING_MAX_BANDWIDTH, register_settings,
};

/// A boxed error so tests use `?`.
type TestError = Box<dyn core::error::Error>;

/// An app with the command line, its settings and the two settings it
/// writes that other crates register.
fn test_app() -> App {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    sl_viewer_ui_core::i18n::install_untranslated(&mut app);
    let mut settings = ViewerSettings::from_store_for_test(SettingsStore::new());
    register_settings(&mut settings);
    settings.register_in(
        &["test"],
        SETTING_DRAW_DISTANCE,
        SettingValue::F32(128.0),
        "setting-desc-RenderFarClip",
    );
    settings.register_in(
        &["test"],
        SETTING_MAX_BANDWIDTH,
        SettingValue::F32(500.0),
        "setting-desc-ThrottleBandwidthKbps",
    );
    settings.register_in(
        &["test"],
        SETTING_USE_AO,
        SettingValue::Bool(false),
        "setting-desc-UseAO",
    );
    settings.register_in(
        &["test"],
        SETTING_HOVER_HEIGHT,
        SettingValue::F32(0.0),
        "setting-desc-AvatarHoverOffsetZ",
    );
    settings.mark_account_loaded_for_test();
    app.insert_resource(settings)
        .insert_resource(CommandRng::seeded(7))
        .add_plugins(ChatCommandsPlugin);
    app
}

/// The protocol commands written since the last call.
fn drain_wire(app: &mut App) -> Vec<Command> {
    app.world_mut()
        .resource_mut::<Messages<SlCommand>>()
        .drain()
        .map(|SlCommand(command)| command)
        .collect()
}

/// The nearby transcript lines reported since the last call.
fn drain_reports(app: &mut App) -> Vec<String> {
    app.world_mut()
        .resource_mut::<Messages<NearbyChatNotice>>()
        .drain()
        .map(|notice| notice.body)
        .collect()
}

/// Run `command` and update once.
fn run(app: &mut App, command: ChatCommand) {
    app.world_mut().write_message(RunChatCommand { command });
    app.update();
}

/// A chat line as `(channel, type, message)`.
type Said = (i32, ChatType, String);

/// The chat lines among `wire`, and how many commands were something else.
fn said(wire: Vec<Command>) -> (Vec<Said>, usize) {
    let mut lines = Vec::new();
    let mut other = 0_usize;
    for command in wire {
        match command {
            Command::Chat {
                message,
                chat_type,
                channel: ChatChannel(channel),
            } => lines.push((channel, chat_type, message)),
            _other => other = other.saturating_add(1),
        }
    }
    (lines, other)
}

/// A normal chat line on `channel`.
fn chat(channel: i32, message: &str) -> Said {
    (channel, ChatType::Normal, message.to_owned())
}

/// A gesture's chat step is said on the channel its prefix names, `//`
/// repeating the last one; one that is a command runs instead.
#[test]
fn gesture_chat_steps_are_said_or_run() {
    let mut app = test_app();
    for text in ["/5 ping", "//pong", "hello", "calc 1+2", "  "] {
        app.world_mut().write_message(GestureChatStep {
            text: text.to_owned(),
        });
    }
    app.update();
    assert_eq!(
        said(drain_wire(&mut app)),
        (vec![chat(5, "ping"), chat(5, "pong"), chat(0, "hello")], 0)
    );
    assert_eq!(
        drain_reports(&mut app),
        vec!["cmd-line-calc-result".to_owned()]
    );
}

/// `cao on` / `off` switch `UseAO`, said only when it changes; `cao sit`
/// asks the overrider to switch its sit override.
#[test]
fn cao_switches_use_ao_and_the_sit_override() {
    let mut app = test_app();
    let use_ao = |app: &App| {
        app.world()
            .resource::<ViewerSettings>()
            .store()
            .get_bool(SETTING_USE_AO)
            .ok()
    };
    run(
        &mut app,
        ChatCommand::AnimationOverrider(Some(AoCommand::On)),
    );
    assert_eq!(use_ao(&app), Some(true));
    assert_eq!(
        drain_reports(&mut app),
        vec!["cmd-line-ao-enabled".to_owned()]
    );
    run(
        &mut app,
        ChatCommand::AnimationOverrider(Some(AoCommand::On)),
    );
    assert_eq!(drain_reports(&mut app), Vec::<String>::new());
    run(
        &mut app,
        ChatCommand::AnimationOverrider(Some(AoCommand::Off)),
    );
    assert_eq!(use_ao(&app), Some(false));
    assert_eq!(
        drain_reports(&mut app),
        vec!["cmd-line-ao-disabled".to_owned()]
    );
    run(
        &mut app,
        ChatCommand::AnimationOverrider(Some(AoCommand::Sits(Some(true)))),
    );
    run(&mut app, ChatCommand::AnimationOverrider(None));
    let sits: Vec<SetAoSitOverride> = app
        .world_mut()
        .resource_mut::<Messages<SetAoSitOverride>>()
        .drain()
        .collect();
    assert_eq!(sits, vec![SetAoSitOverride(Some(true))]);
    assert_eq!(drain_reports(&mut app), Vec::<String>::new());
}

/// With `FSCmdLine` off a command word is only words.
#[test]
fn a_switched_off_command_line_says_the_line() {
    let mut app = test_app();
    app.world_mut().resource_mut::<ViewerSettings>().set(
        Scope::Global,
        SETTING_CMD_LINE,
        SettingValue::Bool(false),
    );
    app.world_mut().write_message(GestureChatStep {
        text: "calc 1+2".to_owned(),
    });
    app.update();
    assert_eq!(said(drain_wire(&mut app)), (vec![chat(0, "calc 1+2")], 0));
    assert_eq!(drain_reports(&mut app), Vec::<String>::new());
}

/// `dd` sets the draw distance, absolutely or relative to the current one,
/// and says so; from a gesture it only says the stepping notice.
#[test]
fn draw_distance_is_set() -> Result<(), TestError> {
    let mut app = test_app();
    run(&mut app, ChatCommand::DrawDistance(Amount::Relative(64.0)));
    run(&mut app, ChatCommand::DrawDistance(Amount::Relative(-32.0)));
    let distance = app
        .world()
        .resource::<ViewerSettings>()
        .store()
        .get_f32(SETTING_DRAW_DISTANCE)?;
    assert!((distance - 160.0).abs() < 1e-3, "{distance}");
    run(&mut app, ChatCommand::DrawDistanceGesture);
    assert_eq!(
        drain_reports(&mut app),
        vec![
            "cmd-line-draw-distance-set".to_owned(),
            "cmd-line-draw-distance-set".to_owned(),
            "cmd-line-draw-distance-gesture-obsolete".to_owned(),
        ]
    );
    Ok(())
}

/// `bw` sets the maximum bandwidth.
#[test]
fn bandwidth_is_set() -> Result<(), TestError> {
    let mut app = test_app();
    run(&mut app, ChatCommand::Bandwidth(1500));
    let rate = app
        .world()
        .resource::<ViewerSettings>()
        .store()
        .get_f32(SETTING_MAX_BANDWIDTH)?;
    assert!((rate - 1500.0).abs() < 1e-3, "{rate}");
    assert_eq!(
        drain_reports(&mut app),
        vec!["cmd-line-bandwidth-set".to_owned()]
    );
    Ok(())
}

/// A report is also whispered on the announce channel when that is on.
#[test]
fn reports_are_announced_on_a_channel() {
    let mut app = test_app();
    {
        let mut settings = app.world_mut().resource_mut::<ViewerSettings>();
        settings.set(
            Scope::Global,
            SETTING_ANNOUNCE_TO_CHANNEL,
            SettingValue::Bool(true),
        );
        settings.set(
            Scope::Global,
            SETTING_ANNOUNCE_CHANNEL,
            SettingValue::I32(42),
        );
    }
    run(&mut app, ChatCommand::Calc("2*3".to_owned()));
    assert_eq!(
        said(drain_wire(&mut app)),
        (
            vec![(42, ChatType::Whisper, "cmd-line-calc-result".to_owned())],
            0
        )
    );
}

/// The hover commands write the per-avatar setting: a step from what is set, a
/// height kept within the 3 m either way, a change by an amount, and zero.
#[test]
fn hover_commands_set_the_hover_height() {
    let mut app = test_app();
    let mut heights = Vec::new();
    for command in [
        ChatCommand::HoverUp,
        ChatCommand::HoverUp,
        ChatCommand::HoverDown,
        ChatCommand::Hover(Some(Some(Amount::Absolute(5.0)))),
        ChatCommand::HoverReset,
        ChatCommand::Hover(Some(Some(Amount::Absolute(-5.0)))),
    ] {
        run(&mut app, command);
        heights.push(
            app.world()
                .resource::<ViewerSettings>()
                .store()
                .get_f32(SETTING_HOVER_HEIGHT)
                .unwrap_or(f32::NAN),
        );
    }
    let expected = [0.05, 0.1, 0.05, 3.0, 0.0, -3.0];
    assert_eq!(heights.len(), expected.len());
    for (got, want) in heights.iter().zip(expected) {
        assert!((got - want).abs() < 1e-6, "{heights:?}");
    }
    assert!(drain_wire(&mut app).is_empty());
}

/// Standing, going home, offering a teleport and clearing chat each send what
/// the reference sends.
#[test]
fn simple_commands_reach_the_wire() {
    let mut app = test_app();
    let friend = Uuid::from_u128(0x1234);
    run(&mut app, ChatCommand::StandUp);
    run(&mut app, ChatCommand::TeleportHome);
    run(&mut app, ChatCommand::OfferTeleport(Some(friend)));
    run(&mut app, ChatCommand::ClearChat);
    let wire = drain_wire(&mut app);
    assert_eq!(wire.len(), 3, "{wire:?}");
    assert!(matches!(wire.first(), Some(Command::Stand)), "{wire:?}");
    assert!(
        matches!(
            wire.get(1),
            Some(Command::TeleportViaLandmark { landmark: None })
        ),
        "{wire:?}"
    );
    assert!(
        matches!(
            wire.get(2),
            Some(Command::OfferTeleport { targets, .. })
                if targets == &vec![AgentKey::from(friend)]
        ),
        "{wire:?}"
    );
    assert_eq!(
        drain_reports(&mut app),
        vec![
            "cmd-line-standing-up".to_owned(),
            "cmd-line-teleport-offered".to_owned()
        ]
    );
    assert_eq!(
        app.world_mut()
            .resource_mut::<Messages<ClearNearbyChat>>()
            .drain()
            .count(),
        1
    );
}

/// `key2name` reports a cached name at once and asks for an unknown one,
/// reporting it once it resolves.
#[test]
fn key_to_name_waits_for_the_name() {
    let mut app = test_app();
    app.init_resource::<AvatarState>();
    let agent = AgentKey::from(Uuid::from_u128(0x77));
    run(&mut app, ChatCommand::KeyToName(Some(agent.uuid())));
    assert_eq!(drain_reports(&mut app), Vec::<String>::new());
    app.world_mut()
        .resource_mut::<AvatarState>()
        .set_name(&AvatarName {
            id: agent,
            first_name: "Resident".to_owned(),
            last_name: "Example".to_owned(),
        });
    app.update();
    assert_eq!(
        drain_reports(&mut app),
        vec!["cmd-line-key-to-name".to_owned()]
    );
    app.update();
    assert_eq!(drain_reports(&mut app), Vec::<String>::new());
}

/// `rolld` reports a line per die and the total.
#[test]
fn dice_are_rolled() {
    let mut app = test_app();
    run(
        &mut app,
        ChatCommand::RollDice(vec!["2".to_owned(), "6".to_owned()]),
    );
    assert_eq!(
        drain_reports(&mut app),
        vec![
            "cmd-line-dice-die".to_owned(),
            "cmd-line-dice-die".to_owned(),
            "cmd-line-dice-total".to_owned(),
        ]
    );
}
