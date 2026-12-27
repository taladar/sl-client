//! The Preferences **chat / IM + privacy** tab
//! (`viewer-preferences-chat-privacy-tab`).
//!
//! The chat-and-privacy tab of the preferences floater
//! ([`crate::preferences`]): the chat **display** options (overlay font size,
//! nearby-toast lifetime, overlay line cap), the chat / IM **disk-logging**
//! options (which chat kinds are written, the transcript timestamp and
//! filename format, the `conversation.log` index), the **automatic replies**
//! (moved here from the general tab — the reference keeps them under Privacy ▸
//! Autoresponse), and the **privacy** controls (online-status visibility and
//! IM-to-email forwarding, the server-stored `UserInfo` pair).
//!
//! Per-control notes:
//!
//! - The **display** options are applied live by `crate::chat` (the overlay)
//!   and `crate::conversations` (the transcript font).
//! - The **logging** options feed `chat_log_config_from_settings`; the
//!   rebuilt [`ChatLogConfig`] is pushed to the runtime's chat logger via
//!   [`Command::SetChatLogConfig`] — once when the account scope loads at
//!   login (`push_chat_log_config_at_login`), on every OK press that changed
//!   it (`apply_chat_privacy`), and whenever the RLV master switch is flipped
//!   from the RLVa menu (`push_chat_log_config_on_rlv_toggle`) — a viewer that
//!   obeys a worn object's `@`-commands does not write them to the transcript.
//!   Until the login push lands the runtime logs under the all-types-on default
//!   it was built with (a benign few-frame window). The log *path* stays with
//!   the network & cache tab; the 12/24-hour clock style has no reference
//!   setting and stays 24-hour.
//! - The **automatic replies** are account-scoped texts *consumed* by the
//!   do-not-disturb / away mode machinery in `sl-viewer-people`'s `presence`
//!   (whose keys are [`crate::presence`]); the keys keep their original names,
//!   so nothing persisted changed by the move here.
//! - The **automatic rejection** section is the settings half of the standing
//!   auto-reject modes in `sl-viewer-people`'s `auto_reject` (whose keys are
//!   [`crate::auto_reject`]): the three mode toggles (also on
//!   Comm ▸ Online Status, where the reference keeps them), their canned
//!   replies, the two friends exemptions, and the two narrower suppressions
//!   (already-joined group invitations, ad-hoc conferences). The autoresponse
//!   item sits with the replies it is sent alongside, as its item id — an item's
//!   own context menu is what sets it.
//! - The **privacy** pair is server state, not a local setting: the values
//!   live on the grid (`UserInfo` capability, legacy `UserInfoRequest` /
//!   `UpdateUserInfo` UDP on OpenSim), so both are **transient** settings —
//!   seeded from the grid's reply (`seed_user_info`, requested each time
//!   the floater opens) and written back on OK only when they differ from the
//!   last grid-confirmed state. The IM-to-email toggle is meaningful on
//!   OpenSim; Second Life manages the forwarding preference on the account
//!   website and ignores the field.
//! - The **script errors** section routes `DEBUG_CHANNEL` lines (window,
//!   nearby chat or nowhere), lets other residents' objects' lines through,
//!   sends `llOwnerSay` to the window and empties it on close; the keys are
//!   [`crate::world_api`]'s, read by `sl-viewer-notices`' `script_errors` and
//!   by every surface that shows nearby chat.
//! - Script-permission prompt suppression lives in the **alerts** tab's
//!   notification table (`ScriptPerm`), not here. Chat *colours* are the
//!   colors & skins tab's task; keyword alerts, chat bubbles, per-line
//!   display timestamps and look-at privacy are their own roadmap tasks.
//!
//! Reference (Firestorm, read-only): `panel_preferences_chat.xml`,
//! `panel_preferences_privacy.xml`, `llfloaterpreference.cpp`
//! (`setPersonalInfo`), `llagent.cpp` (`sendAgentUpdateUserInfo`).

use std::collections::BTreeSet;

use bevy::prelude::*;
use bevy::ui_widgets::{SliderRange, SliderStep};
use sl_client_bevy::{
    ChatLogConfig, Command, DirectoryVisibility, LoggedChatType, SlCommand, SlEvent,
    SlSessionEvent, TimestampFormat,
};
use sl_settings::{Scope, SettingValue};

use crate::preferences::{
    PreferencesApplied, PreferencesUi, spawn_pref_checkbox, spawn_pref_combo, spawn_pref_section,
    spawn_pref_slider, spawn_pref_spinner, spawn_pref_text,
};
use crate::settings::ViewerSettings;
use crate::settings_binding::SettingBinding;
use crate::ui::UiPanelShown;
use crate::ui_spinner::SpinStep;
use crate::ui_text_input::TextInputKind;
use crate::world_api::{
    SETTING_AUTORESPOND_NON_FRIENDS_RESPONSE, SETTING_AUTORESPOND_RESPONSE, SETTING_BUSY_RESPONSE,
    SETTING_CHAT_FONT_SIZE, SETTING_CHAT_MAX_LINES, SETTING_NEARBY_TOAST_LIFETIME,
};

/// The stable id of this tab in `crate::preferences::PREF_TABS`.
pub(crate) const TAB_ID: &str = "chat";

/// The settings section the chat tab's keys live in.
const CHAT_SECTION: &[&str] = &["chat"];

/// Whether nearby chat is written to the per-avatar transcript directory (the
/// reference `LogNearbyChat`). Account-scoped, like every logging key here.
pub(crate) const SETTING_LOG_NEARBY_CHAT: &str = "LogNearbyChat";

/// Whether IMs, group chat and conference chat are written to per-conversation
/// transcripts (the reference `KeepConversationLogTranscripts` level, folded
/// to a single toggle over the session kinds).
pub(crate) const SETTING_LOG_INSTANT_MESSAGES: &str = "LogInstantMessages";

