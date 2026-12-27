//! The overrider itself: the playing half of the reference's `AOEngine`.
//!
//! The engine is told each default motion the grid starts or stops on the own
//! avatar ([`AoEngine::override_motion`], the reference's `override`, which
//! `LLVOAvatar::startMotion` / `stopMotion` call) and answers with the
//! animation that replaces it; along the way it starts and stops the rest of
//! the step, the state's tracks, the `Always` state and the sit cover-up pose.
//! Everything it wants sent is queued as an [`AoAction`] for the runtime to
//! turn into `AgentAnimation` requests. Time is passed in, so the cycling
//! timers run from [`AoEngine::tick`].

use std::collections::BTreeSet;

use sl_client_bevy::Uuid;

use crate::set::{
    ANIM_FEMALE_RUN_NEW, ANIM_FEMALE_WALK, ANIM_FEMALE_WALK_NEW, ANIM_LAND, ANIM_MEDIUM_LAND,
    ANIM_PRE_JUMP, ANIM_RUN, ANIM_RUN_NEW, ANIM_SIT, ANIM_SIT_FEMALE, ANIM_SIT_GENERIC,
    ANIM_SIT_GROUND, ANIM_SIT_GROUND_CONSTRAINED, ANIM_STAND, ANIM_STAND_1, ANIM_STAND_2,
    ANIM_STAND_3, ANIM_STAND_4, ANIM_STANDUP, ANIM_TURNLEFT, ANIM_TURNRIGHT, ANIM_TYPE, ANIM_WALK,
    ANIM_WALK_NEW, AoSet, AoState, StateData,
};

/// The sit cancel check's interval (`AOSitCancelTimer`'s `0.1f`).
const SIT_CANCEL_INTERVAL: f64 = 0.1;

/// How many sit cancel checks follow an overridden sit (`mTickCount == 10`).
const SIT_CANCEL_TICKS: u32 = 10;

/// The states whose leftovers an override cleans up (`cleanupStates`).
const CLEANUP_STATES: [AoState; 20] = [
    AoState::Standing,
    AoState::Walking,
    AoState::Running,
    AoState::Sitting,
    AoState::SittingOnGround,
    AoState::Crouching,
    AoState::CrouchWalking,
    AoState::Falling,
    AoState::FlyingDown,
    AoState::FlyingUp,
    AoState::Flying,
    AoState::FlyingSlow,
    AoState::Hovering,
    AoState::Jumping,
    AoState::TurningRight,
    AoState::TurningLeft,
    AoState::Floating,
    AoState::SwimmingForward,
    AoState::SwimmingUp,
    AoState::SwimmingDown,
];

/// The default motions every one of which the overrider replaces in full
/// rather than alongside: the "transient animations" the viewer still needs
/// to see to know the agent's state.
const TRANSIENT_MOTIONS: [Uuid; 6] = [
    ANIM_SIT_GROUND,
    ANIM_SIT_GROUND_CONSTRAINED,
    ANIM_PRE_JUMP,
    ANIM_STANDUP,
    ANIM_LAND,
    ANIM_MEDIUM_LAND,
];

/// Whether `motion` is one the overrider plays beside rather than instead
/// of.
fn is_transient(motion: Uuid) -> bool {
    TRANSIENT_MOTIONS.contains(&motion)
}

/// What the engine wants sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AoAction {
    /// Ask the grid to start an animation on the agent.
    Start(Uuid),
    /// Ask the grid to stop one.
    Stop(Uuid),
}

/// Which way a manual cycle goes (`eCycleMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CycleMode {
    /// The timer's cycle: the next or a random step, as the state says.
    Any,
    /// The next step.
    Next,
    /// The previous step.
    Previous,
}

/// What the engine reads of the avatar's situation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AoContext {
    /// Whether the agent sits on an object (its root is not itself).
    pub sitting_on_object: bool,
    /// Whether the seat plays an animation of its own on the agent: an
    /// animation sourced to an object, not an attachment, whose root is the
    /// seat.
    pub seat_animates: bool,
}

/// A timer that fires every `period` seconds until stopped
/// (`LLEventTimer`).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Periodic {
    /// Its period.
    period: f64,
    /// When it fires next.
    next: f64,
}

impl Periodic {
    /// A timer started `now`.
    const fn started(period: f64, now: f64) -> Self {
        Self {
            period,
            next: now + period,
        }
    }

    /// Whether it is due, moving it on a period if so.
    fn fire(&mut self, now: f64) -> bool {
        if now < self.next {
            return false;
        }
        self.next = now + self.period;
        true
    }
}

/// What one track or `Always` timer cycles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TimerTarget {
    /// The state's step list (only for `Always`).
    Steps,
    /// One of its tracks.
    Track(usize),
}

/// A track's (or the `Always` list's) cycle timer (`AOTrackTimer`).
#[derive(Debug, Clone, Copy, PartialEq)]
struct TrackTimer {
    /// The state it belongs to.
    state: AoState,
    /// What it cycles.
    target: TimerTarget,
    /// When.
    timer: Periodic,
}

/// A small xorshift generator for the random cycles (`ll_frand`).
#[derive(Debug, Clone, Default)]
struct Rng(u64);

impl Rng {
    /// A number below `count` (`0` for `0`).
    fn below(&mut self, count: usize) -> usize {
        if self.0 == 0 {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.subsec_nanos());
            self.0 = u64::from(nanos) | 1;
        }
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        let count = u64::try_from(count).unwrap_or(u64::MAX);
        usize::try_from(self.0.checked_rem(count).unwrap_or(0)).unwrap_or(0)
    }
}

