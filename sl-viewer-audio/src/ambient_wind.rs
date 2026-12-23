//! The ambient wind: the rushing air heard while flying, the reference's
//! `audio_update_wind` (`llvieweraudio.cpp`) driving the procedural wind
//! [`sl_audio::wind`] synthesises.
//!
//! What is heard is the **apparent** wind at the agent: the region's own wind
//! where the agent is ([`SlRegionWind`]), scaled down by
//! [`SETTING_AUDIO_LEVEL_WIND`] (the reference's `AudioLevelWind`, default
//! one half, because "wind velocity averages 3.5 m/s, with gusts to 7 m/s
//! whereas steady-state avatar walk velocity is only 3.2 m/s"), less the
//! agent's own velocity, turned into the agent's frame. Its speed sets the
//! loudness and pitch and its direction the pan ([`WindTargets`]).
//!
//! It is heard only while **flying and above the water** (the reference mutes
//! it otherwise, and Firestorm's FIRE-12819 under water), fading in and out
//! over two seconds rather than switching. It plays on [`sl_audio::Bus::Ambient`],
//! so the ambient and master sliders and mutes govern it as they do in the
//! reference, where the fade's ceiling is the master times the ambient level.
//!
//! Like the reference, the generator's targets are refreshed ten times a
//! second (`LL_WIND_UPDATE_INTERVAL`); the generator glides between them.
//!
//! Deliberate differences: a region that has not sent its wind yet blows none
//! (the reference's `LLWind` starts every cell at 0.5 m/s); the agent's frame
//! is its held heading (yaw only), where the reference's agent frame can also
//! pitch; and the master level is applied once, by the master bus, where the
//! reference's OpenAL and FMOD back ends apply it to the wind's ceiling and
//! again to the whole output.

use bevy::prelude::*;

use sl_audio::{Mixer, WindTargets};
use sl_client_bevy::{SlCurrentRegion, SlIdentity, SlRegionIdentity, SlRegionWind};
use sl_settings::SettingValue;

use crate::settings::ViewerSettings;
use crate::world_api::{AvatarControls, AvatarMotion, AvatarState};

/// The persisted-settings section this module's keys live under (`[audio]`).
const AUDIO_SECTION: &[&str] = &["audio"];

/// The reference's `AudioLevelWind` setting name: how much of the region's own
/// wind the wind noise carries (the agent's own motion is always heard in
/// full).
pub const SETTING_AUDIO_LEVEL_WIND: &str = "AudioLevelWind";

/// The default [`SETTING_AUDIO_LEVEL_WIND`]: one half (the reference default).
const DEFAULT_AUDIO_LEVEL_WIND: f32 = 0.5;

/// How long the wind takes to fade fully in or out, in seconds
/// (`WIND_SOUND_TRANSITION_TIME`).
const TRANSITION_SECONDS: f32 = 2.0;

/// How often the generator's targets are refreshed, in seconds
/// (`LL_WIND_UPDATE_INTERVAL`).
const UPDATE_INTERVAL_SECONDS: f32 = 0.1;

/// The width of a region, in metres, the wind grid is spread over.
const REGION_WIDTH_METRES: f32 = 256.0;

/// Register this module's persisted settings. Called from
/// [`ViewerSettings`]'s `load`.
pub fn register_settings(settings: &mut ViewerSettings) {
    settings.register_in(
        AUDIO_SECTION,
        SETTING_AUDIO_LEVEL_WIND,
        SettingValue::F32(DEFAULT_AUDIO_LEVEL_WIND),
        "setting-desc-AudioLevelWind",
    );
}

/// The ambient wind as last worked out: kept between frames, and what the
/// automation's `wind` probe reads. It is worked out whether or not an audio
/// device is open.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct AmbientWind {
    /// Whether the wind is to be heard: the agent flies above the water.
    pub heard: bool,
    /// How far the wind has faded in, `0.0` silent to `1.0` full
    /// (`mMaxWindGain`, relative to the ambient bus).
    pub fade: f32,
    /// The region's own (east, north) wind at the agent, once the region has
    /// sent its wind field.
    pub region_wind: Option<(f32, f32)>,
    /// The apparent wind in the agent's frame (`[forward, left, up]`), as of
    /// the last refresh.
    pub apparent: [f32; 3],
    /// What the wind noise was last told to sound like.
    pub targets: WindTargets,
    /// Whether a started mixer plays it (an audio device is open).
    pub playing: bool,
    /// Seconds since the generator's targets were last refreshed.
    since_update: f32,
}

