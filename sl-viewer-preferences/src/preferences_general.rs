//! The Preferences **general** tab (`viewer-preferences-general-tab`).
//!
//! The first tab of the preferences floater ([`crate::preferences`]): interface
//! language, the maturity-rating preference, the login start-location default,
//! UI scale, the headline name-tag toggles, and the away timeout. Everything
//! binds through the two-way settings binding
//! ([`crate::settings_binding`]), so the shell's snapshot / Cancel-revert / OK
//! semantics cover every control for free; the systems here are the *appliers*
//! — the pieces that make a stored value do something.
//!
//! Per-control notes:
//!
//! - **Language** applies **live** (unlike the reference's restart notice): the
//!   [`crate::i18n`] runtime switch re-resolves every visible string when the
//!   `UiLanguage` setting changes.
//! - **Maturity** is the one server-backed control: the account-scoped
//!   `PreferredMaturity` setting drives
//!   [`Command::SetMaturityPreference`] (the reference's
//!   `UpdateAgentInformation` capability, `AgentPreferences` where a region
//!   withholds it), the grid's echo is checked, a mismatch retries up to
//!   `MATURITY_MAX_ATTEMPTS`, and a final failure (or a grid without the
//!   capability, detected by `MATURITY_TIMEOUT_SECONDS`) rolls the setting
//!   back and raises the reference `MaturityChangeError` notification. The
//!   combo refuses a value above the account's login ceiling
//!   (`agent_access_max`) by reverting, the reference `canSetMaturity` rule.
//! - **Start location** is read at the *next* login
//!   ([`resolve_start_location`]); the `--start` CLI flag overrides it for one
//!   run.
//! - **Second Life links in other programs** is no setting but the desktop's
//!   own ([`sl_viewer_platform::slurl_registration`]): a line saying which
//!   program opens them, and a button that makes it this viewer at once,
//!   whatever **Cancel** does after. The reference claims them on every start.
//! - **UI scale** drives Bevy's [`UiScale`] live; its row carries a live
//!   percentage readout and a reset-to-100% button.
//! - **Double-click speed** is the app's one double-click window
//!   ([`sl_viewer_ui_core::double_click`]), applied live to the picking
//!   settings every list, map and world click times its presses by. The
//!   reference takes the operating system's double-click time instead; this
//!   row stands in for it.
//! - **Name tags** — only the master toggle and the own-tag toggle live here
//!   (the toggles today's renderer honours, applied in
//!   `crate::avatars::position_name_tags`); the full reference set is the
//!   separate `viewer-name-tags-preferences` task.
//! - The **away timeout** is registered and edited here but *consumed* by the
//!   away / do-not-disturb mode machinery (`viewer-do-not-disturb-away`),
//!   which is not built yet. The busy / autorespond reply texts moved to the
//!   chat tab ([`crate::preferences_chat`]), where the reference keeps them.
//! - **Skipped deliberately**: `ShowStartLocation` (no login screen exists),
//!   the 12/24-hour clock override (the [`crate::i18n`] ICU formatters follow
//!   the locale's own hour cycle), and the Firestorm-only name-tag extras.
//!
//! Reference (Firestorm, read-only): `panel_preferences_general.xml`,
//! `llfloaterpreference.cpp` (`onChangeMaturity`), `llagent.cpp`
//! (`sendMaturityPreferenceToServer`, `handlePreferredMaturityResult`).

use bevy::prelude::*;
use bevy::ui_widgets::{Activate, SliderRange, SliderStep};
use sl_client_bevy::{Command, Maturity, SlCommand, SlEvent, SlSessionEvent, StartLocation};
use sl_settings::{Scope, SettingValue};

use crate::i18n::{TransArgs, Translator};
use crate::notifications::ShowNotification;
use crate::preferences::{spawn_pref_combo, spawn_pref_section, spawn_pref_slider};
use crate::settings::ViewerSettings;
use crate::settings_binding::SettingBinding;
use crate::world_api::{
    MaturityCeiling, MaturityPreferenceSettled, SETTING_AFK_TIMEOUT, SETTING_PREFERRED_MATURITY,
    SetMaturityPreference,
};
use sl_viewer_platform::slurl_registration::{SlurlHandlerRequest, SlurlHandlerStatus};
use sl_viewer_ui_core::double_click::{
    DOUBLE_CLICK_INTERVAL_MAX, DOUBLE_CLICK_INTERVAL_MIN, SETTING_DOUBLE_CLICK_INTERVAL,
    apply_double_click_interval,
};

/// The settings section the general tab's own keys live in.
const GENERAL_SECTION: &[&str] = &["general"];

/// The settings section of the login-time keys.
const LOGIN_SECTION: &[&str] = &["login"];

/// The settings section of the UI-wide keys.
const UI_SECTION: &[&str] = &["ui"];

/// The default login start location: `"last"`, `"home"` or a
/// `uri:Region&x&y&z` string ([`StartLocation`]'s wire form). Read at login by
/// [`resolve_start_location`]; the `--start` CLI flag overrides it.
pub const SETTING_LOGIN_START_LOCATION: &str = "LoginStartLocation";

/// The UI scale factor applied to every logical pixel (Bevy's [`UiScale`]).
pub(crate) const SETTING_UI_SCALE: &str = "UiScale";

/// The UI-scale slider's bounds and step (the reference `UIScaleFactor` range).
pub const UI_SCALE_MIN: f32 = 0.75;
/// See [`UI_SCALE_MIN`].
pub const UI_SCALE_MAX: f32 = 2.0;
/// See [`UI_SCALE_MIN`].
const UI_SCALE_STEP: f32 = 0.025;

/// The double-click-speed slider's step, seconds.
const DOUBLE_CLICK_INTERVAL_STEP: f32 = 0.05;

/// How many times a maturity change is re-sent after a mismatching echo or a
/// timeout before giving up (the reference's three retries).
const MATURITY_MAX_ATTEMPTS: u8 = 3;

/// Seconds after which an unanswered maturity send counts as failed — the path
/// a region granting neither preferences capability takes.
const MATURITY_TIMEOUT_SECONDS: f64 = 10.0;

/// Register the general tab's settings (the language key lives in
/// [`crate::i18n`], the name-tag keys in [`crate::name_tag_billboard`] and
/// [`crate::name_tag_content`]).
pub fn register_settings(settings: &mut ViewerSettings) {
    settings.register_in(
        GENERAL_SECTION,
        SETTING_PREFERRED_MATURITY,
        SettingValue::String("PG".to_owned()),
        "setting-desc-PreferredMaturity",
    );
    settings.register_in(
        LOGIN_SECTION,
        SETTING_LOGIN_START_LOCATION,
        SettingValue::String("last".to_owned()),
        "setting-desc-LoginStartLocation",
    );
    settings.register_in(
        UI_SECTION,
        SETTING_UI_SCALE,
        SettingValue::F32(1.0),
        "setting-desc-UiScale",
    );
    settings.register_in(
        GENERAL_SECTION,
        SETTING_AFK_TIMEOUT,
        SettingValue::U32(300),
        "setting-desc-AfkTimeoutSeconds",
    );
}

