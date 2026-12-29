---
id: viewer-foot-ik-bends-overridden-legs
title: The stand's foot IK bends legs a higher-priority animation owns
topic: viewer
status: bugs
origin: viewer-avatar-keyframe-constraints (2026-12-29)
refs:
  - viewer-avatar-keyframe-constraints
  - viewer-avatar-ground-from-collision-plane
---

Context: [context/viewer.md](../context/viewer.md).

Found by reading the code, not seen in a running viewer.

In the reference the foot IK is part of the built-in stand itself
(`LLKeyframeStandMotion::onUpdate`): it writes the stand's own joint states,
which then take part in the priority blend. When another animation of a
higher priority drives the legs while a built-in stand plays beneath it, the
stand's planted legs lose the blend and the other animation's legs are shown
as authored.

Ours runs the foot IK on the **final** pose (`locomotion_ik::apply`,
`plant_foot`) whenever a built-in stand is playing and there is ground under
the avatar. It does not ask which animation the legs came from, so it bends
legs the stand does not own. On level ground that changes little, since the
foot IK then has no displacement to correct; on a slope it moves the feet of
an animation that never asked for it.

[[viewer-avatar-keyframe-constraints]] switches the foot IK off while an
animation's own constraint moves a leg, which covers that one case only.

## Scope

- Apply the foot IK only as far as the built-in stand wins the blend on the
  leg joints (hip, knee, ankle), at the weight it has there.
- A unit test: a stand under a full-weight, higher-priority animation keying
  the legs leaves that animation's legs alone on a slope; the stand alone
  still plants them.