/// Whether transcript filenames use the legacy resident-name scheme (the
/// reference `UseLegacyIMLogNames`).
pub(crate) const SETTING_LOG_LEGACY_NAMES: &str = "UseLegacyIMLogNames";

/// Whether transcript filenames carry a date suffix (the reference
/// `LogFileNamewithDate`).
pub(crate) const SETTING_LOG_FILENAME_DATE: &str = "LogFileNameWithDate";

/// Whether logged lines carry a timestamp prefix at all (the reference
/// `LogTimestamp`).
pub(crate) const SETTING_LOG_TIMESTAMP: &str = "LogTimestamp";

/// Whether a logged timestamp includes the date (the reference
/// `LogTimestampDate`).
pub(crate) const SETTING_LOG_TIMESTAMP_DATE: &str = "LogTimestampDate";

/// Whether a logged timestamp includes seconds (the reference
/// `FSSecondsinChatTimestamps`; this project defaults it **on**).
pub(crate) const SETTING_LOG_TIMESTAMP_SECONDS: &str = "LogTimestampSeconds";

/// Whether the `conversation.log` index of conversations is kept (the
/// reference `KeepConversationLogTranscripts` ≥ "log" level).
pub(crate) const SETTING_CONVERSATION_LOG: &str = "KeepConversationLog";

/// Days a `conversation.log` entry survives without activity before the
/// load-time purge drops it (the Firestorm `FSConversationLogLifetime`).
pub(crate) const SETTING_CONVERSATION_LOG_RETENTION: &str = "ConversationLogRetentionDays";

/// Transient: whether the account's online status is hidden from the people
/// directory ("only friends and groups know I'm online"). Server state — the
/// grid's `UserInfo` `directory_visibility` — never persisted locally.
pub(crate) const SETTING_ONLINE_STATUS_HIDDEN: &str = "OnlineStatusHidden";

/// Transient: whether offline IMs are forwarded to the account email. Server
/// state (`UserInfo` `im_via_email`, meaningful on OpenSim), never persisted
/// locally.
pub(crate) const SETTING_IM_VIA_EMAIL: &str = "ImViaEmail";

/// The default Do Not Disturb auto-reply (the reference
/// `DoNotDisturbModeResponseDefault`).
const BUSY_RESPONSE_DEFAULT: &str = "This resident has turned on 'Do Not Disturb' mode and will \
                                     see your message later.";

/// The default autorespond auto-reply (the reference `AutoResponseModeDefault`,
/// without its `[APP_NAME]` interpolation).
const AUTORESPOND_RESPONSE_DEFAULT: &str = "The Resident you messaged has 'autorespond mode' enabled, which means they have requested \
     not to be disturbed. Your message will still be shown in their IM panel for later viewing.";

/// The multiline reply fields' visible height, in text lines.
const REPLY_FIELD_LINES: f32 = 3.0;

/// Register the chat tab's settings. The display and logging keys are
/// persisted (`[chat]` section; the logging keys bind at account scope); the
/// two `UserInfo` mirrors are transient — server state must never be written
/// to disk as if it were ours.
pub fn register_settings(settings: &mut ViewerSettings) {
    settings.register_in(
        CHAT_SECTION,
        SETTING_CHAT_FONT_SIZE,
        SettingValue::U32(1),
        "setting-desc-ChatFontSize",
    );
    settings.register_in(
        CHAT_SECTION,
        SETTING_NEARBY_TOAST_LIFETIME,
        SettingValue::U32(23),
        "setting-desc-NearbyChatToastLifetime",
    );
    settings.register_in(
        CHAT_SECTION,
        SETTING_CHAT_MAX_LINES,
        SettingValue::U32(12),
        "setting-desc-ChatOverlayMaxLines",
    );
    settings.register_in(
        CHAT_SECTION,
        SETTING_LOG_NEARBY_CHAT,
        SettingValue::Bool(true),
        "setting-desc-LogNearbyChat",
    );
    settings.register_in(
        CHAT_SECTION,
        SETTING_LOG_INSTANT_MESSAGES,
        SettingValue::Bool(true),
        "setting-desc-LogInstantMessages",
    );
    settings.register_in(
        CHAT_SECTION,
        SETTING_LOG_LEGACY_NAMES,
        SettingValue::Bool(false),
        "setting-desc-UseLegacyIMLogNames",
    );
    settings.register_in(
        CHAT_SECTION,
        SETTING_LOG_FILENAME_DATE,
        SettingValue::Bool(false),
        "setting-desc-LogFileNameWithDate",
    );
    settings.register_in(
        CHAT_SECTION,
        SETTING_LOG_TIMESTAMP,
        SettingValue::Bool(true),
        "setting-desc-LogTimestamp",
    );
    settings.register_in(
        CHAT_SECTION,
        SETTING_LOG_TIMESTAMP_DATE,
        SettingValue::Bool(true),
        "setting-desc-LogTimestampDate",
    );
    settings.register_in(
        CHAT_SECTION,
        SETTING_LOG_TIMESTAMP_SECONDS,
        SettingValue::Bool(true),
        "setting-desc-LogTimestampSeconds",
    );
    settings.register_in(
        CHAT_SECTION,
        SETTING_CONVERSATION_LOG,
        SettingValue::Bool(false),
        "setting-desc-KeepConversationLog",
    );
    settings.register_in(
        CHAT_SECTION,
        SETTING_CONVERSATION_LOG_RETENTION,
        SettingValue::U32(30),
        "setting-desc-ConversationLogRetentionDays",
    );
    settings.register_in(
        CHAT_SECTION,
        crate::world_api::SETTING_SCRIPT_ERRORS_SHOW_IN,
        SettingValue::String("window".to_owned()),
        "setting-desc-ScriptErrorsShowIn",
    );
    for (name, description_key) in [
        (
            crate::world_api::SETTING_SCRIPT_ERRORS_FROM_OTHERS,
            "setting-desc-ScriptErrorsFromOthers",
        ),
        (
            crate::world_api::SETTING_SCRIPT_ERRORS_OWNER_SAY,
            "setting-desc-ScriptErrorsOwnerSay",
        ),
        (
            crate::world_api::SETTING_SCRIPT_ERRORS_CLEAR_ON_CLOSE,
            "setting-desc-ScriptErrorsClearOnClose",
        ),
    ] {
        settings.register_in(
            CHAT_SECTION,
            name,
            SettingValue::Bool(false),
            description_key,
        );
    }
    settings.register_transient(
        SETTING_ONLINE_STATUS_HIDDEN,
        SettingValue::Bool(false),
        "setting-desc-OnlineStatusHidden",
    );
    settings.register_transient(
        SETTING_IM_VIA_EMAIL,
        SettingValue::Bool(false),
        "setting-desc-ImViaEmail",
    );
    settings.register_in(
        CHAT_SECTION,
        SETTING_BUSY_RESPONSE,
        SettingValue::String(BUSY_RESPONSE_DEFAULT.to_owned()),
        "setting-desc-BusyResponse",
    );
    settings.register_in(
        CHAT_SECTION,
        SETTING_AUTORESPOND_RESPONSE,
        SettingValue::String(AUTORESPOND_RESPONSE_DEFAULT.to_owned()),
        "setting-desc-AutorespondResponse",
    );
    settings.register_in(
        CHAT_SECTION,
        SETTING_AUTORESPOND_NON_FRIENDS_RESPONSE,
        SettingValue::String(AUTORESPOND_RESPONSE_DEFAULT.to_owned()),
        "setting-desc-AutorespondNonFriendsResponse",
    );
}