/// The overrider (`AOEngine`).
#[derive(Debug, Clone)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the reference's four independent switches: enabled, stands, \
              mouselook and under water"
)]
pub struct AoEngine {
    /// The sets, in folder order.
    pub sets: Vec<AoSet>,
    /// The set playing.
    current: Option<usize>,
    /// The set that is the default (`:**`).
    default: Option<usize>,
    /// Whether it overrides (`mEnabled`).
    enabled: bool,
    /// Whether it overrides stands and turns (`mEnabledStands`).
    enabled_stands: bool,
    /// Whether the camera is in mouselook.
    in_mouselook: bool,
    /// Whether the agent is under Linden water.
    under_water: bool,
    /// The last default motion started (`mLastMotion`), typing aside.
    last_motion: Uuid,
    /// The last default motion it overrode (`mLastOverriddenMotion`).
    last_overridden_motion: Uuid,
    /// The motion stopped when going under water, whose stop the region
    /// echoes back (`mTransitionId`).
    transition: Option<Uuid>,
    /// A motion whose next stop is not overridden (`mIgnoreMotionStopOnce`).
    ignore_stop_once: Option<Uuid>,
    /// The state whose tracks play (`mActiveTrackState`).
    active_tracks: Option<AoState>,
    /// Whether the `Always` state plays (`mActiveAlwaysState`).
    always_active: bool,
    /// The cycle timers of the tracks and of `Always`.
    timers: Vec<TrackTimer>,
    /// The current set's state cycle timer.
    set_timer: Option<Periodic>,
    /// The sit cancel checks left and when the next is due.
    sit_cancel: Option<(u32, f64)>,
    /// The default motions whose start it overrode, which the own avatar
    /// does not play itself (the reference's early return in `startMotion`).
    suppressed: BTreeSet<Uuid>,
    /// What to send.
    actions: Vec<AoAction>,
    /// Bumped whenever what plays changed (`mAnimationChangedSignal`).
    pub animation_generation: u64,
    /// The time now, as last told.
    now: f64,
    /// The random cycles' source.
    rng: Rng,
}

impl Default for AoEngine {
    fn default() -> Self {
        Self {
            sets: Vec::new(),
            current: None,
            default: None,
            enabled: false,
            // `UseAOStands` defaults on, and switching the overrider on turns
            // it on again.
            enabled_stands: true,
            in_mouselook: false,
            under_water: false,
            last_motion: ANIM_STAND,
            last_overridden_motion: ANIM_STAND,
            transition: None,
            ignore_stop_once: None,
            active_tracks: None,
            always_active: false,
            timers: Vec::new(),
            set_timer: None,
            sit_cancel: None,
            suppressed: BTreeSet::new(),
            actions: Vec::new(),
            animation_generation: 0,
            now: 0.0,
            rng: Rng::default(),
        }
    }
}

impl AoEngine {
    // -----------------------------------------------------------------
    // Reading.
    // -----------------------------------------------------------------

    /// Tell it the time.
    pub const fn set_now(&mut self, now: f64) {
        self.now = now;
    }

    /// Take what it wants sent.
    pub fn take_actions(&mut self) -> Vec<AoAction> {
        std::mem::take(&mut self.actions)
    }

    /// Whether it overrides now.
    #[must_use]
    pub const fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// The set playing.
    #[must_use]
    pub fn current_set(&self) -> Option<&AoSet> {
        self.current.and_then(|index| self.sets.get(index))
    }

    /// The playing set's index.
    #[must_use]
    pub const fn current_index(&self) -> Option<usize> {
        self.current
    }

    /// The default set's index.
    #[must_use]
    pub const fn default_index(&self) -> Option<usize> {
        self.default
    }

    /// A set by name (`getSetByName`).
    #[must_use]
    pub fn set_index_by_name(&self, name: &str) -> Option<usize> {
        self.sets.iter().position(|set| set.name == name)
    }

    /// The state the agent is in now (`getCurrentState`).
    #[must_use]
    pub fn current_state(&self) -> Option<AoState> {
        self.state_for_motion(self.last_motion)
    }

    /// The last default motion started.
    #[must_use]
    pub const fn last_motion(&self) -> Uuid {
        self.last_motion
    }

    /// The default motions whose start was overridden, which the own
    /// avatar should not play itself.
    #[must_use]
    pub const fn suppressed_motions(&self) -> &BTreeSet<Uuid> {
        &self.suppressed
    }

    /// Whether `state` of the current set plays now (`isStatePlaying`).
    #[must_use]
    pub fn is_state_playing(&self, state: AoState) -> bool {
        let Some(set) = self.current_set() else {
            return false;
        };
        if !self.enabled || set.state(state).is_none_or(|data| data.playing.is_empty()) {
            return false;
        }
        if state == AoState::Always {
            return self.always_active;
        }
        set.motion.and_then(|motion| self.state_for_motion(motion)) == Some(state)
    }

    /// Whether the agent's track timers of `state` exist, for tests.
    #[cfg(test)]
    const fn timer_count(&self) -> usize {
        self.timers.len()
    }

    /// Note a change of what plays.
    const fn changed(&mut self) {
        self.animation_generation = self.animation_generation.wrapping_add(1);
    }

    /// Queue a start.
    fn start(&mut self, animation: Uuid) {
        self.actions.push(AoAction::Start(animation));
    }

    /// Queue a stop.
    fn stop(&mut self, animation: Uuid) {
        self.actions.push(AoAction::Stop(animation));
    }

    /// The current set's state `state`.
    fn state_mut(&mut self, state: AoState) -> Option<&mut StateData> {
        let index = self.current?;
        self.sets.get_mut(index)?.state_mut(state)
    }

    /// The current set's state `state`, to read.
    fn state_ref(&self, state: AoState) -> Option<&StateData> {
        self.current_set()?.state(state)
    }

    /// The state a motion maps to, swimming under water where the swimming
    /// state has animations (`getStateForMotion`).
    #[must_use]
    pub fn state_for_motion(&self, motion: Uuid) -> Option<AoState> {
        let set = self.current_set()?;
        let default = AoState::by_motion(motion);
        if !self.under_water {
            return default;
        }
        match AoState::swimming(motion) {
            Some(swimming)
                if set
                    .state(swimming)
                    .is_some_and(|data| !data.steps.is_empty()) =>
            {
                Some(swimming)
            }
            _other => default,
        }
    }

    /// Remember the last motion, typing aside (`setLastMotion`).
    fn set_last_motion(&mut self, motion: Uuid) {
        if motion != ANIM_TYPE {
            self.last_motion = motion;
        }
    }

    /// Remember the last overridden motion, typing aside.
    fn set_last_overridden_motion(&mut self, motion: Uuid) {
        if motion != ANIM_TYPE {
            self.last_overridden_motion = motion;
        }
    }

    /// Whether the seat's own animation should win (`foreignAnimations`):
    /// only with Be smart, while sitting on an object that animates.
    fn foreign_animations(&self, context: AoContext) -> bool {
        self.current_set().is_some_and(|set| set.smart)
            && context.sitting_on_object
            && context.seat_animates
    }

