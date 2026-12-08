---
id: server-fake-grid-group-start-after-founding
title: Fake grid — a group's session refused just after its founding
topic: server
status: ready
origin: server-fake-grid-group-chat (2026-12-08)
refs: [server-fake-grid-group-chat, gridspec-group-chat-and-conference]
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
