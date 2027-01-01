---
id: viewer-parley-0-14-port
title: Port our parley fork to 0.14 when Bevy 0.21 is out
topic: viewer
status: deferred
origin: evaluation of the parley fork (2027-01-01)
refs: [viewer-ui-text-caret-grapheme-motion, viewer-ui-text-parley-pr-backdelete, viewer-ui-text-emoji-presentation, viewer-notecard-inline-items, viewer-lsl-editor-widget]
---

Context: [context/viewer.md](../context/viewer.md).

**Waits for Bevy 0.21**, whose `main` uses parley 0.14 (`9003f2ea8`, 0.11 to
0.13, and `f7c8f0f0e`, 0.14). Doing it earlier means backporting both to our
Bevy fork, where both conflict, for nothing we lack.

What becomes of our patches (the list is in the `Cargo.toml` patch comment),
measured with 0.14.0:

| patch | at 0.14 |
| --- | --- |
| caret, clicks and byte indices by grapheme | drop, upstream since 0.12 |
| forward delete by grapheme | drop |
| backspace by script | keep: upstream needs 2 presses for `🇯🇵`, 3 for `1️⃣` |
| `❤️` in colour | keep; putting the emoji family first when `is_emoji()` may be enough, as that now means the presentation |
| `set_inline_boxes`, `set_range_styles` | port: a box is now a `U+FFFC` in the text |
| relayout by paragraph | rewrite: `concat.rs` copies layout internals that 0.14 replaced |

To check as well: the right-to-left analysis fix, `InlineBoxKind` (gone; used by
`ui_rich_text.rs`), and our layout baselines, as Bevy reports slightly taller
lines where fonts mix.
