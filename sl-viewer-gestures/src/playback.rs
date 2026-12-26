//! One gesture playing: the reference's `LLGestureMgr::stepGesture` and
//! `runStep` over an `LLMultiGesture`'s play state.
//!
//! Each [`Playback::step`] runs steps until the gesture waits or ends, and says
//! what to do on the grid as [`GestureAction`]s. Nothing here touches a
//! session, a clock or a world: the caller hands in the time and the
//! animations the simulator last said the agent plays (the reference's
//! `mSignaledAnimations`), and carries the actions out.
//!
//! How the steps run, as in the reference:
//!
//! - an **animation** step asks the simulator to start the animation (or to
//!   stop it, with [`AnimationStepFlags::STOP`]) and goes straight on; a
//!   started one is *requested* until the simulator lists it, then *playing*
//!   until it no longer does;
//! - a **sound** step triggers the sound and goes on;
//! - a **chat** step says its line in local chat and goes on;
//! - a **wait** step waits its seconds ([`WaitStepFlags::TIME`]), or until
//!   every animation the gesture asked for has started and ended again
//!   ([`WaitStepFlags::ALL_ANIMATIONS`], given up after
//!   [`MAX_WAIT_ANIMATIONS_SECS`]), or not at all;
//! - past the last step the gesture still plays until its animations have
//!   started and ended, with no deadline.
//!
//! A wait step with [`WaitStepFlags::KEY_RELEASE`] waits, in a gesture its key
//! fired, until that key is let go (given up after [`MAX_WAIT_KEY_SECS`]), and
//! then goes on to the next step without waiting for the step's other flags.
//! In a gesture fired any other way, the step waits for its other flags as if
//! the key flag were not there, as in the reference. The wait for the key
//! starts by forgetting a release that came before it, as the reference's does,
//! so a key let go before the gesture reached the step holds it until the next
//! release.

use std::collections::HashSet;

use sl_client_bevy::{AnimationStepFlags, GestureStep, Uuid, WaitStepFlags};

/// The longest a wait for the gesture's animations lasts, in seconds
/// (`MAX_WAIT_ANIM_SECS`).
pub const MAX_WAIT_ANIMATIONS_SECS: f64 = 60.0;

/// The longest a wait for the gesture's key to be let go lasts, in seconds
/// (`MAX_WAIT_KEY_SECS`, ten minutes).
pub const MAX_WAIT_KEY_SECS: f64 = 600.0;

/// What a step asks of the grid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GestureAction {
    /// Start the agent's animation (`AgentAnimation`, start).
    StartAnimation(Uuid),
    /// Stop the agent's animation (`AgentAnimation`, stop).
    StopAnimation(Uuid),
    /// Trigger the sound where the agent stands (`SoundTrigger`, gain 1).
    Sound(Uuid),
    /// Say the line in local chat.
    Chat(String),
}

/// What the gesture is waiting for between two steps.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Wait {
    /// Nothing: the next step runs.
    Nothing,
    /// The time `until` (seconds on the caller's clock).
    Until(f64),
    /// The gesture's animations to end, or the time `deadline`.
    Animations {
        /// When the wait gives up.
        deadline: f64,
    },
    /// The key that fired the gesture to be let go, or the time `deadline`.
    KeyRelease {
        /// When the wait gives up.
        deadline: f64,
    },
}

/// One gesture's play state (`LLMultiGesture`'s `mCurrentStep`, its waits and
/// its two animation sets).
#[derive(Debug, Clone)]
pub struct Playback {
    /// The steps, as the gesture held them when it started.
    steps: Vec<GestureStep>,
    /// The step that runs next.
    current: usize,
    /// What the gesture waits for.
    wait: Wait,
    /// The animations it asked to start that the simulator has not listed yet
    /// (`mRequestedAnimIDs`).
    requested: HashSet<Uuid>,
    /// The animations it started that the simulator lists
    /// (`mPlayingAnimIDs`).
    playing: HashSet<Uuid>,
    /// Whether its key fired it (`mTriggeredByKey`).
    by_key: bool,
    /// Whether its key has been let go since its wait for that began
    /// (`mKeyReleased`).
    key_released: bool,
}

impl Playback {
    /// A gesture about to play `steps` from the first, fired by its key when
    /// `by_key`.
    #[must_use]
    pub fn new(steps: Vec<GestureStep>, by_key: bool) -> Self {
        Self {
            steps,
            current: 0,
            wait: Wait::Nothing,
            requested: HashSet::new(),
            playing: HashSet::new(),
            by_key,
            key_released: false,
        }
    }

    /// The gesture's key was let go (`triggerGestureRelease`).
    pub const fn release_key(&mut self) {
        self.key_released = true;
    }

