---
id: test-e2e-live-aditi-conference
title: Live end-to-end test of an ad-hoc conference started from the radar
topic: test
status: done
origin: split out of test-e2e-sweep-live-grid (2026-12-14)
refs: [test-e2e-sweep-live-grid, viewer-conference-start-ui,
  gridspec-group-chat-and-conference, viewer-ui-click-also-touches-the-world,
  test-e2e-three-viewer-aditi-stage-over-scope-cap]
---

Context: [context/automation.md](../context/automation.md).

[[viewer-conference-start-ui]] built the ways to start an ad-hoc conference,
and the `group-chat` census held the protocol live. No end-to-end stage drove
the UI door: a multi-selection that starts one conference, the grid's start
reply moving the tab onto the grid's id, and a line crossing between three
viewers.

## Done

- `tests/e2e/two_avatars.rs`,
  `a_conference_started_from_the_radar_reaches_both_invitees`: Alpha gathers
  Beta and Gamma (a teleport offer each, when they stand apart), selects
  Beta's radar row and `Ctrl`-clicks Gamma's into the selection, and picks IM
  from the multi-selection menu. The viewer logs exactly one
  `ChatSessionStarted`, and Alpha's conference is keyed by the id it names.
  Alpha's line opens the conference in Beta and Gamma under that id, joined
  without a click, and Beta's answer from its own tab reaches Alpha and Gamma.
- It needs `Need::SecondLifeLike`, new in `sl-e2e`: what Second Life does and
  the fake grid imitates, but OpenSim leaves out. It runs on aditi and the
  fake grid (which then imitates Second Life) and skips OpenSim, whose groups
  module holds no ad-hoc conference.
- The automation gained a modified click: `RequestBody::Click` carries
  `modifiers` (`HeldModifiers`, formerly the handle drag's `DragModifiers`),
  held through the press as the drag holds them, and the driver's
  `UiLocator::click_holding`. A unit test holds `Ctrl` through one click and
  not the next.
- Each conversation tab carries a test address by its conversation, as the
  conversations probe names it (`conversations-tab:conference:<session id>`),
  since an invitee's tab is captioned with whatever name the grid gave the
  session.
- The live-aditi profile claims `account:aditi:3` for it.

## Runs

- Fake grid: both backends passed (17 s, 19 s).
- aditi: in-process passed (228 s). The process backend failed once, after
  all three of Alpha's clicks in the radar touched the world object behind
  the window and none reached the radar
  ([[viewer-ui-click-also-touches-the-world]]), and passed on the rerun
  (217 s).
- Both aditi runs went in a scope capped at 60 % of RAM: under coord's 35 %
  scope the three aditi viewers were OOM-killed while still loading
  ([[test-e2e-three-viewer-aditi-stage-over-scope-cap]]).