/// Build the general tab's content into its panel (the `PREF_TABS` `build`
/// hook).
///
pub(crate) fn build_general_tab(commands: &mut Commands, panel: Entity, font_size: f32) {
    spawn_pref_section(commands, panel, "preferences-section-language", font_size);
    spawn_pref_combo(
        commands,
        panel,
        "preferences-row-language",
        SettingBinding::global(crate::i18n::SETTING_UI_LANGUAGE),
        &[
            ("preferences-locale-default", string_value("")),
            ("preferences-locale-english", string_value("en")),
            ("preferences-locale-japanese", string_value("ja")),
            ("preferences-locale-arabic", string_value("ar")),
            ("preferences-locale-polish", string_value("pl")),
            ("preferences-locale-pseudo", string_value("pseudo")),
        ],
        font_size,
    );

    spawn_pref_section(
        commands,
        panel,
        "preferences-section-content-rating",
        font_size,
    );
    spawn_pref_combo(
        commands,
        panel,
        "preferences-row-maturity",
        SettingBinding::account(SETTING_PREFERRED_MATURITY),
        &[
            ("preferences-maturity-general", string_value("PG")),
            ("preferences-maturity-moderate", string_value("M")),
            ("preferences-maturity-adult", string_value("A")),
        ],
        font_size,
    );

    spawn_pref_section(
        commands,
        panel,
        "preferences-section-start-location",
        font_size,
    );
    spawn_pref_combo(
        commands,
        panel,
        "preferences-row-start-location",
        SettingBinding::global(SETTING_LOGIN_START_LOCATION),
        &[
            ("preferences-start-last", string_value("last")),
            ("preferences-start-home", string_value("home")),
        ],
        font_size,
    );

    spawn_pref_section(
        commands,
        panel,
        "preferences-section-slurl-handler",
        font_size,
    );
    commands.spawn((
        Text::default(),
        crate::ui_font::UiFont::Sans.at(font_size),
        TextColor(crate::preferences::LABEL_COLOR),
        SlurlHandlerReadout,
        Pickable::IGNORE,
        Name::new("preferences:slurl-handler-readout"),
        ChildOf(panel),
    ));
    let register_row = commands.spawn((Node::default(), ChildOf(panel))).id();
    let register = crate::preferences::spawn_footer_button(
        commands,
        register_row,
        "preferences-slurl-handler-register",
        0,
        font_size,
    );
    commands.entity(register).observe(register_slurl_handler);

    spawn_pref_section(commands, panel, "preferences-section-interface", font_size);
    let ui_scale_row = spawn_pref_slider(
        commands,
        panel,
        "preferences-row-ui-scale",
        SettingBinding::global(SETTING_UI_SCALE),
        SliderRange::new(UI_SCALE_MIN, UI_SCALE_MAX),
        SliderStep(UI_SCALE_STEP),
        font_size,
    );
    // The live percentage readout and the reset-to-100% button ride in the
    // same row (the row helper documents that callers may extend it).
    commands.spawn((
        Text::default(),
        crate::ui_font::UiFont::Sans.at(font_size),
        TextColor(crate::preferences::LABEL_COLOR),
        UiScaleReadout,
        Pickable::IGNORE,
        Name::new("preferences:ui-scale-readout"),
        ChildOf(ui_scale_row),
    ));
    let reset = crate::preferences::spawn_footer_button(
        commands,
        ui_scale_row,
        "preferences-ui-scale-reset",
        0,
        font_size,
    );
    commands.entity(reset).observe(reset_ui_scale);
    let double_click_row = spawn_pref_slider(
        commands,
        panel,
        "preferences-row-double-click-interval",
        SettingBinding::global(SETTING_DOUBLE_CLICK_INTERVAL),
        SliderRange::new(DOUBLE_CLICK_INTERVAL_MIN, DOUBLE_CLICK_INTERVAL_MAX),
        SliderStep(DOUBLE_CLICK_INTERVAL_STEP),
        font_size,
    );
    crate::preferences_camera_move::spawn_reset_button(
        commands,
        double_click_row,
        Scope::Global,
        SETTING_DOUBLE_CLICK_INTERVAL,
        font_size,
    );

    spawn_pref_section(commands, panel, "preferences-section-name-tags", font_size);
    crate::preferences::spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-name-tags",
        SettingBinding::global(crate::name_tag_billboard::SETTING_SHOW_NAME_TAGS),
        font_size,
    );
    crate::preferences::spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-own-name-tag",
        SettingBinding::global(crate::name_tag_billboard::SETTING_SHOW_OWN_NAME_TAG),
        font_size,
    );
    // The full name-tag toggle set (viewer-name-tags-preferences): line choices,
    // status lines, colouring and the fade distances the billboard renderer and
    // content composer already honour, bound here to persisted settings.
    crate::preferences::spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-name-tag-display-names",
        SettingBinding::global(crate::name_tag_content::SETTING_SHOW_DISPLAY_NAMES),
        font_size,
    );
    crate::preferences::spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-name-tag-usernames",
        SettingBinding::global(crate::name_tag_content::SETTING_SHOW_USERNAMES),
        font_size,
    );
    crate::preferences::spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-name-tag-group-titles",
        SettingBinding::global(crate::name_tag_content::SETTING_SHOW_GROUP_TITLES),
        font_size,
    );
    crate::preferences::spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-name-tag-typing",
        SettingBinding::global(crate::name_tag_content::SETTING_SHOW_TYPING),
        font_size,
    );
    crate::preferences::spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-name-tag-distance",
        SettingBinding::global(crate::name_tag_content::SETTING_SHOW_DISTANCE),
        font_size,
    );
    crate::preferences::spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-name-tag-friend-color",
        SettingBinding::global(crate::name_tag_content::SETTING_SHOW_FRIEND_COLOR),
        font_size,
    );
    crate::preferences::spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-name-tag-color-by-distance",
        SettingBinding::global(crate::name_tag_content::SETTING_COLOR_BY_DISTANCE),
        font_size,
    );
    // The render-cost (ARC) lines (viewer-name-tags-complexity-distance): the
    // master switch, your own tag's opt-in, and whether other avatars show it
    // always or only while the complexity limit is limiting them.
    crate::preferences::spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-name-tag-complexity",
        SettingBinding::global(crate::name_tag_content::SETTING_SHOW_COMPLEXITY),
        font_size,
    );
    crate::preferences::spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-name-tag-own-complexity",
        SettingBinding::global(crate::name_tag_content::SETTING_SHOW_OWN_COMPLEXITY),
        font_size,
    );
    crate::preferences::spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-name-tag-complexity-limited-only",
        SettingBinding::global(crate::name_tag_content::SETTING_SHOW_COMPLEXITY_WHEN_LIMITED_ONLY),
        font_size,
    );
    spawn_pref_slider(
        commands,
        panel,
        "preferences-row-name-tag-fade-start",
        SettingBinding::global(crate::name_tag_billboard::SETTING_FADE_START),
        SliderRange::new(0.0, 128.0),
        SliderStep(1.0),
        font_size,
    );
    spawn_pref_slider(
        commands,
        panel,
        "preferences-row-name-tag-fade-range",
        SettingBinding::global(crate::name_tag_billboard::SETTING_FADE_RANGE),
        SliderRange::new(0.0, 64.0),
        SliderStep(1.0),
        font_size,
    );
    spawn_pref_slider(
        commands,
        panel,
        "preferences-row-name-tag-bubble-opacity",
        SettingBinding::global(crate::name_tag_billboard::SETTING_BUBBLE_OPACITY),
        SliderRange::new(0.0, 1.0),
        SliderStep(0.05),
        font_size,
    );
    spawn_name_tag_decoration_rows(commands, panel, font_size);

    spawn_pref_section(commands, panel, "preferences-section-away", font_size);
    spawn_pref_combo(
        commands,
        panel,
        "preferences-row-afk-timeout",
        SettingBinding::global(SETTING_AFK_TIMEOUT),
        &[
            ("preferences-afk-never", SettingValue::U32(0)),
            ("preferences-afk-2-min", SettingValue::U32(120)),
            ("preferences-afk-5-min", SettingValue::U32(300)),
            ("preferences-afk-10-min", SettingValue::U32(600)),
            ("preferences-afk-30-min", SettingValue::U32(1_800)),
            ("preferences-afk-60-min", SettingValue::U32(3_600)),
        ],
        font_size,
    );
    crate::preferences::spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-sit-on-away",
        SettingBinding::global(crate::presence::SETTING_SIT_ON_AWAY),
        font_size,
    );
    spawn_pref_combo(
        commands,
        panel,
        "preferences-row-quit-after-afk",
        SettingBinding::global(crate::presence::SETTING_QUIT_AFTER_AFK),
        &[
            ("preferences-afk-never", SettingValue::U32(0)),
            ("preferences-afk-2-min", SettingValue::U32(120)),
            ("preferences-afk-5-min", SettingValue::U32(300)),
            ("preferences-afk-10-min", SettingValue::U32(600)),
            ("preferences-afk-30-min", SettingValue::U32(1_800)),
            ("preferences-afk-60-min", SettingValue::U32(3_600)),
        ],
        font_size,
    );
}

