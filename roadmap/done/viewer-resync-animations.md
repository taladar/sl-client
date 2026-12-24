---
id: viewer-resync-animations
title: Resync animations action
topic: viewer
status: done
origin: main-menu survey (2026-07-23)
refs: [viewer-p18-3, viewer-render-animation-coverage, viewer-toolbar-customization, viewer-input-rebinding-ui]
---

Context: [context/viewer.md](../context/viewer.md).

World ▸ Resync Animations (Ctrl+S in Firestorm): restart all currently
playing animations so out-of-sync looped animations — couple dances,
furniture sync, machinima shots — realign to a common start time.

Scope:

- Enumerate the active animations on all rendered avatars and restart
  their motions from time zero locally (the reference implementation is
  client-side: it resets each motion's activation timestamp; no wire
  traffic).
- Menu entry + rebindable shortcut; safe to invoke repeatedly.

Reference (Firestorm, read-only): `Tools.ResyncAnimations`
(`menu_viewer.xml` World section) → `fs_resync_animations` handling in
the FS agent/motion glue.

Builds on: the skeleton animation driver ([[viewer-p18-3]], done).

## Done (2026-12-24)

The reference is `FSToolsResyncAnimations` (`llviewermenu.cpp`): for every
avatar object in `gObjectList`, `stopMotion(id, true)` then `startMotion(id)`
over its `mPlayingAnimations`. Ours, in
`sl-viewer-world-avatar/src/resync_animations.rs`:

- **World ▸ Resync Animations**, the first World entry as in the reference,
  on its `Ctrl+S` (a menu accelerator), writes `ResyncAnimations`; one system
  restarts at that frame's time, before both pose drivers.
- **Avatars**: `AnimationPlayback::resync` restarts every animation of each
  in-view avatar's stated set (the avatar has a rendered body). The stated
  set now keeps each animation's sequence number, so a restarted one keeps
  it and the next statement leaves it running. Restarted means sampled from
  zero, eased in again, walk-speed skew and run-out report cleared, and a
  fresh activation stamp in UUID order (the highest UUID the most recent, as
  the reference's walk over its sorted map gives it) — `activate_in_order`,
  now shared with `reconcile_playing`. It also restarts what the set still
  lists but no longer plays (a local stop from the Animation Explorer, a
  played-out gesture), as the reference's set holds those too; an animation
  the grid dropped keeps easing out.
- **Animesh**: a control avatar is an avatar object to the reference, so
  `ControlAvatarState` gained a per-part stated set beside its playing set
  (bounded with it) and `resync` restarts every part of an animesh with a
  control avatar, in one UUID-ordered pass across the linkset.
- **A new automation probe** `animations` (`Probe::Animations`,
  `AnimationsReadout`, `Viewer::animations`, `sl-viewer-ctl animations`):
  each avatar in view and each animesh with what it plays — id, sequence,
  time into it, length, looping, easing out.

Unit tests cover the restart of two avatars at one moment and the kept
sequence, the UUID activation order, a local stop undone and a dropped one
left, avatars and animesh parts out of view left alone, a played-out animesh
motion started again, the probe's round trip and the ctl's lines; the e2e
stage `resync_animations::a_resync_restarts_the_animation_the_avatar_plays`
sits the avatar on the fake grid's pose ball, lets the pose play three
seconds and reads it back near its start under the same sequence number.

Deliberate differences, also in the module documentation: purely local —
the reference's `stopMotion` / `startMotion` on the own avatar run the
agent's hooks (stopping `away` clears the away state and starting it sets it
again, stopping `standup` sends the finish-animation flag) and route through
the overrider, which a playback restart here never reaches; the own
avatar's client-driven locomotion and typing animations, which the reference
has no counterpart of, are left alone. Not added: the reference's toolbar
button (`resync_animations` in `commands.xml`), which waits for a toolbar
that takes commands ([[viewer-toolbar-customization]]); the scope asked for
a **rebindable** shortcut, but `Ctrl+S` is a menu accelerator as in the
reference, and neither viewer can rebind a menu chord — the binding layer
([[viewer-input-rebinding-ui]]) rebinds the world's actions, not menu
entries. Not checked live.
