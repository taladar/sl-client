//! The command line's settings, the reference's `FSCmdLine*` keys: the master
//! switch, the output channel echo, and one command word per command.

use sl_settings::SettingValue;
use sl_viewer_settings::ViewerSettings;

use crate::parse::CommandWords;

/// The settings section the command line's keys live in.
const CMD_LINE_SECTION: &[&str] = &["chat", "command_line"];

/// `FSCmdLine`: whether the chat bar is a command line at all.
pub const SETTING_CMD_LINE: &str = "FSCmdLine";

/// `FSCmdLineAnnounceToChannel`: whether a command's output is also said on
/// a script channel.
pub const SETTING_ANNOUNCE_TO_CHANNEL: &str = "FSCmdLineAnnounceToChannel";

/// `FSCmdLineAnnounceChannel`: the channel output is said on.
pub const SETTING_ANNOUNCE_CHANNEL: &str = "FSCmdLineAnnounceChannel";

/// `FSCmdLineMapToKeepPos`: whether `mapto` keeps the agent's position in
/// the new region rather than landing at its centre.
pub const SETTING_MAP_TO_KEEP_POS: &str = "FSCmdLineMapToKeepPos";

/// `FSCmdLinePlatformSize`: how wide `rezplat`'s platform is.
pub const SETTING_PLATFORM_SIZE: &str = "FSCmdLinePlatformSize";

/// `AvatarHoverOffsetStepSize` (per account in the reference): how far
/// `/zoffset_up` and `/zoffset_down` move the avatar's hover height, metres.
pub const SETTING_HOVER_STEP: &str = "AvatarHoverOffsetStepSize";

/// The command-word settings, with their reference defaults and their
/// description keys (written out, so the viewer's key check finds them), in
/// the reference preferences panel's order.
pub const WORD_SETTINGS: [(&str, &str, &str); 21] = [
    ("FSCmdLineCalc", "calc", "setting-desc-FSCmdLineCalc"),
    (
        "FSCmdLineDrawDistance",
        "dd",
        "setting-desc-FSCmdLineDrawDistance",
    ),
    (
        "FSCmdLineBandWidth",
        "bw",
        "setting-desc-FSCmdLineBandWidth",
    ),
    (
        "FSCmdLineCopyCam",
        "cpcampos",
        "setting-desc-FSCmdLineCopyCam",
    ),
    (
        "FSCmdLinePasteCam",
        "pstcampos",
        "setting-desc-FSCmdLinePasteCam",
    ),
    ("FSCmdLineAO", "cao", "setting-desc-FSCmdLineAO"),
    (
        "FSCmdLineClearChat",
        "clrchat",
        "setting-desc-FSCmdLineClearChat",
    ),
    ("FSCmdLineMedia", "/media", "setting-desc-FSCmdLineMedia"),
    ("FSCmdLineMusic", "/music", "setting-desc-FSCmdLineMusic"),
    (
        "FSCmdLineRezPlatform",
        "rezplat",
        "setting-desc-FSCmdLineRezPlatform",
    ),
    (
        "FSCmdLineKeyToName",
        "key2name",
        "setting-desc-FSCmdLineKeyToName",
    ),
    (
        "FSCmdLineRollDice",
        "rolld",
        "setting-desc-FSCmdLineRollDice",
    ),
    (
        "FSCmdLineTrackPos",
        "trkpos",
        "setting-desc-FSCmdLineTrackPos",
    ),
    ("FSCmdLinePos", "gtp", "setting-desc-FSCmdLinePos"),
    ("FSCmdLineGround", "flr", "setting-desc-FSCmdLineGround"),
    ("FSCmdLineHeight", "gth", "setting-desc-FSCmdLineHeight"),
    (
        "FSCmdTeleportToCam",
        "tp2cam",
        "setting-desc-FSCmdTeleportToCam",
    ),
    (
        "FSCmdLineOfferTp",
        "offertp",
        "setting-desc-FSCmdLineOfferTp",
    ),
    ("FSCmdLineTP2", "tp2", "setting-desc-FSCmdLineTP2"),
    (
        "FSCmdLineTeleportHome",
        "tph",
        "setting-desc-FSCmdLineTeleportHome",
    ),
    ("FSCmdLineMapTo", "mapto", "setting-desc-FSCmdLineMapTo"),
];