/// The name-tag rows of `viewer-name-tags-decorations`: the brief mode, the
/// placement, the own title, and the contact-set and client-tag colouring.
fn spawn_name_tag_decoration_rows(commands: &mut Commands, panel: Entity, font_size: f32) {
    use crate::name_tag_billboard as billboard;
    use crate::name_tag_content as content;
    crate::preferences::spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-name-tag-show-briefly",
        SettingBinding::global(billboard::SETTING_SHOW_BRIEFLY),
        font_size,
    );
    spawn_pref_slider(
        commands,
        panel,
        "preferences-row-name-tag-show-time",
        SettingBinding::global(billboard::SETTING_SHOW_TIME),
        SliderRange::new(1.0, 60.0),
        SliderStep(1.0),
        font_size,
    );
    crate::preferences::spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-name-tag-legacy-position",
        SettingBinding::global(billboard::SETTING_LEGACY_POSITION),
        font_size,
    );
    spawn_pref_slider(
        commands,
        panel,
        "preferences-row-name-tag-z-offset",
        SettingBinding::global(billboard::SETTING_Z_OFFSET),
        SliderRange::new(-2.0, 2.0),
        SliderStep(0.1),
        font_size,
    );
    crate::preferences::spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-name-tag-hide-own-title",
        SettingBinding::global(content::SETTING_HIDE_OWN_GROUP_TITLE),
        font_size,
    );
    crate::preferences::spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-name-tag-contact-set-color",
        SettingBinding::global(content::SETTING_CONTACT_SET_COLOR),
        font_size,
    );
    spawn_pref_combo(
        commands,
        panel,
        "preferences-row-name-tag-client-tags",
        SettingBinding::global(content::SETTING_CLIENT_TAG_VISIBILITY),
        &[
            ("preferences-client-tags-off", SettingValue::U32(0)),
            ("preferences-client-tags-known", SettingValue::U32(1)),
            ("preferences-client-tags-list", SettingValue::U32(2)),
            ("preferences-client-tags-all", SettingValue::U32(3)),
        ],
        font_size,
    );
    spawn_pref_combo(
        commands,
        panel,
        "preferences-row-name-tag-client-tag-color",
        SettingBinding::global(content::SETTING_CLIENT_TAG_COLOR),
        &[
            ("preferences-client-tag-color-off", SettingValue::U32(0)),
            ("preferences-client-tag-color-viewer", SettingValue::U32(1)),
            ("preferences-client-tag-color-tag", SettingValue::U32(2)),
            ("preferences-client-tag-color-own", SettingValue::U32(3)),
        ],
        font_size,
    );
    crate::preferences::spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-name-tag-chat-bubbles",
        SettingBinding::global(content::SETTING_USE_CHAT_BUBBLES),
        font_size,
    );
    crate::preferences::spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-name-tag-typing-bubbles",
        SettingBinding::global(content::SETTING_USE_TYPING_BUBBLES),
        font_size,
    );
    crate::preferences::spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-name-tag-chat-contact-set-color",
        SettingBinding::global(content::SETTING_CONTACT_SET_CHAT_COLOR),
        font_size,
    );
}

/// A [`SettingValue::String`] from a literal, so the option tables read flat.
fn string_value(value: &str) -> SettingValue {
    SettingValue::String(value.to_owned())
}

// ---------------------------------------------------------------------------
// UI scale.
// ---------------------------------------------------------------------------

/// Marks the UI-scale row's live percentage readout text.
#[derive(Component, Debug, Clone, Copy)]
struct UiScaleReadout;

/// Observer: the UI-scale reset button — write the setting back to 100%; the
/// bound slider and the readout follow through the store.
fn reset_ui_scale(_activate: On<Activate>, settings: Option<ResMut<ViewerSettings>>) {
    if let Some(mut settings) = settings {
        settings.set(Scope::Global, SETTING_UI_SCALE, SettingValue::F32(1.0));
    }
}

/// Keep the UI-scale readout showing the stored factor as a percentage
/// (whole percents, one decimal for the half-percent steps the 0.025
/// increment produces).
fn update_ui_scale_readout(
    settings: Option<Res<ViewerSettings>>,
    mut readouts: Query<&mut Text, With<UiScaleReadout>>,
) {
    let Some(settings) = settings else {
        return;
    };
    let Ok(value) = settings.store().get_f32(SETTING_UI_SCALE) else {
        return;
    };
    show_ui_scale(&mut readouts, value);
}

/// Write `value` (a UI-scale factor) into every UI-scale readout as a
/// percentage — the drawing half of [`update_ui_scale_readout`], shared with
/// the preferences specimen.
fn show_ui_scale(readouts: &mut Query<&mut Text, With<UiScaleReadout>>, value: f32) {
    let percent = value * 100.0;
    let wanted = if (percent - percent.round()).abs() < 0.05 {
        format!("{percent:.0}%")
    } else {
        format!("{percent:.1}%")
    };
    for mut text in readouts.iter_mut() {
        if text.0 != wanted {
            wanted.clone_into(&mut text.0);
        }
    }
}

