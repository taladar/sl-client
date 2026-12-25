---
id: viewer-disconnect-screen
title: Disconnect screen (greyscale + error dialog) instead of closing the window
topic: viewer
status: done
origin: user request (2026-08-07), during teleport live testing
refs: [viewer-ui-notification-host, viewer-teleport-flow-progress]
---

Context: [context/viewer.md](../context/viewer.md).

When the viewer loses its simulator connection it currently just
**exits the process / closes the window**
(`sl-viewer-world-view/src/session.rs`: "exit on any `LoggedOut` /
`Disconnected`"). The reference viewer instead **stays open**, drains the world
to a **greyscale (black-and-white) render** and shows a
**"You have been disconnected" error dialog** with the reason, letting the user
read it and choose to quit or (where possible) reconnect/relog.

Scope:

- On an **unexpected** `Disconnected` (not a user-initiated `LoggedOut`/quit):
  do **not** `AppExit`. Freeze the scene, apply a **full-screen desaturation**
  post-process (the reference's disconnect grey-out), and raise a modal error
  notification with the disconnect reason (carried by
  `SlSessionEvent::Disconnected(reason)`), via the notification host.
- Dialog actions: **Quit** (clean exit) and, if a relog path exists, **Log in
  again** (otherwise just Quit). Keep it distinct from the clean-logout path,
  which should still exit as today.
- Distinguish disconnect causes worth surfacing: a kicked/forced disconnect
  ([[missing-batch-3]] messages —
  `KickUser`/`LogoutReply`) vs. a timeout/socket loss.

The greyscale pass can reuse the existing post-process stack (tonemap/exposure
lives in `sl-viewer-world-scene/src/exposure.rs` / `tonemap.rs`); a global
desaturation uniform toggled on disconnect is the smallest hook.

Reference (Firestorm, read-only): `LLAppViewer::forceDisconnect` /
`LLViewerWindow` disconnect grey-out, the "you have been logged out" /
`LLAppViewer::disconnectViewer` notification.

## Measured kick texts (2026-10-06, [[gridspec-login-refusals]])

A second login of the same account kicks the session already in world on both
grids, as a `KickUser` (`Disconnected(Kicked { reason })`):

- Second Life: "The system has logged you out because you are attempting to
  log in from another location."
- OpenSim: "New login detected".

`sl-client-bevy-viewer`'s `e2e_login` tests
`a_second_life_flavoured_second_login_kicks_the_viewer` and its OpenSim twin
pin today's clean exit; this task changes them to expect the dialog with the
text.

## Kick reasons measured by gridspec-estate (2026-10-17)

OpenSim kicks with "You have been kicked out" (`kickestate`), "Your access to
the region was revoked and TP home failed - you have been logged out." (an
estate ban on a resident with no home) and "The simulator is going down." (a
region restart); each arrives as `DisconnectReason::Kicked`.

## Logging in again after a restart (2026-10-26, gridspec-lsl-persistence)

OpenSim takes logins for a restarting region again a few seconds after it
went down, but a login in between does not fail: the login service cannot
find the region, falls back to its defaults and puts the avatar in a
neighbour. A **Log in again** offered after `The simulator is going down.`
should wait for the region, or say where the login landed.

## Done (2026-12-25)

`sl-client-bevy-viewer/src/disconnect_screen.rs`. A session the grid ends
after the agent arrived no longer exits: `sl-viewer-world-view`'s session
driver leaves the window open under its new `DisconnectScreen` marker, which
the viewer inserts except in a capture run (nobody to read it; it must fail
rather than photograph a dead world) and a replay. A login that ends before
arrival is unchanged: the login screen says why, a credentials run exits. A
clean logout still exits.

- **The grey and the stillness.** The tone mapper's uniform gained `grey`,
  set to `6/7` while `WorldGreyedOut` is set: each display (sRGB) channel is
  pulled that far to the pixel's average, the reference's
  `render_disconnected_background` formula, after the curve and the legacy
  exemption alike, so the interface over it keeps its colours. `Time<Virtual>`
  is paused, so avatars, clouds and particles stop. The status bar reads
  "Disconnected" instead of "Connecting…".
- **The notice.** The reference's `YouHaveBeenLoggedOut` (View IM & Chat /
  Quit), naming the grid by its grid-list name (the login URI for a grid the
  list does not hold; `GridList::name_of`, now shared with the login screen's
  `MustAgreeToLogIn`). The reason: a kick (and a late `LoginFailed`) in the
  grid's words, a `Timeout` in the reference's `AgentLostConnection`, a
  `HandshakeFailed` / `ProtocolError` in its `YouHaveBeenDisconnected`. View
  IM & Chat leaves the window open; Quit, and later the menu's Quit, exit at
  once, since no session is live.
- **Log In Again** (no reference counterpart; the viewer-original template
  `YouHaveBeenLoggedOutLogInAgain` with the new `LogInAgainViewQuit` button
  set). Nothing can empty a world a session filled, so the press ends the run
  with `LoginOutcome::log_in_again`, and the binary's `run_viewer` starts
  itself again with the same arguments once the App is gone and its settings
  saved (`start_again`). Offered only where `ViewerAppOptions::log_in_again`
  is set, which only the binary does; an in-process host shows the
  reference's two buttons.
- **After a restart.** When a `RegionRestart` countdown was announced before
  the session ended, the relaunch carries the region's name in
  `SL_VIEWER_LOGGED_IN_AGAIN_FROM`, and the new viewer, arriving in another
  region, says "<region> was not taking logins yet, so you are in <region>"
  as a system message. It does not wait for the region.
- **Tests.** Unit tests cover the session driver's choice, each button's answer,
  the reason wording, the landed-elsewhere check and the relaunch arguments. The
  e2e stages `a_second_life_flavoured_second_login_kicks_the_viewer` and its
  OpenSim twin now expect the notice with each flavour's kick text and the frame
  to lose its colour (a fifth of it colourful before, under a hundredth after),
  then quit from the notice, or put it away with View IM & Chat and quit from
  the menu. The estate-owner kick stages expect the notice on the kicked viewer,
  which the teardown quits.

Deliberate differences: the world behind the notice is the live scene greyed
and paused, not a saved snapshot, and is not cleared; the chat and IM editors
stay enabled (what they send goes nowhere); a login after a restart says where
it landed rather than waiting for the region; the reference's `ErrorMessage`
form for a session that ends before arrival is left to the login screen.
Checked live on the local OpenSim by `a_live_estate_owner_kicks_a_resident`
(both backends: the kicked viewer shows OpenSim's "You have been kicked out"),
not on aditi. Log In Again is not covered end to end (a relaunched process is
outside what a stage tracks); [[viewer-relog-without-restart]] replaces the
relaunch with a reset of the same App.
