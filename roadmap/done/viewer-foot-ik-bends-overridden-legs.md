---
id: viewer-foot-ik-bends-overridden-legs
title: The stand's foot IK bends legs a higher-priority animation owns
topic: viewer
status: done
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

## As implemented (2026-12-29)

`sl_anim::rotation_share` gives a motion's share of a joint's blended
rotation, by the same slots and weights as `blend_joint`.
`locomotion_ik::StandShares` takes the built-in stands' share of each hip,
knee and ankle, and the foot IK applies to each joint by that share times
its own eased weight. A leg the stand owns no part of is not solved.

- This replaces the switch that turned the foot IK off while an animation's
  own constraint moved a leg: such an animation keys the legs it constrains,
  so it takes them from the stand by priority. If the stand outranks it, the
  stand's legs are planted, as in the reference.
- A stand easing out counts at the weight it has left. Once nothing turns a
  leg joint any more, the joint keeps its last share with its held pose.
- A leg no animation has ever turned is the stand's, so a stand whose asset
  is still loading (or that the grid does not serve, as on the fake grid)
  plants the legs at rest, as before.
- The feet readout's `foot_ik_weight` is now the average over the leg
  joints: `1` only where the stand owns all of them, `0` where it owns none.

Tests: unit tests for the share, for the stand alone and while it loads, for
an animation over it (easing in, at full weight and after it ended), and for
one that takes only the ankles. Not checked on a live grid.

One difference from the reference remains while two animations share a leg
during an ease: the solve starts from the blended leg, where the reference
solves the stand's own leg and blends afterwards.
