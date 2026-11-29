---
id: test-speed-ui-contract-fonts
title: The ui_contract sweeps build the font collection once instead of per app
topic: test
status: done
origin: commit-time investigation (2026-11-27), agenda task "make work on sl-client faster"
---

Context: [context/testing.md](../context/testing.md).

The three `ui_contract` sweeps take about 26 test-minutes. They build a fresh
app per element × node × gesture, and each app parses every bundled font again
(`sl-viewer-ui-core/src/ui_font.rs`). Build the font collection once and share
it across the sweep's apps (`sl-client-bevy-viewer/src/ui_contract.rs`,
`sl-viewer-testkit`).

## Measured (2026-11-28)

A `perf` profile of `every_stop_answers_for_tab_navigation` puts 35–50 % of
its samples in fontique's `SystemFonts::new` (fontconfig's config load and
`FcFontSort`), which every app's `FontCx::default()` runs again. Parsing the
bundled faces barely shows. The fix is to build one `FontCx` and clone it into
each sweep app: a cloned fontique `Collection` shares its system font data
through an `Arc`. Bevy's `FontCx` is not `Clone` and has a private field, so
this needs `#[derive(Clone)]` on it in the bevy fork.

## Done (f50ffef2, 2026-11-28)

The bevy fork derives `Clone` on `FontCx`, and the testkit's `LayoutTest`
gives every app a clone of one process-wide `FontCx`, whose fontique
collection shares its system font scan between clones.
