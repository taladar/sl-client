//! What the simulator sends its client unasked, on a timer.
//!
//! Both live grids push a region's statistics, its clock, its coarse avatar
//! locations and its wind down a circuit for as long as it is open, each at
//! its own interval. Those feeds — what each one says and when it is next
//! due — were four of [`SimSession`](super::SimSession)'s fields, beside the
//! link's own timers; they are [`PeriodicFeeds`] now.
//!
//! What the type owns is the cadence: which messages are due at an instant
//! and when each is due next ([`PeriodicFeeds::take_due_telemetry`],
//! [`PeriodicFeeds::take_due_wind`], [`PeriodicFeeds::next_deadline`]), how a
//! promotion to root or a demotion to child re-arms them, and the coarse list
//! itself ([`PeriodicFeeds::coarse_locations`]). Putting the messages on the
//! wire is I/O and stays on the session.

use super::{CoarseRounding, RegionTelemetry, TELEMETRY_FIRST_DELAY, WindFeed, coarse_location};
use crate::link::{deadline, merge_deadline};
use crate::types::{CoarseLocation, RegionStats, SimulatorTime};
use sl_types::key::AgentKey;
use sl_types::map::RegionCoordinates;
use sl_wire::RegionFlags;
use std::time::Instant;

/// A [`RegionTelemetry`] in force: when it was set, and when each of its
/// messages is next due (`None` while the agent is not a root agent).
#[derive(Debug)]
struct ArmedTelemetry {
    /// What is sent.
    telemetry: RegionTelemetry,
    /// When it was set: the instant its clock counts from.
    since: Instant,
    /// When the next `SimStats` is due.
    stats_due: Option<Instant>,
    /// When the next `SimulatorViewerTimeMessage` is due.
    time_due: Option<Instant>,
    /// When the next `CoarseLocationUpdate` is due.
    coarse_due: Option<Instant>,
}

/// The telemetry messages due at one instant
/// ([`PeriodicFeeds::take_due_telemetry`]).
#[derive(Debug, Default)]
pub(super) struct DueTelemetry {
    /// The statistics to send in a `SimStats`, if one is due.
    pub(super) stats: Option<RegionStats>,
    /// The region's clock to send in a `SimulatorViewerTimeMessage`, already
    /// advanced by the time passed since the telemetry was set, if one is due.
    pub(super) time: Option<SimulatorTime>,
    /// How to cut positions down for the `CoarseLocationUpdate`, if one is
    /// due.
    pub(super) coarse: Option<CoarseRounding>,
}

/// The coarse location list one `CoarseLocationUpdate` carries
/// ([`PeriodicFeeds::coarse_locations`]).
#[derive(Debug, PartialEq, Eq)]
pub(super) struct CoarseList {
    /// Every entry, in the order the message lists them.
    pub(super) locations: Vec<CoarseLocation>,
    /// The index of the agent's own entry (`You`).
    pub(super) you: Option<usize>,
    /// The index of the tracked avatar's entry (`Prey`).
    pub(super) prey: Option<usize>,
}

/// The region's timed feeds down one circuit.
#[derive(Debug, Default)]
pub(super) struct PeriodicFeeds {
    /// What the root agent is told about the region on a timer, with the
    /// instant it was set and when each message is next due; see
    /// [`SimSession::set_region_telemetry`](super::SimSession::set_region_telemetry).
    telemetry: Option<Box<ArmedTelemetry>>,
    /// The wind this simulator goes on sending, and when the next message is
    /// due ([`SimSession::set_wind_feed`](super::SimSession::set_wind_feed)).
    wind: Option<(WindFeed, Instant)>,
    /// The other avatars the periodic `CoarseLocationUpdate` lists
    /// ([`SimSession::set_coarse_others`](super::SimSession::set_coarse_others)).
    pub(super) coarse_others: Vec<CoarseLocation>,
    /// The avatar the agent tracks and where it stands, which the periodic
    /// `CoarseLocationUpdate` lists and points its `Prey` at
    /// ([`SimSession::set_coarse_prey`](super::SimSession::set_coarse_prey)).
    pub(super) coarse_prey: Option<(AgentKey, RegionCoordinates)>,
}

impl PeriodicFeeds {
    /// Puts `telemetry` in force from `now`, or stops it. For a root agent
    /// the first of each message goes out [`TELEMETRY_FIRST_DELAY`] in; down
    /// a child circuit nothing is due until the agent arrives.
    pub(super) fn arm_telemetry(
        &mut self,
        telemetry: Option<RegionTelemetry>,
        root: bool,
        now: Instant,
    ) {
        self.telemetry = telemetry.map(|telemetry| {
            let first = root.then(|| deadline(now, TELEMETRY_FIRST_DELAY));
            Box::new(ArmedTelemetry {
                stats_due: first.filter(|_| telemetry.stats_interval.is_some()),
                telemetry,
                since: now,
                time_due: first,
                coarse_due: first,
            })
        });
    }

