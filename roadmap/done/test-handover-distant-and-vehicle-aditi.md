---
id: test-handover-distant-and-vehicle-aditi
title: Live-test distant teleport (world_reset) and vehicle corner crossings, incl. on aditi
topic: test
status: done
refs: [protocol-teleport-deferred-teardown-handover,
  viewer-caps-event-queue-stops-after-teleport-spree,
  gridspec-neighbours-crossing, gridspec-seated-crossing]
---

Context: [context/test.md](../context/test.md).

The deferred-teardown handover, the region-handle adjacency world-reset
classification, and the single-worker CAPS event queue were validated on the
local OpenSim grid — but that grid's four regions are all **adjacent**, so two
paths remain unexercised live:

- **Distant teleport (`world_reset == true`).** Only a genuinely non-adjacent,
  non-child destination takes the world-reset branch (purge objects / terrain /
  neighbours, keep the own avatar). The local grid can never reach it. Needs a
  real multi-region grid — **aditi** — to confirm the scene resets correctly and
  the own avatar + attachments survive, and that a distant→distant sequence
  and a distant-then-adjacent sequence behave.
- **Vehicle corner crossings.** The "double crossing on a fast vehicle near a
  region corner" is unit-tested (`handover_corner_double_crossing`) but not
  driven live. Rez / ride a vehicle across the four-region corner (and on aditi)
  and confirm the single event-queue worker keeps re-targeting cleanly at
  sub-second cadence with no freeze.

Also re-confirm on aditi: the "Connecting..." region-name resolution
([[viewer-region-name-connecting-after-crossing]]) and the arrival-orientation
snap ([[viewer-arrival-orientation-snap]]), since both may behave differently
against Second Life's simulators than the local OpenSim.

Do **not** take known-bad behaviour to aditi — land the open follow-up fixes
first where they affect the SL path.

## From gridspec-neighbours-crossing (2026-10-07)

A crossing without a vehicle now runs live on aditi and OpenSim
(`sl-conformance run --grid aditi --avatar tertiary region-crossing`: over
the nearest border and back, `world_reset` false both ways). The vehicle
half is [[gridspec-seated-crossing]]'s to measure first.

## From gridspec-seated-crossing (2026-10-28)

The vehicle half has a driver now: `sl-conformance run --grid aditi
seated-crossing` (or `--grid opensim`) rides a scripted cube over a border
with two avatars aboard — on aditi from a sandbox parcel in Morris into
Bonifacio — and records both sessions' `RegionChanged`, the vehicle's copies
and the riders' `ParentID`s. A corner crossing is that case with the
script's direction made diagonal (`go <1,1,0> N` on its chat channel).

## Done (2026-12-14)

**Distant teleports, live.** `tests/e2e/handover.rs`
(`distant_teleports_reset_the_world_and_a_neighbour_keeps_it`, skipped on the
fake grid) teleports by the world map to a region with no neighbours, on to a
second distant region, then to that region's neighbour: the local OpenSim's
`Far West Region` (998,1000, touching nothing), `Default Region`,
`East Region`; aditi's `Mauve`, `Ahern`, `Morris`. Each hop is held to the
session's `RegionChanged` resetting the world for a distant destination and
keeping it for the neighbour, the neighbour named on the first frame there
(never "Connecting..."), the avatar facing after a 10 s settle the way it
faced on its first named frame, and the own avatar drawn wearing every
attachment it wore before. Passed on OpenSim (both backends) and on aditi
(both backends, 27–28 attachments, with HUDs); the viewer logs "purged and
rebuilt" twice and "kept and re-based" once.

One aditi run (in-process, the second hop, into Mauve) lost one of 28
attachments for more than the 60 s the stage allows; two later runs did not.
The failure message now names each missing attachment (name, point, parent,
owner), so a recurrence says what it was.

**A bug the live run found, fixed.** A PBR or legacy normal / specular map
parked on a texture the texture manager gave up on (aditi's asset service
answered 503 for three textures in Mauve, six attempts each) was never
dropped: those parks drained only on a decode, so the material store's
deferred count stayed at 1 and the stage's login settle waited out its
600 s for a quiet that could not come. `textures::release_failed_textures`
now drops them on the give-up's `TextureDecoded` in `apply_pbr_textures`,
`apply_legacy_normal_maps` and `apply_legacy_specular_maps`, with a unit
test.

**Vehicle corner crossings.** `seated-corner-crossing` (new, beside
`seated-crossing`, sharing its ride) steps the vehicle diagonally through the
nearest corner with all three regions around it and records every arrival.
On OpenSim it was **one** hand-over, straight into the diagonal region: the
step that should have been in `North Region` was never reported, so the
double crossing the unit test `handover_corner_double_crossing` covers was
not provoked live. On aditi it is not measurable now: from Morris only Ahern
is announced (Bonifacio and Dore no longer are), so no corner has all three
regions. Both are in `book/src/gridspec/teleport.md`, *A seated crossing at
a corner*. `seated-crossing` itself now fails a ride that resets the world.
