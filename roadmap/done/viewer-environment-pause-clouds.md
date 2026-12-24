---
id: viewer-environment-pause-clouds
title: Pause cloud animation toggle
topic: viewer
status: done
origin: main-menu survey (2026-07-23)
refs: [viewer-p22-4, viewer-phototools]
---

Context: [context/viewer.md](../context/viewer.md).

World ▸ Environment ▸ Pause Clouds: freeze the cloud-layer scroll so
clouds hold still — for photography, matching shots across takes, and
machinima. The rest of the sky (sun position, day cycle) keeps running.

Scope:

- A toggle that halts the cloud texture scroll/time advance in the cloud
  layer ([[viewer-p22-4]], done) without touching the day-cycle clock.
- Menu entry under World ▸ Environment; state survives environment
  preset switches, matching the reference.

Reference (Firestorm, read-only): `World.EnvSettings pause_clouds`
(`menu_viewer.xml` World ▸ Environment).

Builds on: the cloud layer renderer (done); a natural companion to the
[[viewer-phototools]] photography cluster.

## Done (2026-12-24)

- `EnvironmentState` carries the pause (`cloud_scroll_paused`,
  `set_cloud_scroll_paused`), beside the presets rather than in the sky, so it
  survives every preset, region and pin change, as the reference's
  `mCloudScrollPaused` does.
- `drive_clouds` takes its scroll anchor from the new pure
  `reanchor_scroll`. A pause re-anchors at a rate of zero, keeping what has
  drifted so far, and resuming re-anchors from there, so the clouds never
  jump. While paused, a sky that stops its clouds does not reset the offset,
  because the reference skips the whole update while paused. The day-cycle
  clock and `Time<Virtual>` are untouched.
- The entry is World ▸ Environment ▸ Pause Clouds, a check item gated on
  `@setenv` like its neighbours. Phototools' environment tab also gets a
  Pause Clouds toggle, as the reference's has. It is lit while the clouds
  are paused and gated on `@setenv`.
- The `environment` probe reports `clouds_paused`, and `sl-viewer-ctl
  environment` prints `clouds   paused`.
- Unit tests cover the pause and resume anchors, the held offset and the
  unpaused re-anchoring, the probe's round trip and read, and the ctl line.
  The e2e stage `pause_clouds_survives_presets_and_phototools_resumes` pauses
  from the menu, keeps the pause across a pinned preset and the return to the
  shared sky, and resumes from the lit Phototools toggle.
- Deliberate difference: the 360 snapshot still freezes the whole world
  through `Time<Virtual>` ([[viewer-360-snapshot]]) rather than setting this
  pause and putting it back, as the reference's capture does. Not checked
  live.
