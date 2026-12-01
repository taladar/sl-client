---
id: viewer-hover-height
title: Avatar hover-height setting
topic: viewer
status: ready
origin: user request (2026-07)
refs: [viewer-quick-preferences, viewer-preferences-floater, viewer-agent-hover-height-ingest, protocol-arrival-preferences-not-the-stored-set]
---

Context: [context/viewer.md](../context/viewer.md).

The hover-height slider: the Z offset that lifts or sinks your avatar relative
to the ground, which every resident ends up nudging because mesh bodies and
shoes rarely stand at exactly the height the skeleton thinks they do.

Both halves of the protocol are **already done and unused**:

- **Setting it.** `AgentPreferences.hover_height: Option<f64>` (`sl-wire`), sent
  and read over the `AgentPreferences` cap via `Command::SetAgentPreferences` /
  `Command::RequestAgentPreferences` with the reply as
  `Event::AgentPreferences` — done as `api-g14`. The viewer never calls either.
- **Seeing it.** `AvatarAppearance.hover_height: Option<Vector>` — other
  avatars' offsets arrive in the `AppearanceHover` block of their appearance
  update. The viewer decodes it and ignores it, so everyone else is drawn at the
  wrong height too.

Scope: apply the offset to the rendered avatar (own and others — it shifts the
avatar's apparent ground position, so it must interact correctly with the
locomotion / ground-snap path and with foot IK rather than fighting them), and
persist and round-trip it through the cap. This is the engine-side offset;
exposing a slider is a follow-up — the reference puts it in
[[viewer-quick-preferences]] with the value also visible in the preferences
floater ([[viewer-preferences-floater]]).

Quick Preferences: when the slider lands, register the hover height as a
persisted setting and add a default entry for it in the Quick Preferences panel
([[viewer-quick-preferences]]) — a line in `default_entries()`
(`quick_preferences.rs`) plus a Fluent label — so it rides in the
always-reachable panel, not only the preferences floater. The panel is a view
over the same store and binds by setting key, so the entry needs nothing but the
key, range and label.

Related: the bug `viewer-r23` (avatar stands too low, feet sinking into the
ground; now done) was *not* this — it was fixed without a hover offset, and a
hover offset must not be used to paper over a ground-height defect, because one
applied on top of a wrong ground height masks the real defect.

## The drawing half is done (2026-12-01)

[[viewer-agent-hover-height-ingest]] draws every avatar's offset, our own
included, standing and seated, from the `AppearanceHover` block of its
appearance. What remains:

- **Setting it**: a per-account setting, its Quick Preferences entry and the
  `SetAgentPreferences` send. Second Life did not keep the value across logins
  on aditi, so the viewer has to store it and send it at each login, as
  Firestorm does with `AvatarHoverOffsetZ` (held to ±3 m). Do not read it back
  from the preferences Second Life pushes on arrival
  ([[protocol-arrival-preferences-not-the-stored-set]]).
- **Applying it to our own avatar at once**: OpenSim sends a change made
  mid-session to the other avatars only, and tells us ours on the next arrival
  (`AvatarFactoryModule.SetPreferencesHoverZ`). The setting has to set the own
  avatar's offset itself, at zero where the region does not enable hover
  height, and from then on our own appearance's block should be ignored. While
  a slider is dragged, Firestorm moves the avatar and sends only the final
  value.
- **The camera**: Firestorm leaves the offset out of the third-person camera's
  position unless `HoverHeightAffectsCamera` is on, and it is off by default
  (`LLAgentCamera::getAvatarRootPosition`). Ours follows the avatar's root and
  head as drawn, so it moves with the offset.

Reference (Firestorm, read-only): `llfloaterhoverheight`, `llagent` hover-height
plumbing, `LLVOAvatar::setHoverOffset`.

Builds on: `api-g14` `AgentPreferences` caps and the decoded
`AvatarAppearance.hover_height`.