/// Marks the line saying which program opens the desktop's Second Life links.
#[derive(Component)]
struct SlurlHandlerReadout;

/// Observer: have this viewer open the desktop's Second Life links.
fn register_slurl_handler(
    _activate: On<Activate>,
    requests: Option<ResMut<Messages<SlurlHandlerRequest>>>,
) {
    if let Some(mut requests) = requests {
        requests.write(SlurlHandlerRequest::Register);
    }
}

/// Ask which program opens the desktop's Second Life links once the tab is
/// there to say so.
fn ask_for_the_slurl_handler(
    added: Query<(), Added<SlurlHandlerReadout>>,
    mut requests: MessageWriter<SlurlHandlerRequest>,
) {
    if !added.is_empty() {
        requests.write(SlurlHandlerRequest::Ask);
    }
}

/// What the line says for `status`.
fn slurl_handler_text(status: &SlurlHandlerStatus, translator: &Translator) -> String {
    match status {
        SlurlHandlerStatus::Unknown | SlurlHandlerStatus::Working => {
            translator.get("preferences-slurl-handler-working")
        }
        SlurlHandlerStatus::Ours => translator.get("preferences-slurl-handler-ours"),
        SlurlHandlerStatus::Nobody => translator.get("preferences-slurl-handler-nobody"),
        SlurlHandlerStatus::Other(program) => translator.format(
            "preferences-slurl-handler-other",
            &TransArgs::new().text("program", program),
        ),
        SlurlHandlerStatus::Failed(message) => translator.format(
            "preferences-slurl-handler-failed",
            &TransArgs::new().text("message", message),
        ),
    }
}

/// Keep the line in step with what is known, and with the language.
fn update_slurl_handler_readout(
    status: Res<SlurlHandlerStatus>,
    translator: Translator,
    mut readouts: Query<&mut Text, With<SlurlHandlerReadout>>,
) {
    if readouts.is_empty() {
        return;
    }
    let wanted = slurl_handler_text(&status, &translator);
    for mut text in &mut readouts {
        if text.0 != wanted {
            wanted.clone_into(&mut text.0);
        }
    }
}

/// One-shot for the preferences specimen: say that this viewer opens the
/// links.
fn show_sample_slurl_handler(
    translator: Translator,
    mut readouts: Query<&mut Text, With<SlurlHandlerReadout>>,
) {
    for mut text in &mut readouts {
        text.0 = slurl_handler_text(&SlurlHandlerStatus::Ours, &translator);
    }
}

/// One-shot for the preferences specimen: show `value` in the UI-scale
/// readouts, as [`update_ui_scale_readout`] does for the stored factor.
fn show_sample_ui_scale(In(value): In<f32>, mut readouts: Query<&mut Text, With<UiScaleReadout>>) {
    show_ui_scale(&mut readouts, value);
}

/// What this tab's runtime adds to the preferences specimen once its content
/// exists: the UI-scale readout at the default 100 %, the value a store would
/// hand [`update_ui_scale_readout`] on a fresh install, and the line about the
/// desktop's Second Life links.
pub(crate) fn compose_general_specimen(commands: &mut Commands) {
    commands.run_system_cached_with(show_sample_ui_scale, 1.0);
    commands.run_system_cached(show_sample_slurl_handler);
}

/// A UI scale pinned for this run, overriding the persisted `UiScale`
/// preference without rewriting it.
///
/// Inserted by the binary for `--capture-ui-scale` /
/// `SL_VIEWER_CAPTURE_UI_SCALE`, which the Firestorm harness reads too, so a
/// chrome pair states the scale both interfaces are drawn at rather than resting
/// on two defaults agreeing. A capture draws its interface into an off-screen
/// image whose own scale factor is 1, so on a capture this *is* the scale the
/// frame holds; in the window it multiplies the output's scale as the
/// preference does.
///
/// A resource rather than a store write for the reason
/// `CameraFovOverride` gives: the store is the operator's preferences, and a
/// run must be able to pin a value without editing them.
#[derive(Debug, Clone, Copy, Resource)]
pub struct UiScaleOverride {
    /// The pinned factor, within [`UI_SCALE_MIN`]..=[`UI_SCALE_MAX`] (the
    /// binary refuses anything outside it at the command line).
    pub factor: f32,
}

/// Drive Bevy's [`UiScale`] from the stored factor, live — or from a
/// [`UiScaleOverride`] when the run pinned one. Idempotent — only writes when
/// the resource disagrees with the wanted value, so nothing relayouts while the
/// value is at rest.
fn apply_ui_scale(
    settings: Option<Res<ViewerSettings>>,
    pinned: Option<Res<UiScaleOverride>>,
    mut ui_scale: ResMut<UiScale>,
) {
    let want = match pinned {
        // A run that pinned a scale keeps it whatever the preference says.
        Some(pinned) => pinned.factor,
        None => {
            let Some(settings) = settings else {
                return;
            };
            let Ok(want) = settings.store().get_f32(SETTING_UI_SCALE) else {
                return;
            };
            want
        }
    };
    let clamped = want.clamp(UI_SCALE_MIN, UI_SCALE_MAX);
    if (ui_scale.0 - clamped).abs() > f32::EPSILON {
        ui_scale.0 = clamped;
    }
}

// ---------------------------------------------------------------------------
// Maturity: the server-backed preference.
// ---------------------------------------------------------------------------

/// The maturity conversation's state: the last value the grid confirmed, and
/// the change in flight (if any). The account's ceiling is the shared
/// [`MaturityCeiling`], which the surfaces that filter by rating read too; a
/// preference above it is refused locally, the reference `canSetMaturity`.
#[derive(Resource, Debug, Default)]
struct MaturitySync {
    /// The short string (`"PG"` / `"M"` / `"A"`) the grid last confirmed.
    last_confirmed: Option<String>,
    /// A server-reported value waiting to be adopted into the settings store
    /// (deferred until the account scope has loaded, so the write persists).
    pending_server: Option<String>,
    /// The change currently awaiting the grid's echo.
    in_flight: Option<MaturityAttempt>,
    /// A [`SetMaturityPreference`] not yet sent.
    asked: Option<Maturity>,
    /// The [`SetMaturityPreference`] whose answer is awaited.
    answering: Option<Maturity>,
}

/// One in-flight maturity change.
#[derive(Debug, Clone)]
struct MaturityAttempt {
    /// The short string sent to the grid.
    value: String,
    /// [`Time::elapsed_secs_f64`] when the (latest) send went out.
    sent_at: f64,
    /// How many sends this change has used (first send = 1).
    attempts: u8,
}

