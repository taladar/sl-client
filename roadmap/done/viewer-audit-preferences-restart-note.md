---
id: viewer-audit-preferences-restart-note
title: There is no restart-note idiom, so 'restart required' is baked into labels
topic: viewer
status: done
origin: static code audit (2026-08-26)
points: 3
refs: [idiomatic-audit-dead-forward-api, viewer-audit-notifications-crate-split]
---

Context: [context/viewer.md](../context/viewer.md).

`sl-viewer-preferences/src/preferences_graphics.rs:40` states it plainly: "the
shell has no restart-note idiom". So the note is baked into each label instead
of being a row attribute — and the two crates phrase it differently:
`preferences_network_cache.rs`'s FTL `preferences-row-*` strings say "(restart
required)" while `preferences_graphics.rs` says "(takes effect after restart)".

The catalogue already carries the machinery: six restart/deferred-setting
notification templates exist with FTL strings and are **never raised by any
code** (`sl-viewer-notifications/src/lib.rs:11336`, `:11406`, `:12008`, plus
`ChangeSkin`, `ChangeLanguage`, `CacheWillBeMoved`).

Scope: add a `restart_required` attribute to the preference-row builders that
renders one consistent note and raises the matching catalogue template, then
strip the phrase from the individual labels. That also retires six pieces of
dead forward-looking API — see [[idiomatic-audit-dead-forward-api]].

## Done

The shell has a restart-note idiom now, `require_restart(commands, row,
&binding, notice, font_size)`, called on a row after it is built. It is a
decorator rather than a parameter on the eight row builders, because only six
rows need it. It does two things:

- **The note.** One shared line, `preferences-restart-note` ("Takes effect after
  a restart"), in the note style beside the control. The filter matches the
  note as well as the label, so searching for "restart" still finds every such
  row, which was the only thing baking the phrase into the label bought.
- **The notice.** The row carries `RestartRequired { notice, scope, name }`. On
  **OK**, before the re-snapshot, `pending_restart_notices` compares each such
  row's override with the one taken when the window opened, and raises one
  notice per distinct kind that changed. A change made and undone before OK, or
  thrown away by Cancel, raises nothing.

Which rows raise what (`RestartNotice`):

| row | notice |
| --- | --- |
| proxy on/off, proxy address | `ChangeProxySettings` |
| cache location | `CacheWillBeMoved` |
| texture / asset cache size, chat-log location, mirror resolution | `ChangeDeferredDebugSetting` |

The six labels lost their "(restart required)" and "(takes effect after
restart)" phrasing. Phototools reuses the mirror-resolution label, so its row
got the same note through `spawn_restart_note` and a `restart` column in its
table. It has no OK, so it shows the note and raises nothing.

What happened to the six never-raised templates:

- `ChangeProxySettings`, `CacheWillBeMoved` and `ChangeDeferredDebugSetting`
  are raised by the rows above. Firestorm never raises the third one at all.
  Its body said "debug setting", and it now says "setting". `CacheWillBeMoved`
  promised a move and a clear. This viewer does neither: it just uses the new
  directory. The body says that now.
- `CacheWillClear` is raised after a confirmed **Clear cache**, once the purge
  mark is written. That is what the reference's `callback_clear_cache` does. A
  mark that could not be written raises nothing. **Clear inventory cache**
  deletes at once, so it has no restart to announce.
- `ChangeSkin` and `ChangeLanguage` were **removed** from the catalogue. This
  viewer applies both the moment the setting changes, so there is never a
  restart to announce. Their Fluent bodies went with them, and so did
  `SHUTDOWN_NOW_LATER_FORM`, which only `ChangeSkin` used, and its
  `notification-button-shutdown-now` label. `notif-coverage.tsv` marks both as
  `excluded`, and its header now says that this status also covers a
  notification this viewer can never raise.

Not changed: the `setting-desc-*` descriptions the debug-settings editor shows
still say "(takes effect on restart)". There the description is the only place
to say it, and they all say it the same way.

Tests: `a_commit_owes_one_notice_per_changed_kind`,
`restart_notices_raise_the_reference_templates`,
`ok_raises_the_notice_of_a_changed_restart_row` (an ordinary-only OK, a
cancelled change and a committed change), `filter_matches_a_restart_note`, and
`a_confirmed_cache_clear_says_it_waits_for_a_restart` (Cancel, OK, and a viewer
with no cache directory).
