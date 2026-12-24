---
id: viewer-login-tos
title: Login TOS / critical-message acceptance
topic: viewer
status: done
origin: Vintage-parity coverage audit (2026-07-22)
blocked_by: [viewer-login-screen]
---

Context: [context/viewer.md](../context/viewer.md).

The login-flow interstitials SL requires: when the login response returns
`tos` (terms-of-service update) or `critical` (critical message), the
login must pause, display the message (TOS is HTML — render via the
embedded browser when present, else a text extraction fallback), collect
acceptance, and retry the login with `agree_to_tos` / `read_critical`
set — declining aborts cleanly back to the login screen
([[viewer-login-screen]]). The login-request builder (`protocol-53`)
already models the request fields; this is the UI step and the retry
loop.

Reference (Firestorm, read-only): `llfloatertos`, `llstartup` (TOS state),
`floater_tos.xml`, `floater_critical.xml`.

Deps: [[viewer-login-screen]] (the flow this interrupts).

## Today's behaviour, and the test that pins it (2026-10-04)

`LoginRequest::new` sends `agree_to_tos: true` and `read_critical: true` on
the first request, so a grid holding the login for either lets this viewer
straight in without the text ever being shown — the reference sends both
`false` and shows the floater first. `sl-client-bevy-viewer`'s `e2e_login`
test `a_login_held_for_terms_and_a_critical_message_gets_through` pins that
behaviour against a fake grid with both `LoginGates`; this task flips the
defaults to `false` and changes that test to show and accept both dialogs.

## Done (2026-12-24)

`LoginRequest::new` sends both flags `false`, and `LoginRequest::accepting`
sets the one a refusal held the login for and drops the one-time MFA code, so
the grid asks for a fresh one unless the remembered-device hash answers it
(the reference's `handleTOSResponse`, SL-18511). The tokio driver's
`connect_answering` asks the new `LoginAnswers::accept_terms` (declining by
default, never twice for one gate); the Bevy driver ends the attempt with the
new `SlLoginAgreement` message. Both REPLs ask on the terminal when
interactive and refuse otherwise (`Error::TermsNotAccepted`).

The viewer's `login_terms` module shows the reference's two windows,
`login-terms` (`floater_tos.xml`) and `login-critical`
(`floater_critical.xml`), 600×500, neither closable nor minimizable. The terms
are the grid's page in the embedded browser when the message is a whole
http(s) address, Second Life's own page for a Linden grid (whose message names
none; the reference navigates to its `real_url`), and the message as text
otherwise; with the web engine off, a page is named as an address with Open in
Browser. The consent box is greyed until the page has loaded, Continue until
it is ticked; Continue re-sends the pending login accepting, Cancel returns to
the login screen, which says the terms must be agreed to, naming the grid (the
reference's `MustAgreeToLogIn`), or ends a credentials-mode run with an error.
The critical message has only Continue. A held login is said on the panel
while the window is up.

Tests: `sl-wire`'s `accepting_sets_the_held_flag_and_drops_the_code`,
`sl-conformance`'s `accepted_terms_and_notice_let_the_login_through` and
`declined_or_unanswered_terms_end_the_login` against a gated fake grid, unit
tests of the body choice, `e2e_login`'s
`a_login_held_for_terms_and_a_critical_message_gets_through` now ticking and
pressing through both windows, and `e2e_login_screen`'s
`declined_terms_are_said_on_the_panel_and_accepted_ones_get_in`. For the
first, `sl-e2e` gains `StageBuilder::held_login(label)`: a credentials-mode
viewer whose login the grid holds is not waited for at the stage's start (nor
on `log_in_again`), and the body answers the hold and waits with
`Stage::arrive`.

Deliberate differences: Second Life's page is loaded over https rather than
the reference's http; a message that merely *contains* an address (the
reference's OpenSim test is "contains `http://`") is shown as text unless it
is one; the windows are unclosable but not modal (the reference's are
app-modal); and the login screen stays behind them rather than a progress
screen. Not checked live: no grid holds a login for our accounts today.

The toolchain moved to Rust 1.101 during this task; its new clippy lints
(`items_after_test_module` over more modules, `unnecessary_lazy_evaluations`,
`extend_with_drain`, `needless_borrows_for_generic_args`, re-exported
`module_name_repetitions`) are answered across the workspace in the same
commit.
