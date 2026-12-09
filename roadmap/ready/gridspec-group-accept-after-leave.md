---
id: gridspec-group-accept-after-leave
title: Measure Second Life's answer to an accept of a reopened group session
topic: gridspec
status: ready
origin: gridspec-group-history-emptied (2026-12-09)
refs: [gridspec-group-history-emptied, server-fake-grid-group-chat]
---

Context: [context/gridspec.md](../context/gridspec.md).

## Seen once

A history probe on aditi (2026-12-09) had A and B leave the census group's
session, then A start it again and say a line, then B accept it as the
client does (`Command::AcceptChatInvite`, no start of its own). Second Life
answered B's accept `500` (the trace log's `purpose=Answer`, 17:47:27 UTC),
and fifteen minutes later B's `fetch history` answered `403` "You cannot join
chat" where A's read the session's two lines. So B was not in the reopened
session.

The `group-chat` census never meets it: when B joins again after a leave it
starts the session itself first (`StartGroupSession` and then the accept), and
that is taken. The fake grid refuses a second accept `500` only to an agent
that has joined already (`second_accept_refused`), so it takes B's accept here.

## Discover

Whether it is the leave, the session being deserted and reopened, or an
accept without a start: in a probe or a census leg, have B accept a reopened
session after leaving it, accept one it never left, and accept after a start
of its own; read B's history and whether B hears A's next line after each.

## Document

Write the rule into `book/src/gridspec/chat.md` § Group and conference
sessions, hold it in the census, and imitate it in `sl-fake-grid`'s
`chat_sessions`.
