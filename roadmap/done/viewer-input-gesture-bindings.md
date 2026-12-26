---
id: viewer-input-gesture-bindings
title: Gesture key bindings (input↔gesture bridge)
topic: viewer
status: done
origin: reference-viewer feature-cluster survey (2026-07); split from viewer-input-system
blocked_by: [viewer-input-action-map, viewer-gesture-runtime]
refs: [viewer-input-rebinding-ui, viewer-gesture-management-ui,
  viewer-input-keyboard-layout-bindings, viewer-input-modifier-chords]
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

## Done (2026-12-26)

The path, crate by crate:

- **`sl-viewer-world-api`** (`gesture_keys`): `KeyMask` (the reference's
  `MASK` bits, so a gesture's stored mask compares as it is), `KeyChord`,
  the `GestureKeyBindings` resource, the `GestureKeyInput` message (a press,
  or a release carrying the chord of its press) and the `GestureKeyDispatch`
  set.
- **`sl-viewer-gestures`**: `keys` maps the reference's `KEY` codes to
  physical keys by the Windows translation table (`llkeyboardwin32.cpp`, the
  one most gestures were saved under: digits on both rows, `/` and keypad `/`
  both `KEY_DIVIDE`, `KEY_F1` on); `publish_gesture_keys` publishes the chords
  of the loaded active gestures (none while `FSGesturesEnabled` is off, when
  the reference's `triggerGesture` lets every key through);
  `GestureManager::trigger_key` picks one of the loaded gestures bound to the
  exact chord at random, skipping one waiting for its key, and plays it as
  fired by its key; `release_key` lets the playing ones bound to the chord go
  on. RLV's `@sendgesture` refuses the start, and the key stays the
  gesture's, as in the reference.
- **`Playback`** honours `KEY_RELEASE` for a gesture its key fired: the wait
  holds until the key is let go or ten minutes pass (`MAX_WAIT_KEY_SECS`),
  then goes on without waiting for the step's other flags; it forgets a
  release that came before it, as the reference's does. A gesture fired any
  other way waits for the step's other flags, as before.
- **`sl-viewer-world-view`** (`input_action`): `BindingTarget::Gesture` is now
  live. `InputBindings::resolve` puts a chord a gesture binds ahead of the
  mode's profile in every mode, so a key a gesture takes drives no action
  (the reference's `scanKey` skipping a key `handleKey` handled: a gesture on
  `W` stops `W` walking, one on `Shift+W` leaves plain `W` alone).
  `dispatch_gesture_keys` writes the presses and releases, after the menu
  accelerators: a chord a menu entry took is not a gesture's. A gesture key
  reaches past a focused UI where the reference's does: a function key over a
  text field or a widget, a `Ctrl` / `Alt` chord over a widget; a focused
  media face has every key.
- **`sl-viewer-ui-widgets`** (`menu_accel`): the `MenuAcceleratorDispatch`
  set and `FiredAccelerators`, the keys that ran a menu entry this frame.

Unit tests cover the key table, the key-release waits (held until let go,
the deadline, the forgotten early release), the manager's trigger (exact
chord, no refire while waiting, the pick), the runtime in an app (the
published chord, a press and release playing and stopping, nothing while
switched off), the resolution (a gesture taking its key from its action, the
resolver's order), the dispatch (press and release once, the release's chord,
the focus rules, the accelerator's precedence) and the accelerator record.

Deliberate differences:

- A held key fires once; the reference restarts a gesture bound to a key other
  than a function key on every key repeat.
- A release carries the chord of its press, so letting the modifier go first
  still ends the wait; the reference matches the release against the mask held
  at that moment and leaves the gesture to its ten-minute deadline.
- Keys are physical (a US layout's letter positions), as everywhere in the
  input layer; following the user's layout is
  [[viewer-input-keyboard-layout-bindings]].
- A focused widget that handles a function key itself (the inventory's `F2`
  rename) does not stop that key's gesture as the reference's focused control
  would; both run.

Not done:

- The **per-gesture binding row in the rebinding UI**: there is no rebinding
  UI yet ([[viewer-input-rebinding-ui]] is blocked); its file now notes the
  rows. The reference has none either: a gesture's key and modifier are set in
  its own editor ([[viewer-gesture-management-ui]]).
- Not checked live: nothing here can save a gesture with a key yet (the
  editor is [[viewer-gesture-management-ui]]), and the account's existing
  gestures carry none.
