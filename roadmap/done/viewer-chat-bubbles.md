---
id: viewer-chat-bubbles
title: Chat bubbles
topic: viewer
status: done
origin: Vintage-parity coverage audit (2026-07-22)
refs: [viewer-name-tags-billboard-render]
---

Context: [context/viewer.md](../context/viewer.md).

Chat-bubble mode (`UseChatBubbles`): recent nearby-chat lines render
inside the speaker's name tag — whisper in italic, shout in bold, coloured
by speaker type, fading out on a timer — plus the animated typing dots
(`.` `..` `...`) while the avatar types. An alternative chat *display*
mode, off by default like the reference; the tag surface, sizing and fade
machinery come from [[viewer-name-tags-billboard-render]], which this
extends with a multi-line text body per tag.

Reference (Firestorm, read-only): `llhudnametag` (`mVisibleChat` path),
`llvoavatar::idleUpdateNameTagText`.

Deps: [[viewer-name-tags-billboard-render]] (the tag renderer).

## Done (2026-12-22)

- `sl-viewer-world-avatar` `chat_bubbles.rs` keeps each resident's recent
  utterances and typing state (`ChatBubbles`) with the reference's limits:
  12 utterances, 1024 bytes, 8 s per colour stage, forgotten 24 s after the
  last line. Only fully audible say, whisper and shout from an avatar get
  in, after the overlay's gates (mute list, the user's own Do Not Disturb,
  RLV `@recvchat` and `@shownames`). The text is `formatChatMsg`'s: emotes
  as `Name waves`, and "whispers: " and "shouts: " prefixes. Any utterance ends
  the speaker's typing.
- The composer makes a tag a `TagLayout::ChatBubble`. The plain tag's lines
  become the header (black, name size, wrapping). The chat lines follow,
  aged new to normal to old in `ChatColorSelf` / `ChatColorOthers`, whispers
  italic and shouts bold. The typing dots cycle three times a second, and in
  a full bubble they take the oldest line's place.
- Every chat surface (the bubble, the nearby overlay, the Conversations
  transcript of Nearby and the IM tabs) now colours a resident's lines by the
  reference's chain (`getChatColor` with `LGGContactSets::colorize`), shared
  as `resident_chat_color` in `sl-viewer-world-api`'s new `chat_tints.rs`:
  a friend takes `ChatColorFriends` (in nearby chat only while names are
  shown), a blocked resident `ChatColorMuted`, a Linden `ChatColorLinden`
  (three new skin colours with the reference's defaults), a filed non-friend
  is toned to 0.8 opacity, and with `ContactSetsColorizeChat` (Firestorm
  `FSContactSetsColorizeChat`, default off) a filed resident takes their
  set's colour, unless RLV hides names. The people layer publishes the sets
  and who is a filed non-friend as `ChatTints`; `sl-viewer-chat`'s new
  `chat_colors.rs` reads friends, blocks, Lindens and `@shownames` for the
  overlay and the transcript, which re-colour live when any of them moves.
  The reference's Firestorm-agent flag colour is not modelled.
- A chat mention (`secondlife:///app/agent/<id>/mention`) reads as `@` and the
  complete name (`NameRecord::complete_name`, now shared with the transcript's
  link labels), or `(Loading...)` until the name resolves. The reference reads
  the label once on arrival; here it is read as the bubble is drawn, so a late
  name replaces the placeholder.
- The renderer draws a bubble left-aligned with a light band behind the
  header (no shadow on header glyphs). The level of detail drops the oldest
  chat lines and never the header. Bubbles use their own material registry:
  twice the fade distance, and pinned to the screen edge when off screen or
  behind the camera. The new `NameTagFrame` vertex attribute and the shader
  clamp keep the whole bubble on screen. A bubble shows even with name tags
  off, and on the own avatar outside mouselook. Brief mode does not apply.
- Settings `UseChatBubbles` / `UseTypingBubbles` (default off) are on the
  General tab.
- Unit tests cover the limits, ageing, faces, dots, toggles, the composer's
  header, the band, the line dropping and the span styles. The e2e stage
  `what_a_resident_says_shows_in_their_name_tag` has the catalogue NPC
  speak, shout, emote and type, and screenshots the bubble.

Deliberate differences from the reference:

- With chat bubbles on, typing bubbles off and nothing said lately, a typist's
  tag stays a plain tag. The reference draws nothing, so the name vanishes
  while they type.
- A tag `@shownametags` hides keeps no header and still shows what was said.
  The reference keeps the header, and with it the name the restriction
  hides.
- Plain tags are not clamped on screen or pinned at the edge (the reference
  clamps every tag); only bubbles are.
- Name tags keep their own colour chain; the reference's 0.8 tone-down of a
  filed non-friend applies to chat only.
