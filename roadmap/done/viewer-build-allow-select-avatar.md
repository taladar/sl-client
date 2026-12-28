---
id: viewer-build-allow-select-avatar
title: Advanced ▸ Avatar ▸ Character Tests ▸ Allow Select Avatar
topic: viewer
status: done
origin: split out of viewer-avatar-debug-tools (2026-12-28)
refs: [viewer-avatar-debug-tools, viewer-build-selection-filters]
---

Context: [context/viewer.md](../context/viewer.md).

The reference's `AllowSelectAvatar` debug toggle (Develop ▸ Avatar ▸
Character Tests ▸ Allow Select Avatar, a checked `ToggleControl`), which
[[viewer-avatar-debug-tools]] left out because the build selection here
takes no avatar at all (`sl-viewer-edit`'s `edit_selection` skips avatars
outright).

With it on, the reference's `LLSelectMgr` lets the select tool pick an
avatar (`lltoolselect.cpp`), the rotate manipulator turn it
(`llmaniprotate.cpp`), and a camera reset clears the position overrides it
left (`llagentcamera.cpp`); `llselectmgr.cpp` keeps the build floater from
treating the avatar as an object. Port those paths: the setting
(`AllowSelectAvatar`, default off), the menu check mark, and the edit
selection / move / rotate handling of a selected avatar, with tests in the
edit crate.

## Done (2026-12-28)

- `AllowSelectAvatar`, off and **not saved** (the reference's `Persist` 0,
  where this task first said persisted), declared by `sl-viewer-edit`'s new
  `edit_avatar` module; Advanced ▸ Avatar ▸ Character Tests ▸ **Allow Select
  Avatar** checks and toggles it.
- With it on, a click of the select tool whose ray first strikes an avatar
  (its body, a body part or a worn rigged mesh, all `AvatarPickTarget`)
  selects the avatar's object (`edit_selection`'s `pressed_object`, which
  the selection probes answer through too). The rubber band still sweeps no
  avatar, as the reference's.
- Move and rotate manipulators and the Object tab's position and rotation
  fields move and turn a selected avatar in this viewer only: nothing is
  sent for it, a stretch leaves it out (as `LLManipScale` does), a size field
  does nothing. The pose is held in the new
  `sl-viewer-world-api::avatar_pose_override::AvatarPoseOverrides`:
  `sl-viewer-world-view`'s `hold_avatar_pose_overrides` draws the body there
  after the dead-reckoner (keeping the anchor's root-drop offset, and moving
  the eased pose so a release glides back), and `edit_avatar` keeps the
  avatar's object node there against the grid's updates so the manipulator
  stays on the body (`overrideObjectUpdates` / `overrideAvatarUpdates`). A
  seated avatar is not held.
- Turning the **own** avatar turns the heading the movement controls hold
  (`AvatarControls::forced_heading`, the reference's `gAgent.resetAxes`),
  which the grid is told like any turn; its position is held like anyone's.
- The overrides outlive the selection (`mAvatarOverridesMap`) and end when
  the switch goes off (which also deselects the selected avatars), when the
  avatar leaves, and for a lone selected avatar on a view reset (`Escape` in
  build mode, or a `CameraRequest::Reset`).
- Tests: the override store (world-api); the held anchor and the seated
  exception (world-view); the switch's declaration, the hold against a grid
  update and after deselection, the own avatar's heading, an edit with the
  switch off, the switch going off, the view reset and a departed avatar
  (edit, `edit_avatar/tests.rs`); a click selecting an avatar only while
  allowed (`edit_selection`).

Deliberate differences:

- No `MultipleObjectUpdate` is sent for an avatar (the reference sends one,
  which no grid acts on).
- The view reset releases the lone selected avatar. The reference's
  `resetView` hands the node's override to the map and the next
  `overrideAvatarUpdates` takes it back, so there it changes nothing,
  against its own comment; this follows the comment.
- Switching off deselects the selected avatars; the reference leaves them
  selected but stops holding them.
- Rotating the own avatar does not unlock a camera focused on it
  (`setFocusOnAvatar(false)` in `LLManipRotate::drag`).
- The reference also drops the overrides when the Build floater is hidden
  with an empty selection while its pie tool is current; here they last
  until the switch goes off.

Not checked live.
