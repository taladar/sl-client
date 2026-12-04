//! The `F8` **text input** panel (`viewer-ui-text-input-widget`): one labelled
//! row per field kind and stance, for the behaviour no headless test can judge.
//!
//! The numeric fields reject a bad character as it is typed and revert a bad
//! arrangement, with a live read-out of what `TextInputKind::parse` makes of
//! the text; the single-line field scrolls, the multi-line one wraps; the
//! read-only field selects and copies but never changes, and the disabled one
//! takes nothing — including the double-click selection flash it must not
//! show. The IME works in all of them.
//!
//! `SL_VIEWER_TEXT_INPUT_DEMO` starts it shown.

use bevy::prelude::*;
use bevy::text::EditableText;
use sl_viewer_ui_widgets::ui_text_input::{
    MULTILINE_MAX_WIDTH, SAMPLE_TEXT, TextInputKind, TextInputSpec, TextInputValue,
    spawn_text_input,
};

use super::{DemoLayer, DemoPanelSystems, TITLE_FONT_SIZE, panel_root, panel_shown, starts_shown};
use crate::ui::row;
use crate::ui_font::UiFont;
use sl_viewer_ui_core::skin_palette::SkinPalette;

/// The key that toggles the panel.
const TOGGLE_KEY: KeyCode = KeyCode::F8;

/// The environment variable that starts the panel shown.
const SHOWN_ENV: &str = "SL_VIEWER_TEXT_INPUT_DEMO";

/// The panel's inset from the layer's top-leading corner, in logical pixels.
const PANEL_MARGIN: f32 = 90.0;

/// A row's label font size, in logical pixels.
const LABEL_FONT_SIZE: f32 = 14.0;

/// The panel's instruction line — the primary role.
const TITLE_COLOR: Color = SkinPalette::FALLBACK.text_primary;

/// A row's label — the muted role.
const LABEL_COLOR: Color = SkinPalette::FALLBACK.text_muted;

/// The one-line instruction shown above the fields.
const TITLE: &str = "Text-input demo (F8) - Tab between the fields and type / use your IME. \
     The numeric fields reject a bad character as you type, and revert a bad arrangement (a \
     second '.', a misplaced '-'); the single-line field scrolls, the multi-line one wraps. The \
     read-only field can be selected and copied (Ctrl+C) but never typed into; the disabled one \
     takes nothing at all, and must not flash a selection when double-clicked.";

/// What a numeric read-out shows while the text is not (yet) a number.
const INCOMPLETE: &str = "= (incomplete)";

/// Which stance a row's field is spawned in — the hand-testable half of the
/// read-only / disabled split, which no headless test can check the *look* of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stance {
    /// An ordinary editable field.
    Editable,
    /// Greyed, selectable, copyable, unchangeable.
    ReadOnly,
    /// Greyed and inert ([`InteractionDisabled`](bevy::ui::InteractionDisabled)).
    Disabled,
}

/// A marker on the panel's root node.
#[derive(Component, Debug, Clone, Copy)]
pub struct TextInputDemoRoot;

/// A live read-out beside a numeric field, showing what
/// [`TextInputKind::parse`] currently makes of the field's text — the value, or
/// [`INCOMPLETE`] for an intermediate state that is not a number yet.
#[derive(Component, Debug, Clone, Copy)]
struct ValueReadout {
    /// The field whose value this read-out parses.
    field: Entity,
    /// The field's kind, so the read-out parses it the same way the field
    /// validates it.
    kind: TextInputKind,
}

/// The `F8` text input panel. The widget's runtime half is `TextInputPlugin`'s,
/// which the gallery adds for its specimens.
#[derive(Debug, Default, Clone, Copy)]
pub struct TextInputDemoPlugin;

impl Plugin for TextInputDemoPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Startup,
            setup_text_input_demo.after(DemoPanelSystems::SpawnLayer),
        )
        .add_systems(
            Update,
            update_value_readouts.run_if(panel_shown::<TextInputDemoRoot>),
        );
    }
}

