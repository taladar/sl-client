//! The procedural wind: filtered noise the viewer synthesises itself (no asset),
//! a port of the reference's `LLWindGen` (`llaudio/llwindgen.h`) and the
//! mapping from a wind vector to its gain, pitch and pan
//! (`LLAudioEngine::mapWindVecTo*`, `LLAudioEngine_FMODSTUDIO::updateWind`).
//!
//! The signal is white noise through a pinking filter and then a resonant
//! low-pass whose centre frequency rises with the wind's speed and with how
//! head-on it blows, panned towards the ear it comes from. It is synthesised at
//! half the device rate and linearly interpolated up, as the reference does.
//!
//! [`WindGenerator`] is the pure DSP, testable without a device. [`WindNode`]
//! is the firewheel node the mixer plays it through on [`crate::Bus::Ambient`];
//! [`WindTargets`] is what the viewer hands it every update.
#![expect(
    clippy::module_name_repetitions,
    reason = "Wind* are the natural public names for the wind source, re-exported at the crate root"
)]

use firewheel::channel_config::{ChannelConfig, ChannelCount};
use firewheel::diff::{Diff, Patch};
use firewheel::event::ProcEvents;
use firewheel::node::{
    AudioNode, AudioNodeInfo, AudioNodeProcessor, ConstructProcessorContext, EmptyConfig,
    NodeError, ProcBuffers, ProcExtra, ProcInfo, ProcessStatus,
};

/// The wind speed (metres per second) at which the wind is at full gain and
/// pitch (`mapWindVecToGain` divides by it and clamps).
const FULL_WIND_SPEED: f32 = 20.0;

/// The resonant filter's centre frequency (Hz) for still air
/// (`80.0 * pow(pitch, ...)` in `updateWind`).
const BASE_CENTRE_FREQUENCY: f32 = 80.0;

/// The resonant filter's bandwidth in Hz (`mFilterBandWidth`).
const FILTER_BANDWIDTH: f32 = 50.0;

/// How many output frames each synthesised sample is spread over
/// (`mSubSamples`).
const SUB_SAMPLES: f32 = 2.0;

/// The fraction of the way a smoothed parameter moves towards its target per
/// synthesised sample (the reference's `0.001`, against `0.999` kept).
const SMOOTHING: f32 = 0.001;

/// How far the target frequency may differ from the current one, as a fraction
/// of it, for the filter to jump straight to it rather than glide
/// (`mCurrentFreq * 0.112`).
const FREQUENCY_JUMP: f32 = 0.112;

/// What the wind should sound like: the values the generator glides towards.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindTargets {
    /// The linear gain (`mTargetGain`): `0.0` silent.
    pub gain: f32,
    /// The resonant filter's centre frequency in Hz (`mTargetFreq`).
    pub frequency: f32,
    /// How much of the signal goes to the right ear (`mTargetPanGainR`), the
    /// rest going to the left: `0.0` all left, `1.0` all right.
    pub pan_right: f32,
}

impl WindTargets {
    /// Silence, centred, at the generator's initial frequency.
    pub const SILENT: Self = Self {
        gain: 0.0,
        frequency: 100.0,
        pan_right: 0.5,
    };

