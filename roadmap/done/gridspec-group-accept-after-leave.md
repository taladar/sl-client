---
id: gridspec-group-accept-after-leave
title: Measure Second Life's answer to an accept of a reopened group session
topic: gridspec
status: done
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

## Measured (2026-12-09)

The `group-chat` census has B accept over the capability alone twice: in the
leaving leg, after B left while A stays in the session
(`g_accept_after_leave`, then A speaks), and in this login's leg, after
everybody left and A opened the session again and spoke (`j_b_accept`, then
B reads the history). Aditi answered both **`404`** with no body, told
nobody anything, and kept B out: A's next lines were not sent B, and A was
told it was the only participant. With the census's existing legs:

| B stands in the session | accept answered |
| --- | --- |
| invited by a line (`g_accept`), or a conference's `invite` (`c_c_accept`) | `200` |
| left or declined it, not invited since, the session alive or reopened | `404` |
| in it already, after a start of its own (`j_c_accept`) | `500` |

So it is the leave, not the desertion: an accept is answered by where the
agent stands. A start is the only road back, and the viewer opens a group
session with `StartGroupSession` and accepts only on an invitation, so it
needs nothing. The probe's one `500` was not seen again.

`j_b_history` read `200` and an empty array, where the probe had read `403`
fifteen minutes later; B's reads may still have been limited, so the reading
is held but does not tell whether a member outside the session may read the
history.

The fake grid refuses it on its Second Life flavour
(`ChatPolicy::left_accept_refused`, `ChatSessions::accept_refusal`, with a
unit test), and both fake flavours hold the new readings.

## Document

Write the rule into `book/src/gridspec/chat.md` § Group and conference
sessions, hold it in the census, and imitate it in `sl-fake-grid`'s
`chat_sessions`.