    // -----------------------------------------------------------------
    // Stopping.
    // -----------------------------------------------------------------

    /// Stop every stand variant (`stopAllStandVariants`).
    fn stop_all_stand_variants(&mut self) {
        for variant in [ANIM_STAND_1, ANIM_STAND_2, ANIM_STAND_3, ANIM_STAND_4] {
            self.stop(variant);
        }
    }

    /// Stop every sit variant, the ground sits only while not on an object
    /// (`stopAllSitVariants`).
    fn stop_all_sit_variants(&mut self, context: AoContext) {
        self.stop(ANIM_SIT_FEMALE);
        self.stop(ANIM_SIT_GENERIC);
        if context.sitting_on_object {
            return;
        }
        self.stop(ANIM_SIT_GROUND);
        self.stop(ANIM_SIT_GROUND_CONSTRAINED);
    }

    /// Stop what `state` plays, but its first animation when `skip_first`
    /// (the caller stops that one), and forget it
    /// (`stopCurrentAnimations`).
    fn stop_current(&mut self, state: AoState, skip_first: bool) {
        let Some(data) = self.state_mut(state) else {
            return;
        };
        let playing = std::mem::take(&mut data.playing);
        for animation in playing.into_iter().skip(usize::from(skip_first)) {
            if !animation.is_nil() {
                self.stop(animation);
            }
        }
    }

    /// Make `state` play `animations`, starting the new ones and stopping
    /// the old ones it no longer plays; `false` when nothing changed
    /// (`swapStateAnimations`).
    fn swap_state_animations(&mut self, state: AoState, animations: Vec<Uuid>) -> bool {
        let Some(data) = self.state_mut(state) else {
            return false;
        };
        if data.playing == animations {
            return false;
        }
        let old = std::mem::replace(&mut data.playing, animations.clone());
        for animation in &animations {
            if !old.contains(animation) {
                self.start(*animation);
            }
        }
        for animation in old {
            if !animations.contains(&animation) {
                self.stop(animation);
            }
        }
        true
    }

    // -----------------------------------------------------------------
    // Tracks and `Always`.
    // -----------------------------------------------------------------

    /// Start the tracks of `state` (`startStateTracks`).
    fn start_state_tracks(&mut self, state: AoState) {
        self.stop_active_tracks();
        if !self.enabled {
            return;
        }
        let now = self.now;
        let mut rng = std::mem::take(&mut self.rng);
        let mut started = Vec::new();
        let mut timers = Vec::new();
        if let Some(data) = self.state_mut(state) {
            for (index, track) in data.tracks.iter_mut().enumerate() {
                if track.animations.is_empty() {
                    continue;
                }
                track.playing = track.next_animation(&mut |count| rng.below(count));
                let Some(animation) = track.playing else {
                    continue;
                };
                started.push(animation);
                if track.cycle && track.cycle_time > 0.0 && track.animations.len() > 1 {
                    timers.push(TrackTimer {
                        state,
                        target: TimerTarget::Track(index),
                        timer: Periodic::started(f64::from(track.cycle_time), now),
                    });
                }
            }
        }
        self.rng = rng;
        for animation in started {
            self.start(animation);
        }
        self.timers.extend(timers);
        self.active_tracks = Some(state);
        self.changed();
    }

    /// Stop the playing tracks (`stopActiveTracks`).
    fn stop_active_tracks(&mut self) {
        // The motion states' track timers; `Always`'s outlive a motion.
        self.timers.retain(|timer| timer.state == AoState::Always);
        let Some(state) = self.active_tracks.take() else {
            return;
        };
        let mut stopped = Vec::new();
        if let Some(data) = self.state_mut(state) {
            for track in &mut data.tracks {
                if let Some(animation) = track.playing.take() {
                    stopped.push(animation);
                }
            }
        }
        for animation in stopped {
            self.stop(animation);
        }
    }

    /// Start the current set's `Always` state (`startAlwaysAnimations`).
    fn start_always(&mut self) {
        if !self.enabled || self.current.is_none() {
            self.stop_always();
            return;
        }
        if self.always_active {
            return;
        }
        self.stop_always();
        let mut rng = std::mem::take(&mut self.rng);
        let mut started = Vec::new();
        let empty = match self.state_mut(AoState::Always) {
            Some(data) if !data.is_empty() => {
                if !data.steps.is_empty() {
                    let animations = data.next_animations(&mut |count| rng.below(count));
                    data.playing.clone_from(&animations);
                    started.extend(animations);
                }
                for track in &mut data.tracks {
                    if track.animations.is_empty() {
                        continue;
                    }
                    track.playing = track.next_animation(&mut |count| rng.below(count));
                    started.extend(track.playing);
                }
                false
            }
            _other => true,
        };
        self.rng = rng;
        if empty {
            return;
        }
        for animation in started {
            self.start(animation);
        }
        self.always_active = true;
        self.refresh_always_timers();
        self.changed();
    }

    /// Stop the `Always` state (`stopAlwaysAnimations`).
    fn stop_always(&mut self) {
        self.timers.retain(|timer| timer.state != AoState::Always);
        if !self.always_active {
            return;
        }
        self.always_active = false;
        self.stop_current(AoState::Always, false);
        let mut stopped = Vec::new();
        if let Some(data) = self.state_mut(AoState::Always) {
            for track in &mut data.tracks {
                if let Some(animation) = track.playing.take() {
                    stopped.push(animation);
                }
            }
        }
        for animation in stopped {
            self.stop(animation);
        }
    }

    /// Restart the `Always` timers (`refreshAlwaysTimers`).
    fn refresh_always_timers(&mut self) {
        self.timers.retain(|timer| timer.state != AoState::Always);
        if !self.always_active {
            return;
        }
        let now = self.now;
        let mut timers = Vec::new();
        if let Some(data) = self.state_ref(AoState::Always) {
            if data.cycle && data.cycle_time > 0.0 && data.steps.len() > 1 {
                timers.push(TrackTimer {
                    state: AoState::Always,
                    target: TimerTarget::Steps,
                    timer: Periodic::started(f64::from(data.cycle_time), now),
                });
            }
            for (index, track) in data.tracks.iter().enumerate() {
                if track.cycle && track.cycle_time > 0.0 && track.animations.len() > 1 {
                    timers.push(TrackTimer {
                        state: AoState::Always,
                        target: TimerTarget::Track(index),
                        timer: Periodic::started(f64::from(track.cycle_time), now),
                    });
                }
            }
        }
        self.timers.extend(timers);
    }

