---
id: viewer-deleted-seat-rider-snaps-back
title: A rider whose seat vanishes is drawn where it stood before it sat
topic: viewer
status: done
origin: viewer-seated-region-crossing, the live seated-crossing stage (2026-12-15)
refs: [viewer-seated-region-crossing]
---

Context: [context/viewer.md](../context/viewer.md).

## Observation

When a seat's `ObjectRemoved` comes before its riders' stand updates — the
seat deleted, culled from the interest list, or, until the fix of
[[viewer-seated-region-crossing]], handed over to a neighbour region —
`AvatarState::unseat_from_seat` drops the riders' seated state and their
`Seated` tag. The dead-reckoner (`drive_avatar_motion`) then owns the anchor
again and resumes from its own `AvatarInterp`, which it last advanced before
the sit: its `target_translation` is where the avatar stood before it sat
down. So the rider is drawn back there, metres from the seat, until the
simulator's stand update lands.

The live stage `a_seated_avatar_rides_its_vehicle_over_a_border` saw it on
the local OpenSim on both backends: a rider of a cube at 254/122 was drawn at
244/128 (where it stood before sitting) for about 50 ms around the border,
until the destination re-sent it seated. A handed-over seat no longer
unseats its riders, so that stage no longer shows it; a seat that really
goes still does.

## To do

On an unseat, re-seed the dead-reckoner from the anchor's current, seat-driven
pose rather than leave it on its pre-sit state. Simply dropping `AvatarInterp`
is not enough: the re-seed takes `AvatarMotion`, whose last value was the
seated update's **seat-relative** position and rotation, so the ground floor
would be looked up at the wrong spot and the rider turned to its seat-relative
facing. The motion has to be re-expressed in the region frame (the anchor's
world pose, less the region offset and the root drop), or the anchor held
still until the next authoritative update.

A unit test can hold it: a seated anchor, an unseat, frames of
`drive_avatar_motion`, and the anchor where the seat left it.

## Resolution (2026-12-15)

Fixed by holding the anchor still, the second option above, as the
reference's `LLVOAvatar::getOffObject` keeps the avatar at its render
position. `unseat_from_seat` now tags the anchor `SeatLost` as it drops
`Seated`; while the tag is on and `AvatarMotion` has not changed,
`drive_avatar_motion` leaves the anchor where the seat left it and pulls its
`AvatarInterp` along, so the next update glides from there. That update drops
the tag, and so does sitting again. The fixture-world test
`a_rider_whose_seat_goes_away_stays_where_the_seat_left_it` sits the avatar
on a seat 17 m from where it stood, removes the seat, and finds it still at
the seat a second later (before the fix: back where it stood), then stood
where the simulator's stand update says.