/// Build the chat tab's content into its panel (the
/// `crate::preferences::PREF_TABS` `build` hook).
pub(crate) fn build_chat_tab(commands: &mut Commands, panel: Entity, font_size: f32) {
    spawn_pref_section(
        commands,
        panel,
        "preferences-section-chat-display",
        font_size,
    );
    spawn_pref_combo(
        commands,
        panel,
        "preferences-row-chat-font-size",
        SettingBinding::global(SETTING_CHAT_FONT_SIZE),
        &[
            ("preferences-chat-font-small", SettingValue::U32(0)),
            ("preferences-chat-font-medium", SettingValue::U32(1)),
            ("preferences-chat-font-large", SettingValue::U32(2)),
        ],
        font_size,
    );
    spawn_pref_slider(
        commands,
        panel,
        "preferences-row-nearby-toast-lifetime",
        SettingBinding::global(SETTING_NEARBY_TOAST_LIFETIME),
        SliderRange::new(3.0, 60.0),
        SliderStep(1.0),
        font_size,
    );
    // The reference's `max_chat_count` spinner: a line a step, up to fifty
    // (floored at one, the overlay's own floor).
    spawn_pref_spinner(
        commands,
        panel,
        "preferences-row-chat-max-lines",
        SettingBinding::global(SETTING_CHAT_MAX_LINES),
        TextInputKind::NonNegativeInteger,
        SpinStep::new(1.0, 1.0, 50.0, 0),
        font_size,
    );

    // How an incoming message asks for attention (`viewer-announce-incoming-im`):
    // the reference keeps these four on its chat panel's Notifications tab.
    spawn_pref_section(
        commands,
        panel,
        "preferences-section-im-attention",
        font_size,
    );
    for (label_key, setting) in [
        (
            "preferences-row-announce-incoming-im",
            crate::incoming_im::SETTING_ANNOUNCE_INCOMING_IM,
        ),
        (
            "preferences-row-flash-on-friend-status",
            crate::incoming_im::SETTING_FLASH_ON_FRIEND_STATUS,
        ),
        (
            "preferences-row-notify-nearby-chat-flash",
            crate::incoming_im::SETTING_NOTIFY_NEARBY_CHAT_FLASH,
        ),
        (
            "preferences-row-notify-im-flash",
            crate::incoming_im::SETTING_NOTIFY_IM_FLASH,
        ),
        (
            "preferences-row-show-message-count-in-window-title",
            crate::incoming_im::SETTING_SHOW_MESSAGE_COUNT_IN_WINDOW_TITLE,
        ),
    ] {
        spawn_pref_checkbox(
            commands,
            panel,
            label_key,
            SettingBinding::global(setting),
            font_size,
        );
    }

    spawn_pref_section(
        commands,
        panel,
        "preferences-section-script-errors",
        font_size,
    );
    spawn_pref_combo(
        commands,
        panel,
        "preferences-row-script-errors-show-in",
        SettingBinding::global(crate::world_api::SETTING_SCRIPT_ERRORS_SHOW_IN),
        &[
            (
                "preferences-script-errors-window",
                SettingValue::String("window".to_owned()),
            ),
            (
                "preferences-script-errors-chat",
                SettingValue::String("chat".to_owned()),
            ),
            (
                "preferences-script-errors-nowhere",
                SettingValue::String("nowhere".to_owned()),
            ),
        ],
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-script-errors-from-others",
        SettingBinding::global(crate::world_api::SETTING_SCRIPT_ERRORS_FROM_OTHERS),
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-script-errors-owner-say",
        SettingBinding::global(crate::world_api::SETTING_SCRIPT_ERRORS_OWNER_SAY),
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-script-errors-clear-on-close",
        SettingBinding::global(crate::world_api::SETTING_SCRIPT_ERRORS_CLEAR_ON_CLOSE),
        font_size,
    );

    build_command_line_section(commands, panel, font_size);

    spawn_pref_section(
        commands,
        panel,
        "preferences-section-chat-logging",
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-log-nearby-chat",
        SettingBinding::account(SETTING_LOG_NEARBY_CHAT),
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-log-instant-messages",
        SettingBinding::account(SETTING_LOG_INSTANT_MESSAGES),
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-log-timestamp",
        SettingBinding::account(SETTING_LOG_TIMESTAMP),
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-log-timestamp-date",
        SettingBinding::account(SETTING_LOG_TIMESTAMP_DATE),
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-log-timestamp-seconds",
        SettingBinding::account(SETTING_LOG_TIMESTAMP_SECONDS),
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-log-filename-date",
        SettingBinding::account(SETTING_LOG_FILENAME_DATE),
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-log-legacy-names",
        SettingBinding::account(SETTING_LOG_LEGACY_NAMES),
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-conversation-log",
        SettingBinding::account(SETTING_CONVERSATION_LOG),
        font_size,
    );
    spawn_pref_slider(
        commands,
        panel,
        "preferences-row-conversation-log-retention",
        SettingBinding::account(SETTING_CONVERSATION_LOG_RETENTION),
        SliderRange::new(1.0, 365.0),
        SliderStep(1.0),
        font_size,
    );

    spawn_pref_section(
        commands,
        panel,
        "preferences-section-busy-response",
        font_size,
    );
    spawn_pref_text(
        commands,
        panel,
        "preferences-row-busy-response",
        SettingBinding::account(SETTING_BUSY_RESPONSE),
        TextInputKind::Multiline,
        REPLY_FIELD_LINES,
        font_size,
    );
    spawn_pref_text(
        commands,
        panel,
        "preferences-row-autorespond-response",
        SettingBinding::account(SETTING_AUTORESPOND_RESPONSE),
        TextInputKind::Multiline,
        REPLY_FIELD_LINES,
        font_size,
    );
    spawn_pref_text(
        commands,
        panel,
        "preferences-row-autorespond-non-friends-response",
        SettingBinding::account(SETTING_AUTORESPOND_NON_FRIENDS_RESPONSE),
        TextInputKind::Multiline,
        REPLY_FIELD_LINES,
        font_size,
    );
    // The two opt-in replies (`viewer-do-not-disturb-away`): each is a toggle
    // plus its text, since neither state — merely away, or blocking the sender
    // — implies wanting to answer at all.
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-send-away-response",
        SettingBinding::account(crate::presence::SETTING_SEND_AWAY_RESPONSE),
        font_size,
    );
    spawn_pref_text(
        commands,
        panel,
        "preferences-row-away-response",
        SettingBinding::account(crate::presence::SETTING_AWAY_RESPONSE),
        TextInputKind::Multiline,
        REPLY_FIELD_LINES,
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-send-muted-response",
        SettingBinding::account(crate::presence::SETTING_SEND_MUTED_RESPONSE),
        font_size,
    );
    spawn_pref_text(
        commands,
        panel,
        "preferences-row-muted-response",
        SettingBinding::account(crate::presence::SETTING_MUTED_RESPONSE),
        TextInputKind::Multiline,
        REPLY_FIELD_LINES,
        font_size,
    );
    // The item every mode reply carries along, as its inventory id — set from an
    // item's own context menu ("Send with Autoresponses"), shown here so it can
    // be read back and cleared.
    spawn_pref_text(
        commands,
        panel,
        "preferences-row-autoresponse-item",
        SettingBinding::account(crate::world_api::SETTING_AUTORESPONSE_ITEM),
        TextInputKind::Line,
        1.0,
        font_size,
    );

    // The standing auto-reject modes (`crate::auto_reject`). The three mode
    // toggles are also on Comm ▸ Online Status, where the reference keeps them;
    // their replies and exemptions live only here.
    spawn_pref_section(
        commands,
        panel,
        "preferences-section-auto-reject",
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-reject-teleport-offers",
        SettingBinding::account(crate::auto_reject::SETTING_REJECT_TELEPORT_OFFERS),
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-dont-reject-teleport-from-friends",
        SettingBinding::account(crate::auto_reject::SETTING_DONT_REJECT_TELEPORT_FROM_FRIENDS),
        font_size,
    );
    spawn_pref_text(
        commands,
        panel,
        "preferences-row-reject-teleport-response",
        SettingBinding::account(crate::auto_reject::SETTING_REJECT_TELEPORT_RESPONSE),
        TextInputKind::Multiline,
        REPLY_FIELD_LINES,
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-reject-friendship-requests",
        SettingBinding::account(crate::auto_reject::SETTING_REJECT_FRIENDSHIP_REQUESTS),
        font_size,
    );
    spawn_pref_text(
        commands,
        panel,
        "preferences-row-reject-friendship-response",
        SettingBinding::account(crate::auto_reject::SETTING_REJECT_FRIENDSHIP_RESPONSE),
        TextInputKind::Multiline,
        REPLY_FIELD_LINES,
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-reject-group-invites",
        SettingBinding::account(crate::auto_reject::SETTING_REJECT_ALL_GROUP_INVITES),
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-show-joined-group-invitations",
        SettingBinding::account(crate::auto_reject::SETTING_SHOW_JOINED_GROUP_INVITATIONS),
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-ignore-ad-hoc-sessions",
        SettingBinding::account(crate::auto_reject::SETTING_IGNORE_AD_HOC_SESSIONS),
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-dont-ignore-ad-hoc-from-friends",
        SettingBinding::account(crate::auto_reject::SETTING_DONT_IGNORE_AD_HOC_FROM_FRIENDS),
        font_size,
    );

    spawn_pref_section(commands, panel, "preferences-section-privacy", font_size);
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-online-status-hidden",
        SettingBinding::account(SETTING_ONLINE_STATUS_HIDDEN),
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-im-via-email",
        SettingBinding::account(SETTING_IM_VIA_EMAIL),
        font_size,
    );
}

