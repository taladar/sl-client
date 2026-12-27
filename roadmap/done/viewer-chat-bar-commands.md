---
id: viewer-chat-bar-commands
title: Chat-bar action commands (`cmd …`)
topic: viewer
status: done
origin: debug-settings/chat-lines survey (2026-07-23)
refs: [viewer-chat-channel-and-commands, viewer-chat-input-bar,
  viewer-gesture-runtime, viewer-chat-bar-packager, viewer-animation-overrider,
  viewer-draw-distance-stepping, viewer-media-playback-policies]
---

Context: [context/viewer.md](../context/viewer.md).

## Done (2026-12-27)

The new `sl-viewer-chat-commands` crate is the reference's `cmd_line_chat`
(`chatbar_as_cmdline.cpp`). A local line — the nearby chat bar or the
Conversations floater's Nearby tab, through `sl-viewer-chat`'s
`NearbyChatSender`, after the gesture revision and only on channel 0 — whose
first word is a command word runs as that command instead of being said;
`FSCmdLine` (default on) switches it all off. A gesture's chat step is now a
`GestureChatStep` message the crate answers: a command runs
(`from_gesture`), anything else is said on its channel.

- `parse` reads the reference's command forms, one `FSCmdLine*` word setting
  each (`gtp`, `dd`, `tp2cam`, `/media`, `/music`, `bw`, `key2name`,
  `offertp`, `flr`, `gth`, `tph`, `rezplat`, `mapto`, `calc`, `tp2`,
  `trkpos`, `clrchat`, `cpcampos`, `pstcampos`, `rolld`) and the fixed
  `/touch`, `/siton`, `/standup`, `/zoffset_up`, `/zoffset_down`,
  `/zoffset_reset` and `/zoffset`; a command whose arguments do not parse is
  said as chat, as there.
- `calc` is `LLCalc` (the grammar, functions and constants, `%g` output) with
  the chat bar's `RAND(min,max)` pre-pass; `rolld` is the dice roller with all
  its modifiers (successes, rerolls, explosions, penetrations, bonuses) and
  its limits and freeze guard.
