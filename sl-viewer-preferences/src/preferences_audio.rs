//! The Preferences **audio** tab (`viewer-preferences-audio-tab`).
//!
//! Surfaces the audio settings as controls bound to the typed settings store
//! through the preferences shell ([`crate::preferences`]): the master and
//! per-category bus volumes with their mutes, the behaviour toggles (mute on
//! focus loss, ear position, collision sounds), the streaming autoplay
//! toggles, and the output-device picker.
//!
//! Ownership: this module registers **nothing** — every row binds a setting
//! owned (registered and applied) by its feature module:
//! [`crate::volume_panel`] (the bus volumes / mutes and
//! [`crate::volume_panel::SETTING_MUTE_WHEN_MINIMIZED`]), [`crate::audio`]
//! (ear position, output device), [`crate::world_sounds`] (collision
//! sounds), [`crate::parcel_audio`] (music autoplay) and [`crate::media_prim`]
//! (media autoplay). All of those register in `Startup` systems or in
//! [`crate::settings::ViewerSettings`]'s `load` — always before the
//! floater's deferred first-open build, so binding the keys here is safe.
//!
//! The **output device** combo starts with nothing but the system-default
//! entry and is filled — and **re-enumerated** — while the preferences floater
//! is open (`refresh_output_device_options`, every `DEVICE_POLL_SECONDS`), so a
//! hot-plugged PipeWire / PulseAudio device appears without a restart — a poll,
//! because cpal has no device-change notification to subscribe to. The first
//! refresh runs on the frame the floater opens (its poll timer starts due), so
//! the list is there by the time anyone can look at it. Enumeration goes
//! through the carried [`OutputDeviceEnumerator`], never the host directly:
//! asking the sound card what it has is hardware access, and an app that did
//! not add [`crate::audio::AudioPlugin`] — every test harness, the gallery —
//! must not do it. The options update in place through
//! [`SetComboOptions`] (deferred while the popover is open); the paired
//! [`ComboBindingValues`] moves in the same pass so option index ↔ setting
//! value never skews. The device *names* ride the Fluent key-fallback: the
//! combo translates its option labels, and a key no bundle defines renders
//! as itself, which is exactly right for a hardware name (the dev-only
//! pseudolocale garbles them, which is acceptable). Voice rows (devices,
//! push-to-talk, visualizers) arrive with the voice task, not here.
//!
//! A chosen device that **cannot be opened** is not dropped from the list and
//! is not written out of the setting: the mixer falls back to the system
//! default, [`OutputDeviceStatus`] records that it did, and this tab keeps
//! offering the chosen device while saying in the note under the combo that it
//! is not the one playing. Showing the preference alone would claim a device is
//! in use that is not; showing the fallback alone would look as though the
//! user's choice had been forgotten.
//!
//! Reference (Firestorm, read-only): `panel_preferences_sound.xml`,
//! `llfloaterpreference.cpp`.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::ui_widgets::{SliderRange, SliderStep};
use sl_audio::Bus;
use sl_settings::SettingValue;

use crate::audio::{OutputDeviceEnumerator, OutputDeviceStatus};
use crate::preferences::{
    PreferencesUi, spawn_pref_checkbox, spawn_pref_combo, spawn_pref_combo_with_anchor,
    spawn_pref_note, spawn_pref_section, spawn_pref_slider_as,
};
use crate::settings_binding::{ComboBindingValues, SettingBinding};
use crate::ui::UiPanelShown;
use crate::ui_combo::SetComboOptions;
use crate::ui_slider::{SliderFormat, SliderLabels};
use crate::volume_panel::{bus_mute_setting, bus_volume_setting};

/// The stable id of this tab in `crate::preferences::PREF_TABS`.
pub(crate) const TAB_ID: &str = "audio";

/// The volume sliders' step (the volume panel's, one twentieth).
const VOLUME_STEP: f32 = 0.05;

/// How often the output-device list re-enumerates while the preferences
/// floater is open (see the module doc; enumeration opens the audio host, so
/// it is not a per-frame thing).
const DEVICE_POLL_SECONDS: f32 = 2.0;

/// Marks the output-device combo's anchor, so
/// `refresh_output_device_options` finds it.
#[derive(Component, Debug, Clone, Copy)]
struct OutputDeviceCombo;

/// Marks the note under the output-device combo — shown exactly while
/// [`OutputDeviceStatus::unavailable`] says the chosen device is not the one
/// playing.
#[derive(Component, Debug, Clone, Copy)]
struct OutputDeviceNote;

