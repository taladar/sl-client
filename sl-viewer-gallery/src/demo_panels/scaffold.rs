//! The `F5` **UI scaffold** panel (`viewer-ui-widget-scaffold`): the thing that
//! makes the scaffold's four claims falsifiable by hand.
//!
//! - **Tab navigation works.** Three `bevy_ui_widgets` buttons carry a
//!   `TabIndex`; `Tab` / `Shift+Tab` cycle them, `Enter` / `Space` activate the
//!   focused one. Three, not two: with two stops a cycle is its own reverse, so
//!   neither order nor direction is observable.
//! - **RTL mirroring works, live.** The direction button flips [`UiDirection`] at
//!   runtime, so the whole tree re-mirrors — the claim downstream panels rely on
//!   when a locale changes.
//! - **Logical boxes mirror.** The sample label's accent bar and hanging indent
//!   are asymmetric, so which side they land on is visible at a glance.
//! - **Layout is content-driven.** The label button swaps the sample text
//!   between short and long, and the size button steps its font size; the panel
//!   regrows around both with no size to update.
//!
//! `SL_VIEWER_UI_DEMO` starts it shown.

use bevy::input_focus::tab_navigation::TabIndex;
use bevy::prelude::*;
use bevy::ui_widgets::{Activate, Button};

use super::{
    BUTTON_BACKGROUND, CONTROL_BORDER, DemoLayer, DemoPanelSystems, TITLE_FONT_SIZE, panel_root,
    starts_shown,
};
use crate::skin::text_role;
use crate::ui::{LogicalBorder, LogicalPadding, LogicalRect, UiDirection, row};
use crate::ui_font::UiFont;
use sl_viewer_ui_core::skin_palette::SkinPalette;

/// The key that toggles the panel.
const TOGGLE_KEY: KeyCode = KeyCode::F5;

/// The environment variable that starts the panel shown.
const SHOWN_ENV: &str = "SL_VIEWER_UI_DEMO";

/// The panel's inset from the layer's top-leading corner, in logical pixels.
const PANEL_MARGIN: f32 = 90.0;

/// The widest the panel gets, in logical pixels: the long sample wraps here, and
/// the panel is narrower than this while the short one shows.
const MAX_WIDTH: f32 = 560.0;

/// The width, in logical pixels, of the sample label's leading accent bar.
const ACCENT_BAR_WIDTH: f32 = 4.0;

/// The sample label's hanging indent, in logical pixels: a wide leading padding
/// against a narrow trailing one, so the asymmetry is unmistakable when it
/// mirrors.
const HANGING_INDENT: f32 = 24.0;

/// The one-line instruction shown above the panel's controls.
const TITLE: &str = "UI scaffold demo (F5) - Tab / Shift+Tab walk the three buttons in \
     order; Enter or Space activates the focused one. Flip the direction and watch the panel, the \
     button order and the accent bar all mirror; grow the text or the label and watch the panel \
     reflow around it.";

/// The sample label's short text.
const SAMPLE_SHORT: &str = "A short label.";

/// The sample label's long text — long enough to wrap inside the panel's
/// `max_width`, so the panel visibly regrows around it.
const SAMPLE_LONG: &str = "A much longer label, of the length a translated string reaches when the \
     original was written in English and measured once, which is exactly the case a fixed pixel \
     rect gets wrong.";

/// The panel's text — the primary role.
const TEXT_COLOR: Color = SkinPalette::FALLBACK.text_primary;

/// The sample label's leading accent bar.
const ACCENT_COLOR: Color = Color::srgb(0.36, 0.72, 0.98);

/// Whether the sample label is currently showing its long text.
#[derive(Resource, Debug, Clone, Copy, Default)]
struct SampleIsLong(bool);

/// The size the panel's own text is set at, cycled by its third button.
///
/// A step on the same cross-cutting claim as the label-length swap, from the
/// other side: a panel must reflow around a **font-size** change as readily as
/// around a longer string, because the two break a fixed pixel rect the same
/// way.
///
/// An enum of named steps rather than an index into a table of sizes: the cycle
/// is then total and needs no arithmetic or bounds check to advance.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
enum DemoTextSize {
    /// The resting size.
    #[default]
    Medium,
    /// Large enough that the button row outgrows the panel and wraps.
    Large,
    /// Large enough to be obviously wrong for a fixed rect.
    Huge,
    /// Back down the other side of the cycle.
    Small,
}