    /// Cycle the `Always` list (`cycleAlwaysStep`).
    fn cycle_always_step(&mut self) {
        if !self.enabled || !self.always_active {
            return;
        }
        let mut rng = std::mem::take(&mut self.rng);
        let animations = self
            .state_mut(AoState::Always)
            .filter(|data| !data.steps.is_empty())
            .map(|data| data.next_animations(&mut |count| rng.below(count)));
        self.rng = rng;
        if let Some(animations) = animations
            && self.swap_state_animations(AoState::Always, animations)
        {
            self.changed();
        }
    }

    /// Start the `Always` animations again: all of them, or only those the
    /// avatar does not play (`reassertAlwaysAnimations`), as after a region
    /// change or when the grid dropped one.
    pub fn reassert_always(&mut self, only_missing: Option<&BTreeSet<Uuid>>) {
        if !self.enabled || !self.always_active {
            return;
        }
        let Some(data) = self.state_ref(AoState::Always) else {
            return;
        };
        let wanted: Vec<Uuid> = data
            .playing
            .iter()
            .copied()
            .chain(data.tracks.iter().filter_map(|track| track.playing))
            .filter(|animation| !animation.is_nil())
            .filter(|animation| only_missing.is_none_or(|signalled| !signalled.contains(animation)))
            .collect();
        for animation in wanted {
            self.start(animation);
        }
    }

    /// A track's (or the `Always` list's) timer fired (`trackTimeout`).
    fn track_timeout(&mut self, state: AoState, target: TimerTarget) {
        if !self.enabled || self.current.is_none() {
            return;
        }
        let active =
            self.active_tracks == Some(state) || (self.always_active && state == AoState::Always);
        if !active {
            return;
        }
        let TimerTarget::Track(index) = target else {
            if state == AoState::Always {
                self.cycle_always_step();
            }
            return;
        };
        let mut rng = std::mem::take(&mut self.rng);
        let swap = self.state_mut(state).and_then(|data| {
            let track = data.tracks.get_mut(index)?;
            let old = track.playing;
            let animation = track.next_animation(&mut |count| rng.below(count));
            if animation == old {
                return None;
            }
            track.playing = animation;
            Some((old, animation))
        });
        self.rng = rng;
        if let Some((old, animation)) = swap {
            if let Some(animation) = animation {
                self.start(animation);
            }
            if let Some(old) = old {
                self.stop(old);
            }
            self.changed();
        }
    }

    // -----------------------------------------------------------------
    // Timers.
    // -----------------------------------------------------------------

    /// Start the current set's cycle timer for `state`, when it has a cycle
    /// time (`setStateCycleTimer`).
    fn set_state_cycle_timer(&mut self, state: AoState) {
        let Some(time) = self.state_ref(state).map(|data| data.cycle_time) else {
            return;
        };
        if time > 0.0 {
            self.set_timer = Some(Periodic::started(f64::from(time), self.now));
        }
    }

    /// Restart the current set's cycle timer's interval (`resetTimer`).
    fn reset_set_timer(&mut self) {
        let now = self.now;
        if let Some(timer) = &mut self.set_timer {
            timer.next = now + timer.period;
        }
    }

    /// Run what is due at `now`: the set's cycle, the tracks' and `Always`'s
    /// cycles and the sit cancel checks.
    pub fn tick(&mut self, now: f64, context: AoContext) {
        self.now = now;
        if self.set_timer.as_mut().is_some_and(|timer| timer.fire(now)) {
            self.cycle(CycleMode::Any, false, context);
        }
        let due: Vec<(AoState, TimerTarget)> = self
            .timers
            .iter_mut()
            .filter_map(|timer| timer.timer.fire(now).then_some((timer.state, timer.target)))
            .collect();
        for (state, target) in due {
            self.track_timeout(state, target);
        }
        if let Some((left, next)) = self.sit_cancel
            && now >= next
        {
            let left = left.saturating_sub(1);
            self.sit_cancel = (left > 0).then_some((left, now + SIT_CANCEL_INTERVAL));
            self.check_sit_cancel(context);
        }
    }

    /// Start the sit cancel checks (`AOSitCancelTimer::oneShot`).
    const fn start_sit_cancel(&mut self) {
        self.sit_cancel = Some((SIT_CANCEL_TICKS, self.now + SIT_CANCEL_INTERVAL));
    }

    /// Back the sit override off when the seat animates the agent itself
    /// (`checkSitCancel`).
    pub fn check_sit_cancel(&mut self, context: AoContext) {
        if !self.foreign_animations(context) {
            return;
        }
        if self
            .state_ref(AoState::Sitting)
            .is_some_and(|data| !data.playing.is_empty())
        {
            self.stop_current(AoState::Sitting, false);
            self.stop(ANIM_SIT_GENERIC);
            self.sit_cancel = None;
            self.set_timer = None;
            self.stop_active_tracks();
            self.changed();
        }
    }

    // -----------------------------------------------------------------
    // The override.
    // -----------------------------------------------------------------

    /// The grid started (`start`) or stopped a motion on the own avatar:
    /// the animation that replaces it, to start or stop in its place, or
    /// `None` to let the motion be (`AOEngine::override`).
    pub fn override_motion(
        &mut self,
        motion: Uuid,
        start: bool,
        context: AoContext,
    ) -> Option<Uuid> {
        let answer = self.override_inner(motion, start, context);
        if start && answer.is_some() {
            self.suppressed.insert(motion);
        } else if !start {
            self.suppressed.remove(&motion);
        }
        answer
    }

    /// The body of [`Self::override_motion`].
    fn override_inner(&mut self, motion: Uuid, start: bool, context: AoContext) -> Option<Uuid> {
        if !self.enabled {
            if start && let Some(state) = self.state_for_motion(motion) {
                self.set_last_motion(motion);
                if self
                    .state_ref(state)
                    .is_some_and(|data| !data.steps.is_empty())
                {
                    self.set_last_overridden_motion(motion);
                }
            }
            return None;
        }
        self.current?;
        if !start && self.ignore_stop_once == Some(motion) {
            self.ignore_stop_once = None;
            if motion == ANIM_SIT {
                self.stop(ANIM_SIT_GENERIC);
            }
            return None;
        }
        let state = self.state_for_motion(motion)?;
        self.changed();
        if motion != ANIM_TYPE {
            for other in CLEANUP_STATES {
                if other != state
                    && self
                        .state_ref(other)
                        .is_some_and(|data| !data.playing.is_empty())
                {
                    self.stop_current(other, false);
                }
            }
        }
        self.set_timer = None;
        if start {
            self.start_override(motion, state, context)
        } else {
            self.stop_override(motion, state, context)
        }
    }

