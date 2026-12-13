---
id: test-speed-e2e-backend-split
title: Each e2e backend and fake flavour runs as its own nextest test
topic: test
status: done
origin: commit-time investigation (2026-11-27), agenda task "make work on sl-client faster"
---

Context: [context/automation.md](../context/automation.md).

`StageBuilder::run` (`sl-e2e/src/stage.rs`) loops over the InProcess and
Process backends when `SL_E2E_BACKEND` is unset, and the
`*_on_each_fake_flavour` stages loop over SecondLife and OpenSim too, so one
nextest test is two to four cold runs end to end. Generate one test per
backend × flavour from the harness macro instead. Coverage stays the same,
a long stage's runs spread over the `e2e` group's three threads, and a failure
names its backend.

Document in the harness docs and the sl-client skill: a new
`*_on_each_fake_flavour` stage costs four cold runs.

## Done (2026-12-13)

- **`#[sl_e2e::stage_test]`**, a proc-macro attribute in the new crate
  `sl-e2e-macros` (re-exported by `sl-e2e`). It keeps the test function and
  adds a module of the same name with one `#[test]` per backend,
  `<test>::in_process` and `<test>::process`. Each calls the function inside
  `sl_e2e::backend::pinned`, a thread-local pin that `StageBuilder::run`
  narrows its backends to. A pin that `SL_E2E_BACKEND` or the stage's own
  `backends` leave out skips with a warning, so `SL_E2E_BACKEND=process` still
  means what it did. `#[stage_test(each_fake_flavour)]` takes the flavour as
  the function's one argument and makes four tests,
  `<test>::{second_life,open_sim}::{in_process,process}`.
  `sl_e2e::flavoured(name, flavour)` names each flavour's stage, so its
  artifacts keep a directory of their own.
- **Every e2e test converted**: 178 tests became 407. The 27 tests that looped
  over both flavours now take the flavour, a per-flavour value of a loop
  (the debug line's chat kind, the money symbol, the physical-animation list)
  became a `match`, and `each_fake_flavour_keeps_to_its_range`, which ran
  different bodies per flavour, picks its body by flavour. Three stages keep
  `#[test]`, because they set their own backends: the in-process-only
  remembered password, the process-only killed viewer, and Vulkan validation.
  The panicking-body test was a loop over both backends and is now a
  `#[stage_test]`. Tests that were already one per flavour
  (`a_second_life_flavoured_…` and `an_opensim_flavoured_…`) are unchanged
  apart from their backends.
- **A refused login on the process backend**: `run` used to return at the
  first backend's error, so the two `…_refusal_is_reported_verbatim` tests
  only ever ran in process. Split, their process half failed, because a
  refused viewer process closes its socket and exits, and the stage had no
  way to read why. The viewer crate now owns the refusal's log line and a
  reader for it (`sl_client_bevy_viewer::login_rejection_in_log`, with a
  unit test). Once the process has exited, the stage reads the refusal from
  its log as the same `StageError::Login` the in-process backend makes. The
  first hook run of this change caught it.
- **Lints**: two bodies were no longer `#[test]` functions, where clippy
  ignores `arithmetic_side_effects`, and use `checked_add` now.
- **The live profiles' claims** in `.config/nextest.toml` anchored test names
  with `$`, which no longer matches a test whose name is followed by its
  backend. They now match the name followed by `::`. Each backend's run holds
  its own rationd grant, so on aditi a test's two backends are no longer two
  logins of one avatar in one test.
- Docs: the book's automation page (the stage section's example and what the
  attribute costs), `sl-e2e`'s README and crate docs, `context/testing.md`,
  `context/automation.md` and the sl-client skill.

Checked: clippy on the e2e binary, `sl-e2e` and `sl-e2e-macros`; unit tests of
the pin and of the flavoured names; a nextest run of the stage tests and of
`each_fake_flavours_objects_arrive` on all four of its tests (9 passed); and
`SL_E2E_BACKEND=process` skipping the in-process test of a pinned pair with
its reason.
