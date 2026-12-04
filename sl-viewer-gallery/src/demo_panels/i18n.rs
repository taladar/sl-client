//! The `F6` **internationalisation** panel (`viewer-i18n-fluent-scaffold`): a
//! live consumer of the whole i18n API, driven by hand.
//!
//! It switches locale at runtime — proving the bundle rebuild, the direction
//! flip and the ellipsis refresh — and drives [`Translator::format`] with a live
//! count and gender, proving typed arguments and per-locale plural and gender
//! selection. The number, currency, decimal, date and parse lines show the
//! locale's formatting conventions.
//!
//! `SL_VIEWER_I18N_DEMO` starts it shown.

use bevy::ecs::observer::IntoEntityObserver;
use bevy::input_focus::tab_navigation::TabIndex;
use bevy::prelude::*;
use bevy::ui_widgets::{Activate, Button};
use sl_l10n::{CivilDateTime, DateTimeLength, DateTimeStyle};

use super::{
    BUTTON_BACKGROUND, CONTROL_BORDER, DemoLayer, DemoPanelSystems, panel_root, panel_shown,
    starts_shown,
};
use crate::i18n::{LocaleSwitch, TransArgs, Translator, UiLocale};
use crate::skin::text_role;
use crate::ui::row;
use crate::ui_font::UiFont;
use sl_viewer_ui_core::skin_palette::SkinPalette;

/// The key that toggles the panel.
const TOGGLE_KEY: KeyCode = KeyCode::F6;

/// The environment variable that starts the panel shown.
const SHOWN_ENV: &str = "SL_VIEWER_I18N_DEMO";

/// The counts the panel cycles through, chosen to land in a different CLDR
/// plural category: `1` is `one`, `2` is `few` in Polish / `two` in Arabic, `5`
/// is `many` in Polish, `0` is `many` in Polish / `zero` in Arabic.
const COUNTS: [i64; 5] = [1, 2, 5, 22, 0];

/// The name inserted into the `greeting` string — never translated, only placed.
const NAME: &str = "Ada";

/// The panel's inset from the layer's top-leading corner, clear of the `F4` /
/// `F5` panels.
const PANEL_MARGIN: f32 = 130.0;

/// The widest the panel gets, in logical pixels.
const MAX_WIDTH: f32 = 460.0;

/// The panel's text — the primary role.
const TEXT_COLOR: Color = SkinPalette::FALLBACK.text_primary;

/// The panel's text size, in logical pixels.
const FONT_SIZE: f32 = 15.0;

/// The count the grouping line formats, big enough to show the locale's
/// grouping separator (and, in Polish, the minimum-grouping rule).
const NUMBER: i64 = 1_234_567;

/// The L$ balance the currency line formats.
const BALANCE: i64 = 2_048_576;

/// A coordinate-style fractional value the panel formats to two places, to show
/// the locale's decimal mark (a dot in English, a comma in German / Polish).
const COORDINATE: f64 = 128.75;

/// The date-time the panel formats, showing the locale's field order and digits.
const WHEN: CivilDateTime = CivilDateTime {
    year: 2026,
    month: 7,
    day: 19,
    hour: 14,
    minute: 30,
    second: 5,
};

/// Which of [`COUNTS`] the plural line is currently showing.
#[derive(Resource, Debug, Clone, Copy, Default)]
struct DemoCount(usize);

impl DemoCount {
    /// The current count value. The index is kept in range by
    /// [`next`](Self::next), so the fallback is unreachable defensive code that
    /// keeps this off the indexing / panic path.
    fn value(self) -> i64 {
        COUNTS.get(self.0).copied().unwrap_or(0)
    }

    /// Advance to the next count, wrapping without arithmetic that can overflow
    /// or index out of range.
    const fn next(&mut self) {
        let advanced = self.0.saturating_add(1);
        self.0 = if advanced < COUNTS.len() { advanced } else { 0 };
    }
}

/// Which gender the `friend-status` selector is currently showing.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
enum DemoGender {
    /// Selector key `female`.
    #[default]
    Female,
    /// Selector key `male`.
    Male,
    /// Selector key `other` (also the `*` default branch).
    Other,
}

impl DemoGender {
    /// The Fluent selector key this gender passes as the `$gender` argument.
    const fn key(self) -> &'static str {
        match self {
            Self::Female => "female",
            Self::Male => "male",
            Self::Other => "other",
        }
    }

    /// The next gender in the cycle.
    const fn next(self) -> Self {
        match self {
            Self::Female => Self::Male,
            Self::Male => Self::Other,
            Self::Other => Self::Female,
        }
    }
}

