//! The `F4` **text foundation** panel (`viewer-ui-text-foundation`): one
//! prefilled multi-line [`EditableText`] that exercises the four hard text
//! requirements by hand — bidi caret and selection geometry, one backspace per
//! grapheme cluster, a live IME, and CJK plus colour emoji with no tofu.
//!
//! Click the editor, or tab to it, and type. The machinery it exercises lives in
//! `sl_viewer_ui_core::ui_text` and `ui_font`, whose headless tests pin the
//! editing half (`backspace_deletes_graphemes_or_marks_by_script`,
//! `caret_moves_in_visual_order_across_a_bidi_boundary`); this panel is for the
//! half a test cannot see — what the text looks like, and how the host IME
//! behaves.
//!
//! `SL_VIEWER_TEXT_DEMO` starts it shown.
//!
//! Reference (Firestorm, read-only): `indra/llui/` text widgets and
//! `llpreeditor` (the IME model).

use bevy::input_focus::tab_navigation::TabIndex;
use bevy::prelude::*;
use bevy::text::EditableText;

use super::{DemoLayer, DemoPanelSystems, TITLE_FONT_SIZE, panel_root, starts_shown};
use crate::skin::text_role;
use crate::ui_font::UiFont;
use sl_viewer_ui_core::skin_palette::SkinPalette;

/// The key that toggles the panel.
const TOGGLE_KEY: KeyCode = KeyCode::F4;

/// The environment variable that starts the panel shown.
const SHOWN_ENV: &str = "SL_VIEWER_TEXT_DEMO";

/// The editor's font size, in logical pixels — large, so colour-emoji bitmaps
/// and bidi caret placement are legible.
const EDITOR_FONT_SIZE: f32 = 22.0;

/// The editor's height, in visible text lines.
const VISIBLE_LINES: f32 = 5.0;

/// The widest the panel and the editor get, in logical pixels, before the text
/// wraps. A *bound*, not a size: the editor is as wide as its longest line
/// needs, up to this.
const MAX_WIDTH: f32 = 620.0;

/// The panel's inset from the layer's top-leading corner, in logical pixels.
const PANEL_MARGIN: f32 = 90.0;

/// The one-line instruction shown above the editor.
const TITLE: &str = "Text foundation demo (F4) - click to focus, then type / use your IME. \
     Each emoji/grapheme should be ONE caret step and ONE backspace (the last, Devanagari, \
     two backspaces); the VS16 heart should be colour, \
     the VS15 one monochrome.";

/// The multilingual + colour-emoji sample prefilled into the editor. It is
/// written with explicit `\u{..}` escapes so this source file stays ASCII, and
/// it exercises all four hard requirements at once: a bidi line mixing Latin
/// with right-to-left Hebrew and Arabic, a CJK line (no-tofu), an emoji line
/// carrying a zero-width-joiner family and a regional-indicator flag (both
/// single graphemes made of several codepoints), and a grapheme line whose
/// clusters are *not* emoji.
///
/// Every cluster on the last two lines should be **one** step for the caret and
/// take **one** backspace, except that the Devanagari one takes two: its vowel
/// sign comes off by itself. And `\u{2764}\u{FE0F}` should render in **colour** — both behaviours come
/// from the patched `parley` (see the workspace `Cargo.toml`).
const SAMPLE: &str = concat!(
    // Bidi: Latin + Hebrew "shalom" + Arabic "marhaba" + Latin.
    "Bidi: Hello ",
    "\u{5E9}\u{5DC}\u{5D5}\u{5DD}",
    " ",
    "\u{645}\u{631}\u{62D}\u{628}\u{627}",
    " world 123\n",
    // No-tofu: Chinese, Japanese, Korean.
    "CJK: ",
    "\u{4F60}\u{597D}\u{4E16}\u{754C} ",
    "\u{3053}\u{3093}\u{306B}\u{3061}\u{306F} ",
    "\u{C548}\u{B155}\u{D558}\u{C138}\u{C694}\n",
    // Colour emoji: a ZWJ family, the Japan flag (two regional indicators), then
    // a few standalone emoji.
    "Emoji: ",
    "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466} ",
    "\u{1F1EF}\u{1F1F5} ",
    "\u{1F389}\u{2764}\u{FE0F}\u{1F525} ",
    // A waving hand plus a skin-tone modifier: one grapheme, two codepoints.
    "\u{1F44B}\u{1F3FD}\n",
    // Graphemes that are *not* emoji, and were equally broken before the parley
    // fix: `e` + a combining acute, a Hangul syllable built from three jamo, and
    // a Devanagari consonant + vowel sign.
    "Graphemes: ",
    "e\u{301} ",
    "\u{1100}\u{1161}\u{11A8} ",
    "\u{915}\u{93F}\n",
    // A heart with the *text* presentation selector (VS15), next to the emoji
    // one: these two request opposite presentations and must not look alike.
    "VS15/VS16: \u{2764}\u{FE0E} vs \u{2764}\u{FE0F}",
);

