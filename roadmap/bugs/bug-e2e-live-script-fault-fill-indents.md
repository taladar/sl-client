---
id: bug-e2e-live-script-fault-fill-indents
title: The live script-fault test's script text comes out re-indented
topic: test
status: bugs
origin: test-live-e2e-side-by-side, a live-opensim run (2026-12-10)
refs: [test-live-e2e-side-by-side]
---

Context: [context/testing.md](../context/testing.md).

## Observation

`objects::test::a_scripts_fault_opens_the_script_errors_window_on_a_live_grid`
fails on the local OpenSim, alone as well as side by side, at its fill of the
script editor (`FillMismatch` on `script-body:field`). It fills

```text
default
{
    state_entry()
    {
        integer zero = (integer)llGetObjectDesc();
        llOwnerSay((string)(1 / zero));
    }
}
```

and the field then holds `default{` with the first newline gone and every
later line indented further than the last, as if the text had been typed
through the editor's auto-indent.

## To find out

- Whether the fill types the text key by key on this path, and the editor's
  auto-indent and brace handling act on it.
- Whether the script's asset, arriving from the grid while the fill runs,
  replaces part of the text.
- When the test last passed live.
