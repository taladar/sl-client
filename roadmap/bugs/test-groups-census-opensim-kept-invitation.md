---
id: test-groups-census-opensim-kept-invitation
title: The groups census fails on the local OpenSim — no kept invitation for an away B
topic: test
status: bugs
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
