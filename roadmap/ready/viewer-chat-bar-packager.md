---
id: viewer-chat-bar-packager
title: Chat-bar packager commands (`zdrop`, `ztake`, `mtake`, …)
topic: viewer
status: ready
origin: split from viewer-chat-bar-commands (2026-12-27)
refs: [viewer-chat-bar-commands]
---

Context: [context/viewer.md](../context/viewer.md).

The bulk-inventory half of Firestorm's chat-bar command line
(`chatbar_as_cmdline.cpp`), left out of [[viewer-chat-bar-commands]], whose
`sl-viewer-chat-commands` runs the rest. Each of these is a small state
machine on a timer that moves inventory between the agent and in-world
objects, reporting progress in nearby chat:

- **zdrop on \<prim uuid\> \<folder\>** / **zdrop off**: copy (no-copy items:
  move) a top-level inventory folder's items into a rezzed prim, one at a
  time, without waiting for the prim's contents to load (`JCZdrop`).
- **ztake on \<folder\>** / **ztake off**: take each selected in-world object
  into a new folder as it is selected, after a countdown (`JCZtake`).
- **ktake** / **kcopy**: the same as a one-off over the current selection,
  taking or copying.
- **mtake**: take the selection into the folder of the first object's name.
- **lpackage / cpackage / kpackage**, **kpackagerstart / kpackagerstop**:
  the packager — take the selection into a folder, then drop the folder into
  a destination prim (phase 1 then phase 2), with the reference's report
  lines (`Packager finished, …`).

Until then these words are said as chat. Add a `ChatCommand` variant each (or
one per family), their parse beside the others in `parse.rs` (the words are
fixed in the reference, not settings), and a runner system that owns the
timers. The reference's English report lines are hard-coded; put them into
the locale file as the other commands' are.

`invrepair` is not this task: in Firestorm it walks the inventory's
descendents, keeps nothing of the walk and lets the line be said as chat, so
there is nothing to port (here it is simply chat).

Reference (Firestorm, read-only): `chatbar_as_cmdline.cpp` (`JCZdrop`,
`JCZtake`, `TMZtake`, `cmdline_rezplat`'s neighbours).
