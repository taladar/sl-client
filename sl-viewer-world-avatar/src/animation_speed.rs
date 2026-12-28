//! **Animation Speed**: every avatar animation played faster, slower, or in
//! slow motion — Develop ▸ Avatar ▸ *Animation Speed* in the reference.
//!
//! The reference keeps one time factor per character (`setAnimTimeFactor`,
//! which its motion controller multiplies every frame's time step by) and a
//! global copy new characters start from (`LLMotionController::sCurrentTimeFactor`):
//!
//! - *All Animations 10% Faster* / *Slower* step the global factor by `0.1`,
//!   clamped to `0.1..=2.0` (10 % to 200 % of normal), and set every
//!   character's factor to it (`set_all_animation_time_factors`);
//! - *Reset All Animation Speed* sets them all back to `1.0`;
//! - *Slow Motion Animations* (`SlowMotionAnimation`, not persisted) sets the
//!   **own** avatar's factor to `0.2`, and back when it is turned off.
//!
//! Because the factor scales the controller's clock, everything timed by it
//! follows: the keyframes, the ease-in and ease-out, and when a non-looping
//! motion ends. The same holds here because the factor moves each playing
//! motion's **start stamp**: every frame a motion's start goes back by
//! `dt × (factor − 1)`, so `now − start` — which the sampler, the ease weights,
//! the expiry, the timed stops and the GPU pose pass all read — grows by
//! `dt × factor`. Nothing that reads a playing motion has to know a factor
//! exists. (`scale_clocks` and
//! [`ControlAvatarState::scale_clocks`](crate::animesh::ControlAvatarState::scale_clocks).)
//!
//! Two deliberate differences: turning slow motion off returns the own avatar
//! to the global factor rather than to exactly `1.0` (the reference's
//! `handleSlowMotionAnimation` writes `1.0`, so slow motion on and off silently
//! undoes a speed set before), and an avatar that arrives later plays at the
//! global factor too — which is what the reference's global copy is for.

use bevy::prelude::*;
use sl_client_bevy::AgentKey;

use crate::animations::AnimationPlayback;

/// The step *10% Faster* / *10% Slower* move the factor by.
pub const TIME_FACTOR_STEP: f32 = 0.1;

/// The slowest the factor goes: 10 % of normal speed.
pub const MIN_TIME_FACTOR: f32 = 0.1;

/// The fastest the factor goes: 200 % of normal speed.
pub const MAX_TIME_FACTOR: f32 = 2.0;

/// The own avatar's factor while slow motion is on.
pub const SLOW_MOTION_TIME_FACTOR: f32 = 0.2;

/// The animation clocks' speed: the factor every avatar's and animesh's
/// animations play at, and whether the own avatar is in slow motion.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct AnimationSpeed {
    /// The factor every animation plays at (`1.0` is normal speed).
    factor: f32,
    /// Whether the own avatar plays at [`SLOW_MOTION_TIME_FACTOR`] instead.
    slow_motion: bool,
}

impl Default for AnimationSpeed {
    fn default() -> Self {
        Self {
            factor: 1.0,
            slow_motion: false,
        }
    }
}

impl AnimationSpeed {
    /// The factor every avatar and animesh plays at.
    #[must_use]
    pub const fn factor(&self) -> f32 {
        self.factor
    }

    /// Whether the own avatar is in slow motion.
    #[must_use]
    pub const fn slow_motion(&self) -> bool {
        self.slow_motion
    }

    /// The factor `agent`'s animations play at, `own` being the own avatar.
    #[must_use]
    pub fn factor_for(&self, agent: AgentKey, own: Option<AgentKey>) -> f32 {
        if self.slow_motion && own == Some(agent) {
            SLOW_MOTION_TIME_FACTOR
        } else {
            self.factor
        }
    }

    /// Whether every clock runs at normal speed, so scaling has nothing to do.
    #[must_use]
    pub fn is_normal(&self) -> bool {
        !self.slow_motion && (self.factor - 1.0).abs() < f32::EPSILON
    }

    /// Carry out one request.
    pub fn apply(&mut self, request: AnimationSpeedRequest) {
        match request {
            AnimationSpeedRequest::Faster => self.factor = step(self.factor, TIME_FACTOR_STEP),
            AnimationSpeedRequest::Slower => self.factor = step(self.factor, -TIME_FACTOR_STEP),
            AnimationSpeedRequest::Reset => self.factor = 1.0,
            AnimationSpeedRequest::SetSlowMotion(on) => self.slow_motion = on,
        }
    }
}

/// `factor` moved by `delta` and clamped to the reference's bounds, rounded to
/// the step so ten steps up and ten down land back on `1.0` exactly.
fn step(factor: f32, delta: f32) -> f32 {
    let moved = ((factor + delta) / TIME_FACTOR_STEP).round() * TIME_FACTOR_STEP;
    moved.clamp(MIN_TIME_FACTOR, MAX_TIME_FACTOR)
}