/// The Fluent label key of a bus's volume-slider row.
const fn volume_row_key(bus: Bus) -> &'static str {
    match bus {
        Bus::Master => "preferences-row-volume-master",
        Bus::Sfx => "preferences-row-volume-sfx",
        Bus::Ambient => "preferences-row-volume-ambient",
        Bus::Ui => "preferences-row-volume-ui",
        Bus::Music => "preferences-row-volume-music",
        Bus::Media => "preferences-row-volume-media",
        Bus::Voice => "preferences-row-volume-voice",
    }
}

/// The Fluent label key of a bus's mute-checkbox row (distinct per bus, so
/// the shell's search finds the right one).
const fn mute_row_key(bus: Bus) -> &'static str {
    match bus {
        Bus::Master => "preferences-row-mute-master",
        Bus::Sfx => "preferences-row-mute-sfx",
        Bus::Ambient => "preferences-row-mute-ambient",
        Bus::Ui => "preferences-row-mute-ui",
        Bus::Music => "preferences-row-mute-music",
        Bus::Media => "preferences-row-mute-media",
        Bus::Voice => "preferences-row-mute-voice",
    }
}

/// The output-device combo's options: the system default first, then one
/// option per enumerated device, each writing its name as the setting value.
///
/// `requested` is the device the setting currently asks for. When it is a named
/// device the enumeration does not offer — the case
/// [`OutputDeviceStatus::unavailable`] reports — it is appended anyway, so the
/// combo keeps showing the user's own choice instead of silently reading as the
/// system default. That the choice is not what is *playing* is said in words by
/// the row underneath ([`OutputDeviceNote`]), not by dropping it from the list.
fn device_options(devices: Vec<String>, requested: &str) -> Vec<(String, SettingValue)> {
    let mut options = vec![(
        String::from("preferences-audio-device-default"),
        SettingValue::String(String::new()),
    )];
    let mut offered = false;
    for name in devices {
        offered |= name == requested;
        let value = SettingValue::String(name.clone());
        options.push((name, value));
    }
    if !offered && !requested.is_empty() {
        options.push((
            requested.to_owned(),
            SettingValue::String(requested.to_owned()),
        ));
    }
    options
}

/// Build the audio tab's content into its panel (the
/// `crate::preferences::PREF_TABS` `build` hook).
pub(crate) fn build_audio_tab(commands: &mut Commands, panel: Entity, font_size: f32) {
    spawn_pref_section(commands, panel, "preferences-section-volumes", font_size);
    for bus in Bus::ALL {
        spawn_pref_slider_as(
            commands,
            panel,
            volume_row_key(bus),
            SettingBinding::global(bus_volume_setting(bus)),
            (SliderRange::new(0.0, 1.0), SliderStep(VOLUME_STEP)),
            SliderLabels::value_only(SliderFormat::Percent),
            font_size,
        );
        spawn_pref_checkbox(
            commands,
            panel,
            mute_row_key(bus),
            SettingBinding::global(bus_mute_setting(bus)),
            font_size,
        );
    }

    spawn_pref_section(
        commands,
        panel,
        "preferences-section-audio-behaviour",
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-mute-when-unfocused",
        SettingBinding::global(crate::volume_panel::SETTING_MUTE_WHEN_MINIMIZED),
        font_size,
    );
    spawn_pref_combo(
        commands,
        panel,
        "preferences-row-ear-mode",
        SettingBinding::global(crate::audio::SETTING_EAR_LOCATION),
        &[
            ("preferences-ear-camera", SettingValue::U32(0)),
            ("preferences-ear-avatar", SettingValue::U32(1)),
        ],
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-collision-sounds",
        SettingBinding::global(crate::world_sounds::SETTING_COLLISION_SOUNDS),
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-gesture-sounds",
        SettingBinding::global(crate::world_sounds::SETTING_GESTURE_SOUNDS),
        font_size,
    );

    spawn_pref_section(commands, panel, "preferences-section-streaming", font_size);
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-music-autoplay",
        SettingBinding::global(crate::parcel_audio::MUSIC_ENABLED_SETTING),
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-media-autoplay",
        SettingBinding::global(crate::media_prim::MEDIA_AUTO_PLAY_SETTING),
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-parcel-media-autoplay",
        SettingBinding::global(crate::parcel_media::PARCEL_MEDIA_AUTO_PLAY_SETTING),
        font_size,
    );
    spawn_pref_checkbox(
        commands,
        panel,
        "preferences-row-scripted-media",
        SettingBinding::global(crate::parcel_media::SCRIPTED_MEDIA_SETTING),
        font_size,
    );

    spawn_pref_section(
        commands,
        panel,
        "preferences-section-audio-device",
        font_size,
    );
    // The build hook has no resource access, so neither the requested device nor
    // the enumerator is reachable here — and enumerating the host directly
    // instead would be exactly the hardware access this module refuses to do
    // outside an app that asked for audio. So the combo is born holding only the
    // system default; `refresh_output_device_options` runs on the frame the
    // floater opens (its poll timer starts due) and supplies the rest.
    let options = device_options(Vec::new(), "");
    let option_refs: Vec<(&str, SettingValue)> = options
        .iter()
        .map(|(key, value)| (key.as_str(), value.clone()))
        .collect();
    let (_row, anchor) = spawn_pref_combo_with_anchor(
        commands,
        panel,
        "preferences-row-output-device",
        SettingBinding::global(crate::audio::SETTING_OUTPUT_DEVICE),
        &option_refs,
        font_size,
    );
    commands.entity(anchor).insert(OutputDeviceCombo);
    let note = spawn_pref_note(
        commands,
        panel,
        "preferences-audio-device-unavailable",
        false,
        font_size,
    );
    commands.entity(note).insert(OutputDeviceNote);
}

