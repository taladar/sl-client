---
id: viewer-seated-region-crossing
title: Seamless seated region crossing (keep sit-implied permissions)
topic: viewer
status: done
origin: user question during viewer-sit-target-and-stand-button (2026-08-05)
refs: [viewer-sit-target-and-stand-button, viewer-sit-stand-actions,
  viewer-deleted-seat-rider-snaps-back, test-e2e-ground-aim-never-settles-on-aditi]
---

Context: [context/viewer.md](../context/viewer.md).

## Done (2026-12-15)

The viewer, seated on a scripted vehicle, rides it over a border on the local
OpenSim and on aditi. On both backends of both grids, every frame of the ride
keeps it seated on the vehicle in the session and in the drawn scene, within
0.5 m of its seated offset, and no `ScriptQuestion` comes (*Live ride* below).
The ride found two bugs in the viewer's hand-over, both fixed. The permission
churn the task was filed for does not happen on either grid
(*From gridspec-seated-crossing*).

When a **vehicle carrying a seated avatar crosses a region border**, Second Life
does a transient unsit / resit (largely simulator-side) as the object is handed
to the destination sim. That transient unsit tends to
**revoke the sit-implied script permissions** — `PERMISSION_TAKE_CONTROLS`,
`PERMISSION_TRACK_CAMERA`, `PERMISSION_TRIGGER_ANIMATION`, which sitting on a
scripted object grants without a dialog — so the destination sim's script has to
re-request them, and in the chaos of the crossing that re-request can error or
briefly break steering / camera / the sit animation. The user wants to avoid
that churn.

What already holds (do not re-do):

- The **session keeps the seat across a plain crossing**:
  `promote_child_to_root` leaves `SitState::Seated` intact and does **not** call
  `drop_inworld_grants` (only a real teleport / stand does), so `Session::seat`
  and the in-world script grants survive the border. `SlAgentParcel::seated_on`
  stays set (movement keeps routing the keys to the vehicle, not the avatar).
- **Placement** ([[viewer-sit-target-and-stand-button]]): the seated anchor is
  driven from its seat by the seat's *scoped* id, retargeted from each avatar
  `ObjectUpdate`'s `ParentID`. The vehicle's **region-local id changes** across
  the border (the destination sim's own id space), but a `ScopedObjectId` is
  `circuit + local id`, so the new region's ids never collide with the old
  region's — the retarget lands on the right entity. (The scripted sit
  **camera** instead keys on the vehicle's stable grid-wide `ObjectKey`, so it
  survives the local-id change directly.) (Corrected 2026-12-15: the old
  vehicle's `ObjectRemoved` does *not* wait for the riders' re-send. The
  session retires the old copy the moment the region entered announces its
  own, before the riders are re-sent; see *Live ride* below.)

What this task is:

- **Preserve the sit-implied permissions through the crossing** so the
  destination script's re-request auto-grants (we are still seated) rather than
  dialoguing or erroring — the crux of the user's concern. Verify the
  script-permission subsystem auto-grants the controls / camera / animation trio
  while seated, and that a crossing does not transiently drop the grant on our
  side (it should not, per above — confirm and test).
- **Seamless placement across the border** — no visible unsit flicker or twitch
  as the seat retargets; interpolate / hold the seated pose across the handoff.
- Depends on the broader cross-region object handoff (neighbour → root
  promotion, new-circuit object streaming) being solid for the vehicle itself.

Reference (Firestorm, read-only): `LLAgent` sit / crossing handling, the vehicle
region-crossing path; `process_avatar_sit_response` re-grant flow.

## Progress (2026-08-07)

The **client-side invariant is pinned by a test**
(`sl-proto` `region_crossing_preserves_seat_and_inworld_grants`): a crossing
keeps `Session::seat()` **and** the sit-implied in-world script grants (the
controls / camera / animation trio), unlike a real teleport which clears both
(`teleport_clears_seat`, `teleport_drops_inworld_grants_keeps_attachment`). So
our mirror does not spuriously revoke the permissions mid-crossing — the
destination sim's re-grant lands cleanly.

