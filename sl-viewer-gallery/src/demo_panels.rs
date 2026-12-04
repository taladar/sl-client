//! The **demo panels**: five hand-driven proof surfaces for the UI foundations,
//! each toggled by a function key over the gallery page.
//!
//! | Key | Panel | What it lets a person check by hand |
//! | --- | --- | --- |
//! | `F4` | [`text`] | bidi, grapheme editing, IME, colour emoji |
//! | `F5` | [`scaffold`] | tab order, live RTL mirroring, content-driven reflow |
//! | `F6` | [`i18n`] | runtime locale switch, plural / gender selection, number and date formats |
//! | `F7` | [`settings_binding`] | a widget writing a setting, and following one it did not write |
//! | `F8` | [`text_input`] | the numeric fields' rejection, read-only and disabled stances |
//!
//! Each was written as the foundation it exercises landed, and used to be
//! registered in that foundation's own plugin, so all five shipped in the
//! viewer — and in the two crates twenty-odd others depend on
//! (`viewer-audit-demo-panels-in-release`). They are specimens, not machinery,
//! and a specimen's home is here, beside the element gallery: the viewer binary
//! carries none of them now.
//!
//! # How a panel is shown
//!
//! Every panel root carries a [`DemoPanel`] naming its key and a
//! [`UiPanelShown`]; one system flips the latter, and the scaffold's
//! `apply_panel_visibility` does the hiding (flow, tab reachability and focus).
//! Each panel's environment variable starts it shown — a non-empty value — so a
//! gallery run can open on one without a key press.
//!
//! The panels hang off a [`DemoLayer`] rather than the [`UiRoot`] itself:
//! the gallery page fills the root's column, so a panel in that flow would open
//! *below* the page, off screen. The layer is an absolutely-positioned
//! full-window node that passes the pointer through wherever no panel is.

use bevy::prelude::*;

use crate::ui::{LogicalMargin, LogicalRect, UiPanelShown, UiRoot, UiScaffoldSystems, column};

pub mod i18n;
pub mod scaffold;
pub mod settings_binding;
pub mod text;
pub mod text_input;

/// Every panel's backdrop: nearly opaque, because a panel sits over the
/// gallery's dense page of text, which a lighter wash (the 0.7 the panels wore
/// over the viewer's world) lets bleed through every line.
const PANEL_BACKGROUND: Color = Color::srgba(0.04, 0.05, 0.07, 0.96);

/// A demo button's background.
const BUTTON_BACKGROUND: Color = Color::srgb(0.16, 0.19, 0.25);

/// A demo control's border. The keyboard focus ring is the shared outline the
/// skin draws on any focusable widget (`viewer-ui-focus-ring-visible`), not a
/// recolour of this border.
const CONTROL_BORDER: Color = Color::srgb(0.40, 0.50, 0.62);

/// Every panel's instruction-line font size, in logical pixels.
const TITLE_FONT_SIZE: f32 = 13.0;

/// The node the demo panels parent themselves to; see the
/// [module documentation](self) for why it is not the [`UiRoot`].
#[derive(Resource, Debug, Clone, Copy)]
pub struct DemoLayer(pub Entity);

/// The demo panels' startup work, as a set, so each panel orders its spawn
/// after the layer it parents to exists.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DemoPanelSystems {
    /// [`spawn_demo_layer`] has run: [`DemoLayer`] is inserted.
    SpawnLayer,
}

/// A demo panel's root node, and the key that shows and hides it.
#[derive(Component, Debug, Clone, Copy)]
pub struct DemoPanel {
    /// The key that toggles this panel.
    pub key: KeyCode,
}

/// All five demo panels, their shared layer and the one toggle system.
#[derive(Debug, Clone, Copy, Default)]
pub struct DemoPanelsPlugin;

impl Plugin for DemoPanelsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Startup,
            spawn_demo_layer
                .in_set(DemoPanelSystems::SpawnLayer)
                .after(UiScaffoldSystems::SpawnRoot),
        )
        .add_systems(Update, toggle_demo_panels)
        .add_plugins((
            text::TextDemoPlugin,
            scaffold::ScaffoldDemoPlugin,
            i18n::I18nDemoPlugin,
            settings_binding::SettingsBindingDemoPlugin,
            text_input::TextInputDemoPlugin,
        ));
    }
}

/// Startup: spawn the [`DemoLayer`] over the gallery page.
pub fn spawn_demo_layer(mut commands: Commands, root: Res<UiRoot>) {
    let layer = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                // As the root lays out: panels stack down the block axis and
                // hug their content on the inline one.
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Start,
                ..default()
            },
            // Above the page it overlays; a panel is the thing being looked at
            // while it is open.
            ZIndex(1),
            // The layer covers the page, so it must not take the pointer from
            // it. The panels on it block as any node does.
            Pickable::IGNORE,
            Name::new("demo-layer"),
            ChildOf(root.0),
        ))
        .id();
    commands.insert_resource(DemoLayer(layer));
}

/// Whether the panel `env` names starts shown: the variable is set and
/// non-empty.
fn starts_shown(env: &str) -> bool {
    std::env::var_os(env).is_some_and(|value| !value.is_empty())
}

