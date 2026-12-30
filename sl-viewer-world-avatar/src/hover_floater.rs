//! The **Hover Height** window (`viewer-hover-height`): a slider for how far the
//! own avatar is raised, the `-` / `0` / `+` buttons beside it, and whether the
//! camera goes along — Firestorm's `floater_edit_hover_height.xml`, opened from
//! the own avatar's and attachments' pies.
//!
//! The window only edits the settings; [`crate::hover`] moves the avatar and
//! tells the grid. Where the region does not support hover height its controls
//! are greyed, and so is every other slider of the setting (Quick
//! Preferences'), but not the camera checkbox.
//!
//! A button steps by 1 cm, by 10 cm with `Alt`, and by 1 mm with `Ctrl` or
//! `Shift`, as a spinner's arrows do.
//!
//! # Deliberate differences from the reference
//!
//! - **The window is as large as its content**, where the reference's can be
//!   widened to lengthen the slider.
//! - **The buttons have names** a screen reader can say, where `-` and `0` are
//!   all the reference has.
//!
//! Reference (Firestorm, read-only): `LLFloaterHoverHeight`
//! (`llfloaterhoverheight.cpp`).

use bevy::prelude::*;
use bevy::ui::InteractionDisabled;
use bevy::ui_widgets::{Activate, SliderRange, SliderStep, SliderValue};
use sl_viewer_settings::ViewerSettings;
use sl_viewer_settings::keys::hover_height::{
    HOVER_HEIGHT_STEP, MAX_HOVER_HEIGHT, MIN_HOVER_HEIGHT, SETTING_HOVER_AFFECTS_CAMERA,
    SETTING_HOVER_HEIGHT,
};
use sl_viewer_ui_core::i18n::Translated;
use sl_viewer_ui_core::ui::{UiPanelShown, UiRoot, UiScaffoldSystems, column, row};
use sl_viewer_ui_core::ui_element::ElementCx;
use sl_viewer_ui_core::ui_spawn::{
    self, ButtonKind, ButtonSpec, LabeledRowSpec, UiLabel, spawn_labeled_row,
};
use sl_viewer_ui_widgets::floater::{
    DeferredFloaterContent, Floater, FloaterCaps, FloaterHandle, FloaterSpec, show_floater,
    spawn_floater,
};
use sl_viewer_ui_widgets::settings_binding::{SettingBinding, bound_checkbox, bound_slider};
use sl_viewer_ui_widgets::ui_checkbox::{CheckboxSpec, spawn_checkbox};
use sl_viewer_ui_widgets::ui_slider::{SliderFormat, SliderLabels, SliderStyle, spawn_slider};
use sl_viewer_world_api::{HoverHeightSupport, SetHoverHeight};

/// The window's stable floater id.
pub const HOVER_HEIGHT_FLOATER_ID: &str = "hover-height";

/// The window's font size, logical px.
const FONT_SIZE: f32 = 13.0;

/// What a `-` or `+` press moves the avatar by, metres.
const BUTTON_STEP: f32 = 0.01;

/// The height the gallery's specimen shows, metres.
const SPECIMEN_HEIGHT: f32 = 0.125;

/// Open the Hover Height window — the pies' *Hover Height*
/// (`Edit.HoverHeight`).
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenHoverHeight;

/// The Hover Height window and the greying of what sets a hover height.
#[derive(Debug, Clone, Copy, Default)]
pub struct HoverHeightFloaterPlugin;

impl Plugin for HoverHeightFloaterPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<HoverHeightSupport>()
            .add_message::<OpenHoverHeight>()
            .add_message::<SetHoverHeight>()
            .add_systems(
                Startup,
                spawn_hover_floater.after(UiScaffoldSystems::SpawnRoot),
            )
            .add_systems(Update, (open_hover_floater, grey_hover_controls));
    }
}

/// One of the three buttons.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum HoverButton {
    /// Down a step.
    Lower,
    /// Back to zero.
    Reset,
    /// Up a step.
    Raise,
}

impl HoverButton {
    /// The buttons, in the order they stand.
    const ALL: [Self; 3] = [Self::Lower, Self::Reset, Self::Raise];

    /// The Fluent keys of its label and of the name it is read aloud by.
    const fn keys(self) -> (&'static str, &'static str) {
        match self {
            Self::Lower => ("hover-height-lower", "hover-height-lower-name"),
            Self::Reset => ("hover-height-reset", "hover-height-reset-name"),
            Self::Raise => ("hover-height-raise", "hover-height-raise-name"),
        }
    }

    /// The height a press asks for, from `current` by `step`.
    fn height(self, current: f32, step: f32) -> f32 {
        match self {
            Self::Lower => current - step,
            Self::Reset => 0.0,
            Self::Raise => current + step,
        }
    }
}