/// The "is the preferences floater open?" question, grouped so a system takes
/// one param rather than two. The floater's root is the shell's
/// [`PreferencesUi`] resource, which only exists once the floater has been
/// built at all — a deferred first open, so its absence is simply "closed".
#[derive(SystemParam)]
struct PreferencesFloater<'w, 's> {
    /// The preferences shell's entities, absent before the first open.
    ui: Option<Res<'w, PreferencesUi>>,
    /// The shown flag lives on the panel root.
    panels: Query<'w, 's, &'static UiPanelShown>,
}

impl PreferencesFloater<'_, '_> {
    /// Whether the preferences floater is currently shown.
    fn is_open(&self) -> bool {
        self.ui
            .as_ref()
            .is_some_and(|ui| self.panels.get(ui.root).is_ok_and(|shown| shown.0))
    }
}

/// Re-enumerate the output devices while the preferences floater is open and
/// push any change into the device combo: the option labels through
/// [`SetComboOptions`] (an equal list is a no-op there), the paired
/// [`ComboBindingValues`] in the same pass. The requested device is offered even
/// when the enumeration has lost it (see [`device_options`]), and the note under
/// the combo says so. Closed, the poll timer resets so the next open
/// re-enumerates immediately.
///
/// Without an [`OutputDeviceEnumerator`] this does nothing at all: no app that
/// skipped [`crate::audio::AudioPlugin`] has any business opening the machine's
/// sound devices, and the combo is left holding the system default the tab
/// build gave it.
fn refresh_output_device_options(
    time: Res<Time>,
    mut next_poll: Local<Option<f32>>,
    floater: PreferencesFloater,
    status: Res<OutputDeviceStatus>,
    enumerator: Option<Res<OutputDeviceEnumerator>>,
    mut combos: Query<(Entity, &mut ComboBindingValues), With<OutputDeviceCombo>>,
    mut writer: MessageWriter<SetComboOptions>,
) {
    let Some(enumerator) = enumerator else {
        return;
    };
    if !floater.is_open() {
        *next_poll = None;
        return;
    }
    let now = time.elapsed_secs();
    // A status change is news the moment it happens — the device the user is
    // looking at just stopped (or started) being the one playing — so it does
    // not wait for the poll.
    if next_poll.is_some_and(|due| now < due) && !status.is_changed() {
        return;
    }
    *next_poll = Some(now + DEVICE_POLL_SECONDS);

    let options = device_options(enumerator.devices(), &status.requested);
    offer_output_devices(&options, &mut combos, |message| {
        writer.write(message);
    });
}

/// Put `options` into every output-device combo: the paired
/// [`ComboBindingValues`] directly, the labels through `write` (a
/// [`SetComboOptions`] per combo). The drawing half of
/// [`refresh_output_device_options`], shared with the preferences specimen.
fn offer_output_devices(
    options: &[(String, SettingValue)],
    combos: &mut Query<(Entity, &mut ComboBindingValues), With<OutputDeviceCombo>>,
    mut write: impl FnMut(SetComboOptions),
) {
    for (combo, mut values) in combos.iter_mut() {
        let new_values: Vec<SettingValue> =
            options.iter().map(|(_, value)| value.clone()).collect();
        // Guarded write, so an unchanged list does not dirty the component
        // every poll.
        if values.0 != new_values {
            values.0 = new_values;
        }
        write(SetComboOptions::new(
            combo,
            options.iter().map(|(label, _)| label.clone()).collect(),
        ));
    }
}

