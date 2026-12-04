---
id: viewer-audit-web-auth-preference
title: Whether the grid session cookie is injected into the browser is a CLI flag, not a preference
topic: viewer
status: done
origin: static code audit (2026-08-26)
points: 2
refs: [viewer-audit-env-overrides-preferences]
---

Context: [context/viewer.md](../context/viewer.md).

`sl-viewer-media/src/web_auth.rs` — the `--no-web-auth` CLI flag gates whether
the grid session cookie is injected into the shared browser context.

That is a user-facing **privacy** choice with no preferences row. Under the
project rule (GUI options belong in preferences; CLI is for non-GUI/startup
concerns) it belongs in the Preferences shell, alongside the other media
settings.

For the record the rest of this file is careful and should be left alone: the
token is never logged (`:118` logs `token.len()`), the cookie is host-scoped,
isolated media contexts are never touched, and the store is cleared both on exit
and before each injection.

Related and worth deciding together: `SL_VIEWER_NOTIFICATION_DEMO`
(`notification_host.rs:181`) and `SL_VIEWER_DUMP_MEDIA_FRAMES`
(`media_engine.rs:494`) are correctly env-only debug knobs and their docs say so
— the problem cases are catalogued in
[[viewer-audit-env-overrides-preferences]].

## Resolution

`--no-web-auth` is gone. The choice is the `WebAutoLoginEnabled` preference
(`media` section, default on), registered by `web_auth::register_settings` and
shown as a checkbox in a new **Web** section of the Network & Cache tab, where
the reference's setup panel keeps its web-browser rows. The reference has no
such setting (it always signs in), so the name is this viewer's own.
Its name lives in `sl_viewer_settings::keys::web_auth`, so the preferences
crate binds it without depending on `sl-viewer-media`.

The preference is live, read every frame rather than at plugin build:

- Turned off after the cookie went in, `revoke_web_auth` clears the shared
  cookie store at once. Turned off while the POST is running, its answer is
  dropped. Either way the phase becomes `Revoked`: the login's `openid_token`
  is one-time and already spent, so turning it back on signs in again only at
  the next login.
- Turned on in a session that logged in with it off, the unspent token is
  posted then, as at login.

`MediaRuntime::web_auth` went with the flag; `WebAuthPlugin` now takes only
`engine_enabled` (`--disable-web-media` still leaves the browser anonymous).
An e2e stage's viewers used to get the sign-in switched off with the rest of
`MediaRuntime::OFF`; with web media on they now sign in on Second Life as the
viewer does by default.
Unit tests cover the default, a login with it off, turning it on later, a grid
with no OpenID pair, revoking after sign-in and mid-POST, and a disabled
engine. The book's sound-and-media notes describe the sign-in and the
preference.

The two env knobs named above (`SL_VIEWER_NOTIFICATION_DEMO`,
`SL_VIEWER_DUMP_MEDIA_FRAMES`) are debug-only and were left alone, as the audit
said.