Still **pending live verification on aditi**: OpenSim has
**no scripted vehicle** to sit on and carry across a border, so the end-to-end
seated-vehicle crossing (seamless placement, no permission churn) can only be
exercised on aditi — to be done after the rest of the teleport/crossing work is
solid. (Qualified 2026-09-03: what needs a *scripted* vehicle is the permission
churn. The **handover** — the vehicle killed in one region and rezzed in the
next under new local ids, with its riders re-parented — is scriptable offline,
and [[test-fake-grid-seated-crossing]] covered it — done.) (A separate
walk-crossing movement lockup surfaced live —
[[viewer-crossing-movement-locks-up]].)

## Parity-audit addendum (2026-08-19)

Addition from the audit of `fsregioncross.cpp`: the FS/Animats adaptive
extrapolation-time limit for ridden vehicles. We implement the LL
behaviour — a fixed 1 s crossing cap with zeroed acceleration
(`sl-viewer-world-view/src/physics.rs`,
`REGION_CROSSING_CAP_SECS`). The reference low-pass filters the ridden
object's object-frame velocity/angular velocity and sets the
extrapolation limit to error-budget / current-deviation (settings
FSRegionCrossingSmoothingTime, FSRegionCrossingPositionErrorLimit,
FSRegionCrossingAngleErrorLimit), applied only to sat-upon objects that
have moved and are outside the 0..256 m region bounds — so smooth
vehicles extrapolate longer through a crossing and erratic ones stop
sooner.

### Implemented (2026-12-15)

`sl-viewer-world-view/src/physics.rs` now does what `fsregioncross.cpp` does.
A `CrossingExtrapolator` lives on a physical object's `PhysicsInterp` while an
avatar sits on it (`AvatarState::seated` resolves to it; a seated avatar's
parent is the linkset root, which is the only entity with `PhysicalObject`).
Once the
object has been seen to move, each moving update folds its velocity and angular
velocity, in the object's own frame, into a low-pass filter (smoothing 10 s).

At a predicted crossing, the cap is the smaller of 1 s and the time the current
motion takes to stray 0.25 m (or the angle budget) from the filtered motion.
When that cap runs out, a ridden vehicle stops spinning as well as moving.

The reference's angle limit is labelled degrees (20) but compared against a
deviation in rad/s, so it acts as 20 rad and in practice never shortens a
crossing. It is kept as the reference computes it, so a crossing lasts as long
here as there.

Unit tests cover the filter, the limit (steady, erratic, frame-relative) and the
spin stop. The fixture-world test
`a_ridden_vehicle_s_crossing_is_bounded_by_its_steadiness` (`world_test.rs`)
runs the real driver. A physical vehicle braking from 8 to 2 m/s at 255 m stops
about 0.1 m into the known eastern neighbour when ridden. Empty, it runs the
fixed second (about 2.2 m).

Left: the placement across a live hand-over on aditi, with the viewer itself
seated on a scripted vehicle (the conformance case drives only the protocol).
Done 2026-12-15 (*Live ride* below).

## Live ride (2026-12-15)

The live stage `a_seated_avatar_rides_its_vehicle_over_a_border`
(`tests/e2e/sit.rs`, `Need` a live grid) puts the viewer itself on a scripted
vehicle:

- Alpha teleports near a border (OpenSim: Default Region 244/128; aditi: 14/100
  in a region with a western neighbour). It rezzes a cube there, names it and
  writes the vehicle script with the build tool's script editor.
- Alpha sits on the cube through its pie menu. The script takes the controls
  and animation trio. It steps the cube 1.9 m every half second toward the
  nearest border with a region behind it (`llEdgeOfWorld`). If the steps do not
  carry it over, as on OpenSim, where `llSetPos` stops short of the edge, it
  goes physical and pushes.