/// Startup: spawn the panel — a title over one labelled row per field kind and
/// stance — on the [`DemoLayer`].
fn setup_text_input_demo(mut commands: Commands, layer: Res<DemoLayer>) {
    let panel = commands
        .spawn((
            panel_root(
                TOGGLE_KEY,
                starts_shown(SHOWN_ENV),
                MULTILINE_MAX_WIDTH + 80.0,
                PANEL_MARGIN,
                8.0,
            ),
            TextInputDemoRoot,
            ChildOf(layer.0),
        ))
        .with_child((
            Text::new(TITLE),
            UiFont::Sans.at(TITLE_FONT_SIZE),
            TextColor(TITLE_COLOR),
        ))
        .id();

    // One labelled row per kind, tab-ordered top to bottom. The multi-line field
    // is prefilled with prose; the numeric ones with valid sample values.
    let rows = [
        ("Single line", TextInputKind::Line, "", Stance::Editable),
        (
            "Multi line",
            TextInputKind::Multiline,
            SAMPLE_TEXT,
            Stance::Editable,
        ),
        (
            "Float (+/-)",
            TextInputKind::Float,
            "-3.5",
            Stance::Editable,
        ),
        (
            "Integer (+/-)",
            TextInputKind::Integer,
            "-42",
            Stance::Editable,
        ),
        (
            "Positive integer",
            TextInputKind::NonNegativeInteger,
            "128",
            Stance::Editable,
        ),
        (
            "Read-only",
            TextInputKind::Line,
            SAMPLE_TEXT,
            Stance::ReadOnly,
        ),
        (
            "Disabled",
            TextInputKind::Line,
            SAMPLE_TEXT,
            Stance::Disabled,
        ),
    ];
    for (index, (label, kind, initial, stance)) in rows.into_iter().enumerate() {
        let tab_index = i32::try_from(index).unwrap_or(0);
        spawn_row(
            &mut commands,
            panel,
            label,
            kind,
            initial,
            tab_index,
            stance,
        );
    }
}

/// Spawn one labelled row: the label beside a field of `kind` in `stance`,
/// prefilled with `initial` and slotted at `tab_index` in the panel's tab order.
fn spawn_row(
    commands: &mut Commands,
    panel: Entity,
    label: &str,
    kind: TextInputKind,
    initial: &str,
    tab_index: i32,
    stance: Stance,
) {
    let row_entity = commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                ..row(Val::Px(8.0))
            },
            Name::new(format!("text-input-demo-row:{label}")),
            ChildOf(panel),
        ))
        .with_child((
            Text::new(label.to_owned()),
            UiFont::Sans.at(LABEL_FONT_SIZE),
            TextColor(LABEL_COLOR),
        ))
        .id();
    let field = spawn_text_input(
        commands,
        row_entity,
        &TextInputSpec {
            initial: initial.to_owned(),
            tab_index,
            read_only: stance == Stance::ReadOnly,
            ..TextInputSpec::new("text-input-demo", kind)
        },
    );
    if stance == Stance::Disabled {
        commands.entity(field).insert(bevy::ui::InteractionDisabled);
    }
    // A numeric row carries a live read-out of its parsed value, so the tester
    // can see what `parse` makes of what they type (and that an intermediate
    // state has no value yet).
    if kind.is_numeric() {
        commands.spawn((
            Text::new(INCOMPLETE),
            UiFont::Mono.at(LABEL_FONT_SIZE),
            TextColor(LABEL_COLOR),
            ValueReadout { field, kind },
            Name::new("text-input-demo-readout"),
            ChildOf(row_entity),
        ));
    }
}

/// What a read-out shows for a field of `kind` holding `text`.
fn readout_text(kind: TextInputKind, text: &str) -> String {
    match kind.parse(text) {
        Some(TextInputValue::Float(number)) => format!("= {number}"),
        Some(TextInputValue::Integer(number)) => format!("= {number}"),
        Some(TextInputValue::Unsigned(number)) => format!("= {number}"),
        None => INCOMPLETE.to_owned(),
    }
}

/// Keep each numeric row's [`ValueReadout`] showing the live result of
/// [`TextInputKind::parse`] on its field's text.
fn update_value_readouts(
    fields: Query<&EditableText>,
    mut readouts: Query<(&ValueReadout, &mut Text)>,
) {
    for (readout, mut text) in &mut readouts {
        let Ok(editable) = fields.get(readout.field) else {
            continue;
        };
        let shown = readout_text(readout.kind, &editable.value().to_string());
        if text.0 != shown {
            text.0 = shown;
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use sl_viewer_ui_widgets::ui_text_input::TextInputKind;

    use super::{INCOMPLETE, readout_text};

    /// A read-out shows the parsed number, and the incomplete marker for an
    /// intermediate state.
    #[test]
    fn a_readout_shows_the_parsed_value_or_incomplete() {
        assert_eq!(readout_text(TextInputKind::Float, "-3.5"), "= -3.5");
        assert_eq!(readout_text(TextInputKind::Integer, "-42"), "= -42");
        assert_eq!(
            readout_text(TextInputKind::NonNegativeInteger, "128"),
            "= 128"
        );
        assert_eq!(readout_text(TextInputKind::Float, "-"), INCOMPLETE);
    }
}
