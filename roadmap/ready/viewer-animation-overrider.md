---
id: viewer-animation-overrider
title: Animation Overrider (client-side AO)
topic: viewer
status: ready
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