- Every frame of the ride, from the sit to 10 s after the agent's region
  changes, the test reads the drawn scene. The avatar must stay seated on the
  vehicle in both the session and the scene, and be drawn within 0.5 m of its
  seated offset from a drawn copy of the vehicle. No `ScriptQuestion` may come.

The first runs on the local OpenSim failed on both backends, with the same two
bugs:

- **The rider was unseated by the handover.** The session announces the region
  entered's copy of the vehicle and retires the copy left behind right away.
  The rider is re-sent seated on the new copy only after `CrossedRegion` and
  `AgentMovementComplete`, about 60 ms later. Meanwhile the old copy's
  `ObjectRemoved` unseated the rider, and the dead-reckoner drew it where it
  stood before it sat (8-10 m away) until the re-send. Fixed:
  `AvatarState::track_object` notes every non-avatar root's key. When a copy
  with the same key arrives on another circuit, its riders move to that copy at
  once (`a_seat_handed_over_carries_its_rider_to_the_new_copy`).
- **The rider's object and attachments vanished.** Removing the old copy took
  its whole subtree, including the rider's object entity and the attachments
  under it, until they too were re-sent. The reference viewer keeps one object
  per key and moves it to the region entered, so its children never leave it.
  Fixed: before `ObjectState::remove_object` drops a copy, it hands that copy's
  children to another tracked copy of the same key on another circuit. They are
  re-filed, and re-parented when they hang off its entity; attachments stay on
  their wearer's joint
  (`removing_a_handed_over_copy_hands_its_children_to_the_other`).

After both fixes, both backends passed on OpenSim, with 802 and 550 looks and
no fault.

On aditi (Morris into Ahern, north; the cube steps over without going
physical), the process backend still saw about 0.4 s of the avatar 1.07 m
below its seat, just after the border. A wire trace showed that the viewer
drew it correctly and the automation misread it. The region entered re-sends
the vehicle and its rider in one `ObjectUpdate`. The avatar layer takes the
rider's new copy at once. The object layer works through a per-frame build
budget, so in a busy region it took that copy 420 ms later. Until then the
automation's world model found no object entity under the avatar's new id
and fell back to the body anchor, which sits the pelvis drop lower. It now
reads the copy the object layer still tracks for the avatar
(`an_avatar_not_yet_re_keyed_by_the_object_layer_is_read_at_its_old_copy`).

A live test's sweep of its own leftovers (`objects::sweep_leftovers`) asked
the grid for the owner of every root in view. On aditi, after a distant
teleport, that outlasted the query's deadline, so the sweep now asks only
about what is within 24 m.

Then both backends passed on aditi: in-process with 1616 looks and process
with 1704, no fault in either. One process run before that failed before
the ride, while placing the cube: none of its twelve ground spots settled.
That is filed as [[test-e2e-ground-aim-never-settles-on-aditi]].

A seat that really goes away (deleted, culled) still unseats its riders, and
they are still drawn at their pre-sit spot until the stand update lands. That
is filed as [[viewer-deleted-seat-rider-snaps-back]].

## From gridspec-seated-crossing (2026-10-28)

Measured on both grids (`book/src/gridspec/teleport.md` § A seated crossing;
`sl-conformance run --grid aditi|opensim seated-crossing` steps a scripted
cube over a border with two avatars aboard): **no** unsit or resit on either
— each rider is re-sent under the destination's local ids already parented to
its copy of the vehicle, with no `AvatarSitResponse` — the script keeps
`PERMISSION_TAKE_CONTROLS | PERMISSION_TRIGGER_ANIMATION` for the same rider,
asks for nothing again, and re-sends no `ScriptControlChange`; the region
left sends no `KillObject`. So the permission churn this task worries about
does not happen on either grid; what is left is the placement across the
hand-over. The full-stack `a_rider_stays_on_its_vehicle_across_a_border` and
`an_open_sim_rider_stays_on_its_vehicle_across_a_border` hold the viewer's
placement to each grid's order through the fake grid's flavours.
