---
id: viewer-gesture-management-ui
title: Gesture management & editor UI
topic: viewer
status: done
origin: reference-viewer feature-cluster survey (2026-07); split from viewer-gestures-ui
blocked_by: [viewer-ui-widget-scaffold, viewer-gesture-runtime]
---

Context: [context/viewer.md](../context/viewer.md).

The gesture management surface: the **active-gestures** list (activate /
deactivate, see the trigger and key), and the **gesture editor / preview** —
build and reorder the animation / sound / chat / wait steps and preview the
result. Hosted in a floater ([[viewer-ui-widget-scaffold]]) and driving the
gesture runtime ([[viewer-gesture-runtime]]) for the preview and playback.

Builds on the runtime's step model; this task is the list and editor UI over it.

Reference (Firestorm, read-only): `llfloatergesture`, `llpreviewgesture`,
`llgesturemgr`.

Builds on: [[viewer-gesture-runtime]]. The runtime (`sl-viewer-gestures`)
keeps the active set and each gesture's loaded asset in `GestureManager`
(`play`, `toggle`, `stop`, `is_playing`), and activation goes through
`Command::ActivateGestures` / `DeactivateGestures`, which it observes. Not in
the runtime yet: the reference's `deactivateSimilarGestures`, which, when an
outfit's gestures are activated together (`LLGestureMgr::activateGestures`
from `llappearancemgr`), turns off the already active gestures sharing a new
one's trigger or key and names them in `DeactivatedGesturesTrigger`; and the
preview that plays an unsaved gesture.

## Capability (triage 2026-10-04)

Saving a gesture held in an object uses `UpdateGestureTaskInventory` (both
grids): the two-step upload with `{task_id, item_id}`, used only when
`UpdateGestureAgentInventory` is granted too; otherwise the legacy asset store
plus `UpdateTaskInventory`. Our client already dispatches it, and
`CAP_UPDATE_GESTURE_TASK_INVENTORY` is now in `REQUESTED_CAPABILITIES`
(`sl-proto/src/session.rs`; audit 2026-10-15) — only the editor's save path
remains to use it.

Shapes and Firestorm references: `book/src/comms/caps-reference.md`; which grid
grants it: `book/src/gridspec/capabilities.md`.

## Done (2026-12-26)

- **Gestures window** (`sl-viewer-gestures`' `floater`, Comm ▸ Gestures,
  `Ctrl+G`): the active gestures and the rest of the Gestures folder outside
  the Trash, with the active mark, name ("(Playing)" while it plays), chat
  trigger and key (`---` for none), sortable and filtered by name; Show active
  only (`FSShowOnlyActiveGestures`, per account) and My gestures are enabled
  (`FSGesturesEnabled`); New (a "New Gesture" in the Gestures folder, opened
  in the editor once the grid names it), Activate / Deactivate over a
  multi-selection (all on when any is off), Play / Stop and a double-click,
  Edit, and Delete (deactivated, then moved to the Trash); the row menu is the
  gear menu: Activate / Deactivate, Rename (`RenameGesture`), Copy, Paste
  ("Copy of …" into the Gestures folder), Copy UUID, Save to current outfit,
  Edit.
- **Gesture editor** (`sl-viewer-asset-editors`' `edit_gesture`), opened from
  the window, the inventory and an object's contents through the new
  `OpenGesture` intent: description, trigger, replacement and shortcut key,
  the step library, the step list with Up / Down / Remove, each step's
  options, Active, Preview / Stop of the unsaved steps and Save
  (`UpdateGestureAgentInventory`, or `UpdateGestureTaskInventory` for a
  gesture in an object), with the reference's size refusal and failure
  notices; a gesture that names no asset yet opens with the starter steps.
- **Runtime**: an outfit's gestures activate together
  (`ActivateGesturesOfOutfit`) and, as each loads, turn off the active ones
  sharing its trigger or key, named in one `DeactivatedGesturesTrigger`; an
  editor's preview plays an unsaved gesture (`PreviewGesture`) and a save
  replaces the active body (`GestureSaved`).

Deliberate differences:

- The gear menu is the rows' context menu; the window has no gear button.
- The active mark is a bullet rather than the reference's check-mark icon.
- The editor's description is written by Save, not as the field loses focus;
  a gesture in an object's contents keeps its description (it lives on the
  object's item).
- The key list offers only the keys a key can send, not the reference's
  lower-case letters.

Not checked live.