/// The step of a press with `keys` held: `Alt` for ten times as far, `Ctrl` or
/// `Shift` for a tenth.
fn button_step(keys: Option<&ButtonInput<KeyCode>>) -> f32 {
    let held = |codes: [KeyCode; 2]| keys.is_some_and(|keys| keys.any_pressed(codes));
    if held([KeyCode::AltLeft, KeyCode::AltRight]) {
        BUTTON_STEP * 10.0
    } else if held([KeyCode::ControlLeft, KeyCode::ControlRight])
        || held([KeyCode::ShiftLeft, KeyCode::ShiftRight])
    {
        BUTTON_STEP * 0.1
    } else {
        BUTTON_STEP
    }
}

/// The window's [`FloaterSpec`] — shared with the `FLOATERS` registry.
#[must_use]
pub fn hover_height_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: HOVER_HEIGHT_FLOATER_ID,
        title: "Set Hover Height".to_owned(),
        position: Vec2::new(340.0, 160.0),
        default_size: None,
        min_size: None,
        dock_host: None,
        caps: FloaterCaps {
            resizable: false,
            minimizable: true,
            closable: true,
            dockable: false,
        },
    }
}

/// Startup: the window's chrome; its content is built on the first open.
fn spawn_hover_floater(mut commands: Commands, root: Res<UiRoot>) {
    let handle = spawn_floater(&mut commands, root.0, hover_height_floater_spec());
    commands
        .entity(handle.title_text)
        .insert(Translated::new("hover-height-title"));
    let builder = commands.register_system(build_hover_content);
    commands
        .entity(handle.root)
        .insert(DeferredFloaterContent { builder, handle });
}

/// First open: the content.
fn build_hover_content(In(handle): In<FloaterHandle>, mut commands: Commands) {
    let _slider = spawn_hover_content(&mut commands, handle.content, FONT_SIZE);
}

/// Show the window when it is asked for.
fn open_hover_floater(
    mut requests: MessageReader<OpenHoverHeight>,
    floaters: Query<(Entity, &Floater)>,
    mut panels: Query<&mut UiPanelShown>,
) {
    if requests.read().count() > 0 {
        show_floater(&floaters, &mut panels, HOVER_HEIGHT_FLOATER_ID);
    }
}

/// What [`grey_hover_controls`] reads of a widget: the setting it edits, if any,
/// whether it is one of the window's buttons, and whether it is greyed.
type HoverControl = (
    Entity,
    Option<&'static SettingBinding>,
    Has<HoverButton>,
    Has<InteractionDisabled>,
);

/// The widgets [`grey_hover_controls`] looks through.
type HoverControls = Or<(With<SettingBinding>, With<HoverButton>)>;

/// Grey the buttons and every slider of the hover height, wherever it stands,
/// while the region does not support one.
fn grey_hover_controls(
    support: Res<HoverHeightSupport>,
    controls: Query<HoverControl, HoverControls>,
    mut commands: Commands,
) {
    let grey = !support.enabled();
    for (entity, binding, button, disabled) in &controls {
        let sets = button || binding.is_some_and(|binding| binding.name() == SETTING_HOVER_HEIGHT);
        if !sets || disabled == grey {
            continue;
        }
        if grey {
            commands.entity(entity).insert(InteractionDisabled);
        } else {
            commands.entity(entity).remove::<InteractionDisabled>();
        }
    }
}

/// Build the content into `parent`: the slider in its row, then the checkbox
/// and the buttons. Returns the slider.
fn spawn_hover_content(commands: &mut Commands, parent: Entity, font_size: f32) -> Entity {
    let body = commands
        .spawn((
            Node {
                padding: UiRect::all(Val::Px(6.0)),
                ..column(Val::Px(8.0))
            },
            Name::new("hover-height:body"),
            ChildOf(parent),
        ))
        .id();
    let height = spawn_labeled_row(
        commands,
        body,
        LabeledRowSpec::new(UiLabel::key("hover-height-label")).font_size(font_size),
    );
    let slider = spawn_slider(
        commands,
        height.row,
        SliderStyle {
            track_width: 300.0,
            track_height: 14.0,
            border: 2.0,
            border_color: Color::srgb(0.4, 0.5, 0.62),
            track_fill: Color::srgb(0.16, 0.19, 0.25),
            thumb_width: 12.0,
            thumb_fill: Color::srgb(0.62, 0.72, 0.86),
            font_size,
        },
        0,
        0.5,
        SliderLabels::beside(SliderFormat::for_step(HOVER_HEIGHT_STEP)),
        (
            bound_slider(
                SettingBinding::account(SETTING_HOVER_HEIGHT),
                SliderRange::new(MIN_HOVER_HEIGHT, MAX_HOVER_HEIGHT),
                SliderStep(HOVER_HEIGHT_STEP),
            ),
            Name::new("hover-height:slider"),
        ),
    );

    let controls = commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                ..row(Val::Px(4.0))
            },
            Name::new("hover-height:controls"),
            ChildOf(body),
        ))
        .id();
    let camera = spawn_checkbox(
        commands,
        controls,
        &CheckboxSpec {
            element: "hover-height-camera",
            label: "hover-height-affects-camera".to_owned(),
            tab_index: 1,
            font_size,
            translate_label: true,
        },
    );
    commands
        .entity(camera.checkbox)
        .insert(bound_checkbox(SettingBinding::global(
            SETTING_HOVER_AFFECTS_CAMERA,
        )));
    commands.spawn((
        Node {
            flex_grow: 1.0,
            ..default()
        },
        Name::new("hover-height:spacer"),
        ChildOf(controls),
    ));
    let mut next_tab = 2;
    for button in HoverButton::ALL {
        spawn_hover_button(commands, controls, button, font_size, &mut next_tab);
    }
    slider
}

