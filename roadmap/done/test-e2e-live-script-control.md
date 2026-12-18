---
id: test-e2e-live-script-control
title: Live end-to-end test of the script editor's Running toggle and Reset
topic: test
status: done
origin: split out of test-e2e-sweep-live-grid (2026-12-18)
refs: [test-e2e-sweep-live-grid, api-g9, viewer-lsl-editor-save-compile]
---

Context: [context/automation.md](../context/automation.md).

The sweep's `api-g*` bullet names the Tier G batches that were never driven
against a live grid. [[api-g9]]'s `SetScriptRunning` and `ScriptReset` are
what the script editor's run controls stand on, and looking for the stage
found the editor did not send either: its Running checkbox only changed the
state the next save would carry ([[viewer-lsl-editor-save-compile]] called it
"save-coupled"), and it had no Reset button. The reference's live script
editor sends both at once (`LLLiveLSLEditor::onRunningCheckboxClicked`,
`onReset`), and refuses with `CouldNotStartStopScript` when the object is not
in the scene.

## Work

- `sl-viewer-asset-editors`' script editor puts Running and a new **Reset**
  button on one row under the body. Toggling Running sends `SetScriptRunning`
  at once (and the next save still carries the state); Reset sends
  `ScriptReset`. For an object not in the viewer's scene neither is sent: the
  tick goes back and `CouldNotStartStopScript` is shown. The toggle is greyed
  while a save is in flight, as the reference's is. Four-locale key
  `script-reset`.
- The stage `tests/e2e/script_control.rs` reads the grid's answer off the
  prim: a script counts up in its floating text twice a second, and Running
  unticked must hold the count still for three seconds, ticked must make it
  climb again, and Reset must start it over from one, still running.
  - `the_script_editor_stops_starts_and_resets_a_fixture_script`: the fake
    grid, a fixture box with the script given to Alpha, opened from the Build
    window's Content tab.
  - `a_live_script_editor_stops_starts_and_resets_its_script`
    (`Need::LiveGrid`): the script written into a rezzed prim and saved, as
    the fake grid runs none written in the viewer; the prim is deleted however
    the checks went.
- Unit tests cover what each control sends, that nothing is sent for an
  object out of the scene or for an agent-inventory script, and the toggle
  held while a save is in flight.

## Measured

Both backends passed on the fake grid, the local OpenSim (XEngine) and aditi.
Both live grids stop a script's timer and resume it, and a reset starts the
script over from `state_entry` and leaves it running.
`book/src/content/scripts.md` records the editor's behaviour.

The pie's Scripts > entries (run, stop, reset over a selection) are
[[viewer-script-queue]]'s.