impl DemoTextSize {
    /// This step, in logical pixels.
    const fn px(self) -> f32 {
        match self {
            Self::Small => 11.0,
            Self::Medium => 15.0,
            Self::Large => 22.0,
            Self::Huge => 30.0,
        }
    }

    /// The next step in the cycle.
    const fn next(self) -> Self {
        match self {
            Self::Medium => Self::Large,
            Self::Large => Self::Huge,
            Self::Huge => Self::Small,
            Self::Small => Self::Medium,
        }
    }

    /// This step's button label.
    const fn label(self) -> &'static str {
        match self {
            Self::Small => "Text: 11 px",
            Self::Medium => "Text: 15 px",
            Self::Large => "Text: 22 px",
            Self::Huge => "Text: 30 px",
        }
    }
}

/// A marker on the panel's root node.
#[derive(Component, Debug, Clone, Copy)]
pub struct ScaffoldDemoRoot;

/// A marker on the panel's buttons, so a test can find them.
#[derive(Component, Debug, Clone, Copy)]
struct ScaffoldDemoButton;

/// Which of the panel's four pieces of live text a `Text` node is.
///
/// One marker carrying a discriminant rather than four marker components, so
/// [`update_scaffold_demo_text`] is a single query instead of four mutually
/// `Without`-filtered ones over the same `&mut Text`.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum ScaffoldDemoText {
    /// The direction button's label, reporting the live [`UiDirection`].
    DirectionButton,
    /// The length button's label, reporting the live [`SampleIsLong`].
    LengthButton,
    /// The size button's label, reporting the live [`DemoTextSize`].
    SizeButton,
    /// The sample label whose length the length button swaps.
    Sample,
}

/// The `F5` UI scaffold panel.
#[derive(Debug, Default, Clone, Copy)]
pub struct ScaffoldDemoPlugin;

impl Plugin for ScaffoldDemoPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SampleIsLong>()
            .init_resource::<DemoTextSize>()
            .add_systems(
                Startup,
                setup_scaffold_demo.after(DemoPanelSystems::SpawnLayer),
            )
            .add_systems(Update, update_scaffold_demo_text);
    }
}

/// Startup: spawn the panel on the [`DemoLayer`].
fn setup_scaffold_demo(mut commands: Commands, layer: Res<DemoLayer>) {
    commands
        .spawn((
            panel_root(
                TOGGLE_KEY,
                starts_shown(SHOWN_ENV),
                MAX_WIDTH,
                PANEL_MARGIN,
                8.0,
            ),
            ScaffoldDemoRoot,
            ChildOf(layer.0),
        ))
        .with_children(|panel| {
            panel.spawn((
                Text::new(TITLE),
                UiFont::Sans.at(TITLE_FONT_SIZE),
                text_role(TEXT_COLOR),
            ));
            // A `row`, so the buttons flow in text order: under RTL they swap
            // ends with no code here saying so. It wraps rather than overflowing
            // once the text size outgrows the panel, and `row_gap` (the space
            // *between* wrapped lines) is the one gap `row`'s own `column_gap`
            // cannot mean.
            panel
                .spawn(Node {
                    flex_wrap: FlexWrap::Wrap,
                    row_gap: Val::Px(8.0),
                    ..row(Val::Px(8.0))
                })
                .with_children(|buttons| {
                    buttons
                        .spawn(demo_button(1))
                        .with_child(live_text(ScaffoldDemoText::DirectionButton))
                        .observe(flip_ui_direction);
                    buttons
                        .spawn(demo_button(2))
                        .with_child(live_text(ScaffoldDemoText::LengthButton))
                        .observe(flip_sample_length);
                    buttons
                        .spawn(demo_button(3))
                        .with_child(live_text(ScaffoldDemoText::SizeButton))
                        .observe(cycle_text_size);
                });
            // The decoration goes on a container and the text is a plain child —
            // do not collapse the two back together. Padding or a border applied
            // *directly* to a `Text` node makes `bevy_ui`'s text measure resolve
            // the wrong available width: it came out 12 logical px too wide (the
            // trailing padding plus the border), which cost the wrap one line, so
            // the node was laid out one line shorter than the text it drew and
            // the last line's descenders hung out below the panel. Decorating a
            // container rather than a text run is the right structure anyway — a
            // text run is not a box.
            panel
                .spawn((
                    Node::default(),
                    // An accent bar on the leading edge only — a border on one
                    // side, which is exactly the kind of thing a physical
                    // `UiRect::left` would silently strand on the wrong side of
                    // an RTL layout.
                    LogicalBorder(LogicalRect {
                        inline_start: Val::Px(ACCENT_BAR_WIDTH),
                        ..LogicalRect::ZERO
                    }),
                    // A hanging indent: wide on the leading side, narrow elsewhere.
                    LogicalPadding(LogicalRect {
                        inline_start: Val::Px(HANGING_INDENT),
                        ..LogicalRect::axes(Val::Px(8.0), Val::Px(4.0))
                    }),
                    BorderColor::all(ACCENT_COLOR),
                ))
                .with_child(live_text(ScaffoldDemoText::Sample));
        });
}

