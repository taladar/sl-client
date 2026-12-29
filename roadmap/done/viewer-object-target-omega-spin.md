---
id: viewer-object-target-omega-spin
title: Client-side llTargetOmega spin for non-physical prims
topic: viewer
status: done
origin: script-interface survey (2026-07-23)
refs: [viewer-p31-2, viewer-physical-object-spin-axis-frame]
---

Context: [context/viewer.md](../context/viewer.md).

`llTargetOmega` on a non-physical prim is a purely client-side effect:
the sim sends the angular velocity in the object update and each viewer
integrates the rotation locally (nothing moves server-side). Our
`physics.rs` applies `angular_velocity` only to objects carrying
`FLAGS_USE_PHYSICS` (verified: `is_physical_root` gates the
`PhysicalObject` marker), so spinning signs, windmills, fans, and dance
balls — the overwhelmingly common non-physical case — never rotate.

Scope:

- Drive a continuous local rotation for non-physical objects with a
  non-zero `angular_velocity`, integrating per frame like the reference
  (`applyAngularVelocity` in the object updater).
- Child-prim spin composes with the parent transform (spinning child in
  a static linkset); attachments spin too.
- Zeroed angular velocity (script calls `llTargetOmega` with gain 0 or
  spin 0) stops the spin and leaves the current authored rotation.
- Keep the physical-object path untouched — spin there already comes
  from the dead-reckoning integrator.

Reference (Firestorm, read-only): `LLViewerObject::processUpdateMessage`
angular-velocity handling and `llviewerobject.cpp` client-side rotation
integration.

Builds on: the object update pipeline and the existing `angular_step`
integrator in `physics.rs` ([[viewer-p31-2]]).

## As implemented (2026-12-29)

The object ingest path keeps an `ObjectSpin` (`sl-viewer-world-api`) on every
prim that spins and is not a physical root. `drive_object_spin`, in
`sl-viewer-world-view`'s new `object_spin` module, turns the object entity each
frame, slowed by the region's time dilation. A spinning root carries its linkset
and whoever sits on it, a child turns within its linkset, and a worn prim turns
on its attachment point.

- The axis is in the parent's frame, as in the reference.
- An update that leaves the authored rotation alone (a move, a new speed) keeps
  how far the prim has turned. A new authored rotation starts over from it.
- The colliders a spin moves are kept in the moving set instead of the static
  raycast index, which would otherwise be rebuilt every frame.
- Trees, grass and avatars do not spin.

Differences from the reference:

- A spin stopped by a terse update leaves the reference's prim at the angle it
  had reached, and one stopped by a full update puts it back at its authored
  rotation. Ours always goes back.
- A selected prim stops at its authored rotation, where the reference's stops at
  the angle it had reached. The build tools show and send the authored one.
- Selecting a whole linkset holds its children through the root, since our
  selection names only the root.

The integrator for physical objects was left alone, but reading it turned up
[[viewer-physical-object-spin-axis-frame]].
