---
id: test-groups-census-opensim-kept-invitation
title: The groups census fails on the local OpenSim — no kept invitation for an away B
topic: test
status: done
origin: server-fake-grid-group-start-after-founding (2026-12-08)
refs: [server-fake-grid-group-start-after-founding]
---

Context: [context/test.md](../context/test.md).

## Observation

Three runs of `sl-conformance run --grid opensim groups` on 2026-12-08, at
`1bf2a60` with and without the change of
[[server-fake-grid-group-start-after-founding]] (its founding-time start
disabled for the third run), failed the same way:

- `udp_kept_invitation` and `client_kept_invitation` read "nothing", where
  every earlier run read the `GroupInvitation` OpenSim kept for B while it
  was away. The accepts that follow are then not recorded
  (`udp_accept_*`, `client_accept_*`).
- `notice_list_with_the_notecard` holds three readings joined by `|` (the
  list, "none of the census's", the list again) where one was measured.

The last pass on OpenSim was 2026-12-03 21:38 at `1c7178b`; 37 commits lie
between it and `1bf2a60`. Aditi, `fake-sl` and `fake-opensim` pass at the
same tree.

What the journal shows of one away round: B logs out (19:03:18, the
`LogoutRequest` unanswered, as OpenSim always leaves it), logs in 25 s later,
and `[OfflineIM.V2]` retrieves stored messages for it, but nothing was
stored: `im_offline` holds no row for B, while `os_groups_invites` holds the
invitation's row. So the invitation was made and not kept as an offline
message.

## To find out

- Whether A's invitation was sent while OpenSim still counted B present
  (the census's `AWAY_TIMEOUT` wait against what the region reports).
- Bisect `1c7178b..1bf2a60` with this case (OpenSim needs no cooldown).

## Resolution (2026-12-09)

Neither symptom was a client change. Both came from the grid's own state.

**The kept invitation was OpenSim's.** A's invitation reached OpenSim's
offline path ("Message Sent: Failed" in the groups log), and MariaDB's query
log showed that no row was even counted or inserted. `OfflineIMRegionModule`
subscribes to the message transfer module's `OnUndeliveredMessage` only for
the first region loaded (`m_TransferModule == null`), but `RemoveRegion`
unsubscribes on every region removal. So after any region restart, nothing
is stored offline until the simulator process restarts. The estate census
restarted `Default Region` on 2026-12-07 23:28. That was the only restart
between the last pass (2026-12-03) and the first "nothing" (2026-12-08).
The local OpenSim fork now subscribes once and unsubscribes only when the
last region goes. The census then kept the invitation after a deliberate
region restart. The book's groups chapter states the defect.

**The joined notice list was a split reply.** The census group (the
fixtures' `census_group`) holds 33 notices from earlier runs, and OpenSim's
UDP layer cuts its one oversized `GroupNoticesListReply` into several
complete messages (`Packet.ToBytesMultiple`). The census now joins every
reply read at once, each notice once, as the reference does
(`LLPanelGroupNotices::processNotices`). The viewer's Notices tab had the
same fault: it replaced its list on each reply, so it showed only the last
share. It now merges replies (`merge_notices`, with a unit test).

The census passed on the local OpenSim at `5152d4ab` plus these changes.