    /// Stops the telemetry — what a closed circuit does.
    pub(super) fn stop_telemetry(&mut self) {
        self.telemetry = None;
    }

    /// The telemetry in force, if any.
    pub(super) fn telemetry(&self) -> Option<&RegionTelemetry> {
        self.telemetry.as_ref().map(|armed| &armed.telemetry)
    }

    /// Re-arms every telemetry message for an agent that has just arrived:
    /// the first of each [`TELEMETRY_FIRST_DELAY`] from `now`.
    pub(super) fn arm_for_arrival(&mut self, now: Instant) {
        if let Some(armed) = self.telemetry.as_mut() {
            let first = Some(deadline(now, TELEMETRY_FIRST_DELAY));
            armed.stats_due = first.filter(|_| armed.telemetry.stats_interval.is_some());
            armed.time_due = first;
            armed.coarse_due = first;
        }
    }

    /// Stops the statistics and the clock for an agent that has left for a
    /// neighbour: a child circuit carries neither. The coarse feed goes on.
    pub(super) fn disarm_for_child(&mut self) {
        if let Some(armed) = self.telemetry.as_mut() {
            armed.stats_due = None;
            armed.time_due = None;
        }
    }

    /// Starts the coarse feed down a child circuit, the first one
    /// [`TELEMETRY_FIRST_DELAY`] from `now` — unless the telemetry has no
    /// coarse feed or is already sending it.
    pub(super) fn start_child_coarse(&mut self, now: Instant) {
        if let Some(armed) = self.telemetry.as_mut()
            && armed.telemetry.coarse_interval.is_some()
            && armed.coarse_due.is_none()
        {
            armed.coarse_due = Some(deadline(now, TELEMETRY_FIRST_DELAY));
        }
    }

    /// Restates the region flags the periodic `SimStats` carries: the legacy
    /// field takes the low half, the extended block the whole where the
    /// telemetry sends one. Without telemetry there is nothing to restate.
    pub(super) fn set_region_stats_flags(&mut self, flags: RegionFlags) {
        if let Some(armed) = self.telemetry.as_mut() {
            let stats = &mut armed.telemetry.stats;
            stats.region_flags = RegionFlags::from_legacy(flags.legacy_bits());
            if stats.region_flags_extended.is_some() {
                stats.region_flags_extended = Some(flags);
            }
        }
    }

    /// How positions are cut down to a coarse entry: the telemetry's, or the
    /// default where none is set.
    pub(super) fn coarse_rounding(&self) -> CoarseRounding {
        self.telemetry()
            .map_or_else(CoarseRounding::default, |telemetry| {
                telemetry.coarse_rounding
            })
    }

    /// Which telemetry messages are due at `now`, re-arming each one that is
    /// for its next interval.
    pub(super) fn take_due_telemetry(&mut self, now: Instant) -> DueTelemetry {
        let mut due = DueTelemetry::default();
        let Some(armed) = self.telemetry.as_mut() else {
            return due;
        };
        if let Some(interval) = armed.telemetry.stats_interval
            && armed.stats_due.is_some_and(|at| now >= at)
        {
            armed.stats_due = Some(deadline(now, interval));
            due.stats = Some(armed.telemetry.stats.clone());
        }
        if armed.time_due.is_some_and(|at| now >= at) {
            armed.time_due = Some(deadline(now, armed.telemetry.time_interval));
            let elapsed = now.saturating_duration_since(armed.since);
            let mut time = armed.telemetry.time.clone();
            time.usec_since_start = time
                .usec_since_start
                .saturating_add(u64::try_from(elapsed.as_micros()).unwrap_or(u64::MAX));
            due.time = Some(time);
        }
        if let Some(interval) = armed.telemetry.coarse_interval
            && armed.coarse_due.is_some_and(|at| now >= at)
        {
            armed.coarse_due = Some(deadline(now, interval));
            due.coarse = Some(armed.telemetry.coarse_rounding);
        }
        due
    }

    /// The list a `CoarseLocationUpdate` carries: the other avatars, then the
    /// tracked one where they do not already list it, then the agent itself
    /// where `own` says it stands here (a child circuit's agent does not).
    pub(super) fn coarse_locations(
        &self,
        rounding: CoarseRounding,
        own: Option<(AgentKey, &RegionCoordinates)>,
    ) -> CoarseList {
        let mut locations = self.coarse_others.clone();
        let prey = self.coarse_prey.as_ref().map(|(prey, position)| {
            locations
                .iter()
                .position(|location| location.agent_id == *prey)
                .unwrap_or_else(|| {
                    locations.push(coarse_location(*prey, position, rounding));
                    locations.len().saturating_sub(1)
                })
        });
        let mut you = None;
        if let Some((agent_id, position)) = own {
            locations.push(coarse_location(agent_id, position, rounding));
            you = locations.len().checked_sub(1);
        }
        CoarseList {
            locations,
            you,
            prey,
        }
    }

