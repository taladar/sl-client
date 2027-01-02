//! Push at the border of a region rated above the agent's maturity preference
//! and hold the grid to whether, and how, it keeps the agent out.

use std::time::Duration;

use sl_client_tokio::{Maturity, RegionCoordinates, RegionHandle, Vector};

use super::teleport_access_refused::{set_preference, stored_preference};
use crate::context::{TestContext, TestFailure};
use crate::crossing::{Edge, Steer, Walk, slot_offset, tally, walk_over_border, watch_neighbours};
use crate::grid::Grid;
use crate::measured::Measured;
use crate::registry::{GridTest, TestFuture};
use crate::support::{REGION_TIMEOUT, check, check_eq};
use crate::teleport_trace::region_named;

/// Where each answer below is written down.
const SOURCE: &str = "book/src/gridspec/teleport.md (region-entry-refused, 2027-01-02)";

/// Where the avatar logs in on aditi: sixteen metres from the eastern border
/// of the one region of the Blake Sea there that is rated General. Every
/// region around it is rated Moderate.
const ADITI_START: &str = "uri:Blake Sea - Binnacle&240&128&30";

/// The region on aditi behind that border.
const ADITI_RATED_REGION: &str = "Blake Sea - Beagle";

/// The same spot of the fake grid's region bordering a rated one.
const FAKE_START: &str = "uri:Fake Region East&240&128&26";

/// Where in the rated region the fake grid's scripted crossing lands the
/// agent, where it is let in.
const FAKE_ARRIVAL: (f32, f32, f32) = (8.0, 128.0, 26.0);

/// How pushing at the border of a region rated above the preference ends.
const OUTCOME: Measured<&str> = Measured {
    second_life: "kept out",
    opensim: "let in",
    source: SOURCE,
};

/// The alert key Second Life refuses with.
const REFUSAL_ALERT: &str = "RegionEntryAccessBlocked";

/// The alert's parameter naming the refusing region's rating.
const REFUSAL_PARAMETER: &str = "_region_access";

/// How long to watch an arrival for its neighbour announcements, and the gap
/// without a new one that ends the watch.
const NEIGHBOUR_WATCH: (Duration, Duration) = (Duration::from_secs(30), Duration::from_secs(6));

/// How long the avatar flies at the border on a live grid: long enough to hear
/// a refusal twice, ten seconds apart.
const PUSH: Duration = Duration::from_secs(30);

/// How long the fake grid, which refuses at once, is listened to.
const FAKE_PUSH: Duration = Duration::from_secs(3);

/// How long to watch after an arrival, where there is one.
const SETTLE: Duration = Duration::from_secs(3);

/// Lowers the agent's maturity preference to General and pushes at the border
/// of a region rated above it.
///
/// **Second Life** holds the avatar at the border. The region it is in sends
/// an `AlertMessage` with the paragraph a refused teleport gives as its
/// reason, keyed `RegionEntryAccessBlocked`, the parameters naming the rating
/// (`_region_access`), and repeats it every ten seconds while the avatar goes
/// on pushing. No crossing starts and no teleport event is sent. **OpenSim**
/// does not consult the preference, and the agent crosses.
///
/// The case restores the preference the grid had stored. It runs on aditi and
/// both fake flavours; the local OpenSim has no region rated above General, and
/// its source has no such check to measure.
#[derive(Debug)]
pub struct RegionEntryRefused;

