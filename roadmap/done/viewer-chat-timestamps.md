---
id: viewer-chat-timestamps
title: Timestamps in the chat display windows
topic: viewer
status: done
origin: user request (2026-07-22) — the on-disk chat logs carry
  Firestorm-compatible timestamps, the display windows show none
refs: [chat-b9]
---

Context: [context/viewer.md](../context/viewer.md).

Per-line **timestamps in the chat displays**: the nearby-chat window /
toasts and every conversation transcript (IM, group, conference)
prefix each line with `[HH:MM:SS]` — **24-hour, seconds always on**
(the reference makes both optional; we deliberately skip the toggles
for now), and in **SLT** (the grid's Pacific time,
`America/Los_Angeles` with its DST), the clock the reference viewer
shows everywhere. The on-disk chat-log files keep their existing
Firestorm-compatible zone-less local stamps
(`LogLineTime` / `TimestampFormat` in
[`chat_log.rs`](../../sl-proto/src/chat_log.rs)) — display and file
may therefore differ by the local↔SLT offset, exactly as in the
reference. History reloaded from the log files should surface its
stored stamps rather than the load time.

Reference (Firestorm, read-only): `llchathistory.cpp` /
`llfloaterimnearbychat.cpp` (`ChatTimestampFormat`, the
timestamp-prefix settings).

## Done (2027-01-02)

- Every line of the overlay and of the transcripts starts with its SLT time
  (`clock_text` and `line_stamp` in `sl-viewer-kit/src/slt.rs`).
- A live line shows its arrival. An instant message, group or conference line
  for which the grid states a time shows that one, so a message kept while the
  user was offline shows when it was sent.
- History, from the log files or fetched from the grid, shows its own time.
- A transcript line said on another SLT day than the one it is loaded or
  received on has the date in front, `[YYYY/MM/DD HH:MM:SS]`, as the
  reference stamps its history.
- The log reader took today's UTC offset for every line, so a line from before
  a daylight-saving change would have come back an hour off. It now uses the
  offset of the line's own time (`sl-client-common/src/chat_log.rs`).

A line logged without its date (the log's date option off) or without a time
is recalled without a stamp, as its SLT time cannot be told.

Checked by unit tests, and by an end-to-end test
(`a_chat_line_shows_when_it_was_said_and_still_does_after_a_relog`) on the
fake grid, OpenSim and aditi.
