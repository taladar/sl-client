//! What a region's scripts changed of it beyond its prims and parcels
//! (`server-lsl-lib-ossl-land-writers`): the ground once a script, a
//! terraform brush (`crate::terraform`) or a RAW upload moved it, the baked
//! heightmap a revert returns to, the patches its avatars are still to be
//! told of, the wind models'
//! parameters, the environments set since the region started, and a restart
//! being counted down.
//!
//! Held in the region's world ([`crate::world::SceneFixtures::edits`]), so
//! every reader of the ground — a session streaming it, the avatar controller,
//! physics, a script — sees the same heights.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use sl_lsl_runtime::vm::land::WindParamError;
use sl_proto::{AgentKey, EnvironmentSettings};

use crate::estate::Notice;
use crate::terrain::{Heightmap, LiveGround, PATCH_CELLS, TerrainFixture};
use crate::udp_assets::{TERRAIN_RAW_CHANNELS, TERRAIN_RAW_SIDE};

/// The region's changes a script made, beside its prims and parcels.
#[derive(Debug, Clone, Default)]
pub(crate) struct RegionEdits {
    /// The ground since a script first moved it; the fixture's until then.
    /// Shared so a session's stream reads it without copying the region.
    pub(crate) ground: Option<Arc<Heightmap>>,
    /// The baked heightmap: what a revert returns the ground to and the
    /// terraform limits count from (`crate::terraform`). The fixture's
    /// ground until the first bake or RAW load.
    pub(crate) baked: Option<Arc<Heightmap>>,
    /// The patches moved since the region last told its avatars, by patch
    /// column and row.
    pub(crate) moved: BTreeSet<(u32, u32)>,
    /// Whether every patch is to be sent again (`osTerrainFlush`).
    pub(crate) flush: bool,
    /// The wind models' parameters.
    pub(crate) wind: WindModels,
    /// The environments set since the region started.
    pub(crate) environments: EnvironmentEdits,
    /// The restart being counted down, by an estate manager or a script
    /// ([`Countdown`]); the region's tick sends its notices and restarts the
    /// region when it runs out.
    pub(crate) restart: Option<Countdown>,
    /// How many restarts of `-1` seconds the region has been asked for: OpenSim
    /// puts a restart off by an hour three times in a region's life at most
    /// ([`crate::imitates::RestartRecall::DelaysAnHour`]).
    pub(crate) restart_delays: u8,
}

/// What a restart is announced with when it comes: OpenSim's `Scene.Close`
/// kicks every root agent of the region with this before it goes down
/// (`estate`, 2026-10-17). Second Life's is unmeasured and taken to be the
/// same.
pub(crate) const GOING_DOWN: &str = "The simulator is going down.";

/// A restart being counted down: when the region goes down, and the notices
/// due on the way (OpenSim's `RestartModule`).
#[derive(Debug, Clone)]
pub(crate) struct Countdown {
    /// When the region goes down, on the grid's clock.
    pub(crate) at: Instant,
    /// Every notice of the countdown, the earliest first: how long before
    /// the restart it is due, and what it says. Kept whole, sent or not, as
    /// a restart put off sends them all again.
    pub(crate) notices: Vec<(Duration, Notice)>,
    /// How many of [`notices`](Self::notices) have gone out.
    pub(crate) sent: usize,
}

/// What one look at a region's countdown found due.
#[derive(Debug, Default)]
pub(crate) struct CountdownStep {
    /// The notices that came due, in order.
    pub(crate) notices: Vec<Notice>,
    /// Whether the region goes down now.
    pub(crate) restart: bool,
}

impl Countdown {
    /// A countdown with a notice due at each of `schedule`'s points (seconds
    /// before the restart), the restart as far from `now` as the earliest of
    /// them, and that first notice — due now — taken as sent; with that
    /// notice. [`None`] for an empty schedule.
    pub(crate) fn start(schedule: Vec<(u32, Notice)>, now: Instant) -> Option<(Self, Notice)> {
        let mut notices: Vec<(Duration, Notice)> = schedule
            .into_iter()
            .map(|(seconds, notice)| (Duration::from_secs(u64::from(seconds)), notice))
            .collect();
        // Earliest first: the most seconds ahead, as `ScheduleRestart` sorts
        // them.
        notices.sort_by(|(left, _), (right, _)| right.cmp(left));
        let (ahead, first) = notices.first().cloned()?;
        let at = now.checked_add(ahead)?;
        Some((
            Self {
                at,
                notices,
                sent: 1,
            },
            first,
        ))
    }

