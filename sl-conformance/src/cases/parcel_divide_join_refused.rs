//! Divide and join land the agent has no rights over, and record what the
//! grid answers — the refusal half of `parcel-divide-join`.
//!
//! [`super::parcel_divide_join`] needs land the agent may reshape, which on
//! Second Life means owned land the test avatars do not have
//! (`gridspec-aditi-test-land`). A refusal needs nothing but somebody else's
//! parcel, so this case is the one measurement of `ParcelDivide` and
//! `ParcelJoin` aditi can give.
//!
//! 1. Read the parcel at the region centre (the **subject**) and record whose
//!    it is.
//! 2. **Divide**: ask to cut the 4 m square at the region centre off it. Watch
//!    for ten seconds and record every alert, every parcel record pushed (by
//!    sequence id) and whether the overlay was re-sent, then read the square
//!    again: a grid that cut it means the agent *can* divide this land, and
//!    the case joins the square back and records `partial`.
//! 3. **Join**: ask to join every parcel in the region into one, and record the
//!    same. A join a grid took cannot be undone, so the case only reads the
//!    subject again and records `partial` if it grew.
//!
//! The case first listens out the arrival burst: the overlay's last chunks
//! and Second Life's parcel push arrive after the region is up, and a
//! neighbour's overlay arrives over its child circuit, so only the root
//! region's overlay is read.
//!
//! The agent is the **primary** on a live grid (an ordinary resident on both)
//! and the **secondary** on the fake grid, whose primary is its estate owner
//! and may divide anything.
//!
//! `1av` live, `2av` on the fake grid, `[both]`.

use std::time::{Duration, Instant};

use sl_client_tokio::{Command, Event, OwnerKey, RegionHandle};

use crate::cases::asset_http::without_ids;
use crate::cases::object_rez_derez::Answer;
use crate::cases::task_inventory::hold_to_measured;
use crate::context::{Session, TestContext, TestFailure};
use crate::grid::Grid;
use crate::measured::Measured;
use crate::metrics::Metrics;
use crate::registry::{GridTest, TestFuture};
use crate::support::{PARCEL_EDIT_TIMEOUT, REGION_TIMEOUT, parcel_at};

/// The south-west corner of the square the case reads and divides: the 4 m
/// square at the region centre.
const SQUARE: (f32, f32) = (124.0, 124.0);

/// The edge of [`SQUARE`], in metres.
const SQUARE_SIZE: f32 = 4.0;

/// How far around [`SQUARE`] the undoing join reaches, so it takes in the cut
/// square and the parcel it was cut from.
const UNDO_MARGIN: f32 = 4.0;

/// How long the case listens after each request.
const WINDOW: Duration = Duration::from_secs(10);

/// The first of the case's own `ParcelPropertiesRequest` sequence ids, each
/// read taking the next. Distinct from every other case's.
const SEQUENCE_BASE: i32 = 5500;

/// Where the measurements below are written down.
const SOURCE: &str = "book/src/gridspec/land.md (parcel-divide-join-refused, 2026-12-07)";

/// An answer both grids give.
const fn both(answer: Answer) -> Measured<Answer> {
    Measured {
        second_life: answer,
        opensim: answer,
        source: SOURCE,
    }
}

/// An answer the grids differ in.
const fn each(second_life: Answer, opensim: Answer) -> Measured<Answer> {
    Measured {
        second_life,
        opensim,
        source: SOURCE,
    }
}

/// What each grid answered, held on every run. Neither pushes a parcel record
/// or re-sends the overlay for a refusal; Second Life alerts and OpenSim says
/// nothing. `subject_owner` is the region's, and is not held.
const MEASURED: &[(&str, Measured<Answer>)] = &[
    (
        "divide_alerts",
        each(
            Answer::Text(
                "Cannot subdivide land.\nYou do not have permission to subdivide your group land.",
            ),
            Answer::Text("none"),
        ),
    ),
    ("divide_pushes", both(Answer::Text("none"))),
    ("divide_overlay", both(Answer::Flag(false))),
    (
        "join_alerts",
        each(
            Answer::Text("Not enough leased parcels in selection to join."),
            Answer::Text("none"),
        ),
    ),
    ("join_pushes", both(Answer::Text("none"))),
    ("join_overlay", both(Answer::Flag(false))),
];

/// Divides and joins land the agent may not, recording the refusals.
#[derive(Debug)]
pub struct ParcelDivideJoinRefused;

impl GridTest for ParcelDivideJoinRefused {
    fn name(&self) -> &'static str {
        "parcel-divide-join-refused"
    }

    fn description(&self) -> &'static str {
        "Divide and join land the agent has no rights over and record the refusals"
    }

    fn grids(&self) -> &'static [Grid] {
        &[Grid::Opensim, Grid::Aditi, Grid::FakeSl, Grid::FakeOpensim]
    }

    fn accounts_on(&self, grid: Grid) -> u8 {
        if grid.is_fake() { 2 } else { 1 }
    }

    fn run<'a>(&'a self, ctx: &'a mut TestContext) -> TestFuture<'a> {
        Box::pin(async move {
            let grid = ctx.grid();
            let mut metrics = Metrics::new();
            let outcome = census(ctx, &mut metrics).await;
            ctx.metrics().merge(metrics.clone());
            match outcome? {
                Took::Nothing => hold_to_measured(grid, &metrics, MEASURED, SOURCE),
                Took::Divide => {
                    ctx.mark_partial("the grid took the divide: the agent can divide this land");
                    Ok(())
                }
                Took::Join => {
                    ctx.mark_partial("the grid took the join: the agent can join this land");
                    Ok(())
                }
            }
        })
    }
}