/// The apparent wind in the agent's frame (`[forward, left, up]` metres per
/// second): the region's (east, north) wind scaled by `level`, less the
/// agent's region-frame `velocity`, turned by its heading `yaw` (radians
/// anticlockwise from east about the up axis).
fn relative_wind(region_wind: (f32, f32), level: f32, velocity: [f32; 3], yaw: f32) -> [f32; 3] {
    let [vx, vy, vz] = velocity;
    let east = region_wind.0.mul_add(level, -vx);
    let north = region_wind.1.mul_add(level, -vy);
    let up = -vz;
    let (sin, cos) = yaw.sin_cos();
    let forward = east.mul_add(cos, north * sin);
    let left = north.mul_add(cos, -(east * sin));
    [forward, left, up]
}

/// The fade after `seconds` more of flying above water (`heard`) or not: it
/// rises or falls by `seconds / 2 s`, within `0.0..=1.0`.
fn fade_step(fade: f32, heard: bool, seconds: f32) -> f32 {
    let step = seconds.max(0.0) / TRANSITION_SECONDS;
    if heard {
        (fade + step).min(1.0)
    } else {
        (fade - step).max(0.0)
    }
}

/// The own avatar as the wind hears it: who we are, where our body is, how it
/// moves, and whether we are flying.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct OwnFlight<'w, 's> {
    /// Our agent id.
    identity: Option<Res<'w, SlIdentity>>,
    /// The avatar model, to find our body.
    avatars: Option<Res<'w, AvatarState>>,
    /// The movement controls: flying, and the held heading.
    controls: Option<Res<'w, AvatarControls>>,
    /// Each avatar's reported motion.
    motions: Query<'w, 's, &'static AvatarMotion>,
}

impl OwnFlight<'_, '_> {
    /// The own avatar's reported motion, if it has one yet.
    fn motion(&self) -> Option<&AvatarMotion> {
        let agent = self.identity.as_deref()?.agent_id?;
        let anchor = self.avatars.as_deref()?.body_root_of(agent)?;
        self.motions.get(anchor).ok()
    }
}

/// Works out the ambient wind every frame and, where the viewer has an audio
/// device ([`crate::audio::AudioPlugin`]), hands it to the mixer just before
/// the mixer's pump. Added whether or not there is a device, so a headless
/// viewer's automation can read [`AmbientWind`].
#[derive(Debug)]
pub struct AmbientWindPlugin;

impl Plugin for AmbientWindPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<AmbientWind>()
            .add_systems(Last, drive_wind.before(crate::audio::drive_audio));
    }
}

