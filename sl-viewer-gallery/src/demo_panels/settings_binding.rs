//! The `F7` **settings binding** panel (`viewer-ui-settings-binding`): the
//! widget↔store binding, driven by hand.
//!
//! A checkbox and a slider are each bound to a runtime-only setting — one
//! global, one per-account, so both write scopes are exercised — beside labels
//! that read the store directly. A "Reset" button moves the store from outside,
//! and both widgets visibly follow a change they did not make: the
//! react-to-external-change path the preferences panels rely on.
//!
//! The gallery carries the viewer's declared settings store (in memory, never
//! loaded or saved), so this panel and every bound specimen write somewhere
//! real. The two settings here are transient, registered at startup.
//!
//! `SL_VIEWER_SETTINGS_BINDING_DEMO` starts it shown.

use bevy::ecs::relationship::RelatedSpawnerCommands;
use bevy::input_focus::tab_navigation::TabIndex;
use bevy::prelude::*;
use bevy::ui::Checked;
use bevy::ui_widgets::{Activate, Button, SliderRange, SliderStep};
use sl_settings::{Scope, SettingValue};
use sl_viewer_settings::ViewerSettings;
use sl_viewer_ui_widgets::settings_binding::{SettingBinding, bound_checkbox, bound_slider};
use sl_viewer_ui_widgets::ui_slider::{SliderStyle, slider_thumb, slider_track};

use super::{
    BUTTON_BACKGROUND, CONTROL_BORDER, DemoLayer, DemoPanelSystems, TITLE_FONT_SIZE, panel_root,
    panel_shown, starts_shown,
};
use crate::skin::text_role;
use crate::ui::row;
use crate::ui_font::UiFont;
use sl_viewer_ui_core::skin_palette::SkinPalette;

/// The key that toggles the panel.
const TOGGLE_KEY: KeyCode = KeyCode::F7;

/// The environment variable that starts the panel shown.
const SHOWN_ENV: &str = "SL_VIEWER_SETTINGS_BINDING_DEMO";

/// The boolean setting the checkbox is bound to (a global preference).
const FLAG_SETTING: &str = "DemoBindingFlag";

/// The float setting the slider is bound to (a per-account preference, so the
/// two scopes are both exercised).
const LEVEL_SETTING: &str = "DemoBindingLevel";

/// The default of [`LEVEL_SETTING`], and the value "Reset" returns to.
const LEVEL_DEFAULT: f32 = 40.0;

/// The inclusive slider range for [`LEVEL_SETTING`].
const LEVEL_MIN: f32 = 0.0;
/// The upper bound of the slider; see [`LEVEL_MIN`].
const LEVEL_MAX: f32 = 100.0;

/// The panel's body font size, in logical pixels.
const FONT_SIZE: f32 = 15.0;

/// How the slider is drawn.
const SLIDER: SliderStyle = SliderStyle {
    track_width: 220.0,
    track_height: 16.0,
    border: 2.0,
    border_color: CONTROL_BORDER,
    track_fill: TRACK_FILL,
    thumb_width: 14.0,
    thumb_fill: THUMB_FILL,
    font_size: FONT_SIZE,
};

/// The checkbox box's side length, in logical pixels.
const CHECK_SIZE: f32 = 18.0;

/// The panel's inset from the layer's top-leading corner, clear of the `F4` –
/// `F6` panels.
const PANEL_MARGIN: f32 = 260.0;

/// The widest the panel gets, in logical pixels.
const MAX_WIDTH: f32 = 420.0;

/// The one-line instruction shown above the panel's controls.
const TITLE: &str = "Settings binding demo (F7) - toggle / drag to write the store; Reset \
    drives both from outside";

/// The panel's body text — the primary role.
const TEXT_COLOR: Color = SkinPalette::FALLBACK.text_primary;
/// The checkbox box's fill when unchecked.
const CHECK_OFF: Color = Color::srgb(0.12, 0.14, 0.18);
/// The checkbox box's fill when checked.
const CHECK_ON: Color = Color::srgb(0.30, 0.70, 0.45);
/// The slider track's fill.
const TRACK_FILL: Color = Color::srgb(0.16, 0.19, 0.25);
/// The slider thumb's fill.
const THUMB_FILL: Color = Color::srgb(0.62, 0.72, 0.86);

/// A marker on the panel's root node.
#[derive(Component, Debug, Clone, Copy)]
pub struct SettingsBindingDemoRoot;

/// A marker on the checkbox's box node, so its fill tracks `Checked`.
#[derive(Component, Debug, Clone, Copy)]
struct DemoCheckboxBox;

/// Which of the panel's live labels a `Text` node is.
#[derive(Component, Debug, Clone, Copy)]
enum DemoLabel {
    /// Reports [`FLAG_SETTING`]'s current value.
    Flag,
    /// Reports [`LEVEL_SETTING`]'s current value.
    Level,
}