/// The command-word fields: each setting of
/// [`sl_viewer_chat_commands::settings::WORD_SETTINGS`] (in its order, which
/// a test holds) and its row label.
const COMMAND_WORD_ROWS: [(&str, &str); 21] = [
    ("FSCmdLineCalc", "preferences-row-cmd-word-calc"),
    (
        "FSCmdLineDrawDistance",
        "preferences-row-cmd-word-draw-distance",
    ),
    ("FSCmdLineBandWidth", "preferences-row-cmd-word-bandwidth"),
    ("FSCmdLineCopyCam", "preferences-row-cmd-word-copy-cam"),
    ("FSCmdLinePasteCam", "preferences-row-cmd-word-paste-cam"),
    ("FSCmdLineAO", "preferences-row-cmd-word-ao"),
    ("FSCmdLineClearChat", "preferences-row-cmd-word-clear-chat"),
    ("FSCmdLineMedia", "preferences-row-cmd-word-media"),
    ("FSCmdLineMusic", "preferences-row-cmd-word-music"),
    (
        "FSCmdLineRezPlatform",
        "preferences-row-cmd-word-rez-platform",
    ),
    ("FSCmdLineKeyToName", "preferences-row-cmd-word-key-to-name"),
    ("FSCmdLineRollDice", "preferences-row-cmd-word-roll-dice"),
    ("FSCmdLineTrackPos", "preferences-row-cmd-word-track-pos"),
    ("FSCmdLinePos", "preferences-row-cmd-word-pos"),
    ("FSCmdLineGround", "preferences-row-cmd-word-ground"),
    ("FSCmdLineHeight", "preferences-row-cmd-word-height"),
    (
        "FSCmdTeleportToCam",
        "preferences-row-cmd-word-teleport-to-cam",
    ),
    ("FSCmdLineOfferTp", "preferences-row-cmd-word-offer-tp"),
    ("FSCmdLineTP2", "preferences-row-cmd-word-tp2"),
    (
        "FSCmdLineTeleportHome",
        "preferences-row-cmd-word-teleport-home",
    ),
    ("FSCmdLineMapTo", "preferences-row-cmd-word-map-to"),
];

