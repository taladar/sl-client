---
id: test-e2e-land-owner-ground-probe-silent-after-raw-upload
title: The ground probe can stay silent for a minute after a RAW upload under load
topic: test
status: done
origin: the commit hook's suite run for test-e2e-live-aditi-conference (2026-12-14)
refs: [test-e2e-live-aditi-conference]
---

Context: [context/test.md](../context/test.md).

## Observation

`land_owner::test::the_estate_owner_raises_reverts_and_restores_the_ground::in_process`
failed once in the commit hook's full suite run (72.6 s), with

```text
after the RAW upload: the ground at the centre of Site { region: "Fake Region",
… west: 132.0, south: 124.0 } is at None m
```

Its `::process` twin passed in the same run (13.2 s). Run on its own right
after, both backends passed (10.5 s and 11.4 s).

## What it says

`last` is `None`, so not one `height()` call returned inside
`wait_for_height`'s 60 s: the first `world().ground(…).hover()` after
`upload()` neither answered nor failed. Raise, Revert and Raise again had
each read the ground before that, so the probe went silent only once the RAW
upload replaced the region's terrain. `height()` carries its own 60 s timeout,
the same as the outer wait, so the outer one always fires first and the
probe's own error (which might say what it waited on) is never seen.

## Cause: the GPU pick was not watertight along a patch seam

`height()` now reads under a 20 s `PROBE_WAIT`, shorter than the 60 s outer
wait, so a silent read fails with the viewer's own account. A stress run of
the stage (`cargo nextest run --stress-count 150` on the ground test, with
`sl_viewer_automation=debug`) then failed about once in 50 iterations, on
either backend and without load:

```text
hover on the ground at <136,128> in "Fake Region": GroundTimedOut {
failed_check: ReceivesEvents, frames: 1977, millis: 20004 }
```

and every probe of those 20 s said the same thing:

```text
ground aim: the probe at the point found Water missed_by=19.1 tolerance=0.25
```

The aim point (136, 128) is a vertex of the terrain grid on the seam between
patch rows 7 and 8, and the probe samples exactly the pixel it projects to.
The pick pass drew each static mesh through one matrix,
`clip_from_world * world_from_local`, multiplied on the CPU per entity. That
product rounds differently for each patch, so the vertex the two patches
share lands a hair apart in clip space from each, and a sample exactly on it
can fall between them. Here it went through to the water 19 m behind, and it
kept doing so: every reveal framed the point from the pose the camera already
held. The visible pass never cracks, because Bevy's mesh pipeline takes the
vertex to the world first (whole metres add exactly) and only then through
the shared `clip_from_world`.

The pick now does the same. The uniform carries the entity's
`world_from_local` and the submission's cropped `clip_from_world` apart, and
`pick.wesl` applies them in turn. Unit tests: a submission keeps the two
apart, and over 64 camera poses a seam vertex lands at one clip position
from both patches taken to the world first, while the folded product
separates it from some of them.

It was never the RAW upload or load. The upload is where the camera happened
to hold a pose that cracks, after the reveal framed a point on a seam.

## Verified

Before the fix, it failed this way once in a 50-iteration stress run of both
land_owner stages and again at iteration 55 of the next. After it, 150
iterations of both land_owner stages on both backends (600 stage runs,
3463 s) all passed.

The stress runs also caught one unrelated failure, filed as
[[test-e2e-land-owner-select-rectangle-doubled]].