/// One of the panel's live text nodes, at the resting size; its words come from
/// [`update_scaffold_demo_text`].
fn live_text(which: ScaffoldDemoText) -> impl Bundle {
    (
        Text::default(),
        UiFont::Sans.at(DemoTextSize::default().px()),
        text_role(TEXT_COLOR),
        which,
    )
}

/// The bundle shared by the panel's buttons: a headless `bevy_ui_widgets`
/// button that is focusable at `tab_index`, sized to its label.
fn demo_button(tab_index: i32) -> impl Bundle {
    (
        Button,
        TabIndex(tab_index),
        ScaffoldDemoButton,
        Node {
            padding: UiRect::axes(Val::Px(10.0), Val::Px(5.0)),
            border: UiRect::all(Val::Px(2.0)),
            ..default()
        },
        BorderColor::all(CONTROL_BORDER),
        BackgroundColor(BUTTON_BACKGROUND),
    )
}

/// Observer: flip [`UiDirection`] when the direction button is activated —
/// clicked, or `Enter` / `Space` while it holds focus. The whole tree
/// re-mirrors from this one write, which is the claim the scaffold makes.
fn flip_ui_direction(_activate: On<Activate>, mut direction: ResMut<UiDirection>) {
    *direction = match *direction {
        UiDirection::Ltr => UiDirection::Rtl,
        UiDirection::Rtl => UiDirection::Ltr,
    };
}

/// Observer: swap the sample label between its short and long text, so the panel
/// visibly regrows around content it was never sized for.
fn flip_sample_length(_activate: On<Activate>, mut long: ResMut<SampleIsLong>) {
    long.0 = !long.0;
}

/// Observer: step the panel's text size, so the panel — and, at the larger
/// steps, the button row that wraps — reflows around type it was never measured
/// for.
fn cycle_text_size(_activate: On<Activate>, mut size: ResMut<DemoTextSize>) {
    *size = size.next();
}