/// A marker on the panel's root node.
#[derive(Component, Debug, Clone, Copy)]
pub struct I18nDemoRoot;

/// Which live line of the panel a `Text` node is, so one system rewrites them
/// all.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum I18nDemoLine {
    /// The panel title (`i18n-demo-title`).
    Title,
    /// The locale-switch button, naming the active locale in its own script.
    LocaleButton,
    /// The layout direction and the resolved truncation ellipsis.
    Conventions,
    /// The `greeting` string with the inserted name.
    Greeting,
    /// The `items-selected` plural line at the live count.
    Plural,
    /// The count-cycle button.
    CountButton,
    /// The `friend-status` gender line.
    Gender,
    /// The gender-cycle button.
    GenderButton,
    /// A grouped integer (an object / item count).
    Number,
    /// A grouped L$ balance.
    Currency,
    /// A fractional value (a coordinate) — the decimal mark.
    Coordinate,
    /// A formatted date + time.
    DateTime,
    /// The locale-formatted coordinate parsed back to its canonical value — the
    /// input-parsing path (a localized float field reads `128,75` as `128.75`).
    ParseRoundTrip,
}

/// The `F6` internationalisation panel.
#[derive(Debug, Default, Clone, Copy)]
pub struct I18nDemoPlugin;

impl Plugin for I18nDemoPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<DemoCount>()
            .init_resource::<DemoGender>()
            .add_systems(Startup, setup_i18n_demo.after(DemoPanelSystems::SpawnLayer))
            // Gated on visibility: the rebuild recomputes over a dozen
            // translated and formatted lines (profiled at 0.1–2.9 ms of frame
            // time) only to discard them against the change guard while nothing
            // is on screen.
            .add_systems(
                Update,
                update_i18n_demo_text.run_if(panel_shown::<I18nDemoRoot>),
            );
    }
}

/// Startup: spawn the panel on the [`DemoLayer`].
fn setup_i18n_demo(mut commands: Commands, layer: Res<DemoLayer>) {
    let panel = commands
        .spawn((
            panel_root(
                TOGGLE_KEY,
                starts_shown(SHOWN_ENV),
                MAX_WIDTH,
                PANEL_MARGIN,
                6.0,
            ),
            I18nDemoRoot,
            ChildOf(layer.0),
        ))
        .id();
    for line in [
        I18nDemoLine::Title,
        I18nDemoLine::Conventions,
        I18nDemoLine::Greeting,
        I18nDemoLine::Plural,
        I18nDemoLine::Gender,
        I18nDemoLine::Number,
        I18nDemoLine::Currency,
        I18nDemoLine::Coordinate,
        I18nDemoLine::DateTime,
        I18nDemoLine::ParseRoundTrip,
    ] {
        commands.spawn((live_line(line), ChildOf(panel)));
    }
    // The buttons flow in text order, so they swap ends under RTL with no code
    // here saying so; they wrap rather than overflow when a label runs long.
    let buttons = commands
        .spawn((
            Node {
                flex_wrap: FlexWrap::Wrap,
                row_gap: Val::Px(6.0),
                ..row(Val::Px(6.0))
            },
            ChildOf(panel),
        ))
        .id();
    demo_button(
        &mut commands,
        buttons,
        1,
        I18nDemoLine::LocaleButton,
        cycle_locale,
    );
    demo_button(
        &mut commands,
        buttons,
        2,
        I18nDemoLine::CountButton,
        cycle_count,
    );
    demo_button(
        &mut commands,
        buttons,
        3,
        I18nDemoLine::GenderButton,
        cycle_gender,
    );
}

/// One of the panel's live text lines; its words come from
/// [`update_i18n_demo_text`].
fn live_line(line: I18nDemoLine) -> impl Bundle {
    (
        Text::default(),
        UiFont::Sans.at(FONT_SIZE),
        text_role(TEXT_COLOR),
        line,
    )
}