/// A marker on the panel's root node.
#[derive(Component, Debug, Clone, Copy)]
pub struct TextDemoRoot;

/// The `F4` text foundation panel.
#[derive(Debug, Default, Clone, Copy)]
pub struct TextDemoPlugin;

impl Plugin for TextDemoPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, setup_text_demo.after(DemoPanelSystems::SpawnLayer));
    }
}

/// Startup: spawn the panel — a title over the prefilled editor — on the
/// [`DemoLayer`].
pub fn setup_text_demo(mut commands: Commands, layer: Res<DemoLayer>) {
    commands
        .spawn((
            panel_root(
                TOGGLE_KEY,
                starts_shown(SHOWN_ENV),
                MAX_WIDTH,
                PANEL_MARGIN,
                8.0,
            ),
            TextDemoRoot,
            ChildOf(layer.0),
        ))
        .with_children(|panel| {
            panel.spawn((
                Text::new(TITLE),
                UiFont::Sans.at(TITLE_FONT_SIZE),
                TextColor(Color::srgb(0.80, 0.85, 0.92)),
            ));
            let mut editor = EditableText::new(SAMPLE);
            editor.allow_newlines = true;
            editor.visible_lines = Some(VISIBLE_LINES);
            panel.spawn((
                editor,
                bevy::ui_widgets::TextInput,
                // The bundled sans family, via the one font-selection helper
                // (`viewer-ui-text-font-family-selection`). It carries no emoji
                // glyphs of its own, so emoji fall through to the `Emoji` generic
                // and paint in colour; every other script (CJK / Arabic / Hebrew
                // / Cyrillic) resolves through parley's per-script system
                // fallback. Note what this must *not* be: a generic like
                // `SansSerif` would expand through fontconfig's alias list, which
                // carries the host's blank-rendering COLRv1 emoji font — see
                // `sl_viewer_ui_core::ui_font`.
                UiFont::Sans.at(EDITOR_FONT_SIZE),
                text_role(SkinPalette::FALLBACK.text_primary),
                // Reachable by `Tab` as well as by clicking. `EditableText` lets
                // `Tab` bubble up to the navigation observer rather than inserting
                // a tab, except while an IME is composing (when the keystroke
                // belongs to the IME).
                TabIndex(0),
                Node {
                    // A bound, not a width: the editor is as wide as its widest
                    // line, and wraps beyond this. A fixed width here used to
                    // overflow the panel's own `max_width` by exactly its
                    // padding, which is the fixed-rect failure mode in
                    // miniature.
                    max_width: Val::Px(MAX_WIDTH),
                    border: UiRect::all(Val::Px(2.0)),
                    padding: UiRect::all(Val::Px(6.0)),
                    ..default()
                },
                BorderColor::all(Color::srgb(0.40, 0.50, 0.62)),
                BackgroundColor(Color::srgb(0.10, 0.12, 0.16)),
            ));
        });
}

#[cfg(test)]
mod tests {
    use super::SAMPLE;
    use pretty_assertions::assert_eq;

    /// The prefilled sample must contain a character exercising each of the four
    /// hard requirements, so a live tester always has all of them on screen.
    #[test]
    fn the_sample_exercises_the_four_requirements() {
        // Bidi: a right-to-left script character (Hebrew lamed).
        assert!(SAMPLE.contains('\u{5DC}'), "missing an RTL character");
        // No-tofu: a CJK ideograph.
        assert!(SAMPLE.contains('\u{4F60}'), "missing a CJK character");
        // Grapheme editing: the zero-width joiner fusing the emoji family, and a
        // regional-indicator symbol (the flag's building block).
        assert!(SAMPLE.contains('\u{200D}'), "missing a ZWJ");
        assert!(
            SAMPLE.contains('\u{1F1EF}'),
            "missing a regional-indicator symbol"
        );
        // Colour emoji: the party popper.
        assert!(SAMPLE.contains('\u{1F389}'), "missing a colour emoji");
    }

    /// The sample is its five labelled lines.
    #[test]
    fn the_sample_has_five_lines() {
        assert_eq!(SAMPLE.lines().count(), 5);
    }
}
