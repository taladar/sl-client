//! The end-to-end stage: an in-process fake grid, several real viewers
//! logged into it, and the handles a test drives them with.
//!
//! A test names its viewers, and [`StageBuilder::run`] does the rest, once
//! per backend:
//!
//! 1. starts a fresh `sl-fake-grid` (the stock scene's region unless told
//!    otherwise) with an account `Stage <label>` per viewer — or, on a live
//!    grid, takes one account of its credentials file per viewer;
//! 2. starts each viewer — as the real binary, `--headless
//!    --automation-socket`, confined to its directory through
//!    `sl-viewer-launch` ([`Backend::Process`]), or as the viewer's own
//!    builder's App on an in-process host ([`Backend::InProcess`]) — and
//!    waits until each has logged in and its scene has settled;
//! 3. hands the body a [`Stage`]: a `sl-viewer-driver` handle per viewer, the
//!    grid, markers ([`Stage::mark`], [`Stage::wait_marker`]), and
//!    [`Stage::relog`], which logs a viewer out and back in on the same
//!    directories — what must survive a relog is tested that way;
//! 4. takes it all down — also when the body failed or panicked — by asking
//!    each viewer to log out, and fails the test if one would not or if the
//!    fake grid still holds a session afterwards.
//!
//! `SL_E2E_BACKEND=process|in-process|both` picks the backends (unset is
//! both). A test marked [`#[stage_test]`](stage_test) instead of `#[test]`
//! is one test per backend, `<test>::in_process` and `<test>::process`, each
//! running its stage on that backend alone (and skipping where
//! `SL_E2E_BACKEND` leaves it out), so nextest spreads a stage's runs over
//! its threads and a failure names its backend.
//! `#[stage_test(each_fake_flavour)]` makes one per fake-grid flavour as
//! well, `<test>::second_life::process` and so on, calling the test with the
//! flavour ([`ImitatedGrid`]): four cold runs, so give a new test of both
//! flavours that cost knowingly. `SL_E2E_WATCH=1` opens each viewer process's `--watch` window, for
//! a person to follow a run (the process backend only). `SL_E2E_GRID=fake|opensim|aditi` picks the grid (unset is a fresh
//! fake grid): on a live grid the viewers log in as the accounts of its
//! credentials file ([`live`]), there is no grid-control handle, and a test
//! that needs one — or anything else the grid cannot give ([`Need`]) — is
//! skipped with its reason. aditi logins wait out the login cooldown
//! `sl-conformance` shares (`sl_repl::LoginCooldown`), except a test's
//! first login of an avatar its rationd grant holds, which rationd spaced
//! already. Nothing assumes one
//! viewer: every handle is addressed by label, and every viewer has its own
//! directory, account and log.
//!
//! Artifacts land in `<target>/e2e/<test>/<grid>/<backend>/`: `grid.log`
//! (the grid and the test), and per viewer `<label>/viewer.log`,
//! `<label>/failures/` (the driver's failure artifacts) and `<label>/state/`.
//! A relogged viewer process writes its next session's output to
//! `<label>/viewer.<n>.log`; an in-process viewer's sessions share
//! `viewer.log`. A run that passed leaves a `passed` file there, and the
//! next run replaces it. One that did not (a failure, a panic, a timeout, a
//! kill) is kept beside it as `<backend>.failed-<UTC time of its last log
//! line>`, without the viewers' caches; the newest five are kept.
//! A machine with no GPU adapter skips a stage loudly.

pub mod backend;
mod error;
mod flavour;
mod gpu;
pub mod grid;
pub mod live;
mod logs;
pub mod need;
mod stage;
pub mod watch;

pub use backend::{BACKEND_VARIABLE, Backend};
pub use error::{BodyError, StageError};
pub use flavour::{flavour_name, flavoured};
pub use grid::{GRID_VARIABLE, Grid};
pub use need::Need;
pub use sl_e2e_macros::stage_test;
/// The fake grid's flavour an `each_fake_flavour` stage test is called with.
pub use sl_fake_grid::ImitatedGrid;
pub use stage::{FIRST_NAME, LoginDetails, PASSWORD, Stage, StageBuilder};
pub use watch::WATCH_VARIABLE;