/// The chat bar's command line (`sl-viewer-chat-commands`), the reference's
/// Chat ▸ Command Line tab (`panel_preferences_chat.xml`): the master switch,
/// the result echo on a script channel, `mapto`'s position, the platform and
/// hover steps, and one field per command word, in the reference's order.
fn build_command_line_section(commands: &mut Commands, panel: Entity, font_size: f32) {
    use sl_viewer_chat_commands::settings as cmd;

    spawn_pref_section(
        commands,
        panel,
        "preferences-section-command-line",
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-cmd-line",
        SettingBinding::global(cmd::SETTING_CMD_LINE),
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-cmd-line-announce",
        SettingBinding::global(cmd::SETTING_ANNOUNCE_TO_CHANNEL),
        font_size,
    );
    spawn_pref_spinner(
        commands,
        panel,
        "preferences-row-cmd-line-announce-channel",
        SettingBinding::global(cmd::SETTING_ANNOUNCE_CHANNEL),
        TextInputKind::Integer,
        SpinStep::new(1.0, -2_147_483_648.0, 2_147_483_647.0, 0),
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-cmd-line-map-to-keep-pos",
        SettingBinding::global(cmd::SETTING_MAP_TO_KEEP_POS),
        font_size,
    );
    spawn_pref_spinner(
        commands,
        panel,
        "preferences-row-cmd-line-platform-size",
        SettingBinding::global(cmd::SETTING_PLATFORM_SIZE),
        TextInputKind::Float,
        SpinStep::new(1.0, 0.01, 64.0, 2),
        font_size,
    );
    spawn_pref_spinner(
        commands,
        panel,
        "preferences-row-cmd-line-hover-step",
        SettingBinding::account(cmd::SETTING_HOVER_STEP),
        TextInputKind::Float,
        SpinStep::new(0.01, 0.01, 1.0, 2),
        font_size,
    );
    for (name, label_key) in COMMAND_WORD_ROWS {
        spawn_pref_text(
            commands,
            panel,
            label_key,
            SettingBinding::global(name),
            TextInputKind::Line,
            1.0,
            font_size,
        );
    }
}

// ---------------------------------------------------------------------------
// The chat-log configuration push.
// ---------------------------------------------------------------------------

/// The [`ChatLogConfig`] last pushed to the runtime, so an OK press that
/// changed nothing sends nothing. `None` until the first push (the runtime
/// then still runs its construction-time configuration).
#[derive(Resource, Debug, Default)]
struct PushedChatLogConfig(Option<ChatLogConfig>);

/// The chat-log configuration the current settings describe. Defaults match
/// the registered setting defaults, so a bare store yields the same
/// all-types-on configuration the runtime is constructed with.
pub(crate) fn chat_log_config_from_settings(settings: &ViewerSettings) -> ChatLogConfig {
    let store = settings.store();
    let flag = |name: &str, default: bool| store.get_bool(name).unwrap_or(default);
    let mut enabled = BTreeSet::new();
    if flag(SETTING_LOG_NEARBY_CHAT, true) {
        enabled.insert(LoggedChatType::Nearby);
    }
    if flag(SETTING_LOG_INSTANT_MESSAGES, true) {
        enabled.extend([
            LoggedChatType::InstantMessage,
            LoggedChatType::Group,
            LoggedChatType::Conference,
        ]);
    }
    let timestamp = flag(SETTING_LOG_TIMESTAMP, true).then(|| TimestampFormat {
        date: flag(SETTING_LOG_TIMESTAMP_DATE, true),
        seconds: flag(SETTING_LOG_TIMESTAMP_SECONDS, true),
        ..TimestampFormat::default()
    });
    ChatLogConfig {
        enabled,
        // The transcript follows the RLV master switch: a viewer that obeys a
        // worn object's `@`-commands eats them, and eating them includes not
        // writing them down. Not a chat *preference*, which is why it is not on
        // this tab — the RLVa menu owns the switch, and the push system below
        // is what carries a flip of it here.
        swallow_rlv_commands: sl_viewer_world_api::rlv::rlv_is_enabled(Some(settings)),
        // The transcript has to swallow exactly what the engine takes, and the
        // engine refuses one speaker: a temporary attachment, when this is off.
        obey_temp_attachments: sl_viewer_world_api::rlv::rlv_flag(
            Some(settings),
            sl_viewer_world_api::rlv::SETTING_ENABLE_TEMP_ATTACH,
        ),
        legacy_im_names: flag(SETTING_LOG_LEGACY_NAMES, false),
        date_suffix: flag(SETTING_LOG_FILENAME_DATE, false),
        timestamp,
        conversation_log: flag(SETTING_CONVERSATION_LOG, false),
        conversation_log_retention_days: store
            .get_u32(SETTING_CONVERSATION_LOG_RETENTION)
            .unwrap_or(30),
        ..ChatLogConfig::default()
    }
}