    /// The start half of [`Self::override_motion`].
    fn start_override(&mut self, motion: Uuid, state: AoState, context: AoContext) -> Option<Uuid> {
        if motion != ANIM_TYPE {
            self.stop_active_tracks();
        }
        self.set_last_motion(motion);
        let set = self.current_set()?;
        if set.mouselook_stand_disable && motion == ANIM_STAND && self.in_mouselook {
            return None;
        }
        if !self.enabled_stands && [ANIM_STAND, ANIM_TURNRIGHT, ANIM_TURNLEFT].contains(&motion) {
            return None;
        }
        if !set.sit_override && motion == ANIM_SIT {
            return None;
        }
        if (motion == ANIM_SIT_GROUND || motion == ANIM_SIT_GROUND_CONSTRAINED)
            && context.sitting_on_object
        {
            return None;
        }
        let smart = set.smart;
        if self
            .state_ref(state)
            .is_some_and(|data| !data.steps.is_empty())
        {
            self.set_last_overridden_motion(motion);
        }
        if motion != ANIM_TYPE
            && let Some(index) = self.current
            && let Some(set) = self.sets.get_mut(index)
        {
            set.motion = Some(motion);
        }
        let mut rng = std::mem::take(&mut self.rng);
        let animations = self
            .state_mut(state)
            .map(|data| data.next_animations(&mut |count| rng.below(count)))
            .unwrap_or_default();
        self.rng = rng;
        if self
            .state_ref(state)
            .is_some_and(|data| !data.playing.is_empty())
        {
            self.stop_current(state, false);
        }
        if let Some(data) = self.state_mut(state) {
            data.playing.clone_from(&animations);
        }
        let animation = animations.first().copied();
        if animation.is_some() {
            self.changed();
        }
        self.set_state_cycle_timer(state);
        if motion == ANIM_SIT {
            // The generic sit under the override covers its cycle points
            // without looping back into ANIM_AGENT_SIT.
            self.start(ANIM_SIT_GENERIC);
            if smart {
                self.start_sit_cancel();
            }
        } else if is_transient(motion) {
            for animation in animations {
                self.start(animation);
            }
            return None;
        }
        for extra in animations.iter().skip(1) {
            self.start(*extra);
        }
        if motion != ANIM_TYPE {
            self.start_state_tracks(state);
        }
        animation
    }

    /// The stop half of [`Self::override_motion`].
    fn stop_override(&mut self, motion: Uuid, state: AoState, context: AoContext) -> Option<Uuid> {
        if self.transition == Some(motion) {
            self.transition = None;
            return None;
        }
        self.transition = None;
        let animation = self
            .state_ref(state)
            .and_then(|data| data.playing.first().copied());
        if motion == ANIM_TYPE {
            self.stop_current(state, true);
            self.changed();
            if let Some(previous) = self.state_for_motion(self.last_motion) {
                self.set_state_cycle_timer(previous);
            }
            return animation;
        }
        if motion == ANIM_SIT {
            self.stop_all_sit_variants(context);
        }
        let set_motion = self.current_set().and_then(|set| set.motion);
        if set_motion != Some(motion) {
            self.stop_current(state, true);
            self.changed();
            return animation;
        }
        if let Some(index) = self.current
            && let Some(set) = self.sets.get_mut(index)
        {
            set.motion = None;
        }
        self.stop_active_tracks();
        if is_transient(motion) {
            self.stop_current(state, false);
            self.changed();
            self.set_state_cycle_timer(state);
            return None;
        }
        self.stop_current(state, true);
        self.changed();
        animation
    }

    /// Answer a motion start and queue its replacement's start (what
    /// `startMotion` does with the override).
    pub fn motion_started(&mut self, motion: Uuid, context: AoContext) {
        if let Some(animation) = self.override_motion(motion, true, context) {
            self.start(animation);
        }
    }

    /// Answer a motion stop and queue its replacement's stop.
    pub fn motion_stopped(&mut self, motion: Uuid, context: AoContext) {
        if let Some(animation) = self.override_motion(motion, false, context) {
            self.stop(animation);
        }
    }

    // -----------------------------------------------------------------
    // Switching on and off.
    // -----------------------------------------------------------------

    /// Let the stands play or not (`AOEngine::enableStands`, `UseAOStands`),
    /// then let [`Self::enable`] settle what plays.
    pub fn enable_stands(&mut self, stands: bool, context: AoContext) {
        self.enabled_stands = stands;
        self.enable(self.enabled, context);
    }

    /// Whether the stands may play.
    #[must_use]
    pub const fn stands_enabled(&self) -> bool {
        self.enabled_stands
    }

    /// Switch the overrider on or off (`AOEngine::enable`).
    pub fn enable(&mut self, enable: bool, context: AoContext) {
        self.enabled = enable;
        if self.current.is_none() {
            return;
        }
        let state = self.state_for_motion(self.last_motion);
        if self.enabled {
            self.start_always();
            let Some(state) = state else {
                return;
            };
            if self
                .state_ref(state)
                .is_none_or(|data| data.steps.is_empty())
            {
                return;
            }
            let overridden = self.last_overridden_motion;
            if ![ANIM_SIT_GROUND, ANIM_SIT_GROUND_CONSTRAINED, ANIM_SIT].contains(&overridden) {
                self.stop(overridden);
            }
            let last = self.last_motion;
            let Some(animation) = self.override_motion(last, true, context) else {
                return;
            };
            if last == ANIM_STAND {
                if !self.enabled_stands {
                    return;
                }
                self.stop_all_stand_variants();
            } else if last == ANIM_WALK {
                for variant in [ANIM_WALK_NEW, ANIM_FEMALE_WALK, ANIM_FEMALE_WALK_NEW] {
                    self.stop(variant);
                }
            } else if last == ANIM_RUN {
                for variant in [ANIM_RUN_NEW, ANIM_FEMALE_RUN_NEW] {
                    self.stop(variant);
                }
            } else if last == ANIM_SIT {
                self.stop_all_sit_variants(context);
                self.start(ANIM_SIT_GENERIC);
            }
            self.start(animation);
            self.changed();
            // The Linden motion's stop echoed back must not stop the
            // override.
            self.ignore_stop_once = Some(last);
        } else {
            if self.last_overridden_motion == ANIM_SIT {
                self.stop(ANIM_SIT_GENERIC);
            }
            self.stop_active_tracks();
            self.stop_always();
            for state in AoState::ALL {
                if self
                    .state_ref(state)
                    .is_some_and(|data| !data.playing.is_empty())
                {
                    self.stop_current(state, false);
                }
            }
            self.changed();
            if self.last_overridden_motion != ANIM_SIT || !self.foreign_animations(context) {
                self.start(self.last_motion);
            }
            self.suppressed.clear();
            self.set_timer = None;
        }
    }