/// Spawn one of the buttons and what a press of it does. The settings are
/// optional, so a press in the gallery does nothing.
fn spawn_hover_button(
    commands: &mut Commands,
    parent: Entity,
    button: HoverButton,
    font_size: f32,
    next_tab: &mut i32,
) {
    let (label, name) = button.keys();
    let entity = ui_spawn::spawn_button(
        commands,
        parent,
        ButtonSpec::flat(UiLabel::key(label), format!("{label}:button"))
            .kind(ButtonKind::Headless)
            .tab_from(next_tab)
            .padding(9.0, 2.0)
            .font_size(font_size)
            .name_key(name),
    )
    .button;
    commands.entity(entity).insert(button).observe(
        move |_activate: On<Activate>,
              settings: Option<Res<ViewerSettings>>,
              keys: Option<Res<ButtonInput<KeyCode>>>,
              requests: Option<MessageWriter<SetHoverHeight>>| {
            let (Some(settings), Some(mut requests)) = (settings, requests) else {
                return;
            };
            let current = settings
                .store()
                .get_f32(SETTING_HOVER_HEIGHT)
                .unwrap_or(0.0);
            let step = button_step(keys.as_deref());
            requests.write(SetHoverHeight(button.height(current, step)));
        },
    );
}

/// The window's gallery / `ui_test` specimen: the live content, at a sample
/// height.
pub fn spawn_hover_height_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: ElementCx,
) -> Entity {
    let slider = spawn_hover_content(commands, parent, cx.font_size);
    commands.entity(slider).insert(SliderValue(SPECIMEN_HEIGHT));
    parent
}

#[cfg(test)]
mod tests {
    use bevy::prelude::*;
    use bevy::ui::InteractionDisabled;
    use pretty_assertions::assert_eq;
    use sl_viewer_settings::keys::hover_height::{
        SETTING_HOVER_AFFECTS_CAMERA, SETTING_HOVER_HEIGHT,
    };
    use sl_viewer_ui_widgets::settings_binding::SettingBinding;
    use sl_viewer_world_api::HoverHeightSupport;

    use super::{HoverButton, button_step, grey_hover_controls};

    /// The step follows the held keys, and each button goes its way by it.
    #[test]
    fn a_button_steps_by_the_held_keys() {
        let step_with = |key: Option<KeyCode>| {
            let mut keys = ButtonInput::<KeyCode>::default();
            if let Some(key) = key {
                keys.press(key);
            }
            button_step(Some(&keys))
        };
        for (key, want) in [
            (None, 0.01),
            (Some(KeyCode::AltLeft), 0.1),
            (Some(KeyCode::ShiftRight), 0.001),
            (Some(KeyCode::ControlLeft), 0.001),
        ] {
            assert!((step_with(key) - want).abs() < 1e-6, "{key:?}");
        }
        let heights = HoverButton::ALL.map(|button| button.height(0.5, 0.25).to_bits());
        assert_eq!(heights, [0.25_f32, 0.0, 0.75].map(f32::to_bits));
    }

    /// What sets a hover height is greyed until a region says it supports one,
    /// and again where one does not; the camera checkbox never is.
    #[test]
    fn controls_are_greyed_where_the_region_takes_no_height() {
        let mut app = App::new();
        app.init_resource::<HoverHeightSupport>();
        app.add_systems(Update, grey_hover_controls);
        let world = app.world_mut();
        let slider = world
            .spawn(SettingBinding::account(SETTING_HOVER_HEIGHT))
            .id();
        let button = world.spawn(HoverButton::Raise).id();
        let camera = world
            .spawn(SettingBinding::global(SETTING_HOVER_AFFECTS_CAMERA))
            .id();
        for (support, greyed) in [(None, true), (Some(true), false), (Some(false), true)] {
            app.insert_resource(HoverHeightSupport(support));
            app.update();
            let states = [slider, button, camera]
                .map(|entity| app.world().get::<InteractionDisabled>(entity).is_some());
            assert_eq!(states, [greyed, greyed, false], "{support:?}");
        }
    }
}