/// Fade the wind in or out with the agent's flight and refresh what it sounds
/// like from the apparent wind (see the module doc).
fn drive_wind(
    mixer: Option<NonSendMut<Mixer>>,
    mut state: ResMut<AmbientWind>,
    time: Res<Time>,
    settings: Option<Res<ViewerSettings>>,
    own: OwnFlight,
    region: Query<(Option<&SlRegionWind>, Option<&SlRegionIdentity>), With<SlCurrentRegion>>,
) {
    let seconds = time.delta_secs();
    let motion = own.motion();
    let controls = own.controls.as_deref();
    let (wind, region_identity) = region.single().unwrap_or((None, None));
    let flying = controls.is_some_and(|controls| controls.flying);
    let above_water = match (motion, region_identity) {
        (Some(motion), Some(region)) => motion.position.z >= region.0.water_height,
        // Nowhere to be under water yet.
        _unknown => true,
    };
    state.heard = flying && above_water;
    state.fade = fade_step(state.fade, state.heard, seconds);

    state.since_update += seconds;
    if state.since_update < UPDATE_INTERVAL_SECONDS {
        return;
    }
    state.since_update = 0.0;

    let level = settings
        .as_deref()
        .map_or(DEFAULT_AUDIO_LEVEL_WIND, |settings| {
            settings
                .store()
                .get_f32(SETTING_AUDIO_LEVEL_WIND)
                .unwrap_or(DEFAULT_AUDIO_LEVEL_WIND)
        });
    let (position, velocity, reported_yaw) = motion.map_or(((0.0, 0.0), [0.0; 3], 0.0), |motion| {
        (
            (motion.position.x, motion.position.y),
            [motion.velocity.x, motion.velocity.y, motion.velocity.z],
            motion.yaw(),
        )
    });
    let yaw = controls
        .and_then(AvatarControls::held_heading)
        .unwrap_or(reported_yaw);
    state.region_wind =
        wind.map(|wind| wind.0.velocity(position.0, position.1, REGION_WIDTH_METRES));
    state.apparent = relative_wind(
        state.region_wind.unwrap_or((0.0, 0.0)),
        level,
        velocity,
        yaw,
    );
    state.targets = WindTargets::from_relative_wind(state.apparent, state.fade);
    state.playing = mixer.as_ref().is_some_and(|mixer| mixer.is_started());
    if let Some(mut mixer) = mixer {
        mixer.set_wind(state.targets);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use sl_settings::SettingsStore;

    /// Whether two vectors agree to within float rounding.
    fn close(got: [f32; 3], want: [f32; 3]) -> bool {
        got.iter()
            .zip(want)
            .all(|(got, want)| (got - want).abs() < 1e-4)
    }

    #[test]
    fn the_registered_default_is_one_half() {
        let mut settings = ViewerSettings::from_store_for_test(SettingsStore::new());
        register_settings(&mut settings);
        assert_eq!(
            settings.store().get_f32(SETTING_AUDIO_LEVEL_WIND).ok(),
            Some(DEFAULT_AUDIO_LEVEL_WIND)
        );
    }

    #[test]
    fn standing_still_hears_the_scaled_region_wind() {
        // An east wind of 4 m/s at the default level, facing east.
        assert!(close(
            relative_wind((4.0, 0.0), 0.5, [0.0; 3], 0.0),
            [2.0, 0.0, 0.0]
        ));
    }

    #[test]
    fn flying_into_still_air_meets_a_head_wind() {
        // Flying east at 10 m/s: the air comes at the agent from ahead.
        assert!(close(
            relative_wind((0.0, 0.0), 0.5, [10.0, 0.0, 0.0], 0.0),
            [-10.0, 0.0, 0.0]
        ));
        // Climbing: it comes from above.
        assert!(close(
            relative_wind((0.0, 0.0), 0.5, [0.0, 0.0, 3.0], 0.0),
            [0.0, 0.0, -3.0]
        ));
    }

    #[test]
    fn the_wind_turns_with_the_agent() {
        // A north wind, the agent facing north (a quarter turn from east): it
        // blows from behind, along the agent's forward axis.
        let facing_north = relative_wind((0.0, 4.0), 1.0, [0.0; 3], core::f32::consts::FRAC_PI_2);
        assert!(close(facing_north, [4.0, 0.0, 0.0]), "{facing_north:?}");
        // Facing east, the same wind blows towards the agent's left.
        let facing_east = relative_wind((0.0, 4.0), 1.0, [0.0; 3], 0.0);
        assert!(close(facing_east, [0.0, 4.0, 0.0]), "{facing_east:?}");
    }

    #[test]
    fn the_region_wind_level_does_not_scale_the_agents_own_motion() {
        let still = relative_wind((0.0, 0.0), 0.0, [5.0, 0.0, 0.0], 0.0);
        assert!(close(still, [-5.0, 0.0, 0.0]));
        let muted_region = relative_wind((8.0, 8.0), 0.0, [0.0; 3], 0.0);
        assert!(close(muted_region, [0.0; 3]));
    }

    #[test]
    fn the_fade_takes_two_seconds_each_way() {
        let mut fade = 0.0;
        for _ in 0..10 {
            fade = fade_step(fade, true, 0.1);
        }
        assert!((fade - 0.5).abs() < 1e-5, "half way after a second: {fade}");
        fade = fade_step(fade, true, 5.0);
        assert!((fade - 1.0).abs() < f32::EPSILON, "capped at full");
        fade = fade_step(fade, false, 1.0);
        assert!((fade - 0.5).abs() < 1e-5, "half way down: {fade}");
        fade = fade_step(fade, false, 5.0);
        assert!(fade.abs() < f32::EPSILON, "silent");
        // A clock that ran backwards changes nothing.
        assert!((fade_step(0.3, true, -1.0) - 0.3).abs() < f32::EPSILON);
    }
}
