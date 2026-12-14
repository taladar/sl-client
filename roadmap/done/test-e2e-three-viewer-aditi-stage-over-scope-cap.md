---
id: test-e2e-three-viewer-aditi-stage-over-scope-cap
title: A three-viewer aditi stage is OOM-killed under coord's 35 % scope cap
topic: test
status: done
origin: test-e2e-live-aditi-conference (2026-12-14)
refs: [test-e2e-live-aditi-conference, viewer-memory-after-aditi-login]
---

Context: [context/automation.md](../context/automation.md).

## Observation

`SL_E2E_GRID=aditi roadmap/coord.sh heavy -- cargo nextest run --profile
live-aditi …` for the three-viewer conference stage was killed by the kernel's
OOM killer in its scope three times (`MemoryMax=35%`, 21.9 GB peak), each time
within about two minutes of the logins. The stage never got past its start.

Sampled RSS of the three release viewers at Mauve, 10 s apart: Alpha 3.7, 5.0,
5.8, 6.3, 6.5, 6.5 GB; Beta 2.5, 4.7, 6.2, 6.8, 7.6, 7.9, 8.8 GB, still
growing; Gamma 1.7, 3.8, 5.4, 6.3, 6.5, 7.4 GB. A two-viewer aditi stage fits,
and the three-viewer group-history stage last passed on aditi on 2026-11-07,
before the cap. The same stage passed in a scope of its own capped at 60 %.

## To decide

- Whether a release viewer holding 6.5–9 GB within a minute of an aditi login
  is expected (textures decoded at Mauve, RADV's `nosam` command buffers in
  system memory) or a growth to chase.
- Whether coord's `SCOPE_MEMORY_MAX` should rise, or live e2e runs should be
  scoped some other way, or stage viewers should hold less (a lower texture
  budget or draw distance for headless stages).

## Outcome (2026-12-15)

The coord layer is gone. Builds and test runs go through
`ration run --scope`, whose transient scope carries no fixed memory cap:
rationd admits a command from the cost it measured on earlier runs of it.
Under `SL_E2E_GRID=aditi ration run --scope -- cargo nextest run --profile
live-aditi --cargo-profile release …` the conference stage passed on aditi on
both backends (in-process 284 s, process 207 s), with no cap set by hand.

Whether a viewer should hold 6.5–9 GB that soon after an aditi login is now
its own question, [[viewer-memory-after-aditi-login]].
