---
id: gridspec-group-history-emptied
title: Measure what empties Second Life's group chat history
topic: gridspec
status: done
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

## Outcome (2026-12-09): a per-agent read limit

Nothing empties the history. Second Life answers each agent five reads of a
history in a window of about six minutes; a sixth is answered `200` with an
empty array, and so is every read of that agent's for five minutes after it.
Written up in `book/src/gridspec/chat.md` § Server history, "How often an
agent may read it"; imitated by `sl_fake_grid::HistoryReads` (five in 360 s,
300 s empty) on the `FakeSl` flavour; the census's history readings moved
back into `MEASURED`, and both fake flavours pass it.

Four probes on aditi, a temporary two-avatar case (A speaks, A and B read the
census group's history, every read logged with its time; not committed):

1. Slow lines, B polling, a burst, reads over five minutes: B empty from its
   fifth explicit read, during the polling; A empty from its fifth, after its
   reads had been spread over 47 s; the burst changed nothing.
2. Both read five times at once (fifth empty), everybody leaves, A reopens:
   still empty; A reads at 2, 5 and 10 minutes (empty) and 15 (full).
3. Two reads, three at six minutes (all full), and at ten minutes two full and
   then empty.
4. A: three reads, one at 230 s, one at 245 s (empty). B: four reads, one at
   250 s (empty). Both full again 600 s after.

The first fits went wrong until the trace log (`sl-conformance.log`,
`purpose=FetchHistory`) showed the client's own read of the history on every
join, one per avatar per probe. With those counted, a sliding window of five
answered reads, 324–371 s long (304–371 s if empty answers count too), and a
300 s penalty fit every one of the ~110 reads; no four-read model fits, nor a
token bucket or a fixed or anchored window.

Seen once, not chased: in probe 2, B left with A, and when A reopened the
session B's plain accept (no start of its own) was refused `500` and B's later
read answered `403`. Filed as [[gridspec-group-accept-after-leave]].