    /// The camera went into or out of mouselook (`inMouselook`).
    pub fn set_mouselook(&mut self, mouselook: bool, context: AoContext) {
        if self.in_mouselook == mouselook {
            return;
        }
        self.in_mouselook = mouselook;
        let Some(set) = self.current_set() else {
            return;
        };
        if !set.mouselook_stand_disable || !self.enabled || self.last_motion != ANIM_STAND {
            return;
        }
        if mouselook {
            if self
                .state_ref(AoState::Standing)
                .is_some_and(|data| !data.playing.is_empty())
            {
                self.stop_current(AoState::Standing, false);
            }
            self.stop_active_tracks();
            self.suppressed.remove(&ANIM_STAND);
            self.start(ANIM_STAND);
        } else {
            self.stop_all_stand_variants();
            let animation = self
                .override_motion(ANIM_STAND, true, context)
                .unwrap_or(ANIM_STAND);
            self.start(animation);
        }
    }

    /// The agent went under or came out of Linden water: swap flying and
    /// swimming (`checkBelowWater`).
    pub fn set_under_water(&mut self, under_water: bool, context: AoContext) {
        if self.under_water == under_water {
            return;
        }
        let last = self.last_motion;
        let applies = AoState::swimming(last).is_some_and(|swimming| {
            self.current_set()
                .and_then(|set| set.state(swimming))
                .is_some_and(|data| !data.steps.is_empty())
        });
        if !applies {
            self.under_water = under_water;
            return;
        }
        let stopped = self.override_motion(last, false, context).unwrap_or(last);
        self.stop(stopped);
        if !self.under_water {
            self.transition = Some(stopped);
        }
        self.under_water = under_water;
        let started = self.override_motion(last, true, context).unwrap_or(last);
        self.start(started);
    }

    /// The agent changed region: start what plays again, the grid having
    /// forgotten it (`onRegionChange`).
    pub fn region_changed(&mut self) {
        if !self.enabled {
            return;
        }
        let Some(set) = self.current_set() else {
            return;
        };
        let sit_override = set.sit_override;
        self.reassert_always(None);
        if self.last_motion == ANIM_SIT {
            if !sit_override || self.last_overridden_motion != ANIM_SIT {
                return;
            }
            if self
                .state_ref(AoState::Sitting)
                .is_none_or(|data| data.playing.is_empty())
            {
                return;
            }
        }
        self.start(self.last_motion);
    }

    // -----------------------------------------------------------------
    // Cycling and picking.
    // -----------------------------------------------------------------

    /// Whether cycling is held off: sitting without the sit override, or
    /// standing in mouselook with mouselook stands off.
    fn cycling_held(&self) -> bool {
        let Some(set) = self.current_set() else {
            return true;
        };
        (self.last_motion == ANIM_SIT && !set.sit_override)
            || (self.last_motion == ANIM_STAND && set.mouselook_stand_disable && self.in_mouselook)
    }

    /// Move the current state on a step (`AOEngine::cycle`): the timer's
    /// cycle only when the state cycles, Next and Previous always.
    pub fn cycle(&mut self, mode: CycleMode, reset_timer: bool, _context: AoContext) {
        if !self.enabled || self.cycling_held() {
            return;
        }
        let Some(state) = self.state_for_motion(self.last_motion) else {
            return;
        };
        let mut rng = std::mem::take(&mut self.rng);
        let Some(data) = self.state_mut(state) else {
            self.rng = rng;
            return;
        };
        if data.steps.is_empty() || (!data.cycle && mode == CycleMode::Any) {
            self.rng = rng;
            return;
        }
        let count = data.steps.len();
        let animations = match mode {
            CycleMode::Any => data.next_animations(&mut |count| rng.below(count)),
            CycleMode::Next | CycleMode::Previous => {
                data.current = if mode == CycleMode::Previous {
                    data.current
                        .checked_sub(1)
                        .unwrap_or_else(|| count.saturating_sub(1))
                } else {
                    let next = data.current.saturating_add(1);
                    if next >= count { 0 } else { next }
                };
                data.steps
                    .get(data.current)
                    .map(crate::set::Step::assets)
                    .unwrap_or_default()
            }
        };
        self.rng = rng;
        if self.swap_state_animations(state, animations) {
            self.changed();
        }
        if reset_timer {
            self.reset_set_timer();
        }
    }

    /// The current set's cycle timer fired (`cycleTimeout`).
    pub fn cycle_timeout(&mut self, context: AoContext) {
        if self.enabled {
            self.cycle(CycleMode::Any, false, context);
        }
    }

    /// Play one step (or one member of a group) of the current state, the
    /// floater's double-click (`playAnimation`).
    pub fn play_step(&mut self, step: usize, member: Option<usize>) {
        if !self.enabled || self.cycling_held() {
            return;
        }
        let Some(state) = self.state_for_motion(self.last_motion) else {
            return;
        };
        let Some(animations) = self.step_assets(state, step, member) else {
            return;
        };
        if self
            .state_ref(state)
            .is_some_and(|data| data.playing == animations)
        {
            return;
        }
        if let Some(data) = self.state_mut(state) {
            data.current = step;
        }
        let _swapped = self.swap_state_animations(state, animations);
        self.changed();
        self.reset_set_timer();
    }