/// The bundle every panel root is built from: a padded column of at most
/// `max_width`, inset `margin` from the layer's top-leading corner (logically,
/// so it mirrors under RTL), shown or hidden as `shown` says and toggled by
/// `key`.
fn panel_root(key: KeyCode, shown: bool, max_width: f32, margin: f32, gap: f32) -> impl Bundle {
    (
        Node {
            display: if shown { Display::Flex } else { Display::None },
            padding: UiRect::all(Val::Px(12.0)),
            // A bound, not a size: the panel is as wide as its content needs,
            // and wraps instead of overflowing when that is a lot.
            max_width: Val::Px(max_width),
            ..column(Val::Px(gap))
        },
        // Asymmetric and logical, so under RTL the panel sits in the other
        // corner with no code here knowing about it.
        LogicalMargin(LogicalRect {
            inline_start: Val::Px(margin),
            block_start: Val::Px(margin),
            ..LogicalRect::ZERO
        }),
        BackgroundColor(PANEL_BACKGROUND),
        UiPanelShown(shown),
        DemoPanel { key },
    )
}

/// Flip a panel's [`UiPanelShown`] when its key is pressed.
pub fn toggle_demo_panels(
    keyboard: Res<ButtonInput<KeyCode>>,
    mut panels: Query<(&DemoPanel, &mut UiPanelShown)>,
) {
    for (panel, mut shown) in &mut panels {
        if keyboard.just_pressed(panel.key) {
            shown.0 = !shown.0;
        }
    }
}

/// Run condition: the panel marked `M` is shown. Gates a panel's per-frame
/// refresh, which has nothing to show while the panel is hidden.
fn panel_shown<M: Component>(panels: Query<&UiPanelShown, With<M>>) -> bool {
    panels.iter().any(|shown| shown.0)
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce as _;
    use bevy::prelude::*;
    use pretty_assertions::assert_eq;

    use super::{
        DemoLayer, DemoPanel, panel_root, panel_shown, spawn_demo_layer, toggle_demo_panels,
    };
    use crate::ui::{UiDirection, UiPanelShown, UiRoot, spawn_ui_root};

    /// A boxed error so tests can use `?` instead of the disallowed
    /// `unwrap` / `expect`.
    type TestError = Box<dyn core::error::Error>;

    /// A marker for a test panel.
    #[derive(Component)]
    struct TestPanel;

    /// A panel's key flips its own visibility and leaves the others alone.
    #[test]
    fn a_key_toggles_only_its_own_panel() {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>()
            .add_systems(Update, toggle_demo_panels);
        let f4 = app
            .world_mut()
            .spawn(panel_root(KeyCode::F4, false, 100.0, 0.0, 0.0))
            .id();
        let f5 = app
            .world_mut()
            .spawn(panel_root(KeyCode::F5, true, 100.0, 0.0, 0.0))
            .id();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::F4);
        app.update();
        assert_eq!(
            app.world().get::<UiPanelShown>(f4),
            Some(&UiPanelShown(true))
        );
        assert_eq!(
            app.world().get::<UiPanelShown>(f5),
            Some(&UiPanelShown(true))
        );
        assert_eq!(
            app.world().get::<DemoPanel>(f4).map(|panel| panel.key),
            Some(KeyCode::F4)
        );
    }

    /// The run condition follows the marked panel's visibility.
    #[test]
    fn panel_shown_reads_the_marked_panel() -> Result<(), TestError> {
        let mut world = World::new();
        let panel = world
            .spawn((panel_root(KeyCode::F6, false, 100.0, 0.0, 0.0), TestPanel))
            .id();
        let shown = |world: &mut World| {
            world
                .run_system_once(panel_shown::<TestPanel>)
                .map_err(|error| format!("the condition did not run: {error:?}"))
        };
        assert!(!shown(&mut world)?, "a hidden panel is not shown");
        world
            .get_mut::<UiPanelShown>(panel)
            .ok_or("the panel has no UiPanelShown")?
            .0 = true;
        assert!(shown(&mut world)?, "a shown panel is shown");
        Ok(())
    }

    /// The layer hangs off the root, out of its flow, and lets the pointer
    /// through to the page beneath.
    #[test]
    fn the_layer_overlays_the_root_without_taking_the_pointer() -> Result<(), TestError> {
        let mut app = App::new();
        app.insert_resource(UiDirection::Ltr)
            .add_systems(Startup, (spawn_ui_root, spawn_demo_layer).chain());
        app.update();
        let root = app.world().get_resource::<UiRoot>().ok_or("no UiRoot")?.0;
        let layer = app
            .world()
            .get_resource::<DemoLayer>()
            .ok_or("no DemoLayer")?
            .0;
        assert_eq!(
            app.world().get::<ChildOf>(layer).map(ChildOf::parent),
            Some(root)
        );
        let node = app
            .world()
            .get::<Node>(layer)
            .ok_or("the layer has no Node")?;
        assert_eq!(node.position_type, PositionType::Absolute);
        assert_eq!(
            app.world().get::<Pickable>(layer).copied(),
            Some(Pickable::IGNORE)
        );
        Ok(())
    }
}