/// Push the settings-derived chat-log configuration once the per-avatar
/// account scope has loaded at login, so the avatar's stored logging
/// preferences replace the runtime's all-types-on construction default.
/// One-shot; ordered after [`crate::settings::load_account_settings`].
fn push_chat_log_config_at_login(
    settings: Option<Res<ViewerSettings>>,
    mut pushed: ResMut<PushedChatLogConfig>,
    mut sl: MessageWriter<SlCommand>,
    mut done: Local<bool>,
) {
    if *done {
        return;
    }
    let Some(settings) = settings else {
        return;
    };
    if !settings.account_loaded() {
        return;
    }
    *done = true;
    let config = chat_log_config_from_settings(&settings);
    sl.write(SlCommand(Command::SetChatLogConfig(Box::new(
        config.clone(),
    ))));
    pushed.0 = Some(config);
}

/// Push a rebuilt chat-log configuration whenever one of the **RLV switches**
/// changes, because those are the inputs to it the preferences OK press does
/// not own — the RLVa menu flips `RestrainedLove` (and
/// `RLVaEnableTemporaryAttachments`), and the transcript has to stop (or start)
/// recording an object's commands the moment it does.
///
/// It diffs against [`PushedChatLogConfig`] like the OK path, so it can only
/// ever send when something actually changed, and it deliberately reads the
/// whole configuration rather than one field: there is one shape of this
/// message, and two systems building different halves of it would be the place
/// they drift.
fn push_chat_log_config_on_rlv_toggle(
    settings: Option<Res<ViewerSettings>>,
    mut pushed: ResMut<PushedChatLogConfig>,
    mut sl: MessageWriter<SlCommand>,
    mut last: Local<Option<(bool, bool)>>,
) {
    let Some(settings) = settings else {
        return;
    };
    if !settings.is_changed() {
        return;
    }
    // Both RLV switches the transcript reads, and both live on the RLVa menu:
    // the master one, and the temporary-attachment exclusion — a flip of either
    // changes which lines the engine takes, and so which the log must not keep.
    let switches = (
        sl_viewer_world_api::rlv::rlv_is_enabled(Some(&settings)),
        sl_viewer_world_api::rlv::rlv_flag(
            Some(&settings),
            sl_viewer_world_api::rlv::SETTING_ENABLE_TEMP_ATTACH,
        ),
    );
    if *last == Some(switches) {
        return;
    }
    *last = Some(switches);
    // Nothing has been pushed yet: the login push is still to come and will
    // carry the current switch with it, so there is nothing to correct.
    if pushed.0.is_none() {
        return;
    }
    let config = chat_log_config_from_settings(&settings);
    if pushed.0.as_ref() == Some(&config) {
        return;
    }
    sl.write(SlCommand(Command::SetChatLogConfig(Box::new(
        config.clone(),
    ))));
    pushed.0 = Some(config);
}

// ---------------------------------------------------------------------------
// The server-stored privacy pair (`UserInfo`).
// ---------------------------------------------------------------------------

/// The grid's last-confirmed `UserInfo` state, mirrored by the two transient
/// settings. `None` until the first reply — before that no update is ever
/// sent, so an OK press cannot clobber server state we never saw (the
/// reference keeps the controls disabled until its `UserInfoReply` too; here
/// the account guard plus this gate serve that role).
#[derive(Resource, Debug, Default)]
struct UserInfoSync {
    /// `(online status hidden, IM via email)` as last confirmed by the grid.
    echo: Option<(bool, bool)>,
}

/// Request the grid's stored `UserInfo` pair each time the preferences
/// floater opens, so the privacy checkboxes show (and diff against) current
/// server state. Cap-preferred with a UDP fallback in the runtime; the reply
/// lands in `seed_user_info`.
fn request_user_info_on_open(
    ui: Option<Res<PreferencesUi>>,
    panels: Query<&UiPanelShown>,
    mut was_open: Local<bool>,
    mut sl: MessageWriter<SlCommand>,
) {
    let open = ui.is_some_and(|ui| panels.get(ui.root).is_ok_and(|shown| shown.0));
    if open && !*was_open {
        sl.write(SlCommand(Command::RequestUserInfo));
    }
    *was_open = open;
}

/// Seed the two transient privacy settings (and the echo they are diffed
/// against) from the grid's `UserInfo` reply. Written at account scope — the
/// scope the rows bind — but transient, so nothing lands on disk. A reply
/// arriving while the floater is open updates the visible checkboxes in
/// place; a subsequent Cancel reverts them to the values snapshotted at open,
/// which is display-only drift the next open's re-request corrects.
fn seed_user_info(
    mut events: MessageReader<SlEvent>,
    mut sync: ResMut<UserInfoSync>,
    settings: Option<ResMut<ViewerSettings>>,
) {
    let Some(mut settings) = settings else {
        return;
    };
    for event in events.read() {
        if let SlSessionEvent::UserInfo(info) = &event.0 {
            let hidden = info.directory_visibility == DirectoryVisibility::Hidden;
            settings.set(
                Scope::Account,
                SETTING_ONLINE_STATUS_HIDDEN,
                SettingValue::Bool(hidden),
            );
            settings.set(
                Scope::Account,
                SETTING_IM_VIA_EMAIL,
                SettingValue::Bool(info.im_via_email),
            );
            sync.echo = Some((hidden, info.im_via_email));
        }
    }
}

