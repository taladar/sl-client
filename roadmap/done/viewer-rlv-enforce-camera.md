---
id: viewer-rlv-enforce-camera
title: RLV — camera restrictions and vision overlay
topic: viewer
status: done
origin: user request (2026-07); split from viewer-rlva-enforcement
blocked_by: [viewer-rlv-restriction-state, viewer-camera-third-person-orbit]
refs: [viewer-rlv-vision-render]
---

Context: [context/viewer.md](../context/viewer.md).

Enforce the **camera and vision** restrictions against the camera-mode machine
([[viewer-camera-third-person-orbit]]), consulting
[[viewer-rlv-restriction-state]]:

- `@setcam_*` — constrain field of view, min/max distance, and lock the view to
  the avatar; `@camtextures` forces a replacement texture on rendered surfaces;
- RLVa's render effects (`rlveffects.cpp`) — the **vision sphere / blur
  overlay** that limits how far the user can see, a render pass on top of the
  scene.

The camera limits clamp the parameters the camera module already exposes (fov,
distance, avatar-lock), so they hook the mode machine rather than reimplementing
it.

Audit 2026-10-15: the vision-sphere / blur overlay (`@setsphere`, and the
`@setoverlay` family) is fully specified in [[viewer-rlv-vision-render]] and
is built there; this task keeps the `@setcam*` camera clamps and
`@camtextures`.

Reference (Firestorm, read-only): `rlveffects.cpp` (vision sphere / blur),
`rlvhandler.cpp` (`@setcam_*`), `llagentcamera.cpp` (the camera parameters
being clamped).

## Parity-audit addendum (2026-08-19)

Missing scope found by the audit: the `@setcam` master gate,
`@setcam_mouselook` (force mouselook), `@setcam_unlock`; the force
actions `@setcam_focus`, `@setcam_fov`, `@setcam_mode`, and the =force
forms of `@setcam_eyeoffset` / `@setcam_eyeoffsetscale` /
`@setcam_focusoffset`; the eye/focus-offset modifier slots
(SETCAM_EYEOFFSET / EYEOFFSETSCALE / FOCUSOFFSET, plus the origin/
avatar-distance and FOV min/max slots); and the deprecated synonyms
`@camzoommin` / `@camzoommax` alongside the other cam*→setcam_*
synonyms (canonicalised by [[viewer-rlv-restriction-state]]).

## Outcome (2026-12-21)

Done, except `@setcam_textures` and the `@setcam_avdist` silhouettes, which
change what is drawn rather than where the camera is, and moved to
[[viewer-rlv-camera-render-overrides]].

- `sl-rlv` `camera.rs` answers the reference's camera questions
  (`canChangeCameraFOV`, `canChangeCameraPreset`, `canChangeToMouselook`,
  the distance and field-of-view limits) and keeps the RLV view
  (`CAMERA_RLV_SETCAM_VIEW`) with its three controls, switched as the
  offset, modifier and `@setcam` handlers switch it; it reads the camera
  `=force` commands.
- The viewer clamps the third-person eye to the origin and avatar distances
  and refuses a zoom further into a clamp it met; re-bases the rear view on
  a pinned or forced eye offset, moves the focus by a focus offset and takes
  the offset scale; blocks mouselook (key, zoom-through, force) and leaves
  it when it becomes blocked; holds the focus on the avatar under
  `@setcam_unlock`; carries out `@setcam_mode`, `@setcam_focus` and
  `@setcam_fov`; and clamps the lens to `@setcam_fovmin/max`.
- `@getcam_avdist` and `@getcam_fov` are answered from the camera.

While a field-of-view clamp holds, the user's `CameraAngle` from before it is
what the settings file keeps (`SettingsStore::hold_saved`), and it comes back
when the clamp goes: a change made under the clamp lasts only that long, as
the reference saves the angle when the clamp comes and restores it after.