    /// Whether the gesture waits for its key to be let go
    /// (`mWaitingKeyRelease`), when the key does not fire it again.
    #[must_use]
    pub const fn waits_for_key_release(&self) -> bool {
        matches!(self.wait, Wait::KeyRelease { .. })
    }

    /// Run the gesture at time `now`, with `signalled` the agent's animations
    /// as the simulator last stated them, appending what to do to `out`.
    /// Returns whether the gesture still plays.
    pub fn step(
        &mut self,
        now: f64,
        signalled: &HashSet<Uuid>,
        out: &mut Vec<GestureAction>,
    ) -> bool {
        // Of the animations that played, the ones the simulator dropped have
        // ended; of the ones asked for, the ones it lists have started.
        self.playing.retain(|anim| signalled.contains(anim));
        let started: Vec<Uuid> = self
            .requested
            .iter()
            .filter(|anim| signalled.contains(anim))
            .copied()
            .collect();
        for anim in started {
            self.requested.remove(&anim);
            self.playing.insert(anim);
        }

        loop {
            match self.wait {
                Wait::Nothing => {}
                Wait::Until(until) => {
                    if now > until {
                        self.wait = Wait::Nothing;
                        self.advance();
                    } else {
                        return true;
                    }
                }
                Wait::Animations { deadline } => {
                    if self.animations_done() || now > deadline {
                        self.wait = Wait::Nothing;
                        self.advance();
                    } else {
                        return true;
                    }
                }
                Wait::KeyRelease { deadline } => {
                    if self.key_released || now > deadline {
                        self.wait = Wait::Nothing;
                        self.advance();
                    } else {
                        return true;
                    }
                }
            }
            let Some(step) = self.steps.get(self.current) else {
                // Off the end: done once its animations are.
                return !self.animations_done();
            };
            match step {
                GestureStep::Animation {
                    asset_id, flags, ..
                } => {
                    // The reference sends a request for a nil animation too,
                    // and steps over the step after it as well; a nil step is
                    // simply skipped here.
                    if !asset_id.is_nil() {
                        if flags.contains(AnimationStepFlags::STOP) {
                            out.push(GestureAction::StopAnimation(*asset_id));
                            self.requested.remove(asset_id);
                        } else {
                            out.push(GestureAction::StartAnimation(*asset_id));
                            self.requested.insert(*asset_id);
                        }
                    }
                    self.advance();
                }
                GestureStep::Sound { asset_id, .. } => {
                    // `send_sound_trigger` sends nothing for a nil sound.
                    if !asset_id.is_nil() {
                        out.push(GestureAction::Sound(*asset_id));
                    }
                    self.advance();
                }
                GestureStep::Chat { text, .. } => {
                    out.push(GestureAction::Chat(text.clone()));
                    self.advance();
                }
                GestureStep::Wait { seconds, flags } => {
                    if self.by_key && flags.contains(WaitStepFlags::KEY_RELEASE) {
                        self.key_released = false;
                        self.wait = Wait::KeyRelease {
                            deadline: now + MAX_WAIT_KEY_SECS,
                        };
                    } else if flags.contains(WaitStepFlags::TIME) {
                        self.wait = Wait::Until(now + f64::from(*seconds));
                    } else if flags.contains(WaitStepFlags::ALL_ANIMATIONS) {
                        self.wait = Wait::Animations {
                            deadline: now + MAX_WAIT_ANIMATIONS_SECS,
                        };
                    } else {
                        self.advance();
                    }
                }
            }
        }
    }

    /// Stop the gesture: every animation it asked for or plays is stopped
    /// (`LLGestureMgr::stopGesture`).
    pub fn stop(&self, out: &mut Vec<GestureAction>) {
        let mut anims: Vec<Uuid> = self.requested.union(&self.playing).copied().collect();
        anims.sort_unstable();
        out.extend(anims.into_iter().map(GestureAction::StopAnimation));
    }

    /// Whether no animation it asked for is still to start or still plays.
    fn animations_done(&self) -> bool {
        self.requested.is_empty() && self.playing.is_empty()
    }

