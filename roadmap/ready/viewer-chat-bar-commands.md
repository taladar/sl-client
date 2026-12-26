---
id: viewer-chat-bar-commands
title: Chat-bar action commands (`cmd …`)
topic: viewer
status: ready
origin: debug-settings/chat-lines survey (2026-07-23)
refs: [viewer-chat-channel-and-commands, viewer-chat-input-bar]
---

Context: [context/viewer.md](../context/viewer.md).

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