/// One-shot for the preferences specimen: offer `devices` in the output-device
/// combo, the list [`refresh_output_device_options`] offers once an enumerator
/// answers. A host without the combo widget's runtime has no
/// [`SetComboOptions`] channel and could not apply new options anyway — its
/// combo keeps the system default the tab build gave it, as a live viewer
/// without an audio host does.
fn offer_sample_output_devices(
    In(devices): In<Vec<String>>,
    mut combos: Query<(Entity, &mut ComboBindingValues), With<OutputDeviceCombo>>,
    messages: Option<ResMut<Messages<SetComboOptions>>>,
) {
    let Some(mut messages) = messages else {
        return;
    };
    let options = device_options(devices, "");
    offer_output_devices(&options, &mut combos, |message| {
        messages.write(message);
    });
}

/// What this tab's runtime adds to the preferences specimen once its content
/// exists: the output devices an enumerator would report, `devices`.
pub(crate) fn compose_audio_specimen(commands: &mut Commands, devices: Vec<String>) {
    commands.run_system_cached_with(offer_sample_output_devices, devices);
}

/// Show the note under the output-device combo exactly while the chosen device
/// is not the one playing. Not gated on the floater being open: it is two
/// comparisons, and driving it unconditionally means the note is already right
/// on the frame the tab appears.
fn drive_output_device_note(
    status: Res<OutputDeviceStatus>,
    mut notes: Query<&mut Node, With<OutputDeviceNote>>,
) {
    let display = if status.unavailable {
        Display::Flex
    } else {
        Display::None
    };
    for mut node in &mut notes {
        // Guarded write, so an unchanged note does not dirty the layout.
        if node.display != display {
            node.display = display;
        }
    }
}

/// The audio tab's runtime side (the tab *content* is built by the shell
/// through `crate::preferences::PREF_TABS`): the live output-device
/// re-enumeration.
#[derive(Debug)]
pub struct PreferencesAudioPlugin;

impl Plugin for PreferencesAudioPlugin {
    fn build(&self, app: &mut App) {
        // Owned by `crate::audio`'s plugin; initialised here too so this tab's
        // systems are schedulable without the whole audio stack (a test app).
        app.init_resource::<OutputDeviceStatus>().add_systems(
            Update,
            (refresh_output_device_options, drive_output_device_note),
        );
    }
}

#[cfg(test)]
mod tests {
    use bevy::prelude::*;
    use pretty_assertions::assert_eq;
    use sl_audio::Bus;
    use sl_settings::SettingValue;

    use super::{
        OutputDeviceCombo, OutputDeviceEnumerator, OutputDeviceNote, OutputDeviceStatus,
        device_options, mute_row_key, volume_row_key,
    };
    use crate::preferences::PreferencesUi;
    use crate::settings_binding::ComboBindingValues;
    use crate::ui::UiPanelShown;
    use crate::ui_combo::SetComboOptions;

