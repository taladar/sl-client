---
id: test-speed-e2e-backend-split
title: Each e2e backend and fake flavour runs as its own nextest test
topic: test
status: blocked
origin: commit-time investigation (2026-11-27), agenda task "make work on sl-client faster"
blocked_by: [test-speed-roomy-profile]
---

Context: [context/automation.md](../context/automation.md).

`StageBuilder::run` (`sl-e2e/src/stage.rs`) loops over the InProcess and
Process backends when `SL_E2E_BACKEND` is unset, and the
`*_on_each_fake_flavour` stages loop over SecondLife and OpenSim too, so one
nextest test is two to four cold runs end to end. Generate one test per
backend × flavour from the harness macro instead. Coverage stays the same,
the runs can use both of the roomy profile's group threads, and a failure
names its backend.

Document in the harness docs and the sl-client skill: a new
`*_on_each_fake_flavour` stage costs four cold runs.
