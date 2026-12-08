---
id: gridspec-group-member-joined-this-login
title: Measure what a member that joined during its login is kept from in a group session
topic: gridspec
status: ready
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