/// Declare the command line's settings (the viewer binary's `REGISTRARS`
/// calls it through the crate's `register_settings`).
pub(crate) fn register_command_line_settings(settings: &mut ViewerSettings) {
    settings.register_in(
        CMD_LINE_SECTION,
        SETTING_CMD_LINE,
        SettingValue::Bool(true),
        "setting-desc-FSCmdLine",
    );
    settings.register_in(
        CMD_LINE_SECTION,
        SETTING_ANNOUNCE_TO_CHANNEL,
        SettingValue::Bool(false),
        "setting-desc-FSCmdLineAnnounceToChannel",
    );
    settings.register_in(
        CMD_LINE_SECTION,
        SETTING_ANNOUNCE_CHANNEL,
        SettingValue::I32(362_395),
        "setting-desc-FSCmdLineAnnounceChannel",
    );
    settings.register_in(
        CMD_LINE_SECTION,
        SETTING_MAP_TO_KEEP_POS,
        SettingValue::Bool(false),
        "setting-desc-FSCmdLineMapToKeepPos",
    );
    settings.register_in(
        CMD_LINE_SECTION,
        SETTING_PLATFORM_SIZE,
        SettingValue::F32(30.0),
        "setting-desc-FSCmdLinePlatformSize",
    );
    settings.register_in(
        CMD_LINE_SECTION,
        SETTING_HOVER_STEP,
        SettingValue::F32(0.05),
        "setting-desc-AvatarHoverOffsetStepSize",
    );
    for (name, word, description) in WORD_SETTINGS {
        settings.register_in(
            CMD_LINE_SECTION,
            name,
            SettingValue::String(word.to_owned()),
            description,
        );
    }
}

/// Whether the chat bar is a command line (a missing store reads as the on
/// default).
#[must_use]
pub fn cmd_line_enabled(settings: Option<&ViewerSettings>) -> bool {
    settings.is_none_or(|settings| settings.store().get_bool(SETTING_CMD_LINE).unwrap_or(true))
}

/// The configured command words (the defaults for a missing store or key).
#[must_use]
pub fn command_words(settings: Option<&ViewerSettings>) -> CommandWords {
    let mut words = CommandWords::default();
    let Some(settings) = settings else {
        return words;
    };
    let store = settings.store();
    for (name, _default, _description) in WORD_SETTINGS {
        let Ok(value) = store.get_str(name) else {
            continue;
        };
        let slot = match name {
            "FSCmdLineCalc" => &mut words.calc,
            "FSCmdLineDrawDistance" => &mut words.draw_distance,
            "FSCmdLineBandWidth" => &mut words.bandwidth,
            "FSCmdLineCopyCam" => &mut words.copy_cam,
            "FSCmdLinePasteCam" => &mut words.paste_cam,
            "FSCmdLineAO" => &mut words.ao,
            "FSCmdLineClearChat" => &mut words.clear_chat,
            "FSCmdLineMedia" => &mut words.media,
            "FSCmdLineMusic" => &mut words.music,
            "FSCmdLineRezPlatform" => &mut words.rez_platform,
            "FSCmdLineKeyToName" => &mut words.key_to_name,
            "FSCmdLineRollDice" => &mut words.roll_dice,
            "FSCmdLineTrackPos" => &mut words.track_pos,
            "FSCmdLinePos" => &mut words.pos,
            "FSCmdLineGround" => &mut words.ground,
            "FSCmdLineHeight" => &mut words.height,
            "FSCmdTeleportToCam" => &mut words.teleport_to_cam,
            "FSCmdLineOfferTp" => &mut words.offer_tp,
            "FSCmdLineTP2" => &mut words.tp2,
            "FSCmdLineTeleportHome" => &mut words.teleport_home,
            "FSCmdLineMapTo" => &mut words.map_to,
            _unknown => continue,
        };
        value.clone_into(slot);
    }
    words
}