    /// Move on to the next step.
    const fn advance(&mut self) {
        self.current = self.current.saturating_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::{GestureAction, MAX_WAIT_ANIMATIONS_SECS, MAX_WAIT_KEY_SECS, Playback};
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{AnimationStepFlags, GestureStep, Uuid, WaitStepFlags};
    use std::collections::HashSet;

    /// An animation id.
    const fn anim(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    /// A step starting `id`.
    fn start(id: Uuid) -> GestureStep {
        GestureStep::Animation {
            name: String::new(),
            asset_id: id,
            flags: AnimationStepFlags::START,
        }
    }

    /// A wait step.
    const fn wait(seconds: f32, flags: WaitStepFlags) -> GestureStep {
        GestureStep::Wait { seconds, flags }
    }

    /// A chat step.
    fn chat(text: &str) -> GestureStep {
        GestureStep::Chat {
            text: text.to_owned(),
            flags: 0,
        }
    }

    /// `steps` played from the inventory or a chat trigger, not a key.
    fn played(steps: Vec<GestureStep>) -> Playback {
        Playback::new(steps, false)
    }

    /// `steps` fired by the gesture's key.
    fn keyed(steps: Vec<GestureStep>) -> Playback {
        Playback::new(steps, true)
    }

    /// Step `playback` once, returning whether it plays and what it did.
    fn run(playback: &mut Playback, now: f64, signalled: &[Uuid]) -> (bool, Vec<GestureAction>) {
        let mut out = Vec::new();
        let set: HashSet<Uuid> = signalled.iter().copied().collect();
        let playing = playback.step(now, &set, &mut out);
        (playing, out)
    }

    /// Steps without a wait all run at once, and a gesture with no animation
    /// ends with them.
    #[test]
    fn steps_without_a_wait_run_at_once() {
        let sound = anim(0x50);
        let mut playback = played(vec![
            chat("hello"),
            GestureStep::Sound {
                name: String::new(),
                asset_id: sound,
                flags: 0,
            },
        ]);
        assert_eq!(
            run(&mut playback, 0.0, &[]),
            (
                false,
                vec![
                    GestureAction::Chat("hello".to_owned()),
                    GestureAction::Sound(sound)
                ]
            )
        );
    }

    /// A timed wait holds the next step until its seconds have passed.
    #[test]
    fn a_timed_wait_holds_the_next_step() {
        let mut playback = played(vec![
            chat("one"),
            wait(2.0, WaitStepFlags::TIME),
            chat("two"),
        ]);
        assert_eq!(
            run(&mut playback, 10.0, &[]),
            (true, vec![GestureAction::Chat("one".to_owned())])
        );
        assert_eq!(run(&mut playback, 11.5, &[]), (true, vec![]));
        assert_eq!(
            run(&mut playback, 12.5, &[]),
            (false, vec![GestureAction::Chat("two".to_owned())])
        );
    }

    /// A wait for the animations lasts until each one asked for has started
    /// and ended again.
    #[test]
    fn an_animation_wait_lasts_until_they_start_and_end() {
        let wave = anim(1);
        let mut playback = played(vec![
            start(wave),
            wait(0.0, WaitStepFlags::ALL_ANIMATIONS),
            chat("done"),
        ]);
        assert_eq!(
            run(&mut playback, 0.0, &[]),
            (true, vec![GestureAction::StartAnimation(wave)])
        );
        // Not listed yet, then listed: still waiting.
        assert_eq!(run(&mut playback, 0.1, &[]), (true, vec![]));
        assert_eq!(run(&mut playback, 0.2, &[wave]), (true, vec![]));
        // Dropped by the simulator: it ended.
        assert_eq!(
            run(&mut playback, 3.0, &[]),
            (false, vec![GestureAction::Chat("done".to_owned())])
        );
    }

    /// A wait for animations that never start gives up after a minute.
    #[test]
    fn an_animation_wait_gives_up_after_a_minute() {
        let wave = anim(1);
        let mut playback = played(vec![
            start(wave),
            wait(0.0, WaitStepFlags::ALL_ANIMATIONS),
            chat("late"),
        ]);
        let (_playing, _out) = run(&mut playback, 0.0, &[]);
        assert_eq!(
            run(&mut playback, MAX_WAIT_ANIMATIONS_SECS - 1.0, &[]),
            (true, vec![])
        );
        // Given up, the gesture still waits at its end for the animation.
        assert_eq!(
            run(&mut playback, MAX_WAIT_ANIMATIONS_SECS + 1.0, &[]),
            (true, vec![GestureAction::Chat("late".to_owned())])
        );
    }

    /// Past its last step a gesture plays until its animations have ended.
    #[test]
    fn the_end_waits_for_the_animations() {
        let dance = anim(2);
        let mut playback = played(vec![start(dance)]);
        let (playing, _out) = run(&mut playback, 0.0, &[]);
        assert!(playing);
        assert!(run(&mut playback, 1.0, &[dance]).0);
        assert!(!run(&mut playback, 2.0, &[]).0);
    }

    /// A stop step stops the animation and forgets a start it had asked for.
    #[test]
    fn a_stop_step_stops_and_forgets_the_request() {
        let wave = anim(1);
        let mut playback = played(vec![
            start(wave),
            GestureStep::Animation {
                name: String::new(),
                asset_id: wave,
                flags: AnimationStepFlags::STOP,
            },
        ]);
        assert_eq!(
            run(&mut playback, 0.0, &[]),
            (
                false,
                vec![
                    GestureAction::StartAnimation(wave),
                    GestureAction::StopAnimation(wave)
                ]
            )
        );
    }

    /// Nil animations and sounds send nothing, and the step after them runs.
    #[test]
    fn nil_assets_send_nothing() {
        let mut playback = played(vec![
            start(Uuid::nil()),
            GestureStep::Sound {
                name: String::new(),
                asset_id: Uuid::nil(),
                flags: 0,
            },
            chat("still"),
        ]);
        assert_eq!(
            run(&mut playback, 0.0, &[]),
            (false, vec![GestureAction::Chat("still".to_owned())])
        );
    }

    /// A key-release wait with no key behind the gesture does not wait, unless
    /// it also names another wait.
    #[test]
    fn a_key_release_wait_does_not_wait_without_a_key() {
        let mut playback = played(vec![
            wait(5.0, WaitStepFlags::KEY_RELEASE),
            chat("on"),
            wait(
                5.0,
                WaitStepFlags::from_bits(
                    WaitStepFlags::KEY_RELEASE.bits() | WaitStepFlags::TIME.bits(),
                ),
            ),
            chat("later"),
        ]);
        assert_eq!(
            run(&mut playback, 0.0, &[]),
            (true, vec![GestureAction::Chat("on".to_owned())])
        );
        assert_eq!(
            run(&mut playback, 6.0, &[]),
            (false, vec![GestureAction::Chat("later".to_owned())])
        );
    }

    /// Fired by its key, a gesture holds at a key-release wait until the key
    /// is let go, and then goes on without the step's own time.
    #[test]
    fn a_key_release_wait_holds_a_keyed_gesture_until_the_key_is_let_go() {
        let wave = anim(1);
        let mut playback = keyed(vec![
            start(wave),
            wait(
                5.0,
                WaitStepFlags::from_bits(
                    WaitStepFlags::KEY_RELEASE.bits() | WaitStepFlags::TIME.bits(),
                ),
            ),
            GestureStep::Animation {
                name: String::new(),
                asset_id: wave,
                flags: AnimationStepFlags::STOP,
            },
        ]);
        assert_eq!(
            run(&mut playback, 0.0, &[]),
            (true, vec![GestureAction::StartAnimation(wave)])
        );
        assert!(playback.waits_for_key_release());
        assert_eq!(run(&mut playback, 30.0, &[wave]), (true, vec![]));
        playback.release_key();
        assert_eq!(
            run(&mut playback, 30.1, &[wave]),
            (true, vec![GestureAction::StopAnimation(wave)])
        );
        assert!(!playback.waits_for_key_release());
    }

    /// The wait for the key gives up after ten minutes.
    #[test]
    fn a_key_release_wait_gives_up_after_ten_minutes() {
        let mut playback = keyed(vec![wait(0.0, WaitStepFlags::KEY_RELEASE), chat("late")]);
        assert_eq!(run(&mut playback, 0.0, &[]), (true, vec![]));
        assert_eq!(
            run(&mut playback, MAX_WAIT_KEY_SECS - 1.0, &[]),
            (true, vec![])
        );
        assert_eq!(
            run(&mut playback, MAX_WAIT_KEY_SECS + 1.0, &[]),
            (false, vec![GestureAction::Chat("late".to_owned())])
        );
    }

    /// A release before the gesture reached its wait is forgotten when the
    /// wait begins, as in the reference: the next release ends it.
    #[test]
    fn a_release_before_the_wait_is_forgotten() {
        let mut playback = keyed(vec![
            wait(1.0, WaitStepFlags::TIME),
            wait(0.0, WaitStepFlags::KEY_RELEASE),
            chat("let go"),
        ]);
        assert_eq!(run(&mut playback, 0.0, &[]), (true, vec![]));
        playback.release_key();
        assert_eq!(run(&mut playback, 2.0, &[]), (true, vec![]));
        assert!(playback.waits_for_key_release());
        playback.release_key();
        assert_eq!(
            run(&mut playback, 2.1, &[]),
            (false, vec![GestureAction::Chat("let go".to_owned())])
        );
    }

    /// Stopping stops every animation asked for or playing.
    #[test]
    fn stopping_stops_its_animations() {
        let (wave, dance) = (anim(1), anim(2));
        let mut playback = played(vec![start(wave), start(dance)]);
        let (_playing, _out) = run(&mut playback, 0.0, &[]);
        let (_playing, _out) = run(&mut playback, 1.0, &[dance]);
        let mut out = Vec::new();
        playback.stop(&mut out);
        assert_eq!(
            out,
            vec![
                GestureAction::StopAnimation(wave),
                GestureAction::StopAnimation(dance)
            ]
        );
    }
}
