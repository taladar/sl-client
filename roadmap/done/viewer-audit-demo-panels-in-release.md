---
id: viewer-audit-demo-panels-in-release
title: Five developer demo panels ship in the release binary from inside library crates
topic: viewer
status: done
origin: static code audit (2026-08-26)
points: 3
refs: [viewer-audit-binary-module-extraction, viewer-audit-render-fixtures-crate]
---

Context: [context/viewer.md](../context/viewer.md).

Five `F4`-`F8` demo panels are registered unconditionally in their plugins'
`build`, with no feature gate and no `#[cfg(test)]`:

- `sl-viewer-ui-core/src/ui_text.rs:56` (F4);
- `sl-viewer-ui-core/src/ui.rs:930-1344` (F5, ~415 lines);
- `sl-viewer-ui-core/src/i18n.rs:726-1145` (F6, ~420);
- `sl-viewer-ui-widgets/src/settings_binding.rs:641-1017` (F7, ~377);
- `sl-viewer-ui-widgets/src/ui_text_input.rs:1008-1250` (F8, ~243).

That is ~1500 lines of by-hand proof surface — with hardcoded English titles
such as `Text::new("Reset to defaults")` (`settings_binding.rs:902`) — inside
the two crates that 22 other crates depend on.

Also a stale comment: `ui_text_input.rs:1009` says the panel is `F6`, but
`:1018` binds `KeyCode::F8` (F6 is the i18n demo).

Scope: feature-gate them, or move them into the gallery binary alongside the
other harness surfaces — see [[viewer-audit-binary-module-extraction]], which
covers the same problem for `gallery.rs` / `render_gallery.rs` /
`ui_elements.rs` in the viewer crate, and [[viewer-audit-render-fixtures-crate]]
for `render_scene.rs`.

Audit 2026-10-15: all five panels are still registered unconditionally; the
line numbers above have drifted (toggle keys now at `ui_text.rs:58`,
`ui.rs:1200`, `i18n.rs:988`, `settings_binding.rs:739`,
`ui_text_input.rs:1342`; the stale "`F6`" comment is at
`ui_text_input.rs:1333`). Both referenced audits are done, so the natural
home is now the `sl-viewer-gallery` crate the harness surfaces moved to.

## Done (2026-12-04)

All five panels moved out of the library crates into `sl-viewer-gallery`'s new
`demo_panels` module, one submodule per panel. The gallery binary registers
them and the viewer binary no longer does. The keys did not change (`F4`–`F8`).
The panels now share one mechanism instead of five copies of the
visibility-resource, toggle and apply systems: a `DemoPanel { key }` on each
root, one `toggle_demo_panels` system, and a `panel_shown::<Marker>` run
condition for the per-frame refreshes. They hang off an absolutely-positioned
`DemoLayer` over the gallery page, because a panel in the root's column flow
would open below the page. Their backdrop is near-opaque over that dense page.

Changes this needed beyond the move:

- The gallery now has a settings store. `GalleryRegistry` gained `settings`,
  the viewer's `REGISTRARS` (now `pub`), and the gallery inserts
  `ViewerSettings::declared_for_test(registrars)`: every setting at its
  declared default, nothing loaded and nothing saved, because there is no
  `SettingsPersistPlugin`. Without it the `F7` panel would have nothing to
  bind. As a side effect every bound specimen in the gallery is now live.
- `i18n` gained `LocaleSwitch`, a system param that is the one write path for
  the active locale. The persisted-language applier uses it, and so does the
  `F6` panel. It replaces the private `set_locale_choice`.
- `ui_text_input`'s `MULTILINE_MAX_WIDTH`, `SAMPLE_TEXT` and
  `TextInputKind::is_numeric` are now `pub`.
- `F6` gained a `SL_VIEWER_I18N_DEMO` start-shown variable like the other four.
  Each of the five variables now needs a non-empty value.

The stale "`F6`" comment went with the code it described. The "Reset to
defaults" English literal now lives in the gallery's developer surface rather
than a library crate.