- The runner: teleports within the region, to the camera, to the ground or a
  height (RLV's local-hop and teleport checks), home (`TeleportViaLandmark`)
  and to a nearby avatar by part of its name; `mapto` dispatches a teleport
  SLURL (128/128/0, or the agent's position with `FSCmdLineMapToKeepPos`);
  `dd` and `bw` set `RenderFarClip` and `ThrottleBandwidthKbps`; the hover
  commands send `SetAgentPreferences` within ±2 m (step
  `AvatarHoverOffsetStepSize`); `/touch` and `/siton` act on an object in
  view (RLV's touch and sit checks), `/standup` stands (`@unsit`);
  `offertp` offers "Join me!"; `rezplat` rezzes the reference's flat metal
  platform under the agent (`FSCmdLinePlatformSize`, RLV `@rez`);
  `key2name` reports once the name resolves (RLV anonym under
  `@shownames`); `trkpos` tracks a position or nearby avatar on the world
  map; `clrchat` empties the Nearby transcript (`ClearNearbyChat`);
  `cpcampos` / `pstcampos` copy the camera pose to the clipboard and restore
  it (refused beyond the draw distance); `/media` and `/music` play a URL as
  the parcel's media (`PlayParcelMediaUrl`) or music (`PlayMusicUrl`).
- Each result is reported as a system line in nearby chat with the
  reference's English text, and whispered on `FSCmdLineAnnounceChannel` with
  `FSCmdLineAnnounceToChannel` on.
- The channel memory is shared (`LastChatChannel`): a `/<n>` line sets it,
  `//text` says on it again, in the chat bar and in a gesture step;
  `/<n>text` with no space names the channel too.
- Preferences ▸ Chat gains a Command line section: the switch, the announce
  toggle and channel, `mapto`'s keep-position, the platform size, the hover
  step and one field per command word.

Unit tests cover the calculator and `RAND`, the dice, every command's parse
and the words left out, the channel prefixes (chat bar and gestures), the
report-word table, and the runner in an app (gesture steps said or run, the
switch, `dd` and `bw`, the announce whisper, the simple wire commands and
hover clamp, `key2name` waiting for its name, a roll), the typed media and
music URLs in their players, and the Nearby clear.

Deliberate differences:

- `pstcampos` ignores the roll (the camera has no roll outside the flycam).
- `tp2` and `trkpos <name>` match the avatars in view rather than the radar's
  list, tried in name order.
- `rezplat` sets the platform to the active group rather than the
  reference's `getGroupForRezzing` choice.
- An explicit `/0` (or `//` on channel 0) prefix still lets a line be a
  command, and `/0 text` is said at the chosen volume.
- `calc` sees no variables (the reference shares the build floater's).

Not done here:

- `cao` (no animation overrider yet): [[viewer-animation-overrider]].
- The packager suite (`zdrop`, `ztake`, `ktake`, `kcopy`, `mtake`,
  `lpackage`, `cpackage`, `kpackage`, `kpackagerstart`, `kpackagerstop`):
  [[viewer-chat-bar-packager]]. `invrepair` does nothing in the reference
  and is chat here.
- The media filter for `/media` and `/music`:
  [[viewer-media-playback-policies]].
- `dd` from a gesture switching draw-distance stepping on:
  [[viewer-draw-distance-stepping]].

Not checked live.

## The task

Firestorm ships a suite of in-chat text commands (default prefix `cmd`,
each individually toggleable) that perform viewer actions from the chat
bar. Our generic `SlashCommands` registry
([[viewer-chat-channel-and-commands]], done) was built exactly for this
but has almost no registrants. Where a command produces output it writes
a viewer-originated `ChatSource::System` line into nearby chat.

Commands to implement (Firestorm setting in parentheses):

- draw distance set (`FSCmdLineDrawDistance`)
- calculator, echo result to chat (`FSCmdLineCalc`)
- dice roll `cmd [n] [faces]` (`FSCmdLineRollDice`)
- position / ground height / height report (`FSCmdLinePos`,
  `FSCmdLineGround`, `FSCmdLineHeight`)
- teleport home / to camera / within-region tp
  (`FSCmdLineTeleportHome`, `FSCmdTeleportToCam`, `FSCmdLineTP2`)
- map-to region, keep-position variant (`FSCmdLineMapTo`)
- copy camera position (`FSCmdLineCopyCam`)
- rez a temp platform at height, size setting (`FSCmdLineRezPlatform`)
- set music / media URL (`FSCmdLineMusic`, `FSCmdLineMedia`)
- offer tp to an avatar (`FSCmdLineOfferTp`)
- key-to-name lookup (`FSCmdLineKeyToName`)
- clear chat (`FSCmdLineClearChat`)

Reference (Firestorm, read-only): `fscommon.cpp` /
`fslslbridge`-adjacent `cmd` handling, the `FSCmdLine*` settings in
`app_settings/settings.xml`.

Builds on: the slash-command registry and chat input bar (both done);
individual commands lean on teleport, map, and media systems as they
land.

## Parity-audit addendum (2026-08-19)

Missing Firestorm commands not yet in the body (all from
`indra/newview/chatbar_as_cmdline.cpp`): **bw** (set max bandwidth,
FSCmdLineBandwidth); **AO on/off** (toggle the client-side animation
overrider, FSCmdLineAO); **/touch \<key\>** (touch an object by UUID);
**/siton \<key\>** and **/standup**; the **/zoffset_up /
/zoffset_down / /zoffset_reset** avatar Z-offset (hover) nudges; the
bulk-inventory "packager" suite **zdrop / ztake / ktake / kcopy /
mtake / lpackage / cpackage / kpackage / kpackagerstart /
kpackagerstop** (the JCZtake/Ztake bulk inventory drop/take commands);
and **invrepair** (inventory repair).

## Gesture chat steps (2026-12-26)

A gesture's chat step runs its text through `cmd_line_chat` before saying it
(`LLGestureMgr::runStep`), so a step can run one of these commands. The
runtime ([[viewer-gesture-runtime]], `sl-viewer-gestures`'
`run_gestures`) says the text straight away, on the channel a leading
`/<number>` names; once the commands exist, a chat step goes through them
too. The reference's `//` (repeat the last channel) is not honoured there
either.