    /// Sets the wind feed, the first message due one interval from `now`, or
    /// stops it.
    pub(super) fn set_wind(&mut self, feed: Option<WindFeed>, now: Instant) {
        self.wind = feed.map(|feed| {
            let due = deadline(now, feed.interval);
            (feed, due)
        });
    }

    /// Takes the wind feed out if it is due at `now`; hand it back with
    /// [`resume_wind`](Self::resume_wind) once it is sent.
    pub(super) fn take_due_wind(&mut self, now: Instant) -> Option<WindFeed> {
        if self.wind.as_ref().is_some_and(|(_feed, due)| now >= *due) {
            self.wind.take().map(|(feed, _due)| feed)
        } else {
            None
        }
    }

    /// Hands back a feed [`take_due_wind`](Self::take_due_wind) took, its
    /// next message due one interval from `now`.
    pub(super) fn resume_wind(&mut self, feed: WindFeed, now: Instant) {
        let due = deadline(now, feed.interval);
        self.wind = Some((feed, due));
    }

    /// The earliest instant any feed is next due.
    pub(super) fn next_deadline(&self) -> Option<Instant> {
        let mut earliest = self.wind.as_ref().map(|(_feed, due)| *due);
        if let Some(armed) = self.telemetry.as_ref() {
            merge_deadline(&mut earliest, armed.stats_due);
            merge_deadline(&mut earliest, armed.time_due);
            if armed.telemetry.coarse_interval.is_some() {
                merge_deadline(&mut earliest, armed.coarse_due);
            }
        }
        earliest
    }
}

#[cfg(test)]
mod tests {
    use super::{CoarseList, PeriodicFeeds};
    use crate::sim_session::{CoarseRounding, RegionTelemetry, coarse_location};
    use crate::types::{CoarseLocation, RegionStats, SimulatorTime};
    use pretty_assertions::assert_eq;
    use sl_types::key::AgentKey;
    use sl_types::map::RegionCoordinates;
    use std::time::{Duration, Instant};

    /// A telemetry block with a stats interval of `stats` seconds and a
    /// coarse feed every five.
    fn telemetry(stats: Option<u64>) -> RegionTelemetry {
        RegionTelemetry {
            stats_interval: stats.map(Duration::from_secs),
            stats: RegionStats {
                grid_coordinates: crate::GridCoordinates::new(1000, 1000),
                region_flags: sl_wire::RegionFlags::from_bits(0),
                object_capacity: 15_000,
                region_flags_extended: None,
                stats: Vec::new(),
            },
            time_interval: Duration::from_secs(10),
            time: SimulatorTime {
                usec_since_start: 0,
                sec_per_day: 14_400,
                sec_per_year: 14_400 * 11,
                sun_direction: zero(),
                sun_phase: 0.0,
                sun_ang_velocity: zero(),
            },
            coarse_interval: Some(Duration::from_secs(5)),
            coarse_rounding: CoarseRounding::Down,
        }
    }

    /// The zero vector.
    const fn zero() -> sl_types::lsl::Vector {
        sl_types::lsl::Vector {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        }
    }

    /// An agent key from a small number.
    fn agent(n: u128) -> AgentKey {
        AgentKey::from(uuid::Uuid::from_u128(n))
    }

    #[test]
    fn a_child_circuit_is_due_nothing_until_the_agent_arrives() {
        let now = Instant::now();
        let mut feeds = PeriodicFeeds::default();
        feeds.arm_telemetry(Some(telemetry(Some(2))), false, now);
        assert_eq!(feeds.next_deadline(), None);
        feeds.arm_for_arrival(now);
        assert_eq!(feeds.next_deadline(), Some(now + Duration::from_secs(1)));
    }

