---
id: server-fake-grid-group-start-after-founding
title: Fake grid — a group's session refused just after its founding
topic: server
status: done
origin: server-fake-grid-group-chat (2026-12-08)
refs: [server-fake-grid-group-chat, gridspec-group-chat-and-conference, gridspec-group-member-joined-this-login]
---

Context: [context/server.md](../context/server.md).

## What

On Second Life, the founder that opens the session of a group it founded
seconds before is refused "unverified", as a non-member would be, every time
within 2.4 s of the `CreateGroupReply` (five times, 2026-11-19). The same
group's start is taken 2.5 h later. Its `fetch history` asked before the
start reply is answered `403` "You cannot join chat"
(`book/src/gridspec/chat.md` § A line in a group session, § Server history).
The fake grid takes the start at once on both flavours. OpenSim takes it.

## How

First measure how long the refusal lasts, by starting the session again
every few seconds after a founding, until it is taken. Then add a field to
`ChatPolicy` (`sl-fake-grid/src/chat_sessions.rs`) for the time a new
member's start is refused, `None` on OpenSim. The census for it is the
`groups` census's founding, or a leg of `group-chat` that founds a group.

## Done (2026-12-08)

Measured on aditi, the refusal is not a time: it lasts the login.

- The `groups` census, A starting the fresh group's session every 5 s from
  4.4 s after the founding: refused "unverified" all 120 times, for the
  10 minutes asked.
- A REPL probe founded a group, logged out, and logged in 2.5 minutes later:
  the start was taken at once, twice.
- The tertiary joined an open group and started its session 8 s and 18 s
  later: refused "unverified" both times. So it is any membership gained
  during the login, not founding alone.

So the field is a rule, not a duration: `ChatPolicy::members_as_at_login`,
true on Second Life. The groups store notes how many memberships it had
made at each avatar's login (`GroupStore::note_login`, called by the login
endpoint), `GroupInfo::joined_this_login` names the members since, and
`ChatSessions::start_group` refuses their start "unverified". The `groups`
census holds `fresh_start` (A's start right after founding) and
`fresh_start_after_login` (after A logs out and in again, before it leaves
the group). What else such a member is kept from is filed as
[[gridspec-group-member-joined-this-login]].
