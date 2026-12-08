---
id: server-fake-grid-group-chat
title: Fake grid — group chat sessions and conferences
topic: server
status: done
origin: server-fake-grid-groups (2026-10-15)
refs: [server-fake-grid-groups, gridspec-group-chat-and-conference, server-fake-grid-im-relay]
blocked_by: [gridspec-group-chat-and-conference]
---

Context: [context/server.md](../context/server.md).

## What

The fake grid holds groups ([[server-fake-grid-groups]]) but no group chat:
a `SessionGroupStart` and the messages sent into a group session go nowhere.
Fan group session messages out to the members as each grid does, with the
history Second Life keeps and the membership propagation delay it shows.

## How

Implement what [[gridspec-group-chat-and-conference]] measures, per
`ImitatedGrid` flavour (a field of `GroupsPolicy` per divergence), and hold
it to the measurement with that task's conformance cases run against `FakeSl`
and `FakeOpensim`.

## Measured (gridspec-group-chat-and-conference, 2026-10-15)

What to imitate per flavour is `book/src/gridspec/chat.md` § Group and
conference sessions, held by the `group-chat` census; add `FakeSl` /
`FakeOpensim` to its grids (it needs a third fake avatar) once the sessions
exist. The divergences that need a `GroupsPolicy` field:

- **The line**: Second Life passes a session line on with `from_group`
  clear, no region, estate 0, the time and the group's name as the bucket;
  OpenSim with `from_group` set, a region, estate 1, the time, the group's
  name. Both send it back to its sender. Second Life refuses a line with an
  empty bucket (`ChatterBoxSessionEventReply` "message", error "generic").
- **Before joining**: the first line reaches a member who has not joined as
  a `ChatterBoxInvitation` carrying it (dialog 17); OpenSim adds a roster
  push entering the member.
- **The start**: a `ChatterBoxSessionStartReply` under the group's id (with
  voice on Second Life), and a roster push — Second Life's lists the online
  members and marks the owner moderator.
- **`accept invitation`**: Second Life answers `200` and an empty map and
  pushes the roster; OpenSim has no `ChatSessionRequest`.
- **A non-member**: Second Life refuses its start ("unverified") and its
  lines ("generic"); OpenSim takes both and passes the lines on.
- **Moderation** (Second Life): `mute update` answers `200` `{}`, pushes a
  roster entry with `mutes.text` and no transition to the moderator and the
  muted, and refuses the muted member's lines ("generic").
- **Leave / decline**: Second Life pushes `LEAVE`, stops sending the member
  lines and tells a lone speaker "You are the only participant in this IM
  session. Your message is not being broadcast at this time." (from nil,
  "Second Life"); OpenSim ignores both and keeps sending.
- **Away**: nothing is kept on either grid.
- **History** (Second Life only): `fetch history` answers an array of `{ from,
  from_id, message, num, time }`, the live session's lines in order (not a
  refused one, not an earlier session's); the census also records it empty
  after a burst — imitate that only once what empties it is known.

## Conferences (moved from server-fake-grid-im-relay, 2026-10-23)

The instant-message relay is in (`sl-fake-grid/src/messages.rs`); the
conferences that ride it were left for this task, which builds the session
machinery they share with group sessions. As measured by
gridspec-group-chat-and-conference (2026-10-15):

Conferences ride the same relay (`book/src/gridspec/chat.md` § A conference;
the `group-chat` census states both grids' answers). On Second Life's flavour:
`start conference` over `ChatSessionRequest` answered with a start reply
moving the client's id onto one the grid mints, named "*starter's name*
Conference", with voice, and a roster push; the invitees told nothing until
the first line, which reaches each one who has not accepted as a
`ChatterBoxInvitation` (dialog 17, `from_group` clear, the conference's name
as the bucket); after `accept invitation` (`200` `{}`) the lines go over UDP,
back to the sender too. A decline or a leave ends the lines to that avatar;
`invite` tells the invitee nothing until it accepts; the conference outlives
its starter, and a lone speaker is told it is the only participant. A
conference's `fetch history` answers `403` "You cannot join chat". On
OpenSim's flavour there are no conferences: nobody is invited, the start gets
no reply, and each line comes back to its sender alone, as a group line under
the viewer's id.

The `group-chat` census holds both; once it runs on the fake flavours, its
conference legs are held there too.

## Outcome (2026-12-08)

- The new `sl-fake-grid` `chat_sessions` module keeps every group session
  and conference for the whole grid (`GridCore::chat_sessions`), each agent
  joined, invited by somebody, or out. A responder on each session acts on
  the group start, the lines, the UDP conference start and the leave, and
  `SimSession` hands the `ChatSessionRequest` methods to the driver
  (`set_chat_sessions_kept_by_driver`, `CapsDispatch::ChatSession` with a
  `ChatSessionAsk` answered by `SimCaps::chat_session_response`). The new
  `mute update` method has its constant (`CHAT_SESSION_MUTE_UPDATE`), and a
  refused line is sent with the new `chatterbox_session_event_reply_to_llsd`.
- Every divergence is a field of `ChatPolicy` (`GroupsPolicy::chat`): how a
  line is stated, voice, whom a start's roster enters, an invitation that
  comes with a roster and admits the invitee, the empty bucket refused, a
  group's session its members' alone, a leave, a decline and a logout taking
  the agent out (and the lone-speaker notice), conferences with moderation
  and a history, and OpenSim's forgetting at every new session of an avatar
  (`ResetAgentGroupChatSessions`). Moderation, a leave and an invitation tell
  nobody, as the December re-measurement on aditi found, not the October
  roster pushes described above.
- `FakeGrid::open_conference` and `has_joined_chat_session` open a
  conference in the grid's store and read who joined it; the viewer e2e test
  `a_conference_invitation_is_joined_without_a_click` uses them, since its
  accept now reaches the grid rather than the session's own registry.
- `ServerEvent::SessionMessageSent` now carries the name, place and bucket
  the viewer wrote, which OpenSim passes on.
- The `group-chat` census runs on `FakeSl` and `FakeOpensim`, offline on
  every test run. Its roster lines are stated in the order of the names (the
  client orders them by agent id, which the fake accounts do not share with
  aditi's), and a bucket without its length (a conference's is named for its
  starter's legacy name). The history readings after the bursts and after B's
  return are held on the live grids alone (`MEASURED_LIVE`): what empties
  Second Life's history is not measured, so the fake grid keeps every line of
  the live session, as the task said ([[gridspec-group-history-emptied]]).
- The census's `c_c_accept_sessions` is held as anything on Second Life: the
  census's own accept over the capability brings C a roster before the client
  holds the conference again (it dropped it on declining), which the client
  reads for no session. aditi's slower event queue hid the race; the fake
  grid's lost it in one run of four. Swapping the two accepts was tried on
  aditi and measures something else: Second Life refuses the second accept
  (`book/src/gridspec/chat.md`).
- Not done: the membership propagation delay (Second Life refusing a group's
  start "unverified" within 2.4 s of founding it), filed as
  [[server-fake-grid-group-start-after-founding]], since the window is not
  measured. Also not done: the roster pushes Second Life sends in one run and
  not the next (held as anything), and voice.