/// A change to the animation speed, from Develop ▸ Avatar ▸ Animation Speed.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimationSpeedRequest {
    /// *All Animations 10% Faster*.
    Faster,
    /// *All Animations 10% Slower*.
    Slower,
    /// *Reset All Animation Speed*.
    Reset,
    /// *Slow Motion Animations* on or off.
    SetSlowMotion(bool),
}

/// Carry out the speed requests of this frame.
pub(crate) fn apply_animation_speed_requests(
    mut requests: MessageReader<AnimationSpeedRequest>,
    mut speed: ResMut<AnimationSpeed>,
) {
    for request in requests.read() {
        speed.apply(*request);
        info!(
            "animation speed: {:.0} % (own avatar in slow motion: {})",
            speed.factor() * 100.0,
            speed.slow_motion()
        );
    }
}

/// Scale every animation `playback` plays by its avatar's `factor` over a
/// frame of `dt` seconds, by moving its start stamp back by
/// `dt × (factor − 1)` (see the module documentation). An avatar at `1.0` is
/// left exactly as it is.
pub(crate) fn scale_clocks(
    playback: &mut AnimationPlayback,
    dt: f32,
    factor: impl Fn(AgentKey) -> f32,
) {
    playback.for_each_play_state(|agent, play| {
        let factor = factor(agent);
        if (factor - 1.0).abs() >= f32::EPSILON {
            play.shift_start(dt * (1.0 - factor));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{
        AnimationSpeed, AnimationSpeedRequest, MAX_TIME_FACTOR, MIN_TIME_FACTOR,
        SLOW_MOTION_TIME_FACTOR,
    };
    use crate::animations::AnimationPlayback;
    use sl_client_bevy::{AgentKey, Uuid};

    /// The own avatar.
    fn own() -> AgentKey {
        AgentKey::from(Uuid::from_u128(0x0a))
    }

    /// Another avatar.
    fn other() -> AgentKey {
        AgentKey::from(Uuid::from_u128(0x0b))
    }

    /// Ten steps each way land on the bounds and stay there, and a reset is
    /// normal speed again.
    #[test]
    fn the_factor_steps_by_a_tenth_within_the_bounds() {
        let mut speed = AnimationSpeed::default();
        speed.apply(AnimationSpeedRequest::Faster);
        assert_close(speed.factor(), 1.1);
        for _ in 0..20 {
            speed.apply(AnimationSpeedRequest::Faster);
        }
        assert_close(speed.factor(), MAX_TIME_FACTOR);
        for _ in 0..40 {
            speed.apply(AnimationSpeedRequest::Slower);
        }
        assert_close(speed.factor(), MIN_TIME_FACTOR);
        speed.apply(AnimationSpeedRequest::Reset);
        assert_close(speed.factor(), 1.0);
        assert!(speed.is_normal());
    }

    /// Assert `actual` is `expected` within float rounding.
    fn assert_close(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 1e-6,
            "{actual} is not {expected}"
        );
    }

    /// Slow motion slows the own avatar alone, and turning it off leaves the
    /// global factor as it was.
    #[test]
    fn slow_motion_is_the_own_avatar_only() {
        let mut speed = AnimationSpeed::default();
        speed.apply(AnimationSpeedRequest::Slower);
        speed.apply(AnimationSpeedRequest::SetSlowMotion(true));
        assert_close(
            speed.factor_for(own(), Some(own())),
            SLOW_MOTION_TIME_FACTOR,
        );
        assert_close(speed.factor_for(other(), Some(own())), 0.9);
        speed.apply(AnimationSpeedRequest::SetSlowMotion(false));
        assert_close(speed.factor_for(own(), Some(own())), 0.9);
    }

    /// A clock at half speed is half way through a motion when twice its
    /// wall time has passed: its start moved forward by half of each frame.
    #[test]
    fn a_scaled_clock_advances_at_the_factor() {
        let mut playback = AnimationPlayback::default();
        let dance = Uuid::from_u128(0xda);
        playback.apply_signalled(other(), &[(dance, 1)], 0.0);
        for _ in 0..10 {
            super::scale_clocks(&mut playback, 0.1, |_agent| 0.5);
        }
        let start = playback
            .merged_active(other())
            .into_iter()
            .find(|(id, _play)| *id == dance)
            .map(|(_id, play)| play.start());
        // One second of wall time at half speed: half a second of clock.
        let elapsed = start.map(|start| 1.0 - start);
        assert!(
            elapsed.is_some_and(|elapsed| (elapsed - 0.5).abs() < 1e-5),
            "elapsed {elapsed:?}"
        );
    }
}
