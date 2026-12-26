---
id: viewer-gesture-runtime
title: Gesture runtime — step sequencing + /-command triggers
topic: viewer
status: done
origin: reference-viewer feature-cluster survey (2026-07); split from viewer-gestures-ui
blocked_by: [viewer-chat-channel-and-commands]
refs: [viewer-ui-sound-effects, viewer-gesture-management-ui,
  viewer-input-gesture-bindings, viewer-chat-bar-commands]
---

Context: [context/viewer.md](../context/viewer.md).

The multi-step **gesture runtime**: sequence a gesture's **animation**,
**chat**, **sound** and **wait** steps, and fire a gesture from its chat
trigger. Reference (Firestorm, read-only): `llgesturemgr`, `llmultigesture`.

## Done (2026-12-26)

The new `sl-viewer-gestures` crate is the reference's `LLGestureMgr`:

- `GestureManager` keeps the active gestures: the login's `gestures` array
  (`ActiveGestures`) replaces the set, and every `Command::ActivateGestures` /
  `DeactivateGestures` (inventory's Activate / Deactivate, an outfit's wear)
  is observed, so nothing else has to tell it. Each active gesture's asset is
  fetched once over `ViewerAsset` when the region grants it, through its item
  (`FetchInventoryItemAsset`) when the region refuses it, and not before the
  region has said which; an item naming no asset asks for nothing.
- A gesture the grid has no asset for raises `GestureMissing`, any other
  failure `UnableToLoadGesture`, named by the item's name (or its id while
  the item is unknown). An unreadable body (OpenSim's new gesture is one zero
  byte) stays active and plays nothing.
- `Playback` is `stepGesture` / `runStep`: animation steps start and stop
  animations (`AgentAnimation`), a sound step sends `TriggerSound` at the
  agent's region position with full gain (heard from the grid's echo, as the
  measurement below requires), a chat step is said on the channel a leading
  `/<number>` names, through RLV's chat gate; a wait holds the next step for
  its time and / or until the gesture's requested animations have started
  and stopped (given up after 60 s, `MAX_WAIT_ANIM_SECS`); after the last
  step the gesture plays on until its animations have ended. Stopping one
  stops every animation it requested or has playing. The own avatar's
  signalled animations come from the `AvatarAnimation` events.
- A public line said from the nearby-chat bar or the Conversations floater's
  Nearby tab goes through `NearbyChatSender` (`sl-viewer-chat`), which asks
  `ChatGestures::revise`: the first word matching a loaded gesture's trigger
  (case-insensitive, a random pick among gestures sharing it) fires it and is
  replaced by its replacement, kept as typed when they differ only in case,
  or dropped; the line is trimmed and not said when that leaves nothing.
  Channel chat is left alone, as in `FSNearbyChat::sendChat`.
- The inventory's Play (`PlayGesture` intent in `sl-viewer-intents`) is live:
  an inactive gesture is activated (and the grid told) and plays once loaded,
  a playing one stops.
- `FSGesturesEnabled` (default on): off, no trigger fires or is revised and
  every playing gesture stops. RLV's `@sendgesture` refuses a start.
- `EnableGestureSounds` (Sound preferences, "Play sounds from gestures",
  default on): off, another resident's gesture sound — a `SoundTrigger` whose
  object is its owner — is dropped (the reference's `process_sound_trigger`).

Unit tests cover the step sequencer (immediate steps, timed waits, animation
waits and their deadline, the end wait, stop steps, nil assets, stopping),
the trigger rules, the manager (login set, fetch once per asset, nil asset,
failure naming, unreadable body, Play activation and toggle, deactivation),
and the runtime in an app (fetch deferred until the capability is known, the
item fallback, a trigger played and revised with its animation, channel chat
and sound, a line without a trigger, the switch, Play toggling, deactivation
stopping, the missing-gesture notice, the chat-step channel), and the gesture
sound gate.

Deliberate differences:

- The animations and sounds a gesture names are not preloaded before it
  plays.
- Restarting a playing gesture keeps its one entry rather than queueing a
  second playback.
- A step naming a nil animation or sound is skipped (the reference's
  `runStep` skips it too, but advances twice).
- A body that cannot be read leaves the gesture active and silent rather than
  removing it from the active map.
- A failure's name falls back to the item id.

Not done here:

- Waits for the key's release (no gesture is fired by a key yet):
  [[viewer-input-gesture-bindings]].
- A chat step's text does not go through the chat-bar commands, and no `//`
  repeat channel: [[viewer-chat-bar-commands]].
- Deactivating similar gestures when an outfit's gestures are activated
  together (`deactivateSimilarGestures`, `DeactivatedGesturesTrigger`):
  [[viewer-gesture-management-ui]].
- Trigger autocompletion in the chat bar
  (`FSChatbarGestureAutoCompleteEnable`), which
  [[viewer-chat-input-behavior-options]] hands to this task.

Not checked live.

## Measured (2026-10-13, [[gridspec-viewer-effects-sounds]])

A gesture's sound step is a `Command::TriggerSound`, and **both grids send it
back to the sender**: play it from that echo, as the reference does, not
locally as well. Second Life sends it to the whole region and OpenSim to
whoever is within 100 m of the stated position; neither passes it on from a
parcel that bars avatar sounds (`any_av_sounds`), where the gesture is then
silent for its own avatar too. Tables in `book/src/gridspec/avatars.md`
§ Effects and sounds.
