---
id: test-speed-roomy-profile
title: The commit hook picks a roomier nextest profile when the machine is otherwise idle
topic: test
status: ready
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