/// Ingest the login account (ceiling + the grid's current rating) and the
/// `AgentPreferences` echoes: a matching echo confirms the in-flight change, a
/// mismatching one retries up to `MATURITY_MAX_ATTEMPTS` then rolls back
/// (via [`drive_maturity_setting`] adopting the server value) with the
/// reference `MaturityChangeError` notification.
fn ingest_maturity_events(
    mut events: MessageReader<SlEvent>,
    mut sync: ResMut<MaturitySync>,
    mut ceiling: ResMut<MaturityCeiling>,
    mut sl: MessageWriter<SlCommand>,
    mut show: MessageWriter<ShowNotification>,
    translator: Translator,
    time: Res<Time>,
) {
    for event in events.read() {
        match &event.0 {
            SlSessionEvent::Account(account) => {
                ceiling.0 = Some(account.agent_access_max);
                // The login's statement of the preference is
                // `agent_region_access`, **not** `agent_access`. This read
                // `agent_access` and called it "the login echo", which the grid
                // disagrees with: aditi answers `agent_access = "M"` for an
                // account whose preference and ceiling are both `"A"`
                // (2026-09-08), so the panel showed Moderate for an Adult
                // preference until `AgentPreferences` arrived to correct it —
                // and stayed wrong wherever that reply never comes.
                //
                // A grid that sends no preference at all — every OpenSim grid,
                // the field being absent from its sources — falls back to the
                // ceiling, which is what the reference viewer does deliberately
                // rather than by omission (Firestorm's FIRE-8854).
                let preference = account
                    .preferred_maturity
                    .unwrap_or(account.agent_access_max);
                sync.pending_server = Some(maturity_short(preference).to_owned());
                sync.in_flight = None;
                // Ask for the stored preference set too. OpenSim answers with
                // what it has stored, which its login does not state; Second
                // Life refuses to be asked, so there the session answers with
                // the preference its login stated.
                sl.write(SlCommand(Command::RequestAgentPreferences));
            }
            SlSessionEvent::AgentPreferences(prefs) => {
                let Some(server_max) = prefs.max_access_pref.clone() else {
                    continue;
                };
                let Some(attempt) = sync.in_flight.take() else {
                    sync.pending_server = Some(server_max);
                    continue;
                };
                if attempt.value == server_max {
                    sync.last_confirmed = Some(server_max);
                    continue;
                }
                if attempt.attempts < MATURITY_MAX_ATTEMPTS {
                    sl.write(set_maturity_command(&attempt.value));
                    sync.in_flight = Some(MaturityAttempt {
                        sent_at: time.elapsed_secs_f64(),
                        attempts: attempt.attempts.saturating_add(1),
                        ..attempt
                    });
                    continue;
                }
                show.write(maturity_change_error(
                    &translator,
                    &attempt.value,
                    &server_max,
                ));
                sync.pending_server = Some(server_max);
            }
            _ => {}
        }
    }
}

/// Who the preference is talked about with, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct MaturityExchange<'w, 's> {
    /// The changes other parts of the viewer ask for.
    requests: MessageReader<'w, 's, SetMaturityPreference>,
    /// What became of them.
    settled: MessageWriter<'w, MaturityPreferenceSettled>,
    /// The grid.
    sl: MessageWriter<'w, SlCommand>,
}

/// The store-facing half of the maturity flow, gated on the account scope
/// being loaded (so every write persists): adopt a server-reported value, time
/// out an unanswered send, and send a user change (refusing one above the
/// ceiling by reverting). A change another part of the viewer asked for
/// ([`SetMaturityPreference`]) is sent the same way, and answered once it is
/// confirmed or given up.
fn drive_maturity_setting(
    mut sync: ResMut<MaturitySync>,
    ceiling: Res<MaturityCeiling>,
    settings: Option<ResMut<ViewerSettings>>,
    exchange: MaturityExchange,
    mut show: MessageWriter<ShowNotification>,
    translator: Translator,
    time: Res<Time>,
) {
    let MaturityExchange {
        mut requests,
        mut settled,
        mut sl,
    } = exchange;
    let Some(mut settings) = settings else {
        return;
    };
    if !settings.account_loaded() {
        return;
    }

    // Adopt a server-reported value: the grid is the source of truth for what
    // it stores, so its value lands in the setting and becomes the baseline.
    if let Some(server) = sync.pending_server.take() {
        settings.set_account(
            SETTING_PREFERRED_MATURITY,
            SettingValue::String(server.clone()),
        );
        sync.last_confirmed = Some(server);
        sync.in_flight = None;
    }

    // Time out an unanswered send — the no-capability path (local OpenSim).
    if let Some(attempt) = sync.in_flight.take() {
        if time.elapsed_secs_f64() - attempt.sent_at <= MATURITY_TIMEOUT_SECONDS {
            sync.in_flight = Some(attempt);
        } else if attempt.attempts < MATURITY_MAX_ATTEMPTS {
            sl.write(set_maturity_command(&attempt.value));
            sync.in_flight = Some(MaturityAttempt {
                sent_at: time.elapsed_secs_f64(),
                attempts: attempt.attempts.saturating_add(1),
                ..attempt
            });
        } else if let Some(last) = sync.last_confirmed.clone() {
            show.write(maturity_change_error(&translator, &attempt.value, &last));
            settings.set_account(SETTING_PREFERRED_MATURITY, SettingValue::String(last));
        }
    }

    // A change that was asked for replaces one still waiting to be sent.
    if let Some(SetMaturityPreference(rating)) = requests.read().last() {
        sync.asked = Some(*rating);
    }

    // Send a user change once nothing is in flight.
    if sync.in_flight.is_some() {
        return;
    }
    let Some(last) = sync.last_confirmed.clone() else {
        return;
    };
    // What was in flight for an asker has ended, one way or the other.
    if let Some(asked) = sync.answering.take() {
        settled.write(MaturityPreferenceSettled {
            asked,
            stored: Maturity::from_login_access(Some(&last)),
        });
    }
    if let Some(asked) = sync.asked.take() {
        let wanted = maturity_short(asked).to_owned();
        sync.answering = Some(asked);
        if maturity_within_ceiling(&wanted, ceiling.0) {
            settings.set_account(
                SETTING_PREFERRED_MATURITY,
                SettingValue::String(wanted.clone()),
            );
            // Sent even when the grid is thought to have it: the asker knows
            // of a refusal that says otherwise.
            sl.write(set_maturity_command(&wanted));
            sync.in_flight = Some(MaturityAttempt {
                value: wanted,
                sent_at: time.elapsed_secs_f64(),
                attempts: 1,
            });
        }
        return;
    }
    let Ok(wanted) = settings
        .store()
        .get_str(SETTING_PREFERRED_MATURITY)
        .map(str::to_owned)
    else {
        return;
    };
    if wanted == last {
        return;
    }
    if !maturity_within_ceiling(&wanted, ceiling.0) {
        // Refuse locally, the reference validate rule: revert the setting.
        settings.set_account(SETTING_PREFERRED_MATURITY, SettingValue::String(last));
        return;
    }
    sl.write(set_maturity_command(&wanted));
    sync.in_flight = Some(MaturityAttempt {
        value: wanted,
        sent_at: time.elapsed_secs_f64(),
        attempts: 1,
    });
}

/// The [`Command::SetMaturityPreference`] for a rating short string.
fn set_maturity_command(value: &str) -> SlCommand {
    SlCommand(Command::SetMaturityPreference(Maturity::from_login_access(
        Some(value),
    )))
}