/// The `F7` settings binding panel. The binding itself is
/// `SettingsBindingPlugin`'s, which the gallery adds for its specimens.
#[derive(Debug, Default, Clone, Copy)]
pub struct SettingsBindingDemoPlugin;

impl Plugin for SettingsBindingDemoPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Startup,
            (
                register_demo_settings,
                setup_settings_binding_demo.after(DemoPanelSystems::SpawnLayer),
            ),
        )
        .add_systems(
            Update,
            (
                drive_demo_checkbox_visual,
                update_settings_binding_demo_labels,
            )
                .run_if(panel_shown::<SettingsBindingDemoRoot>),
        );
    }
}

/// Startup: register the two runtime-only settings (never persisted, so the
/// panel writes no junk to any config). A host with no store has nothing for
/// the panel to bind, and the panel's widgets stay where they were drawn.
fn register_demo_settings(settings: Option<ResMut<ViewerSettings>>) {
    let Some(mut settings) = settings else {
        return;
    };
    settings.register_transient(
        FLAG_SETTING,
        SettingValue::Bool(true),
        "setting-desc-DemoBindingFlag",
    );
    settings.register_transient(
        LEVEL_SETTING,
        SettingValue::F32(LEVEL_DEFAULT),
        "setting-desc-DemoBindingLevel",
    );
}

/// Startup: spawn the panel on the [`DemoLayer`].
fn setup_settings_binding_demo(mut commands: Commands, layer: Res<DemoLayer>) {
    commands
        .spawn((
            panel_root(
                TOGGLE_KEY,
                starts_shown(SHOWN_ENV),
                MAX_WIDTH,
                PANEL_MARGIN,
                10.0,
            ),
            SettingsBindingDemoRoot,
            ChildOf(layer.0),
        ))
        .with_children(|panel| {
            panel.spawn((
                Text::new(TITLE),
                UiFont::Sans.at(TITLE_FONT_SIZE),
                text_role(TEXT_COLOR),
            ));
            spawn_checkbox_row(panel);
            spawn_slider_row(panel);
            spawn_reset_button(panel);
        });
}

/// One of the panel's live labels; its words come from
/// [`update_settings_binding_demo_labels`].
fn live_label(which: DemoLabel) -> impl Bundle {
    (
        Text::default(),
        UiFont::Sans.at(FONT_SIZE),
        text_role(TEXT_COLOR),
        which,
    )
}

/// The checkbox row: the bound checkbox (whose box fill shows `Checked`) and a
/// live label of the bound setting.
fn spawn_checkbox_row(panel: &mut RelatedSpawnerCommands<'_, ChildOf>) {
    panel
        .spawn(Node {
            align_items: AlignItems::Center,
            ..row(Val::Px(8.0))
        })
        .with_children(|check_row| {
            check_row.spawn((
                bound_checkbox(SettingBinding::global(FLAG_SETTING)),
                Node {
                    width: Val::Px(CHECK_SIZE),
                    height: Val::Px(CHECK_SIZE),
                    border: UiRect::all(Val::Px(2.0)),
                    ..default()
                },
                BorderColor::all(CONTROL_BORDER),
                BackgroundColor(CHECK_OFF),
                TabIndex(0),
                DemoCheckboxBox,
            ));
            check_row.spawn(live_label(DemoLabel::Flag));
        });
}

/// The slider row: the bound slider track with a thumb that slides to the bound
/// value, and a live numeric label.
fn spawn_slider_row(panel: &mut RelatedSpawnerCommands<'_, ChildOf>) {
    panel
        .spawn(Node {
            align_items: AlignItems::Center,
            ..row(Val::Px(8.0))
        })
        .with_children(|slider_row| {
            slider_row
                .spawn((
                    bound_slider(
                        SettingBinding::account(LEVEL_SETTING),
                        SliderRange::new(LEVEL_MIN, LEVEL_MAX),
                        SliderStep(1.0),
                    ),
                    slider_track(SLIDER, 0),
                ))
                .with_child(slider_thumb(SLIDER, 0.0));
            slider_row.spawn(live_label(DemoLabel::Level));
        });
}

/// The "Reset" button: an external writer that returns both settings to their
/// defaults, so the widgets visibly follow a change they did not make.
fn spawn_reset_button(panel: &mut RelatedSpawnerCommands<'_, ChildOf>) {
    panel
        .spawn((
            Button,
            TabIndex(0),
            Node {
                padding: UiRect::axes(Val::Px(10.0), Val::Px(5.0)),
                border: UiRect::all(Val::Px(2.0)),
                ..default()
            },
            BorderColor::all(CONTROL_BORDER),
            BackgroundColor(BUTTON_BACKGROUND),
        ))
        .observe(reset_demo_settings)
        .with_child((
            Text::new("Reset to defaults"),
            UiFont::Sans.at(FONT_SIZE),
            text_role(TEXT_COLOR),
        ));
}