/// The per-OK apply hook: push a changed chat-log configuration to the
/// runtime's logger, and send a changed privacy pair to the grid
/// ([`Command::UpdateUserInfo`]). Both are diffed — an OK press that changed
/// neither sends nothing — and the privacy send is gated on a grid echo
/// having been seen at all.
fn apply_chat_privacy(
    mut applied: MessageReader<PreferencesApplied>,
    settings: Option<Res<ViewerSettings>>,
    mut sync: ResMut<UserInfoSync>,
    mut pushed: ResMut<PushedChatLogConfig>,
    mut sl: MessageWriter<SlCommand>,
) {
    if applied.read().next().is_none() {
        return;
    }
    let Some(settings) = settings else {
        return;
    };

    let config = chat_log_config_from_settings(&settings);
    if pushed.0.as_ref() != Some(&config) {
        sl.write(SlCommand(Command::SetChatLogConfig(Box::new(
            config.clone(),
        ))));
        pushed.0 = Some(config);
    }

    if let Some(echo) = sync.echo {
        let store = settings.store();
        let hidden = store
            .get_bool(SETTING_ONLINE_STATUS_HIDDEN)
            .unwrap_or(false);
        let im_via_email = store.get_bool(SETTING_IM_VIA_EMAIL).unwrap_or(false);
        if (hidden, im_via_email) != echo {
            let directory_visibility = if hidden {
                DirectoryVisibility::Hidden
            } else {
                DirectoryVisibility::Default
            };
            sl.write(SlCommand(Command::UpdateUserInfo {
                im_via_email,
                directory_visibility,
            }));
            // Optimistic: the POST acknowledges without echoing the fields;
            // the next floater open re-requests the authoritative state.
            sync.echo = Some((hidden, im_via_email));
        }
    }
}

/// The chat tab's runtime side (the tab *content* is built by the shell
/// through `crate::preferences::PREF_TABS`): the login-time chat-log
/// configuration push, the `UserInfo` request / seed pair, and the per-OK
/// apply hook.
#[derive(Debug)]
pub struct PreferencesChatPlugin;

impl Plugin for PreferencesChatPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PushedChatLogConfig>()
            .init_resource::<UserInfoSync>()
            .add_systems(
                Update,
                (
                    push_chat_log_config_at_login.after(crate::settings::load_account_settings),
                    push_chat_log_config_on_rlv_toggle.after(push_chat_log_config_at_login),
                    request_user_info_on_open,
                    seed_user_info,
                    apply_chat_privacy.after(seed_user_info),
                ),
            );
    }
}

#[cfg(test)]
mod tests {
    use bevy::prelude::*;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{
        ChatLogConfig, Command, DirectoryVisibility, LoggedChatType, SlCommand, SlEvent,
        SlSessionEvent, UserInfo,
    };
    use sl_settings::{Scope, SettingValue, SettingsStore};

    use super::{
        PushedChatLogConfig, SETTING_CONVERSATION_LOG, SETTING_CONVERSATION_LOG_RETENTION,
        SETTING_IM_VIA_EMAIL, SETTING_LOG_FILENAME_DATE, SETTING_LOG_INSTANT_MESSAGES,
        SETTING_LOG_LEGACY_NAMES, SETTING_LOG_NEARBY_CHAT, SETTING_LOG_TIMESTAMP,
        SETTING_LOG_TIMESTAMP_SECONDS, SETTING_ONLINE_STATUS_HIDDEN, UserInfoSync,
        apply_chat_privacy, chat_log_config_from_settings, seed_user_info,
    };
    use crate::preferences::PreferencesApplied;
    use crate::settings::ViewerSettings;

    /// The command-word fields are the command line's word settings, one
    /// each, in its order.
    #[test]
    fn command_word_rows_follow_the_command_line_settings() {
        let rows: Vec<&str> = super::COMMAND_WORD_ROWS
            .iter()
            .map(|(name, _label)| *name)
            .collect();
        let words: Vec<&str> = sl_viewer_chat_commands::settings::WORD_SETTINGS
            .iter()
            .map(|(name, _word, _description)| *name)
            .collect();
        assert_eq!(rows, words);
    }

    /// A [`ViewerSettings`] with the chat tab's settings registered and the
    /// account scope marked loaded.
    fn test_settings() -> ViewerSettings {
        let mut settings = ViewerSettings::from_store_for_test(SettingsStore::new());
        super::register_settings(&mut settings);
        settings.mark_account_loaded_for_test();
        settings
    }