    /// Every bus gets its own volume and mute row label — 14 distinct keys,
    /// so the shell's per-label search stays meaningful.
    #[test]
    fn bus_row_keys_are_distinct_and_total() {
        let mut keys: Vec<&str> = Bus::ALL
            .into_iter()
            .flat_map(|bus| [volume_row_key(bus), mute_row_key(bus)])
            .collect();
        assert_eq!(keys.len(), 14);
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), 14, "row label keys must be distinct");
    }

    #[test]
    fn device_options_lead_with_system_default() {
        let options = device_options(
            vec!["Speakers".to_owned(), "Headset".to_owned()],
            "Speakers",
        );
        let expected = vec![
            (
                "preferences-audio-device-default".to_owned(),
                SettingValue::String(String::new()),
            ),
            (
                "Speakers".to_owned(),
                SettingValue::String("Speakers".to_owned()),
            ),
            (
                "Headset".to_owned(),
                SettingValue::String("Headset".to_owned()),
            ),
        ];
        assert_eq!(options, expected, "an enumerated choice is not duplicated");
    }

    /// A chosen device the host no longer enumerates is still offered, so the
    /// combo shows the user's own choice rather than silently reading as the
    /// system default. (The note under the combo is what says it is not the
    /// device actually playing.)
    #[test]
    fn an_unavailable_device_is_still_offered() {
        let options = device_options(vec!["Speakers".to_owned()], "Headset");
        assert_eq!(
            options.last(),
            Some(&(
                "Headset".to_owned(),
                SettingValue::String("Headset".to_owned())
            )),
            "the unplugged device keeps its option"
        );
        // The system default asks for no extra option.
        assert_eq!(device_options(vec!["Speakers".to_owned()], "").len(), 2);
    }

    /// The note under the device combo is shown exactly while the status says
    /// the chosen device is not the one playing, and hidden again when it is.
    #[test]
    fn the_unavailable_note_follows_the_status() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<OutputDeviceStatus>()
            .add_systems(Update, super::drive_output_device_note);
        let note = app
            .world_mut()
            .spawn((
                OutputDeviceNote,
                Node {
                    display: Display::None,
                    ..default()
                },
            ))
            .id();

        app.update();
        let display = |app: &App| {
            app.world()
                .entity(note)
                .get::<Node>()
                .map(|node| node.display)
        };
        assert_eq!(display(&app), Some(Display::None), "available: no note");

        app.world_mut().insert_resource(OutputDeviceStatus {
            requested: "Headset".to_owned(),
            unavailable: true,
        });
        app.update();
        assert_eq!(
            display(&app),
            Some(Display::Flex),
            "unavailable: the note is shown"
        );

        app.world_mut().insert_resource(OutputDeviceStatus {
            requested: "Headset".to_owned(),
            unavailable: false,
        });
        app.update();
        assert_eq!(
            display(&app),
            Some(Display::None),
            "the device came back: the note goes away again"
        );
    }

    /// A fixture app holding the refresh system, the combo and a closed
    /// floater. Returns the floater root and the combo entity.
    fn refresh_fixture(app: &mut App) -> (Entity, Entity) {
        app.add_plugins(MinimalPlugins)
            .add_message::<SetComboOptions>()
            .init_resource::<OutputDeviceStatus>()
            .add_systems(Update, super::refresh_output_device_options);
        let root = app.world_mut().spawn(UiPanelShown(false)).id();
        let strip = app.world_mut().spawn_empty().id();
        let field = app.world_mut().spawn_empty().id();
        app.world_mut().insert_resource(PreferencesUi {
            root,
            tab_strip: strip,
            search_field: field,
        });
        let combo = app
            .world_mut()
            .spawn((OutputDeviceCombo, ComboBindingValues(Vec::new())))
            .id();
        (root, combo)
    }

    /// Open the fixture's floater and run a frame.
    fn open_floater(app: &mut App, root: Entity) {
        if let Some(mut shown) = app.world_mut().entity_mut(root).get_mut::<UiPanelShown>() {
            shown.0 = true;
        }
        app.update();
    }

    /// The values the combo's binding currently offers.
    fn combo_values(app: &App, combo: Entity) -> Vec<SettingValue> {
        app.world()
            .entity(combo)
            .get::<ComboBindingValues>()
            .map(|values| values.0.clone())
            .unwrap_or_default()
    }

    /// The device poll runs only while the preferences floater is open, and its
    /// first pass writes the binding values with the system default leading and
    /// the enumerated devices behind it.
    ///
    /// The device list comes from an injected enumerator, not the machine: a
    /// test that called the host would open every ALSA control device on
    /// whatever box is running the suite, and would assert against whatever
    /// hardware that box happens to have.
    #[test]
    fn device_refresh_gated_on_the_open_floater() {
        let mut app = App::new();
        let (root, combo) = refresh_fixture(&mut app);
        app.insert_resource(OutputDeviceEnumerator(|| {
            vec!["Speakers".to_owned(), "Headset".to_owned()]
        }));
        app.update();
        assert_eq!(
            combo_values(&app, combo),
            Vec::new(),
            "a closed floater polls nothing"
        );
        open_floater(&mut app, root);
        assert_eq!(
            combo_values(&app, combo),
            vec![
                SettingValue::String(String::new()),
                SettingValue::String("Speakers".to_owned()),
                SettingValue::String("Headset".to_owned()),
            ],
            "open: the system default leads, the enumerated devices follow"
        );
    }

    /// Without an enumerator the refresh does nothing — not even for an open
    /// floater. This is what keeps a `cargo nextest` run off the machine's
    /// sound card: the tab's systems are schedulable in any app (the plugin
    /// says so), but only one that added the audio plugin may enumerate, and
    /// enumeration is a real device open.
    #[test]
    fn without_an_enumerator_nothing_is_enumerated() {
        let mut app = App::new();
        let (root, combo) = refresh_fixture(&mut app);
        open_floater(&mut app, root);
        assert_eq!(
            combo_values(&app, combo),
            Vec::new(),
            "no enumerator, no device list — and no host enumeration"
        );
    }
}
