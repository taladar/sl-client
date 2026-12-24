---
id: viewer-animation-explorer
title: Animation explorer — what is animating whom
topic: viewer
status: done
origin: Vintage-parity coverage audit (2026-07-22)
blocked_by: [viewer-ui-widget-scaffold, viewer-ui-virtualized-list]
---

Context: [context/viewer.md](../context/viewer.md).

Firestorm's animation explorer: a live list of the animations currently
playing on the own avatar (and, in the reference, recently triggered ones) —
each row naming the animation asset, its priority, and the *object / agent
that triggered it* — with actions to **stop** a selected animation and to
**revoke** the triggering object's animation permission. The data all exists:
`AvatarAnimation` decode (`protocol-40` physical/event lists), the animation
registry in `animations.rs`, and the permission registry from the permission
roadmap (revoke path).

Useful against griefing (stop an unwanted animation and revoke its source)
and for creators (see priorities fight in real time).

Reference (Firestorm, read-only): `fsfloateranimationexplorer` /
`floater_animation_explorer.xml`.

Note (2026-08-19): as with the sound explorer, the **blacklist** half is
already built — [[viewer-derender-blacklist]] shipped `DerenderKind::Animation`
and the refusal (`animations.rs` drops a blacklisted animation from the
authoritative `AvatarAnimation` set, so it never starts and its asset is never
fetched). Add the reference's **Blacklist** action here (its
`animationexplorer.cpp` writes an `AT_ANIMATION` entry) — a `RequestDerender`
with that kind — which makes "stop this animation for good" work across
relogs, next to the one-shot stop and the permission revoke.

Builds on: the animation registry + `protocol-40` decode + the permission
revoke command.

## Done (2026-12-24)

`sl-viewer-world-avatar/src/animation_explorer.rs`, World ▸ Animation
Explorer:

- **The record**, `RecentAnimations`: every `(source, animation)` pair an
  `AvatarAnimation` of the own avatar newly lists in its
  `AnimationSourceList`, stamped with the session clock, the newest 100 kept,
  recorded whether or not the window is open; the own agent's pairs only
  while it is open, a nil source (Second Life's default `stand`) and a
  blacklisted animation never. A pair is *still playing* while the latest
  statement lists it. Cleared when another agent logs in.
- **The window**: Played by / Played / Priority, newest first, sortable, its
  sort and widths persisted. An object source is named by one
  `RequestObjectPropertiesFamily`, its id until the answer; an avatar source
  by the name cache. Played is "Still playing" or "N seconds ago"; Priority
  is the decoded asset's base priority or "unknown". No Owned Animations
  hides the own agent's rows.
- **Actions** on the selected row: Stop (local ease-out + `AgentAnimation`
  stop), Stop and Revoke (also `RevokePermissions` naming the source with
  every bit, never the own agent), Blacklist (also a permanent
  `DerenderKind::Animation` entry under the row's source name).

Unit tests cover the record (first appearance, re-listing, the own agent
while closed, the cap, the revision), the rows (order, the filter, the
cells), the sort, the naming and each action's plan; the e2e stage
`animation_explorer::an_objects_animation_is_listed_and_stopped_and_revoked`
sits the avatar on the fake grid's pose ball, finds the row under the ball's
name as still playing, presses Stop and Revoke, checks the grid hears the
stop and the all-bits revoke of the ball, and the row turning to "seconds
ago".

Deliberate differences, also in the module documentation: no preview pane
(the dummy avatar playing the selection — [[viewer-avatar-preview-studio]]);
a source not in view is listed under its id rather than left out; the name
comes from `RequestObjectPropertiesFamily` rather than a select / deselect;
Stop and Revoke does not first look the source up among the objects in view;
the Played column counts every second rather than every five. Not checked
live.
