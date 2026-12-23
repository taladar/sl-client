---
id: viewer-announce-incoming-im
title: Announce/auto-open on incoming IM typing
topic: viewer
status: done
origin: debug-settings/chat-lines survey (2026-07-23)
refs: [chat-b3, viewer-social-im-conversations, viewer-voice-call-dialogs]
---

Context: [context/viewer.md](../context/viewer.md).

Firestorm can react to the *typing-start* of an inbound IM — before the
message even arrives — by opening the conversation and posting an
"X is typing an IM to you" notice, plus flashing the conversation entry
on new messages. Our typing tracking exists ([[chat-b3]], done) but is
only shown as a passive per-session indicator.

Scope:

- On inbound IM typing-start, optionally open (or surface) the IM
  session and post a system notice line (`FSAnnounceIncomingIM`).
- Conversation-list flash on new message / typing
  (`FSFlashOnMessage`, `FSNotifyIMFlash`) and optional flash on friend
  status change (`FSIMChatFlashOnFriendStatusChange`).
- All behaviours settings-gated and off by default, matching the
  reference defaults.

Reference (Firestorm, read-only): the `FSAnnounceIncomingIM` /
`FSFlashOnMessage` settings and `fsfloaterim*` consumers.

Builds on: participant typing tracking and the IM conversations UI (both
done).

## Done (2026-12-23)

What the reference does turned out to differ from the scope above in three
ways, and the reference won: `FSFlashOnMessage` is the desktop's attention
for an unfocused window, not a list flash; typing never flashes anything; and
the defaults are not all off (`FSNotifyIMFlash`, `FSNotifyNearbyChatFlash`
and `FSFlashOnObjectIM` are on).

- `sl-viewer-people`'s new `incoming_im.rs` holds the six switches under the
  reference's names, the announcement (a one-to-one typing start with no
  conversation open opens it and posts "Incoming message from" and the
  complete name), and the desktop-attention decision, which the binary's new
  `window_attention.rs` carries to winit (`request_user_attention`, 5 s or
  until focused).
- **A bug this fixed:** a one-to-one typing start used to open the IM tab
  unconditionally, so the message after it found the conversation open and
  the away / busy / autorespond reply was never sent. The tab now opens on a
  typing start only with the announcement on, and then the reply goes at the
  typing start, as the reference's `typingNameCallback` sends it.
- The toolbar Conversations button flashes for a resident's line that arrived
  while the window was closed and stops when the window is shown, the
  reference's `mFlashingSessions`, rather than while any tab is unread; nearby
  chat now flashes it too (default on), and Do Not Disturb, notices and the
  announcement do not.
- A friend's online / offline tip is also written into their open IM, lighting
  its tab only with `FSIMChatFlashOnFriendStatusChange`.
- Preferences: four rows on the chat tab, two on the alerts tab, and the
  object-IM row greyed while the app-icon flash is off (a new dependent-setting
  guard in the preferences shell, the reference's `enabled_control`).

Deliberate differences: the announcement ignores `VoiceCallsFriendsOnly`,
which the viewer does not have yet ([[viewer-voice-call-dialogs]]); the
desktop is asked whenever the window is unfocused on every platform, where the
reference's SDL build on Linux asks only while minimised; and a friend line
whose tab flash is off counts as nothing new (no unread), where the reference
counts it unread without flashing, because here the unread badge *is* the
tab's flash. Not checked live.
