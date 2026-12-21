---
id: viewer-rlv-receive-side-consumers
title: RLV — make the viewer's receive paths ask the RlvActions façade
topic: viewer
status: done
origin: test-e2e-sweep-rlv (2026-10-01) — the Strings window's IM text reaches no IM
refs: [viewer-rlv-enforce-receive-side, viewer-rlv-send-side-consumers, viewer-rlva-floaters-toggles]
---

Context: [context/viewer.md](../context/viewer.md).

The receive-side twin of [[viewer-rlv-send-side-consumers]].
[[viewer-rlv-enforce-receive-side]] gave `sl_rlv::RlvActions` its incoming
half (`actions/receive.rs`), and its own "Verified" section ends on the same
gap the send side had: *still no consumer in the workspace*. On 2026-10-01
that is still true. Outside `sl-rlv`, nothing calls `incoming_chat`,
`incoming_im`, `can_receive_im`, `incoming_session_invite`,
`script_permission`, `away_timeout_seconds` or
`clears_away_on_animation_stop`.

So a worn object's `@recvchat`, `@recvemote`, `@recvim`, `@recvimfrom`,
`@accepttp`, `@accepttprequest`, `@acceptpermission` and `@allowidle` are
parsed, held and listed in the Restrictions window, and change nothing the
user sees. It is also why the RLVa Strings window's two `blocked_recvim`
strings — editable, kept and restorable, as `tests/e2e/rlv.rs` checks — are
never shown anywhere: no incoming IM is ever censored.

What this needs:

- The `RlvActionSource` the send side builds, over the viewer's world, shared
  by both halves (whichever lands first builds it).
- Each receive path asks the façade before it shows anything: local chat and
  emotes (the Nearby transcript and the chat overlay), one-to-one IMs (the
  censored line, and the `blocked_recvim_remote` reply to the sender), group
  and conference invitations (declined or censored), teleport offers and
  requests (auto-accepted), script permission requests (refused, granted or
  asked), and the away timer.
- An end-to-end test per path on the fake grid: hold the restriction through
  the RLVa console (`tests/e2e/rlv.rs` shows how), deliver the message through
  `FakeAgent::with_sim`, and read the conversation, the notification or the
  outbound reply — including that an edited `blocked_recvim` string is the one
  shown.

## Done (2026-12-21)

- `RlvGate` (`sl-viewer-world-api/src/rlv_gate.rs`) gained its receive half
  in `rlv_gate/receive.rs`, over the same world view: `incoming_chat` /
  `heard_chat`, `incoming_im`, `allows_receive_im`,
  `incoming_session_invite`, the teleport offer and request answers
  (`auto_accepts_*`, `allows_*`, `hides_teleport_message`),
  `script_permissions` and the away timer. The mirror of user strings
  (`RlvViewerMirror`) now carries `blocked_recvim`, `blocked_recvim_remote` and
  `blocked_tplurerequest_remote`.
- Chat: the overlay and the Nearby transcript show what `@recvchat`,
  `@recvemote` and their exceptions leave of a line (the ellipsis, or
  nothing).
- IMs: a censored one-to-one IM shows `blocked_recvim` and the sender gets
  `blocked_recvim_remote` as an auto-response (a Linden and an offline IM are
  exempt, as in `llimprocessing.cpp`); the Unavailable auto-response is not
  sent to someone the user may not hear from.
- Invitations: a group session invitation under `@recvim` is not joined
  unless the group is excepted; a conference's line is censored, as
  `llimview.cpp` does. Lines inside an open session are not filtered, as in
  the reference.
- Teleports: `@accepttp` / `@accepttprequest` answer an offer or request
  unasked (before the muted and auto-reject checks, as the reference orders
  them); `@tplure` / `@tprequest` refuse one with the
  `blocked_tplurerequest_remote` reply and no card; `@showloc` or a blocked
  sender replaces the offer's words with "(Hidden)".
- Script permissions: `@addattach`-style locks refuse `PERMISSION_ATTACH`
  and `@tploc` refuses `PERMISSION_TELEPORT`, `@acceptpermission` grants
  `TAKE_CONTROLS` (and `ATTACH` for the user's own rezzed object) unasked; a
  question left with nothing to ask is answered at once, otherwise the card
  (and the experience card) grants what is left. A refusal raises one of two
  new Tip templates, `RLVaBlockedPermissionAttach` and
  `RLVaBlockedPermissionTeleport`.
- The answer to a permission request now leaves the reference's nearby-chat
  line (`notify_cautioned_script_question`, `ScriptQuestionCautionChat*`):
  for a money request, listing the money permission, and — RLVa's
  `rlv_notify` — for somebody else's object while `@acceptpermission` is held,
  listing everything it was asked, granted or denied; the region and position
  are hidden under `@showloc`. The line goes to the overlay and the Nearby
  transcript; `NearbyChatNotice` moved to `sl-viewer-intents` so the notices
  crate can write it.
- A teleport RLV sets going offers no Cancel (`setCanCancelTp(false)`): an
  offer `@accepttp` accepted and an `@tpto=force`. `RlvTeleportCancelLock`
  (`sl-viewer-world-api`'s `rlv.rs`) is locked where they start, read by the
  teleport display at `TeleportStart`, and released when the teleport arrives
  or fails.
- Away: `@allowidle` holds the away timeout at 30 minutes, and the viewer now
  clears Away when its own away animation stops — except under `@allowidle`.
- Tests: unit tests for every gate family in `rlv_gate/receive/tests.rs`; the
  fake-grid stages `chat_and_ims_are_censored_while_rlv_holds_them` (with an
  edited `blocked_recvim`),
  `teleport_offers_are_refused_and_accepted_as_rlv_holds`,
  `a_conference_invitation_is_censored_while_recvim_is_held`,
  `a_teleport_permission_is_refused_while_tploc_is_held` and
  `acceptpermission_grants_unasked_and_tells_nearby_chat` in
  `tests/e2e/rlv.rs`; unit tests for the chat line's contents and the
  teleport display's hold.

Not done: no e2e stage for the away timer (it needs a 30-minute wait), for
group invitations and emotes, or for the uncancellable teleport (the fake
Second Life flavour holds no lure to start one); unit tests cover them.
