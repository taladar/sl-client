---
id: viewer-physical-object-spin-axis-frame
title: A physical object is turned about its own axis instead of the region's
topic: viewer
status: done
origin: viewer-object-target-omega-spin (2026-12-29)
refs: [viewer-object-target-omega-spin, viewer-p31-2]
---

Context: [context/viewer.md](../context/viewer.md).

Found by reading the code, not seen in a running viewer.

`angular_step` (`sl-viewer-world-view/src/physics.rs`) turns a dead-reckoned
physical object, or avatar, between updates with
`rotation.mul_quat(delta)`. In glam that applies the delta first, so the angular
velocity is read as an axis in the object's **own** frame.

The angular velocity of an object update is in the region's frame. The reference
applies it with `setRotation(getRotation() * dQ)`
(`LLViewerObject::applyAngularVelocity`), and an `LLQuaternion` product reads
left to right, so its delta comes after the rotation. `fsregioncross.cpp`
multiplies the same angular velocity by the inverse rotation to get "angular
velocity in object coords", and our own `to_object_frame` does the same.

The two agree while the object is level and turns about the vertical, which is
why a car or an avatar looks right. A tumbling or tilted object is predicted to
turn about the wrong axis, and every update then corrects it.

## Fix

Multiply the other way round (`delta.mul_quat(rotation)`), as `ObjectSpin::spin`
does for objects that are not physical, and extend the unit test
`angular_step_rotates_about_axis`, which only starts from the unturned rotation,
with a tilted object.

## As implemented (2026-12-30)

As planned, with the tilted object as a unit test of its own that runs through
`advance_motion`. The order was checked against the component formulas of
`llquaternion.cpp`: its `a * b` is the Hamilton product `b ⊗ a`. Not checked on
a live grid.
