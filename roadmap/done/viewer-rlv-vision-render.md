---
id: viewer-rlv-vision-render
title: RLV vision-restriction rendering
topic: viewer
status: done
origin: Vintage-parity coverage audit (2026-07-22)
blocked_by: [viewer-rlv-restriction-state]
refs: [viewer-rlv-camera-render-overrides]
---

Context: [context/viewer.md](../context/viewer.md).

The RLVa **vision** restrictions — the render-side effects the restriction
state machine ([[viewer-rlv-restriction-state]]) can demand:
`@setsphere` (the RLVa 2.9+ sphere system: blur / blend / darken /
chromatic distortion applied outside/inside a sphere around the avatar,
with distance ramps), and the older `@camdrawmin/max` fog-out limits.
Implemented as a post-process node parameterised from the restriction
state (our underwater-fog post effect is the pattern to copy), honouring
the RLVa semantics for combining multiple issuers (most restrictive
wins per parameter).

Reference (Firestorm, read-only): `rlveffects` (`RlvSphereEffect`),
`llvfx` / `rlvF.glsl` shaders.

Deps: [[viewer-rlv-restriction-state]] (the parameters to render from).

## Parity-audit addendum (2026-08-19)

CORRECTION: the body's `@camdrawmin` / `@camdrawmax` do not exist in
Firestorm RLVa's dictionary (verified — no `camdraw` anywhere in the
rlv* sources); they are Marine's-RLV-only commands. Do not block on
them.

## Addendum: `RenderResolutionDivisor` is its own task (2026-09-07)

The oldest vision impairment of the lot —
`@setdebug_renderresolutiondivisor:<n>=force`, the cheap blur a collar reaches
for — is **not** in this task. It is a plain graphics lever that RLV merely
happens to be able to drive (a performance control as much as a restraint), so
it is [[viewer-render-resolution-divisor]]. The RLVa effects here are the
`@setsphere` / `@setoverlay` shader family instead.

Missing scope found by the audit: the `@setoverlay` overlay effect
family (`RlvOverlayEffect` in `rlveffects.cpp`) — `@setoverlay`
(screen-space textured overlay), `@setoverlay_touch` (the overlay's
alpha at the click point decides whether clicks pass through to the
world), `@setoverlay_tween=force`, and the three local modifiers alpha
/ texture / tint. The @setsphere side carries 10 local modifiers (mode,
origin, color, distmin, distmax, distextend, param, tween, valuemin,
valuemax — rlvhelper.cpp:240-251); the option-addressed local-modifier
machinery itself lives in [[viewer-rlv-restriction-state]].

## Done (2026-12-22)

Combining issuers is not "most restrictive wins": as in the reference, each
object holding `@setsphere` gets its own sphere, run in the order the objects
took it, each over the previous one's output; overlays show one linkset at a
time.

- `sl-rlv`'s new `vision.rs` (`RlvVision`) keeps one effect per holding
  object and replays its knob writes in the order they were made, which
  `RlvState` now records per object with a sequence number
  (`local_modifier_writes`), so `color` and `param` (one shared value) end
  on whichever came last and `tween` animates only the writes after it,
  even within one line. A lift and re-take inside one line starts afresh
  (`effect_since`). Values tween as `LLTweenableValueLerp` does.
  `@setoverlay_tween:[alpha];[tint];duration=force` is answered in
  `RlvState` (new outcome `FailedNoBehaviour` for an object holding
  nothing, `FailedLock` without `@setoverlay`). The overlay linkset is
  picked as the reference does: the one already shown, else the first by
  priority `256 - link number`; the viewer numbers children in its object
  mirror's order, as the wire carries no link order.
- `@setsphere`: `sl-viewer-world-scene`'s `rlv_sphere.rs` resolves the
  spheres every frame onto the viewer camera (origin from the own avatar or
  the camera after transform propagation) and runs one post-process pass
  per sphere after the glow, `rlv_sphere.wesl` porting `rlvF.glsl` on the
  sRGB-encoded frame (blend, blur, variable blur, chromatic aberration,
  pixelate; empty depth is the far clip).
- `@setoverlay`: `sl-viewer-world-view`'s `rlv_overlay.rs` draws each
  shown overlay as a screen quad on the HUD camera behind every HUD
  attachment, tinted and faded, once its texture decodes;
  `@setoverlay_touch` blocks the world pick (GPU and CPU) under a texel
  whose alpha exceeds 32 (the reference's every-second-texel pick mask), or
  everywhere while the texture has not decoded or has no alpha.

Deliberate deviation: a blur sphere is a horizontal then a vertical pass,
each reading the last. The reference binds the same source for both
passes, so only its vertical pass reaches the screen.

While `@setsphere` or `@setenv` is held, Quick Preferences and Phototools
grey and refuse their environment controls (the group and time combos, the
sky, water and day-cycle preset combos with their prev / next buttons, and
Phototools' time, shared and Personal Lighting buttons and sun scrubber), as
`FloaterQuickPrefs::enableWindlightButtons` does; sl-rlv's new
`can_pick_environment_presets` answers it, and the World ▸ Environment menu
stays open under `@setsphere` alone, as in the reference. Before this the
Quick Preferences panel did not honour `@setenv` either.

Not done: a run with no HUD camera (no avatar assets) draws no overlay,
though its touch block holds.

Two fake-grid stages (`tests/e2e/rlv.rs`) type the commands into the
console and judge screenshots:
`the_console_paints_the_world_with_a_vision_sphere` and
`the_console_lays_an_overlay_over_the_world`, both passing on both
backends; the other modes were checked by eye from the same stage.