    /// Play one step of the `Always` state (`playAlwaysAnimation`).
    pub fn play_always_step(&mut self, step: usize, member: Option<usize>) {
        if !self.enabled || !self.always_active {
            return;
        }
        let Some(animations) = self.step_assets(AoState::Always, step, member) else {
            return;
        };
        if self
            .state_ref(AoState::Always)
            .is_some_and(|data| data.playing == animations)
        {
            return;
        }
        if let Some(data) = self.state_mut(AoState::Always) {
            data.current = step;
        }
        let _swapped = self.swap_state_animations(AoState::Always, animations);
        self.refresh_always_timers();
        self.changed();
    }

    /// The known assets of one step, or of one member of it; `None` when out
    /// of range or nothing is known.
    fn step_assets(&self, state: AoState, step: usize, member: Option<usize>) -> Option<Vec<Uuid>> {
        let step = self.state_ref(state)?.steps.get(step)?;
        let animations = match member {
            Some(member) => step.members.get(member)?.asset_id.into_iter().collect(),
            None => step.assets(),
        };
        (!animations.is_empty()).then_some(animations)
    }

    /// Play one animation of a playing track (`playTrackAnimation`); the one
    /// it is on for `None`.
    pub fn play_track_animation(&mut self, state: AoState, track: usize, member: Option<usize>) {
        let playing =
            self.active_tracks == Some(state) || (self.always_active && state == AoState::Always);
        if !self.enabled || !playing {
            return;
        }
        let swap = self.state_mut(state).and_then(|data| {
            let track = data.tracks.get_mut(track)?;
            let member = member.unwrap_or(track.current);
            let animation = track.animations.get(member)?.asset_id?;
            if track.playing == Some(animation) {
                return None;
            }
            let old = track.playing.replace(animation);
            track.current = member;
            Some((old, animation))
        });
        if let Some((old, animation)) = swap {
            if let Some(old) = old {
                self.stop(old);
            }
            self.start(animation);
            self.changed();
        }
    }

    /// Make a playing state follow its list after its position or steps
    /// changed (`syncPlayingStep`).
    pub fn sync_playing_step(&mut self, state: AoState) {
        if !self.is_state_playing(state) {
            return;
        }
        let Some(data) = self.state_mut(state) else {
            return;
        };
        if data.steps.is_empty() {
            return;
        }
        if data.current >= data.steps.len() {
            data.current = 0;
        }
        let animations = data
            .steps
            .get(data.current)
            .map(crate::set::Step::assets)
            .unwrap_or_default();
        if animations.is_empty() {
            return;
        }
        if self.swap_state_animations(state, animations) {
            if state == AoState::Always {
                self.refresh_always_timers();
            } else {
                self.reset_set_timer();
            }
            self.changed();
        }
    }

    /// Keep the position on the same step after the step at `removed` went
    /// (`onStepRemoved`).
    pub fn step_removed(&mut self, state: AoState, removed: usize) {
        let Some(data) = self.state_mut(state) else {
            return;
        };
        if data.current > removed {
            data.current = data.current.saturating_sub(1);
        } else if data.current == removed {
            if data.current >= data.steps.len() {
                data.current = 0;
            }
            self.sync_playing_step(state);
        }
    }

    /// Stop the tracks and `Always` when they belong to `state`, before its
    /// tracks are edited.
    pub fn stop_tracks_of(&mut self, state: AoState) {
        if self.active_tracks == Some(state) {
            self.stop_active_tracks();
        }
        if state == AoState::Always {
            self.stop_always();
        }
    }

    /// Restart the `Always` timers if `state` is `Always` and it plays.
    pub fn refresh_timers_of(&mut self, state: AoState) {
        if state == AoState::Always {
            self.refresh_always_timers();
        }
    }

    // -----------------------------------------------------------------
    // Sets.
    // -----------------------------------------------------------------

    /// Make `index` the playing set (`selectSet`).
    pub fn select_set(&mut self, index: Option<usize>, context: AoContext) {
        if self.enabled && self.current.is_some() {
            self.stop_active_tracks();
            self.stop_always();
            if let Some(state) = self.state_for_motion(self.last_overridden_motion) {
                self.stop_current(state, false);
                self.set_timer = None;
            }
        }
        self.current = index.filter(|index| *index < self.sets.len());
        if self.enabled {
            self.start_always();
            let last = self.last_motion;
            let animation = self.override_motion(last, true, context).unwrap_or(last);
            self.start(animation);
        }
    }

    /// Make `index` the default set, or none (`setDefaultSet`); every set's
    /// folder is renamed for it.
    pub fn set_default(&mut self, index: Option<usize>) {
        self.default = index.filter(|index| *index < self.sets.len());
    }

    /// Take in the sets read afresh from the inventory, keeping what plays:
    /// each set, state and track is matched to the one read before by its
    /// folder, and keeps its position, its playing animations and the motion
    /// it overrides. A playing set that went is stopped; a playing state
    /// whose step went follows its list. `default` names the default set.
    pub fn merge_read(&mut self, mut sets: Vec<AoSet>, default: Option<&str>) {
        let current_folder = self.current_set().map(|set| set.folder_id);
        for set in &mut sets {
            let Some(old) = self.sets.iter().find(|old| old.folder_id == set.folder_id) else {
                continue;
            };
            set.motion = old.motion;
            for (data, old_data) in set.states.iter_mut().zip(&old.states) {
                data.current = if old_data.current < data.steps.len() {
                    old_data.current
                } else {
                    0
                };
                data.playing.clone_from(&old_data.playing);
                for track in &mut data.tracks {
                    if let Some(old_track) = old_data
                        .tracks
                        .iter()
                        .find(|old_track| old_track.folder_id == track.folder_id)
                    {
                        track.current = if old_track.current < track.animations.len() {
                            old_track.current
                        } else {
                            0
                        };
                        track.playing = old_track.playing;
                    }
                }
            }
        }
        let new_current =
            current_folder.and_then(|folder| sets.iter().position(|set| set.folder_id == folder));
        if current_folder.is_some() && new_current.is_none() {
            // The playing set went: stop all it played.
            self.stop_active_tracks();
            self.stop_always();
            for state in AoState::ALL {
                self.stop_current(state, false);
            }
            self.set_timer = None;
        }
        // Tracks that went stop with their state's.
        let stale_tracks: Vec<Uuid> = new_current
            .zip(self.current)
            .map(|(index, old)| {
                let kept: Vec<Uuid> = sets
                    .get(index)
                    .into_iter()
                    .flat_map(|set| &set.states)
                    .flat_map(|data| &data.tracks)
                    .map(|track| track.folder_id)
                    .collect();
                self.sets
                    .get(old)
                    .into_iter()
                    .flat_map(|set| &set.states)
                    .flat_map(|data| &data.tracks)
                    .filter(|track| !kept.contains(&track.folder_id))
                    .filter_map(|track| track.playing)
                    .collect()
            })
            .unwrap_or_default();
        for animation in stale_tracks {
            self.stop(animation);
        }
        self.sets = sets;
        self.current = new_current;
        self.default = default.and_then(|name| self.set_index_by_name(name));
        for state in AoState::ALL {
            self.sync_playing_step(state);
        }
        self.changed();
    }