impl GridTest for RegionEntryRefused {
    fn name(&self) -> &'static str {
        "region-entry-refused"
    }

    fn description(&self) -> &'static str {
        "Push at the border of a region rated above the maturity preference; hold the grid to its answer"
    }

    fn grids(&self) -> &'static [Grid] {
        &[Grid::Aditi, Grid::FakeSl, Grid::FakeOpensim]
    }

    fn start_location(&self, grid: Grid) -> &'static str {
        match grid {
            Grid::Aditi => ADITI_START,
            Grid::FakeSl | Grid::FakeOpensim => FAKE_START,
            Grid::Opensim => "last",
        }
    }

    fn run<'a>(&'a self, ctx: &'a mut TestContext) -> TestFuture<'a> {
        Box::pin(async move {
            let grid = ctx.grid();
            let control = ctx.fake().cloned();
            let rated_region = if grid.is_fake() {
                crate::fake::RATED_REGION
            } else {
                ADITI_RATED_REGION
            };
            let session = ctx.primary();
            session.wait_for_region(REGION_TIMEOUT).await?;
            let agent = session.require_agent_id()?;
            let home = session.require_region_handle()?;

            let target = region_named(session, rated_region).await?;
            let rated = RegionHandle::from(target.grid_coordinates);
            check(
                matches!(target.maturity, Maturity::Mature | Maturity::Adult),
                &format!(
                    "{rated_region} is rated {:?}, so it is not above a General preference",
                    target.maturity
                ),
            )?;
            check_eq(
                "where the rated region lies",
                &slot_offset(home, rated),
                &(1, 0),
            )?;
            let found = watch_neighbours(session, NEIGHBOUR_WATCH.0, NEIGHBOUR_WATCH.1).await?;
            check(
                found
                    .neighbours
                    .iter()
                    .any(|neighbour| neighbour.info.region_handle == rated),
                "the rated region was never announced as a neighbour",
            )?;

            let before = stored_preference(session).await?;
            let lowered = set_preference(session, "PG").await?;
            check_eq("lowered_preference", &lowered.as_deref(), &Some("PG"))?;

            let walk = Walk {
                steer: control.is_none().then_some(Steer {
                    edge: Edge::East,
                    fly: true,
                }),
                budget: if control.is_some() { FAKE_PUSH } else { PUSH },
                carry_on: Duration::ZERO,
                settle: SETTLE,
            };
            let trace = match &control {
                // The fake grid simulates no movement: it is asked for the
                // crossing, while the client listens.
                Some(control) => {
                    let crossing = control.grid().cross_agent(
                        control.agent(),
                        rated_region,
                        RegionCoordinates::new(FAKE_ARRIVAL.0, FAKE_ARRIVAL.1, FAKE_ARRIVAL.2),
                        Vector {
                            x: 0.0,
                            y: 0.0,
                            z: 0.0,
                        },
                    );
                    let (crossed, trace) = tokio::join!(
                        crossing,
                        walk_over_border(session, agent, found.own.as_ref(), walk)
                    );
                    match crossed {
                        Ok(_) | Err(sl_fake_grid::Error::EntryRefused { .. }) => trace,
                        Err(error) => Err(TestFailure::Assertion(format!(
                            "the grid could not hand the agent over: {error}"
                        ))),
                    }
                }
                None => walk_over_border(session, agent, found.own.as_ref(), walk).await,
            };

            // Put the preference back whatever happened, on whichever region
            // the agent is in now — or at Moderate, the stored default, where
            // the grid stated none.
            let restore_to = before.as_deref().unwrap_or("M");
            let _restored = set_preference(session, restore_to).await?;
            let trace = trace?;
            let now_in = session.region_handle();

            let metrics = ctx.metrics();
            trace.record("", home, metrics);
            metrics.set("region_rating", format!("{:?}", target.maturity));
            metrics.set(
                "preference_before",
                before.unwrap_or_else(|| "none".to_owned()),
            );
            metrics.set("alerts", tally(trace.alerts.len()));
            metrics.set(
                "alert_gaps_secs",
                trace
                    .alerts
                    .iter()
                    .zip(trace.alerts.iter().skip(1))
                    .map(|((earlier, _), (later, _))| format!("{:.1}", later - earlier))
                    .collect::<Vec<_>>()
                    .join(" "),
            );

            let outcome = if trace.arrival.is_some() {
                "let in"
            } else {
                "kept out"
            };
            OUTCOME.check(
                "how a border of a region above the maturity preference answers",
                grid,
                &outcome,
            )?;
            check(
                trace.teleport.is_none(),
                &format!("pushing at the border raised {:?}", trace.teleport),
            )?;
            if trace.arrival.is_some() {
                // The grid without the check: the agent is in the rated region.
                return check_eq("the region crossed into", &now_in, &Some(rated));
            }
            check_eq("the region the agent is kept in", &now_in, &Some(home))?;
            let (_at, alert) = trace.alerts.first().ok_or_else(|| {
                TestFailure::Assertion("the agent was kept out without a word".to_owned())
            })?;
            check_eq("refusal_alert", &alert.message.as_str(), &REFUSAL_ALERT)?;
            check_eq(
                "refusal_parameters",
                &alert.parameters(),
                &vec![(
                    REFUSAL_PARAMETER.to_owned(),
                    target.maturity.to_sim_access().to_string(),
                )],
            )
        })
    }
}
