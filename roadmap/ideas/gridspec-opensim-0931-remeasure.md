---
id: gridspec-opensim-0931-remeasure
title: Measure OpenSim again on 0.9.3.1 and .NET 8
topic: gridspec
status: ideas
origin: update of the local OpenSim (2026-12-31)
refs: [gridspec-lsl-opensim-function-set]
---

Context: [context/gridspec.md](../context/gridspec.md).

On 2026-12-31 the local OpenSim moved from 0.9.2.1 under Mono to 0.9.3.1
(upstream `master`) on .NET 8. Every OpenSim column of the book's *Grid
Behaviour* part, and the fake grid's OpenSim flavour with it, was measured on
the old one. Known to have changed, from the sources:

- **XEngine is gone** (upstream dropped it on 2022-10-02, with .NET's
  application domains); only YEngine is left. The `opensim-xengine` target of
  the LSL probes can no longer be run against the local grid.
- The process culture is the invariant one, no longer en-US
  (`OpenSim/Framework/Culture.cs`), and .NET 8 searches strings and prints
  numbers with its own code, not Mono's, which `sl-lsl-runtime/mono/` ports.
- `ScriptSyntax.xml` names more functions than before, so the function census
  of [[gridspec-lsl-opensim-function-set]] is best taken on the new build.
- YEngine words its run-time errors anew: `Script "New Script" stopped in the
  state_entry event of state default because it divided by zero. …` instead of
  `YEngine: Division by Zero (script: …)`.
- An estate refuses to ban a grid administrator ("Cannot ban a
  Administrator").
- `get_grid_info` also carries `home`, and there is a new grid statistics
  endpoint.

To do: run the LSL probes for `opensim-yengine` and the conformance cases with
`--grid opensim` again, list what differs, and decide whether the fake grid's
OpenSim flavour moves to the new version or keeps both. Grids in the wild run
both.
