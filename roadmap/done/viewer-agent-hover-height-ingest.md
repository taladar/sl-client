---
id: viewer-agent-hover-height-ingest
title: Ingest the account hover height (AgentPreferences) into the plant
topic: viewer
status: done
origin: R23 aditi verification residual (2026-07-23)
refs: [viewer-r23, viewer-hover-height, protocol-arrival-preferences-not-the-stored-set]
---

Context: [context/viewer.md](../context/viewer.md).

After the R23 root-plant fix, the own avatar still sits **slightly in the
ground on aditi** (OpenSim plants cleanly). The remaining term the reference
applies and we do not is `getHoverOffset()` — the **account-level hover
height** preference (the viewer's Avatar Height slider / `llSetHoverHeight`),
distinct from the shape's transmitted `Hover` visual param (id 11001, which
R23 does apply). The reference adds it to the root position after the
body-size correction (`LLVOAvatar::updateCharacter`).

Scope:

- Fetch/ingest the hover: SL sends it via the `AgentPreferences` capability
  (POST, reply carries `hover_height`), and per-avatar updates arrive for
  other agents too (`AgentPreferencesUpdate`-style events); check the
  reference for the exact flows (`llagent.cpp` `setHoverHeight`,
  `LLVOAvatar::setHoverOffset`).
- Add the ingested value to the R23 root drop (`root_drop_from_metrics`'s
  `hover` argument is already there — the shape param and the account hover
  sum in the reference).
- Live-check on aditi against Firestorm with a non-zero hover setting.

Audit 2026-10-15: both inputs are decoded now and neither reaches the plant.
`sl-wire/src/agent_preferences.rs` reads and writes the capability's
`hover_height` (the own avatar's value), and every `AvatarAppearance` carries
the per-avatar `AppearanceHover` block as `hover_height: Option<Vector>`
(`sl-proto/src/types/appearance.rs`, filled in
`session/conversions.rs`) — that block is how other agents' hover arrives,
not a separate preferences event. `sl-viewer-world-avatar/src/avatars.rs`
still passes only the shape's `Hover` param to `root_drop_from_metrics`
(its doc says the region-side hover "is not ingested yet"). What remains:
add the appearance's `hover_height.z` (and, for the own avatar, the
`AgentPreferences` value) to that `hover` term, then the aditi live check.

## Done (2026-12-01)

- **Every avatar follows its `AppearanceHover` block**, our own included
  (`sl-viewer-world-avatar/src/hover.rs`). An appearance without the block
  means zero, and one without visual params is ignored.
  `AvatarState::plant_drop` takes the offset off the standing drop and
  `AvatarState::seated_placements` off the seated one, which turns with the
  avatar as in the reference. Placeholder spheres are not moved.
- **A re-planted body now stays where it was put.** `drive_avatar_motion`
  writes a body's position from its `AvatarInterp` every frame, so a re-plant
  that moved only the `Transform` was lost on an avatar that stood still,
  until its next object update. That held for a changed shape too.
  `replant_body` moves both. The appearance systems run after the update fold
  and before the dead-reckoner.

### Our own offset does not come from `AgentPreferences`

The task said to take it from there. A first version did, and measuring on
aditi showed that it would have dropped the avatar after every teleport. With
the hover height set to 0.3 m in one session:

| Source | Same region | After a teleport |
| --- | --- | --- |
| reply to an `AgentPreferences` POST | 0.3 | 0.3 |
| our own `AppearanceHover` block | 0.3 | 0.3 |
| pushed `AgentStateUpdate` | not sent | 0 |

The session reports the push and the reply as the same event, so the viewer
cannot tell them apart ([[protocol-arrival-preferences-not-the-stored-set]]).
Second Life also did not keep the value across logins. From its source,
OpenSim sends us our own block on each arrival but not on a change made during
the session. [[viewer-hover-height]] has to handle that when it adds the
setting.

### What this does not show

**The cause of the original report.** The avatar that stood slightly in the
ground on aditi has a hover height of 0, so no account offset explains it
today. The lost re-plant could, but nothing here shows that it did.

### Verified

- Unit tests of the ingest and of both drops.
- The full-stack test
  `a_hover_height_lifts_a_standing_avatar_and_it_stays_up`, for our own avatar
  and the NPC. An earlier version, which set our own offset through
  `AgentPreferences`, was also run with the interpolation left out of the
  re-plant: the NPC rose 0 m and the test failed. With it, it passed.
- Against Firestorm on the fake grid, with the fixture's NPCs temporarily given
  0.5 m: in the frames, read by eye, the standing and the seated NPC rise by
  the same amount in both viewers. This used the version before the change of
  source, which treats other avatars the same way. The Firestorm check asked
  for on aditi was not done.
- Live on aditi, one avatar raised itself by 1 m and went back while a headless
  viewer on another watched. In three runs with inbound messages traced, the
  viewer received both changes and applied them within 50 ms. The screenshots
  of the first of those show the avatar and its tag rise and come back.
- **One earlier run of that check failed and is unexplained.** The viewer
  neither logged nor drew the change, with the same binary. Inbound messages
  were not traced, so it is not known whether the update reached the viewer.
  Two of the three traced runs repeated its setup, with the same camera, and
  passed.
- Our own avatar's offset was not checked in the viewer on aditi, as the viewer
  cannot set it yet and the grid does not keep it for the next login. The
  full-stack test covers it.