    /// The targets for a wind `relative` to the listener, in the agent's own
    /// frame (`[forward, left, up]` metres per second, the reference's
    /// `gRelativeWindVec`), at most `max_gain` loud (`mMaxWindGain`).
    ///
    /// The faster the wind, the louder and the higher; the more it blows across
    /// the listener rather than along their right-left axis, the higher still;
    /// and it pans towards the ear it blows from.
    #[must_use]
    pub fn from_relative_wind(relative: [f32; 3], max_gain: f32) -> Self {
        let [forward, left, up] = relative;
        // The reference's listener frame: +X right, +Y up, +Z backwards.
        let (right, up, back) = (-left, up, -forward);
        let speed = right.hypot(up).hypot(back);
        let gain = if speed > 0.0 {
            speed.min(FULL_WIND_SPEED) / FULL_WIND_SPEED
        } else {
            0.0
        };
        // The cosine of the angle between the wind and the listener's right
        // axis; a still air's zero vector reads as square to it.
        let along_right = if speed > 0.0 {
            (right / speed).clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let angle = along_right.acos() / core::f32::consts::PI;
        let across = if angle > 0.5 { 1.0 - angle } else { angle }.max(0.0);
        let pitch = 1.0 + across;
        Self {
            gain: gain * max_gain,
            frequency: BASE_CENTRE_FREQUENCY * pitch.powf(2.5 * (gain + 1.0)),
            pan_right: angle,
        }
    }
}

impl Default for WindTargets {
    fn default() -> Self {
        Self::SILENT
    }
}

/// A small fast generator of white noise in `[-0.5, 0.5)`, the reference's
/// `ll_frand() - 0.5` (an xorshift, since this runs on the audio thread).
#[derive(Debug, Clone, Copy)]
struct Noise(u32);

impl Noise {
    /// The next sample.
    fn next(&mut self) -> f32 {
        let mut state = self.0;
        state ^= state.wrapping_shl(13);
        state ^= state.wrapping_shr(17);
        state ^= state.wrapping_shl(5);
        self.0 = state;
        // The top 23 bits as the mantissa of a float in [1, 2).
        f32::from_bits(0x3f80_0000 | state.wrapping_shr(9)) - 1.5
    }
}

/// The wind synthesiser: the reference's `LLWindGen<F32>`.
#[derive(Debug, Clone)]
pub struct WindGenerator {
    /// What the parameters glide towards.
    targets: WindTargets,
    /// The current (smoothed) gain.
    gain: f32,
    /// The current (smoothed) centre frequency in Hz.
    frequency: f32,
    /// The current (smoothed) right-ear share.
    pan_right: f32,
    /// Seconds per synthesised sample (`mSamplePeriod`).
    sample_period: f32,
    /// The resonant filter's pole radius (`mB2`).
    b2: f32,
    /// The pinking filter's three states (`mBuf0..2`).
    pink: [f32; 3],
    /// The resonant filter's last two outputs (`mY0`, `mY1`).
    resonant: [f32; 2],
    /// The last value written out, interpolated from (`mLastSample`).
    last: f32,
    /// The noise source.
    noise: Noise,
}

impl WindGenerator {
    /// A silent generator for a device running at `sample_rate` Hz.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let rate = if sample_rate > 0.0 {
            sample_rate
        } else {
            44_100.0
        };
        let sample_period = SUB_SAMPLES / rate;
        Self {
            targets: WindTargets::SILENT,
            gain: 0.0,
            frequency: WindTargets::SILENT.frequency,
            pan_right: WindTargets::SILENT.pan_right,
            sample_period,
            b2: (-core::f32::consts::TAU * FILTER_BANDWIDTH * sample_period).exp(),
            pink: [0.0; 3],
            resonant: [0.0; 2],
            last: 0.0,
            noise: Noise(0x9e37_79b9),
        }
    }

    /// Set what the generator glides towards.
    pub const fn set_targets(&mut self, targets: WindTargets) {
        self.targets = targets;
    }

    /// The current (smoothed) gain.
    #[must_use]
    pub const fn gain(&self) -> f32 {
        self.gain
    }

    /// The current (smoothed) centre frequency in Hz.
    #[must_use]
    pub const fn frequency(&self) -> f32 {
        self.frequency
    }

    /// The resonant filter's coefficients `(a0, b1)` at the current frequency.
    fn coefficients(&self) -> (f32, f32) {
        let b2 = self.b2;
        let b1 = (-4.0 * b2) / (1.0 + b2)
            * (core::f32::consts::TAU * self.frequency * self.sample_period).cos();
        let a0 = (1.0 - b2) * (1.0 - (b1 * b1) / (4.0 * b2)).max(0.0).sqrt();
        (a0, b1)
    }

    /// Fill `left` and `right` with the next frames of wind (the shorter of
    /// the two decides how many), as `LLWindGen::windGenerate` fills its
    /// interleaved buffer.
    pub fn generate(&mut self, left: &mut [f32], right: &mut [f32]) {
        let glide =
            (self.targets.frequency - self.frequency).abs() >= self.frequency * FREQUENCY_JUMP;
        if !glide {
            self.frequency = self.targets.frequency;
        }
        let (mut a0, mut b1) = self.coefficients();
        let mut frames = left.iter_mut().zip(right.iter_mut()).peekable();
        while frames.peek().is_some() {
            let white = self.noise.next();
            // The pinking filter (the PKE method's magic numbers).
            let [p0, p1, p2] = self.pink;
            let p0 = p0.mul_add(0.997_65, white * 0.099_046);
            let p1 = p1.mul_add(0.963, white * 0.296_516_4);
            let p2 = p2.mul_add(0.57, white * 1.052_691_3);
            self.pink = [p0, p1, p2];
            let pinked = white.mul_add(0.1848, p0 + p1 + p2);

            if glide {
                self.frequency = smooth(self.frequency, self.targets.frequency);
                (a0, b1) = self.coefficients();
            }
            // The resonant low-pass.
            let [y0, y1] = self.resonant;
            let filtered = a0 * pinked - b1 * y0 - self.b2 * y1;
            self.resonant = [filtered, y0];

            self.gain = smooth(self.gain, self.targets.gain);
            self.pan_right = smooth(self.pan_right, self.targets.pan_right);
            let next = filtered * self.gain;

            // Spread the sample over the sub-samples, interpolating.
            let delta = (next - self.last) / SUB_SAMPLES;
            for _ in 0..2 {
                let Some((out_left, out_right)) = frames.next() else {
                    break;
                };
                self.last += delta;
                let to_right = self.last * self.pan_right;
                *out_right = to_right;
                *out_left = self.last - to_right;
            }
        }
    }
}