    /// Add a set read later (a poll found a new folder), returning its index.
    pub fn add_set(&mut self, set: AoSet) -> usize {
        self.sets.push(set);
        self.sets.len().saturating_sub(1)
    }

    /// Stop everything for a reload: the reference's `reload` stops the
    /// overrider, every animation and forgets the sets (`clear`).
    pub fn clear(&mut self, context: AoContext) {
        let was_enabled = self.enabled;
        if was_enabled {
            self.enable(false, context);
            self.enabled = true;
        }
        self.stop_active_tracks();
        self.stop_always();
        self.sets.clear();
        self.current = None;
        self.default = None;
        self.last_overridden_motion = ANIM_STAND;
        self.suppressed.clear();
        self.set_timer = None;
        self.changed();
    }

    /// Set Override Sits on a set (`setOverrideSits`).
    pub fn set_override_sits(&mut self, index: usize, sit_override: bool, context: AoContext) {
        let Some(set) = self.sets.get_mut(index) else {
            return;
        };
        set.sit_override = sit_override;
        if self.current != Some(index) || self.last_motion != ANIM_SIT || !self.enabled {
            return;
        }
        if sit_override {
            self.stop_all_sit_variants(context);
            self.start(ANIM_SIT_GENERIC);
        } else {
            self.stop(ANIM_SIT_GENERIC);
            if self
                .state_ref(AoState::Sitting)
                .is_some_and(|data| !data.playing.is_empty())
            {
                self.stop_current(AoState::Sitting, false);
            }
            self.stop_active_tracks();
            self.changed();
            if !self.foreign_animations(context) {
                self.suppressed.remove(&ANIM_SIT);
                self.start(ANIM_SIT);
            }
        }
    }

    /// Set Be smart on a set (`setSmart`).
    pub fn set_smart(&mut self, index: usize, smart: bool, context: AoContext) {
        let Some(set) = self.sets.get_mut(index) else {
            return;
        };
        set.smart = smart;
        if self.enabled && smart && context.sitting_on_object {
            self.start_sit_cancel();
        }
    }

    /// Set Disable Stands in Mouselook on a set (`setDisableMouselookStands`).
    pub fn set_mouselook_stand_disable(
        &mut self,
        index: usize,
        disable: bool,
        mouselook: bool,
        context: AoContext,
    ) {
        let Some(set) = self.sets.get_mut(index) else {
            return;
        };
        set.mouselook_stand_disable = disable;
        if self.current != Some(index) || !self.enabled {
            return;
        }
        // Force the change through `set_mouselook`.
        self.in_mouselook = !mouselook;
        self.set_mouselook(mouselook, context);
    }

    /// Set a state's Cycle (`setCycle`): without cycling the first step
    /// plays again.
    pub fn set_cycle(&mut self, index: usize, state: AoState, cycle: bool) {
        let Some(data) = self
            .sets
            .get_mut(index)
            .and_then(|set| set.state_mut(state))
        else {
            return;
        };
        let was = data.cycle;
        data.cycle = cycle;
        if was && !cycle {
            data.current = 0;
            if self.current == Some(index) {
                self.sync_playing_step(state);
            }
        }
        if self.current == Some(index) {
            self.refresh_timers_of(state);
        }
    }

    /// Set a state's Randomize order (`setRandomize`).
    pub fn set_randomize(&mut self, index: usize, state: AoState, random: bool) {
        if let Some(data) = self
            .sets
            .get_mut(index)
            .and_then(|set| set.state_mut(state))
        {
            data.random = random;
        }
    }

    /// Set a state's cycle time (`setCycleTime`).
    pub fn set_cycle_time(&mut self, index: usize, state: AoState, time: f32) {
        if let Some(data) = self
            .sets
            .get_mut(index)
            .and_then(|set| set.state_mut(state))
        {
            data.cycle_time = time;
        }
        if self.current == Some(index) {
            self.refresh_timers_of(state);
        }
    }

    /// Set a track's Cycle (`setTrackCycle`); its folder is renamed by the
    /// caller.
    pub fn set_track_cycle(&mut self, index: usize, state: AoState, track: usize, cycle: bool) {
        let restart = self
            .sets
            .get_mut(index)
            .and_then(|set| set.state_mut(state))
            .and_then(|data| data.tracks.get_mut(track))
            .is_some_and(|data| {
                let was = data.cycle;
                data.cycle = cycle;
                if was && !cycle {
                    data.current = 0;
                    data.playing.is_some()
                } else {
                    false
                }
            });
        if self.current != Some(index) {
            return;
        }
        if restart {
            self.play_track_animation(state, track, None);
        }
        self.refresh_timers_of(state);
    }

    /// Set a track's Randomize order.
    pub fn set_track_randomize(
        &mut self,
        index: usize,
        state: AoState,
        track: usize,
        random: bool,
    ) {
        if let Some(data) = self
            .sets
            .get_mut(index)
            .and_then(|set| set.state_mut(state))
            .and_then(|data| data.tracks.get_mut(track))
        {
            data.random = random;
        }
    }

    /// Set a track's cycle time.
    pub fn set_track_cycle_time(&mut self, index: usize, state: AoState, track: usize, time: f32) {
        if let Some(data) = self
            .sets
            .get_mut(index)
            .and_then(|set| set.state_mut(state))
            .and_then(|data| data.tracks.get_mut(track))
        {
            data.cycle_time = time;
        }
        if self.current == Some(index) {
            self.refresh_timers_of(state);
        }
    }

    /// A set's state, to edit.
    pub fn set_state_mut(&mut self, index: usize, state: AoState) -> Option<&mut StateData> {
        self.sets.get_mut(index)?.state_mut(state)
    }
}

#[cfg(test)]
mod tests;
