//! UI text & font foundation (`viewer-ui-text-foundation`): the root bring-up of
//! the parley-backed `bevy_ui` text stack, on which the whole viewer UI cluster
//! is built.
//!
//! Bevy 0.19 replaced cosmic-text with `parley` (harfrust shaping, ICU
//! segmentation, fontique fallback) and ships an `EditableText` widget plus IME
//! plumbing in the default `ui` feature. This module stands that stack up far
//! enough to prove the four hard text requirements before the widget layer
//! (`viewer-ui-widget-scaffold`) is written on top of it:
//!
//! 1. **Bidi** — mixed Arabic / Hebrew + Latin lays out in visual order, and the
//!    caret and selection geometry split correctly across runs (parley's
//!    Unicode Bidirectional Algorithm, exercised through `EditableText`).
//! 2. **Grapheme editing** — an emoji ZWJ family or a regional-indicator flag is
//!    one step for the caret and one backspace (our fork of parley).
//! 3. **IME** — a live CJK IME shows preedit and places its candidate window
//!    (`EditableTextInputPlugin` transports `Ime::Preedit` / `Ime::Commit`, and
//!    drives `Window::ime_enabled` / `Window::ime_position`).
//! 4. **No tofu** — a CJK + colour-emoji line renders fully, in colour.
//!
//! Two pieces make requirement 4 work, and both now live in [`crate::ui_font`],
//! which owns the viewer's font stack. The `system_font_discovery` Bevy feature
//! (enabled in this crate's `Cargo.toml`) turns on fontique OS font enumeration
//! and script fallback, so CJK / Cyrillic / Arabic / Hebrew resolve to the
//! host's own fonts instead of rendering as tofu. Colour emoji are the
//! exception: the emoji font most Linux hosts ship today is `COLRv1`, which
//! `swash` (the rasteriser under parley) cannot paint, so a discovered system
//! emoji font would render blank — hence the bundled `CBDT` build that
//! [`crate::ui_font`] registers and binds as the `Emoji` generic.
//!
//! The editing half of those requirements is pinned by this module's tests
//! (`backspace_deletes_graphemes_or_marks_by_script`,
//! `the_caret_never_stands_inside_a_grapheme`,
//! `caret_moves_in_visual_order_across_a_bidi_boundary`). The half a test cannot
//! see — what the text looks like, and how the host IME behaves — has its proof
//! surface in the UI gallery: the `F4` text panel of `sl-viewer-gallery`'s
//! `demo_panels`, one prefilled multi-line [`EditableText`] to type into. It
//! used to be registered here and so shipped in every viewer
//! (`viewer-audit-demo-panels-in-release`).
//!
//! Reference (Firestorm, read-only): `indra/llui/` text widgets and
//! `llpreeditor` (the IME model).

use bevy::prelude::*;
use bevy::text::{EditableText, FontCx, LayoutCx};

/// Write `value` into a [`Text`] node, **only when it would change**.
///
/// The guard is the point. A panel re-binds its rows whenever its model
/// updates, and most of those rows say the same thing they said last frame;
/// writing the same string back still marks `Text` changed, which re-measures
/// the node and re-runs layout for nothing. This was written six times across
/// the viewer, and one of the six had lost the guard — hence one shared copy.
///
/// It takes the change-detecting [`Mut`], not a `&mut Text`, and that is what
/// makes the guard real: handing a `Mut<Text>` to a `&mut Text` parameter goes
/// through `DerefMut`, which flags the component changed **before** the
/// comparison runs. It did, for every caller, on every frame — a docked
/// Conversations tab re-measured and re-laid-out its unchanged label sixty
/// times a second. Here the comparison reads, and only a real change writes.
pub fn set_text(text: &mut Mut<'_, Text>, value: &str) {
    if text.0 != value {
        value.clone_into(&mut text.0);
    }
}