/// Observer: reset both settings, in their own scopes, so the binding's sync
/// passes drive the checkbox and slider back to the declared defaults.
fn reset_demo_settings(_activate: On<Activate>, settings: Option<ResMut<ViewerSettings>>) {
    let Some(mut settings) = settings else {
        return;
    };
    settings.reset(Scope::Global, FLAG_SETTING);
    settings.reset(Scope::Account, LEVEL_SETTING);
}

/// Colour the checkbox's box from its `Checked` state.
fn drive_demo_checkbox_visual(
    mut boxes: Query<(&mut BackgroundColor, Has<Checked>), With<DemoCheckboxBox>>,
) {
    for (mut fill, checked) in &mut boxes {
        let target = if checked { CHECK_ON } else { CHECK_OFF };
        if fill.0 != target {
            fill.0 = target;
        }
    }
}

/// The text of one live label, read from the store.
fn label_text(settings: &ViewerSettings, which: DemoLabel) -> String {
    match which {
        DemoLabel::Flag => {
            let on = settings.store().get_bool(FLAG_SETTING).unwrap_or(false);
            format!("Flag (global): {}", if on { "on" } else { "off" })
        }
        DemoLabel::Level => {
            let level = settings
                .store()
                .get_f32(LEVEL_SETTING)
                .unwrap_or(LEVEL_DEFAULT);
            format!("Level (account): {level:.0}")
        }
    }
}

/// Keep the two labels showing the settings' current values, so the store's
/// state is visible independently of the widgets.
fn update_settings_binding_demo_labels(
    settings: Option<Res<ViewerSettings>>,
    mut labels: Query<(&mut Text, &DemoLabel)>,
) {
    let Some(settings) = settings else {
        return;
    };
    for (mut text, which) in &mut labels {
        let wanted = label_text(&settings, *which);
        if text.0 != wanted {
            text.0 = wanted;
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::prelude::*;
    use bevy::ui_widgets::Activate;
    use pretty_assertions::assert_eq;
    use sl_settings::{Scope, SettingValue};
    use sl_viewer_settings::ViewerSettings;

    use super::{
        DemoLabel, FLAG_SETTING, LEVEL_SETTING, label_text, register_demo_settings,
        reset_demo_settings,
    };

    /// A boxed error so tests can use `?` instead of the disallowed
    /// `unwrap` / `expect`.
    type TestError = Box<dyn core::error::Error>;

    /// An app holding a store with the two settings registered.
    fn app() -> App {
        let mut app = App::new();
        app.insert_resource(ViewerSettings::declared_for_test(&[]))
            .add_systems(Startup, register_demo_settings);
        app.update();
        app
    }

    /// The labels read the registered defaults.
    #[test]
    fn the_labels_read_the_declared_defaults() -> Result<(), TestError> {
        let app = app();
        let settings = app
            .world()
            .get_resource::<ViewerSettings>()
            .ok_or("no store")?;
        assert_eq!(label_text(settings, DemoLabel::Flag), "Flag (global): on");
        assert_eq!(
            label_text(settings, DemoLabel::Level),
            "Level (account): 40"
        );
        Ok(())
    }

    /// "Reset" undoes an override in each setting's own scope, which is the
    /// external change the bound widgets then follow.
    #[test]
    fn reset_returns_both_settings_to_their_defaults() -> Result<(), TestError> {
        let mut app = app();
        {
            let mut settings = app.world_mut().resource_mut::<ViewerSettings>();
            settings.set(Scope::Global, FLAG_SETTING, SettingValue::Bool(false));
            settings.set(Scope::Account, LEVEL_SETTING, SettingValue::F32(75.0));
        }
        {
            let settings = app
                .world()
                .get_resource::<ViewerSettings>()
                .ok_or("no store")?;
            assert_eq!(label_text(settings, DemoLabel::Flag), "Flag (global): off");
            assert_eq!(
                label_text(settings, DemoLabel::Level),
                "Level (account): 75"
            );
        }
        let button = app
            .world_mut()
            .spawn_empty()
            .observe(reset_demo_settings)
            .id();
        app.world_mut().trigger(Activate {
            entity: button,
            button: None,
        });
        app.update();
        let settings = app
            .world()
            .get_resource::<ViewerSettings>()
            .ok_or("no store")?;
        assert_eq!(label_text(settings, DemoLabel::Flag), "Flag (global): on");
        assert_eq!(
            label_text(settings, DemoLabel::Level),
            "Level (account): 40"
        );
        Ok(())
    }
}