    /// The countdown put off to `delay` from `now`, its notices due again
    /// from the first, none sent now (OpenSim's `DelayRestart`).
    pub(crate) fn put_off(&mut self, delay: Duration, now: Instant) {
        if let Some(at) = now.checked_add(delay) {
            self.at = at;
            self.sent = 0;
        }
    }

    /// What has come due by `now`: each notice whose time has come, and
    /// whether the restart has.
    pub(crate) fn step(&mut self, now: Instant) -> CountdownStep {
        let mut step = CountdownStep::default();
        while let Some((ahead, notice)) = self.notices.get(self.sent) {
            let due = self.at.checked_sub(*ahead).unwrap_or(self.at);
            if now < due {
                break;
            }
            step.notices.push(notice.clone());
            self.sent = self.sent.saturating_add(1);
        }
        step.restart = now >= self.at;
        step
    }
}

impl RegionEdits {
    /// The ground as it stands over `fixture`.
    #[must_use]
    pub(crate) fn ground<'ground>(
        &'ground self,
        fixture: &'ground TerrainFixture,
    ) -> LiveGround<'ground> {
        fixture.live(self.ground.as_deref())
    }

    /// Keeps `settings` as the environment of the parcel `parcel_id`, or of
    /// the region for `-1`; `None` for one dropped.
    pub(crate) fn keep_environment(
        &mut self,
        parcel_id: i32,
        settings: Option<EnvironmentSettings>,
    ) {
        if parcel_id == -1 {
            self.environments.region =
                Some(settings.map_or(EditedEnvironment::Dropped, |settings| {
                    EditedEnvironment::Set(Box::new(settings))
                }));
        } else {
            let _previous = self.environments.parcels.insert(parcel_id, settings);
        }
    }

    /// Serves the environments set since the region started on a session
    /// opening in it, over what its setup installed: `stock` for a region
    /// whose own was dropped, and `agent`'s own where it has one.
    pub(crate) fn serve_environments(
        &self,
        sim: &mut sl_proto::SimSession,
        stock: &EnvironmentSettings,
        agent: AgentKey,
    ) {
        if let Some(region) = &self.environments.region {
            sim.set_environment(region.settings().cloned().unwrap_or_else(|| stock.clone()));
        }
        for (parcel_id, settings) in &self.environments.parcels {
            match settings {
                Some(settings) => sim.set_environment(settings.clone()),
                None => sim.forget_environment(*parcel_id),
            }
        }
        if let Some(own) = self.environments.agents.get(&agent) {
            sim.set_agent_environment(Some(own.clone()));
        }
    }

    /// The patches of the ground moved since the region last told its
    /// avatars — every patch after a flush — stamped with `handle`, now told;
    /// [`None`] when nothing moved.
    pub(crate) fn take_moved(
        &mut self,
        fixture: &TerrainFixture,
        handle: sl_wire::RegionHandle,
    ) -> Option<crate::world::RegionChange> {
        self.take_moved_patches(fixture, handle)
            .map(crate::world::RegionChange::TerrainPatched)
    }

    /// [`take_moved`](Self::take_moved)'s patches themselves.
    pub(crate) fn take_moved_patches(
        &mut self,
        fixture: &TerrainFixture,
        handle: sl_wire::RegionHandle,
    ) -> Option<Vec<sl_proto::TerrainPatch>> {
        if !self.flush && self.moved.is_empty() {
            return None;
        }
        let ground = fixture.live(self.ground.as_deref());
        let patches = if self.flush {
            ground.to_patches(handle)
        } else {
            self.moved
                .iter()
                .map(|(x, y)| ground.patch(handle, *x, *y))
                .collect()
        };
        self.flush = false;
        self.moved.clear();
        Some(patches)
    }

    /// The ground to edit and the baked heightmap beside it, each the
    /// fixture's heights taken over the first time.
    pub(crate) fn heights_and_baked(
        &mut self,
        fixture: &TerrainFixture,
    ) -> (&mut Heightmap, &Heightmap) {
        let ground = Arc::make_mut(
            self.ground
                .get_or_insert_with(|| Arc::new(Heightmap::of(fixture))),
        );
        let baked = self
            .baked
            .get_or_insert_with(|| Arc::new(Heightmap::of(fixture)));
        (ground, baked)
    }

    /// Bakes the ground as it stands: a revert returns to it from now on,
    /// and the terraform limits count from it.
    pub(crate) fn bake(&mut self) {
        self.baked.clone_from(&self.ground);
    }

    /// Loads the RAW heightmap `raw` as the region's ground and bakes it, as
    /// OpenSim's terrain module merges an upload into its channel, noting
    /// every patch a height of which changed as moved: a download of ground
    /// the file can hold exactly, put straight back, moves nothing. Whether
    /// `raw` was a heightmap of the region's size, and so loaded.
    pub(crate) fn load_raw(&mut self, fixture: &TerrainFixture, raw: &[u8]) -> bool {
        let (samples, rest) = raw.as_chunks::<TERRAIN_RAW_CHANNELS>();
        if !rest.is_empty() || samples.len() != TERRAIN_RAW_SIDE.saturating_mul(TERRAIN_RAW_SIDE) {
            return false;
        }
        for (index, sample) in samples.iter().enumerate() {
            let [height_byte, multiplier, ..] = *sample;
            let height = f32::from(height_byte) * f32::from(multiplier) / 128.0;
            let (Ok(x), Ok(y)) = (
                u32::try_from(index % TERRAIN_RAW_SIDE),
                u32::try_from(index / TERRAIN_RAW_SIDE),
            ) else {
                continue;
            };
            self.set_height(fixture, x, y, height);
        }
        self.bake();
        true
    }

    /// Sets the ground at the whole-metre point `(x, y)` to `height`, the
    /// fixture's heights taken over the first time, and notes its patch as
    /// moved when the height changed.
    pub(crate) fn set_height(&mut self, fixture: &TerrainFixture, x: u32, y: u32, height: f32) {
        let ground = self
            .ground
            .get_or_insert_with(|| Arc::new(Heightmap::of(fixture)));
        let (Ok(column), Ok(row)) = (usize::try_from(x), usize::try_from(y)) else {
            return;
        };
        if Arc::make_mut(ground).set(column, row, height) {
            let _new = self.moved.insert((x / PATCH_CELLS, y / PATCH_CELLS));
        }
    }
}