/// Write `value` into the [`Text`] of `node`, only when it would change.
///
/// [`set_text`] for a panel holding a query rather than the component: the node
/// may be `None` (a row the panel has not built yet) and may have been
/// despawned, and both are ordinary rather than an error — a refresh that runs
/// before its panel is built has nothing to write to.
pub fn set_node_text<F: bevy::ecs::query::QueryFilter>(
    texts: &mut Query<&mut Text, F>,
    node: impl Into<Option<Entity>>,
    value: &str,
) {
    if let Some(node) = node.into()
        && let Ok(mut text) = texts.get_mut(node)
    {
        set_text(&mut text, value);
    }
}

/// Programmatically replace an [`EditableText`]'s content: parley `set_text`
/// plus a layout refresh and caret-to-end, the same sequence the numeric
/// fields revert with.
pub fn set_editor_text(
    editable: &mut EditableText,
    text: &str,
    font_cx: &mut FontCx,
    layout_cx: &mut LayoutCx,
) {
    editable.editor.set_text(text);
    let mut driver = editable.editor.driver(font_cx, layout_cx);
    driver.refresh_layout();
    driver.move_to_text_end();
}

#[cfg(test)]
mod tests {
    use bevy::text::{EditableText, FontCx, LayoutCx};
    use pretty_assertions::assert_eq;

    /// A boxed error so tests can use `?` instead of disallowed `unwrap`/`expect`.
    type TestError = Box<dyn core::error::Error>;

    /// How many `backdelete()` presses it takes to clear `text`, driving the real
    /// `parley` editor that [`EditableText`] wraps.
    ///
    /// Deliberately a bare [`FontCx`]: the counts are the editor's own logic and
    /// do not depend on the font stack — verified by measuring identical counts
    /// with the viewer's full bundled stack registered.
    fn backspaces_to_clear(text: &str) -> usize {
        let mut font_cx = FontCx::default();
        let mut layout_cx = LayoutCx::default();
        let mut editable = EditableText::new(text);
        {
            let mut driver = editable.editor.driver(&mut font_cx, &mut layout_cx);
            driver.refresh_layout();
            driver.move_to_text_end();
        }
        let mut presses = 0_usize;
        // Bounded so a non-advancing editor cannot spin forever.
        while !editable.editor.text().to_string().is_empty() && presses < 16 {
            let before = editable.editor.text().to_string();
            {
                let mut driver = editable.editor.driver(&mut font_cx, &mut layout_cx);
                driver.refresh_layout();
                driver.backdelete();
            }
            presses = presses.saturating_add(1);
            if editable.editor.text().to_string() == before {
                break;
            }
        }
        presses
    }

    /// Requirement 2 (grapheme editing): one backspace deletes a whole emoji
    /// sequence, and a whole letter with its marks in the scripts whose readers
    /// take the two for one letter. In the others the marks are typed one by one
    /// and come off one by one.
    ///
    /// Plain `parley` does neither; this also guards against the patch in the
    /// workspace `Cargo.toml` silently vanishing.
    #[test]
    fn backspace_deletes_graphemes_or_marks_by_script() {
        for (name, text, presses) in [
            (
                "ZWJ family",
                "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}",
                1,
            ),
            ("regional-indicator flag", "\u{1F1EF}\u{1F1F5}", 1),
            ("heart + VS16", "\u{2764}\u{FE0F}", 1),
            ("standalone emoji", "\u{1F389}", 1),
            ("waving hand + skin tone", "\u{1F44B}\u{1F3FD}", 1),
            ("keycap", "1\u{FE0F}\u{20E3}", 1),
            ("e + combining acute", "e\u{301}", 1),
            ("Hangul jamo syllable", "\u{1100}\u{1161}\u{11A8}", 1),
            ("Devanagari ka + vowel sign", "\u{915}\u{93F}", 2),
            ("Thai ko kai + sara am", "\u{E01}\u{E33}", 2),
            ("Arabic beh + shadda + fatha", "\u{628}\u{651}\u{64E}", 3),
            ("two ASCII characters", "ab", 2),
        ] {
            assert_eq!(
                backspaces_to_clear(text),
                presses,
                "{name}: wrong number of backspaces. If this fails, check the parley \
                 `[patch.crates-io]` in the workspace `Cargo.toml`."
            );
        }
    }