/// Keep the panel's live text in step with the state it reports: each button
/// says what it currently is, the sample label shows the text the length button
/// selected, and all four are set at the size the size button selected.
///
/// Text and size are one system because they are one query over the same
/// `&mut Text` entities, and both are why the panel reflows.
fn update_scaffold_demo_text(
    direction: Res<UiDirection>,
    long: Res<SampleIsLong>,
    size: Res<DemoTextSize>,
    mut texts: Query<(&mut Text, &mut TextFont, &ScaffoldDemoText)>,
) {
    if !direction.is_changed() && !long.is_changed() && !size.is_changed() {
        return;
    }
    let font_size = FontSize::Px(size.px());
    for (mut text, mut font, which) in &mut texts {
        let wanted = match *which {
            ScaffoldDemoText::DirectionButton if direction.is_rtl() => "Direction: RTL",
            ScaffoldDemoText::DirectionButton => "Direction: LTR",
            ScaffoldDemoText::LengthButton if long.0 => "Label: long",
            ScaffoldDemoText::LengthButton => "Label: short",
            ScaffoldDemoText::SizeButton => size.label(),
            ScaffoldDemoText::Sample if long.0 => SAMPLE_LONG,
            ScaffoldDemoText::Sample => SAMPLE_SHORT,
        };
        if text.0 != wanted {
            wanted.clone_into(&mut text.0);
        }
        if font.font_size != font_size {
            font.font_size = font_size;
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::input_focus::tab_navigation::TabIndex;
    use bevy::prelude::*;
    use pretty_assertions::assert_eq;

    use super::{
        DemoTextSize, SAMPLE_LONG, SAMPLE_SHORT, SampleIsLong, ScaffoldDemoButton,
        ScaffoldDemoRoot, ScaffoldDemoText, setup_scaffold_demo, update_scaffold_demo_text,
    };
    use crate::demo_panels::{DemoLayer, spawn_demo_layer};
    use crate::ui::{UiDirection, spawn_ui_root};

    /// A boxed error so tests can use `?` instead of the disallowed
    /// `unwrap` / `expect`.
    type TestError = Box<dyn core::error::Error>;

    /// An app holding the panel on its layer, with the live-text system.
    fn app() -> App {
        let mut app = App::new();
        app.insert_resource(UiDirection::Ltr)
            .init_resource::<SampleIsLong>()
            .init_resource::<DemoTextSize>()
            .add_systems(
                Startup,
                (spawn_ui_root, spawn_demo_layer, setup_scaffold_demo).chain(),
            )
            .add_systems(Update, update_scaffold_demo_text);
        app.update();
        app
    }

    /// The text of the live node `which`.
    fn live_text(app: &mut App, which: ScaffoldDemoText) -> Option<String> {
        let mut texts = app.world_mut().query::<(&Text, &ScaffoldDemoText)>();
        texts
            .iter(app.world())
            .find(|(_, kind)| **kind == which)
            .map(|(text, _)| text.0.clone())
    }

    /// The text-size cycle visits every step and closes: four `next`s return to
    /// the start, no step repeats, and no two steps are the same size. A cycle
    /// written as an index into a size table could silently skip or repeat a
    /// step; the enum cannot, and this is what says so.
    #[test]
    fn the_text_size_cycle_visits_every_step_and_closes() {
        let mut size = DemoTextSize::default();
        let mut steps = Vec::new();
        for _step in 0..4 {
            steps.push(size);
            size = size.next();
        }
        assert_eq!(
            size,
            DemoTextSize::default(),
            "four steps must close the cycle"
        );

        let mut distinct = steps.clone();
        distinct.dedup();
        assert_eq!(
            distinct.len(),
            4,
            "the cycle must not repeat a step: {steps:?}"
        );

        // Compared as bits, so distinctness is exact and no float comparison is
        // involved.
        let mut sizes: Vec<u32> = steps.iter().map(|step| step.px().to_bits()).collect();
        sizes.sort_unstable();
        sizes.dedup();
        assert_eq!(
            sizes.len(),
            4,
            "every step must be a distinct size: {steps:?}"
        );
    }

    /// The panel offers three tab stops, at consecutive indices, and hangs off
    /// the demo layer.
    ///
    /// Three is the point, not two: with only two focusable nodes a cycle is its
    /// own reverse, so `Tab` and `Shift+Tab` are indistinguishable and neither
    /// order nor direction is observable.
    #[test]
    fn the_panel_offers_three_ordered_tab_stops() -> Result<(), TestError> {
        let mut app = app();
        let mut state = app
            .world_mut()
            .query_filtered::<&TabIndex, With<ScaffoldDemoButton>>();
        let mut indices: Vec<i32> = state.iter(app.world()).map(|index| index.0).collect();
        indices.sort_unstable();
        assert_eq!(indices, vec![1, 2, 3], "three distinct, ordered stops");

        let layer = app
            .world()
            .get_resource::<DemoLayer>()
            .ok_or("no DemoLayer")?
            .0;
        let mut panels = app
            .world_mut()
            .query_filtered::<&ChildOf, With<ScaffoldDemoRoot>>();
        assert_eq!(
            panels.single(app.world()).map(ChildOf::parent).ok(),
            Some(layer),
            "the panel must hang off the demo layer"
        );
        Ok(())
    }

    /// The live text reports the state it shows, and follows a change to it.
    #[test]
    fn the_live_text_follows_direction_and_length() {
        let mut app = app();
        assert_eq!(
            live_text(&mut app, ScaffoldDemoText::DirectionButton).as_deref(),
            Some("Direction: LTR")
        );
        assert_eq!(
            live_text(&mut app, ScaffoldDemoText::Sample).as_deref(),
            Some(SAMPLE_SHORT)
        );
        app.insert_resource(UiDirection::Rtl)
            .insert_resource(SampleIsLong(true));
        app.update();
        assert_eq!(
            live_text(&mut app, ScaffoldDemoText::DirectionButton).as_deref(),
            Some("Direction: RTL")
        );
        assert_eq!(
            live_text(&mut app, ScaffoldDemoText::Sample).as_deref(),
            Some(SAMPLE_LONG)
        );
    }
}