/// Which request, if either, a grid took.
enum Took {
    /// Neither: both were refused, which is what the case measures.
    Nothing,
    /// The divide (undone again).
    Divide,
    /// The join.
    Join,
}

/// The census itself, recording into `metrics`.
///
/// # Errors
///
/// A send or a read that fails.
async fn census(ctx: &mut TestContext, metrics: &mut Metrics) -> Result<Took, TestFailure> {
    let session = if ctx.grid().is_fake() {
        ctx.secondary_or_fail()?
    } else {
        ctx.primary()
    };
    session.wait_for_region(REGION_TIMEOUT).await?;
    let agent = session.require_agent_id()?.uuid();
    let estate_owner = session.region_identity().map(|region| region.sim_owner);
    let mut sequence = SEQUENCE_BASE;
    let mut next = || {
        sequence = sequence.saturating_add(1);
        sequence
    };

    // The arrival burst is still arriving — the overlay's last chunks, the
    // neighbours' over their child circuits, Second Life's parcel push — and
    // none of it may be read as an answer.
    let root = session.require_region_handle()?;
    drop(watch(session, root).await?);

    // 1. The subject.
    let subject = parcel_at(session, SQUARE, next()).await?;
    let owner = match subject.owner {
        OwnerKey::Group(_) => "a group",
        OwnerKey::Agent(owner) if owner.uuid() == agent => "the agent",
        OwnerKey::Agent(owner) if Some(owner.uuid()) == estate_owner => "the estate owner",
        OwnerKey::Agent(_) => "another resident",
    };
    metrics.set("subject_owner", owner);

    // 2. The divide.
    let (west, south) = SQUARE;
    session
        .send(Command::DivideParcel {
            west,
            south,
            east: west + SQUARE_SIZE,
            north: south + SQUARE_SIZE,
        })
        .await?;
    let got = watch(session, root).await?;
    record(metrics, "divide", &got);
    let after = parcel_at(session, SQUARE, next()).await?;
    if after.local_id != subject.local_id {
        session
            .send(Command::JoinParcels {
                west: west - UNDO_MARGIN,
                south: south - UNDO_MARGIN,
                east: west + SQUARE_SIZE + UNDO_MARGIN,
                north: south + SQUARE_SIZE + UNDO_MARGIN,
            })
            .await?;
        let started = Instant::now();
        while parcel_at(session, SQUARE, next()).await?.local_id != subject.local_id {
            if started.elapsed() >= PARCEL_EDIT_TIMEOUT {
                return Err(TestFailure::Assertion(
                    "the grid took the divide, and the square did not join back".to_owned(),
                ));
            }
        }
        return Ok(Took::Divide);
    }

    // 3. The join.
    session
        .send(Command::JoinParcels {
            west: 0.0,
            south: 0.0,
            east: 256.0,
            north: 256.0,
        })
        .await?;
    let got = watch(session, root).await?;
    record(metrics, "join", &got);
    let after = parcel_at(session, SQUARE, next()).await?;
    if after.area != subject.area {
        return Ok(Took::Join);
    }
    Ok(Took::Nothing)
}

/// What the session was sent while the case listened.
#[derive(Debug, Default)]
struct Got {
    /// Every alert's text, ids replaced.
    alerts: Vec<String>,
    /// The sequence id of every parcel record pushed, in order.
    pushes: Vec<i32>,
    /// Whether any overlay chunk arrived.
    overlay: bool,
}

/// Listens on `session` for [`WINDOW`], reading the overlay of the region
/// `root` only: a neighbour's arrives over its child circuit.
///
/// # Errors
///
/// A wait that fails other than by running out.
async fn watch(session: &mut Session, root: RegionHandle) -> Result<Got, TestFailure> {
    let mut got = Got::default();
    let outcome = session
        .wait_for(WINDOW, |event| {
            match event {
                Event::AlertMessage {
                    message,
                    alert_info,
                    ..
                } => {
                    // A keyed-only alert has an empty plain message; its first
                    // structured id says what arrived.
                    let text = if message.trim().is_empty() {
                        alert_info
                            .first()
                            .map(|info| info.message.clone())
                            .unwrap_or_default()
                    } else {
                        message.clone()
                    };
                    got.alerts.push(without_ids(&text));
                }
                Event::AgentAlertMessage { message, .. } => {
                    got.alerts.push(without_ids(message));
                }
                Event::ParcelProperties(parcel) => got.pushes.push(parcel.sequence_id),
                Event::ParcelOverlay(overlay)
                    if overlay.region_handle == root || overlay.region_handle.0 == 0 =>
                {
                    got.overlay = true;
                }
                _ => {}
            }
            None::<()>
        })
        .await;
    match outcome {
        Ok(()) | Err(TestFailure::Timeout(_)) => Ok(got),
        Err(other) => Err(other),
    }
}

/// Records what `got` holds under the leg's name.
fn record(metrics: &mut Metrics, leg: &str, got: &Got) {
    let or_none = |parts: Vec<String>| {
        if parts.is_empty() {
            "none".to_owned()
        } else {
            parts.join(" | ")
        }
    };
    metrics.set(&format!("{leg}_alerts"), or_none(got.alerts.clone()));
    let mut pushes = got.pushes.clone();
    pushes.dedup();
    metrics.set(
        &format!("{leg}_pushes"),
        or_none(pushes.iter().map(ToString::to_string).collect()),
    );
    metrics.set(&format!("{leg}_overlay"), got.overlay);
}