    /// A headless app running the seed + apply systems.
    fn test_app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_message::<SlEvent>()
            .add_message::<SlCommand>()
            .add_message::<PreferencesApplied>()
            .insert_resource(test_settings())
            .init_resource::<PushedChatLogConfig>()
            .init_resource::<UserInfoSync>()
            .add_systems(
                Update,
                (seed_user_info, apply_chat_privacy.after(seed_user_info)),
            );
        app
    }

    /// Drain and return all pending [`SlCommand`]s.
    fn drain_commands(app: &mut App) -> Vec<Command> {
        app.world_mut()
            .resource_mut::<Messages<SlCommand>>()
            .drain()
            .map(|command| command.0)
            .collect()
    }

    /// The grid's `UserInfo` reply as an [`SlEvent`].
    fn user_info_event(hidden: bool, im_via_email: bool) -> SlEvent {
        SlEvent(SlSessionEvent::UserInfo(UserInfo {
            im_via_email,
            directory_visibility: if hidden {
                DirectoryVisibility::Hidden
            } else {
                DirectoryVisibility::Default
            },
            email: String::new(),
        }))
    }

    /// Write `value` to an account-scoped bool setting (the checkbox
    /// binding's effect).
    fn set_bool(app: &mut App, name: &str, value: bool) {
        app.world_mut().resource_mut::<ViewerSettings>().set(
            Scope::Account,
            name,
            SettingValue::Bool(value),
        );
    }

    /// The default settings describe the same all-types-on configuration the
    /// runtime is constructed with, and every knob maps through.
    #[test]
    fn config_from_settings_maps_every_knob() {
        let mut settings = test_settings();
        let config = chat_log_config_from_settings(&settings);
        assert_eq!(
            config.enabled,
            [
                LoggedChatType::Nearby,
                LoggedChatType::InstantMessage,
                LoggedChatType::Group,
                LoggedChatType::Conference,
            ]
            .into_iter()
            .collect()
        );
        assert!(config.timestamp.is_some());
        assert!(!config.legacy_im_names);
        assert!(!config.date_suffix);
        assert!(!config.conversation_log);
        assert_eq!(config.conversation_log_retention_days, 30);
        assert_eq!(config.recall_window, ChatLogConfig::default().recall_window);

        settings.set(
            Scope::Account,
            SETTING_LOG_NEARBY_CHAT,
            SettingValue::Bool(false),
        );
        settings.set(
            Scope::Account,
            SETTING_LOG_INSTANT_MESSAGES,
            SettingValue::Bool(false),
        );
        settings.set(
            Scope::Account,
            SETTING_LOG_TIMESTAMP_SECONDS,
            SettingValue::Bool(false),
        );
        settings.set(
            Scope::Account,
            SETTING_LOG_LEGACY_NAMES,
            SettingValue::Bool(true),
        );
        settings.set(
            Scope::Account,
            SETTING_LOG_FILENAME_DATE,
            SettingValue::Bool(true),
        );
        settings.set(
            Scope::Account,
            SETTING_CONVERSATION_LOG,
            SettingValue::Bool(true),
        );
        settings.set(
            Scope::Account,
            SETTING_CONVERSATION_LOG_RETENTION,
            SettingValue::U32(7),
        );
        let config = chat_log_config_from_settings(&settings);
        assert!(config.enabled.is_empty());
        assert_eq!(config.timestamp.map(|format| format.seconds), Some(false));
        assert!(config.legacy_im_names);
        assert!(config.date_suffix);
        assert!(config.conversation_log);
        assert_eq!(config.conversation_log_retention_days, 7);

        settings.set(
            Scope::Account,
            SETTING_LOG_TIMESTAMP,
            SettingValue::Bool(false),
        );
        assert_eq!(chat_log_config_from_settings(&settings).timestamp, None);
    }

    /// OK pushes the chat-log configuration only when it changed since the
    /// last push.
    #[test]
    fn apply_pushes_chat_log_config_only_on_change() {
        let mut app = test_app();
        app.world_mut().write_message(PreferencesApplied);
        app.update();
        let commands = drain_commands(&mut app);
        assert_eq!(commands.len(), 1, "first OK pushes the initial config");
        assert!(matches!(
            commands.first(),
            Some(Command::SetChatLogConfig(_))
        ));

        app.world_mut().write_message(PreferencesApplied);
        app.update();
        assert_eq!(
            drain_commands(&mut app).len(),
            0,
            "an unchanged OK sends nothing"
        );

        set_bool(&mut app, SETTING_LOG_NEARBY_CHAT, false);
        app.world_mut().write_message(PreferencesApplied);
        app.update();
        let commands = drain_commands(&mut app);
        assert!(
            commands.iter().any(|command| matches!(
                command,
                Command::SetChatLogConfig(config) if !config.logs_nearby()
            )),
            "a changed OK pushes the new config"
        );
    }

    /// The grid's reply seeds the transient settings and the echo; OK sends
    /// `UpdateUserInfo` only for a user change, and never before a reply was
    /// seen at all.
    #[test]
    fn user_info_seeds_and_applies_on_change_only() {
        let mut app = test_app();

        // OK before any grid reply: no update may be sent.
        set_bool(&mut app, SETTING_ONLINE_STATUS_HIDDEN, true);
        app.world_mut().write_message(PreferencesApplied);
        app.update();
        assert!(
            !drain_commands(&mut app)
                .iter()
                .any(|command| matches!(command, Command::UpdateUserInfo { .. })),
            "no update before the grid's state was seen"
        );

        // The reply seeds the settings (overwriting the premature edit).
        app.world_mut().write_message(user_info_event(false, false));
        app.update();
        drain_commands(&mut app);
        let settings = app.world().resource::<ViewerSettings>();
        assert!(
            !settings
                .store()
                .get_bool(super::SETTING_ONLINE_STATUS_HIDDEN)
                .unwrap_or(true),
            "the reply overwrites the premature edit"
        );
        assert!(
            !settings
                .store()
                .get_bool(SETTING_IM_VIA_EMAIL)
                .unwrap_or(true)
        );

        // An unchanged OK sends nothing.
        app.world_mut().write_message(PreferencesApplied);
        app.update();
        assert!(
            !drain_commands(&mut app)
                .iter()
                .any(|command| matches!(command, Command::UpdateUserInfo { .. })),
        );

        // A changed pair is sent, and a repeat OK stays quiet.
        set_bool(&mut app, SETTING_ONLINE_STATUS_HIDDEN, true);
        app.world_mut().write_message(PreferencesApplied);
        app.update();
        let commands = drain_commands(&mut app);
        assert!(
            commands.iter().any(|command| matches!(
                command,
                Command::UpdateUserInfo {
                    im_via_email: false,
                    directory_visibility: DirectoryVisibility::Hidden,
                }
            )),
            "the changed pair is sent"
        );
        app.world_mut().write_message(PreferencesApplied);
        app.update();
        assert!(
            !drain_commands(&mut app)
                .iter()
                .any(|command| matches!(command, Command::UpdateUserInfo { .. })),
            "the optimistic echo suppresses a repeat send"
        );
    }
}