/// The parameters of the two wind models OpenSim ships, both loaded whichever
/// is active, at their stock values — what `osGetWindParam` and
/// `osSetWindParam` read and write. The fake grid's wind is its fixture's,
/// the same everywhere, whatever they say: no wind model is simulated.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WindModels {
    /// `SimpleRandomWind`'s `strength`.
    strength: f32,
    /// `ConfigurableWind`'s `avgStrength`, `avgDirection`, `varStrength`,
    /// `varDirection` and `rateChange`, in that order.
    configurable: [f32; 5],
}

impl Default for WindModels {
    /// OpenSim's stock `[Wind]` values.
    fn default() -> Self {
        Self {
            strength: 1.0,
            configurable: [5.0, 0.0, 5.0, 30.0, 1.0],
        }
    }
}

/// `SimpleRandomWind`, as it names itself.
const SIMPLE_RANDOM_WIND: &str = "SimpleRandomWind";
/// `ConfigurableWind`, as it names itself.
const CONFIGURABLE_WIND: &str = "ConfigurableWind";
/// `ConfigurableWind`'s parameters, in [`WindModels::configurable`]'s order.
const CONFIGURABLE_PARAMS: [&str; 5] = [
    "avgStrength",
    "avgDirection",
    "varStrength",
    "varDirection",
    "rateChange",
];

impl WindModels {
    /// The slot of the model `plugin`'s parameter `param`.
    ///
    /// # Errors
    ///
    /// [`WindParamError`] for a model or a parameter there is none of.
    fn slot(&mut self, plugin: &str, param: &str) -> Result<&mut f32, WindParamError> {
        match plugin {
            SIMPLE_RANDOM_WIND if param == "strength" => Ok(&mut self.strength),
            SIMPLE_RANDOM_WIND => Err(WindParamError::NoParam {
                plugin: SIMPLE_RANDOM_WIND.to_owned(),
            }),
            CONFIGURABLE_WIND => CONFIGURABLE_PARAMS
                .iter()
                .position(|name| *name == param)
                .and_then(|index| self.configurable.get_mut(index))
                .ok_or_else(|| WindParamError::NoParam {
                    plugin: CONFIGURABLE_WIND.to_owned(),
                }),
            _ => Err(WindParamError::NoPlugin),
        }
    }

