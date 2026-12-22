---
id: viewer-name-tags-click-select
title: Name tags — click a tag to select the avatar
topic: viewer
status: done
origin: user request (2026-07); split from viewer-name-tags
refs: [viewer-name-tags-billboard-render, viewer-object-selection-core]
---

Context: [context/viewer.md](../context/viewer.md).

Make the name tag a **click target** that selects the avatar it labels, wiring
the tag into the object-selection foundation ([[viewer-object-selection-core]]).
A click on the tag selects the corresponding avatar exactly as clicking the
avatar's body would, so the selection acts as the anchor for profile / IM /
track actions elsewhere.

Reference (Firestorm, read-only): `llhudnametag` (the tag's pick target),
`llvoavatar`.

Deps: [[viewer-name-tags-billboard-render]] (the tag to click) and
[[viewer-object-selection-core]] (what a click selects).

## Done

What the reference does differs from what this task assumed. No tool there
"selects" an avatar through its tag. The tag is part of the world pick itself:
`LLPipeline::lineSegmentIntersectInWorld` tests every avatar's
`LLHUDNameTag::lineSegmentIntersect` after the world and answers with the
avatar's drawable. So a click on a tag is a click on the avatar for every
tool. The build tool's own selection then refuses an avatar
(`LLSelectMgr::canSelectObject`: "Can't select avatars", unless the debug
`AllowSelectAvatar` is on), as ours already does, so the selection set is
untouched. The profile / IM / track actions hang off the avatar pie, which a
right-click on the tag opens.

Ours now does the same. Each world pick tests the name tags beside what it
draws (`sl-viewer-world-view` `gpu_pick`: `submit_gpu_picks` records the tag
under the cursor with the submission, `on_pick_readback` and the CPU double
answer with the nearer of the two). `NameTagHitTest::hit` places the hit where
`lineSegmentIntersect` does: on the camera-facing plane through the avatar,
so the nearest avatar's tag wins, a prim in front of the avatar hides its tag,
and a tag faded below 0.01 alpha is no target. Every pick consumer therefore
treats a tag as its avatar: the right-click pie, the hover tip, the Alt-click
camera focus (which lands on the avatar's plane rather than in front of the
tag), the double-click teleport, a touch (a tag in front of a prim takes the
click), an inventory drop (give, or wear on the own tag), and the automation's
aim probes.

The right-click and hover tip each had their own tag test ahead of everything
else. Both are gone. The right-click had put the tag in front of the own HUD
attachments too, where the reference tries the HUD first. The inventory drop's
"name tag as a UI node" path is gone as well: a tag is a world mesh and never
in the UI hover map, so a drop on a tag never reached its avatar until the
world pick took tags in.

Unit tests cover the plane hit, the nearest tag winning, a hidden or faded tag
and a miss (`name_tag_billboard`), and the nearer of the drawn hit and the tag
(`gpu_pick`). Not checked live.

Left-clicking the own avatar (or its tag) does not switch the camera to focus
mode as `LLToolPie::handleLeftClickPick` does. That is a gap of the body click,
noted in [[viewer-camera-behavior-options]].
