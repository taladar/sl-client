---
id: viewer-rlv-console-lines-wrap
title: The RLVa console cuts a long line behind an ellipsis where the reference wraps it
topic: viewer
status: done
origin: viewer-gallery-floaters-are-mostly-stubs (2026-09-25)
points: 2
refs: [viewer-gallery-floaters-are-mostly-stubs]
---

Context: [context/viewer.md](../context/viewer.md).

## Observation

The console's transcript is a `VirtualList` of fixed-height rows. Its lines
used to wrap anyway and spill over their neighbours; the layout sweep caught
that, and the fix made each line one row, cut at the window's edge behind the
locale ellipsis. That is legible, but the reference console wraps a long
line, and an RLV command is often longer than the window.

## What to do

The transcript holds at most 512 lines, so it does not need virtualising: a
plain scrolling column of wrapping lines (the Conversations transcript's
shape) shows every line whole. Swap the list for that, keeping the line
builder (`spawn_console_row`) and its classes.

## Done when

A long console line is shown whole, wrapped, and the sweep still passes.

## Result (2026-12-22)

Done. The transcript (`sl-viewer-rlv/src/rlv_console.rs`) is now a
scroll-y box beside the shared scrollbar (`ScrollTarget::Container`), holding a
column with one text node per console line. The line builder became
`spawn_console_line`: a mono `Text` at the column's full width with
`LineBreak::WordOrCharacter`, because a comma-separated command line has no
spaces to break at. It keeps the kind classes. `bind_console_lines` rewrites
the existing nodes in place when the console revision moves. It spawns only
the new lines, despawns the surplus after a trim or a Clear, and pins the box
to the bottom. The box takes the wheel while hovered
(`scroll_console_transcript`), and it blocks picking, so the camera does not
zoom as well.

One change beyond the plan: the transcript is no longer a focus stop. The list
viewport was one because the list widget had keys and a role. A plain scroll box
has neither, and the contract sweep (`every_focus_stop_has_a_contract_row`)
refused it as a stop with no role. The Conversations transcript is not a stop
either.

Tests: unit tests cover a long line that is kept whole with the wrapping
layout, and the nodes following an append, a trim at capacity (nodes rewritten,
not respawned, classes moving with the text) and a Clear. The e2e stage
`the_rlva_windows_show_what_the_console_holds_until_it_closes` now types a
200-character refused command. It checks that the echo is drawn at least two
lines tall and inside the window, and it passed on both backends. The UI
sweeps (`ui_test`, `ui_contract`, `floater_chrome`, `automation_screen_reader`)
pass.