/// The reference `MaturityChangeError` notification, with both ratings
/// localized.
fn maturity_change_error(
    translator: &Translator,
    preferred: &str,
    actual: &str,
) -> ShowNotification {
    ShowNotification::new("MaturityChangeError")
        .arg(
            "PREFERRED_MATURITY",
            maturity_display(translator, preferred),
        )
        .arg("ACTUAL_MATURITY", maturity_display(translator, actual))
}

/// A rating short string's localized display name (falls back to the short
/// string itself for an unknown one).
fn maturity_display(translator: &Translator, short: &str) -> String {
    match short {
        "PG" => translator.get("preferences-maturity-general"),
        "M" => translator.get("preferences-maturity-moderate"),
        "A" => translator.get("preferences-maturity-adult"),
        other => other.to_owned(),
    }
}

/// A [`Maturity`]'s wire short string ([`Maturity::Unknown`] — and any future
/// variant, the enum being non-exhaustive — maps to `"PG"`, the conservative
/// floor).
const fn maturity_short(maturity: Maturity) -> &'static str {
    match maturity {
        Maturity::Mature => "M",
        Maturity::Adult => "A",
        _ => "PG",
    }
}

/// A rating short string's ordering rank (unknown strings rank lowest, so they
/// never pass the ceiling check).
const fn maturity_rank(short: &str) -> u8 {
    match short.as_bytes() {
        b"PG" => 1,
        b"M" => 2,
        b"A" => 3,
        _ => 0,
    }
}

/// Whether `wanted` is within the account's ceiling. A missing or unknown
/// ceiling permits everything — a grid that never said otherwise (local
/// OpenSim) should not lock the combo to PG.
const fn maturity_within_ceiling(wanted: &str, ceiling: Option<Maturity>) -> bool {
    let limit = match ceiling {
        Some(Maturity::Pg) => 1,
        Some(Maturity::Mature) => 2,
        // Adult, Unknown, any future variant, or no ceiling at all: permissive.
        Some(_) | None => 3,
    };
    let rank = maturity_rank(wanted);
    rank != 0 && rank <= limit
}

// ---------------------------------------------------------------------------
// Start location.
// ---------------------------------------------------------------------------

/// The login start location: an explicit `--start` CLI flag wins, else the
/// stored [`SETTING_LOGIN_START_LOCATION`] (in [`StartLocation`]'s wire form),
/// else "last". An unparsable stored value falls back to "last" rather than
/// aborting a login.
#[must_use]
pub fn resolve_start_location(cli: Option<StartLocation>, stored: Option<&str>) -> StartLocation {
    if let Some(cli) = cli {
        return cli;
    }
    stored
        .and_then(|value| value.parse::<StartLocation>().ok())
        .unwrap_or(StartLocation::Last)
}

/// The general tab's runtime systems: the UI-scale applier and the maturity
/// server conversation. (The tab *content* is built by the shell through
/// `PREF_TABS`; the language applier lives in [`crate::i18n`], the name-tag
/// gates in [`crate::name_tag_billboard`].)
///
#[derive(Debug, Clone, Copy, Default)]
pub struct PreferencesGeneralPlugin;

impl Plugin for PreferencesGeneralPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MaturitySync>()
            .init_resource::<MaturityCeiling>()
            .init_resource::<SlurlHandlerStatus>()
            .add_message::<SlurlHandlerRequest>()
            .add_message::<SetMaturityPreference>()
            .add_message::<MaturityPreferenceSettled>()
            .add_systems(
                Update,
                (
                    ask_for_the_slurl_handler,
                    update_slurl_handler_readout,
                    apply_ui_scale,
                    update_ui_scale_readout,
                    apply_double_click_interval,
                    ingest_maturity_events,
                    drive_maturity_setting.after(ingest_maturity_events),
                ),
            );
    }
}

#[cfg(test)]
mod tests {
    use bevy::prelude::*;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{
        AgentPreferences, Command, LoginAccount, Maturity, RegionCoordinates, SlCommand, SlEvent,
        SlSessionEvent, StartLocation,
    };
    use sl_settings::{SettingValue, SettingsStore};

    use super::{
        MaturityCeiling, MaturityPreferenceSettled, MaturitySync, SETTING_PREFERRED_MATURITY,
        SETTING_UI_SCALE, SetMaturityPreference, UiScaleOverride, apply_ui_scale,
        drive_maturity_setting, ingest_maturity_events, maturity_rank, maturity_short,
        maturity_within_ceiling, resolve_start_location,
    };
    use crate::notifications::ShowNotification;
    use crate::settings::ViewerSettings;

    /// A headless app running only [`apply_ui_scale`], over a store whose
    /// `UiScale` preference is `stored`.
    fn ui_scale_app(stored: f32) -> App {
        let mut store = SettingsStore::new();
        store
            .register(SETTING_UI_SCALE, SettingValue::F32(stored), "scale")
            .ok();
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(ViewerSettings::from_store_for_test(store))
            .init_resource::<bevy::ui::UiScale>()
            .add_systems(Update, apply_ui_scale);
        app
    }

    /// Without a pin, the interface is drawn at the stored preference.
    #[test]
    fn the_stored_ui_scale_drives_the_interface() {
        let mut app = ui_scale_app(1.5);
        app.update();
        assert!((app.world().resource::<bevy::ui::UiScale>().0 - 1.5).abs() < f32::EPSILON);
    }

    /// A run that pins a scale is drawn at it whatever the preference says,
    /// and the preference is left as the operator set it — the pin is for this
    /// run, not an edit to their settings.
    #[test]
    fn a_pinned_ui_scale_beats_the_preference_without_rewriting_it() {
        let mut app = ui_scale_app(1.5);
        app.insert_resource(UiScaleOverride { factor: 1.0 });
        app.update();
        assert!((app.world().resource::<bevy::ui::UiScale>().0 - 1.0).abs() < f32::EPSILON);
        let stored = app
            .world()
            .resource::<ViewerSettings>()
            .store()
            .get_f32(SETTING_UI_SCALE);
        assert!(stored.is_ok_and(|stored| (stored - 1.5).abs() < f32::EPSILON));
    }

    /// A headless app running the maturity conversation over a store with the
    /// account scope "loaded", plus the resources the [`crate::i18n::Translator`]
    /// param needs (empty bundles — lookups fall back to the key, which is all
    /// the assertions rely on).
    fn maturity_app() -> App {
        let mut store = SettingsStore::new();
        store
            .register(
                SETTING_PREFERRED_MATURITY,
                SettingValue::String("PG".to_owned()),
                "rating",
            )
            .ok();
        let mut settings = ViewerSettings::from_store_for_test(store);
        settings.mark_account_loaded_for_test();
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_message::<SlEvent>()
            .add_message::<SlCommand>()
            .add_message::<ShowNotification>()
            .add_message::<SetMaturityPreference>()
            .add_message::<MaturityPreferenceSettled>()
            .insert_resource(settings)
            .init_resource::<MaturitySync>()
            .init_resource::<MaturityCeiling>()
            .init_resource::<bevy_fluent::Localization>()
            .init_resource::<crate::i18n::LocaleFormatting>()
            .insert_resource(crate::i18n::UiLocale::new(
                crate::i18n::LocaleChoice::English,
            ))
            .add_systems(
                Update,
                (
                    ingest_maturity_events,
                    drive_maturity_setting.after(ingest_maturity_events),
                ),
            );
        app
    }

