---
id: viewer-input-gesture-bindings
title: Gesture key bindings (input↔gesture bridge)
topic: viewer
status: ready
origin: reference-viewer feature-cluster survey (2026-07); split from viewer-input-system
blocked_by: [viewer-input-action-map, viewer-gesture-runtime]
---

Context: [context/viewer.md](../context/viewer.md).

Bind an inventory **gesture** to a key. This is the input-side bridge: it uses
the **dynamic binding-target** support in [[viewer-input-action-map]] (a binding
may target a gesture, not only a fixed action) so that pressing the bound key
fires the gesture through the gesture runtime.

The runtime exists ([[viewer-gesture-runtime]], `sl-viewer-gestures`): a key
fires a gesture through the `PlayGesture` intent or `GestureManager::play`.
The gesture asset already carries its key and modifier mask
(`GestureAsset::key` / `mask`), which is where the reference's binding comes
from (`LLGestureMgr::triggerGesture` matches a key against the active
gestures' own keys); this task wires the key → gesture-fire path and its
per-gesture binding row in the rebinding UI.

A **wait for the key's release** step (`WaitStepFlags::KEY_RELEASE`) is not
honoured yet: `Playback` skips it, as the reference does for a gesture not
fired by a key. Firing by key has to mark the playback key-triggered and end
the wait on the key's release (the reference's `mKeyReleased` /
`mTriggeredByKey`).

Reference (Firestorm, read-only): gesture hotkey binding, `llgesturemgr`.
