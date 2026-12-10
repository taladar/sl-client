---
id: bug-e2e-live-script-fault-fill-indents
title: The live script-fault test's script text comes out re-indented
topic: test
status: done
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

## Cause and fix (2026-12-11)

The test's script was wrong, not the editor. A fill types its text key by
key (a click, Ctrl+A, Backspace, then each character), into a script editor
that indents each new line itself as it does for a person, and the `Enter`
after `default` came while the completion list was open, so it accepted the
completion instead of breaking the line. The compile test beside it already
types its scripts as one line for this reason (`MISSING_EXPRESSION`).
`DIVIDES_BY_ZERO` is now one line too, and the test passes on the local
OpenSim and on aditi.
