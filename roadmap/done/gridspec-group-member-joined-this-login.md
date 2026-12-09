---
id: gridspec-group-member-joined-this-login
title: Measure what a member that joined during its login is kept from in a group session
topic: gridspec
status: done
origin: server-fake-grid-group-start-after-founding (2026-12-08)
refs: [server-fake-grid-group-start-after-founding, gridspec-group-chat-and-conference]
---

Context: [context/gridspec.md](../context/gridspec.md).

## Known already

Second Life's chat service knows an agent's groups as they stood at its
login. A member that founded or joined a group since is refused its start
of the group's session "unverified", as a non-member is, until it logs in
again (`book/src/gridspec/chat.md` § A line in a group session). The fake
grid imitates that (`ChatPolicy::members_as_at_login`), for the start
alone.

## To measure

- Whether such a member's lines into the session are refused "generic".
- Whether a line another member says invites it, or reaches it at all.
  `chat_invite_accept_decline` already notes that Second Life "drops
  messages to a fresh member", which this would explain.
- Whether a member that leaves a group during its login can still open the
  session until it logs in again.

The `group-chat` census's C, a non-member, can join the census group, be
measured, and leave again in the same run. Extend
`ChatPolicy::members_as_at_login` in `sl-fake-grid/src/chat_sessions.rs` by
what is found.

## Found (2026-12-09)

The premise was wrong: joining during the login is not what Second Life
refuses. The `group-chat` census gained a seventh leg (`j_*`) and the
`groups` census two readings of B in the fresh group (`fresh_join_start`,
`fresh_join_start_after_founder_login`), run twice on aditi and on the
local OpenSim.

- **The start** is checked against the members as they are now. C, which
  joined the old census group during its login, opened the session at once;
  B joined the group A had just founded and opened its session at once,
  while A's start was refused; B, a member at its login, left the group and
  was refused its start "unverified" at once, and its line "generic". Only
  the founder waits for its next login (`founder_waits_for_login`).
- **The session does not know a member that joined during its login**
  until it opens the session itself: A's line invited it no more than it
  invited B after B left, also in a session opened again after the join, and
  A's roster left it out. Once it opened the session, it was listed and sent
  every line (`fresh_members_unlisted`).
- A member that **left the session** is no longer in the roster a start
  pushes (the fake grid's roster now leaves it out).
- C's accept over the capability, of a session it had opened already, was
  answered **`500`** (`second_accept_refused`).
- A group's session that **everybody left** starts again with an empty
  history (`deserted_forgets_history`).

Two things beside the task came up in the same runs. Aditi sent the roster
pushes to the others again (each twice), which it sent in October and not on
2026-12-03, so the census holds those eight readings as anything on Second
Life. And C's history read held every line of the run while B's were empty,
noted in [[gridspec-group-history-emptied]].

Placing B's fresh-group step took three aditi runs of the `groups` census:
straight before B's leave of the census group it cost that leave its alert,
straight before B's join the join's alert; at the end of the notices leg
every alert came. The `AgentDropGroup` and the join's reply came each time
(`book/src/gridspec/groups.md` § Membership).

The 2026-12-08 REPL note that the tertiary was refused 8 s and 18 s after
joining an open group did not come back; which group it joined is not
recorded.
