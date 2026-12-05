---
id: viewer-stop-animating-me
title: Stop animating me — stop every own animation, reset the overrides, revoke animation permissions
topic: viewer
status: done
origin: gridspec-animations (2026-10-19)
refs: [gridspec-animations, viewer-animation-overrider]
---

Context: [context/viewer.md](../context/viewer.md).

The reference's *Stop animating me* (`LLAgent::stopCurrentAnimations`) is the
only way out of an animation nobody will stop: both grids keep a script's
animation playing after its object is deleted, and on Second Life an
`llSetAnimationOverride` posture stays until it is reset
(`book/src/gridspec/avatars.md` § Animations, measured by `animations`). Our
viewer has no such action.

What the reference does, in order:

1. stops every animation in the own avatar's signalled set except
   `do_not_disturb` and `sit_ground_constrained`, in one `AgentAnimation`
   (`sendAnimationRequests`, skipped when the list is empty);
2. sends the reset: one `AgentAnimation` block stopping the **nil** id
   (`sendAnimationStateReset`) — measured to clear Second Life's posture
   override and to change nothing on OpenSim;
3. when `RevokePermsOnStopAnimation` is set, revokes `TRIGGER_ANIMATION` and
   `OVERRIDE_ANIMATIONS` region-wide (`RevokePermissions` with the region id,
   `Session::revoke_script_permissions`), and stands the avatar up if it sat,
   since the sit's auto-granted permission is gone.

Wire it as a menu action (the reference has it in the avatar's own pie and
under World/Avatar), with a preference for the revoke. Hold it with an e2e
test against both fake flavours (the commands the grid hears) and a unit test
of which animations are stopped.

## Done (2026-12-05)

Avatar ▸ Avatar Health carries both of the reference's entries: *Stop Avatar
Animations* (`stop`, on `Alt+Shift+A`) and *Stop Avatar Animations & Revoke
Permissions* (`stoprevoke`). They write a `StopOwnAnimations` message that
`sl-viewer-world-avatar/src/stop_animations.rs` carries out in the reference's
order: the signalled set's stop (eased out locally at once, as `stopMotion`
does), the nil reset, the region-wide revoke of `TRIGGER_ANIMATION |
OVERRIDE_ANIMATIONS` plus a stand from an object (revoking entry only, while
`RevokePermsOnStopAnimation` is on, default true, a debug setting as in the
reference), then `stand` again unless the avatar sits on the ground.

`Session::revoke_script_permissions` now knows a revoke naming the root
region's id reaches every grant in that region (attachments and uncached
holders too, as OpenSim's `HandleRevokePermissions` walks every object group),
so the grant mirror stays true after it.

Left out on purpose: Firestorm's `FSPlayDefaultBentoAnimation` (off by default
there, no such option here) and the re-assertion of an animation overrider's
*Always* animations (no overrider yet, `viewer-animation-overrider`). Neither
the reference's self pie nor its attachment pie carries the entry, so neither
of ours does.

Tests: `stop_animations` unit tests (the plan, both entries, the preference,
the ground sit, the local stop),
`a_region_wide_revoke_reaches_every_grant_in_the_region` in
`sl-proto/tests/lifecycle.rs`, the pinned menu tables, and the e2e
`stop_animations::both_stops_reach_the_grid_as_the_reference_sends_them`
against both fake flavours.
