---
id: test-speed-roomy-profile
title: The viewer test tiers stop running one test at a time
topic: test
status: done
origin: commit-time investigation (2026-11-27), agenda task "make work on sl-client faster"
---

Context: [context/testing.md](../context/testing.md).

`cde23218` (2026-10-19) merged the `gpu` and `e2e` groups into one serial
`viewer` group and cut `test-threads` from 24 to 4 for memory when three
worktree agents and a Portage build ran at once. The `gpu` group's
serialisation is a documented flake fix
([[viewer-render-gpu-serialisation]]) and stays as it is.

- Add a `roomy` nextest profile: separate `gpu` and `e2e` groups,
  `max-threads = 1` each, `test-threads = 8`. `default` stays unchanged.
- `coord.sh heavy` exports `NEXTEST_PROFILE=roomy` for a `git commit` only
  when it holds the only occupied slot, no `emerge.scope` exists and available
  memory is above a floor. ggh's nextest call passes no `--profile`, so the
  variable reaches it. Log the choice.
- Set the floor from the commit scope's `memory.peak` under each profile. It
  must stay well inside `SCOPE_MEMORY_MAX`.
- Verify with the CPUQuota repro and about 10 roomy commits. At the first
  viewer-tier flake, go back to `default`.
- Before this, measure one e2e stage and one full_stack test split into
  spawn / login / shader / settle, plus an A/B with
  `MESA_SHADER_CACHE_DISABLE=true`. Add a naga-output cache only if
  shader work above the driver turns out significant.

## Measured (2026-11-28)

Under `default` the commit scope peaked at 23.6 GB (`memory.peak`, hook run of
`3d3012a7`). That run took 7055 s of wall clock against 7232 s before it: the
offline conformance cuts (192.7 to 151.7 test-min) run beside the serial
`viewer` group, which stayed at 116.6 min and is still the whole critical
path.

The machine is almost never idle (the user, 2026-11-28), so a profile gated on
an idle machine would rarely fire. This item is the smaller lever. Shortening
the `viewer` group's own time is the bigger one, because that holds under any
load ([[test-speed-e2e-expected-waits]]).

## Done (2026-11-28): superseded by a parallel default

Neither serialisation answered a failure of two viewer tests at once. The GPU
tier's flake was its fixed frame-count warm-up, fixed by the settle in the same
change that serialised it. The e2e group was serial from the day it was
created, as a precaution. `cde23218` merged both groups for memory under three
agents and a Portage build. Every stage has its own fake grid, its own
viewer processes with their own XDG trees, and its own nextest process.

All 170 e2e tests passed three at a time (`e2e-parallel` experiment profile,
2026-11-28): 37 min of wall clock instead of about 95, each test some 15 %
slower. No scope was killed, and available memory never fell below 41.6 GB.
The scope's `memory.peak` only shows the page cache filling the 35 %
`MemoryMax`.

The default profile now has a serial `gpu` group, an `e2e` group of three and
six test threads, on any load, so no idle check is needed. `--profile live`
keeps live stages serial in `live-e2e`, because they share the grid's test
avatars. Still to check: the GPU tier at more than one thread
([[test-speed-render-matrix-device-reuse]] makes it shorter either way).