    /// The model `plugin`'s parameter `param`.
    ///
    /// # Errors
    ///
    /// [`WindParamError`] for a model or a parameter there is none of.
    pub(crate) fn get(&self, plugin: &str, param: &str) -> Result<f32, WindParamError> {
        self.clone().slot(plugin, param).map(|value| *value)
    }

    /// Sets the model `plugin`'s parameter `param`; nothing for a model or a
    /// parameter there is none of, as OpenSim's models ignore one.
    pub(crate) fn set(&mut self, plugin: &str, param: &str, value: f32) {
        if let Ok(slot) = self.slot(plugin, param) {
            *slot = value;
        }
    }
}

/// The environments set in a region since it started, over what its fixture
/// and its sessions' setup installed.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct EnvironmentEdits {
    /// The region's: [`None`] when nobody set it.
    pub(crate) region: Option<EditedEnvironment>,
    /// Each parcel's by region-local id: `None` once dropped.
    pub(crate) parcels: BTreeMap<i32, Option<EnvironmentSettings>>,
    /// Each avatar's own, which overrides every other it would see.
    pub(crate) agents: BTreeMap<AgentKey, EnvironmentSettings>,
}

/// What became of an environment somebody changed.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum EditedEnvironment {
    /// It was set to this.
    Set(Box<EnvironmentSettings>),
    /// It was dropped, so what it overrode shows: for the region, the grid's
    /// default day.
    Dropped,
}

impl EditedEnvironment {
    /// The environment it was set to, or [`None`] once dropped.
    pub(crate) const fn settings(&self) -> Option<&EnvironmentSettings> {
        match self {
            Self::Set(settings) => Some(settings),
            Self::Dropped => None,
        }
    }
}

#[cfg(test)]
mod test {
    use std::time::{Duration, Instant};

    use pretty_assertions::assert_eq;

    use super::Countdown;
    use crate::estate::Notice;

    /// A notice reading `text`.
    fn notice(text: &str) -> Notice {
        Notice::AgentAlert(text.to_owned())
    }

    /// The texts of `notices`.
    fn texts(notices: &[Notice]) -> Vec<String> {
        notices
            .iter()
            .map(|notice| match notice {
                Notice::AgentAlert(text) => text.clone(),
                Notice::Alert { message, .. } => message.clone(),
            })
            .collect()
    }

    /// A countdown sends its first notice at once, each later one when its
    /// time comes, and restarts the region the last one's seconds after it.
    #[test]
    fn a_countdown_sends_each_notice_then_restarts() -> Result<(), &'static str> {
        let now = Instant::now();
        let Some((mut countdown, first)) =
            Countdown::start(vec![(15, notice("15")), (30, notice("30"))], now)
        else {
            return Err("a countdown with notices starts");
        };
        assert_eq!(texts(&[first]), ["30"]);
        let early = countdown.step(now + Duration::from_secs(10));
        assert_eq!((texts(&early.notices).len(), early.restart), (0, false));
        let second = countdown.step(now + Duration::from_secs(15));
        assert_eq!(
            (texts(&second.notices), second.restart),
            (vec!["15".to_owned()], false)
        );
        let end = countdown.step(now + Duration::from_secs(30));
        assert_eq!((end.notices.len(), end.restart), (0, true));
        Ok(())
    }

    /// A countdown put off sends its notices again, from the first, an hour
    /// on.
    #[test]
    fn a_countdown_put_off_starts_its_notices_again() -> Result<(), &'static str> {
        let now = Instant::now();
        let Some((mut countdown, _first)) =
            Countdown::start(vec![(30, notice("30")), (15, notice("15"))], now)
        else {
            return Err("a countdown with notices starts");
        };
        countdown.put_off(Duration::from_secs(3600), now + Duration::from_secs(5));
        let before = countdown.step(now + Duration::from_secs(60));
        assert_eq!((before.notices.len(), before.restart), (0, false));
        let again = countdown.step(now + Duration::from_secs(3575));
        assert_eq!(texts(&again.notices), ["30"]);
        Ok(())
    }

    /// An empty schedule is no countdown.
    #[test]
    fn an_empty_schedule_starts_nothing() {
        assert!(Countdown::start(Vec::new(), Instant::now()).is_none());
    }
}
