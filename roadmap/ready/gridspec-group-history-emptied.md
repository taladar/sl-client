---
id: gridspec-group-history-emptied
title: Measure what empties Second Life's group chat history
topic: gridspec
status: ready
origin: server-fake-grid-group-chat (2026-12-08)
refs: [gridspec-group-chat-and-conference, server-fake-grid-group-chat]
---

Context: [context/gridspec.md](../context/gridspec.md).

## Known already

The `group-chat` census reads a group session's `fetch history` on aditi. It
holds the session's lines of the run in order after ten lines, and again ten
seconds later. After A says ten lines in 2.5 s, then twenty and thirty more,
it reads an empty array every time, still empty after B logs out, comes back
and joins again (`book/src/gridspec/chat.md` § Server history). So the size
of the history and a second read do not empty it.

## Discover

What does: the burst's rate, a count of lines, a time since the first line,
the session going quiet, or something the server does by itself. Vary one at a
time in a probe beside the census (a slower burst, the same lines without the
burst, a wait of a minute and of ten before reading) and say how many lines
the history keeps.

## Document

Write the rule into § Server history. The fake grid keeps every line of the
live session (`sl-fake-grid`'s `chat_sessions`), and the census holds the
readings after the bursts and the return on live grids alone
(`MEASURED_LIVE` in `group_chat.rs`). Once the rule is known, imitate it on
the `FakeSl` flavour and move those readings back into `MEASURED`.

## Seen 2026-12-09: not emptied, empty to B

The aditi run of 2026-12-09 read the same session's history by two
avatars. B's reads after the three bursts were empty, as before, and still
empty after its return. But C, which joined the group later in the same run,
read `200` and **all 70 lines**: the run's earlier lines, every burst line,
the line said while B was away and the lines just before its read. The
history pushed with C's start reply held the same. So nothing empties the
history; something makes B's reads come back empty. Candidates: how often B
has read it (it polls every second for up to 15 s after each burst), B's
leave, decline and rejoin earlier in the run, or B's moderation. Vary those
first.