    #[test]
    fn due_telemetry_rearms_each_message_on_its_own_interval() -> Result<(), &'static str> {
        let now = Instant::now();
        let mut feeds = PeriodicFeeds::default();
        feeds.arm_telemetry(Some(telemetry(Some(2))), true, now);
        let first = now + Duration::from_secs(1);
        assert!(feeds.take_due_telemetry(now).stats.is_none());
        let due = feeds.take_due_telemetry(first);
        assert!(due.stats.is_some());
        assert_eq!(due.coarse, Some(CoarseRounding::Down));
        let time = due.time.ok_or("the clock is due with the rest")?;
        assert_eq!(time.usec_since_start, 1_000_000);
        // Stats every 2 s, coarse every 5 s, time every 10 s.
        assert_eq!(feeds.next_deadline(), Some(first + Duration::from_secs(2)));
        let due = feeds.take_due_telemetry(first + Duration::from_secs(2));
        assert!(due.stats.is_some());
        assert!(due.time.is_none());
        assert!(due.coarse.is_none());
        Ok(())
    }

    #[test]
    fn without_a_stats_interval_no_stats_are_ever_due() {
        let now = Instant::now();
        let mut feeds = PeriodicFeeds::default();
        feeds.arm_telemetry(Some(telemetry(None)), true, now);
        let due = feeds.take_due_telemetry(now + Duration::from_secs(1));
        assert!(due.stats.is_none());
        assert!(due.time.is_some());
    }

    #[test]
    fn a_child_keeps_its_coarse_feed_but_loses_stats_and_clock() {
        let now = Instant::now();
        let mut feeds = PeriodicFeeds::default();
        feeds.arm_telemetry(Some(telemetry(Some(2))), true, now);
        feeds.disarm_for_child();
        let due = feeds.take_due_telemetry(now + Duration::from_secs(1));
        assert!(due.stats.is_none());
        assert!(due.time.is_none());
        assert_eq!(due.coarse, Some(CoarseRounding::Down));
    }

    #[test]
    fn the_child_coarse_feed_starts_once_and_only_with_a_coarse_interval() {
        let now = Instant::now();
        let mut feeds = PeriodicFeeds::default();
        feeds.arm_telemetry(Some(telemetry(Some(2))), false, now);
        feeds.start_child_coarse(now);
        let first = now + Duration::from_secs(1);
        assert_eq!(feeds.next_deadline(), Some(first));
        feeds.start_child_coarse(now + Duration::from_secs(3));
        assert_eq!(feeds.next_deadline(), Some(first));
        let mut silent = PeriodicFeeds::default();
        let mut no_coarse = telemetry(Some(2));
        no_coarse.coarse_interval = None;
        silent.arm_telemetry(Some(no_coarse), false, now);
        silent.start_child_coarse(now);
        assert_eq!(silent.next_deadline(), None);
    }

    #[test]
    fn the_coarse_list_names_the_prey_once_and_the_agent_last() {
        let mut feeds = PeriodicFeeds::default();
        let here = RegionCoordinates::new(10.4, 20.6, 30.0);
        let other = coarse_location(agent(1), &here, CoarseRounding::Nearest);
        feeds.coarse_others = vec![other];
        // A prey the others already list is pointed at, not added again.
        feeds.coarse_prey = Some((agent(1), RegionCoordinates::new(0.0, 0.0, 0.0)));
        let own = RegionCoordinates::new(128.0, 128.0, 25.0);
        let list = feeds.coarse_locations(CoarseRounding::Nearest, Some((agent(9), &own)));
        assert_eq!(
            list,
            CoarseList {
                locations: vec![
                    other,
                    coarse_location(agent(9), &own, CoarseRounding::Nearest),
                ],
                you: Some(1),
                prey: Some(0),
            }
        );
        // A prey nobody lists is added after the others; a child agent has
        // no entry and `You` points at nobody.
        feeds.coarse_prey = Some((agent(2), here));
        let list = feeds.coarse_locations(CoarseRounding::Down, None);
        assert_eq!(list.you, None);
        assert_eq!(list.prey, Some(1));
        assert_eq!(
            list.locations.get(1),
            Some(&CoarseLocation {
                agent_id: agent(2),
                x: 10,
                y: 20,
                z: 28,
            })
        );
    }

    #[test]
    fn the_wind_is_due_on_its_interval_and_not_before() -> Result<(), &'static str> {
        let now = Instant::now();
        let mut feeds = PeriodicFeeds::default();
        feeds.set_wind(
            Some(crate::sim_session::WindFeed {
                interval: Duration::from_secs(3),
                patches: Vec::new(),
                encoding: crate::LayerEncoding::REFERENCE,
                reliability: crate::Reliability::Unreliable,
            }),
            now,
        );
        assert!(feeds.take_due_wind(now).is_none());
        let at = now + Duration::from_secs(3);
        assert_eq!(feeds.next_deadline(), Some(at));
        let feed = feeds.take_due_wind(at).ok_or("the wind is due")?;
        assert_eq!(feeds.next_deadline(), None);
        feeds.resume_wind(feed, at);
        assert_eq!(feeds.next_deadline(), Some(at + Duration::from_secs(3)));
        Ok(())
    }
}
