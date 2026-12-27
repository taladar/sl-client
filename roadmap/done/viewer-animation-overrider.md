---
id: viewer-animation-overrider
title: Animation Overrider (client-side AO)
topic: viewer
status: done
origin: Vintage-parity coverage audit (2026-07-22)
blocked_by: [viewer-ui-widget-scaffold]
refs: [viewer-gesture-runtime, viewer-vintage-bottom-bar]
---

Context: [context/viewer.md](../context/viewer.md).

The client-side Animation Overrider — one of Firestorm's most-used features:
replace the default locomotion animations (stand, walk, run, fly, sit,
ground-sit, jump, …) with user-chosen ones, without a scripted HUD. The
locomotion state machine is already ours (`locomotion.rs` drives the default
anims), so the AO is a per-state override table consulted where the defaults
are chosen.

Scope: AO sets (multiple named sets, one active), per-state animation lists
with cycle / randomise and cycle-time, stand-cycling, sit override on/off
separately (scripted furniture must be able to win), **import of the
Firestorm/ZHAO-II notecard config format** from a worn AO HUD's contents so
existing AOs migrate in one step, the small AO floater (set selector,
per-state pickers) and the bottom-bar quick toggle
([[viewer-vintage-bottom-bar]] reserves the slot), persistence per account.

Reference (Firestorm, read-only): `ao.cpp` / `aoengine` / `aoset`,
`floater_ao.xml`, `panel_ao.xml`.

Builds on: the locomotion state machine + animation playback, inventory
(animation items, notecard read for import).

## From gridspec-animations (2026-10-19)

Both aditi test avatars wear a scripted overrider: its animations are sourced
to an attachment, and its posture replaces `stand` through
`llSetAnimationOverride` (the nil-sourced entry); the nil-id reset clears it.
Neither grid stops a one-shot by itself — a client-side overrider has to send
the stops (`book/src/gridspec/avatars.md` § Animations).

## The chat bar's `cao` (2026-12-27)

The chat bar's command line ([[viewer-chat-bar-commands]],
`sl-viewer-chat-commands`) left out the reference's `cao on` / `cao off`
(`FSCmdLineAO`, which sets `UseAO`), since there is no overrider to switch;
`cao` lines are said as chat. With the overrider, add the `FSCmdLineAO` word
setting, the `ChatCommand` variant and its parse (`on` / `off`, anything else
said as chat) beside the other words in `parse.rs` / `settings.rs`, and the
row in the Preferences chat tab's Command line section.

## Done (2026-12-27)

In the new `sl-viewer-ao` crate, a port of `aoengine` / `aoset` / `ao.cpp`:

- **Sets in the inventory.** `#Firestorm/#AO` is found or made once the
  root is loaded; each set is a folder (`name:SO:SM:DM:**` for Override Sits,
  Smart, Disable Stands in Mouselook and Default), each state a subfolder
  (`:CT…`, `:CY`, `:RN` for cycle time, cycle and randomize) of animation
  links ordered by description, with animation groups (`:OR<n>`) and
  independent tracks (`:TR`). The tree is read again whenever the inventory
  changes and merged into the engine, which keeps what plays: missing
  folders are fetched, foreign items go to Lost And Found
  (`AOForeignItemsFound`), places out of line are written back and unknown
  link targets fetched. `FSCurrentAOState` restores the playing set and each
  state's step at login.
- **The engine** (`AoEngine`): `override` for every own-avatar motion the
  grid signals (stops, then starts), transient motions (ground sit, jump,
  land, stand-up) started beside the Linden one, the sit override with the
  generic sit under it, Smart sits backing off for a seat that animates the
  avatar, scripted ground-sit furniture left alone, cycling and randomizing
  with the cycle timer, stand cycling, groups, independent tracks, the
  always-playing animations, mouselook stands, swimming states under water,
  the region-change re-assert, and the stops a grid never sends itself.
  The replaced motions are published as `OwnMotionOverrides`
  (`sl-viewer-world-api`), and the skeleton driver leaves them out of the own
  avatar's signalled set. `UseAO`, `PauseAO` and `UseAOStands` (per account)
  are followed as `init` / `onToggleAOControl` / `onPauseAO` /
  `onToggleAOStandsControl` do.
- **Editing** plans inventory changes (new / clone / remove / rename set,
  add animations, folders and tracks, move up / down, groups made, renamed
  and dissolved, trash) that an op queue sends in order, waiting for created
  folders; the next read shows the result. Importing a ZHAO-II or Firestorm
  notecard dropped on the window makes a set from it, with the reference's
  notices.
- **The Animation Overrider window** (`floater_ao.xml` / `panel_ao.xml`):
  the small form (set, Sits, previous / next, more) and the full one (set
  combo with activate, Default, add, remove, Override Sits, Be smart,
  Disable Stands in Mouselook; state combo; the animation list with groups
  expanded or collapsed, the playing row marked, double-click to play; move,
  rename, trash; tracks; Cycle, Randomize order, cycle time; Reload,
  previous / next, less), the row menu (Expand, Collapse, Rename group, Move
  out of group, Find Original, Delete), the add menu (New empty set, Clone
  current set), the reload cover, drops of animations, folders and a
  notecard (`ItemsDropTarget`, new in `sl-viewer-intents`), and the
  prompts `NewAOSet`, `RemoveAOSet`, `RenameAOGroup`.
- **The inventory**: `LockAOFolders` keeps the inventory's own commands,
  drags and deletes off `#AO` (`InventoryModel::ao_folder`); `#AO` gains
  Cleanup broken Links; Find Original reveals an item
  (`RevealInventoryItem`).
- **The bottom toolbar** gains the AO button (the
  reference's `animationoverride` command), which opens the window and
  carries the `UseAO` checkbox.
- **The chat bar's `cao`** (`FSCmdLineAO`, with its Preferences row):
  `cao on` / `cao off` set `UseAO`, said in nearby chat when it changes
  (`FSAOEnabled` / `FSAODisabled`), and `cao sit [on|off]` switches the
  playing set's Override Sits (`SetAoSitOverride`).

Deliberate differences:

- The sets are rebuilt from the inventory model on every change rather than
  kept in parallel with it; edits are seen once the grid's reply lands.
- `FSCurrentAOState` is stored as plain text, without the reference's XOR.
- No drag tooltips (the `ao_dnd_*` strings); a drop on the small form does
  nothing.
- `cao sit on` turns Override Sits on and `cao sit off` turns it off: the
  reference swaps them. `cao` with arguments it does not know does nothing
  and is not said, as in the reference.
- The toolbar checkbox is pointer-only; the keyboard reaches `UseAO`
  through `cao` and the settings.
- An AO HUD's notecard is imported from the inventory, as in the reference;
  a worn HUD's contents have to be copied there first.

Not done: the LSL bridge's `<clientAO>` (it sets `PauseAO` and
`UseAOStands`, both live now; [[viewer-fs-bridge-protocol]]). Not checked
live.