/// One step of the reference's one-pole smoothing towards `target`.
fn smooth(current: f32, target: f32) -> f32 {
    current.mul_add(1.0 - SMOOTHING, target * SMOOTHING)
}

/// Converts the device's sample rate to the generator's `f32`. A rate is far
/// below 2^24, so the conversion is exact; there is no `From<u32>` for `f32`.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "an audio sample rate (< 2^24 Hz) is exact in an f32; no From impl exists"
)]
const fn sample_rate_to_f32(rate: u32) -> f32 {
    rate as f32
}

/// The firewheel node that plays a [`WindGenerator`]: no inputs, a stereo
/// output, and [`WindTargets`] as its parameters.
#[derive(Diff, Patch, Debug, Clone, Copy, PartialEq)]
pub struct WindNode {
    /// The linear gain to glide towards.
    pub gain: f32,
    /// The centre frequency to glide towards, in Hz.
    pub frequency: f32,
    /// The right-ear share to glide towards.
    pub pan_right: f32,
}

impl WindNode {
    /// The node parameters for `targets`.
    #[must_use]
    pub const fn from_targets(targets: WindTargets) -> Self {
        Self {
            gain: targets.gain,
            frequency: targets.frequency,
            pan_right: targets.pan_right,
        }
    }

    /// The targets these parameters stand for.
    #[must_use]
    pub const fn targets(&self) -> WindTargets {
        WindTargets {
            gain: self.gain,
            frequency: self.frequency,
            pan_right: self.pan_right,
        }
    }
}

impl Default for WindNode {
    fn default() -> Self {
        Self::from_targets(WindTargets::SILENT)
    }
}

impl AudioNode for WindNode {
    type Configuration = EmptyConfig;

    fn info(&self, _config: &Self::Configuration) -> Result<AudioNodeInfo, NodeError> {
        Ok(AudioNodeInfo::new()
            .debug_name("wind")
            .channel_config(ChannelConfig {
                num_inputs: ChannelCount::ZERO,
                num_outputs: ChannelCount::STEREO,
            }))
    }

