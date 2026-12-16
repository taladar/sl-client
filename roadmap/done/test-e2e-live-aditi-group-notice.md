---
id: test-e2e-live-aditi-group-notice
title: End-to-end test of a group notice between two avatars
topic: test
status: done
origin: split out of test-e2e-sweep-live-grid (2026-12-16)
refs: [test-e2e-sweep-live-grid, test-group-notice]
---

Context: [context/automation.md](../context/automation.md).

[[test-group-notice]] measured a notice's round trip at the protocol level,
on OpenSim; its aditi run was left with the batch. No stage drove the group
profile's Notices tab at all.

## The stage

`a_group_notice_goes_round` (`tests/e2e/two_avatars.rs`) runs as
`a_group_notice_reaches_the_other_member_and_both_lists` on the fake grid,
in a group Alpha founded with Beta in it, and as
`a_live_group_notice_reaches_the_other_member_and_both_lists` on a live grid,
in the census group (`gs census …`) the test avatars share. Each viewer opens
the group's profile from its Groups tab and shows the Notices tab; whichever
of the two is offered the compose area posts a notice with a run-stamped
subject. The other is shown its card, subject and message, and answers it;
the poster's compose fields are emptied; both notice lists name the notice;
and the other selects it there and reads the message the grid sends back for
it, which raises no card.

## What it found

- **The founder was offered no notice to post on Second Life.** The window
  read its powers from the group profile reply's `PowersMask`, which Second
  Life fills with everyone's powers even for the founder
  (`book/src/gridspec/groups.md` § Founding). The reference reads the
  agent's own membership (`LLAgent::hasPowerInGroup`), and so does the window
  now: `GroupProfileState::agent_powers`, kept from `GroupsModel` by
  `sync_agent_powers`, which re-lays out the panels when a role change
  re-sends the membership.
- **A keyed window opened partly under the chat bar.** A window spawned and
  shown in one frame was fitted to the screen at its first layout, before its
  content slot had its size, so the fit moved nothing and the window then
  grew to its real height: the group profile, at 1280×720, put its message
  field under the chat bar where no click reached it. The fit now waits until
  the slot is laid out at the size it asked for (`content_laid_out`).
- **A member's notice list did not list a new notice.** The reference asks
  for the list again when a notice of the group arrives
  (`LLGroupActions::refresh_notices`); the window now does too, which also
  lists it for the poster, who is sent the notice as well.
- **Sent notices stayed in the compose fields.** They are emptied on Send,
  as the reference's are.

The stage's own census-group lookup also read the Groups tab once and so
could fail on a list read before the memberships arrived; it now waits until
the census group is listed by every viewer, and a failure names what each
listed.

The `tertiary` aditi avatar, joined to the census group for the group
history stage in November, was in no group at all by 2026-12-16; it was
joined again with `join_group` from `sl-repl`.

## Runs

Before the fixes the fake-grid stage failed on the covered message field and
then on the member's list, and aditi on the founder's missing compose area.
After them, 2026-12-16: the fake grid passed on both backends (10 s, 9 s),
aditi on both (148 s, 184 s) and the local OpenSim on both (16 s, 11 s). One
aditi attempt before that lost Alpha's viewer to the kernel's global
out-of-memory killer while it settled after login, at 12.8 GB of anonymous
memory, before the stage's body began.

Unit tests cover the window taking its powers from the membership (and
dropping one the membership takes away), a notice to the group asking for
its list again while one to another group does not, and the fit on open
waiting for the content slot's size.