    /// The stored effective maturity string.
    fn stored_maturity(app: &App) -> String {
        app.world()
            .resource::<ViewerSettings>()
            .store()
            .get_str(SETTING_PREFERRED_MATURITY)
            .unwrap_or("<unregistered>")
            .to_owned()
    }

    /// Drain and return all pending [`SlCommand`]s.
    fn drain_commands(app: &mut App) -> Vec<Command> {
        app.world_mut()
            .resource_mut::<Messages<SlCommand>>()
            .drain()
            .map(|command| command.0)
            .collect()
    }

    /// Drain and return all pending [`ShowNotification`]s' template names.
    fn drain_notifications(app: &mut App) -> Vec<&'static str> {
        app.world_mut()
            .resource_mut::<Messages<ShowNotification>>()
            .drain()
            .map(|show| show.template)
            .collect()
    }

    /// The login [`SlSessionEvent::Account`] stating `preference` as the
    /// account's chosen rating and `ceiling` as its entitlement.
    ///
    /// `agent_access` is fixed at [`Maturity::Mature`] rather than taking the
    /// preference, because that is what both live grids were measured sending
    /// regardless of either (aditi 2026-09-08, and OpenSim hard-codes it) — and
    /// because a helper that set it *from* the preference would let a test pass
    /// that reads the wrong field.
    fn account_event(preference: Maturity, ceiling: Maturity) -> SlEvent {
        account_event_with(Some(preference), ceiling)
    }

    /// The same, for a grid that sends no preference at all — every OpenSim
    /// grid.
    fn account_event_with(preference: Option<Maturity>, ceiling: Maturity) -> SlEvent {
        SlEvent(SlSessionEvent::Account(Box::new(LoginAccount {
            home: None,
            look_at: None,
            agent_access: Maturity::Mature,
            agent_access_max: ceiling,
            preferred_maturity: preference,
            account_type: None,
            benefits: None,
            packages: std::collections::BTreeMap::new(),
            max_agent_groups: None,
            library_root: None,
            library_owner: None,
            currency: None,
            response_fields: Vec::new(),
        })))
    }

    /// Second Life's push on arrival names General for an Adult account. It
    /// must not be saved, nor taken for the answer to a change in flight.
    #[test]
    fn the_rating_pushed_on_arrival_is_ignored() {
        let pushed = || {
            SlEvent(SlSessionEvent::AgentStateUpdate {
                can_modify_navmesh: true,
                preferences: Some(Box::new(AgentPreferences {
                    max_access_pref: Some("PG".to_owned()),
                    ..AgentPreferences::default()
                })),
            })
        };
        let mut app = maturity_app();
        app.world_mut()
            .write_message(account_event(Maturity::Adult, Maturity::Adult));
        app.update();
        app.world_mut().write_message(pushed());
        app.update();
        assert_eq!(stored_maturity(&app), "A");
        drain_commands(&mut app);

        set_stored_maturity(&mut app, "M");
        app.update();
        assert_eq!(drain_commands(&mut app).len(), 1, "initial send");
        app.world_mut().write_message(pushed());
        app.update();
        assert_eq!(drain_commands(&mut app).len(), 0, "no retry");
        assert_eq!(stored_maturity(&app), "M");
    }

    /// A grid `AgentPreferences` reply / echo carrying only `max_access_pref`.
    fn prefs_event(max: &str) -> SlEvent {
        SlEvent(SlSessionEvent::AgentPreferences(Box::new(
            AgentPreferences {
                max_access_pref: Some(max.to_owned()),
                ..AgentPreferences::default()
            },
        )))
    }

    /// The user's setting write (the combo binding's effect).
    fn set_stored_maturity(app: &mut App, value: &str) {
        app.world_mut()
            .resource_mut::<ViewerSettings>()
            .set_account(
                SETTING_PREFERRED_MATURITY,
                SettingValue::String(value.to_owned()),
            );
    }

    /// A grid that sends no preference seeds the setting from the **ceiling**,
    /// not from `agent_access`.
    ///
    /// This is the reference viewer's deliberate fallback for grids without the
    /// field — every OpenSim grid — written down as FIRE-8854. Seeding from
    /// `agent_access` instead, which this did until the field was measured,
    /// showed Moderate for an account entitled to Adult: aditi sends
    /// `agent_access = "M"` whatever the preference and ceiling are.
    #[test]
    fn login_without_a_preference_falls_back_to_the_ceiling() {
        let mut app = maturity_app();
        app.world_mut()
            .write_message(account_event_with(None, Maturity::Adult));
        app.update();
        assert_eq!(stored_maturity(&app), "A");
    }

    /// Login seeds the setting from the grid's stated preference and asks for
    /// the stored preference set.
    #[test]
    fn login_seeds_rating_and_requests_preferences() {
        let mut app = maturity_app();
        app.world_mut()
            .write_message(account_event(Maturity::Mature, Maturity::Adult));
        app.update();
        assert_eq!(stored_maturity(&app), "M");
        let commands = drain_commands(&mut app);
        assert!(
            commands
                .iter()
                .any(|command| matches!(command, Command::RequestAgentPreferences)),
            "login should request the stored preference set"
        );
    }

    /// A user change within the ceiling is sent, and a matching echo confirms
    /// it (no rollback, no notification).
    #[test]
    fn user_change_sends_and_matching_echo_confirms() {
        let mut app = maturity_app();
        app.world_mut()
            .write_message(account_event(Maturity::Mature, Maturity::Adult));
        app.update();
        drain_commands(&mut app);

        set_stored_maturity(&mut app, "A");
        app.update();
        let commands = drain_commands(&mut app);
        assert!(
            commands
                .iter()
                .any(|command| matches!(command, Command::SetMaturityPreference(Maturity::Adult))),
            "an in-ceiling change should be sent"
        );

        app.world_mut().write_message(prefs_event("A"));
        app.update();
        assert_eq!(stored_maturity(&app), "A");
        assert_eq!(drain_notifications(&mut app), Vec::<&str>::new());
        // Confirmed: nothing further is sent.
        assert_eq!(drain_commands(&mut app).len(), 0);
    }

    /// Drain and return the answers to [`SetMaturityPreference`].
    fn drain_settled(app: &mut App) -> Vec<MaturityPreferenceSettled> {
        app.world_mut()
            .resource_mut::<Messages<MaturityPreferenceSettled>>()
            .drain()
            .collect()
    }

    /// A change another part of the viewer asks for is stored and sent, and
    /// answered only once the grid has echoed it.
    #[test]
    fn an_asked_change_is_answered_after_the_echo() {
        let mut app = maturity_app();
        app.world_mut()
            .write_message(account_event(Maturity::Pg, Maturity::Adult));
        app.update();
        drain_commands(&mut app);

        app.world_mut()
            .write_message(SetMaturityPreference(Maturity::Mature));
        app.update();
        assert!(matches!(
            drain_commands(&mut app).as_slice(),
            [Command::SetMaturityPreference(Maturity::Mature)]
        ));
        assert_eq!(stored_maturity(&app), "M");
        assert_eq!(drain_settled(&mut app), vec![], "the grid has not answered");

        app.world_mut().write_message(prefs_event("M"));
        app.update();
        assert_eq!(
            drain_settled(&mut app),
            vec![MaturityPreferenceSettled {
                asked: Maturity::Mature,
                stored: Maturity::Mature,
            }]
        );
        app.update();
        assert_eq!(drain_commands(&mut app).len(), 0, "sent once");
        assert_eq!(drain_settled(&mut app), vec![], "answered once");
    }

    /// Asking for the preference the viewer already holds sends it all the
    /// same: the asker was just told by the grid that it has another.
    #[test]
    fn an_asked_change_is_sent_though_the_viewer_holds_it_already() {
        let mut app = maturity_app();
        app.world_mut()
            .write_message(account_event(Maturity::Adult, Maturity::Adult));
        app.update();
        drain_commands(&mut app);
        app.world_mut()
            .write_message(SetMaturityPreference(Maturity::Adult));
        app.update();
        assert!(matches!(
            drain_commands(&mut app).as_slice(),
            [Command::SetMaturityPreference(Maturity::Adult)]
        ));
    }

    /// A change the grid will not take, and one above the account's ceiling,
    /// are answered with the rating the grid kept.
    #[test]
    fn an_asked_change_that_fails_is_answered_with_what_is_stored() {
        let mut app = maturity_app();
        app.world_mut()
            .write_message(account_event(Maturity::Pg, Maturity::Mature));
        app.update();
        app.world_mut()
            .write_message(SetMaturityPreference(Maturity::Mature));
        app.update();
        for _attempt in 1..=3 {
            app.world_mut().write_message(prefs_event("PG"));
            app.update();
        }
        assert_eq!(
            drain_settled(&mut app),
            vec![MaturityPreferenceSettled {
                asked: Maturity::Mature,
                stored: Maturity::Pg,
            }]
        );
        drain_commands(&mut app);

        app.world_mut()
            .write_message(SetMaturityPreference(Maturity::Adult));
        app.update();
        app.update();
        assert_eq!(drain_commands(&mut app).len(), 0, "nothing was sent");
        assert_eq!(
            drain_settled(&mut app),
            vec![MaturityPreferenceSettled {
                asked: Maturity::Adult,
                stored: Maturity::Pg,
            }]
        );
    }

    /// Persistently mismatching echoes retry up to the limit, then roll the
    /// setting back to the grid's value and raise `MaturityChangeError`.
    #[test]
    fn mismatching_echoes_retry_then_roll_back() {
        let mut app = maturity_app();
        app.world_mut()
            .write_message(account_event(Maturity::Mature, Maturity::Adult));
        app.update();
        drain_commands(&mut app);

        set_stored_maturity(&mut app, "A");
        app.update();
        assert_eq!(drain_commands(&mut app).len(), 1, "initial send");

        // Two mismatching echoes: each retries.
        for retry in 1..=2 {
            app.world_mut().write_message(prefs_event("M"));
            app.update();
            assert_eq!(drain_commands(&mut app).len(), 1, "retry {retry}");
            assert_eq!(drain_notifications(&mut app), Vec::<&str>::new());
        }

        // The third mismatch exhausts the attempts: rollback + notification.
        app.world_mut().write_message(prefs_event("M"));
        app.update();
        assert_eq!(drain_commands(&mut app).len(), 0, "no further retry");
        assert_eq!(drain_notifications(&mut app), vec!["MaturityChangeError"]);
        assert_eq!(stored_maturity(&app), "M");

        // The rollback settles: nothing new is sent afterwards.
        app.update();
        assert_eq!(drain_commands(&mut app).len(), 0);
    }

    /// A change above the account's ceiling is refused locally: the setting
    /// reverts and nothing is sent.
    #[test]
    fn over_ceiling_change_is_refused() {
        let mut app = maturity_app();
        app.world_mut()
            .write_message(account_event(Maturity::Mature, Maturity::Mature));
        app.update();
        drain_commands(&mut app);

        set_stored_maturity(&mut app, "A");
        app.update();
        assert_eq!(stored_maturity(&app), "M");
        assert_eq!(drain_commands(&mut app).len(), 0);
    }

    /// An unanswered send times out (the no-capability grid): with the
    /// attempts exhausted it rolls back and notifies.
    #[test]
    fn unanswered_send_times_out_and_rolls_back() {
        let mut app = maturity_app();
        app.world_mut()
            .write_message(account_event(Maturity::Mature, Maturity::Adult));
        app.update();
        drain_commands(&mut app);

        set_stored_maturity(&mut app, "A");
        app.update();
        assert_eq!(drain_commands(&mut app).len(), 1, "initial send");

        // Forge the in-flight attempt into the timed-out, attempts-exhausted
        // state (the test cannot wait 10 real seconds).
        {
            let mut sync = app.world_mut().resource_mut::<MaturitySync>();
            if let Some(attempt) = sync.in_flight.as_mut() {
                attempt.sent_at = -3600.0;
                attempt.attempts = 3;
            }
        }
        app.update();
        assert_eq!(drain_notifications(&mut app), vec!["MaturityChangeError"]);
        assert_eq!(stored_maturity(&app), "M");
    }

    /// The wire short strings round-trip through rank in ceiling order.
    #[test]
    fn maturity_ranks_are_ordered() {
        assert!(maturity_rank(maturity_short(Maturity::Pg)) < maturity_rank("M"));
        assert!(maturity_rank("M") < maturity_rank("A"));
        assert_eq!(maturity_rank("nonsense"), 0);
    }

    /// The ceiling check permits up to the ceiling, refuses above it, and
    /// treats a missing / unknown ceiling as permissive.
    #[test]
    fn ceiling_check_matches_reference_rule() {
        assert!(maturity_within_ceiling("PG", Some(Maturity::Pg)));
        assert!(!maturity_within_ceiling("M", Some(Maturity::Pg)));
        assert!(maturity_within_ceiling("M", Some(Maturity::Mature)));
        assert!(!maturity_within_ceiling("A", Some(Maturity::Mature)));
        assert!(maturity_within_ceiling("A", Some(Maturity::Adult)));
        assert!(maturity_within_ceiling("A", Some(Maturity::Unknown)));
        assert!(maturity_within_ceiling("A", None));
        assert!(!maturity_within_ceiling("nonsense", None));
    }

    /// CLI wins, then the stored value, then "last"; garbage falls back.
    #[test]
    fn start_location_precedence() {
        assert_eq!(
            resolve_start_location(Some(StartLocation::Home), Some("last")),
            StartLocation::Home
        );
        assert_eq!(
            resolve_start_location(None, Some("home")),
            StartLocation::Home
        );
        assert_eq!(
            resolve_start_location(None, Some("uri:Tester&1&2&3")),
            StartLocation::Region {
                region: "Tester".to_owned(),
                position: RegionCoordinates::new(1.0, 2.0, 3.0),
            }
        );
        assert_eq!(
            resolve_start_location(None, Some("garbage")),
            StartLocation::Last
        );
        assert_eq!(resolve_start_location(None, None), StartLocation::Last);
    }
}