    fn construct_processor(
        &self,
        _config: &Self::Configuration,
        cx: ConstructProcessorContext,
    ) -> Result<impl AudioNodeProcessor, NodeError> {
        let mut generator =
            WindGenerator::new(sample_rate_to_f32(cx.stream_info.sample_rate.get()));
        generator.set_targets(self.targets());
        Ok(WindProcessor {
            params: *self,
            generator,
        })
    }
}

/// The realtime half of [`WindNode`].
struct WindProcessor {
    /// The parameters as last patched.
    params: WindNode,
    /// The synthesiser.
    generator: WindGenerator,
}

impl AudioNodeProcessor for WindProcessor {
    fn events(&mut self, _info: &ProcInfo, events: &mut ProcEvents, _extra: &mut ProcExtra) {
        for patch in events.drain_patches::<WindNode>() {
            self.params.apply(patch);
        }
        self.generator.set_targets(self.params.targets());
    }

    fn process(
        &mut self,
        _info: &ProcInfo,
        buffers: ProcBuffers,
        _extra: &mut ProcExtra,
    ) -> ProcessStatus {
        let [left, right, ..] = buffers.outputs else {
            return ProcessStatus::ClearAllOutputs;
        };
        self.generator.generate(left, right);
        ProcessStatus::OutputsModified
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    /// Whether two floats agree to within `tolerance`.
    fn near(got: f32, want: f32, tolerance: f32) -> bool {
        (got - want).abs() <= tolerance
    }

    #[test]
    fn still_air_is_silent_centred_and_at_the_base_pitch() {
        let targets = WindTargets::from_relative_wind([0.0, 0.0, 0.0], 1.0);
        assert!(near(targets.gain, 0.0, 1e-6));
        assert!(near(targets.pan_right, 0.5, 1e-6));
        // A zero vector reads as square to the right axis: the fold's peak.
        assert!(near(targets.frequency, 80.0 * 1.5_f32.powf(2.5), 1e-3));
    }

    #[test]
    fn gain_rises_with_speed_up_to_twenty_metres_per_second() {
        let half = WindTargets::from_relative_wind([10.0, 0.0, 0.0], 1.0);
        let full = WindTargets::from_relative_wind([20.0, 0.0, 0.0], 1.0);
        let gale = WindTargets::from_relative_wind([60.0, 0.0, 0.0], 1.0);
        assert!(near(half.gain, 0.5, 1e-6));
        assert!(near(full.gain, 1.0, 1e-6));
        assert!(near(gale.gain, 1.0, 1e-6));
        // And is capped by the fade-in.
        let faded = WindTargets::from_relative_wind([20.0, 0.0, 0.0], 0.25);
        assert!(near(faded.gain, 0.25, 1e-6));
    }

    #[test]
    fn wind_pans_towards_the_ear_it_comes_from() {
        // Blowing towards the left (from the right): the right ear hears it.
        let from_right = WindTargets::from_relative_wind([0.0, 5.0, 0.0], 1.0);
        assert!(near(from_right.pan_right, 1.0, 1e-6));
        // Blowing towards the right (from the left): the left ear.
        let from_left = WindTargets::from_relative_wind([0.0, -5.0, 0.0], 1.0);
        assert!(near(from_left.pan_right, 0.0, 1e-6));
        // Head-on or from behind: centred.
        let head_on = WindTargets::from_relative_wind([-5.0, 0.0, 0.0], 1.0);
        assert!(near(head_on.pan_right, 0.5, 1e-6));
    }

    #[test]
    fn a_wind_across_the_ears_is_lower_than_one_head_on() {
        let across = WindTargets::from_relative_wind([0.0, 10.0, 0.0], 1.0);
        let head_on = WindTargets::from_relative_wind([10.0, 0.0, 0.0], 1.0);
        // Along the right axis: pitch 1, so the base frequency.
        assert!(near(across.frequency, 80.0, 1e-3));
        // Square to it: pitch 1.5 to the power 2.5 * (0.5 + 1).
        assert!(near(head_on.frequency, 80.0 * 1.5_f32.powf(3.75), 1e-2));
    }

    #[test]
    fn noise_is_in_range_and_not_constant() {
        let mut noise = Noise(1);
        let samples: Vec<f32> = std::iter::repeat_with(|| noise.next()).take(1000).collect();
        assert!(samples.iter().all(|s| (-0.5..0.5).contains(s)));
        let mean = samples.iter().sum::<f32>() / 1000.0;
        assert!(mean.abs() < 0.05, "mean {mean}");
        assert!(samples.iter().any(|s| *s > 0.4) && samples.iter().any(|s| *s < -0.4));
    }

    /// The root-mean-square of a block.
    fn rms(block: &[f32]) -> f32 {
        let mut sum = 0.0_f32;
        let mut count = 0.0_f32;
        for sample in block {
            sum += sample * sample;
            count += 1.0;
        }
        (sum / count).sqrt()
    }

    #[test]
    fn a_silent_generator_writes_silence() {
        let mut generator = WindGenerator::new(48_000.0);
        let mut left = vec![1.0; 512];
        let mut right = vec![1.0; 512];
        generator.generate(&mut left, &mut right);
        assert!(left.iter().chain(&right).all(|s| s.abs() < 1e-9));
    }

    #[test]
    fn the_gain_glides_in_rather_than_jumping() {
        let mut generator = WindGenerator::new(48_000.0);
        generator.set_targets(WindTargets::from_relative_wind([20.0, 0.0, 0.0], 1.0));
        let mut left = vec![0.0; 64];
        let mut right = vec![0.0; 64];
        generator.generate(&mut left, &mut right);
        // 32 synthesised samples at 0.1 % each: about 3 % of the way.
        assert!(generator.gain() > 0.0 && generator.gain() < 0.05);
        let mut left = vec![0.0; 48_000];
        let mut right = vec![0.0; 48_000];
        generator.generate(&mut left, &mut right);
        assert!(near(generator.gain(), 1.0, 1e-3));
        assert!(rms(&left) > 1e-3, "audible once in: {}", rms(&left));
        // Centred: the two ears carry the same signal.
        assert!(
            left.iter()
                .zip(&right)
                .all(|(l, r)| near(*l, *r, 1e-4 * l.abs().max(1e-6))),
            "the ears differ"
        );
    }

    #[test]
    fn the_signal_follows_the_pan() {
        let mut generator = WindGenerator::new(48_000.0);
        generator.set_targets(WindTargets::from_relative_wind([0.0, 20.0, 0.0], 1.0));
        let mut left = vec![0.0; 96_000];
        let mut right = vec![0.0; 96_000];
        generator.generate(&mut left, &mut right);
        let tail = 48_000..96_000;
        let (Some(left_tail), Some(right_tail)) = (left.get(tail.clone()), right.get(tail)) else {
            unreachable!("both buffers hold the tail");
        };
        assert!(
            rms(right_tail) > 100.0 * rms(left_tail),
            "right {} left {}",
            rms(right_tail),
            rms(left_tail)
        );
    }

    #[test]
    fn a_small_frequency_change_jumps_and_a_large_one_glides() {
        let mut generator = WindGenerator::new(48_000.0);
        let mut left = vec![0.0; 16];
        let mut right = vec![0.0; 16];
        // 105 Hz is within 11.2 % of the initial 100 Hz.
        generator.set_targets(WindTargets {
            frequency: 105.0,
            ..WindTargets::SILENT
        });
        generator.generate(&mut left, &mut right);
        assert!(near(generator.frequency(), 105.0, 1e-4));
        // 400 Hz is not: eight synthesised samples move it a little.
        generator.set_targets(WindTargets {
            frequency: 400.0,
            ..WindTargets::SILENT
        });
        generator.generate(&mut left, &mut right);
        assert!(generator.frequency() > 105.0 && generator.frequency() < 110.0);
    }

    #[test]
    fn the_node_parameters_round_trip_the_targets() {
        let targets = WindTargets {
            gain: 0.3,
            frequency: 220.0,
            pan_right: 0.75,
        };
        assert_eq!(WindNode::from_targets(targets).targets(), targets);
        assert_eq!(WindNode::default().targets(), WindTargets::SILENT);
    }
}