/// Spawn one focusable button, its live label carried on an [`I18nDemoLine`]
/// child, wired to `on_activate`.
fn demo_button<M>(
    commands: &mut Commands,
    parent: Entity,
    tab_index: i32,
    line: I18nDemoLine,
    on_activate: impl IntoEntityObserver<M>,
) {
    commands
        .spawn((
            Button,
            TabIndex(tab_index),
            Node {
                padding: UiRect::axes(Val::Px(10.0), Val::Px(5.0)),
                border: UiRect::all(Val::Px(2.0)),
                ..default()
            },
            BorderColor::all(CONTROL_BORDER),
            BackgroundColor(BUTTON_BACKGROUND),
            ChildOf(parent),
        ))
        .with_child(live_line(line))
        .observe(on_activate);
}

/// Observer: advance the active locale one step around its cycle.
fn cycle_locale(_activate: On<Activate>, mut locale: LocaleSwitch) {
    locale.cycle();
}

/// Observer: advance the plural count.
fn cycle_count(_activate: On<Activate>, mut count: ResMut<DemoCount>) {
    count.next();
}

/// Observer: advance the gender selector.
fn cycle_gender(_activate: On<Activate>, mut gender: ResMut<DemoGender>) {
    *gender = gender.next();
}

/// Rewrite the panel's live lines from the [`Translator`] and the current
/// state — the one place the i18n API is exercised whole against a running app.
fn update_i18n_demo_text(
    translator: Translator,
    locale: Res<UiLocale>,
    count: Res<DemoCount>,
    gender: Res<DemoGender>,
    mut lines: Query<(&I18nDemoLine, &mut Text)>,
) {
    for (line, mut text) in &mut lines {
        let next = match line {
            I18nDemoLine::Title => translator.get("i18n-demo-title"),
            I18nDemoLine::LocaleButton => {
                format!("Locale (F6): {}", translator.get("language-name"))
            }
            I18nDemoLine::Conventions => {
                let dir = if locale.direction.is_rtl() {
                    "RTL"
                } else {
                    "LTR"
                };
                format!("Direction: {dir}   Ellipsis: {}", locale.ellipsis)
            }
            I18nDemoLine::Greeting => {
                translator.format("greeting", &TransArgs::new().text("name", NAME))
            }
            I18nDemoLine::Plural => translator.format(
                "items-selected",
                &TransArgs::new().int("count", count.value()),
            ),
            I18nDemoLine::CountButton => format!("Count: {}", count.value()),
            I18nDemoLine::Gender => translator.format(
                "friend-status",
                &TransArgs::new().text("gender", gender.key()),
            ),
            I18nDemoLine::GenderButton => format!("Gender: {}", gender.key()),
            I18nDemoLine::Number => format!("Number: {}", translator.integer(NUMBER)),
            I18nDemoLine::Currency => format!("Balance: {}", translator.currency_l(BALANCE)),
            I18nDemoLine::Coordinate => {
                format!("Position X: {}", translator.decimal(COORDINATE, 2))
            }
            I18nDemoLine::DateTime => format!(
                "When: {}",
                translator.datetime(WHEN, DateTimeStyle::DateTime, DateTimeLength::Medium)
            ),
            I18nDemoLine::ParseRoundTrip => {
                // Format the coordinate for the locale, then parse that localized
                // text back — the input-field path. The parsed value is the same
                // canonical number regardless of locale.
                let localized = translator.decimal(COORDINATE, 2);
                let parsed = translator
                    .parse_number(&localized)
                    .map_or_else(|| "?".to_owned(), |value| format!("{value}"));
                format!("Parse: {localized} → {parsed}")
            }
        };
        if text.0 != next {
            text.0 = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{COUNTS, DemoCount, DemoGender};

    /// The count cycle visits every count once and wraps to the first.
    #[test]
    fn the_count_cycle_visits_every_count_and_wraps() {
        let mut count = DemoCount::default();
        let mut seen = Vec::new();
        for _step in 0..COUNTS.len() {
            seen.push(count.value());
            count.next();
        }
        assert_eq!(seen, COUNTS.to_vec());
        assert_eq!(
            Some(count.value()),
            COUNTS.first().copied(),
            "the cycle wraps to the start"
        );
    }

    /// The gender cycle is total and closes after three steps.
    #[test]
    fn the_gender_cycle_closes() {
        let start = DemoGender::default();
        let keys: Vec<&str> = core::iter::successors(Some(start), |gender| Some(gender.next()))
            .take(3)
            .map(DemoGender::key)
            .collect();
        assert_eq!(keys, vec!["female", "male", "other"]);
        assert_eq!(start.next().next().next(), start);
    }
}
