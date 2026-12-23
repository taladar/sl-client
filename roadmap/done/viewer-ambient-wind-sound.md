---
id: viewer-ambient-wind-sound
title: Ambient wind sound
topic: viewer
status: done
origin: Vintage-parity coverage audit (2026-07-22)
blocked_by: [viewer-audio-backend]
---

Context: [context/viewer.md](../context/viewer.md).

The procedural **wind** audio bed the reference synthesises client-side
(no asset): filtered noise whose gain and pitch follow the region wind
vector at the agent (`LayerData` wind — decoded), the agent's own velocity
(rushing air when flying / falling fast), and altitude, on the ambient
bus with its own volume slider. Quiet but load-bearing for the sense of
being outdoors; the classic reference implementation
(`llwindaudio`) is small and worth porting faithfully.

Reference (Firestorm, read-only): `llaudioengine` wind synthesis
(`llwindaudio`), the ambient-volume settings.

Deps: [[viewer-audio-backend]] (a procedural source into the ambient
bus).

## What it is in the reference

Read before building, since the summary above was written from memory and
two of its claims do not hold:

- **The generator** is `LLWindGen` (`llaudio/llwindgen.h`): white noise, a
  pinking filter (the PKE method's three poles), then a resonant low-pass
  (50 Hz bandwidth) whose centre frequency glides towards its target, a
  gain and a right-ear share that glide likewise (0.1 % per synthesised
  sample), synthesised at half the device rate and linearly interpolated
  up. The F32 instantiation both back ends use writes the floats unclamped.
- **The mapping** (`LLAudioEngine::mapWindVecTo*`, `updateWind` in the
  OpenAL and FMOD back ends, every `LL_WIND_UPDATE_INTERVAL` = 0.1 s): the
  agent-relative wind's speed over 20 m/s, clamped, is the gain and sets
  the pitch exponent; the angle to the listener's right axis, folded, adds
  up to half to the pitch; unfolded it is the pan.
  `centre = 80 * pitch ^ (2.5 * (gain + 1))`.
- **The input** (`audio_update_wind`, `llvieweraudio.cpp`): the region's
  wind at the agent (`LLWind::getVelocity`: a 16x16 grid over the region,
  bilinear but for the last row and column, every value doubled by
  `WIND_SCALE_HACK`), scaled by `AudioLevelWind` (default 0.5, a debug
  setting with no panel), less the agent's velocity, rotated into the
  agent's frame.
- **When**: only while **flying**, and in Firestorm only above the water
  (FIRE-12819). The ceiling `mMaxWindGain` fades towards master times
  ambient (zero when either is muted) over two seconds, and to zero
  otherwise. Not altitude: `updateWind` takes the camera's height above
  water and never reads it. There is no slider of its own either; it is
  the ambient slider.

## Done (2026-12-23)

- **Protocol** (`sl-proto`): `RegionWind`, the wind message's two patches
  paired, east-west first, and `Event::RegionWind` after the message's
  `TerrainPatch`es. Both patches sit at (0, 0), so only their order tells
  them apart, which is why the session pairs them rather than leaving a
  consumer to. `RegionWind::velocity` is `LLWind::getVelocity` (the edge
  rule, the clamp below zero and wrap past the far edge, the doubling) and
  `average` is `getAverage`. A wind message of any other shape than two
  16x16 patches emits none. `sl-client-bevy` keeps the last one on the
  region entity as `SlRegionWind`; the tokio runtime gets the event.
- **DSP** (`sl-audio`'s new `wind.rs`): `WindGenerator`, a line-for-line
  port of `LLWindGen<F32>` (an xorshift for `ll_frand`), `WindTargets`
  (`from_relative_wind` is the mapping), and `WindNode`, a firewheel node
  with the targets as its patched parameters, so the noise is generated on
  the audio thread rather than pushed from the frame. `Mixer::set_wind`
  adds it to `Bus::Ambient` on first use and diffs later changes; a device
  rebuild re-creates it.
- **Viewer** (`sl-viewer-audio`'s new `ambient_wind.rs`):
  `AmbientWindPlugin`'s `drive_wind`, added with or without an audio device
  and run just before the mixer's pump in `Last`, keeps the `AmbientWind`
  resource and hands its targets to a mixer where there is one. It reads
  the current region's wind
  at the own avatar, `AudioLevelWind` (registered under `[audio]`, default
  0.5), the avatar's reported velocity and the held heading, fades the
  ceiling over two seconds while flying above the region's water height,
  and refreshes the targets every 0.1 s.
- Tests: the field's pairing, blend, edges, clamp, wrap and region size;
  the server-to-client loopback (`server_wind_and_cloud_layers_reach_the_client`
  now also checks the pair and its order); the mapping's gain, pan and
  pitch; the noise; the generator's silence, glide-in, pan and frequency
  jump-or-glide; the node parameters; the apparent wind (scaled region
  wind, the agent's motion unscaled, the heading turn) and the fade.
- **Automation**: the `wind` probe (`Probe::Wind`, `WindReadout`,
  `Viewer::wind`, `sl-viewer-ctl wind`) reads `AmbientWind`: whether the
  wind is heard, the fade, the region's wind at the agent, the apparent
  wind, the targets and whether a mixer plays it. The e2e stage
  `the_wind_is_heard_while_flying_and_fades_out_on_landing` (on the fake
  grid's uniform east wind) checks it silent standing with the region's
  wind known, fading in to full with a gain once `F` flies the avatar, and
  back out to silence on landing.
- **A cache bug fixed on the way**: the session's terrain cache keyed a
  patch by layer and position, so of a wind message's two patches, both at
  (0, 0), it kept only the north-south one (`Session::terrain_patches`). Its
  key now carries the patch's place in the message for the wind layers (0
  east-west, 1 north-south; 0 for every other layer), and the loopback test
  checks both are kept.

Differences from the reference: a region that has sent no wind yet blows
none (the reference's grid starts every cell at 0.5 m/s); the agent's frame
is its held heading, yaw only; the master level is applied once, by the
master bus, where the reference applies it to the wind's ceiling and again
to the output; and the generator keeps running while muted rather than
being torn down (`enableWind(!mMuted)`), as every source on a muted bus
does here.

Not listened to live: the e2e stage checks what the noise is made of, not
how it sounds.