    /// Requirement 2 for the caret: neither the arrow keys nor a click put it
    /// inside a grapheme.
    #[test]
    fn the_caret_never_stands_inside_a_grapheme() {
        for (name, grapheme) in [
            (
                "ZWJ family",
                "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}",
            ),
            ("regional-indicator flag", "\u{1F1EF}\u{1F1F5}"),
            ("heart + VS16", "\u{2764}\u{FE0F}"),
            ("e + combining acute", "e\u{301}"),
            ("Hangul jamo syllable", "\u{1100}\u{1161}\u{11A8}"),
            ("Devanagari ka + vowel sign", "\u{915}\u{93F}"),
        ] {
            let text = ["a", grapheme, "b"].concat();
            let after = grapheme.len().saturating_add(1);
            let stops = [0, 1, after, text.len()];
            let mut font_cx = FontCx::default();
            let mut layout_cx = LayoutCx::default();
            let mut editable = EditableText::new(&text);
            let mut driver = editable.editor.driver(&mut font_cx, &mut layout_cx);
            driver.refresh_layout();
            driver.move_to_text_start();
            let mut right = vec![driver.editor.raw_selection().focus().index()];
            for _step in 0..3 {
                driver.move_right();
                right.push(driver.editor.raw_selection().focus().index());
            }
            assert_eq!(right, stops, "{name}: rightwards");
            let mut left = vec![driver.editor.raw_selection().focus().index()];
            for _step in 0..3 {
                driver.move_left();
                left.push(driver.editor.raw_selection().focus().index());
            }
            left.reverse();
            assert_eq!(left, stops, "{name}: leftwards");
            for x in 0..200_u8 {
                driver.move_to_point(f32::from(x), 5.0);
                let caret = driver.editor.raw_selection().focus().index();
                assert!(
                    stops.contains(&caret),
                    "{name}: a click at {x} put the caret at byte {caret}, inside it"
                );
            }
        }
    }

    /// Requirement 1 (bidi), headless: in a Latin+Hebrew line the caret must move
    /// in **visual** order, so the byte offsets a rightward caret visits are not
    /// monotonically increasing once it enters the right-to-left run. That
    /// non-monotonicity *is* the bidi behaviour (a naive logical-order editor
    /// would only ever step forward).
    #[test]
    fn caret_moves_in_visual_order_across_a_bidi_boundary() -> Result<(), TestError> {
        // "abc" + Hebrew "שלום" + "def": one LTR run, one RTL run, one LTR run.
        let text = "abc\u{5E9}\u{5DC}\u{5D5}\u{5DD}def";
        let mut font_cx = FontCx::default();
        let mut layout_cx = LayoutCx::default();
        let mut editable = EditableText::new(text);
        let mut offsets = Vec::new();
        {
            let mut driver = editable.editor.driver(&mut font_cx, &mut layout_cx);
            driver.move_to_text_start();
            for _step in 0..text.chars().count() {
                driver.move_right();
                offsets.push(driver.editor.raw_selection().focus().index());
            }
        }
        // The caret visits every position exactly once and ends at the text end.
        assert_eq!(offsets.last().copied(), Some(text.len()));
        // Visual-order movement means at least one rightward step moves *backwards*
        // in byte order (stepping through the reversed RTL run).
        let went_backwards = offsets
            .windows(2)
            .any(|pair| matches!(pair, [before, after] if after < before));
        assert!(
            went_backwards,
            "a rightward caret across an RTL run must visit byte offsets \
             non-monotonically; got {offsets:?}"
        );
        Ok(())
    }
}
